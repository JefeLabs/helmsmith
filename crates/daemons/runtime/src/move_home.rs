//! Moving homes to new folders: what `helmsmithd move-home` does when a
//! person moves their data from `~/.smithagents` to `~/.helmsmith/runtime`.
//!
//! Every path comes from the caller ([`MovePlan::new`]): nothing here
//! resolves a default home. A move:
//! 1. is refused while a home has an open agent whose work is in the home (a
//!    working copy, a container or a sandbox) or a daemon running, or a
//!    nested home under `--from` is not in the plan ([`blockers`]); it
//!    takes each old home's instance lock first, reads the rest under them,
//!    and holds them while it runs. A folder the caller leaves behind
//!    ([`MovePlan::with_left`]) is neither read nor copied: it stays where
//!    it is, and the report lists it;
//! 2. backs each home's databases up with `VACUUM INTO`, and its `app-*.json`
//!    files and `secrets.toml` by copy, into the plan's backups folder;
//! 3. copies each home's own entries ([`home_entry`]: the old home's folder
//!    is shared with other tools) into `<new>.moving-<time>`; in
//!    `worktrees/`, only the folders the home's own database names. Another
//!    tool's entry is neither copied nor searched, stays as it is, and the
//!    report lists it. It leaves out `run/`,
//!    `tmp/`, `backups/`, `mise/` and the sign-in folders `claude-config/`
//!    and `agy-home/`, which stay where they are; modes are kept and links
//!    are copied as links, never followed (one whose target is an absolute
//!    path into an old home is listed). Its databases are written with
//!    `VACUUM INTO` (a live `-wal` is read through, not copied);
//! 4. rewrites each old home's path to the new one in every text file and
//!    every text column of the copy, except where it names a sign-in folder
//!    or another tool's entry, which stay; a hit that is not a whole path
//!    is listed, not changed;
//! 5. verifies each copied database against its backup;
//! 6. writes `moved-from` into each new home's place in the copy;
//! 7. renames the copy to `<new>`: the switch, one rename, and the move's
//!    one point of no return. From then on the resolver takes the new home,
//!    since its `moved-from` names the old one;
//! 8. writes `moved-to` in each old home, the nested homes' first and
//!    `--from`'s last. A failure here is a move done with steps left
//!    ([`MoveReport::steps_left`]); the next start on a new home finishes
//!    its old home's marker ([`settle_moved_home`]).
//!
//! A failure before the switch leaves the old homes as they were, with no
//! marker: a copy that stopped half-way is a `.moving-*` folder that no
//! resolver takes for a home, and the next try makes a copy of its own.
//! Nothing is ever deleted: going back sets the new home aside, and the old
//! home stays until the person removes it.
//!
//! No log line or error names a path.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::str::FromStr as _;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::sqlite::{SqliteConnectOptions, SqliteConnection};
use sqlx::{Connection as _, Row as _};

use crate::agents::rows::cli::CliRows as _;
use crate::engine::container::home_label;
use crate::lifecycle::{acquire_instance_lock, InstanceLock, LockError};
use crate::paths::Paths;
use crate::sign_ins::record::{self, RECORD_VERSION, SIGN_INS_KEY};
use crate::store::{Store, StoreError};
use helmsmith_protocol::agent::AgentProgram;
pub use helmsmith_protocol::daemon::MovedFrom;
use helmsmith_protocol::daemon::{
    home_entry, HomeEntry, NestedMove, INSTANCE_LOCK_FILE, MOVED_FROM, MOVED_TO,
};
use helmsmith_protocol::ids::AgentId;
use helmsmith_protocol::sign_ins::SignInChoice;

/// The sign-in folders a move leaves in the old home: a program keeps
/// signing in from where it did (Claude Code's login is keyed to its
/// folder's path).
pub const KEPT_FOLDERS: [&str; 2] = ["claude-config", "agy-home"];
/// What a home's copy leaves out: what a running daemon makes, scratch
/// files, earlier backups, the private mise root (set up again on first
/// use) and the sign-in folders that stay.
const LEFT_OUT: [&str; 6] = ["run", "tmp", "backups", "mise", "claude-config", "agy-home"];
/// A home's databases, copied with `VACUUM INTO`, never as files.
const DATABASES: [&str; 2] = ["smithagents.db", "smithagents-cache.db"];
/// What SQLite keeps beside a database.
const DATABASE_SIDE_FILES: [&str; 3] = ["-wal", "-shm", "-journal"];

/// What a move does: each old home and its new place, and where the backups
/// go. Made only from paths the caller gives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovePlan {
    /// The user's home the old homes were under: the first old home's parent.
    pub old_user_home: PathBuf,
    /// Each old home and its new place, the first the one `from` named.
    pub homes: Vec<(PathBuf, PathBuf)>,
    /// `<from>/backups/rename-<time>`.
    pub backups: PathBuf,
    /// The time this move is named by (`20261218T000000Z`).
    pub stamp: String,
    /// The folders under `--from` the move leaves where they are: never
    /// read, copied or marked ([`MovePlan::with_left`]).
    pub left: Vec<PathBuf>,
}

/// Why a move cannot start, by agent or by home. An agent is given by its
/// id, the name its row holds and its home, so the app can name it, and
/// the home it is in, while it is not connected to that home.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "blocker", rename_all = "snake_case")]
pub enum Blocker {
    /// An open agent with a working copy in the home.
    OpenWorkingCopy {
        agent: AgentId,
        name: String,
        home: PathBuf,
    },
    /// An open agent that works in a container.
    OpenContainer {
        agent: AgentId,
        name: String,
        home: PathBuf,
    },
    /// An open agent that works in a sandbox.
    OpenSandbox {
        agent: AgentId,
        name: String,
        home: PathBuf,
    },
    /// A working copy in the home of an intent not yet resolved, by the
    /// intent's title (its slug when it has none): the repository's git
    /// still names the copy's folder, and the intent would go on from the
    /// new one, with or without an open agent.
    IntentWorkingCopy { title: String, home: PathBuf },
    /// A working copy in the home of a session still open (it has an open
    /// agent), by the name of the session's agent, as for an intent's.
    SessionWorkingCopy { name: String, home: PathBuf },
    /// A daemon holds the home.
    DaemonRunning { home: PathBuf },
    /// A nested home under the old home that the plan does not name.
    HomeNotInPlan { home: PathBuf },
    /// A folder under the old home, outside the agents' folders, that holds
    /// a state database and a run folder but no lock file that is a plain
    /// file: it looks like a home, but is incomplete, so it is never copied
    /// file by file.
    IncompleteHome { home: PathBuf },
}

/// One copied database, verified against its backup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DbCheck {
    pub home: PathBuf,
    pub file: String,
    pub tables: usize,
}

/// A text file or column where an old home's path was rewritten.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PathRewrite {
    /// The new home, and the file (from the home) or `table.column` there.
    pub home: PathBuf,
    pub place: String,
    pub count: usize,
}

/// A place that names an old home's path in a way the move does not
/// rewrite (a longer name that only starts with it), for the person.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PathFound {
    pub home: PathBuf,
    pub place: String,
}

/// What a move did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct MoveReport {
    pub copied_files: u64,
    pub databases: Vec<DbCheck>,
    pub rewritten: Vec<PathRewrite>,
    pub listed: Vec<PathFound>,
    /// The sign-in folders left in the old homes.
    pub kept_in_place: Vec<PathBuf>,
    /// The folders the plan left behind ([`MovePlan::left`]), still in the
    /// old home.
    pub left_behind: Vec<PathBuf>,
    /// Other tools' files, left as they are: each entry of an old home
    /// that is not the home's own, and each folder only part of which is
    /// ([`helmsmith_protocol::daemon::home_entry`]).
    pub other_tools: Vec<PathBuf>,
    /// The switch was made, but a step after it (an old home's `moved-to`)
    /// failed: the move is done, and the next start on the new home
    /// finishes it.
    pub steps_left: bool,
}

/// A step of a move, in its order: where the tests make one fail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    BackUp,
    Copy,
    Databases,
    Rewrite,
    Verify,
    /// Each new home's `moved-from`, written inside the copy.
    MovedFrom,
    /// The one rename of the copy to the new home: the point of no return.
    Switch,
    /// The `n`th old home's `moved-to`, in the order they are written (the
    /// nested homes', then `--from`'s).
    MovedTo(usize),
}

/// How the tests interrupt a move.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Fault {
    #[default]
    None,
    /// [`MoveError::Stopped`] once this many files are copied.
    AfterFiles(u64),
    /// [`MoveError::Stopped`] in place of this step.
    Before(Step),
}

