//! Publish steps: the run's branch pushed to `origin` and a pull request
//! opened with the fake `gh`, `shop-web`'s `origin` a github.com address
//! that `url.<bare>.insteadOf` sends to a bare repository in the test's
//! folder. The public question goes through the decision route.

mod common;
#[path = "common/flow_runs.rs"]
mod flow_runs;
#[path = "common/flow_steps.rs"]
mod flow_steps;
#[path = "common/flows.rs"]
mod flows_support;

use std::path::{Path, PathBuf};

use common::feedback::FakeCommands;
use common::scratch_git;
use flow_runs::*;
use flow_steps::StepWorld;
use flows_support::Must;
use helmsmith_flows_service::engine::not_built;
use helmsmith_flows_service::runs::FlowRunError;
use helmsmith_protocol::flow_run::{
    FlowRun, NeedsYouReason, RunState, StepDecision, StepDecisionRequest, StepState,
};
use helmsmith_runtime::intents::rows::intents::IntentRows;
use serde_json::{json, Value};

const WEB_URL: &str = "https://github.com/shop-test-invalid/shop-web.git";
const API_URL: &str = "https://github.com/shop-test-invalid/shop-api.git";
const PR_URL: &str = "https://github.com/shop-test-invalid/shop-web/pull/7";
const BRANCH: &str = "intent/show-hometowns";
const PUBLIC: &str = "This repository is public. The run's work will be visible to anyone. Confirm that before opening the pull request.";
const ANOTHER_BRANCH_S: &str = "shop-web's branch intent/show-hometowns holds commits that are not on origin and are not this run's own (on another branch, a tag, the stash or a reflog). Publish them first, so they are not published with the run's work.";

/// A world over the fake `gh`, whose `shop-web` and `shop-api` each have an
/// identity and a github.com `origin` holding their `main`.
struct Pub {
    s: StepWorld,
    fake: FakeCommands,
    dir: tempfile::TempDir,
}

impl Pub {
    async fn new(gh: impl FnOnce(&FakeCommands)) -> Pub {
        let dir = tempfile::tempdir().must();
        let fake = FakeCommands::new(&dir.path().join("fakes"), true, false);
        gh(&fake);
        let s = StepWorld::with_steps_and_gh(fake.finder()).await;
        for (repo, url) in [(&s.web.path, WEB_URL), (&s.api.path, API_URL)] {
            let name = url.rsplit('/').next().must();
            let bare = dir.path().join(name);
            let at = bare.to_str().must();
            scratch_git(dir.path(), &["init", "-q", "--bare", "-b", "main", at]);
            scratch_git(repo, &["remote", "add", "origin", url]);
            scratch_git(repo, &["config", &format!("url.{at}.insteadOf"), url]);
            scratch_git(repo, &["push", "-q", "origin", "main"]);
            scratch_git(repo, &["fetch", "-q", "origin"]);
        }
        s.identity("shop-web");
        s.identity("shop-api");
        Pub { s, fake, dir }
    }

    /// The bare `origin` of `name`.
    fn bare(&self, name: &str) -> PathBuf {
        self.dir.path().join(format!("{name}.git"))
    }

    /// `origin`'s `branch` of `name`, or `None`.
    fn origin_branch_tip(&self, name: &str, branch: &str) -> Option<String> {
        let full = format!("refs/heads/{branch}");
        let bare = self.bare(name);
        (flows_support::scratch_git_exit(&bare, &["rev-parse", "--verify", "--quiet", &full]) == 0)
            .then(|| scratch_git(&bare, &["rev-parse", &full]).trim().to_owned())
    }

    /// The run branch's tip in its integration copy `name`.
    fn run_branch_tip(&self, run: &FlowRun, name: &str) -> String {
        self.s.git_in_run_copy(run, name, &["rev-parse", "HEAD"])
    }

    fn gh_calls(&self) -> Vec<String> {
        self.fake.calls()
    }

    fn creates(&self) -> Vec<String> {
        self.gh_calls()
            .into_iter()
            .filter(|l| l.starts_with("pr create"))
            .collect()
    }

