//! A routine's card: its schedule, its next run and its last result; and
//! the Routines view's listing: its cards and the lines over them.

use chrono::{DateTime, Utc};
use helmsmith_desktop_model::full_view_vm::{CardStatus, ItemCard};
use helmsmith_desktop_model::words::NOT_CONNECTED_TEXT;
use helmsmith_desktop_model::workspaces::RuntimeShape;
use helmsmith_protocol::ids::RoutineId;
use helmsmith_protocol::intent::FlowTypeName;
use helmsmith_protocol::routine::Routines;
use helmsmith_routines_model::card_vm::{
    last_run_text, routine_card, routines_listing, NOT_RUN_YET_TEXT, ROUTINES_EXPLAINER,
};
use helmsmith_routines_model::list_vm::{
    RoutineRowVm, CHANGED_OUTSIDE_TEXT, NEWER_TEXT, READING_TEXT, READ_FAILED_TEXT,
};
use helmsmith_routines_model::routines::{RoutinesAction, RoutinesModel, RoutinesRead};

fn t(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text)
        .unwrap_or_else(|e| panic!("{text}: {e}"))
        .with_timezone(&Utc)
}

fn row(label: &str) -> RoutineRowVm {
    RoutineRowVm {
        id: RoutineId::new(),
        label: label.into(),
        schedule: "Weekdays at 8:50 AM · UTC".into(),
        flow_type: "Solo",
        shape: RuntimeShape::Circle,
        next: Some("Next Jan 11 at 8:50 AM".into()),
        last_run: Some("Failed".into()),
        needs_you: None,
        newer: false,
        changed_outside: false,
        enabled: true,
        scheduled: true,
        can_run_now: true,
        can_edit: true,
        greyed: false,
    }
}

fn read(routines: Option<Routines>, failure: Option<&str>) -> RoutinesModel {
    let mut model = RoutinesModel::default();
    model.apply(RoutinesAction::Read(RoutinesRead {
        number: 1,
        routines,
        failure: failure.map(str::to_owned),
    }));
    model
}

fn none_read() -> Option<Routines> {
    Some(Routines {
        routines: Vec::new(),
        flow_types: vec![FlowTypeName::Solo],
        read_at: t("2027-01-10T09:00:00Z"),
    })
}

#[test]
fn a_card_says_its_schedule_next_run_and_last_result() {
    let row = row("Weekday triage");
    assert_eq!(
        routine_card(&row),
        ItemCard {
            id: row.id.to_string(),
            name: "Weekday triage".into(),
            status: None,
            lines: vec![
                "Weekdays at 8:50 AM · UTC".into(),
                "Next Jan 11 at 8:50 AM".into(),
                "Last run: Failed".into(),
            ],
            opens: true,
            muted: false,
            pinned: false,
        }
    );
    let mut on_demand = row.clone();
    on_demand.schedule = "On demand".into();
    on_demand.next = None;
    on_demand.last_run = None;
    assert_eq!(
        routine_card(&on_demand).lines,
        vec!["On demand".to_owned(), NOT_RUN_YET_TEXT.to_owned()]
    );
    assert_eq!(last_run_text("Started"), "Last run: Started");
    assert_eq!(NOT_RUN_YET_TEXT, "Not run yet");
}

#[test]
fn a_card_that_needs_you_says_so_first() {
    let mut row = row("Weekday triage");
    row.newer = true;
    row.changed_outside = true;
    row.needs_you = Some("1 run needs you".into());
    assert_eq!(
        routine_card(&row).status,
        Some(CardStatus {
            text: "1 run needs you".into(),
            token: "status-warn"
        })
    );
    row.needs_you = None;
    assert_eq!(
        routine_card(&row).status,
        Some(CardStatus {
            text: NEWER_TEXT.into(),
            token: "status-info"
        })
    );
    row.newer = false;
    assert_eq!(
        routine_card(&row).status,
        Some(CardStatus {
            text: CHANGED_OUTSIDE_TEXT.into(),
            token: "status-info"
        })
    );
}

#[test]
fn cards_are_greyed_while_not_connected() {
    let mut row = row("Weekday triage");
    row.greyed = true;
    let card = routine_card(&row);
    assert!(card.muted && card.opens);
}

#[test]
fn the_listing_says_reading_failed_and_not_connected() {
    let reading = routines_listing(&RoutinesModel::default(), &[], true);
    assert_eq!(reading.notes, vec![READING_TEXT.to_owned()]);
    assert!(!reading.read && !reading.failed);

    let failed = routines_listing(&read(None, Some("refused")), &[], true);
    assert_eq!(failed.notes, vec![READ_FAILED_TEXT.to_owned()]);
    assert!(failed.failed && !failed.read);

    let rows = [row("Weekday triage")];
    let away = routines_listing(&read(none_read(), None), &rows, false);
    assert_eq!(away.notes, vec![NOT_CONNECTED_TEXT.to_owned()]);
    assert!(away.read && !away.failed);
    assert_eq!(away.items, vec![routine_card(&rows[0])]);

    let empty = routines_listing(&read(none_read(), None), &[], true);
    assert!(empty.notes.is_empty() && empty.items.is_empty() && empty.read);
    assert!(ROUTINES_EXPLAINER.starts_with("A routine runs a prompt by itself"));
}
