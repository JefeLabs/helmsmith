//! A routine's Solo runs over the daemon's real intents and agents, through
//! the shared gate, as `main.rs` wires them: a due time starts a run end to
//! end, a plain folder's last run is freed first, two routines on one plain
//! folder take turns, a queued run holds its place in the slot, and old
//! runs' agents are closed with their worktrees kept. No program runs.
#![cfg(unix)]

mod common;
#[path = "common/routine_world.rs"]
mod routine_world;

use std::time::Duration;

use helmsmith_agents_service::fixtures::intent_in;
use helmsmith_protocol::intent::{IntentState, IntentVersion, VersionAuthor};
use helmsmith_protocol::prompt_operation::{
    CallStarter, CallState, OperationCall, OperationOutcome,
};
use helmsmith_protocol::routine::{RunReason, RunState};
use helmsmith_runtime::agents::rows::agents::AgentRows;
use helmsmith_runtime::git::with_git_program;
use helmsmith_runtime::intents::rows::intents::IntentRows;
use helmsmith_runtime::operations::rows::operations::OperationRows;
use helmsmith_runtime::operations::{OtherAutomatic, SlotUser};
use routine_world::{world, RunWorld};
use serde_json::json;

async fn intent_of(
    w: &RunWorld,
    id: helmsmith_protocol::ids::IntentId,
) -> helmsmith_protocol::intent::Intent {
    w.store
        .get_intent(id)
        .await
        .unwrap_or_else(|e| panic!("reads the intent: {e}"))
        .unwrap_or_else(|| panic!("the intent is there"))
}

#[tokio::test]
async fn a_due_time_starts_a_solo_run_end_to_end() {
    let mut w = world().await;
    let id = w.make("Start of day", &w.web.clone(), json!({})).await;
    w.pass_to_due().await;
    let row = w.settled(id).await;
    assert_eq!(row.state, RunState::Started, "{:?}", row.reason);
    let intent = intent_of(&w, row.intent_id.unwrap_or_else(|| panic!("an intent"))).await;
    assert_eq!(intent.state, IntentState::Sent);
    assert_eq!(intent.routine_origin().map(|o| o.run_id), Some(row.id));
    let agent = intent.agent_id.unwrap_or_else(|| panic!("an agent"));
    w.idle(agent).await;
    let prompts = w
        .turns
        .prompts
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    assert!(
        prompts
            .iter()
            .any(|p| p.contains("## Request\n\nPlan my day")),
        "{prompts:?}"
    );
}

#[tokio::test]
async fn the_last_run_on_a_plain_folder_frees_it_first() {
    let mut w = world().await;
    let docs = w.plain("shop-docs").await;
    let id = w.make("Start of day", &docs, json!({})).await;
    w.pass_to_due().await;
    let first = w.settled(id).await;
    assert_eq!(first.state, RunState::Started, "{:?}", first.reason);
    let first_intent = intent_of(&w, first.intent_id.unwrap_or_default()).await;
    let first_agent = first_intent.agent_id.unwrap_or_else(|| panic!("an agent"));
    w.idle(first_agent).await;
    w.pass_to_next_day().await;
    let second = w.settled(id).await;
    assert_ne!(second.id, first.id);
    assert_eq!(second.state, RunState::Started, "{:?}", second.reason);
    assert_eq!(
        intent_of(&w, first_intent.id).await.state,
        IntentState::Resolved
    );
    let closed = w
        .store
        .get_agent(first_agent)
        .await
        .unwrap_or_else(|e| panic!("reads: {e}"))
        .and_then(|a| a.closed_at);
    assert!(closed.is_some(), "the last run's agent is closed");
    assert_eq!(
        intent_of(&w, second.intent_id.unwrap_or_default())
            .await
            .state,
        IntentState::Sent
    );
}