    /// `flow` started over `shop-web` (and `others`); `a`'s turn commits
    /// `a.txt` in each of `changed`, then `before` runs, then the turn ends.
    async fn run_with(
        &self,
        flow: Value,
        others: &[&str],
        changed: &[&str],
        before: impl FnOnce(&FlowRun),
    ) -> FlowRun {
        self.s.turn_pending();
        let run = self.s.start_flow_in(flow, others).await;
        for name in changed {
            self.s
                .commit_in_step(&run, "a", name, "a.txt", "from a\n")
                .await;
        }
        before(&run);
        self.s.turn_now("Done.").await;
        run
    }

    /// `t → a → ship` over `shop-web`, `a` committing there.
    async fn run(&self, ship: Value) -> FlowRun {
        self.run_with(a_then(ship), &[], &["shop-web"], |_| {})
            .await
    }
}

/// `gh` answering a private repository and the address [`PR_URL`].
fn private_repo_gh() -> impl FnOnce(&FakeCommands) {
    |fake: &FakeCommands| fake.set("pr-url", PR_URL)
}

/// [`private_repo_gh`], the repository public.
fn public_repo_gh() -> impl FnOnce(&FakeCommands) {
    |fake: &FakeCommands| {
        fake.set("pr-url", PR_URL);
        fake.set("visibility", "PUBLIC");
    }
}

fn ship(config: Value) -> Value {
    let mut config = config;
    config["action"] = json!("push-and-open-pr");
    step_json("ship", "publish", config)
}

fn a_then(ship: Value) -> Value {
    flow(
        vec![trigger("t"), agent("a"), ship],
        vec![seq("t", "a"), seq("a", "ship")],
    )
}

fn decision(decision: StepDecision, steering: &[(&str, &str)]) -> StepDecisionRequest {
    StepDecisionRequest {
        decision,
        steering: steering
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect(),
    }
}

/// The step's error, once its run has failed.
async fn failed_with(p: &Pub, run: &FlowRun, step: usize) -> (String, String) {
    let read = p.s.until_run(run, |r| r.state == RunState::Failed).await;
    let row = &read.steps[step];
    (
        row.error_name.clone().unwrap_or_default(),
        row.error_message.clone().unwrap_or_default(),
    )
}

#[tokio::test]
async fn a_publish_step_pushes_the_run_s_branch_and_answers_flow_spec_s_shape() {
    let p = Pub::new(private_repo_gh()).await;
    let run = p.run(ship(json!({"title": "Show hometowns"}))).await;
    let done = p.s.until_run(&run, |r| r.state == RunState::Done).await;
    let output: Value = serde_json::from_str(done.steps[2].output_preview.as_deref().must()).must();
    assert_eq!(
        output,
        json!({"prUrl": PR_URL, "prNumber": 7, "branchName": BRANCH})
    );
    assert_eq!(
        p.origin_branch_tip("shop-web", BRANCH),
        Some(p.run_branch_tip(&run, "shop-web"))
    );
    let creates = p.creates();
    assert_eq!(creates.len(), 1, "{creates:?}");
    assert!(
        creates[0].contains("--draft") && creates[0].contains("--title=Show hometowns"),
        "{}",
        creates[0]
    );
    assert!(p.s.fx.harness.requests().len() == 1, "no other turn");
}

#[tokio::test]
async fn a_public_repository_waits_on_the_person_and_publishes_once_approved() {
    let p = Pub::new(public_repo_gh()).await;
    let run = p.run(ship(json!({}))).await;
    let waiting = p.s.until_run(&run, |r| r.state == RunState::NeedsYou).await;
    let item = waiting.needs_you[0].clone();
    assert_eq!(
        (item.step.as_str(), item.reason, item.message.as_str()),
        ("ship", NeedsYouReason::PublicRepository, PUBLIC)
    );
    assert_eq!(p.origin_branch_tip("shop-web", BRANCH), None);
    assert!(p.creates().is_empty());
    p.s.runs
        .decide(run.id, "ship", decision(StepDecision::Approve, &[]))
        .await
        .must();
    let done = p.s.until_run(&run, |r| r.state == RunState::Done).await;
    assert_eq!(done.steps[2].state, StepState::Done);
    assert_eq!(
        p.origin_branch_tip("shop-web", BRANCH),
        Some(p.run_branch_tip(&run, "shop-web"))
    );
    assert_eq!(p.creates().len(), 1);
}

