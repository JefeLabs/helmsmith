//! A step's work merged into the run's branch once its success is accepted:
//! one merge commit per repository, one merge at a time per repository, no
//! hook, filter or merge driver of the repository run, nothing merged that is
//! not the run's own, and a conflict either routed or held for the person.
//! Over the daemon's services, the fake harness and the test's own scratch
//! repositories.

mod common;
#[path = "common/flow_runs.rs"]
mod flow_runs;
#[path = "common/flow_steps.rs"]
mod flow_steps;
#[path = "common/flows.rs"]
mod flows_support;

use std::time::Duration;

use flow_runs::*;
use flow_steps::StepWorld;
use flows_support::Must;
use helmsmith_flows_service::rows::runs::FlowRunRows;
use helmsmith_protocol::flow_run::{FlowRun, MergeHow, NeedsYouReason, RunState, StepState};
use serde_json::{json, Value};

use common::scratch_git;

/// `t → a, t → b, a → c, b → c`, `c` joining both.
fn two_then_one() -> Value {
    flow(
        vec![
            trigger("t"),
            agent("a"),
            agent("b"),
            with(agent("c"), "joinStrategy", json!("all")),
        ],
        vec![seq("t", "a"), seq("t", "b"), seq("a", "c"), seq("b", "c")],
    )
}

/// `t → a → b`.
fn a_then_b() -> Value {
    flow(
        vec![trigger("t"), agent("a"), agent("b")],
        vec![seq("t", "a"), seq("a", "b")],
    )
}

/// A world whose `shop-web` has an identity to merge with, and an `origin` that has
/// its `main`.
async fn world() -> StepWorld {
    let s = StepWorld::with_steps().await;
    s.identity("shop-web");
    s.origin("shop-web");
    s
}

/// The first-parent subjects of the run copy's last `n` commits.
fn subjects(s: &StepWorld, run: &FlowRun, n: usize) -> Vec<String> {
    let count = format!("-{n}");
    s.git_in_run_copy(
        run,
        "shop-web",
        &["log", "--format=%s", "--first-parent", &count],
    )
    .lines()
    .map(str::to_owned)
    .collect()
}

/// Every commit subject of the run's branch.
fn all_subjects(s: &StepWorld, run: &FlowRun) -> Vec<String> {
    s.git_in_run_copy(run, "shop-web", &["log", "--format=%s"])
        .lines()
        .map(str::to_owned)
        .collect()
}

#[tokio::test]
async fn two_steps_ending_together_merge_one_after_the_other() {
    let s = world().await;
    s.turn_pending();
    s.turn_pending();
    s.turn_pending(); // c's
    let run = s.start_flow(two_then_one()).await;
    s.commit_in_step(&run, "a", "shop-web", "a.txt", "from a")
        .await;
    s.commit_in_step(&run, "b", "shop-web", "b.txt", "from b")
        .await;
    s.end_turns_together(&run, &["a", "b"], "Done.").await; // both turns end before either is applied
    let after = s
        .until_run(&run, |r| r.steps[3].state == StepState::Running)
        .await;
    let mut got = subjects(&s, &run, 2);
    got.sort_unstable();
    assert_eq!(got, ["flow demo: merge step a", "flow demo: merge step b"]);
    for at in ["HEAD", "HEAD~1"] {
        let parents =
            s.git_in_run_copy(&run, "shop-web", &["rev-list", "--parents", "-n", "1", at]);
        assert_eq!(
            parents.split_whitespace().count(),
            3,
            "{at} is a merge commit of two parents"
        );
    }
    assert!(
        s.exists_in_run_copy(&run, "shop-web", "a.txt")
            && s.exists_in_run_copy(&run, "shop-web", "b.txt")
    );
    assert_eq!(after.steps[3].attempt, 1);
}

