//! One file of an agent's folder (`GET /v1/agents/{id}/file`), and both sides of one changed
//! file of a working copy (`GET /v1/agents/{id}/diff`): read as text or said to be binary,
//! never through a link, and each value of the agent's environment in them masked before
//! they are cut at 1 MiB. The world they run in is `common::agent_files`.
mod common;

use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::sync::Arc;

use common::agent_files::{diff, file, mkdir, refusal, write_bytes, FixedEnv, World};
use common::agent_row;
use helmsmith_protocol::agent::{Agent, Repo};
use helmsmith_protocol::agent_files::{DiffSide, FileDiff, FileText, MAX_FILE_TEXT};
use helmsmith_protocol::ids::{AgentId, WorkSessionId, WorkingCopyId};
use helmsmith_runtime::agents::rows::working_copies::{NewCopy, WorkingCopyRows};
use serde_json::{json, Value};

/// A made-up value of the agent's environment, 64 bytes, whose first four bytes appear in no
/// other test file.
const V: &str = "Zq9!made-up-value-for-the-file-route-tests-0123456789abcdefghijk";

/// The answer's text and whether it was cut, failing on anything else.
fn text_of_answer(answer: (u16, Value)) -> (String, bool) {
    assert_eq!(answer.0, 200, "{}", answer.1);
    match serde_json::from_value::<FileText>(answer.1) {
        Ok(FileText::Text { text, truncated }) => (text, truncated),
        other => panic!("not a text: {other:?}"),
    }
}

/// A world whose agents' environment holds `TOKEN=V`, an agent in its folder `work`, and
/// the folder.
async fn world() -> (World, Arc<FixedEnv>, AgentId, PathBuf) {
    let env = FixedEnv::new(vec![("TOKEN", V.to_owned())]);
    let w = World::with_env(env.clone()).await;
    let dir = w.folder("work");
    let agent = w.agent(&dir, false).await;
    (w, env, agent.id, dir)
}

#[test]
fn the_value_is_64_bytes() {
    assert_eq!(V.len(), 64);
}

#[tokio::test]
async fn a_file_is_read_as_text() {
    let (w, _, id, dir) = world().await;
    write_bytes(&dir, "src/login.rs", b"fn main() {}\n");
    assert_eq!(
        w.get(&file(id, "src/login.rs")).await,
        (
            200,
            json!({"kind": "text", "text": "fn main() {}\n", "truncated": false})
        )
    );
}

#[tokio::test]
async fn a_long_file_is_cut_at_a_character_boundary() {
    let (w, _, id, dir) = world().await;
    // `é` is two bytes, and the cut falls between them.
    write_bytes(
        &dir,
        "long.txt",
        format!("{}é", "a".repeat(MAX_FILE_TEXT - 1)).as_bytes(),
    );
    let (text, truncated) = text_of_answer(w.get(&file(id, "long.txt")).await);
    assert_eq!((text.len(), truncated), (MAX_FILE_TEXT - 1, true));
}

#[tokio::test]
async fn a_binary_file_says_its_size() {
    let (w, _, id, dir) = world().await;
    let mut bytes = b"abc\0".to_vec();
    bytes.resize(2048, b'x');
    write_bytes(&dir, "a.bin", &bytes);
    assert_eq!(
        w.get(&file(id, "a.bin")).await,
        (200, json!({"kind": "binary", "size": 2048}))
    );
}

#[tokio::test]
async fn a_path_out_of_the_folder_is_refused() {
    let (w, _, id, dir) = world().await;
    write_bytes(&dir, "src/a.rs", b"");
    write_bytes(&dir, ".git/config", b"");
    for path in [
        "",
        "/etc/hosts",
        "%2Fetc%2Fhosts",
        "../x",
        "src/../x",
        "./src",
        "src//a.rs",
        "a%5Cb",
        "a%00b",
        ".git/config",
        "src/.GIT/x",
        "missing.rs",
    ] {
        assert_eq!(
            refusal(w.get(&file(id, path)).await),
            (400, "invalid_path".into()),
            "{path}"
        );
    }
    // `path` once, and only once.
    let twice = format!("{}&path=src/a.rs", file(id, "src/a.rs"));
    assert_eq!(refusal(w.get(&twice).await).0, 400);
    let none = format!("/v1/agents/{id}/file");
    assert_eq!(refusal(w.get(&none).await), (400, "invalid_path".into()));
}

#[tokio::test]
async fn a_link_is_never_followed() {
    let (w, _, id, dir) = world().await;
    write_bytes(&dir, "src/login.rs", b"x");
    write_bytes(&w.root, "secret.txt", b"outside");
    let link = |to: &str, at: &str| {
        symlink(to, dir.join(at)).unwrap_or_else(|e| panic!("no link: {e}"));
    };
    link("src/login.rs", "in.txt");
    link("../secret.txt", "out.txt");
    link("src", "linked");
    for path in ["in.txt", "out.txt", "linked/login.rs"] {
        assert_eq!(
            refusal(w.get(&file(id, path)).await),
            (400, "invalid_path".into()),
            "{path}"
        );
    }
}

