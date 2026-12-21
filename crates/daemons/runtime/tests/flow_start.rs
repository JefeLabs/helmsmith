//! A flow run's start on an intent: its checks in order, each making
//! nothing; its integration copies; the intent `Sent` with no agent of its
//! own; and its intent's resolve, refused while the run is live, then
//! removing the clean copies. Git runs only in the test's own repositories.

mod common;
#[path = "common/flow_runs.rs"]
mod flow_runs;
#[path = "common/flows.rs"]
mod flows_support;

use std::sync::Arc;

use flow_runs::*;
use flows_support::{isolate_git_config, Must};
use helmsmith_flows_service::engine::{NotBuiltYet, StepEvent};
use helmsmith_flows_service::rows::runs::FlowRunRows;
use helmsmith_flows_service::runs::FlowRunError;
use helmsmith_flows_service::NoPrograms;
use helmsmith_protocol::flow::FlowNotRun;
use helmsmith_protocol::flow_run::RunState;
use helmsmith_protocol::ids::{IntentId, ItemId};
use helmsmith_protocol::intent::{IntentFilter, IntentState, Item, ItemStatus};
use helmsmith_protocol::sandbox::SandboxKind;
use helmsmith_runtime::agents::rows::agents::AgentRows;
use helmsmith_runtime::agents::rows::working_copies::WorkingCopyRows;
use helmsmith_runtime::intents::rows::intents::IntentRows;
use helmsmith_runtime::paths::UnitKey;
use serde_json::json;

use common::scratch_git;
use common::sets::daemon_git;

fn one_agent() -> serde_json::Value {
    flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")])
}

async fn world() -> StartWorld {
    isolate_git_config();
    daemon_git();
    StartWorld::new().await
}

/// The runner reports that `step`'s `attempt` exited with `text`.
async fn exit_ok(
    s: &StartWorld,
    run: helmsmith_protocol::ids::FlowRunId,
    step: &str,
    attempt: u32,
) {
    s.runs
        .exits()
        .report(run, step, attempt, StepEvent::Exited(ok("made")))
        .await
        .must();
}

#[tokio::test]
async fn a_start_makes_the_copies_sends_the_intent_and_runs_the_trigger() {
    let s = world().await;
    let intent = s.complete_intent(&["shop-api"]).await;
    s.keep_flow(one_agent()).await;
    let run = s.runs.start(intent, s.request("demo")).await.must();
    let sent = s.fx.intents.get(intent).await.must();
    assert_eq!(
        (sent.state, sent.agent_id, sent.flow_run_id),
        (IntentState::Sent, None, Some(run.id))
    );
    assert_eq!(run.branch.as_deref(), Some("intent/show-hometowns"));
    assert_eq!(
        run.copies
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>(),
        ["shop-web", "shop-api"]
    );
    for copy in &run.copies {
        assert_eq!(
            s.git_in_copy(intent, &copy.name, &["rev-parse", "--abbrev-ref", "HEAD"]),
            "intent/show-hometowns"
        );
    }
    let started = s.runner.started();
    assert!(
        started[0].2.starts_with("# Show applicants' hometowns"),
        "{}",
        started[0].2
    );
    assert_eq!(
        s.state_input(run.id).await["repositories"][1],
        json!({"name": "shop-api", "branch": "intent/show-hometowns", "base": "main"})
    );
    assert_eq!(
        s.state_input(run.id).await["intent"]["criteria"],
        json!(["Each applicant shows a hometown"])
    );
    assert!(s.fx.harness.requests().is_empty());
}

#[tokio::test]
async fn a_flow_this_build_cannot_run_yet_is_refused_and_nothing_is_made() {
    isolate_git_config();
    daemon_git();
    // The daemon's own runner, which runs no agent step yet.
    let s = StartWorld::with_runner(Arc::new(NotBuiltYet)).await;
    let intent = s.complete_intent(&[]).await;
    s.keep_flow(one_agent()).await;
    let refused = s.runs.start(intent, s.request("demo")).await.unwrap_err();
    assert_eq!(
        (refused.code(), refused.to_string().as_str()),
        (
            "flow_not_runnable",
            "This flow cannot run here: Agent steps are not run by this Helmsmith yet."
        )
    );
    assert_eq!(
        refused.not_run().must()[0],
        FlowNotRun {
            id: "not-built-yet".into(),
            step: Some("a".into()),
            message: "Agent steps are not run by this Helmsmith yet.".into()
        }
    );
    assert_eq!(
        s.fx.intents.get(intent).await.must().state,
        IntentState::Complete
    );
    assert!(!there(&s.unit_folder(intent)));
    assert!(s.fx.store.runs_of_intent(intent).await.must().is_empty());
    assert!(s.fx.harness.requests().is_empty());
}

