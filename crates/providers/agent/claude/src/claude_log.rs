//! Claude Code's session log, read for CLI mode: what the person and the
//! agent did in an interactive session, as the entries the chat imports
//! when CLI ends.
//!
//! The reader keeps only the fields it uses. A line's account keys and its
//! working folder (`account`, `accountUuid`, `organizationUuid`,
//! `credential`, `cwd`) are skipped as they are parsed, at any depth, and
//! are never kept, logged or passed on.

use std::collections::{HashMap, HashSet};
use std::fmt;

use chrono::{DateTime, Utc};
use helmsmith_contracts::agent::HarnessEvent;
use helmsmith_protocol::limits::TurnUsage;
use serde::de::{self, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::Deserialize;
use serde_json::{json, Map, Number, Value};

use crate::claude_cards::{str_at, Cards, TurnFacts};

/// What a session's log says was done in CLI. `Debug` prints counts only.
#[derive(Clone, PartialEq)]
pub struct CliLog {
    /// What was done since the open, in the order it was done.
    pub entries: Vec<CliEntry>,
    /// The session CLI ended on: the one the log's lines name, empty when
    /// no line names one (the caller knows the session whose log it read).
    pub ended_on: String,
    /// The sum over every assistant message written since the open,
    /// whatever its branch, each message once.
    pub usage: TurnUsage,
}

/// One thing done in CLI. `Debug` prints its kind and counts, never its id
/// or its text.
#[derive(Clone, PartialEq)]
pub struct CliEntry {
    /// The log line's own id, or a notice's fixed id.
    pub id: String,
    /// The session whose log holds it.
    pub session: String,
    /// When the log line was written.
    pub at: DateTime<Utc>,
    pub kind: CliEntryKind,
}

/// What one entry of CLI is.
#[derive(Clone, PartialEq)]
pub enum CliEntryKind {
    /// What the person typed.
    Prompt { text: String },
    /// What the agent did: its text, thoughts and tool calls, as a turn's
    /// lines give them.
    Events(Vec<HarnessEvent>),
    /// The session was rewound past what the chat holds.
    Rewound,
    /// The session's context was compacted.
    Compacted,
    /// The context was cleared, and CLI went on in a session that names
    /// this one.
    Cleared,
    /// CLI left the session for one no log names.
    Moved,
    /// CLI ended while the agent had not replied to the last prompt.
    Cut,
}

impl fmt::Debug for CliLog {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CliLog")
            .field("entries", &self.entries.len())
            .field("usage", &self.usage)
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for CliEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CliEntry")
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for CliEntryKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CliEntryKind::Prompt { text } => {
                f.debug_struct("Prompt").field("text", &text.len()).finish()
            }
            CliEntryKind::Events(events) => f.debug_tuple("Events").field(&events.len()).finish(),
            CliEntryKind::Rewound => f.write_str("Rewound"),
            CliEntryKind::Compacted => f.write_str("Compacted"),
            CliEntryKind::Cleared => f.write_str("Cleared"),
            CliEntryKind::Moved => f.write_str("Moved"),
            CliEntryKind::Cut => f.write_str("Cut"),
        }
    }
}

/// What one session's log says was done since `opened_at`, after the entry
/// `after` of this session when an earlier import read up to it.
///
/// - **The live branch** is read: from the last line back by each line's
///   parent (across a compaction by its logical parent) to the first line
///   written after `after`, or at or after the open without one. Lines off
///   that branch make no entry.
/// - **A rewind:** when `after`, or without it the last line written before
///   the open, is not on the live branch, a [`CliEntryKind::Rewound`] comes
///   first (its id `rewound#<that line>`), then the branch from the open. An
///   `after` that names no line of the log reads as none.
/// - **The mapping:** a prompt the person typed is a
///   [`CliEntryKind::Prompt`]; an assistant line is the events a turn's lines
///   give for its text, thoughts and tool calls, through [`Cards`]; a line of
///   tool results is their calls' ends; the compaction's summary is a
///   [`CliEntryKind::Compacted`]. Meta lines, slash commands and what they
///   print, sub-agents' lines and every other kind make no entry.
/// - **A hang-up mid-reply** leaves the last prompt with no assistant line
///   after it: a [`CliEntryKind::Cut`] follows it (its id `cut#<the last
///   entry>`).
/// - **Usage** is summed over every assistant line written since the open,
///   on any branch and a sub-agent's too, each message once by its id.
/// - A line that does not parse is skipped, and logged by count only.
pub fn read_session_log(
    text: &str,
    facts: TurnFacts,
    after: Option<&str>,
    opened_at: DateTime<Utc>,
) -> CliLog {
    let lines = parse(text);
    let ended_on = lines
        .iter()
        .rev()
        .find_map(|line| line.session_id.clone())
        .unwrap_or_default();
    let (rewound, read) = to_read(&lines, after, opened_at);
    let mut reader = Reader {
        cards: Cards::new(facts),
        entries: Vec::new(),
        session: ended_on.clone(),
        prompted: false,
        replied: false,
    };
    if let Some(reference) = rewound {
        let at = read.first().and_then(|line| line.timestamp);
        reader.notice(
            format!("rewound#{reference}"),
            at.unwrap_or(opened_at),
            CliEntryKind::Rewound,
        );
    }
    for line in read {
        reader.read(line);
    }
    CliLog {
        entries: reader.finish(),
        ended_on,
        usage: usage_since(&lines, opened_at),
    }
}

