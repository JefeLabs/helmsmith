//! The record of the sign-in service: its settings, as one JSON value under
//! the key [`SIGN_INS_KEY`] of the `settings` table. No migration is its own.
//!
//! The record keeps what it does not know: a member a later build wrote is
//! held in [`SignInsRecord::other`] and written back, so a rollback to this
//! build and a write by it drop nothing.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, Utc};
use helmsmith_protocol::agent::AgentProgram;
use helmsmith_protocol::program::HoldReason;
use helmsmith_protocol::sign_ins::{DEFAULT_INTERVAL_MINS, INTERVAL_CHOICES};
use serde::{Deserialize, Serialize};

use super::assignment::Assignment;
use helmsmith_kernel::store::{Store, StoreError};

/// The `settings` key the record is stored under.
pub const SIGN_INS_KEY: &str = "sign_ins";
/// The version this build writes. Version 3 added [`SignInsRecord::own_folders`]
/// and [`SignInsRecord::moved_from_settled`]; a version 2 record reads with
/// neither.
pub const RECORD_VERSION: u32 = 3;

fn record_version() -> u32 {
    RECORD_VERSION
}

fn default_interval() -> Option<u32> {
    Some(DEFAULT_INTERVAL_MINS)
}

/// The service's settings and whatever else its record holds.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct SignInsRecord {
    #[serde(default = "record_version")]
    pub version: u32,
    /// Minutes between checks; `None` is "Only when asked". Absent: 15.
    /// Read it through [`interval_mins`](Self::interval_mins), which holds
    /// the choices only.
    #[serde(default = "default_interval")]
    pub interval_mins: Option<u32>,
    /// One entry per program word; an entry this build cannot read (or a
    /// program it does not know) is kept as it was and never written over
    /// unless that program is assigned.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub agents: BTreeMap<String, serde_json::Value>,
    /// A program's own sign-in folder where it is not the home's own: the
    /// folder a moved home's program kept signing in from, under the old
    /// home. Keyed by program word, as `agents` is, so an entry of a program
    /// this build does not know is kept as it was.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub own_folders: BTreeMap<String, PathBuf>,
    /// The old home whose move the first start on this home settled: the
    /// folders above are stored once for it, never again (a folder cleared
    /// on purpose stays cleared).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moved_from_settled: Option<PathBuf>,
    /// Every other member, kept as it was read.
    #[serde(flatten)]
    pub other: serde_json::Map<String, serde_json::Value>,
}

impl Default for SignInsRecord {
    fn default() -> SignInsRecord {
        SignInsRecord {
            version: RECORD_VERSION,
            interval_mins: default_interval(),
            agents: BTreeMap::new(),
            own_folders: BTreeMap::new(),
            moved_from_settled: None,
            other: serde_json::Map::new(),
        }
    }
}

/// A label is text a person typed, and `other` may hold what a later build
/// wrote: neither is printed, only how many entries each has.
impl fmt::Debug for SignInsRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignInsRecord")
            .field("version", &self.version)
            .field("interval_mins", &self.interval_mins)
            .field("agents", &self.agents.len())
            .field("own_folders", &self.own_folders.len())
            .field("moved_from_settled", &self.moved_from_settled.is_some())
            .field("other", &self.other.len())
            .finish()
    }
}

impl SignInsRecord {
    /// `interval_mins` when it is one of the choices or `None`; else the
    /// default.
    pub fn interval_mins(&self) -> Option<u32> {
        match self.interval_mins {
            None => None,
            Some(mins) if INTERVAL_CHOICES.contains(&mins) => Some(mins),
            Some(_) => default_interval(),
        }
    }

    /// [`interval_mins`](Self::interval_mins) as a duration.
    pub fn interval(&self) -> Option<Duration> {
        self.interval_mins()
            .map(|mins| Duration::from_secs(u64::from(mins) * 60))
    }

