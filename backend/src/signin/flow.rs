use super::access::{keep_what_was_needed_meanwhile, stop_asking_for};
use super::oauth::{
    Account, Answer, Asked, AuthServer, Client, Once, SignIn, Wrong, discover, exchange, register,
};
use crate::{
    access::unguessable,
    api::{App, Problem, logins, refused},
    check, clock,
    store::{Credential, Login, NewLogin, hash},
    upstream::{self, Failure, Speaks},
};
use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD as BASE64};
use rmcp::model::Tool;
use secrecy::{ExposeSecret, SecretString};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};
use time::{Duration, OffsetDateTime};
use url::{Url, form_urlencoded};

const WAITS: Duration = Duration::minutes(10);

#[derive(Default)]
pub struct SignIns {
    started: Waiting<Started>,
    finished: Waiting<Finished>,
    saving: tokio::sync::Mutex<()>,
}

struct Waiting<T>(Mutex<HashMap<String, Entry<T>>>);

struct Entry<T> {
    what: Arc<T>,
    session: Vec<u8>,
    until: OffsetDateTime,
}

impl<T> Default for Waiting<T> {
    fn default() -> Self {
        Self(Mutex::default())
    }
}

impl<T> Waiting<T> {
    fn entries(&self) -> MutexGuard<'_, HashMap<String, Entry<T>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn add(&self, name: &str, session: &str, what: T) -> Arc<T> {
        let what = Arc::new(what);
        let now = clock::now();
        let entry = Entry {
            what: what.clone(),
            session: hash(session),
            until: now + WAITS,
        };
        let mut entries = self.entries();
        entries.retain(|_, entry| entry.until > now);
        entries.insert(name.to_owned(), entry);
        what
    }

    fn find(&self, name: &str, session: &str) -> Result<Arc<T>, Problem> {
        let entries = self.entries();
        let entry = entries
            .get(name)
            .filter(|entry| entry.session == hash(session) && entry.until > clock::now());
        entry.map(|entry| entry.what.clone()).ok_or_else(unknown)
    }

    fn use_up(&self, name: &str) -> Result<(), Problem> {
        let used = self.entries().remove(name);
        used.map(|_| ()).ok_or_else(unknown)
    }
}

#[derive(Clone)]
pub enum Goal {
    New(NewLogin),
    Again(Login),
}

impl Goal {
    pub fn name(&self) -> &str {
        match self {
            Self::New(new) => &new.label,
            Self::Again(login) => &login.label,
        }
    }

    pub fn profiles(&self) -> &[String] {
        match self {
            Self::New(new) => &new.profiles,
            Self::Again(_) => &[],
        }
    }

    fn url(&self) -> &Url {
        match self {
            Self::New(new) => &new.url,
            Self::Again(login) => &login.url,
        }
    }
}

pub enum OwnClient {
    Typed {
        id: String,
        secret: Option<SecretString>,
    },
    OfLogin(i64),
}

struct Started {
    once: Once,
    goal: Goal,
    client_was_typed: bool,
}

#[derive(Clone)]
pub struct Finished {
    pub goal: Goal,
    pub client_was_typed: bool,
    pub sign_in: SignIn,
    pub tools: Option<(Vec<Tool>, Speaks)>,
    pub before: Option<Account>,
    pub may_be_the_same: Vec<String>,
}

pub fn return_address(app: &App) -> String {
    format!("{}/signed-in", app.addresses.dashboard)
}

pub async fn start(
    app: &App,
    session: &str,
    goal: Goal,
    own: Option<OwnClient>,
    asked: Asked,
) -> Result<Url, Problem> {
    let back = Url::parse(&return_address(app)).map_err(anyhow::Error::from)?;
    let found = discover(&app.clients, goal.url()).await.map_err(refuse)?;
    let found = found
        .ok_or_else(|| refused("This server has no sign-in page. It may want a key instead."))?;
    let client_was_typed = matches!(own, Some(OwnClient::Typed { .. }));
    let client = match (own, &goal) {
        (Some(own), _) => Some(own_client(app, own, &found).await?),
        (None, Goal::Again(login)) => login.own_client().cloned(),
        (None, Goal::New(_)) => None,
    };
    let client = match client {
        Some(client) => client,
        None => register(&app.clients, goal.url(), &found, &asked, &back)
            .await
            .map_err(refuse)?,
    };
    let once = Once::new(found, client, asked, back).map_err(refuse)?;
    let page = once.page();
    let state = once.state().to_owned();
    let started = Started {
        once,
        goal,
        client_was_typed,
    };
    app.sign_ins.started.add(&state, session, started);
    Ok(page)
}

