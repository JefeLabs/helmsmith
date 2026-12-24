//! The skill packs service: the list of packs the app chose, the person's
//! answer to the fetch question for each pack's pin, and the folders of the
//! packs fetched under `<home>/skill-packs/<pack>/<commit>/`.
//!
//! A list is checked whole before anything is stored ([`check_list`] under
//! the service's [`AddressRule`]), so a pack's name and commit are always
//! checked values before they name a folder. Until a list is chosen, the
//! service answers its catalogue, each pack not asked about.
//!
//! What a turn takes ([`SkillPacksService::turn_packs`]) is read from memory:
//! the packs that are on and fetched at their pin, in the list's order.
//! What each of them holds ([`SkillPacksService::catalog`]) is read once per
//! pack and commit and kept.
//!
//! A pin is fetched only once the person answered Fetch for it
//! ([`SkillPacksService::answer`]), one at a time in the list's order, into a
//! `.fetch-*` folder that is renamed into place only once it is complete and
//! checked. A fetch whose pin changed meanwhile is dropped. At the daemon's
//! start, what a fetch left and the folders no row names are removed, and no
//! link is ever followed.

mod catalog;
mod fetch;
pub mod routes;
pub mod rows;
mod skills;
mod text;

pub use catalog::SkillFileStart;
pub use routes::SkillTextMask;
pub use skills::{find_skills, role_skills, FoundSkill, ResolvedSkill, MAX_SKILLS};
pub use text::{excerpt, needs_skill_text, skill_text, CUT_LINE, SKILL_TEXT_MAX};

use std::collections::HashSet;
use std::fmt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use axum::http::StatusCode;
use helmsmith_kernel::events::EventBus;
use helmsmith_kernel::http::ApiError;
use helmsmith_kernel::paths::Paths;
use helmsmith_kernel::store::{Store, StoreError};
use helmsmith_kernel::tasks::TaskScope;
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::skill_packs::{
    check_list, AddressRule, FetchAnswer, SkillPackChoice, SkillPackState, SkillPackStatus,
    SkillPacks,
};

use crate::rows::{SkillPackRow, SkillPackRows};

/// What the service is built from.
pub struct SkillPacksConfig {
    pub store: Store,
    pub paths: Paths,
    pub bus: EventBus,
    pub tasks: TaskScope,
    /// The list answered until one is chosen.
    pub catalogue: Vec<SkillPackChoice>,
    /// Which addresses a pack may come from.
    pub rule: AddressRule,
    /// How long one pack's fetch may take.
    pub fetch_within: Duration,
    /// The most bytes a pack's checkout may hold, its `.git` included.
    pub max_bytes: u64,
}

/// The most bytes a pack's checkout may hold in the daemon.
pub const MAX_PACK_BYTES: u64 = 64 * 1024 * 1024;

/// The skill packs of this runtime. Cheap to clone.
#[derive(Clone)]
pub struct SkillPacksService {
    inner: Arc<Inner>,
}

struct Inner {
    store: Store,
    paths: Paths,
    bus: EventBus,
    tasks: TaskScope,
    catalogue: Vec<SkillPackChoice>,
    rule: AddressRule,
    fetch_within: Duration,
    max_bytes: u64,
    known: Mutex<Known>,
    /// Held by each write, so two lists never interleave.
    writes: tokio::sync::Mutex<()>,
    /// What each pack read holds, by pack and commit.
    kept: catalog::Kept,
}

/// The stored list, kept in memory.
struct Known {
    /// Whether a list was ever chosen.
    chosen: bool,
    rows: Vec<SkillPackRow>,
    /// The pins (pack, commit and address) whose fetch is running.
    in_flight: HashSet<(String, String, String)>,
}

/// A pack's folder for a turn. Its `Debug` shows the pack only, never the
/// folder.
#[derive(Clone, PartialEq, Eq)]
pub struct PackFolder {
    pub pack: String,
    pub folder: PathBuf,
    /// The pack declares an MCP or an LSP server, which a Plan turn could
    /// start: a Plan turn is not given it.
    pub declares_servers: bool,
}

impl fmt::Debug for PackFolder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PackFolder")
            .field("pack", &self.pack)
            .field("declares_servers", &self.declares_servers)
            .finish_non_exhaustive()
    }
}

