//! A flow's pull request: its branch pushed and a draft opened with the
//! fake `gh`, over a scratch META whose `origin` is a github.com address
//! that `url.<bare>.insteadOf` sends to a bare repository in the test's
//! folder.

mod common;
#[path = "common/flows.rs"]
mod flows_support;

use axum::http::Method;
use axum::Router;
use common::feedback::FakeCommands;
use flows_support::*;
use helmsmith_kernel::test_log::Log;
use helmsmith_protocol::flow::FlowRecord;
use helmsmith_runtime::api::router;
use serde_json::{json, Value};

const GITHUB_URL: &str = "https://github.com/shop-test-invalid/shop-meta.git";
const ELSEWHERE_URL: &str = "https://git.example.com/shop/shop-meta.git";

struct Pr {
    meta: Meta,
    app: Router,
    fake: FakeCommands,
}

impl Pr {
    async fn new() -> Pr {
        Pr::at(GITHUB_URL).await
    }

    /// `origin` set, and nothing of it known: every `refs/remotes/origin/*`
    /// removed.
    async fn never_fetched() -> Pr {
        let pr = Pr::new().await;
        let tracking = scratch_git(
            &pr.meta.root,
            &["for-each-ref", "--format=%(refname)", "refs/remotes/origin"],
        );
        for name in tracking.lines() {
            scratch_git(&pr.meta.root, &["update-ref", "-d", name]);
        }
        pr
    }

    /// `origin` on a host that is not GitHub.
    async fn with_origin_elsewhere() -> Pr {
        Pr::at(ELSEWHERE_URL).await
    }

    async fn at(url: &str) -> Pr {
        isolate_git_config();
        let mut meta = Meta::new().await;
        let bare = meta.dir.path().join("origin.git");
        scratch_git(
            meta.dir.path(),
            &["init", "-q", "--bare", "-b", "main", bare.to_str().must()],
        );
        scratch_git(&meta.root, &["remote", "add", "origin", url]);
        scratch_git(
            &meta.root,
            &["config", &format!("url.{}.insteadOf", bare.display()), url],
        );
        scratch_git(&meta.root, &["push", "-q", "origin", "main"]);
        scratch_git(&meta.root, &["fetch", "-q", "origin"]);
        meta.origin = Some(bare);
        let fake = FakeCommands::new(&meta.dir.path().join("fakes"), true, false);
        let home = meta.dir.path().join("daemon");
        let app = router(state_with(Some(&meta), &home, Some(fake.finder())).await);
        Pr { meta, app, fake }
    }

    /// Saves `flow` as `id` through the route, from the revision `GET`
    /// answers (`null` when it answers 404).
    async fn save(&self, id: &str, flow: Value) -> FlowRecord {
        let path = format!("/v1/flows/{id}");
        let (status, read) = call(&self.app, Method::GET, &path, None).await;
        let base = if status == 200 {
            read["revision"].clone()
        } else {
            Value::Null
        };
        let (status, saved) = call(
            &self.app,
            Method::PUT,
            &path,
            Some(json!({"flow": flow, "base_revision": base})),
        )
        .await;
        assert_eq!(status, 200, "{saved}");
        serde_json::from_value(saved).must()
    }

    /// Deletes `id` through the route, from the revision `GET` answers.
    async fn delete(&self, id: &str) {
        let path = format!("/v1/flows/{id}");
        let (status, read) = call(&self.app, Method::GET, &path, None).await;
        assert_eq!(status, 200, "{read}");
        let (status, body) = call(
            &self.app,
            Method::DELETE,
            &path,
            Some(json!({"base_revision": read["revision"]})),
        )
        .await;
        assert_eq!(status, 204, "{body}");
    }

    /// META's `main` pushed to `origin` with the test's own git, and fetched.
    fn push_main(&self) {
        scratch_git(&self.meta.root, &["push", "-q", "origin", "main"]);
        scratch_git(&self.meta.root, &["fetch", "-q", "origin"]);
    }

