//! Resource and usage limits on the queue: the machine's CPU, memory and
//! disk space, the tokens the agent CLI's runs report per day and per week,
//! and the plan's own rate limit.
//!
//! A **limit** is a number the owner sets in the agent defaults; every limit
//! is off unless set. A **hold** is a limit crossed now: while one is on,
//! queued intents it applies to wait to start. Nothing stops, pauses or
//! slows a turn already running.
//!
//! This module reads the time through a [`WallClock`] and the machine through
//! a [`MachineProbe`], so tests decide both. The [`LimitsMonitor`] samples the
//! machine, answers the queue's [`StartGate`] and publishes the status. With
//! the programs' holds, and the usage's, the plan's and the holds' rows.

pub use helmsmith_kernel::clock;
pub mod monitor;
pub use helmsmith_kernel::probe;
pub mod program_hold;
pub mod rules;
#[cfg(all(test, feature = "test-util"))]
mod tests;

/// The usage's, the plan's and the programs' holds' rows in the daemon's
/// state database.
pub mod rows {
    pub mod limits;
    pub mod program_holds;
}

use std::collections::HashSet;

use helmsmith_protocol::agent::AgentProgram;
use helmsmith_protocol::ids::RepoId;
use helmsmith_protocol::limits::Hold;

#[cfg(feature = "test-util")]
pub use clock::FixedClock;
pub use clock::{day_of, first_moment, week_of, Period, SystemClock, WallClock};
pub use monitor::{Kick, LimitsMonitor, RepoFolders, SamplerHandle, SAMPLE_EVERY};
#[cfg(feature = "test-util")]
pub use probe::ScriptedProbe;
pub use probe::{MachineProbe, SysinfoProbe};

/// What may start now: the answer both places that decide a start ask for.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StartGate {
    /// Holds on every queued intent. Not empty: nothing starts.
    pub all: Vec<Hold>,
    /// Repositories whose disk is under the floor.
    pub repos: HashSet<RepoId>,
    /// Programs a plan hold keeps waiting: their queued intents take no slot.
    pub programs: HashSet<AgentProgram>,
}

/// `PROGRAM's plan limits could not be read. Check again to try again.`
pub fn plan_unread(program: AgentProgram) -> String {
    format!(
        "{}'s plan limits could not be read. Check again to try again.",
        program.name()
    )
}
