//! On-disk layout of the daemon's state root.

use std::io;
use std::path::{Path, PathBuf};

use helmsmith_contracts::agent::TurnSettingsFile;
use helmsmith_protocol::agent::Repo;
use helmsmith_protocol::ids::{IntentId, WorkSessionId};

/// A unit of work: an intent, or a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnitKey {
    Intent(IntentId),
    Session(WorkSessionId),
}

impl UnitKey {
    /// `intent-<id>` or `session-<id>`, the id with hyphens: the unit's folder name.
    #[must_use]
    pub fn folder_name(&self) -> String {
        match self {
            UnitKey::Intent(id) => format!("intent-{id}"),
            UnitKey::Session(id) => format!("session-{id}"),
        }
    }

    /// The unit's `intent_id` and `work_session_id` columns in a row of
    /// `working_copies`: its id in its own column, null in the other.
    pub fn columns(self) -> (Option<String>, Option<String>) {
        match self {
            UnitKey::Intent(id) => (Some(id.to_string()), None),
            UnitKey::Session(id) => (None, Some(id.to_string())),
        }
    }

    /// The unit's id, as its own column of `working_copies` holds it.
    pub fn id(self) -> String {
        match self {
            UnitKey::Intent(id) => id.to_string(),
            UnitKey::Session(id) => id.to_string(),
        }
    }
}

/// A repository folder's last name, "repo" when its path has none.
pub fn repo_folder_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || "repo".to_owned(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// The state root (the home: `--home`, `HELMSMITH_RUNTIME_HOME`, an old home
/// not yet moved, else `~/.helmsmith/runtime`) and everything placed under it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    pub home: PathBuf,
}

impl Paths {
    /// The home from the environment and what is on disk
    /// ([`helmsmith_protocol::daemon::resolve_home`], so clients resolve the
    /// same home). Reading `SMITHAGENTS_HOME` is logged once, by name.
    ///
    /// # Errors
    ///
    /// [`HomeRefused`](helmsmith_protocol::daemon::HomeRefused) when the
    /// home would be a default one and `HELMSMITH_NO_REAL_HOME` is `1`.
    pub fn from_env() -> Result<Paths, helmsmith_protocol::daemon::HomeRefused> {
        use helmsmith_protocol::daemon::{home_inputs_from_env, resolve_home, RealDisk};
        use helmsmith_protocol::env::{old_name_read, OLD_HOME, RUNTIME_HOME};
        let inputs = home_inputs_from_env();
        if inputs.reads_the_old_variable() {
            tracing::info!("{}", old_name_read(OLD_HOME, RUNTIME_HOME));
        }
        let home = resolve_home(&inputs, &RealDisk)?;
        Ok(Paths { home: home.path })
    }

    /// `moved-to` in this home: written by a move into the old home it left.
    pub fn moved_to_path(&self) -> PathBuf {
        self.home.join(helmsmith_protocol::daemon::MOVED_TO)
    }

    /// `moved-from` in this home: written by a move into the new home it made.
    pub fn moved_from_path(&self) -> PathBuf {
        self.home.join(helmsmith_protocol::daemon::MOVED_FROM)
    }

    /// Holds the lockfile and instance lock; created with mode 0700 by the daemon.
    pub fn run_dir(&self) -> PathBuf {
        self.home.join("run")
    }

    pub fn db_path(&self) -> PathBuf {
        self.home.join(helmsmith_protocol::daemon::STATE_DATABASE)
    }

    /// Sibling plugin cache database (`<home>/smithagents-cache.db`).
    pub fn plugin_cache_db_path(&self) -> PathBuf {
        crate::store::Store::cache_db_path(&self.db_path())
    }

    /// Agent worktrees live under here, one folder per repository (see
    /// [`Paths::repo_worktrees_dir`]).
    pub fn worktrees_dir(&self) -> PathBuf {
        self.home.join(helmsmith_protocol::daemon::WORKTREES_FOLDER)
    }

    /// Where `repo`'s agent worktrees are made:
    /// `worktrees_dir()/<repository folder name>-<first 8 hex digits of its id>`.
    /// The id keeps two repositories whose folders share a name apart.
    ///
    /// Worktrees made before the id was part of the name sit in
    /// `<repository folder name>/` and stay where they are: an agent's row
    /// holds its own path.
    pub fn repo_worktrees_dir(&self, repo: &Repo) -> PathBuf {
        let name = repo_folder_name(&repo.path);
        let id = repo.id.0.simple().to_string();
        self.worktrees_dir().join(format!("{name}-{}", &id[..8]))
    }

