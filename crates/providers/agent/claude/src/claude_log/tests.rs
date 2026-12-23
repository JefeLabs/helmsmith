use helmsmith_contracts::agent::{HarnessEvent, PartEvent};
use helmsmith_protocol::parts::ToolStatus;
use serde_json::json;

use super::*;
use crate::test_util::{call_line, cards_of_with_lines, part_json, tool_calls};

const PROMPT_REPLY: &str = include_str!("../../tests/fixtures/cli/prompt-reply.jsonl");
const TOOL_CALL: &str = include_str!("../../tests/fixtures/cli/tool-call.jsonl");
const COMPACTION: &str = include_str!("../../tests/fixtures/cli/compaction.jsonl");
const REWIND_PAST_OPEN: &str = include_str!("../../tests/fixtures/cli/rewind-past-open.jsonl");
const REWIND_INSIDE: &str = include_str!("../../tests/fixtures/cli/rewind-inside.jsonl");
const MODEL_SWITCH: &str = include_str!("../../tests/fixtures/cli/model-switch.jsonl");
const HANG_UP: &str = include_str!("../../tests/fixtures/cli/hang-up.jsonl");
const BAD_LINE: &str = include_str!("../../tests/fixtures/cli/bad-line.jsonl");
const SIDECHAIN: &str = include_str!("../../tests/fixtures/cli/sidechain.jsonl");
const CLEARED: &str = include_str!("../../tests/fixtures/cli/cleared.jsonl");
const PRIVACY: &str = include_str!("../../tests/fixtures/cli/privacy.jsonl");

const S1: &str = "0b6c0000-0000-4000-8000-000000000001";
const S2: &str = "0b6c0000-0000-4000-8000-000000000002";

fn at(time: &str) -> DateTime<Utc> {
    time.parse()
        .unwrap_or_else(|e| panic!("a time in the fixtures' form: {e}"))
}

/// The fixtures' CLI opens at nine.
fn opened() -> DateTime<Utc> {
    at("2026-12-23T09:00:00Z")
}

fn read(text: &str) -> CliLog {
    read_session_log(text, TurnFacts::default(), None, opened())
}

fn read_after(text: &str, after: &str) -> CliLog {
    read_session_log(text, TurnFacts::default(), Some(after), opened())
}

fn ids(log: &CliLog) -> Vec<&str> {
    log.entries.iter().map(|e| e.id.as_str()).collect()
}

fn kinds(log: &CliLog) -> Vec<&'static str> {
    log.entries
        .iter()
        .map(|e| match e.kind {
            CliEntryKind::Prompt { .. } => "prompt",
            CliEntryKind::Events(_) => "events",
            CliEntryKind::Rewound => "rewound",
            CliEntryKind::Compacted => "compacted",
            CliEntryKind::Cleared => "cleared",
            CliEntryKind::Moved => "moved",
            CliEntryKind::Cut => "cut",
        })
        .collect()
}

fn events(log: &CliLog) -> Vec<HarnessEvent> {
    log.entries
        .iter()
        .flat_map(|e| match &e.kind {
            CliEntryKind::Events(events) => events.clone(),
            _ => Vec::new(),
        })
        .collect()
}

/// Every word an import could store, publish or log of `log`: each
/// prompt, each event as its part is stored and as it is debugged, and the
/// log's own `Debug`.
fn everything(log: &CliLog) -> String {
    let mut all = format!("{log:?}");
    for entry in &log.entries {
        all.push_str(&format!("{entry:?}"));
        match &entry.kind {
            CliEntryKind::Prompt { text } => all.push_str(text),
            CliEntryKind::Events(events) => {
                for event in events {
                    all.push_str(&format!("{event:?}"));
                    all.push_str(&part_json(event).to_string());
                }
            }
            _ => {}
        }
    }
    all
}

