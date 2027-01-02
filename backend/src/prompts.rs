use crate::{
    api::App,
    callers::Caller,
    calls::{Answers, Failed, NewCall, Outcome, Reason},
    clock,
    proxy::{failed_before_any_call, found_by_the_check, profile},
    sessions::SESSION,
    signin::access::Access,
    store::{Login, Route},
    tools,
    upstream::{
        Connection, Failure, GOT_AN_ERROR, Heard, LOST_THE_CONNECTION, Sent, Speaks,
        connect as connect_to_server, explain_failure, learn_headers, never_connected, unanswered,
        unusable,
    },
};
use axum::http::request::Parts;
use futures_util::future::{BoxFuture, FutureExt, pending};
use rmcp::{
    ErrorData, RoleServer,
    model::{
        CallToolRequest, CallToolRequestParams, CallToolResponse, CallToolResult,
        ClientCapabilities, ClientRequest, ElicitRequestParams, ElicitationCapability, ErrorCode,
        FormElicitationCapability, InputRequest, InputRequiredResult, InputResponses,
        ProgressNotificationParam, ProtocolVersion, RequestMetaObject, ServerResult,
    },
    service::{PeerRequestOptions, RequestContext, ServiceError},
    transport::streamable_http_client::StreamableHttpError,
};
use std::{sync::Arc, time::Duration};
use tokio::time::{sleep, timeout};

mod old_servers;
use old_servers::AsksForServer;

const MAX_TIMES_NOT_READY: usize = 10;
const PAUSE_WHEN_NOT_READY: Duration = Duration::from_millis(250);
const LONGEST_SILENCE: Duration = Duration::from_mins(4);
const LONGEST_WAIT_FOR_THE_APP: Duration = Duration::from_secs(1);
const LONGEST_WAIT_FOR_YOUR_ANSWER: Duration = Duration::from_mins(2);
const PAUSE_BETWEEN_LOOKS: Duration = Duration::from_secs(1);
const AN_ANSWER_ARRIVED: char = '+';

pub fn capabilities(shows_forms: bool) -> ClientCapabilities {
    let mut can = ClientCapabilities::default();
    if shows_forms {
        let forms = ElicitationCapability::new().with_form(FormElicitationCapability::default());
        can.elicitation = Some(forms);
    }
    can
}

pub async fn call(
    app: &Arc<App>,
    route: Route,
    request: CallToolRequestParams,
    context: RequestContext<RoleServer>,
) -> Result<CallToolResponse, ErrorData> {
    let mut call = CallToolRequestParams::new(route.name_on_server.clone());
    call.arguments = request.arguments;
    call.input_responses = request.input_responses;
    let mut asked_by = None;
    let mut answers = Answers::default();
    if let Some(state) = request.request_state {
        let (asker, state) = without_asker(&state);
        answers.one_arrived = asker.ends_with(AN_ANSWER_ARRIVED);
        asked_by = Some(asker.trim_end_matches(AN_ANSWER_ARRIVED).to_owned());
        call.request_state = state;
    } else if call.input_responses.is_some() {
        let what = "got an answer without the `requestState` that came with its question";
        return Err(explain(&route.login, what, answers));
    }
    answers.one_waits = call.input_responses.is_some();
    let caller: &Caller = found_by_the_check(&context)?;
    let running = app.calls.begin(NewCall {
        began_at: clock::now(),
        login_id: route.login.id,
        login: route.login.label.clone(),
        profile: profile(&context)?.to_owned(),
        caller: caller.clone(),
        tool: call.name.to_string(),
    });
    let next = ToSend {
        call,
        asked_by,
        answers,
    };
    let ended = until_it_ends(app, &route, &request.name, next, &context).await;
    running.end(match &ended {
        Ok(answer) => Outcome::of(answer),
        Err(failed) => failed.outcome,
    });
    ended.map_err(|failed| failed.told)
}

