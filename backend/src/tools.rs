use crate::{
    api::App,
    clock,
    proxy::failed_before_any_call,
    signin::access::Access,
    store::{Found, Login, LoginProblem, Reason, Route},
    upstream::{self, Failure, PATIENCE, explain_failure},
};
use futures_util::{
    FutureExt,
    future::{BoxFuture, Shared, join_all},
};
use rmcp::{ErrorData, model::Tool};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
};
use time::{Duration, OffsetDateTime};
use tokio::{task::JoinHandle, time::timeout};

const A_LIST_IS_OLD_AFTER: Duration = Duration::minutes(1);

type Answer = Shared<BoxFuture<'static, Result<(), ErrorData>>>;

#[derive(Default)]
pub struct ToolLists(Mutex<HashMap<i64, Reading>>);

#[derive(Default)]
struct Reading {
    an_app_has_waited: bool,
    last: Option<Question>,
}

struct Question {
    asked_at: OffsetDateTime,
    task: JoinHandle<Result<(), ErrorData>>,
    answer: Answer,
}

impl Question {
    fn ask(app: &Arc<App>, login: Login) -> Self {
        let answer = read_and_save(app.clone(), login).boxed().shared();
        Self {
            asked_at: clock::now(),
            task: tokio::spawn(answer.clone()),
            answer,
        }
    }

    fn is_waiting(&self) -> bool {
        !self.task.is_finished()
    }

    fn has_worked(&self) -> bool {
        matches!(self.answer.peek(), Some(Ok(())))
    }
}

impl ToolLists {
    fn with<T>(&self, login: i64, change: impl FnOnce(&mut Reading) -> T) -> T {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        change(all.entry(login).or_default())
    }

    fn an_app_waits_for_the_first_time(&self, login: i64) -> bool {
        self.with(login, |reading| {
            !std::mem::replace(&mut reading.an_app_has_waited, true)
        })
    }
}

fn first_list(app: &Arc<App>, login: Login) -> Answer {
    app.lists.with(login.id, |reading| match &reading.last {
        Some(last) if last.is_waiting() || last.has_worked() => last.answer.clone(),
        _ => {
            let question = Question::ask(app, login);
            reading.last.insert(question).answer.clone()
        }
    })
}

fn read_in_the_background(app: &Arc<App>, login: Login) {
    read_unless(app, login, |last| {
        last.is_waiting() || (clock::now() - last.asked_at).abs() <= A_LIST_IS_OLD_AFTER
    });
}

pub fn see_if_the_server_answers(app: &Arc<App>, login: Login) {
    read_unless(app, login, Question::is_waiting);
}

fn read_unless(app: &Arc<App>, login: Login, is_enough: impl FnOnce(&Question) -> bool) {
    app.lists.with(login.id, |reading| {
        if !reading.last.as_ref().is_some_and(is_enough) {
            reading.last = Some(Question::ask(app, login));
        }
    });
}

async fn read_and_save(app: Arc<App>, login: Login) -> Result<(), ErrorData> {
    let list = async {
        let mut access = Access::of(&app, login.clone()).await?;
        loop {
            let Login {
                url, credential, ..
            } = access.login();
            match upstream::tools(&app.clients, url, credential, login.speaks).await {
                Ok(found) => return Ok(found),
                Err(failure) => access.allows_another_try(failure).await?,
            }
        }
    };
    let (tools, speaks) = match list.await {
        Ok(found) => found,
        Err(failure) => {
            if let Failure::NeedsMoreAccess { .. } = failure {
                let (problem, reason) = (LoginProblem::OldList, Reason::ListNeedsAccess);
                app.report_problem(&login, problem, Some(reason)).await;
            }
            return Err(explain_failure(&app, &login, &failure).await);
        }
    };
    let saved = app
        .store
        .save_tools(login.id, login.access_version, &tools, speaks)
        .await;
    saved.map_err(failed_before_any_call)
}

async fn logins_with_an_old_list(app: &App, profile: Option<&str>) -> anyhow::Result<Vec<Login>> {
    let now = clock::now();
    app.store
        .logins_not_listed_between(profile, now - A_LIST_IS_OLD_AFTER, now)
        .await
}

pub async fn refresh_old_lists(app: &Arc<App>) -> anyhow::Result<()> {
    for login in logins_with_an_old_list(app, None).await? {
        read_in_the_background(app, login);
    }
    Ok(())
}

pub async fn offered(app: &Arc<App>, profile: &str) -> anyhow::Result<Vec<Tool>> {
    let mut first_lists = Vec::new();
    for login in logins_with_an_old_list(app, Some(profile)).await? {
        if !login.tools_read && app.lists.an_app_waits_for_the_first_time(login.id) {
            first_lists.push(first_list(app, login));
        } else {
            read_in_the_background(app, login);
        }
    }
    let in_time = timeout(PATIENCE, join_all(first_lists)).await;
    if in_time.is_err() {
        tracing::info!(
            "A list of tools goes out without the ones of a server that is still silent."
        );
    }
    app.store.offered(profile).await
}

pub async fn find(app: &Arc<App>, profile: &str, name: &str) -> Result<Route, ErrorData> {
    let find = async || {
        let found = app.store.find(profile, name).await;
        found.map_err(failed_before_any_call)
    };
    if let Found::Route(route) = find().await? {
        return Ok(*route);
    }
    let logins = app.store.logins(profile).await;
    let may_have_it_but_gave_no_list = logins
        .map_err(failed_before_any_call)?
        .into_iter()
        .filter(|login| !login.tools_read && own_name(&login.label, name).is_some());
    let lists = join_all(may_have_it_but_gave_no_list.map(|login| first_list(app, login))).await;
    let message = match find().await? {
        Found::Route(route) => return Ok(*route),
        Found::Off { login } => format!(
            "The tool {:?} of the login {login:?} is switched off in this profile. \
             It can be switched on in the dashboard, at {}.",
            own_name(&login, name).unwrap_or(name),
            app.addresses.dashboard
        ),
        Found::Unknown => lists.iter().filter_map(|list| list.as_ref().err()).fold(
            format!("No single login has a tool called {name:?}."),
            |message, failure| format!("{message} {}", failure.message),
        ),
    };
    Err(ErrorData::invalid_params(message, None))
}

fn own_name<'a>(label: &str, name: &'a str) -> Option<&'a str> {
    name.strip_prefix(label)?.strip_prefix("__")
}
