//! What the app says and sends of an agent's working copies of several repositories: whether a
//! new agent gets a working copy of each repository, read as the daemon reads it, the line
//! New agent's chooser ends with, and the intent editor's list of its other repositories.

use smithagents_app::working_copies_vm::{
    also_works_in_rows, gets_a_set, meta_row_label, new_agents_get_a_set, still_chosen,
    with_toggled, AlsoWorksInRow, ALSO_WORKS_IN, NEW_AGENTS_GET_A_SET,
};
use smithagents_core::agent::{Isolation, Repo, SourceControl};
use smithagents_core::ids::RepoId;
use smithagents_core::intent::{AgentDefaults, IsolationSettings};
use smithagents_core::sandbox::{SandboxChoice, SandboxKind, SandboxSettings};

/// A repository at `path` with source control.
fn git_repo(path: &str) -> Repo {
    Repo {
        source_control: Some(SourceControl::Git {
            default_branch: "main".into(),
        }),
        ..plain_repo(path)
    }
}

/// A repository at `path` added without source control.
fn plain_repo(path: &str) -> Repo {
    Repo {
        id: RepoId::new(),
        path: path.into(),
        source_control: None,
        created_at: "2026-11-20T09:00:00Z"
            .parse()
            .unwrap_or_else(|e| panic!("a time: {e}")),
    }
}

/// Defaults whose isolation is `isolation` and whose sandbox is `sandbox`.
fn defaults(isolation: Isolation, sandbox: Option<SandboxKind>) -> AgentDefaults {
    AgentDefaults {
        isolation: IsolationSettings {
            default: isolation,
            sandbox: SandboxSettings {
                default: sandbox,
                ..SandboxSettings::default()
            },
            ..IsolationSettings::default()
        },
        ..AgentDefaults::default()
    }
}

#[test]
fn gets_a_set_follows_the_isolation_and_the_sandbox_chosen_else_the_defaults() {
    let worktree = defaults(Isolation::Worktree, None);
    let folder = defaults(Isolation::Folder, None);
    let container = defaults(Isolation::Container, None);
    let boxed = defaults(Isolation::Worktree, Some(SandboxKind::StrandsBox));
    let docker = defaults(Isolation::Worktree, Some(SandboxKind::DockerSandboxes));
    assert!(gets_a_set(None, None, true, Some(&worktree)));
    assert!(
        gets_a_set(None, None, true, Some(&folder)),
        "a stored folder reads as a worktree"
    );
    assert!(!gets_a_set(None, None, true, Some(&container)));
    assert!(
        gets_a_set(Some(Isolation::Worktree), None, true, Some(&container)),
        "the worktree entry"
    );
    assert!(
        !gets_a_set(Some(Isolation::Folder), None, true, Some(&worktree)),
        "a folder chosen: the daemon refuses it"
    );
    assert!(!gets_a_set(None, None, true, Some(&boxed)));
    assert!(!gets_a_set(None, None, true, Some(&docker)));
    assert!(gets_a_set(
        None,
        Some(SandboxChoice::None),
        true,
        Some(&docker)
    ));
    assert!(!gets_a_set(
        None,
        Some(SandboxChoice::StrandsBox),
        true,
        Some(&worktree)
    ));
    assert!(
        !gets_a_set(None, None, false, Some(&worktree)),
        "a plain repository"
    );
    assert!(
        !gets_a_set(
            Some(Isolation::Worktree),
            Some(SandboxChoice::None),
            true,
            None
        ),
        "no defaults loaded"
    );
}

#[test]
fn new_agents_get_a_set_under_a_worktree_default_with_no_sandbox() {
    assert!(new_agents_get_a_set(Some(&defaults(
        Isolation::Worktree,
        None
    ))));
    assert!(new_agents_get_a_set(Some(&defaults(
        Isolation::Folder,
        None
    ))));
    assert!(!new_agents_get_a_set(Some(&defaults(
        Isolation::Container,
        None
    ))));
    assert!(!new_agents_get_a_set(Some(&defaults(
        Isolation::Worktree,
        Some(SandboxKind::DockerSandboxes)
    ))));
    assert!(!new_agents_get_a_set(None));
    assert_eq!(
        NEW_AGENTS_GET_A_SET,
        "New agents get a working copy of every repository with source control on this runtime."
    );
}