    /// A squash merge on GitHub, as it leaves things: the flow's file at
    /// `flows/<id>`'s tip committed on `origin`'s `main` from another clone,
    /// and `origin`'s `flows/<id>` kept where it is.
    fn squash_on_origin(&self, id: &str) {
        let path = format!("flows/{id}.flow.json");
        let text = scratch_git_raw(
            &self.meta.root,
            &["cat-file", "blob", &format!("refs/heads/flows/{id}:{path}")],
        );
        push_from_another_clone(&self.meta, &path, &text);
    }

    fn gh(&self, file: &str, text: &str) {
        self.fake.set(file, text);
    }

    fn calls(&self) -> Vec<String> {
        self.fake.calls()
    }

    fn body(&self) -> String {
        self.fake.read("pr-body.md").unwrap_or_default()
    }

    /// The bare repository's `branch`, or `None`.
    fn origin_tip(&self, branch: &str) -> Option<String> {
        let origin = self.meta.origin.as_ref().must();
        let full = format!("refs/heads/{branch}");
        (scratch_git_exit(origin, &["rev-parse", "--verify", "--quiet", &full]) == 0)
            .then(|| scratch_git(origin, &["rev-parse", &full]))
    }
}

#[tokio::test]
async fn open_pull_request_pushes_the_flow_branch_and_opens_a_draft() {
    let pr = Pr::new().await;
    let mut flow = demo("a");
    flow["description"] = json!("Builds and reviews.");
    let saved = pr.save("a", flow).await;
    let (log, _capturing) = Log::capture();
    let (status, body) = call(
        &pr.app,
        Method::POST,
        "/v1/flows/a/pull-request",
        Some(json!({})),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    // The fake `gh` answers its one pull request address.
    assert_eq!(
        body["url"],
        "https://github.com/smithagents-test-invalid/widgets/pull/8"
    );
    assert_eq!(pr.origin_tip("flows/a"), Some(saved.revision));
    let creates: Vec<_> = pr
        .calls()
        .into_iter()
        .filter(|l| l.starts_with("pr create"))
        .collect();
    assert_eq!(creates.len(), 1);
    assert!(
        creates[0].starts_with("pr create --draft --base=main --head=flows/a --title=Flow a"),
        "{}",
        creates[0]
    );
    assert!(
        creates[0].ends_with("--repo=github.com/shop-test-invalid/shop-meta"),
        "{}",
        creates[0]
    );
    assert_eq!(
        pr.body(),
        "The flow a, saved in Helmsmith on flows/a.\n\nBuilds and reviews."
    );
    // What the press logs names no token and no path.
    let lines = floored(log.lines(""));
    assert!(
        lines
            .iter()
            .any(|l| l.contains("a flow's branch was pushed")),
        "{lines:?}"
    );
    let home = std::env::var("HOME").must();
    let kept_out = [TOKEN, pr.meta.dir.path().to_str().must(), home.as_str()];
    assert!(
        lines
            .iter()
            .all(|l| kept_out.iter().all(|s| !l.contains(s))),
        "{lines:?}"
    );
}

#[tokio::test]
async fn a_second_press_answers_the_open_pull_request() {
    let pr = Pr::new().await;
    let saved = pr.save("a", demo("a")).await;
    let url = "https://github.com/shop-test-invalid/shop-meta/pull/7";
    pr.gh(
        "pr-list",
        &json!([{"url": url, "headRefOid": saved.revision, "state": "OPEN"}]).to_string(),
    );
    let (status, body) = call(&pr.app, Method::POST, "/v1/flows/a/pull-request", None).await;
    assert_eq!((status, body["url"].as_str()), (200, Some(url)));
    assert!(pr.calls().iter().all(|l| !l.starts_with("pr create")));
}

#[tokio::test]
async fn a_pull_request_whose_branch_moved_on_github_is_not_taken() {
    let pr = Pr::new().await;
    pr.save("a", demo("a")).await;
    let other = "0".repeat(39) + "1";
    let url = "https://github.com/shop-test-invalid/shop-meta/pull/7";
    pr.gh(
        "pr-list",
        &json!([{"url": url, "headRefOid": other, "state": "OPEN"}]).to_string(),
    );
    let (status, body) = call(&pr.app, Method::POST, "/v1/flows/a/pull-request", None).await;
    assert_eq!(
        (status, body),
        (
            502,
            json!({"error": "pr_head_moved",
        "message": "The branch flows/a changed on GitHub since it was pushed. Look at its pull request there."})
        )
    );
    assert!(pr.calls().iter().all(|l| !l.starts_with("pr create")));
}

#[tokio::test]
async fn a_public_repository_needs_the_acknowledgement() {
    let pr = Pr::new().await;
    pr.save("a", demo("a")).await;
    pr.gh("visibility", "PUBLIC");
    let (status, body) = call(
        &pr.app,
        Method::POST,
        "/v1/flows/a/pull-request",
        Some(json!({})),
    )
    .await;
    assert_eq!(
        (status, body),
        (
            409,
            json!({"error": "public_not_acknowledged",
        "message": "This repository is public. The flow will be visible to anyone. Confirm that before opening the pull request."})
        )
    );
    assert_eq!(pr.origin_tip("flows/a"), None);
    pr.gh("fail", "repo view");
    let (_, body) = call(
        &pr.app,
        Method::POST,
        "/v1/flows/a/pull-request",
        Some(json!({})),
    )
    .await;
    assert_eq!(body["message"], "This repository may be public. The flow will be visible to anyone. Confirm that before opening the pull request.");
    let (status, _) = call(
        &pr.app,
        Method::POST,
        "/v1/flows/a/pull-request",
        Some(json!({"public_acknowledged": true})),
    )
    .await;
    assert_eq!(status, 200);
    assert!(pr.origin_tip("flows/a").is_some());
}

#[tokio::test]
async fn a_flow_with_no_branch_of_its_own_has_no_pull_request() {
    let pr = Pr::new().await;
    pr.meta.commit(
        "main",
        &[("flows/m.flow.json", Some(&pretty(&demo("m"))))],
        "m",
    );
    let (status, body) = call(&pr.app, Method::POST, "/v1/flows/m/pull-request", None).await;
    assert_eq!(
        (status, body),
        (
            409,
            json!({"error": "not_on_a_branch",
                                            "message": "This flow has no changes on a branch of its own."})
        )
    );
}

#[tokio::test]
async fn unpublished_work_on_the_default_branch_is_never_pushed() {
    let pr = Pr::new().await;
    pr.meta
        .commit("main", &[("notes.md", Some("not on origin"))], "local");
    pr.save("a", demo("a")).await;
    let (status, body) = call(&pr.app, Method::POST, "/v1/flows/a/pull-request", None).await;
    assert_eq!(
        (status, body["error"].as_str()),
        (409, Some("unpushed_commits"))
    );
    assert_eq!(body["message"], "META's default branch has commits that are not on origin. Push them first, so they are not published with this flow.");
    assert_eq!(pr.origin_tip("flows/a"), None);

    let pr = Pr::never_fetched().await; // origin set, no refs/remotes/origin/*
    pr.save("a", demo("a")).await;
    let (_, body) = call(&pr.app, Method::POST, "/v1/flows/a/pull-request", None).await;
    assert_eq!(body["message"], "META has never been fetched from origin, so it is not known what is already published. Fetch first.");
}

#[tokio::test]
async fn a_branch_that_changes_more_than_its_flow_is_not_pushed() {
    // A file added and then removed again on the branch still counts: the check is per commit.
    let pr = Pr::new().await;
    pr.save("a", demo("a")).await;
    pr.meta
        .commit("flows/a", &[("secret.txt", Some("x"))], "added");
    pr.meta
        .commit("flows/a", &[("secret.txt", None)], "removed");
    let (status, body) = call(&pr.app, Method::POST, "/v1/flows/a/pull-request", None).await;
    assert_eq!(
        (status, body),
        (
            409,
            json!({"error": "flow_branch_out_of_scope",
        "message": "The branch flows/a changes more than this flow, so it is not pushed."})
        )
    );
    assert_eq!(pr.origin_tip("flows/a"), None);
}

#[tokio::test]
async fn a_mention_in_the_description_notifies_no_one() {
    let pr = Pr::new().await;
    let mut flow = demo("a");
    flow["description"] = json!("Ask @octocat to review.");
    pr.save("a", flow).await;
    call(&pr.app, Method::POST, "/v1/flows/a/pull-request", None).await;
    assert!(
        pr.body().contains("Ask @\u{200b}octocat to review.") && !pr.body().contains("@octocat")
    );
}

#[tokio::test]
async fn a_deleted_flow_s_pull_request_says_so() {
    let pr = Pr::new().await;
    pr.meta.commit(
        "main",
        &[("flows/a.flow.json", Some(&pretty(&demo("a"))))],
        "a",
    );
    pr.push_main(); // main published again
    pr.delete("a").await;
    let (status, body) = call(&pr.app, Method::POST, "/v1/flows/a/pull-request", None).await;
    assert_eq!(status, 200, "{body}");
    assert!(pr
        .calls()
        .iter()
        .any(|l| l.contains("--title=Delete the flow a")));
    assert_eq!(
        pr.body(),
        "This removes the flow a, deleted in Helmsmith on flows/a."
    );
}

#[tokio::test]
async fn gh_not_ready_and_no_github_remote_refuse_before_any_push() {
    let pr = Pr::new().await;
    pr.save("a", demo("a")).await;
    pr.gh("signed-out", "");
    let (status, body) = call(&pr.app, Method::POST, "/v1/flows/a/pull-request", None).await;
    assert_eq!(
        (status, body["error"].as_str()),
        (409, Some("gh_not_ready"))
    );
    let pr = Pr::with_origin_elsewhere().await; // origin on git.example.com
    pr.save("a", demo("a")).await;
    let (status, body) = call(&pr.app, Method::POST, "/v1/flows/a/pull-request", None).await;
    assert_eq!(
        (status, body["error"].as_str()),
        (409, Some("no_github_remote"))
    );
    assert_eq!(pr.origin_tip("flows/a"), None);
}

#[tokio::test]
async fn a_second_pull_request_after_a_squash_merge_is_refused_until_the_old_branch_goes() {
    // GitHub keeps a merged pull request's head branch unless the repository deletes it on merge (off by
    // default). After a squash merge, the next save is parented on origin's main, not on the old tip, so
    // its push is not a fast-forward of origin's flows/a.
    let pr = Pr::new().await;
    let first = pr.save("a", demo("a")).await;
    let (status, _) = call(&pr.app, Method::POST, "/v1/flows/a/pull-request", None).await;
    assert_eq!(status, 200);
    pr.squash_on_origin("a");
    let (status, _) = call(&pr.app, Method::POST, "/v1/flows/fetch", None).await;
    assert_eq!(status, 200);
    let mut changed = demo("a");
    changed["description"] = json!("Again.");
    let second = pr.save("a", changed).await;
    assert_eq!(
        pr.meta.tip(&format!("{}^", second.revision)),
        pr.meta.tip("refs/remotes/origin/main")
    );
    let (status, body) = call(&pr.app, Method::POST, "/v1/flows/a/pull-request", None).await;
    assert_eq!(
        (status, body),
        (
            502,
            json!({"error": "push_not_fast_forward",
        "message": "git could not push to origin: origin already has that branch with other commits, perhaps from an earlier push. Delete the branch on origin if it is no longer wanted, then try again."})
        )
    );
    assert_eq!(pr.origin_tip("flows/a"), Some(first.revision));
    assert!(
        pr.calls()
            .iter()
            .filter(|l| l.starts_with("pr create"))
            .count()
            == 1
    );
}

#[tokio::test]
async fn a_branch_past_its_commit_limit_is_not_pushed() {
    let pr = Pr::new().await;
    for n in 0..201 {
        let mut saved = demo("a");
        saved["description"] = json!(format!("Save {n}."));
        pr.meta.commit(
            "flows/a",
            &[("flows/a.flow.json", Some(&pretty(&saved)))],
            "flows: save a",
        );
    }
    let (status, body) = call(&pr.app, Method::POST, "/v1/flows/a/pull-request", None).await;
    assert_eq!(
        (status, body),
        (
            409,
            json!({"error": "flow_branch_at_commit_limit",
        "message": "The branch flows/a has reached its commit limit of 200 commits, so it is not pushed."})
        )
    );
    assert_eq!(pr.origin_tip("flows/a"), None);
}
