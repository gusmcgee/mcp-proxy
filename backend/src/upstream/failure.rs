use super::clients::{LeadsHere, NotAllowed};
use crate::{
    api::App,
    proxy::OWN_PROBLEM,
    store::{Credential, Login, LoginProblem},
};
use rmcp::{
    ErrorData,
    service::{ClientInitializeError, ServiceError},
    transport::{DynamicTransportError, streamable_http_client::StreamableHttpError},
};
use std::{error::Error, io, iter::successors};

#[derive(Clone, Debug)]
pub enum Failure {
    LeadsToThisMachine,
    LeadsNowhere,
    InvalidCertificate,
    Unreachable,
    BadGateway,
    NothingOnLocalhost { port: u16 },
    SignIn,
    Forbidden,
    ClientId,
    NeedsMoreAccess { scope: Option<String> },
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
            ClientInitializeError::LegacyFallbackFailed { fallback, .. } => (*fallback).into(),
            ClientInitializeError::ConnectionClosed(_) => Self::Unreachable,
            _ => Self::Unusable,
        }
    }
}

impl From<ServiceError> for Failure {
    fn from(error: ServiceError) -> Self {
        match error {
            ServiceError::TransportSend(error) => error.into(),
            ServiceError::TransportClosed => Self::Unreachable,
            _ => Self::Unusable,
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
            StreamableHttpError::HttpStatus(error) if error.status == 502 => Self::BadGateway,
            // rmcp uses `HttpStatus` only for 429 and from 500 on.
            StreamableHttpError::Client(_) | StreamableHttpError::HttpStatus(_) => {
                Self::Unreachable
            }
            StreamableHttpError::AuthRequired(_) => Self::SignIn,
            StreamableHttpError::InsufficientScope(error) => Self::NeedsMoreAccess {
                scope: error.required_scope.clone(),
            },
            // rmcp gives only this text for a 401 or 403 whose header has other letters than ASCII.
            StreamableHttpError::UnexpectedServerResponse(text)
                if text == "invalid www-authenticate header value" =>
            {
                Self::SignIn
            }
            // rmcp passes on the other statuses only as text: "HTTP 404 Not Found: " and the answer.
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

pub fn nothing_answers(port: u16) -> String {
    format!(
        "Nothing answers at localhost:{port}. Check that the server is running, and that it listens on 127.0.0.1 and \
         not only on [::1]."
    )
}

impl Failure {
    fn problem(&self) -> Option<LoginProblem> {
        match self {
            Self::SignIn | Self::Forbidden => Some(LoginProblem::SignIn),
            Self::ClientId => Some(LoginProblem::ClientId),
            Self::LeadsToThisMachine
            | Self::LeadsNowhere
            | Self::InvalidCertificate
            | Self::Unreachable
            | Self::BadGateway
            | Self::NothingOnLocalhost { .. } => Some(LoginProblem::NoAnswer),
            Self::NeedsMoreAccess { .. }
            | Self::Deleted
            | Self::OwnProblem
            | Self::LeadsToAnotherServer
            | Self::ListTooLong
            | Self::Unusable => None,
        }
    }
}

pub async fn explain_failure(app: &App, login: &Login, failure: &Failure) -> ErrorData {
    if let Some(problem) = failure.problem() {
        app.report(login, Some(problem)).await;
    }
    let (name, logins) = (&login.label, page_of_the_logins(app));
    let unreachable = format!("The server of the login {name:?} can't be reached.");
    let state = state(app);
    explain(match failure {
        Failure::Unreachable | Failure::BadGateway => {
            format!("{unreachable} The login works again when its server does. {state}")
        }
        Failure::NothingOnLocalhost { port } => {
            format!("{unreachable} {} {state}", nothing_answers(*port))
        }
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
                 If its key is in there, change the address in the dashboard, at {logins}."
            ),
            Credential::Open => format!(
                "The server of the login {name:?} needs a sign-in now. Give the login a key in the dashboard, at {logins}."
            ),
        },
        Failure::ClientId => format!(
            "The server of the login {name:?} refuses its client ID or secret. Correct them in the dashboard, at {logins}."
        ),
        Failure::Deleted => format!("The login {name:?} was deleted, so nothing was done."),
        Failure::OwnProblem => OWN_PROBLEM.to_owned(),
        Failure::NeedsMoreAccess { .. } => {
            let what_to_do = match login.credential {
                Credential::SignIn(_) => {
                    format!("Sign in again in the dashboard, at {logins}, to ask for more.")
                }
                Credential::Open | Credential::Key { .. } => {
                    format!("A key with more access can be entered in the dashboard, at {logins}.")
                }
            };
            format!(
                "The login {name:?} doesn't have enough access for this, so nothing was done. {what_to_do}"
            )
        }
        Failure::LeadsToAnotherServer => format!(
            "The login {name:?} didn't work, because its address only leads to another one. \
             Add the other address in the dashboard, at {logins}."
        ),
        Failure::ListTooLong => format!(
            "The login {name:?} didn't work, because its server's list of tools is too long. \
             It can have up to 2 MB on 64 pages. {state}"
        ),
        Failure::Unusable => return unusable(app, login),
    })
}

fn state(app: &App) -> String {
    let logins = page_of_the_logins(app);
    format!("Its state is in the dashboard, at {logins}.")
}

fn page_of_the_logins(app: &App) -> String {
    format!("{}/logins", app.addresses.dashboard)
}

pub fn unusable(app: &App, login: &Login) -> ErrorData {
    explain(format!(
        "The login {:?} didn't work, because its server gave an answer that can't be used. \
         Check that the server works. {}",
        login.label,
        state(app)
    ))
}

pub async fn unanswered(app: &App, login: &Login, failure: &Failure) -> ErrorData {
    if let Some(problem) = failure.problem() {
        app.report(login, Some(problem)).await;
    }
    explain(format!(
        "The login {:?} didn't answer, so it isn't known whether the call went through. \
         Check that before you try again. {}",
        login.label,
        state(app)
    ))
}

fn explain(message: String) -> ErrorData {
    tracing::warn!("{message}");
    ErrorData::internal_error(message, None)
}