    /// The folder of a unit of work, an intent or a session:
    /// `worktrees_dir()/intent-<id>` or `worktrees_dir()/session-<id>`.
    pub fn unit_dir(&self, unit: &UnitKey) -> PathBuf {
        self.worktrees_dir().join(unit.folder_name())
    }

    /// Where a unit's working copies are, one folder each:
    /// `unit_dir/worktree`.
    pub fn unit_worktree_dir(&self, unit: &UnitKey) -> PathBuf {
        self.unit_dir(unit).join("worktree")
    }

    /// A container agent's folders live under here, one folder per agent
    /// ([`Paths::agent_container_dir`]).
    pub fn containers_dir(&self) -> PathBuf {
        self.home
            .join(helmsmith_protocol::daemon::CONTAINERS_FOLDER)
    }

    /// The folder a container agent's row names as its `worktree_path`:
    /// `containers_dir()/<agent id>`. It is empty and is the container
    /// engine command's working folder; the agent's work is in a volume.
    pub fn agent_container_dir(&self, id: helmsmith_protocol::ids::AgentId) -> PathBuf {
        self.containers_dir().join(id.to_string())
    }

    /// The folders of the agents a sandbox tool keeps the work of, one folder
    /// per agent ([`Paths::sandbox_agent_dir`]).
    pub fn sandboxes_dir(&self) -> PathBuf {
        self.home.join(helmsmith_protocol::daemon::SANDBOXES_FOLDER)
    }

    /// The folders of the home an agent can write in: its working copies',
    /// its container agents' and its sandboxed agents'. A home is never
    /// looked for inside one.
    pub fn agent_writable_dirs(&self) -> [PathBuf; 3] {
        [
            self.worktrees_dir(),
            self.containers_dir(),
            self.sandboxes_dir(),
        ]
    }

    /// The folder a sandboxed worktree agent's row names as its
    /// `worktree_path`: `sandboxes_dir()/<agent id>`. It is empty and is where
    /// the tool's client runs; the agent's work is in the tool's own copy.
    pub fn sandbox_agent_dir(&self, id: helmsmith_protocol::ids::AgentId) -> PathBuf {
        self.sandboxes_dir().join(id.to_string())
    }

    /// The records of prompt-based operations' calls live under here, one
    /// folder per call ([`Paths::operation_call_dir`]).
    pub fn operations_dir(&self) -> PathBuf {
        self.home.join("operations")
    }

    /// The folder of the records file a call's agent reads:
    /// `operations_dir()/<call id>`, outside every worktree.
    pub fn operation_call_dir(&self, id: helmsmith_protocol::ids::OperationCallId) -> PathBuf {
        self.operations_dir().join(id.to_string())
    }

    /// Installed plugins live in `plugins_dir()/<id>/`.
    pub fn plugins_dir(&self) -> PathBuf {
        self.home.join("plugins")
    }

    /// Compiled WebAssembly components are cached here.
    pub fn wasm_cache_dir(&self) -> PathBuf {
        self.home.join("cache").join("wasm")
    }

    /// A feedback submission's uploads and temporary worktree live in a
    /// directory of their own under this one; nothing here outlives a run.
    pub fn feedback_tmp_dir(&self) -> PathBuf {
        self.home.join("tmp").join("feedback")
    }

    /// The folder each clone's empty template is made in; nothing here outlives a clone.
    pub fn clone_templates_dir(&self) -> PathBuf {
        self.home.join("clone-templates")
    }

    /// agy's own configuration folder (its `--gemini_dir`): `<home>/agy-home`.
    pub fn agy_home(&self) -> PathBuf {
        self.home.join("agy-home")
    }

    /// The empty folder agy's plan run works in: `<home>/agy-plan`. Never under
    /// the run directory, which holds the lock file and the token.
    pub fn agy_plan_dir(&self) -> PathBuf {
        self.home.join("agy-plan")
    }

    /// Where each agy run's own log is kept: `<home>/logs/agy`.
    pub fn agy_logs_dir(&self) -> PathBuf {
        self.home.join("logs").join("agy")
    }

