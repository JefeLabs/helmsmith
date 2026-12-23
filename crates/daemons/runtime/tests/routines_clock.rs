//! The routines' settling at a start, against the real intents service: a
//! run left `starting` whose intent was made becomes `started` with it, and
//! one whose intent never was becomes `failed`. No program runs: the
//! stand-in harness answers nothing.

use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use helmsmith_agent_run::fake::FakeHarness;
use helmsmith_protocol::agent::Repo;
use helmsmith_protocol::ids::{RepoId, RoutineId, RoutineRunId};
use helmsmith_protocol::intent::{CreateIntentRequest, IntentOrigin, RoutineRunOrigin, SeedInput};
use helmsmith_protocol::routine::{RunReason, RunState};
use helmsmith_runtime::events::{DeltaHub, EventBus};
use helmsmith_runtime::intents::rows::intents::repository_users;
use helmsmith_runtime::intents::{CreateExtras, IntentService, IntentServiceConfig};
use helmsmith_runtime::paths::Paths;
use helmsmith_runtime::repo_coord::RepoCoordinator;
use helmsmith_runtime::repositories::rows::repos::RepoRows;
use helmsmith_runtime::routines::clock::FakeTickClock;
use helmsmith_runtime::routines::{RoutineService, RoutinesConfig};
use helmsmith_runtime::service::{AgentService, AgentServiceConfig};
use helmsmith_runtime::store::{ts, Store};
use helmsmith_runtime::tasks::TaskScope;

const NOW: &str = "2027-01-11T13:00:00Z";

fn t(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text)
        .unwrap_or_else(|e| panic!("{text}: {e}"))
        .with_timezone(&Utc)
}

/// A run of routine `routine`, due at `due`, left `starting` by a stopped
/// daemon.
async fn starting(store: &Store, routine: RoutineId, due: &str) -> RoutineRunId {
    let id = RoutineRunId::new();
    sqlx::query(
        "INSERT INTO routine_runs (id, routine_id, label, flow_type, started_by, automatic, \
         state, due_at, started_at, created_at, updated_at) \
         VALUES (?, ?, 'Start of day', 'solo', 'schedule', 1, 'starting', ?, ?, ?, ?)",
    )
    .bind(id.to_string())
    .bind(routine.to_string())
    .bind(ts(t(due)))
    .bind(ts(t(NOW)))
    .bind(ts(t(NOW)))
    .bind(ts(t(NOW)))
    .execute(store.writer())
    .await
    .unwrap_or_else(|e| panic!("a starting run: {e}"));
    id
}

/// The intents service over `store`, with a stand-in program that is
/// never run.
fn intents_over(store: &Store, bus: &EventBus, paths: Paths) -> IntentService {
    let tasks = TaskScope::new();
    let harness = FakeHarness::scripted(vec![]);
    let repo_coord = RepoCoordinator::new(store.clone(), paths.clone(), repository_users(store));
    let agents = AgentService::new(AgentServiceConfig {
        store: store.clone(),
        bus: bus.clone(),
        deltas: DeltaHub::new(),
        harness: Arc::new(harness.clone()),
        paths: paths.clone(),
        quiet_after: Duration::from_secs(3600),
        tasks: tasks.clone(),
        repo_coord,
        limits: None,
        programs: None,
        agent_env: None,
    });
    IntentService::new(IntentServiceConfig {
        store: store.clone(),
        bus: bus.clone(),
        harness: Arc::new(harness),
        agents,
        paths,
        kicker: None,
        tasks,
    })
}

#[tokio::test]
async fn a_starting_run_whose_intent_was_made_is_started() {
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("a temporary folder: {e}"));
    let paths = Paths {
        home: tmp.path().join("home"),
    };
    paths
        .ensure_dirs()
        .unwrap_or_else(|e| panic!("the home folder: {e}"));
    let folder = tmp.path().join("shop-docs");
    std::fs::create_dir_all(&folder).unwrap_or_else(|e| panic!("shop-docs: {e}"));
    let store = Store::open_in_memory()
        .await
        .unwrap_or_else(|e| panic!("a store: {e}"));
    let repo = Repo {
        id: RepoId::new(),
        path: folder,
        source_control: None,
        created_at: t(NOW),
    };
    store
        .insert_repo(&repo)
        .await
        .unwrap_or_else(|e| panic!("shop-docs: {e}"));
    let bus = EventBus::new(256);
    let intents = intents_over(&store, &bus, paths);
    let routine = RoutineId::new();
    let made = starting(&store, routine, "2027-01-11T12:50:00Z").await;
    let lost = starting(&store, routine, "2027-01-11T12:55:00Z").await;
    let intent = intents
        .create_with(
            CreateIntentRequest {
                repo_id: Some(repo.id),
                kind: None,
                seed: SeedInput::Text("Plan the day".into()),
                more_repo_ids: Vec::new(),
                references: vec![],
            },
            CreateExtras {
                origin: Some(IntentOrigin::Routine(RoutineRunOrigin {
                    run_id: made,
                    routine_id: routine,
                    label: "Start of day".into(),
                    automatic: true,
                    records: Vec::new(),
                    record_count: 0,
                    model: None,
                    effort: None,
                })),
                ..CreateExtras::default()
            },
        )
        .await
        .unwrap_or_else(|e| panic!("the intent: {e:?}"));
    let routines = RoutineService::open(RoutinesConfig {
        store: store.clone(),
        bus,
        clock: FakeTickClock::new(t(NOW)),
    })
    .await
    .unwrap_or_else(|e| panic!("the routines: {e}"));
    let settled = routines
        .settle_at_start()
        .await
        .unwrap_or_else(|e| panic!("the settling: {e:?}"));
    assert_eq!(settled.len(), 2);
    let page = routines
        .runs(routine, None, 10)
        .await
        .unwrap_or_else(|e| panic!("the runs: {e:?}"));
    let of = |id: RoutineRunId| {
        page.runs
            .iter()
            .find(|r| r.id == id)
            .unwrap_or_else(|| panic!("no run {id}"))
            .clone()
    };
    let started = of(made);
    assert_eq!(started.state, RunState::Started);
    assert_eq!(started.intent_id, Some(intent.id));
    let failed = of(lost);
    assert_eq!(failed.state, RunState::Failed);
    assert_eq!(failed.reason_code, Some(RunReason::StoppedWhileStarting));
    assert_eq!(
        failed.reason.as_deref(),
        Some("the daemon stopped while this run was starting")
    );
}