#[test]
fn a_prompt_and_its_reply_read_as_two_entries() {
    let log = read(PROMPT_REPLY);
    assert_eq!(ids(&log), ["u-01", "a-01"]);
    assert_eq!(
        log.entries[0].kind,
        CliEntryKind::Prompt {
            text: "Add a footer to the page.".into()
        }
    );
    assert_eq!(log.entries[0].session, S1);
    assert_eq!(log.entries[0].at, at("2026-12-23T09:01:00Z"));
    assert_eq!(
        log.entries[1].kind,
        CliEntryKind::Events(vec![
            HarnessEvent::TextBlockStarted,
            HarnessEvent::AssistantText {
                text: "The footer is in place.".into()
            },
        ])
    );
    assert_eq!(log.ended_on, S1);
}

#[test]
fn tool_calls_fold_through_the_cards() {
    let log = read(TOOL_CALL);
    let read_calls: Vec<_> = tool_calls(&events(&log)).cloned().collect();
    // The same call as a turn's stream gives it: its start, its input, its
    // result.
    let stream = [
        json!({"type": "stream_event", "event": {"type": "content_block_start", "index": 0,
            "content_block": {"type": "tool_use", "id": "toolu_01", "name": "Bash", "input": {}}}}),
        call_line(
            "toolu_01",
            "Bash",
            json!({"command": "ls", "description": "List the files"}),
        ),
        json!({"type": "user", "message": {"content": [
            {"tool_use_id": "toolu_01", "type": "tool_result", "content": "index.html",
             "is_error": false}]},
            "tool_use_result": {"stdout": "index.html", "stderr": "", "interrupted": false,
                "isImage": false}}),
    ];
    let turn_events = cards_of_with_lines(&stream, TurnFacts::default());
    let turn_calls: Vec<_> = tool_calls(&turn_events).cloned().collect();
    assert_eq!(read_calls, turn_calls);
    assert_eq!(
        read_calls.last().map(|call| call.status),
        Some(ToolStatus::Completed)
    );
}

#[test]
fn thinking_reads_as_a_thought() {
    let log = read(TOOL_CALL);
    let thought = log.entries.iter().find(|e| e.id == "a-01");
    assert_eq!(
        thought.map(|e| &e.kind),
        Some(&CliEntryKind::Events(vec![
            HarnessEvent::Part(PartEvent::ThoughtStarted),
            HarnessEvent::Part(PartEvent::ThoughtText {
                text: "The person wants a listing.".into()
            }),
            HarnessEvent::Part(PartEvent::ThoughtEnded { duration_ms: None }),
        ]))
    );
}

#[test]
fn a_compaction_reads_as_compacted() {
    let log = read(COMPACTION);
    assert_eq!(
        kinds(&log),
        ["prompt", "events", "compacted", "prompt", "events"]
    );
    assert_eq!(ids(&log), ["u-01", "a-01", "u-02", "u-03", "a-03"]);
    assert!(!everything(&log).contains("being continued"));
}

#[test]
fn a_rewind_past_the_mark_reads_as_rewound_then_the_branch() {
    let log = read(REWIND_PAST_OPEN);
    assert_eq!(kinds(&log), ["rewound", "prompt", "events"]);
    assert_eq!(ids(&log), ["rewound#a-02", "u-03", "a-03"]);
}

#[test]
fn a_rewind_past_after_reads_as_rewound_too() {
    // An earlier import read up to `a-03`; the person then rewound past it.
    let log = read_after(REWIND_INSIDE, "a-03");
    assert_eq!(ids(&log), ["rewound#a-03", "u-02", "a-02", "u-04", "a-04"]);
}

#[test]
fn a_rewind_inside_cli_reads_only_the_live_branch() {
    let log = read(REWIND_INSIDE);
    assert_eq!(ids(&log), ["u-02", "a-02", "u-04", "a-04"]);
    assert!(!everything(&log).contains("Red it is"));
}

#[test]
fn a_rewound_branch_s_usage_is_still_counted() {
    let log = read(REWIND_INSIDE);
    assert_eq!(log.usage.input_tokens, 111);
    assert_eq!(log.usage.output_tokens, 222);
    assert_eq!(log.usage.cost_usd, None);
}

#[test]
fn one_message_s_usage_is_counted_once() {
    // `msg_01` is on two lines with the same usage.
    let log = read(TOOL_CALL);
    assert_eq!(
        log.usage,
        TurnUsage {
            input_tokens: 25,
            output_tokens: 13,
            cache_creation_tokens: 100,
            cache_read_tokens: 700,
            cost_usd: None,
        }
    );
}

