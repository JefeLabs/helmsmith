//! The artifacts service: the typed records an intent or a group keeps, each
//! a manifest and its files under `<home>/artifacts/<id>/`, with a row each.
//!
//! An artifact's files are copied into a staging folder ([`Staging`]) and
//! checked as they come; [`ArtifactsService::commit`] then checks what its
//! kind must hold, reads the bodies the daemon reads, and in one write
//! transaction compares it with the newest of its owner and key, applies the
//! owner's and the runtime's caps, inserts its row and renames its folder
//! into place.
//!
//! The service knows a group only as an id: the group of an intent comes from
//! [`IntentGroups`], which the runtime fills.

mod filing;
mod made;
pub mod routes;
mod rows;
mod staging;

pub use filing::{artifacts_folder_of, ARTIFACTS_FOLDER, MAX_FOLDERS};
pub use staging::{open_dir_no_follow, Staging};

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::http::StatusCode;
use chrono::Utc;
use helmsmith_agents_service::{AgentService, CopiesChanged};
use helmsmith_kernel::events::EventBus;
use helmsmith_kernel::http::{ApiError, MAX_LIST_LIMIT};
use helmsmith_kernel::paths::{ensure_private_real_dir, Paths};
use helmsmith_kernel::store::{Store, StoreError};
use helmsmith_kernel::tasks::TaskScope;
use helmsmith_protocol::artifacts::{
    check_code_tour, check_title_step_criterion, is_file_name, must_hold, parse_check_result,
    parse_findings, Artifact, ArtifactBody, ArtifactFile, ArtifactKind, ArtifactSource,
    ArtifactUse, Artifacts, ArtifactsQuery, FileRefusal, MadeBy, MediaClass, RefusedFile,
    ARTIFACT_MAX_BYTES, BODY_READ_MAX, FILE_MAX_BYTES, OWNER_MAX_BYTES, TOTAL_MAX_BYTES,
};
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::ids::{AgentId, ArtifactId, GroupId, IntentId};
use rustix::fs::{Mode, OFlags};
use sha2::{Digest, Sha256};

use crate::rows::{
    artifact_in, ids_made_by_in, insert_artifact_in, newest_from_in, oldest_walkthroughs_in,
    owner_bytes_in, replace_artifact_in, rewrite_artifact_in, same_content_after_in,
    strictest_mark_in, total_bytes_in, ArtifactRows, RowKey,
};
use crate::staging::STAGING_PREFIX;

/// Where the folders with no record are set aside, under the artifacts
/// folder.
const ORPHANED: &str = ".orphaned";

/// The refusal past an owner's cap, when no video is left to drop.
const OWNER_FULL: &str = "These artifacts are at their 4 GiB limit.";

/// The refusal past the runtime's cap.
const RUNTIME_FULL: &str = "This runtime's artifacts are at their 32 GiB limit.";

/// The sizes the service keeps artifacts within.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StorageLimits {
    /// One file.
    pub file_bytes: u64,
    /// One artifact's files together.
    pub artifact_bytes: u64,
    /// The artifacts of one group, or of one intent with no group.
    pub owner_bytes: u64,
    /// Every artifact of the runtime.
    pub total_bytes: u64,
}

impl Default for StorageLimits {
    fn default() -> Self {
        StorageLimits {
            file_bytes: FILE_MAX_BYTES,
            artifact_bytes: ARTIFACT_MAX_BYTES,
            owner_bytes: OWNER_MAX_BYTES,
            total_bytes: TOTAL_MAX_BYTES,
        }
    }
}

/// An intent's group, as the runtime knows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntentGroup {
    /// No such intent.
    Missing,
    /// The intent belongs to no group.
    NoGroup,
    Group(GroupId),
}

/// Answers the group of an intent, so the service never reads intents.
#[async_trait]
pub trait IntentGroups: Send + Sync + 'static {
    /// The group of `intent`.
    ///
    /// # Errors
    ///
    /// When the store cannot be read: never taken for a missing intent.
    async fn group_of(&self, intent: IntentId) -> Result<IntentGroup, StoreError>;
}

/// Answers whether a reviewer's working copies changed anything, so what it
/// files can be marked (the agents' service; a fake in tests).
#[async_trait]
pub trait ReviewChanges: Send + Sync + 'static {
    /// What agent `agent`'s copies did: an error of the read is `Unread`,
    /// logged by its class.
    async fn copies_changed(&self, agent: AgentId) -> CopiesChanged;

    /// Keeps `agent`'s mark at least unread: the check of its turn's end did not run (it
    /// was back at work first), so what that turn did is not known. Never lifts a kept
    /// mark; a failure is logged by its class.
    async fn check_skipped(&self, agent: AgentId);
}

#[async_trait]
impl ReviewChanges for AgentService {
    async fn copies_changed(&self, agent: AgentId) -> CopiesChanged {
        match AgentService::copies_changed(self, agent).await {
            Ok(changed) => changed,
            Err(e) => {
                tracing::warn!(agent_id = %agent, "a reviewer's copies could not be read: {}", e.logged());
                CopiesChanged::Unread
            }
        }
    }

