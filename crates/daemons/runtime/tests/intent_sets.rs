//! An intent's set: its agent works in a working copy of each repository the intent names,
//! and of META, on one branch the unit keeps from its first start; a second start reuses,
//! makes again or adopts what the unit has, and a start that fails takes back only what it
//! made. Git runs only in the test's own repositories: the daemon's through
//! `common::sets::daemon_git` (`SetFx::new`), the test's own through `common::scratch_git`.

mod common;

use std::path::{Path, PathBuf};

use axum::http::StatusCode;
use chrono::Utc;
use helmsmith_protocol::agent::{Agent, AgentCopy, Isolation, Repo};
use helmsmith_protocol::ids::{IntentId, RepoId};
use helmsmith_protocol::intent::{CreateIntentRequest, IntentState, Phase, SeedInput};
use helmsmith_runtime::agents::rows::agents::AgentRows;
use helmsmith_runtime::agents::rows::working_copies::WorkingCopyRows;
use helmsmith_runtime::copy_settings::LOCAL_SETTINGS;
use helmsmith_runtime::intents::rows::intents::IntentRows;
use helmsmith_runtime::paths::UnitKey;

use common::logs::logs;
use common::sets::{ignore_local_settings, write_file, ReadOnly, SetFx};
use common::{agent_row, scratch_git};

/// The names of `copies`, in order.
fn names(copies: &[AgentCopy]) -> Vec<&str> {
    copies.iter().map(|copy| copy.name.as_str()).collect()
}

/// The world of each test: `shop-web`, `shop-api` and `shop-meta` (the runtime's META), and
/// the intent `id`, slug `fix-login`, on `shop-web` naming `shop-api`, `Complete`; `place` is
/// where its copy of `shop-api` goes.
struct World {
    fx: SetFx,
    web: Repo,
    api: Repo,
    meta: Repo,
    id: IntentId,
    place: PathBuf,
}

async fn world() -> World {
    world_in(SetFx::new().await).await
}

/// [`world`] in `fx`.
async fn world_in(fx: SetFx) -> World {
    let web = fx.repo("shop-web").await;
    let api = fx.repo("shop-api").await;
    let meta = fx.repo("shop-meta").await;
    fx.set_meta(&meta).await;
    let id = complete_intent(&fx, &web, vec![api.id]).await;
    let place = fx
        .paths
        .unit_worktree_dir(&UnitKey::Intent(id))
        .join("shop-api");
    World {
        fx,
        web,
        api,
        meta,
        id,
        place,
    }
}

/// An intent on `primary` naming `more`, made as a person makes one, then given the slug
/// `fix-login` and moved to `Complete` as polish and review would.
async fn complete_intent(fx: &SetFx, primary: &Repo, more: Vec<RepoId>) -> IntentId {
    let made = fx
        .intents
        .create(CreateIntentRequest {
            kind: None,
            repo_id: Some(primary.id),
            seed: SeedInput::Text("fix the login".into()),
            more_repo_ids: more,
            references: vec![],
        })
        .await
        .unwrap_or_else(|e| panic!("the intent was not made: {e:?}"));
    let mut intent = fx
        .store
        .get_intent(made.id)
        .await
        .unwrap_or_else(|e| panic!("the intent could not be read: {e:?}"))
        .unwrap_or_else(|| panic!("no intent"));
    intent.slug = "fix-login".into();
    intent.phase = Phase::Review;
    intent.state = IntentState::Complete;
    fx.store
        .save_intent(&intent)
        .await
        .unwrap_or_else(|e| panic!("the intent was not saved: {e:?}"));
    intent.id
}

/// The intent's branch with the suffix: six hex of its id.
fn suffixed(id: IntentId) -> String {
    format!("intent/fix-login-{}", &id.0.simple().to_string()[..6])
}

/// The subject of the last commit in `copy`.
fn last_subject(copy: &Path) -> String {
    scratch_git(copy, &["log", "-1", "--format=%s"])
        .trim()
        .to_owned()
}

/// The log's line for `id`'s failed start holds its code, and no line of `id` names a
/// repository of the set.
fn logged_by_its_code(id: IntentId, code: &str) {
    let id = id.to_string();
    let failed = logs().lines_with(&[&id, "could not start the intent's agent"]);
    assert_eq!(failed.len(), 1, "{failed:?}");
    assert!(
        failed[0].contains(&format!(
            "could not start the intent's agent: refused: {code}"
        )),
        "{failed:?}"
    );
    let named = logs().lines_with(&[&id, "shop-"]);
    assert!(named.is_empty(), "{named:?}");
}

/// `place` as git takes it on a command line.
fn arg(place: &Path) -> &str {
    place
        .to_str()
        .unwrap_or_else(|| panic!("the scratch folder's path is not UTF-8"))
}

