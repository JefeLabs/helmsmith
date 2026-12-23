//! What the app says of a prompt-based operation's call: an automatic run's
//! notice (its title and text, one clean line each), the count of a burst's
//! rest, the line of an agent's info that names the operation that made it
//! and what it was given, and what the call sheet says of a preview (its
//! repository, its records, what Start does and the message's lines), how
//! long Start is waited for and what no answer says.

mod common;

use std::time::Duration;

use common::operations::{
    automatic, call, container_defaults, plugins_with_github, preview, repo_at, repo_id,
    with_mixed_resources, with_records,
};
use helmsmith_client::LONG_OP_TOTAL_TIMEOUT;
use helmsmith_desktop_app::app::agent_card_vm::{operation_detail, OPERATION_LABEL};
use helmsmith_desktop_app::app::call_vm::{
    automatic_notice, left_out_line, message_hidden, message_lines, more_runs_text,
    preview_failed_text, records_line, records_text, repository_line, start_failed_title,
    start_silent_text, start_text, start_wait, CallNotice, CallNoticeKind, MAX_RUN_NOTICES,
    MORE_RUNS_TITLE, NO_REASON_TEXT,
};
use helmsmith_desktop_app::app::plugins_model::PluginsModel;
use helmsmith_desktop_app::app::view_models::CONTAINER_COMMAND_TIMEOUT;
use helmsmith_protocol::agent::MAX_SET_COPIES;
use helmsmith_protocol::intent::AgentDefaults;
use helmsmith_protocol::prompt_operation::{
    CallStarter, CallState, OperationCall, OperationOutcome,
};

/// The notice of `call`, which must have one.
fn notice(call: &OperationCall) -> CallNotice {
    automatic_notice(call).unwrap_or_else(|| panic!("no notice for a call {:?}", call.state))
}

#[test]
fn an_automatic_run_says_what_it_did() {
    let started = notice(&call(1, CallState::Started, automatic(1)));
    assert_eq!(started.kind, CallNoticeKind::Started);
    assert_eq!(started.title, "Started by an alert: Triage this issue");
    assert_eq!(started.text, "It is in the Agents list.");
    let mut intent = call(5, CallState::Started, automatic(5));
    intent.outcome = OperationOutcome::Intent;
    assert_eq!(notice(&intent).text, "It is in the Intents list.");
    let mut not_run = call(2, CallState::NotRun, automatic(2));
    not_run.reason = Some(
        "not run: this daemon already started 50 automatic runs in the last 24 hours, the most it starts"
            .into(),
    );
    let said = notice(&not_run);
    assert_eq!(
        (said.kind, said.title.as_str()),
        (CallNoticeKind::NotRun, "Not run: Triage this issue")
    );
    assert!(said
        .text
        .starts_with("not run: this daemon already started 50"));
    let mut failed = call(3, CallState::Failed, automatic(3));
    failed.reason = None;
    let said = notice(&failed);
    assert_eq!(
        (said.kind, said.title.as_str(), said.text.as_str()),
        (
            CallNoticeKind::Failed,
            "Failed: Triage this issue",
            NO_REASON_TEXT
        )
    );
    assert_eq!(
        automatic_notice(&call(4, CallState::Starting, automatic(4))),
        None
    );
    assert_eq!(MAX_RUN_NOTICES, 3);
    assert_eq!(MORE_RUNS_TITLE, "More automatic runs");
}

#[test]
fn a_waiting_call_has_no_notice() {
    let mut waiting = call(6, CallState::Waiting, automatic(6));
    waiting.reason = Some("waits for a free slot: a made-up slot".into());
    assert_eq!(automatic_notice(&waiting), None);
}

#[test]
fn a_reason_is_one_clean_line() {
    let mut c = call(1, CallState::NotRun, automatic(1));
    c.reason = Some("not run:\nfirst\u{202e} second".into());
    c.label = "Tri\u{200b}age\nthis".into();
    let said = notice(&c);
    assert!(!said.text.contains('\n') && !said.text.contains('\u{202e}'));
    assert!(!said.title.contains('\n') && !said.title.contains('\u{200b}'));
    assert!(said.text.starts_with("not run:"), "the reason is kept");
}