#[tokio::test]
async fn a_folder_is_refused() {
    let (w, _, id, dir) = world().await;
    write_bytes(&dir, "src/a.rs", b"");
    assert_eq!(
        refusal(w.get(&file(id, "src")).await),
        (400, "invalid_path".into())
    );
}

#[tokio::test]
async fn a_secret_in_a_file_is_masked() {
    let (w, _, id, dir) = world().await;
    write_bytes(&dir, "env.txt", format!("key = {V}\n").as_bytes());
    let (text, _) = text_of_answer(w.get(&file(id, "env.txt")).await);
    assert_eq!(text, "key = [TOKEN]\n");
}

#[tokio::test]
async fn a_secret_across_the_cut_is_masked() {
    // V starts 3 bytes before the cut and the file ends with it: read whole, masked, then cut
    // inside its mark. Cut first, its first 3 bytes would show.
    let (w, _, id, dir) = world().await;
    let start = "a".repeat(MAX_FILE_TEXT - 3);
    write_bytes(&dir, "cut.txt", format!("{start}{V}").as_bytes());
    let (text, truncated) = text_of_answer(w.get(&file(id, "cut.txt")).await);
    assert!(truncated);
    // Compared by its length and its end: a 1 MiB text is no message to read.
    assert_eq!(text.len(), MAX_FILE_TEXT);
    assert_eq!(&text[MAX_FILE_TEXT - 6..], "aaa[TO");
}

#[tokio::test]
async fn a_secret_at_the_read_s_end_never_shows() {
    // Each mark is 57 bytes shorter than V, so the masked read is far under 1 MiB, and its
    // last line is a part of V the read's end cut.
    let (w, _, id, dir) = world().await;
    let line = format!("{V}\n");
    let many = line.repeat(MAX_FILE_TEXT / line.len() + 10);
    write_bytes(&dir, "many.txt", many.as_bytes());
    let (text, truncated) = text_of_answer(w.get(&file(id, "many.txt")).await);
    assert!(truncated);
    assert!(!text.contains(&V[..4]), "the start of a value showed");
    assert!(text.starts_with("[TOKEN]\n[TOKEN]\n"));
}

#[tokio::test]
async fn a_refused_or_binary_read_resolves_nothing() {
    let (w, env, id, dir) = world().await;
    write_bytes(&dir, "a.bin", b"abc\0");
    assert_eq!(w.get(&file(id, "../x")).await.0, 400);
    assert_eq!(w.get(&file(id, "missing.rs")).await.0, 400);
    assert_eq!(
        w.get(&file(id, "a.bin")).await,
        (200, json!({"kind": "binary", "size": 4}))
    );
    assert_eq!(env.reads(), 0);
}

#[tokio::test]
async fn the_environment_is_resolved_once_for_reads() {
    let (w, env, id, dir) = world().await;
    write_bytes(&dir, "src/login.rs", b"fn main() {}\n");
    for _ in 0..2 {
        assert_eq!(w.get(&file(id, "src/login.rs")).await.0, 200);
    }
    assert_eq!(env.reads(), 1);
}

#[tokio::test]
async fn a_closed_or_unknown_agent_is_refused() {
    let (w, _, id, _) = world().await;
    assert_eq!(
        refusal(w.get(&file(AgentId::new(), "a.rs")).await),
        (404, "agent_not_found".into())
    );
    let (status, _) = w.api.post(&format!("/v1/agents/{id}/close"), "").await;
    assert_eq!(status, 204);
    assert_eq!(
        refusal(w.get(&file(id, "a.rs")).await),
        (409, "agent_closed".into())
    );
}

// ------------------------------------------------------------------------- one file's diff

/// A 200's body as a [`FileDiff`].
fn diff_answer(answer: (u16, Value)) -> FileDiff {
    assert_eq!(answer.0, 200, "{}", answer.1);
    serde_json::from_value(answer.1).unwrap_or_else(|e| panic!("not a diff: {e}"))
}

fn text(text: &str) -> DiffSide {
    DiffSide::Text {
        text: text.into(),
        truncated: false,
    }
}

/// A world whose environment holds `TOKEN=V`, its folder `alpha` a repository on `main`
/// holding `files` committed, and an agent working there (its one copy is `alpha`).
async fn git_world(files: &[(&str, &[u8])]) -> (World, Arc<FixedEnv>, AgentId, PathBuf) {
    let env = FixedEnv::new(vec![("TOKEN", V.to_owned())]);
    let w = World::with_env(env.clone()).await;
    let dir = w.folder("alpha");
    for (name, bytes) in files {
        write_bytes(&dir, name, bytes);
    }
    w.commit_all(&dir);
    let agent = w.agent(&dir, true).await;
    (w, env, agent.id, dir)
}