async fn own_client(app: &App, own: OwnClient, at: &AuthServer) -> Result<Client, Problem> {
    match own {
        OwnClient::Typed { id, secret } => {
            let (id, secret) = (id.trim(), secret.unwrap_or_default());
            if id.is_empty() {
                return Err(refused("Enter the client ID."));
            }
            let secret = secret.expose_secret().trim();
            Ok(Client {
                issuer: at.issuer.clone(),
                id: id.to_owned(),
                secret: (!secret.is_empty()).then(|| secret.into()),
                registered: false,
                secret_in: None,
            })
        }
        OwnClient::OfLogin(id) => {
            let login = app.store.saved_login(id).await?;
            let client = login.as_ref().and_then(Login::own_client).cloned();
            client.ok_or_else(|| refused("This login has no client ID of its own."))
        }
    }
}

pub async fn finish(
    app: &App,
    session: &str,
    query: &str,
) -> Result<(Arc<Finished>, Option<String>), Problem> {
    let one = |name: &str| {
        let pairs = form_urlencoded::parse(query.as_bytes());
        let mut values = pairs.filter(|(one, _)| one == name);
        let first = values.next().map(|(_, value)| value.into_owned());
        if values.next().is_some() {
            return Err(refuse(Wrong::Forged));
        }
        Ok(first)
    };
    let state = one("state")?.unwrap_or_default();
    let started = app.sign_ins.started.find(&state, session)?;
    let answer = Answer {
        code: one("code")?,
        error: one("error")?,
        issuer: one("iss")?,
    };
    if !started.once.can_be_from_there(&answer) {
        return Err(refuse(Wrong::Forged));
    }
    app.sign_ins.started.use_up(&state)?;
    let goal = started.goal.clone();
    let sign_in = exchange(&app.clients, goal.url(), &started.once, &answer).await;
    if let (Err(Wrong::Permissions), Goal::Again(login)) = (&sign_in, &goal) {
        let untried = &started.once.asked.untried;
        let why = if login.sign_in().is_none() {
            "This server refuses a permission that was asked for, so nothing was saved. To ask for others, use \
             \"Sign in with settings\" in the login's menu."
        } else if stop_asking_for(&app.store, login.id, untried).await? {
            "This server refuses a permission, so nothing was saved. The ones that tools needed since the last sign-in \
             aren't asked for anymore. Sign in again."
        } else {
            "This server refuses a permission that was asked for, so nothing was saved. Change the login's \
             permissions, then sign in again."
        };
        return Err(refused(why));
    }
    let sign_in = sign_in.map_err(refuse)?;
    let tools = tools(app, &goal, &sign_in).await?;
    let _saving = app.sign_ins.saving.lock().await;
    let compared = compare(app, &goal, &sign_in).await?;
    let finished = Finished {
        goal,
        client_was_typed: started.client_was_typed,
        sign_in,
        tools,
        before: compared.before,
        may_be_the_same: compared.may_be_the_same,
    };
    if compared.is_same_as_before {
        save(app, &finished).await?;
        return Ok((Arc::new(finished), None));
    }
    let id = BASE64.encode(unguessable()?);
    let finished = app.sign_ins.finished.add(&id, session, finished);
    Ok((finished, Some(id)))
}