#[tokio::test]
async fn the_second_merge_waits_for_the_repository_s_lock() {
    let s = world().await;
    s.turn_pending();
    s.turn_pending(); // b's
    let run = s.start_flow(a_then_b()).await;
    s.commit_in_step(&run, "a", "shop-web", "a.txt", "from a")
        .await;
    let before = s.git_in_run_copy(&run, "shop-web", &["rev-parse", "HEAD"]);
    let held = s.fx.agents.hold_git_lock(&s.web).await;
    s.turn_now("Done.").await;
    tokio::time::timeout(Duration::from_secs(10), async {
        while s.fx.agents.git_lock_waits() < 1 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the merge did not wait on the repository's lock"));
    let owed = s.run(&run).await;
    assert_eq!(owed.steps[1].state, StepState::Running);
    assert_eq!(
        s.git_in_run_copy(&run, "shop-web", &["rev-parse", "HEAD"]),
        before
    );
    drop(held);
    s.until_run(&run, |r| r.steps[1].state == StepState::Done)
        .await;
    assert_eq!(subjects(&s, &run, 1), ["flow demo: merge step a"]);
}

#[tokio::test]
async fn a_step_with_no_commits_merges_nothing_and_goes_on() {
    let s = world().await;
    s.turn("Done.");
    s.turn_pending(); // b's
    let run = s.start_flow(a_then_b()).await;
    let before = s.git_in_run_copy(&run, "shop-web", &["rev-parse", "HEAD"]);
    let after = s
        .until_run(&run, |r| r.steps[2].state == StepState::Running)
        .await;
    assert_eq!(
        (
            after.steps[1].state,
            after.steps[1].output_preview.as_deref()
        ),
        (StepState::Done, Some("Done."))
    );
    assert_eq!(
        s.git_in_run_copy(&run, "shop-web", &["rev-parse", "HEAD"]),
        before
    );
    assert!(!all_subjects(&s, &run).contains(&"flow demo: merge step a".to_owned()));
    assert_eq!(
        s.requests(2).await[1].prompt,
        "Your part: Builder.\n\nDone."
    );
}

#[tokio::test]
async fn a_success_is_merged_only_after_the_engine_accepts_it() {
    let s = world().await;
    s.turn_pending();
    let a = with(
        agent("a"),
        "output",
        json!({"kind": "json", "schema": {"type": "object", "required": ["ok"]}}),
    );
    let run = s
        .start_flow(flow(vec![trigger("t"), a], vec![seq("t", "a")]))
        .await;
    s.commit_in_step(&run, "a", "shop-web", "a.txt", "from a")
        .await;
    let before = s.git_in_run_copy(&run, "shop-web", &["rev-parse", "HEAD"]);
    s.turn_now("{\"fine\": true}").await;
    let failed = s.until_run(&run, |r| r.state == RunState::Failed).await;
    assert_eq!(
        failed.steps[1].error_name.as_deref(),
        Some("OutputSchemaViolation")
    );
    assert_eq!(
        s.git_in_run_copy(&run, "shop-web", &["rev-parse", "HEAD"]),
        before
    );
    let step = s.step_of(&run, "a").await;
    assert!(s
        .git_in_copy(step, "shop-web", &["log", "--format=%s"])
        .contains("a.txt"));
}

#[tokio::test]
async fn a_conflict_is_aborted_and_waits_on_the_person() {
    let s = world().await;
    s.turn_pending();
    s.turn_pending();
    let run = s.start_flow(two_then_one()).await;
    s.commit_in_step(&run, "a", "shop-web", "same.txt", "from a\n")
        .await;
    s.commit_in_step(&run, "b", "shop-web", "same.txt", "from b\n")
        .await;
    s.end_turns_together(&run, &["a", "b"], "Done.").await;
    let waiting = s.until_run(&run, |r| r.state == RunState::NeedsYou).await;
    let item = waiting.needs_you[0].clone();
    assert_eq!(item.reason, NeedsYouReason::MergeConflict);
    let second = item.step.clone();
    assert_eq!(
        item.message,
        format!("{second} could not be merged into intent/show-hometowns in shop-web: the same lines changed in another step.")
    );
    let head = s.git_in_run_copy(&run, "shop-web", &["rev-parse", "HEAD"]);
    assert_eq!(
        s.git_in_run_copy(&run, "shop-web", &["status", "--porcelain"]),
        ""
    );
    assert_eq!(subjects(&s, &run, 1).len(), 1);
    // Asked to merge, the agent resolves it in its own branch; the merge goes through.
    s.turn_pending();
    s.runs
        .step_merge(run.id, &second, MergeHow::AskAgent)
        .await
        .must();
    let asked = s.requests(3).await[2].prompt.clone();
    assert_eq!(
        asked,
        "Merge intent/show-hometowns into your branch in shop-web, resolve the conflicts, and commit."
    );
    let step = s.step_of(&run, &second).await;
    let copy = s.copy(step, "shop-web");
    scratch_git(
        &copy,
        &[
            "merge",
            "-q",
            "-X",
            "theirs",
            "--no-edit",
            "intent/show-hometowns",
        ],
    );
    s.turn_pending(); // c's
    s.turn_now("Merged it.").await;
    let done = s
        .until_run(&run, |r| r.steps[3].state == StepState::Running)
        .await;
    let row = done.steps.iter().find(|r| r.id == second).must();
    assert_eq!(
        (row.state, row.output_preview.as_deref()),
        (StepState::Done, Some("Done."))
    );
    assert_ne!(
        s.git_in_run_copy(&run, "shop-web", &["rev-parse", "HEAD"]),
        head
    );
}

/// A run of `t → a → b` whose `a` conflicts with a commit the test made on the run's
/// branch: held on the conflict.
async fn held_conflict(s: &StepWorld) -> FlowRun {
    s.turn_pending();
    let run = s.start_flow(a_then_b()).await;
    s.commit_in_step(&run, "a", "shop-web", "same.txt", "from a\n")
        .await;
    let copy = s.copy(run.intent_id, "shop-web");
    std::fs::write(copy.join("same.txt"), "from the run\n").must();
    scratch_git(&copy, &["add", "same.txt"]);
    scratch_git(&copy, &["commit", "-q", "-m", "another step's"]);
    s.turn_now("Done.").await;
    s.until_run(&run, |r| r.state == RunState::NeedsYou).await;
    run
}

#[tokio::test]
async fn i_merged_it_is_refused_until_the_branch_is_in() {
    let s = world().await;
    let run = held_conflict(&s).await;
    match s.runs.step_merge(run.id, "a", MergeHow::MergedByMe).await {
        Err(e) => assert_eq!(
            (e.code(), e.to_string()),
            (
                "action_refused",
                "a's branch is not merged into intent/show-hometowns in shop-web yet.".to_owned()
            )
        ),
        Ok(_) => panic!("I merged it was not refused"),
    }
    let copy = s.copy(run.intent_id, "shop-web");
    scratch_git(
        &copy,
        &[
            "merge",
            "-q",
            "-X",
            "ours",
            "--no-edit",
            "intent/show-hometowns--a",
        ],
    );
    s.turn_pending(); // b's
    s.runs
        .step_merge(run.id, "a", MergeHow::MergedByMe)
        .await
        .must();
    let done = s
        .until_run(&run, |r| r.steps[2].state == StepState::Running)
        .await;
    assert_eq!(
        (done.steps[1].state, done.steps[1].output_preview.as_deref()),
        (StepState::Done, Some("Done."))
    );
}

/// `I merged it` on `run`'s `a`, refused with `sentence`.
async fn i_merged_it_refused(s: &StepWorld, run: &FlowRun, sentence: &str) {
    match s.runs.step_merge(run.id, "a", MergeHow::MergedByMe).await {
        Err(e) => assert_eq!(
            (e.code(), e.to_string()),
            ("action_refused", sentence.to_owned())
        ),
        Ok(_) => panic!("I merged it was not refused"),
    }
}

#[tokio::test]
async fn i_merged_it_is_refused_when_a_repository_cannot_be_read() {
    let s = world().await;
    let run = held_conflict(&s).await;
    let copy = s.copy(run.intent_id, "shop-web");
    scratch_git(
        &copy,
        &[
            "merge",
            "-q",
            "-X",
            "ours",
            "--no-edit",
            "intent/show-hometowns--a",
        ],
    );
    // The store: the step's copies cannot be read.
    let step = s.step_of(&run, "a").await;
    let set_created = |at: String| {
        sqlx::query("UPDATE working_copies SET created_at = ? WHERE intent_id = ?")
            .bind(at)
            .bind(step.to_string())
    };
    let kept: String =
        sqlx::query_scalar("SELECT created_at FROM working_copies WHERE intent_id = ? LIMIT 1")
            .bind(step.to_string())
            .fetch_one(s.fx.store.writer())
            .await
            .must();
    set_created("not a time".to_owned())
        .execute(s.fx.store.writer())
        .await
        .must();
    i_merged_it_refused(
        &s,
        &run,
        "a's working copies could not be read, so your merge was not checked.",
    )
    .await;
    set_created(kept).execute(s.fx.store.writer()).await.must();
    // git: the repository cannot be read.
    let git = s.web.path.join(".git");
    let away = s.web.path.join(".git-away");
    std::fs::rename(&git, &away).must();
    i_merged_it_refused(
        &s,
        &run,
        "shop-web could not be read, so your merge was not checked.",
    )
    .await;
    std::fs::rename(&away, &git).must();
    // The step's branch gone.
    let branch = "refs/heads/intent/show-hometowns--a";
    let tip = scratch_git(&s.web.path, &["rev-parse", branch])
        .trim()
        .to_owned();
    scratch_git(&s.web.path, &["update-ref", "-d", branch]);
    i_merged_it_refused(
        &s,
        &run,
        "a's branch in shop-web is gone, so your merge was not checked.",
    )
    .await;
    scratch_git(&s.web.path, &["update-ref", branch, &tip]);
    let read = s.run(&run).await;
    assert_eq!(read.steps[1].state, StepState::NeedsYou);
    // Put right: the person's merge is taken.
    s.turn_pending(); // b's
    s.runs
        .step_merge(run.id, "a", MergeHow::MergedByMe)
        .await
        .must();
    s.until_run(&run, |r| r.steps[2].state == StepState::Running)
        .await;
}

#[tokio::test]
async fn i_merged_it_checks_the_run_s_tip_again() {
    let s = world().await;
    let run = held_conflict(&s).await;
    // The person's hand merge also takes a local branch `keep` with a commit of its own.
    scratch_git(&s.web.path, &["branch", "keep", "main"]);
    let place = s.fx.tmp.path().join("keep");
    scratch_git(
        &s.web.path,
        &["worktree", "add", "-q", place.to_str().must(), "keep"],
    );
    std::fs::write(place.join("keep.txt"), "keep\n").must();
    scratch_git(&place, &["add", "keep.txt"]);
    scratch_git(&place, &["commit", "-q", "-m", "keep"]);
    let copy = s.copy(run.intent_id, "shop-web");
    scratch_git(
        &copy,
        &[
            "merge",
            "-q",
            "-X",
            "ours",
            "--no-edit",
            "intent/show-hometowns--a",
        ],
    );
    scratch_git(&copy, &["merge", "-q", "--no-edit", "keep"]);
    match s.runs.step_merge(run.id, "a", MergeHow::MergedByMe).await {
        Err(e) => assert_eq!(
            e.to_string(),
            "intent/show-hometowns in shop-web now holds commits that are not on origin and are not this run's own, so the run cannot go on with it."
        ),
        Ok(_) => panic!("the run's tip was not checked again"),
    }
    assert_eq!(s.run(&run).await.steps[1].state, StepState::NeedsYou);
}

#[tokio::test]
async fn a_conflict_with_an_error_edge_routes_merge_conflict() {
    let s = world().await;
    s.turn_pending();
    let run = s
        .start_flow(flow(
            vec![trigger("t"), agent("a"), agent("fix")],
            vec![seq("t", "a"), error_edge("a", "fix", &["MergeConflict"])],
        ))
        .await;
    s.commit_in_step(&run, "a", "shop-web", "same.txt", "from a\n")
        .await;
    let copy = s.copy(run.intent_id, "shop-web");
    std::fs::write(copy.join("same.txt"), "from the run\n").must();
    scratch_git(&copy, &["add", "same.txt"]);
    scratch_git(&copy, &["commit", "-q", "-m", "another step's"]);
    s.turn_pending(); // fix's
    s.turn_now("Done.").await;
    let routed = s
        .until_run(&run, |r| r.steps[2].state == StepState::Running)
        .await;
    assert_eq!(routed.steps[1].error_name.as_deref(), Some("MergeConflict"));
    assert_ne!(routed.state, RunState::NeedsYou);
}

#[tokio::test]
async fn continue_past_a_conflict_keeps_the_work_on_its_branch() {
    let s = world().await;
    s.turn_pending();
    let b = with_policy(agent("b"), json!({"onError": "continue"}));
    let run = s
        .start_flow(flow(
            vec![trigger("t"), b, agent("c")],
            vec![seq("t", "b"), seq("b", "c")],
        ))
        .await;
    s.commit_in_step(&run, "b", "shop-web", "same.txt", "from b\n")
        .await;
    let copy = s.copy(run.intent_id, "shop-web");
    std::fs::write(copy.join("same.txt"), "from the run\n").must();
    scratch_git(&copy, &["add", "same.txt"]);
    scratch_git(&copy, &["commit", "-q", "-m", "another step's"]);
    s.turn_pending(); // c's
    s.turn_now("Done.").await;
    let after = s
        .until_run(&run, |r| r.steps[2].state == StepState::Running)
        .await;
    assert_eq!(
        (after.steps[1].state, after.steps[1].note.as_deref()),
        (
            StepState::Done,
            Some("b's work was not merged: it stays on its own branch.")
        )
    );
    let stored = s.fx.store.stored_run(run.id).await.must().must();
    let row = stored.steps.iter().find(|r| r.step_id == "b").must();
    assert_eq!(row.output_text.as_deref(), Some(""));
    assert!(!all_subjects(&s, &run).contains(&"flow demo: merge step b".to_owned()));
    let step = s.step_of(&run, "b").await;
    assert!(s
        .git_in_copy(step, "shop-web", &["log", "--format=%s"])
        .contains("same.txt"));
}

#[tokio::test]
async fn continue_past_a_conflict_after_another_repository_says_what_was_merged() {
    let s = world().await;
    s.identity("shop-api");
    s.origin("shop-api");
    s.turn_pending();
    let b = with_policy(agent("b"), json!({"onError": "continue"}));
    let run = s
        .start_flow_in(
            flow(
                vec![trigger("t"), b, agent("c")],
                vec![seq("t", "b"), seq("b", "c")],
            ),
            &["shop-api"],
        )
        .await;
    for name in ["shop-web", "shop-api"] {
        s.commit_in_step(&run, "b", name, "same.txt", "from b\n")
            .await;
    }
    // Only `shop-api`'s run branch conflicts: `shop-web` is merged first.
    let copy = s.copy(run.intent_id, "shop-api");
    std::fs::write(copy.join("same.txt"), "from the run\n").must();
    scratch_git(&copy, &["add", "same.txt"]);
    scratch_git(&copy, &["commit", "-q", "-m", "another step's"]);
    s.turn_pending(); // c's
    s.turn_now("Done.").await;
    let after = s
        .until_run(&run, |r| r.steps[2].state == StepState::Running)
        .await;
    assert_eq!(
        (after.steps[1].state, after.steps[1].note.as_deref()),
        (
            StepState::Done,
            Some("b's work was merged in shop-web only: the rest stays on its own branch.")
        )
    );
    assert!(all_subjects(&s, &run).contains(&"flow demo: merge step b".to_owned()));
}

/// A run of `t → a`, `a`'s agent having merged a local branch `keep` with a commit of
/// its own, not on `origin`.
async fn merged_keep(s: &StepWorld, a: Value) -> FlowRun {
    s.turn_pending();
    let run = s
        .start_flow(flow(
            vec![trigger("t"), a, agent("c")],
            vec![seq("t", "a"), seq("a", "c")],
        ))
        .await;
    scratch_git(&s.web.path, &["branch", "keep", "main"]);
    let place = s.fx.tmp.path().join("keep");
    scratch_git(
        &s.web.path,
        &["worktree", "add", "-q", place.to_str().must(), "keep"],
    );
    std::fs::write(place.join("keep.txt"), "keep\n").must();
    scratch_git(&place, &["add", "keep.txt"]);
    scratch_git(&place, &["commit", "-q", "-m", "keep"]);
    let step = s.step_of(&run, "a").await;
    scratch_git(
        &s.copy(step, "shop-web"),
        &["merge", "-q", "--no-edit", "keep"],
    );
    run
}

#[tokio::test]
async fn a_step_that_merged_another_local_branch_is_not_merged() {
    let s = world().await;
    let run = merged_keep(&s, agent("a")).await;
    let before = s.git_in_run_copy(&run, "shop-web", &["rev-parse", "HEAD"]);
    s.turn_now("Done.").await;
    let failed = s.until_run(&run, |r| r.state == RunState::Failed).await;
    assert_eq!(
        (failed.steps[1].error_name.as_deref(), failed.steps[1].error_message.as_deref()),
        (
            Some("MergeRefused"),
            Some("a's branch in shop-web holds commits that are not on origin and are not this run's own, so it was not merged.")
        )
    );
    assert_eq!(
        s.git_in_run_copy(&run, "shop-web", &["rev-parse", "HEAD"]),
        before
    );
}

#[tokio::test]
async fn continue_past_a_refused_merge_keeps_the_work_on_its_branch() {
    let s = world().await;
    let a = with_policy(agent("a"), json!({"onError": "continue"}));
    let run = merged_keep(&s, a).await;
    s.turn_pending(); // c's
    s.turn_now("Done.").await;
    let after = s
        .until_run(&run, |r| r.steps[2].state == StepState::Running)
        .await;
    assert_eq!(
        (after.steps[1].state, after.steps[1].note.as_deref()),
        (
            StepState::Done,
            Some("a's work was not merged: it stays on its own branch.")
        )
    );
}

#[tokio::test]
async fn a_commit_reset_away_from_its_branch_is_not_merged() {
    let s = world().await;
    s.turn_pending();
    let run = s
        .start_flow(flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]))
        .await;
    // `main` gets a commit of its own; the step merges it; `main` is reset away from it.
    let place = s.fx.tmp.path().join("main-copy");
    scratch_git(
        &s.web.path,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            place.to_str().must(),
            "main",
        ],
    );
    std::fs::write(place.join("base.txt"), "base\n").must();
    scratch_git(&place, &["add", "base.txt"]);
    scratch_git(&place, &["commit", "-q", "-m", "base"]);
    let made = scratch_git(&place, &["rev-parse", "HEAD"])
        .trim()
        .to_owned();
    let old_main = scratch_git(&s.web.path, &["rev-parse", "main"])
        .trim()
        .to_owned();
    scratch_git(&s.web.path, &["update-ref", "refs/heads/main", &made]);
    let step = s.step_of(&run, "a").await;
    scratch_git(
        &s.copy(step, "shop-web"),
        &["merge", "-q", "--no-edit", "main"],
    );
    scratch_git(&s.web.path, &["update-ref", "refs/heads/main", &old_main]);
    s.turn_now("Done.").await;
    let failed = s.until_run(&run, |r| r.state == RunState::Failed).await;
    assert_eq!(failed.steps[1].error_name.as_deref(), Some("MergeRefused"));
}