/// Why a move did not run or did not finish. No sentence names a path.
#[derive(Debug, thiserror::Error)]
pub enum MoveError {
    #[error("the move's paths are not usable: {0}")]
    Plan(&'static str),
    #[error("{0} thing(s) hold the home; the move did not start")]
    Blocked(usize),
    #[error("the new home's folder is already there")]
    TargetExists,
    #[error("a copy of this move's time is already there")]
    StagingExists,
    #[error("This move was finished with Done, so going back is no longer offered.")]
    Done,
    #[error("the copy was stopped")]
    Stopped,
    #[error("a copied database does not match its backup: {0}")]
    Verify(&'static str),
    #[error("a database could not be read or written")]
    Database(#[from] sqlx::Error),
    #[error("the store could not be written")]
    Store(#[from] StoreError),
    #[error("a file could not be read or written: {0}")]
    Io(#[from] io::Error),
}

impl MovePlan {
    /// The plan of `move-home --from <from> --to <to> [--home-pair <old>=<new>]…`
    /// at `now`. Every path must be absolute and is taken by its parts
    /// (`..` is refused). Each pair's old home is inside
    /// `from`, and its new home at the same place inside `to` (a nested
    /// home, which the caller names), so the whole move is one copy and one
    /// rename; no new home may be inside an old one or hold one.
    ///
    /// # Errors
    /// [`MoveError::Plan`] when the paths are not a usable plan.
    pub fn new(
        from: PathBuf,
        to: PathBuf,
        pairs: Vec<(PathBuf, PathBuf)>,
        now: DateTime<Utc>,
    ) -> Result<MovePlan, MoveError> {
        let (from, to) = (by_parts(&from)?, by_parts(&to)?);
        let pairs = pairs
            .iter()
            .map(|(old, new)| Ok((by_parts(old)?, by_parts(new)?)))
            .collect::<Result<Vec<_>, MoveError>>()?;
        let old_user_home = from
            .parent()
            .ok_or(MoveError::Plan("--from has no parent folder"))?
            .to_path_buf();
        let stamp = now.format("%Y%m%dT%H%M%SZ").to_string();
        let backups = from.join("backups").join(format!("rename-{stamp}"));
        let mut homes = vec![(from, to)];
        homes.extend(pairs);
        for (old, new) in &homes {
            if !old.is_absolute() || !new.is_absolute() {
                return Err(MoveError::Plan("a path is not absolute"));
            }
            if !old.starts_with(&homes[0].0) {
                return Err(MoveError::Plan("a home of the plan is not inside --from"));
            }
        }
        for (i, (old, new)) in homes.iter().enumerate() {
            for (j, (other_old, other_new)) in homes.iter().enumerate() {
                if new.starts_with(other_old) || other_old.starts_with(new) {
                    return Err(MoveError::Plan(
                        "a new home is inside an old one, or holds one",
                    ));
                }
                if i != j && old == other_old {
                    return Err(MoveError::Plan("a home is named twice"));
                }
                if i != j && old.starts_with(other_old) {
                    let inside = old.strip_prefix(other_old).unwrap_or(old);
                    if *new != other_new.join(inside) {
                        return Err(MoveError::Plan(
                            "a home inside another must keep its place in the new one",
                        ));
                    }
                }
            }
        }
        Ok(MovePlan {
            old_user_home,
            homes,
            backups,
            stamp,
            left: Vec::new(),
        })
    }

    /// This plan, leaving the folders `left` where they are (`--leave`): a
    /// folder the caller will never open again, with open agents. Each is
    /// inside `--from`, never `--from` itself, and neither a home of the
    /// plan, nor inside one but `--from`, nor holding one.
    ///
    /// # Errors
    /// [`MoveError::Plan`] when a folder is not one the move can leave.
    pub fn with_left(mut self, left: Vec<PathBuf>) -> Result<MovePlan, MoveError> {
        let (from, _) = self.top();
        let from = from.to_path_buf();
        for folder in left {
            let folder = by_parts(&folder)?;
            if folder == from || !folder.starts_with(&from) {
                return Err(MoveError::Plan("a folder left behind is not inside --from"));
            }
            let crosses = self
                .homes
                .iter()
                .skip(1)
                .any(|(old, _)| folder.starts_with(old) || old.starts_with(&folder));
            if crosses {
                return Err(MoveError::Plan(
                    "a folder left behind is a home of the plan, inside one or holding one",
                ));
            }
            if !self.left.contains(&folder) {
                self.left.push(folder);
            }
        }
        Ok(self)
    }

    /// `--from` and `--to`: copied whole, every other home inside them.
    fn top(&self) -> (&Path, &Path) {
        let (from, to) = &self.homes[0];
        (from, to)
    }
}

/// `path` made again from its parts, so its text is the one the rewrite
/// looks for (no trailing slash, no `.`); [`MoveError::Plan`] on `..`.
fn by_parts(path: &Path) -> Result<PathBuf, MoveError> {
    let mut made = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => return Err(MoveError::Plan("a path holds ..")),
            Component::CurDir => {}
            other => made.push(other),
        }
    }
    Ok(made)
}

/// `<name>.<what>-<stamp>` beside `path`.
fn beside(path: &Path, what: &str, stamp: &str) -> Result<PathBuf, MoveError> {
    let name = path
        .file_name()
        .ok_or(MoveError::Plan("a new home has no name"))?;
    let mut name = name.to_os_string();
    name.push(format!(".{what}-{stamp}"));
    Ok(path.with_file_name(name))
}

/// What holds the plan's homes: open agents whose work is in a home, by
/// agent, the live working copies of intents and sessions there, by unit,
/// a daemon running on a home, and a nested home under `--from`
/// that the plan does not name. Each state database is opened
/// read-only; a home without one holds nothing.
///
/// # Errors
/// [`MoveError::Plan`] when an old home is not there; [`MoveError`] when a
/// lock or a database cannot be read.
pub async fn blockers(plan: &MovePlan) -> Result<Vec<Blocker>, MoveError> {
    old_homes_are_there(plan)?;
    let mut found = Vec::new();
    for (old, _) in &plan.homes {
        if old.join("run").join(INSTANCE_LOCK_FILE).exists() {
            match acquire_instance_lock(&Paths { home: old.clone() }) {
                Ok(lock) => drop(lock),
                Err(LockError::AlreadyRunning) => {
                    found.push(Blocker::DaemonRunning { home: old.clone() });
                }
                Err(LockError::Io(e)) => return Err(e.into()),
            }
        }
    }
    found.extend(held(plan).await?);
    Ok(found)
}

/// What holds the plan's homes but a daemon: each home's open agents whose
/// work is in it and its live working copies, and the nested homes the plan
/// does not name. A move
/// reads it with every lock held, so nothing starts or opens meanwhile.
async fn held(plan: &MovePlan) -> Result<Vec<Blocker>, MoveError> {
    let mut found = Vec::new();
    for (old, _) in &plan.homes {
        let db = old.join(DATABASES[0]);
        if !db.is_file() {
            continue;
        }
        let mut conn = open(&db, true).await?;
        let (units, copies) = live_copies(&mut conn, old).await?;
        found.extend(open_agents(&mut conn, old, &units).await?);
        found.extend(copies);
        conn.close().await?;
    }
    found.extend(homes_not_in_plan(plan)?);
    Ok(found)
}

/// The open agents of `home` whose work is in it, by agent: in a sandbox, a
/// container or a working copy. One whose unit of work (`units`, the ids
/// of the intents and sessions blocked by their copies) is named already
/// for a working copy is not named again: one blocker per unit.
async fn open_agents(
    conn: &mut SqliteConnection,
    home: &Path,
    units: &[String],
) -> Result<Vec<Blocker>, MoveError> {
    let rows = sqlx::query(sqlx::AssertSqlSafe(open_agents_query(&mut *conn).await?))
        .fetch_all(&mut *conn)
        .await?;
    let mut found = Vec::new();
    for row in rows {
        let id: String = row.try_get("id")?;
        let Ok(agent) = AgentId::from_str(&id) else {
            continue;
        };
        let name: String = row.try_get("name")?;
        let isolation: String = row.try_get("isolation")?;
        let sandboxed: bool = row.try_get("sandboxed")?;
        let has_set: bool = row.try_get("has_set")?;
        let unit: Option<String> = row.try_get("unit")?;
        let home = home.to_path_buf();
        if sandboxed {
            found.push(Blocker::OpenSandbox { agent, name, home });
        } else if isolation == "container" {
            found.push(Blocker::OpenContainer { agent, name, home });
        } else if (isolation == "worktree" || has_set)
            && unit.is_none_or(|unit| !units.contains(&unit))
        {
            found.push(Blocker::OpenWorkingCopy { agent, name, home });
        }
    }
    Ok(found)
}

/// The live units of work with a working copy in `home`, once each: the
/// intents not resolved, by title (their slug when it is blank), then the
/// sessions with an open agent, by their agent's name. A resolved intent's
/// or a closed session's copy holds nothing: the move copies it, and git's
/// entry still reaches the old copy, since the old folder is kept. Nor
/// does a removed copy, one inside a sandbox (it has no folder) or one
/// outside the home; a database older than working copies has none. The
/// units' ids, and their blockers.
async fn live_copies(
    conn: &mut SqliteConnection,
    home: &Path,
) -> Result<(Vec<String>, Vec<Blocker>), MoveError> {
    let tables: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'working_copies'",
    )
    .fetch_one(&mut *conn)
    .await?;
    if tables == 0 {
        return Ok((Vec::new(), Vec::new()));
    }
    let rows = sqlx::query(
        "SELECT c.path AS path, c.intent_id IS NOT NULL AS of_intent, \
         COALESCE(c.intent_id, c.work_session_id) AS unit, \
         CASE WHEN c.intent_id IS NOT NULL THEN COALESCE(NULLIF(TRIM(CASE \
             WHEN json_valid(i.content_json) THEN json_extract(i.content_json, '$.title') END), \
             ''), i.slug) \
         ELSE (SELECT a.name FROM agents a WHERE a.work_session_id = c.work_session_id \
             ORDER BY a.created_at DESC, a.id LIMIT 1) END AS title \
         FROM working_copies c LEFT JOIN intents i ON i.id = c.intent_id \
         LEFT JOIN work_sessions s ON s.id = c.work_session_id \
         WHERE c.removed_at IS NULL AND c.path IS NOT NULL AND (i.state <> 'resolved' \
             OR EXISTS (SELECT 1 FROM agents o WHERE o.work_session_id = c.work_session_id \
             AND o.closed_at IS NULL)) \
         ORDER BY of_intent DESC, COALESCE(i.created_at, s.created_at), unit, c.ord",
    )
    .fetch_all(&mut *conn)
    .await?;
    let mut units: Vec<String> = Vec::new();
    let mut found = Vec::new();
    for row in rows {
        let path: String = row.try_get("path")?;
        let unit: String = row.try_get("unit")?;
        if !Path::new(&path).starts_with(home) || units.contains(&unit) {
            continue;
        }
        units.push(unit);
        let title: Option<String> = row.try_get("title")?;
        let title = title.unwrap_or_default();
        let home = home.to_path_buf();
        found.push(if row.try_get("of_intent")? {
            Blocker::IntentWorkingCopy { title, home }
        } else {
            Blocker::SessionWorkingCopy { name: title, home }
        });
    }
    Ok((units, found))
}

/// The nested homes under `--from` that the plan does not name, and the
/// incomplete ones: a move would copy either as plain files, with no lock,
/// no check and no kept folders, so both are refused. A nested home is
/// known by what it holds ([`is_a_home`]), never by its folder's name;
/// links are never followed, and what a home leaves out of its copy, what
/// an agent can write in, and what the plan leaves behind are not searched.
fn homes_not_in_plan(plan: &MovePlan) -> Result<Vec<Blocker>, MoveError> {
    let (from, _) = plan.top();
    let olds: Vec<PathBuf> = plan.homes.iter().map(|(old, _)| old.clone()).collect();
    let found = nested_homes(from, &olds, &plan.left)?;
    let not_named = found
        .homes
        .into_iter()
        .filter(|home| !olds.contains(home))
        .map(|home| Blocker::HomeNotInPlan { home });
    let incomplete = found
        .incomplete
        .into_iter()
        .filter(|home| !olds.contains(home))
        .map(|home| Blocker::IncompleteHome { home });
    Ok(not_named.chain(incomplete).collect())
}

/// What [`nested_homes`] finds: the homes, and the folders that look like
/// one but are incomplete ([`looks_like_a_home`]), each sorted.
struct NestedHomes {
    homes: Vec<PathBuf>,
    incomplete: Vec<PathBuf>,
}

/// The homes nested under `top` (never `top` itself), sorted, each known by
/// what it holds ([`is_a_home`]), never by its folder's name. Links are
/// never followed. In `top`, in each of `roots` and in each home found,
/// neither what a home leaves out of its copy, nor a folder an agent can
/// write in ([`Paths::agent_writable_dirs`]), nor an entry not wholly the
/// home's ([`own_entry`]: another tool's, or a folder it shares with them)
/// is searched: a home planted there by an agent is never found. A folder
/// of `skip` is not searched at all.
fn nested_homes(top: &Path, roots: &[PathBuf], skip: &[PathBuf]) -> io::Result<NestedHomes> {
    let mut found: Vec<PathBuf> = Vec::new();
    let mut incomplete: Vec<PathBuf> = Vec::new();
    let mut folders = vec![top.to_path_buf()];
    while let Some(folder) = folders.pop() {
        if skip.contains(&folder) {
            continue;
        }
        let is_home = folder != top && is_a_home(&folder);
        if is_home {
            found.push(folder.clone());
        } else if folder != top && looks_like_a_home(&folder) {
            incomplete.push(folder.clone());
        }
        let is_root = is_home || folder == top || roots.contains(&folder);
        let agents = Paths {
            home: folder.clone(),
        }
        .agent_writable_dirs();
        for entry in fs::read_dir(&folder)? {
            let entry = entry?;
            let name = entry.file_name();
            let not_searched = LEFT_OUT.contains(&name.to_string_lossy().as_ref())
                || agents.contains(&entry.path())
                || own_entry(&folder, &name, roots) != Some(HomeEntry::Whole);
            if is_root && not_searched {
                continue;
            }
            if entry.file_type()?.is_dir() {
                folders.push(entry.path());
            }
        }
    }
    found.sort();
    incomplete.sort();
    Ok(NestedHomes {
        homes: found,
        incomplete,
    })
}

/// How much of the entry `name` of the home `root` is the home's own
/// ([`home_entry`]): the whole of one that holds another of `homes` (a home
/// the plan names), since that home is moved through it; `None` for
/// another tool's.
fn own_entry<'a>(
    root: &Path,
    name: &std::ffi::OsStr,
    homes: impl IntoIterator<Item = &'a PathBuf>,
) -> Option<HomeEntry> {
    let entry = root.join(name);
    if homes
        .into_iter()
        .any(|home| home != root && home.starts_with(&entry))
    {
        return Some(HomeEntry::Whole);
    }
    home_entry(&name.to_string_lossy())
}

/// Whether `folder` looks like a home: it holds something named as a state
/// database and as a run folder, whatever each is. One that is not a home
/// ([`is_a_home`]) is incomplete.
fn looks_like_a_home(folder: &Path) -> bool {
    let there = |path: PathBuf| fs::symlink_metadata(path).is_ok();
    there(folder.join(DATABASES[0])) && there(folder.join("run"))
}

/// Whether `folder` is a home: it holds a state database, a run folder and
/// its lock file, none of them a link.
fn is_a_home(folder: &Path) -> bool {
    let kind = |path: PathBuf| {
        fs::symlink_metadata(path)
            .ok()
            .map(|found| found.file_type())
    };
    let run = folder.join("run");
    kind(folder.join(DATABASES[0])).is_some_and(|found| found.is_file())
        && kind(run.clone()).is_some_and(|found| found.is_dir())
        && kind(run.join(INSTANCE_LOCK_FILE)).is_some_and(|found| found.is_file())
}

/// [`MoveError::Plan`] unless every old home of `plan` is a folder: no mode
/// ever makes one, nor anything above one (a lock, a backup), since an old
/// home made again with no `moved-to` would be taken for the home.
fn old_homes_are_there(plan: &MovePlan) -> Result<(), MoveError> {
    if plan
        .homes
        .iter()
        .all(|(old, _)| fs::metadata(old).is_ok_and(|found| found.is_dir()))
    {
        Ok(())
    } else {
        Err(MoveError::Plan("an old home is not there"))
    }
}

/// The query of a home's open agents, with each column a later migration
/// added read as that migration's default when the database is older: an
/// agent with no isolation works in a worktree unless it has no branch (a
/// folder agent), and has no sandbox, no set and no unit of work.
async fn open_agents_query(conn: &mut SqliteConnection) -> Result<String, sqlx::Error> {
    let columns: Vec<String> = sqlx::query_scalar("SELECT name FROM pragma_table_info('agents')")
        .fetch_all(&mut *conn)
        .await?;
    let has = |name: &str| columns.iter().any(|column| column == name);
    let isolation = if has("isolation") {
        "isolation"
    } else {
        "CASE WHEN branch = '' THEN 'folder' ELSE 'worktree' END"
    };
    let sandboxed = if has("sandbox_json") {
        "sandbox_json IS NOT NULL"
    } else {
        "0"
    };
    let has_set = if has("has_set") { "has_set" } else { "0" };
    let unit = match (has("intent_id"), has("work_session_id")) {
        (true, true) => "COALESCE(intent_id, work_session_id)",
        (true, false) => "intent_id",
        (false, true) => "work_session_id",
        (false, false) => "NULL",
    };
    Ok(format!(
        "SELECT id, name, {isolation} AS isolation, {sandboxed} AS sandboxed, {has_set} AS has_set, \
         {unit} AS unit FROM agents WHERE closed_at IS NULL ORDER BY created_at, id"
    ))
}

/// Moves the plan's homes, as the module says.
///
/// # Errors
/// [`MoveError`]: an old home not there, a blocker, a new home already
/// there, or a step before the switch that failed. The old homes are never
/// changed but for their markers, written last.
pub async fn move_homes(plan: &MovePlan) -> Result<MoveReport, MoveError> {
    move_homes_with(plan, Fault::None).await
}

/// [`move_homes`], interrupted as `fault` says: how the tests make a step
/// fail.
///
/// # Errors
/// As [`move_homes`].
pub async fn move_homes_with(plan: &MovePlan, fault: Fault) -> Result<MoveReport, MoveError> {
    let failed = |step: Step| {
        if fault == Fault::Before(step) {
            Err(MoveError::Stopped)
        } else {
            Ok(())
        }
    };
    let stop_after = match fault {
        Fault::AfterFiles(files) => Some(files),
        _ => None,
    };
    old_homes_are_there(plan)?;
    // The locks first, then what holds the homes, read under them: a daemon
    // that started and opened an agent in between would not be seen.
    let _locks = lock_all(plan)?;
    let found = held(plan).await?;
    if !found.is_empty() {
        return Err(MoveError::Blocked(found.len()));
    }
    let (from, to) = plan.top();
    let staging = staging_of(plan)?;
    // Read before anything moves: the label is a hash of the canonical path.
    let labels: Vec<String> = plan.homes.iter().map(|(old, _)| home_label(old)).collect();
    failed(Step::BackUp)?;
    back_up(plan).await?;
    let mut report = MoveReport::default();
    let roots: BTreeSet<PathBuf> = plan.homes.iter().map(|(old, _)| old.clone()).collect();
    let named = named_worktrees_of(&roots).await?;
    failed(Step::Copy)?;
    make_parent(&staging)?;
    Copy {
        roots: &roots,
        named: &named,
        left: &plan.left,
        old_forms: old_forms(plan),
        tops: (from, to),
        stop_after,
        report: &mut report,
    }
    .tree(from, &staging)?;
    let staged: Vec<PathBuf> = plan
        .homes
        .iter()
        .map(|(_, new)| staging.join(new.strip_prefix(to).unwrap_or(new)))
        .collect();
    failed(Step::Databases)?;
    for ((old, _), staged) in plan.homes.iter().zip(&staged) {
        for db in DATABASES {
            if old.join(db).is_file() {
                vacuum_into(&old.join(db), &staged.join(db)).await?;
            }
        }
    }
    failed(Step::Rewrite)?;
    let rewriter = Rewriter::of(plan, &named);
    let staged_homes: BTreeSet<PathBuf> = staged.iter().cloned().collect();
    for ((_, new), staged) in plan.homes.iter().zip(&staged) {
        rewriter.files(new, staged, &staged_homes, &mut report)?;
        for db in DATABASES {
            if staged.join(db).is_file() {
                rewriter.columns(new, &staged.join(db), &mut report).await?;
            }
        }
    }
    failed(Step::Verify)?;
    for (k, ((_, new), staged)) in plan.homes.iter().zip(&staged).enumerate() {
        for db in DATABASES {
            if staged.join(db).is_file() {
                let backup = plan.backups.join(k.to_string()).join(db);
                let tables = verify(&staged.join(db), &backup).await?;
                report.databases.push(DbCheck {
                    home: new.clone(),
                    file: db.to_owned(),
                    tables,
                });
            }
        }
    }
    failed(Step::MovedFrom)?;
    write_moved_from(plan, &staged, &labels)?;
    failed(Step::Switch)?;
    fs::rename(&staging, to)?;
    // The move is done: what follows only marks the old homes.
    if mark_old_homes(plan, fault).is_err() {
        tracing::warn!("the home was moved, with steps left: the next start finishes them");
        report.steps_left = true;
    }
    Ok(report)
}

/// Each new home's `moved-from`, in its place in the copy (`staged`): its
/// old home, that home's label and the move's time. The main new home also
/// lists the nested homes: its start finishes their old homes' markers,
/// since one the app no longer opens never starts.
fn write_moved_from(plan: &MovePlan, staged: &[PathBuf], labels: &[String]) -> io::Result<()> {
    let nested: Vec<NestedMove> = plan
        .homes
        .iter()
        .skip(1)
        .map(|(from, to)| NestedMove {
            from: from.clone(),
            to: to.clone(),
        })
        .collect();
    for (k, (((old, _), staged), label)) in plan.homes.iter().zip(staged).zip(labels).enumerate() {
        let moved = MovedFrom {
            from: old.clone(),
            label: label.clone(),
            at: plan.stamp.clone(),
            nested: if k == 0 { nested.clone() } else { Vec::new() },
        };
        write_new_private(
            &staged.join(MOVED_FROM),
            &serde_json::to_vec(&moved).map_err(io::Error::other)?,
        )?;
    }
    Ok(())
}

/// Each old home's `moved-to`, the nested homes' first and `--from`'s
/// last; [`MoveError::Stopped`] where `fault` says.
fn mark_old_homes(plan: &MovePlan, fault: Fault) -> Result<(), MoveError> {
    let order = plan.homes.iter().skip(1).chain(plan.homes.first());
    for (n, (old, new)) in order.enumerate() {
        if fault == Fault::Before(Step::MovedTo(n)) {
            return Err(MoveError::Stopped);
        }
        let marker = MovedTo {
            to: new.clone(),
            at: plan.stamp.clone(),
            done: false,
        };
        write_new_private(
            &old.join(MOVED_TO),
            &serde_json::to_vec(&marker).map_err(io::Error::other)?,
        )?;
    }
    Ok(())
}

/// What `moved-to` holds: the new home, the move's time, and whether the
/// person said the old home can be forgotten.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MovedTo {
    pub to: PathBuf,
    pub at: String,
    #[serde(default)]
    pub done: bool,
}

