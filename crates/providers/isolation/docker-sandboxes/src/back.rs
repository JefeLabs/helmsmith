//! A turn's way back: the sandbox is stopped when the turn did not end by
//! itself, the agent's branch is fetched from it and moved here from where
//! the daemon left it, the record is read, and sbx stops using the key.
//!
//! The fetch never uses the remote sbx wrote into the repository: anything
//! that can write the repository's configuration can rewrite it. The daemon
//! gives git the address `/sandbox/<name>` and its own `--upload-pack` words,
//! and every git call goes through [`HostGit`] with its guards.

use std::fmt;
use std::path::Path;
use std::time::Duration;

use helmsmith_protocol::ids::AgentId;
use tokio::time::Instant;

use super::create::{exited_zero, start_args, stop_args, BORROWS_OBJECTS};
use super::env::{SbxConfig, System};
use super::others::bring_back_others;
use super::record::{read_totals, turn_record, with_sandbox_name, HostTotal};
use super::runner::{args, call_sbx, SbxCall, SbxCallError, SbxOut, SbxOutput, SBX_CALL_FOR};
use super::state::{self, AgentFile};
use helmsmith_contracts::isolation::{SandboxTurnEnd, ToolRecord, SANDBOX_STOP_GRACE};
use helmsmith_kernel::git::HostGit;
use helmsmith_kernel::paths::Paths;
use helmsmith_kernel::repo_lock::RepoLocks;

/// What the stop of a daemon that is stopping gives sbx's `stop`, and what
/// it leaves of the adapter's bound (the service's `AFTER_TURN_WHEN_STOPPING`
/// less a margin) for the removals before it
/// (`SbxConfig::stopping_stop_for` in production).
pub const STOPPING_STOP_FOR: Duration = Duration::from_millis(1000);

/// How long after a turn whose clearing up was refused the clearing up is
/// tried again: the stop's grace and five seconds more
/// (`SbxConfig::clean_again_after` in production).
pub const CLEAN_AGAIN_AFTER: Duration = SANDBOX_STOP_GRACE.saturating_add(Duration::from_secs(5));

/// All the clearing up again has, the wait for the repository's lock and
/// every call included (`SbxConfig::clean_again_for` in production).
pub const CLEAN_AGAIN_FOR: Duration = Duration::from_secs(45);

/// Said in the turn's record, never to the conversation, when the way back
/// moved the branch here or found it as it was.
pub const SAID_BROUGHT: &str = "Its branch {branch} is on this computer.";

/// Said when this computer's branch moved or is checked out: the sandbox's
/// commits stay under their own ref.
pub const SAID_LEFT: &str = "This computer's {branch} has changed or is checked out, so the sandbox's commits were not put on it. They are under refs/sandboxes/{name}/{branch}.";

/// Said when the sandbox's commits could not be copied here.
pub const SAID_NOT_COPIED: &str = "The sandbox's commits on {branch} could not be copied to this computer: {line}. SmithAgents tries again after the next turn and when the agent is closed.";

/// Said when the daemon does not know where it last left the branch.
pub const SAID_CANNOT_TELL: &str = "SmithAgents cannot tell where it last left this computer's {branch}, so the sandbox's commits were not put on it. They are under refs/sandboxes/{name}/{branch}.";

/// [`SAID_LEFT`] for another repository of the set, `{repo}` its copy's name.
pub const SAID_LEFT_IN: &str = "This computer's {branch} in {repo} has changed or is checked out, so the sandbox's commits were not put on it. They are under refs/sandboxes/{name}/{branch} there.";

/// [`SAID_NOT_COPIED`] for another repository of the set.
pub const SAID_NOT_COPIED_IN: &str = "The sandbox's commits on {branch} in {repo} could not be copied to this computer: {line}. SmithAgents tries again after the next turn and when the agent is closed.";

/// [`SAID_CANNOT_TELL`] for another repository of the set.
pub const SAID_CANNOT_TELL_IN: &str = "SmithAgents cannot tell where it last left this computer's {branch} in {repo}, so the sandbox's commits were not put on it. They are under refs/sandboxes/{name}/{branch} there.";

pub(super) const BUSY: &str = "its repository was busy";
pub(super) const FETCH_FAILED: &str = "the fetch from the sandbox failed";
const NOT_KEPT: &str = "the commits already waiting on this computer could not be kept first";
const START_FAILED: &str = "its sandbox could not be started";
const GIT_FOLDER_UNREAD: &str = "the repository's git folder could not be read";
const ADDRESS_UNASKED: &str = "git could not ask for the sandbox's address";
const BRANCH_UNREAD: &str = "git could not read this computer's branch";
const FILE_NOT_WRITTEN: &str = "its file could not be written";
const REWRITTEN: &str = "this repository's git configuration rewrites the sandbox's address";
const ONLY_MACOS: &str = "SmithAgents knows Docker Sandboxes' address only on macOS";
const NO_HOME: &str = "SmithAgents does not know this computer's home folder";
const NOT_STOPPED: &str = "its sandbox could not be stopped";
const BRANCH_NOT_HERE: &str = "its branch is not on this computer";
pub(super) const NOT_TEXT: &str = "a path SmithAgents must give git is not valid text";

