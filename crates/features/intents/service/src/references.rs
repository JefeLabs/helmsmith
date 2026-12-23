//! An intent's References as this runtime checks and gives them: the checks
//! that need this computer (the pushed secret-file patterns and the keys in
//! the home folder of the OS user the daemon runs as), and what the brief
//! says of each. Nothing here logs a path, a label or a file's text.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use helmsmith_agents_service::{ReferenceCopies, ReferenceCopy, SetPlan};
use helmsmith_artifacts_service::ArtifactsService;
use helmsmith_kernel::git;
use helmsmith_kernel::paths::repo_folder_name;
use helmsmith_protocol::agent::Repo;
use helmsmith_protocol::ids::ArtifactId;
use helmsmith_protocol::intent::{name_text, Intent};
use helmsmith_protocol::references::{reference_refusal, Reference, ReferenceAt, Refused};
use helmsmith_protocol::secret_files::is_home_secret;
use rustix::fs::{FileType, Mode, OFlags};

use crate::brief::{Given, GivenReference, Place};
use crate::error::{self, IntentError};
use crate::IntentService;

/// The most bytes of one copied file: longer is cut, ending with [`CUT_LINE`].
pub const REFERENCE_FILE_MAX: usize = 1024 * 1024;
/// The most bytes of all of one agent's copies.
pub const REFERENCES_TOTAL_MAX: usize = 8 * 1024 * 1024;
/// The most time all of one start's reads take, under the start lock.
pub const REFERENCES_READ_TIME: Duration = Duration::from_secs(30);
/// The line a cut copy ends with.
const CUT_LINE: &str = "\n\n(Cut at 1 MiB.)";

/// The bounds of one start's copies ([`REFERENCES_TOTAL_MAX`],
/// [`REFERENCES_READ_TIME`]).
#[derive(Debug, Clone, Copy)]
pub(crate) struct ReferenceLimits {
    pub(crate) total: usize,
    pub(crate) time: Duration,
}

impl Default for ReferenceLimits {
    fn default() -> Self {
        ReferenceLimits {
            total: REFERENCES_TOTAL_MAX,
            time: REFERENCES_READ_TIME,
        }
    }
}

/// An intent's References as one start gives them: what its brief says of
/// each, and the copies its unit's `.references/` gets.
#[derive(Debug, Clone, Default)]
pub struct Resolved {
    pub given: Vec<GivenReference>,
    pub copies: ReferenceCopies,
}

