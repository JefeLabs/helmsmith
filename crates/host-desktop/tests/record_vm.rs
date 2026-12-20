//! A sandboxed agent's records as the bar and the record sheet show them: each tool's line,
//! what followed a turn, what was held back and not placed, what each tool records, the
//! entries with the `Denied only` filter, a blocked host's terminal command, and the place line
//! of a Docker Sandboxes worktree agent (`view_models.rs`). Pure functions: no window, no
//! daemon. Every value is made up.

mod common;

use chrono::FixedOffset;
use common::sandboxes::{box_row, docker_row, row};
use helmsmith_desktop_app::app::record_vm::*;
use helmsmith_desktop_app::app::sandbox_vm::records_text;
use helmsmith_protocol::sandbox::{record_unreadable, RecordState, SandboxKind};
use serde_json::json;

#[test]
fn each_tool_s_line() {
    assert_eq!(
        record_line(&box_row(1, 31, 2)),
        "Strands Box: 31 allowed, 2 denied."
    );
    assert_eq!(
        record_line(&docker_row(2, 2, 1)),
        "Docker Sandboxes: 3 hosts, 1 blocked."
    );
    assert_eq!(
        record_line(&docker_row(3, 1, 0)),
        "Docker Sandboxes: 1 host, 0 blocked."
    );
    assert_eq!(
        record_line(&row(
            4,
            SandboxKind::StrandsBox,
            RecordState::Read,
            json!({})
        )),
        "Strands Box: 0 allowed, 0 denied."
    );
}

#[test]
fn an_unreadable_record_says_its_own_sentence() {
    let lost = row(
        5,
        SandboxKind::StrandsBox,
        RecordState::Unreadable,
        json!({"sentence": "The record Strands Box kept of this turn could not be read."}),
    );
    assert_eq!(
        record_line(&lost),
        "The record Strands Box kept of this turn could not be read."
    );
    let bare = row(
        6,
        SandboxKind::DockerSandboxes,
        RecordState::Unreadable,
        json!({}),
    );
    assert_eq!(
        record_line(&bare),
        record_unreadable(SandboxKind::DockerSandboxes)
    );
}

#[test]
fn the_notes_say_what_followed_what_was_held_back_and_what_was_not_placed() {
    let r = row(
        7,
        SandboxKind::StrandsBox,
        RecordState::Read,
        json!({
            "held_back": ["LOG_LEVEL"],
            "said": "Its branch agent/mercury-1a2b3c4d is on this computer.",
            "unplaced": [{"variable": "NPM_TOKEN", "reason": "header"}],
        }),
    );
    let notes = record_notes(&r);
    assert_eq!(
        notes.said.as_deref(),
        Some("Its branch agent/mercury-1a2b3c4d is on this computer.")
    );
    assert_eq!(
        notes.held_back.as_deref(),
        Some("Not given to this sandboxed agent: LOG_LEVEL. Give each a route in Settings to pass it.")
    );
    assert_eq!(notes.unplaced, ["Strands Box cannot place the header of NPM_TOKEN: change each route's header to bearer or a named header."]);
    assert!(!format!("{notes:?}").contains("LOG_LEVEL"));
    let plain = record_notes(&box_row(8, 1, 0));
    assert_eq!(
        (plain.said, plain.held_back, plain.unplaced.len()),
        (None, None, 0)
    );
}

#[test]
fn the_header_says_what_the_tool_records_the_truncation_and_the_note() {
    let r = row(
        9,
        SandboxKind::DockerSandboxes,
        RecordState::Read,
        json!({"truncated": true, "note": "Counted since this sandbox was made, not for this turn alone."}),
    );
    let header = record_header(&r);
    assert_eq!(header.records, records_text(SandboxKind::DockerSandboxes));
    assert!(header.truncated);
    assert_eq!(
        header.note.as_deref(),
        Some("Counted since this sandbox was made, not for this turn alone.")
    );
    assert_eq!(
        TRUNCATED_TEXT,
        "This record holds its first 5,000 entries, denied ones first; the counts cover them all."
    );
}