#[tokio::test]
async fn an_intent_s_first_start_makes_its_set_in_the_layout() {
    let World { fx, web, id, .. } = world().await;

    let i = fx.intents.start(id).await.unwrap();

    let agent = fx
        .store
        .get_agent(i.agent_id.unwrap())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        agent.worktree_path,
        fx.paths.unit_worktree_dir(&UnitKey::Intent(id))
    );
    assert_eq!(
        names(&agent.working_copies),
        ["shop-web", "shop-api", "shop-meta"]
    );
    assert_eq!(
        (agent.repo_id, agent.branch.as_deref()),
        (web.id, Some("intent/fix-login"))
    );
    assert!(agent.has_set);
    for copy in agent.copy_folders() {
        assert_eq!(fx.branch_of(&copy), "intent/fix-login");
    }
    let append = fx
        .store
        .agent_system_prompt_append(agent.id)
        .await
        .unwrap()
        .unwrap();
    assert!(
        append.contains("shop-api (branch intent/fix-login, from main)"),
        "{append}"
    );
}

#[tokio::test]
async fn the_unit_branch_is_stored_at_the_first_start_and_kept() {
    let World { fx, api, id, .. } = world().await;
    let first = fx.start(id).await;
    assert_eq!(
        fx.store.intent_work_branch(id).await.unwrap().as_deref(),
        Some("intent/fix-login")
    );
    fx.as_after_a_failed_start(id, &first).await;
    let docs = fx.repo("shop-docs").await;
    let mut i = fx.store.get_intent(id).await.unwrap().unwrap();
    i.slug = "speed-up-login".into();
    i.more_repo_ids = vec![api.id, docs.id];
    fx.store.save_intent(&i).await.unwrap();

    let second = fx.start(id).await;

    assert_eq!(second.branch.as_deref(), Some("intent/fix-login"));
    assert_eq!(
        fx.branch_of(&second.worktree_path.join("shop-docs")),
        "intent/fix-login"
    );
}

#[tokio::test]
async fn a_branch_in_any_repository_of_the_set_takes_the_suffix() {
    let World { fx, api, id, .. } = world().await;
    scratch_git(&api.path, &["branch", "intent/fix-login"]);

    let agent = fx.start(id).await;

    let suffixed = suffixed(id);
    assert_eq!(agent.branch.as_deref(), Some(suffixed.as_str()));
    for copy in agent.copy_folders() {
        assert_eq!(fx.branch_of(&copy), suffixed);
    }
}

#[tokio::test]
async fn a_closed_container_agent_s_branch_takes_the_suffix() {
    let World { fx, api, id, .. } = world().await;
    // shop-api has no such branch: only a closed container agent's row holds the name.
    let old = Agent {
        isolation: Isolation::Container,
        branch: Some("intent/fix-login".into()),
        ..agent_row(&api, None)
    };
    fx.store.insert_agent(&old).await.unwrap();
    fx.store.close_agent(old.id, Utc::now()).await.unwrap();

    let agent = fx.start(id).await;

    assert_eq!(agent.branch, Some(suffixed(id)));
}

#[tokio::test]
async fn both_names_taken_is_branch_exists() {
    let World {
        fx, web, api, id, ..
    } = world().await;
    let suffixed = suffixed(id);
    scratch_git(&web.path, &["branch", "intent/fix-login"]);
    scratch_git(&api.path, &["branch", &suffixed]);

    let e = fx.intents.start(id).await.unwrap_err();

    assert_eq!(e.status_and_code(), (StatusCode::CONFLICT, "branch_exists"));
    assert_eq!(
        e.to_string(),
        format!("shop-api cannot be set up: its branch {suffixed} is already there for other work. Make a new intent to work on another branch.")
    );
    assert!(!fx.paths.unit_dir(&UnitKey::Intent(id)).exists());
    assert_eq!(fx.store.intent_work_branch(id).await.unwrap(), None);
}

#[tokio::test]
async fn an_unusable_repository_refuses_the_start_before_anything_is_made() {
    let World { fx, api, id, .. } = world().await;
    std::fs::rename(&api.path, fx.tmp.path().join("moved")).unwrap();

    let e = fx.intents.send(id).await.unwrap_err();

    assert_eq!(
        e.status_and_code(),
        (StatusCode::CONFLICT, "repository_unusable")
    );
    let i = fx.store.get_intent(id).await.unwrap().unwrap();
    assert_eq!(
        i.last_start_error.as_deref(),
        Some("shop-api cannot be used for this intent: its folder is gone.")
    );
    assert!(!fx.paths.unit_dir(&UnitKey::Intent(id)).exists());
    assert_eq!(fx.store.intent_work_branch(id).await.unwrap(), None);
}

#[tokio::test]
async fn meta_whose_folder_is_gone_is_left_out() {
    let World { fx, meta, id, .. } = world().await;
    std::fs::rename(&meta.path, fx.tmp.path().join("moved")).unwrap();

    let agent = fx.start(id).await;

    assert_eq!(names(&agent.working_copies), ["shop-web", "shop-api"]);
    let append = fx
        .store
        .agent_system_prompt_append(agent.id)
        .await
        .unwrap()
        .unwrap();
    assert!(!append.contains("META"), "{append}");
}

#[tokio::test]
async fn meta_named_among_the_other_repositories_is_stored_and_in_the_set_once() {
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    let api = fx.repo("shop-api").await;
    let meta = fx.repo("shop-meta").await;
    fx.set_meta(&meta).await;

    let id = complete_intent(&fx, &web, vec![meta.id, api.id]).await;
    let agent = fx.start(id).await;

    let stored = fx.store.get_intent(id).await.unwrap().unwrap();
    assert_eq!(stored.more_repo_ids, [meta.id, api.id]);
    assert_eq!(
        names(&agent.working_copies),
        ["shop-web", "shop-meta", "shop-api"]
    );
}