    async fn check_skipped(&self, agent: AgentId) {
        if let Err(e) = AgentService::review_check_skipped(self, agent).await {
            tracing::warn!(agent_id = %agent, "a reviewer's skipped check could not be kept: {}", e.logged());
        }
    }
}

/// What the service is built from.
pub struct ArtifactsConfig {
    pub store: Store,
    pub paths: Paths,
    pub bus: EventBus,
    pub tasks: TaskScope,
    pub intents: Arc<dyn IntentGroups>,
    pub limits: StorageLimits,
    /// Asked once per filing of a reviewer or a checker.
    pub changes: Arc<dyn ReviewChanges>,
}

/// The artifacts of this runtime. Cheap to clone.
#[derive(Clone)]
pub struct ArtifactsService {
    inner: Arc<Inner>,
}

struct Inner {
    store: Store,
    bus: EventBus,
    tasks: TaskScope,
    intents: Arc<dyn IntentGroups>,
    changes: Arc<dyn ReviewChanges>,
    /// `<home>/artifacts`.
    dir: PathBuf,
    limits: StorageLimits,
    /// The agents being filed, each with whether a turn's end came during
    /// its filing.
    filing: Mutex<HashMap<AgentId, bool>>,
    /// What each owner's key was last filed from by each agent, so an artifact that agent
    /// filed unchanged is not copied again.
    fingerprints: Mutex<HashMap<Remembered, [u8; 32]>>,
    /// How many artifacts filing has staged, for the tests.
    #[cfg(test)]
    staged: std::sync::atomic::AtomicUsize,
    /// Called with a candidate's key between its survey and its staging,
    /// for the tests.
    #[cfg(test)]
    after_survey: Mutex<Option<AfterSurvey>>,
}

/// A test's hook between a candidate's survey and its staging.
#[cfg(test)]
type AfterSurvey = Box<dyn Fn(&str) + Send + Sync>;

/// What a filing remembers a candidate by: its owner, its key and the agent that filed it, so
/// another maker's same content is never taken for unchanged.
pub(crate) type Remembered = (Owner, String, AgentId);

/// Whom an artifact belongs to: an intent, a group, or both.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Owner {
    intent: Option<IntentId>,
    group: Option<GroupId>,
}

impl Owner {
    /// An owner of `intent`, `group` or both.
    ///
    /// # Errors
    ///
    /// [`ArtifactsError::Invalid`] when neither is given.
    pub fn of(intent: Option<IntentId>, group: Option<GroupId>) -> Result<Owner, ArtifactsError> {
        if intent.is_none() && group.is_none() {
            return Err(ArtifactsError::Invalid(
                "An artifact belongs to an intent or a group.".to_owned(),
            ));
        }
        Ok(Owner { intent, group })
    }

    pub fn intent(&self) -> Option<IntentId> {
        self.intent
    }

    pub fn group(&self) -> Option<GroupId> {
        self.group
    }
}

/// The key an artifact replaces the newest of its owner by, in one namespace
/// per origin: no folder can take a bare document's key or the daemon's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceKey {
    /// A bare document at the top of an agent's folder, by its name.
    Doc(String),
    /// A sub-folder of an agent's folder, by its name.
    Folder(String),
    /// One of the daemon's own, by its name.
    Daemon(String),
}

impl SourceKey {
    /// The key as its row stores it: `doc:`, `folder:` or `daemon:` and the
    /// name.
    pub fn stored(&self) -> String {
        match self {
            SourceKey::Doc(name) => format!("doc:{name}"),
            SourceKey::Folder(name) => format!("folder:{name}"),
            SourceKey::Daemon(name) => format!("daemon:{name}"),
        }
    }

    fn name(&self) -> &str {
        match self {
            SourceKey::Doc(name) | SourceKey::Folder(name) | SourceKey::Daemon(name) => name,
        }
    }

    /// Whether this key is made from `source`.
    fn made_from(&self, source: ArtifactSource) -> bool {
        match self {
            SourceKey::Doc(_) | SourceKey::Folder(_) => source == ArtifactSource::Folder,
            SourceKey::Daemon(_) => source == ArtifactSource::Daemon,
        }
    }
}

/// What an artifact says beside its files, checked when made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtifactHeader {
    kind: ArtifactKind,
    made_from: ArtifactSource,
    title: String,
    step: Option<String>,
    criterion: Option<String>,
    owner: Owner,
    made_by: MadeBy,
    key: Option<SourceKey>,
    /// Whether its findings may be used ([`ArtifactHeader::marked`]).
    use_: ArtifactUse,
}

impl ArtifactHeader {
    /// The header with the mark `use_`, which is part of its content: a
    /// marked filing of the same bytes is a new artifact.
    #[must_use]
    pub fn marked(mut self, use_: ArtifactUse) -> ArtifactHeader {
        self.use_ = use_;
        self
    }