struct ToSend {
    call: CallToolRequestParams,
    asked_by: Option<String>,
    answers: Answers,
}

async fn until_it_ends(
    app: &Arc<App>,
    route: &Route,
    tool: &str,
    next: ToSend,
    context: &RequestContext<RoleServer>,
) -> Result<CallToolResponse, Failed> {
    let ToSend {
        mut call,
        mut asked_by,
        mut answers,
    } = next;
    let app_asks_and_calls_again = is_new(context);
    let shows_forms = context
        .client_capabilities()
        .and_then(|capabilities| capabilities.elicitation)
        .is_some_and(|elicitation| elicitation.supports_form());

    let login = &route.login;
    let mut access = match Access::of(app, login.clone()).await {
        Ok(access) => access,
        Err(failure) => return Err(not_done(app, login, &failure, answers).await),
    };
    let mut for_app = ForApp {
        context,
        shows_forms,
        furthest_progress: f64::NEG_INFINITY,
        unread_progress: None,
    };
    let mut connection = None;
    let mut times_not_ready = 0;
    loop {
        let sent = async {
            let connection = match &connection {
                Some(connection) => connection,
                None => connection.insert(
                    connect(
                        app,
                        access.login(),
                        route.wants_headers,
                        context,
                        for_app.shows_forms,
                    )
                    .await?,
                ),
            };
            let now = still_allowed(app, login, tool, context, answers).await?;
            if asked_by
                .as_ref()
                .is_some_and(|before| *before != asker(&now))
            {
                return Err(asked_by_another(login, answers).into());
            }
            if context.ct.is_cancelled() {
                let told = explain(login, "isn't needed anymore", answers);
                let outcome = Outcome::Stopped;
                return Err(Failed { told, outcome }.into());
            }
            let asks = AsksForServer {
                app,
                connection,
                login,
                asker: &asker(access.login()),
                context,
            };
            send_once(call.clone(), &asks, tool, &mut for_app, answers).await
        };
        let answer = match sent.await {
            Ok(answer) => answer,
            Err(NoResult::Failed(failed)) => return Err(failed),
            Err(NoResult::NotDone(failure)) => {
                if let Err(failure) = access.allows_another_try(failure).await {
                    return Err(not_done(app, login, &failure, answers).await);
                }
                connection = None;
                continue;
            }
        };
        access.worked();
        answers = answers.after_sending();
        let mut wanted = match answer {
            CallToolResponse::InputRequired(wanted) => wanted,
            answer @ CallToolResponse::Complete(_) => return Ok(answer),
            _ => return Err(unusable(login, answers)),
        };
        let forms = labeled_forms(&mut wanted, login, answers)?;
        if !forms.is_empty() && !shows_forms {
            return Err(cant_show(login, answers));
        }
        let mut asker = asker(access.login());
        if app_asks_and_calls_again {
            if answers.one_arrived {
                asker.push(AN_ANSWER_ARRIVED);
            }
            wanted.request_state = Some(with_asker(&asker, wanted.request_state));
            return Ok(wanted.into());
        }
        if forms.is_empty() {
            if times_not_ready == MAX_TIMES_NOT_READY {
                return Err(unusable(login, answers));
            }
            times_not_ready += 1;
            sleep(PAUSE_WHEN_NOT_READY).await;
            call.input_responses = None;
        } else {
            call.input_responses = Some(ask_in_older_app(forms, login, context, answers).await?);
            answers.one_waits = true;
        }
        call.request_state = wanted.request_state;
        asked_by = Some(asker);
    }
}

fn asker(login: &Login) -> String {
    format!("{}-{}", login.id, login.access_version)
}

fn with_asker(asker: &str, state: Option<String>) -> String {
    match state {
        Some(state) => format!("{asker}.{state}"),
        None => asker.to_owned(),
    }
}

