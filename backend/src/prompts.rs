//! A call to a server's tool, with everything that the server wants to know before it answers.
//!
//! The person answers in the app that made the call. The proxy never answers for them.

use crate::{
    store::Login,
    upstream::{
        Connection, connect, explain_failure, failed, learn_headers, never_connected, unanswered,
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
};
use std::time::Duration;
use tokio::time::sleep;

/// How often a server may say that it isn't ready yet.
const MAX_WAITS: usize = 10;
const WAIT: Duration = Duration::from_millis(250);

/// What the proxy tells a server that it can do for it, on every connection.
///
/// Whether someone can answer a question depends on the app, so each call says that itself.
pub fn capabilities() -> ClientCapabilities {
    ClientCapabilities::default()
}

/// Calls the tool that `Store::find` found for an app's request.
pub async fn call(
    client: &reqwest::Client,
    (login, tool, wants_headers): (Login, String, bool),
    request: CallToolRequestParams,
    context: RequestContext<RoleServer>,
) -> Result<CallToolResponse, ErrorData> {
    let mut call = CallToolRequestParams::new(tool);
    call.arguments = request.arguments;
    // An app on the newest version calls again with these, and nothing is kept until then.
    call.input_responses = request.input_responses;
    call.request_state = request.request_state;
    let asks_itself = context
        .protocol_version()
        .is_some_and(|version| version >= ProtocolVersion::V_2026_07_28);
    let shows_forms = context
        .client_capabilities()
        .and_then(|capabilities| capabilities.elicitation)
        .is_some_and(|elicitation| elicitation.supports_form());

    let login = &login;
    let connection = connect(client, login).await?;
    if wants_headers {
        learn_headers(&connection, login).await?;
    }
    let mut waits = 0;
    loop {
        let mut wanted = match send(&connection, login, call.clone(), shows_forms).await? {
            CallToolResponse::InputRequired(wanted) => wanted,
            answer @ CallToolResponse::Complete(_) => return Ok(answer),
            _ => return Err(failed(login)),
        };
        let forms = forms(&mut wanted, login)?;
        if !forms.is_empty() && !shows_forms {
            return Err(cant_show(login));
        }
        if asks_itself {
            return Ok(wanted.into());
        }
        if forms.is_empty() {
            if waits == MAX_WAITS {
                return Err(failed(login));
            }
            waits += 1;
            sleep(WAIT).await;
            call.input_responses = None;
        } else {
            call.input_responses = Some(ask(forms, login, &context).await?);
        }
        call.request_state = wanted.request_state;
    }
}

/// Calls the server once.
async fn send(
    connection: &Connection,
    login: &Login,
    call: CallToolRequestParams,
    shows_forms: bool,
) -> Result<CallToolResponse, ErrorData> {
    let mut can = capabilities();
    if shows_forms {
        let forms = ElicitationCapability::new().with_form(FormElicitationCapability::default());
        can.elicitation = Some(forms);
    }
    let mut about_the_app = RequestMetaObject::new();
    about_the_app.set_client_capabilities(can);
    let options = PeerRequestOptions::no_options().with_meta(about_the_app);
    let request = ClientRequest::CallToolRequest(CallToolRequest::new(call));
    let answer = async {
        let sent = connection
            .send_request_with_option(request, options)
            .await?;
        sent.await_response().await
    };
    match answer.await {
        Ok(ServerResult::CallToolResult(result)) => Ok(result.into()),
        Ok(ServerResult::InputRequiredResult(wanted)) => Ok(wanted.into()),
        // It worked, and the server left out that there's nothing to say.
        Ok(ServerResult::EmptyResult(_) | ServerResult::TaskAckResult(_)) => {
            Ok(CallToolResult::success(Vec::new()).into())
        }
        Ok(ServerResult::CreateTaskResult(_)) => Err(failed(login)),
        // The server wants to ask something that nobody could answer, and stopped there.
        Err(ServiceError::McpError(error))
            if error.code == ErrorCode::MISSING_REQUIRED_CLIENT_CAPABILITY =>
        {
            Err(if shows_forms {
                not_a_form(login)
            } else {
                cant_show(login)
            })
        }
        Err(ServiceError::McpError(error)) => Err(error),
        Err(ServiceError::TransportSend(error)) if never_connected(&error) => {
            Err(explain_failure(login, &error.into()))
        }
        Err(error) if error.auth_challenge().is_some() => Err(failed(login)),
        Ok(_) | Err(_) => Err(unanswered(login)),
    }
}

/// The questions, after putting the login's label in front of each that has none yet.
fn forms(
    wanted: &mut InputRequiredResult,
    login: &Login,
) -> Result<Vec<(String, ElicitRequestParams)>, ErrorData> {
    let questions = wanted.input_requests.iter_mut().flatten();
    questions
        .map(|(name, question)| match question {
            InputRequest::Elicitation(question) => match &mut question.params {
                ElicitRequestParams::FormElicitationParams { message, .. } => {
                    // Behind another proxy like this one, a question comes with the label of the login there.
                    if !message.starts_with('[') {
                        *message = format!("[{}] {message}", login.label);
                    }
                    Ok((name.clone(), question.params.clone()))
                }
                _ => Err(not_a_form(login)),
            },
            _ => Err(not_a_form(login)),
        })
        .collect()
}

/// Asks an older app, on the stream of the call that it made. This waits for as long as the app is there.
async fn ask(
    forms: Vec<(String, ElicitRequestParams)>,
    login: &Login,
    context: &RequestContext<RoleServer>,
) -> Result<InputResponses, ErrorData> {
    let mut answers = InputResponses::new();
    for (name, form) in forms {
        let answer = tokio::select! {
            biased;
            // The app doesn't want the call anymore. A yes that comes now is too late.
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

fn cant_show(login: &Login) -> ErrorData {
    explain(login, "asked a question, but this app can't show any")
}

fn not_a_form(login: &Login) -> ErrorData {
    explain(
        login,
        "asked for something that isn't a form. The proxy only passes on forms",
    )
}

fn explain(login: &Login, what: &str) -> ErrorData {
    let message = format!("The login {:?} {what}, so nothing was done.", login.label);
    tracing::warn!("{message}");
    ErrorData::internal_error(message, None)
}
