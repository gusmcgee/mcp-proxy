use crate::{
    api::App,
    callers::Caller,
    calls::{NewCall, Outcome},
    clock,
    proxy::{failed_before_any_call, found_by_the_check, profile},
    signin::access::Access,
    store::{Login, Route},
    tools,
    upstream::{
        Connection, Failure, Heard, Sent, connect_for_one_call, explain_failure, learn_headers,
        never_connected, unanswered, unusable,
    },
};
use rmcp::{
    ErrorData, RoleServer,
    model::{
        CallToolRequest, CallToolRequestParams, CallToolResponse, CallToolResult,
        ClientCapabilities, ClientRequest, ElicitRequestParams, ElicitationCapability, ErrorCode,
        FormElicitationCapability, InputRequest, InputRequiredResult, InputResponses,
        ProtocolVersion, RequestMetaObject, ServerResult,
    },
    service::{PeerRequestOptions, RequestContext, ServiceError},
    transport::streamable_http_client::StreamableHttpError,
};
use std::{sync::Arc, time::Duration};
use tokio::time::sleep;

const MAX_TIMES_NOT_READY: usize = 10;
const PAUSE_WHEN_NOT_READY: Duration = Duration::from_millis(250);
const LONGEST_SILENCE: Duration = Duration::from_mins(4);
const PAUSE_BETWEEN_LOOKS: Duration = Duration::from_secs(1);

pub fn capabilities_without_an_app() -> ClientCapabilities {
    ClientCapabilities::default()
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
    if let Some(state) = request.request_state {
        let (asker, state) = without_asker(&state);
        asked_by = Some(asker);
        call.request_state = state;
    } else if call.input_responses.is_some() {
        return Err(explain(
            &route.login,
            "got an answer without the `requestState` that came with its question",
        ));
    }
    let caller: &Caller = found_by_the_check(&context)?;
    let running = app.calls.begin(NewCall {
        began_at: clock::now(),
        login_id: route.login.id,
        login: route.login.label.clone(),
        profile: profile(&context)?.to_owned(),
        caller: caller.clone(),
        tool: call.name.to_string(),
    });
    let ended = until_it_ends(app, &route, &request.name, call, asked_by, &context).await;
    running.end(match &ended {
        Ok(answer) => Outcome::of(answer),
        Err(_) if context.ct.is_cancelled() => Outcome::Stopped,
        Err(_) => Outcome::NotKnown,
    });
    ended
}

