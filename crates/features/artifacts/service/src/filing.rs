//! Filing what an agent leaves in its unit's `.artifacts/` folder when its
//! turn ends.
//!
//! Only an agent of an intent with a set, on this computer, is read: its
//! folder is `<worktree_path>/.artifacts`, beside its working copies. Two
//! shapes are filed: the bare documents `design.md`, `plan.md` and
//! `findings.md` at the folder's top, and each sub-folder holding a
//! `manifest.json`. Everything is opened by handle with no link followed,
//! the walk runs on the blocking pool, and nothing in the agent's folder is
//! ever written, moved or removed.
//!
//! The listener files an agent when an `agent_updated` takes it out of
//! `working` or `quiet`, one filing at a time per agent. It reads every open
//! agent once when it starts and again after it lags, so no turn's end is
//! lost; content already filed is not filed again.

use std::collections::HashMap;
use std::io::Read;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::PoisonError;

use helmsmith_agents_service::rows::agents::AgentRows;
use helmsmith_protocol::agent::{Agent, AgentState, Isolation};
use helmsmith_protocol::artifacts::{
    check_manifest, clean_title, is_file_name, Artifact, ArtifactKind, ArtifactSource,
    GivenManifest, MadeBy, MANIFEST_MAX_BYTES, MAX_DIR_ENTRIES,
};
use helmsmith_protocol::event::{Event, EventKind};
use helmsmith_protocol::ids::AgentId;
use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags};
use rustix::io::Errno;
use tokio::sync::broadcast::{self, error::RecvError};

use crate::staging::{open_dir_no_follow, Staging};
use crate::{
    ArtifactHeader, ArtifactsError, ArtifactsService, Committed, IntentGroup, Owner, SourceKey,
    StorageLimits,
};

/// The folder an agent leaves its artifacts in, in its unit's `worktree/`.
pub const ARTIFACTS_FOLDER: &str = ".artifacts";

/// The most sub-folders read at one turn's end, in name order.
pub const MAX_FOLDERS: usize = 32;

/// The bare documents, the kind each is, and the title of one with no
/// heading.
const DOCUMENTS: [(&str, ArtifactKind, &str); 3] = [
    ("design.md", ArtifactKind::Design, "Design"),
    ("plan.md", ArtifactKind::Plan, "Plan"),
    ("findings.md", ArtifactKind::Review, "Review findings"),
];

/// How much of a bare document is read for its heading.
const HEADING_READ: usize = 64 * 1024;

/// Whether `state` is mid-turn.
fn is_busy(state: AgentState) -> bool {
    matches!(state, AgentState::Working | AgentState::Quiet)
}

/// Whether the agent's folder is one the daemon reads: an intent's agent
/// with a set, in worktrees on this computer, in no sandbox.
fn reads_folder(agent: &Agent) -> bool {
    agent.has_set
        && agent.isolation == Isolation::Worktree
        && agent.sandbox.is_none()
        && agent.intent_id.is_some()
}

/// Whether one of the agent's working copies has the artifacts folder's
/// name, so that folder is a repository's checkout.
fn copy_takes_the_name(agent: &Agent) -> bool {
    agent
        .working_copies
        .iter()
        .any(|copy| copy.name.eq_ignore_ascii_case(ARTIFACTS_FOLDER))
}

/// The artifacts folder the daemon reads for `agent`, if any.
pub fn artifacts_folder_of(agent: &Agent) -> Option<PathBuf> {
    (reads_folder(agent) && !copy_takes_the_name(agent))
        .then(|| agent.worktree_path.join(ARTIFACTS_FOLDER))
}

/// One artifact the walk staged, waiting for its commit.
struct Prepared {
    staging: Staging,
    kind: ArtifactKind,
    title: String,
    step: Option<String>,
    criterion: Option<String>,
    key: SourceKey,
}