#[tokio::test]
async fn a_person_s_intent_on_the_folder_refuses_the_run_at_once() {
    let mut w = world().await;
    let docs = w.plain("shop-docs").await;
    let agent = w
        .agents
        .create_agent(docs.id)
        .await
        .unwrap_or_else(|e| panic!("an agent: {e}"));
    let mut own = intent_in(docs.id, "own", IntentState::Sent, false);
    own.agent_id = Some(agent.id);
    let version = IntentVersion {
        intent_id: own.id,
        version: 1,
        author: VersionAuthor::Seed,
        content: own.content.clone(),
        at: own.created_at,
    };
    w.store
        .insert_intent(&own, &version)
        .await
        .unwrap_or_else(|e| panic!("writes the intent: {e}"));
    let id = w.make("Start of day", &docs, json!({})).await;
    w.pass_to_due().await;
    let row = w.settled(id).await;
    assert_eq!(
        (row.state, row.reason_code),
        (RunState::NotRun, Some(RunReason::FolderYours))
    );
}

#[tokio::test]
async fn two_routines_on_one_plain_folder_take_turns() {
    let mut w = world().await;
    let docs = w.plain("shop-docs").await;
    w.turns.hold();
    let a = w.make("Start of day", &docs, json!({})).await;
    let b = w
        .make(
            "Nightly deps",
            &docs,
            json!({"schedule": {"zone": "America/New_York", "times": ["55 8 * * 1-5"]}}),
        )
        .await;
    // A runs, its turn held open.
    w.pass_to_due().await;
    let a_run = w.settled(a).await;
    assert_eq!(a_run.state, RunState::Started, "{:?}", a_run.reason);
    let a_intent = intent_of(&w, a_run.intent_id.unwrap_or_default()).await;
    let a_agent = a_intent.agent_id.unwrap_or_else(|| panic!("an agent"));
    // B's due time: held by A's run, never "your own".
    w.pass_and_tick(Duration::from_secs(5 * 60)).await;
    let b_held = w.settled(b).await;
    assert_eq!(
        (b_held.state, b_held.reason_code, b_held.reason.as_deref()),
        (
            RunState::Held,
            Some(RunReason::FolderRoutine),
            Some("another routine's run is using this folder")
        )
    );
    // A's turn ends: B is released, A's run freed first.
    w.turns.release(1);
    w.idle(a_agent).await;
    w.pass_and_tick(Duration::from_secs(30)).await;
    let b_run = w.settled(b).await;
    assert_eq!(b_run.id, b_held.id);
    assert_eq!(b_run.state, RunState::Started, "{:?}", b_run.reason);
    assert_eq!(
        intent_of(&w, a_intent.id).await.state,
        IntentState::Resolved
    );
    let b_intent = intent_of(&w, b_run.intent_id.unwrap_or_default()).await;
    assert_eq!(b_intent.state, IntentState::Sent);
    // B's turn ends; A's next due time frees B's idle run the same way.
    w.turns.unhold();
    w.turns.release(1);
    w.idle(b_intent.agent_id.unwrap_or_default()).await;
    w.pass_to_next_day().await;
    let a_next = w.settled(a).await;
    assert_ne!(a_next.id, a_run.id);
    assert_eq!(a_next.state, RunState::Started, "{:?}", a_next.reason);
    assert_eq!(
        intent_of(&w, b_intent.id).await.state,
        IntentState::Resolved
    );
    for id in [a, b] {
        assert!(w
            .rows(id)
            .await
            .iter()
            .all(|r| r.reason_code != Some(RunReason::FolderYours)));
    }
}