/// `template` with each `{key}` of `values` filled in one pass from the left,
/// so a value that looks like a key is never filled again.
fn fill(template: &str, values: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    'scan: while !rest.is_empty() {
        for (key, value) in values {
            if let Some(after) = rest.strip_prefix(key) {
                out.push_str(value);
                rest = after;
                continue 'scan;
            }
        }
        let mut chars = rest.chars();
        if let Some(c) = chars.next() {
            out.push(c);
        }
        rest = chars.as_str();
    }
    out
}

/// `SAID_LEFT` for `branch` and the sandbox `name`.
#[must_use]
pub fn said_left(branch: &str, name: &str) -> String {
    fill(SAID_LEFT, &[("{branch}", branch), ("{name}", name)])
}

/// `SAID_BROUGHT` for `branch`.
#[must_use]
pub fn said_brought(branch: &str) -> String {
    fill(SAID_BROUGHT, &[("{branch}", branch)])
}

/// `SAID_NOT_COPIED` for `branch`, with `line` as the reason.
#[must_use]
pub fn said_not_copied(branch: &str, line: &str) -> String {
    fill(SAID_NOT_COPIED, &[("{branch}", branch), ("{line}", line)])
}

/// `SAID_CANNOT_TELL` for `branch` and the sandbox `name`.
#[must_use]
pub fn said_cannot_tell(branch: &str, name: &str) -> String {
    fill(SAID_CANNOT_TELL, &[("{branch}", branch), ("{name}", name)])
}

/// The sentence `template` for another repository: `branch`, the copy's
/// name `repo`, the sandbox `name` and the reason `line`, each filled once.
#[must_use]
pub fn said_in(template: &str, branch: &str, repo: &str, name: &str, line: &str) -> String {
    fill(
        template,
        &[
            ("{branch}", branch),
            ("{repo}", repo),
            ("{name}", name),
            ("{line}", line),
        ],
    )
}

/// `word` quoted for the shell git hands the command to.
fn quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', "'\\''"))
}

/// sbx's command for the sandbox `name`, in the words sbx writes as its
/// remote's `uploadpack`: `env -u DOCKER_SANDBOXES_APP_NAME
/// DOCKER_SANDBOXES_API='<socket>' '<sbx file>' --no-input upload-pack
/// '<name>'`, each word quoted for the shell. `--no-input` stands between the
/// sbx file and `upload-pack`, where sbx takes it. The socket is under the
/// person's home and its place is macOS's: on another system, without a
/// home, or when the home's or the file's path is not valid text (a changed
/// path would name another file), there are no words.
#[must_use]
pub fn upload_pack_command(
    system: System,
    file: &Path,
    name: &str,
    user_home: Option<&Path>,
) -> Option<String> {
    if system != System::MacOs {
        return None;
    }
    let socket = user_home?
        .join("Library/Application Support/com.docker.sandboxes/sandboxes/sandboxd/sandboxd.sock");
    Some(format!(
        "env -u DOCKER_SANDBOXES_APP_NAME DOCKER_SANDBOXES_API={} {} --no-input upload-pack {}",
        quote(socket.to_str()?),
        quote(file.to_str()?),
        quote(name)
    ))
}

/// The line that says why [`upload_pack_command`] gave no words.
pub(super) fn why_no_words(system: System, user_home: Option<&Path>) -> &'static str {
    if system != System::MacOs {
        ONLY_MACOS
    } else if user_home.is_none() {
        NO_HOME
    } else {
        NOT_TEXT
    }
}

/// What the way back did with the agent's branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Brought {
    /// The branch here is already where the sandbox's is (or a folder agent
    /// has none).
    Same,
    /// The branch was moved to the sandbox's head.
    Moved,
    /// The branch here moved or is checked out: left alone, said.
    Left,
    /// The sandbox's commits could not be copied here: said.
    NotCopied,
    /// The daemon cannot tell where it last left the branch: not moved, said.
    CannotTell,
}

/// One call of sbx for the way back, in the daemon's home with sbx's
/// environment, its stdout dropped. What it answered, or why it did not.
pub(super) async fn call_answer(
    file: &Path,
    config: &SbxConfig,
    words: Vec<String>,
    timeout: Duration,
) -> Result<SbxOutput, SbxCallError> {
    call_sbx(
        file,
        SbxCall {
            args: words,
            cwd: config.paths.home.clone(),
            env: config.env.call_env(&[]),
            stdin: None,
            stdout: SbxOut::Drop,
            timeout,
        },
    )
    .await
}

/// [`call_answer`]: whether it exited 0.
pub(super) async fn call(
    file: &Path,
    config: &SbxConfig,
    words: Vec<String>,
    timeout: Duration,
) -> bool {
    exited_zero(&call_answer(file, config, words, timeout).await)
}