/// Where a start's agent works, as its References see it.
enum Seen<'a> {
    /// A set on this computer with no sandbox: copies are written.
    Set(&'a SetPlan),
    /// A set in a sandbox (a Strands Box or a Docker Sandboxes set): its
    /// copies are at `<name>/`, nothing is copied.
    SandboxSet(&'a SetPlan),
    /// One copy of the intent's own repository, in a place where nothing
    /// is checked.
    OneCopy,
    /// The intent's own plain folder, read in place.
    Folder,
    /// A flow run's trigger: nothing is checked or copied.
    Nowhere,
}

/// Why a Reference was not given, by class: what the log says, never the
/// sentence (which can name a path).
#[derive(Debug, Clone, Copy)]
enum Class {
    Secret,
    Missing,
    NotAFile,
    Room,
    Unread,
    Late,
    NotHere,
}

impl IntentService {
    /// The home folder of the OS user the daemon runs as, canonical, whose
    /// keys no Reference may name; `None`: not known, and that check is
    /// skipped (said once, here, by class).
    pub fn set_user_home(&self, home: Option<PathBuf>) {
        let home = home.map(|home| std::fs::canonicalize(&home).unwrap_or(home));
        if home.is_none() {
            tracing::warn!("no home folder is known: References to its keys are not checked");
        }
        *self
            .inner
            .user_home
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = home;
    }

    /// The artifacts kept on this runtime, which an artifact's Reference is
    /// copied from; `None`: none are kept here.
    pub fn set_artifacts(&self, artifacts: Option<ArtifactsService>) {
        *self
            .inner
            .artifacts
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = artifacts;
    }

    fn artifacts(&self) -> Option<ArtifactsService> {
        self.inner
            .artifacts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Sets how many bytes all of one start's copies hold and how long all
    /// its reads take, for tests.
    #[cfg(feature = "test-util")]
    pub fn set_reference_limits(&self, total: usize, time: Duration) {
        *self
            .inner
            .reference_limits
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = ReferenceLimits { total, time };
    }

    fn reference_limits(&self) -> ReferenceLimits {
        *self
            .inner
            .reference_limits
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    /// The home set by [`Self::set_user_home`].
    fn user_home(&self) -> Option<PathBuf> {
        self.inner
            .user_home
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// The secret-file patterns pushed to this runtime, beside the defaults.
    /// None are pushed to a runtime yet.
    pub(crate) async fn secret_patterns(&self) -> Vec<String> {
        Vec::new()
    }

    /// The checks of `refs` that need this computer, after
    /// [`helmsmith_protocol::references::check_references`]: each
    /// repository is one of this runtime's; no path or file is a secret by
    /// the pushed patterns; and no file lies among the home folder's keys.
    ///
    /// # Errors
    ///
    /// `Invalid` naming the Reference's number and the rule, never its text;
    /// the store's.
    pub(crate) async fn refuse_secret_references(
        &self,
        refs: &[Reference],
    ) -> Result<(), IntentError> {
        let patterns = self.secret_patterns().await;
        let home = self.user_home();
        for (n, r) in refs.iter().enumerate() {
            let refuse = |why: &str| IntentError::Invalid(format!("Reference {}: {why}", n + 1));
            match &r.at {
                ReferenceAt::Repo { repo_id, path, .. } => {
                    if let Some(refused) = reference_refusal(path, &patterns) {
                        return Err(refuse(refused.sentence()));
                    }
                    let repo = error::named_repo(&self.inner.store, *repo_id)
                        .await?
                        .ok_or_else(|| refuse("no such repository on this runtime."))?;
                    if let Some(home) = &home {
                        if lies_among_keys(home, &repo.path, path).await {
                            return Err(refuse(
                                helmsmith_protocol::references::Refused::Secret.sentence(),
                            ));
                        }
                    }
                }
                ReferenceAt::Artifact { file, .. } => {
                    if let Some(refused) = reference_refusal(file, &patterns) {
                        return Err(refuse(refused.sentence()));
                    }
                }
            }
        }
        Ok(())
    }
}

/// Whether `path` of the repository at `folder` lies among the keys of
/// `home` (canonical), by the repository's canonical folder.
async fn lies_among_keys(home: &Path, folder: &Path, path: &str) -> bool {
    let folder = tokio::fs::canonicalize(folder)
        .await
        .unwrap_or_else(|_| folder.to_path_buf());
    is_home_secret(home, &folder.join(path))
}

impl IntentService {
    /// `intent`'s References for a start in `place` (`plan`, its set's plan,
    /// when it makes one): each first checked against the secret files, git's
    /// own files and the home folder's keys, and then, in order, named in the
    /// agent's own copy, copied (a set on this computer with no sandbox), or
    /// listed as not copied here. Every read is bounded, and all of them
    /// together; a Reference that cannot be read is not given, and the start
    /// goes on. Logged by the intent's id, the Reference's number and a
    /// class, never a path, a label or a text.
    pub async fn resolve_references(
        &self,
        intent: &Intent,
        place: &Place,
        plan: Option<&SetPlan>,
    ) -> Resolved {
        let seen = match (place, plan) {
            (Place::Set(_), Some(plan)) => Seen::Set(plan),
            (Place::BoxSet(_) | Place::SandboxSet { .. }, Some(plan)) => Seen::SandboxSet(plan),
            (Place::Folder | Place::SandboxedFolder, _) => Seen::Folder,
            (Place::FlowRun, _) => Seen::Nowhere,
            _ => Seen::OneCopy,
        };
        let patterns = self.secret_patterns().await;
        let limits = self.reference_limits();
        let started = Instant::now();
        let takes_folder = match &seen {
            Seen::Set(plan) => plan
                .members
                .iter()
                .map(|m| &m.name)
                .chain(plan.outside.iter().map(|c| &c.name))
                .any(|name| name.eq_ignore_ascii_case(helmsmith_agents_service::REFERENCES_FOLDER)),
            _ => false,
        };
        let mut resolved = Resolved {
            given: Vec::with_capacity(intent.references.len()),
            copies: ReferenceCopies {
                copies: Vec::new(),
                patterns: patterns.clone(),
            },
        };
        let mut total = 0usize;
        for (index, r) in intent.references.iter().enumerate() {
            let number = index + 1;
            let left = limits.time.saturating_sub(started.elapsed());
            let step = Step {
                intent,
                seen: &seen,
                patterns: &patterns,
                takes_folder,
                left,
            };
            let given = match self.given_one(&step, number, r).await {
                Ok(Found::Given(given)) => given,
                Ok(Found::Copy { copy, note }) => {
                    if total.saturating_add(copy.text.len()) > limits.total {
                        log_not_given(intent, number, Class::Room);
                        Given::NotGiven("not copied: the references' room (8 MiB) is used".into())
                    } else {
                        total += copy.text.len();
                        let path = format!("../.references/{:02}/{}", copy.number, copy.name);
                        resolved.copies.copies.push(copy);
                        Given::Copied { path, note }
                    }
                }
                Err((class, why)) => {
                    log_not_given(intent, number, class);
                    Given::NotGiven(why)
                }
            };
            resolved.given.push(GivenReference {
                kind: r.kind,
                label: r.shown_label(),
                given,
            });
        }
        resolved
    }

    /// What reference `number` (`r`) of `step`'s intent gives.
    async fn given_one(
        &self,
        step: &Step<'_>,
        number: usize,
        r: &Reference,
    ) -> Result<Found, (Class, String)> {
        // The secret files first, in every place: nothing of one is read.
        let named = match &r.at {
            ReferenceAt::Repo { path, .. } => path.as_str(),
            ReferenceAt::Artifact { file, .. } => file.as_str(),
        };
        if let Some(refused) = reference_refusal(named, step.patterns) {
            return Err((Class::Secret, not_copied(refused).into()));
        }
        match &r.at {
            ReferenceAt::Repo {
                repo_id,
                path,
                commit,
            } => {
                let repo = match error::named_repo(&self.inner.store, *repo_id).await {
                    Ok(Some(repo)) => repo,
                    Ok(None) => return Err((Class::Missing, "not found on this runtime".into())),
                    Err(_) => return Err((Class::Unread, "could not be read".into())),
                };
                if let Some(home) = self.user_home() {
                    if lies_among_keys(&home, &repo.path, path).await {
                        return Err((Class::Secret, not_copied(Refused::Secret).into()));
                    }
                }
                if commit.is_none() {
                    if let Some(found) = self.in_copy(step, &repo, path).await {
                        return found;
                    }
                }
                match step.seen {
                    Seen::Set(_) if step.takes_folder => Err((
                        Class::NotHere,
                        "not copied: a working copy has the references folder's name".into(),
                    )),
                    Seen::Set(_) => {
                        read_repo_file(&repo, path, commit.as_deref(), number, step.left).await
                    }
                    _ => Err((
                        Class::NotHere,
                        format!(
                            "{}: {path} (not copied here)",
                            name_text(&repo_folder_name(&repo.path))
                        ),
                    )),
                }
            }
            ReferenceAt::Artifact { artifact_id, file } => match step.seen {
                Seen::Set(_) if step.takes_folder => Err((
                    Class::NotHere,
                    "not copied: a working copy has the references folder's name".into(),
                )),
                Seen::Set(_) => {
                    self.read_artifact_file(*artifact_id, file, number, step.left)
                        .await
                }
                _ => Err((
                    Class::NotHere,
                    format!("an artifact's {file} (not copied here)"),
                )),
            },
        }
    }

    /// Where `path` of `repo` is in the agent's own copy, when the agent has
    /// a copy of `repo` in `step`'s place: given there when it is found,
    /// else not given; `None` when it has no copy of `repo`.
    async fn in_copy(
        &self,
        step: &Step<'_>,
        repo: &Repo,
        path: &str,
    ) -> Option<Result<Found, (Class, String)>> {
        let missing = || Err((Class::Missing, "not found in your copy".to_owned()));
        match step.seen {
            Seen::Set(plan) | Seen::SandboxSet(plan) => {
                let at = plan.members.iter().position(|m| m.repo.id == repo.id)?;
                let member = &plan.members[at];
                let named = match step.seen {
                    Seen::Set(_) if at == 0 => path.to_owned(),
                    Seen::Set(_) => format!("../{}/{path}", member.name),
                    _ => format!("{}/{path}", member.name),
                };
                let there = tokio::time::timeout(
                    git::local_timeout().min(step.left),
                    git::show_file(&member.repo.path, &member.start, path, 1),
                )
                .await;
                Some(match there {
                    Ok(Ok(Some(_))) => Ok(Found::Given(Given::InCopy(named))),
                    _ => missing(),
                })
            }
            Seen::OneCopy if repo.id == step.intent.repo_id => {
                Some(Ok(Found::Given(Given::InCopy(path.to_owned()))))
            }
            Seen::Folder if repo.id == step.intent.repo_id => {
                let read = read_plain(repo.path.clone(), path.to_owned(), 1, step.left).await;
                Some(match read {
                    Ok(_) => Ok(Found::Given(Given::InCopy(path.to_owned()))),
                    Err(_) => missing(),
                })
            }
            _ => None,
        }
    }

    /// The copy of artifact `id`'s file `file`: of the newest artifact of
    /// its owner and key when that one holds the file, else of the one
    /// named.
    async fn read_artifact_file(
        &self,
        id: ArtifactId,
        file: &str,
        number: usize,
        left: Duration,
    ) -> Result<Found, (Class, String)> {
        let Some(artifacts) = self.artifacts() else {
            return Err((
                Class::NotHere,
                "not given: this runtime keeps no artifacts".into(),
            ));
        };
        let gone = || (Class::Missing, "not found on this runtime".to_owned());
        let named = artifacts
            .get(id)
            .await
            .map_err(|_| unread())?
            .ok_or_else(gone)?;
        let newest = artifacts
            .newest_of(id)
            .await
            .map_err(|_| unread())?
            .unwrap_or_else(|| named.clone());
        let holds =
            |a: &helmsmith_protocol::artifacts::Artifact| a.files.iter().any(|f| f.name == file);
        let (from, note) = if holds(&newest) && newest.id != named.id {
            (
                newest.clone(),
                format!("the newest version, filed {}", filed(&newest)),
            )
        } else if holds(&named) && newest.id != named.id {
            (
                named.clone(),
                format!("filed {}; a newer version has no such file", filed(&named)),
            )
        } else {
            (named.clone(), format!("filed {}", filed(&named)))
        };
        let opened = artifacts
            .open_file(from.id, file)
            .await
            .map_err(|_| gone())?;
        let mut handle = opened.1.into_std().await;
        let read = tokio::time::timeout(
            git::local_timeout().min(left),
            tokio::task::spawn_blocking(move || {
                let mut bytes = Vec::new();
                let limit = u64::try_from(REFERENCE_FILE_MAX + 1).unwrap_or(u64::MAX);
                (&mut handle)
                    .take(limit)
                    .read_to_end(&mut bytes)
                    .map(|_| bytes)
            }),
        )
        .await;
        let bytes = match read {
            Ok(Ok(Ok(bytes))) => bytes,
            Ok(_) => return Err(unread()),
            Err(_) => return Err(late()),
        };
        Ok(Found::Copy {
            copy: copy_of(number, file, &bytes, from.made_at.into()),
            note,
        })
    }
}

/// What one start knows while it gives its References.
struct Step<'a> {
    intent: &'a Intent,
    seen: &'a Seen<'a>,
    patterns: &'a [String],
    takes_folder: bool,
    /// The time left of the start's reads.
    left: Duration,
}

/// What one Reference gives: words, or a copy and how old it is.
enum Found {
    Given(Given),
    Copy { copy: ReferenceCopy, note: String },
}

fn not_copied(refused: Refused) -> &'static str {
    match refused {
        Refused::Secret => "not copied: a secret file",
        Refused::GitOwn => "not copied: git's own files",
    }
}

fn unread() -> (Class, String) {
    (Class::Unread, "could not be read".into())
}

fn late() -> (Class, String) {
    (Class::Late, "could not be read in time".into())
}

fn log_not_given(intent: &Intent, number: usize, class: Class) {
    tracing::info!(intent_id = %intent.id, reference = number, class = ?class, "a reference was not given");
}

/// An artifact's filing time as a brief writes it.
fn filed(artifact: &helmsmith_protocol::artifacts::Artifact) -> String {
    artifact.made_at.format("%Y-%m-%d %H:%M UTC").to_string()
}

/// The copy numbered `number` of `name`, its text `bytes` (cut past
/// [`REFERENCE_FILE_MAX`], at a character boundary, with [`CUT_LINE`]).
fn copy_of(number: usize, name: &str, bytes: &[u8], modified: SystemTime) -> ReferenceCopy {
    let mut text = String::from_utf8_lossy(bytes).into_owned();
    if text.len() > REFERENCE_FILE_MAX {
        let mut end = REFERENCE_FILE_MAX;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text.push_str(CUT_LINE);
    }
    ReferenceCopy {
        number: u8::try_from(number).unwrap_or(u8::MAX),
        name: name.to_owned(),
        text,
        modified,
    }
}

/// The copy of `path` of `repo`: a plain folder's file read in place, a
/// repository's at `commit`, else at the commit its default branch points
/// at.
async fn read_repo_file(
    repo: &Repo,
    path: &str,
    commit: Option<&str>,
    number: usize,
    left: Duration,
) -> Result<Found, (Class, String)> {
    let name = path.rsplit('/').next().unwrap_or(path);
    if repo.is_plain() {
        if commit.is_some() {
            return Err((
                Class::Missing,
                "not found: this folder has no history".into(),
            ));
        }
        let (bytes, modified) = read_plain(
            repo.path.clone(),
            path.to_owned(),
            REFERENCE_FILE_MAX + 1,
            left,
        )
        .await?;
        return Ok(Found::Copy {
            copy: copy_of(number, name, &bytes, modified),
            note: "as it is in its folder".into(),
        });
    }
    let bound = git::local_timeout().min(left);
    let rev = match commit {
        Some(commit) => commit.to_owned(),
        None => format!("refs/heads/{}", repo.default_branch().unwrap_or("main")),
    };
    let id = match tokio::time::timeout(bound, git::rev_parse(&repo.path, &rev)).await {
        Ok(Ok(Some(id))) => id,
        Ok(Ok(None)) => {
            let short = commit.map_or("its default branch", |c| &c[..8]);
            return Err((Class::Missing, format!("not found at {short}")));
        }
        Ok(Err(_)) => return Err(unread()),
        Err(_) => return Err(late()),
    };
    let short = &id[..8.min(id.len())];
    if commit.is_some_and(|c| c != id) {
        return Err((Class::Missing, format!("not found at {short}")));
    }
    let text = match tokio::time::timeout(
        bound,
        git::show_file(&repo.path, &id, path, REFERENCE_FILE_MAX + 1),
    )
    .await
    {
        Ok(Ok(Some(text))) => text,
        Ok(Ok(None)) => return Err((Class::Missing, format!("not found at {short}"))),
        Ok(Err(_)) => return Err(unread()),
        Err(_) => return Err(late()),
    };
    let seconds = match tokio::time::timeout(bound, git::commit_time(&repo.path, &id)).await {
        Ok(Ok(Some(seconds))) => seconds,
        _ => 0,
    };
    let modified =
        SystemTime::UNIX_EPOCH + Duration::from_secs(u64::try_from(seconds).unwrap_or(0));
    Ok(Found::Copy {
        copy: copy_of(number, name, text.as_bytes(), modified),
        note: format!("at {short}"),
    })
}

/// At most `max` bytes of `path` in the plain folder `root`, and its time:
/// each folder opened from the one before it and never through a link, the
/// file opened so that it never blocks (a FIFO, a device) and read only when
/// it is a regular file. Bounded by [`git::local_timeout`] and `left`.
async fn read_plain(
    root: PathBuf,
    path: String,
    max: usize,
    left: Duration,
) -> Result<(Vec<u8>, SystemTime), (Class, String)> {
    let read = tokio::time::timeout(
        git::local_timeout().min(left),
        tokio::task::spawn_blocking(move || read_plain_now(&root, &path, max)),
    )
    .await;
    match read {
        Ok(Ok(found)) => found,
        Ok(Err(_)) => Err(unread()),
        Err(_) => Err(late()),
    }
}

fn read_plain_now(
    root: &Path,
    path: &str,
    max: usize,
) -> Result<(Vec<u8>, SystemTime), (Class, String)> {
    let folder_flags =
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let missing = || (Class::Missing, "not found".to_owned());
    let not_a_file = || (Class::NotAFile, "not a file".to_owned());
    let mut segments: Vec<&str> = path.split('/').collect();
    let name = segments.pop().ok_or_else(missing)?;
    let mut at = rustix::fs::open(root, folder_flags, Mode::empty()).map_err(|_| unread())?;
    for segment in segments {
        at =
            rustix::fs::openat(&at, segment, folder_flags, Mode::empty()).map_err(|e| match e {
                rustix::io::Errno::NOENT => missing(),
                _ => not_a_file(),
            })?;
    }
    let file_flags =
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
    let file = rustix::fs::openat(&at, name, file_flags, Mode::empty()).map_err(|e| match e {
        rustix::io::Errno::NOENT => missing(),
        _ => not_a_file(),
    })?;
    let stat = rustix::fs::fstat(&file).map_err(|_| unread())?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
        return Err(not_a_file());
    }
    let seconds = u64::try_from(stat.st_mtime).unwrap_or(0);
    let modified = SystemTime::UNIX_EPOCH + Duration::from_secs(seconds);
    let mut bytes = Vec::new();
    std::fs::File::from(file)
        .take(u64::try_from(max).unwrap_or(u64::MAX))
        .read_to_end(&mut bytes)
        .map_err(|_| unread())?;
    Ok((bytes, modified))
}