#[test]
fn entries_before_the_open_are_not_read() {
    let log = read(PROMPT_REPLY);
    assert!(!ids(&log).contains(&"u-00") && !ids(&log).contains(&"a-00"));
    assert!(!everything(&log).contains("Teal"));
    // Only `msg_01` was written since the open.
    assert_eq!(log.usage.input_tokens, 20);
}

#[test]
fn entries_up_to_after_are_skipped() {
    assert_eq!(ids(&read_after(PROMPT_REPLY, "u-01")), ["a-01"]);
    assert!(read_after(PROMPT_REPLY, "a-01").entries.is_empty());
    assert!(read_after(PROMPT_REPLY, "s-01").entries.is_empty());
}

#[test]
fn an_after_that_names_no_line_reads_from_the_open() {
    assert_eq!(ids(&read_after(PROMPT_REPLY, "cut#u-01")), ["u-01", "a-01"]);
}

#[test]
fn the_usage_does_not_hang_on_after() {
    let usage = read_after(PROMPT_REPLY, "a-01").usage;
    assert_eq!(usage, read(PROMPT_REPLY).usage);
    assert_eq!(usage.output_tokens, 6);
}

#[test]
fn a_model_switch_makes_no_entry() {
    let log = read(MODEL_SWITCH);
    assert_eq!(ids(&log), ["u-04", "a-04"]);
    let all = everything(&log);
    assert!(!all.contains("/model") && !all.contains("Set model") && !all.contains("Caveat"));
}

#[test]
fn a_hang_up_mid_reply_reads_as_cut() {
    let log = read(HANG_UP);
    assert_eq!(kinds(&log), ["prompt", "events", "prompt", "cut"]);
    let cut = &log.entries[3];
    assert_eq!(cut.id, "cut#u-02");
    assert_eq!(cut.at, at("2026-12-23T09:02:00Z"));
    assert_eq!(cut.session, S1);
}

#[test]
fn a_hang_up_after_a_tool_result_is_no_cut() {
    // The prompt has a reply (the call); the hang-up came after its result.
    let text: String = TOOL_CALL
        .lines()
        .take(4)
        .map(|l| format!("{l}\n"))
        .collect();
    let log = read(&text);
    assert_eq!(kinds(&log), ["prompt", "events", "events", "events"]);
}

#[test]
fn a_finished_reply_is_no_cut() {
    assert_eq!(kinds(&read(PROMPT_REPLY)), ["prompt", "events"]);
}

#[test]
fn a_line_that_does_not_parse_is_skipped_and_counted() {
    let (log_lines, _capturing) = helmsmith_kernel::test_log::Log::capture();
    let log = read(BAD_LINE);
    assert_eq!(ids(&log), ["u-01", "a-01"]);
    let warned = log_lines.lines("claude_log_lines_unread");
    assert_eq!(warned.len(), 1, "{warned:?}");
    assert!(warned[0].contains("lines=2"), "{warned:?}");
    assert!(!warned[0].contains("mid") && !warned[0].contains("Not a time"));
}

#[test]
fn a_sub_agent_s_lines_make_no_entry_and_count_their_usage() {
    let log = read(SIDECHAIN);
    assert_eq!(ids(&log), ["u-01", "a-01", "u-02", "a-02"]);
    assert!(!everything(&log).contains("HELPERWORD"));
    assert_eq!(log.usage.input_tokens, 43);
}

#[test]
fn a_derived_from_line_and_a_clear_s_echo_make_no_entry() {
    let log = read(CLEARED);
    assert_eq!(ids(&log), ["c-u-02", "c-a-02"]);
    assert_eq!(log.ended_on, S2);
    assert_eq!(log.entries[0].session, S2);
}

#[test]
fn a_cleared_session_names_the_one_it_came_from() {
    assert_eq!(derived_from(CLEARED), [S1]);
}

/// A head of one `derived-from` line naming `S1` as `kind` and `via` give
/// it.
fn link(kind: &str, via: &str) -> String {
    format!(
        r#"{{"type":"derived-from","v":1,"sessionId":"{S2}","sessions":[{{"type":"{kind}","id":"{S1}","via":"{via}"}}]}}"#
    )
}

