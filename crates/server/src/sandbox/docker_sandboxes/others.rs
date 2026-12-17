//! The other repositories of a sandbox's set: where each is inside the
//! sandbox, and how sbx is given each one.
//!
//! The agent's own repository is the sandbox's clone, as for any worktree
//! agent. Each other one is given to `create` as an extra mount, read-only at
//! `/sources/<name>`, and cloned inside at `/home/agent/repos/<name>`, so no
//! folder of this computer is ever writable from the sandbox.

use std::path::{Path, PathBuf};

use smithagents_core::ids::AgentId;

use super::back::{save, Brought, Way, Whose, BUSY, FETCH_FAILED};
use super::create::{git_args, InSandbox, NOT_COPIED};
use super::env::SbxConfig;
use super::runner::{call_sbx, SbxCall, SbxCallError, SbxOut, SBX_CALL_FOR, SBX_CREATE_FOR};
use super::state::{self, AgentFile, OtherFile};
use super::turn::{refused, START_FAILED};
use crate::engine::container::Identity;
use crate::git::{is_commit_id, HostGit};
use crate::paths::Paths;
use crate::repo_lock::RepoLocks;
use crate::sandbox::SandboxRefusal;

/// The most bytes of one repository's bundle.
pub const BUNDLE_MAX: u64 = 2 * 1024 * 1024 * 1024;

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

