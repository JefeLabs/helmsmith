//! Which sessions' logs a CLI's import reads: the agent's own session, found by its name, then
//! each session whose own log names one already read as the one it came from.
//!
//! Claude Code writes a `derived-from` entry at the head of the session a `/clear` begins,
//! naming the session cleared, and in a session an in-CLI `/resume` goes to, where the work
//! goes on, naming the one it came from. So only the logs directly in the agent's own project
//! folder (the folder of its session's log), written since the open, are looked at, and each
//! only for its `derived-from` entries, in its first 64 MiB. One whose entries name no session
//! already read is never read further: a session is never taken by its time, its name or what
//! it holds.
//!
//! Nothing here logs a path, a session's id or a line: kinds and counts.

use std::fs::{self, File};
use std::io::{BufRead as _, BufReader, Read as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use helmsmith_contracts::agent::{CliEntry, CliEntryKind, CliLog, CliLogRequest, HarnessError};
use helmsmith_protocol::limits::TurnUsage;

use super::{adopted, links_of, read_session_log, usage_of};
use crate::claude_cards::TurnFacts;

/// How much earlier than the open a log may read as written: a file system may keep its
/// times to the second. A log within it is still adopted only by its link.
const WRITTEN_SLACK: Duration = Duration::from_secs(2);

/// The error of a resumed session whose log is not there.
const NOT_FOUND: &str = "the session's log was not found";
/// The error of a log that is there and cannot be read.
const UNREAD: &str = "the session's log could not be read";

/// What agent's CLI did since its open, from its session's log and the logs that log's
/// sessions led to, in that order, with a [`CliEntryKind::Cleared`] before each later one
/// (its id `cleared#<session>`).
///
/// - **The agent's session** is `<config>/projects/*/<session>.jsonl`, found by its name. When
///   it is not there, a session made at the open (`existed: false`) wrote nothing: the log is
///   empty and ends on no session (`ended_on` empty). A resumed one's missing log is an error.
/// - **A later session** is a log directly in the same folder, written since the open, one of
///   whose `derived-from` entries names a session already read (see [`adopted`]).
/// - **A retry** (`after`) reads its session after its entry, and only the sessions from it on;
///   the usage is still summed over every session read.
/// - **Usage** is every session's, and its sub-agents' from their own logs beside it, whose
///   lines are never entries.
/// - **`ended_on`** is the session whose log was written last: the one CLI ended on, even
///   after an in-CLI `/resume` back to an earlier one. Only its log tells a cut reply.
/// - Each entry's session is the log's own, by its file's name.
///
/// # Errors
///
/// [`HarnessError::Failed`] when a resumed session's log is not found, or a log to read cannot
/// be read; its text names no path.
pub fn read_cli_log(req: &CliLogRequest) -> Result<CliLog, HarnessError> {
    let known = req
        .config_dir
        .as_deref()
        .and_then(|config| session_log(config, &req.session));
    let Some(known) = known else {
        if req.existed {
            tracing::warn!(kind = "not_found", "claude_session_log_missing");
            return Err(HarnessError::Failed(NOT_FOUND.to_owned()));
        }
        return Ok(CliLog::default());
    };
    let Some(folder) = known.path.parent().map(Path::to_owned) else {
        return read_logs(req, &[known]);
    };
    let mut found = candidates(&folder, &known.session, SystemTime::from(req.opened_at));
    let links: Vec<(String, Vec<String>)> = found
        .iter()
        .map(|(log, links)| (log.session.clone(), links.clone()))
        .collect();
    let mut logs = vec![known];
    for session in adopted(&req.session, &links).iter().skip(1) {
        if let Some(at) = found.iter().position(|(log, _)| &log.session == session) {
            logs.push(found.swap_remove(at).0);
        }
    }
    if logs.len() > 1 {
        tracing::info!(sessions = logs.len(), "a CLI's log led to later sessions");
    }
    read_logs(req, &logs)
}

/// A log of the agent's project folder: its session, by its file's name, where it is, and when
/// it was last written.
struct SessionLog {
    session: String,
    path: PathBuf,
    written: SystemTime,
}

/// The log of `session` under `config`'s projects, found by its name; `None` when it is not
/// there, or the name could lead out of its folder.
fn session_log(config: &Path, session: &str) -> Option<SessionLog> {
    if session.is_empty() || session.contains(['/', '\\']) || session.starts_with('.') {
        return None;
    }
    let name = format!("{session}.jsonl");
    let mut found: Vec<PathBuf> = fs::read_dir(config.join("projects"))
        .ok()?
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path().join(&name))
        .filter(|path| fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file()))
        .collect();
    found.sort();
    let path = found.into_iter().next()?;
    let written = written_at(&path)?;
    Some(SessionLog {
        session: session.to_owned(),
        path,
        written,
    })
}

/// When `path` was last written.
fn written_at(path: &Path) -> Option<SystemTime> {
    fs::symlink_metadata(path).ok()?.modified().ok()
}

/// The other logs directly in `folder` written since `since`, each with the sessions its
/// `derived-from` entry names, oldest first.
fn candidates(folder: &Path, known: &str, since: SystemTime) -> Vec<(SessionLog, Vec<String>)> {
    let Ok(entries) = fs::read_dir(folder) else {
        return Vec::new();
    };
    let since = since.checked_sub(WRITTEN_SLACK).unwrap_or(since);
    let mut found: Vec<(SessionLog, Vec<String>)> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .filter_map(|entry| {
            let path = entry.path();
            let session = path
                .file_name()?
                .to_str()?
                .strip_suffix(".jsonl")?
                .to_owned();
            let written = written_at(&path).filter(|written| *written >= since)?;
            (session != known).then_some(SessionLog {
                session,
                path,
                written,
            })
        })
        .map(|log| {
            let links = links_in(&log.path);
            (log, links)
        })
        .collect();
    found.sort_by(|a, b| (a.0.written, &a.0.session).cmp(&(b.0.written, &b.0.session)));
    found
}