#[tokio::test]
async fn a_step_branch_with_a_nested_repository_is_not_merged() {
    let s = world().await;
    s.turn_pending();
    let run = s
        .start_flow(flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]))
        .await;
    let step = s.step_of(&run, "a").await;
    let copy = s.copy(step, "shop-web");
    let head = scratch_git(&copy, &["rev-parse", "HEAD"]);
    let entry = format!("160000,{},nested", head.trim());
    scratch_git(&copy, &["update-index", "--add", "--cacheinfo", &entry]);
    scratch_git(&copy, &["commit", "-q", "-m", "nested"]);
    let before = s.git_in_run_copy(&run, "shop-web", &["rev-parse", "HEAD"]);
    s.turn_now("Done.").await;
    let failed = s.until_run(&run, |r| r.state == RunState::Failed).await;
    assert_eq!(
        (failed.steps[1].error_name.as_deref(), failed.steps[1].error_message.as_deref()),
        (
            Some("MergeRefused"),
            Some("shop-web could not be merged without running its own programs, so a was not merged.")
        )
    );
    assert_eq!(
        s.git_in_run_copy(&run, "shop-web", &["rev-parse", "HEAD"]),
        before
    );
}

#[tokio::test]
async fn retry_from_after_a_refused_merge_merges_without_a_turn() {
    let s = StepWorld::with_steps().await; // no identity: the merge is refused
    s.turn_pending();
    let run = s
        .start_flow(flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]))
        .await;
    s.commit_in_step(&run, "a", "shop-web", "a.txt", "from a")
        .await;
    s.turn_now("Done.").await;
    let failed = s.until_run(&run, |r| r.state == RunState::Failed).await;
    assert_eq!(
        failed.steps[1].error_message.as_deref(),
        Some("shop-web has no git identity for the merge, so a was not merged.")
    );
    s.identity("shop-web");
    s.runs.retry(run.id, "a").await.must();
    let done = s.until_run(&run, |r| r.state == RunState::Done).await;
    assert_eq!(
        (done.steps[1].attempt, done.steps[1].state),
        (2, StepState::Done)
    );
    assert_eq!(subjects(&s, &run, 1), ["flow demo: merge step a"]);
    assert_eq!(
        s.fx.harness.requests().len(),
        1,
        "no turn beyond attempt 1's"
    );
}