/// What one row of the refusals' table changes before the start.
#[derive(Clone, Copy, Debug)]
enum Fails {
    Draft,
    Goal,
    UnknownFlow,
    InvalidFlow,
    Scheduled,
    NoProgram,
    Number,
    Dependency,
    PlainRepository,
    Sandbox,
    BaseGone,
}

/// The world of a row, its intent, and the start's refusal.
async fn refused_by(fails: Fails) -> (StartWorld, IntentId, FlowRunError) {
    let s = match fails {
        Fails::NoProgram => StartWorld::with_programs(Arc::new(NoPrograms)).await,
        _ => StartWorld::new().await,
    };
    let intent = s.complete_intent(&["shop-api"]).await;
    let flow_value = match fails {
        Fails::Scheduled => {
            let mut value = one_agent();
            value["nodes"][0]["config"] = json!({"kind": "schedule", "cron": "0 * * * *"});
            value
        }
        Fails::Number => flow(
            vec![
                trigger("t"),
                with_policy(agent("a"), json!({"timeout": 1e300})),
            ],
            vec![seq("t", "a")],
        ),
        _ => one_agent(),
    };
    s.keep_flow(flow_value).await;
    let mut request = s.request("demo");
    let mut row = s.fx.store.get_intent(intent).await.must().must();
    match fails {
        Fails::Draft => row.state = IntentState::Draft,
        Fails::Goal => request.goal_id = Some("goal-1".into()),
        Fails::UnknownFlow => request.flow_id = "missing".into(),
        Fails::InvalidFlow => {
            s.write_runtime_flow("bad", "{\"id\": \"bad\", \"nodes\": []}");
            request.flow_id = "bad".into();
        }
        Fails::Dependency => {
            let other = s.complete_intent_as(&[], "count-applicants").await;
            row.content.depends_on = vec![Item {
                id: ItemId::new(),
                text: "needs the other".into(),
                status: ItemStatus::Accepted,
                edited: false,
                intent_ref: Some(other),
                fixed: false,
            }];
        }
        Fails::PlainRepository => {
            let docs = s.fx.plain("shop-docs").await;
            row.more_repo_ids.push(docs.id);
        }
        Fails::Sandbox => {
            let mut defaults = s.fx.store.agent_defaults().await.must();
            defaults.isolation.sandbox.default = Some(SandboxKind::StrandsBox);
            s.fx.store
                .set_setting(helmsmith_kernel::store::AGENT_DEFAULTS_KEY, &defaults)
                .await
                .must();
        }
        Fails::BaseGone => row.base_branch = Some("gone".into()),
        Fails::Scheduled | Fails::NoProgram | Fails::Number => {}
    }
    s.fx.store.save_intent(&row).await.must();
    let Err(refused) = s.runs.start(intent, request).await else {
        panic!("{fails:?} started a run");
    };
    (s, intent, refused)
}

#[tokio::test]
async fn each_refusal_comes_in_its_order_and_makes_nothing() {
    isolate_git_config();
    daemon_git();
    let table: [(Fails, &str, &str); 11] = [
        (Fails::Draft, "invalid_state", ""),
        (Fails::Goal, "goal_not_supported", "A flow cannot run under a goal yet."),
        (Fails::UnknownFlow, "flow_not_found", ""),
        (Fails::InvalidFlow, "invalid_flow", ""),
        (Fails::Scheduled, "flow_not_runnable", "trigger-schedule"),
        (Fails::NoProgram, "flow_not_runnable", "agent-program-missing"),
        (Fails::Number, "flow_not_runnable", "number-out-of-range"),
        (
            Fails::Dependency,
            "dependencies_unresolved",
            "This intent depends on intents that are not resolved yet. Start its flow once they are.",
        ),
        (
            Fails::PlainRepository,
            "needs_source_control",
            "A flow runs on repositories with source control. shop-docs has none.",
        ),
        (
            Fails::Sandbox,
            "flow_isolation",
            "Flow steps run as worktree agents for now, without a sandbox. This runtime's agents run in Strands Box. Change the default, or send this intent without a flow.",
        ),
        (
            Fails::BaseGone,
            "invalid",
            "the base branch gone no longer exists, so the intent cannot start from it",
        ),
    ];
    for (fails, code, said) in table {
        let (s, intent, refused) = refused_by(fails).await;
        assert_eq!(refused.code(), code, "{fails:?}: {refused}");
        match refused.not_run() {
            Some(lines) => assert_eq!(lines[0].id, said, "{fails:?}"),
            None if !said.is_empty() => assert_eq!(refused.to_string(), said, "{fails:?}"),
            None => {}
        }
        if matches!(fails, Fails::InvalidFlow) {
            assert!(refused.problem().is_some(), "{fails:?}");
        }
        let after = s.fx.intents.get(intent).await.must();
        let state = if matches!(fails, Fails::Draft) {
            IntentState::Draft
        } else {
            IntentState::Complete
        };
        assert_eq!((after.state, after.flow_run_id), (state, None), "{fails:?}");
        assert!(!there(&s.unit_folder(intent)), "{fails:?}");
        assert!(
            s.fx.store.runs_of_intent(intent).await.must().is_empty(),
            "{fails:?}"
        );
        assert!(s.fx.harness.requests().is_empty(), "{fails:?}");
    }
}