/// Why a call of the service was refused.
#[derive(Debug, thiserror::Error)]
pub enum SkillPacksError {
    /// The list was refused; the sentence says why.
    #[error("{0}")]
    Invalid(String),
    /// An answer named pins that are not the list's now.
    #[error("{NOT_APPROVED}")]
    NotApproved,
    #[error("store: {0}")]
    Store(#[from] StoreError),
    /// A pack repository's tags could not be read; the sentence says why.
    #[error("{0}")]
    TagsFailed(String),
}

/// The refusal of an answer for pins the list no longer holds.
pub const NOT_APPROVED: &str = "The skill packs changed. Look at them again.";

impl From<SkillPacksError> for ApiError {
    fn from(e: SkillPacksError) -> Self {
        match e {
            SkillPacksError::Invalid(sentence) => {
                ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "invalid", sentence)
            }
            SkillPacksError::NotApproved => {
                ApiError::new(StatusCode::CONFLICT, "not_approved", NOT_APPROVED)
            }
            SkillPacksError::Store(e) => ApiError::from(e),
            SkillPacksError::TagsFailed(sentence) => {
                ApiError::new(StatusCode::BAD_GATEWAY, "tags_failed", sentence)
            }
        }
    }
}

impl SkillPacksService {
    /// Reads the stored list, and removes from `<home>/skill-packs` what a
    /// fetch left and every pack folder no row names.
    ///
    /// # Errors
    ///
    /// [`SkillPacksError::Store`] when the list cannot be read.
    pub async fn open(config: SkillPacksConfig) -> Result<SkillPacksService, SkillPacksError> {
        let chosen = config.store.skill_packs_chosen().await?;
        let rows = config.store.skill_pack_rows().await?;
        fetch::sweep(&config.paths.skill_packs_dir(), &rows);
        Ok(SkillPacksService {
            inner: Arc::new(Inner {
                store: config.store,
                paths: config.paths,
                bus: config.bus,
                tasks: config.tasks,
                catalogue: config.catalogue,
                rule: config.rule,
                fetch_within: config.fetch_within,
                max_bytes: config.max_bytes,
                known: Mutex::new(Known {
                    chosen,
                    rows,
                    in_flight: HashSet::new(),
                }),
                writes: tokio::sync::Mutex::new(()),
                kept: catalog::Kept::default(),
            }),
        })
    }

    /// Reads the stored list again, as a fetch's end does.
    #[cfg(test)]
    pub(crate) async fn read_rows_again(&self) {
        let rows = self
            .inner
            .store
            .skill_pack_rows()
            .await
            .unwrap_or_else(|e| panic!("the rows: {e}"));
        self.known().rows = rows;
    }

    fn known(&self) -> MutexGuard<'_, Known> {
        self.inner
            .known
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// The list and where each pack stands. Until a list is chosen, the
    /// catalogue, each pack not asked about.
    pub async fn list(&self) -> SkillPacks {
        let (rows, in_flight) = {
            let known = self.known();
            let rows = if known.chosen {
                known.rows.clone()
            } else {
                (0_i64..)
                    .zip(&self.inner.catalogue)
                    .map(|(position, choice)| SkillPackRow::new(position, choice.clone()))
                    .collect()
            };
            (rows, known.in_flight.clone())
        };
        let mut packs = Vec::with_capacity(rows.len());
        for row in rows {
            let pin = &row.choice.pin;
            let is_folder = self.is_folder(&pin.pack, &pin.commit);
            let fetching = in_flight.contains(&fetch::in_flight_key(pin));
            packs.push(status_of(row, is_folder, fetching));
        }
        SkillPacks { packs }
    }

    /// Replaces the list with `packs` and answers it. A pack whose pin is
    /// unchanged keeps its answer and its fetch; any other is not asked
    /// about. Publishes `skill_packs_updated`.
    ///
    /// # Errors
    ///
    /// [`SkillPacksError::Invalid`] with the list's first problem, and
    /// nothing changed; [`SkillPacksError::Store`] when it cannot be stored.
    pub async fn put(&self, packs: Vec<SkillPackChoice>) -> Result<SkillPacks, SkillPacksError> {
        check_list(&packs, self.inner.rule).map_err(SkillPacksError::Invalid)?;
        {
            let _write = self.inner.writes.lock().await;
            let rows = self.inner.store.replace_skill_packs(&packs).await?;
            let mut known = self.known();
            known.chosen = true;
            known.rows = rows;
        }
        self.inner.bus.publish(EventKind::SkillPacksUpdated {});
        Ok(self.list().await)
    }