pub async fn keep(app: &App, session: &str, id: &str) -> Result<i64, Problem> {
    let _saving = app.sign_ins.saving.lock().await;
    let finished = app.sign_ins.finished.find(id, session)?;
    let compared = compare(app, &finished.goal, &finished.sign_in).await?;
    let names = compared.may_be_the_same.iter();
    let unseen: Vec<String> = names
        .filter(|name| !finished.may_be_the_same.contains(name))
        .map(|name| format!("{name:?}"))
        .collect();
    let mut why = Vec::new();
    if let Some(before) = &compared.before
        && finished.before.as_ref() != Some(before)
    {
        why.push(format!(
            "Meanwhile {:?} got the account {}. Keep this one only if it's the same account.",
            finished.goal.name(),
            before.shown
        ));
    }
    if !unseen.is_empty() {
        why.push(format!(
            "Meanwhile {} came to this server. Keep this one only if it's another account.",
            unseen.join(" and ")
        ));
    }
    if !why.is_empty() {
        let finished = Finished {
            before: compared.before,
            may_be_the_same: compared.may_be_the_same,
            ..Finished::clone(&finished)
        };
        app.sign_ins.finished.add(id, session, finished);
        return Err(refused(why.join(" ")));
    }
    let login = save(app, &finished).await?;
    app.sign_ins.finished.use_up(id)?;
    Ok(login)
}

async fn tools(
    app: &App,
    goal: &Goal,
    sign_in: &SignIn,
) -> Result<Option<(Vec<Tool>, Speaks)>, Problem> {
    let (url, known) = match goal {
        Goal::New(new) => (&new.url, None),
        Goal::Again(login) => (&login.url, login.speaks),
    };
    let access = Credential::SignIn(Box::new(sign_in.clone()));
    match upstream::tools(&app.clients, url, &access, known).await {
        Ok(tools) => Ok(Some(tools)),
        Err(
            Failure::Forbidden
            | Failure::NeedsMoreAccess { .. }
            | Failure::Refused
            | Failure::Unreachable
            | Failure::Silent
            | Failure::ServerError(_)
            | Failure::NothingOnLocalhost { .. }
            | Failure::ForwarderGone,
        ) => Ok(None),
        Err(failure) => Err(refused(check::why_not(
            &app.clients,
            url,
            &access,
            &failure,
        ))),
    }
}

struct Compared {
    is_same_as_before: bool,
    before: Option<Account>,
    may_be_the_same: Vec<String>,
}

async fn compare(app: &App, goal: &Goal, new: &SignIn) -> Result<Compared, Problem> {
    let mut others = app.store.every_login().await?;
    let mut old = None;
    if let Goal::Again(Login { id, .. }) = goal {
        let at = others.iter().position(|login| login.id == *id);
        let login = others.remove(at.ok_or_else(logins::gone)?);
        old = login.sign_in().cloned();
    }
    let is_same_as_before = old.as_ref().map(|old| is_same(old, new));
    let before = old.and_then(|old| old.account);
    if let (Some(old), Some(new)) = (&before, &new.account)
        && is_same_as_before == Some(SameAccount::No)
    {
        return Err(refused(format!(
            "You signed in as {}, but the login {:?} is for {}. It stays as it was. To use the other account, add a \
             new login.",
            new.shown,
            goal.name(),
            old.shown
        )));
    }
    others.retain(|login| is_same_server(&login.url, goal.url()));
    let mut may_be_the_same = Vec::new();
    for login in others {
        let same = match login.sign_in() {
            Some(sign_in) => is_same(sign_in, new),
            None if new.account.is_some() => SameAccount::No,
            None => SameAccount::CantTell,
        };
        match same {
            SameAccount::Yes => {
                return Err(refused(format!(
                    "This is the account that {:?} already uses, so nothing was saved. Sign out on the server's page, \
                     then try again.",
                    login.label
                )));
            }
            SameAccount::No => {}
            SameAccount::CantTell => may_be_the_same.push(login.label),
        }
    }
    Ok(Compared {
        is_same_as_before: is_same_as_before == Some(SameAccount::Yes),
        before: before.filter(|_| new.account.is_some()),
        may_be_the_same,
    })
}

