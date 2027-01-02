use super::oauth::{Asked, NewAccess, SignIn, Tokens, Wrong, renew};
use crate::{
    api::App,
    clock,
    store::{Credential, Login, Store, hash},
    upstream::{Failure, PATIENCE},
};
use serde::Serialize;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};
use time::OffsetDateTime;
use tokio::{
    sync::{RwLock, watch},
    time::{sleep, timeout},
};
use url::Url;

const MOST_SCOPES: usize = 50;
const PAUSE_WHEN_IT_CANT_BE_SAVED: Duration = Duration::from_secs(1);
const PAUSE_AFTER_A_NO: Duration = Duration::from_secs(60);

type Renewed = Result<Newer, Failure>;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Newer {
    WasThere,
    CameFromTheServer,
}

#[derive(Default)]
pub struct ServerAccess {
    renewals: Mutex<HashMap<i64, Renewal>>,
    unsaved: Mutex<HashMap<i64, Unsaved>>,
    refusals: Mutex<HashMap<i64, Refusal>>,
    has_stopped: RwLock<bool>,
}

#[derive(Clone)]
struct Renewal {
    of: Mark,
    answer: watch::Receiver<Option<Renewed>>,
}

impl Renewal {
    fn is_waiting(&self) -> bool {
        self.answer.borrow().is_none() && self.answer.has_changed().is_ok()
    }
}

#[derive(Clone)]
struct Unsaved {
    instead_of: [Mark; 2],
    access: NewAccess,
}

struct Refusal {
    of: Mark,
    at: OffsetDateTime,
    failure: Failure,
}

type Mark = Vec<u8>;

fn mark(secrets: &impl Serialize) -> anyhow::Result<Mark> {
    Ok(hash(&serde_json::to_string(secrets)?))
}

impl ServerAccess {
    pub async fn finish_and_stop(&self) {
        *self.has_stopped.write().await = true;
    }

    fn unsaved(&self) -> MutexGuard<'_, HashMap<i64, Unsaved>> {
        self.unsaved.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn refusals(&self) -> MutexGuard<'_, HashMap<i64, Refusal>> {
        self.refusals.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn refused_lately(&self, login: i64, asks_with: &Mark) -> Option<Failure> {
        let refusals = self.refusals();
        let last = refusals.get(&login)?;
        let is_lately = (clock::now() - last.at).abs() <= PAUSE_AFTER_A_NO;
        (is_lately && last.of == *asks_with).then(|| last.failure.clone())
    }

    fn use_unsaved(&self, login: i64, saved: &mut SignIn) -> anyhow::Result<()> {
        if let Some(newer) = self.unsaved().get(&login)
            && newer.instead_of.contains(&mark(&saved.tokens)?)
        {
            newer.access.clone().replaces_the_old_in(saved);
        }
        Ok(())
    }
}

pub struct Access<'a> {
    app: &'a Arc<App>,
    login: Login,
    was_just_renewed: bool,
}

impl<'a> Access<'a> {
    pub async fn of(app: &'a Arc<App>, login: Login) -> Result<Self, Failure> {
        Ok(Self {
            app,
            login: ready(app, login).await?,
            was_just_renewed: false,
        })
    }

    pub fn login(&self) -> &Login {
        &self.login
    }

    pub fn worked(&mut self) {
        self.was_just_renewed = false;
    }

    pub async fn allows_another_try(&mut self, failure: Failure) -> Result<(), Failure> {
        let sign_in = match &self.login.credential {
            Credential::SignIn(sign_in) => Some(sign_in),
            _ => None,
        };
        let has_a_sign_in = sign_in.is_some();
        let may_renew = match failure {
            Failure::Refused => sign_in.is_some_and(|sign_in| sign_in.tokens.refresh.is_some()),
            _ => has_a_sign_in,
        };
        match &failure {
            Failure::SignIn | Failure::Refused if may_renew && !self.was_just_renewed => {
                let (login, newer) = renewed(self.app, &self.login).await?;
                self.login = login;
                self.was_just_renewed = newer == Newer::CameFromTheServer;
                Ok(())
            }
            Failure::Refused => Err(Failure::NeedsMoreAccess { scope: None }),
            Failure::Forbidden if has_a_sign_in => Err(Failure::NeedsMoreAccess { scope: None }),
            Failure::NeedsMoreAccess { scope: Some(scope) } if has_a_sign_in => {
                let saved = ask_for_it_next_time(&self.app.store, self.login.id, scope).await;
                if let Err(error) = saved {
                    tracing::warn!("The access that a login needs can't be saved: {error:#}");
                }
                Err(failure)
            }
            _ => Err(failure),
        }
    }
}

