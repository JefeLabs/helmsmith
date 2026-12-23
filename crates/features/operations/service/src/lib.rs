//! Prompt-based operations: a prompt a person runs on records, or a monitor
//! runs when it alerts. This part keeps this daemon's own list of them (a
//! person's, and the plugins' that are enabled), checks a person's, and says
//! why a call on them was refused. No log line and no `Debug` here holds a
//! prompt, a label or a record's text.

mod automatic;
mod compose;
mod files;
mod gate;
mod records;
mod rules;
mod runner;
mod service;

/// The operations' and the calls' rows in the daemon's state database.
pub mod rows {
    pub mod operations;
}

/// The operations' routes.
pub mod routes {
    pub mod operations;
}

use std::fmt;

use helmsmith_protocol::prompt_operation::MAX_OPERATIONS;

use crate::rows::operations::{UNREADABLE_CALL, UNREADABLE_OPERATION};
use helmsmith_agents_service::ServiceError;
use helmsmith_intents_service::IntentError;
use helmsmith_kernel::store::StoreError;
use helmsmith_monitors_service::MonitorError;

pub use automatic::waiting::ALERT_WAIT_WITHIN;
pub use automatic::AutomaticRuns;
pub use compose::{compose, record_text, Composed, RecordsFile, RecordsPlace};
pub use files::{remove_call_dir, sweep_call_dirs, write_records, Swept};
pub use gate::{AutomaticGate, AutomaticStarts, GateRefusal, OtherAutomatic, SlotUser};
pub use records::{gather, gather_for_alert, record_line, AlertContext, Gather, Gathered, Source};
pub use service::{CallAnswer, OperationService};

pub(crate) use rules::cap_range;

/// The reason of a `chat` call a previous daemon left `starting` with no
/// message sent, marked failed at a start.
pub const STOPPED_BEFORE_START: &str =
    "the daemon stopped before the operation's agent was started";
/// The same for an `intent` call whose intent was not made.
pub const STOPPED_BEFORE_INTENT: &str = "the daemon stopped before the operation's intent was made";
/// The reason of an automatic call whose run ended, by a panic or a write
/// that failed, leaving it `starting` (an `intent` call whose intent was
/// made is `started` instead, and names it).
pub const RUN_UNRECORDED: &str = "the operation's run ended without recording its outcome";

const NOT_FOUND: &str = "no such prompt-based operation";
const NOT_EDITABLE: &str = "a prompt-based operation a plugin ships cannot be changed or deleted";
const IN_USE: &str = "a monitor runs this operation when it alerts: take it off that monitor first";
const NO_REPOSITORY: &str = "there is no repository to run this in: the operation names none, the records name no repository added to this daemon, and none was used before";
const REPOSITORY_GONE: &str =
    "the repository this operation names is no longer added to this daemon";
const MISPLACED_AGENT: &str =
    "the operation's agent was not made where an automatic run may start one, so it was closed";

/// Why a call on the operations was refused or failed.
#[derive(Debug)]
pub enum OperationError {
    /// The operation breaks a rule: the sentence of the `invalid_operation` row.
    Invalid(String),
    /// The call breaks a rule: the sentence of the `invalid_call` row.
    InvalidCall(String),
    /// A monitor's operation breaks a rule: the sentence of the
    /// `invalid_on_alert` row.
    InvalidOnAlert(String),
    NotFound,
    RecordNotFound,
    AlertNotFound,
    /// A plugin's operation cannot be changed or deleted.
    NotEditable,
    /// A monitor runs the operation, so it cannot be deleted or applied to
    /// something else.
    InUse,
    /// This daemon already has 200 of a person's own.
    TooMany,
    /// No repository to run in.
    NoRepository,
    /// The repository the operation names is no longer added.
    RepositoryGone,
    /// An automatic call's agent was made where an automatic run may not
    /// start one, and was closed. No route answers it.
    MisplacedAgent,
    /// The agent service's own refusal, with its own status, code and sentence.
    Agent(ServiceError),
    /// The intent service's own.
    Intent(IntentError),
    /// The monitor service's own.
    Monitor(MonitorError),
    Store(StoreError),
}