fn without_asker(state: &str) -> (String, Option<String>) {
    match state.split_once('.') {
        Some((asker, state)) => (asker.to_owned(), Some(state.to_owned())),
        None => (state.to_owned(), None),
    }
}

async fn not_done(app: &App, login: &Login, failure: &Failure, answers: Answers) -> Failed {
    Failed {
        told: explain_failure(app, login, failure, answers).await,
        outcome: answers.outcome(failure.reason_for_no_call()),
    }
}

async fn still_allowed(
    app: &Arc<App>,
    login: &Login,
    tool: &str,
    context: &RequestContext<RoleServer>,
    answers: Answers,
) -> Result<Login, NoResult> {
    let own_problem = |_logged: ErrorData| Failed {
        told: ErrorData::internal_error(answers.own_problem(), None),
        outcome: answers.outcome(Reason::OwnProblem),
    };
    let not_allowed = |told| Failed {
        told,
        outcome: answers.outcome(Reason::NotAllowedAnymore),
    };
    let caller = found_by_the_check(context).map_err(own_problem)?;
    let lets_in = app.store.still_lets_in(caller).await;
    let lets_in = lets_in.map_err(failed_before_any_call);
    if !lets_in.map_err(own_problem)? {
        let message = format!("This app was disconnected, so {}", answers.effect());
        return Err(not_allowed(ErrorData::internal_error(message, None)).into());
    }
    let profile = profile(context).map_err(own_problem)?;
    let found = tools::find(app, profile, tool).await;
    let now = found.map_err(|mut error| {
        if error.code == ErrorCode::INVALID_PARAMS {
            error.message = format!("{}{}", error.message, answers.also()).into();
            not_allowed(error)
        } else {
            own_problem(error)
        }
    })?;
    if now.login.id == login.id {
        Ok(now.login)
    } else {
        Err(Failure::Deleted.into())
    }
}

enum NoResult {
    NotDone(Failure),
    Failed(Failed),
}

impl From<Failed> for NoResult {
    fn from(failed: Failed) -> Self {
        Self::Failed(failed)
    }
}

impl From<Failure> for NoResult {
    fn from(failure: Failure) -> Self {
        Self::NotDone(failure)
    }
}

async fn connect(
    app: &App,
    login: &Login,
    wants_headers: bool,
    context: &RequestContext<RoleServer>,
    shows_forms: bool,
) -> Result<Arc<Connection>, Failure> {
    let connection = match app_session(context) {
        Some(session) if login.speaks == Some(Speaks::Old) => {
            let kept = app.kept.get(&app.clients, session, login, shows_forms);
            kept.await?
        }
        _ => Arc::new(connect_to_server(&app.clients, login, false).await?),
    };
    if wants_headers {
        learn_headers(&connection).await?;
    }
    Ok(connection)
}

fn is_new(context: &RequestContext<RoleServer>) -> bool {
    let version = context.protocol_version();
    version.is_some_and(|version| version >= ProtocolVersion::V_2026_07_28)
}

fn app_session(context: &RequestContext<RoleServer>) -> Option<&str> {
    if is_new(context) {
        return None;
    }
    let parts = context.extensions.get::<Parts>()?;
    parts.headers.get(SESSION)?.to_str().ok()
}

