//! No hook, filter, textconv or attribute of META runs when the flows'
//! service reads, saves, deletes or fetches.

mod common;

use std::path::{Path, PathBuf};

use common::*;
use helmsmith_flows_service::{FlowsError, META_HOOK_SENTENCE};
use helmsmith_kernel::git;
use helmsmith_test_support::shell_script;
use serde_json::json;

#[tokio::test]
async fn no_hook_and_no_filter_runs_on_a_save_a_delete_or_a_read() {
    isolate_git_config();
    for (program, version) in git::programs_to_test() {
        let meta = Meta::with_origin().await; // so Fetch, which updates refs, is exercised too
        let marks = planted(&meta, &program, &version);
        push_from_another_clone(&meta, "flows/c.flow.json", &pretty(&demo("c"))); // something for Fetch to bring
        git::with_git_program(program.clone(), async {
            let flows = meta.service();
            let first = flows.save(&id("a"), demo("a"), None).await.unwrap();
            let mut changed = demo("a");
            changed["description"] = json!("Changed.");
            let second = flows
                .save(&id("a"), changed, Some(&first.revision))
                .await
                .unwrap();
            flows
                .delete(&id("a"), Some(&second.revision))
                .await
                .unwrap();
            flows.list().await.unwrap();
            flows.get(&id("b")).await.unwrap();
            flows.fetch().await.unwrap();
        })
        .await;
        assert_eq!(
            meta.tip("refs/remotes/origin/main"),
            scratch_git(meta.origin.as_ref().unwrap(), &["rev-parse", "main"]),
            "{version}: Fetch ran"
        );
        let left: Vec<_> = std::fs::read_dir(&marks)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert!(left.is_empty(), "{version}: {left:?}");
    }
}

#[test]
fn the_hook_s_sentence_says_what_to_do() {
    assert_eq!(
        META_HOOK_SENTENCE,
        "A hook in META's git configuration has a name Helmsmith cannot switch off, so META is \
         not read. Rename the hook to letters, digits, '.', '_' and '-'."
    );
}

#[tokio::test]
async fn a_configured_hook_whose_name_has_a_space_refuses_every_read_and_write() {
    // Git cannot be told to switch such a hook off by name, so nothing runs on META at all.
    isolate_git_config();
    for (program, version) in git::programs_to_test() {
        let meta = Meta::with_origin().await;
        let marks = planted(&meta, &program, &version);
        plant_odd_named(&meta, &program, &marks, &version);
        let main = meta.tip("refs/heads/main");
        let origin = meta.tip("refs/remotes/origin/main");
        push_from_another_clone(&meta, "flows/c.flow.json", &pretty(&demo("c")));
        git::with_git_program(program.clone(), async {
            let flows = meta.service();
            for e in [
                flows.save(&id("a"), demo("a"), None).await.unwrap_err(),
                flows.delete(&id("b"), Some(&main)).await.unwrap_err(),
                flows.get(&id("b")).await.unwrap_err(),
                flows.fetch().await.unwrap_err(),
            ] {
                assert!(
                    matches!(e, FlowsError::MetaHookNotSwitchable),
                    "{version}: {e:?}"
                );
                assert_eq!(
                    (e.code(), e.status().as_u16(), e.to_string().as_str()),
                    ("meta_hook_not_switchable", 409, META_HOOK_SENTENCE),
                    "{version}"
                );
            }
            let list = flows.list().await.unwrap();
            assert_eq!(
                (list.flows.len(), unreadable(&list)),
                (0, vec![("META".to_owned(), META_HOOK_SENTENCE.to_owned())]),
                "{version}"
            );
        })
        .await;
        assert_eq!(
            (
                meta.tip("refs/remotes/origin/main"),
                scratch_git(&meta.root, &["branch", "--list", "flows/*"])
            ),
            (origin, String::new()),
            "{version}"
        );
        let left: Vec<_> = std::fs::read_dir(&marks)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert!(left.is_empty(), "{version}: {left:?}");
    }
}

