use super::oauth::{
    Account, Answer, Asked, AuthServer, Client, Once, SignIn, Wrong, discover, exchange, register,
};
use crate::{
    access::unguessable,
    api::{App, Problem, logins, refused, sign_ins::OwnClient},
    check, clock,
    store::{Credential, NewLogin, hash},
    upstream::{self, Failure},
};
use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD as BASE64};
use rmcp::model::Tool;
use secrecy::ExposeSecret;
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

struct Started {
    once: Once,
    new: NewLogin,
}

pub struct Finished {
    pub new: NewLogin,
    pub sign_in: SignIn,
    pub tools: Option<Vec<Tool>>,
    pub may_be_the_same: Vec<String>,
}

pub async fn start(
    app: &App,
    session: &str,
    new: NewLogin,
    own: Option<OwnClient>,
    asked: Asked,
) -> Result<Url, Problem> {
    let back = Url::parse(&format!("{}/signed-in", app.addresses.dashboard))
        .map_err(anyhow::Error::from)?;
    let found = discover(&app.clients, &new.url).await.map_err(refuse)?;
    let found = found.ok_or_else(|| refused("This server has no sign-in page."))?;
    let client = match own {
        Some(own) => own_client(own, &found)?,
        None => register(&app.clients, &new.url, &found, &back)
            .await
            .map_err(refuse)?,
    };
    let once = Once::new(found, client, asked, back).map_err(refuse)?;
    let page = once.page();
    let state = once.state().to_owned();
    let started = Started { once, new };
    app.sign_ins.started.add(&state, session, started);
    Ok(page)
}

fn own_client(own: OwnClient, at: &AuthServer) -> Result<Client, Problem> {
    let (id, secret) = (own.id.trim(), own.secret.unwrap_or_default());
    if id.is_empty() {
        return Err(refused("Enter the client ID."));
    }
    let secret = secret.expose_secret().trim();
    Ok(Client {
        issuer: at.issuer.clone(),
        id: id.to_owned(),
        secret: (!secret.is_empty()).then(|| secret.into()),
        registered: false,
    })
}

pub async fn finish(
    app: &App,
    session: &str,
    query: &str,
) -> Result<(Arc<Finished>, String), Problem> {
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
    let new = started.new.clone();
    let sign_in = exchange(&app.clients, &new.url, &started.once, &answer).await;
    let sign_in = sign_in.map_err(refuse)?;
    let tools = tools(app, &new.url, &sign_in).await?;
    let may_be_the_same = compare(app, &new.url, sign_in.account.as_ref()).await?;
    let finished = Finished {
        new,
        sign_in,
        tools,
        may_be_the_same,
    };
    let id = BASE64.encode(unguessable()?);
    let finished = app.sign_ins.finished.add(&id, session, finished);
    Ok((finished, id))
}

pub async fn keep(app: &App, session: &str, id: &str) -> Result<i64, Problem> {
    let _saving = app.sign_ins.saving.lock().await;
    let finished = app.sign_ins.finished.find(id, session)?;
    compare(app, &finished.new.url, finished.sign_in.account.as_ref()).await?;
    let new = NewLogin {
        credential: Credential::SignIn(Box::new(finished.sign_in.clone())),
        ..finished.new.clone()
    };
    let login = logins::save_new(app, &new, finished.tools.as_deref()).await?;
    app.sign_ins.finished.use_up(id)?;
    Ok(login)
}

async fn tools(app: &App, url: &Url, sign_in: &SignIn) -> Result<Option<Vec<Tool>>, Problem> {
    let access = Credential::SignIn(Box::new(sign_in.clone()));
    match upstream::tools(&app.clients, url, &access).await {
        Ok(tools) => Ok(Some(tools)),
        Err(
            Failure::Forbidden
            | Failure::NeedsMoreAccess { .. }
            | Failure::Unreachable
            | Failure::BadGateway
            | Failure::NothingOnLocalhost { .. },
        ) => Ok(None),
        Err(failure) => Err(refused(check::why_not(
            &app.clients,
            url,
            &access,
            &failure,
        ))),
    }
}

async fn compare(app: &App, url: &Url, new: Option<&Account>) -> Result<Vec<String>, Problem> {
    let mut others = app.store.every_login().await?;
    others.retain(|login| is_same_server(&login.url, url));
    let mut may_be_the_same = Vec::new();
    for login in others {
        let account = login.sign_in().map(|sign_in| sign_in.account.as_ref());
        match (new, account) {
            (Some(new), Some(Some(account))) if is_same(new, account) => {
                return Err(refused(format!(
                    "This is the account that {:?} already uses, so nothing was saved. Sign out on the server's page, \
                     then try again.",
                    login.label
                )));
            }
            (Some(_), None | Some(Some(_))) => {}
            (None, _) | (Some(_), Some(None)) => may_be_the_same.push(login.label),
        }
    }
    Ok(may_be_the_same)
}

fn is_same(one: &Account, other: &Account) -> bool {
    one.issuer == other.issuer && one.subject == other.subject
}

fn is_same_server(one: &Url, other: &Url) -> bool {
    let [path, other_path] = [one, other].map(|url| url.path().trim_end_matches('/'));
    one.origin() == other.origin() && path == other_path && one.query() == other.query()
}

fn unknown() -> Problem {
    refused("This sign-in isn't known anymore. Start it again.")
}

fn refuse(wrong: Wrong) -> Problem {
    refused(match wrong {
        Wrong::NoAnswer => "This server's sign-in doesn't answer. Try again in a moment.",
        Wrong::Ended => "This server didn't accept the sign-in, so nothing was saved. Try again.",
        Wrong::ClientId => {
            "This server refuses the client ID or its secret, so nothing was saved. Check both."
        }
        Wrong::Declined => "The server's page said no, so nothing was saved.",
        Wrong::Forged => {
            "This answer didn't come from the server where you started, so it was ignored. If the server's page is \
             still open, go on there."
        }
        Wrong::Unusable(why) => why,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_account_is_its_sign_in_server_and_its_number_there() {
        let account = |issuer: &str, subject: &str, shown: &str| Account {
            issuer: issuer.into(),
            subject: subject.into(),
            shown: shown.into(),
        };
        let me = account("https://a.example", "1", "me");
        for (other, same) in [
            (account("https://a.example", "1", "renamed"), true),
            (account("https://b.example", "1", "me"), false),
            (account("https://a.example", "2", "me"), false),
        ] {
            assert_eq!(is_same(&me, &other), same, "{other:?}");
        }
    }

    #[test]
    fn a_server_is_its_whole_address() {
        let server = "https://a.example/mail/mcp?tenant=1";
        for (other, same) in [
            (server, true),
            ("https://a.example:443/mail/mcp/?tenant=1", true),
            ("https://b.example/mail/mcp?tenant=1", false),
            ("http://a.example/mail/mcp?tenant=1", false),
            ("https://a.example/notes/mcp?tenant=1", false),
            ("https://a.example/mail/mcp?tenant=2", false),
            ("https://a.example/mail/mcp", false),
        ] {
            let [one, other] = [server, other].map(|url| Url::parse(url).unwrap());
            assert_eq!(is_same_server(&one, &other), same, "{other}");
        }
    }
}
