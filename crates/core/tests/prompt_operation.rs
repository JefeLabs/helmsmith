use helmsmith_protocol::ids::{AlertId, OperationCallId};
use helmsmith_protocol::intent::{IntentOrigin, OperationCallOrigin};
use helmsmith_protocol::prompt_operation::{
    CallStarter, CallTarget, CapSetting, NewPromptOperation, OperationCaps, OperationOutcome,
    OperationScope, PromptOperationOrigin,
};
use serde_json::json;

#[test]
fn a_cap_setting_reads_its_three_forms() {
    let read = |text: &str| {
        serde_json::from_str::<CapSetting>(text).unwrap_or_else(|e| panic!("{text}: {e}"))
    };
    assert_eq!(read("\"default\""), CapSetting::Default);
    assert_eq!(read("\"no_limit\""), CapSetting::NoLimit);
    assert_eq!(read("{\"limit\":20}"), CapSetting::Limit(20));
    assert_eq!(
        serde_json::to_string(&CapSetting::Limit(20)).unwrap_or_default(),
        "{\"limit\":20}"
    );
    assert_eq!(
        serde_json::to_string(&CapSetting::NoLimit).unwrap_or_default(),
        "\"no_limit\""
    );
}

#[test]
fn a_new_operation_takes_its_defaults_and_refuses_unknown_keys() {
    let new: NewPromptOperation = serde_json::from_value(json!({
        "label": "Triage", "prompt": "Triage {row.title}",
        "applies_to": {"target": {"by": "resource", "plugin_id": "github", "resource": "issue"}, "scope": "row"}
    }))
    .unwrap_or_else(|e| panic!("a minimal operation: {e}"));
    assert_eq!(
        (new.outcome, new.record_cap.clone(), new.program),
        (OperationOutcome::Chat, CapSetting::Default, None)
    );
    assert_eq!(new.applies_to.scope, OperationScope::Row);
    let mut extra =
        serde_json::to_value(&new).unwrap_or_else(|e| panic!("an operation as JSON: {e}"));
    extra["on_alert"] = json!("x");
    assert!(serde_json::from_value::<NewPromptOperation>(extra).is_err());
}

#[test]
fn a_call_target_is_tagged_by_on() {
    let t: CallTarget = serde_json::from_value(
        json!({"on": "records", "plugin_id": "github", "resource": "issue", "ids": ["7"]}),
    )
    .unwrap_or_else(|e| panic!("records: {e}"));
    assert!(matches!(t, CallTarget::Records { ref ids, .. } if ids == &["7"]));
    let a: CallTarget = serde_json::from_value(json!({"on": "alert", "alert_id": AlertId::new()}))
        .unwrap_or_else(|e| panic!("an alert: {e}"));
    assert!(matches!(a, CallTarget::Alert { .. }));
    let v: CallTarget = serde_json::from_value(
        json!({"on": "view", "plugin_id": "github", "resource": "issue", "q": "bug"}),
    )
    .unwrap_or_else(|e| panic!("a view: {e}"));
    assert!(matches!(v, CallTarget::View { q: Some(ref q), sort: None, .. } if q == "bug"));
    let s: CallTarget = serde_json::from_value(json!({"on": "shape_view", "shape": "ticket"}))
        .unwrap_or_else(|e| panic!("a shape view: {e}"));
    assert!(matches!(s, CallTarget::ShapeView { filter: None, .. }));
}

#[test]
fn the_caps_need_both_members_and_take_null() {
    assert!(serde_json::from_value::<OperationCaps>(json!({"record_cap": 10})).is_err());
    let caps: OperationCaps = serde_json::from_value(json!({"record_cap": null, "run_cap": 3}))
        .unwrap_or_else(|e| panic!("caps: {e}"));
    assert_eq!((caps.record_cap, caps.run_cap), (None, Some(3)));
}

#[test]
fn an_origin_and_a_starter_say_their_kind_on_the_wire() {
    assert_eq!(
        serde_json::to_value(PromptOperationOrigin::Plugin {
            plugin_id: "github".into()
        })
        .unwrap_or_default(),
        json!({"by": "plugin", "plugin_id": "github"})
    );
    assert_eq!(
        serde_json::to_value(PromptOperationOrigin::User).unwrap_or_default(),
        json!({"by": "user"})
    );
    let alert_id = AlertId::new();
    assert_eq!(
        serde_json::to_value(CallStarter::Alert {
            alert_id,
            monitor_id: "github:stale".into(),
            automatic: true
        })
        .unwrap_or_default(),
        json!({"by": "alert", "alert_id": alert_id, "monitor_id": "github:stale", "automatic": true})
    );
}

#[test]
fn an_operation_origin_says_its_kind_on_the_wire() {
    let call_id = OperationCallId::new();
    let origin = IntentOrigin::Operation(OperationCallOrigin {
        call_id,
        operation_id: "github:triage".into(),
        label: "Triage".into(),
        records: vec![],
        record_count: 3,
    });
    assert_eq!(
        serde_json::to_value(&origin).unwrap_or_default(),
        json!({"operation": {"call_id": call_id, "operation_id": "github:triage", "label": "Triage", "records": [], "record_count": 3}})
    );
}
