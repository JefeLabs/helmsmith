//! SQLite persistence for repos, agents, chat messages, intents, settings, plugin data, the
//! usage runs reported, the plan's windows and plugin action runs.

#[cfg(any(test, feature = "test-util"))]
pub mod fixtures;
pub mod settings;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use sqlx::sqlite::{
    SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteRow, SqliteSynchronous,
};
use sqlx::{Row, SqlitePool};

pub use settings::AGENT_DEFAULTS_KEY;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("database error: {0}")]
    Sqlx(#[from] sqlx::Error),
    #[error("migration error: {0}")]
    Migrate(#[from] sqlx::migrate::MigrateError),
    #[error("a repo with this path already exists")]
    DuplicateRepoPath,
    #[error("conflict: {0}")]
    Conflict(String),
    #[error("malformed items cursor")]
    BadCursor,
    /// A listing asked for a sort, filter or parent that the resource's
    /// declaration does not allow. A caller checks a request against the
    /// manifest before it gets here.
    #[error("the resource's fields do not allow this listing: {0}")]
    BadQuery(&'static str),
    #[error("corrupt stored value: {0}")]
    Corrupt(String),
    #[error("database file: {0}")]
    Io(#[from] std::io::Error),
    /// An action run with a member over the bound the plan gives what is
    /// stored about a run, named; nothing of it was written.
    #[error("an action run's {0} is over its bound, so it is not stored")]
    OverBound(&'static str),
    /// A monitor's or an alert's member over the bound the store keeps, named; nothing of it was written.
    #[error("a monitor's or an alert's {0} is over its bound, so it is not stored")]
    MonitorOverBound(&'static str),
    /// An alert whose phase, state and recovery time disagree; nothing of it was written.
    #[error("an alert's phase and state disagree, so it is not stored")]
    AlertInconsistent,
}

impl StoreError {
    /// A fixed word for the kind of failure, for a log line: never the
    /// error's text, which can hold a row's text.
    #[must_use]
    pub fn class(&self) -> &'static str {
        match self {
            StoreError::Sqlx(_) | StoreError::Migrate(_) => "database",
            StoreError::Io(_) => "io",
            StoreError::Corrupt(_) => "unreadable",
            StoreError::OverBound(_) | StoreError::MonitorOverBound(_) => "over_bound",
            StoreError::AlertInconsistent => "inconsistent",
            StoreError::DuplicateRepoPath | StoreError::Conflict(_) => "conflict",
            StoreError::BadCursor | StoreError::BadQuery(_) => "bad_query",
        }
    }
}

pub fn corrupt(e: impl std::fmt::Display) -> StoreError {
    StoreError::Corrupt(e.to_string())
}

/// Creates the database file with mode 0600 if it does not exist, and sets
/// 0600 on it and on its `-wal` and `-shm` files where they exist.
#[cfg(unix)]
fn restrict_db_files(db: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    // An empty file is a valid, empty SQLite database.
    std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(db)?;
    for suffix in ["", "-wal", "-shm"] {
        let mut name = db.as_os_str().to_owned();
        name.push(suffix);
        match std::fs::set_permissions(&name, std::fs::Permissions::from_mode(0o600)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(())
}

#[cfg(not(unix))]
fn restrict_db_files(_db: &Path) -> std::io::Result<()> {
    Ok(())
}

pub fn ts(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Nanos, true)
}

/// # Errors
///
/// Returns [`StoreError::Corrupt`] if `s` is not an RFC 3339 time.
pub fn parse_ts(s: &str) -> Result<DateTime<Utc>, StoreError> {
    Ok(DateTime::parse_from_rfc3339(s)
        .map_err(corrupt)?
        .with_timezone(&Utc))
}

/// # Errors
///
/// Returns [`StoreError::Sqlx`] if the column cannot be read, or
/// [`StoreError::Corrupt`] if it holds no RFC 3339 time.
pub fn opt_ts(r: &SqliteRow, col: &str) -> Result<Option<DateTime<Utc>>, StoreError> {
    r.try_get::<Option<String>, _>(col)?
        .as_deref()
        .map(parse_ts)
        .transpose()
}

/// # Errors
///
/// Returns [`StoreError::Corrupt`] if `v` does not serialize to a string.
pub fn enum_to_str<T: serde::Serialize>(v: &T) -> Result<String, StoreError> {
    match serde_json::to_value(v).map_err(corrupt)? {
        serde_json::Value::String(s) => Ok(s),
        other => Err(corrupt(format!("expected string, got {other}"))),
    }
}

/// # Errors
///
/// Returns [`StoreError::Corrupt`] if `s` names no value of `T`.
pub fn enum_from_str<T: serde::de::DeserializeOwned>(s: &str) -> Result<T, StoreError> {
    serde_json::from_value(serde_json::Value::String(s.to_owned())).map_err(corrupt)
}

/// # Errors
///
/// Returns [`StoreError::Corrupt`] if `s` does not parse as a `T`.
pub fn parse_id<T: FromStr>(s: &str) -> Result<T, StoreError>
where
    T::Err: std::fmt::Display,
{
    s.parse().map_err(corrupt)
}

static STATE_MIGRATIONS: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");
static CACHE_MIGRATIONS: sqlx::migrate::Migrator = sqlx::migrate!("./migrations_cache");

#[derive(Clone)]
pub struct DbPools {
    /// Serialized writer connection (`max_connections = 1`).
    writer: SqlitePool,
    /// Concurrent read-only WAL connections (`max_connections = 4` on disk;
    /// aliases `writer` for `:memory:` databases).
    reader: SqlitePool,
    /// True when opened with `sqlite::memory:` (`reader` aliases `writer`).
    in_memory: bool,
}

impl DbPools {
    async fn open(path: &Path, migrator: &sqlx::migrate::Migrator) -> Result<DbPools, StoreError> {
        let path_before = path.to_path_buf();
        tokio::task::spawn_blocking(move || restrict_db_files(&path_before))
            .await
            .map_err(std::io::Error::other)??;
        let writer_opts = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal)
            .foreign_keys(true)
            .busy_timeout(Duration::from_secs(5))
            .pragma("temp_store", "MEMORY")
            .pragma("cache_size", "-32000")
            .pragma("mmap_size", "134217728")
            .pragma("wal_autocheckpoint", "1000")
            // A checkpoint syncs the database file with `F_FULLFSYNC` on
            // macOS (a plain `fsync` there may leave it in the drive's
            // cache): once the WAL starts again, a save flushed to the
            // drive ([`Store::save_action_run_flushed`]) rests on that
            // sync. Checkpoints are rare (every 1000 pages), so it costs
            // one full flush each.
            .pragma("checkpoint_fullfsync", "ON")
            .optimize_on_close(true, Some(400));
        let writer = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(writer_opts)
            .await?;
        migrator.run(&writer).await?;

        let reader_opts = SqliteConnectOptions::new()
            .filename(path)
            .read_only(true)
            .create_if_missing(false)
            .synchronous(SqliteSynchronous::Normal)
            .foreign_keys(true)
            .busy_timeout(Duration::from_secs(5))
            .pragma("query_only", "ON")
            .pragma("temp_store", "MEMORY")
            .pragma("cache_size", "-16000")
            .pragma("mmap_size", "134217728");
        let reader = SqlitePoolOptions::new()
            .max_connections(4)
            .connect_lazy_with(reader_opts);

        // The -wal and -shm files exist now; tighten any left by an older build.
        let path_after = path.to_path_buf();
        tokio::task::spawn_blocking(move || restrict_db_files(&path_after))
            .await
            .map_err(std::io::Error::other)??;
        Ok(DbPools {
            writer,
            reader,
            in_memory: false,
        })
    }

    async fn open_in_memory(migrator: &sqlx::migrate::Migrator) -> Result<DbPools, StoreError> {
        let opts = SqliteConnectOptions::from_str("sqlite::memory:")?.foreign_keys(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(opts)
            .await?;
        migrator.run(&pool).await?;
        Ok(DbPools {
            reader: pool.clone(),
            writer: pool,
            in_memory: true,
        })
    }

    pub fn reader(&self) -> &SqlitePool {
        &self.reader
    }

    pub fn writer(&self) -> &SqlitePool {
        &self.writer
    }

    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] if the transaction cannot begin.
    pub async fn begin_write(&self) -> Result<sqlx::Transaction<'_, sqlx::Sqlite>, StoreError> {
        Ok(self.writer.begin_with("BEGIN IMMEDIATE").await?)
    }

    async fn close(&self) {
        if !self.in_memory {
            self.reader.close().await;
            if let Err(e) = sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
                .execute(&self.writer)
                .await
            {
                tracing::warn!("WAL checkpoint on store close failed: {e}");
            }
        }
        self.writer.close().await;
    }
}

/// How many unreadable rows are remembered as warned about, where a
/// feature gives no number of its own; past that, one not held is warned
/// about at each read, so none goes unreported.
pub const MAX_WARNED_ROWS: usize = 1000;

/// The keys of the stored rows that could not be read and were warned
/// about, shared by a store's clones, so each is warned about once while
/// the store is open rather than at every read. It holds at most the
/// number its feature gives: past that, a key it does not hold is warned
/// about at each read, so none goes unreported.
#[derive(Clone, Default)]
pub struct WarnedOnce(Arc<Mutex<BTreeSet<String>>>);

impl WarnedOnce {
    /// Whether to warn about `key` now: at its first unreadable read, and at
    /// every one while the set holds `max` keys and not this one.
    pub fn first_sight(&self, key: &str, max: usize) -> bool {
        let mut seen = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if seen.contains(key) {
            return false;
        }
        if seen.len() < max {
            seen.insert(key.to_owned());
        }
        true
    }

    #[cfg(any(test, feature = "test-util"))]
    pub fn contains(&self, key: &str) -> bool {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(key)
    }
}

#[derive(Clone)]
pub struct Store {
    state: DbPools,
    cache: DbPools,
    unreadable_origins: WarnedOnce,
    unreadable_runs: WarnedOnce,
    unreadable_monitors: WarnedOnce,
    unreadable_operations: WarnedOnce,
    unreadable_repos: WarnedOnce,
    unreadable_flow_runs: WarnedOnce,
    unreadable_routines: WarnedOnce,
    usage_generation: Arc<AtomicU64>,
    /// The lock every change of the prompt-based operations runs under,
    /// shared by a store's clones, so two services over one store never
    /// interleave their reads and writes.
    operation_writes: Arc<tokio::sync::Mutex<()>>,
    /// The lock every automatic start (a monitor's operation, a routine's
    /// run) checks and claims under, shared by a store's clones.
    automatic_starts: Arc<tokio::sync::Mutex<()>>,
    /// Whether a new agent's read-back fails, for the creators' tests.
    #[cfg(any(test, feature = "test-util"))]
    read_backs_fail: Arc<std::sync::atomic::AtomicBool>,
}

impl Store {
    /// Derives the sibling plugin cache database path (`<stem>-cache.<ext>`)
    /// from a durable state database path (`db`).
    pub fn cache_db_path(db: &Path) -> PathBuf {
        let mut name = db
            .file_stem()
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| std::ffi::OsString::from("smithagents"));
        name.push("-cache");
        if let Some(ext) = db.extension() {
            if !ext.is_empty() {
                name.push(".");
                name.push(ext);
            }
        }
        db.with_file_name(name)
    }

    /// Opens (creating if needed) the durable state database (`path`) and
    /// sibling plugin cache database ([`Store::cache_db_path`]), running both
    /// migration sets.
    ///
    /// Both database files and their `-wal`/`-shm` files are owner-only (0600):
    /// new files are created that way before SQLite opens them (SQLite gives
    /// the `-wal` and `-shm` files the mode of the database), and existing
    /// files are tightened.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Io`] if database file permissions cannot be
    /// restricted, [`StoreError::Sqlx`] if opening the pool fails, or
    /// [`StoreError::Migrate`] if running migrations fails.
    pub async fn open(path: &Path) -> Result<Store, StoreError> {
        let state = DbPools::open(path, &STATE_MIGRATIONS).await?;
        let cache_path = Self::cache_db_path(path);
        let cache = match DbPools::open(&cache_path, &CACHE_MIGRATIONS).await {
            Ok(cache) => cache,
            Err(e) => {
                state.close().await;
                return Err(e);
            }
        };
        Ok(Store {
            state,
            cache,
            unreadable_origins: WarnedOnce::default(),
            unreadable_runs: WarnedOnce::default(),
            unreadable_monitors: WarnedOnce::default(),
            unreadable_operations: WarnedOnce::default(),
            unreadable_repos: WarnedOnce::default(),
            unreadable_flow_runs: WarnedOnce::default(),
            unreadable_routines: WarnedOnce::default(),
            usage_generation: Arc::new(AtomicU64::new(0)),
            operation_writes: Arc::default(),
            automatic_starts: Arc::default(),
            #[cfg(any(test, feature = "test-util"))]
            read_backs_fail: Arc::default(),
        })
    }

    /// Closes reader connections, checkpoints the WAL (truncating `-wal` when
    /// on disk), and closes writer connections cleanly on both the state and
    /// cache databases, triggering `optimize_on_close`.
    pub async fn close(&self) {
        self.state.close().await;
        self.cache.close().await;
    }

    /// Opens private in-memory state and cache databases (single connection
    /// each, so neither is shared).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Migrate`] if opening or
    /// migrating either database fails.
    pub async fn open_in_memory() -> Result<Store, StoreError> {
        let state = DbPools::open_in_memory(&STATE_MIGRATIONS).await?;
        let cache = DbPools::open_in_memory(&CACHE_MIGRATIONS).await?;
        Ok(Store {
            state,
            cache,
            unreadable_origins: WarnedOnce::default(),
            unreadable_runs: WarnedOnce::default(),
            unreadable_monitors: WarnedOnce::default(),
            unreadable_operations: WarnedOnce::default(),
            unreadable_repos: WarnedOnce::default(),
            unreadable_flow_runs: WarnedOnce::default(),
            unreadable_routines: WarnedOnce::default(),
            usage_generation: Arc::new(AtomicU64::new(0)),
            operation_writes: Arc::default(),
            automatic_starts: Arc::default(),
            #[cfg(any(test, feature = "test-util"))]
            read_backs_fail: Arc::default(),
        })
    }

    /// Monotonically increasing counter bumped whenever `run_usage` rows are
    /// inserted or pruned through this `Store`.
    pub fn usage_generation(&self) -> u64 {
        self.usage_generation.load(Ordering::Acquire)
    }

    /// The lock every change of the prompt-based operations runs under: one
    /// for this store and its clones, whichever service holds it.
    pub fn operation_writes(&self) -> Arc<tokio::sync::Mutex<()>> {
        Arc::clone(&self.operation_writes)
    }

    /// The lock every automatic start checks and claims under: one for this
    /// store and its clones, whichever service holds it.
    pub fn automatic_starts(&self) -> Arc<tokio::sync::Mutex<()>> {
        Arc::clone(&self.automatic_starts)
    }

    /// The state database's read-only connections.
    pub fn reader(&self) -> &SqlitePool {
        self.state.reader()
    }

    /// The state database's one writer connection.
    pub fn writer(&self) -> &SqlitePool {
        self.state.writer()
    }

    /// A write transaction on the state database, begun at once
    /// (`BEGIN IMMEDIATE`).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] if the transaction cannot begin.
    pub async fn begin_write(&self) -> Result<sqlx::Transaction<'_, sqlx::Sqlite>, StoreError> {
        self.state.begin_write().await
    }

    /// The state database's connections, for the store's tests of them.
    #[cfg(any(test, feature = "test-util"))]
    pub fn state(&self) -> &DbPools {
        &self.state
    }

    /// The plugin cache database's connections.
    pub fn cache(&self) -> &DbPools {
        &self.cache
    }

    /// The intents whose stored origin could not be read and was warned about.
    pub fn unreadable_origins(&self) -> &WarnedOnce {
        &self.unreadable_origins
    }

    /// The action runs whose stored record could not be read and was warned about.
    pub fn unreadable_runs(&self) -> &WarnedOnce {
        &self.unreadable_runs
    }

    /// The monitors and alerts whose row could not be read and was warned about.
    pub fn unreadable_monitors(&self) -> &WarnedOnce {
        &self.unreadable_monitors
    }

    /// The operations' rows that could not be read and were warned about.
    pub fn unreadable_operations(&self) -> &WarnedOnce {
        &self.unreadable_operations
    }

    /// The repositories whose row could not be read and was warned about.
    pub fn unreadable_repos(&self) -> &WarnedOnce {
        &self.unreadable_repos
    }

    /// The flow runs whose rows could not be read and were warned about.
    pub fn unreadable_flow_runs(&self) -> &WarnedOnce {
        &self.unreadable_flow_runs
    }

    /// The routines and their runs whose rows could not be read and were
    /// warned about.
    pub fn unreadable_routines(&self) -> &WarnedOnce {
        &self.unreadable_routines
    }

    /// Bumps [`Store::usage_generation`]: `run_usage` rows were inserted or
    /// pruned.
    pub fn note_usage_changed(&self) {
        self.usage_generation.fetch_add(1, Ordering::AcqRel);
    }

    /// While `fail` holds, every read of an agent with its copies (a
    /// creator's read-back, and `get_agent`) fails as a row that cannot be
    /// read does: for the creators' tests.
    #[cfg(any(test, feature = "test-util"))]
    pub fn fail_read_backs(&self, fail: bool) {
        self.read_backs_fail
            .store(fail, std::sync::atomic::Ordering::SeqCst);
    }

    /// Whether [`Store::fail_read_backs`] holds now.
    #[cfg(any(test, feature = "test-util"))]
    pub fn read_backs_fail(&self) -> bool {
        self.read_backs_fail
            .load(std::sync::atomic::Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use super::Store;

    /// The columns of `table`: (name, type, not null, default).
    async fn columns(store: &Store, table: &str) -> Vec<(String, String, bool, Option<String>)> {
        sqlx::query_as::<_, (String, String, bool, Option<String>)>(
            "SELECT name, type, \"notnull\", dflt_value FROM pragma_table_info(?)",
        )
        .bind(table)
        .fetch_all(store.reader())
        .await
        .expect("table info")
    }

    fn column<'a>(
        cols: &'a [(String, String, bool, Option<String>)],
        name: &str,
    ) -> &'a (String, String, bool, Option<String>) {
        cols.iter()
            .find(|c| c.0 == name)
            .unwrap_or_else(|| panic!("no column {name}"))
    }

    #[tokio::test]
    async fn the_intents_for_goals_schema_is_there() {
        let store = Store::open_in_memory().await.expect("store");

        let intents = columns(&store, "intents").await;
        assert_eq!(column(&intents, "group_id").1, "TEXT");
        assert!(!column(&intents, "group_id").2);
        assert_eq!(column(&intents, "role").1, "TEXT");
        assert!(!column(&intents, "role").2);
        for name in ["references_json", "skills_json"] {
            let c = column(&intents, name);
            assert_eq!(c.1, "TEXT", "{name}");
            assert!(c.2, "{name} is not null");
            assert_eq!(c.3.as_deref(), Some("'[]'"), "{name}'s default");
        }

        let agents = columns(&store, "agents").await;
        assert_eq!(column(&agents, "role").1, "TEXT");
        assert!(!column(&agents, "role").2);
        assert_eq!(column(&agents, "review_mark").1, "TEXT");
        assert!(!column(&agents, "review_mark").2);
        let copies = columns(&store, "working_copies").await;
        assert_eq!(column(&copies, "settings_hash").1, "TEXT");
        assert!(!column(&copies, "settings_hash").2);
        assert_eq!(column(&copies, "review_baseline").1, "BLOB");
        assert!(!column(&copies, "review_baseline").2);

        let groups = columns(&store, "queue_groups").await;
        let names: Vec<&str> = groups.iter().map(|c| c.0.as_str()).collect();
        assert_eq!(names, ["id", "rank", "cap", "hold"]);
        assert!(column(&groups, "rank").2);

        let caps = columns(&store, "queue_caps").await;
        let names: Vec<&str> = caps.iter().map(|c| c.0.as_str()).collect();
        assert_eq!(names, ["name", "max", "label"]);

        let zero = sqlx::query("INSERT INTO queue_caps (name, max, label) VALUES ('crew', 0, 'x')")
            .execute(store.writer())
            .await;
        assert!(zero.is_err(), "a cap of 0 is refused by its CHECK");
        sqlx::query("INSERT INTO queue_caps (name, max, label) VALUES ('crew', 1, 'x')")
            .execute(store.writer())
            .await
            .expect("a cap of 1 is taken");
    }
}
