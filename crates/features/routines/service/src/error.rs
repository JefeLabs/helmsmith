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
    /// Cancel of a run that is not waiting to start, or whose intent started
    /// first.
    #[error("only a run waiting to start can be cancelled")]
    RunNotHeld,
    /// Run now while a run of the routine is waiting or working, or another
    /// routine's run works on its folder: the sentence says which.
    #[error("the routine is working")]
    Working(String),
    /// Run now past a cap: the routine's own (`own`), or the day's 50.
    #[error("a cap was reached")]
    Cap { message: String, own: bool },
    /// The routines' runs are not wired on this daemon.
    #[error("routines' runs are not available")]
    RunsUnavailable,
    /// A work read's deadline passed before any run was known.
    #[error("the runs' work could not be read in time")]
    WorkTooLong,
    /// A range's day starts that cannot be read: the route's sentence.
    #[error("the day starts were refused")]
    BadStarts(&'static str),
    /// A range's schedule read missed its deadline.
    #[error("the routines' times could not be read in time")]
    ScheduleReadSlow,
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
