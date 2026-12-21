mod common;

use std::sync::Arc;

use common::*;
use helmsmith_flow_spec::run_table::Program;
use helmsmith_flows_service::FlowsError;
use helmsmith_protocol::flow::{FlowNotRun, FlowPlace, FlowProblem, FlowsKept};
use serde_json::json;

#[tokio::test]
async fn flows_on_the_default_branch_are_listed_with_their_commit() {
    isolate_git_config();
    let meta = Meta::new().await;
    let main = meta.commit(
        "main",
        &[
            ("flows/a.flow.json", Some(&pretty(&demo("a")))),
            ("flows/b.flow.json", Some(&pretty(&demo("b")))),
        ],
        "two flows",
    );
    let list = meta.service().list().await.unwrap();
    assert_eq!(list.kept, FlowsKept::Meta);
    assert_eq!(
        places(&list),
        [
            ("a".into(), FlowPlace::Main, None, main.clone()),
            ("b".into(), FlowPlace::Main, None, main)
        ]
    );
    assert!(list
        .flows
        .iter()
        .all(|f| f.valid && !f.deleted && f.not_run == 0 && f.problem.is_none()));
    assert_eq!((list.left_out, unreadable(&list)), (0, vec![]));
}

#[tokio::test]
async fn the_checkout_is_never_read() {
    isolate_git_config();
    let meta = Meta::new().await;
    meta.commit(
        "main",
        &[("flows/a.flow.json", Some(&pretty(&demo("a"))))],
        "a",
    );
    scratch_git(&meta.root, &["checkout", "-q", "main", "--", "."]);
    std::fs::write(meta.root.join("flows/a.flow.json"), "{ not json").unwrap();
    std::fs::write(meta.root.join("flows/c.flow.json"), pretty(&demo("c"))).unwrap();
    let list = meta.service().list().await.unwrap();
    assert_eq!(ids(&list), ["a"]);
    assert!(list.flows[0].valid);
}

#[tokio::test]
async fn a_fetched_default_branch_is_read_when_it_is_a_fast_forward() {
    isolate_git_config();
    let meta = Meta::with_origin().await;
    // Another clone puts a on origin's main; META's own fetch brings it, and local main stays behind.
    push_from_another_clone(&meta, "flows/a.flow.json", &pretty(&demo("a")));
    scratch_git(&meta.root, &["fetch", "-q", "origin"]);
    let fetched = meta.tip("refs/remotes/origin/main");
    let list = meta.service().list().await.unwrap();
    assert_eq!(
        places(&list),
        [("a".into(), FlowPlace::MainFetched, None, fetched)]
    );
    // A local commit origin lacks: origin/main is no longer a fast-forward, so local main is read.
    let local = meta.commit("main", &[("notes.md", Some("x"))], "local");
    assert_eq!(meta.service().list().await.unwrap().flows.len(), 0);
    assert_eq!(meta.tip("refs/heads/main"), local);
}

#[tokio::test]
async fn a_flow_branch_shows_its_own_version_as_not_merged() {
    isolate_git_config();
    let meta = Meta::new().await;
    meta.commit(
        "main",
        &[("flows/a.flow.json", Some(&pretty(&demo("a"))))],
        "a",
    );
    let mut changed = demo("a");
    changed["description"] = json!("On its branch.");
    let tip = meta.commit(
        "flows/a",
        &[("flows/a.flow.json", Some(&pretty(&changed)))],
        "flows: save a",
    );
    let list = meta.service().list().await.unwrap();
    assert_eq!(
        places(&list),
        [(
            "a".into(),
            FlowPlace::Branch,
            Some("flows/a".into()),
            tip.clone()
        )]
    );
    assert_eq!(list.flows[0].description.as_deref(), Some("On its branch."));
    let record = meta.service().get(&id("a")).await.unwrap();
    assert_eq!((record.flow, record.revision), (changed, tip));
}