/// The extra mount `create` is given for the other repository `name`
/// whose folder is `repository`: `PATH:/sources/<name>:ro`; `None` when
/// `repository` is not text or holds `:`, or `name` holds `:` (sbx reads the
/// colon as the mount's separator), or `name` is not one plain part of a
/// path (empty, `.`, `..`, or holding `/`), which would put the mount or the
/// clone somewhere else.
#[must_use]
pub fn extra_mount(repository: &Path, name: &str) -> Option<String> {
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

/// Said after a turn of each other repository whose clone was found lost
/// before it and made again.
pub const SAID_LOST: &str = "The sandbox's copy of {repo} was lost and made again from this computer; what it held after the last turn is gone.";

/// Why another repository's commits were not brought back: its bundle was
/// past [`SbxConfig::bundle_max`].
const TOO_LARGE: &str = "the sandbox's commits were too large to bring back";

/// Why another repository's commits were not brought back: git here did not
/// take its bundle.
const NOT_VERIFIED: &str = "the sandbox's commits did not verify";

/// Said of a file the turn's start could not write.
const FILE_NOT_WRITTEN: &str = "its file could not be written";

/// The most of `rev-parse`'s and of `--show-prefix`'s answers that is read.
const ANSWER_MAX: usize = 4096;

/// [`SAID_LOST`] for the copy `repo`.
#[must_use]
pub fn said_lost(repo: &str) -> String {
    SAID_LOST.replace("{repo}", repo)
}

/// One git command run in `folder` inside the sandbox `name`, its answer
/// kept up to [`ANSWER_MAX`]: what it printed, trimmed, when it exited 0.
async fn ask_inside(
    file: &Path,
    config: &SbxConfig,
    name: &str,
    folder: &Path,
    git: &[&str],
) -> Option<String> {
    let answer = call_sbx(
        file,
        SbxCall {
            args: git_args(name, folder, git),
            cwd: config.paths.home.clone(),
            env: config.env.call_env(&[]),
            stdin: None,
            stdout: SbxOut::Keep { max: ANSWER_MAX },
            timeout: SBX_CALL_FOR,
        },
    )
    .await;
    match answer {
        Ok(out) if out.code == Some(0) => {
            Some(String::from_utf8_lossy(&out.stdout).trim().to_owned())
        }
        _ => None,
    }
}

/// Whether git finds the clone of `copy` at its place inside the sandbox
/// `name`: `git -C /home/agent/repos/<copy> rev-parse --show-prefix`, run in
/// `/home/agent`, exits 0 with nothing before the clone's own folder. A
/// folder that is gone, holds no repository or is inside another one is not
/// the clone.
async fn clone_found(file: &Path, config: &SbxConfig, name: &str, copy: &str) -> bool {
    let inside = inside_clone(copy);
    let place = inside.to_string_lossy();
    let git = ["-C", place.as_ref(), "rev-parse", "--show-prefix"];
    ask_inside(file, config, name, Path::new(SANDBOX_HOME), &git)
        .await
        .is_some_and(|prefix| prefix.is_empty())
}

/// The commit this computer holds for `other`'s branch in the sandbox
/// `name`: `refs/sandboxes/<name>/<branch>` when there, else the branch;
/// else the line that says why not.
async fn commit_here(config: &SbxConfig, name: &str, other: &OtherFile) -> Result<String, String> {
    let env = config.env.call_env(&[]);
    let host = HostGit::open(&other.repository, Some(env.as_slice()))
        .await
        .map_err(|unguarded| unguarded.line().to_owned())?;
    let waiting = format!("refs/sandboxes/{name}/{}", other.branch);
    let not_copied = || NOT_COPIED.replace("{name}", &other.name);
    match host.ref_commit(&waiting).await {
        Ok(Some(commit)) => return Ok(commit),
        Ok(None) => {}
        Err(_) => return Err(not_copied()),
    }
    match host.branch_commit(&other.branch).await {
        Ok(Some(commit)) => Ok(commit),
        _ => Err(not_copied()),
    }
}

/// The person's identity, as the making gives each clone: the agent's own
/// repository's, else the default one.
async fn identity_of(config: &SbxConfig, state: &AgentFile) -> Identity {
    let env = config.env.call_env(&[]);
    let (name, email) = match &state.repository {
        Some(repository) => match HostGit::open(repository, Some(env.as_slice())).await {
            Ok(host) => host.identity().await.unwrap_or((None, None)),
            Err(_) => (None, None),
        },
        None => (None, None),
    };
    Identity::or_default(name, email)
}

/// Before a turn, in the running sandbox: each other clone that git does not
/// find at its place is cloned again from its source and switched to its
/// branch at the commit this computer holds for it: the commit of
/// `refs/sandboxes/<sandbox name>/<branch>` when there, else of the branch,
/// resolved on this computer (`HostGit::ref_commit`) and given inside as an
/// id (`switch -C <branch> <id>`, as the making does): the clone of a path
/// copies every object of its source, so the commit is there though no ref
/// inside names it. The clone gets the person's identity, as the making
/// gives it; its `remade` is set and the file saved. With no other
/// repository, nothing runs.
///
/// # Errors
/// A refusal as a start that failed is refused, saying the copy's name (or
/// that the file could not be written), when a step fails; the caller stops
/// the sandbox.
pub async fn keep_clones(
    file: &Path,
    config: &SbxConfig,
    state: &mut AgentFile,
    id: AgentId,
) -> Result<(), SandboxRefusal> {
    let name = state.name.clone();
    let mut identity = None;
    for at in 0..state.others.len() {
        let Some(other) = state.others.get(at).cloned() else {
            continue;
        };
        if clone_found(file, config, &name, &other.name).await {
            continue;
        }
        let from = commit_here(config, &name, &other).await;
        if identity.is_none() {
            identity = Some(identity_of(config, state).await);
        }
        let Some(identity) = &identity else {
            continue;
        };
        let cwd = config.paths.home.clone();
        let inside = InSandbox {
            file,
            config,
            cwd: &cwd,
            name: &name,
        };
        let made = match from {
            Ok(from) => {
                inside
                    .clone_other(identity, &other.name, &other.branch, &from)
                    .await
            }
            Err(line) => Err(line),
        };
        if let Err(line) = made {
            tracing::warn!(agent_id = %id, "another repository's clone in a sandbox could not be made again");
            return Err(refused(START_FAILED, &line));
        }
        if let Some(kept) = state.others.get_mut(at) {
            kept.remade = true;
        }
        if state::write(&config.paths, id, state).await.is_err() {
            return Err(refused(START_FAILED, FILE_NOT_WRITTEN));
        }
        tracing::info!(agent_id = %id, "another repository's clone in a sandbox was lost and made again");
    }
    Ok(())
}

/// After a turn: each other repository brought back in order, under its own
/// repository's lock ([`bring_back_other`]); the sentences to say, a lost
/// clone's ([`SAID_LOST`]) before its repository's, and each `remade`
/// cleared and the file saved. With no other repository, nothing runs.
pub async fn bring_back_others(
    file: &Path,
    config: &SbxConfig,
    locks: &RepoLocks,
    paths: &Paths,
    id: AgentId,
    state: &mut AgentFile,
) -> Vec<String> {
    let mut said = Vec::new();
    for at in 0..state.others.len() {
        let Some(other) = state.others.get(at).cloned() else {
            continue;
        };
        if other.remade {
            said.push(said_lost(&other.name));
            if let Some(kept) = state.others.get_mut(at) {
                kept.remade = false;
            }
            save(paths, id, state).await;
        }
        let way = Way {
            file,
            config,
            paths,
            id,
            name: state.name.clone(),
            branch: other.branch.clone(),
            repo: Some(other.name.clone()),
        };
        let (_, line) = bring_back_other(&way, locks, state, at, &other).await;
        said.extend(line);
    }
    said
}

/// One other repository's way back, under its repository's lock: the
/// guarded git (with the alternates refusal), the branch's commit inside;
/// when it is not where the daemon last left this computer's branch, a
/// bundle of what is new ([`fetch_other`]) fetched into
/// `refs/sandboxes/<sandbox name>/<branch>`, then today's move, over that
/// repository's `last_fetch` and `moving_to`.
async fn bring_back_other(
    way: &Way<'_>,
    locks: &RepoLocks,
    state: &mut AgentFile,
    at: usize,
    other: &OtherFile,
) -> (Brought, Option<String>) {
    let Some(held) = locks
        .lock_within(&other.repository, way.config.repo_wait)
        .await
    else {
        return way.not_copied(BUSY);
    };
    let outcome = match way.guarded(&other.repository).await {
        Err(line) => way.not_copied(&line),
        Ok(host) => match fetch_other(way, &host, other).await {
            Err(line) => way.not_copied(line),
            Ok(None) => (Brought::Same, None),
            Ok(Some(fetched)) => way.move_to(&host, state, Whose::Other(at), fetched).await,
        },
    };
    drop(held);
    outcome
}

/// The bundle file of an agent, removed when this is dropped, however the
/// way back ends.
struct BundleFile(PathBuf);

impl Drop for BundleFile {
    fn drop(&mut self) {
        // A file that is not there was never made.
        let _ = std::fs::remove_file(&self.0);
    }
}

/// The commit of `other`'s branch inside, fetched here from a bundle of what
/// is new since its `last_fetch` (all of the branch when there is none):
/// `None` when the branch inside is where the daemon last left this
/// computer's. The bundle is written to `<home>/sandboxes/<agent id>.bundle`
/// (any file left there first removed), at most `bundle_max` bytes, verified
/// here and removed however this ends. The line that says why not.
async fn fetch_other(
    way: &Way<'_>,
    host: &HostGit,
    other: &OtherFile,
) -> Result<Option<String>, &'static str> {
    let (file, config) = (way.file, way.config);
    let inside = inside_clone(&other.name);
    let head = format!("refs/heads/{}", other.branch);
    let verify = format!("{head}^{{commit}}");
    let commit = ask_inside(
        file,
        config,
        &way.name,
        &inside,
        &["rev-parse", "--verify", &verify],
    )
    .await
    .filter(|commit| is_commit_id(commit))
    .ok_or(FETCH_FAILED)?;
    if other.last_fetch.as_deref() == Some(commit.as_str()) {
        return Ok(None);
    }
    let range = match &other.last_fetch {
        Some(last) => format!("{last}..{head}"),
        None => head,
    };
    let bundle = BundleFile(way.paths.sandboxes_dir().join(format!("{}.bundle", way.id)));
    match tokio::fs::remove_file(&bundle.0).await {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(FETCH_FAILED),
        _ => {}
    }
    let made = call_sbx(
        file,
        SbxCall {
            args: git_args(&way.name, &inside, &["bundle", "create", "-", &range]),
            cwd: config.paths.home.clone(),
            env: config.env.call_env(&[]),
            stdin: None,
            stdout: SbxOut::ToFile {
                path: bundle.0.clone(),
                max: config.bundle_max,
            },
            timeout: SBX_CREATE_FOR,
        },
    )
    .await;
    match made {
        Ok(out) if out.code == Some(0) => {}
        Err(SbxCallError::TooLarge) => return Err(TOO_LARGE),
        _ => return Err(FETCH_FAILED),
    }
    match host.verify_bundle(&bundle.0).await {
        Ok(true) => {}
        Ok(false) => return Err(NOT_VERIFIED),
        Err(_) => return Err(FETCH_FAILED),
    }
    let ours = format!("refs/sandboxes/{}/{}", way.name, other.branch);
    match host.fetch_bundle(&bundle.0, &other.branch, &ours).await {
        Ok(Some(fetched)) => Ok(Some(fetched)),
        _ => Err(FETCH_FAILED),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lost_clone_and_a_bundle_not_taken_are_said_in_their_own_words() {
        assert_eq!(
            said_lost("shop-api"),
            "The sandbox's copy of shop-api was lost and made again from this computer; what it held after the last turn is gone."
        );
        assert_eq!(
            TOO_LARGE,
            "the sandbox's commits were too large to bring back"
        );
        assert_eq!(NOT_VERIFIED, "the sandbox's commits did not verify");
        assert_eq!(BUNDLE_MAX, 2 * 1024 * 1024 * 1024);
    }
}