    /// A header, its title, step, criterion, kind and key checked against
    /// the source it is made from.
    ///
    /// # Errors
    ///
    /// [`ArtifactsError::Invalid`] with the first problem's sentence.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        kind: ArtifactKind,
        made_from: ArtifactSource,
        title: &str,
        step: Option<String>,
        criterion: Option<String>,
        owner: Owner,
        made_by: MadeBy,
        key: Option<SourceKey>,
    ) -> Result<ArtifactHeader, ArtifactsError> {
        let invalid = |s: &str| ArtifactsError::Invalid(s.to_owned());
        check_title_step_criterion(title, step.as_deref(), criterion.as_deref())
            .map_err(invalid)?;
        if !kind.made_from(made_from) {
            return Err(invalid("This kind of artifact is not made here."));
        }
        if let Some(key) = &key {
            if !key.made_from(made_from) || !is_file_name(key.name()) {
                return Err(invalid("This key is not made here."));
            }
        }
        Ok(ArtifactHeader {
            kind,
            made_from,
            title: title.to_owned(),
            step,
            criterion,
            owner,
            made_by,
            key,
            use_: ArtifactUse::Used,
        })
    }
}

/// What a commit did. It is answered once per commit, so the artifact is
/// not boxed.
#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::large_enum_variant)]
pub enum Committed {
    /// A new artifact was kept.
    Added(Artifact),
    /// The newest artifact of the same owner and key has the same content.
    Unchanged(ArtifactId),
}

/// Why a call of the service was refused.
#[derive(Debug, thiserror::Error)]
pub enum ArtifactsError {
    /// A request's problem, in a sentence.
    #[error("{0}")]
    Invalid(String),
    /// What a manifest or its files say is refused, in a sentence.
    #[error("{0}")]
    BadManifest(String),
    /// A file or an artifact past its size, in a sentence.
    #[error("{0}")]
    TooLarge(String),
    /// No room is left under a cap, in a sentence.
    #[error("{0}")]
    NoRoom(&'static str),
    /// No such artifact or file; the error code.
    #[error("not found: {0}")]
    NotFound(&'static str),
    #[error("store: {0}")]
    Store(#[from] StoreError),
    /// A file of the artifacts folder could not be read or written; what was
    /// being done, never a path.
    #[error("could not {0}")]
    Io(&'static str),
}

impl ArtifactsError {
    /// A fixed word for the kind of failure, for a log line.
    #[must_use]
    pub fn class(&self) -> &'static str {
        match self {
            ArtifactsError::Invalid(_) => "invalid",
            ArtifactsError::BadManifest(_) => "bad_manifest",
            ArtifactsError::TooLarge(_) => "too_large",
            ArtifactsError::NoRoom(_) => "no_room",
            ArtifactsError::NotFound(_) => "not_found",
            ArtifactsError::Store(e) => e.class(),
            ArtifactsError::Io(_) => "io",
        }
    }
}

impl From<ArtifactsError> for ApiError {
    fn from(e: ArtifactsError) -> Self {
        match e {
            ArtifactsError::Invalid(sentence) => {
                ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "invalid", sentence)
            }
            ArtifactsError::BadManifest(sentence) => {
                ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "bad_manifest", sentence)
            }
            ArtifactsError::TooLarge(sentence) => {
                ApiError::new(StatusCode::PAYLOAD_TOO_LARGE, "too_large", sentence)
            }
            ArtifactsError::NoRoom(sentence) => {
                ApiError::new(StatusCode::PAYLOAD_TOO_LARGE, "too_large", sentence)
            }
            ArtifactsError::NotFound(code) => {
                let sentence = if code == "artifact_not_found" {
                    "No such artifact."
                } else {
                    "No such file of this artifact."
                };
                ApiError::new(StatusCode::NOT_FOUND, code, sentence)
            }
            ArtifactsError::Store(e) => ApiError::from(e),
            ArtifactsError::Io(what) => {
                tracing::warn!(what, "an artifacts request failed on a file");
                ApiError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "io_error",
                    "The artifacts could not be read or written.",
                )
            }
        }
    }
}

/// The mark of a new artifact: its own, `own`, or the strictest mark of every earlier
/// artifact of the same owner, key and content (`earlier`), when that is stricter, so a mark
/// is never washed off by filing the same file again, however many other versions came
/// between.
fn inherited_mark(own: ArtifactUse, earlier: Option<ArtifactUse>) -> ArtifactUse {
    match earlier {
        Some(earlier) if mark_rank(earlier) > mark_rank(own) => earlier,
        _ => own,
    }
}

/// How strict a reviewer's mark is: changed files over unread copies, either over used.
pub(crate) fn mark_rank(use_: ArtifactUse) -> u8 {
    match use_ {
        ArtifactUse::Used => 0,
        ArtifactUse::ChangesUnread => 1,
        ArtifactUse::ChangedFiles => 2,
    }
}