#[tokio::test]
async fn a_merged_flow_branch_shows_the_default_branch_s_version() {
    isolate_git_config();
    for history in ["merge", "squash", "squash, then more"] {
        let meta = Meta::new().await;
        let mut changed = demo("a");
        changed["description"] = json!("Merged.");
        meta.commit(
            "flows/a",
            &[("flows/a.flow.json", Some(&pretty(&changed)))],
            "flows: save a",
        );
        match history {
            "merge" => {
                scratch_git(
                    &meta.root,
                    &["merge", "-q", "--no-ff", "-m", "merge", "flows/a"],
                );
            }
            _ => {
                meta.commit(
                    "main",
                    &[("flows/a.flow.json", Some(&pretty(&changed)))],
                    "squashed",
                );
            }
        }
        if history == "squash, then more" {
            meta.commit("main", &[("notes.md", Some("more"))], "more");
        }
        let main = meta.tip("refs/heads/main");
        let list = meta.service().list().await.unwrap();
        assert_eq!(
            places(&list),
            [("a".into(), FlowPlace::Main, None, main)],
            "{history}"
        );
    }
}

#[tokio::test]
async fn a_branch_that_removes_the_file_lists_the_flow_as_deleted() {
    isolate_git_config();
    let meta = Meta::new().await;
    meta.commit(
        "main",
        &[("flows/a.flow.json", Some(&pretty(&demo("a"))))],
        "a",
    );
    let tip = meta.commit("flows/a", &[("flows/a.flow.json", None)], "flows: delete a");
    let list = meta.service().list().await.unwrap();
    let a = &list.flows[0];
    assert_eq!(
        (
            a.id.as_str(),
            a.place,
            a.branch.as_deref(),
            a.revision.as_str()
        ),
        ("a", FlowPlace::Branch, Some("flows/a"), tip.as_str())
    );
    assert_eq!(
        (
            a.deleted,
            a.valid,
            a.problem.as_deref(),
            a.description.as_deref()
        ),
        (true, false, None, None)
    );
    assert!(matches!(
        meta.service().get(&id("a")).await,
        Err(FlowsError::FlowNotFound(_))
    ));
}

#[tokio::test]
async fn files_that_break_the_rules_are_unreadable_with_their_reason() {
    isolate_git_config();
    let meta = Meta::new().await;
    let big = format!("{{\"pad\": \"{}\"}}", "x".repeat(600 * 1024));
    meta.commit(
        "main",
        &[
            ("flows/Bad_Name.flow.json", Some(&pretty(&demo("a")))),
            ("flows/big.flow.json", Some(&big)),
            ("flows/notjson.flow.json", Some("{")),
            ("flows/README.md", Some("Flows live here.")),
            ("flows/deeper/x.flow.json", Some(&pretty(&demo("x")))),
        ],
        "files",
    );
    // A link and a submodule entry, through the test's own index (mode 120000 and 160000).
    meta.commit_entries(
        "main",
        &[
            ("120000", "flows/link.flow.json"),
            ("160000", "flows/sub.flow.json"),
        ],
    );
    meta.commit("flows/Not_An_Id", &[("notes.md", Some("x"))], "a branch");
    let list = meta.service().list().await.unwrap();
    let found = unreadable(&list);
    assert_eq!(
        found.iter().map(|(f, _)| f.as_str()).collect::<Vec<_>>(),
        [
            "branch flows/Not_An_Id",
            "flows/Bad_Name.flow.json",
            "flows/big.flow.json",
            "flows/link.flow.json",
            "flows/notjson.flow.json",
            "flows/sub.flow.json"
        ]
    );
    assert_eq!(found[0].1, ID_SENTENCE);
    assert_eq!(found[1].1, ID_SENTENCE);
    assert_eq!(found[2].1, "The file is larger than 512 KB.");
    assert_eq!(found[3].1, "Not a file.");
    assert!(found[4].1.starts_with("Not JSON: "), "{}", found[4].1);
    assert_eq!(found[5].1, "Not a file.");
    assert!(list.flows.is_empty()); // README.md and deeper/ are not flows
}

#[tokio::test]
async fn at_most_200_flows_are_read() {
    isolate_git_config();
    let meta = Meta::new().await;
    let files: Vec<(String, String)> = (0..205)
        .map(|n| {
            (
                format!("flows/f{n:03}.flow.json"),
                pretty(&demo(&format!("f{n:03}"))),
            )
        })
        .collect();
    meta.commit(
        "main",
        &files
            .iter()
            .map(|(p, t)| (p.as_str(), Some(t.as_str())))
            .collect::<Vec<_>>(),
        "many",
    );
    let list = meta.service().list().await.unwrap();
    assert_eq!(list.flows.len(), 200);
    assert_eq!(
        (
            list.flows[0].id.as_str(),
            list.flows[199].id.as_str(),
            list.left_out
        ),
        ("f000", "f199", 5)
    );
}