async fn ask_for_it_next_time(store: &Store, login: i64, scope: &str) -> anyhow::Result<()> {
    let add = |asked: &mut Asked| add_untried(asked, scope.split_ascii_whitespace());
    change_what_is_asked(store, login, add).await?;
    Ok(())
}

fn add_untried<'a>(asked: &mut Asked, scopes: impl Iterator<Item = &'a str>) {
    let Asked { more, untried, .. } = asked;
    for scope in scopes {
        let is_known = more.iter().chain(&*untried).any(|it| it == scope);
        if !is_known && more.len() + untried.len() < MOST_SCOPES {
            untried.push(scope.to_owned());
        }
    }
}

pub fn keep_what_was_needed_meanwhile(new: &mut SignIn, at_the_start: &Asked, now: &Asked) {
    let known = [&at_the_start.more[..], &at_the_start.untried].concat();
    let needed = now.more.iter().chain(&now.untried);
    let needed = needed.filter(|scope| !known.contains(scope));
    add_untried(&mut new.asked, needed.map(String::as_str));
}

pub async fn stop_asking_for(
    store: &Store,
    login: i64,
    refused: &[String],
) -> anyhow::Result<bool> {
    let leave_out = |asked: &mut Asked| asked.untried.retain(|scope| !refused.contains(scope));
    change_what_is_asked(store, login, leave_out).await
}

async fn change_what_is_asked(
    store: &Store,
    login: i64,
    change: impl Fn(&mut Asked),
) -> anyhow::Result<bool> {
    while let Some((mut sign_in, version)) = store.sign_in(login).await? {
        let before = sign_in.asked.clone();
        change(&mut sign_in.asked);
        if sign_in.asked == before {
            break;
        }
        if store.save_sign_in(login, version, &sign_in).await? {
            return Ok(true);
        }
    }
    Ok(false)
}

async fn ready(app: &Arc<App>, mut login: Login) -> Result<Login, Failure> {
    if let Credential::SignIn(now) = &mut login.credential {
        app.access.use_unsaved(login.id, now).map_err(own_problem)?;
        let Tokens {
            refresh, ends_at, ..
        } = &now.tokens;
        if refresh.is_some() && ends_at.is_some_and(|end| end <= clock::now()) {
            return Ok(renewed(app, &login).await?.0);
        }
    }
    Ok(login)
}

async fn renewed(app: &Arc<App>, refused: &Login) -> Result<(Login, Newer), Failure> {
    let Credential::SignIn(old) = &refused.credential else {
        return Err(Failure::SignIn);
    };
    let too_late = no_new_access_from(old, &refused.url);
    let old = mark(&old.tokens).map_err(own_problem)?;
    let answer = timeout(PATIENCE, answer_to_renewal_of(app, refused.id, &old)).await;
    let answer = answer.unwrap_or(Err(too_late));
    let login = app.store.saved_login(refused.id).await;
    let mut login = login.map_err(own_problem)?.ok_or(Failure::Deleted)?;
    let Credential::SignIn(now) = &mut login.credential else {
        return Ok((login, Newer::WasThere));
    };
    app.access.use_unsaved(login.id, now).map_err(own_problem)?;
    let was_signed_in_again = mark(&now.tokens).map_err(own_problem)? != old;
    match answer {
        Err(failure) if !was_signed_in_again => Err(failure),
        answer => Ok((login, answer.unwrap_or(Newer::WasThere))),
    }
}

async fn answer_to_renewal_of(app: &Arc<App>, login: i64, old: &Mark) -> Renewed {
    loop {
        let Renewal { of, mut answer } = running_or_new(app, login, old);
        let answer = match answer.wait_for(Option::is_some).await {
            Ok(answer) => answer.clone(),
            Err(_) => None,
        };
        if of == *old {
            return answer.unwrap_or(Err(Failure::OwnProblem));
        }
    }
}