/// How a call under the repository's lock ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockedUntil {
    Answered(bool),
    /// The lock was not had before the deadline or the configured wait:
    /// nothing was run.
    Busy,
    /// The lock was had (a folder agent has none), but the deadline had
    /// passed: nothing was run. [`locked_call`] is given the whole of a wait
    /// and a call, so it never answers this.
    NoTimeLeft,
}

/// `words` under the agent's repository's lock (a folder agent has none),
/// waited for as long as the configuration says: [`locked_call_until`] with
/// the wait and an ordinary call's bound to spend.
pub(super) async fn locked_call(
    file: &Path,
    config: &SbxConfig,
    locks: &RepoLocks,
    state: &AgentFile,
    words: Vec<String>,
) -> LockedUntil {
    let until = Instant::now() + config.repo_wait + SBX_CALL_FOR;
    locked_call_until(file, config, locks, state, words, until).await
}

/// As [`locked_call`], with everything it has (the lock's wait, then the
/// call) bounded by what is left before `until`: the wait is at most
/// `repo_wait`, the call at most [`SBX_CALL_FOR`]. A call with nothing left
/// is not made.
pub async fn locked_call_until(
    file: &Path,
    config: &SbxConfig,
    locks: &RepoLocks,
    state: &AgentFile,
    words: Vec<String>,
    until: Instant,
) -> LockedUntil {
    let held = match &state.repository {
        Some(repository) => {
            let wait = until
                .saturating_duration_since(Instant::now())
                .min(config.repo_wait);
            match locks.lock_within(repository, wait).await {
                Some(held) => Some(held),
                None => return LockedUntil::Busy,
            }
        }
        None => None,
    };
    let left = until
        .saturating_duration_since(Instant::now())
        .min(SBX_CALL_FOR);
    if left.is_zero() {
        return LockedUntil::NoTimeLeft;
    }
    let answered = call(file, config, words, left).await;
    drop(held);
    LockedUntil::Answered(answered)
}

/// The agent's file, written; logged by agent id when it cannot be.
pub(super) async fn save(paths: &Paths, id: AgentId, state: &AgentFile) -> bool {
    let written = state::write(paths, id, state).await.is_ok();
    if !written {
        tracing::warn!(agent_id = %id, "an agent's sandbox file could not be written");
    }
    written
}

/// Whose branch a way back moves: the agent's own repository's, or that of
/// the other repository at this place in the file's `others`. The move reads
/// and writes that repository's `last_fetch` and `moving_to` alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Whose {
    Own,
    Other(usize),
}

/// `whose` `last_fetch` and `moving_to` in `state`; none for another
/// repository the file does not hold.
fn marks_of(state: &AgentFile, whose: Whose) -> (Option<String>, Option<String>) {
    match whose {
        Whose::Own => (state.last_fetch.clone(), state.moving_to.clone()),
        Whose::Other(at) => state.others.get(at).map_or((None, None), |other| {
            (other.last_fetch.clone(), other.moving_to.clone())
        }),
    }
}

/// Sets `whose` `last_fetch` and `moving_to` in `state`.
fn put_marks(
    state: &mut AgentFile,
    whose: Whose,
    last_fetch: Option<String>,
    moving_to: Option<String>,
) {
    let marks = match whose {
        Whose::Own => Some((&mut state.last_fetch, &mut state.moving_to)),
        Whose::Other(at) => state
            .others
            .get_mut(at)
            .map(|other| (&mut other.last_fetch, &mut other.moving_to)),
    };
    if let Some((last, moving)) = marks {
        *last = last_fetch;
        *moving = moving_to;
    }
}

/// One way back of one repository of an agent: what its steps share.
/// `repo` is the copy's name for another repository of the set, whose
/// sentences name it; `None` for the agent's own.
pub(super) struct Way<'a> {
    pub(super) file: &'a Path,
    pub(super) config: &'a SbxConfig,
    pub(super) paths: &'a Paths,
    pub(super) id: AgentId,
    pub(super) name: String,
    pub(super) branch: String,
    pub(super) repo: Option<String>,
}