/// What the walk saw that is logged once it returns, on the caller's
/// thread. Each holds a fixed sentence or a count, never a name of the
/// agent's.
enum Note {
    NotFiled(&'static str),
    SkippedFolders(usize),
    UnreadEntries(usize),
}

#[derive(Default)]
struct Walk {
    prepared: Vec<Prepared>,
    notes: Vec<Note>,
}

/// The entries of `folder`, at most [`MAX_DIR_ENTRIES`], each with its
/// type, never read through a link; and how many more there were.
fn list(folder: &OwnedFd) -> (Vec<(String, FileType)>, usize) {
    let mut entries = Vec::new();
    let mut unread = 0;
    let Ok(mut dir) = Dir::read_from(folder) else {
        return (entries, unread);
    };
    while let Some(Ok(entry)) = dir.read() {
        let Ok(name) = entry.file_name().to_str() else {
            continue;
        };
        if matches!(name, "." | "..") {
            continue;
        }
        if entries.len() == MAX_DIR_ENTRIES {
            unread += 1;
            continue;
        }
        let file_type = match entry.file_type() {
            FileType::Unknown => {
                match rustix::fs::statat(folder, entry.file_name(), AtFlags::SYMLINK_NOFOLLOW) {
                    Ok(stat) => FileType::from_raw_mode(stat.st_mode),
                    Err(_) => continue,
                }
            }
            known => known,
        };
        entries.push((name.to_owned(), file_type));
    }
    (entries, unread)
}

/// The first `# ` heading of `text`, cleaned, if it leaves anything.
fn heading_of(text: &str) -> Option<String> {
    text.lines()
        .find_map(|line| line.strip_prefix("# "))
        .map(clean_title)
        .filter(|title| !title.is_empty())
}

/// Stages a bare document.
fn prepare_document(
    folder: &OwnedFd,
    (name, kind, untitled): (&str, ArtifactKind, &str),
    artifacts_dir: &Path,
    limits: StorageLimits,
) -> Result<Prepared, &'static str> {
    let mut staging =
        Staging::create(artifacts_dir, limits).map_err(|_| "a staging folder could not be made")?;
    if staging.add_from_dir(folder, name).is_err() {
        return Err("its document was refused");
    }
    let head = staging.read_kept(name, HEADING_READ).unwrap_or_default();
    let title = heading_of(&String::from_utf8_lossy(&head)).unwrap_or_else(|| untitled.to_owned());
    Ok(Prepared {
        staging,
        kind,
        title,
        step: None,
        criterion: None,
        key: SourceKey::Doc(name.to_owned()),
    })
}

/// A sub-folder's `manifest.json`, read with no link followed and at most
/// [`MANIFEST_MAX_BYTES`]; `None` when it has none.
fn read_manifest(sub: &OwnedFd) -> Result<Option<Vec<u8>>, &'static str> {
    let flags =
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
    let fd = match rustix::fs::openat(sub, "manifest.json", flags, Mode::empty()) {
        Ok(fd) => fd,
        Err(Errno::NOENT) => return Ok(None),
        Err(Errno::LOOP) => return Err("its manifest is a link"),
        Err(_) => return Err("its manifest could not be read"),
    };
    let stat = rustix::fs::fstat(&fd).map_err(|_| "its manifest could not be read")?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
        return Err("its manifest is not a file");
    }
    if stat.st_nlink != 1 {
        return Err("its manifest is a link");
    }
    let mut bytes = Vec::new();
    std::fs::File::from(fd)
        .take(MANIFEST_MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "its manifest could not be read")?;
    if bytes.len() > MANIFEST_MAX_BYTES {
        return Err("its manifest is larger than 64 KiB");
    }
    Ok(Some(bytes))
}

/// Stages a sub-folder's artifact; `None` for a sub-folder that is not one.
fn prepare_folder(
    folder: &OwnedFd,
    name: &str,
    artifacts_dir: &Path,
    limits: StorageLimits,
) -> Result<Option<Prepared>, &'static str> {
    // A folder swapped for a link since it was listed is skipped.
    let Ok(sub) = open_dir_no_follow(Some(folder), Path::new(name)) else {
        return Ok(None);
    };
    let Some(bytes) = read_manifest(&sub)? else {
        return Ok(None);
    };
    let given: GivenManifest =
        serde_json::from_slice(&bytes).map_err(|_| "its manifest is not an artifact's manifest")?;
    let checked = check_manifest(&given, ArtifactSource::Folder)?;
    let mut staging =
        Staging::create(artifacts_dir, limits).map_err(|_| "a staging folder could not be made")?;
    for refused in checked.refused() {
        staging.push_refused(refused.clone());
    }
    for file in checked.files() {
        // A refused file is listed as refused, and the rest is kept.
        let _ = staging.add_from_dir(&sub, file);
    }
    Ok(Some(Prepared {
        staging,
        kind: checked.kind(),
        title: checked.title().to_owned(),
        step: checked.step().map(str::to_owned),
        criterion: checked.criterion().map(str::to_owned),
        key: SourceKey::Folder(name.to_owned()),
    }))
}