async fn until_it_ends(
    app: &Arc<App>,
    route: &Route,
    tool: &str,
    mut call: CallToolRequestParams,
    mut asked_by: Option<String>,
    context: &RequestContext<RoleServer>,
) -> Result<CallToolResponse, ErrorData> {
    let app_asks_and_calls_again = context
        .protocol_version()
        .is_some_and(|version| version >= ProtocolVersion::V_2026_07_28);
    let shows_forms = context
        .client_capabilities()
        .and_then(|capabilities| capabilities.elicitation)
        .is_some_and(|elicitation| elicitation.supports_form());

    let login = &route.login;
    let mut access = match Access::of(app, login.clone()).await {
        Ok(access) => access,
        Err(failure) => return Err(explain_failure(app, login, &failure).await),
    };
    let mut connection = None;
    let mut times_not_ready = 0;
    loop {
        if context.ct.is_cancelled() {
            return Err(explain(login, "isn't needed anymore"));
        }
        let sent = async {
            let connection = match &connection {
                Some(connection) => connection,
                None => connection.insert(connect(app, access.login(), route.wants_headers).await?),
            };
            let now = still_allowed(app, login, tool, context).await?;
            if asked_by
                .as_ref()
                .is_some_and(|before| *before != asker(&now))
            {
                return Err(asked_by_another(login).into());
            }
            send_once(app, connection, login, call.clone(), shows_forms).await
        };
        let answer = match sent.await {
            Ok(answer) => answer,
            Err(NoResult::Explained(error)) => return Err(error),
            Err(NoResult::NotDone(failure)) => {
                if let Err(failure) = access.allows_another_try(failure).await {
                    return Err(explain_failure(app, login, &failure).await);
                }
                connection = None;
                continue;
            }
        };
        access.worked();
        let mut wanted = match answer {
            CallToolResponse::InputRequired(wanted) => wanted,
            answer @ CallToolResponse::Complete(_) => return Ok(answer),
            _ => return Err(unusable(login)),
        };
        let forms = labeled_forms(&mut wanted, login)?;
        if !forms.is_empty() && !shows_forms {
            return Err(cant_show(login));
        }
        let asker = asker(access.login());
        if app_asks_and_calls_again {
            wanted.request_state = Some(with_asker(&asker, wanted.request_state));
            return Ok(wanted.into());
        }
        if forms.is_empty() {
            if times_not_ready == MAX_TIMES_NOT_READY {
                return Err(unusable(login));
            }
            times_not_ready += 1;
            sleep(PAUSE_WHEN_NOT_READY).await;
            call.input_responses = None;
        } else {
            call.input_responses = Some(ask_in_older_app(forms, login, context).await?);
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

async fn still_allowed(
    app: &Arc<App>,
    login: &Login,
    tool: &str,
    context: &RequestContext<RoleServer>,
) -> Result<Login, NoResult> {
    let lets_in = app.store.still_lets_in(found_by_the_check(context)?).await;
    if !lets_in.map_err(failed_before_any_call)? {
        let message = "This app was disconnected, so nothing was done.";
        return Err(ErrorData::internal_error(message, None).into());
    }
    let now = tools::find(app, profile(context)?, tool).await?;
    if now.login.id == login.id {
        Ok(now.login)
    } else {
        Err(Failure::Deleted.into())
    }
}

enum NoResult {
    NotDone(Failure),
    Explained(ErrorData),
}

impl From<ErrorData> for NoResult {
    fn from(error: ErrorData) -> Self {
        Self::Explained(error)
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
) -> Result<Arc<Connection>, Failure> {
    let connection = connect_for_one_call(&app.clients, login).await?;
    if wants_headers {
        learn_headers(&connection).await?;
    }
    Ok(Arc::new(connection))
}

async fn send_once(
    app: &Arc<App>,
    connection: &Arc<Connection>,
    login: &Login,
    call: CallToolRequestParams,
    shows_forms: bool,
) -> Result<CallToolResponse, NoResult> {
    let mut can = capabilities_without_an_app();
    if shows_forms {
        let forms = ElicitationCapability::new().with_form(FormElicitationCapability::default());
        can.elicitation = Some(forms);
    }
    let mut about_the_app = RequestMetaObject::new();
    about_the_app.set_client_capabilities(can);
    let options = PeerRequestOptions::no_options().with_meta(about_the_app);
    let request = ClientRequest::CallToolRequest(CallToolRequest::new(call));
    let answer = match connection.send(request, options).await {
        Ok(mut sent) => match answer_before_silence(&mut sent).await {
            Some(answer) => answer,
            None => {
                sent.cancel_in_the_background(connection.clone(), "four minutes of silence");
                tools::see_if_the_server_answers(app, login.clone());
                return Err(said_nothing(login).into());
            }
        },
        Err(error) => Err(error),
    };
    if answer.is_ok() {
        app.report_working_call(login).await;
    }
    let error = match answer {
        Ok(ServerResult::CallToolResult(result)) => return Ok(result.into()),
        Ok(ServerResult::InputRequiredResult(wanted)) => return Ok(wanted.into()),
        // rmcp reads a tool's result that has no `content` as one of these.
        Ok(ServerResult::EmptyResult(_) | ServerResult::TaskAckResult(_)) => {
            return Ok(CallToolResult::success(Vec::new()).into());
        }
        Ok(ServerResult::CreateTaskResult(_)) => unusable(login),
        Err(ServiceError::McpError(error))
            if error.code == ErrorCode::MISSING_REQUIRED_CLIENT_CAPABILITY =>
        {
            if needs_no_question(&error) {
                needs_more_than_forms(login)
            } else if shows_forms {
                not_a_form(login)
            } else {
                cant_show(login)
            }
        }
        Err(ServiceError::McpError(error)) if is_from_rmcp(&error) => lost_the_connection(login),
        Err(ServiceError::McpError(error)) => error,
        Err(ServiceError::TransportSend(error)) if never_connected(&error) => {
            return Err(NoResult::NotDone(error.into()));
        }
        Ok(_) => unanswered(app, login, &Failure::Unusable).await,
        Err(error) => match error.into() {
            refused @ (Failure::SignIn | Failure::Forbidden | Failure::NeedsMoreAccess { .. }) => {
                return Err(NoResult::NotDone(refused));
            }
            failure => unanswered(app, login, &failure).await,
        },
    };
    Err(NoResult::Explained(error))
}

// rmcp answers a call in the server's name when the server has forgotten its session.
fn is_from_rmcp(error: &ErrorData) -> bool {
    let session_expired = StreamableHttpError::<reqwest::Error>::SessionExpired;
    error.code == ErrorCode::INTERNAL_ERROR && error.message == session_expired.to_string()
}

async fn answer_before_silence(sent: &mut Sent) -> Option<Result<ServerResult, ServiceError>> {
    let mut last_sign = clock::running();
    loop {
        tokio::select! {
            biased;
            answer = &mut sent.request.rx => {
                return Some(answer.unwrap_or(Err(ServiceError::TransportClosed)));
            }
            Some(Heard::Progress(_)) = sent.heard.recv() => last_sign = clock::running(),
            () = sleep(PAUSE_BETWEEN_LOOKS) => {
                if clock::running().saturating_sub(last_sign) >= LONGEST_SILENCE {
                    return None;
                }
            }
        }
    }
}

fn labeled_forms(
    wanted: &mut InputRequiredResult,
    login: &Login,
) -> Result<Vec<(String, ElicitRequestParams)>, ErrorData> {
    let questions = wanted.input_requests.iter_mut().flatten();
    questions
        .map(|(name, question)| match question {
            InputRequest::Elicitation(question) => match &mut question.params {
                ElicitRequestParams::FormElicitationParams { message, .. } => {
                    *message = format!("[{}] {message}", login.label);
                    Ok((name.clone(), question.params.clone()))
                }
                _ => Err(not_a_form(login)),
            },
            _ => Err(not_a_form(login)),
        })
        .collect()
}

async fn ask_in_older_app(
    forms: Vec<(String, ElicitRequestParams)>,
    login: &Login,
    context: &RequestContext<RoleServer>,
) -> Result<InputResponses, ErrorData> {
    let mut answers = InputResponses::new();
    for (name, form) in forms {
        let answer = tokio::select! {
            biased;
            () = context.ct.cancelled() => return Err(nobody_answered(login)),
            answer = context.peer.create_elicitation(form) => answer,
        };
        let answer = answer
            .ok()
            .and_then(|answer| serde_json::to_value(answer).ok())
            .ok_or_else(|| nobody_answered(login))?;
        answers.insert(name, answer);
    }
    Ok(answers)
}

fn nobody_answered(login: &Login) -> ErrorData {
    explain(login, "asked a question that nobody answered")
}

fn needs_no_question(error: &ErrorData) -> bool {
    let needed = error
        .data
        .as_ref()
        .and_then(|data| data.get("requiredCapabilities"));
    needed.is_some_and(|needed| needed.get("elicitation").is_none())
}

fn needs_more_than_forms(login: &Login) -> ErrorData {
    explain(
        login,
        "needs an app that can do more than show forms, such as run tools as tasks. The proxy only passes on forms",
    )
}

fn cant_show(login: &Login) -> ErrorData {
    explain(login, "asked a question, but this app can't show any")
}

fn not_a_form(login: &Login) -> ErrorData {
    explain(
        login,
        "asked for something that isn't a form. The proxy only passes on forms",
    )
}

fn asked_by_another(login: &Login) -> ErrorData {
    explain_and_advise(
        login,
        "was changed or replaced after it asked",
        " Call the tool again.",
    )
}

fn lost_the_connection(login: &Login) -> ErrorData {
    let message = format!(
        "The login {:?} lost the connection to its server before the answer came, \
         so it isn't known whether the call went through. Check that before you try again.",
        login.label
    );
    tracing::warn!("{message}");
    ErrorData::internal_error(message, None)
}

fn said_nothing(login: &Login) -> ErrorData {
    let message = format!(
        "The login {:?} said nothing for four minutes, so it isn't known whether the call went through. \
         Check that before you try again.",
        login.label
    );
    tracing::warn!("{message}");
    ErrorData::internal_error(message, None)
}

fn explain(login: &Login, what: &str) -> ErrorData {
    explain_and_advise(login, what, "")
}

fn explain_and_advise(login: &Login, what: &str, advice: &str) -> ErrorData {
    let message = format!(
        "The login {:?} {what}, so nothing was done.{advice}",
        login.label
    );
    tracing::warn!("{message}");
    ErrorData::internal_error(message, None)
}