    /// What `program` is assigned. An entry this build cannot read, or none,
    /// is the machine's own sign-in; the entry stays in the record.
    pub fn assignment(&self, program: AgentProgram) -> Assignment {
        self.agents
            .get(program.adapter())
            .and_then(|entry| serde_json::from_value(entry.clone()).ok())
            .unwrap_or_default()
    }

    /// `program`'s stored own folder, if the record holds one.
    pub fn own_folder_of(&self, program: AgentProgram) -> Option<&Path> {
        self.own_folders
            .get(program.adapter())
            .map(PathBuf::as_path)
    }

    /// Stores `folder` as `program`'s own folder.
    pub fn set_own_folder(&mut self, program: AgentProgram, folder: PathBuf) {
        self.own_folders
            .insert(program.adapter().to_owned(), folder);
    }

    /// Forgets `program`'s stored own folder: the home's own is used again.
    pub fn clear_own_folder(&mut self, program: AgentProgram) {
        self.own_folders.remove(program.adapter());
    }

    /// Records `program`'s assignment; every other program's entry stays as
    /// it was read.
    pub fn set_assignment(&mut self, program: AgentProgram, assignment: &Assignment) {
        if let Ok(entry) = serde_json::to_value(assignment) {
            self.agents.insert(program.adapter().to_owned(), entry);
        }
    }
}

/// A record brought up to this build's version, and what its older form held
/// that the record no longer does.
pub struct Upgraded {
    pub record: SignInsRecord,
    /// The hold a version 1 record held (`{"reason", "since"}`), if its reason
    /// is a word this build knows.
    pub legacy_hold: Option<(HoldReason, DateTime<Utc>)>,
}

/// Prints whether there is a hold, never the record.
impl fmt::Debug for Upgraded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Upgraded")
            .field("record", &self.record)
            .field("legacy_hold", &self.legacy_hold.is_some())
            .finish()
    }
}

/// A version 1 record read as version 2: its flat `agents` object is Claude
/// Code's assignment and its `hold` leaves the record (the caller gives it to
/// the program service). A record of version 2 or later is unchanged and
/// has no hold to give. (No build ever wrote version 1: the design's path is
/// kept so its upgrade holds.)
pub fn upgrade(mut record: SignInsRecord) -> Upgraded {
    if record.version != 1 {
        return Upgraded {
            record,
            legacy_hold: None,
        };
    }
    let flat = std::mem::take(&mut record.agents);
    if !flat.is_empty() {
        let entry = serde_json::Value::Object(flat.into_iter().collect());
        record
            .agents
            .insert(AgentProgram::ClaudeCode.adapter().to_owned(), entry);
    }
    let legacy_hold = record.other.remove("hold").and_then(|hold| {
        let reason = hold.get("reason")?.clone();
        let reason = serde_json::from_value::<HoldReason>(reason).ok()?;
        let since = serde_json::from_value::<DateTime<Utc>>(hold.get("since")?.clone()).ok()?;
        (reason != HoldReason::Unrecognised).then_some((reason, since))
    });
    record.version = RECORD_VERSION;
    Upgraded {
        record,
        legacy_hold,
    }
}

/// The record; `None` when there is none.
///
/// # Errors
/// The store's, when the record cannot be read: a caller that would write
/// it back leaves it as it is.
pub async fn try_load(store: &Store) -> Result<Option<SignInsRecord>, StoreError> {
    store.get_setting::<SignInsRecord>(SIGN_INS_KEY).await
}

/// The record, or the default when there is none or it cannot be read (said
/// once at `warn`, by key: nothing of what is stored).
pub async fn load(store: &Store) -> SignInsRecord {
    match try_load(store).await {
        Ok(record) => record.unwrap_or_default(),
        Err(_) => {
            tracing::warn!(
                key = SIGN_INS_KEY,
                "sign-in settings cannot be read; the defaults are used"
            );
            SignInsRecord::default()
        }
    }
}

