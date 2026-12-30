//! Why a server can't be used, and what an app hears then.

use super::clients::LeadsHere;
use crate::store::Login;
use rmcp::{
    ErrorData,
    service::{ClientInitializeError, ServiceError},
    transport::{DynamicTransportError, streamable_http_client::StreamableHttpError},
};
use std::{error::Error, io, iter::successors};

/// Why a server can't be used.
pub enum Failure {
    /// Its name leads to this machine.
    Here,
    /// Its certificate isn't valid, so nothing was sent to it.
    Certificate,
    /// Nothing answered, or not to the end, or only to say that it's not working now.
    Unreachable,
    SignIn,
    /// It leads to another server, which wasn't asked.
    Moved,
    /// Something else answered.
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
            StreamableHttpError::Client(error) if leads_here(error) => Self::Here,
            StreamableHttpError::Client(error) if distrusts(error) => Self::Certificate,
            // The second is only for 429 and from 500 on.
            StreamableHttpError::Client(_) | StreamableHttpError::HttpStatus(_) => {
                Self::Unreachable
            }
            StreamableHttpError::AuthRequired(_) | StreamableHttpError::InsufficientScope(_) => {
                Self::SignIn
            }
            // The library passes on the other statuses only as text: "HTTP 404 Not Found: " and the answer.
            StreamableHttpError::UnexpectedServerResponse(text) => {
                match text.strip_prefix("HTTP ").and_then(|text| text.get(..3)) {
                    Some("401" | "403") => Self::SignIn,
                    Some(status) if status.starts_with('3') => Self::Moved,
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

/// The error and everything that led to it.
fn causes(error: &reqwest::Error) -> impl Iterator<Item = &(dyn Error + 'static)> {
    let first: &(dyn Error + 'static) = error;
    successors(Some(first), |&error| {
        match error.downcast_ref::<io::Error>() {
            // Its source skips the error that it was made from.
            Some(error) => error.get_ref().map(|error| error as _),
            None => error.source(),
        }
    })
}

/// Whether the server can't have received anything.
pub fn never_connected(error: &DynamicTransportError) -> bool {
    matches!(
        error.error.downcast_ref(),
        Some(StreamableHttpError::<reqwest::Error>::Client(error)) if error.is_connect()
    )
}

// What an app hears when a call doesn't work out. The library's own errors can hold the server's whole URL or parts of
// its answer, and either can hold a key, so they aren't passed on or logged.

pub fn explain_failure(login: &Login, failure: &Failure) -> ErrorData {
    match failure {
        Failure::Certificate => explain(format!(
            "The certificate of the login {:?}'s server isn't valid, so nothing was sent to it.",
            login.label
        )),
        Failure::Here | Failure::Unreachable => explain(format!(
            "The server of the login {:?} can't be reached.",
            login.label
        )),
        Failure::SignIn | Failure::Moved | Failure::Unusable => failed(login),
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