#[tokio::test]
async fn refusing_to_publish_ends_the_step_push_rejected() {
    let p = Pub::new(public_repo_gh()).await;
    let run = p.run(ship(json!({}))).await;
    p.s.until_run(&run, |r| r.state == RunState::NeedsYou).await;
    p.s.runs
        .decide(run.id, "ship", decision(StepDecision::Reject, &[]))
        .await
        .must();
    assert_eq!(
        failed_with(&p, &run, 2).await,
        (
            "PushRejected".to_owned(),
            "You chose not to publish shop-web.".to_owned()
        )
    );
    assert_eq!(p.origin_branch_tip("shop-web", BRANCH), None);
    assert!(p.creates().is_empty());
}

#[tokio::test]
async fn guidance_on_the_public_question_is_refused() {
    let p = Pub::new(public_repo_gh()).await;
    let run = p.run(ship(json!({}))).await;
    p.s.until_run(&run, |r| r.state == RunState::NeedsYou).await;
    let refused =
        p.s.runs
            .decide(
                run.id,
                "ship",
                decision(StepDecision::Approve, &[("notes", "fine")]),
            )
            .await;
    let Err(e @ FlowRunError::SteeringNotAsked) = refused else {
        panic!("{refused:?}")
    };
    assert_eq!(
        (e.code(), e.status().as_u16(), e.to_string().as_str()),
        (
            "steering_not_asked",
            400,
            "This question takes no guidance."
        )
    );
    assert_eq!(p.s.run(&run).await.state, RunState::NeedsYou);
    assert!(p.creates().is_empty());
}

#[tokio::test]
async fn draft_false_opens_a_pull_request_that_is_not_a_draft() {
    let p = Pub::new(private_repo_gh()).await;
    let run = p.run(ship(json!({"draft": false}))).await;
    p.s.until_run(&run, |r| r.state == RunState::Done).await;
    let creates = p.creates();
    assert_eq!(creates.len(), 1);
    assert!(!creates[0].contains("--draft"), "{}", creates[0]);
}

#[tokio::test]
async fn a_publish_step_counts_the_step_branches_as_the_run_s_own() {
    // Merges of step branches that are local only: pushed.
    let p = Pub::new(private_repo_gh()).await;
    let run = p.run(ship(json!({}))).await;
    p.s.until_run(&run, |r| r.state == RunState::Done).await;
    assert!(p.origin_branch_tip("shop-web", BRANCH).is_some());

    // Another ref that holds a commit of the run's branch: refused, nothing pushed.
    let plants: [&dyn Fn(&Path); 3] = [
        &|copy: &Path| {
            scratch_git(copy, &["checkout", "-q", "-b", "keep"]);
            common::sets::write_file(&copy.join("keep.txt"), b"kept\n");
            scratch_git(copy, &["add", "keep.txt"]);
            scratch_git(copy, &["commit", "-q", "-m", "kept"]);
            scratch_git(copy, &["checkout", "-q", BRANCH]);
            scratch_git(copy, &["merge", "-q", "--no-edit", "keep"]);
        },
        &|copy: &Path| {
            common::sets::write_file(&copy.join("tagged.txt"), b"tagged\n");
            scratch_git(copy, &["add", "tagged.txt"]);
            scratch_git(copy, &["commit", "-q", "-m", "tagged"]);
            scratch_git(copy, &["tag", "kept"]);
        },
        &|copy: &Path| {
            common::sets::write_file(&copy.join("upstream.txt"), b"upstream\n");
            scratch_git(copy, &["add", "upstream.txt"]);
            scratch_git(copy, &["commit", "-q", "-m", "upstream"]);
            scratch_git(copy, &["update-ref", "refs/remotes/upstream/main", "HEAD"]);
        },
    ];
    for plant in plants {
        let p = Pub::new(private_repo_gh()).await;
        let run = p
            .run_with(a_then(ship(json!({}))), &[], &["shop-web"], |run| {
                plant(&p.s.copy(run.intent_id, "shop-web"));
            })
            .await;
        assert_eq!(
            failed_with(&p, &run, 2).await,
            ("PushRejected".to_owned(), ANOTHER_BRANCH_S.to_owned())
        );
        assert_eq!(p.origin_branch_tip("shop-web", BRANCH), None);
        assert!(p.creates().is_empty());
    }
}