#[tokio::test]
async fn a_modified_file_has_both_sides() {
    let (w, _, id, dir) = git_world(&[("a.rs", b"a\n")]).await;
    write_bytes(&dir, "a.rs", b"b\n");
    assert_eq!(
        diff_answer(w.get(&diff(id, "alpha", "a.rs", None)).await),
        FileDiff {
            base: Some("main".into()),
            original: text("a\n"),
            modified: text("b\n"),
        }
    );
}

#[tokio::test]
async fn an_added_file_has_no_original_and_a_deleted_one_no_modified() {
    let (w, _, id, dir) = git_world(&[("gone.rs", b"g\n")]).await;
    write_bytes(&dir, "new.rs", b"n\n");
    std::fs::remove_file(dir.join("gone.rs")).unwrap_or_else(|e| panic!("not removed: {e}"));
    let added = diff_answer(w.get(&diff(id, "alpha", "new.rs", None)).await);
    assert_eq!(
        (added.original, added.modified),
        (DiffSide::Absent, text("n\n"))
    );
    let gone = diff_answer(w.get(&diff(id, "alpha", "gone.rs", None)).await);
    assert_eq!(
        (gone.original, gone.modified),
        (text("g\n"), DiffSide::Absent)
    );
}

#[tokio::test]
async fn a_renamed_file_reads_its_original_from_its_old_path() {
    let (w, _, id, dir) = git_world(&[("old.rs", b"x\n")]).await;
    std::fs::rename(dir.join("old.rs"), dir.join("new.rs"))
        .unwrap_or_else(|e| panic!("not moved: {e}"));
    let moved = diff_answer(w.get(&diff(id, "alpha", "new.rs", Some("old.rs"))).await);
    assert_eq!((moved.original, moved.modified), (text("x\n"), text("x\n")));
}

#[tokio::test]
async fn both_sides_of_a_diff_are_masked() {
    let committed = format!("{V}\n");
    let (w, _, id, dir) = git_world(&[("a.rs", committed.as_bytes())]).await;
    write_bytes(&dir, "a.rs", format!("{V}\n{V}\n").as_bytes());
    let d = diff_answer(w.get(&diff(id, "alpha", "a.rs", None)).await);
    assert_eq!(
        (d.original, d.modified),
        (text("[TOKEN]\n"), text("[TOKEN]\n[TOKEN]\n"))
    );
}

#[tokio::test]
async fn a_secret_across_a_side_s_cut_is_masked() {
    let long = format!("{}{V}", "a".repeat(MAX_FILE_TEXT - 3));
    let (w, _, id, dir) = git_world(&[("a.rs", long.as_bytes())]).await;
    write_bytes(&dir, "a.rs", format!("{long}\n").as_bytes());
    let d = diff_answer(w.get(&diff(id, "alpha", "a.rs", None)).await);
    for side in [d.original, d.modified] {
        let DiffSide::Text { text, truncated } = side else {
            panic!("a side is not text");
        };
        // Compared by its length and its end: a 1 MiB text is no message to read.
        assert!(truncated);
        assert_eq!(text.len(), MAX_FILE_TEXT);
        assert_eq!(&text[MAX_FILE_TEXT - 6..], "aaa[TO");
    }
}

#[tokio::test]
async fn a_diff_outside_its_copy_is_refused() {
    let (w, _, id, dir) = git_world(&[("a.rs", b"a\n")]).await;
    symlink("a.rs", dir.join("linked.rs")).unwrap_or_else(|e| panic!("no link: {e}"));
    for (copy, path, from) in [
        ("../x", "a.rs", None),
        ("nope", "a.rs", None),
        ("", "a.rs", None),
        ("alpha", "../x", None),
        ("alpha", "", None),
        ("alpha", ".git/config", None),
        ("alpha", "a.rs", Some("../x")),
        ("alpha", "linked.rs", None),
    ] {
        assert_eq!(
            refusal(w.get(&diff(id, copy, path, from)).await),
            (400, "invalid_path".into()),
            "{copy} {path} {from:?}"
        );
    }
    let twice = format!("{}&copy=alpha", diff(id, "alpha", "a.rs", None));
    assert_eq!(refusal(w.get(&twice).await).0, 400);
}

