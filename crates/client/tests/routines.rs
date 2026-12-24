//! A daemon's routines through the client, against the real `helmsmithd`
//! started as the tree's helpers start one: a routine on a plain folder
//! made, listed, its schedule checked, paused, its history read, runs-seen,
//! seen and deleted; a refusal a client meets, with its code; and a flow
//! type a newer build wrote, never sent.
//!
//! Nothing is fired: the routine runs on demand, and no program starts. A
//! scheduled routine that is on keeps an idle daemon up; its schedule is
//! never due while a test runs.

mod common;

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use chrono::Utc;
use helmsmith_client::{Client, ClientError, SpawnOptions};
use helmsmith_protocol::agent::AddSourceControl;
use helmsmith_protocol::daemon::{read_lockfile, DaemonInfo};
use helmsmith_protocol::intent::{CrewAs, FlowType};
use helmsmith_protocol::routine::{
    ChangedBy, MissedRuns, NewRoutine, RoutineSchedule, RunState, SaveRoutine, ScheduleCheckRequest,
};

use common::{answered, daemon_bin, ensure_ready, fake_claude, no_agy_or_codex, TestHome};

/// The daemon's start: every stand-in flag.
fn options(home: &Path) -> SpawnOptions {
    let mut args = vec!["--claude-bin".into(), fake_claude().into()];
    args.extend(no_agy_or_codex(home));
    SpawnOptions {
        args,
        env: Vec::new(),
    }
}

fn triage() -> NewRoutine {
    serde_json::from_value(serde_json::json!({"label": "Triage", "prompt": "Triage new issues"}))
        .unwrap_or_else(|e| panic!("{e}"))
}

fn by_app(routine: NewRoutine) -> SaveRoutine {
    SaveRoutine {
        routine,
        by: ChangedBy::App,
    }
}

#[tokio::test]
async fn routines_through_the_client() {
    let home = TestHome::new();
    fs::create_dir_all(home.path()).unwrap_or_else(|e| panic!("the home was not made: {e}"));
    let client = ensure_ready(&home, daemon_bin(), &options(home.path())).await;
    let scratch = tempfile::tempdir().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
    let docs = scratch.path().join("shop-docs");
    fs::create_dir_all(&docs).unwrap_or_else(|e| panic!("shop-docs was not made: {e}"));
    let log = || home.log();
    let repo = client
        .add_repo(&docs, AddSourceControl::None)
        .await
        .unwrap_or_else(|e| panic!("{e}; daemon log:\n{}", log()));
    let mut routine = triage();
    routine.repository = Some(repo.id);
    let made = client
        .create_routine(&by_app(routine.clone()))
        .await
        .unwrap_or_else(|e| panic!("{e}; daemon log:\n{}", log()));
    assert_eq!(made.spec.label, "Triage");
    assert_eq!(made.next_due_at, None);
    let listed = client.routines().await.unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(listed.routines, std::slice::from_ref(&made));

    let check = client
        .check_routine_schedule(&ScheduleCheckRequest {
            schedule: RoutineSchedule {
                zone: "UTC".into(),
                times: vec!["0 9 * * 1-5".into()],
                missed: MissedRuns::Once,
            },
            runs_a_day: Default::default(),
            app_zone: None,
            routine: Some(made.id),
        })
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(check.problem, None);
    assert_eq!(check.next.len(), 5);

    let paused = client
        .set_routine_enabled(made.id, false)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(!paused.enabled);
    let page = client
        .routine_runs(made.id, None, Some(10))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(page.runs.is_empty() && !page.more);
    client
        .routine_runs_seen(Utc::now())
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    client
        .routine_seen(made.id)
        .await
        .unwrap_or_else(|e| panic!("{e}"));

    let mut unlabelled = routine;
    unlabelled.label = String::new();
    let bad = client
        .update_routine(made.id, &by_app(unlabelled))
        .await
        .err()
        .unwrap_or_else(|| panic!("a routine with no label was saved"));
    assert!(answered(&bad, 422, "bad_routine"), "{bad:?}");

    client
        .delete_routine(made.id)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let listed = client.routines().await.unwrap_or_else(|e| panic!("{e}"));
    assert!(listed.routines.is_empty());
}

