//! What the app says and sends of an agent's working copies of several repositories.

use helmsmith_protocol::agent::{Isolation, Repo};
use helmsmith_protocol::ids::RepoId;
use helmsmith_protocol::intent::AgentDefaults;

use crate::desktop_model::words::repo_title;

/// The last line of New agent's chooser.
pub const NEW_AGENTS_GET_A_SET: &str =
    "New agents get a working copy of every repository with source control on this runtime.";

/// Under META's tag in Settings, Source repositories, while new agents get working copies.
pub const META_HOLDS_A_COPY: &str = "Every agent's folder holds a working copy of it.";

/// Whether a new agent gets a working copy of each repository, as the daemon decides it: its
/// repository has source control, the isolation (`isolation`, else the default; a stored default
/// of `folder` read as `worktree`, a chosen `folder` not) is a worktree, and the defaults are
/// loaded. A sandbox does not change it: a worktree agent in Strands Box or Docker Sandboxes
/// gets the set too.
pub fn gets_a_set(
    isolation: Option<Isolation>,
    has_source_control: bool,
    defaults: Option<&AgentDefaults>,
) -> bool {
    let Some(defaults) = defaults else {
        return false;
    };
    let worktree = match isolation {
        Some(chosen) => chosen == Isolation::Worktree,
        None => defaults.isolation.default != Isolation::Container,
    };
    has_source_control && worktree
}

/// [`gets_a_set`] of a new agent made with the runtime's defaults in a repository with source control.
pub fn new_agents_get_a_set(defaults: Option<&AgentDefaults>) -> bool {
    gets_a_set(None, true, defaults)
}

/// The intent editor's list's label.
pub const ALSO_WORKS_IN: &str = "Also works in";

/// META's fixed row: `{name} (META, always included)`.
pub fn meta_row_label(name: &str) -> String {
    format!("{name} (META, always included)")
}

/// One row of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlsoWorksInRow {
    pub repo: RepoId,
    pub label: String,
    pub ticked: bool,
    /// META's row while new agents get a set and the intent does not name it: ticked, and it
    /// cannot be changed.
    pub fixed: bool,
}

/// Each repository of `repos` with source control other than `primary`, in `repos`' order, by
/// `repo_title`, ticked when `chosen` names it. The row of `fixed` (META while the runtime's new
/// agents get a set, else `None`) is ticked and fixed, labelled [`meta_row_label`], while `chosen`
/// does not name it; named, it is an ordinary ticked row, whose tick un-names it.
pub fn also_works_in_rows(
    primary: RepoId,
    chosen: &[RepoId],
    repos: &[Repo],
    fixed: Option<RepoId>,
) -> Vec<AlsoWorksInRow> {
    repos
        .iter()
        .filter(|repo| !repo.is_plain() && repo.id != primary)
        .map(|repo| {
            let title = repo_title(&repo.path);
            let named = chosen.contains(&repo.id);
            if fixed == Some(repo.id) && !named {
                AlsoWorksInRow {
                    repo: repo.id,
                    label: meta_row_label(&title),
                    ticked: true,
                    fixed: true,
                }
            } else {
                AlsoWorksInRow {
                    repo: repo.id,
                    label: title,
                    ticked: named,
                    fixed: false,
                }
            }
        })
        .collect()
}

/// `chosen` in its order, less every id no row holds.
pub fn still_chosen(chosen: &[RepoId], rows: &[AlsoWorksInRow]) -> Vec<RepoId> {
    chosen
        .iter()
        .copied()
        .filter(|id| rows.iter().any(|row| row.repo == *id))
        .collect()
}

/// What a tick of `repo` sends: [`still_chosen`], then `repo` added at the end when it was not
/// chosen, or taken out when it was; a fixed row's tick (or no row's) changes nothing.
pub fn with_toggled(chosen: &[RepoId], rows: &[AlsoWorksInRow], repo: RepoId) -> Vec<RepoId> {
    let mut list = still_chosen(chosen, rows);
    if !rows.iter().any(|row| row.repo == repo && !row.fixed) {
        return list;
    }
    if list.contains(&repo) {
        list.retain(|id| *id != repo);
    } else {
        list.push(repo);
    }
    list
}