#[tokio::test]
async fn a_queued_automatic_run_holds_its_slot() {
    let mut w = world().await;
    w.space_starts().await;
    w.turns.hold();
    let a = w.make("Start of day", &w.web.clone(), json!({})).await;
    let b = w.make("Nightly deps", &w.web.clone(), json!({})).await;
    w.pass_to_due().await;
    let (a_run, b_run) = (w.settled(a).await, w.settled(b).await);
    let states = [a_run.clone(), b_run.clone()].map(|r| r.state);
    assert_eq!(states, [RunState::Started; 2]);
    let mut intents = Vec::new();
    for run in [&a_run, &b_run] {
        intents.push(intent_of(&w, run.intent_id.unwrap_or_default()).await.state);
    }
    intents.sort_by_key(|s| format!("{s:?}"));
    assert_eq!(
        intents,
        [IntentState::Queued, IntentState::Sent],
        "spacing queues one"
    );
    assert_eq!(
        w.routines
            .in_slot()
            .await
            .unwrap_or_else(|e| panic!("counts: {e}")),
        2,
        "the queued run holds its place"
    );
    // One operations chat call working: an alert's call finds the 3 full.
    let now = w.routines_now();
    let call = OperationCall {
        id: helmsmith_protocol::ids::OperationCallId::new(),
        operation_id: "made-up:op".into(),
        label: "Triage".into(),
        started_by: CallStarter::Alert {
            alert_id: helmsmith_protocol::ids::AlertId::new(),
            monitor_id: "m1".into(),
            automatic: true,
        },
        state: CallState::Starting,
        outcome: OperationOutcome::Chat,
        agent_id: None,
        intent_id: None,
        records: vec![],
        record_count: 0,
        left_out: 0,
        reason: None,
        created_at: now,
        updated_at: now,
    };
    w.store
        .insert_call(&call, &[], true)
        .await
        .unwrap_or_else(|e| panic!("writes the call: {e}"));
    let refused = w
        .gate
        .slot_refusal(now, SlotUser::Alert)
        .await
        .unwrap_or_else(|e| panic!("checks: {e}"));
    assert_eq!(refused.map(|r| r.code), Some("automatic_at_once"));
    w.turns.release(10);
}

