use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use chrono::{DateTime, Utc};
use helmsmith_contracts::agent::{CliEntryKind, CliLog, CliLogRequest, CliProgress};
use helmsmith_protocol::agent::AgentProgram;

use super::read_cli_log;

const PROMPT_REPLY: &str = include_str!("../../../tests/fixtures/cli/prompt-reply.jsonl");
const CLEARED: &str = include_str!("../../../tests/fixtures/cli/cleared.jsonl");
const HANG_UP: &str = include_str!("../../../tests/fixtures/cli/hang-up.jsonl");

const S1: &str = "0b6c0000-0000-4000-8000-000000000001";
const S2: &str = "0b6c0000-0000-4000-8000-000000000002";

/// A made-up session of the person's own, in the agent's folder: no link to the agent's.
const FOREIGN: &str = r#"{"parentUuid":null,"isSidechain":false,"cwd":"/path/to/shop-web","sessionId":"f-person","type":"user","message":{"role":"user","content":"Foreign prompt of the person."},"uuid":"f-u-01","timestamp":"2026-12-23T09:03:00.000Z"}
{"parentUuid":"f-u-01","isSidechain":false,"cwd":"/path/to/shop-web","sessionId":"f-person","message":{"id":"msg_f1","role":"assistant","content":[{"type":"text","text":"Foreign reply."}],"usage":{"input_tokens":1000,"output_tokens":1000}},"type":"assistant","uuid":"f-a-01","timestamp":"2026-12-23T09:03:04.000Z"}
"#;

/// The fixtures' CLI opens at nine.
fn opened() -> DateTime<Utc> {
    "2026-12-23T09:00:00Z"
        .parse()
        .unwrap_or_else(|e| panic!("a time: {e}"))
}

/// A scratch configuration folder whose project folder `-shop-web` holds `logs`
/// (session, text, written how long after the open).
struct Config {
    dir: tempfile::TempDir,
}

impl Config {
    fn with(logs: &[(&str, &str, u64)]) -> Config {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch folder: {e}"));
        // Another project's folder, which is never looked in.
        fs::create_dir_all(dir.path().join("projects/-other")).unwrap();
        let config = Config { dir };
        for (session, text, after) in logs {
            config.write(session, text, *after);
        }
        config
    }

    fn project(&self) -> PathBuf {
        self.dir.path().join("projects/-shop-web")
    }

    /// Writes `session`'s log, last written `after` seconds after the open.
    fn write(&self, session: &str, text: &str, after: u64) {
        fs::create_dir_all(self.project()).unwrap();
        let path = self.project().join(format!("{session}.jsonl"));
        fs::write(&path, text).unwrap();
        set_written(
            &path,
            SystemTime::from(opened()) + Duration::from_secs(after),
        );
    }

    fn request(&self, existed: bool, after: Option<(&str, &str)>) -> CliLogRequest {
        CliLogRequest {
            program: AgentProgram::ClaudeCode,
            config_dir: Some(self.dir.path().to_owned()),
            folder: PathBuf::from("/path/to/shop-web"),
            session: S1.into(),
            existed,
            opened_at: opened(),
            after: after.map(|(session, entry)| CliProgress {
                session: session.into(),
                entry: entry.into(),
            }),
        }
    }

    fn read(&self) -> CliLog {
        read_cli_log(&self.request(true, None)).unwrap_or_else(|e| panic!("not read: {e}"))
    }
}

fn set_written(path: &Path, at: SystemTime) {
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(at)
        .unwrap();
}

fn ids(log: &CliLog) -> Vec<&str> {
    log.entries.iter().map(|e| e.id.as_str()).collect()
}

fn texts(log: &CliLog) -> String {
    log.entries
        .iter()
        .map(|e| match &e.kind {
            CliEntryKind::Prompt { text } => text.clone(),
            other => format!("{other:?}"),
        })
        .collect::<Vec<_>>()
        .join("|")
}

#[test]
fn the_agent_s_session_is_found_by_its_name() {
    let config = Config::with(&[(S1, PROMPT_REPLY, 10)]);
    let log = config.read();
    assert_eq!(ids(&log), ["u-01", "a-01"]);
    assert_eq!(log.ended_on, S1);
    assert_eq!(log.usage.input_tokens, 20);
}

