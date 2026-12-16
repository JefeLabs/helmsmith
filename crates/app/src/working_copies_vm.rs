//! What the app says and sends of an agent's working copies of several repositories.

use smithagents_core::agent::Isolation;
use smithagents_core::intent::AgentDefaults;
use smithagents_core::sandbox::SandboxChoice;

/// The last line of New agent's chooser.
pub const NEW_AGENTS_GET_A_SET: &str =
    "New agents get a working copy of every repository with source control on this runtime.";

/// Under META's tag in Settings, Source repositories, while new agents get working copies.
pub const META_HOLDS_A_COPY: &str = "Every agent's folder holds a working copy of it.";

/// Whether a new agent gets a working copy of each repository: its repository has source control,
/// the isolation (`isolation`, else the default; a stored default of `folder` read as `worktree`,
/// a chosen `folder` not) is a worktree, no sandbox (`sandbox`, else the default) is used, and the
/// defaults are loaded.
pub fn gets_a_set(
    isolation: Option<Isolation>,
    sandbox: Option<SandboxChoice>,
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
    let no_sandbox = match sandbox {
        Some(chosen) => chosen == SandboxChoice::None,
        None => defaults.isolation.sandbox.default.is_none(),
    };
    has_source_control && worktree && no_sandbox
}

/// [`gets_a_set`] of a new agent made with the runtime's defaults in a repository with source control.
pub fn new_agents_get_a_set(defaults: Option<&AgentDefaults>) -> bool {
    gets_a_set(None, None, true, defaults)
}