async fn send_once(
    call: CallToolRequestParams,
    asks: &AsksForServer<'_>,
    tool: &str,
    for_app: &mut ForApp<'_>,
    answers: Answers,
) -> Result<CallToolResponse, NoResult> {
    let (app, connection, login) = (asks.app, asks.connection, asks.login);
    let mut about_the_app = RequestMetaObject::new();
    about_the_app.set_client_capabilities(capabilities(for_app.shows_forms));
    let options = PeerRequestOptions::no_options().with_meta(about_the_app);
    let request = ClientRequest::CallToolRequest(CallToolRequest::new(call));
    let mut named_no_request = false;
    let answer = match connection.send(tool, request, options).await {
        Ok(mut sent) => match wait_for_the_answer(&mut sent, for_app, asks).await {
            Ok(Err(_)) if sent.answer_was_too_large() => return Err(too_large(login).into()),
            Ok(answer) => {
                named_no_request = sent.answer_named_no_request();
                answer
            }
            Err(GaveUp::Silence) => {
                sent.cancel_in_the_background(connection.clone(), "four minutes of silence");
                tools::see_if_the_server_answers(app, login.clone());
                let what = "said nothing for four minutes";
                return Err(no_answer(login, what, Reason::Silent).into());
            }
            Err(GaveUp::Cancelled) => {
                sent.cancel_in_the_background(connection.clone(), "the app cancelled the call");
                return Err(was_cancelled(login).into());
            }
        },
        Err(error) => Err(error),
    };
    if answer.is_ok() {
        app.report_working_call(login).await;
    }
    let answers = answers.after_sending();
    Err(NoResult::Failed(match answer {
        Ok(ServerResult::CallToolResult(result)) => return Ok(result.into()),
        Ok(ServerResult::InputRequiredResult(wanted)) => return Ok(wanted.into()),
        // rmcp reads a tool's result that has no `content` as one of these.
        Ok(ServerResult::EmptyResult(_) | ServerResult::TaskAckResult(_)) => {
            return Ok(CallToolResult::success(Vec::new()).into());
        }
        Ok(ServerResult::CreateTaskResult(_)) => unusable(login, answers),
        Err(ServiceError::McpError(error))
            if error.code == ErrorCode::MISSING_REQUIRED_CLIENT_CAPABILITY =>
        {
            if needs_no_question(&error) {
                needs_more_than_forms(login, answers)
            } else if for_app.shows_forms {
                not_a_form(login, answers)
            } else {
                cant_show(login, answers)
            }
        }
        Err(ServiceError::McpError(error)) if is_from_rmcp(&error) => {
            no_answer(login, LOST_THE_CONNECTION, Reason::CutOff)
        }
        Err(ServiceError::McpError(error)) if named_no_request => {
            let mut failed = match Failure::from(error.clone()) {
                down @ Failure::ServerError(_) => unanswered(app, login, &down).await,
                _ => no_answer(login, GOT_AN_ERROR, Reason::ServerError),
            };
            failed.told.message =
                format!("{} The server said: {}", failed.told.message, error.message).into();
            failed
        }
        Err(ServiceError::McpError(error)) => Failed {
            told: error,
            outcome: Outcome::ToolError,
        },
        Err(ServiceError::TransportSend(error)) if never_connected(&error) => {
            return Err(NoResult::NotDone(error.into()));
        }
        Ok(_) => unanswered(app, login, &Failure::Unusable).await,
        Err(error) => match error.into() {
            refused @ (Failure::SignIn
            | Failure::Forbidden
            | Failure::NeedsMoreAccess { .. }
            | Failure::Refused) => {
                return Err(NoResult::NotDone(refused));
            }
            failure => unanswered(app, login, &failure).await,
        },
    }))
}

// rmcp answers a call in the server's name when the server has forgotten its session.
fn is_from_rmcp(error: &ErrorData) -> bool {
    let session_expired = StreamableHttpError::<reqwest::Error>::SessionExpired;
    error.code == ErrorCode::INTERNAL_ERROR && error.message == session_expired.to_string()
}

struct OpenQuestion<'a> {
    names_its_call: bool,
    asking: BoxFuture<'a, ()>,
}

async fn its_end(question: &mut Option<OpenQuestion<'_>>) {
    match question {
        Some(question) => question.asking.as_mut().await,
        None => pending().await,
    }
}

fn is_from_the_server(answer: &Answer) -> bool {
    match answer {
        Err(ServiceError::McpError(error)) => !is_from_rmcp(error),
        answer => answer.is_ok(),
    }
}

