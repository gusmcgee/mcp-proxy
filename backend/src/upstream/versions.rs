use super::{
    Failure,
    Speaks::{self, New, Old},
    never_connected,
};
use rmcp::service::ClientInitializeError;
use std::{pin::pin, time::Duration};
use tokio::{
    select,
    time::{Instant, sleep, timeout_at},
};

const PATIENCE_BEFORE_TRYING_BOTH: Duration = Duration::from_secs(4);
const PATIENCE_WITH_THE_NEW_VERSION: Duration = Duration::from_secs(8);

pub enum NotOpened {
    InAnyVersion(Failure),
    InThisOne(Failure),
}

impl From<ClientInitializeError> for NotOpened {
    fn from(error: ClientInitializeError) -> Self {
        let nothing_was_sent = matches!(
            &error,
            ClientInitializeError::TransportError { error, .. } if never_connected(error)
        );
        match Failure::from(error) {
            failure @ (Failure::SignIn
            | Failure::Forbidden
            | Failure::NeedsMoreAccess { .. }
            | Failure::Refused
            | Failure::LeadsToAnotherServer) => Self::InAnyVersion(failure),
            failure if nothing_was_sent => Self::InAnyVersion(failure),
            failure => Self::InThisOne(failure),
        }
    }
}

pub async fn open_in_either<Connection, Opens>(
    first: Speaks,
    known: Option<Speaks>,
    open: impl Fn(Speaks) -> Opens,
) -> Result<(Connection, Speaks), Failure>
where
    Opens: Future<Output = Result<Connection, NotOpened>>,
{
    let too_late_for_new = Instant::now() + PATIENCE_WITH_THE_NEW_VERSION;
    let (mut in_new, mut in_old) = (Box::pin(open(New)), Box::pin(open(Old)));
    let (mut why_not_new, mut why_not_old) = (None, None);
    let mut patience = pin!(sleep(PATIENCE_BEFORE_TRYING_BOTH));
    let mut is_slow = false;
    let in_old = loop {
        let tries_both = is_slow || why_not_new.is_some() || why_not_old.is_some();
        let (version, opened) = select! {
            biased;
            opened = &mut in_new, if why_not_new.is_none() && (tries_both || first == New) => (New, opened),
            opened = &mut in_old, if why_not_old.is_none() && (tries_both || first == Old) => (Old, opened),
            () = &mut patience, if !tries_both => {
                is_slow = true;
                continue;
            }
        };
        match (version, opened) {
            (New, Ok(connection)) => return Ok((connection, New)),
            (Old, Ok(connection)) => break connection,
            (_, Err(NotOpened::InAnyVersion(failure))) => return Err(failure),
            (New, Err(NotOpened::InThisOne(failure))) => why_not_new = Some(failure),
            (Old, Err(NotOpened::InThisOne(failure))) => why_not_old = Some(failure),
        }
        if let (Some(new), Some(old)) = (&why_not_new, &why_not_old) {
            let got_no_answer = matches!(old, Failure::Silent | Failure::Unreachable);
            return Err(if got_no_answer { new } else { old }.clone());
        }
    };
    let turned_down = !matches!(why_not_new, None | Some(Failure::Silent));
    let may_be_new = match known {
        None => true,
        Some(New) => turned_down,
        Some(Old) => false,
    };
    let in_new_after_all = async {
        if why_not_new.is_none() {
            match in_new.await {
                Err(NotOpened::InThisOne(_)) => {}
                answered => return answered,
            }
        }
        Box::pin(open(New)).await
    };
    if may_be_new {
        match timeout_at(too_late_for_new, in_new_after_all).await {
            Ok(Ok(connection)) => return Ok((connection, New)),
            Ok(Err(NotOpened::InThisOne(_))) => return Ok((in_old, Old)),
            Ok(Err(NotOpened::InAnyVersion(_))) | Err(_) => {}
        }
    }
    Ok((in_old, known.unwrap_or(Old)))
}