#[tokio::test]
async fn two_starts_of_one_intent_at_once_make_one_run() {
    let s = world().await;
    let intent = s.complete_intent(&["shop-api"]).await;
    s.keep_flow(one_agent()).await;
    let (first, second) = tokio::join!(
        s.runs.start(intent, s.request("demo")),
        s.runs.start(intent, s.request("demo"))
    );
    let codes: Vec<&str> = [&first, &second]
        .iter()
        .map(|answer| match answer {
            Ok(_) => "run",
            Err(e) => e.code(),
        })
        .collect();
    let mut sorted = codes.clone();
    sorted.sort_unstable();
    assert_eq!(sorted, ["invalid_state", "run"], "{codes:?}");
    assert_eq!(s.fx.store.runs_of_intent(intent).await.must().len(), 1);
    assert_eq!(
        s.fx.store
            .live_copies(UnitKey::Intent(intent))
            .await
            .must()
            .len(),
        2
    );
    assert!(s.fx.harness.requests().is_empty());
}

#[tokio::test]
async fn the_trigger_s_output_names_the_dependencies_and_says_nothing_of_a_rebase() {
    let s = world().await;
    let dep = s.complete_intent_as(&[], "count-applicants").await;
    let mut done = s.fx.store.get_intent(dep).await.must().must();
    done.content.title = "Count the applicants".into();
    done.state = IntentState::Resolved;
    s.fx.store.save_intent(&done).await.must();
    let intent = s.complete_intent(&[]).await;
    let mut row = s.fx.store.get_intent(intent).await.must().must();
    row.content.depends_on = vec![Item {
        id: ItemId::new(),
        text: "after the count".into(),
        status: ItemStatus::Accepted,
        edited: false,
        intent_ref: Some(dep),
        fixed: false,
    }];
    s.fx.store.save_intent(&row).await.must();
    s.keep_flow(one_agent()).await;
    s.runs.start(intent, s.request("demo")).await.must();
    let trigger = &s.runner.started()[0].2;
    assert!(
        trigger.contains("Count the applicants (count-applicants)"),
        "{trigger}"
    );
    assert!(
        !trigger.contains("fetch") && !trigger.contains("rebase"),
        "{trigger}"
    );
    assert!(s.fx.harness.requests().is_empty());
}

#[tokio::test]
async fn a_start_with_a_revision_that_is_gone_is_flow_changed() {
    isolate_git_config();
    daemon_git();
    let s = StartWorld::with_meta().await;
    let intent = s.complete_intent(&[]).await;
    let meta = s.meta.clone().must();
    // Three commits of META's default branch: the flow, the flow changed,
    // then a file that is not the flow.
    let commit = |path: &str, text: &str| {
        let file = meta.path.join(path);
        std::fs::create_dir_all(file.parent().must()).must();
        std::fs::write(&file, text).must();
        scratch_git(&meta.path, &["add", path]);
        scratch_git(&meta.path, &["commit", "-q", "-m", path]);
        scratch_git(&meta.path, &["rev-parse", "HEAD"])
            .trim()
            .to_owned()
    };
    let pretty =
        |value: &serde_json::Value| format!("{}\n", serde_json::to_string_pretty(value).must());
    let first = commit("flows/demo.flow.json", &pretty(&one_agent()));
    let mut changed = one_agent();
    changed["description"] = json!("the second");
    let second = commit("flows/demo.flow.json", &pretty(&changed));
    let later = commit("notes.md", "notes\n");
    let id = helmsmith_flows_service::FlowId::parse("demo").must();
    assert_eq!(s.flows.get(&id).await.must().revision, later);
    for (revision, want) in [
        ("not-a-commit", Some("flow_changed")),
        (first.as_str(), Some("flow_changed")),
        (second.as_str(), None),
    ] {
        let mut request = s.request("demo");
        request.revision = Some(revision.to_owned());
        let answer = s.runs.start(intent, request).await;
        match want {
            Some(code) => assert_eq!(answer.unwrap_err().code(), code, "{revision}"),
            None => assert_eq!(answer.must().revision, later),
        }
    }
    assert!(s.fx.harness.requests().is_empty());
}