#[tokio::test]
async fn a_refused_merge_retried_at_once_starts_its_next_attempt() {
    tokio::time::timeout(Duration::from_secs(10), async {
        let s = StepWorld::with_steps().await; // no identity: the merge is refused
        s.turn_pending();
        let a = with_policy(agent("a"), json!({"retry": {"maxAttempts": 2}}));
        let run = s
            .start_flow(flow(vec![trigger("t"), a], vec![seq("t", "a")]))
            .await;
        s.commit_in_step(&run, "a", "shop-web", "a.txt", "from a")
            .await;
        s.turn("Done."); // attempt 2's
        s.turn_now("Done.").await;
        let read = s.until_run(&run, |r| r.steps[1].attempt == 2).await;
        assert_eq!(
            read.steps[1].attempts[0].error_name.as_deref(),
            Some("MergeRefused")
        );
        s.requests(2).await;
    })
    .await
    .unwrap_or_else(|_| panic!("the retry did not start within 10 s"));
}

#[tokio::test]
async fn an_integration_copy_with_changes_is_never_merged_over() {
    let s = world().await;
    s.turn_pending();
    let run = s
        .start_flow(flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]))
        .await;
    s.commit_in_step(&run, "a", "shop-web", "a.txt", "from a")
        .await;
    let copy = s.copy(run.intent_id, "shop-web");
    std::fs::write(copy.join("left.txt"), "left\n").must();
    s.turn_now("Done.").await;
    let waiting = s.until_run(&run, |r| r.state == RunState::NeedsYou).await;
    assert_eq!(
        waiting.needs_you[0].message,
        "a could not be merged into intent/show-hometowns in shop-web: its integration copy has changes that are not committed."
    );
    assert!(copy.join("left.txt").is_file());
}