#[test]
fn a_missing_new_session_is_an_empty_log_that_ends_on_none() {
    let config = Config::with(&[]);
    let log = read_cli_log(&config.request(false, None)).unwrap();
    assert!(log.entries.is_empty());
    assert_eq!(log.ended_on, "", "a session never written is kept");
}

#[test]
fn a_missing_resumed_session_is_an_error() {
    let config = Config::with(&[]);
    let refused = read_cli_log(&config.request(true, None)).unwrap_err();
    let text = refused.to_string();
    assert!(text.contains("not found"), "{text}");
    assert!(
        !text.contains(&*config.dir.path().to_string_lossy()),
        "{text}"
    );
}

#[test]
fn a_session_id_that_leaves_its_folder_is_never_looked_up() {
    let config = Config::with(&[(S1, PROMPT_REPLY, 10)]);
    for session in ["../-shop-web/0b6c", ".hidden", "a/b"] {
        let mut request = config.request(true, None);
        session.clone_into(&mut request.session);
        assert!(read_cli_log(&request).is_err(), "{session}");
    }
}

#[test]
fn a_linked_clear_reads_both_sessions_with_cleared_between() {
    let config = Config::with(&[(S1, PROMPT_REPLY, 10), (S2, CLEARED, 20)]);
    let log = config.read();
    assert_eq!(
        ids(&log),
        ["u-01", "a-01", &format!("cleared#{S2}"), "c-u-02", "c-a-02"]
    );
    assert!(matches!(log.entries[2].kind, CliEntryKind::Cleared));
    assert_eq!(log.entries[2].session, S2);
    assert_eq!(log.entries[3].session, S2);
    assert_eq!(log.ended_on, S2);
    assert_eq!(log.usage.input_tokens, 40, "both sessions' usage");
}

#[test]
fn the_session_kept_is_the_one_cli_ended_on() {
    // A `/clear`, then an in-CLI `/resume` back: the first session's log is written last.
    let config = Config::with(&[(S1, PROMPT_REPLY, 30), (S2, CLEARED, 20)]);
    let log = config.read();
    assert_eq!(log.entries.len(), 5);
    assert_eq!(log.ended_on, S1);
}

#[test]
fn a_retry_after_a_clear_skips_the_first_session() {
    let config = Config::with(&[(S1, PROMPT_REPLY, 10), (S2, CLEARED, 20)]);
    let log = read_cli_log(&config.request(true, Some((S2, "c-u-02")))).unwrap();
    assert_eq!(
        ids(&log),
        ["c-a-02"],
        "no rewind, and the first is not read again"
    );
    assert_eq!(
        log.usage.input_tokens, 40,
        "the usage is still both sessions'"
    );
    assert_eq!(log.ended_on, S2);
}

#[test]
fn a_person_s_own_session_in_the_folder_is_never_adopted() {
    let config = Config::with(&[(S1, PROMPT_REPLY, 10), ("f-person", FOREIGN, 20)]);
    let log = config.read();
    assert_eq!(ids(&log), ["u-01", "a-01"]);
    assert!(!texts(&log).contains("Foreign"), "{}", texts(&log));
    assert_eq!(log.usage.input_tokens, 20, "its usage was counted");
    assert_eq!(log.ended_on, S1);
}

#[test]
fn a_sidekick_s_session_is_never_read() {
    // A sidekick's own `/clear` names the sidekick's session, never the agent's.
    let sidekick = format!(
        "{}\n{FOREIGN}",
        r#"{"type":"derived-from","v":1,"sessionId":"f-sidekick-2","sessions":[{"type":"claude_code_session","id":"f-sidekick-1","via":"clear"}]}"#
    );
    let config = Config::with(&[
        (S1, PROMPT_REPLY, 10),
        ("f-sidekick-1", FOREIGN, 15),
        ("f-sidekick-2", &sidekick, 20),
    ]);
    let log = config.read();
    assert_eq!(ids(&log), ["u-01", "a-01"]);
    assert_eq!(log.ended_on, S1);
}

#[test]
fn a_linked_session_written_before_the_open_is_not_adopted() {
    let config = Config::with(&[(S1, PROMPT_REPLY, 10)]);
    config.write(S2, CLEARED, 0);
    set_written(
        &config.project().join(format!("{S2}.jsonl")),
        SystemTime::from(opened()) - Duration::from_secs(3600),
    );
    assert_eq!(ids(&config.read()), ["u-01", "a-01"]);
}