#[tokio::test]
async fn a_run_keeps_its_copy_of_the_flow() {
    let s = world().await;
    let intent = s.complete_intent(&[]).await;
    s.keep_flow(flow(
        vec![trigger("t"), agent("a"), agent("b")],
        vec![seq("t", "a"), seq("a", "b")],
    ))
    .await;
    let run = s.runs.start(intent, s.request("demo")).await.must();
    s.keep_flow(flow(
        vec![trigger("t"), agent("a"), agent("b"), agent("c")],
        vec![seq("t", "a"), seq("a", "b"), seq("b", "c")],
    ))
    .await;
    let id = helmsmith_flows_service::FlowId::parse("demo").must();
    let base = s.flows.get(&id).await.must().revision;
    s.flows.delete(&id, Some(&base)).await.must();
    let read = s.runs.get(run.id, false).await.must();
    assert_eq!(
        read.steps.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
        ["t", "a", "b"]
    );
    exit_ok(&s, run.id, "a", 1).await;
    exit_ok(&s, run.id, "b", 1).await;
    assert_eq!(s.runs.get(run.id, false).await.must().state, RunState::Done);
    assert!(s.fx.harness.requests().is_empty());
}

#[tokio::test]
async fn a_start_whose_transaction_fails_leaves_the_copies_for_the_next() {
    let s = world().await;
    let intent = s.complete_intent(&["shop-api"]).await;
    s.keep_flow(one_agent()).await;
    sqlx::query(
        "CREATE TRIGGER refuse_runs BEFORE INSERT ON flow_runs BEGIN SELECT RAISE(ABORT, 'no'); END",
    )
    .execute(s.fx.store.writer())
    .await
    .must();
    let refused = s.runs.start(intent, s.request("demo")).await.unwrap_err();
    assert_eq!(
        (refused.code(), refused.status().as_u16()),
        ("internal", 500)
    );
    assert_eq!(
        s.fx.intents.get(intent).await.must().state,
        IntentState::Complete
    );
    let copies = s.fx.store.live_copies(UnitKey::Intent(intent)).await.must();
    assert_eq!(copies.len(), 2);
    let worktrees = scratch_git(&s.web.path, &["worktree", "list", "--porcelain"]);
    sqlx::query("DROP TRIGGER refuse_runs")
        .execute(s.fx.store.writer())
        .await
        .must();
    let run = s.runs.start(intent, s.request("demo")).await.must();
    let again = s.fx.store.live_copies(UnitKey::Intent(intent)).await.must();
    assert_eq!(
        again
            .iter()
            .map(|c| (c.id, c.path.clone()))
            .collect::<Vec<_>>(),
        copies
            .iter()
            .map(|c| (c.id, c.path.clone()))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        scratch_git(&s.web.path, &["worktree", "list", "--porcelain"]),
        worktrees
    );
    assert_eq!(run.copies.len(), 2);
    assert!(s.fx.harness.requests().is_empty());
}

#[tokio::test]
async fn a_sent_intent_with_no_agent_is_read_as_before() {
    let s = world().await;
    let intent = s.complete_intent(&[]).await;
    s.keep_flow(one_agent()).await;
    s.runs.start(intent, s.request("demo")).await.must();
    let listed = s.fx.intents.list(IntentFilter::default()).await.must();
    let sent = listed.iter().find(|i| i.id == intent).must();
    assert_eq!((sent.state, sent.agent_id), (IntentState::Sent, None));
    let before = s.fx.store.get_intent(intent).await.must();
    s.scheduler().run_pass().await;
    assert_eq!(s.fx.store.get_intent(intent).await.must(), before);
    assert!(s.fx.store.list_agents(true).await.must().is_empty());
    assert_eq!(
        s.fx.intents.get(intent).await.must().state,
        IntentState::Sent
    );
    assert!(s.fx.harness.requests().is_empty());
}