#[tokio::test]
async fn a_second_start_reuses_a_copy_as_it_is() {
    let World { fx, id, .. } = world().await;
    let first = fx.start(id).await;
    fx.as_after_a_failed_start(id, &first).await;
    scratch_git(
        &first.worktree_path.join("shop-api"),
        &["checkout", "--detach"],
    );

    let second = fx.start(id).await;

    assert_eq!(second.worktree_path, first.worktree_path);
    assert_eq!(
        scratch_git(
            &second.worktree_path.join("shop-api"),
            &["branch", "--show-current"]
        ),
        ""
    );
    assert_eq!(
        fx.store
            .copies_of_unit(UnitKey::Intent(id))
            .await
            .unwrap()
            .len(),
        3
    );
}

#[tokio::test]
async fn a_copy_whose_folder_is_gone_is_made_again_on_its_branch() {
    let World {
        fx, api, id, place, ..
    } = world().await;
    let first = fx.start(id).await;
    scratch_git(&place, &["commit", "-q", "--allow-empty", "-m", "work"]);
    fx.as_after_a_failed_start(id, &first).await;
    scratch_git(&api.path, &["worktree", "remove", "--force", arg(&place)]);

    let second = fx.start(id).await;

    assert_eq!(last_subject(&place), "work");
    assert_eq!(fx.branch_of(&place), "intent/fix-login");
    let rows = fx.store.copies_of_unit(UnitKey::Intent(id)).await.unwrap();
    assert_eq!(
        rows.iter()
            .filter(|r| r.repo_id == api.id && r.removed_at.is_some())
            .count(),
        1
    );
    assert_eq!(
        fx.live_row(id, api.id).await.path.as_deref(),
        Some(place.as_path())
    );
    assert!(second.has_set);
}

#[tokio::test]
async fn a_copy_deleted_from_disk_is_made_again_and_only_its_registration_is_removed() {
    let World {
        fx, api, id, place, ..
    } = world().await;
    let first = fx.start(id).await;
    scratch_git(&place, &["commit", "-q", "--allow-empty", "-m", "work"]);
    fx.as_after_a_failed_start(id, &first).await;
    // Another worktree of shop-api whose folder is missing too (on a volume not mounted,
    // say): its registration is the user's, and stays.
    let elsewhere = fx.tmp.path().join("elsewhere");
    scratch_git(
        &api.path,
        &["worktree", "add", "-q", "-b", "other", arg(&elsewhere)],
    );
    std::fs::remove_dir_all(&elsewhere).unwrap(); // the test's own scratch worktree
    std::fs::remove_dir_all(&place).unwrap(); // the test's own scratch copy, git not told

    fx.start(id).await;

    assert_eq!(last_subject(&place), "work");
    assert_eq!(fx.branch_of(&place), "intent/fix-login");
    let listed = scratch_git(&api.path, &["worktree", "list", "--porcelain"]);
    assert!(listed.contains("elsewhere"), "{listed}");
    assert_eq!(listed.matches("worktree ").count(), 3, "{listed}");
}

#[tokio::test]
async fn a_worktree_left_at_the_place_on_the_branch_is_adopted() {
    let World {
        fx, api, id, place, ..
    } = world().await;
    // A start cut short: the branch stored, a worktree of shop-api at its place on that
    // branch, no row.
    fx.store
        .fix_intent_work_branch(id, "intent/fix-login")
        .await
        .unwrap();
    scratch_git(
        &api.path,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "intent/fix-login",
            arg(&place),
        ],
    );

    let agent = fx.start(id).await;

    let row = fx.live_row(id, api.id).await;
    assert_eq!(row.path.as_deref(), Some(place.as_path()));
    assert!(row.git_entry.is_some());
    assert_eq!(
        names(&agent.working_copies),
        ["shop-web", "shop-api", "shop-meta"]
    );
}

#[tokio::test]
async fn a_folder_in_the_way_is_refused_with_the_place() {
    let World {
        fx, web, id, place, ..
    } = world().await;
    std::fs::create_dir_all(place.join("src")).unwrap();

    let e = fx.intents.start(id).await.unwrap_err();

    let sentence = e.to_string();
    assert_eq!(
        sentence,
        format!("shop-api cannot be set up: worktrees/intent-{id}/worktree/shop-api is in the way. Move or delete that folder, then start again.")
    );
    assert!(!sentence.contains(&fx.tmp.path().display().to_string()));
    assert_eq!(
        e.status_and_code(),
        (StatusCode::CONFLICT, "worktree_exists")
    );
    assert!(
        !place.with_file_name("shop-web").exists(),
        "refused before anything is made"
    );
    assert_eq!(
        scratch_git(&web.path, &["branch", "--list", "intent/*"]),
        ""
    );
}

#[tokio::test]
async fn a_worktree_on_another_branch_is_refused() {
    let World {
        fx, api, id, place, ..
    } = world().await;
    scratch_git(
        &api.path,
        &["worktree", "add", "-q", "-b", "other", arg(&place)],
    );

    let e = fx.intents.start(id).await.unwrap_err();

    assert_eq!(
        e.status_and_code(),
        (StatusCode::CONFLICT, "worktree_exists")
    );
    assert_eq!(fx.branch_of(&place), "other");
}

