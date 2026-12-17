//! The other repositories of a sandbox's set: where each is inside the
//! sandbox, and how sbx is given each one.
//!
//! The agent's own repository is the sandbox's clone, as for any worktree
//! agent. Each other one is given to `create` as an extra mount, read-only at
//! `/sources/<name>`, and cloned inside at `/home/agent/repos/<name>`, so no
//! folder of this computer is ever writable from the sandbox.

use std::path::{Path, PathBuf};
use std::time::Duration;

use helmsmith_protocol::ids::AgentId;

use super::back::{save, Brought, Way, Whose, BUSY, FETCH_FAILED};
use super::create::{exited_zero, git_args, InSandbox, NOT_COPIED};
use super::env::SbxConfig;
use super::runner::{args, call_sbx, SbxCall, SbxCallError, SbxOut, SBX_CALL_FOR, SBX_CREATE_FOR};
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

/// Said, as a start that failed, of another repository whose clone's place
/// inside holds a folder that is not a repository and is not empty (`{name}`
/// its copy's name; no path, nothing git said).
pub(super) const NOT_A_REPOSITORY: &str = "{name}'s folder inside the sandbox is not a repository";

/// The most of `rev-parse`'s and of `--show-prefix`'s answers that is read.
const ANSWER_MAX: usize = 4096;

/// The most of a bundle's header that is read for its capabilities.
const HEADER_MAX: u64 = 1024 * 1024;

/// git's exit status when it refuses (`fatal:`), as for a folder that is not
/// a repository or not there.
const GIT_REFUSED: i32 = 128;

/// [`SAID_LOST`] for the copy `repo`.
#[must_use]
pub fn said_lost(repo: &str) -> String {
    SAID_LOST.replace("{repo}", repo)
}

/// What one call inside has when it is made; `None`: it is not made.
pub(super) type CallFor<'a> = &'a (dyn Fn() -> Option<Duration> + Sync);

/// What one git command inside answered.
enum Asked {
    /// It exited 0: what it printed, trimmed.
    Said(String),
    /// git refused: it exited [`GIT_REFUSED`].
    Refused,
    /// sbx could not run it, ended it, or it exited with any other status.
    Failed,
}

/// One git command run in `folder` inside the sandbox `name`, its answer
/// kept up to [`ANSWER_MAX`], within `call_for`.
async fn ask_inside(
    file: &Path,
    config: &SbxConfig,
    (name, folder): (&str, &Path),
    git: &[&str],
    call_for: Duration,
) -> Asked {
    let answer = call_sbx(
        file,
        SbxCall {
            args: git_args(name, folder, git),
            cwd: config.paths.home.clone(),
            env: config.env.call_env(&[]),
            stdin: None,
            stdout: SbxOut::Keep { max: ANSWER_MAX },
            timeout: call_for,
        },
    )
    .await;
    match answer.map(|out| (out.code, out.stdout)) {
        Ok((Some(0), stdout)) => Asked::Said(String::from_utf8_lossy(&stdout).trim().to_owned()),
        Ok((Some(GIT_REFUSED), _)) => Asked::Refused,
        _ => Asked::Failed,
    }
}

/// What is at the place of a clone inside.
enum Place {
    /// The clone: git finds a repository whose top is the place.
    Clone,
    /// Nothing git can change to, or an empty folder (now removed).
    Lost,
    /// A folder that holds something and is not the clone: no repository,
    /// or inside another one.
    NotRepository,
    /// sbx did not let git answer.
    Unknown,
}

/// What is at the clone of `copy`'s place inside the sandbox `name`, asked
/// in `/home/agent`: `git -C /home/agent/repos/<copy> rev-parse
/// --show-prefix` exits 0 with nothing before the place for the clone; when
/// git refuses, `git -C <place> version`, which runs only when git can change
/// to the place, tells a folder there from none. A folder there that is not
/// the clone is removed when it is empty ([`removed_if_empty`]), and is then
/// lost. Each call inside has [`SbxConfig::others_call_for`].
async fn place_of(file: &Path, config: &SbxConfig, name: &str, copy: &str) -> Place {
    let call_for = || Some(config.others_call_for);
    match seen_at(file, config, (name, copy), &call_for).await {
        Place::NotRepository if removed_if_empty(file, config, name, &inside_clone(copy)).await => {
            Place::Lost
        }
        seen => seen,
    }
}