#[tokio::test]
async fn the_client_never_sends_an_unknown_flow_type() {
    // Nothing listens on port 9: a request would fail to connect.
    let client = Client::new(&DaemonInfo {
        pid: 0,
        port: 9,
        token: "test-token-not-a-real-one".into(),
        version: "test".into(),
        tls: None,
    });
    for flow_type in [
        FlowType::Unknown,
        FlowType::Crew {
            r#as: CrewAs::Unknown,
        },
    ] {
        let mut routine = triage();
        routine.flow_type = flow_type;
        let refused = client
            .create_routine(&by_app(routine.clone()))
            .await
            .err()
            .unwrap_or_else(|| panic!("an unknown flow type was sent"));
        assert!(
            matches!(
                &refused,
                ClientError::Api { status: 422, code, message }
                    if code == "bad_routine" && message == "an unknown flow type is never sent"
            ),
            "{refused:?}"
        );
        let refused = client
            .update_routine(helmsmith_protocol::ids::RoutineId::new(), &by_app(routine))
            .await
            .err()
            .unwrap_or_else(|| panic!("an unknown flow type was sent"));
        assert!(
            matches!(&refused, ClientError::Api { status: 422, .. }),
            "{refused:?}"
        );
    }
}

#[tokio::test]
async fn run_now_through_the_client() {
    let home = TestHome::new();
    fs::create_dir_all(home.path()).unwrap_or_else(|e| panic!("the home was not made: {e}"));
    let client = ensure_ready(&home, daemon_bin(), &options(home.path())).await;
    let scratch = tempfile::tempdir().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
    let docs = scratch.path().join("shop-docs");
    fs::create_dir_all(&docs).unwrap_or_else(|e| panic!("shop-docs was not made: {e}"));
    let log = || home.log();
    let repo = client
        .add_repo(&docs, AddSourceControl::None)
        .await
        .unwrap_or_else(|e| panic!("{e}; daemon log:\n{}", log()));
    let mut routine = triage();
    routine.repository = Some(repo.id);
    let made = client
        .create_routine(&by_app(routine))
        .await
        .unwrap_or_else(|e| panic!("{e}; daemon log:\n{}", log()));
    let preview = client
        .run_routine(made.id, true)
        .await
        .unwrap_or_else(|e| panic!("{e}; daemon log:\n{}", log()));
    assert!(preview.run.is_none());
    let shown = preview.preview.unwrap_or_else(|| panic!("a preview"));
    assert_eq!(
        (shown.message.as_str(), shown.repository),
        ("Triage new issues", repo.id)
    );
    let ran = client
        .run_routine(made.id, false)
        .await
        .unwrap_or_else(|e| panic!("{e}; daemon log:\n{}", log()));
    assert!(ran.preview.is_none());
    let run = ran.run.unwrap_or_else(|| panic!("a run"));
    assert!(
        matches!(run.state, RunState::Started | RunState::Failed),
        "{:?}: {:?}",
        run.state,
        run.reason
    );
    let refused = client
        .cancel_routine_run(made.id, run.id)
        .await
        .err()
        .unwrap_or_else(|| panic!("a working run was cancelled"));
    assert!(answered(&refused, 409, "run_not_held"), "{refused:?}");
}

/// The daemon's start, idling out after 1 s with no client.
fn idling_options(home: &Path) -> SpawnOptions {
    let mut options = options(home);
    options
        .args
        .extend(["--idle-timeout-secs".into(), "1".into()]);
    options
}

/// Never due while a test runs: 09:00 on 1 January.
fn yearly() -> RoutineSchedule {
    RoutineSchedule {
        zone: "UTC".into(),
        times: vec!["0 9 1 1 *".into()],
        missed: MissedRuns::Skip,
    }
}