    /// Where a run's schema file is written for the run alone: `<run dir>/schemas`.
    pub fn schemas_dir(&self) -> PathBuf {
        self.run_dir().join("schemas")
    }

    /// Where a turn's file of deny rules is written for the turn alone:
    /// `<run dir>/turn-settings`.
    pub fn turn_settings_dir(&self) -> PathBuf {
        self.run_dir().join("turn-settings")
    }

    /// Where the daemon finds secrets: pointers, never values.
    pub fn secrets_path(&self) -> PathBuf {
        self.home.join("secrets.toml")
    }

    /// Creates the home with owner-only permissions (0700), tightening an
    /// existing one: it holds the chat transcripts and the token's lockfile.
    pub fn ensure_home(&self) -> io::Result<()> {
        ensure_private_dir(&self.home)
    }

    /// Creates the home (owner-only, see [`Paths::ensure_home`]), worktrees and
    /// database directories. The run directory is left to the daemon, which
    /// creates it with owner-only permissions.
    pub fn ensure_dirs(&self) -> io::Result<()> {
        self.ensure_home()?;
        std::fs::create_dir_all(self.worktrees_dir())?;
        if let Some(parent) = self.db_path().parent() {
            std::fs::create_dir_all(parent)?;
        }
        Ok(())
    }
}

/// Creates `dir` with mode 0700 (its missing parents with the default mode)
/// and sets 0700 on it if it already existed.
///
/// # Errors
///
/// Returns the I/O error of a folder that cannot be made or set.
pub fn ensure_private_dir(dir: &Path) -> io::Result<()> {
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    match builder.create(dir) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    // The umask can only clear bits; this also tightens an existing directory.
    #[cfg(unix)]
    std::fs::set_permissions(dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    Ok(())
}

/// Replaces the file at `path` with `bytes` atomically: they go to a new
/// owner-only (0600) file beside it, `<name>.tmp`, which is synced and renamed
/// over `path`, so a reader sees the old file or the new one, never a partial
/// write. A write that fails leaves `path` as it was and removes the
/// temporary file. `path` itself is replaced: a link there is not followed.
///
/// Callers serialize their writes to one `path`: the temporary file's name is
/// fixed, so a second writer would remove the first one's temporary file,
/// and an edit could be lost or a partial file shown. This is the lockfile's
/// writer, and the lockfile has one writer, the daemon holding the instance
/// lock. A file of the owner's is written with [`replace_private_file`].
///
/// # Errors
///
/// Returns the I/O error of a write, sync or rename that fails.
pub fn write_private_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut name = path
        .file_name()
        .ok_or_else(|| io::Error::other("the path names no file"))?
        .to_owned();
    name.push(".tmp");
    let tmp = path.with_file_name(name);
    // A temporary file left by a crash may have any mode; always start from a new one.
    match std::fs::remove_file(&tmp) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let file = new_private_file(&tmp)?;
    rename_over(file, &tmp, path, bytes)
}

/// Replaces the file at `path` with `bytes` atomically, as
/// [`write_private_file`] does, through a temporary file beside it whose
/// name the owner's own files cannot have: `.<name>.<pid>-<n>.helmsmith-tmp`,
/// `n` counting this process's writes. It is created new: a file of that
/// name already there is never opened, replaced or removed, and the next
/// name is tried. A write that fails removes its own temporary file and
/// leaves `path` as it was. `path` itself is replaced: a link there is not
/// followed.
///
/// # Errors
///
/// Returns the I/O error of a write, sync or rename that fails.
pub fn replace_private_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::sync::atomic::{AtomicU64, Ordering};
    /// The next temporary file's number in this process.
    static NEXT: AtomicU64 = AtomicU64::new(0);
    /// How many names are tried before the write gives up.
    const TRIES: usize = 16;

    let name = path
        .file_name()
        .ok_or_else(|| io::Error::other("the path names no file"))?
        .to_string_lossy()
        .into_owned();
    let mut last = io::Error::other("no temporary file could be made");
    for _ in 0..TRIES {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let tmp = path.with_file_name(format!(".{name}.{}-{n}.helmsmith-tmp", std::process::id()));
        match new_private_file(&tmp) {
            Ok(file) => return rename_over(file, &tmp, path, bytes),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => last = e,
            Err(e) => return Err(e),
        }
    }
    Err(last)
}

/// Creates `path`, which must not exist, owner-only (0600) whatever the
/// umask, for writing.
fn new_private_file(path: &Path) -> io::Result<std::fs::File> {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    opts.open(path)
}