impl Way<'_> {
    pub(super) fn not_copied(&self, line: &str) -> (Brought, Option<String>) {
        let said = match &self.repo {
            None => said_not_copied(&self.branch, line),
            Some(repo) => said_in(SAID_NOT_COPIED_IN, &self.branch, repo, &self.name, line),
        };
        (Brought::NotCopied, Some(said))
    }

    fn left(&self) -> (Brought, Option<String>) {
        let said = match &self.repo {
            None => said_left(&self.branch, &self.name),
            Some(repo) => said_in(SAID_LEFT_IN, &self.branch, repo, &self.name, ""),
        };
        (Brought::Left, Some(said))
    }

    fn cannot_tell(&self) -> (Brought, Option<String>) {
        let said = match &self.repo {
            None => said_cannot_tell(&self.branch, &self.name),
            Some(repo) => said_in(SAID_CANNOT_TELL_IN, &self.branch, repo, &self.name, ""),
        };
        (Brought::CannotTell, Some(said))
    }

    /// The guarded git over `repository`, which must borrow no other
    /// repository's objects; else the line that says why not.
    pub(super) async fn guarded(&self, repository: &Path) -> Result<HostGit, String> {
        let env = self.config.env.call_env(&[]);
        let host = HostGit::open(repository, Some(env.as_slice()))
            .await
            .map_err(|unguarded| unguarded.line().to_owned())?;
        match host.borrows_objects().await {
            Ok(false) => Ok(host),
            Ok(true) => Err(BORROWS_OBJECTS.to_owned()),
            Err(_) => Err(GIT_FOLDER_UNREAD.to_owned()),
        }
    }

    /// The guarded git, and the words of the fetch's command, once every
    /// check that comes before a fetch has passed; else the line that says
    /// why not.
    async fn open(&self, repository: &Path) -> Result<(HostGit, String), String> {
        let host = self.guarded(repository).await?;
        let home = self.config.env.user_home();
        let Some(words) = upload_pack_command(self.config.system, self.file, &self.name, home)
        else {
            return Err(why_no_words(self.config.system, home).to_owned());
        };
        match host.sandbox_address(&words, &self.name).await {
            Ok(true) => Ok((host, words)),
            Ok(false) => Err(REWRITTEN.to_owned()),
            Err(_) => Err(ADDRESS_UNASKED.to_owned()),
        }
    }

    /// Before a fetch into this way's waiting ref
    /// (`refs/sandboxes/<name>/<branch>`): the commit it holds, kept first
    /// under `refs/sandboxes/<name>/kept/<n>/<branch>` ([`HostGit::keep_ref`])
    /// so that no fetch rewinds it away, with that ref; `None` when there is
    /// no waiting ref. The line that says why not.
    pub(super) async fn keep_waiting(
        &self,
        host: &HostGit,
    ) -> Result<Option<(String, String)>, &'static str> {
        let ours = format!("refs/sandboxes/{}/{}", self.name, self.branch);
        match host.ref_commit(&ours).await {
            Ok(None) => Ok(None),
            Ok(Some(commit)) => match host.keep_ref(&self.name, &self.branch, &commit).await {
                Ok(kept) => Ok(Some((kept, commit))),
                Err(_) => Err(NOT_KEPT),
            },
            Err(_) => Err(NOT_KEPT),
        }
    }

    /// After the fetch, whatever it did: the ref [`Way::keep_waiting`] made
    /// is deleted again when the waiting ref still reaches its commit (the
    /// fetch moved it on, or left it), so only a commit a fetch rewound away
    /// stays kept. A ref that cannot be deleted stays, which loses nothing.
    pub(super) async fn drop_kept_if_reached(
        &self,
        host: &HostGit,
        kept: Option<(String, String)>,
    ) {
        let Some((reference, commit)) = kept else {
            return;
        };
        let ours = format!("refs/sandboxes/{}/{}", self.name, self.branch);
        let reached = match host.ref_commit(&ours).await {
            Ok(Some(now)) => {
                now == commit || host.is_ancestor(&commit, &now).await.unwrap_or(false)
            }
            _ => false,
        };
        if reached {
            // A kept ref left behind holds a commit the waiting ref reaches.
            let _ = host.delete_kept_at(&reference, &commit).await;
        }
    }

    /// The commit of the sandbox's branch, fetched; when the first fetch
    /// fails and `start_if_stopped`, after one start of the sandbox. The line
    /// that says why not: the start's, when it failed, else the fetch's.
    async fn fetch(
        &self,
        host: &HostGit,
        words: &str,
        start_if_stopped: bool,
    ) -> Result<String, &'static str> {
        if let Ok(Some(commit)) = host
            .fetch_sandbox_branch(words, &self.name, &self.branch)
            .await
        {
            return Ok(commit);
        }
        if !start_if_stopped {
            return Err(FETCH_FAILED);
        }
        // Not through `start_sandbox`, which takes the lock this holds.
        if !call(self.file, self.config, start_args(&self.name), SBX_CALL_FOR).await {
            return Err(START_FAILED);
        }
        match host
            .fetch_sandbox_branch(words, &self.name, &self.branch)
            .await
        {
            Ok(Some(commit)) => Ok(commit),
            _ => Err(FETCH_FAILED),
        }
    }

    /// Puts `whose` branch at `fetched` when it is where the daemon left it
    /// and no worktree has it, reading and writing that repository's
    /// `last_fetch` and `moving_to`; the whole file is written before the
    /// move and after it.
    pub(super) async fn move_to(
        &self,
        host: &HostGit,
        state: &mut AgentFile,
        whose: Whose,
        fetched: String,
    ) -> (Brought, Option<String>) {
        let here = match host.branch_commit(&self.branch).await {
            Ok(Some(here)) => here,
            Ok(None) => return self.not_copied(BRANCH_NOT_HERE),
            Err(_) => return self.not_copied(BRANCH_UNREAD),
        };
        let (last_fetch, moving_to) = marks_of(state, whose);
        let Some(last_fetch) = last_fetch else {
            return self.cannot_tell();
        };
        if fetched == here {
            if last_fetch != here || moving_to.is_some() {
                put_marks(state, whose, Some(here), None);
                if !save(self.paths, self.id, state).await {
                    return self.not_copied(FILE_NOT_WRITTEN);
                }
            }
            return (Brought::Same, None);
        }
        let left_here = last_fetch == here || moving_to.as_deref() == Some(&here);
        // A branch that cannot be asked about is taken as checked out.
        let held_elsewhere = host.branch_checked_out(&self.branch).await.unwrap_or(true);
        if !left_here || held_elsewhere {
            return self.left();
        }
        put_marks(
            state,
            whose,
            Some(last_fetch.clone()),
            Some(fetched.clone()),
        );
        if !save(self.paths, self.id, state).await {
            put_marks(state, whose, Some(last_fetch), moving_to);
            return self.not_copied(FILE_NOT_WRITTEN);
        }
        if host
            .move_branch(&self.branch, &fetched, &here)
            .await
            .is_ok()
        {
            put_marks(state, whose, Some(fetched), None);
            // A file not written leaves `moving_to`, which keeps the move
            // movable again.
            save(self.paths, self.id, state).await;
            (Brought::Moved, None)
        } else {
            // The branch moved between the read and the move.
            put_marks(state, whose, Some(last_fetch), None);
            save(self.paths, self.id, state).await;
            self.left()
        }
    }
}