/// How many lines of a log's head are read for its `derived-from` entry.
pub const LINK_LINES: usize = 200;

/// The sessions a log's `derived-from` entry names (its `sessions[].id`
/// whose `type` is `claude_code_session` and `via` is `clear` or `resume`),
/// read from its first [`LINK_LINES`] lines only and up to that entry.
/// Claude Code writes it at the head of the session a `/clear` begins,
/// naming the session cleared, and in a session an in-CLI `/resume` goes
/// back to, naming the one it came from.
pub fn derived_from(head: &str) -> Vec<String> {
    head.lines()
        .take(LINK_LINES)
        .filter_map(|line| serde_json::from_str::<LinkLine>(line).ok())
        .find(|line| line.kind == "derived-from")
        .map(|line| line.sessions.into_iter().filter_map(Named::link).collect())
        .unwrap_or_default()
}

/// The sessions adopted from `known` on, in the order each was adopted:
/// `known`, then each candidate whose own links ([`derived_from`]) name a
/// session already adopted, until no other one does. A candidate is
/// `(session, links)`, one per log of the agent's own project folder
/// written since the open. A session is never adopted by its time, its name
/// or what it holds: a sidekick's or the person's own session names none of
/// the agent's, and is never adopted.
pub fn adopted(known: &str, candidates: &[(String, Vec<String>)]) -> Vec<String> {
    let mut chain = vec![known.to_owned()];
    while let Some((session, _)) = candidates.iter().find(|(session, links)| {
        !chain.contains(session) && links.iter().any(|link| chain.contains(link))
    }) {
        chain.push(session.clone());
    }
    chain
}

/// The keys never read from a log line, at any depth: the account's and the
/// working folder.
const NEVER_READ: [&str; 5] = [
    "account",
    "accountUuid",
    "organizationUuid",
    "credential",
    "cwd",
];

/// How a user line's text starts when the person did not type it to the
/// agent: a slash command's echo and what it printed, a shell command's,
/// and the program's note of an interruption.
const NOT_TYPED: [&str; 10] = [
    "<command-name>",
    "<command-message>",
    "<command-args>",
    "<local-command-stdout>",
    "<local-command-stderr>",
    "<local-command-caveat>",
    "<bash-input>",
    "<bash-stdout>",
    "<bash-stderr>",
    "[Request interrupted by user",
];

/// The fields of a log line the reader uses; every other is skipped.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Line {
    #[serde(rename = "type", default)]
    kind: String,
    uuid: Option<String>,
    parent_uuid: Option<String>,
    /// A compaction's boundary: the line it follows, its parent being none.
    logical_parent_uuid: Option<String>,
    session_id: Option<String>,
    timestamp: Option<DateTime<Utc>>,
    #[serde(default)]
    is_sidechain: bool,
    #[serde(default)]
    is_meta: bool,
    #[serde(default)]
    is_compact_summary: bool,
    /// A message of another shape (another kind of line's) reads as none.
    #[serde(default, deserialize_with = "lenient")]
    message: Option<Message>,
    tool_use_result: Option<Scrubbed>,
}

/// A `T` when the value has its shape, else none; never an error. What is
/// read is scrubbed first.
fn lenient<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: for<'a> Deserialize<'a>,
{
    let Scrubbed(value) = Scrubbed::deserialize(deserializer)?;
    Ok(T::deserialize(value).ok())
}