#[tokio::test]
async fn a_failed_second_start_never_takes_back_a_reused_or_adopted_copy() {
    // The first start made shop-web, shop-api and shop-meta. Then more_repo_ids becomes
    // [api, docs, tools, extra]: docs has a worktree left at its place on the unit's branch
    // (adopted), tools has nothing there (made), and extra's default branch is renamed by the
    // test, so git cannot make its copy after tools' is made.
    let World { fx, api, id, .. } = world().await;
    let first = fx.start(id).await;
    fx.as_after_a_failed_start(id, &first).await;
    let (docs, tools, extra) = (
        fx.repo("shop-docs").await,
        fx.repo("shop-tools").await,
        fx.repo("shop-extra").await,
    );
    let docs_place = first.worktree_path.join("shop-docs");
    scratch_git(
        &docs.path,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "intent/fix-login",
            arg(&docs_place),
        ],
    );
    scratch_git(&extra.path, &["branch", "-m", "main", "trunk"]);
    let mut i = fx.store.get_intent(id).await.unwrap().unwrap();
    i.more_repo_ids = vec![api.id, docs.id, tools.id, extra.id];
    fx.store.save_intent(&i).await.unwrap();
    let rows_before = fx.store.copies_of_unit(UnitKey::Intent(id)).await.unwrap();

    let e = fx.intents.start(id).await.unwrap_err();

    assert_eq!(
        e.status_and_code(),
        (StatusCode::INTERNAL_SERVER_ERROR, "git_error")
    );
    assert_eq!(
        e.to_string(),
        "shop-extra cannot be set up: git could not make its working copy."
    );
    for kept in ["shop-web", "shop-api", "shop-meta", "shop-docs"] {
        assert!(
            first.worktree_path.join(kept).join(".git").exists(),
            "{kept} stays"
        );
    }
    assert!(!first.worktree_path.join("shop-tools").exists());
    assert_eq!(
        scratch_git(&tools.path, &["branch", "--list", "intent/*"]),
        ""
    );
    assert_eq!(
        fx.store.copies_of_unit(UnitKey::Intent(id)).await.unwrap(),
        rows_before
    );
}

#[tokio::test]
async fn a_copy_made_again_on_its_branch_and_taken_back_keeps_the_branch() {
    // shop-api's copy is made again on the unit's branch, which holds the agent's work; then
    // git cannot make shop-extra's copy, so shop-api's is taken back: its folder, never the
    // branch it was made on.
    let World {
        fx, api, id, place, ..
    } = world().await;
    let first = fx.start(id).await;
    scratch_git(&place, &["commit", "-q", "--allow-empty", "-m", "work"]);
    fx.as_after_a_failed_start(id, &first).await;
    scratch_git(&api.path, &["worktree", "remove", "--force", arg(&place)]);
    let extra = fx.repo("shop-extra").await;
    scratch_git(&extra.path, &["branch", "-m", "main", "trunk"]);
    let mut i = fx.store.get_intent(id).await.unwrap().unwrap();
    i.more_repo_ids = vec![api.id, extra.id];
    fx.store.save_intent(&i).await.unwrap();

    let e = fx.intents.start(id).await.unwrap_err();

    assert_eq!(
        e.status_and_code(),
        (StatusCode::INTERNAL_SERVER_ERROR, "git_error")
    );
    assert_eq!(
        e.to_string(),
        "shop-extra cannot be set up: git could not make its working copy."
    );
    assert!(!place.exists(), "the copy made again is taken back");
    assert_eq!(
        scratch_git(&api.path, &["branch", "--list", "intent/fix-login"]).trim(),
        "intent/fix-login",
        "the branch it was made on stays"
    );
    assert_eq!(
        scratch_git(&api.path, &["log", "-1", "--format=%s", "intent/fix-login"]).trim(),
        "work",
        "its branch stays, with the agent's work"
    );
}

#[tokio::test]
async fn a_failed_add_leaves_no_branch_and_the_next_start_uses_the_stored_one() {
    // git makes the primary's branch, then cannot register its copy: shop-web's
    // `.git/worktrees` may not be written (`ReadOnly` puts its mode back when dropped). The
    // intent has no base, so the primary's failure is the set's sentence.
    let World { fx, web, id, .. } = world().await;
    let registry = web.path.join(".git/worktrees");
    std::fs::create_dir_all(&registry).unwrap();
    let read_only = ReadOnly::new(registry);

    let e = fx.intents.start(id).await.unwrap_err();

    assert_eq!(
        e.status_and_code(),
        (StatusCode::INTERNAL_SERVER_ERROR, "git_error")
    );
    assert_eq!(
        e.to_string(),
        "shop-web cannot be set up: git could not make its working copy."
    );
    assert_eq!(
        scratch_git(&web.path, &["branch", "--list", "intent/*"]),
        "",
        "the add's branch is deleted"
    );
    assert_eq!(
        fx.store.intent_work_branch(id).await.unwrap().as_deref(),
        Some("intent/fix-login")
    );
    drop(read_only);
    let agent = fx.start(id).await;
    assert_eq!(agent.branch.as_deref(), Some("intent/fix-login"));
    for copy in agent.copy_folders() {
        assert_eq!(fx.branch_of(&copy), "intent/fix-login");
    }
}