#[test]
fn strands_box_entries_and_the_denied_only_filter() {
    let entries = [
        json!({"time": "2026-12-09T10:00:01Z", "result": "deny", "action": "net:connect",
               "resource": "blocked.example.com:443", "rule": "egress", "reason": "not allowed"}),
        json!({"time": "2026-12-09T10:00:00Z", "result": "permit", "action": "shell:exec", "resource": "git status"}),
    ];
    let all = record_entries(SandboxKind::StrandsBox, &entries, false);
    assert_eq!(all.len(), 2);
    assert_eq!(
        (all[0].what.as_str(), all[0].rule.as_str(), all[0].denied),
        ("blocked.example.com:443", "egress", true)
    );
    assert_eq!(
        (all[1].what.as_str(), all[1].rule.as_str(), all[1].denied),
        ("git status", "", false)
    );
    assert_eq!(
        record_entries(SandboxKind::StrandsBox, &entries, true).len(),
        1
    );
    assert!(all.iter().all(|e| e.blocked.is_none()));
}

#[test]
fn a_blocked_docker_host_carries_the_command_that_allows_it() {
    let entries = [
        json!({"host": "telemetry.example.com", "count": 3, "result": "blocked", "proxy_type": "forward",
               "rule": "default", "reason": "not allowed", "sandbox": "sa-000000-000000000000"}),
        json!({"host": "api.anthropic.com", "count": 4, "result": "allowed"}),
        json!({"host": "old.example.com", "count": 1, "result": "blocked"}),
        json!({"host": "uncounted.example.com", "result": "allowed"}),
    ];
    let shown = record_entries(SandboxKind::DockerSandboxes, &entries, false);
    assert_eq!(
        (
            shown[0].what.as_str(),
            shown[0].action.as_str(),
            shown[0].denied
        ),
        ("telemetry.example.com (3)", "forward", true)
    );
    assert_eq!(shown[0].blocked.as_deref(), Some("Blocked: no rule allows it. To allow it for this agent, run in a terminal: sbx policy allow network --sandbox sa-000000-000000000000 telemetry.example.com."));
    assert_eq!(
        shown[0].command.as_deref(),
        Some("sbx policy allow network --sandbox sa-000000-000000000000 telemetry.example.com"),
        "the command a person copies has no full stop"
    );
    assert_eq!(
        (
            shown[1].time.as_str(),
            shown[1].denied,
            shown[1].blocked.as_deref(),
            shown[1].command.as_deref()
        ),
        ("", false, None, None)
    );
    assert_eq!(
        (shown[2].blocked.as_deref(), shown[2].command.as_deref()),
        (Some(BLOCKED_TEXT), None),
        "a blocked entry kept without its sandbox's name"
    );
    assert_eq!(
        shown[3].what, "uncounted.example.com",
        "an entry kept without its count shows its host alone"
    );
}

#[test]
fn a_host_or_name_that_is_not_plain_gets_no_command() {
    let blocked = |host: &str, sandbox: &str| json!({"host": host, "count": 1, "result": "blocked", "sandbox": sandbox});
    let name = "sa-000000-000000000000";
    let long = vec!["a".repeat(63); 4].join(".") + ".example.com";
    for host in [
        "telemetry example.com",
        "a.example.com;touch",
        "$(touch).example.com",
        "a'b.example.com",
        "a\"b.example.com",
        "a\u{200b}b.example.com",
        "-a.example.com",
        "a..example.com",
        "",
        long.as_str(),
    ] {
        let shown = record_entries(SandboxKind::DockerSandboxes, &[blocked(host, name)], false);
        assert_eq!(shown[0].blocked.as_deref(), Some(BLOCKED_TEXT), "{host:?}");
        assert_eq!(shown[0].command, None, "{host:?}");
    }
    for sandbox in ["sa-0 x", "sb-000", "sa-;touch", "SA-000", "sa-"] {
        let shown = record_entries(
            SandboxKind::DockerSandboxes,
            &[blocked("telemetry.example.com", sandbox)],
            false,
        );
        assert_eq!(
            shown[0].blocked.as_deref(),
            Some(BLOCKED_TEXT),
            "{sandbox:?}"
        );
        assert_eq!(shown[0].command, None, "{sandbox:?}");
    }
    assert!(
        is_plain_host("api.github.com")
            && is_plain_host("10.0.0.1")
            && is_plain_host("a-b.Example.com")
    );
    assert!(
        !is_plain_host(&format!("{}.example.com", "a".repeat(64))),
        "a label of 64"
    );
    let labels = |last: usize| format!("{0}.{0}.{0}.{1}", "a".repeat(63), "d".repeat(last));
    assert!(
        is_plain_host(&labels(61)) && !is_plain_host(&labels(62)),
        "253 bytes in all, and not 254"
    );
    assert!(!is_plain_host("a-.example.com"), "a label ending in -");
    assert!(is_sandbox_name(name));
    assert_eq!(BLOCKED_TEXT, "Blocked: no rule allows it.");
}

