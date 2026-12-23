//! Why a routine's change or read was refused.

use helmsmith_kernel::store::StoreError;
use helmsmith_protocol::routine::{RoutineField, RoutineProblem};

/// A refusal of the routines service. Its sentences can quote a label or a
/// zone a person typed, so none of it is ever logged but a store failure's
/// class.
#[derive(Debug, thiserror::Error)]
pub enum RoutineError {
    /// A rule of the routine refused it, on `field`.
    #[error("the routine was refused")]
    Bad {
        field: RoutineField,
        message: String,
    },
    /// The schedule's check refused it.
    #[error("the schedule was refused")]
    BadSchedule(RoutineProblem),
    #[error("no such routine")]
    NotFound,
    /// A history page's `before` is not one of the routine's runs.
    #[error("no such run of this routine")]
    RunNotFound,
    /// A newer build made the routine: it is not changed here.
    #[error("the routine was made by a newer build")]
    Newer,
    #[error("this runtime keeps no more routines")]
    Full,
    #[error("store error")]
    Store(#[from] StoreError),
}

impl RoutineError {
    pub(crate) fn bad(field: RoutineField, message: impl Into<String>) -> RoutineError {
        RoutineError::Bad {
            field,
            message: message.into(),
        }
    }
}