/// Each old home's instance lock, held while the move runs: no daemon starts
/// on one meanwhile.
fn lock_all(plan: &MovePlan) -> Result<Vec<InstanceLock>, MoveError> {
    plan.homes
        .iter()
        .map(|(old, _)| {
            acquire_instance_lock(&Paths { home: old.clone() }).map_err(|e| match e {
                LockError::AlreadyRunning => MoveError::Blocked(1),
                LockError::Io(e) => MoveError::Io(e),
            })
        })
        .collect()
}

/// The folder the copy is made in, `<to>.moving-<stamp>`, after checking
/// that neither it nor the new home is there.
fn staging_of(plan: &MovePlan) -> Result<PathBuf, MoveError> {
    let (_, to) = plan.top();
    if fs::symlink_metadata(to).is_ok() {
        return Err(MoveError::TargetExists);
    }
    let staging = beside(to, "moving", &plan.stamp)?;
    if fs::symlink_metadata(&staging).is_ok() {
        return Err(MoveError::StagingExists);
    }
    Ok(staging)
}

/// The parent of `path`, made if missing.
fn make_parent(path: &Path) -> Result<(), MoveError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    Ok(())
}

/// [`named_worktrees`] of each of the old homes `roots`.
async fn named_worktrees_of(
    roots: &BTreeSet<PathBuf>,
) -> Result<BTreeMap<PathBuf, BTreeSet<String>>, MoveError> {
    let mut named = BTreeMap::new();
    for old in roots {
        named.insert(old.clone(), named_worktrees(old).await?);
    }
    Ok(named)
}

