//! What a set of working copies is refused with: the codes, and the
//! sentences a person reads. A sentence names a repository by its folder's
//! name and a place by `worktrees/<unit>/worktree/<folder>`, never a full
//! path, so a refusal is logged and printed by its code only.

use std::fmt;

use axum::http::StatusCode;
use helmsmith_protocol::intent::name_text;

use helmsmith_kernel::paths::UnitKey;

/// The stable code of a set's refusal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetCode {
    /// A repository of the set cannot be used: its folder is gone, it has no
    /// source control, or it is not on this runtime.
    RepositoryUnusable,
    /// Something other than the copy is at a copy's place.
    WorktreeExists,
    /// A repository holds the unit's branch for other work, or has it
    /// checked out in another working copy.
    BranchExists,
    /// git could not make a copy, for any other reason.
    GitFailed,
    /// The daemon is stopping: the making was cut, and what it made taken
    /// back.
    Unavailable,
}

impl SetCode {
    /// The word the wire carries in an error body.
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Self::RepositoryUnusable => "repository_unusable",
            Self::WorktreeExists => "worktree_exists",
            Self::BranchExists => "branch_exists",
            Self::GitFailed => "git_error",
            Self::Unavailable => "working_copies_unavailable",
        }
    }

    /// 500 for a copy git could not make, else 409.
    #[must_use]
    pub fn status(self) -> StatusCode {
        match self {
            Self::GitFailed => StatusCode::INTERNAL_SERVER_ERROR,
            Self::RepositoryUnusable
            | Self::WorktreeExists
            | Self::BranchExists
            | Self::Unavailable => StatusCode::CONFLICT,
        }
    }
}

/// A refusal and its sentence. `Debug` prints the code only: a sentence
/// names a repository's folder, a branch or a place under the daemon's home.
#[derive(Clone, PartialEq, Eq)]
pub struct SetRefusal {
    pub code: SetCode,
    pub sentence: String,
}

impl fmt::Debug for SetRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("SetRefusal")
            .field(&self.code.code())
            .finish()
    }
}

/// Why a repository of the set cannot be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unusable {
    FolderGone,
    NoSourceControl,
    NotOnThisRuntime,
}

impl Unusable {
    /// What is wrong with the repository, as the sentence ends.
    fn why(self) -> &'static str {
        match self {
            Self::FolderGone => "its folder is gone",
            Self::NoSourceControl => "it has no source control",
            Self::NotOnThisRuntime => "it is not on this runtime",
        }
    }
}

/// What a set is made for, as a refusal's sentence says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnitKind {
    /// An intent's agent.
    Intent,
    /// A chat agent, in its session.
    Session,
}

/// The sentence for a repository this runtime does not know.
const NOT_KNOWN: &str =
    "One of the repositories this intent names cannot be used: it is not on this runtime.";

/// A repository of the set made for `kind` that cannot be used, named by
/// its folder's name: `{name} cannot be used for this intent: {why}.` for an
/// intent, `{name} cannot be used: {why}.` for a chat agent. `None` is for a
/// repository an intent names that this runtime does not know, which has no
/// name to give and whose sentence says only that, whatever `why` is; a
/// chat agent's set is read from this runtime's own repositories, so its
/// refusal always has a name.
#[must_use]
pub fn unusable(kind: UnitKind, name: Option<&str>, why: Unusable) -> SetRefusal {
    let sentence = match (name, kind) {
        (Some(name), UnitKind::Intent) => {
            format!("{name} cannot be used for this intent: {}.", why.why())
        }
        (Some(name), UnitKind::Session) => format!("{name} cannot be used: {}.", why.why()),
        (None, _) => NOT_KNOWN.to_owned(),
    };
    SetRefusal {
        code: SetCode::RepositoryUnusable,
        sentence,
    }
}

/// Something other than the copy is at the copy's place, `folder` in the
/// unit's `worktree/` folder.
#[must_use]
pub fn in_the_way(name: &str, unit: &UnitKey, folder: &str) -> SetRefusal {
    let unit = unit.folder_name();
    SetRefusal {
        code: SetCode::WorktreeExists,
        sentence: format!(
            "{name} cannot be set up: worktrees/{unit}/worktree/{folder} is in the way. Move or delete that folder, then start again."
        ),
    }
}

/// The repository holds the unit's `branch` for other work.
#[must_use]
pub fn branch_taken(name: &str, branch: &str) -> SetRefusal {
    SetRefusal {
        code: SetCode::BranchExists,
        sentence: format!(
            "{name} cannot be set up: its branch {branch} is already there for other work. Make a new intent to work on another branch."
        ),
    }
}