/// An artifact's content hash: its kind, title, step and criterion, and
/// each kept file's name and digest, each part with its length.
fn content_hash(header: &ArtifactHeader, staging: &Staging) -> String {
    let mut hash = Sha256::new();
    let mut part = |bytes: &[u8]| {
        hash.update((bytes.len() as u64).to_le_bytes());
        hash.update(bytes);
    };
    part(header.kind.word().as_bytes());
    part(header.title.as_bytes());
    part(header.step.as_deref().unwrap_or_default().as_bytes());
    part(header.criterion.as_deref().unwrap_or_default().as_bytes());
    for (file, digest) in staging.kept().iter().zip(staging.digests()) {
        part(file.name.as_bytes());
        part(digest);
    }
    // The mark is not hashed: the same content is never kept again for its mark. A
    // reviewer's filing raises the mark of the artifact kept instead
    // ([`ArtifactsService::raise_marks`]).
    hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// The bytes of a kept file the daemon parses, at most [`BODY_READ_MAX`].
fn read_body(staging: &Staging, name: &str) -> Result<Vec<u8>, ArtifactsError> {
    let longer = staging
        .kept()
        .iter()
        .any(|f| f.name == name && f.bytes > BODY_READ_MAX as u64);
    if longer {
        return Err(ArtifactsError::BadManifest(format!(
            "{name} is larger than 1 MiB."
        )));
    }
    staging
        .read_kept(name, BODY_READ_MAX)
        .map_err(|_| ArtifactsError::Io("read a staged file"))
}

/// The body the daemon reads from a kind's file, and the checks of a kind's
/// file that must parse.
fn body_of(kind: ArtifactKind, staging: &Staging) -> Result<Option<ArtifactBody>, ArtifactsError> {
    let refused = |s: &str| ArtifactsError::BadManifest(s.to_owned());
    match kind {
        ArtifactKind::CheckResult => {
            let bytes = read_body(staging, "result.json")?;
            let result = parse_check_result(&bytes).map_err(refused)?;
            Ok(Some(ArtifactBody::Check(result)))
        }
        ArtifactKind::CodeTour => {
            let bytes = read_body(staging, "tour.json")?;
            check_code_tour(&bytes).map_err(refused)?;
            Ok(None)
        }
        ArtifactKind::Review => {
            // A longer file is read to its first MiB, never whole.
            let bytes = staging
                .read_kept("findings.md", BODY_READ_MAX)
                .map_err(|_| ArtifactsError::Io("read a staged file"))?;
            let findings = parse_findings(&String::from_utf8_lossy(&bytes));
            Ok(Some(ArtifactBody::Review(findings)))
        }
        ArtifactKind::Spending => {
            let bytes = read_body(staging, "spending.json")?;
            let report = serde_json::from_slice(&bytes)
                .map_err(|_| refused("spending.json is not a spending report."))?;
            Ok(Some(ArtifactBody::Spending(report)))
        }
        _ => Ok(None),
    }
}

/// Sets aside what open finds in the artifacts folder: removes each staging
/// folder and each link (as a link), and moves each artifact folder no row
/// names to `.orphaned/`. Answers how many were set aside.
fn sweep(dir: &Path, known: &HashSet<ArtifactId>) -> io::Result<usize> {
    let mut set_aside = 0;
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let file_type = entry.file_type()?;
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if file_type.is_symlink() {
            std::fs::remove_file(&path)?;
        } else if name.starts_with(STAGING_PREFIX) {
            if file_type.is_dir() {
                std::fs::remove_dir_all(&path)?;
            } else {
                std::fs::remove_file(&path)?;
            }
        } else if file_type.is_dir()
            && name
                .parse::<ArtifactId>()
                .is_ok_and(|id| !known.contains(&id))
        {
            let orphaned = dir.join(ORPHANED);
            ensure_private_real_dir(&orphaned)?;
            let mut to = orphaned.join(&name);
            if std::fs::symlink_metadata(&to).is_ok() {
                to = orphaned.join(format!("{name}-{}", uuid::Uuid::new_v4()));
            }
            std::fs::rename(&path, &to)?;
            set_aside += 1;
        }
    }
    Ok(set_aside)
}

/// Writes `artifact`'s `manifest.json` over the one in its folder.
fn rewrite_manifest(folder: &Path, artifact: &Artifact) -> io::Result<()> {
    let bytes = serde_json::to_vec_pretty(artifact).map_err(io::Error::other)?;
    let next = folder.join(".manifest.json.new");
    std::fs::write(&next, bytes)?;
    std::fs::rename(next, folder.join("manifest.json"))
}

/// What a commit's rows did.
enum Rows {
    /// The row is in, with the walkthroughs whose videos were dropped.
    Added(Vec<(Artifact, Vec<String>)>),
    /// The key's newest has the same content.
    Unchanged(ArtifactId),
}

/// Runs `work` on the blocking pool.
async fn blocking<T: Send + 'static>(
    what: &'static str,
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, ArtifactsError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| ArtifactsError::Io(what))
}

