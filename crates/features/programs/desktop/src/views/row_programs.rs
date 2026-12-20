//! What the agents pane, the chat view and the Intents pane know of the
//! runtime's programs: they read its programs status, its agent defaults,
//! its limits status and the connection's clock through [`row_programs`].

use chrono::Utc;
use helmsmith_protocol::intent::AgentDefaults;
use helmsmith_protocol::limits::LimitsStatus;
use helmsmith_protocol::program::ProgramsStatus;

use crate::programs_vm::RowPrograms;
use crate::programs_vm::{program_notes, program_warnings, where_of};
use crate::shell_state::{ConnectionState, WorkspaceMeta};

/// What the runtime's daemon has said of its programs, as read now: its
/// programs status, its agent defaults and its limits status, each `None`
/// until read.
#[derive(Clone, Copy, Default)]
pub struct ProgramsNow<'a> {
    status: Option<&'a ProgramsStatus>,
    defaults: Option<&'a AgentDefaults>,
    limits: Option<&'a LimitsStatus>,
}

impl<'a> ProgramsNow<'a> {
    /// The programs status, the agent defaults and the limits status, as
    /// read now.
    pub fn new(
        status: Option<&'a ProgramsStatus>,
        defaults: Option<&'a AgentDefaults>,
        limits: Option<&'a LimitsStatus>,
    ) -> Self {
        Self {
            status,
            defaults,
            limits,
        }
    }
}

/// What the rows and the cards know of the programs now: the runtime's
/// default program once its agent defaults are read, and each program's
/// warning ([`program_warnings`], a hold's time read against the
/// connection's clock) and note ([`program_notes`]).
pub fn row_programs(
    meta: &WorkspaceMeta,
    now: ProgramsNow<'_>,
    connection: &ConnectionState,
) -> RowPrograms {
    let zone = connection.zone();
    RowPrograms {
        default: now.defaults.map(|defaults| defaults.program),
        warnings: program_warnings(
            now.status,
            &where_of(meta.shown_runtime()),
            now.limits,
            connection.now().with_timezone(&Utc),
            &*zone,
        ),
        notes: program_notes(now.status),
    }
}