fn running_or_new(app: &Arc<App>, login: i64, old: &Mark) -> Renewal {
    let renewals = app.access.renewals.lock();
    let mut renewals = renewals.unwrap_or_else(PoisonError::into_inner);
    match renewals.get(&login) {
        Some(running) if running.is_waiting() => running.clone(),
        _ => {
            let (tell, answer) = watch::channel(None);
            tokio::spawn(renew_and_save(app.clone(), login, old.clone(), tell));
            let of = old.clone();
            let new = Renewal { of, answer };
            renewals.insert(login, new.clone());
            new
        }
    }
}

async fn renew_and_save(
    app: Arc<App>,
    login: i64,
    old: Mark,
    tell: watch::Sender<Option<Renewed>>,
) {
    let has_stopped = app.access.has_stopped.read().await;
    if *has_stopped {
        return;
    }
    let renewed = renew_if_still_old(&app, login, &old).await;
    let mut saved = save(&app, login).await;
    tell.send_replace(Some(renewed));
    while let Err(error) = saved {
        tracing::warn!(
            "The new access of a login can't be saved yet, so it's only in memory: {error:#}"
        );
        sleep(PAUSE_WHEN_IT_CANT_BE_SAVED).await;
        saved = save(&app, login).await;
    }
}

async fn renew_if_still_old(app: &App, id: i64, old: &Mark) -> Renewed {
    let login = app.store.saved_login(id).await.map_err(own_problem)?;
    let Some(Login {
        url,
        credential: Credential::SignIn(mut now),
        ..
    }) = login
    else {
        return Ok(Newer::WasThere);
    };
    let saved = mark(&now.tokens).map_err(own_problem)?;
    app.access.use_unsaved(id, &mut now).map_err(own_problem)?;
    if mark(&now.tokens).map_err(own_problem)? != *old {
        return Ok(Newer::WasThere);
    }
    let asks_with = mark(&(&now.client, &now.tokens)).map_err(own_problem)?;
    if let Some(failure) = app.access.refused_lately(id, &asks_with) {
        return Err(failure);
    }
    let answer = renew(&app.clients, &url, &now).await;
    let answer = answer.map_err(|wrong| match wrong {
        Wrong::NoAnswer => no_new_access_from(&now, &url),
        wrong => wrong.into(),
    });
    if let Err(failure @ (Failure::SignIn | Failure::ClientId)) = &answer {
        let refusal = Refusal {
            of: asks_with,
            at: clock::now(),
            failure: failure.clone(),
        };
        app.access.refusals().insert(id, refusal);
    }
    let access = answer?;
    let instead_of = [saved, old.clone()];
    let new = Unsaved { instead_of, access };
    app.access.unsaved().insert(id, new);
    Ok(Newer::CameFromTheServer)
}

async fn save(app: &App, login: i64) -> anyhow::Result<()> {
    loop {
        let Some(new) = app.access.unsaved().get(&login).cloned() else {
            return Ok(());
        };
        if let Some((mut sign_in, version)) = app.store.sign_in(login).await?
            && new.instead_of.contains(&mark(&sign_in.tokens)?)
        {
            new.access.clone().replaces_the_old_in(&mut sign_in);
            if !app.store.save_sign_in(login, version, &sign_in).await? {
                continue;
            }
        }
        let new = mark(&new.access.tokens)?;
        let mut unsaved = app.access.unsaved();
        if let Some(last) = unsaved.get(&login)
            && mark(&last.access.tokens)? == new
        {
            unsaved.remove(&login);
        }
        return Ok(());
    }
}

fn no_new_access_from(sign_in: &SignIn, server: &Url) -> Failure {
    if sign_in.server.token.origin() == server.origin() {
        Failure::Unreachable
    } else {
        Failure::SignInSilent
    }
}

fn own_problem(error: anyhow::Error) -> Failure {
    tracing::error!("A login's access can't be read: {error:#}");
    Failure::OwnProblem
}

impl From<Wrong> for Failure {
    fn from(wrong: Wrong) -> Self {
        match wrong {
            Wrong::NoAnswer => Self::Unreachable,
            Wrong::ClientId => Self::ClientId,
            Wrong::Ended | Wrong::Declined | Wrong::Permissions | Wrong::Forged => Self::SignIn,
            Wrong::Unusable(_) => Self::Unusable,
        }
    }
}