#[tokio::test]
async fn a_link_or_a_submodule_at_the_base_is_refused() {
    let (w, _, id, dir) = git_world(&[("a.rs", b"a\n")]).await;
    symlink("a.rs", dir.join("l")).unwrap_or_else(|e| panic!("no link: {e}"));
    let head = w.git_in(&dir, &["rev-parse", "HEAD"]);
    w.git_in(&dir, &["add", "l"]);
    let entry = format!("160000,{head},sub");
    w.git_in(&dir, &["update-index", "--add", "--cacheinfo", &entry]);
    w.git_in(&dir, &["commit", "-q", "-m", "a link and a submodule"]);
    std::fs::remove_file(dir.join("l")).unwrap_or_else(|e| panic!("not removed: {e}"));
    for path in ["l", "sub"] {
        assert_eq!(
            refusal(w.get(&diff(id, "alpha", path, None)).await),
            (400, "invalid_path".into()),
            "{path}"
        );
    }
}

#[tokio::test]
async fn a_copy_without_source_control_has_no_diff() {
    let (w, _, id, dir) = world().await;
    write_bytes(&dir, "a.rs", b"a\n");
    assert_eq!(
        refusal(w.get(&diff(id, "work", "a.rs", None)).await),
        (400, "invalid_path".into())
    );
}

#[tokio::test]
async fn a_base_that_names_nothing_is_read_from_head() {
    // The repository's default branch is `main`, which names nothing here: its branch is
    // `dev`.
    let env = FixedEnv::new(vec![("TOKEN", V.to_owned())]);
    let w = World::with_env(env).await;
    let dir = w.folder("alpha");
    write_bytes(&dir, "a.rs", b"a\n");
    w.git_in(&dir, &["init", "-q", "-b", "dev"]);
    w.git_in(&dir, &["add", "-A"]);
    w.git_in(&dir, &["commit", "-q", "-m", "first"]);
    let agent = w.agent(&dir, true).await;
    write_bytes(&dir, "a.rs", b"b\n");
    let d = diff_answer(w.get(&diff(agent.id, "alpha", "a.rs", None)).await);
    assert_eq!((d.base, d.original), (Some("main".into()), text("a\n")));
}

#[tokio::test]
async fn each_copy_of_a_set_is_diffed_against_its_own_base() {
    let env = FixedEnv::new(vec![("TOKEN", V.to_owned())]);
    let w = World::with_env(env).await;
    let unit = w.folder("unit");
    let mut copies = Vec::new();
    for (ord, name) in ["alpha", "beta"].into_iter().enumerate() {
        let dir = mkdir(&unit, name);
        write_bytes(&dir, "a.rs", format!("{name}\n").as_bytes());
        w.commit_all(&dir);
        let base = format!("base-{name}");
        w.git_in(&dir, &["branch", &base]);
        write_bytes(&dir, "a.rs", b"changed\n");
        w.git_in(&dir, &["commit", "-q", "-am", "changed"]);
        write_bytes(&dir, "a.rs", b"changed again\n");
        let repo = w.repo(&dir, true).await;
        copies.push((repo, name, base, ord));
    }
    let set = |(repo, name, base, ord): &(Repo, &str, String, usize)| NewCopy {
        id: WorkingCopyId::new(),
        repo_id: repo.id,
        name: (*name).into(),
        path: Some(unit.join(name)),
        branch: "agent/mercury-1a2b3c4d".into(),
        base: base.clone(),
        git_entry: None,
        ord: i64::try_from(*ord).unwrap_or_default(),
        from_sandbox: false,
        start_commit: None,
        settings_hash: None,
        review_baseline: None,
    };
    let agent = Agent {
        has_set: true,
        work_session_id: Some(WorkSessionId::new()),
        worktree_path: unit.clone(),
        ..agent_row(&copies[0].0, None)
    };
    let rows: Vec<NewCopy> = copies.iter().map(set).collect();
    w.store
        .insert_agent_with_copies(&agent, None, &rows, &[])
        .await
        .unwrap_or_else(|e| panic!("the agent was not stored: {e:?}"));
    for (name, original) in [("alpha", "alpha\n"), ("beta", "beta\n")] {
        let d = diff_answer(w.get(&diff(agent.id, name, "a.rs", None)).await);
        assert_eq!(
            (d.base, d.original, d.modified),
            (
                Some(format!("base-{name}")),
                text(original),
                text("changed again\n")
            ),
            "{name}"
        );
    }
}

#[tokio::test]
async fn a_binary_diff_resolves_nothing() {
    let (w, env, id, dir) = git_world(&[("a.bin", b"a\0")]).await;
    write_bytes(&dir, "a.bin", b"b\0");
    let d = diff_answer(w.get(&diff(id, "alpha", "a.bin", None)).await);
    assert_eq!(
        (d.original, d.modified),
        (DiffSide::Binary { size: 2 }, DiffSide::Binary { size: 2 })
    );
    assert_eq!(env.reads(), 0);
}