/// Reads an agent's artifacts folder and stages what it holds. It blocks.
fn walk(worktree: &Path, artifacts_dir: &Path, limits: StorageLimits) -> Walk {
    let mut walk = Walk::default();
    let Ok(top) = open_dir_no_follow(None, worktree) else {
        return walk;
    };
    let Ok(folder) = open_dir_no_follow(Some(&top), Path::new(ARTIFACTS_FOLDER)) else {
        return walk;
    };
    let (entries, unread) = list(&folder);
    if unread > 0 {
        walk.notes.push(Note::UnreadEntries(unread));
    }
    for document in DOCUMENTS {
        let present = entries
            .iter()
            .any(|(name, file_type)| name == document.0 && *file_type != FileType::Directory);
        if present {
            match prepare_document(&folder, document, artifacts_dir, limits) {
                Ok(prepared) => walk.prepared.push(prepared),
                Err(why) => walk.notes.push(Note::NotFiled(why)),
            }
        }
    }
    let mut subs: Vec<&str> = entries
        .iter()
        .filter(|(name, file_type)| *file_type == FileType::Directory && is_file_name(name))
        .map(|(name, _)| name.as_str())
        .collect();
    subs.sort_unstable();
    if subs.len() > MAX_FOLDERS {
        walk.notes
            .push(Note::SkippedFolders(subs.len() - MAX_FOLDERS));
        subs.truncate(MAX_FOLDERS);
    }
    for name in subs {
        match prepare_folder(&folder, name, artifacts_dir, limits) {
            Ok(Some(prepared)) => walk.prepared.push(prepared),
            Ok(None) => {}
            Err(why) => walk.notes.push(Note::NotFiled(why)),
        }
    }
    walk
}

/// Logs what the walk saw, on the caller's thread.
fn log_note(id: AgentId, note: &Note) {
    match note {
        Note::NotFiled(why) => {
            tracing::info!(agent_id = %id, why, "an artifact folder was not filed");
        }
        Note::SkippedFolders(skipped) => tracing::info!(
            agent_id = %id,
            skipped,
            "artifact folders past the first 32 were not read"
        ),
        Note::UnreadEntries(unread) => tracing::info!(
            agent_id = %id,
            unread,
            "entries of an artifacts folder past the first 4096 were not read"
        ),
    }
}

impl ArtifactsService {
    /// Files what `agent` left in its artifacts folder, reading the agent
    /// again first: a closed agent, or one back at work, files nothing.
    /// Answers the artifacts added.
    pub async fn file_from(&self, agent: &Agent) -> Vec<Artifact> {
        self.file_agent(agent.id).await
    }

    async fn file_agent(&self, id: AgentId) -> Vec<Artifact> {
        let Some(agent) = self.readable_agent(id).await else {
            return Vec::new();
        };
        let Some(owner) = self.owner_of(&agent).await else {
            return Vec::new();
        };
        let worktree = agent.worktree_path.clone();
        let artifacts_dir = self.inner.dir.clone();
        let limits = self.inner.limits;
        let Ok(walk) =
            tokio::task::spawn_blocking(move || walk(&worktree, &artifacts_dir, limits)).await
        else {
            return Vec::new();
        };
        for note in walk.notes {
            log_note(id, &note);
        }
        let mut added = Vec::new();
        for prepared in walk.prepared {
            if let Some(artifact) = self.commit_prepared(id, owner, prepared).await {
                added.push(artifact);
            }
        }
        added
    }

    /// The agent `id` read again, when its folder is one to read now: open,
    /// not mid-turn, an intent's agent with a set on this computer, and no
    /// working copy named like the artifacts folder.
    async fn readable_agent(&self, id: AgentId) -> Option<Agent> {
        let agent = match self.inner.store.get_agent(id).await {
            Ok(agent) => agent?,
            Err(e) => {
                tracing::warn!(agent_id = %id, class = e.class(), "an agent could not be read to file its artifacts");
                return None;
            }
        };
        if agent.closed_at.is_some() || is_busy(agent.state) || !reads_folder(&agent) {
            return None;
        }
        if copy_takes_the_name(&agent) {
            tracing::info!(agent_id = %id, "a working copy has the artifacts folder's name");
            return None;
        }
        Some(agent)
    }

    /// The owner of what `agent` files: its intent, and the intent's group.
    async fn owner_of(&self, agent: &Agent) -> Option<Owner> {
        let intent = agent.intent_id?;
        let group = match self.inner.intents.group_of(intent).await {
            Ok(IntentGroup::Missing) => {
                tracing::info!(agent_id = %agent.id, "an artifact's intent is gone");
                return None;
            }
            Ok(IntentGroup::NoGroup) => None,
            Ok(IntentGroup::Group(group)) => Some(group),
            Err(e) => {
                tracing::warn!(
                    agent_id = %agent.id,
                    class = e.class(),
                    "the group of an artifact's intent could not be read"
                );
                return None;
            }
        };
        Some(Owner {
            intent: Some(intent),
            group,
        })
    }