/// The entries of `home`'s worktrees folder that its own state database
/// names, read read-only: the folder of each agent's `worktree_path` and
/// each working copy's `path` there, and `intent-<id>` and `session-<id>`
/// for each intent and session it holds. Other tools keep their worktrees
/// in that folder too, in the same forms. None for a home with no state
/// database, or a table an older database has not.
async fn named_worktrees(home: &Path) -> Result<BTreeSet<String>, MoveError> {
    let mut named = BTreeSet::new();
    let db = home.join(DATABASES[0]);
    if !db.is_file() {
        return Ok(named);
    }
    let mut conn = open(&db, true).await?;
    let has = |table: &str, column: &str| {
        format!("SELECT count(*) FROM pragma_table_info('{table}') WHERE name = '{column}'")
    };
    let mut paths: Vec<String> = Vec::new();
    for (table, column) in [("agents", "worktree_path"), ("working_copies", "path")] {
        let there: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(has(table, column)))
            .fetch_one(&mut conn)
            .await?;
        if there > 0 {
            let select = format!("SELECT {column} FROM {table} WHERE {column} IS NOT NULL");
            paths.extend(
                sqlx::query_scalar::<_, String>(sqlx::AssertSqlSafe(select))
                    .fetch_all(&mut conn)
                    .await?,
            );
        }
    }
    for (table, prefix) in [("intents", "intent-"), ("work_sessions", "session-")] {
        let there: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(has(table, "id")))
            .fetch_one(&mut conn)
            .await?;
        if there > 0 {
            let ids: Vec<String> =
                sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT id FROM {table}")))
                    .fetch_all(&mut conn)
                    .await?;
            named.extend(ids.into_iter().map(|id| format!("{prefix}{id}")));
        }
    }
    conn.close().await?;
    let mut folders = vec![home.join(helmsmith_protocol::daemon::WORKTREES_FOLDER)];
    if let Ok(canonical) = fs::canonicalize(&folders[0]) {
        folders.push(canonical);
    }
    for path in &paths {
        let path = Path::new(path);
        let inside = folders
            .iter()
            .find_map(|folder| path.strip_prefix(folder).ok());
        if let Some(Component::Normal(first)) = inside.and_then(|inside| inside.components().next())
        {
            named.insert(first.to_string_lossy().into_owned());
        }
    }
    Ok(named)
}

