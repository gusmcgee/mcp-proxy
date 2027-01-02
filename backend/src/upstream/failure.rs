use super::{
    clients::{LeadsHere, NotAllowed},
    odd_answers::ErrorForNoRequest,
};
use crate::{
    api::App,
    calls::{self, Answers, Failed, Outcome},
    store::{Credential, Login, LoginProblem, Reason},
};
use rmcp::{
    ErrorData,
    model::ErrorCode,
    service::{ClientInitializeError, ServiceError},
    transport::{DynamicTransportError, streamable_http_client::StreamableHttpError},
};
use std::{error::Error, io, iter::successors};

pub const LOST_THE_CONNECTION: &str = "lost the connection to its server before the answer came";
pub const GOT_AN_ERROR: &str = "got an error from its server instead of an answer";

#[derive(Clone, Debug)]
pub enum Failure {
    LeadsToThisMachine,
    LeadsNowhere,
    InvalidCertificate,
    Unreachable,
    Silent,
    ServerError(Option<u16>),
    NothingOnLocalhost { port: u16 },
    ForwarderGone,
    SignInSilent,
    SignIn,
    Forbidden,
    ClientId,
    NeedsMoreAccess { scope: Option<String> },
    Refused,
    Deleted,
    OwnProblem,
    LeadsToAnotherServer,
    ListTooLong,
    Unusable,
}

impl From<ClientInitializeError> for Failure {
    fn from(error: ClientInitializeError) -> Self {
        match error {
            ClientInitializeError::TransportError { error, .. } => error.into(),
            ClientInitializeError::ConnectionClosed(_) => Self::Unreachable,
            ClientInitializeError::JsonRpcError(error) => error.into(),
            _ => Self::Unusable,
        }
    }
}

impl From<ServiceError> for Failure {
    fn from(error: ServiceError) -> Self {
        match error {
            ServiceError::TransportSend(error) => error.into(),
            ServiceError::TransportClosed => Self::Unreachable,
            ServiceError::McpError(error) => error.into(),
            _ => Self::Unusable,
        }
    }
}

impl From<ErrorData> for Failure {
    fn from(error: ErrorData) -> Self {
        match error.code {
            ErrorCode::PARSE_ERROR
            | ErrorCode::INVALID_REQUEST
            | ErrorCode::METHOD_NOT_FOUND
            | ErrorCode::INVALID_PARAMS
            | ErrorCode::HEADER_MISMATCH
            | ErrorCode::MISSING_REQUIRED_CLIENT_CAPABILITY
            | ErrorCode::UNSUPPORTED_PROTOCOL_VERSION => Self::Unusable,
            _ => Self::ServerError(None),
        }
    }
}

impl From<DynamicTransportError> for Failure {
    fn from(error: DynamicTransportError) -> Self {
        let Some(error) = error
            .error
            .downcast_ref::<StreamableHttpError<reqwest::Error>>()
        else {
            return Self::Unusable;
        };
        match error {
            StreamableHttpError::Client(error) if leads_here(error) => Self::LeadsToThisMachine,
            StreamableHttpError::Client(error) if leads_nowhere(error) => Self::LeadsNowhere,
            StreamableHttpError::Client(error) if distrusts(error) => Self::InvalidCertificate,
            // In HTTP, a 504 says that the server behind a gateway didn't answer.
            StreamableHttpError::HttpStatus(error) if error.status == 504 => Self::Unreachable,
            // rmcp uses `HttpStatus` only for 429 and from 500 on.
            StreamableHttpError::HttpStatus(error) => Self::ServerError(Some(error.status)),
            StreamableHttpError::Io(error) => {
                let error = error.get_ref().and_then(|error| error.downcast_ref());
                error.map_or(Self::Unusable, |ErrorForNoRequest(error)| {
                    error.clone().into()
                })
            }
            StreamableHttpError::Client(_) => Self::Unreachable,
            StreamableHttpError::AuthRequired(_) => Self::SignIn,
            StreamableHttpError::InsufficientScope(error) => Self::NeedsMoreAccess {
                scope: error.required_scope.clone(),
            },
            // rmcp passes on the other statuses only as text: "HTTP 404 Not Found: " and the answer.
            // It doesn't say if a header that isn't ASCII came with a 401 or a 403.
            StreamableHttpError::UnexpectedServerResponse(text)
                if text == "invalid www-authenticate header value" =>
            {
                Self::Refused
            }
            StreamableHttpError::UnexpectedServerResponse(text) => {
                match text.strip_prefix("HTTP ").and_then(|text| text.get(..3)) {
                    Some("401") => Self::SignIn,
                    Some("403") => Self::Forbidden,
                    Some(status) if status.starts_with('3') => Self::LeadsToAnotherServer,
                    _ => Self::Unusable,
                }
            }
            _ => Self::Unusable,
        }
    }
}