/// Checks what the kind must hold, reads the body and takes the content's
/// hash, on the blocking pool. A refused staging is removed there.
async fn check_files(
    staging: Staging,
    header: ArtifactHeader,
) -> Result<(Staging, Option<ArtifactBody>, String), ArtifactsError> {
    blocking("check an artifact's files", move || {
        if staging.disk_failed() {
            staging.discard();
            return Err(ArtifactsError::Io("write a staged file"));
        }
        let checked = must_hold(header.kind, staging.kept())
            .map_err(ArtifactsError::BadManifest)
            .and_then(|()| body_of(header.kind, &staging));
        match checked {
            Ok(body) => {
                let hash = content_hash(&header, &staging);
                Ok((staging, body, hash))
            }
            Err(e) => {
                staging.discard();
                Err(e)
            }
        }
    })
    .await?
}

/// Writes `artifact`'s `manifest.json` into the staging folder and renames
/// it to `folder`, on the blocking pool. A failure removes the staging.
async fn place(
    mut staging: Staging,
    artifact: &Artifact,
    folder: PathBuf,
) -> Result<(), ArtifactsError> {
    let manifest = serde_json::to_vec_pretty(artifact)
        .map_err(|_| ArtifactsError::Io("write an artifact's manifest"))?;
    blocking("put an artifact in place", move || {
        if staging.write_manifest(&manifest).is_err() {
            staging.discard();
            return Err(ArtifactsError::Io("write an artifact's manifest"));
        }
        if staging.place(&folder).is_err() {
            staging.discard();
            return Err(ArtifactsError::Io("put an artifact in place"));
        }
        Ok(())
    })
    .await?
}

/// Removes a placed folder whose rows were not kept, off the async workers.
async fn remove_placed(folder: PathBuf) {
    let removed = blocking("remove an artifact's folder", move || {
        std::fs::remove_dir_all(&folder)
    })
    .await;
    if !matches!(removed, Ok(Ok(()))) {
        tracing::warn!("a placed artifact folder whose rows were not kept could not be removed");
    }
}

/// Removes the dropped videos' files and rewrites their artifacts'
/// manifests, once their rows are committed. It blocks.
fn finish_drops(dir: &Path, dropped: Vec<(Artifact, Vec<String>)>) {
    for (artifact, names) in dropped {
        let folder = dir.join(artifact.id.to_string());
        let mut failed = false;
        for name in names {
            failed |= std::fs::remove_file(folder.join(name)).is_err();
        }
        failed |= rewrite_manifest(&folder, &artifact).is_err();
        if failed {
            tracing::warn!(
                artifact = %artifact.id,
                "a dropped video's file or its artifact's manifest could not be written"
            );
        }
    }
}

impl ArtifactsService {
    /// Makes the artifacts folder private, removes what a commit left
    /// staged, and sets aside each folder no row names.
    ///
    /// # Errors
    ///
    /// [`ArtifactsError::Io`] when the folder cannot be made or swept;
    /// [`ArtifactsError::Store`] when the rows cannot be read.
    pub async fn open(config: ArtifactsConfig) -> Result<ArtifactsService, ArtifactsError> {
        let dir = config.paths.artifacts_dir();
        let known = config.store.artifact_ids().await?;
        let swept = dir.clone();
        let set_aside = tokio::task::spawn_blocking(move || {
            ensure_private_real_dir(&swept)?;
            sweep(&swept, &known)
        })
        .await
        .map_err(|_| ArtifactsError::Io("sweep the artifacts folder"))?
        .map_err(|_| ArtifactsError::Io("sweep the artifacts folder"))?;
        if set_aside > 0 {
            tracing::warn!(
                count = set_aside,
                "artifact folders with no record were set aside"
            );
        }
        Ok(ArtifactsService {
            inner: Arc::new(Inner {
                store: config.store,
                bus: config.bus,
                tasks: config.tasks,
                intents: config.intents,
                changes: config.changes,
                dir,
                limits: config.limits,
                filing: Mutex::new(HashMap::new()),
                fingerprints: Mutex::new(HashMap::new()),
                #[cfg(test)]
                staged: std::sync::atomic::AtomicUsize::new(0),
                #[cfg(test)]
                after_survey: Mutex::new(None),
            }),
        })
    }

    /// A new staging folder.
    ///
    /// # Errors
    ///
    /// [`ArtifactsError::Io`] when it cannot be made.
    pub async fn staging(&self) -> Result<Staging, ArtifactsError> {
        let dir = self.inner.dir.clone();
        let limits = self.inner.limits;
        tokio::task::spawn_blocking(move || Staging::create(&dir, limits))
            .await
            .map_err(|_| ArtifactsError::Io("make a staging folder"))?
            .map_err(|_| ArtifactsError::Io("make a staging folder"))
    }

    /// The body limit of the route that adds an artifact: an artifact's
    /// limit and 1 MiB for the rest of the request.
    pub fn body_limit(&self) -> usize {
        usize::try_from(self.inner.limits.artifact_bytes.saturating_add(1024 * 1024))
            .unwrap_or(usize::MAX)
    }