/// A daemon of a fresh home idling out after 1 s, with one routine on a
/// plain folder (the returned scratch folder) made: scheduled when
/// `schedule`, paused when not `enabled`. The events stream held meanwhile
/// keeps it up; it and the client are dropped.
async fn daemon_with_a_routine(schedule: bool, enabled: bool) -> (TestHome, tempfile::TempDir) {
    let home = TestHome::new();
    fs::create_dir_all(home.path()).unwrap_or_else(|e| panic!("the home was not made: {e}"));
    let client = ensure_ready(&home, daemon_bin(), &idling_options(home.path())).await;
    let events = client
        .events(None)
        .await
        .unwrap_or_else(|e| panic!("{e}; daemon log:\n{}", home.log()));
    let scratch = tempfile::tempdir().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
    let docs = scratch.path().join("shop-docs");
    fs::create_dir_all(&docs).unwrap_or_else(|e| panic!("shop-docs was not made: {e}"));
    let repo = client
        .add_repo(&docs, AddSourceControl::None)
        .await
        .unwrap_or_else(|e| panic!("{e}; daemon log:\n{}", home.log()));
    let mut routine = triage();
    routine.repository = Some(repo.id);
    if schedule {
        routine.schedule = Some(yearly());
    }
    let made = client
        .create_routine(&by_app(routine))
        .await
        .unwrap_or_else(|e| panic!("{e}; daemon log:\n{}", home.log()));
    if !enabled {
        client
            .set_routine_enabled(made.id, false)
            .await
            .unwrap_or_else(|e| panic!("{e}; daemon log:\n{}", home.log()));
    }
    drop(events);
    drop(client);
    (home, scratch)
}

