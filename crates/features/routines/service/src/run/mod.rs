//! A routine's runs: the shared gate's checks, the Solo carrier, held runs and
//! Run now.

pub(crate) mod carry;
pub(crate) mod compose;
pub(crate) mod decide;
#[cfg(any(test, feature = "test-util"))]
pub mod fakes;
pub mod held;
pub(crate) mod now;
mod other;
pub mod ports;
pub mod work;

pub use decide::RoutineRuns;
pub use held::RELEASE_SPACING;
pub use ports::{
    FolderHolder, RunGate, RunIntent, RunParts, SoloRuns, SoloStart, WorkReads, WorkSeen,
};
pub use work::{WORK_READS_AT_ONCE, WORK_READ_WITHIN};

#[cfg(test)]
mod tests;