#[test]
fn a_sub_agent_s_log_counts_its_usage_and_is_never_read_as_rows() {
    let config = Config::with(&[(S1, PROMPT_REPLY, 10)]);
    let subagents = config.project().join(S1).join("subagents");
    fs::create_dir_all(&subagents).unwrap();
    fs::write(subagents.join("agent-x.jsonl"), CLEARED).unwrap();
    fs::write(subagents.join("agent-x.meta.json"), "{}").unwrap();
    let log = config.read();
    assert_eq!(ids(&log), ["u-01", "a-01"]);
    assert_eq!(log.usage.input_tokens, 40, "the sub-agent's usage counts");
    assert_eq!(log.ended_on, S1);
}

fn cuts(log: &CliLog) -> usize {
    log.entries
        .iter()
        .filter(|e| matches!(e.kind, CliEntryKind::Cut))
        .count()
}

#[test]
fn a_prompt_left_by_a_clear_is_no_cut() {
    // The last prompt of the first session has no reply, and CLI went on after the clear.
    let config = Config::with(&[(S1, HANG_UP, 10), (S2, CLEARED, 20)]);
    let log = config.read();
    assert_eq!(cuts(&log), 0, "{:?}", log.entries);
    assert_eq!(log.ended_on, S2);
}

#[test]
fn a_cut_is_told_in_the_session_cli_ended_on() {
    let alone = Config::with(&[(S1, HANG_UP, 10)]).read();
    assert_eq!(cuts(&alone), 1);
    // A clear, then an in-CLI resume back, where the reply was cut.
    let back = Config::with(&[(S1, HANG_UP, 30), (S2, CLEARED, 20)]).read();
    assert_eq!(back.ended_on, S1);
    assert_eq!(cuts(&back), 1);
}

/// `count` lines of the person's own earlier work in `session`, written before the open.
fn earlier_lines(session: &str, count: usize) -> String {
    (0..count)
        .map(|n| {
            format!(
                r#"{{"parentUuid":null,"isSidechain":false,"sessionId":"{session}","type":"user","message":{{"role":"user","content":"Earlier line {n}."}},"uuid":"e-{n}","timestamp":"2026-12-22T09:00:00.000Z"}}"#
            ) + "\n"
        })
        .collect()
}

#[test]
fn a_resumed_session_whose_link_is_on_line_500_is_followed() {
    // An in-CLI /resume to a long session: Claude Code appends its link where the work goes on.
    let resumed = "0b6c0000-0000-4000-8000-00000000000r";
    let mut text = earlier_lines(resumed, 499);
    text.push_str(&format!(
        r#"{{"type":"derived-from","v":1,"sessionId":"{resumed}","sessions":[{{"type":"claude_code_session","id":"{S1}","via":"resume"}}]}}"#
    ));
    text.push('\n');
    text.push_str(&format!(
        r#"{{"parentUuid":"e-498","isSidechain":false,"sessionId":"{resumed}","type":"user","message":{{"role":"user","content":"Go on with the old work."}},"uuid":"r-u-01","timestamp":"2026-12-23T09:07:00.000Z"}}"#
    ));
    text.push('\n');
    text.push_str(&format!(
        r#"{{"parentUuid":"r-u-01","isSidechain":false,"sessionId":"{resumed}","type":"assistant","message":{{"id":"msg_r1","role":"assistant","content":[{{"type":"text","text":"Going on."}}]}},"uuid":"r-a-01","timestamp":"2026-12-23T09:07:04.000Z"}}"#
    ));
    text.push('\n');
    let config = Config::with(&[(S1, PROMPT_REPLY, 10), (resumed, &text, 20)]);
    let log = config.read();
    assert_eq!(
        ids(&log),
        [
            "u-01",
            "a-01",
            &format!("cleared#{resumed}"),
            "r-u-01",
            "r-a-01"
        ]
    );
    assert_eq!(log.ended_on, resumed);
}

#[test]
fn a_long_foreign_session_with_no_link_is_never_adopted() {
    let foreign = format!("{}{FOREIGN}", earlier_lines("f-person", 600));
    let config = Config::with(&[(S1, PROMPT_REPLY, 10), ("f-person", &foreign, 20)]);
    let log = config.read();
    assert_eq!(ids(&log), ["u-01", "a-01"]);
    assert!(!texts(&log).contains("Foreign"), "{}", texts(&log));
    assert_eq!(log.ended_on, S1);
}
