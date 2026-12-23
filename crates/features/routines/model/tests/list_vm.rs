//! The Routines view's list and its button's mark.

use chrono::{DateTime, FixedOffset, Utc};
use helmsmith_desktop_model::workspaces::RuntimeShape;
use helmsmith_protocol::ids::RoutineId;
use helmsmith_protocol::intent::FlowTypeName;
use helmsmith_protocol::routine::{ChangedBy, ClockTime, Routine, Routines, SchedulePreset};
use helmsmith_routines_model::list_vm::{mark, rows, RoutineRowVm};
use helmsmith_routines_model::routines::{RoutinesAction, RoutinesModel, RoutinesRead};

fn t(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text)
        .unwrap_or_else(|e| panic!("{text}: {e}"))
        .with_timezone(&Utc)
}

fn utc() -> FixedOffset {
    FixedOffset::east_opt(0).unwrap_or_else(|| panic!("UTC"))
}

fn routine(label: &str, spec: serde_json::Value) -> Routine {
    let mut spec = spec;
    spec["label"] = label.into();
    spec["prompt"] = "Plan the day".into();
    Routine {
        id: RoutineId::new(),
        spec: serde_json::from_value(spec).unwrap_or_else(|e| panic!("{e}")),
        enabled: true,
        newer: false,
        next_due_at: None,
        changed_by: ChangedBy::App,
        changed_outside_app: false,
        last_run: None,
        runs_need_you: 0,
        created_at: t("2027-01-10T08:00:00Z"),
        updated_at: t("2027-01-10T08:00:00Z"),
        preset: None,
    }
}

fn weekdays(label: &str) -> Routine {
    let mut r = routine(
        label,
        serde_json::json!({"schedule": {"zone": "UTC", "times": ["50 8 * * 1-5"]}}),
    );
    r.preset = Some(SchedulePreset::Weekdays {
        at: ClockTime {
            hour: 8,
            minute: 50,
        },
    });
    r.next_due_at = Some(t("2027-01-11T08:50:00Z"));
    r
}

fn model_of(routines: Vec<Routine>) -> RoutinesModel {
    let mut model = RoutinesModel::default();
    model.apply(RoutinesAction::Read(RoutinesRead {
        number: 1,
        routines: Some(Routines {
            routines,
            flow_types: vec![FlowTypeName::Solo],
            read_at: t("2027-01-10T09:00:00Z"),
        }),
        failure: None,
    }));
    model
}

fn rows_of(model: &RoutinesModel, connected: bool) -> Vec<RoutineRowVm> {
    rows(
        model,
        connected,
        RuntimeShape::Triangle,
        t("2027-01-10T09:00:00Z"),
        &utc(),
    )
}

#[test]
fn a_row_says_its_schedule_type_and_next_time() {
    let row = &rows_of(&model_of(vec![weekdays("Start of day")]), true)[0];
    assert_eq!(row.label, "Start of day");
    assert_eq!(row.schedule, "Weekdays at 8:50 AM · UTC");
    assert_eq!(row.flow_type, "Solo");
    assert_eq!(row.shape, RuntimeShape::Triangle);
    assert_eq!(row.next.as_deref(), Some("Next Jan 11 at 8:50 AM"));
    assert!(row.scheduled && row.enabled && row.can_run_now && row.can_edit && !row.greyed);
}

#[test]
fn a_paused_row_says_paused() {
    let mut paused = weekdays("Start of day");
    paused.enabled = false;
    paused.next_due_at = None;
    let row = &rows_of(&model_of(vec![paused]), true)[0];
    assert_eq!(row.next.as_deref(), Some("Paused"));
    assert!(!row.enabled);
}

#[test]
fn an_on_demand_row_has_no_next_time_and_no_switch() {
    let row = &rows_of(
        &model_of(vec![routine("Triage", serde_json::json!({}))]),
        true,
    )[0];
    assert_eq!(row.schedule, "On demand");
    assert_eq!(row.next, None);
    assert!(!row.scheduled, "no switch");
}

#[test]
fn rows_are_by_label() {
    let model = model_of(vec![
        routine("triage", serde_json::json!({})),
        routine("Nightly deps", serde_json::json!({})),
        routine("Start of day", serde_json::json!({})),
    ]);
    let labels: Vec<String> = rows_of(&model, true).into_iter().map(|r| r.label).collect();
    assert_eq!(labels, ["Nightly deps", "Start of day", "triage"]);
}

#[test]
fn the_mark_counts_runs_that_need_you() {
    assert_eq!(
        mark(&model_of(vec![routine("A", serde_json::json!({}))])),
        None
    );
    let mut one = routine("A", serde_json::json!({}));
    one.runs_need_you = 1;
    let said = mark(&model_of(vec![one])).unwrap_or_else(|| panic!("a mark"));
    assert_eq!(
        (said.count.get(), said.words.as_str()),
        (1, "1 run needs you")
    );
    let mut many = routine("B", serde_json::json!({}));
    many.runs_need_you = 120;
    let said = mark(&model_of(vec![many])).unwrap_or_else(|| panic!("a mark"));
    assert_eq!(
        (said.count.get(), said.words.as_str()),
        (120, "120 runs need you")
    );
}

#[test]
fn rows_say_the_daemon_s_preset() {
    let mut no_preset = routine(
        "Start of day",
        serde_json::json!({"schedule": {"zone": "UTC", "times": ["0 9 * * 1-5"]}}),
    );
    no_preset.preset = None;
    let row = &rows_of(&model_of(vec![no_preset]), true)[0];
    assert_eq!(
        row.schedule, "Custom: 0 9 * * 1-5 · UTC",
        "never the app's own reading"
    );
}

#[test]
fn a_disconnected_list_is_greyed() {
    let row = &rows_of(&model_of(vec![weekdays("Start of day")]), false)[0];
    assert!(row.greyed);
    assert!(!row.can_run_now && !row.can_edit);
    let mut newer = weekdays("Nightly deps");
    newer.newer = true;
    let row = &rows_of(&model_of(vec![newer]), true)[0];
    assert!(
        !row.can_run_now && !row.can_edit,
        "a newer routine is read-only"
    );
    assert!(row.newer);
}