#[tokio::test]
async fn a_flow_over_the_step_or_connection_limit_is_not_valid() {
    // flow-spec's own limits, with its sentences: 1,000 steps and 10,000 connections.
    isolate_git_config();
    let meta = Meta::new().await;
    let mut wide = demo("b");
    wide["edges"] = json!(vec![
        json!({"from": "t", "to": "a", "type": "sequence"});
        10_001
    ]);
    meta.commit(
        "main",
        &[
            (
                "flows/a.flow.json",
                Some(&pretty(&with_steps(demo("a"), 1_001))),
            ),
            // Written compact, as a person may, so it stays under 512 KB.
            (
                "flows/b.flow.json",
                Some(&serde_json::to_string(&wide).unwrap()),
            ),
        ],
        "big",
    );
    let list = meta.service().list().await.unwrap();
    let steps = "a.flow.json: flows[0].nodes: This flow has 1,001 steps; Helmsmith runs flows of at most 1,000 steps.";
    let edges = "b.flow.json: flows[0].edges: This flow has 10,001 connections; Helmsmith runs flows of at most 10,000 connections.";
    assert_eq!(
        list.flows
            .iter()
            .map(|f| (f.valid, f.problem.as_deref()))
            .collect::<Vec<_>>(),
        [(false, Some(steps)), (false, Some(edges))]
    );
    let record = meta.service().get(&id("a")).await.unwrap();
    assert_eq!(
        record.problem,
        Some(FlowProblem {
            path: "flows[0].nodes".into(),
            message: steps.into()
        })
    );
}

#[tokio::test]
async fn a_flow_whose_id_is_not_its_file_name_is_not_valid() {
    isolate_git_config();
    let meta = Meta::new().await;
    meta.commit(
        "main",
        &[("flows/x.flow.json", Some(&pretty(&demo("y"))))],
        "x",
    );
    let record = meta.service().get(&id("x")).await.unwrap();
    assert_eq!(
        record.problem,
        Some(FlowProblem {
            path: "flows[0].id".into(),
            message: "This flow's id is y, but its file is x.flow.json.".into()
        })
    );
}

#[tokio::test]
async fn each_flow_is_checked_alone() {
    isolate_git_config();
    let meta = Meta::new().await;
    let mut broken = demo("a");
    broken["edges"][0]["to"] = json!("missing");
    meta.commit(
        "main",
        &[
            ("flows/a.flow.json", Some(&pretty(&broken))),
            ("flows/b.flow.json", Some(&pretty(&demo("b")))),
        ],
        "two",
    );
    let list = meta.service().list().await.unwrap();
    assert_eq!(
        list.flows.iter().map(|f| f.valid).collect::<Vec<_>>(),
        [false, true]
    );
    let problem = meta.service().get(&id("a")).await.unwrap().problem.unwrap();
    assert!(problem.path.starts_with("flows[0]"), "{}", problem.path);
    assert!(
        problem.message.starts_with("a.flow.json: "),
        "{}",
        problem.message
    );
}

#[tokio::test]
async fn not_run_follows_this_runtime_s_programs() {
    isolate_git_config();
    let meta = Meta::new().await;
    meta.commit(
        "main",
        &[(
            "flows/a.flow.json",
            Some(&pretty(&agent_flow("a", "claude-code-cli"))),
        )],
        "a",
    );
    let record = meta.service().get(&id("a")).await.unwrap();
    assert_eq!(
        record.not_run,
        [FlowNotRun {
            id: "agent-program-missing".into(),
            step: Some("a".into()),
            message: "This runtime has no Claude Code.".into()
        }]
    );
    let with_claude = meta.service_with(Arc::new(Fixed(vec![Program::ClaudeCode])));
    assert_eq!(with_claude.list().await.unwrap().flows[0].not_run, 0);
}

