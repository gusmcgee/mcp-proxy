use super::clients::{LeadsHere, is_localhost};
use crate::store::Login;
use rmcp::{
    ErrorData,
    service::{ClientInitializeError, ServiceError},
    transport::{DynamicTransportError, streamable_http_client::StreamableHttpError},
};
use std::{error::Error, io, iter::successors};
use url::Url;

pub enum Failure {
    LeadsToThisMachine,
    InvalidCertificate,
    Unreachable,
    BadGateway,
    SignIn,
    LeadsToAnotherServer,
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
            StreamableHttpError::Client(error) if distrusts(error) => Self::InvalidCertificate,
            StreamableHttpError::HttpStatus(error) if error.status == 502 => Self::BadGateway,
            // rmcp uses `HttpStatus` only for 429 and from 500 on.
            StreamableHttpError::Client(_) | StreamableHttpError::HttpStatus(_) => {
                Self::Unreachable
            }
            StreamableHttpError::AuthRequired(_) | StreamableHttpError::InsufficientScope(_) => {
                Self::SignIn
            }
            // rmcp passes on the other statuses only as text: "HTTP 404 Not Found: " and the answer.
            StreamableHttpError::UnexpectedServerResponse(text) => {
                match text.strip_prefix("HTTP ").and_then(|text| text.get(..3)) {
                    Some("401" | "403") => Self::SignIn,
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

pub fn nothing_on_localhost(failure: &Failure, url: &Url) -> Option<String> {
    let port = url.port_or_known_default()?;
    (matches!(failure, Failure::BadGateway) && is_localhost(url)).then(|| {
        format!(
            "Nothing answers at localhost:{port}. Check that the server is running, and that it listens on 127.0.0.1 \
             and not only on [::1]."
        )
    })
}

pub fn explain_failure(login: &Login, failure: &Failure) -> ErrorData {
    match failure {
        Failure::InvalidCertificate => explain(format!(
            "The certificate of the login {:?}'s server isn't valid, so nothing was sent to it.",
            login.label
        )),
        Failure::LeadsToThisMachine | Failure::Unreachable | Failure::BadGateway => {
            let mut message = format!(
                "The server of the login {:?} can't be reached.",
                login.label
            );
            let url = Url::parse(&login.url).ok();
            if let Some(why) = url.and_then(|url| nothing_on_localhost(failure, &url)) {
                message = format!("{message} {why}");
            }
            explain(message)
        }
        Failure::SignIn | Failure::LeadsToAnotherServer | Failure::Unusable => failed(login),
    }
}

pub fn failed(login: &Login) -> ErrorData {
    explain(format!("The login {:?} didn't work.", login.label))
}

pub fn unanswered(login: &Login) -> ErrorData {
    explain(format!(
        "The login {:?} didn't answer, so it isn't known whether the call went through.",
        login.label
    ))
}

fn explain(message: String) -> ErrorData {
    tracing::warn!("{message}");
    ErrorData::internal_error(message, None)
}