#[tokio::test]
async fn a_file_beside_the_copies_keeps_the_unit_folder() {
    let World {
        fx, web, api, id, ..
    } = world().await;
    let worktree = fx.paths.unit_worktree_dir(&UnitKey::Intent(id));
    std::fs::create_dir_all(&worktree).unwrap();
    std::fs::write(worktree.join("notes.txt"), "the agent's").unwrap();
    // git cannot make shop-api's copy.
    scratch_git(&api.path, &["branch", "-m", "main", "trunk"]);

    let e = fx.intents.start(id).await.unwrap_err();

    assert_eq!(
        e.status_and_code(),
        (StatusCode::INTERNAL_SERVER_ERROR, "git_error")
    );
    assert_eq!(
        e.to_string(),
        "shop-api cannot be set up: git could not make its working copy."
    );
    assert!(worktree.join("notes.txt").exists());
    assert!(
        !worktree.join("shop-web").exists(),
        "shop-web, made first, is taken back"
    );
    assert_eq!(
        scratch_git(&web.path, &["branch", "--list", "intent/*"]),
        ""
    );
}

#[tokio::test]
async fn a_copy_left_outside_the_set_stays_with_its_unit() {
    let World { fx, id, .. } = world().await;
    let first = fx.start(id).await;
    fx.as_after_a_failed_start(id, &first).await;
    let mut i = fx.store.get_intent(id).await.unwrap().unwrap();
    i.more_repo_ids = Vec::new();
    fx.store.save_intent(&i).await.unwrap();

    let second = fx.start(id).await;

    // On the wire in the set's order; in the brief the members first, then the copy outside.
    assert_eq!(
        names(&second.working_copies),
        ["shop-web", "shop-api", "shop-meta"]
    );
    let append = fx
        .store
        .agent_system_prompt_append(second.id)
        .await
        .unwrap()
        .unwrap();
    assert!(
        append.contains("shop-web (branch intent/fix-login, from main), shop-meta (branch intent/fix-login, from main), shop-api (branch intent/fix-login, from main)."),
        "{append}"
    );
}

#[tokio::test]
async fn a_sandboxed_folder_agent_holding_another_repository_is_named_in_the_refusal() {
    let World {
        fx, web, api, id, ..
    } = world().await;
    // An open agent in a sandbox works in shop-api's folder, which holds its git folder.
    let _boxed = fx.sandboxed_folder_agent_in(&api.path).await;
    let _logs = logs();

    let e = fx.intents.start(id).await.unwrap_err();

    assert_eq!(
        e.status_and_code(),
        (StatusCode::CONFLICT, "sandbox_folder_refused")
    );
    assert_eq!(
        e.to_string(),
        "shop-api: An agent in a sandbox works in a folder that holds, or lies inside, a folder this repository's git runs from (its git folder, its hooks folder or its own folder). Close that agent before making an agent here."
    );
    // The name goes to the caller and the start error only; the log keeps the code.
    logged_by_its_code(id, "sandbox_folder_refused");
    assert!(!fx.paths.unit_dir(&UnitKey::Intent(id)).exists());
    assert_eq!(
        scratch_git(&web.path, &["branch", "--list", "intent/*"]),
        ""
    );
}

#[tokio::test]
async fn a_sandboxed_folder_agent_holding_the_primary_keeps_its_sentence() {
    let World { fx, web, id, .. } = world().await;
    let _boxed = fx.sandboxed_folder_agent_in(&web.path).await;

    let e = fx.intents.start(id).await.unwrap_err();

    assert_eq!(
        e.status_and_code(),
        (StatusCode::CONFLICT, "sandbox_folder_refused")
    );
    assert_eq!(
        e.to_string(),
        "An agent in a sandbox works in a folder that holds, or lies inside, a folder this repository's git runs from (its git folder, its hooks folder or its own folder). Close that agent before making an agent here."
    );
    assert!(!fx.paths.unit_dir(&UnitKey::Intent(id)).exists());
}

#[tokio::test]
async fn a_sandboxed_folder_agent_s_refusal_of_another_repository_names_it() {
    let World {
        fx, web, api, id, ..
    } = world().await;
    let elsewhere = fx.tmp.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    let _boxed = fx.sandboxed_folder_agent_in(&elsewhere).await;
    // shop-api's `.git` now names a git folder that is not there: it cannot be checked against
    // that agent.
    std::fs::rename(api.path.join(".git"), fx.tmp.path().join("shop-api.git")).unwrap();
    std::fs::write(
        api.path.join(".git"),
        format!("gitdir: {}\n", fx.tmp.path().join("nowhere").display()),
    )
    .unwrap();
    let _logs = logs();

    let e = fx.intents.start(id).await.unwrap_err();

    assert_eq!(
        e.status_and_code(),
        (StatusCode::CONFLICT, "sandbox_folder_refused")
    );
    assert_eq!(
        e.to_string(),
        "shop-api: A repository registered with source control could not be read. Check that its folder is there, or turn its source control off."
    );
    logged_by_its_code(id, "sandbox_folder_refused");
    assert!(!fx.paths.unit_dir(&UnitKey::Intent(id)).exists());
    assert_eq!(
        scratch_git(&web.path, &["branch", "--list", "intent/*"]),
        ""
    );
}