/// Writes the record.
///
/// # Errors
/// The store's, when the record cannot be written.
pub async fn save(store: &Store, record: &SignInsRecord) -> Result<(), StoreError> {
    store.set_setting(SIGN_INS_KEY, record).await
}

#[cfg(test)]
mod tests {
    use helmsmith_protocol::agent::AgentProgram;
    use helmsmith_protocol::program::HoldReason;
    use helmsmith_protocol::sign_ins::SignInChoice;
    use serde_json::{json, Value};

    use super::*;
    use crate::assignment::Assignment;

    #[test]
    fn own_folders_are_kept_by_program_word_and_an_unknown_one_is_written_back() {
        let read: SignInsRecord = serde_json::from_value(json!({"version": 2,
            "own_folders": {"claude_code": "/path/to/old/claude-config",
                            "future": "/path/to/old/future-home"}}))
        .unwrap();
        assert_eq!(
            read.own_folder_of(AgentProgram::ClaudeCode),
            Some(std::path::Path::new("/path/to/old/claude-config"))
        );
        assert_eq!(read.own_folder_of(AgentProgram::Codex), None);
        assert_eq!(
            read.moved_from_settled, None,
            "an older record is unsettled"
        );
        let mut again = read.clone();
        again.clear_own_folder(AgentProgram::ClaudeCode);
        again.set_own_folder(AgentProgram::Agy, "/path/to/old/agy-home".into());
        again.moved_from_settled = Some("/path/to/old".into());
        let written = serde_json::to_value(&again).unwrap();
        assert_eq!(
            written["own_folders"],
            json!({"agy": "/path/to/old/agy-home", "future": "/path/to/old/future-home"})
        );
        assert_eq!(written["moved_from_settled"], "/path/to/old");
        let empty = serde_json::to_value(SignInsRecord::default()).unwrap();
        assert!(empty.get("own_folders").is_none() && empty.get("moved_from_settled").is_none());
        assert_eq!(empty["version"], 3);
    }

    #[test]
    fn a_missing_interval_is_fifteen_null_is_only_when_asked_and_another_number_the_default() {
        let read = |v: Value| {
            serde_json::from_value::<SignInsRecord>(v)
                .unwrap()
                .interval_mins()
        };
        assert_eq!(read(json!({"version": 2})), Some(15));
        assert_eq!(read(json!({"version": 2, "interval_mins": null})), None);
        assert_eq!(read(json!({"interval_mins": 7})), Some(15));
        assert_eq!(read(json!({"interval_mins": 1440})), Some(1440));
    }

    #[test]
    fn the_interval_is_a_duration_in_minutes() {
        let record = SignInsRecord::default();
        assert_eq!(record.interval(), Some(Duration::from_secs(15 * 60)));
        let off = SignInsRecord {
            interval_mins: None,
            ..SignInsRecord::default()
        };
        assert_eq!(off.interval(), None);
    }

    #[test]
    fn what_a_later_build_keeps_in_the_record_survives_a_write() {
        let stored = json!({"version": 2, "interval_mins": 30, "agents": {"claude_code":
            {"choice": "own_folder", "label": "Max (personal)", "assigned_on": "2026-11-29"}}});
        let mut record: SignInsRecord = serde_json::from_value(stored.clone()).unwrap();
        record.interval_mins = Some(60);
        let written = serde_json::to_value(&record).unwrap();
        assert_eq!(
            (written["agents"].clone(), written["interval_mins"].clone()),
            (stored["agents"].clone(), json!(60))
        );
    }