#[tokio::test]
async fn stop_while_the_agent_merges_ends_the_attempt_once() {
    let s = world().await;
    let run = held_conflict(&s).await;
    s.turn_pending();
    s.runs
        .step_merge(run.id, "a", MergeHow::AskAgent)
        .await
        .must();
    s.requests(2).await;
    let stopped = s.runs.stop(run.id).await.must();
    assert_eq!(stopped.state, RunState::Stopped);
    let read = s.run(&run).await;
    assert_eq!(
        (read.steps[1].state, read.steps[1].note.as_deref()),
        (StepState::Failed, Some("Stopped with the run."))
    );
    let stored = s.fx.store.stored_run(run.id).await.must().must();
    let row = stored.steps.iter().find(|r| r.step_id == "a").must();
    assert!(
        row.output_text.is_none(),
        "the held output went with the attempt"
    );
}

#[tokio::test]
async fn a_restart_keeps_a_conflict_waiting() {
    let s = world().await;
    let run = held_conflict(&s).await;
    let agent = s.agent_of(&run, "a").await;
    s.until_idle(agent).await;
    s.queues_drained().await;
    let head = s.git_in_run_copy(&run, "shop-web", &["rev-parse", "HEAD"]);
    s.stop_daemon();
    let again = s.restart(false).await;
    again.queues_drained().await;
    let read = again.run(&run).await;
    assert_eq!(read.needs_you.len(), 1);
    assert_eq!(read.needs_you[0].reason, NeedsYouReason::MergeConflict);
    let stored = s.fx.store.stored_run(run.id).await.must().must();
    let row = stored.steps.iter().find(|r| r.step_id == "a").must();
    assert_eq!(row.output_text.as_deref(), Some("Done."));
    assert_eq!(
        s.git_in_run_copy(&run, "shop-web", &["rev-parse", "HEAD"]),
        head
    );
    // The person merges by hand: the first output goes on.
    let copy = s.copy(run.intent_id, "shop-web");
    scratch_git(
        &copy,
        &[
            "merge",
            "-q",
            "-X",
            "ours",
            "--no-edit",
            "intent/show-hometowns--a",
        ],
    );
    s.turn_pending(); // b's
    again
        .runs
        .step_merge(run.id, "a", MergeHow::MergedByMe)
        .await
        .must();
    let done = again
        .until_run(&run, |r| r.steps[2].state == StepState::Running)
        .await;
    assert_eq!(done.steps[1].output_preview.as_deref(), Some("Done."));
}