#[tokio::test]
async fn a_blocked_flows_name_is_unreadable_with_its_sentence() {
    isolate_git_config();
    let meta = Meta::new().await;
    meta.commit(
        "main",
        &[("flows/a.flow.json", Some(&pretty(&demo("a"))))],
        "a",
    );
    scratch_git(&meta.root, &["branch", "flows"]);
    let list = meta.service().list().await.unwrap();
    assert_eq!(
        (ids(&list), unreadable(&list)),
        (
            vec!["a".to_owned()],
            vec![("flows".into(), BRANCH_BLOCKED.into())]
        )
    );

    let meta = Meta::new().await;
    meta.commit(
        "main",
        &[("flows", Some("not a folder"))],
        "a file named flows",
    );
    let list = meta.service().list().await.unwrap();
    assert_eq!(
        unreadable(&list),
        [(
            "flows".into(),
            "flows is a file on META's main branch, so no flow can be kept there.".into()
        )]
    );
}

#[tokio::test]
async fn branches_helmsmith_does_not_own_are_lines_not_flows() {
    // A symbolic flows/a, a person's flows/docs with code on it, and a flows/b forked from main
    // before b was added there, with code on it too.
    isolate_git_config();
    let meta = Meta::new().await;
    let before_b = meta.tip("refs/heads/main");
    let main = meta.commit(
        "main",
        &[
            ("flows/a.flow.json", Some(&pretty(&demo("a")))),
            ("flows/b.flow.json", Some(&pretty(&demo("b")))),
        ],
        "a and b",
    );
    scratch_git(
        &meta.root,
        &["symbolic-ref", "refs/heads/flows/a", "refs/heads/main"],
    );
    meta.commit(
        "flows/docs",
        &[("src/app.rs", Some("fn main() {}"))],
        "the person's own work",
    );
    scratch_git(&meta.root, &["branch", "flows/b", &before_b]);
    meta.commit(
        "flows/b",
        &[("src/lib.rs", Some("pub fn b() {}"))],
        "more of the person's work",
    );
    let list = meta.service().list().await.unwrap();
    assert_eq!(
        places(&list),
        [
            ("a".into(), FlowPlace::Main, None, main.clone()),
            ("b".into(), FlowPlace::Main, None, main)
        ]
    );
    assert!(list.flows.iter().all(|f| !f.deleted));
    assert_eq!(
        unreadable(&list),
        [
            (
                "branch flows/a".to_owned(),
                "This branch is a link to another branch, so Helmsmith leaves it alone.".to_owned()
            ),
            (
                "branch flows/b".into(),
                "This branch changes more than its flow, so Helmsmith leaves it alone.".into()
            ),
            (
                "branch flows/docs".into(),
                "This branch changes more than its flow, so Helmsmith leaves it alone.".into()
            ),
        ]
    );
}

#[tokio::test]
async fn a_branch_past_the_commit_limit_says_so() {
    // 201 commits that each change only the flow's file: past the commits read, so whether they
    // change anything else is not known. The line says that, never "changes more".
    isolate_git_config();
    let meta = Meta::new().await;
    for n in 0..201 {
        let mut saved = demo("a");
        saved["description"] = json!(format!("Save {n}."));
        meta.commit(
            "flows/a",
            &[("flows/a.flow.json", Some(&pretty(&saved)))],
            "flows: save a",
        );
    }
    let list = meta.service().list().await.unwrap();
    assert!(list.flows.is_empty());
    assert_eq!(
        unreadable(&list),
        [(
            "branch flows/a".to_owned(),
            "This flow's branch has reached its commit limit, so Helmsmith leaves it alone."
                .to_owned()
        )]
    );
}

#[tokio::test]
async fn a_flow_from_a_newer_helmsmith_is_read_only() {
    // A field and a step kind this build does not know: shown, never changed.
    isolate_git_config();
    let meta = Meta::new().await;
    let mut field = demo("a");
    field["retries"] = json!(3);
    let mut kind = demo("b");
    kind["nodes"][1]["kind"] = json!("wait");
    meta.commit(
        "main",
        &[
            ("flows/a.flow.json", Some(&pretty(&field))),
            ("flows/b.flow.json", Some(&pretty(&kind))),
        ],
        "from a newer Helmsmith",
    );
    let list = meta.service().list().await.unwrap();
    assert_eq!(
        list.flows
            .iter()
            .map(|f| (f.valid, f.read_only))
            .collect::<Vec<_>>(),
        [(false, true), (false, true)]
    );
    let a = meta.service().get(&id("a")).await.unwrap();
    assert_eq!(
        (a.read_only, a.problem),
        (
            true,
            Some(FlowProblem {
                path: "flows[0].retries".into(),
                message: "This Helmsmith does not understand part of this flow (it may be from a newer one): the field retries. It is shown here and never changed.".into()
            })
        )
    );
    let b = meta.service().get(&id("b")).await.unwrap();
    assert_eq!(
        b.problem.unwrap(),
        FlowProblem {
            path: "flows[0].nodes[1].kind".into(),
            message: "This Helmsmith does not understand part of this flow (it may be from a newer one): the step kind wait. It is shown here and never changed.".into()
        }
    );
    assert!(b.not_run.is_empty());
}