#[tokio::test]
async fn which_repository_is_published() {
    // One changed copy, no `repo`: that one.
    let p = Pub::new(private_repo_gh()).await;
    let run = p
        .run_with(
            a_then(ship(json!({}))),
            &["shop-api"],
            &["shop-web"],
            |_| {},
        )
        .await;
    p.s.until_run(&run, |r| r.state == RunState::Done).await;
    assert!(p.origin_branch_tip("shop-web", BRANCH).is_some());
    assert_eq!(p.origin_branch_tip("shop-api", BRANCH), None);

    let refused = [
        (
            json!({}),
            &["shop-web", "shop-api"][..],
            "ship names no repository, and this run changed more than one: shop-web, shop-api.",
        ),
        (
            json!({"repo": "shop-docs"}),
            &["shop-web"][..],
            "ship names shop-docs, which is not a repository of this run.",
        ),
        (
            json!({}),
            &[][..],
            "ship found no repository of this run with commits to deliver.",
        ),
    ];
    for (config, changed, sentence) in refused {
        let p = Pub::new(private_repo_gh()).await;
        let run = p
            .run_with(a_then(ship(config)), &["shop-api"], changed, |_| {})
            .await;
        assert_eq!(
            failed_with(&p, &run, 2).await,
            ("PullRequestFailed".to_owned(), sentence.to_owned())
        );
        assert!(p.creates().is_empty());
    }
}

#[tokio::test]
async fn a_second_publish_answers_the_open_pull_request() {
    let p = Pub::new(private_repo_gh()).await;
    let gate_after = with(
        gate("g", &[(lit(json!(true)), "fine")]),
        "tags",
        json!({"approval": {"assigneeRole": "tech-lead", "slaMs": 86_400_000,
            "concurrency": "pessimistic"}}),
    );
    let cycle = flow(
        vec![trigger("t"), agent("a"), ship(json!({})), gate_after],
        vec![
            seq("t", "a"),
            seq("a", "ship"),
            seq("ship", "g"),
            reject("g", "ship", Some(2), None),
        ],
    );
    let run = p.run_with(cycle, &[], &["shop-web"], |_| {}).await;
    p.s.until_run(&run, |r| r.state == RunState::NeedsYou).await;
    let tip = p.run_branch_tip(&run, "shop-web");
    p.fake.set(
        "pr-list",
        &json!([{"url": PR_URL, "headRefOid": tip, "state": "OPEN"}]).to_string(),
    );
    p.s.runs
        .decide(run.id, "g", decision(StepDecision::Reject, &[]))
        .await
        .must();
    let again =
        p.s.until_run(&run, |r| {
            r.steps[2].attempt == 2 && r.steps[2].state == StepState::Done
        })
        .await;
    let output: Value =
        serde_json::from_str(again.steps[2].output_preview.as_deref().must()).must();
    assert_eq!(output["prUrl"], json!(PR_URL));
    assert_eq!(p.creates().len(), 1);
}

#[tokio::test]
async fn the_push_runs_no_hook_and_no_filter() {
    let p = Pub::new(private_repo_gh()).await;
    let marks = p.dir.path().join("marks");
    std::fs::create_dir_all(&marks).must();
    let web = p.s.web.path.clone();
    let plant = |_: &FlowRun| {
        let hooks = web.join(".git").join("hooks");
        std::fs::create_dir_all(&hooks).must();
        for hook in ["pre-push", "reference-transaction"] {
            helmsmith_test_support::shell_script(
                &hooks.join(hook),
                &format!(
                    "echo ran > '{}'; cat > /dev/null; exit 0",
                    marks.join(hook).display()
                ),
            );
        }
        let clean = format!("echo ran > '{}'; cat", marks.join("clean").display());
        scratch_git(&web, &["config", "filter.canary.clean", &clean]);
    };
    p.s.turn_pending();
    let run = p.s.start_flow_in(a_then(ship(json!({}))), &[]).await;
    p.s.commit_in_step(&run, "a", "shop-web", ".gitattributes", "* filter=canary\n")
        .await;
    p.s.commit_in_step(&run, "a", "shop-web", "a.txt", "from a\n")
        .await;
    plant(&run);
    p.s.turn_now("Done.").await;
    p.s.until_run(&run, |r| r.state == RunState::Done).await;
    assert_eq!(
        p.origin_branch_tip("shop-web", BRANCH),
        Some(p.run_branch_tip(&run, "shop-web"))
    );
    for mark in ["pre-push", "reference-transaction", "clean"] {
        assert!(!marks.join(mark).exists(), "{mark} ran for the run's push");
    }
    // The positive control: the test's own git runs each of them.
    let copy = p.s.copy(run.intent_id, "shop-web");
    let control = p.dir.path().join("control.git");
    let at = control.to_str().must();
    scratch_git(p.dir.path(), &["init", "-q", "--bare", at]);
    scratch_git(&copy, &["push", "-q", at, "HEAD:refs/heads/control"]);
    scratch_git(&copy, &["branch", "control-mark"]);
    common::sets::write_file(&copy.join("more.txt"), b"more\n");
    scratch_git(&copy, &["add", "more.txt"]);
    for mark in ["pre-push", "reference-transaction", "clean"] {
        assert!(
            marks.join(mark).exists(),
            "{mark} did not run for the test's own git"
        );
    }
}