#[test]
fn one_record_not_listed_is_singular() {
    let plugins = plugins_with_github();
    let unlisted = with_records(call(1, CallState::Started, CallStarter::Person), &[], 1);
    assert_eq!(records_text(&unlisted, &plugins), "1 record");
}

#[test]
fn no_records_read_as_no_records() {
    let plugins = plugins_with_github();
    let none = with_records(call(2, CallState::Started, CallStarter::Person), &[], 0);
    assert_eq!(records_text(&none, &plugins), "No records");
    let none_listed = with_records(call(3, CallState::Started, CallStarter::Person), &["1"], 0);
    assert_eq!(records_text(&none_listed, &plugins), "No records");
}

#[test]
fn one_more_automatic_run_is_singular() {
    assert_eq!(
        more_runs_text(1),
        "1 more automatic run of monitors' operations ended. Look at the alerts' rows in Alerts."
    );
    assert_eq!(
        more_runs_text(2),
        "2 more automatic runs of monitors' operations ended. Look at the alerts' rows in Alerts."
    );
}

#[test]
fn a_reason_blank_once_cleaned_reads_as_no_reason() {
    let mut c = call(1, CallState::Failed, automatic(1));
    c.reason = Some(" \u{200b}\n\u{202e} ".into());
    assert_eq!(notice(&c).text, NO_REASON_TEXT);
}

#[test]
fn an_agent_s_info_names_its_operation_and_records() {
    let plugins = plugins_with_github();
    let one = call(1, CallState::Started, CallStarter::Person);
    assert_eq!(
        operation_detail(&one, &plugins),
        ("Operation", "Triage this issue, on Issues 42".to_owned())
    );
    assert_eq!(OPERATION_LABEL, "Operation");
    let many = with_records(
        call(2, CallState::Started, automatic(2)),
        &["1", "2", "3"],
        3,
    );
    assert_eq!(
        operation_detail(&many, &plugins).1,
        "Triage this issue, on 3 records of Issues, when an alert opened"
    );
    let mixed = with_mixed_resources(call(3, CallState::Started, CallStarter::Person));
    assert_eq!(
        operation_detail(&mixed, &plugins).1,
        "Triage this issue, on 3 records"
    );
    assert_eq!(
        more_runs_text(497),
        "497 more automatic runs of monitors' operations ended. Look at the alerts' rows in Alerts."
    );
}

#[test]
fn a_call_given_no_record_is_named_by_its_operation_alone() {
    let plugins = plugins_with_github();
    let none = with_records(call(1, CallState::Started, CallStarter::Person), &[], 0);
    assert_eq!(
        operation_detail(&none, &plugins),
        (OPERATION_LABEL, "Triage this issue".to_owned())
    );
    let listed = with_records(call(2, CallState::Started, automatic(2)), &["1"], 0);
    assert_eq!(
        operation_detail(&listed, &plugins).1,
        "Triage this issue, when an alert opened"
    );
    assert_eq!(
        records_text(&none, &plugins),
        "No records",
        "standing alone"
    );
}

#[test]
fn a_resource_the_model_does_not_hold_is_named_by_its_kind() {
    let unknown = PluginsModel::default();
    let one = call(1, CallState::Started, CallStarter::Person);
    assert_eq!(records_text(&one, &unknown), "issue 42");
    let many = with_records(
        call(2, CallState::Started, CallStarter::Person),
        &["1", "2"],
        7,
    );
    assert_eq!(records_text(&many, &unknown), "7 records of issue");
}

#[test]
fn a_record_id_and_a_label_are_shown_on_one_line() {
    let plugins = plugins_with_github();
    let mut odd = with_records(
        call(1, CallState::Started, CallStarter::Person),
        &["4\n2\u{202e}"],
        1,
    );
    odd.label = "Triage\nthis".into();
    let (_, line) = operation_detail(&odd, &plugins);
    assert!(
        !line.contains('\n') && !line.contains('\u{202e}'),
        "{line:?}"
    );
    assert!(line.starts_with("Triage this, on Issues 4"), "{line:?}");
}