pub(super) fn leads_here(error: &reqwest::Error) -> bool {
    causes(error).any(|error| error.is::<LeadsHere>())
}

pub(super) fn leads_nowhere(error: &reqwest::Error) -> bool {
    causes(error).any(|error| error.is::<NotAllowed>())
}

fn distrusts(error: &reqwest::Error) -> bool {
    causes(error).any(|error| {
        let error = error.downcast_ref();
        matches!(error, Some(rustls::Error::InvalidCertificate(_)))
    })
}

fn causes(error: &reqwest::Error) -> impl Iterator<Item = &(dyn Error + 'static)> {
    let first: &(dyn Error + 'static) = error;
    successors(Some(first), |&error| {
        match error.downcast_ref::<io::Error>() {
            // The source of an `io::Error` skips the error that it was made from.
            Some(error) => error.get_ref().map(|error| error as _),
            None => error.source(),
        }
    })
}

pub fn never_connected(error: &DynamicTransportError) -> bool {
    matches!(
        error.error.downcast_ref(),
        Some(StreamableHttpError::<reqwest::Error>::Client(error)) if error.is_connect()
    )
}

pub const FORWARDER_GONE: &str =
    "The proxy's part for localhost isn't running. `docker compose ps --all` shows it.";

pub fn nothing_answers(port: u16) -> String {
    format!(
        "Nothing answers at localhost:{port}. Check that the server is running, and that it listens on 127.0.0.1 and \
         not only on [::1]."
    )
}

impl Failure {
    fn problem(&self) -> Option<(LoginProblem, Option<Reason>)> {
        use LoginProblem::{ClientId, NoAnswer, SignIn, Unusable};
        use Reason::*;
        Some(match self {
            Self::SignIn | Self::Forbidden => (SignIn, None),
            Self::ClientId => (ClientId, None),
            Self::Unreachable | Self::Silent => (NoAnswer, None),
            Self::ServerError(_) => (NoAnswer, Some(ServerError)),
            Self::NothingOnLocalhost { .. } => (NoAnswer, Some(NothingOnLocalhost)),
            Self::ForwarderGone => (NoAnswer, Some(ForwarderGone)),
            Self::SignInSilent => (NoAnswer, Some(SignInSilent)),
            Self::InvalidCertificate => (NoAnswer, Some(InvalidCertificate)),
            Self::LeadsToThisMachine | Self::LeadsNowhere => (NoAnswer, Some(BadAddress)),
            Self::LeadsToAnotherServer => (Unusable, Some(LeadsElsewhere)),
            Self::ListTooLong => (Unusable, Some(ListTooLong)),
            Self::Unusable => (Unusable, Some(BadAnswers)),
            Self::NeedsMoreAccess { .. } | Self::Refused | Self::Deleted | Self::OwnProblem => {
                return None;
            }
        })
    }

    fn problem_of_a_list(&self) -> Option<(LoginProblem, Option<Reason>)> {
        match self {
            Self::SignIn | Self::Forbidden => {
                Some((LoginProblem::SignIn, Some(Reason::RefusedList)))
            }
            Self::NeedsMoreAccess { .. } | Self::Refused => {
                Some((LoginProblem::OldList, Some(Reason::ListNeedsAccess)))
            }
            _ => self.problem(),
        }
    }

    pub fn reason_for_no_call(&self) -> calls::Reason {
        use calls::Reason::*;
        match self {
            Self::SignIn | Self::Forbidden | Self::ClientId => Refused,
            Self::NeedsMoreAccess { .. } | Self::Refused => MoreAccess,
            Self::Deleted => NotAllowedAnymore,
            Self::OwnProblem => OwnProblem,
            Self::LeadsToAnotherServer | Self::ListTooLong | Self::Unusable => Unusable,
            Self::LeadsToThisMachine
            | Self::LeadsNowhere
            | Self::InvalidCertificate
            | Self::Unreachable
            | Self::Silent
            | Self::ServerError(_)
            | Self::NothingOnLocalhost { .. }
            | Self::ForwarderGone
            | Self::SignInSilent => Unreachable,
        }
    }
}

pub async fn explain_failure(
    app: &App,
    login: &Login,
    failure: &Failure,
    answers: Answers,
) -> ErrorData {
    if let Some((problem, reason)) = failure.problem() {
        app.report_problem(login, problem, reason).await;
    }
    explanation(app, login, failure, answers)
}

pub async fn explain_failed_list(app: &App, login: &Login, failure: &Failure) -> ErrorData {
    if let Some((problem, reason)) = failure.problem_of_a_list() {
        app.report_problem(login, problem, reason).await;
    }
    explanation(app, login, failure, Answers::default())
}

fn explanation(app: &App, login: &Login, failure: &Failure, answers: Answers) -> ErrorData {
    let (name, logins) = (&login.label, page_of_the_logins(app));
    let unreachable = format!("The server of the login {name:?} can't be reached.");
    let state = state(app);
    let effect = answers.effect();
    let message = match failure {
        Failure::ServerError(status) => format!(
            "The server of the login {name:?} answers with an error{}. \
             The login works again when its server does. {state}",
            in_brackets(*status)
        ),
        Failure::Unreachable | Failure::Silent => {
            format!("{unreachable} The login works again when its server does. {state}")
        }
        Failure::NothingOnLocalhost { port } => {
            format!("{unreachable} {} {state}", nothing_answers(*port))
        }
        Failure::ForwarderGone => format!("{unreachable} {FORWARDER_GONE} {state}"),
        Failure::SignInSilent => format!(
            "The server that gives out the access of the login {name:?} doesn't answer. \
             The login works again when it does. {state}"
        ),
        Failure::LeadsToThisMachine => format!(
            "{unreachable} Its address leads to the computer that the proxy runs on. \
             Add it again by its localhost address in the dashboard, at {logins}."
        ),
        Failure::LeadsNowhere => format!(
            "{unreachable} Its address is one that no server should have, such as 169.254.1.1, so nothing was sent to it. \
             Add it again by another address in the dashboard, at {logins}."
        ),
        Failure::InvalidCertificate => format!(
            "The certificate of the login {name:?}'s server isn't valid, so nothing was sent to it. \
             The login works again when the certificate is valid. {state}"
        ),
        Failure::SignIn | Failure::Forbidden => match login.credential {
            Credential::Key { .. } => format!(
                "The server of the login {name:?} refuses its key. Change the key in the dashboard, at {logins}."
            ),
            Credential::SignIn(_) => format!(
                "The server of the login {name:?} refuses its access. \
                 Sign in again in the dashboard, at {logins}."
            ),
            Credential::Open if login.url.query().is_some() => format!(
                "The server of the login {name:?} refuses its address. \
                 Sign in, or change the address if its key is in there, in the dashboard, at {logins}."
            ),
            Credential::Open => format!(
                "The server of the login {name:?} needs a sign-in now. Sign in or give the login a key in the dashboard, at {logins}."
            ),
        },
        Failure::ClientId => format!(
            "The server of the login {name:?} refuses its client ID or secret. Correct them in the dashboard, at {logins}."
        ),
        Failure::Deleted => {
            return explain(format!("The login {name:?} was deleted, so {effect}"));
        }
        Failure::OwnProblem => return explain(answers.own_problem()),
        Failure::NeedsMoreAccess { .. } | Failure::Refused => {
            let what_to_do = match login.credential {
                Credential::SignIn(_) => {
                    format!("Sign in again in the dashboard, at {logins}, to ask for more.")
                }
                Credential::Open | Credential::Key { .. } => {
                    format!("A key with more access can be entered in the dashboard, at {logins}.")
                }
            };
            return explain(format!(
                "The login {name:?} doesn't have enough access for this, so {effect} {what_to_do}"
            ));
        }
        Failure::LeadsToAnotherServer => format!(
            "The login {name:?} didn't work, because its address only leads to another one. \
             Add the other address in the dashboard, at {logins}."
        ),
        Failure::ListTooLong => format!(
            "The login {name:?} didn't work, because its server's list of tools is too long. \
             It can have up to 2 MB on 64 pages. {state}"
        ),
        Failure::Unusable => format!("{} {state}", didnt_work(login)),
    };
    explain(message + &answers.also())
}

pub fn in_brackets(status: Option<u16>) -> String {
    status.map_or_else(String::new, |status| format!(" ({status})"))
}

fn state(app: &App) -> String {
    let logins = page_of_the_logins(app);
    format!("Its state is in the dashboard, at {logins}.")
}

fn page_of_the_logins(app: &App) -> String {
    format!("{}/logins", app.addresses.dashboard)
}

pub fn unusable(login: &Login, answers: Answers) -> Failed {
    Failed {
        told: explain(didnt_work(login) + &answers.also()),
        outcome: Outcome::NotKnown(calls::Reason::Unusable),
    }
}

fn didnt_work(login: &Login) -> String {
    format!(
        "The login {:?} didn't work, because its server gave an answer that can't be used. \
         Check that the server works.",
        login.label
    )
}

pub async fn unanswered(app: &App, login: &Login, failure: &Failure) -> Failed {
    let (reason, what_happened) = match failure {
        Failure::ServerError(status) => {
            let status = in_brackets(*status);
            let what = format!("{GOT_AN_ERROR}{status}");
            (calls::Reason::ServerError, what)
        }
        _ if matches!(failure.problem(), Some((LoginProblem::NoAnswer, _))) => {
            (calls::Reason::CutOff, LOST_THE_CONNECTION.into())
        }
        _ => (
            calls::Reason::Unusable,
            "got an answer from its server that can't be used".into(),
        ),
    };
    let mut state_if_saved = String::new();
    if let Some((problem @ LoginProblem::NoAnswer, reason)) = failure.problem() {
        app.report_problem(login, problem, reason).await;
        state_if_saved = format!(" {}", state(app));
    }
    let told = explain(format!(
        "The login {:?} {what_happened}, so it isn't known whether the call went through. \
         Check that before you try again.{state_if_saved}",
        login.label,
    ));
    Failed {
        told,
        outcome: Outcome::NotKnown(reason),
    }
}

fn explain(message: String) -> ErrorData {
    tracing::warn!("{message}");
    ErrorData::internal_error(message, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_error_that_blames_the_request_shows_that_waiting_wont_help() {
        let blames_the_request = [-32700, -32600, -32601, -32602, -32022, -32021, -32020];
        for code in blames_the_request {
            let failure = Failure::from(ErrorData::new(ErrorCode(code), "", None));
            assert!(matches!(failure, Failure::Unusable), "{code}: {failure:?}");
        }
        for code in [-32603, -32000, -32001, -32099, 1, 503] {
            let failure = Failure::from(ErrorData::new(ErrorCode(code), "", None));
            let is_the_servers = matches!(failure, Failure::ServerError(None));
            assert!(is_the_servers, "{code}: {failure:?}");
        }
    }
}