/// Each home's databases (`VACUUM INTO`), `app-*.json` files and
/// `secrets.toml`, into `<backups>/<n>/`, every folder made `0700`.
async fn back_up(plan: &MovePlan) -> Result<(), MoveError> {
    make_private_dir(&plan.backups)?;
    for (k, (old, _)) in plan.homes.iter().enumerate() {
        let dir = plan.backups.join(k.to_string());
        make_private_dir(&dir)?;
        for db in DATABASES {
            if old.join(db).is_file() {
                vacuum_into(&old.join(db), &dir.join(db)).await?;
            }
        }
        for entry in fs::read_dir(old)? {
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let wanted =
                (name.starts_with("app-") && name.ends_with(".json")) || name == "secrets.toml";
            if wanted && entry.file_type()?.is_file() {
                fs::copy(entry.path(), dir.join(&*name))?;
            }
        }
    }
    Ok(())
}

/// Makes `dir` and its missing parents, each `0700`.
fn make_private_dir(dir: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        builder.mode(0o700);
    }
    builder.create(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Writes `bytes` to a new file `path`, `0600`.
fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    fs::write(path, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

/// Writes `bytes` to `path`, `0600`, only when nothing is there: a marker
/// is never written over one, nor through a link.
fn write_new_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write as _;
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// A connection to the database at `path`.
async fn open(path: &Path, read_only: bool) -> Result<SqliteConnection, sqlx::Error> {
    let options = SqliteConnectOptions::new()
        .filename(path)
        .read_only(read_only)
        .create_if_missing(false);
    SqliteConnection::connect_with(&options).await
}

/// `VACUUM INTO` `to` of the database `from`, opened read-only: a whole
/// copy, what its `-wal` holds included.
async fn vacuum_into(from: &Path, to: &Path) -> Result<(), MoveError> {
    let target = to
        .to_str()
        .ok_or(MoveError::Plan("a path is not text"))?
        .to_owned();
    let mut conn = open(from, true).await?;
    sqlx::query("VACUUM INTO ?1")
        .bind(target)
        .execute(&mut conn)
        .await?;
    conn.close().await?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(to, fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

/// Each old home of `plan`, as given and canonical.
fn old_forms(plan: &MovePlan) -> Vec<PathBuf> {
    let mut forms = Vec::new();
    for (old, _) in &plan.homes {
        forms.push(old.clone());
        if let Ok(canonical) = fs::canonicalize(old) {
            forms.push(canonical);
        }
    }
    forms
}

/// The copy of homes' trees.
struct Copy<'a> {
    /// The old homes: in each, [`LEFT_OUT`] and the databases are skipped.
    roots: &'a BTreeSet<PathBuf>,
    /// What each old home's database names in its folders whose entries
    /// are the home's only when it names them ([`HomeEntry::Named`]).
    named: &'a BTreeMap<PathBuf, BTreeSet<String>>,
    /// The folders the plan leaves behind: skipped, and listed.
    left: &'a [PathBuf],
    /// The old homes, as given and canonical: a link into one is listed.
    old_forms: Vec<PathBuf>,
    /// `--from` and `--to`: a listed link's place is from `--from`, under
    /// `--to`.
    tops: (&'a Path, &'a Path),
    stop_after: Option<u64>,
    report: &'a mut MoveReport,
}

impl Copy<'_> {
    /// Copies the folder `from` to the new folder `to`, with its mode.
    fn tree(&mut self, from: &Path, to: &Path) -> Result<(), MoveError> {
        fs::create_dir(to)?;
        fs::set_permissions(to, fs::metadata(from)?.permissions())?;
        let is_root = self.roots.contains(from);
        let mut entries: Vec<_> = fs::read_dir(from)?.collect::<Result<_, _>>()?;
        entries.sort_by_key(fs::DirEntry::file_name);
        for entry in entries {
            let name = entry.file_name();
            let text = name.to_string_lossy();
            if is_root && LEFT_OUT.contains(&text.as_ref()) {
                if KEPT_FOLDERS.contains(&text.as_ref()) {
                    self.report.kept_in_place.push(entry.path());
                }
                continue;
            }
            if is_root && is_database_file(&text) {
                continue;
            }
            let (source, target) = (entry.path(), to.join(&name));
            if self.left.contains(&source) {
                self.report.left_behind.push(source);
                continue;
            }
            if is_root {
                match own_entry(from, &name, self.roots) {
                    None => {
                        self.report.other_tools.push(source);
                        continue;
                    }
                    Some(HomeEntry::Only(parts)) => {
                        self.part(&source, &target, &|name| parts.contains(&name))?;
                        continue;
                    }
                    Some(HomeEntry::Named) => {
                        let named = self.named.get(from).cloned().unwrap_or_default();
                        self.part(&source, &target, &|name| named.contains(name))?;
                        continue;
                    }
                    Some(HomeEntry::Whole) => {}
                }
            }
            self.entry(&source, &target)?;
        }
        Ok(())
    }

    /// Copies of the folder `from` only the entries whose name is the
    /// home's (`ours`), to the new folder `to`; each other entry is listed
    /// with the other tools' files. One that is not a folder is another
    /// tool's.
    fn part(
        &mut self,
        from: &Path,
        to: &Path,
        ours: &dyn Fn(&str) -> bool,
    ) -> Result<(), MoveError> {
        if !fs::symlink_metadata(from)?.is_dir() {
            self.report.other_tools.push(from.to_path_buf());
            return Ok(());
        }
        fs::create_dir(to)?;
        fs::set_permissions(to, fs::metadata(from)?.permissions())?;
        let mut entries: Vec<_> = fs::read_dir(from)?.collect::<Result<_, _>>()?;
        entries.sort_by_key(fs::DirEntry::file_name);
        for entry in entries {
            let name = entry.file_name();
            if ours(&name.to_string_lossy()) {
                self.entry(&entry.path(), &to.join(&name))?;
            } else {
                self.report.other_tools.push(entry.path());
            }
        }
        Ok(())
    }

    /// Copies the entry `source` to `target`: a link as it is (listed when
    /// it points into an old home), a folder with [`Copy::tree`], a file.
    fn entry(&mut self, source: &Path, target: &Path) -> Result<(), MoveError> {
        let kind = fs::symlink_metadata(source)?.file_type();
        if kind.is_symlink() {
            let points_to = fs::read_link(source)?;
            if points_to.is_absolute()
                && self.old_forms.iter().any(|old| points_to.starts_with(old))
            {
                let (from, to) = self.tops;
                self.report.listed.push(PathFound {
                    home: to.to_path_buf(),
                    place: source
                        .strip_prefix(from)
                        .unwrap_or(source)
                        .to_string_lossy()
                        .into_owned(),
                });
            }
            link(&points_to, target)?;
            self.counted()?;
        } else if kind.is_dir() {
            self.tree(source, target)?;
        } else if kind.is_file() {
            fs::copy(source, target)?;
            self.counted()?;
        }
        Ok(())
    }

    /// One more file copied; [`MoveError::Stopped`] at the tests' count.
    fn counted(&mut self) -> Result<(), MoveError> {
        self.report.copied_files += 1;
        match self.stop_after {
            Some(stop) if self.report.copied_files >= stop => Err(MoveError::Stopped),
            _ => Ok(()),
        }
    }
}

/// A link at `at` to `target`, as it was: never followed.
#[cfg(unix)]
fn link(target: &Path, at: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, at)
}

#[cfg(not(unix))]
fn link(_target: &Path, _at: &Path) -> io::Result<()> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "links"))
}

/// Whether `name` is one of a home's databases or the files beside one.
fn is_database_file(name: &str) -> bool {
    DATABASES.iter().any(|db| {
        name == *db
            || DATABASE_SIDE_FILES
                .iter()
                .any(|side| name.strip_prefix(db) == Some(side))
    })
}

/// The rewrite of old homes' paths: each old home, as given and canonical,
/// with its new place, the longest first; a path into a folder the plan
/// leaves behind, or into an entry of an old home that is not the home's
/// own ([`Rewriter::stays`]), still names it where it stays.
struct Rewriter {
    homes: Vec<(String, String)>,
    /// Each old home's text (as in `homes`) with the name of an entry of it
    /// that holds another home of the plan: the home's own.
    holders: Vec<(String, String)>,
    /// Each old home's text with a name its database names in its folders
    /// whose entries are the home's only when it names them
    /// ([`HomeEntry::Named`]).
    named: Vec<(String, String)>,
    left: Vec<String>,
}

/// What a text held of the old homes' paths.
#[derive(Default)]
struct Found {
    rewritten: usize,
    listed: usize,
}

