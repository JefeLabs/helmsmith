//! Run now's preview.

use chrono::{DateTime, Utc};
use helmsmith_protocol::agent::{Isolation, Repo, SourceControl};
use helmsmith_protocol::ids::RepoId;
use helmsmith_protocol::routine::RunPreview;
use helmsmith_routines_model::preview_vm::{place_text, preview_vm};

fn repo(path: &str) -> Repo {
    Repo {
        id: RepoId::new(),
        path: path.into(),
        source_control: Some(SourceControl::Git {
            default_branch: "main".into(),
        }),
        created_at: "2027-01-10T08:00:00Z"
            .parse::<DateTime<Utc>>()
            .unwrap_or_else(|e| panic!("{e}")),
    }
}

fn preview(repository: RepoId, more: Vec<RepoId>, place: Isolation) -> RunPreview {
    RunPreview {
        message: "private-message: plan the day".into(),
        repository,
        more_repositories: more,
        place,
        records: 0,
        left_out: 0,
    }
}

#[test]
fn the_preview_says_where_it_works() {
    assert_eq!(place_text(Isolation::Worktree), "Works in: a worktree");
    assert_eq!(
        place_text(Isolation::Folder),
        "Works in: the repository's folder"
    );
    assert_eq!(place_text(Isolation::Container), "Works in: a container");
    let api = repo("/src/shop-api");
    let vm = preview_vm(
        "Start of day",
        &preview(api.id, vec![], Isolation::Folder),
        &[api],
    );
    assert_eq!(vm.title, "Run Start of day now?");
    assert_eq!(vm.repository, "Repository: shop-api");
    assert_eq!(vm.place, "Works in: the repository's folder");
    assert_eq!(vm.also, None);
}

#[test]
fn the_preview_names_the_other_repositories() {
    let (api, web, docs) = (
        repo("/src/shop-api"),
        repo("/src/shop-web"),
        repo("/src/shop-docs"),
    );
    let vm = preview_vm(
        "Start of day",
        &preview(api.id, vec![web.id, docs.id], Isolation::Worktree),
        &[api, web, docs],
    );
    assert_eq!(vm.also.as_deref(), Some("Also: shop-web, shop-docs"));
}

#[test]
fn debug_prints_no_message() {
    let api = repo("/src/shop-api");
    let vm = preview_vm(
        "Start of day",
        &preview(api.id, vec![], Isolation::Worktree),
        &[api],
    );
    let printed = format!("{vm:?}");
    for word in ["private-message", "Start of day", "shop-api"] {
        assert!(!printed.contains(word), "{printed}");
    }
}