/// The fields of a line's message the reader uses.
#[derive(Deserialize)]
struct Message {
    id: Option<String>,
    content: Option<Scrubbed>,
    usage: Option<Usage>,
}

/// A message's tokens.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Usage {
    input_tokens: u64,
    output_tokens: u64,
    cache_creation_input_tokens: u64,
    cache_read_input_tokens: u64,
}

/// The fields of a `derived-from` line the reader uses.
#[derive(Deserialize)]
struct LinkLine {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    sessions: Vec<Named>,
}

/// A session a `derived-from` line names: the kind of session, and the way
/// CLI came from it (`clear` or `resume`).
#[derive(Deserialize)]
struct Named {
    #[serde(rename = "type", default)]
    kind: String,
    id: Option<String>,
    #[serde(default)]
    via: String,
}

impl Named {
    /// The session it names, when it is a Claude Code session left by a
    /// `/clear` or an in-CLI `/resume`; a kind or a way not known names
    /// none.
    fn link(self) -> Option<String> {
        let known_way = matches!(self.via.as_str(), "clear" | "resume");
        (self.kind == "claude_code_session" && known_way)
            .then_some(self.id)
            .flatten()
    }
}

/// JSON as written, without the members [`NEVER_READ`] names at any depth:
/// their values are skipped as they are parsed, never kept.
struct Scrubbed(Value);

impl<'de> Deserialize<'de> for Scrubbed {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(ScrubbedVisitor).map(Scrubbed)
    }
}

/// Builds a [`Scrubbed`] value.
struct ScrubbedVisitor;

impl<'de> Visitor<'de> for ScrubbedVisitor {
    type Value = Value;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON value")
    }

    fn visit_bool<E: de::Error>(self, v: bool) -> Result<Value, E> {
        Ok(Value::Bool(v))
    }

    fn visit_i64<E: de::Error>(self, v: i64) -> Result<Value, E> {
        Ok(Value::from(v))
    }

    fn visit_u64<E: de::Error>(self, v: u64) -> Result<Value, E> {
        Ok(Value::from(v))
    }

    fn visit_f64<E: de::Error>(self, v: f64) -> Result<Value, E> {
        Ok(Number::from_f64(v).map_or(Value::Null, Value::Number))
    }

    fn visit_str<E: de::Error>(self, v: &str) -> Result<Value, E> {
        Ok(Value::String(v.to_owned()))
    }

    fn visit_string<E: de::Error>(self, v: String) -> Result<Value, E> {
        Ok(Value::String(v))
    }

    fn visit_unit<E: de::Error>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_none<E: de::Error>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_some<D: Deserializer<'de>>(self, deserializer: D) -> Result<Value, D::Error> {
        Scrubbed::deserialize(deserializer).map(|Scrubbed(value)| value)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let mut items = Vec::new();
        while let Some(Scrubbed(item)) = seq.next_element()? {
            items.push(item);
        }
        Ok(Value::Array(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let mut object = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if NEVER_READ.contains(&key.as_str()) {
                map.next_value::<IgnoredAny>()?;
            } else {
                let Scrubbed(value) = map.next_value()?;
                object.insert(key, value);
            }
        }
        Ok(Value::Object(object))
    }
}

/// The lines of `text` that parse; the others are counted and logged by
/// count only.
fn parse(text: &str) -> Vec<Line> {
    let mut unread = 0_usize;
    let lines = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .filter_map(|line| {
            serde_json::from_str::<Line>(line)
                .map_err(|_| unread += 1)
                .ok()
        })
        .collect();
    if unread > 0 {
        tracing::warn!(lines = unread, "claude_log_lines_unread");
    }
    lines
}

/// Whether `line` was written at or after `opened_at`.
fn written_since(line: &Line, opened_at: DateTime<Utc>) -> bool {
    line.timestamp.is_some_and(|at| at >= opened_at)
}

/// Whether `line` can be on the session's branches: it has an id, and is no
/// sub-agent's.
fn on_a_branch(line: &Line) -> bool {
    line.uuid.is_some() && !line.is_sidechain
}