    #[test]
    fn a_record_keeps_what_it_cannot_read_and_a_version_1_record_is_claude_codes() {
        let record: SignInsRecord = serde_json::from_value(json!({"version": 2, "interval_mins": 30,
            "agents": {"claude_code": {"choice": "own_folder", "label": "Max (personal)", "assigned_on": "2026-11-29"},
                       "codex": {"choice": "teleport"}, "future": {"x": 1}}}))
        .unwrap();
        assert_eq!(
            record.assignment(AgentProgram::ClaudeCode).choice,
            SignInChoice::OwnFolder
        );
        assert_eq!(
            record.assignment(AgentProgram::Codex).choice,
            SignInChoice::Machine
        ); // unreadable: the default
        let mut again = record.clone();
        again.set_assignment(
            AgentProgram::Agy,
            &Assignment {
                choice: SignInChoice::Secrets,
                label: None,
                assigned_on: None,
            },
        );
        let written = serde_json::to_value(&again).unwrap();
        assert_eq!(written["agents"]["codex"], json!({"choice": "teleport"})); // kept as read
        assert_eq!(written["agents"]["future"], json!({"x": 1}));
        let v1: SignInsRecord = serde_json::from_value(json!({"version": 1, "interval_mins": 15,
            "agents": {"choice": "secrets", "label": "API (work)", "assigned_on": "2026-11-29"},
            "hold": {"reason": "refused", "since": "2026-11-29T10:42:07Z"}}))
        .unwrap();
        let up = upgrade(v1);
        assert_eq!(up.record.version, RECORD_VERSION);
        assert_eq!(
            up.record.assignment(AgentProgram::ClaudeCode).choice,
            SignInChoice::Secrets
        );
        assert_eq!(up.legacy_hold.map(|(r, _)| r), Some(HoldReason::Refused));
        assert!(up.record.other.get("hold").is_none());
        assert!(!format!(
            "{:?}",
            upgrade(
                serde_json::from_value(
                    json!({"version": 1, "agents": {"choice": "secrets", "label": "API (work)"}})
                )
                .unwrap()
            )
        )
        .contains("API (work)"));
    }

    #[test]
    fn a_version_1_hold_this_build_cannot_read_is_dropped_and_version_2_is_left_alone() {
        let v1 = |hold: Value| {
            upgrade(serde_json::from_value(json!({"version": 1, "hold": hold})).unwrap())
        };
        assert!(
            v1(json!({"reason": "next_word", "since": "2026-11-29T10:42:07Z"}))
                .legacy_hold
                .is_none()
        );
        assert!(v1(json!({"reason": "refused", "since": "yesterday"}))
            .legacy_hold
            .is_none());
        let v2: SignInsRecord = serde_json::from_value(
            json!({"version": 2, "hold": {"reason": "refused", "since": "2026-11-29T10:42:07Z"}}),
        )
        .unwrap();
        let up = upgrade(v2.clone());
        assert!(up.legacy_hold.is_none());
        assert_eq!(up.record, v2);
    }

    #[tokio::test]
    async fn the_record_lives_in_the_settings_table() {
        let store = Store::open_in_memory().await.unwrap();
        assert_eq!(load(&store).await, SignInsRecord::default());
        save(
            &store,
            &SignInsRecord {
                interval_mins: None,
                ..SignInsRecord::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(load(&store).await.interval_mins(), None);
        store
            .set_setting(SIGN_INS_KEY, &json!("not a record"))
            .await
            .unwrap();
        assert_eq!(load(&store).await, SignInsRecord::default());
    }

    #[tokio::test]
    async fn an_unreadable_record_logs_one_warning_naming_the_key_and_none_of_its_text() {
        let (log, _capturing) = helmsmith_kernel::test_log::Log::capture();
        let store = Store::open_in_memory().await.unwrap();
        store
            .set_setting(
                SIGN_INS_KEY,
                &json!({"version": 2, "interval_mins": "LEAK-5ecret"}),
            )
            .await
            .unwrap();
        assert_eq!(load(&store).await, SignInsRecord::default());
        let lines = log.lines("");
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].contains("WARN"), "{lines:?}");
        assert!(lines[0].contains(SIGN_INS_KEY), "{lines:?}");
        assert!(!lines[0].contains("LEAK-5ecret"), "{lines:?}");
    }
}