/// Whether the daemon of `home` has gone within `within`: its lockfile has.
async fn exited_within(home: &TestHome, within: Duration) -> bool {
    let deadline = Instant::now() + within;
    while !matches!(read_lockfile(home.path()), Ok(None)) {
        if Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    true
}

/// The daemon of `home`, found through its lockfile (never started again).
fn found(home: &TestHome) -> Client {
    let info = read_lockfile(home.path())
        .unwrap_or_else(|e| panic!("the lockfile was not read: {e}"))
        .unwrap_or_else(|| panic!("the daemon exited; daemon log:\n{}", home.log()));
    Client::new(&info)
}

#[tokio::test]
async fn a_scheduled_routine_keeps_the_daemon_up() {
    let (home, _scratch) = daemon_with_a_routine(true, true).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(
        found(&home).health().await.is_ok(),
        "a scheduled routine keeps the daemon up; daemon log:\n{}",
        home.log()
    );
}

#[tokio::test]
async fn a_paused_routine_lets_it_idle_out() {
    let (home, _scratch) = daemon_with_a_routine(true, false).await;
    assert!(
        exited_within(&home, Duration::from_secs(5)).await,
        "a paused routine kept the daemon up; daemon log:\n{}",
        home.log()
    );
}

#[tokio::test]
async fn an_on_demand_routine_lets_it_idle_out() {
    let (home, _scratch) = daemon_with_a_routine(false, true).await;
    assert!(
        exited_within(&home, Duration::from_secs(5)).await,
        "a routine with no schedule kept the daemon up; daemon log:\n{}",
        home.log()
    );
}

#[tokio::test]
async fn keep_alive_is_not_work_in_flight() {
    let (home, _scratch) = daemon_with_a_routine(true, true).await;
    let health = found(&home)
        .health()
        .await
        .unwrap_or_else(|e| panic!("{e}; daemon log:\n{}", home.log()));
    assert_eq!(health.busy, Some(0), "{health:?}");
}

#[tokio::test]
async fn the_list_carries_read_at_and_preset() {
    use helmsmith_protocol::routine::{ClockTime, SchedulePreset};
    let home = TestHome::new();
    fs::create_dir_all(home.path()).unwrap_or_else(|e| panic!("the home was not made: {e}"));
    let client = ensure_ready(&home, daemon_bin(), &options(home.path())).await;
    let scratch = tempfile::tempdir().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
    let docs = scratch.path().join("shop-docs");
    fs::create_dir_all(&docs).unwrap_or_else(|e| panic!("shop-docs was not made: {e}"));
    let log = || home.log();
    let repo = client
        .add_repo(&docs, AddSourceControl::None)
        .await
        .unwrap_or_else(|e| panic!("{e}; daemon log:\n{}", log()));
    let mut routine = triage();
    routine.repository = Some(repo.id);
    routine.schedule = Some(RoutineSchedule {
        zone: "UTC".into(),
        times: vec!["0 9 * * 1-5".into()],
        missed: MissedRuns::Once,
    });
    let made = client
        .create_routine(&by_app(routine))
        .await
        .unwrap_or_else(|e| panic!("{e}; daemon log:\n{}", log()));
    // Paused at once, so it is never due while the test runs.
    client
        .set_routine_enabled(made.id, false)
        .await
        .unwrap_or_else(|e| panic!("{e}; daemon log:\n{}", log()));
    let before = Utc::now();
    let listed = client.routines().await.unwrap_or_else(|e| panic!("{e}"));
    let after = Utc::now();
    assert!(
        before - chrono::TimeDelta::seconds(5) <= listed.read_at && listed.read_at <= after,
        "read_at is the daemon's clock at the read: {}",
        listed.read_at
    );
    assert_eq!(
        listed.routines[0].preset,
        Some(SchedulePreset::Weekdays {
            at: ClockTime { hour: 9, minute: 0 }
        })
    );
}

#[tokio::test]
async fn routine_work_through_the_client() {
    let home = TestHome::new();
    fs::create_dir_all(home.path()).unwrap_or_else(|e| panic!("the home was not made: {e}"));
    let client = ensure_ready(&home, daemon_bin(), &options(home.path())).await;
    let made = client
        .create_routine(&by_app(triage()))
        .await
        .unwrap_or_else(|e| panic!("{e}; daemon log:\n{}", home.log()));
    let work = client
        .routine_work(made.id)
        .await
        .unwrap_or_else(|e| panic!("{e}; daemon log:\n{}", home.log()));
    assert!(work.waiting.is_empty() && work.unread.is_empty());
    assert_eq!((work.looked_at, work.more), (0, false));
}

#[tokio::test]
async fn the_schedule_is_read() {
    use chrono::{TimeDelta, Timelike};
    let home = TestHome::new();
    fs::create_dir_all(home.path()).unwrap_or_else(|e| panic!("the home was not made: {e}"));
    let client = ensure_ready(&home, daemon_bin(), &options(home.path())).await;
    let scratch = tempfile::tempdir().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
    let docs = scratch.path().join("shop-docs");
    fs::create_dir_all(&docs).unwrap_or_else(|e| panic!("shop-docs was not made: {e}"));
    let log = || home.log();
    let repo = client
        .add_repo(&docs, AddSourceControl::None)
        .await
        .unwrap_or_else(|e| panic!("{e}; daemon log:\n{}", log()));
    // Daily at the minute 12 hours from now: never due while the test runs.
    let at = Utc::now() + TimeDelta::hours(12);
    let mut routine = triage();
    routine.repository = Some(repo.id);
    routine.schedule = Some(RoutineSchedule {
        zone: "UTC".into(),
        times: vec![format!("{} {} * * *", at.minute(), at.hour())],
        missed: MissedRuns::Once,
    });
    client
        .create_routine(&by_app(routine))
        .await
        .unwrap_or_else(|e| panic!("{e}; daemon log:\n{}", log()));
    // The eight UTC midnights from tomorrow's on: ahead of the routine's seam.
    let tomorrow = (Utc::now() + TimeDelta::days(1))
        .date_naive()
        .and_hms_opt(0, 0, 0)
        .unwrap_or_default()
        .and_utc();
    let starts: Vec<_> = (0..8).map(|d| tomorrow + TimeDelta::days(d)).collect();
    let span = client
        .routine_schedule(&starts)
        .await
        .unwrap_or_else(|e| panic!("{e}; daemon log:\n{}", log()));
    assert_eq!(span.due.len(), 1);
    assert_eq!(span.due[0].at.len(), 7);
    let days = client
        .routine_schedule_days(&starts)
        .await
        .unwrap_or_else(|e| panic!("{e}; daemon log:\n{}", log()));
    assert_eq!(days.days.len(), 7);
    assert!(days.days.iter().all(|d| d.counts.due == 1), "{days:?}");
}