#[tokio::test]
async fn a_restart_between_success_and_merge_merges_once() {
    let s = world().await;
    s.turn_pending();
    let run = s
        .start_flow(flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]))
        .await;
    s.commit_in_step(&run, "a", "shop-web", "a.txt", "from a")
        .await;
    // The first daemon's merge waits on the repository's lock: it stopped there.
    let held = s.fx.agents.hold_git_lock(&s.web).await;
    s.turn_now("Done.").await;
    tokio::time::timeout(Duration::from_secs(10), async {
        while s.fx.agents.git_lock_waits() < 1 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the merge did not wait on the repository's lock"));
    s.stop_daemon();
    let again = s.restart(false).await;
    let done = again.until_run(&run, |r| r.state == RunState::Done).await;
    assert_eq!(done.steps[1].state, StepState::Done);
    drop(held);
    s.queues_drained().await;
    let merges = all_subjects(&s, &run)
        .into_iter()
        .filter(|subject| subject == "flow demo: merge step a")
        .count();
    assert_eq!(merges, 1);
}

#[tokio::test]
async fn a_merge_cut_short_by_a_restart_is_aborted_and_tried_again() {
    for this_one in [true, false] {
        let s = world().await;
        s.turn_pending();
        let run = s
            .start_flow(flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]))
            .await;
        s.commit_in_step(&run, "a", "shop-web", "a.txt", "from a")
            .await;
        let held = s.fx.agents.hold_git_lock(&s.web).await;
        s.turn_now("Done.").await;
        tokio::time::timeout(Duration::from_secs(10), async {
            while s.fx.agents.git_lock_waits() < 1 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("the merge did not wait on the repository's lock"));
        // A merge left in progress in the integration copy, as a daemon stopped mid-merge.
        let copy = s.copy(run.intent_id, "shop-web");
        let merging = if this_one {
            s.git_in_copy(
                s.step_of(&run, "a").await,
                "shop-web",
                &["rev-parse", "HEAD"],
            )
        } else {
            scratch_git(&s.web.path, &["branch", "other", "main"]);
            let place = s.fx.tmp.path().join("other");
            scratch_git(
                &s.web.path,
                &["worktree", "add", "-q", place.to_str().must(), "other"],
            );
            std::fs::write(place.join("o.txt"), "o\n").must();
            scratch_git(&place, &["add", "o.txt"]);
            scratch_git(&place, &["commit", "-q", "-m", "other"]);
            scratch_git(&place, &["rev-parse", "HEAD"])
                .trim()
                .to_owned()
        };
        scratch_git(&copy, &["merge", "-q", "--no-commit", "--no-ff", &merging]);
        s.stop_daemon();
        let again = s.restart(false).await;
        if this_one {
            let done = again.until_run(&run, |r| r.state == RunState::Done).await;
            assert_eq!(done.steps[1].state, StepState::Done);
            assert_eq!(subjects(&s, &run, 1), ["flow demo: merge step a"]);
            assert_eq!(
                s.git_in_run_copy(&run, "shop-web", &["status", "--porcelain"]),
                ""
            );
        } else {
            let waiting = again
                .until_run(&run, |r| r.state == RunState::NeedsYou)
                .await;
            assert_eq!(
                waiting.needs_you[0].message,
                "a could not be merged into intent/show-hometowns in shop-web: a merge there was left unfinished."
            );
            let still = scratch_git(&copy, &["rev-parse", "-q", "--verify", "MERGE_HEAD"]);
            assert_eq!(still.trim(), merging, "the merge in progress is untouched");
        }
        drop(held);
    }
}

#[tokio::test]
async fn merging_logs_no_branch_path_or_commit() {
    let s = world().await;
    let (log, _capturing) = helmsmith_kernel::test_log::Log::capture();
    s.turn_pending();
    let run = s
        .start_flow(flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]))
        .await;
    s.commit_in_step(&run, "a", "shop-web", "a.txt", "from a")
        .await;
    s.turn_now("Done.").await;
    s.until_run(&run, |r| r.state == RunState::Done).await;
    let lines = log.lines("");
    assert!(
        lines
            .iter()
            .any(|l| l.contains("a step's work went into the run's branch")),
        "the capture holds the merge's line"
    );
    let commit = s.git_in_run_copy(&run, "shop-web", &["rev-parse", "HEAD"]);
    let folder = s.fx.tmp.path().display().to_string();
    for line in &lines {
        for secret in [
            "intent/show-hometowns",
            folder.as_str(),
            commit.as_str(),
            "shop-web",
        ] {
            assert!(!line.contains(secret), "a log line names what it must not");
        }
    }
}