impl Rewriter {
    fn of(plan: &MovePlan, named: &BTreeMap<PathBuf, BTreeSet<String>>) -> Rewriter {
        let mut homes = Vec::new();
        let mut holders = Vec::new();
        let mut names = Vec::new();
        for (old, new) in &plan.homes {
            let new = new.to_string_lossy().into_owned();
            let mut forms = vec![old.clone()];
            if let Ok(canonical) = fs::canonicalize(old) {
                if canonical != *old {
                    forms.push(canonical);
                }
            }
            let held: Vec<String> = plan
                .homes
                .iter()
                .filter_map(|(other, _)| other.strip_prefix(old).ok())
                .filter_map(|inside| inside.components().next())
                .map(|first| first.as_os_str().to_string_lossy().into_owned())
                .collect();
            let ours = named.get(old).cloned().unwrap_or_default();
            for form in forms {
                let form = form.to_string_lossy().into_owned();
                holders.extend(held.iter().map(|name| (form.clone(), name.clone())));
                names.extend(ours.iter().map(|name| (form.clone(), name.clone())));
                homes.push((form, new.clone()));
            }
        }
        homes.sort_by_key(|(old, _)| std::cmp::Reverse(old.len()));
        let mut left = Vec::new();
        for folder in &plan.left {
            left.push(folder.to_string_lossy().into_owned());
            if let Ok(canonical) = fs::canonicalize(folder) {
                if canonical != *folder {
                    left.push(canonical.to_string_lossy().into_owned());
                }
            }
        }
        Rewriter {
            homes,
            holders,
            named: names,
            left,
        }
    }

    /// Whether the path `old` (an old home's text) followed by `rest` names
    /// an entry of that home that is not the home's own
    /// ([`home_entry`]), which stays where it is: another tool's, or a part
    /// of a folder only some of which is the home's. One that holds another
    /// home of the plan is the home's.
    fn stays(&self, old: &str, rest: &str) -> bool {
        /// The first name of `path` and what follows it.
        fn first(path: &str) -> (&str, &str) {
            let end = path
                .find(|c: char| c == '/' || !is_path_char(c))
                .unwrap_or(path.len());
            path.split_at(end)
        }
        let Some(inside) = rest.strip_prefix('/') else {
            return false;
        };
        let (name, after) = first(inside);
        let held = self.holders.iter().any(|(o, n)| o == old && n == name);
        if name.is_empty() || held {
            return false;
        }
        let part = after
            .strip_prefix('/')
            .map(|after| first(after).0)
            .filter(|part| !part.is_empty());
        match home_entry(name) {
            None => true,
            Some(HomeEntry::Whole) => false,
            Some(HomeEntry::Only(parts)) => part.is_some_and(|part| !parts.contains(&part)),
            Some(HomeEntry::Named) => {
                part.is_some_and(|part| !self.named.iter().any(|(o, n)| o == old && n == part))
            }
        }
    }

    /// The length of the path at the start of `rest` that names a folder
    /// left behind (that folder, or a path inside it), if one does.
    fn left_at(&self, rest: &str) -> Option<usize> {
        self.left.iter().find_map(|folder| {
            let after = rest.strip_prefix(folder.as_str())?;
            let next = after.chars().next();
            (next.is_none_or(|c| c == '/' || !is_path_char(c))).then_some(folder.len())
        })
    }

    /// `text` with each whole old home's path rewritten, but where it names a
    /// sign-in folder that stays; how many it rewrote and how many it left
    /// (a longer name that only starts with an old home's path).
    fn apply(&self, text: &str) -> (String, Found) {
        let mut out = String::with_capacity(text.len());
        let mut found = Found::default();
        let mut at = 0;
        'scan: while at < text.len() {
            // A path that only ends with an old home's (`/x/o/home`) is not it.
            let starts = text[..at]
                .chars()
                .next_back()
                .is_none_or(|c| !(c.is_alphanumeric() || matches!(c, '.' | '_' | '-')));
            if let Some(len) = self.left_at(&text[at..]).filter(|_| starts) {
                out.push_str(&text[at..at + len]);
                at += len;
                continue 'scan;
            }
            for (old, new) in self.homes.iter().filter(|_| starts) {
                if !text[at..].starts_with(old.as_str()) {
                    continue;
                }
                let rest = &text[at + old.len()..];
                let next = rest.chars().next();
                if next.is_some_and(|c| c != '/' && is_path_char(c)) {
                    found.listed += 1;
                    out.push_str(old);
                } else if self.stays(old, rest)
                    || KEPT_FOLDERS.iter().any(|kept| {
                        rest.strip_prefix('/')
                            .and_then(|r| r.strip_prefix(kept))
                            .is_some_and(|r| {
                                !r.chars().next().is_some_and(is_path_char) || r.starts_with('/')
                            })
                    })
                {
                    out.push_str(old);
                } else {
                    found.rewritten += 1;
                    out.push_str(new);
                }
                at += old.len();
                continue 'scan;
            }
            let c = text[at..].chars().next().unwrap_or_default();
            out.push(c);
            at += c.len_utf8().max(1);
        }
        (out, found)
    }

    /// Every text file under `staged` (a new home's copy): rewritten in
    /// place. Another home of the plan inside it (`homes`) is searched from
    /// its own root, so each file is counted once, under its own home.
    fn files(
        &self,
        new: &Path,
        staged: &Path,
        homes: &BTreeSet<PathBuf>,
        report: &mut MoveReport,
    ) -> Result<(), MoveError> {
        let mut folders = vec![staged.to_path_buf()];
        while let Some(folder) = folders.pop() {
            let is_root = folder == staged;
            for entry in fs::read_dir(&folder)? {
                let entry = entry?;
                let path = entry.path();
                let kind = fs::symlink_metadata(&path)?.file_type();
                let name = entry.file_name();
                if is_root && is_database_file(&name.to_string_lossy()) {
                    continue;
                }
                if kind.is_dir() {
                    if !homes.contains(&path) {
                        folders.push(path);
                    }
                    continue;
                }
                if !kind.is_file() {
                    continue;
                }
                let bytes = fs::read(&path)?;
                let Ok(text) = String::from_utf8(bytes) else {
                    continue;
                };
                if text.contains('\0') {
                    continue;
                }
                let (changed, found) = self.apply(&text);
                let place = path
                    .strip_prefix(staged)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .into_owned();
                self.note(new, place, &found, report);
                if found.rewritten > 0 {
                    fs::write(&path, changed)?;
                }
            }
        }
        Ok(())
    }

    /// Every text column of the database `db` (a copy): rewritten in place.
    async fn columns(
        &self,
        new: &Path,
        db: &Path,
        report: &mut MoveReport,
    ) -> Result<(), MoveError> {
        let mut conn = open(db, false).await?;
        let tables: Vec<String> = sqlx::query_scalar(
            "SELECT name FROM sqlite_master WHERE type = 'table' \
             AND name NOT LIKE 'sqlite_%' AND name <> '_sqlx_migrations' ORDER BY name",
        )
        .fetch_all(&mut conn)
        .await?;
        for table in tables {
            let columns = sqlx::query(sqlx::AssertSqlSafe(format!(
                "PRAGMA table_info({})",
                quoted(&table)
            )))
            .fetch_all(&mut conn)
            .await?;
            for column in columns {
                let name: String = column.try_get("name")?;
                let kind: String = column.try_get("type")?;
                if !kind.to_ascii_uppercase().contains("TEXT") {
                    continue;
                }
                self.column(&mut conn, &table, &name, new, report).await?;
            }
        }
        conn.close().await?;
        Ok(())
    }

    /// One column of one table.
    async fn column(
        &self,
        conn: &mut SqliteConnection,
        table: &str,
        column: &str,
        new: &Path,
        report: &mut MoveReport,
    ) -> Result<(), MoveError> {
        let mut found = Found::default();
        for (old, _) in &self.homes {
            let select = format!(
                "SELECT rowid AS r, {c} AS v FROM {t} WHERE instr({c}, ?1) > 0",
                c = quoted(column),
                t = quoted(table)
            );
            let rows = sqlx::query(sqlx::AssertSqlSafe(select))
                .bind(old)
                .fetch_all(&mut *conn)
                .await?;
            for row in rows {
                let rowid: i64 = row.try_get("r")?;
                let value: String = row.try_get("v")?;
                let (changed, here) = self.apply(&value);
                found.rewritten += here.rewritten;
                found.listed += here.listed;
                if here.rewritten > 0 {
                    let update = format!(
                        "UPDATE {t} SET {c} = ?1 WHERE rowid = ?2",
                        c = quoted(column),
                        t = quoted(table)
                    );
                    sqlx::query(sqlx::AssertSqlSafe(update))
                        .bind(changed)
                        .bind(rowid)
                        .execute(&mut *conn)
                        .await?;
                }
            }
        }
        self.note(new, format!("{table}.{column}"), &found, report);
        Ok(())
    }

    fn note(&self, new: &Path, place: String, found: &Found, report: &mut MoveReport) {
        if found.rewritten > 0 {
            report.rewritten.push(PathRewrite {
                home: new.to_path_buf(),
                place: place.clone(),
                count: found.rewritten,
            });
        }
        if found.listed > 0 {
            report.listed.push(PathFound {
                home: new.to_path_buf(),
                place,
            });
        }
    }
}