/// Fetches the sandbox's branch and moves this computer's branch to it when
/// the branch is where the daemon left it and no worktree has it checked out.
/// For a worktree agent only (its file names a repository and a branch); a
/// folder agent is `Same`. The repository's lock is taken here, waited for as
/// long as the configuration says, and held for the guards' checks, the
/// fetch, the start it may need and the move. Gives what was done and, when
/// something is to be said, the sentence (not masked: its home is not
/// written).
///
/// Every step goes through one guarded [`HostGit`]. The address question and
/// the alternates refusal come before the fetch, so nothing is fetched when
/// either says no. With `start_if_stopped`, a fetch that fails is tried again
/// once after `run -d`.
pub async fn bring_back(
    file: &Path,
    config: &SbxConfig,
    locks: &RepoLocks,
    paths: &Paths,
    id: AgentId,
    state: &mut AgentFile,
    start_if_stopped: bool,
) -> (Brought, Option<String>) {
    let (Some(repository), Some(branch)) = (state.repository.clone(), state.branch.clone()) else {
        return (Brought::Same, None);
    };
    let way = Way {
        file,
        config,
        paths,
        id,
        name: state.name.clone(),
        branch,
        repo: None,
    };
    let Some(held) = locks.lock_within(&repository, config.repo_wait).await else {
        return way.not_copied(BUSY);
    };
    let outcome = match way.open(&repository).await {
        Err(line) => way.not_copied(&line),
        Ok((host, words)) => match way.keep_waiting(&host).await {
            Err(line) => way.not_copied(line),
            Ok(kept) => {
                let fetched = way.fetch(&host, &words, start_if_stopped).await;
                way.drop_kept_if_reached(&host, kept).await;
                match fetched {
                    Err(line) => way.not_copied(line),
                    Ok(fetched) => way.move_to(&host, state, Whose::Own, fetched).await,
                }
            }
        },
    };
    drop(held);
    outcome
}

/// sbx stops using the key and each placeholder's value, scoped to the
/// sandbox `name`: `secret rm anthropic --sandbox N -f`, then `secret rm
/// --placeholder P --sandbox N -f` for each, stdout never read. Each call is
/// bounded by [`SBX_CALL_FOR`] or by what is left before `until`; a call with
/// nothing left is not made. Never takes the repository's lock: a removal
/// does not write the repository. Whether every call was made and exited 0.
pub async fn remove_secrets(
    file: &Path,
    config: &SbxConfig,
    name: &str,
    placeholders: &[(String, String)],
    until: Option<Instant>,
) -> bool {
    remove_each(file, config, name, placeholders, until)
        .await
        .every()
}

/// What [`remove_each`] confirmed: whether sbx answered 0 to the request to
/// remove the key, and whether it did for each placeholder's, in the order
/// they were given.
pub(super) struct Removed {
    pub(super) key: bool,
    pub(super) placeholders: Vec<bool>,
}

impl Removed {
    /// Whether every call was made and exited 0.
    pub(super) fn every(&self) -> bool {
        self.key && self.placeholders.iter().all(|removed| *removed)
    }
}