struct ForApp<'a> {
    context: &'a RequestContext<RoleServer>,
    shows_forms: bool,
    furthest_progress: f64,
    unread_progress: Option<BoxFuture<'a, Result<(), ServiceError>>>,
}

enum GaveUp {
    Silence,
    Cancelled,
}

type Answer = Result<ServerResult, ServiceError>;

async fn wait_for_the_answer(
    sent: &mut Sent,
    for_app: &mut ForApp<'_>,
    asks: &AsksForServer<'_>,
) -> Result<Answer, GaveUp> {
    let mut last_sign = clock::running();
    let mut open_question: Option<OpenQuestion> = None;
    let mut held_back = None;
    loop {
        if let Some((answer, since)) = held_back.take() {
            let waited = clock::running().saturating_sub(since);
            if open_question.is_none() || waited >= LONGEST_WAIT_FOR_YOUR_ANSWER {
                return Ok(answer);
            }
            held_back = Some((answer, since));
        }
        tokio::select! {
            biased;
            () = for_app.context.ct.cancelled() => return Err(GaveUp::Cancelled),
            Some(Heard::Progress(progress)) = sent.heard.recv() => {
                last_sign = clock::running();
                for_app.pass_on(progress).await;
            }
            () = its_end(&mut open_question) => {
                open_question = None;
            }
            answer = &mut sent.request.rx, if held_back.is_none() => {
                let answer = answer.unwrap_or(Err(ServiceError::TransportClosed));
                let question = open_question.as_ref();
                let of_another = question.is_some_and(|question| !question.names_its_call);
                if of_another && is_from_the_server(&answer) {
                    held_back = Some((answer, clock::running()));
                } else {
                    return Ok(answer);
                }
            }
            Some(question) = sent.questions.recv(), if open_question.is_none() => {
                open_question = Some(OpenQuestion {
                    names_its_call: question.names_its_call,
                    asking: Box::pin(asks.ask(question)),
                });
            }
            Ok(()) = sent.open_questions.changed() => last_sign = clock::running(),
            () = sleep(PAUSE_BETWEEN_LOOKS) => {
                if *sent.open_questions.borrow() > 0 {
                    last_sign = clock::running();
                }
                if clock::running().saturating_sub(last_sign) >= LONGEST_SILENCE {
                    return Err(GaveUp::Silence);
                }
            }
        }
    }
}

impl ForApp<'_> {
    async fn pass_on(&mut self, mut progress: ProgressNotificationParam) {
        let Some(token) = self.context.meta.get_progress_token() else {
            return;
        };
        // rmcp can hand messages over out of order.
        if progress.progress <= self.furthest_progress {
            return;
        }
        if let Some(unread) = &mut self.unread_progress
            && unread.now_or_never().is_none()
        {
            return;
        }
        self.furthest_progress = progress.progress;
        progress.progress_token = token;
        let mut passing_on = self.context.peer.notify_progress(progress).boxed();
        let passed_on = timeout(LONGEST_WAIT_FOR_THE_APP, &mut passing_on).await;
        self.unread_progress = passed_on.is_err().then_some(passing_on);
        if self.unread_progress.is_some() {
            tracing::info!("An app doesn't read the progress of its call, so it can miss some.");
        }
    }
}

fn labeled_forms(
    wanted: &mut InputRequiredResult,
    login: &Login,
    answers: Answers,
) -> Result<Vec<(String, ElicitRequestParams)>, Failed> {
    let questions = wanted.input_requests.iter_mut().flatten();
    questions
        .map(|(name, question)| match question {
            InputRequest::Elicitation(question) => match &mut question.params {
                form @ ElicitRequestParams::FormElicitationParams { .. } => {
                    label(form, login);
                    Ok((name.clone(), form.clone()))
                }
                _ => Err(not_a_form(login, answers)),
            },
            _ => Err(not_a_form(login, answers)),
        })
        .collect()
}