#[test]
fn a_resumed_session_s_link_is_followed_too() {
    assert_eq!(derived_from(&link("claude_code_session", "resume")), [S1]);
}

#[test]
fn a_link_of_an_unknown_kind_or_way_names_none() {
    assert!(derived_from(&link("claude_code_session", "fork")).is_empty());
    assert!(derived_from(&link("other_session", "clear")).is_empty());
    assert_eq!(derived_from(&link("claude_code_session", "clear")), [S1]);
}

#[test]
fn unknown_line_kinds_are_skipped_and_the_read_goes_on() {
    let (log_lines, _capturing) = helmsmith_kernel::test_log::Log::capture();
    let mut text = String::new();
    for (n, line) in PROMPT_REPLY.lines().enumerate() {
        text.push_str(line);
        text.push('\n');
        if n == 3 {
            text.push_str(r#"{"type":"attachment","attachment":{"type":"compact_file_reference"},"uuid":"x-1","parentUuid":"u-01","timestamp":"2026-12-23T09:01:01.000Z"}"#);
            text.push('\n');
            text.push_str(r#"{"type":"api-request-shape","message":"compact","shape":[1,2]}"#);
            text.push('\n');
        }
    }
    let log = read(&text);
    assert_eq!(ids(&log), ["u-01", "a-01"]);
    assert!(log_lines.lines("claude_log_lines_unread").is_empty());
}

#[test]
fn a_session_without_a_link_names_none() {
    assert!(derived_from(PROMPT_REPLY).is_empty());
}

#[test]
fn a_link_past_the_head_is_not_read() {
    let filler = r#"{"type":"user","message":{"role":"user","content":"x"},"uuid":"f","timestamp":"2026-12-23T09:05:00Z"}"#;
    let link = CLEARED.lines().next().unwrap_or_default();
    let head = |fillers: usize| -> String {
        let mut text = format!("{filler}\n").repeat(fillers);
        text.push_str(link);
        text.push('\n');
        text
    };
    assert_eq!(derived_from(&head(LINK_LINES - 1)), [S1]);
    assert!(derived_from(&head(LINK_LINES)).is_empty());
}

#[test]
fn a_foreign_session_in_the_same_folder_is_never_adopted() {
    let candidates = [
        ("f-person".to_owned(), Vec::new()),
        (S2.to_owned(), vec![S1.to_owned()]),
        ("f-sidekick".to_owned(), vec!["f-person".to_owned()]),
    ];
    assert_eq!(adopted(S1, &candidates), [S1, S2]);
}

#[test]
fn a_chain_of_clears_is_adopted_in_order() {
    let candidates = [
        ("s-3".to_owned(), vec![S2.to_owned()]),
        (S2.to_owned(), vec![S1.to_owned()]),
    ];
    assert_eq!(adopted(S1, &candidates), [S1, S2, "s-3"]);
}

#[test]
fn a_link_to_a_session_not_adopted_adopts_nothing() {
    let candidates = [("s-3".to_owned(), vec!["s-other".to_owned()])];
    assert_eq!(adopted(S1, &candidates), [S1]);
}

#[test]
fn the_reader_never_keeps_account_keys_or_folders() {
    let log = read(PRIVACY);
    // The positive control: the call and the reply were read.
    assert_eq!(ids(&log), ["u-01", "a-01", "u-02", "a-02"]);
    let calls: Vec<_> = tool_calls(&events(&log)).cloned().collect();
    assert_eq!(calls.last().map(|c| c.status), Some(ToolStatus::Completed));
    let all = everything(&log);
    assert!(all.contains("make test") && all.contains("The tests pass"));
    assert!(!all.contains("canary"), "{all}");
}

#[test]
fn a_cli_log_s_debug_prints_no_text() {
    let log = read(TOOL_CALL);
    let debug = format!("{log:?} {:?}", log.entries);
    assert!(debug.contains("entries: 5"), "{debug}");
    for text in [
        "List the files",
        "listing",
        "index.html",
        "toolu_01",
        "u-01",
    ] {
        assert!(!debug.contains(text), "{text} in {debug}");
    }
}