    /// Keeps the staged files as an artifact under `header`.
    ///
    /// Off the async workers, it checks what the kind must hold, reads the
    /// body and takes the content's hash. An artifact whose key's newest has
    /// the same hash answers [`Committed::Unchanged`] before any file moves.
    /// Then, still off the async workers, it writes `manifest.json` and
    /// renames the folder into place. Only then does it take the store's
    /// write transaction, for the rows alone: the newest's check again, the
    /// owner's cap (dropping the owner's oldest walkthrough videos), the
    /// runtime's cap and the insert. Files come first, then rows: a placed
    /// folder whose rows are refused or fail is removed, and a crash between
    /// the two leaves a folder with no record, which `open` sets aside.
    ///
    /// # Errors
    ///
    /// [`ArtifactsError::BadManifest`] for a must-hold file or a body that
    /// is refused; [`ArtifactsError::NoRoom`] past a cap;
    /// [`ArtifactsError::Store`] or [`ArtifactsError::Io`] when it cannot be
    /// kept. Nothing is kept then.
    pub async fn commit(
        &self,
        staging: Staging,
        header: ArtifactHeader,
    ) -> Result<Committed, ArtifactsError> {
        let (staging, body, hash) = check_files(staging, header.clone()).await?;
        let data_bytes = staging.total();
        let mut artifact = Artifact {
            id: ArtifactId::new(),
            kind: header.kind,
            group: header.owner.group(),
            intent: header.owner.intent(),
            step: header.step.clone(),
            criterion: header.criterion.clone(),
            made_by: header.made_by.clone(),
            made_at: Utc::now(),
            title: header.title.clone(),
            files: staging.kept().to_vec(),
            refused: staging.refused().to_vec(),
            supersedes: None,
            body,
            made_from: header.made_from,
            use_: header.use_,
        };
        // A first look on the reader: the same content answers unchanged
        // before a file moves, and the newest goes into the manifest.
        if let Some(key) = &header.key {
            let newest = {
                let mut reader = self
                    .inner
                    .store
                    .reader()
                    .acquire()
                    .await
                    .map_err(StoreError::from)?;
                let newest = newest_from_in(&mut reader, &header.owner, key).await?;
                let earlier = strictest_mark_in(&mut reader, &header.owner, key, &hash).await?;
                (newest, earlier)
            };
            let (newest, earlier) = newest;
            // Unchanged only when this maker made the same content: another's is never
            // taken for it, and never takes its mark.
            match newest {
                Some(newest) if newest.hash == hash && newest.maker == header.made_by.agent => {
                    blocking("remove a staging folder", move || staging.discard()).await?;
                    return Ok(Committed::Unchanged(newest.id));
                }
                Some(newest) => {
                    artifact.supersedes = Some(newest.id);
                    artifact.use_ = inherited_mark(header.use_, earlier);
                }
                None => {}
            }
        }
        let folder = self.inner.dir.join(artifact.id.to_string());
        place(staging, &artifact, folder.clone()).await?;
        let (predicted, predicted_use) = (artifact.supersedes, artifact.use_);
        let rows = self
            .add_rows(&header, &mut artifact, hash, data_bytes)
            .await;
        let dropped = match rows {
            Ok(Rows::Added(dropped)) => dropped,
            Ok(Rows::Unchanged(newest)) => {
                remove_placed(folder).await;
                return Ok(Committed::Unchanged(newest));
            }
            Err(e) => {
                remove_placed(folder).await;
                return Err(e);
            }
        };
        // After the rows: the dropped videos go, and the manifest is written
        // again when a newer artifact came in between.
        let stale = (artifact.supersedes != predicted || artifact.use_ != predicted_use)
            .then(|| artifact.clone());
        let dir = self.inner.dir.clone();
        let finished = blocking("finish an artifact's commit", move || {
            finish_drops(&dir, dropped);
            if let Some(artifact) = stale {
                if rewrite_manifest(&folder, &artifact).is_err() {
                    tracing::warn!(artifact = %artifact.id, "an artifact's manifest could not be written again");
                }
            }
        })
        .await;
        if finished.is_err() {
            tracing::warn!(artifact = %artifact.id, "an artifact's commit could not be finished");
        }
        self.inner
            .bus
            .publish(EventKind::ArtifactAdded(artifact.for_event()));
        Ok(Committed::Added(artifact))
    }

    /// Raises the mark of every artifact agent `agent` made to `use_` where it is weaker
    /// ([`Self::raise_marks`]); no other maker's.
    ///
    /// # Errors
    ///
    /// The store's failure; nothing is raised then.
    pub(crate) async fn raise_marks_of(
        &self,
        agent: AgentId,
        use_: ArtifactUse,
    ) -> Result<Vec<Artifact>, ArtifactsError> {
        let ids = {
            let mut reader = self
                .inner
                .store
                .reader()
                .acquire()
                .await
                .map_err(StoreError::from)?;
            ids_made_by_in(&mut reader, agent).await?
        };
        self.raise_marks(&ids, use_).await
    }