/// How much of a candidate log is looked through for its links.
const LINK_SCAN_CAP: u64 = 64 * 1024 * 1024;

/// The sessions a log's `derived-from` entries name, every one of them (a `/clear` writes one
/// at a log's head, an in-CLI `/resume` one where the work goes on), looked for in its first
/// [`LINK_SCAN_CAP`] bytes. Only a line that holds `derived-from` is parsed, and only for that
/// entry's kind and sessions; every other line is skipped, never kept. A log that cannot be
/// read names none.
fn links_in(path: &Path) -> Vec<String> {
    let Ok(file) = File::open(path) else {
        return Vec::new();
    };
    let mut reader = BufReader::new(file.take(LINK_SCAN_CAP));
    let mut line = Vec::new();
    let mut links: Vec<String> = Vec::new();
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        if !line
            .windows(DERIVED_FROM.len())
            .any(|at| at == DERIVED_FROM)
        {
            continue;
        }
        let named = std::str::from_utf8(&line).ok().and_then(links_of);
        for session in named.into_iter().flatten() {
            if !links.contains(&session) {
                links.push(session);
            }
        }
    }
    links
}

/// The kind of a link entry, as its line holds it.
const DERIVED_FROM: &[u8] = b"derived-from";

/// The usage of `log`'s sub-agents since the open, from their own logs beside it
/// (`<session>/subagents/*.jsonl`). A log that cannot be read counts nothing, and is logged by
/// its kind.
fn sub_agents_usage(log: &SessionLog, req: &CliLogRequest) -> TurnUsage {
    let mut usage = TurnUsage::default();
    let Some(folder) = log.path.parent() else {
        return usage;
    };
    let Ok(entries) = fs::read_dir(folder.join(&log.session).join("subagents")) else {
        return usage;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        let is_log = entry.file_type().is_ok_and(|kind| kind.is_file())
            && path.extension().is_some_and(|ext| ext == "jsonl");
        if !is_log {
            continue;
        }
        match fs::read_to_string(&path) {
            Ok(text) => add_usage(&mut usage, &usage_of(&text, req.opened_at)),
            Err(e) => tracing::warn!(kind = ?e.kind(), "claude_sub_agent_log_unread"),
        }
    }
    usage
}

/// `usage` with `more` added.
fn add_usage(usage: &mut TurnUsage, more: &TurnUsage) {
    usage.input_tokens = usage.input_tokens.saturating_add(more.input_tokens);
    usage.output_tokens = usage.output_tokens.saturating_add(more.output_tokens);
    usage.cache_creation_tokens = usage
        .cache_creation_tokens
        .saturating_add(more.cache_creation_tokens);
    usage.cache_read_tokens = usage
        .cache_read_tokens
        .saturating_add(more.cache_read_tokens);
}

/// The entries and usage of `logs` (adopted, in order), read for `req`.
fn read_logs(req: &CliLogRequest, logs: &[SessionLog]) -> Result<CliLog, HarnessError> {
    let facts = TurnFacts {
        config_dir: req.config_dir.clone(),
        ..TurnFacts::default()
    };
    // The session an earlier import came to: its `cleared` entry, before it, is stored.
    let resumed = req
        .after
        .as_ref()
        .and_then(|after| logs.iter().position(|log| log.session == after.session));
    let start = resumed.unwrap_or(0);
    let ended_on = logs
        .iter()
        .enumerate()
        .max_by_key(|(at, log)| (log.written, *at))
        .map(|(_, log)| log.session.clone())
        .unwrap_or_default();
    let mut read = CliLog::default();
    for (at, log) in logs.iter().enumerate() {
        let text = fs::read_to_string(&log.path).map_err(|e| {
            tracing::warn!(kind = ?e.kind(), "claude_session_log_unread");
            HarnessError::Failed(UNREAD.to_owned())
        })?;
        let after = req
            .after
            .as_ref()
            .filter(|after| at == start && after.session == log.session)
            .map(|after| after.entry.as_str());
        let one = read_session_log(&text, facts.clone(), after, req.opened_at);
        add_usage(&mut read.usage, &one.usage);
        add_usage(&mut read.usage, &sub_agents_usage(log, req));
        if at < start {
            continue;
        }
        if at > 0 && resumed != Some(at) {
            read.entries.push(CliEntry {
                id: format!("cleared#{}", log.session),
                session: log.session.clone(),
                at: one.entries.first().map_or(req.opened_at, |entry| entry.at),
                kind: CliEntryKind::Cleared,
            });
        }
        // A prompt left unanswered in a session CLI went on from is no cut reply.
        let ended_here = log.session == ended_on;
        read.entries.extend(
            one.entries
                .into_iter()
                .filter(|entry| ended_here || !matches!(entry.kind, CliEntryKind::Cut))
                .map(|entry| CliEntry {
                    session: log.session.clone(),
                    ..entry
                }),
        );
    }
    read.ended_on = ended_on;
    Ok(read)
}

#[cfg(test)]
mod tests;