#[test]
fn the_list_is_the_other_repositories_with_source_control_with_meta_fixed() {
    let (web, api, docs, meta) = (
        git_repo("/path/to/shop-web"),
        git_repo("/path/to/shop-api"),
        plain_repo("/path/to/shop-docs"),
        git_repo("/path/to/shop-meta"),
    );
    let repos = [web.clone(), api.clone(), docs, meta.clone()];
    let rows = also_works_in_rows(web.id, &[], &repos, Some(meta.id));
    assert_eq!(
        rows,
        [
            AlsoWorksInRow {
                repo: api.id,
                label: "shop-api".into(),
                ticked: false,
                fixed: false
            },
            AlsoWorksInRow {
                repo: meta.id,
                label: "shop-meta (META, always included)".into(),
                ticked: true,
                fixed: true
            },
        ]
    );
    let ticked = also_works_in_rows(web.id, &[api.id], &repos, Some(meta.id));
    assert!(ticked[0].ticked);
    assert!(
        also_works_in_rows(meta.id, &[], &repos, Some(meta.id))
            .iter()
            .all(|row| !row.fixed),
        "META as the primary has no row"
    );
    let unfixed = also_works_in_rows(web.id, &[], &repos, None);
    assert_eq!(
        unfixed[1],
        AlsoWorksInRow {
            repo: meta.id,
            label: "shop-meta".into(),
            ticked: false,
            fixed: false
        },
        "while new agents get no set, META's row is as any other"
    );
    assert!(
        also_works_in_rows(web.id, &[meta.id], &repos, None)[1].ticked,
        "ticked when the intent names it"
    );
    assert_eq!(
        also_works_in_rows(web.id, &[meta.id], &repos, Some(meta.id))[1],
        AlsoWorksInRow {
            repo: meta.id,
            label: "shop-meta".into(),
            ticked: true,
            fixed: false
        },
        "a META the intent names is an ordinary ticked row, even while new agents get a set"
    );
    assert_eq!(ALSO_WORKS_IN, "Also works in");
    assert_eq!(
        meta_row_label("shop-meta"),
        "shop-meta (META, always included)"
    );
}

#[test]
fn a_tick_adds_at_the_end_or_takes_out_and_drops_only_ids_no_row_holds() {
    let (web, api, docs2, meta) = (
        git_repo("/path/to/shop-web"),
        git_repo("/path/to/shop-api"),
        git_repo("/path/to/shop-docs"),
        git_repo("/path/to/shop-meta"),
    );
    let repos = [web.clone(), api.clone(), docs2.clone(), meta.clone()];
    // The rows of web's intent: api, docs2 and meta, META fixed while `chosen` does not name it.
    let rows = |chosen: &[RepoId]| also_works_in_rows(web.id, chosen, &repos, Some(meta.id));
    // The same while new agents get no set: META's row is as any other.
    let unfixed = |chosen: &[RepoId]| also_works_in_rows(web.id, chosen, &repos, None);
    // No repository has this id.
    let gone = RepoId::new();
    let (api, docs2, meta) = (api.id, docs2.id, meta.id);

    assert_eq!(
        with_toggled(&[meta, gone, api], &rows(&[meta, gone, api]), docs2),
        [meta, api, docs2],
        "added at the end; the id no row holds is dropped"
    );
    assert_eq!(
        with_toggled(&[meta, api], &rows(&[meta, api]), api),
        [meta],
        "taken out"
    );
    assert_eq!(
        with_toggled(&[meta, api], &rows(&[meta, api]), meta),
        [api],
        "a named META is unticked"
    );
    assert_eq!(
        with_toggled(&[api], &rows(&[api]), meta),
        [api],
        "a fixed row changes nothing"
    );
    assert_eq!(still_chosen(&[gone, api], &rows(&[gone, api])), [api]);
    assert_eq!(
        with_toggled(&[gone, api], &rows(&[gone, api]), meta),
        [api],
        "a fixed row's tick gives what is still chosen"
    );
    assert_eq!(
        with_toggled(&[api], &rows(&[api]), web.id),
        [api],
        "no row's tick changes nothing"
    );

    assert_eq!(
        with_toggled(&[api], &unfixed(&[api]), meta),
        [api, meta],
        "META's row ticks as any other"
    );
    assert_eq!(
        with_toggled(&[meta, api], &unfixed(&[meta, api]), meta),
        [api]
    );
}

#[test]
fn a_fixed_repository_with_no_row_fixes_nothing() {
    let (web, api, docs) = (
        git_repo("/path/to/shop-web"),
        git_repo("/path/to/shop-api"),
        plain_repo("/path/to/shop-docs"),
    );
    let repos = [web.clone(), api.clone(), docs.clone()];
    let plain_api = || AlsoWorksInRow {
        repo: api.id,
        label: "shop-api".into(),
        ticked: false,
        fixed: false,
    };
    // A META added without source control has no row.
    let rows = also_works_in_rows(web.id, &[], &repos, Some(docs.id));
    assert_eq!(rows, [plain_api()], "a META with no source control");
    assert_eq!(with_toggled(&[], &rows, docs.id), [] as [RepoId; 0]);
    // Nor has a META that is not among the runtime's repositories.
    let elsewhere = RepoId::new();
    let rows = also_works_in_rows(web.id, &[], &repos, Some(elsewhere));
    assert_eq!(rows, [plain_api()], "a META not on this runtime");
    assert_eq!(
        with_toggled(&[elsewhere, api.id], &rows, elsewhere),
        [api.id],
        "its id is dropped, as any id no row holds"
    );
}
