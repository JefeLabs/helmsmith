//! What the agents pane, the chat view and the Intents pane know of the
//! runtime's programs: they read its programs status, its agent defaults and
//! the connection's clock through [`row_programs`].

use chrono::Utc;

use crate::programs_vm::{program_notes, program_warnings};
use crate::shell_state::{ConnectionState, IntentsState, WorkspaceMeta};
use crate::sign_ins_vm::where_of;
use crate::view_models::RowPrograms;

/// What the rows and the cards know of the programs now: the runtime's
/// default program once its agent defaults are read, and each program's
/// warning ([`program_warnings`], a hold's time read against the
/// connection's clock) and note ([`program_notes`]).
pub(crate) fn row_programs(
    meta: &WorkspaceMeta,
    intents: &IntentsState,
    connection: &ConnectionState,
) -> RowPrograms {
    let status = intents.programs();
    let zone = connection.zone();
    RowPrograms {
        default: intents.agent_defaults().map(|defaults| defaults.program),
        warnings: program_warnings(
            status,
            &where_of(meta.shown_runtime()),
            intents.limits(),
            connection.now().with_timezone(&Utc),
            &*zone,
        ),
        notes: program_notes(status),
    }
}