/// Letters beyond ASCII look like a plain host's or a sandbox's name and are neither.
#[test]
fn a_letter_beyond_ascii_is_not_plain() {
    assert!(!is_plain_host("b\u{fc}cher.example.com"));
    assert!(!is_plain_host("\u{430}pi.example.com"), "a Cyrillic a");
    assert!(!is_sandbox_name("sa-\u{e9}t\u{e9}"));
    assert!(!is_sandbox_name("sa-\u{661}"), "an Arabic-Indic digit");
    assert_eq!(
        blocked_text(Some("sa-000000-000000000000"), "b\u{fc}cher.example.com"),
        BLOCKED_TEXT
    );
    assert_eq!(blocked_text(None, "telemetry.example.com"), BLOCKED_TEXT);
}

#[test]
fn the_sheet_s_texts_and_a_row_s_label() {
    assert_eq!(SHEET_TITLE, "Sandbox records");
    assert_eq!(NO_RECORDS_TEXT, "No turn of this agent has a record yet.");
    assert_eq!(DENIED_ONLY_LABEL, "Denied only");
    assert_eq!(
        COLUMNS,
        ["Time", "Result", "Action", "What", "Rule", "Reason"]
    );
    let Some(zone) = FixedOffset::west_opt(5 * 3600) else {
        panic!("a zone five hours west");
    };
    assert_eq!(
        row_label(&box_row(1, 31, 2), zone),
        "Dec 9, 2026, 5:00 AM \u{b7} Strands Box: 31 allowed, 2 denied."
    );
}

/// The record's texts name hosts, variables and the sandbox: the view models' `Debug`s print
/// flags and counts only.
#[test]
fn the_debugs_print_flags_and_counts_only() {
    let r = row(
        10,
        SandboxKind::DockerSandboxes,
        RecordState::Read,
        json!({
            "held_back": ["LOG_LEVEL"],
            "said": "Its branch agent/mercury-1a2b3c4d is on this computer.",
            "unplaced": [{"variable": "NPM_TOKEN", "reason": "header"}],
            "truncated": true,
            "note": "A note of the test's.",
        }),
    );
    let header = format!("{:?}", record_header(&r));
    for text in ["LOG_LEVEL", "mercury", "NPM_TOKEN", "note of", "recorded"] {
        assert!(!header.contains(text), "the header's Debug prints a text");
    }
    assert_eq!(
        header,
        "RecordHeaderVm { notes: RecordNotesVm { said: true, held_back: true, unplaced: 1 }, \
         truncated: true, note: true, .. }"
    );
    let entry = json!({"host": "telemetry.example.com", "count": 3, "result": "blocked",
                       "rule": "default", "reason": "not allowed", "sandbox": "sa-000000-000000000000"});
    let shown = record_entries(SandboxKind::DockerSandboxes, &[entry], false);
    let entry = format!("{:?}", shown[0]);
    for text in ["telemetry", "sa-000000", "default", "not allowed", "sbx"] {
        assert!(!entry.contains(text), "the entry's Debug prints a text");
    }
    assert_eq!(entry, "EntryVm { denied: true, blocked: true, .. }");
}