/// A hook configured under a name with a space (`odd name`), which leaves
/// the mark `odd` in `marks`; seen to run under `program`, then its mark
/// removed.
fn plant_odd_named(meta: &Meta, program: &Path, marks: &Path, version: &str) {
    let script = shell_script(
        &meta.dir.path().join("odd"),
        &format!("touch '{}/odd'\ncat", marks.display()),
    );
    scratch_git(
        &meta.root,
        &["config", "hook.odd name.event", "reference-transaction"],
    );
    scratch_git(
        &meta.root,
        &["config", "hook.odd name.command", script.to_str().must()],
    );
    scratch_git_with(
        program,
        &meta.root,
        &["update-ref", "refs/heads/odd-control", "HEAD"],
    );
    assert!(marks.join("odd").exists(), "{version}: odd");
    scratch_git(&meta.root, &["update-ref", "-d", "refs/heads/odd-control"]);
    for mark in std::fs::read_dir(marks).must() {
        std::fs::remove_file(mark.must().path()).must();
    }
}

/// META's attributes, hooks (from its hooks folder and its configuration),
/// filter and textconv, each a script that leaves a mark when it runs; each
/// seen to run under `program` when git is let run it, then every mark
/// removed. Answers the marks' folder.
fn planted(meta: &Meta, program: &Path, version: &str) -> PathBuf {
    // The attributes first, before anything is planted, and into the checkout, where git reads
    // them from.
    meta.commit(
        "main",
        &[
            (
                ".gitattributes",
                Some("*.json filter=planted diff=planted\n"),
            ),
            ("flows/b.flow.json", Some(&pretty(&demo("b")))),
        ],
        "attributes",
    );
    scratch_git(&meta.root, &["checkout", "-q", "main", "--", "."]);
    let marks = meta.dir.path().join("marks");
    std::fs::create_dir(&marks).must();
    let plant = |name: &str| {
        shell_script(
            &meta.dir.path().join(name),
            &format!("touch '{}/{name}'\ncat", marks.display()),
        )
    };
    for hook in [
        "reference-transaction",
        "post-commit",
        "post-index-change",
        "pre-commit",
    ] {
        plant(hook);
        std::fs::copy(
            meta.dir.path().join(hook),
            meta.root.join(".git/hooks").join(hook),
        )
        .must();
    }
    scratch_git(
        &meta.root,
        &["config", "hook.planted.event", "reference-transaction"],
    );
    scratch_git(
        &meta.root,
        &[
            "config",
            "hook.planted.command",
            plant("configured").to_str().must(),
        ],
    );
    scratch_git(
        &meta.root,
        &[
            "config",
            "filter.planted.clean",
            plant("clean").to_str().must(),
        ],
    );
    scratch_git(
        &meta.root,
        &[
            "config",
            "filter.planted.smudge",
            plant("smudge").to_str().must(),
        ],
    );
    scratch_git(
        &meta.root,
        &[
            "config",
            "diff.planted.textconv",
            plant("textconv").to_str().must(),
        ],
    );
    // Positive controls, through the git under test (`program`), not the one on PATH: each plant
    // runs when git is let run it. Both test gits are 2.54 or later, so the configured hook runs too.
    scratch_git_with(
        program,
        &meta.root,
        &["update-ref", "refs/heads/control", "HEAD"],
    );
    scratch_git_with_stdin(
        program,
        &meta.root,
        &["hash-object", "--stdin", "--path=flows/x.flow.json"],
        "{}",
    );
    for control in ["reference-transaction", "configured", "clean"] {
        assert!(marks.join(control).exists(), "{version}: {control}");
    }
    // Then every mark is removed, one file at a time.
    for mark in std::fs::read_dir(&marks).must() {
        std::fs::remove_file(mark.must().path()).must();
    }
    marks
}