/// The log's lines that leave the repository `id` out of a set for `class`.
fn left_out_lines(id: impl ToString, class: &str) -> Vec<String> {
    logs().lines_with(&[&id.to_string(), class, "left out"])
}

/// The system append `agent` was saved with.
async fn append_of(fx: &SetFx, agent: &Agent) -> String {
    fx.store
        .agent_system_prompt_append(agent.id)
        .await
        .unwrap_or_else(|e| panic!("the append was not read: {e:?}"))
        .unwrap_or_else(|| panic!("the agent has no append"))
}

/// META, added to the set by the planner, cannot join it: the start goes on without it, the
/// brief does not name it, and one line leaves it out by its id and `class`, never its folder.
async fn meta_left_out(fx: &SetFx, id: IntentId, meta: &Repo, class: &str) {
    let agent = fx.start(id).await;

    assert_eq!(names(&agent.working_copies), ["shop-web", "shop-api"]);
    let append = append_of(fx, &agent).await;
    for left in ["shop-meta", "META"] {
        assert!(!append.contains(left), "{append}");
    }
    let lines = left_out_lines(meta.id, class);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains(&id.to_string()), "{lines:?}");
    assert!(
        !lines[0].contains(&*meta.path.to_string_lossy()),
        "{lines:?}"
    );
    assert_eq!(
        scratch_git(&meta.path, &["branch", "--list", "intent/*"]),
        ""
    );
}

#[tokio::test]
async fn an_added_meta_a_sandboxed_folder_agent_holds_is_left_out() {
    let _logs = logs();
    let World { fx, meta, id, .. } = world().await;
    // An open agent in a sandbox works in shop-meta's own folder.
    let _boxed = fx.sandboxed_folder_agent_in(&meta.path).await;

    meta_left_out(&fx, id, &meta, "folder_agent").await;
}

#[tokio::test]
async fn an_added_meta_with_no_commit_is_left_out() {
    let _logs = logs();
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    let api = fx.repo("shop-api").await;
    let meta = fx.repo_with_no_commit("shop-meta").await;
    fx.set_meta(&meta).await;
    let id = complete_intent(&fx, &web, vec![api.id]).await;

    meta_left_out(&fx, id, &meta, "no_commit").await;
}

#[tokio::test]
async fn a_named_meta_a_sandboxed_folder_agent_holds_refuses_naming_it() {
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    let meta = fx.repo("shop-meta").await;
    fx.set_meta(&meta).await;
    let id = complete_intent(&fx, &web, vec![meta.id]).await;
    let _boxed = fx.sandboxed_folder_agent_in(&meta.path).await;

    let e = fx.intents.start(id).await.unwrap_err();

    assert_eq!(
        e.status_and_code(),
        (StatusCode::CONFLICT, "sandbox_folder_refused")
    );
    assert!(e.to_string().starts_with("shop-meta: "), "{e}");
    assert!(!fx.paths.unit_dir(&UnitKey::Intent(id)).exists());
}

#[tokio::test]
async fn a_named_meta_with_no_commit_refuses_naming_it() {
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    let meta = fx.repo_with_no_commit("shop-meta").await;
    fx.set_meta(&meta).await;
    let id = complete_intent(&fx, &web, vec![meta.id]).await;

    let e = fx.intents.start(id).await.unwrap_err();

    assert_eq!(
        e.status_and_code(),
        (StatusCode::INTERNAL_SERVER_ERROR, "git_error")
    );
    assert_eq!(
        e.to_string(),
        "shop-meta cannot be set up: git could not make its working copy."
    );
    assert!(!fx
        .paths
        .unit_worktree_dir(&UnitKey::Intent(id))
        .join("shop-web")
        .exists());
}

#[tokio::test]
async fn a_meta_left_out_at_one_start_joins_at_the_next_once_usable() {
    let World { fx, meta, id, .. } = world().await;
    let boxed = fx.sandboxed_folder_agent_in(&meta.path).await;
    let first = fx.start(id).await;
    assert_eq!(names(&first.working_copies), ["shop-web", "shop-api"]);
    fx.as_after_a_failed_start(id, &first).await;
    fx.store.close_agent(boxed.id, Utc::now()).await.unwrap();

    let second = fx.start(id).await;

    assert_eq!(
        names(&second.working_copies),
        ["shop-web", "shop-api", "shop-meta"]
    );
    assert_eq!(
        fx.branch_of(&second.worktree_path.join("shop-meta")),
        "intent/fix-login"
    );
    let append = append_of(&fx, &second).await;
    assert!(
        append.contains("`shop-meta` is this runtime's META repository"),
        "{append}"
    );
}

#[tokio::test]
async fn a_live_meta_copy_left_out_is_kept_and_not_named_in_the_brief() {
    let World { fx, meta, id, .. } = world().await;
    let first = fx.start(id).await;
    fx.as_after_a_failed_start(id, &first).await;
    // shop-api is no longer named: its copy stays outside the set, as any other.
    let mut i = fx.store.get_intent(id).await.unwrap().unwrap();
    i.more_repo_ids = Vec::new();
    fx.store.save_intent(&i).await.unwrap();
    let _boxed = fx.sandboxed_folder_agent_in(&meta.path).await;

    let second = fx.start(id).await;

    // Both kept as they are, live copies of the unit; META's never named to the agent.
    assert!(second.worktree_path.join("shop-meta/.git").exists());
    assert_eq!(
        names(&second.working_copies),
        ["shop-web", "shop-api", "shop-meta"]
    );
    let append = append_of(&fx, &second).await;
    assert!(!append.contains("shop-meta"), "{append}");
    assert!(
        append.contains(
            "shop-web (branch intent/fix-login, from main), shop-api (branch intent/fix-login, from main)."
        ),
        "{append}"
    );
}