#[tokio::test]
async fn publishing_logs_no_token_path_or_branch() {
    let p = Pub::new(private_repo_gh()).await;
    let (log, _capturing) = helmsmith_kernel::test_log::Log::capture();
    let run = p.run(ship(json!({}))).await;
    p.s.until_run(&run, |r| r.state == RunState::Done).await;
    let lines = log.lines("");
    assert!(
        lines
            .iter()
            .any(|l| l.contains("a step's work was published")),
        "the capture holds the publish's line"
    );
    let folder = p.s.fx.tmp.path().display().to_string();
    let dir = p.dir.path().display().to_string();
    let home = std::env::var("HOME").must();
    for line in &lines {
        for secret in [
            BRANCH,
            folder.as_str(),
            dir.as_str(),
            home.as_str(),
            PR_URL,
            flows_support::TOKEN,
        ] {
            assert!(!line.contains(secret), "a log line names what it must not");
        }
    }
}

#[tokio::test]
async fn not_built_lists_nothing_for_this_runner() {
    let p = Pub::new(private_repo_gh()).await;
    let approved = with(
        gate("g", &[(lit(json!(true)), "fine")]),
        "tags",
        json!({"approval": {"assigneeRole": "lead", "slaMs": 60000, "concurrency": "pessimistic"}}),
    );
    let value = flow(
        vec![trigger("t"), agent("a"), ship(json!({})), approved],
        vec![seq("t", "a"), seq("a", "ship"), seq("ship", "g")],
    );
    let checked = helmsmith_flow_spec::check::check_flow(&value, "demo.flow.json").must();
    let runner = p.s.steps.clone().must();
    assert_eq!(not_built(checked.flow(), runner.as_ref()), []);
}

#[tokio::test]
async fn the_run_s_pull_request_counts_the_step_branches_as_its_own() {
    let p = Pub::new(private_repo_gh()).await;
    p.s.turn_pending();
    let run =
        p.s.start_flow_in(
            flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]),
            &[],
        )
        .await;
    p.s.commit_in_step(&run, "a", "shop-web", "a.txt", "from a\n")
        .await;
    p.s.turn_now("Done.").await;
    p.s.until_run(&run, |r| r.state == RunState::Done).await;
    let answer =
        p.s.runs
            .open_pull_request(
                run.id,
                helmsmith_protocol::flow_run::RunPullRequest {
                    repository: "shop-web".to_owned(),
                    public_acknowledged: false,
                },
            )
            .await
            .must();
    assert_eq!(answer.url, PR_URL);
    assert_eq!(
        p.origin_branch_tip("shop-web", BRANCH),
        Some(p.run_branch_tip(&run, "shop-web"))
    );
}

