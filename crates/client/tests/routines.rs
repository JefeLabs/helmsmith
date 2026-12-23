//! A daemon's routines through the client, against the real `helmsmithd`
//! started as the tree's helpers start one: a routine on a plain folder
//! made, listed, its schedule checked, paused, its history read, runs-seen,
//! seen and deleted; a refusal a client meets, with its code; and a flow
//! type a newer build wrote, never sent.
//!
//! Nothing is fired: the routine runs on demand, and no program starts.

mod common;

use std::fs;
use std::path::Path;

use chrono::Utc;
use helmsmith_client::{Client, ClientError, SpawnOptions};
use helmsmith_protocol::agent::AddSourceControl;
use helmsmith_protocol::daemon::DaemonInfo;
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