/// The line a rewind is told by when it is off the live branch, and the
/// lines of that branch to read.
fn to_read<'l>(
    lines: &'l [Line],
    after: Option<&str>,
    opened_at: DateTime<Utc>,
) -> (Option<String>, Vec<&'l Line>) {
    let by_id: HashMap<&str, &Line> = lines
        .iter()
        .filter(|line| on_a_branch(line))
        .filter_map(|line| Some((line.uuid.as_deref()?, line)))
        .collect();
    let branch = live_branch(lines, &by_id);
    let reference = after
        .filter(|after| by_id.contains_key(after))
        .map(str::to_owned)
        .or_else(|| {
            lines
                .iter()
                .rev()
                .filter(|line| on_a_branch(line))
                .find(|line| line.timestamp.is_some_and(|at| at < opened_at))
                .and_then(|line| line.uuid.clone())
        });
    let start = reference.as_deref().and_then(|reference| {
        branch
            .iter()
            .position(|line| line.uuid.as_deref() == Some(reference))
    });
    let read = branch
        .iter()
        .skip(start.map_or(0, |at| at + 1))
        .copied()
        .filter(|line| written_since(line, opened_at))
        .collect();
    let rewound = match start {
        Some(_) => None,
        None => reference,
    };
    (rewound, read)
}

/// The live branch, first line first: from the last line that can be on a
/// branch back by each line's parent, or its logical parent across a
/// compaction.
fn live_branch<'l>(lines: &'l [Line], by_id: &HashMap<&str, &'l Line>) -> Vec<&'l Line> {
    let mut branch = Vec::new();
    let mut seen = HashSet::new();
    let mut next = lines.iter().rev().find(|line| on_a_branch(line));
    while let Some(line) = next {
        let Some(id) = line.uuid.as_deref() else {
            break;
        };
        if !seen.insert(id) {
            break;
        }
        branch.push(line);
        next = [&line.parent_uuid, &line.logical_parent_uuid]
            .into_iter()
            .flatten()
            .find_map(|parent| by_id.get(parent.as_str()).copied());
    }
    branch.reverse();
    branch
}

/// The usage of every assistant line written since `opened_at`, each
/// message once by its id.
fn usage_since(lines: &[Line], opened_at: DateTime<Utc>) -> TurnUsage {
    let mut seen = HashSet::new();
    let mut usage = TurnUsage::default();
    for line in lines
        .iter()
        .filter(|line| line.kind == "assistant" && written_since(line, opened_at))
    {
        let Some(message) = &line.message else {
            continue;
        };
        let Some(tokens) = &message.usage else {
            continue;
        };
        if message.id.as_deref().is_some_and(|id| !seen.insert(id)) {
            continue;
        }
        usage.input_tokens = usage.input_tokens.saturating_add(tokens.input_tokens);
        usage.output_tokens = usage.output_tokens.saturating_add(tokens.output_tokens);
        usage.cache_creation_tokens = usage
            .cache_creation_tokens
            .saturating_add(tokens.cache_creation_input_tokens);
        usage.cache_read_tokens = usage
            .cache_read_tokens
            .saturating_add(tokens.cache_read_input_tokens);
    }
    usage
}

/// The entries of one read, as its lines come.
struct Reader {
    cards: Cards,
    entries: Vec<CliEntry>,
    /// The session of an entry whose line names none.
    session: String,
    /// Whether a prompt was read.
    prompted: bool,
    /// Whether an assistant line came after the last prompt.
    replied: bool,
}

impl Reader {
    /// The entry of `line`, when it makes one.
    fn read(&mut self, line: &Line) {
        let (Some(id), Some(at)) = (line.uuid.clone(), line.timestamp) else {
            return;
        };
        let kind = match line.kind.as_str() {
            "user" if line.is_meta => None,
            "user" if line.is_compact_summary => Some(CliEntryKind::Compacted),
            "user" => self.user(line),
            "assistant" => {
                self.replied = true;
                self.assistant(line)
            }
            _ => None,
        };
        let Some(kind) = kind else {
            return;
        };
        if matches!(kind, CliEntryKind::Prompt { .. }) {
            self.prompted = true;
            self.replied = false;
        }
        self.entries.push(CliEntry {
            id,
            session: line
                .session_id
                .clone()
                .unwrap_or_else(|| self.session.clone()),
            at,
            kind,
        });
    }