/// Whether `c` can go on a path's last name: not a separator of the text
/// around it.
fn is_path_char(c: char) -> bool {
    !(c.is_whitespace()
        || matches!(
            c,
            '"' | '\'' | '`' | ',' | ';' | ')' | ']' | '}' | '>' | '='
        ))
}

/// `name` as an SQL identifier.
fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Checks the copy `db` against its backup `backup`: `PRAGMA
/// integrity_check` is `ok`, the migrations' rows and every table's row
/// count are the backup's. Answers how many tables it counted.
async fn verify(db: &Path, backup: &Path) -> Result<usize, MoveError> {
    let mut copy = open(db, true).await?;
    let mut kept = open(backup, true).await?;
    let check: String = sqlx::query_scalar("PRAGMA integrity_check")
        .fetch_one(&mut copy)
        .await?;
    if check != "ok" {
        return Err(MoveError::Verify("its integrity check failed"));
    }
    let names = table_names(&mut copy).await?;
    if names != table_names(&mut kept).await? {
        return Err(MoveError::Verify("its tables differ"));
    }
    if names.iter().any(|name| name == "_sqlx_migrations") {
        let rows = "SELECT version, checksum FROM _sqlx_migrations ORDER BY version";
        let ours: Vec<(i64, Vec<u8>)> = sqlx::query_as(rows).fetch_all(&mut copy).await?;
        let theirs: Vec<(i64, Vec<u8>)> = sqlx::query_as(rows).fetch_all(&mut kept).await?;
        if ours != theirs {
            return Err(MoveError::Verify("its migrations differ"));
        }
    }
    for name in &names {
        let count = format!("SELECT count(*) FROM {}", quoted(name));
        let ours: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(count.clone()))
            .fetch_one(&mut copy)
            .await?;
        let theirs: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(count))
            .fetch_one(&mut kept)
            .await?;
        if ours != theirs {
            return Err(MoveError::Verify("a table's row count differs"));
        }
    }
    copy.close().await?;
    kept.close().await?;
    Ok(names.len())
}

/// The names of the tables of the database `conn` is open on.
async fn table_names(conn: &mut SqliteConnection) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'table' \
         AND name NOT LIKE 'sqlite_%' ORDER BY name",
    )
    .fetch_all(conn)
    .await
}

/// Every home in the new folder: `--to`, the plan's other new homes, and
/// each home nested under `--to` found by what it holds (one made after
/// the move, which no marker names), the top first. Going back sets them
/// all aside, so the app stops the daemon of each first.
///
/// # Errors
/// [`MoveError::Io`] when a folder cannot be read.
pub fn new_homes(plan: &MovePlan) -> Result<Vec<PathBuf>, MoveError> {
    let (_, to) = plan.top();
    let is_folder = |path: &Path| fs::metadata(path).is_ok_and(|found| found.is_dir());
    if !is_folder(to) {
        return Ok(Vec::new());
    }
    let news: Vec<PathBuf> = plan.homes.iter().map(|(_, new)| new.clone()).collect();
    let mut found: Vec<PathBuf> = news
        .iter()
        .skip(1)
        .filter(|new| is_folder(new))
        .cloned()
        .collect();
    found.extend(nested_homes(to, &news, &[])?.homes);
    found.sort();
    found.dedup();
    found.insert(0, to.to_path_buf());
    Ok(found)
}