/// [`place_of`] without the removal: a folder there that is not the clone,
/// empty or not, is [`Place::NotRepository`]. Each call inside has what
/// `call_for` gives when it is made; none is made when it gives nothing, and
/// the place is then [`Place::Unknown`].
async fn seen_at(
    file: &Path,
    config: &SbxConfig,
    (name, copy): (&str, &str),
    call_for: CallFor<'_>,
) -> Place {
    let inside = inside_clone(copy);
    let place = inside.to_string_lossy();
    let at = (name, Path::new(SANDBOX_HOME));
    let git = ["-C", place.as_ref(), "rev-parse", "--show-prefix"];
    let Some(left) = call_for() else {
        return Place::Unknown;
    };
    match ask_inside(file, config, at, &git, left).await {
        Asked::Said(prefix) if prefix.is_empty() => Place::Clone,
        Asked::Said(_) => Place::NotRepository,
        Asked::Failed => Place::Unknown,
        Asked::Refused => {
            let Some(left) = call_for() else {
                return Place::Unknown;
            };
            match ask_inside(file, config, at, &["-C", place.as_ref(), "version"], left).await {
                Asked::Said(_) => Place::NotRepository,
                Asked::Refused => Place::Lost,
                Asked::Failed => Place::Unknown,
            }
        }
    }
}

/// Whether the place of the clone of `copy` inside the sandbox `name`, which
/// must be running, is verifiably absent: git cannot change to it, and `test
/// -d <clones> -a -x <clones> -a ! -e <place>` exits 0, so the folder of the
/// clones is there and can be searched (a folder there that git cannot read
/// is there, and one in a folder that cannot be searched is not known to be
/// gone). Only asks; a folder there, empty, unreadable or not, is not called
/// gone, and nothing is removed. Each call inside has what `call_for` gives
/// when it is made (the close's own bound); none is made when it gives
/// nothing, and the clone is then not called gone.
pub(super) async fn clone_is_gone(
    file: &Path,
    config: &SbxConfig,
    (name, copy): (&str, &str),
    call_for: CallFor<'_>,
) -> bool {
    if !matches!(
        seen_at(file, config, (name, copy), call_for).await,
        Place::Lost
    ) {
        return false;
    }
    let Some(left) = call_for() else {
        return false;
    };
    let place = inside_clone(copy);
    let place = place.to_string_lossy();
    let answer = call_sbx(
        file,
        SbxCall {
            args: args(&[
                "exec",
                "-w",
                SANDBOX_HOME,
                name,
                "--",
                "test",
                "-d",
                SANDBOX_REPOS,
                "-a",
                "-x",
                SANDBOX_REPOS,
                "-a",
                "!",
                "-e",
                &place,
            ]),
            cwd: config.paths.home.clone(),
            env: config.env.call_env(&[]),
            stdin: None,
            stdout: SbxOut::Drop,
            timeout: left,
        },
    )
    .await;
    exited_zero(&answer)
}

/// `rmdir <place>` inside the sandbox `name`, run in `/home/agent`: whether
/// it exited 0. `rmdir` removes only a folder that holds nothing, so a folder
/// that holds anything (and a call sbx did not answer) stays as it was.
async fn removed_if_empty(file: &Path, config: &SbxConfig, name: &str, place: &Path) -> bool {
    let place = place.to_string_lossy();
    let answer = call_sbx(
        file,
        SbxCall {
            args: args(&["exec", "-w", SANDBOX_HOME, name, "--", "rmdir", &place]),
            cwd: config.paths.home.clone(),
            env: config.env.call_env(&[]),
            stdin: None,
            stdout: SbxOut::Drop,
            timeout: SBX_CALL_FOR,
        },
    )
    .await;
    exited_zero(&answer)
}