impl OperationError {
    /// The error code a route answers with.
    pub fn code(&self) -> &'static str {
        match self {
            OperationError::Invalid(_) => "invalid_operation",
            OperationError::InvalidCall(_) => "invalid_call",
            OperationError::InvalidOnAlert(_) => "invalid_on_alert",
            OperationError::NotFound => "operation_not_found",
            OperationError::RecordNotFound => "record_not_found",
            OperationError::AlertNotFound => "alert_not_found",
            OperationError::NotEditable => "operation_not_editable",
            OperationError::InUse => "operation_in_use",
            OperationError::TooMany => "operation_limit",
            OperationError::NoRepository => "no_repository",
            OperationError::RepositoryGone => "operation_repository_gone",
            OperationError::MisplacedAgent => "automatic_agent_misplaced",
            OperationError::Agent(e) => e.status_and_code().1,
            OperationError::Intent(e) => e.status_and_code().1,
            OperationError::Monitor(e) => e.code(),
            OperationError::Store(_) => "internal",
        }
    }

    /// A fixed word for a log line: a store failure's class, otherwise the
    /// error's code. Never the error's text.
    pub fn reason(&self) -> &'static str {
        match self {
            OperationError::Store(e) => e.class(),
            OperationError::Monitor(e) => e.reason(),
            other => other.code(),
        }
    }

    /// The sentence a person reads: quotes nothing a client sent.
    pub fn message(&self) -> String {
        match self {
            OperationError::Invalid(why)
            | OperationError::InvalidCall(why)
            | OperationError::InvalidOnAlert(why) => why.clone(),
            OperationError::NotFound => NOT_FOUND.to_owned(),
            OperationError::RecordNotFound => "no such record".to_owned(),
            OperationError::AlertNotFound => "no such alert".to_owned(),
            OperationError::NotEditable => NOT_EDITABLE.to_owned(),
            OperationError::InUse => IN_USE.to_owned(),
            OperationError::TooMany => {
                format!("this daemon already has {MAX_OPERATIONS} prompt-based operations")
            }
            OperationError::NoRepository => NO_REPOSITORY.to_owned(),
            OperationError::RepositoryGone => REPOSITORY_GONE.to_owned(),
            OperationError::MisplacedAgent => MISPLACED_AGENT.to_owned(),
            OperationError::Agent(e) => e.to_string(),
            OperationError::Intent(e) => e.to_string(),
            OperationError::Monitor(e) => e.message(),
            // An operation's or a call's row the store cannot read is named
            // by the store's fixed sentence. Any other text, another row's or
            // a parser's words about one, can hold a row's text: it stays on
            // `source()`.
            OperationError::Store(StoreError::Corrupt(what))
                if what == UNREADABLE_OPERATION || what == UNREADABLE_CALL =>
            {
                what.clone()
            }
            OperationError::Store(_) => "internal error".to_owned(),
        }
    }
}

impl fmt::Display for OperationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message())
    }
}

impl std::error::Error for OperationError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            OperationError::Agent(e) => Some(e),
            OperationError::Intent(e) => Some(e),
            OperationError::Monitor(e) => Some(e),
            OperationError::Store(e) => Some(e),
            _ => None,
        }
    }
}

impl From<StoreError> for OperationError {
    fn from(e: StoreError) -> Self {
        OperationError::Store(e)
    }
}

impl From<ServiceError> for OperationError {
    fn from(e: ServiceError) -> Self {
        match e {
            // The store's own text can hold a row's text: answered as the
            // store's failure, with its fixed sentence.
            ServiceError::Store(e) => OperationError::Store(e),
            other => OperationError::Agent(other),
        }
    }
}

impl From<IntentError> for OperationError {
    fn from(e: IntentError) -> Self {
        match e {
            // The store's own text can hold a row's text: answered as the
            // store's failure, with its fixed sentence, also when the agent
            // service's error holds it.
            IntentError::Store(e) | IntentError::Service(ServiceError::Store(e)) => {
                OperationError::Store(e)
            }
            other => OperationError::Intent(other),
        }
    }
}

impl From<MonitorError> for OperationError {
    fn from(e: MonitorError) -> Self {
        OperationError::Monitor(e)
    }
}
