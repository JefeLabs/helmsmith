//! The record a sandbox tool kept of a turn: how much of it is kept and how
//! long it is read for.

use std::time::Duration;

use helmsmith_protocol::sandbox::{RecordState, RecordSummary, UnplacedRoute};
use serde_json::Value;

/// The most entries a stored record holds: every denied one first, then the
/// rest in the tool's order. The summary's counts cover all of them.
pub const MAX_RECORD_ENTRIES: usize = 5_000;

/// The most bytes of a tool's JSON a reader takes in.
pub const RECORD_MAX_BYTES: usize = 16 * 1024 * 1024;

/// The longest a reader waits for a tool's JSON.
pub const RECORD_READ_FOR: Duration = Duration::from_secs(20);

/// A turn's record as it is kept: masked, with the home folder said as `~`,
/// cut to [`MAX_RECORD_ENTRIES`].
pub(crate) struct KeptRecord {
    pub state: RecordState,
    pub summary: RecordSummary,
    pub entries: Vec<Value>,
    pub totals: Option<Value>,
    /// How many entries of the whole record the tool denied.
    pub denied: usize,
}

/// What a turn's record says besides what the tool kept: the names the turn
/// was not given, the names its tool could not place, and what the tool said
/// after the turn.
#[derive(Clone, Default)]
pub(crate) struct TurnNotes {
    pub held_back: Vec<String>,
    pub unplaced: Vec<UnplacedRoute>,
    pub said: Option<String>,
}

// `Debug` prints counts and whether something was said: never a name or a
// sentence.
impl std::fmt::Debug for TurnNotes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TurnNotes")
            .field("held_back", &self.held_back.len())
            .field("unplaced", &self.unplaced.len())
            .field("said", &self.said.is_some())
            .finish()
    }
}