#[tokio::test]
async fn keep_runs_closes_old_agents_and_keeps_their_worktrees() {
    let mut w = world().await;
    let id = w
        .make("Start of day", &w.web.clone(), json!({"keep_runs": 1}))
        .await;
    w.pass_to_due().await;
    let first = w.settled(id).await;
    let first_intent = intent_of(&w, first.intent_id.unwrap_or_default()).await;
    let first_agent = first_intent.agent_id.unwrap_or_else(|| panic!("an agent"));
    w.idle(first_agent).await;
    let worktree = w
        .store
        .get_agent(first_agent)
        .await
        .unwrap_or_else(|e| panic!("reads: {e}"))
        .unwrap_or_else(|| panic!("the agent"))
        .worktree_path;
    w.pass_to_next_day().await;
    let second = w.settled(id).await;
    assert_ne!(second.id, first.id);
    // The tidy runs after the new run is written.
    let deadline = tokio::time::Instant::now() + routine_world::WAIT;
    loop {
        let resolved = intent_of(&w, first_intent.id).await.state == IntentState::Resolved;
        let closed = w
            .store
            .get_agent(first_agent)
            .await
            .unwrap_or_else(|e| panic!("reads: {e}"))
            .is_some_and(|a| a.closed_at.is_some());
        if resolved && closed {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the old run was not tidied"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let closed = w
        .store
        .get_agent(first_agent)
        .await
        .unwrap_or_else(|e| panic!("reads: {e}"))
        .and_then(|a| a.closed_at);
    assert!(closed.is_some(), "the old run's agent is closed");
    assert!(
        worktree.exists(),
        "its worktree is kept: {}",
        worktree.display()
    );
}

#[tokio::test]
async fn two_routines_due_on_one_plain_folder_in_one_tick_start_one() {
    let mut w = world().await;
    let docs = w.plain("shop-docs").await;
    w.turns.hold();
    let a = w.make("Start of day", &docs, json!({})).await;
    let b = w.make("Nightly deps", &docs, json!({})).await;
    w.pass_to_due().await;
    let rows = [w.settled(a).await, w.settled(b).await];
    let started: Vec<_> = rows
        .iter()
        .filter(|r| r.state == RunState::Started)
        .collect();
    assert_eq!(started.len(), 1, "{rows:?}");
    let held: Vec<_> = rows
        .iter()
        .filter(|r| r.state == RunState::Held)
        .map(|r| (r.reason_code, r.reason.as_deref()))
        .collect();
    assert_eq!(
        held,
        [(
            Some(RunReason::FolderRoutine),
            Some("another routine's run is using this folder")
        )]
    );
    // The started run's intent is sent, and no intent of either waits queued.
    let intent = intent_of(&w, started[0].intent_id.unwrap_or_default()).await;
    assert_eq!(intent.state, IntentState::Sent);
    let queued = w
        .store
        .list_intents(helmsmith_protocol::intent::IntentFilter {
            state: Some(IntentState::Queued),
            repo_id: Some(docs.id),
        })
        .await
        .unwrap_or_else(|e| panic!("reads the intents: {e}"));
    assert!(queued.is_empty(), "{queued:?}");
    w.turns.release(10);
}

/// A closed run's worktree that holds a commit is work waiting; pushed to a
/// local bare repository set as its upstream, it no longer is.
#[tokio::test]
async fn a_closed_run_s_committed_worktree_is_work_waiting() {
    let mut w = world().await;
    let id = w
        .make("Start of day", &w.web.clone(), json!({"keep_runs": 1}))
        .await;
    w.pass_to_due().await;
    let first = w.settled(id).await;
    let first_intent = intent_of(&w, first.intent_id.unwrap_or_default()).await;
    let first_agent = first_intent.agent_id.unwrap_or_else(|| panic!("an agent"));
    w.idle(first_agent).await;
    let worktree = w
        .store
        .get_agent(first_agent)
        .await
        .unwrap_or_else(|e| panic!("reads: {e}"))
        .unwrap_or_else(|| panic!("the agent"))
        .worktree_path;
    w.pass_to_next_day().await;
    // keep_runs closes the first run's agent and keeps its worktree.
    let deadline = tokio::time::Instant::now() + routine_world::WAIT;
    while !w
        .store
        .get_agent(first_agent)
        .await
        .unwrap_or_else(|e| panic!("reads: {e}"))
        .is_some_and(|a| a.closed_at.is_some())
    {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the old run was not closed"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    // The daemon's git runs with scratch configuration, never the user's.
    let git = w.scratch_git();
    let waiting_of = |work: &helmsmith_protocol::routine::RoutineWork| {
        work.waiting.iter().any(|run| run.run == first.id)
    };
    let work = with_git_program(git.clone(), w.routines.work(id))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(!waiting_of(&work), "nothing committed yet");
    assert!(work.looked_at >= 1, "its run is looked at");

    // An agent with working copies keeps its repository's copy in a folder
    // of its own, named as the repository's.
    let worktree = if worktree.join(".git").exists() {
        worktree
    } else {
        worktree.join("shop-web")
    };
    std::fs::write(worktree.join("notes.md"), "work\n").unwrap_or_else(|e| panic!("{e}"));
    common::scratch_git(&worktree, &["add", "notes.md"]);
    common::scratch_git(&worktree, &["commit", "-q", "-m", "work"]);
    let work = with_git_program(git.clone(), w.routines.work(id))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let counted = work
        .waiting
        .iter()
        .find(|run| run.run == first.id)
        .unwrap_or_else(|| panic!("the closed run's work waits"));
    assert_eq!(
        (counted.intent, counted.agent),
        (first_intent.id, first_agent)
    );
    assert!(!counted.agent_open);
    // The answer as the route sends it holds ids, times and counts only:
    // never the scratch home's path, the worktree's or its file's name.
    let body = serde_json::to_string(&work).unwrap_or_else(|e| panic!("{e}"));
    for private in [
        w.tmp.path().display().to_string(),
        worktree.display().to_string(),
        "notes.md".to_owned(),
    ] {
        assert!(
            !body.contains(&private),
            "the work answer holds a path or a name"
        );
    }

    let bare = w.tmp.path().join("origin.git");
    std::fs::create_dir_all(&bare).unwrap_or_else(|e| panic!("{e}"));
    common::scratch_git(&bare, &["init", "-q", "--bare"]);
    common::scratch_git(
        &worktree,
        &["remote", "add", "origin", &bare.display().to_string()],
    );
    common::scratch_git(&worktree, &["push", "-q", "-u", "origin", "HEAD"]);
    let work = with_git_program(git.clone(), w.routines.work(id))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(!waiting_of(&work), "pushed: no longer waiting");
    assert!(
        w.scratch_git_calls() > 0,
        "the work read ran the scratch git"
    );
}