    /// Commits one staged artifact of agent `id`; the artifact when added.
    async fn commit_prepared(
        &self,
        id: AgentId,
        owner: Owner,
        prepared: Prepared,
    ) -> Option<Artifact> {
        let header = ArtifactHeader::new(
            prepared.kind,
            ArtifactSource::Folder,
            &prepared.title,
            prepared.step,
            prepared.criterion,
            owner,
            MadeBy { agent: Some(id) },
            Some(prepared.key),
        );
        let committed = match header {
            Ok(header) => self.commit(prepared.staging, header).await,
            Err(e) => Err(e),
        };
        match committed {
            Ok(Committed::Added(artifact)) => Some(artifact),
            Ok(Committed::Unchanged(_)) => None,
            Err(e @ (ArtifactsError::BadManifest(_) | ArtifactsError::Invalid(_))) => {
                tracing::info!(agent_id = %id, class = e.class(), "an artifact folder was not filed");
                None
            }
            Err(e) => {
                tracing::warn!(agent_id = %id, class = e.class(), "an artifact could not be kept");
                None
            }
        }
    }

    /// Files `id` in the service's tasks, one filing at a time per agent: a
    /// turn's end during its filing runs one more after it.
    fn schedule(&self, id: AgentId) {
        {
            let mut filing = self
                .inner
                .filing
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if let Some(again) = filing.get_mut(&id) {
                *again = true;
                return;
            }
            filing.insert(id, false);
        }
        let service = self.clone();
        self.inner.tasks.spawn(async move {
            loop {
                service.file_agent(id).await;
                let mut filing = service
                    .inner
                    .filing
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                match filing.get_mut(&id) {
                    Some(again) if *again => *again = false,
                    _ => {
                        filing.remove(&id);
                        return;
                    }
                }
            }
        });
    }

    /// Files every open agent that is not mid-turn, remembering each one's
    /// state.
    async fn sweep_open(&self, last: &mut HashMap<AgentId, AgentState>) {
        match self.inner.store.list_agents(false).await {
            Ok(agents) => {
                for agent in agents {
                    last.insert(agent.id, agent.state);
                    if !is_busy(agent.state) {
                        self.schedule(agent.id);
                    }
                }
            }
            Err(e) => tracing::warn!(
                class = e.class(),
                "the open agents could not be read to file their artifacts"
            ),
        }
    }

    /// Listens for turns' ends and files each agent's folder after its turn,
    /// each filing in the service's tasks. It subscribes first, then reads
    /// every open agent, so no turn's end after the read is missed.
    pub fn follow(&self) {
        // With no position asked for, a subscription cannot fail today; a
        // later change that lets it fail ends the listener, logged.
        let live = match self.inner.bus.subscribe(None) {
            Ok(subscription) => subscription.live,
            Err(e) => {
                let kind = match e {
                    helmsmith_kernel::events::BusError::TooOld { .. } => "too_old",
                    helmsmith_kernel::events::BusError::FromTheFuture { .. } => "from_the_future",
                };
                tracing::warn!(kind, "the artifacts listener could not subscribe");
                return;
            }
        };
        let service = self.clone();
        let cancel = self.inner.tasks.child_token();
        // The listener runs outside the daemon's task scope, so waiting for
        // events never keeps the daemon from its idle exit; each filing runs
        // in the scope, and ends with it. The scope's end stops it.
        tokio::spawn(async move {
            tokio::select! {
                () = cancel.cancelled() => {}
                () = service.listen(live) => {}
            }
        });
    }

    async fn listen(&self, mut live: broadcast::Receiver<Event>) {
        let mut last: HashMap<AgentId, AgentState> = HashMap::new();
        self.sweep_open(&mut last).await;
        loop {
            match live.recv().await {
                Ok(Event {
                    kind: EventKind::AgentCreated(agent),
                    ..
                }) => {
                    last.insert(agent.id, agent.state);
                }
                Ok(Event {
                    kind: EventKind::AgentUpdated(agent),
                    ..
                }) => {
                    let was = last.insert(agent.id, agent.state);
                    if !is_busy(agent.state) && was.is_some_and(is_busy) {
                        self.schedule(agent.id);
                    }
                }
                Ok(Event {
                    kind: EventKind::AgentClosed { agent_id },
                    ..
                }) => {
                    last.remove(&agent_id);
                }
                Ok(_) => {}
                Err(RecvError::Lagged(_)) => {
                    match self.inner.bus.subscribe(None) {
                        Ok(subscription) => live = subscription.live,
                        Err(_) => return,
                    }
                    self.sweep_open(&mut last).await;
                }
                Err(RecvError::Closed) => return,
            }
        }
    }
}

#[cfg(test)]
mod tests;
