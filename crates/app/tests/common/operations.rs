//! Prompt-based operations, their calls, monitors' follow-ups and the caps'
//! defaults for the tests, built by hand as the daemon serves them. Every
//! value is made up.

use chrono::{DateTime, TimeDelta, Utc};
use smithagents_app::operations::OperationsRead;
use smithagents_core::ids::OperationCallId;
use smithagents_core::plugin::RecordRef;
use smithagents_core::prompt_operation::{
    CallStarter, CallState, CapSetting, MonitorFollowUp, OnAlert, OperationAppliesTo,
    OperationCall, OperationCaps, OperationOutcome, OperationScope, OperationTarget,
    PromptOperation, PromptOperationOrigin,
};
use uuid::Uuid;

use super::monitors::alert_id;

/// When call 0 was made; call `n` was made `n` seconds later.
pub const CALL_TIME: &str = "2026-12-13T09:00:00Z";

pub fn call_time() -> DateTime<Utc> {
    CALL_TIME
        .parse()
        .unwrap_or_else(|e| panic!("CALL_TIME is a time: {e}"))
}

/// A person's operation `id` over GitHub's `issue` that opens a chat,
/// labelled `Triage <id>`.
pub fn operation(id: &str, scope: OperationScope) -> PromptOperation {
    PromptOperation {
        id: id.into(),
        origin: PromptOperationOrigin::User,
        label: format!("Triage {id}"),
        applies_to: OperationAppliesTo {
            target: OperationTarget::Resource {
                plugin_id: "github".into(),
                resource: "issue".into(),
            },
            scope,
        },
        prompt: "Triage this issue".into(),
        outcome: OperationOutcome::Chat,
        repository: None,
        program: None,
        model: None,
        effort: None,
        record_cap: CapSetting::Default,
    }
}

/// Plugin `plugin`'s operation `<plugin>:<id>` over its `issue`, otherwise as
/// [`operation`] builds it.
pub fn plugin_operation(plugin: &str, id: &str, scope: OperationScope) -> PromptOperation {
    let mut op = operation(&format!("{plugin}:{id}"), scope);
    op.origin = PromptOperationOrigin::Plugin {
        plugin_id: plugin.into(),
    };
    op.label = format!("Triage {id}");
    op.applies_to.target = OperationTarget::Resource {
        plugin_id: plugin.into(),
        resource: "issue".into(),
    };
    op
}

/// Call `n`'s id: the UUID whose number is `n`.
pub fn call_id(n: u128) -> OperationCallId {
    OperationCallId(Uuid::from_u128(n))
}

/// Call `n` of operation `op1`, labelled `Triage this issue`, made
/// [`CALL_TIME`] plus `n` seconds, on one record: `42` of GitHub's `issue`.
pub fn call(n: u128, state: CallState, started_by: CallStarter) -> OperationCall {
    let seconds = i64::try_from(n).unwrap_or_else(|e| panic!("a call's number: {e}"));
    let at = call_time() + TimeDelta::seconds(seconds);
    OperationCall {
        id: call_id(n),
        operation_id: "op1".into(),
        label: "Triage this issue".into(),
        started_by,
        state,
        outcome: OperationOutcome::Chat,
        agent_id: None,
        intent_id: None,
        records: vec![RecordRef {
            plugin_id: "github".into(),
            resource: "issue".into(),
            id: "42".into(),
        }],
        record_count: 1,
        left_out: 0,
        reason: None,
        created_at: at,
        updated_at: at,
    }
}

fn on_alert(alert: u128, automatic: bool) -> CallStarter {
    let n = u32::try_from(alert).unwrap_or_else(|e| panic!("an alert's number: {e}"));
    CallStarter::Alert {
        alert_id: alert_id(n),
        monitor_id: "m1".into(),
        automatic,
    }
}

/// A call monitor `m1` made by itself when alert `alert` opened.
pub fn automatic(alert: u128) -> CallStarter {
    on_alert(alert, true)
}

/// A call a person made from alert `alert`'s row.
pub fn by_hand_on(alert: u128) -> CallStarter {
    on_alert(alert, false)
}

/// Monitor `monitor`'s follow-up: operation `operation` with the default run
/// cap, no run in the last day and no note.
pub fn follow_up(monitor: &str, operation: &str) -> MonitorFollowUp {
    MonitorFollowUp {
        monitor_id: monitor.into(),
        on_alert: OnAlert {
            operation_id: operation.into(),
            run_cap: CapSetting::Default,
        },
        runs_last_day: 0,
        note: None,
    }
}

/// The caps' defaults; `None` is no limit.
pub fn caps(record: Option<u32>, run: Option<u32>) -> OperationCaps {
    OperationCaps {
        record_cap: record,
        run_cap: run,
    }
}

/// Read 1 of a connect: two operations (`op1` on a row, `op2` on a
/// selection), no follow-up, the caps 2000 and 5, and no call.
pub fn loaded() -> OperationsRead {
    OperationsRead {
        number: 1,
        operations: Some(vec![
            operation("op1", OperationScope::Row),
            operation("op2", OperationScope::Selection),
        ]),
        follow_ups: Some(Vec::new()),
        caps: Some(caps(Some(2000), Some(5))),
        calls: Some(Vec::new()),
        failure: None,
    }
}