/// Going back: each old home's `moved-to` is removed, so it is the home
/// again, and the new folder is set aside as `<new>.gone-back-<time>`
/// (never deleted), with the instance lock of every home in it held
/// ([`new_homes`]). A home inside another moves with it.
///
/// # Errors
/// [`MoveError::Plan`] when an old home is not there or its marker cannot
/// be read; [`MoveError::Done`] once the person said Done;
/// [`MoveError::Blocked`] when a daemon runs on a home in the new folder,
/// before anything changes; [`MoveError::Io`] when a marker or a folder
/// cannot be changed.
pub fn go_back(plan: &MovePlan) -> Result<(), MoveError> {
    old_homes_are_there(plan)?;
    for (old, _) in &plan.homes {
        if read_moved_to(old)?.is_some_and(|moved| moved.done) {
            return Err(MoveError::Done);
        }
    }
    // Held while the new folder is set aside: no daemon runs on a home in
    // it. The homes with a lock file come first: a held one has one, so a
    // refusal comes before any lock file is made.
    let mut homes = new_homes(plan)?;
    homes.sort_by_key(|home| !home.join("run").join(INSTANCE_LOCK_FILE).exists());
    let _locks = homes
        .into_iter()
        .map(|home| {
            acquire_instance_lock(&Paths { home }).map_err(|e| match e {
                LockError::AlreadyRunning => MoveError::Blocked(1),
                LockError::Io(e) => MoveError::Io(e),
            })
        })
        .collect::<Result<Vec<InstanceLock>, MoveError>>()?;
    for (old, _) in &plan.homes {
        match fs::remove_file(old.join(MOVED_TO)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
    }
    let (_, new) = plan.top();
    if fs::symlink_metadata(new).is_ok() {
        fs::rename(new, beside(new, "gone-back", &plan.stamp)?)?;
    }
    Ok(())
}

/// What `old`'s `moved-to` holds; `None` when it has none.
fn read_moved_to(old: &Path) -> Result<Option<MovedTo>, MoveError> {
    let text = match fs::read(old.join(MOVED_TO)) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    serde_json::from_slice(&text)
        .map(Some)
        .map_err(|_| MoveError::Plan("a home's moved-to marker cannot be read"))
}

/// The person is done with the old homes: each one's `moved-to` says so,
/// and is kept, so the old home is never a home again and is never offered
/// to go back to. Nothing is deleted. Every home's marker is read before
/// any is written: one missing (a step left) refuses with none marked.
///
/// # Errors
/// [`MoveError::Plan`] when an old home is not there or was not moved;
/// [`MoveError::Io`]
/// when a marker cannot be read or written.
pub fn forget_old(plan: &MovePlan) -> Result<(), MoveError> {
    old_homes_are_there(plan)?;
    let markers = plan
        .homes
        .iter()
        .map(|(old, _)| read_moved_to(old)?.ok_or(MoveError::Plan("a home was not moved")))
        .collect::<Result<Vec<MovedTo>, MoveError>>()?;
    for ((old, _), mut moved) in plan.homes.iter().zip(markers) {
        moved.done = true;
        write_private(
            &old.join(MOVED_TO),
            &serde_json::to_vec(&moved).map_err(io::Error::other)?,
        )?;
    }
    Ok(())
}

/// At a start on a moved home (one holding `moved-from`): its old home's
/// `moved-to` is finished if a step left it, and the main new home's start
/// does so for each nested home its marker lists too (one the app no
/// longer opens never starts), as [`finish_old_marker`] allows. Then,
/// once for that old home, the sign-in folders that stayed there are stored as the programs'
/// own folders, so each keeps signing in where it did. Claude Code's is
/// stored when it signs in from its own folder, agy's when its folder is
/// there; an entry already stored is kept. The record is written through
/// the same write that forgets sessions, forgetting none: the folder an
/// agent runs with does not change. A record that cannot be read is never
/// written over: the step is skipped. Answers what `moved-from` holds, for
/// the sweep of the old home's label.
///
/// # Errors
/// [`MoveError`] when the marker cannot be read or the record written.
pub async fn settle_moved_home(store: &Store, home: &Path) -> Result<Option<MovedFrom>, MoveError> {
    let text = match fs::read(home.join(MOVED_FROM)) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let moved: MovedFrom = serde_json::from_slice(&text)
        .map_err(|_| MoveError::Plan("the home's moved-from marker cannot be read"))?;
    let markers = std::iter::once((moved.from.as_path(), home)).chain(
        moved
            .nested
            .iter()
            .map(|nested| (nested.from.as_path(), nested.to.as_path())),
    );
    for (old, new) in markers {
        if finish_old_marker(old, new, &moved.at).is_err() {
            tracing::warn!("a moved home's old marker could not be written");
        }
    }
    store_kept_folders(store, &moved).await?;
    // A CLI the old home's daemon left open is imported from the new home.
    let rehomed = store.rehome_cli_marks(&moved.from, home).await?;
    if rehomed > 0 {
        tracing::info!(count = rehomed, "a moved home's CLI marks point into it");
    }
    Ok(Some(moved))
}

/// Once for the old home `moved` names, its kept sign-in folders stored as
/// the programs' own, as [`settle_moved_home`] says. A record this build
/// cannot read is left for the person: written back, what it holds would be
/// lost.
async fn store_kept_folders(store: &Store, moved: &MovedFrom) -> Result<(), MoveError> {
    let Ok(found) = record::try_load(store).await else {
        tracing::warn!(
            key = SIGN_INS_KEY,
            "sign-in settings cannot be read; a moved home's sign-in folders were not settled"
        );
        return Ok(());
    };
    let mut record = found.unwrap_or_default();
    if record.moved_from_settled.as_deref() == Some(moved.from.as_path()) {
        return Ok(());
    }
    let claude = AgentProgram::ClaudeCode;
    if record.assignment(claude).choice == SignInChoice::OwnFolder
        && record.own_folder_of(claude).is_none()
    {
        record.set_own_folder(claude, moved.from.join(KEPT_FOLDERS[0]));
    }
    let agy_home = moved.from.join(KEPT_FOLDERS[1]);
    if record.own_folder_of(AgentProgram::Agy).is_none() && agy_home.is_dir() {
        record.set_own_folder(AgentProgram::Agy, agy_home);
    }
    record.moved_from_settled = Some(moved.from.clone());
    record.version = RECORD_VERSION;
    crate::agents::rows::agents::set_setting_forgetting_sessions(store, SIGN_INS_KEY, &record, &[])
        .await?;
    tracing::info!("a moved home's sign-in folders were settled");
    Ok(())
}

/// The old home `old`'s `moved-to`, naming its new home `new`, when the
/// move's step after its switch did not write it: written only into an old
/// home that is a folder holding none. Nothing is made when the old home
/// is gone, and a marker that is there (one saying Done) is never written
/// over.
fn finish_old_marker(old: &Path, new: &Path, at: &str) -> io::Result<()> {
    let is_folder = fs::symlink_metadata(old).is_ok_and(|found| found.is_dir());
    let marker = old.join(MOVED_TO);
    if !is_folder || fs::symlink_metadata(&marker).is_ok() {
        return Ok(());
    }
    let to = MovedTo {
        to: new.to_path_buf(),
        at: at.to_owned(),
        done: false,
    };
    write_new_private(&marker, &serde_json::to_vec(&to).map_err(io::Error::other)?)?;
    tracing::info!("a moved home's old marker was written at its start");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan() -> MovePlan {
        MovePlan::new(
            "/u/.smithagents".into(),
            "/u/.helmsmith/runtime".into(),
            vec![(
                "/u/.smithagents/nested/w1".into(),
                "/u/.helmsmith/runtime/nested/w1".into(),
            )],
            DateTime::parse_from_rfc3339("2026-12-18T00:00:00Z")
                .unwrap()
                .with_timezone(&Utc),
        )
        .unwrap()
    }

    #[test]
    fn a_plan_takes_its_backups_and_user_home_from_from() {
        let plan = plan();
        assert_eq!(plan.old_user_home, PathBuf::from("/u"));
        assert_eq!(
            plan.backups,
            PathBuf::from("/u/.smithagents/backups/rename-20261218T000000Z")
        );
        assert_eq!(plan.top().0, Path::new("/u/.smithagents"));
        let now = Utc::now();
        let bad = |from: &str, to: &str, pairs: Vec<(PathBuf, PathBuf)>| {
            MovePlan::new(from.into(), to.into(), pairs, now).is_err()
        };
        assert!(bad("relative", "/u/new", vec![]));
        assert!(bad("/u/old", "/u/old/new", vec![]));
        assert!(bad(
            "/u/old/inner",
            "/u/old2",
            vec![("/u/old".into(), "/u/x".into())]
        ));
        // Every home is inside --from: the move is one copy and one rename.
        assert!(bad(
            "/u/old",
            "/u/new",
            vec![("/u/other/w".into(), "/u/new/w".into())]
        ));
        assert!(bad(
            "/u/old",
            "/u/new",
            vec![("/u/old/nested/w".into(), "/u/elsewhere".into())]
        ));
    }

    /// Each path is taken by its parts: a trailing slash or a `.` does not
    /// change the text the rewrite looks for, and `..` is refused.
    #[test]
    fn a_plan_s_paths_are_taken_by_their_parts() {
        let now = Utc::now();
        let plan = MovePlan::new(
            "/u/./.smithagents/".into(),
            "/u/.helmsmith/runtime/".into(),
            vec![(
                "/u/.smithagents/nested/w1/".into(),
                "/u/.helmsmith/runtime/nested/w1".into(),
            )],
            now,
        )
        .unwrap();
        let texts: Vec<(&str, &str)> = plan
            .homes
            .iter()
            .map(|(old, new)| (old.to_str().unwrap(), new.to_str().unwrap()))
            .collect();
        assert_eq!(
            texts,
            [
                ("/u/.smithagents", "/u/.helmsmith/runtime"),
                (
                    "/u/.smithagents/nested/w1",
                    "/u/.helmsmith/runtime/nested/w1"
                )
            ]
        );
        assert_eq!(
            Rewriter::of(&plan, &BTreeMap::new())
                .apply("x = \"/u/.smithagents/plugins/other\"")
                .0,
            "x = \"/u/.helmsmith/runtime/plugins/other\""
        );
        for (from, to) in [
            ("/u/x/../.smithagents", "/u/.helmsmith/runtime"),
            ("/u/.smithagents", "/u/.helmsmith/../runtime"),
        ] {
            assert!(
                matches!(
                    MovePlan::new(from.into(), to.into(), vec![], now),
                    Err(MoveError::Plan(_))
                ),
                "a path with .. was taken"
            );
        }
    }

    #[test]
    fn a_home_s_path_is_rewritten_but_where_it_names_a_folder_that_stays() {
        let rewriter = Rewriter {
            homes: vec![("/o/home".into(), "/n/home".into())],
            holders: vec![],
            named: vec![],
            left: vec!["/o/home/plugins/gone".into()],
        };
        let (text, found) = rewriter.apply(
            "a = \"/o/home/plugins/other\"\nb = \"/o/home/claude-config\"\nc = \"/o/home-x\"\nd = /o/home\ne = \"/o/home/agy-home/x\"\nf = /o/home/plugins/gone/x /o/home/plugins/gone2\n",
        );
        assert_eq!(
            text,
            "a = \"/n/home/plugins/other\"\nb = \"/o/home/claude-config\"\nc = \"/o/home-x\"\nd = /n/home\ne = \"/o/home/agy-home/x\"\nf = /o/home/plugins/gone/x /n/home/plugins/gone2\n"
        );
        assert_eq!((found.rewritten, found.listed), (3, 1));
        // A longer old home is matched first.
        let nested = Rewriter {
            homes: vec![
                ("/o/home/nested/w".into(), "/n/home/nested/w".into()),
                ("/o/home".into(), "/n/home".into()),
            ],
            holders: vec![("/o/home".into(), "nested".into())],
            named: vec![],
            left: vec![],
        };
        let (text, _) = nested.apply("/o/home/nested/w/claude-config /o/home/nested/w/plugins");
        assert_eq!(
            text,
            "/o/home/nested/w/claude-config /n/home/nested/w/plugins"
        );
    }

    /// A path into an entry of the old home that is not the home's own
    /// (another tool's, which stays) keeps naming it there; a path into one
    /// that holds a home of the plan is the home's.
    #[test]
    fn a_path_into_another_tool_s_entry_keeps_its_old_home() {
        let rewriter = Rewriter {
            homes: vec![("/o/home".into(), "/n/home".into())],
            holders: vec![("/o/home".into(), "nested".into())],
            named: vec![],
            left: vec![],
        };
        let (text, found) = rewriter.apply(
            "a /o/home/config/org\nb /o/home/plugins/x\nc /o/home/logs/agy/1.log\nd /o/home/logs/task-1/s.log\ne /o/home/nested/w\nf /o/home\ng \"/o/home/cli-tools.json\"\nh /o/home/logs\n",
        );
        assert_eq!(
            text,
            "a /o/home/config/org\nb /n/home/plugins/x\nc /n/home/logs/agy/1.log\nd /o/home/logs/task-1/s.log\ne /n/home/nested/w\nf /n/home\ng \"/o/home/cli-tools.json\"\nh /n/home/logs\n"
        );
        assert_eq!((found.rewritten, found.listed), (5, 0));
        // In worktrees/, only what the home's database names is the home's.
        let worktrees = Rewriter {
            homes: vec![("/o/home".into(), "/n/home".into())],
            holders: vec![],
            named: vec![("/o/home".into(), "session-1".into())],
            left: vec![],
        };
        let (text, found) =
            worktrees.apply("/o/home/worktrees/session-1/a /o/home/worktrees/session-2/b");
        assert_eq!(
            text,
            "/n/home/worktrees/session-1/a /o/home/worktrees/session-2/b"
        );
        assert_eq!((found.rewritten, found.listed), (1, 0));
    }

    #[test]
    fn the_database_files_are_known_by_name() {
        for name in [
            "smithagents.db",
            "smithagents.db-wal",
            "smithagents-cache.db-shm",
        ] {
            assert!(is_database_file(name), "{name}");
        }
        for name in ["secrets.toml", "smithagents.dbx", "other.db"] {
            assert!(!is_database_file(name), "{name}");
        }
    }
}
