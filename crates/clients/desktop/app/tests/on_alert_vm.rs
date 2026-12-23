//! What a monitor's prompt-based operation sheet and the Alerts entry's rows
//! say of it: a monitor's lines, an alert's line from the newest call started
//! from it, the `Operation` menu's entries and what Save sends.

mod common;

use common::operations::{automatic, by_hand_on, call, caps, follow_up, loaded_with, operation};
use helmsmith_desktop_app::app::on_alert_vm::{
    alert_line, change, follow_up_lines, operation_items, removed_text, saved_text, sheet_title,
    unread_text, OnAlertChange, UNLISTED_TEXT,
};
use helmsmith_desktop_app::app::operations::OperationsRead;
use helmsmith_protocol::ids::IntentId;
use helmsmith_protocol::prompt_operation::{
    CallState, CapSetting, OnAlert, OperationOutcome, OperationScope, PromptOperation,
};

/// The texts of a menu's entries, in order.
fn texts(items: Vec<(Option<String>, String)>) -> Vec<String> {
    items.into_iter().map(|(_, text)| text).collect()
}

#[test]
fn a_monitor_s_lines_say_what_it_runs_and_how_often() {
    let mut model = loaded_with(
        vec![operation("triage", OperationScope::Row)],
        caps(Some(2000), Some(5)),
    );
    let mut f = follow_up("m1", "triage");
    f.runs_last_day = 3;
    assert_eq!(
        follow_up_lines(&f, &model),
        vec![
            "When it alerts: Triage triage".to_owned(),
            "Run cap: Default (5). Automatic runs in the last 24 hours: 3.".to_owned(),
        ]
    );
    f.on_alert.run_cap = CapSetting::NoLimit;
    f.note = Some(
        "an automatic run of this operation will not run: it starts an agent only in a \
         container, or in a sandbox as a worktree agent"
            .into(),
    );
    let lines = follow_up_lines(&f, &model);
    assert_eq!(
        lines[1],
        "Run cap: No limit. Automatic runs in the last 24 hours: 3."
    );
    assert_eq!(
        lines[2],
        "an automatic run of this operation will not run: it starts an agent only in a \
         container, or in a sandbox as a worktree agent"
    );
    model.remove_operation("triage");
    assert_eq!(
        follow_up_lines(&f, &model)[0],
        "When it alerts: a prompt-based operation this app does not list"
    );
}

#[test]
fn the_run_cap_line_never_guesses_a_default() {
    let mut model = loaded_with(
        vec![operation("triage", OperationScope::Row)],
        caps(Some(2000), Some(5)),
    );
    // A re-read whose caps' read failed:
    model.load(OperationsRead {
        number: 2,
        operations: Some(vec![operation("triage", OperationScope::Row)]),
        follow_ups: Some(vec![]),
        caps: None,
        calls: None,
        failure: None,
    });
    assert_eq!(
        follow_up_lines(&follow_up("m1", "triage"), &model)[1],
        "Run cap: Default. Automatic runs in the last 24 hours: 0."
    );
}

#[test]
fn a_note_is_one_clean_line() {
    let model = loaded_with(
        vec![operation("triage", OperationScope::Row)],
        caps(Some(2000), Some(5)),
    );
    let mut f = follow_up("m1", "triage");
    f.note = Some("will not run:\nno\tcontainer".into());
    assert_eq!(follow_up_lines(&f, &model)[2], "will not run: no container");
    f.note = Some(" \n ".into());
    assert_eq!(
        follow_up_lines(&f, &model).len(),
        2,
        "a note of spaces only is a line"
    );
}