/// As [`remove_secrets`], saying which of the calls exited 0.
pub(super) async fn remove_each(
    file: &Path,
    config: &SbxConfig,
    name: &str,
    placeholders: &[(String, String)],
    until: Option<Instant>,
) -> Removed {
    let key_words = args(&["secret", "rm", "anthropic", "--sandbox", name, "-f"]);
    let key = removed_within(file, config, key_words, until).await;
    let mut each = Vec::with_capacity(placeholders.len());
    for (_, placeholder) in placeholders {
        let words = args(&[
            "secret",
            "rm",
            "--placeholder",
            placeholder,
            "--sandbox",
            name,
            "-f",
        ]);
        each.push(removed_within(file, config, words, until).await);
    }
    Removed {
        key,
        placeholders: each,
    }
}

/// One removal, bounded by [`SBX_CALL_FOR`] or by what is left before
/// `until`; not made, and not confirmed, when nothing is left.
async fn removed_within(
    file: &Path,
    config: &SbxConfig,
    words: Vec<String>,
    until: Option<Instant>,
) -> bool {
    let timeout = match until {
        None => SBX_CALL_FOR,
        Some(until) => until
            .saturating_duration_since(Instant::now())
            .min(SBX_CALL_FOR),
    };
    if timeout.is_zero() {
        return false;
    }
    call(file, config, words, timeout).await
}

/// What a turn's after-steps gave.
pub struct AfterSteps {
    pub record: ToolRecord,
    /// A sentence for the agent's conversation.
    pub said: Option<String>,
    /// A sentence for the turn's record only: the branch is on this computer.
    pub brought: Option<String>,
    /// sbx answered 0 to every request to remove the key and the
    /// placeholders, and to the last stop.
    pub cleaned: bool,
}

impl fmt::Debug for AfterSteps {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AfterSteps")
            .field("record", &self.record)
            .field("cleaned", &self.cleaned)
            .finish_non_exhaustive()
    }
}

/// The turn's own placeholders and the ones the file still holds from earlier
/// turns (a removal that was refused), each once: what the turn's clearing up
/// removes, so none is forgotten unremoved.
fn with_held(own: &[(String, String)], state: &AgentFile) -> Vec<(String, String)> {
    let mut all = own.to_vec();
    for entry in &state.placeholders {
        if !all.contains(entry) {
            all.push(entry.clone());
        }
    }
    all
}

/// The file forgets the placeholders and that a secret may be held.
pub(super) fn forget_secrets(state: &mut AgentFile) {
    state.placeholders.clear();
    state.secrets_held = false;
}

/// The record of the turn: sbx's totals now against the file's, which are
/// replaced only after a read that succeeded.
async fn read_record(file: &Path, config: &SbxConfig, state: &mut AgentFile) -> ToolRecord {
    let Some((totals, unreadable)) = read_totals(file, config, &state.name).await else {
        return ToolRecord::Unreadable;
    };
    let before: Option<Vec<HostTotal>> = state
        .totals
        .as_ref()
        .and_then(|kept| serde_json::from_value(kept.clone()).ok());
    let record = with_sandbox_name(
        turn_record(&totals, unreadable, before.as_deref()),
        &state.name,
    );
    state.totals = serde_json::to_value(&totals).ok();
    record
}

/// The after-steps while the daemon stops: SmithAgents asks sbx to remove the
/// key and the placeholders first, while the sandbox still runs, then the stop under
/// `try_lock`; nothing more (no fetch, no record). What a bound cuts is the
/// next start's sweep's.
async fn while_stopping(
    file: &Path,
    config: &SbxConfig,
    locks: &RepoLocks,
    paths: &Paths,
    id: AgentId,
    state: &mut AgentFile,
    placeholders: &[(String, String)],
) -> AfterSteps {
    let until = Instant::now() + config.stopping_for;
    let removals_until = until.checked_sub(config.stopping_stop_for).unwrap_or(until);
    let name = state.name.clone();
    let held = with_held(placeholders, state);
    if remove_secrets(file, config, &name, &held, Some(removals_until)).await {
        forget_secrets(state);
        save(paths, id, state).await;
    }
    let held = match &state.repository {
        Some(repository) => match locks.try_lock(repository).await {
            Some(held) => Some(held),
            // The next start's sweep stops it.
            None => return nothing_read(),
        },
        None => None,
    };
    let left = until
        .saturating_duration_since(Instant::now())
        .min(config.stopping_stop_for);
    if !left.is_zero() {
        call(file, config, stop_args(&name), left).await;
    }
    drop(held);
    nothing_read()
}

/// `said`, then each of `more`, with a space between; `None` when there is
/// nothing to say.
fn joined(said: Option<String>, more: Vec<String>) -> Option<String> {
    let all: Vec<String> = said.into_iter().chain(more).collect();
    (!all.is_empty()).then(|| all.join(" "))
}

fn nothing_read() -> AfterSteps {
    AfterSteps {
        record: ToolRecord::Unreadable,
        said: None,
        brought: None,
        cleaned: false,
    }
}