#[tokio::test]
async fn a_live_meta_copy_whose_row_cannot_be_read_is_kept_and_not_named_in_the_brief() {
    let _logs = logs();
    let World { fx, meta, id, .. } = world_in(SetFx::on_disk().await).await;
    let first = fx.start(id).await;
    fx.as_after_a_failed_start(id, &first).await;
    // shop-api is no longer named: its copy stays outside the set, as any other.
    let mut i = fx.store.get_intent(id).await.unwrap().unwrap();
    i.more_repo_ids = Vec::new();
    fx.store.save_intent(&i).await.unwrap();
    // The stored META setting still names shop-meta, whose row a later build has written.
    fx.write_repo_unreadable(meta.id).await;

    let second = fx.start(id).await;

    // Both kept as they are, live copies of the unit; META's never named to the agent.
    assert!(second.worktree_path.join("shop-meta/.git").exists());
    assert_eq!(
        names(&second.working_copies),
        ["shop-web", "shop-api", "shop-meta"]
    );
    let append = append_of(&fx, &second).await;
    for left in ["shop-meta", "META"] {
        assert!(!append.contains(left), "{append}");
    }
    assert!(
        append.contains(
            "shop-web (branch intent/fix-login, from main), shop-api (branch intent/fix-login, from main)."
        ),
        "{append}"
    );
    // Left out once, by its id and a class, with the intent's id.
    let lines = logs().lines_with(&[&meta.id.to_string(), "META repository is left out"]);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains(&id.to_string()), "{lines:?}");
    assert!(lines[0].contains("unreadable"), "{lines:?}");
}

#[tokio::test]
async fn a_named_meta_whose_row_cannot_be_read_refuses_by_its_code() {
    let fx = SetFx::on_disk().await;
    let web = fx.repo("shop-web").await;
    let meta = fx.repo("shop-meta").await;
    fx.set_meta(&meta).await;
    let id = complete_intent(&fx, &web, vec![meta.id]).await;
    fx.write_repo_unreadable(meta.id).await;

    let e = fx.intents.start(id).await.unwrap_err();

    assert_eq!(
        e.status_and_code(),
        (StatusCode::INTERNAL_SERVER_ERROR, "store_error")
    );
    assert_eq!(
        e.to_string(),
        "corrupt stored value: a repository this intent names cannot be read"
    );
    assert!(!fx.paths.unit_dir(&UnitKey::Intent(id)).exists());
    assert!(fx.store.list_agents(true).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_copy_made_again_on_a_branch_checked_out_elsewhere_says_so() {
    let World {
        fx, api, id, place, ..
    } = world().await;
    let first = fx.start(id).await;
    fx.as_after_a_failed_start(id, &first).await;
    scratch_git(&api.path, &["worktree", "remove", "--force", arg(&place)]);
    // The person looks at the agent's work in their own checkout.
    scratch_git(&api.path, &["checkout", "-q", "intent/fix-login"]);

    let e = fx.intents.start(id).await.unwrap_err();

    assert_eq!(e.status_and_code(), (StatusCode::CONFLICT, "branch_exists"));
    assert_eq!(
        e.to_string(),
        "shop-api cannot be set up: its branch intent/fix-login is checked out in another working copy. Switch that copy to another branch, then start again."
    );
    assert_eq!(fx.branch_of(&api.path), "intent/fix-login");
    assert!(!place.exists());
}

/// The refusal of a start whose copy of shop-api, live in the unit, has something else at its
/// place: in the way, named by its place.
fn refused_in_the_way(e: &helmsmith_runtime::intents::IntentError, id: IntentId) {
    assert_eq!(
        e.status_and_code(),
        (StatusCode::CONFLICT, "worktree_exists")
    );
    assert_eq!(
        e.to_string(),
        format!("shop-api cannot be set up: worktrees/intent-{id}/worktree/shop-api is in the way. Move or delete that folder, then start again.")
    );
}

#[tokio::test]
async fn a_link_at_a_live_copy_s_place_is_in_the_way() {
    let World {
        fx, api, id, place, ..
    } = world().await;
    let first = fx.start(id).await;
    fx.as_after_a_failed_start(id, &first).await;
    let moved = fx.tmp.path().join("moved-copy");
    std::fs::rename(&place, &moved).unwrap();
    std::os::unix::fs::symlink(&moved, &place).unwrap();

    let e = fx.intents.start(id).await.unwrap_err();

    refused_in_the_way(&e, id);
    assert!(place.symlink_metadata().unwrap().file_type().is_symlink());
    assert_eq!(
        fx.live_row(id, api.id).await.path.as_deref(),
        Some(place.as_path())
    );
}

#[tokio::test]
async fn a_file_or_a_dangling_link_at_a_live_copy_s_place_is_in_the_way() {
    for dangling in [false, true] {
        let World {
            fx, api, id, place, ..
        } = world().await;
        let first = fx.start(id).await;
        fx.as_after_a_failed_start(id, &first).await;
        scratch_git(&api.path, &["worktree", "remove", "--force", arg(&place)]);
        if dangling {
            std::os::unix::fs::symlink(fx.tmp.path().join("nowhere"), &place).unwrap();
        } else {
            std::fs::write(&place, "the agent's").unwrap();
        }

        let e = fx.intents.start(id).await.unwrap_err();

        refused_in_the_way(&e, id);
        assert!(place.symlink_metadata().is_ok(), "what is there stays");
        assert_eq!(fx.live_row(id, api.id).await.removed_at, None);
    }
}

/// A folder that cannot be searched for a test (mode 0o600: what is in it cannot be looked
/// at), its mode put back when it drops.
struct Unsearchable(PathBuf);

impl Unsearchable {
    fn new(dir: PathBuf) -> Self {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o600))
            .unwrap_or_else(|e| panic!("the folder's mode was not set: {e}"));
        Self(dir)
    }
}