    /// Raises the mark of each of `ids`, a reviewer's artifacts, to `use_`
    /// where it is weaker: in the row's record and in the folder's `manifest.json`, with no
    /// new artifact and no new hash, since the mark is not hashed. Answers the artifacts
    /// changed. A row that is gone is left; a manifest that cannot be written again is
    /// logged, and the row stays raised.
    ///
    /// # Errors
    ///
    /// The store's failure; nothing is raised then.
    pub(crate) async fn raise_marks(
        &self,
        ids: &[ArtifactId],
        use_: ArtifactUse,
    ) -> Result<Vec<Artifact>, ArtifactsError> {
        let mut tx = self.inner.store.begin_write().await?;
        let mut raised = Vec::new();
        // The same content filed after a raised artifact, by any agent, is raised with it.
        let mut all: Vec<ArtifactId> = Vec::new();
        for id in ids {
            for found in std::iter::once(*id).chain(same_content_after_in(&mut tx, *id).await?) {
                if !all.contains(&found) {
                    all.push(found);
                }
            }
        }
        for id in &all {
            let Some(mut artifact) = artifact_in(&mut tx, *id).await? else {
                continue;
            };
            if mark_rank(artifact.use_) >= mark_rank(use_) {
                continue;
            }
            artifact.use_ = use_;
            rewrite_artifact_in(&mut tx, &artifact).await?;
            raised.push(artifact);
        }
        tx.commit().await.map_err(StoreError::from)?;
        let (dir, written) = (self.inner.dir.clone(), raised.clone());
        let finished = blocking("write a raised mark's manifest", move || {
            for artifact in written {
                if rewrite_manifest(&dir.join(artifact.id.to_string()), &artifact).is_err() {
                    tracing::warn!(artifact = %artifact.id, "a raised mark's manifest could not be written");
                }
            }
        })
        .await;
        if finished.is_err() {
            tracing::warn!("a raised mark's manifests could not be written");
        }
        Ok(raised)
    }

    /// The rows of a placed artifact, in one write transaction: the
    /// newest's check, the owner's cap with its drops, the runtime's cap
    /// and the insert. No file is touched while it is held.
    async fn add_rows(
        &self,
        header: &ArtifactHeader,
        artifact: &mut Artifact,
        hash: String,
        data_bytes: u64,
    ) -> Result<Rows, ArtifactsError> {
        let mut tx = self.inner.store.begin_write().await?;
        if let Some(key) = &header.key {
            let earlier = strictest_mark_in(&mut tx, &header.owner, key, &hash).await?;
            match newest_from_in(&mut tx, &header.owner, key).await? {
                Some(newest) if newest.hash == hash && newest.maker == header.made_by.agent => {
                    tx.rollback().await.map_err(StoreError::from)?;
                    return Ok(Rows::Unchanged(newest.id));
                }
                Some(newest) => {
                    artifact.supersedes = Some(newest.id);
                    artifact.use_ = inherited_mark(header.use_, earlier);
                }
                None => {
                    artifact.supersedes = None;
                    artifact.use_ = header.use_;
                }
            }
        }
        let Some(dropped) = self.make_room(&mut tx, &header.owner, data_bytes).await? else {
            tx.rollback().await.map_err(StoreError::from)?;
            return Err(ArtifactsError::NoRoom(OWNER_FULL));
        };
        if total_bytes_in(&mut tx).await?.saturating_add(data_bytes) > self.inner.limits.total_bytes
        {
            tx.rollback().await.map_err(StoreError::from)?;
            return Err(ArtifactsError::NoRoom(RUNTIME_FULL));
        }
        let row = RowKey {
            key: header.key.clone(),
            hash,
            data_bytes,
        };
        insert_artifact_in(&mut tx, artifact, &row).await?;
        tx.commit().await.map_err(StoreError::from)?;
        Ok(Rows::Added(dropped))
    }

    /// Makes room for `adding` bytes under `owner`'s cap, dropping the videos
    /// of the owner's oldest walkthroughs first, inside the commit's
    /// transaction. Answers the walkthroughs changed, or `None` when not
    /// enough room could be made.
    async fn make_room(
        &self,
        tx: &mut sqlx::SqliteConnection,
        owner: &Owner,
        adding: u64,
    ) -> Result<Option<Vec<(Artifact, Vec<String>)>>, ArtifactsError> {
        let held = owner_bytes_in(tx, owner).await?;
        let room = self.inner.limits.owner_bytes;
        let Some(mut need) = held
            .saturating_add(adding)
            .checked_sub(room)
            .filter(|n| *n > 0)
        else {
            return Ok(Some(Vec::new()));
        };
        let mut dropped = Vec::new();
        for mut walkthrough in oldest_walkthroughs_in(tx, owner).await? {
            let (videos, kept): (Vec<ArtifactFile>, Vec<ArtifactFile>) = walkthrough
                .files
                .into_iter()
                .partition(|f| f.media.class() == MediaClass::Video);
            walkthrough.files = kept;
            if videos.is_empty() {
                continue;
            }
            let freed: u64 = videos.iter().map(|f| f.bytes).sum();
            walkthrough
                .refused
                .extend(videos.iter().map(|f| RefusedFile {
                    name: f.name.clone(),
                    why: FileRefusal::Dropped.sentence().to_owned(),
                }));
            let left: u64 = walkthrough.files.iter().map(|f| f.bytes).sum();
            replace_artifact_in(tx, &walkthrough, left).await?;
            dropped.push((walkthrough, videos.into_iter().map(|f| f.name).collect()));
            need = need.saturating_sub(freed);
            if need == 0 {
                return Ok(Some(dropped));
            }
        }
        Ok(None)
    }