#[tokio::test]
async fn a_publish_answered_then_stopped_pushes_nothing() {
    let p = Pub::new(public_repo_gh()).await;
    let run = p.run(ship(json!({}))).await;
    p.s.until_run(&run, |r| r.state == RunState::NeedsYou).await;
    let runner = p.s.steps.clone().must();
    let held = runner.hold_turn_ends(run.id).await;
    p.s.runs
        .decide(run.id, "ship", decision(StepDecision::Approve, &[]))
        .await
        .must();
    p.s.runs.stop(run.id).await.must();
    drop(held);
    p.s.queues_drained().await;
    assert_eq!(p.s.run(&run).await.state, RunState::Stopped);
    assert_eq!(p.origin_branch_tip("shop-web", BRANCH), None);
    assert!(p.creates().is_empty());
}

/// The `--title=` argument of the one `pr create` `p`'s fake `gh` was asked for, and the
/// body it was given.
fn created_title_and_body(p: &Pub) -> (String, String) {
    let creates = p.creates();
    assert_eq!(creates.len(), 1, "{creates:?}");
    let title = creates[0]
        .split(" --")
        .find_map(|arg| arg.strip_prefix("title="))
        .must()
        .to_owned();
    (title, p.fake.read("pr-body.md").unwrap_or_default())
}

#[tokio::test]
async fn a_mention_in_a_publish_step_s_title_or_body_notifies_no_one() {
    let p = Pub::new(private_repo_gh()).await;
    let run = p
        .run(ship(
            json!({"title": "Ask @octocat", "body": "cc @octocat"}),
        ))
        .await;
    p.s.until_run(&run, |r| r.state == RunState::Done).await;
    let (title, body) = created_title_and_body(&p);
    assert_eq!(
        (title.as_str(), body.as_str()),
        ("Ask @\u{200b}octocat", "cc @\u{200b}octocat")
    );
}

#[tokio::test]
async fn a_mention_in_the_intent_s_title_notifies_no_one_in_the_run_s_pull_request() {
    let p = Pub::new(private_repo_gh()).await;
    p.s.turn_pending();
    let run =
        p.s.start_flow_in(
            flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]),
            &[],
        )
        .await;
    p.s.commit_in_step(&run, "a", "shop-web", "a.txt", "from a\n")
        .await;
    p.s.turn_now("Done.").await;
    p.s.until_run(&run, |r| r.state == RunState::Done).await;
    let mut intent = p.s.fx.store.get_intent(run.intent_id).await.must().must();
    intent.content.title = "Ask @octocat".into();
    p.s.fx.store.save_intent(&intent).await.must();
    p.s.runs
        .open_pull_request(
            run.id,
            helmsmith_protocol::flow_run::RunPullRequest {
                repository: "shop-web".to_owned(),
                public_acknowledged: false,
            },
        )
        .await
        .must();
    let (title, body) = created_title_and_body(&p);
    assert_eq!(title, "Ask @\u{200b}octocat");
    assert!(
        body.contains("\"Ask @\u{200b}octocat\"") && !body.contains("@octocat"),
        "{body}"
    );
}

#[tokio::test]
async fn an_answer_to_a_question_never_asked_publishes_nothing() {
    use helmsmith_flows_service::engine::{StepAction, StepRunner};
    let p = Pub::new(private_repo_gh()).await;
    let held = with(
        ship(json!({})),
        "tags",
        json!({"approval": {"assigneeRole": "tech-lead", "slaMs": 86_400_000,
            "concurrency": "pessimistic"}}),
    );
    let run = p.run(held).await;
    let waiting = p.s.until_run(&run, |r| r.state == RunState::NeedsYou).await;
    assert_eq!(waiting.needs_you[0].reason, NeedsYouReason::Approval);
    let calls = p.gh_calls();
    let pushed = p.origin_branch_tip("shop-web", BRANCH);
    // An answer to the public question, for an attempt that waits on its approval.
    let runner = p.s.steps.clone().must();
    runner
        .act(
            run.id,
            "ship",
            waiting.steps[2].attempt,
            StepAction::Decide(StepDecision::Approve),
        )
        .await
        .unwrap_or_else(|e| panic!("refused: {}", e.message));
    p.s.queues_drained().await;
    assert_eq!(p.gh_calls().len(), calls.len(), "gh was asked again");
    assert_eq!(p.origin_branch_tip("shop-web", BRANCH), pushed);
    let after = p.s.run(&run).await;
    assert_eq!(
        (after.steps[2].state, after.needs_you[0].reason),
        (StepState::NeedsYou, NeedsYouReason::Approval)
    );
}
