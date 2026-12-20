//! A sandboxed agent's records as the bar above its chat and the record sheet show them: the
//! line each tool's record gives a turn, what followed the turn, what was held back and not
//! placed, what the tool records, the entries with the `Denied only` filter, a blocked host's
//! terminal command, and the place line of a Docker Sandboxes worktree agent. Values are shown
//! as the daemon stored them: it masked them and wrote the home folder as `~`.

use chrono::FixedOffset;
use helmsmith_protocol::agent::{Agent, Repo};
use helmsmith_protocol::sandbox::{
    held_back_sentence, record_unreadable, unplaced_sentences, RecordState, RecordSummary,
    SandboxKind, SandboxRecordRow,
};
use serde_json::Value;

use helmsmith_desktop_model::times::created_text;

use crate::sandbox_vm::records_text;

/// The sheet's filter that keeps the denied entries only.
pub const DENIED_ONLY_LABEL: &str = "Denied only";
/// The record sheet's title.
pub const SHEET_TITLE: &str = "Sandbox records";
/// What the sheet says for an agent with no record.
pub const NO_RECORDS_TEXT: &str = "No turn of this agent has a record yet.";
/// What the sheet says of a record whose entries were cut at the most a record keeps.
pub const TRUNCATED_TEXT: &str =
    "This record holds its first 5,000 entries, denied ones first; the counts cover them all.";
/// The entries' columns, in the order the sheet draws them.
pub const COLUMNS: [&str; 6] = ["Time", "Result", "Action", "What", "Rule", "Reason"];
/// The name of the box of the chosen record's entries, which takes the keyboard.
pub const ENTRIES_LABEL: &str = "The record's entries";
/// What a blocked Docker Sandboxes entry says when no command can be given for it.
pub const BLOCKED_TEXT: &str = "Blocked: no rule allows it.";

/// The summary's count of `outcome` among the entries of `kind`; 0 when it has none.
fn count(summary: &RecordSummary, kind: &str, outcome: &str) -> u64 {
    summary
        .counts
        .get(kind)
        .and_then(|outcomes| outcomes.get(outcome))
        .copied()
        .unwrap_or(0)
}

/// The line a record gives its turn: `Strands Box: ALLOWED allowed, DENIED denied.` or
/// `Docker Sandboxes: HOSTS hosts, BLOCKED blocked.` (`1 host` for one). A record that could
/// not be read says its own sentence ([`record_unreadable`]'s when it kept none).
pub fn record_line(row: &SandboxRecordRow) -> String {
    let summary = &row.summary;
    if row.state == RecordState::Unreadable {
        return summary
            .sentence
            .clone()
            .unwrap_or_else(|| record_unreadable(row.provider));
    }
    let label = row.provider.label();
    match row.provider {
        SandboxKind::StrandsBox => format!(
            "{label}: {} allowed, {} denied.",
            count(summary, "result", "permit"),
            count(summary, "result", "deny")
        ),
        SandboxKind::DockerSandboxes => {
            let blocked = count(summary, "hosts", "blocked");
            let hosts = count(summary, "hosts", "allowed").saturating_add(blocked);
            let noun = if hosts == 1 { "host" } else { "hosts" };
            format!("{label}: {hosts} {noun}, {blocked} blocked.")
        }
    }
}

/// What followed a turn and what its agent was not given, as sentences.
#[derive(Clone, PartialEq, Eq)]
pub struct RecordNotesVm {
    /// What the tool said followed the turn, such as where the work's branch is now.
    pub said: Option<String>,
    /// The variables the agent was not given ([`held_back_sentence`]).
    pub held_back: Option<String>,
    /// The routes the tool could not place ([`unplaced_sentences`]).
    pub unplaced: Vec<String>,
}

// The sentences name variables and branches: `Debug` prints whether each is there and how many
// unplaced sentences there are.
impl std::fmt::Debug for RecordNotesVm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RecordNotesVm")
            .field("said", &self.said.is_some())
            .field("held_back", &self.held_back.is_some())
            .field("unplaced", &self.unplaced.len())
            .finish()
    }
}

/// The notes of `row`'s turn.
pub fn record_notes(row: &SandboxRecordRow) -> RecordNotesVm {
    let summary = &row.summary;
    RecordNotesVm {
        said: summary.said.clone(),
        held_back: held_back_sentence(&summary.held_back),
        unplaced: unplaced_sentences(row.provider, &summary.unplaced),
    }
}

/// The head of a record in the sheet: what its tool records, its notes, whether its entries
/// were cut, and what the tool said of the record.
#[derive(Clone, PartialEq, Eq)]
pub struct RecordHeaderVm {
    /// What the tool records of a turn ([`records_text`]).
    pub records: &'static str,
    pub notes: RecordNotesVm,
    /// Whether to say [`TRUNCATED_TEXT`].
    pub truncated: bool,
    /// The tool's note on the record.
    pub note: Option<String>,
}

// `Debug` prints the notes' flags and count, whether the entries were cut and whether there is
// a note: never a sentence.
impl std::fmt::Debug for RecordHeaderVm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RecordHeaderVm")
            .field("notes", &self.notes)
            .field("truncated", &self.truncated)
            .field("note", &self.note.is_some())
            .finish_non_exhaustive()
    }
}

/// The head of `row`'s record.
pub fn record_header(row: &SandboxRecordRow) -> RecordHeaderVm {
    RecordHeaderVm {
        records: records_text(row.provider),
        notes: record_notes(row),
        truncated: row.summary.truncated,
        note: row.summary.note.clone(),
    }
}