    /// Counts an artifact filing stages, for the tests.
    fn note_staged(&self) {
        #[cfg(test)]
        self.inner
            .staged
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    /// Calls the test's hook, if any, with a surveyed candidate's key.
    fn after_survey(&self, _key: &str) {
        #[cfg(test)]
        if let Some(hook) = &*self
            .inner
            .after_survey
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
        {
            hook(_key);
        }
    }

    /// Sets the test's hook between a candidate's survey and its staging.
    #[cfg(test)]
    pub(crate) fn set_after_survey(&self, hook: AfterSurvey) {
        *self
            .inner
            .after_survey
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(hook);
    }

    /// How many artifacts filing has staged.
    #[cfg(test)]
    pub(crate) fn staged_count(&self) -> usize {
        self.inner.staged.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// The group of `intent`, as the runtime knows it.
    ///
    /// # Errors
    ///
    /// [`ArtifactsError::Store`] when it cannot be read.
    pub(crate) async fn group_of(&self, intent: IntentId) -> Result<IntentGroup, ArtifactsError> {
        Ok(self.inner.intents.group_of(intent).await?)
    }

    /// The artifacts of the query's intent or group, newest first, each
    /// without its body: one review's body may hold hundreds of findings,
    /// so a body is read from [`ArtifactsService::get`].
    ///
    /// # Errors
    ///
    /// [`ArtifactsError::Invalid`] unless exactly one of the two is given;
    /// [`ArtifactsError::Store`] when they cannot be read.
    pub async fn list(&self, query: ArtifactsQuery) -> Result<Artifacts, ArtifactsError> {
        if query.intent.is_some() == query.group.is_some() {
            return Err(ArtifactsError::Invalid(
                "Give one of intent or group.".to_owned(),
            ));
        }
        let artifacts = self
            .inner
            .store
            .artifacts_of(&query, MAX_LIST_LIMIT)
            .await?
            .iter()
            .map(Artifact::for_event)
            .collect();
        Ok(Artifacts { artifacts })
    }

    /// The artifact `id`, with its body.
    ///
    /// # Errors
    ///
    /// [`ArtifactsError::Store`] when it cannot be read.
    pub async fn get(&self, id: ArtifactId) -> Result<Option<Artifact>, ArtifactsError> {
        Ok(self.inner.store.artifact(id).await?)
    }

    /// The newest artifact of the same owner and key as `id` (itself when
    /// none is newer, or when it replaces none); `None` when `id` is gone.
    ///
    /// # Errors
    ///
    /// [`ArtifactsError::Store`] when it cannot be read.
    pub async fn newest_of(&self, id: ArtifactId) -> Result<Option<Artifact>, ArtifactsError> {
        let newest: Option<String> = sqlx::query_scalar(
            "SELECT later.id FROM artifacts AS named \
             JOIN artifacts AS later \
               ON later.intent_id IS named.intent_id AND later.group_id IS named.group_id \
              AND later.source = named.source \
             WHERE named.id = ? \
             ORDER BY later.made_at DESC, later.rowid DESC LIMIT 1",
        )
        .bind(id.to_string())
        .fetch_optional(self.inner.store.reader())
        .await
        .map_err(StoreError::from)?;
        let newest = match newest.map(|text| text.parse::<ArtifactId>()) {
            Some(Ok(newest)) => newest,
            // A key of none, or an id that does not read: the one named.
            Some(Err(_)) | None => id,
        };
        self.get(newest).await
    }

    /// One of artifact `id`'s files, opened to read, never through a link.
    ///
    /// # Errors
    ///
    /// [`ArtifactsError::NotFound`] with `artifact_not_found` or
    /// `file_not_found`; [`ArtifactsError::Io`] when it cannot be opened.
    pub async fn open_file(
        &self,
        id: ArtifactId,
        name: &str,
    ) -> Result<(ArtifactFile, tokio::fs::File), ArtifactsError> {
        let artifact = self
            .get(id)
            .await?
            .ok_or(ArtifactsError::NotFound("artifact_not_found"))?;
        let not_found = ArtifactsError::NotFound("file_not_found");
        if !is_file_name(name) {
            return Err(not_found);
        }
        let Some(file) = artifact.files.into_iter().find(|f| f.name == name) else {
            return Err(not_found);
        };
        let path = self.inner.dir.join(id.to_string()).join(name);
        let opened = tokio::task::spawn_blocking(move || {
            rustix::fs::open(
                &path,
                OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            )
        })
        .await
        .map_err(|_| ArtifactsError::Io("open an artifact's file"))?;
        match opened {
            Ok(fd) => Ok((file, tokio::fs::File::from_std(std::fs::File::from(fd)))),
            Err(rustix::io::Errno::NOENT) => Err(not_found),
            Err(_) => Err(ArtifactsError::Io("open an artifact's file")),
        }
    }
}

#[cfg(test)]
mod tests;