    /// The folders a turn takes: each pack that is on, fetched at its pin
    /// and whose folder is a folder now, in the list's order. A folder
    /// removed since its fetch, or one with a link at any part of its path
    /// from `skill-packs` down, is left out: a link could point the program,
    /// or a container's volume, anywhere.
    pub fn turn_packs(&self) -> Vec<PackFolder> {
        let known = self.known();
        known
            .rows
            .iter()
            .filter(|row| row.choice.on && fetched_at_pin(row))
            .filter(|row| self.is_folder(&row.choice.pin.pack, &row.choice.pin.commit))
            .map(|row| {
                let folder = self.folder(&row.choice.pin.pack, &row.choice.pin.commit);
                PackFolder {
                    pack: row.choice.pin.pack.clone(),
                    declares_servers: fetch::declares_servers(&folder),
                    folder,
                }
            })
            .collect()
    }

    /// Each pack of the list, in order, with the commit its skills can be
    /// read at: its pin's, when it is on, fetched at its pin and its folder
    /// is a folder now; else none. Until a list is chosen, the catalogue,
    /// none of it fetched. Read under one lock, so a pack is never paired
    /// with another pin's commit.
    pub(crate) fn readable_packs(&self) -> Vec<catalog::Readable> {
        let known = self.known();
        if !known.chosen {
            return self
                .inner
                .catalogue
                .iter()
                .map(|choice| (choice.pin.pack.clone(), None))
                .collect();
        }
        known
            .rows
            .iter()
            .map(|row| {
                let pin = &row.choice.pin;
                let readable =
                    row.choice.on && fetched_at_pin(row) && self.is_folder(&pin.pack, &pin.commit);
                (pin.pack.clone(), readable.then(|| pin.commit.clone()))
            })
            .collect()
    }

    /// `<home>/skill-packs/<pack>/<commit>`, for a checked pack and commit.
    fn folder(&self, pack: &str, commit: &str) -> PathBuf {
        self.inner.paths.skill_packs_dir().join(pack).join(commit)
    }

    /// Whether each of `skill-packs`, `<pack>` and `<commit>` is a folder
    /// now, none of them a link.
    fn is_folder(&self, pack: &str, commit: &str) -> bool {
        let dir = self.inner.paths.skill_packs_dir();
        let pack_dir = dir.join(pack);
        let folder = pack_dir.join(commit);
        [dir, pack_dir, folder]
            .iter()
            .all(|part| std::fs::symlink_metadata(part).is_ok_and(|m| m.is_dir()))
    }
}

/// Whether the person said Fetch for the row's commit and it was fetched.
fn fetched_at_pin(row: &SkillPackRow) -> bool {
    let commit = &row.choice.pin.commit;
    row.answer == Some(FetchAnswer::Fetch) && row.fetched_commit.as_ref() == Some(commit)
}

/// Where a row stands, given whether its pin's folder is a folder now and
/// whether its fetch is running.
fn status_of(row: SkillPackRow, is_folder: bool, fetching: bool) -> SkillPackStatus {
    let pack = &row.choice.pin.pack;
    let answered_now = row.answered_commit.as_ref() == Some(&row.choice.pin.commit);
    let (state, sentence) = if fetching {
        (SkillPackState::Fetching, None)
    } else if fetched_at_pin(&row) {
        if is_folder {
            (SkillPackState::Ready, None)
        } else {
            (
                SkillPackState::Failed,
                Some(format!(
                    "The fetched copy of {pack} is missing. Fetch it again."
                )),
            )
        }
    } else if let (Some(failure), true) = (&row.failure, answered_now) {
        (SkillPackState::Failed, Some(failure.clone()))
    } else if row.answer == Some(FetchAnswer::Fetch) && answered_now {
        (
            SkillPackState::Failed,
            Some(format!("Fetching {pack} was cut off. Fetch it again.")),
        )
    } else if row.answer == Some(FetchAnswer::NotNow) && answered_now {
        (SkillPackState::NotNow, None)
    } else {
        (SkillPackState::NotAsked, None)
    };
    let fetched_at = if fetched_at_pin(&row) {
        row.fetched_at
    } else {
        None
    };
    SkillPackStatus {
        choice: row.choice,
        state,
        sentence,
        fetched_at,
    }
}

#[cfg(test)]
mod tests;