/// Writes `bytes` to `file`, the new file at `tmp`, and renames it over
/// `path`; removes `tmp` when either fails.
fn rename_over(file: std::fs::File, tmp: &Path, path: &Path, bytes: &[u8]) -> io::Result<()> {
    let written = fill(file, bytes).and_then(|()| std::fs::rename(tmp, path));
    if written.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    written
}

/// Writes `bytes` to a new file, owner-only whatever the umask, and syncs it.
fn fill(mut file: std::fs::File, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write as _;
    // The umask can only clear bits, but make the mode independent of it.
    #[cfg(unix)]
    file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// Creates `dir` (a real directory owned by the current user) with mode 0700,
/// or tightens an existing one to it. A symlink, a non-directory or a
/// directory owned by someone else is refused before any permission changes,
/// since `chmod` follows symlinks.
pub fn ensure_private_real_dir(dir: &Path) -> io::Result<()> {
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent)?;
    }
    #[cfg(unix)]
    {
        use rustix::fs::{fchmod, fstat, open, Mode, OFlags};

        let mut builder = std::fs::DirBuilder::new();
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        match builder.create(dir) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
        let fd = open(
            dir,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(|e| io::Error::other(format!("not a real directory: {e}")))?;
        let meta = fstat(&fd).map_err(io::Error::from)?;
        if meta.st_uid != rustix::process::geteuid().as_raw() {
            return Err(io::Error::other("owned by another user"));
        }
        fchmod(&fd, Mode::from_raw_mode(0o700)).map_err(io::Error::from)?;
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(dir)?;
    }
    Ok(())
}

/// Makes `dir` and writes a turn's settings file there, `<dir>/<uuid>.json`
/// (0600, its folder 0700), holding `{"permissions":{"deny":deny}}`. The file
/// is removed when what this answers is dropped.
///
/// # Errors
/// The folder or the file cannot be written.
pub fn write_turn_settings(dir: &Path, deny: &[String]) -> io::Result<TurnSettingsFile> {
    ensure_private_real_dir(dir)?;
    let path = dir.join(format!("{}.json", uuid::Uuid::new_v4()));
    let text = serde_json::json!({ "permissions": { "deny": deny } }).to_string();
    write_private_file(&path, text.as_bytes())?;
    Ok(TurnSettingsFile::adopt(path))
}

/// Whether `c` can go on a path's name, so that a home folder next to it is
/// part of a longer name and not the home folder.
fn continues_a_name(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | '~')
}