impl Drop for Unsearchable {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
    }
}

/// The log's lines of a set of the intent `id` that could not be planned.
fn not_planned_lines(id: IntentId) -> Vec<String> {
    logs().lines_with(&[&id.to_string(), "could not be planned"])
}

#[tokio::test]
async fn a_live_copy_s_place_that_cannot_be_read_refuses_and_is_never_made_again() {
    let _logs = logs();
    let World { fx, web, id, .. } = world().await;
    let first = fx.start(id).await;
    fx.as_after_a_failed_start(id, &first).await;
    let unsearchable = Unsearchable::new(first.worktree_path.clone());

    let e = fx.intents.start(id).await.unwrap_err();
    drop(unsearchable);

    assert_eq!(
        e.status_and_code(),
        (StatusCode::INTERNAL_SERVER_ERROR, "git_error")
    );
    assert_eq!(
        e.to_string(),
        "shop-web cannot be set up: git could not make its working copy."
    );
    // Refused while the set was planned, before any copy was made again.
    let lines = not_planned_lines(id);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains("refused: git_error"), "{lines:?}");
    assert_eq!(fx.live_row(id, web.id).await.removed_at, None);
}

#[tokio::test]
async fn a_planning_failure_met_again_is_logged_once_as_a_warning() {
    let _logs = logs();
    let World { fx, id, .. } = world().await;
    // The unit's `worktree/` folder is there and cannot be searched: what is at a copy's
    // place cannot be told.
    let worktree = fx.paths.unit_worktree_dir(&UnitKey::Intent(id));
    std::fs::create_dir_all(&worktree).unwrap();
    let _unsearchable = Unsearchable::new(worktree);

    for _ in 0..2 {
        let e = fx.intents.start(id).await.unwrap_err();
        assert_eq!(
            e.to_string(),
            "shop-web cannot be set up: git could not make its working copy."
        );
    }

    // The second start meets the start error the first recorded.
    let lines = not_planned_lines(id);
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(lines[0].contains("WARN"), "{lines:?}");
    assert!(lines[1].contains("DEBUG"), "{lines:?}");
}

#[tokio::test]
async fn an_intent_s_agent_starts_in_its_primary_copy() {
    let w = world().await;
    let agent = w.fx.start(w.id).await;
    // The start sends the intent's first message: the harness's first request is that turn's.
    let req = w.fx.first_request().await;
    let unit = w.fx.paths.unit_worktree_dir(&UnitKey::Intent(w.id));
    assert_eq!(agent.worktree_path, unit);
    assert_eq!(req.cwd, unit.join("shop-web"));
    assert_eq!(
        req.copies.add_dirs,
        [unit.join("shop-api"), unit.join("shop-meta")]
    );
    assert!(req.copies.links_from_set);
}

#[tokio::test]
async fn a_reused_own_copy_gets_no_new_local_file() {
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    let api = fx.repo("shop-api").await;
    ignore_local_settings(&web.path);
    write_file(
        &web.path.join(LOCAL_SETTINGS),
        br#"{"permissions":{"deny":[]}}"#,
    );
    let id = complete_intent(&fx, &web, vec![api.id]).await;
    let first = fx.start(id).await;
    let copied = first.worktree_path.join("shop-web").join(LOCAL_SETTINGS);
    assert!(copied.exists());
    std::fs::remove_file(&copied).unwrap();
    fx.as_after_a_failed_start(id, &first).await;

    let again = fx.start(id).await;

    assert_eq!(again.worktree_path, first.worktree_path);
    assert!(!copied.exists());
}

#[tokio::test]
async fn a_resolve_today_changes_nothing_on_disk() {
    let World { fx, id, .. } = world().await;
    let agent = fx.start(id).await;
    let copies = agent.copy_folders();
    assert_eq!(copies.len(), 3);
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while fx.agents.turn_in_flight(agent.id) {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the agent's turn did not end"));
    fx.agents.close_agent(agent.id).await.unwrap();

    let resolved = fx.intents.resolve(id).await.unwrap();

    assert_eq!(resolved.state, IntentState::Resolved);
    for copy in &copies {
        assert!(copy.is_dir(), "a copy is gone");
    }
    let unit = fx.paths.unit_dir(&UnitKey::Intent(id));
    assert!(unit.is_dir());
}