/// The unit's `branch`, which the copy is made on as it is, is checked out
/// in another working copy of the repository (the person's own checkout,
/// say), so git cannot check it out again at the copy's place.
#[must_use]
pub fn branch_checked_out(name: &str, branch: &str) -> SetRefusal {
    SetRefusal {
        code: SetCode::BranchExists,
        sentence: format!(
            "{name} cannot be set up: its branch {branch} is checked out in another working copy. Switch that copy to another branch, then start again."
        ),
    }
}

/// The daemon is stopping, so the set is not made: `sentence` is the
/// daemon's own for that.
#[must_use]
pub fn stopping(sentence: &str) -> SetRefusal {
    SetRefusal {
        code: SetCode::Unavailable,
        sentence: sentence.to_owned(),
    }
}

/// The sentence of [`sandbox_over_host_copies`].
const OVER_HOST_COPIES: &str = "This intent has working copies on this computer that hold its branches, so a sandbox's commits could not be put on them. Start it without Docker Sandboxes, or make a new intent.";

/// A Docker Sandboxes start on a unit whose copies on this computer hold its branches:
/// `branch_exists`, the design's sentence.
#[must_use]
pub fn sandbox_over_host_copies() -> SetRefusal {
    SetRefusal {
        code: SetCode::BranchExists,
        sentence: OVER_HOST_COPIES.to_owned(),
    }
}

/// A Docker Sandboxes start whose set holds a copy named with `:`: `repository_unusable`,
/// the sentence naming it (made safe as every name in a sentence is).
#[must_use]
pub fn sandbox_copy_name_refused(name: &str) -> SetRefusal {
    let name = name_text(name);
    SetRefusal {
        code: SetCode::RepositoryUnusable,
        sentence: format!("{name} cannot be worked on in Docker Sandboxes: its working copy's name has a colon, which Docker Sandboxes cannot be given."),
    }
}

/// A Strands Box start on a unit whose stored `branch` has no folder of its own, so the
/// agent's git could not be limited to it: `branch_exists`, the design's sentence.
#[must_use]
pub fn boxed_branch_refused(branch: &str) -> SetRefusal {
    SetRefusal {
        code: SetCode::BranchExists,
        sentence: format!("This intent's working copies are on {branch}, a branch a container or sandboxed agent cannot be limited to. Start it as a worktree agent, or make a new intent."),
    }
}

/// The sentence of [`boxed_unit_refused`].
const BOXED_UNIT: &str = "A Strands Box agent worked on this intent's copies. Start a Strands Box agent on it, or make a new intent.";

/// A start with no sandbox, or a Docker Sandboxes start over copies on this computer, of an
/// intent a Strands Box agent with a set worked on: `repository_unusable`. It names the one
/// start that can take the copies up.
#[must_use]
pub fn boxed_unit_refused() -> SetRefusal {
    SetRefusal {
        code: SetCode::RepositoryUnusable,
        sentence: BOXED_UNIT.to_owned(),
    }
}

/// A Strands Box set over a repository whose configuration turns on
/// `extensions.worktreeConfig`: `repository_unusable`, the sentence naming it (made safe as
/// every name in a sentence is).
#[must_use]
pub fn worktree_config_refused(name: &str) -> SetRefusal {
    let name = name_text(name);
    SetRefusal {
        code: SetCode::RepositoryUnusable,
        sentence: format!("{name} cannot be worked on by a sandboxed agent: its configuration turns on extensions.worktreeConfig, which would let the agent change the repository's settings."),
    }
}

/// A Strands Box set over a repository whose refs are not kept as files:
/// `repository_unusable`, the sentence naming it (made safe as every name in a sentence is).
#[must_use]
pub fn ref_storage_refused(name: &str) -> SetRefusal {
    let name = name_text(name);
    SetRefusal {
        code: SetCode::RepositoryUnusable,
        sentence: format!("{name} cannot be worked on by a sandboxed agent: its branches are not kept as files, so the agent cannot be limited to its own."),
    }
}

/// Any other git failure while a copy is made: `{name} cannot be set up: git
/// could not make its working copy.` What git said is not kept, as its words
/// can quote paths.
#[must_use]
pub fn copy_failed(name: &str) -> SetRefusal {
    SetRefusal {
        code: SetCode::GitFailed,
        sentence: format!("{name} cannot be set up: git could not make its working copy."),
    }
}