fn label(form: &mut ElicitRequestParams, login: &Login) {
    if let ElicitRequestParams::FormElicitationParams { message, .. } = form {
        *message = labeled(message, login);
    }
}

fn labeled(message: &str, login: &Login) -> String {
    format!("[{}] {message}", login.label)
}

async fn ask_in_older_app(
    forms: Vec<(String, ElicitRequestParams)>,
    login: &Login,
    context: &RequestContext<RoleServer>,
    answers: Answers,
) -> Result<InputResponses, Failed> {
    let mut given = InputResponses::new();
    for (name, form) in forms {
        let answer = tokio::select! {
            biased;
            () = context.ct.cancelled() => return Err(Failed {
                outcome: Outcome::Stopped,
                ..nobody_answered(login, answers)
            }),
            answer = context.peer.create_elicitation(form) => answer,
        };
        let answer = answer
            .ok()
            .and_then(|answer| serde_json::to_value(answer).ok())
            .ok_or_else(|| nobody_answered(login, answers))?;
        given.insert(name, answer);
    }
    Ok(given)
}

fn nobody_answered(login: &Login, answers: Answers) -> Failed {
    let what = "asked a question that nobody answered";
    failed(login, what, Reason::NobodyAnswered, answers)
}

fn needs_no_question(error: &ErrorData) -> bool {
    let needed = error
        .data
        .as_ref()
        .and_then(|data| data.get("requiredCapabilities"));
    needed.is_some_and(|needed| needed.get("elicitation").is_none())
}

fn needs_more_than_forms(login: &Login, answers: Answers) -> Failed {
    let what = "needs an app that can do more than show forms, such as run tools as tasks. The proxy only passes on forms";
    failed(login, what, Reason::NotSupported, answers)
}

fn cant_show(login: &Login, answers: Answers) -> Failed {
    let what = "asked a question, but this app can't show any";
    failed(login, what, Reason::CantShow, answers)
}

fn not_a_form(login: &Login, answers: Answers) -> Failed {
    let what = "asked for something that isn't a form. The proxy only passes on forms";
    failed(login, what, Reason::NotSupported, answers)
}

fn asked_by_another(login: &Login, answers: Answers) -> Failed {
    let what = "was changed or replaced after it asked";
    let mut failed = failed(login, what, Reason::NotAllowedAnymore, answers);
    if !answers.one_arrived {
        failed.told.message = format!("{} Call the tool again.", failed.told.message).into();
    }
    failed
}

fn was_cancelled(login: &Login) -> Failed {
    let message = format!(
        "The call to the login {:?} was cancelled, so it isn't known whether it went through.",
        login.label
    );
    Failed {
        told: ErrorData::internal_error(message, None),
        outcome: Outcome::Stopped,
    }
}

fn no_answer(login: &Login, what: &str, reason: Reason) -> Failed {
    let message = format!(
        "The login {:?} {what}, so it isn't known whether the call went through. \
         Check that before you try again.",
        login.label
    );
    not_known(message, reason)
}

fn too_large(login: &Login) -> Failed {
    let message = format!(
        "The server of the login {:?} sent an answer that is too big. It can have up to 16 MB. \
         The call may have gone through, so check that before you try again.",
        login.label
    );
    not_known(message, Reason::TooLarge)
}

fn not_known(message: String, reason: Reason) -> Failed {
    tracing::warn!("{message}");
    Failed {
        told: ErrorData::internal_error(message, None),
        outcome: Outcome::NotKnown(reason),
    }
}

fn failed(login: &Login, what: &str, reason: Reason, answers: Answers) -> Failed {
    Failed {
        told: explain(login, what, answers),
        outcome: answers.outcome(reason),
    }
}

fn explain(login: &Login, what: &str, answers: Answers) -> ErrorData {
    let message = format!(
        "The login {:?} {what}, so {}",
        login.label,
        answers.effect()
    );
    tracing::warn!("{message}");
    ErrorData::internal_error(message, None)
}