/// The commit this computer holds for `other`'s branch in the sandbox
/// `name`: `refs/sandboxes/<name>/<branch>` when it holds commits the branch
/// lacks (it is neither the branch's commit nor one of its ancestors), else
/// the branch's; else the line that says why not.
async fn commit_here(config: &SbxConfig, name: &str, other: &OtherFile) -> Result<String, String> {
    let env = config.env.call_env(&[]);
    let host = HostGit::open(&other.repository, Some(env.as_slice()))
        .await
        .map_err(|unguarded| unguarded.line().to_owned())?;
    let not_copied = || NOT_COPIED.replace("{name}", &other.name);
    let waiting = host
        .ref_commit(&format!("refs/sandboxes/{name}/{}", other.branch))
        .await
        .map_err(|_| not_copied())?;
    if let Some(waiting) = waiting {
        let on_branch = host
            .is_on_branch(&waiting, &other.branch)
            .await
            .map_err(|_| not_copied())?;
        if !on_branch {
            return Ok(waiting);
        }
    }
    match host.branch_commit(&other.branch).await {
        Ok(Some(commit)) => Ok(commit),
        _ => Err(not_copied()),
    }
}

/// Whether the clone of `copy` inside the sandbox `name` is lost, to be made
/// again ([`place_of`]).
///
/// # Errors
/// A refusal as a start that failed is refused when the place holds a
/// folder that is not a repository and is not empty ([`NOT_A_REPOSITORY`]),
/// or saying the copy could not be copied when sbx does not let git say what
/// is there.
async fn is_lost(
    file: &Path,
    config: &SbxConfig,
    name: &str,
    copy: &str,
    id: AgentId,
) -> Result<bool, SandboxRefusal> {
    match place_of(file, config, name, copy).await {
        Place::Clone => Ok(false),
        Place::Lost => Ok(true),
        Place::NotRepository => {
            tracing::warn!(agent_id = %id, "another repository's place in a sandbox holds a folder that is not a repository");
            let line = NOT_A_REPOSITORY.replace("{name}", copy);
            Err(refused(START_FAILED, &line))
        }
        Place::Unknown => {
            tracing::warn!(agent_id = %id, "another repository's clone in a sandbox could not be asked about");
            let line = NOT_COPIED.replace("{name}", copy);
            Err(refused(START_FAILED, &line))
        }
    }
}