/// One entry of a record, a value per column.
#[derive(Clone, PartialEq, Eq)]
pub struct EntryVm {
    pub time: String,
    pub result: String,
    pub action: String,
    pub what: String,
    pub rule: String,
    pub reason: String,
    /// The tool denied it (Strands Box) or blocked it (Docker Sandboxes).
    pub denied: bool,
    /// Under a blocked Docker Sandboxes entry: the design's command that allows its host, or
    /// [`BLOCKED_TEXT`] alone ([`blocked_text`]).
    pub blocked: Option<String>,
    /// The command of `blocked`'s sentence alone, without its full stop, for a person to copy;
    /// `None` when the sentence gives none.
    pub command: Option<String>,
}

// An entry names hosts, commands, files and its sandbox: `Debug` prints whether it was denied
// and whether it has a blocked line.
impl std::fmt::Debug for EntryVm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EntryVm")
            .field("denied", &self.denied)
            .field("blocked", &self.blocked.is_some())
            .finish_non_exhaustive()
    }
}

/// The member `name` of `entry` as text: empty when it is missing or not a string.
fn member(entry: &Value, name: &str) -> String {
    entry
        .get(name)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// A Strands Box entry: What is its `resource`; denied when its `result` is `deny`.
fn box_entry(entry: &Value) -> EntryVm {
    let result = member(entry, "result");
    EntryVm {
        time: member(entry, "time"),
        denied: result == "deny",
        result,
        action: member(entry, "action"),
        what: member(entry, "resource"),
        rule: member(entry, "rule"),
        reason: member(entry, "reason"),
        blocked: None,
        command: None,
    }
}

/// A Docker Sandboxes entry: What is `HOST (COUNT)` (the host alone when it has no count),
/// Action its `proxy_type`; blocked when its `result` is `blocked`, with [`blocked_text`] for
/// its host and the sandbox it names, and that sentence's command.
fn docker_entry(entry: &Value) -> EntryVm {
    let result = member(entry, "result");
    let host = member(entry, "host");
    let what = match entry.get("count").and_then(Value::as_u64) {
        Some(requests) => format!("{host} ({requests})"),
        None => host.clone(),
    };
    let denied = result == "blocked";
    let sandbox = entry.get("sandbox").and_then(Value::as_str);
    let command = denied.then(|| blocked_command(sandbox, &host)).flatten();
    let blocked = denied.then(|| blocked_sentence(command.as_deref()));
    EntryVm {
        time: member(entry, "time"),
        result,
        action: member(entry, "proxy_type"),
        what,
        rule: member(entry, "rule"),
        reason: member(entry, "reason"),
        denied,
        blocked,
        command,
    }
}

/// The entries of a record of `kind`, in the order kept, each member read by name; with
/// `denied_only`, the denied ones alone.
pub fn record_entries(kind: SandboxKind, entries: &[Value], denied_only: bool) -> Vec<EntryVm> {
    entries
        .iter()
        .map(|entry| match kind {
            SandboxKind::StrandsBox => box_entry(entry),
            SandboxKind::DockerSandboxes => docker_entry(entry),
        })
        .filter(|entry| entry.denied || !denied_only)
        .collect()
}

/// ASCII letters, digits, `.` and `-`; labels of 1 to 63 characters, none starting or ending
/// with `-`; at most 253 characters in all.
pub fn is_plain_host(host: &str) -> bool {
    host.len() <= 253
        && host.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
}

/// `sa-` followed by one or more lowercase letters, digits and `-`: a name sbx gives.
pub fn is_sandbox_name(name: &str) -> bool {
    name.strip_prefix("sa-").is_some_and(|rest| {
        !rest.is_empty()
            && rest
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    })
}

/// The design's command that allows `host` for the sandbox `sandbox`, when `host` is a plain
/// host name and `sandbox` a sandbox's name; `None` otherwise: the host comes from a log the
/// agent can write to, and a person pastes the command into a shell.
fn blocked_command(sandbox: Option<&str>, host: &str) -> Option<String> {
    sandbox
        .filter(|name| is_sandbox_name(name) && is_plain_host(host))
        .map(|name| format!("sbx policy allow network --sandbox {name} {host}"))
}

/// The design's sentence with the command that allows `host` for the sandbox `sandbox`, when
/// `host` is a plain host name and `sandbox` a sandbox's name, else `BLOCKED_TEXT`.
pub fn blocked_text(sandbox: Option<&str>, host: &str) -> String {
    blocked_sentence(blocked_command(sandbox, host).as_deref())
}

/// The design's sentence with `command` when there is one, else `BLOCKED_TEXT`.
fn blocked_sentence(command: Option<&str>) -> String {
    match command {
        Some(command) => {
            format!("{BLOCKED_TEXT} To allow it for this agent, run in a terminal: {command}.")
        }
        None => BLOCKED_TEXT.to_owned(),
    }
}

/// A record's row in the sheet: when its turn ended, in `offset`, then its line.
pub fn row_label(row: &SandboxRecordRow, offset: FixedOffset) -> String {
    format!(
        "{} · {}",
        created_text(row.ended_at, offset),
        record_line(row)
    )
}

/// Where a Docker Sandboxes worktree agent's work is, for the bar: `BRANCH in PATH (in its
/// sandbox)`, PATH its repository's path as the app has it. `None` for any other agent, and
/// without the repository.
pub fn place_line(agent: &Agent, repo: Option<&Repo>) -> Option<String> {
    if agent.sandbox.map(|sandbox| sandbox.provider) != Some(SandboxKind::DockerSandboxes) {
        return None;
    }
    let branch = agent.branch.as_deref()?;
    let repo = repo?;
    Some(format!(
        "{branch} in {} (in its sandbox)",
        repo.path.display()
    ))
}
