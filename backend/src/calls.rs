use crate::{callers::Caller, clock, proxy::OWN_PROBLEM, store::Store};
use rmcp::{ErrorData, model::CallToolResponse};
use serde::Serialize;
use std::{
    sync::{
        Arc, OnceLock,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::Duration,
};
use time::OffsetDateTime;
use tokio::{
    select,
    sync::{mpsc, oneshot},
    time::{MissedTickBehavior, interval, timeout},
};
use utoipa::ToSchema;

const WAITING_TO_BE_SAVED: usize = 1000;
const LONGEST_WAIT_AT_A_STOP: Duration = Duration::from_secs(1);
const PAUSE_BETWEEN_TRIES_TO_FORGET: Duration = Duration::from_secs(10);
const PAUSE_BETWEEN_DELETIONS: Duration = Duration::from_hours(1);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outcome {
    Worked,
    Asked,
    ToolError,
    Stopped,
    NotDone(Reason),
    NotKnown(Reason),
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum OutcomeWord {
    Worked,
    Asked,
    ToolError,
    Stopped,
    NotDone,
    NotKnown,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[schema(as = CallReason)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum Reason {
    Silent,
    CutOff,
    ServerError,
    Unusable,
    TooLarge,
    AppEnded,
    Unreachable,
    Refused,
    MoreAccess,
    CantShow,
    NotSupported,
    NobodyAnswered,
    NotAllowedAnymore,
    OwnProblem,
}

impl Outcome {
    pub fn of(answer: &CallToolResponse) -> Self {
        match answer {
            CallToolResponse::InputRequired(_) => Self::Asked,
            CallToolResponse::Complete(result) if result.is_error == Some(true) => Self::ToolError,
            _ => Self::Worked,
        }
    }

    pub fn word(self) -> OutcomeWord {
        match self {
            Self::Worked => OutcomeWord::Worked,
            Self::Asked => OutcomeWord::Asked,
            Self::ToolError => OutcomeWord::ToolError,
            Self::Stopped => OutcomeWord::Stopped,
            Self::NotDone(_) => OutcomeWord::NotDone,
            Self::NotKnown(_) => OutcomeWord::NotKnown,
        }
    }

    pub fn reason(self) -> Option<Reason> {
        match self {
            Self::NotDone(reason) | Self::NotKnown(reason) => Some(reason),
            _ => None,
        }
    }
}

pub struct Failed {
    pub told: ErrorData,
    pub outcome: Outcome,
}

#[derive(Clone, Copy, Default, PartialEq)]
pub struct Answers {
    pub one_waits: bool,
    pub one_arrived: bool,
}

impl Answers {
    pub fn after_sending(self) -> Self {
        Self {
            one_waits: false,
            one_arrived: self.one_arrived || self.one_waits,
        }
    }

    pub fn outcome(self, reason: Reason) -> Outcome {
        if self.one_arrived {
            Outcome::NotKnown(reason)
        } else {
            Outcome::NotDone(reason)
        }
    }

    pub fn effect(self) -> String {
        let unknown =
            "it isn't known whether the call went through. Check that before you try again.";
        match (self.one_waits, self.one_arrived) {
            (false, false) => "nothing was done.".into(),
            (true, false) => "your answer wasn't passed on.".into(),
            (false, true) => unknown.into(),
            (true, true) => format!("your answer wasn't passed on, and {unknown}"),
        }
    }

    pub fn also(self) -> String {
        if self == Self::default() {
            return String::new();
        }
        format!(" Because of that, {}", self.effect())
    }

    pub fn own_problem(self) -> String {
        if self == Self::default() {
            return OWN_PROBLEM.to_owned();
        }
        let effect = self.effect();
        format!("The proxy itself has a problem, or too much to do, so {effect} Its log says more.")
    }
}

pub struct NewCall {
    pub(crate) began_at: OffsetDateTime,
    pub(crate) login_id: i64,
    pub(crate) login: String,
    pub(crate) profile: String,
    pub(crate) caller: Caller,
    pub(crate) tool: String,
}

type SavedAs = Arc<OnceLock<i64>>;

enum Message {
    Began {
        call: NewCall,
        saved_as: SavedAs,
    },
    Ended {
        saved_as: SavedAs,
        took: Duration,
        outcome: Outcome,
    },
    Stop(oneshot::Sender<()>),
}

#[derive(Default)]
struct Missing(AtomicU64);

impl Missing {
    fn one_more(&self, why: &anyhow::Error) {
        let count = self.0.fetch_add(1, Relaxed) + 1;
        let calls = if count == 1 {
            "1 call is".to_owned()
        } else {
            format!("{count} calls are")
        };
        tracing::warn!("{calls} missing in the record of calls since the start: {why:#}");
    }
}

pub struct Calls {
    queue: mpsc::Sender<Message>,
    missing: Arc<Missing>,
}

pub struct RunningCall {
    began: Duration,
    place_for_the_end: Option<(mpsc::OwnedPermit<Message>, SavedAs)>,
}

impl Calls {
    pub async fn start(store: Store) -> anyhow::Result<Self> {
        store.end_calls_of_the_last_run().await?;
        let (queue, messages) = mpsc::channel(WAITING_TO_BE_SAVED);
        let missing = Arc::<Missing>::default();
        tokio::spawn(save(store, messages, missing.clone()));
        Ok(Self { queue, missing })
    }

    pub fn begin(&self, call: NewCall) -> RunningCall {
        let began = clock::running();
        let places = (
            self.queue.try_reserve(),
            self.queue.clone().try_reserve_owned(),
        );
        let (Ok(place), Ok(place_for_the_end)) = places else {
            let why = anyhow::anyhow!("too many are running or wait to be saved");
            self.missing.one_more(&why);
            return RunningCall {
                began,
                place_for_the_end: None,
            };
        };
        let saved_as = SavedAs::default();
        place.send(Message::Began {
            call,
            saved_as: saved_as.clone(),
        });
        RunningCall {
            began,
            place_for_the_end: Some((place_for_the_end, saved_as)),
        }
    }

    pub fn missing(&self) -> u64 {
        self.missing.0.load(Relaxed)
    }

    pub async fn finish(&self) {
        let (finished, all_saved) = oneshot::channel();
        let save_all = async {
            self.queue.send(Message::Stop(finished)).await.ok()?;
            all_saved.await.ok()
        };
        if timeout(LONGEST_WAIT_AT_A_STOP, save_all).await.is_err() {
            tracing::warn!("The last calls can't be saved, because the database is too slow.");
        }
    }
}

impl RunningCall {
    pub fn end(self, outcome: Outcome) {
        if let Some((place, saved_as)) = self.place_for_the_end {
            place.send(Message::Ended {
                saved_as,
                took: clock::running().saturating_sub(self.began),
                outcome,
            });
        }
    }
}

async fn save(store: Store, mut messages: mpsc::Receiver<Message>, missing: Arc<Missing>) {
    let mut without_an_end = Vec::new();
    let mut deletions = interval(PAUSE_BETWEEN_DELETIONS);
    let mut tries_to_forget = interval(PAUSE_BETWEEN_TRIES_TO_FORGET);
    tries_to_forget.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        select! {
            message = messages.recv() => match message {
                Some(Message::Began { call, saved_as }) => match store.save_call(&call).await {
                    Ok(id) => _ = saved_as.set(id),
                    Err(error) => missing.one_more(&error),
                },
                Some(Message::Ended { saved_as, took, outcome }) => {
                    let Some(&id) = saved_as.get() else { continue };
                    if let Err(error) = store.save_end_of_call(id, took, outcome).await {
                        missing.one_more(&error);
                        without_an_end.push(id);
                    }
                }
                Some(Message::Stop(finished)) => {
                    forget(&store, &mut without_an_end).await;
                    _ = finished.send(());
                }
                None => return,
            },
            _ = deletions.tick() => {
                if let Err(error) = store.delete_old_calls().await {
                    tracing::error!("Old calls can't be deleted: {error:#}");
                }
            }
            _ = tries_to_forget.tick(), if !without_an_end.is_empty() => {
                forget(&store, &mut without_an_end).await;
            }
        }
    }
}

async fn forget(store: &Store, without_an_end: &mut Vec<i64>) {
    if !without_an_end.is_empty() && store.forget_calls(without_an_end).await.is_ok() {
        without_an_end.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a_call() -> NewCall {
        NewCall {
            began_at: clock::now(),
            login_id: 1,
            login: "work".into(),
            profile: "garden".into(),
            caller: Caller("1".into()),
            tool: "send".into(),
        }
    }

    #[test]
    fn a_call_that_finds_the_queue_full_is_counted_and_every_other_one_can_end() {
        let (queue, mut messages) = mpsc::channel(4);
        let missing = Arc::<Missing>::default();
        let calls = Calls { queue, missing };
        let running: Vec<_> = (0..3).map(|_| calls.begin(a_call())).collect();
        assert_eq!(calls.missing.0.load(Relaxed), 1);
        for call in running {
            call.end(Outcome::Worked);
        }
        let mut began = 0;
        let mut ended = 0;
        while let Ok(message) = messages.try_recv() {
            match message {
                Message::Began { .. } => began += 1,
                Message::Ended { .. } => ended += 1,
                Message::Stop(_) => unreachable!(),
            }
        }
        assert_eq!((began, ended), (2, 2));
    }
}
