//! What a range's schedule read logs: its days, its counts and its cut,
//! never a label, a zone, a prompt or a reason. A binary of its own, so its
//! one capture keeps `debug` lines from the first test on.

use std::sync::Arc;

use chrono::{DateTime, TimeDelta, Utc};
use helmsmith_kernel::events::EventBus;
use helmsmith_kernel::store::{ts, Store};
use helmsmith_kernel::test_log::Log;
use helmsmith_protocol::ids::{RoutineId, RoutineRunId};
use helmsmith_routines_service::{RoutineService, RoutinesConfig, SystemTickClock};

fn t(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text)
        .unwrap_or_else(|e| panic!("{text}: {e}"))
        .with_timezone(&Utc)
}

const SPEC: &str = r#"{"label":"Start of day POISON-L","prompt":"Plan POISON-P",
    "schedule":{"zone":"America/New_York","times":["50 8 * * 1-5"]}}"#;

#[tokio::test]
async fn the_span_read_logs_counts_only() {
    let (log, _capturing) = Log::capture_debug();
    let store = Store::open_in_memory()
        .await
        .unwrap_or_else(|e| panic!("a store: {e}"));
    let made = t("2027-01-01T00:00:00Z");
    let routine = RoutineId::new();
    sqlx::query(
        "INSERT INTO routines (id, spec_json, enabled, changed_by, created_at, updated_at) \
         VALUES (?, ?, 1, 'app', ?, ?)",
    )
    .bind(routine.to_string())
    .bind(SPEC)
    .bind(ts(made))
    .bind(ts(made))
    .execute(store.writer())
    .await
    .unwrap_or_else(|e| panic!("the routine: {e}"));
    sqlx::query(
        "INSERT INTO routine_runs (id, routine_id, label, flow_type, started_by, automatic, \
         state, reason_code, reason, created_at, updated_at) VALUES (?, ?, ?, 'solo', 'person', \
         0, 'failed', 'could_not_start', ?, ?, ?)",
    )
    .bind(RoutineRunId::new().to_string())
    .bind(routine.to_string())
    .bind("Start of day POISON-L")
    .bind("POISON-R")
    .bind(ts(t("2027-01-11T10:00:00Z")))
    .bind(ts(t("2027-01-11T10:00:00Z")))
    .execute(store.writer())
    .await
    .unwrap_or_else(|e| panic!("the run: {e}"));
    let service = RoutineService::open(RoutinesConfig {
        store,
        bus: EventBus::new(16),
        clock: Arc::new(SystemTickClock::new()),
    })
    .await
    .unwrap_or_else(|e| panic!("the service: {e}"));
    let starts: Vec<_> = (0..8)
        .map(|d| t("2027-01-11T05:00:00Z") + TimeDelta::days(d))
        .collect();
    let span = service
        .schedule_span(starts)
        .await
        .unwrap_or_else(|e| panic!("the span: {e}"));
    assert_eq!(span.runs.len(), 1);

    let lines = log.lines("schedule");
    let line = lines
        .iter()
        .find(|l| l.contains("days=7"))
        .unwrap_or_else(|| panic!("no read line: {lines:?}"));
    for field in ["due=5", "runs=1", "missed=0", "cut=none"] {
        assert!(line.contains(field), "{field}: {line}");
    }
    let text = log.lines("").join("\n");
    for marker in ["POISON", "America/", "Start of day"] {
        assert!(!text.contains(marker), "{marker}: {text}");
    }
}
