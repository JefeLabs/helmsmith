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
use std::sync::{Arc, PoisonError};

use helmsmith_agents_service::rows::agents::AgentRows;
use helmsmith_agents_service::CopiesChanged;
use helmsmith_kernel::store::StoreError;
use helmsmith_protocol::agent::{Agent, AgentState, Isolation};
use helmsmith_protocol::artifacts::ArtifactUse;
use helmsmith_protocol::artifacts::{
    check_manifest, clean_title, is_file_name, Artifact, ArtifactKind, ArtifactSource,
    CheckedManifest, FileRefusal, GivenManifest, MadeBy, MANIFEST_MAX_BYTES, MAX_DIR_ENTRIES,
};
use helmsmith_protocol::event::{Event, EventKind};
use helmsmith_protocol::ids::{AgentId, ArtifactId};
use helmsmith_protocol::skill_packs::{RoleName, WorkRole};
use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags};
use rustix::io::Errno;
use sha2::{Digest, Sha256};
use tokio::sync::broadcast::{self, error::RecvError};

use crate::rows::total_bytes_in;
use crate::staging::{open_dir_no_follow, Staging};
use crate::{
    mark_rank, ArtifactHeader, ArtifactsError, ArtifactsService, Committed, IntentGroup, Owner,
    SourceKey, StorageLimits, RUNTIME_FULL,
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

/// One artifact staged, waiting for its commit.
struct Prepared {
    staging: Staging,
    kind: ArtifactKind,
    title: String,
    step: Option<String>,
    criterion: Option<String>,
    key: SourceKey,
}

/// What the walk saw that is logged on the caller's thread. Each holds a
/// fixed sentence or a count, never a name of the agent's.
enum Note {
    NotFiled(&'static str),
    SkippedFolders(usize),
    MoreEntries,
}

/// What may be an artifact in the folder: a bare document, or a
/// sub-folder that may hold a manifest.
enum Candidate {
    Doc((&'static str, ArtifactKind, &'static str)),
    Folder(String),
}

/// The artifacts folder, opened, and what may be an artifact in it.
#[derive(Default)]
struct Scan {
    folder: Option<OwnedFd>,
    candidates: Vec<Candidate>,
    notes: Vec<Note>,
}

/// A candidate looked at without a byte of its files read: its key, what
/// its files say on disk, their size, and what staging it needs.
struct Survey {
    key: SourceKey,
    fingerprint: [u8; 32],
    bytes: u64,
    plan: Plan,
}

enum Plan {
    Doc((&'static str, ArtifactKind, &'static str)),
    Folder(OwnedFd, CheckedManifest),
}

/// One filing's progress through its candidates.
struct Walking {
    id: AgentId,
    owner: Owner,
    /// The agent's role, which each artifact's `made_by` names.
    role: Option<RoleName>,
    /// The agent reviews ([`reviews`]): its copies are checked again before each commit.
    reviews: bool,
    /// The mark every artifact of this filing gets: the strictest its checks found.
    use_: ArtifactUse,
    folder: Arc<OwnedFd>,
    /// The bytes staged so far, against the filing's budget.
    spent: u64,
    /// The sub-folders read so far, of [`MAX_FOLDERS`].
    folders: usize,
    /// The sub-folders past [`MAX_FOLDERS`].
    skipped: usize,
    /// The candidates left for a later turn's end, past the budget or the
    /// room.
    waiting: usize,
    added: Vec<Artifact>,
    /// The artifacts already kept that this filing found its candidates unchanged from: a
    /// reviewer's mark raised in this filing raises them too.
    current: Vec<ArtifactId>,
}

/// Takes an agent out of the filings being run when its filing ends
/// without doing so itself: when it panics.
struct Clears {
    service: ArtifactsService,
    id: AgentId,
    armed: bool,
}

impl Drop for Clears {
    fn drop(&mut self) {
        if self.armed {
            self.service
                .inner
                .filing
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&self.id);
        }
    }
}

/// The runtime's room for a candidate.
enum Room {
    /// The room left, which the candidate fits.
    Left(u64),
    /// Some room is left, but not enough for the candidate.
    Short,
    /// None is left, or it could not be read.
    Full,
}

/// What filing one artifact came to.
enum Filed {
    Added(Box<Artifact>),
    /// The same content as the artifact kept, this one.
    Unchanged(ArtifactId),
    /// Refused for what it holds: not looked at again until it changes.
    Refused,
    /// Not kept for a reason of the daemon's: tried again next time.
    Failed,
}

/// The entries of `folder`, at most [`MAX_DIR_ENTRIES`], each with its
/// type, never read through a link; and whether there were more. The
/// listing stops at the first entry past the bound.
fn list(folder: &OwnedFd) -> (Vec<(String, FileType)>, bool) {
    let mut entries = Vec::new();
    let Ok(mut dir) = Dir::read_from(folder) else {
        return (entries, false);
    };
    while let Some(Ok(entry)) = dir.read() {
        let Ok(name) = entry.file_name().to_str() else {
            continue;
        };
        if matches!(name, "." | "..") {
            continue;
        }
        if entries.len() == MAX_DIR_ENTRIES {
            return (entries, true);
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
    (entries, false)
}

/// The first `# ` heading of `text`, cleaned, if it leaves anything.
fn heading_of(text: &str) -> Option<String> {
    text.lines()
        .find_map(|line| line.strip_prefix("# "))
        .map(clean_title)
        .filter(|title| !title.is_empty())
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

/// Opens an agent's artifacts folder and lists what may be an artifact in
/// it: the bare documents, then the sub-folders in name order. It blocks.
fn scan(worktree: &Path) -> Scan {
    let mut scan = Scan::default();
    let Ok(top) = open_dir_no_follow(None, worktree) else {
        return scan;
    };
    let Ok(folder) = open_dir_no_follow(Some(&top), Path::new(ARTIFACTS_FOLDER)) else {
        return scan;
    };
    let (entries, more) = list(&folder);
    if more {
        scan.notes.push(Note::MoreEntries);
    }
    for document in DOCUMENTS {
        let present = entries
            .iter()
            .any(|(name, file_type)| name == document.0 && *file_type != FileType::Directory);
        if present {
            scan.candidates.push(Candidate::Doc(document));
        }
    }
    let mut subs: Vec<String> = entries
        .into_iter()
        .filter(|(name, file_type)| *file_type == FileType::Directory && is_file_name(name))
        .map(|(name, _)| name)
        .collect();
    subs.sort_unstable();
    scan.candidates
        .extend(subs.into_iter().map(Candidate::Folder));
    scan.folder = Some(folder);
    scan
}

/// What `name` in `dir` is on disk, never through a link: its size, its
/// modified time, its file number and its links, added to `digest`.
/// Answers the bytes a copy of it may read: its size when it is a regular
/// file with one link and within `file_bytes`, else nothing, since staging
/// refuses it before reading.
fn fingerprint_file(dir: &OwnedFd, name: &str, file_bytes: u64, digest: &mut Sha256) -> u64 {
    digest.update((name.len() as u64).to_le_bytes());
    digest.update(name.as_bytes());
    match rustix::fs::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(stat) => {
            let size = u64::try_from(stat.st_size).unwrap_or(0);
            digest.update(size.to_le_bytes());
            digest.update(stat.st_mtime.to_le_bytes());
            digest.update(stat.st_mtime_nsec.to_le_bytes());
            digest.update(stat.st_ino.to_le_bytes());
            digest.update(u64::from(stat.st_nlink).to_le_bytes());
            let copied = FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile
                && stat.st_nlink == 1
                && size <= file_bytes;
            if copied {
                size
            } else {
                0
            }
        }
        Err(_) => {
            digest.update([0]);
            0
        }
    }
}

/// Looks at one candidate without reading its files: its key, its
/// fingerprint and its size, and for a sub-folder its checked manifest.
/// `None` for a sub-folder that is not an artifact. It blocks.
fn survey(
    folder: &OwnedFd,
    candidate: Candidate,
    file_bytes: u64,
) -> Result<Option<Survey>, &'static str> {
    let mut digest = Sha256::new();
    match candidate {
        Candidate::Doc(document) => {
            digest.update(b"doc");
            let bytes = fingerprint_file(folder, document.0, file_bytes, &mut digest);
            Ok(Some(Survey {
                key: SourceKey::Doc(document.0.to_owned()),
                fingerprint: digest.finalize().into(),
                bytes,
                plan: Plan::Doc(document),
            }))
        }
        Candidate::Folder(name) => {
            // A folder swapped for a link since it was listed is skipped.
            let Ok(sub) = open_dir_no_follow(Some(folder), Path::new(&name)) else {
                return Ok(None);
            };
            let Some(manifest) = read_manifest(&sub)? else {
                return Ok(None);
            };
            let given: GivenManifest = serde_json::from_slice(&manifest)
                .map_err(|_| "its manifest is not an artifact's manifest")?;
            let checked = check_manifest(&given, ArtifactSource::Folder)?;
            digest.update(b"folder");
            digest.update(Sha256::digest(&manifest));
            let mut bytes = 0u64;
            for file in checked.files() {
                bytes = bytes.saturating_add(fingerprint_file(&sub, file, file_bytes, &mut digest));
            }
            Ok(Some(Survey {
                key: SourceKey::Folder(name),
                fingerprint: digest.finalize().into(),
                bytes,
                plan: Plan::Folder(sub, checked),
            }))
        }
    }
}

/// What staging one artifact came to, and the bytes it read.
struct Staged {
    prepared: Result<Prepared, NotStaged>,
    read: u64,
}

/// Why an artifact was not staged, and whether that is for its content,
/// which is then not looked at again until it changes.
struct NotStaged {
    why: &'static str,
    for_content: bool,
}

/// Stages one surveyed artifact within `limits`, whose artifact limit is
/// what is left of the filing's budget and the runtime's room. A file that
/// passes it (one that grew since its survey) leaves the artifact for a
/// later turn's end, never kept without the file. It blocks.
fn stage(
    folder: &OwnedFd,
    key: SourceKey,
    plan: Plan,
    artifacts_dir: &Path,
    limits: StorageLimits,
) -> Staged {
    let mut staging = match Staging::create(artifacts_dir, limits) {
        Ok(staging) => staging,
        Err(_) => {
            return Staged {
                prepared: Err(NotStaged {
                    why: "a staging folder could not be made",
                    for_content: false,
                }),
                read: 0,
            }
        }
    };
    let (kind, title, step, criterion) = match plan {
        Plan::Doc((name, kind, untitled)) => {
            let copied = staging.add_from_dir(folder, name);
            let head = staging.read_kept(name, HEADING_READ).unwrap_or_default();
            let title =
                heading_of(&String::from_utf8_lossy(&head)).unwrap_or_else(|| untitled.to_owned());
            if copied.is_err() && !staging.refused_as(FileRefusal::ArtifactTooLarge) {
                let read = staging.read_bytes();
                staging.discard();
                return Staged {
                    prepared: Err(NotStaged {
                        why: "its document was refused",
                        for_content: true,
                    }),
                    read,
                };
            }
            (kind, title, None, None)
        }
        Plan::Folder(sub, checked) => {
            for refused in checked.refused() {
                staging.push_refused(refused.clone());
            }
            for file in checked.files() {
                // A refused file is listed as refused, and the rest is kept.
                let _ = staging.add_from_dir(&sub, file);
            }
            (
                checked.kind(),
                checked.title().to_owned(),
                checked.step().map(str::to_owned),
                checked.criterion().map(str::to_owned),
            )
        }
    };
    let read = staging.read_bytes();
    if staging.refused_as(FileRefusal::ArtifactTooLarge) {
        staging.discard();
        return Staged {
            prepared: Err(NotStaged {
                why: "it no longer fits this turn's end",
                for_content: false,
            }),
            read,
        };
    }
    Staged {
        prepared: Ok(Prepared {
            staging,
            kind,
            title,
            step,
            criterion,
            key,
        }),
        read,
    }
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
        Note::MoreEntries => tracing::info!(
            agent_id = %id,
            "an artifacts folder holds more than 4096 entries; the rest were not read"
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
        let Some(agent) = self.agent_at_its_turn_end(id).await else {
            return Vec::new();
        };
        // A reviewer's or a checker's findings are used only when its copies changed
        // nothing. Asked at every turn's end, before anything else, findings or none, so
        // what a turn saw is kept on the agent even when it filed nothing.
        let reviews = reviews(&agent);
        let use_ = if reviews {
            use_of(self.inner.changes.copies_changed(id).await)
        } else {
            ArtifactUse::Used
        };

        let Some(owner) = self.owner_of(&agent).await else {
            return Vec::new();
        };
        let worktree = agent.worktree_path.clone();
        let Ok(scan) = tokio::task::spawn_blocking(move || scan(&worktree)).await else {
            return Vec::new();
        };
        for note in &scan.notes {
            log_note(id, note);
        }
        let Some(folder) = scan.folder else {
            return Vec::new();
        };
        let mut walk = Walking {
            id,
            owner,
            role: agent.role.clone(),
            reviews,
            use_,
            folder: Arc::new(folder),
            spent: 0,
            folders: 0,
            skipped: 0,
            waiting: 0,
            added: Vec::new(),
            current: Vec::new(),
        };
        for candidate in scan.candidates {
            if !self.file_candidate(&mut walk, candidate).await {
                break;
            }
        }
        if walk.skipped > 0 {
            log_note(id, &Note::SkippedFolders(walk.skipped));
        }
        if walk.waiting > 0 {
            tracing::info!(
                agent_id = %id,
                waiting = walk.waiting,
                "a filing's budget was spent; the rest waits for the next turn's end"
            );
        }
        if walk.reviews && !(walk.added.is_empty() && walk.current.is_empty()) {
            self.mark_the_whole_filing(&mut walk).await;
        }
        walk.added
    }

    /// The mark covers the whole filing: once its candidates are done, a reviewer's copies
    /// are checked once more, and every artifact the filing kept or found unchanged with a
    /// weaker mark than the strictest seen (mid-filing or now) is raised to it, in the store
    /// and on disk, with no new artifact ([`ArtifactsService::raise_marks`]).
    async fn mark_the_whole_filing(&self, walk: &mut Walking) {
        let last = use_of(self.inner.changes.copies_changed(walk.id).await);
        walk.use_ = stricter(walk.use_, last);
        let ids: Vec<ArtifactId> = walk
            .added
            .iter()
            .filter(|artifact| mark_rank(artifact.use_) < mark_rank(walk.use_))
            .map(|artifact| artifact.id)
            .chain(walk.current.iter().copied())
            .collect();
        if ids.is_empty() {
            return;
        }
        let raised = match self.raise_marks(&ids, walk.use_).await {
            Ok(raised) => raised,
            Err(e) => {
                tracing::warn!(agent_id = %walk.id, class = e.class(), "a filing's raised mark could not be kept");
                return;
            }
        };
        for artifact in &mut walk.added {
            if raised.iter().any(|done| done.id == artifact.id) {
                artifact.use_ = walk.use_;
            }
        }
    }

    /// The artifact kept from `key` of `owner`, its newest, when there is one.
    async fn kept_from(&self, owner: &Owner, key: &str) -> Option<ArtifactId> {
        let newest: Option<String> = sqlx::query_scalar(
            "SELECT id FROM artifacts WHERE intent_id IS ? AND group_id IS ? AND source = ? \
             ORDER BY made_at DESC, rowid DESC LIMIT 1",
        )
        .bind(owner.intent().map(|i| i.to_string()))
        .bind(owner.group().map(|g| g.to_string()))
        .bind(key)
        .fetch_optional(self.inner.store.reader())
        .await
        .ok()
        .flatten();
        newest.and_then(|id| id.parse().ok())
    }

    /// Files one candidate of a filing, staging it only when it changed
    /// since its last filing and fits the filing's budget and the
    /// runtime's room. Answers whether the filing goes on.
    async fn file_candidate(&self, walk: &mut Walking, candidate: Candidate) -> bool {
        let is_folder = matches!(candidate, Candidate::Folder(_));
        if is_folder && walk.folders == MAX_FOLDERS {
            walk.skipped += 1;
            return true;
        }
        let folder = Arc::clone(&walk.folder);
        let file_bytes = self.inner.limits.file_bytes;
        let surveyed =
            tokio::task::spawn_blocking(move || survey(&folder, candidate, file_bytes)).await;
        let survey = match surveyed {
            Ok(Ok(Some(survey))) => survey,
            Ok(Ok(None)) | Err(_) => return true,
            Ok(Err(why)) => {
                walk.folders += usize::from(is_folder);
                log_note(walk.id, &Note::NotFiled(why));
                return true;
            }
        };
        walk.folders += usize::from(is_folder);
        self.after_survey(&survey.key.stored());
        let remembered = (walk.owner, survey.key.stored());
        // The mark is not part of what is remembered: the same file is never filed again
        // for a mark, which raises the artifact kept instead.
        let fingerprint = survey.fingerprint;
        if self.fingerprint_of(&remembered) == Some(fingerprint) {
            if walk.reviews {
                if let Some(kept) = self.kept_from(&walk.owner, &remembered.1).await {
                    walk.current.push(kept);
                }
            }
            return true;
        }
        let budget = self.inner.limits.artifact_bytes;
        if survey.bytes > budget {
            // It can never fit: refused, and not looked at again until it
            // changes.
            log_note(
                walk.id,
                &Note::NotFiled("it is larger than an artifact may be"),
            );
            self.remember(remembered, fingerprint);
            return true;
        }
        if walk.spent.saturating_add(survey.bytes) > budget {
            walk.waiting += 1;
            return true;
        }
        let room = match self.room_for(walk.id, survey.bytes).await {
            Room::Left(room) => room,
            Room::Short => {
                walk.waiting += 1;
                return true;
            }
            Room::Full => return false,
        };
        self.note_staged();
        let folder = Arc::clone(&walk.folder);
        let dir = self.inner.dir.clone();
        // The copy stops where the budget or the room ends, whatever the
        // files hold by then.
        let limits = StorageLimits {
            artifact_bytes: room.min(self.inner.limits.artifact_bytes.saturating_sub(walk.spent)),
            ..self.inner.limits
        };
        let Survey { key, plan, .. } = survey;
        let staged =
            tokio::task::spawn_blocking(move || stage(&folder, key, plan, &dir, limits)).await;
        let Ok(Staged { prepared, read }) = staged else {
            return true;
        };
        // What was read is charged, the refused files' bytes included.
        walk.spent = walk.spent.saturating_add(read);
        let prepared = match prepared {
            Ok(prepared) => prepared,
            Err(NotStaged { why, for_content }) => {
                log_note(walk.id, &Note::NotFiled(why));
                if for_content {
                    self.remember(remembered, fingerprint);
                }
                return true;
            }
        };
        // Checked again after the staging, just before the commit: the stricter mark wins,
        // and an agent back at work leaves the filing for its next turn's end.
        if !self.check_again(walk).await {
            return false;
        }
        let made_by = MadeBy {
            agent: Some(walk.id),
            role: walk.role.clone(),
        };
        match self
            .commit_prepared(walk.id, walk.owner, (made_by, walk.use_), prepared)
            .await
        {
            Filed::Added(artifact) => {
                self.remember(remembered, fingerprint);
                walk.added.push(*artifact);
            }
            Filed::Unchanged(kept) => {
                self.remember(remembered, fingerprint);
                walk.current.push(kept);
            }
            Filed::Refused => self.remember(remembered, fingerprint),
            Filed::Failed => {}
        }
        true
    }

    /// A reviewer's copies checked again before a commit, its filing's mark made the stricter
    /// of the two; then the agent read again. Answers whether the filing goes on: not when
    /// the agent is back at work (or can no longer be read), whatever was staged dropped.
    /// Anyone else's filing goes on unasked.
    async fn check_again(&self, walk: &mut Walking) -> bool {
        if !walk.reviews {
            return true;
        }
        let now = use_of(self.inner.changes.copies_changed(walk.id).await);
        walk.use_ = stricter(walk.use_, now);
        if self.agent_to_read(walk.id).await.is_err() {
            tracing::info!(agent_id = %walk.id, "a reviewer's filing was left: it is back at work");
            return false;
        }
        true
    }

    /// The runtime's room for `bytes` more. At its limit the filing stops
    /// with the commit's own refusal, copying nothing; with some room left
    /// that `bytes` does not fit, the candidate waits and smaller ones go on.
    async fn room_for(&self, id: AgentId, bytes: u64) -> Room {
        let total = match self.inner.store.reader().acquire().await {
            Ok(mut reader) => total_bytes_in(&mut reader).await,
            Err(e) => Err(StoreError::from(e)),
        };
        let limit = self.inner.limits.total_bytes;
        match total {
            Ok(total) if total >= limit => {
                let e = ArtifactsError::NoRoom(RUNTIME_FULL);
                tracing::warn!(agent_id = %id, class = e.class(), "{e}");
                Room::Full
            }
            Ok(total) if total.saturating_add(bytes) > limit => Room::Short,
            Ok(total) => Room::Left(limit - total),
            Err(e) => {
                tracing::warn!(agent_id = %id, class = e.class(), "the artifacts' room could not be read");
                Room::Full
            }
        }
    }

    /// The fingerprint `key` was last filed with.
    fn fingerprint_of(&self, key: &(Owner, String)) -> Option<[u8; 32]> {
        self.inner
            .fingerprints
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(key)
            .copied()
    }

    fn remember(&self, key: (Owner, String), fingerprint: [u8; 32]) {
        self.inner
            .fingerprints
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key, fingerprint);
    }

    /// The agent `id` read again at its turn's end ([`Self::agent_to_read`]). A reviewer
    /// or checker back at work before that end was checked has its mark kept unread: what
    /// the turn did is not known, so its mark can never stay clean.
    async fn agent_at_its_turn_end(&self, id: AgentId) -> Option<Agent> {
        match self.agent_to_read(id).await {
            Ok(agent) => Some(agent),
            Err(Some(busy)) => {
                if reviews(&busy) {
                    tracing::info!(agent_id = %id, "a reviewer's turn end was not checked; its mark is kept unread");
                    self.inner.changes.check_skipped(id).await;
                }
                None
            }
            Err(None) => None,
        }
    }

    /// The agent `id` read again, when its folder is one to read now: open,
    /// not mid-turn, an intent's agent with a set on this computer, and no
    /// working copy named like the artifacts folder. `Err(Some(agent))` for an
    /// open agent that is mid-turn; `Err(None)` for any other.
    async fn agent_to_read(&self, id: AgentId) -> Result<Agent, Option<Box<Agent>>> {
        let agent = match self.inner.store.get_agent(id).await {
            Ok(Some(agent)) => agent,
            Ok(None) => return Err(None),
            Err(e) => {
                tracing::warn!(agent_id = %id, class = e.class(), "an agent could not be read to file its artifacts");
                return Err(None);
            }
        };
        if agent.closed_at.is_some() || !reads_folder(&agent) {
            return Err(None);
        }
        if is_busy(agent.state) {
            return Err(Some(Box::new(agent)));
        }
        if copy_takes_the_name(&agent) {
            tracing::info!(agent_id = %id, "a working copy has the artifacts folder's name");
            return Err(None);
        }
        Ok(agent)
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

    /// Commits one staged artifact of agent `id`.
    async fn commit_prepared(
        &self,
        id: AgentId,
        owner: Owner,
        (made_by, use_): (MadeBy, ArtifactUse),
        prepared: Prepared,
    ) -> Filed {
        let header = ArtifactHeader::new(
            prepared.kind,
            ArtifactSource::Folder,
            &prepared.title,
            prepared.step,
            prepared.criterion,
            owner,
            made_by,
            Some(prepared.key),
        );
        let committed = match header {
            Ok(header) => self.commit(prepared.staging, header.marked(use_)).await,
            Err(e) => Err(e),
        };
        match committed {
            Ok(Committed::Added(artifact)) => Filed::Added(Box::new(artifact)),
            Ok(Committed::Unchanged(kept)) => Filed::Unchanged(kept),
            Err(e @ (ArtifactsError::BadManifest(_) | ArtifactsError::Invalid(_))) => {
                tracing::info!(agent_id = %id, class = e.class(), "an artifact folder was not filed");
                Filed::Refused
            }
            Err(e) => {
                tracing::warn!(agent_id = %id, class = e.class(), "an artifact could not be kept");
                Filed::Failed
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
            // A filing that panics leaves the agent free to be filed again.
            let mut clears = Clears {
                service: service.clone(),
                id,
                armed: true,
            };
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
                        clears.armed = false;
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

/// Whether `agent` reviews: a reviewer or a checker, whose findings are marked by what its
/// copies did.
fn reviews(agent: &Agent) -> bool {
    matches!(
        agent.role.as_ref().and_then(RoleName::work_role),
        Some(WorkRole::Reviewer | WorkRole::Checker)
    )
}

/// The mark a reviewer's findings get for what its copies did.
fn use_of(changed: CopiesChanged) -> ArtifactUse {
    match changed {
        CopiesChanged::Unchanged => ArtifactUse::Used,
        CopiesChanged::Changed => ArtifactUse::ChangedFiles,
        CopiesChanged::Unread => ArtifactUse::ChangesUnread,
    }
}

/// The stricter of two marks, as the agents' service keeps them: changed files over
/// unread copies, either over used.
fn stricter(a: ArtifactUse, b: ArtifactUse) -> ArtifactUse {
    if mark_rank(b) > mark_rank(a) {
        b
    } else {
        a
    }
}