    /// A notice no line makes.
    fn notice(&mut self, id: String, at: DateTime<Utc>, kind: CliEntryKind) {
        self.entries.push(CliEntry {
            id,
            session: self.session.clone(),
            at,
            kind,
        });
    }

    /// The entries, with the cut after a last prompt that had no reply.
    fn finish(mut self) -> Vec<CliEntry> {
        if self.prompted && !self.replied {
            if let Some(last) = self.entries.last() {
                let cut = CliEntry {
                    id: format!("cut#{}", last.id),
                    session: last.session.clone(),
                    at: last.at,
                    kind: CliEntryKind::Cut,
                };
                self.entries.push(cut);
            }
        }
        self.entries
    }

    /// A user line: what the person typed, or a line of tool results.
    fn user(&mut self, line: &Line) -> Option<CliEntryKind> {
        match content_of(line)? {
            Value::String(text) => typed(text),
            Value::Array(blocks)
                if blocks
                    .iter()
                    .any(|block| str_at(block, "type") == Some("tool_result")) =>
            {
                let mut results = Map::new();
                results.insert("type".into(), json!("user"));
                results.insert("message".into(), json!({ "content": blocks }));
                if let Some(Scrubbed(result)) = &line.tool_use_result {
                    results.insert("tool_use_result".into(), result.clone());
                }
                events(self.cards.line(&Value::Object(results)))
            }
            Value::Array(blocks) => {
                let texts: Vec<&str> = blocks
                    .iter()
                    .filter(|block| str_at(block, "type") == Some("text"))
                    .filter_map(|block| str_at(block, "text"))
                    .collect();
                typed(&texts.join("\n"))
            }
            _ => None,
        }
    }

    /// An assistant line: each text block, then each thought and tool call
    /// as a turn's lines give them, in the line's order. A thought or a call
    /// is given to the cards as its block's start, the line, and a thought's
    /// stop.
    fn assistant(&mut self, line: &Line) -> Option<CliEntryKind> {
        let Some(Value::Array(blocks)) = content_of(line) else {
            return None;
        };
        let mut out = Vec::new();
        for block in blocks {
            match str_at(block, "type") {
                Some("text") => {
                    if let Some(text) = str_at(block, "text").filter(|text| !text.is_empty()) {
                        out.push(HarnessEvent::TextBlockStarted);
                        out.push(HarnessEvent::AssistantText {
                            text: text.to_owned(),
                        });
                    }
                }
                Some("thinking") => {
                    out.extend(self.cards.line(&started(json!({"type": "thinking"}))));
                    out.extend(self.cards.line(&assistant_of(block)));
                    out.extend(self.cards.line(&stopped()));
                }
                Some("tool_use") => {
                    let (Some(id), Some(name)) = (str_at(block, "id"), str_at(block, "name"))
                    else {
                        continue;
                    };
                    let start = json!({"type": "tool_use", "id": id, "name": name, "input": {}});
                    out.extend(self.cards.line(&started(start)));
                    out.extend(self.cards.line(&assistant_of(block)));
                }
                _ => {}
            }
        }
        events(out)
    }
}

/// A line's message content.
fn content_of(line: &Line) -> Option<&Value> {
    line.message
        .as_ref()?
        .content
        .as_ref()
        .map(|Scrubbed(content)| content)
}

/// A prompt of `text`, when the person typed it to the agent.
fn typed(text: &str) -> Option<CliEntryKind> {
    let trimmed = text.trim_start();
    if trimmed.is_empty() || NOT_TYPED.iter().any(|start| trimmed.starts_with(start)) {
        return None;
    }
    Some(CliEntryKind::Prompt {
        text: text.to_owned(),
    })
}

/// The entry of `events`, when there are any.
fn events(events: Vec<HarnessEvent>) -> Option<CliEntryKind> {
    (!events.is_empty()).then_some(CliEntryKind::Events(events))
}

/// A turn's line starting `block` at index 0.
fn started(block: Value) -> Value {
    json!({"type": "stream_event", "event": {
        "type": "content_block_start", "index": 0, "content_block": block}})
}

/// A turn's line stopping the block at index 0.
fn stopped() -> Value {
    json!({"type": "stream_event", "event": {"type": "content_block_stop", "index": 0}})
}

/// A turn's assistant line holding `block` alone.
fn assistant_of(block: &Value) -> Value {
    json!({"type": "assistant", "message": {"content": [block]}})
}

#[cfg(test)]
mod tests;