#[test]
fn the_preview_s_lines() {
    // Three records, none left out, in the message.
    let mut p = preview(3, 0, false);
    assert_eq!(records_line(&p), "3 records go to the agent.");
    assert_eq!(left_out_line(&p), None);
    p.records = 1;
    p.left_out = 1997;
    assert_eq!(records_line(&p), "1 record goes to the agent.");
    assert_eq!(
        left_out_line(&p).as_deref(),
        Some("1997 more are left out; the message says why.")
    );
    p.records = 0;
    assert_eq!(records_line(&p), "No record goes to the agent.");
    assert_eq!(
        repository_line(repo_id(9), &[]),
        "Runs in a repository the daemon chose."
    );
    assert_eq!(
        start_text(OperationOutcome::Intent, "Build box"),
        "Start makes a new intent on Build box, seeded with this message."
    );
    assert_eq!(
        start_text(OperationOutcome::Chat, "Build box"),
        "Start makes a new agent on Build box and sends it this message."
    );
    assert_eq!(
        preview_failed_text("the record 42 is gone"),
        "The message could not be composed: the record 42 is gone"
    );
    assert_eq!(start_failed_title("Triage"), "Could not start Triage");
}

#[test]
fn a_repository_is_named_by_its_folder_on_one_clean_line() {
    let repos = [
        repo_at("/work/octo/alpha", 1),
        repo_at("/work/octo/be\u{202e}ta\n", 2),
    ];
    assert_eq!(repository_line(repo_id(1), &repos), "Runs in alpha.");
    let odd = repository_line(repo_id(2), &repos);
    assert!(!odd.contains('\u{202e}') && !odd.contains('\n'), "{odd:?}");
    assert!(odd.starts_with("Runs in be ta"), "{odd:?}");
}

#[test]
fn the_message_is_drawn_line_by_line_and_a_hidden_character_is_found() {
    assert_eq!(
        message_lines("a\r\nb\tc\u{2028}d"),
        vec!["a", "b    c", "d"]
    );
    assert_eq!(
        message_lines("one\n\nthree\n"),
        vec!["one", "", "three", ""]
    );
    assert!(!message_hidden("line one\n\tline two"));
    assert!(!message_hidden("one\r\ntwo"));
    assert!(message_hidden("look\u{202e}here"));
    assert!(message_hidden("zero\u{200b}width"));
}

#[test]
fn start_waits_as_a_create_does() {
    let t = Duration::from_secs(10);
    assert_eq!(
        start_wait(OperationOutcome::Intent, 1, Some(&container_defaults()), t),
        t
    );
    assert_eq!(
        start_wait(OperationOutcome::Chat, 1, Some(&container_defaults()), t),
        CONTAINER_COMMAND_TIMEOUT.max(t)
    );
    assert_eq!(
        start_wait(OperationOutcome::Chat, 1, None, t),
        Duration::from_secs(660),
        "before the defaults load, as for a set of one copy, which the daemon may make"
    );
    assert_eq!(
        start_wait(OperationOutcome::Intent, 1, None, t),
        t,
        "an intent's start makes no agent"
    );
    // A worktree with no sandbox: the agent gets a working copy of each repository.
    let worktree = AgentDefaults::default();
    assert_eq!(
        start_wait(OperationOutcome::Chat, 1, Some(&worktree), t),
        CONTAINER_COMMAND_TIMEOUT
    );
    assert_eq!(
        start_wait(OperationOutcome::Chat, 2, Some(&worktree), t),
        Duration::from_secs(1260)
    );
    assert_eq!(
        start_wait(OperationOutcome::Chat, MAX_SET_COPIES, Some(&worktree), t),
        LONG_OP_TOTAL_TIMEOUT
    );
    assert_eq!(
        start_wait(OperationOutcome::Intent, MAX_SET_COPIES, Some(&worktree), t),
        t,
        "an intent's start makes no agent"
    );
}

#[test]
fn a_start_that_got_no_answer_says_where_to_look() {
    assert_eq!(
        start_silent_text(OperationOutcome::Chat),
        "The daemon did not answer in time. The agent may still have been made: look in the Agents list before you start this again."
    );
    assert_eq!(
        start_silent_text(OperationOutcome::Intent),
        "The daemon did not answer in time. The intent may still have been made: look in the Intents list before you start this again."
    );
}