#[test]
fn an_alert_s_line_says_what_its_operation_did() {
    assert_eq!(
        alert_line(&call(1, CallState::Starting, automatic(1))),
        "Operation Triage this issue: starting."
    );
    assert_eq!(
        alert_line(&call(1, CallState::Started, automatic(1))),
        "Operation Triage this issue: started an agent."
    );
    let mut intent = call(2, CallState::Started, by_hand_on(1));
    intent.agent_id = None;
    intent.intent_id = Some(IntentId::new());
    assert_eq!(
        alert_line(&intent),
        "Operation Triage this issue: made an intent."
    );
    let mut not_run = call(3, CallState::NotRun, automatic(1));
    not_run.reason = Some(
        "not run: this monitor's operation reached its run cap of 5 in the last 24 hours".into(),
    );
    assert_eq!(
        alert_line(&not_run),
        "Operation Triage this issue: not run: this monitor's operation reached its run cap \
         of 5 in the last 24 hours"
    );
    not_run.reason = None;
    assert_eq!(
        alert_line(&not_run),
        "Operation Triage this issue: not run."
    );
    let mut failed = call(4, CallState::Failed, automatic(1));
    assert_eq!(alert_line(&failed), "Operation Triage this issue: failed.");
    failed.reason = Some("the repository\nis gone".into());
    assert_eq!(
        alert_line(&failed),
        "Operation Triage this issue: the repository is gone"
    );
}

#[test]
fn a_waiting_call_s_line() {
    let mut waiting = call(5, CallState::Waiting, automatic(1));
    waiting.reason = Some("waits for a free slot: a made-up slot".into());
    assert_eq!(
        alert_line(&waiting),
        "Operation Triage this issue: waits for a free slot."
    );
}

#[test]
fn the_menu_keeps_an_operation_it_does_not_list() {
    let ops = [operation("triage", OperationScope::Row)];
    let offered: Vec<&PromptOperation> = ops.iter().collect();
    assert_eq!(
        texts(operation_items(None, &offered, None)),
        ["None", "Triage triage"]
    );
    assert_eq!(
        texts(operation_items(Some("triage"), &offered, ops.first())),
        ["None", "Triage triage"],
        "an operation offered is listed once"
    );
    assert_eq!(
        texts(operation_items(Some("gone"), &offered, None)),
        [
            "None",
            "Triage triage",
            "A prompt-based operation this app does not list"
        ]
    );
    let mut make = operation("make", OperationScope::Row);
    make.outcome = OperationOutcome::Intent;
    let items = operation_items(Some("make"), &offered, Some(&make));
    assert_eq!(
        items.last(),
        Some(&(Some("make".to_owned()), "Triage make".to_owned()))
    );
    assert_eq!(texts(items), ["None", "Triage triage", "Triage make"]);
    assert_eq!(
        UNLISTED_TEXT,
        "A prompt-based operation this app does not list"
    );
}

#[test]
fn save_sends_only_what_changed() {
    let read = OnAlert {
        operation_id: "triage".into(),
        run_cap: CapSetting::Default,
    };
    assert_eq!(
        change(Some(&read), Some("triage"), CapSetting::Default),
        OnAlertChange::Nothing
    );
    assert_eq!(
        change(Some(&read), Some("triage"), CapSetting::Limit(10)),
        OnAlertChange::Set(OnAlert {
            operation_id: "triage".into(),
            run_cap: CapSetting::Limit(10)
        })
    );
    assert_eq!(
        change(Some(&read), Some("other"), CapSetting::Default),
        OnAlertChange::Set(OnAlert {
            operation_id: "other".into(),
            run_cap: CapSetting::Default
        })
    );
    assert_eq!(
        change(Some(&read), None, CapSetting::Default),
        OnAlertChange::Remove
    );
    assert_eq!(
        change(None, None, CapSetting::Default),
        OnAlertChange::Nothing
    );
    assert_eq!(
        change(None, Some("triage"), CapSetting::NoLimit),
        OnAlertChange::Set(OnAlert {
            operation_id: "triage".into(),
            run_cap: CapSetting::NoLimit
        })
    );
}

#[test]
fn the_sheet_s_sentences_name_the_monitor_as_one_line() {
    assert_eq!(sheet_title("Stale issues"), "When Stale issues alerts");
    assert_eq!(sheet_title("Stale\nissues"), "When Stale issues alerts");
    assert_eq!(
        saved_text("Stale issues"),
        "Saved what Stale issues runs when it alerts."
    );
    assert_eq!(
        removed_text("Stale issues"),
        "Stale issues runs no operation when it alerts now."
    );
    assert_eq!(
        unread_text("internal error"),
        "What this monitor runs could not be read: internal error"
    );
}