#[derive(Debug, PartialEq)]
enum SameAccount {
    Yes,
    No,
    CantTell,
}

fn is_same(one: &SignIn, other: &SignIn) -> SameAccount {
    let (Some(account), Some(other_account)) = (&one.account, &other.account) else {
        return SameAccount::CantTell;
    };
    let numbers_differ_by_client = one.server.only_pairwise || other.server.only_pairwise;
    if account.issuer != other_account.issuer {
        SameAccount::CantTell
    } else if account.subject == other_account.subject {
        SameAccount::Yes
    } else if numbers_differ_by_client && one.client.id != other.client.id {
        SameAccount::CantTell
    } else {
        SameAccount::No
    }
}

fn is_same_server(one: &Url, other: &Url) -> bool {
    let [path, other_path] = [one, other].map(|url| url.path().trim_end_matches('/'));
    one.origin() == other.origin() && path == other_path && one.query() == other.query()
}

async fn save(app: &App, finished: &Finished) -> Result<i64, Problem> {
    let id = save_login(app, finished).await?;
    if finished.client_was_typed
        && let Err(error) = correct_the_others(app, &finished.sign_in.client).await
    {
        tracing::warn!("Other logins with the same client ID keep their old secret: {error:#}");
    }
    Ok(id)
}

async fn correct_the_others(app: &App, client: &Client) -> anyhow::Result<()> {
    for login in app.store.every_login().await? {
        if login.own_client().is_some_and(|own| own.is_same(client)) {
            app.store.correct_client(login.id, client).await?;
        }
    }
    Ok(())
}

async fn save_login(app: &App, finished: &Finished) -> Result<i64, Problem> {
    let tools = finished.tools.as_ref();
    match &finished.goal {
        Goal::New(new) => {
            let new = NewLogin {
                credential: Credential::SignIn(Box::new(finished.sign_in.clone())),
                ..new.clone()
            };
            logins::save_new(app, &new, tools).await
        }
        Goal::Again(login) => {
            let access_version = loop {
                let now = app.store.saved_login(login.id).await?;
                let now = now.ok_or_else(logins::gone)?;
                if let Credential::Key { .. } = now.credential {
                    return Err(refused("This login got a key meanwhile, so it keeps that."));
                }
                let (before, version) = app.store.sign_in(login.id).await?.unzip();
                let mut new = finished.sign_in.clone();
                if let Some(before) = before {
                    if !finished.client_was_typed && before.client.is_same(&new.client) {
                        new.client = before.client;
                    }
                    if let Some(at_the_start) = login.sign_in() {
                        keep_what_was_needed_meanwhile(
                            &mut new,
                            &at_the_start.asked,
                            &before.asked,
                        );
                    }
                }
                let version = version.unwrap_or_default();
                let replaced = app.store.replace_sign_in(&now, version, &new).await?;
                if let Some(access_version) = replaced {
                    break access_version;
                }
            };
            if let Some(tools) = tools {
                logins::save_tools(app, login.id, access_version, tools).await;
            }
            Ok(login.id)
        }
    }
}

fn unknown() -> Problem {
    refused("This sign-in isn't known anymore. Start it again.")
}

fn refuse(wrong: Wrong) -> Problem {
    refused(explain(&wrong))
}

pub fn explain(wrong: &Wrong) -> &'static str {
    match wrong {
        Wrong::NoAnswer => "This server's sign-in doesn't answer. Try again in a moment.",
        Wrong::Ended => "This server didn't accept the sign-in, so nothing was saved. Try again.",
        Wrong::ClientId => {
            "This server refuses the client ID or its secret, so nothing was saved. Check both."
        }
        Wrong::Declined => "The server's page said no, so nothing was saved.",
        Wrong::Permissions => {
            "This server refuses a permission that was asked for, so nothing was saved. A new login can ask for others."
        }
        Wrong::Forged => {
            "This answer didn't come from the server where you started, so it was ignored. If the server's page is \
             still open, go on there."
        }
        Wrong::Unusable(why) => why,
    }
}

#[cfg(test)]
mod tests;