#[tokio::test]
async fn a_malformed_flow_stays_invalid_and_is_not_read_only() {
    // Below the top level, and a wrong type: flow-spec's refusals, never "newer".
    isolate_git_config();
    let meta = Meta::new().await;
    let mut nested = agent_flow("a", "claude-code-cli");
    nested["nodes"][1]["config"]["agent"]["systemprompt"] = json!("misspelled");
    let mut typed = demo("b");
    typed["description"] = json!(7);
    meta.commit(
        "main",
        &[
            ("flows/a.flow.json", Some(&pretty(&nested))),
            ("flows/b.flow.json", Some(&pretty(&typed))),
        ],
        "malformed",
    );
    let list = meta.service().list().await.unwrap();
    assert_eq!(
        list.flows
            .iter()
            .map(|f| (f.valid, f.read_only))
            .collect::<Vec<_>>(),
        [(false, false), (false, false)]
    );
    let a = meta.service().get(&id("a")).await.unwrap().problem.unwrap();
    assert!(
        a.path.starts_with("flows[0].nodes[1]") && !a.message.contains("newer"),
        "{a:?}"
    );
}

#[tokio::test]
async fn without_meta_the_list_is_kept_on_the_runtime() {
    isolate_git_config();
    let home = tempfile::tempdir().unwrap();
    let list = service_without_meta(home.path())
        .await
        .list()
        .await
        .unwrap();
    assert_eq!((list.kept, list.flows.len()), (FlowsKept::Runtime, 0));
    // A plain folder alone is never META.
    let list = service_with_plain_folder(home.path())
        .await
        .list()
        .await
        .unwrap();
    assert_eq!(list.kept, FlowsKept::Runtime);
}

#[tokio::test]
async fn a_meta_that_git_cannot_read_is_one_unreadable_line() {
    isolate_git_config();
    // META inside an outer repository of its own, with a commit and a flow on main, then META's .git moved away.
    let meta = Meta::new().await;
    meta.commit(
        "main",
        &[("flows/a.flow.json", Some(&pretty(&demo("a"))))],
        "a",
    );
    scratch_git(meta.dir.path(), &["init", "-q", "-b", "main"]);
    std::fs::create_dir(meta.dir.path().join("flows")).unwrap();
    std::fs::write(
        meta.dir.path().join("flows/outer.flow.json"),
        pretty(&demo("outer")),
    )
    .unwrap();
    scratch_git(meta.dir.path(), &["add", "flows"]);
    scratch_git(meta.dir.path(), &["commit", "-q", "-m", "outer"]);
    let outer_refs = scratch_git(meta.dir.path(), &["for-each-ref"]);
    std::fs::rename(meta.root.join(".git"), meta.dir.path().join("moved.git")).unwrap();
    let list = meta.service().list().await.unwrap();
    assert_eq!((list.kept, list.flows.len()), (FlowsKept::Meta, 0));
    assert_eq!(unreadable(&list), [("META".into(), META_UNREADABLE.into())]);
    assert_eq!(scratch_git(meta.dir.path(), &["for-each-ref"]), outer_refs);

    // META's folder gone altogether: git never starts, and the answer is the same line.
    let meta = Meta::new().await;
    std::fs::rename(&meta.root, meta.dir.path().join("gone")).unwrap();
    let list = meta.service().list().await.unwrap();
    assert_eq!((list.kept, list.flows.len()), (FlowsKept::Meta, 0));
    assert_eq!(unreadable(&list), [("META".into(), META_UNREADABLE.into())]);
}