#[tokio::test]
async fn resolving_while_the_run_is_live_is_refused() {
    let s = world().await;
    let intent = s.complete_intent(&[]).await;
    s.keep_flow(one_agent()).await;
    let run = s.runs.start(intent, s.request("demo")).await.must();
    let refused = s.fx.intents.resolve(intent).await.unwrap_err();
    assert_eq!(
        (refused.code(), refused.to_string().as_str()),
        (
            "flow_running",
            "This intent's flow is still running. Stop the run first."
        )
    );
    exit_ok(&s, run.id, "a", 1).await;
    assert_eq!(s.runs.get(run.id, false).await.must().state, RunState::Done);
    assert_eq!(
        s.fx.intents.resolve(intent).await.must().state,
        IntentState::Resolved
    );

    // A live run whose row does not read refuses the resolve the same way,
    // until it is stopped by its columns.
    let other = s.complete_intent_as(&[], "show-hometowns-again").await;
    let corrupt = s.runs.start(other, s.request("demo")).await.must();
    sqlx::query("UPDATE flow_runs SET started_at = 'not a time' WHERE id = ?")
        .bind(corrupt.id.to_string())
        .execute(s.fx.store.writer())
        .await
        .must();
    let refused = s.fx.intents.resolve(other).await.unwrap_err();
    assert_eq!(refused.code(), "flow_running");
    assert!(s
        .fx
        .store
        .stop_by_columns(corrupt.id, t("2026-12-29T10:05:00Z"))
        .await
        .must());
    assert_eq!(
        s.fx.intents.resolve(other).await.must().state,
        IntentState::Resolved
    );
    assert!(s.fx.harness.requests().is_empty());
}

#[tokio::test]
async fn resolving_removes_the_clean_copies_and_keeps_one_with_changes() {
    let s = world().await;
    let intent = s.complete_intent(&["shop-api"]).await;
    s.keep_flow(one_agent()).await;
    let run = s.runs.start(intent, s.request("demo")).await.must();
    exit_ok(&s, run.id, "a", 1).await;
    std::fs::write(s.copy(intent, "shop-api").join("left.txt"), "left\n").must();
    s.fx.intents.resolve(intent).await.must();
    assert!(!there(&s.copy(intent, "shop-web")));
    assert!(s.copy(intent, "shop-api").join("left.txt").is_file());
    let copies = s.runs.get(run.id, false).await.must().copies;
    let web = copies.iter().find(|c| c.name == "shop-web").must();
    let api = copies.iter().find(|c| c.name == "shop-api").must();
    assert!(web.removed && web.kept.is_none());
    assert_eq!(
        (api.removed, api.kept.as_deref()),
        (
            false,
            Some("shop-api was kept: it has changes that are not committed.")
        )
    );
    for repo in [&s.web, &s.api] {
        assert_eq!(
            scratch_git(
                &repo.path,
                &[
                    "branch",
                    "--list",
                    "--format=%(refname:short)",
                    "intent/show-hometowns"
                ]
            )
            .trim(),
            "intent/show-hometowns"
        );
    }
    assert!(s.unit_folder(intent).is_dir());
    assert!(s.fx.harness.requests().is_empty());
}

#[tokio::test]
async fn a_copy_that_could_not_be_checked_is_kept_with_its_sentence() {
    let s = world().await;
    let intent = s.complete_intent(&["shop-api"]).await;
    s.keep_flow(one_agent()).await;
    let run = s.runs.start(intent, s.request("demo")).await.must();
    exit_ok(&s, run.id, "a", 1).await;
    std::fs::write(
        s.web.path.join(".git/info/attributes"),
        "* filter=planted\n",
    )
    .must();
    s.fx.intents.resolve(intent).await.must();
    let copies = s.runs.get(run.id, false).await.must().copies;
    let web = copies.iter().find(|c| c.name == "shop-web").must();
    let api = copies.iter().find(|c| c.name == "shop-api").must();
    assert_eq!(
        (web.removed, web.kept.as_deref()),
        (
            false,
            Some("shop-web was kept: it could not be checked without running its repository's own programs.")
        )
    );
    assert!(there(&s.copy(intent, "shop-web")));
    assert!(api.removed);
    assert!(!there(&s.copy(intent, "shop-api")));
    assert!(s.fx.harness.requests().is_empty());
}

#[tokio::test]
async fn resolving_an_intent_sent_to_one_agent_removes_nothing() {
    let s = world().await;
    let intent = s.complete_intent(&["shop-api"]).await;
    let agent = s.fx.start(intent).await;
    let copies = agent.copy_folders();
    assert_eq!(copies.len(), 2);
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while s.fx.agents.turn_in_flight(agent.id) {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .must();
    s.fx.agents.close_agent(agent.id).await.must();
    s.fx.intents.resolve(intent).await.must();
    for copy in &copies {
        assert!(copy.is_dir(), "{} is gone", copy.display());
    }
}
