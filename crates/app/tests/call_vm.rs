//! What the app says of a prompt-based operation's call: an automatic run's
//! notice (its title and text, one clean line each), the count of a burst's
//! rest, and the line of an agent's info that names the operation that made
//! it and what it was given.

mod common;

use common::operations::{
    automatic, call, plugins_with_github, with_mixed_resources, with_records,
};
use smithagents_app::agent_card_vm::{operation_detail, OPERATION_LABEL};
use smithagents_app::call_vm::{
    automatic_notice, more_runs_text, records_text, CallNotice, CallNoticeKind, MAX_RUN_NOTICES,
    MORE_RUNS_TITLE, NO_REASON_TEXT,
};
use smithagents_app::plugins_model::PluginsModel;
use smithagents_core::prompt_operation::{CallStarter, CallState, OperationCall, OperationOutcome};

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
