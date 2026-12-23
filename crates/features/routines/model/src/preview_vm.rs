//! What Run now's preview says: the composed message, the repository and
//! the others, and where the run works.

use std::fmt;

use helmsmith_desktop_model::words::repo_title;
use helmsmith_protocol::agent::{Isolation, Repo};
use helmsmith_protocol::ids::RepoId;
use helmsmith_protocol::routine::RunPreview;

/// The preview's buttons, and what no answer says.
pub const PREVIEW_RUN_LABEL: &str = "Run now";
pub const PREVIEW_CANCEL_LABEL: &str = "Cancel";
pub const PREVIEW_SILENT_TEXT: &str =
    "The daemon did not answer in time. Look at History to see whether the run started.";

/// "Run {label} now?".
pub fn preview_title(label: &str) -> String {
    format!("Run {label} now?")
}

/// Where a run works.
pub fn place_text(place: Isolation) -> &'static str {
    match place {
        Isolation::Worktree => "Works in: a worktree",
        Isolation::Folder => "Works in: the repository's folder",
        Isolation::Container => "Works in: a container",
    }
}

/// The preview as drawn.
#[derive(Clone, PartialEq, Eq)]
pub struct RunPreviewVm {
    pub title: String,
    pub message: String,
    pub repository: String,
    pub also: Option<String>,
    pub place: &'static str,
}

impl fmt::Debug for RunPreviewVm {
    /// No text of the routine's: the message, the title and the names never.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RunPreviewVm")
            .field("also", &self.also.is_some())
            .field("place", &self.place)
            .finish_non_exhaustive()
    }
}

/// A repository's name, or that it is no longer added.
fn name_of(id: RepoId, repos: &[Repo]) -> String {
    repos.iter().find(|repo| repo.id == id).map_or_else(
        || "a repository no longer added".to_owned(),
        |repo| repo_title(&repo.path),
    )
}

/// The preview of routine `label`'s run.
pub fn preview_vm(label: &str, preview: &RunPreview, repos: &[Repo]) -> RunPreviewVm {
    let also = (!preview.more_repositories.is_empty()).then(|| {
        let names: Vec<String> = preview
            .more_repositories
            .iter()
            .map(|id| name_of(*id, repos))
            .collect();
        format!("Also: {}", names.join(", "))
    });
    RunPreviewVm {
        title: preview_title(label),
        message: preview.message.clone(),
        repository: format!("Repository: {}", name_of(preview.repository, repos)),
        also,
        place: place_text(preview.place),
    }
}