/// When the turn did not end by itself: `sbx stop` first (it ends everything
/// inside), then `run -d`, so the fetch and the record never meet a program
/// that still runs. When a step could not be had: the line that says why, and
/// whether a program may still run inside (the stop did not happen).
async fn stop_and_start_again(
    file: &Path,
    config: &SbxConfig,
    locks: &RepoLocks,
    state: &AgentFile,
) -> Option<(&'static str, bool)> {
    match locked_call(file, config, locks, state, stop_args(&state.name)).await {
        LockedUntil::Busy | LockedUntil::NoTimeLeft => return Some((BUSY, true)),
        LockedUntil::Answered(false) => return Some((NOT_STOPPED, true)),
        LockedUntil::Answered(true) => {}
    }
    match locked_call(file, config, locks, state, start_args(&state.name)).await {
        LockedUntil::Busy | LockedUntil::NoTimeLeft => Some((BUSY, false)),
        LockedUntil::Answered(false) => Some((START_FAILED, false)),
        LockedUntil::Answered(true) => None,
    }
}

/// What follows a sandboxed turn, in order: the agent's file (none: the
/// record is unreadable and nothing is said); when the daemon is stopping,
/// only the request that sbx remove the key and the stop
/// (`SbxConfig::stopping_for` is all they have); otherwise, for a turn that
/// did not end by itself, the stop and a start again; the way back
/// ([`bring_back`]), then each other repository's ([`bring_back_others`]),
/// whose sentences follow the primary's with a space between, on every path
/// that brings the primary back; the record; the request that sbx remove the key and the
/// placeholders; and the last stop. A step whose repository's
/// lock was not had in time is skipped: a skipped start or fetch is said, a
/// skipped stop leaves `cleaned` false. When the first stop did not happen (a
/// program may still run inside) there is no way back and no record, and the
/// removal and the last stop still run. The file is written once more only
/// when it differs from what is in memory: after the record or the removal
/// changed it, or after one of the way back's own writes failed (that write is
/// tried once again here, never in a loop).
pub async fn after_steps(
    file: &Path,
    config: &SbxConfig,
    locks: &RepoLocks,
    paths: &Paths,
    id: AgentId,
    placeholders: &[(String, String)],
    turn: &SandboxTurnEnd,
) -> AfterSteps {
    let Some(mut state) = state::read(paths, id).await else {
        return nothing_read();
    };
    if turn.stopping {
        return while_stopping(file, config, locks, paths, id, &mut state, placeholders).await;
    }
    let skipped = if turn.ended_by_itself {
        None
    } else {
        stop_and_start_again(file, config, locks, &state).await
    };
    let still_runs = skipped.is_some_and(|(_, runs)| runs);
    let (said, brought) = match (skipped, state.branch.clone()) {
        (Some((line, _)), Some(branch)) => (Some(said_not_copied(&branch, line)), None),
        (Some(_), None) => (None, None),
        (None, _) => {
            let (moved, said) = bring_back(
                file,
                config,
                locks,
                paths,
                id,
                &mut state,
                turn.ended_by_itself,
            )
            .await;
            let brought = match (moved, state.branch.as_deref()) {
                (Brought::Moved | Brought::Same, Some(branch)) => Some(said_brought(branch)),
                _ => None,
            };
            let others = bring_back_others(file, config, locks, paths, id, &mut state).await;
            (joined(said, others), brought)
        }
    };
    // What the way back left in the file (it writes its own changes). The file
    // is written once more when it differs from the state in memory: when the
    // record or the removal changed it, and when one of the way back's own
    // writes failed, which this is the one try again of.
    let written = state::read(paths, id).await;
    // A program that may still run inside could still be making requests: no
    // record is read then.
    let record = if still_runs {
        ToolRecord::Unreadable
    } else {
        read_record(file, config, &mut state).await
    };
    let held = with_held(placeholders, &state);
    let removed = remove_secrets(file, config, &state.name, &held, None).await;
    if removed {
        forget_secrets(&mut state);
    }
    let stopped = matches!(
        locked_call(file, config, locks, &state, stop_args(&state.name)).await,
        LockedUntil::Answered(true)
    );
    if written.as_ref() != Some(&state) {
        save(paths, id, &state).await;
    }
    AfterSteps {
        record,
        said,
        brought,
        cleaned: removed && stopped,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAME: &str = "sa-000000-000000000000";
    const SOCKET: &str = "/path/to/home/Library/Application Support/com.docker.sandboxes/sandboxes/sandboxd/sandboxd.sock";

    #[test]
    fn the_upload_pack_words_are_sbx_s_with_no_input_right_before_upload_pack() {
        let words = upload_pack_command(
            System::MacOs,
            Path::new("/path/to/bin/sbx"),
            NAME,
            Some(Path::new("/path/to/home")),
        )
        .unwrap_or_else(|| panic!("no words on macOS"));
        assert_eq!(
            words,
            format!(
                "env -u DOCKER_SANDBOXES_APP_NAME DOCKER_SANDBOXES_API='{SOCKET}' '/path/to/bin/sbx' --no-input upload-pack '{NAME}'"
            )
        );
    }

    #[test]
    fn a_word_with_a_space_or_a_quote_is_quoted_for_the_shell() {
        let words = upload_pack_command(
            System::MacOs,
            Path::new("/path/to/my bin/it's/sbx"),
            NAME,
            Some(Path::new("/path/to/home")),
        )
        .unwrap_or_else(|| panic!("no words on macOS"));
        assert!(
            words.contains(r"'/path/to/my bin/it'\''s/sbx' --no-input upload-pack"),
            "{words}"
        );
    }

    #[test]
    fn there_are_no_words_off_macos_or_without_a_home() {
        let file = Path::new("/path/to/bin/sbx");
        let home = Some(Path::new("/path/to/home"));
        assert_eq!(upload_pack_command(System::Other, file, NAME, home), None);
        assert_eq!(upload_pack_command(System::MacOs, file, NAME, None), None);
    }

    #[test]
    fn a_path_that_is_not_text_gives_no_words_and_never_a_changed_path() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        let odd_file = Path::new(OsStr::from_bytes(b"/path/to/\xffbin/sbx"));
        let odd_home = Path::new(OsStr::from_bytes(b"/path/to/\xffhome"));
        let (file, home) = (Path::new("/path/to/bin/sbx"), Path::new("/path/to/home"));
        assert_eq!(
            upload_pack_command(System::MacOs, odd_file, NAME, Some(home)),
            None
        );
        assert_eq!(
            upload_pack_command(System::MacOs, file, NAME, Some(odd_home)),
            None
        );
    }

    #[test]
    fn each_missing_piece_of_the_words_has_its_own_line() {
        let home = Path::new("/path/to/home");
        assert_eq!(why_no_words(System::Other, Some(home)), ONLY_MACOS);
        assert_eq!(why_no_words(System::MacOs, None), NO_HOME);
        assert_eq!(why_no_words(System::MacOs, Some(home)), NOT_TEXT);
    }

    #[test]
    fn each_failure_has_a_line_that_is_true_of_it() {
        // The ones a test cannot cause (git failing to run) are pinned here.
        assert_eq!(
            GIT_FOLDER_UNREAD,
            "the repository's git folder could not be read"
        );
        assert_eq!(
            ADDRESS_UNASKED,
            "git could not ask for the sandbox's address"
        );
        assert_eq!(BRANCH_UNREAD, "git could not read this computer's branch");
        assert_eq!(FETCH_FAILED, "the fetch from the sandbox failed");
        assert_eq!(START_FAILED, "its sandbox could not be started");
        assert_eq!(
            NOT_KEPT,
            "the commits already waiting on this computer could not be kept first"
        );
    }

    #[test]
    fn the_sentences_name_the_branch_and_the_refs_they_leave() {
        assert_eq!(
            said_left("agent/a", NAME),
            "This computer's agent/a has changed or is checked out, so the sandbox's commits were not put on it. They are under refs/sandboxes/sa-000000-000000000000/agent/a."
        );
        assert_eq!(
            said_cannot_tell("agent/a", NAME),
            "SmithAgents cannot tell where it last left this computer's agent/a, so the sandbox's commits were not put on it. They are under refs/sandboxes/sa-000000-000000000000/agent/a."
        );
        // A branch that looks like a placeholder is never filled twice.
        assert_eq!(
            said_not_copied("{line}", "x"),
            "The sandbox's commits on {line} could not be copied to this computer: x. SmithAgents tries again after the next turn and when the agent is closed."
        );
    }

    #[test]
    fn another_repository_s_sentences_name_it_and_the_refs_there() {
        assert_eq!(
            said_in(SAID_LEFT_IN, "agent/a", "shop-api", NAME, ""),
            "This computer's agent/a in shop-api has changed or is checked out, so the sandbox's commits were not put on it. They are under refs/sandboxes/sa-000000-000000000000/agent/a there."
        );
        assert_eq!(
            said_in(SAID_NOT_COPIED_IN, "agent/a", "shop-api", NAME, "x"),
            "The sandbox's commits on agent/a in shop-api could not be copied to this computer: x. SmithAgents tries again after the next turn and when the agent is closed."
        );
        assert_eq!(
            said_in(SAID_CANNOT_TELL_IN, "agent/a", "shop-api", NAME, ""),
            "SmithAgents cannot tell where it last left this computer's agent/a in shop-api, so the sandbox's commits were not put on it. They are under refs/sandboxes/sa-000000-000000000000/agent/a there."
        );
        // A copy's name that looks like a placeholder is never filled again.
        assert_eq!(
            said_in(SAID_NOT_COPIED_IN, "agent/a", "{line}", NAME, "x"),
            "The sandbox's commits on agent/a in {line} could not be copied to this computer: x. SmithAgents tries again after the next turn and when the agent is closed."
        );
    }
}
