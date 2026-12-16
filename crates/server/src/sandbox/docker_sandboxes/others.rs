//! The other repositories of a sandbox's set: where each is inside the
//! sandbox, and how sbx is given each one.
//!
//! The agent's own repository is the sandbox's clone, as for any worktree
//! agent. Each other one is given to `create` as an extra workspace, read-only
//! at `/sources/<name>`, and cloned inside at `/home/agent/repos/<name>`, so no
//! folder of this computer is ever writable from the sandbox.

use std::path::{Path, PathBuf};

/// The home folder inside the sandbox, where the clones are made from.
pub(super) const SANDBOX_HOME: &str = "/home/agent";
/// The sandbox's folder of the other repositories' clones.
pub const SANDBOX_REPOS: &str = "/home/agent/repos";
/// The sandbox's folder of the other repositories' read-only mounts.
pub const SANDBOX_SOURCES: &str = "/sources";

/// Where the clone of the other repository `name` is inside the sandbox:
/// `/home/agent/repos/<name>`.
#[must_use]
pub fn inside_clone(name: &str) -> PathBuf {
    Path::new(SANDBOX_REPOS).join(name)
}

/// Where the other repository `name` is mounted, read-only, inside the
/// sandbox: `/sources/<name>`.
#[must_use]
pub fn source_of(name: &str) -> PathBuf {
    Path::new(SANDBOX_SOURCES).join(name)
}

/// The extra workspace `create` is given for the other repository `name`
/// whose folder is `repository`: `PATH:/sources/<name>:ro`; `None` when
/// `repository` is not text or holds `:`, or `name` holds `:` (sbx reads the
/// colon as the mount's separator), or `name` is not one plain part of a
/// path (empty, `.`, `..`, or holding `/`), which would put the mount or the
/// clone somewhere else.
#[must_use]
pub fn extra_workspace(repository: &Path, name: &str) -> Option<String> {
    let path = repository.to_str()?;
    if path.contains(':') || !usable_name(name) {
        return None;
    }
    Some(format!("{path}:{SANDBOX_SOURCES}/{name}:ro"))
}

/// Whether `name` can be a copy's place inside: one plain part of a path,
/// with no `:`.
pub(super) fn usable_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', ':'])
}