/// `text` with each `home` that stands alone written `~`: it does not follow
/// a character that can go on a path's name, and it is followed by `/`, ends
/// the text, or is followed by a character that cannot go on a path's name
/// (a quote, a space, `:`, `;`, `,`, `)`, a newline), or by a `.` that no
/// such character follows (a sentence's end). A longer name that
/// holds it, such as `/mnt/HOME/x` or `HOMEother`, is left as it is.
pub fn home_as_tilde(text: &str, home: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    for (at, _) in text.match_indices(home) {
        if at < copied {
            continue;
        }
        let before = text[..at].chars().next_back();
        let mut after = text[at + home.len()..].chars();
        let alone_before = before.is_none_or(|c| !continues_a_name(c));
        let alone_after = match after.next() {
            None | Some('/') => true,
            // A dot goes on the name only when a name character follows it:
            // "in /home." ends a sentence, "/home.bak" is another name.
            Some('.') => after.next().is_none_or(|c| !continues_a_name(c)),
            Some(c) => !continues_a_name(c),
        };
        if alone_before && alone_after {
            out.push_str(&text[copied..at]);
            out.push('~');
            copied = at + home.len();
        }
    }
    out.push_str(&text[copied..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The constants `Paths` joins to the home, by the name its source
    /// writes them with.
    const NAMED: [(&str, &str); 6] = [
        ("MOVED_TO", helmsmith_protocol::daemon::MOVED_TO),
        ("MOVED_FROM", helmsmith_protocol::daemon::MOVED_FROM),
        (
            "WORKTREES_FOLDER",
            helmsmith_protocol::daemon::WORKTREES_FOLDER,
        ),
        (
            "CONTAINERS_FOLDER",
            helmsmith_protocol::daemon::CONTAINERS_FOLDER,
        ),
        (
            "SANDBOXES_FOLDER",
            helmsmith_protocol::daemon::SANDBOXES_FOLDER,
        ),
        ("STATE_DATABASE", helmsmith_protocol::daemon::STATE_DATABASE),
    ];

    /// Each argument of a `.join(…)` on `self.home` in `source` (its code
    /// before its tests) whose name is not a home's own
    /// ([`helmsmith_protocol::daemon::home_entry`]), or is neither a
    /// literal nor a constant of [`NAMED`].
    fn joins_not_owned(source: &str) -> Vec<String> {
        let code = source
            .split("#[cfg(test)]\nmod tests")
            .next()
            .unwrap_or(source);
        let mut found = Vec::new();
        for (at, _) in code.match_indices("self.home") {
            let rest = code[at + "self.home".len()..].trim_start();
            let Some(rest) = rest.strip_prefix(".join(") else {
                continue;
            };
            let argument = rest.split(')').next().unwrap_or_default().trim();
            let last = argument.rsplit("::").next().unwrap_or(argument);
            let name = argument
                .strip_prefix('"')
                .and_then(|text| text.strip_suffix('"'))
                .or_else(|| NAMED.iter().find(|(n, _)| *n == last).map(|(_, v)| *v));
            if name
                .and_then(helmsmith_protocol::daemon::home_entry)
                .is_none()
            {
                found.push(argument.to_owned());
            }
        }
        found
    }

    /// The names joined to a home in `source`: each `<…home>.join("<name>")`
    /// (`home`, `self.home`, `app_home`, `home()`…), the name's first part.
    /// The person's own home (`user_home`, a name starting with `.`) and the
    /// sandbox tool's (`box_home`) are not a home of ours.
    fn names_joined_to_a_home(source: &str) -> Vec<String> {
        let mut found = Vec::new();
        for (at, _) in source.match_indices(".join(\"") {
            let before = source[..at].trim_end();
            let before = before.strip_suffix("()").unwrap_or(before);
            let start = before
                .rfind(|c: char| !(c.is_alphanumeric() || c == '_'))
                .map_or(0, |i| i + 1);
            let receiver = &before[start..];
            let ours = receiver == "home"
                || (receiver.ends_with("_home") && !["user_home", "box_home"].contains(&receiver));
            let rest = &source[at + ".join(\"".len()..];
            let name = rest.split('"').next().unwrap_or_default();
            let first = name.split('/').next().unwrap_or_default();
            if ours && !first.starts_with('.') {
                found.push(first.to_owned());
            }
        }
        found
    }

    /// The Rust files under each `src` folder of `dir`, but test files.
    fn source_files(dir: &Path, in_src: bool, found: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name();
            if path.is_dir() && name != "target" {
                source_files(&path, in_src || name == "src", found);
            } else if in_src && path.extension().is_some_and(|ext| ext == "rs") {
                let name = name.to_string_lossy();
                let a_test = name == "tests.rs" || name.ends_with("_tests.rs");
                if !a_test && !path.components().any(|part| part.as_os_str() == "tests") {
                    found.push(path);
                }
            }
        }
    }

    /// What the daemon and the app write in a home beside what `Paths`
    /// names is the home's own too, so a move copies it: a name joined to
    /// a home anywhere in the product's code and not in the list fails
    /// here.
    #[test]
    fn every_name_joined_to_a_home_is_the_home_s_own() {
        let crates = helmsmith_test_support::repo_root().join("crates");
        let mut files = Vec::new();
        source_files(&crates, false, &mut files);
        assert!(files.len() > 100, "the product's code was not found");
        let mut not_owned = Vec::new();
        let mut seen = 0;
        for file in &files {
            let source = std::fs::read_to_string(file).unwrap();
            let code = source
                .split("#[cfg(test)]\nmod tests")
                .next()
                .unwrap_or(&source);
            for name in names_joined_to_a_home(code) {
                seen += 1;
                if helmsmith_protocol::daemon::home_entry(&name).is_none() {
                    let file = file.strip_prefix(&crates).unwrap_or(file);
                    not_owned.push(format!("{}: {name}", file.display()));
                }
            }
        }
        assert!(seen > 20, "too few joins found: {seen}");
        assert!(not_owned.is_empty(), "not a home's own: {not_owned:?}");
        // The controls: what is a home's, and what is not.
        assert_eq!(
            names_joined_to_a_home(
                "a.home.join(\"x\") app_home()\n .join(\"y/z\") home.join(\".local\") \
                 box_home.join(\"w\") user_home.join(\"v\") tmp.join(\"u\")"
            ),
            ["x", "y"]
        );
    }

    /// Every entry `Paths` places in the home is the home's own, so a move
    /// copies it: a new one not in the list fails here.
    #[test]
    fn every_entry_paths_names_is_the_home_s_own() {
        let found = joins_not_owned(include_str!("paths.rs"));
        assert!(found.is_empty(), "not a home's own: {found:?}");
        let paths = Paths {
            home: PathBuf::from("/path/to/home"),
        };
        let cache = paths.plugin_cache_db_path();
        let name = cache.file_name().unwrap().to_str().unwrap();
        assert!(
            helmsmith_protocol::daemon::home_entry(name).is_some(),
            "{name}"
        );
        // The controls: a join the list does not hold is found, and so is
        // one this test cannot read.
        assert_eq!(
            joins_not_owned("fn x(&self) { self.home\n    .join(\"elsewhere\") }"),
            ["\"elsewhere\""]
        );
        assert_eq!(
            joins_not_owned("fn x(&self) { self.home.join(OTHER) }"),
            ["OTHER"]
        );
        assert!(joins_not_owned("fn x(&self) { self.home.join(daemon::MOVED_TO) }").is_empty());
    }

    #[test]
    fn layout_and_markers() {
        let custom = Paths {
            home: PathBuf::from("/state"),
        };
        assert_eq!(custom.moved_to_path(), PathBuf::from("/state/moved-to"));
        assert_eq!(custom.moved_from_path(), PathBuf::from("/state/moved-from"));
        assert_eq!(custom.run_dir(), PathBuf::from("/state/run"));
        assert_eq!(custom.db_path(), PathBuf::from("/state/smithagents.db"));
        assert_eq!(
            custom.plugin_cache_db_path(),
            PathBuf::from("/state/smithagents-cache.db")
        );
        assert_eq!(custom.worktrees_dir(), PathBuf::from("/state/worktrees"));
        assert_eq!(
            custom.feedback_tmp_dir(),
            PathBuf::from("/state/tmp/feedback")
        );
        assert_eq!(custom.secrets_path(), PathBuf::from("/state/secrets.toml"));
    }

    #[test]
    fn a_container_agent_s_folder_is_under_containers() {
        use helmsmith_protocol::ids::AgentId;
        let paths = Paths {
            home: PathBuf::from("/state"),
        };
        let id = AgentId::new();
        assert_eq!(paths.containers_dir(), PathBuf::from("/state/containers"));
        assert_eq!(
            paths.agent_container_dir(id),
            PathBuf::from(format!("/state/containers/{id}"))
        );
    }

    #[test]
    fn sandbox_dirs_are_under_the_home() {
        use helmsmith_protocol::ids::AgentId;
        let paths = Paths {
            home: PathBuf::from("/path/to/home"),
        };
        let id = AgentId::new();
        assert_eq!(
            paths.sandboxes_dir(),
            PathBuf::from("/path/to/home/sandboxes")
        );
        assert_eq!(
            paths.sandbox_agent_dir(id),
            PathBuf::from(format!("/path/to/home/sandboxes/{id}"))
        );
    }

    #[test]
    fn agys_folders_are_in_the_home() {
        let paths = Paths {
            home: PathBuf::from("/path/to/home"),
        };
        assert_eq!(paths.agy_home(), PathBuf::from("/path/to/home/agy-home"));
        assert_eq!(
            paths.agy_plan_dir(),
            PathBuf::from("/path/to/home/agy-plan")
        );
        assert_eq!(
            paths.agy_logs_dir(),
            PathBuf::from("/path/to/home/logs/agy")
        );
        assert_eq!(
            paths.schemas_dir(),
            PathBuf::from("/path/to/home/run/schemas")
        );
        // The plan run's folder is never in the run directory, which holds
        // the lock file and the token.
        assert!(!paths.agy_plan_dir().starts_with(paths.run_dir()));
        assert!(paths.schemas_dir().starts_with(paths.run_dir()));
    }

    #[test]
    fn a_repositorys_worktree_folder_carries_its_id() {
        use helmsmith_protocol::agent::SourceControl;
        use helmsmith_protocol::ids::RepoId;

        let paths = Paths {
            home: PathBuf::from("/state"),
        };
        let repo = |path: &str| Repo {
            id: RepoId::new(),
            path: PathBuf::from(path),
            source_control: Some(SourceControl::Git {
                default_branch: "main".into(),
            }),
            created_at: chrono::Utc::now(),
        };
        let (work, oss) = (repo("/work/app"), repo("/oss/app"));
        let hex = work.id.0.simple().to_string();
        assert_eq!(
            paths.repo_worktrees_dir(&work),
            PathBuf::from(format!("/state/worktrees/app-{}", &hex[..8]))
        );
        // The same folder name, another repository: another folder.
        assert_ne!(
            paths.repo_worktrees_dir(&work),
            paths.repo_worktrees_dir(&oss)
        );
        // A path with no last part still gets a folder of its own.
        let root = repo("/");
        let hex = root.id.0.simple().to_string();
        assert_eq!(
            paths.repo_worktrees_dir(&root),
            PathBuf::from(format!("/state/worktrees/repo-{}", &hex[..8]))
        );
    }

    #[test]
    fn ensure_dirs_creates_home_worktrees_and_db_parent() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths {
            home: tmp.path().join("a").join("home"),
        };
        paths.ensure_dirs().unwrap();
        paths.ensure_dirs().unwrap(); // idempotent
        assert!(paths.home.is_dir());
        assert!(paths.worktrees_dir().is_dir());
        assert!(paths.db_path().parent().unwrap().is_dir());
    }

    #[cfg(unix)]
    #[test]
    fn ensure_dirs_makes_home_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;

        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths {
            home: tmp.path().join("new-home"),
        };
        paths.ensure_dirs().unwrap();
        assert_eq!(mode(&paths.home), 0o700);

        // An existing home that others can read is tightened.
        let paths = Paths {
            home: tmp.path().join("old-home"),
        };
        std::fs::create_dir(&paths.home).unwrap();
        std::fs::set_permissions(&paths.home, std::fs::Permissions::from_mode(0o755)).unwrap();
        paths.ensure_dirs().unwrap();
        assert_eq!(mode(&paths.home), 0o700);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_private_dir_is_refused_and_its_target_left_alone() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("target");
        std::fs::create_dir(&target).unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755)).unwrap();
        let link = tmp.path().join("link");
        symlink(&target, &link).unwrap();
        assert!(ensure_private_real_dir(&link).is_err());
        let mode = std::fs::metadata(&target).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o755);

        let file = tmp.path().join("file");
        std::fs::write(&file, b"x").unwrap();
        assert!(ensure_private_real_dir(&file).is_err());

        let loose = tmp.path().join("a").join("loose");
        std::fs::create_dir_all(&loose).unwrap();
        std::fs::set_permissions(&loose, std::fs::Permissions::from_mode(0o777)).unwrap();
        ensure_private_real_dir(&loose).unwrap();
        assert_eq!(
            std::fs::metadata(&loose).unwrap().permissions().mode() & 0o777,
            0o700
        );
        let fresh = tmp.path().join("b").join("c");
        ensure_private_real_dir(&fresh).unwrap();
        assert_eq!(
            std::fs::metadata(&fresh).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }

    /// The permission bits of `path`.
    #[cfg(unix)]
    fn mode(path: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[cfg(unix)]
    #[test]
    fn the_file_holds_the_rules_privately_and_goes_when_dropped() {
        let tmp = tempfile::TempDir::new().unwrap();
        let dir = tmp.path().join("turn-settings");
        let file =
            write_turn_settings(&dir, &["Bash(rm*)".to_owned(), "Read(//w/x)".to_owned()]).unwrap();
        let text = std::fs::read_to_string(file.path()).unwrap();
        assert_eq!(
            text,
            r#"{"permissions":{"deny":["Bash(rm*)","Read(//w/x)"]}}"#
        );
        assert_eq!(mode(file.path()), 0o600);
        assert_eq!(mode(&dir), 0o700);
        let path = file.path().to_owned();
        drop(file);
        assert!(!path.exists());
    }

    #[test]
    fn the_file_prints_its_type_alone() {
        let tmp = tempfile::TempDir::new().unwrap();
        let file = write_turn_settings(&tmp.path().join("turn-settings"), &[]).unwrap();
        assert_eq!(format!("{file:?}"), "TurnSettingsFile");
    }
}