/// Clones `other` again inside the sandbox `name`, from its source, at the
/// commit [`commit_here`] gives, with `identity`; the line that says why not.
async fn remake(
    file: &Path,
    config: &SbxConfig,
    name: &str,
    other: &OtherFile,
    identity: &Identity,
) -> Result<(), String> {
    let from = commit_here(config, name, other).await?;
    let cwd = config.paths.home.clone();
    let inside = InSandbox {
        file,
        config,
        cwd: &cwd,
        name,
    };
    inside
        .clone_other(identity, &other.name, &other.branch, &from)
        .await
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

/// Before a turn, in the running sandbox: each other clone that is not at its
/// place, or whose place is an empty folder ([`place_of`]), is cloned again
/// from its source and switched to its branch at the commit this computer
/// holds for it: the commit of
/// `refs/sandboxes/<sandbox name>/<branch>` when that ref holds commits the
/// branch lacks, else the branch's, resolved on this computer and given
/// inside as an id (`switch -C <branch> <id>`, as the making does): the clone
/// of a path copies every object of its source, so the commit is there though
/// no ref inside names it. The clone gets the person's identity, as the
/// making gives it; its `remade` is set and the file saved. With no other
/// repository, nothing runs.
///
/// # Errors
/// A refusal as a start that failed is refused, saying the copy's name (or
/// that the file could not be written), when a step fails, when the place
/// holds a folder that is not a repository ([`NOT_A_REPOSITORY`]), or when
/// sbx does not let git say what is there; the caller stops the sandbox. A
/// place that is a folder holding something is never cloned into.
pub async fn keep_clones(
    file: &Path,
    config: &SbxConfig,
    state: &mut AgentFile,
    id: AgentId,
) -> Result<(), SandboxRefusal> {
    let name = state.name.clone();
    let mut known_identity = None;
    for at in 0..state.others.len() {
        let Some(other) = state.others.get(at).cloned() else {
            continue;
        };
        if !is_lost(file, config, &name, &other.name, id).await? {
            continue;
        }
        let identity = match known_identity.take() {
            Some(identity) => identity,
            None => identity_of(config, state).await,
        };
        let made = remake(file, config, &name, &other, &identity).await;
        known_identity = Some(identity);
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

/// After a turn: each other repository brought back in order, its bundle
/// taken under its own repository's lock ([`bring_back_other`]); the
/// sentences to say, a lost clone's ([`SAID_LOST`]) before its repository's,
/// and each `remade` cleared and the file saved. With no other repository,
/// nothing runs.
pub async fn bring_back_others(
    file: &Path,
    config: &SbxConfig,
    locks: &RepoLocks,
    paths: &Paths,
    id: AgentId,
    state: &mut AgentFile,
) -> Vec<String> {
    let ways = Ways {
        file,
        config,
        locks,
        paths,
        id,
    };
    ways.bring_back_each(state, true).await.0
}

/// At a close: each other repository brought back as after a turn
/// ([`bring_back_others`]), but no sentence is said and each `remade` stays
/// for the next turn to say. What each way back did, in the file's order.
pub(super) async fn bring_back_others_at_close(
    file: &Path,
    config: &SbxConfig,
    locks: &RepoLocks,
    paths: &Paths,
    id: AgentId,
    state: &mut AgentFile,
) -> Vec<Brought> {
    let ways = Ways {
        file,
        config,
        locks,
        paths,
        id,
    };
    ways.bring_back_each(state, false).await.1
}

/// What the ways back of the other repositories share.
struct Ways<'a> {
    file: &'a Path,
    config: &'a SbxConfig,
    locks: &'a RepoLocks,
    paths: &'a Paths,
    id: AgentId,
}

impl Ways<'_> {
    /// Each other repository brought back in order: the sentences to say,
    /// and what each way back did. With `say_lost`, a lost clone's sentence
    /// comes before its repository's and its `remade` is cleared, the file
    /// saved.
    async fn bring_back_each(
        &self,
        state: &mut AgentFile,
        say_lost: bool,
    ) -> (Vec<String>, Vec<Brought>) {
        let (file, config, paths, id) = (self.file, self.config, self.paths, self.id);
        let mut said = Vec::new();
        let mut brought = Vec::new();
        for at in 0..state.others.len() {
            let Some(other) = state.others.get(at).cloned() else {
                continue;
            };
            if say_lost && other.remade {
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
            let (done, line) = bring_back_other(&way, self.locks, state, at, &other).await;
            brought.push(done);
            said.extend(line);
        }
        (said, brought)
    }
}

/// One other repository's way back: the guarded git (with the alternates
/// refusal) and a bundle of what is new in the branch inside
/// ([`bundle_new`]), made without this computer's lock; then, under that
/// repository's lock, the bundle verified and fetched into
/// `refs/sandboxes/<sandbox name>/<branch>` ([`take_bundle`]) and
/// [`Way::move_to`] over that repository's `last_fetch` and `moving_to`.
async fn bring_back_other(
    way: &Way<'_>,
    locks: &RepoLocks,
    state: &mut AgentFile,
    at: usize,
    other: &OtherFile,
) -> (Brought, Option<String>) {
    let host = match way.guarded(&other.repository).await {
        Ok(host) => host,
        Err(line) => return way.not_copied(&line),
    };
    let bundle = match bundle_new(way, &host, other).await {
        Ok(Some(bundle)) => bundle,
        Ok(None) => return (Brought::Same, None),
        Err(line) => return way.not_copied(line),
    };
    let Some(held) = locks
        .lock_within(&other.repository, way.config.repo_wait)
        .await
    else {
        return way.not_copied(BUSY);
    };
    let outcome = match take_bundle(way, &host, other, &bundle).await {
        Ok(fetched) => way.move_to(&host, state, Whose::Other(at), fetched).await,
        Err(line) => way.not_copied(line),
    };
    drop(held);
    outcome
}

/// The bundle file of an agent, removed when this is dropped, however the
/// way back ends. The removal blocks its thread, as long as one file's
/// removal takes.
struct BundleFile(PathBuf);

impl Drop for BundleFile {
    fn drop(&mut self) {
        // A file that is not there was never made.
        let _ = std::fs::remove_file(&self.0);
    }
}

/// A bundle of what is new in `other`'s branch inside since its
/// `last_fetch` (all of the branch when there is none): `None` when the
/// branch inside is at `last_fetch` or behind it (an ancestor of it this
/// computer holds), so it holds nothing this computer lacks. Written to
/// `<home>/sandboxes/<agent id>.bundle` ([`state::bundle_of`], any file left
/// there first removed), at most `bundle_max` bytes, and refused when its
/// header carries a filter; removed when it is dropped. The line that says
/// why not.
async fn bundle_new(
    way: &Way<'_>,
    host: &HostGit,
    other: &OtherFile,
) -> Result<Option<BundleFile>, &'static str> {
    let (file, config) = (way.file, way.config);
    let inside = inside_clone(&other.name);
    let head = format!("refs/heads/{}", other.branch);
    let verify = format!("{head}^{{commit}}");
    let git = ["rev-parse", "--verify", verify.as_str()];
    let at = (way.name.as_str(), inside.as_path());
    let commit = match ask_inside(file, config, at, &git, config.others_call_for).await {
        Asked::Said(commit) if is_commit_id(&commit) => commit,
        _ => return Err(FETCH_FAILED),
    };
    if let Some(last) = &other.last_fetch {
        if *last == commit || host.is_ancestor(&commit, last).await.unwrap_or(false) {
            return Ok(None);
        }
    }
    let range = match &other.last_fetch {
        Some(last) => format!("{last}..{head}"),
        None => head,
    };
    let bundle = BundleFile(state::bundle_of(way.paths, way.id));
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
    if carries_filter(&bundle.0).await {
        return Err(NOT_VERIFIED);
    }
    Ok(Some(bundle))
}

/// Whether the bundle's header may carry a `@filter` capability: true for a
/// line of it that is one, and for a header whose first empty line is not
/// read within [`HEADER_MAX`] bytes (cut, too long, or not read at all). git
/// verifies a filtered bundle though it lacks objects, and its fetch leaves
/// part of them behind.
async fn carries_filter(bundle: &Path) -> bool {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
    let Ok(opened) = tokio::fs::File::open(bundle).await else {
        return true;
    };
    let mut lines = BufReader::new(opened.take(HEADER_MAX)).split(b'\n');
    while let Ok(Some(line)) = lines.next_segment().await {
        if line.is_empty() {
            return false;
        }
        if line.starts_with(b"@filter") {
            return true;
        }
    }
    true
}

/// The commit of `other`'s branch in `bundle`, fetched here into
/// `refs/sandboxes/<sandbox name>/<branch>` once git verifies the bundle;
/// what that ref held is kept first, and stays kept only when the fetch
/// rewound it ([`Way::keep_waiting`]). The line that says why not.
async fn take_bundle(
    way: &Way<'_>,
    host: &HostGit,
    other: &OtherFile,
    bundle: &BundleFile,
) -> Result<String, &'static str> {
    match host.verify_bundle(&bundle.0).await {
        Ok(true) => {}
        Ok(false) => return Err(NOT_VERIFIED),
        Err(_) => return Err(FETCH_FAILED),
    }
    let ours = format!("refs/sandboxes/{}/{}", way.name, other.branch);
    let kept = way.keep_waiting(host).await?;
    let fetched = host.fetch_bundle(&bundle.0, &other.branch, &ours).await;
    way.drop_kept_if_reached(host, kept).await;
    match fetched {
        Ok(Some(fetched)) => Ok(fetched),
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
        assert_eq!(
            NOT_A_REPOSITORY.replace("{name}", "shop-api"),
            "shop-api's folder inside the sandbox is not a repository"
        );
        assert_eq!(BUNDLE_MAX, 2 * 1024 * 1024 * 1024);
    }
}
