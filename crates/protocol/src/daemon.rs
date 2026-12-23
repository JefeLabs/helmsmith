//! Daemon discovery: the lockfile that tells clients how to reach it.

use std::ffi::OsString;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// What the lockfile says of the running daemon. Its `Debug` prints
/// `token: "<redacted>"` (see [`DaemonToken`]) and hides the fingerprint
/// (see [`Fingerprint`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DaemonInfo {
    pub pid: u32,
    pub port: u16,
    pub token: DaemonToken,
    pub version: String,
    /// The HTTPS listener of a daemon started with `--listen`; absent
    /// otherwise. A client from before it ignores the key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tls: Option<TlsEndpoint>,
}

/// Where a daemon started with `--listen` serves HTTPS: the port it really
/// bound and the fingerprint of the certificate it made at its start.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TlsEndpoint {
    pub port: u16,
    pub fingerprint: Fingerprint,
}

/// The SHA-256 of a certificate's DER bytes: `sha256:` and 64 lowercase hex
/// digits. A client that read it over SSH, with the token, trusts the
/// certificate whose fingerprint it is and no other.
///
/// It is kept as close as the token: its `Debug` prints
/// `Fingerprint(<redacted>)` and it has no `Display`, so a log line, an
/// error or a panic message cannot carry it by accident. The only way to its
/// text is [`Fingerprint::as_str`]. In the lockfile it is the plain string.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(with = "String"))]
#[serde(try_from = "String", into = "String")]
pub struct Fingerprint(String);

const FINGERPRINT_PREFIX: &str = "sha256:";
const FINGERPRINT_DIGITS: usize = 64;

impl Fingerprint {
    /// The fingerprint of the certificate whose DER bytes are `der`.
    pub fn of_der(der: &[u8]) -> Self {
        use fmt::Write as _;
        use sha2::Digest as _;

        let digest = sha2::Sha256::digest(der);
        let mut text = String::with_capacity(FINGERPRINT_PREFIX.len() + FINGERPRINT_DIGITS);
        text.push_str(FINGERPRINT_PREFIX);
        for byte in digest {
            let _ = write!(text, "{byte:02x}");
        }
        Self(text)
    }

    /// `text` when it is `sha256:` and exactly 64 lowercase hex digits,
    /// else `None`.
    pub fn parse(text: &str) -> Option<Self> {
        let digits = text.strip_prefix(FINGERPRINT_PREFIX)?;
        let valid = digits.len() == FINGERPRINT_DIGITS
            && digits
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        valid.then(|| Self(text.to_owned()))
    }

    /// The text itself: for comparing and for the lockfile. Never for a log
    /// or a message.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Fingerprint(<redacted>)")
    }
}

/// A string that is not a fingerprint. Its message does not repeat the
/// string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotAFingerprint;

impl fmt::Display for NotAFingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not a fingerprint (sha256: and 64 lowercase hex digits)")
    }
}

impl std::error::Error for NotAFingerprint {}

impl TryFrom<String> for Fingerprint {
    type Error = NotAFingerprint;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        Self::parse(&text).ok_or(NotAFingerprint)
    }
}

impl From<Fingerprint> for String {
    fn from(fingerprint: Fingerprint) -> Self {
        fingerprint.0
    }
}

/// The secret a client proves itself to the daemon with.
///
/// Its `Debug` prints `"<redacted>"` and it has no `Display`, so a log line,
/// an error or a panic message cannot carry it by accident, whatever struct
/// or tuple holds it. The only way to its text is [`DaemonToken::expose`].
/// On the wire and in the lockfile it is the plain string.
///
/// `==` is not constant-time: it is for a client telling its own tokens
/// apart. The daemon checks a request's token with a constant-time compare.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(with = "String"))]
#[serde(transparent)]
pub struct DaemonToken(String);

impl DaemonToken {
    pub fn new(secret: impl Into<String>) -> Self {
        Self(secret.into())
    }

    /// The secret itself: for the `Authorization` header and for the page a
    /// tab boots with. Never for a log or a message.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for DaemonToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("\"<redacted>\"")
    }
}

impl From<String> for DaemonToken {
    fn from(secret: String) -> Self {
        Self(secret)
    }
}

impl From<&str> for DaemonToken {
    fn from(secret: &str) -> Self {
        Self(secret.to_owned())
    }
}

/// The daemon's program: the file it is installed as, the first word of
/// its version line, and the name a process of it runs under.
pub const DAEMON_PROGRAM: &str = "helmsmithd";

/// The daemon's program before the rename. Still read for one transition,
/// so an old daemon running on a home, locally or on another machine, is
/// recognised and stopped, and its version line read.
pub const OLD_DAEMON_PROGRAM: &str = "smithagentsd";

/// Whether `name`, a program's name or path, names the daemon's program,
/// by its file name: [`DAEMON_PROGRAM`] or [`OLD_DAEMON_PROGRAM`].
pub fn is_daemon_program(name: &str) -> bool {
    Path::new(name)
        .file_name()
        .and_then(|file| file.to_str())
        .is_some_and(|file| file == DAEMON_PROGRAM || file == OLD_DAEMON_PROGRAM)
}

/// The version and protocol a daemon build says with `helmsmithd
/// --version`: one line, `helmsmithd <version> protocol <n>`. A client
/// reads it before it reaches the daemon at all, to know whether that build
/// is one it can use. A daemon from before the rename says `smithagentsd`
/// first, and its line reads the same.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DaemonVersion {
    pub version: String,
    pub protocol: u32,
    pub schema_hash: Option<String>,
}

impl DaemonVersion {
    /// [`crate::VERSION`], [`crate::PROTOCOL`], and [`crate::WIRE_SCHEMA_HASH`].
    pub fn this_build() -> Self {
        Self {
            version: crate::VERSION.to_owned(),
            protocol: crate::PROTOCOL,
            schema_hash: Some(crate::WIRE_SCHEMA_HASH.to_owned()),
        }
    }

    /// `helmsmithd <version> protocol <n> schema <hash>` (or without `schema <hash>`
    /// when `schema_hash` is `None`).
    pub fn line(&self) -> String {
        match &self.schema_hash {
            Some(hash) => format!(
                "{DAEMON_PROGRAM} {} protocol {} schema {}",
                self.version, self.protocol, hash
            ),
            None => format!(
                "{DAEMON_PROGRAM} {} protocol {}",
                self.version, self.protocol
            ),
        }
    }

    /// The line `--version` prints, with or without its line break, else
    /// `None`: a daemon from before `--version` prints its usage instead.
    /// Its first word is [`DAEMON_PROGRAM`] or [`OLD_DAEMON_PROGRAM`]: the
    /// program's name alone, never a path.
    /// A version that is not one ([`DaemonVersion::is_version`]) is `None`
    /// too.
    pub fn parse_line(text: &str) -> Option<Self> {
        let line = text.trim_end_matches(['\n', '\r']);
        let mut words = line.split(' ');
        let (Some(program), Some(version), Some("protocol"), Some(protocol)) =
            (words.next(), words.next(), words.next(), words.next())
        else {
            return None;
        };
        if program != DAEMON_PROGRAM && program != OLD_DAEMON_PROGRAM {
            return None;
        }
        if !Self::is_version(version) || !protocol.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let protocol = protocol.parse().ok()?;
        let schema_hash = match (words.next(), words.next(), words.next()) {
            (None, None, None) => None,
            (Some("schema"), Some(hash), None) if Self::is_schema_hash(hash) => {
                Some(hash.to_owned())
            }
            _ => return None,
        };
        Some(Self {
            version: version.to_owned(),
            protocol,
            schema_hash,
        })
    }

    /// Whether `text` can be a daemon's wire schema hash: 1 to
    /// [`MAX_VERSION_CHARS`] ASCII alphanumeric characters.
    pub fn is_schema_hash(text: &str) -> bool {
        (1..=MAX_VERSION_CHARS).contains(&text.len())
            && text.bytes().all(|b| b.is_ascii_alphanumeric())
    }

    /// Whether `text` can be a daemon's version: 1 to [`MAX_VERSION_CHARS`]
    /// characters, each an ASCII letter or digit, `.`, `+` or `-`. A version
    /// comes from the daemon (the check's line, health's answer), possibly
    /// on another machine, and is shown and logged: anything else is no
    /// version, so no control, direction or line-break character and no
    /// long text reaches a sentence or a log line through it.
    pub fn is_version(text: &str) -> bool {
        (1..=MAX_VERSION_CHARS).contains(&text.len())
            && text
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'+' | b'-'))
    }
}

/// The most characters a daemon's version has ([`DaemonVersion::is_version`]).
pub const MAX_VERSION_CHARS: usize = 64;

/// What the daemon's line says, before the system's own reason, when its
/// `--listen` address is already in use: `helmsmithd: could not listen on
/// <ip>:<port>: address in use: <reason>`. The daemon exits 4 whenever that
/// address cannot be bound; a client tells "in use" from any other reason by
/// this word, never by the system's sentence after it.
pub const LISTEN_IN_USE: &str = "address in use";

/// The machine a daemon runs on, as its health answer says it: Rust's
/// names for the system and the processor (`macos`, `linux`; `x86_64`,
/// `aarch64`) and the home of the user it runs as, a path on that machine.
/// `user_home` is `null` when unknown.
///
/// The home names a user: it goes only to a client that holds the token,
/// and is never logged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct HostInfo {
    pub os: String,
    pub arch: String,
    pub user_home: Option<String>,
}

impl HostInfo {
    /// `std::env::consts::{OS, ARCH}`; the user's home when it is known and
    /// UTF-8.
    pub fn this_machine() -> Self {
        Self {
            os: std::env::consts::OS.to_owned(),
            arch: std::env::consts::ARCH.to_owned(),
            user_home: std::env::home_dir().and_then(|dir| dir.into_os_string().into_string().ok()),
        }
    }
}

/// The variable that keeps a build from opening the default home: at `1`,
/// [`home_from_env`] refuses it. `.cargo/config.toml` sets it for every
/// program cargo runs, so no test and no `cargo run` opens the real home.
pub const NO_REAL_HOME: &str = "HELMSMITH_NO_REAL_HOME";

/// The default home was asked for while [`NO_REAL_HOME`] is set. Its
/// sentence names the variable and no path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HomeRefused;

impl fmt::Display for HomeRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "this build may not open the default home; start it with --home or \
             {} ({NO_REAL_HOME} is set)",
            crate::env::RUNTIME_HOME
        )
    }
}

impl std::error::Error for HomeRefused {}

/// The home's folder under the user's home before the rename. It is kept as
/// the home until it is moved.
pub const OLD_HOME_FOLDER: &str = ".smithagents";
/// The folder under the user's home that holds the new home. It also holds
/// other tools' files: the daemon keeps only [`RUNTIME_FOLDER`] there.
pub const HELMSMITH_FOLDER: &str = ".helmsmith";
/// The new home's folder inside [`HELMSMITH_FOLDER`].
pub const RUNTIME_FOLDER: &str = "runtime";
/// The marker a move writes into an old home: it was moved, so it is no
/// longer a home.
pub const MOVED_TO: &str = "moved-to";
/// The marker a move writes into a new home: where it came from.
pub const MOVED_FROM: &str = "moved-from";
/// A home's folder of its agents' working copies.
pub const WORKTREES_FOLDER: &str = "worktrees";
/// A home's folder of its container agents' folders.
pub const CONTAINERS_FOLDER: &str = "containers";
/// A home's folder of its sandboxed agents' folders.
pub const SANDBOXES_FOLDER: &str = "sandboxes";
/// The folders of a home an agent can write in: a home is never looked
/// for inside one.
pub const AGENT_WRITABLE_FOLDERS: [&str; 3] =
    [WORKTREES_FOLDER, CONTAINERS_FOLDER, SANDBOXES_FOLDER];
/// The file in a home's `run/` folder whose lock a running daemon holds.
pub const INSTANCE_LOCK_FILE: &str = "daemon.lock";
/// A home's state database. Its name is kept from before the rename.
pub const STATE_DATABASE: &str = "smithagents.db";
/// A home's plugin cache database, beside the state database.
pub const CACHE_DATABASE: &str = "smithagents-cache.db";

/// How much of a top-level entry of a home is the home's own
/// ([`home_entry`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomeEntry {
    /// The whole entry.
    Whole,
    /// Only these entries inside the folder: the rest is other tools'.
    Only(&'static [&'static str]),
    /// Only the entries inside the folder that the home's own state
    /// database names: the rest is other tools', whose names take the same
    /// forms.
    Named,
}

/// The top-level entries of a home that are its own, by name, but the
/// databases and the app's files ([`home_entry`]): what the daemon's
/// `Paths` names, and what other code of the daemon and the app writes
/// beside it. The old home's folder ([`OLD_HOME_FOLDER`]) is shared with
/// other tools, so a name not here is theirs.
const OWN_ENTRIES: &[(&str, HomeEntry)] = &[
    (MOVED_TO, HomeEntry::Whole),
    (MOVED_FROM, HomeEntry::Whole),
    ("run", HomeEntry::Whole),
    // Other tools keep their own worktrees here too.
    (WORKTREES_FOLDER, HomeEntry::Named),
    (CONTAINERS_FOLDER, HomeEntry::Whole),
    (SANDBOXES_FOLDER, HomeEntry::Whole),
    ("operations", HomeEntry::Whole),
    ("plugins", HomeEntry::Whole),
    ("cache", HomeEntry::Whole),
    ("tmp", HomeEntry::Whole),
    ("clone-templates", HomeEntry::Whole),
    ("agy-home", HomeEntry::Whole),
    ("agy-plan", HomeEntry::Whole),
    // Other tools keep their own logs here too.
    ("logs", HomeEntry::Only(&["agy"])),
    ("secrets.toml", HomeEntry::Whole),
    // What an older build left when a write of secrets.toml stopped.
    ("secrets.toml.tmp", HomeEntry::Whole),
    // The sign-in folders.
    ("claude-config", HomeEntry::Whole),
    ("codex-home", HomeEntry::Whole),
    // The sandbox tool's own home.
    ("box", HomeEntry::Whole),
    // The private mise root.
    ("mise", HomeEntry::Whole),
    // A move's backups.
    ("backups", HomeEntry::Whole),
    // The runtime's own flows, and the files a flow's pull request is
    // written from.
    ("flows", HomeEntry::Whole),
    ("flows-tmp", HomeEntry::Whole),
    // The skill packs the runtime fetched, one folder per pack and commit.
    ("skill-packs", HomeEntry::Whole),
    // The artifacts the runtime keeps, one folder each.
    ("artifacts", HomeEntry::Whole),
    // The app's feedback drafts, and the daemons it installs on other
    // machines.
    ("feedback", HomeEntry::Whole),
    ("daemons", HomeEntry::Whole),
    // The daemon's program, where a home is another machine's.
    ("bin", HomeEntry::Whole),
    ("bin.new", HomeEntry::Whole),
    ("bin.old", HomeEntry::Whole),
    ("bin.part", HomeEntry::Whole),
    ("bin.unconfirmed", HomeEntry::Whole),
];
/// The app's lock file in its home.
const APP_LOCK_FILE: &str = "app.lock";
/// What starts the name of each of the app's other files and folders in
/// its home.
const APP_PREFIX: &str = "app-";
/// What SQLite keeps beside a database.
const DATABASE_SIDE_FILES: [&str; 3] = ["-wal", "-shm", "-journal"];

/// How much of the top-level entry `name` of a home is the home's own:
/// the databases and what SQLite keeps beside them, the app's files
/// (`app.lock` and every `app-` name), and the entries the daemon writes.
/// `None` for any other name: another tool's, since the old home's folder
/// is shared with other tools.
#[must_use]
pub fn home_entry(name: &str) -> Option<HomeEntry> {
    let database = [STATE_DATABASE, CACHE_DATABASE].iter().any(|db| {
        name.strip_prefix(db)
            .is_some_and(|rest| rest.is_empty() || DATABASE_SIDE_FILES.contains(&rest))
    });
    if database || name == APP_LOCK_FILE || name.starts_with(APP_PREFIX) {
        return Some(HomeEntry::Whole);
    }
    OWN_ENTRIES
        .iter()
        .find(|(own, _)| *own == name)
        .map(|(_, entry)| *entry)
}

/// What the home is resolved from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeInputs {
    /// `HELMSMITH_RUNTIME_HOME` or `--home`, when set and not empty.
    pub given: Option<OsString>,
    /// `SMITHAGENTS_HOME`, when set and not empty: read when `given` is not.
    pub old_given: Option<OsString>,
    /// The user's home folder, when known.
    pub user_home: Option<PathBuf>,
    /// [`NO_REAL_HOME`] is on: neither default home is opened.
    pub no_real_home: bool,
}

impl HomeInputs {
    /// Whether the home comes from the old variable: the caller logs its name
    /// once ([`crate::env::old_name_read`]), never its value.
    #[must_use]
    pub fn reads_the_old_variable(&self) -> bool {
        self.given.is_none() && self.old_given.is_some()
    }
}

/// Where a resolved home came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomeKind {
    /// Given by `--home` or a variable.
    Given,
    /// The new default, `~/.helmsmith/runtime`.
    New,
    /// The old default, `~/.smithagents`, not yet moved.
    OldNotMoved,
}

/// A resolved home.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Home {
    pub path: PathBuf,
    pub kind: HomeKind,
}

/// What `moved-from` holds, in a new home a move made: the old home, its
/// label hash (the containers' label of the old home), the move's time,
/// and, in the move's main new home only, each nested home it moved with
/// it, so that home's start can finish their old homes' markers. `Debug`
/// prints no path.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MovedFrom {
    pub from: PathBuf,
    pub label: String,
    pub at: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nested: Vec<NestedMove>,
}

/// A nested home a move moved: its old home and its new place.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NestedMove {
    pub from: PathBuf,
    pub to: PathBuf,
}

impl fmt::Debug for MovedFrom {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MovedFrom")
            .field("at", &self.at)
            .field("nested", &self.nested.len())
            .finish_non_exhaustive()
    }
}

/// What the resolver reads of the disk: whether a path is there, and a
/// small file's bytes.
pub trait HomeDisk {
    /// Whether `path` is there.
    fn exists(&self, path: &Path) -> bool;
    /// The bytes of the file `path`; `None` when it cannot be read.
    fn read(&self, path: &Path) -> Option<Vec<u8>>;
}

/// The disk of this computer.
#[derive(Debug, Clone, Copy, Default)]
pub struct RealDisk;

impl HomeDisk for RealDisk {
    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }

    fn read(&self, path: &Path) -> Option<Vec<u8>> {
        std::fs::read(path).ok()
    }
}

/// The home from `inputs`, `disk` telling which folders and markers are
/// there. The rule is keyed on the markers, never on a folder merely
/// existing:
/// - `given` wins, then `old_given`;
/// - with `no_real_home`, both defaults are refused, and nothing is looked at;
/// - a new home (`~/.helmsmith/runtime`) whose [`MOVED_FROM`] names the old
///   home is the home, whether or not the old home holds [`MOVED_TO`]: the
///   move put it there with the copy, before its one rename;
/// - otherwise an old home (`~/.smithagents`) with no [`MOVED_TO`] is the
///   home, whether or not the new one exists;
/// - otherwise the new home, made if missing.
///
/// Only `~/.helmsmith/runtime` is looked in, never `~/.helmsmith` itself
/// (other tools' folder). A copy a move is still making
/// (`runtime.moving-<time>`) is never a candidate. A relative path stands
/// for the user's home when it is not known.
///
/// # Errors
///
/// [`HomeRefused`] when the home would be a default one and `no_real_home`
/// is set.
pub fn resolve_home(inputs: &HomeInputs, disk: &dyn HomeDisk) -> Result<Home, HomeRefused> {
    if let Some(dir) = inputs.given.as_ref().or(inputs.old_given.as_ref()) {
        return Ok(Home {
            path: PathBuf::from(dir),
            kind: HomeKind::Given,
        });
    }
    if inputs.no_real_home {
        return Err(HomeRefused);
    }
    let user = inputs.user_home.clone().unwrap_or_default();
    let old = user.join(OLD_HOME_FOLDER);
    let new = user.join(HELMSMITH_FOLDER).join(RUNTIME_FOLDER);
    if moved_from_names(disk, &new, &old) {
        return Ok(Home {
            path: new,
            kind: HomeKind::New,
        });
    }
    if disk.exists(&old) && !disk.exists(&old.join(MOVED_TO)) {
        return Ok(Home {
            path: old,
            kind: HomeKind::OldNotMoved,
        });
    }
    Ok(Home {
        path: new,
        kind: HomeKind::New,
    })
}

/// Whether `new` holds a [`MOVED_FROM`] that names `old` (compared as paths,
/// by their parts).
fn moved_from_names(disk: &dyn HomeDisk, new: &Path, old: &Path) -> bool {
    disk.read(&new.join(MOVED_FROM))
        .and_then(|bytes| serde_json::from_slice::<MovedFrom>(&bytes).ok())
        .is_some_and(|moved| moved.from == old)
}

/// The resolver's inputs from `var`, an environment read by name, and the
/// user's home: [`crate::env::RUNTIME_HOME`], then
/// [`crate::env::OLD_HOME`], each empty value counted as unset, and the
/// guard [`NO_REAL_HOME`]. `HELMSMITH_HOME` is never read: it is other
/// tools' variable.
pub fn home_inputs_from(
    var: &dyn Fn(&str) -> Option<OsString>,
    user_home: Option<PathBuf>,
) -> HomeInputs {
    let set = |name: &str| var(name).filter(|value| !value.is_empty());
    HomeInputs {
        given: set(crate::env::RUNTIME_HOME),
        old_given: set(crate::env::OLD_HOME),
        user_home,
        no_real_home: crate::env::guard_is_on(
            crate::env::guard_value(NO_REAL_HOME, var).as_deref(),
        ),
    }
}

/// [`home_inputs_from`] this process's environment and the user's home.
pub fn home_inputs_from_env() -> HomeInputs {
    home_inputs_from(&|name| std::env::var_os(name), std::env::home_dir())
}

/// The home (the daemon's state root) from this process's environment and
/// what is on disk: [`resolve_home`] of [`home_inputs_from_env`]. The one
/// rule shared by the daemon and its clients.
///
/// # Errors
///
/// [`HomeRefused`] when the home would be a default one and
/// [`NO_REAL_HOME`] is `1`.
pub fn home_from_env() -> Result<Home, HomeRefused> {
    resolve_home(&home_inputs_from_env(), &RealDisk)
}

/// Location of the daemon lockfile: `<home>/run/daemon.json`.
pub fn lockfile_path(home: &Path) -> PathBuf {
    home.join("run").join("daemon.json")
}

/// `GET /v1/health`.
///
/// Fields added after the first version are defaulted when absent, so the
/// answer of a daemon of another version still decodes and is reported as a
/// version mismatch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Health {
    pub version: String,
    /// The wire protocol the daemon speaks (`helmsmith_protocol::PROTOCOL` of
    /// its build); 0 from a daemon built before it reported one.
    #[serde(default)]
    pub protocol: u32,
    /// Truncated SHA-256 of the wire schema (`helmsmith_protocol::WIRE_SCHEMA_HASH`);
    /// `None` from a daemon built before schema hashes were reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema_hash: Option<String>,
    pub pid: u32,
    /// Identifies this daemon process. It changes when the daemon restarts,
    /// and with it the event sequence: seqs seen before are then void.
    #[serde(default)]
    pub instance_id: String,
    /// Seq of the latest event this daemon published (0 before the first).
    #[serde(default)]
    pub latest_seq: u64,
    pub running_agents: usize,
    /// Work in flight besides agents' turns: running submissions, action
    /// runs, installs, the scheduler's pass and the task scope's tasks
    /// (polish passes, operations' runs, routine carriers, an agent being
    /// made under Send). `None` from a daemon before this field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub busy: Option<usize>,
    pub ws_clients: usize,
    /// Whether the daemon could run git the last time something asked for
    /// git (adding or switching a repository); `None` until then, since the
    /// daemon runs no git before it is asked to.
    #[serde(default)]
    pub git: Option<bool>,
    /// The machine the daemon runs on; `None` from a daemon built before it
    /// said so. Its `user_home` is a path on that machine.
    #[serde(default)]
    pub host: Option<HostInfo>,
}

/// JSON error `{ "error": <code>, "message": <text> }`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ErrorBody {
    pub error: String,
    pub message: String,
}

/// Query parameters for `GET /v1/identify`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct IdentifyQuery {
    pub nonce: String,
}

/// Response of `GET /v1/identify?nonce=<32-hex>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct IdentifyResponse {
    pub pid: u32,
    pub hmac: String,
}

/// Query parameters for `GET /v1/events`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct EventsQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<u64>,
}

/// Reads the lockfile; `Ok(None)` when it does not exist.
pub fn read_lockfile(home: &Path) -> io::Result<Option<DaemonInfo>> {
    match std::fs::read_to_string(lockfile_path(home)) {
        Ok(text) => serde_json::from_str(&text)
            .map(Some)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A home's own entries are known by name; every other name, the other
    /// tools' that share the old home's folder above all, is not.
    #[test]
    fn a_home_s_own_entries_are_known_and_others_are_not() {
        let databases = [STATE_DATABASE, CACHE_DATABASE];
        let mut own: Vec<String> = databases.iter().map(|db| (*db).to_owned()).collect();
        for db in databases {
            for side in ["-wal", "-shm", "-journal"] {
                own.push(format!("{db}{side}"));
            }
        }
        own.extend(
            [
                MOVED_TO,
                MOVED_FROM,
                "run",
                CONTAINERS_FOLDER,
                SANDBOXES_FOLDER,
                "operations",
                "plugins",
                "cache",
                "tmp",
                "clone-templates",
                "agy-home",
                "agy-plan",
                "secrets.toml",
                "secrets.toml.tmp",
                "claude-config",
                "codex-home",
                "box",
                "mise",
                "backups",
                "flows",
                "flows-tmp",
                "skill-packs",
                "artifacts",
                "feedback",
                "daemons",
                "bin",
                "bin.new",
                "bin.old",
                "bin.part",
                "bin.unconfirmed",
                "app.lock",
                "app-settings.json",
                "app-layout.json.unreadable",
                "app-folders",
            ]
            .map(str::to_owned),
        );
        for name in &own {
            assert_eq!(home_entry(name), Some(HomeEntry::Whole), "{name}");
        }
        assert_eq!(home_entry("logs"), Some(HomeEntry::Only(&["agy"])));
        assert_eq!(home_entry(WORKTREES_FOLDER), Some(HomeEntry::Named));
        for name in [
            "agents",
            "avatars",
            "cli-tools.json",
            "config",
            "containers.json",
            "queue",
            "sessions",
            "squads",
            "state-version.json",
            "users",
            "work",
            "groups",
            "groups.json",
            "clones",
            "app",
            "bins",
            "",
        ] {
            assert_eq!(home_entry(name), None, "{name}");
        }
        assert_eq!(home_entry(&format!("{STATE_DATABASE}x")), None);
    }

    #[test]
    fn the_version_line_round_trips() {
        let v = DaemonVersion {
            version: "0.1.0".into(),
            protocol: 2,
            schema_hash: None,
        };
        assert_eq!(v.line(), "helmsmithd 0.1.0 protocol 2");
        assert_eq!(
            DaemonVersion::parse_line("helmsmithd 0.1.0 protocol 2\n"),
            Some(v.clone())
        );
        assert_eq!(DaemonVersion::parse_line(&v.line()), Some(v));

        let with_schema = DaemonVersion {
            version: "0.1.0".into(),
            protocol: 9,
            schema_hash: Some("0123456789abcdef".into()),
        };
        assert_eq!(
            with_schema.line(),
            "helmsmithd 0.1.0 protocol 9 schema 0123456789abcdef"
        );
        assert_eq!(
            DaemonVersion::parse_line(&with_schema.line()),
            Some(with_schema)
        );

        for bad in [
            "",
            "helmsmithd 0.1.0",
            "helmsmithd  protocol 2",
            "other 0.1.0 protocol 2",
            "helmsmithd 0.1.0 protocol x",
            "helmsmithd 0.1.0 protocol +2",
            "helmsmithd 0.1.0 protocol 2 more",
            "helmsmithd 0.1.0 protocol 2 schema",
            "helmsmithd 0.1.0 protocol 2 schema bad_hash",
            "helmsmithd 0.1.0 protocol 2 schema abc extra",
            "helmsmithd 0.1.0 protocol 2\nmore",
            "usage: helmsmithd [--home <dir>]",
        ] {
            assert_eq!(DaemonVersion::parse_line(bad), None, "{bad:?}");
        }
    }

    /// A version comes from another machine (the check's line, health's
    /// answer) and is shown and logged: 1 to 64 of `0-9 A-Z a-z . + -`,
    /// else no version.
    #[test]
    fn a_version_is_short_and_of_plain_characters() {
        for good in [
            "0.1.0",
            "0.3.0-beta.1+build.5",
            "v2",
            "X",
            &"9".repeat(MAX_VERSION_CHARS),
        ] {
            assert!(DaemonVersion::is_version(good), "{good:?}");
            assert_eq!(
                DaemonVersion::parse_line(&format!("helmsmithd {good} protocol 5")),
                Some(DaemonVersion {
                    version: good.to_owned(),
                    protocol: 5,
                    schema_hash: None,
                })
            );
        }
        let mebibyte = "1".repeat(1024 * 1024);
        for bad in [
            "",
            &"9".repeat(MAX_VERSION_CHARS + 1),
            &mebibyte,
            "0.1.0\u{1b}[31m",
            "0.1.0\u{202E}",
            "0.1.0\nmore",
            "0.1.0\r",
            "0.1.0\t",
            "0.1_0",
            "0.1.0/x",
            "\u{e9}1.0",
            "\u{ff10}.1.0",
        ] {
            assert!(!DaemonVersion::is_version(bad), "{bad:?}");
            assert_eq!(
                DaemonVersion::parse_line(&format!("helmsmithd {bad} protocol 5")),
                None,
                "{bad:?}"
            );
        }
    }

    #[test]
    fn the_version_line_names_helmsmithd() {
        assert!(DaemonVersion::this_build()
            .line()
            .starts_with("helmsmithd "));
    }

    /// An old daemon's line still parses, so a check of a runtime whose
    /// daemon was installed before the rename reads it as a daemon of its
    /// version (older), never as no daemon.
    #[test]
    fn an_old_daemon_s_line_still_parses() {
        assert_eq!(
            DaemonVersion::parse_line("smithagentsd 0.1.0 protocol 24 schema abc"),
            Some(DaemonVersion {
                version: "0.1.0".into(),
                protocol: 24,
                schema_hash: Some("abc".into()),
            })
        );
    }

    #[test]
    fn a_line_of_another_program_does_not_parse() {
        for other in [
            "otherd 0.1.0 protocol 24",
            "helmsmith 0.1.0 protocol 24",
            "smithagents 0.1.0 protocol 24",
            "/bin/helmsmithd 0.1.0 protocol 24",
        ] {
            assert_eq!(DaemonVersion::parse_line(other), None, "{other:?}");
        }
    }

    #[test]
    fn the_daemon_program_is_known_by_either_name() {
        for name in [
            "helmsmithd",
            "smithagentsd",
            "/x/bin/helmsmithd",
            "/x/bin/smithagentsd",
        ] {
            assert!(is_daemon_program(name), "{name:?}");
        }
        for name in [
            "helmsmithd-x",
            "smithagents",
            "helmsmith",
            "",
            "/x/helmsmithd/other",
            "/x/bin/",
        ] {
            assert!(!is_daemon_program(name), "{name:?}");
        }
        assert_eq!(DAEMON_PROGRAM, "helmsmithd");
        assert_eq!(OLD_DAEMON_PROGRAM, "smithagentsd");
    }

    #[test]
    fn this_build_is_this_crates_version_and_protocol() {
        let v = DaemonVersion::this_build();
        assert_eq!(v.version, crate::VERSION);
        assert_eq!(v.protocol, crate::PROTOCOL);
        assert_eq!(DaemonVersion::parse_line(&v.line()), Some(v));
    }

    #[test]
    fn a_host_without_a_known_home_says_null() {
        let host = HostInfo {
            os: "linux".into(),
            arch: "x86_64".into(),
            user_home: None,
        };
        let json = serde_json::to_value(&host).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"os": "linux", "arch": "x86_64", "user_home": null})
        );
        assert_eq!(serde_json::from_value::<HostInfo>(json).unwrap(), host);
        let here = HostInfo::this_machine();
        assert_eq!(
            (here.os.as_str(), here.arch.as_str()),
            (std::env::consts::OS, std::env::consts::ARCH)
        );
    }

    #[test]
    fn a_token_is_redacted_whatever_holds_it() {
        let token = DaemonToken::from("s3cr3t-t0ken-value");
        assert_eq!(format!("{token:?}"), r#""<redacted>""#);
        // A tuple, an option, a pretty print: nothing has to remember to hide it.
        let held = (4123u16, token.clone());
        for shown in [
            format!("{held:?}"),
            format!("{held:#?}"),
            format!("{:?}", Some(&token)),
        ] {
            assert!(!shown.contains("s3cr3t"), "{shown}");
            assert!(shown.contains("<redacted>"), "{shown}");
        }
        // Its text is there for the one who asks for it by name.
        assert_eq!(token.expose(), "s3cr3t-t0ken-value");
        assert_eq!(token, DaemonToken::new(String::from("s3cr3t-t0ken-value")));
    }

    #[test]
    fn a_fingerprint_is_the_sha256_of_the_der_and_never_printed() {
        let f = Fingerprint::of_der(b"abc");
        assert_eq!(
            f.as_str(),
            "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(Fingerprint::parse(f.as_str()), Some(f.clone()));
        let digits = &f.as_str()["sha256:".len()..];
        let upper = format!("sha256:{}", digits.to_ascii_uppercase());
        let short = format!("sha256:{}", &digits[1..]);
        let long = format!("sha256:{digits}0");
        let other_hash = format!("sha1:{digits}");
        let not_hex = format!("sha256:{}g", &digits[1..]);
        let spaced = format!(" {}", f.as_str());
        for bad in [
            "",
            "sha256:",
            &upper,
            &short,
            &long,
            &other_hash,
            &not_hex,
            &spaced,
            digits,
        ] {
            assert_eq!(Fingerprint::parse(bad), None, "{bad:?}");
        }
        assert_eq!(format!("{f:?}"), "Fingerprint(<redacted>)");
        assert!(!format!("{f:#?}").contains("ba7816bf"));
        let endpoint = TlsEndpoint {
            port: 7443,
            fingerprint: f.clone(),
        };
        for shown in [format!("{endpoint:?}"), format!("{endpoint:#?}")] {
            assert!(!shown.contains("ba7816bf"), "{shown}");
            assert!(shown.contains("7443"), "{shown}");
        }

        // On the wire it is the plain string, and a string that is not one
        // is refused without being repeated.
        let json = serde_json::to_value(&endpoint).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"port": 7443, "fingerprint": f.as_str()})
        );
        assert_eq!(
            serde_json::from_value::<TlsEndpoint>(json).unwrap(),
            endpoint
        );
        let err = serde_json::from_value::<Fingerprint>(serde_json::json!(upper)).unwrap_err();
        assert!(!err.to_string().contains("BA7816BF"), "{err}");
    }

    #[test]
    fn a_lockfile_without_tls_reads_and_one_with_tls_reads_in_an_older_shape() {
        let without = serde_json::json!({"pid": 1, "port": 2, "token": "t", "version": "v"});
        let info: DaemonInfo = serde_json::from_value(without.clone()).unwrap();
        assert_eq!(info.tls, None);
        assert_eq!(
            serde_json::to_value(&info).unwrap(),
            without,
            "no \"tls\" key"
        );

        let with = DaemonInfo {
            tls: Some(TlsEndpoint {
                port: 7443,
                fingerprint: Fingerprint::of_der(b"abc"),
            }),
            ..info
        };
        let text = serde_json::to_string(&with).unwrap();
        assert_eq!(serde_json::from_str::<DaemonInfo>(&text).unwrap(), with);
        let json: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(json["tls"]["port"], 7443);
        assert_eq!(
            json["tls"]["fingerprint"],
            with.tls.unwrap().fingerprint.as_str()
        );

        // A client from before `tls` reads the new lockfile.
        #[derive(Deserialize)]
        #[allow(dead_code)]
        struct Older {
            pid: u32,
            port: u16,
            token: String,
            version: String,
        }
        let older: Older = serde_json::from_str(&text).unwrap();
        assert_eq!((older.pid, older.port), (1, 2));
    }

    #[test]
    fn a_token_is_a_plain_string_in_the_lockfile() {
        let info = DaemonInfo {
            pid: 1,
            port: 2,
            token: "tok".into(),
            version: "v".into(),
            tls: None,
        };
        let json = serde_json::to_value(&info).unwrap();
        assert_eq!(json["token"], "tok");
        assert_eq!(serde_json::from_value::<DaemonInfo>(json).unwrap(), info);
    }

    #[test]
    fn debug_output_redacts_the_token() {
        let info = DaemonInfo {
            pid: 42,
            port: 7777,
            token: "s3cr3t-t0ken-value".into(),
            version: "0.1.0".into(),
            tls: None,
        };
        let shown = format!("{info:?}");
        assert!(!shown.contains("s3cr3t-t0ken-value"), "{shown}");
        assert!(shown.contains(r#"token: "<redacted>""#), "{shown}");
        assert!(
            shown.contains("pid: 42") && shown.contains("port: 7777"),
            "{shown}"
        );
        assert!(shown.contains(r#"version: "0.1.0""#), "{shown}");
        let pretty = format!("{info:#?}");
        assert!(!pretty.contains("s3cr3t-t0ken-value"), "{pretty}");
    }

    /// The resolver's inputs with only the user's home and the guard off.
    fn defaults(user: &str) -> HomeInputs {
        HomeInputs {
            given: None,
            old_given: None,
            user_home: Some(PathBuf::from(user)),
            no_real_home: false,
        }
    }

    /// A disk holding exactly `paths`, and `files` with their bytes; it
    /// counts what it is asked.
    #[derive(Default)]
    struct Disk {
        paths: Vec<PathBuf>,
        files: Vec<(PathBuf, Vec<u8>)>,
        asked: std::cell::Cell<usize>,
    }

    impl Disk {
        /// `path` is there, holding `bytes`.
        fn with_file(mut self, path: &str, bytes: &[u8]) -> Disk {
            self.paths.push(PathBuf::from(path));
            self.files.push((PathBuf::from(path), bytes.to_vec()));
            self
        }
    }

    impl HomeDisk for Disk {
        fn exists(&self, path: &Path) -> bool {
            self.asked.set(self.asked.get() + 1);
            self.paths.iter().any(|p| p == path)
        }

        fn read(&self, path: &Path) -> Option<Vec<u8>> {
            self.asked.set(self.asked.get() + 1);
            self.files
                .iter()
                .find(|(p, _)| p == path)
                .map(|(_, bytes)| bytes.clone())
        }
    }

    /// A disk holding exactly `paths`.
    fn only(paths: &[&str]) -> Disk {
        Disk {
            paths: paths.iter().map(PathBuf::from).collect(),
            ..Disk::default()
        }
    }

    /// `moved-from` naming `from`.
    fn moved_from(from: &str) -> Vec<u8> {
        serde_json::to_vec(&MovedFrom {
            from: from.into(),
            label: "label".into(),
            at: "20261218T000000Z".into(),
            nested: Vec::new(),
        })
        .unwrap()
    }

    /// After a move, the new home's `moved-from` names the old home: it wins
    /// whether or not the old home holds `moved-to` (a step after the switch
    /// that did not run, or an old home made again, empty).
    #[test]
    fn a_new_home_whose_moved_from_names_the_old_one_wins() {
        let moved = only(&["/u/.smithagents", "/u/.helmsmith", "/u/.helmsmith/runtime"]).with_file(
            "/u/.helmsmith/runtime/moved-from",
            &moved_from("/u/.smithagents"),
        );
        assert_eq!(
            resolve_home(&defaults("/u"), &moved),
            home("/u/.helmsmith/runtime", HomeKind::New)
        );
        let also_marked = only(&[
            "/u/.smithagents",
            "/u/.smithagents/moved-to",
            "/u/.helmsmith/runtime",
        ])
        .with_file(
            "/u/.helmsmith/runtime/moved-from",
            &moved_from("/u/.smithagents"),
        );
        assert_eq!(
            resolve_home(&defaults("/u"), &also_marked),
            home("/u/.helmsmith/runtime", HomeKind::New)
        );
    }

    /// A `moved-from` that names another home, or cannot be read, changes
    /// nothing: the old home with no `moved-to` is still the home.
    #[test]
    fn a_moved_from_naming_another_home_or_unreadable_changes_nothing() {
        for bytes in [
            moved_from("/elsewhere/.smithagents"),
            b"not json".to_vec(),
            Vec::new(),
        ] {
            let disk = only(&["/u/.smithagents", "/u/.helmsmith/runtime"])
                .with_file("/u/.helmsmith/runtime/moved-from", &bytes);
            assert_eq!(
                resolve_home(&defaults("/u"), &disk),
                home("/u/.smithagents", HomeKind::OldNotMoved)
            );
        }
        // Only `runtime` is looked in, never `~/.helmsmith` itself.
        let beside = only(&["/u/.smithagents", "/u/.helmsmith"])
            .with_file("/u/.helmsmith/moved-from", &moved_from("/u/.smithagents"));
        assert_eq!(
            resolve_home(&defaults("/u"), &beside),
            home("/u/.smithagents", HomeKind::OldNotMoved)
        );
    }

    #[test]
    fn moved_from_s_debug_names_no_path() {
        let text = format!(
            "{:?}",
            MovedFrom {
                from: "/path/to/old".into(),
                label: "l".into(),
                at: "t".into(),
                nested: vec![NestedMove {
                    from: "/path/to/old/nested".into(),
                    to: "/path/to/new/nested".into(),
                }],
            }
        );
        assert!(!text.contains("/path/to/old"), "{text}");
    }

    fn home(path: &str, kind: HomeKind) -> Result<Home, HomeRefused> {
        Ok(Home {
            path: PathBuf::from(path),
            kind,
        })
    }

    #[test]
    fn an_old_home_with_no_new_one_is_used_as_it_is() {
        assert_eq!(
            resolve_home(&defaults("/u"), &only(&["/u/.smithagents"])),
            home("/u/.smithagents", HomeKind::OldNotMoved)
        );
    }

    #[test]
    fn an_old_home_wins_over_a_new_folder_when_it_holds_no_marker() {
        assert_eq!(
            resolve_home(
                &defaults("/u"),
                &only(&["/u/.smithagents", "/u/.helmsmith", "/u/.helmsmith/runtime"])
            ),
            home("/u/.smithagents", HomeKind::OldNotMoved)
        );
    }

    /// `~/.helmsmith` is the TypeScript tools' folder: there with no
    /// `runtime` inside, it changes nothing.
    #[test]
    fn an_existing_helmsmith_folder_with_no_runtime_changes_nothing() {
        assert_eq!(
            resolve_home(
                &defaults("/u"),
                &only(&["/u/.smithagents", "/u/.helmsmith"])
            ),
            home("/u/.smithagents", HomeKind::OldNotMoved)
        );
        assert_eq!(
            resolve_home(&defaults("/u"), &only(&["/u/.helmsmith"])),
            home("/u/.helmsmith/runtime", HomeKind::New)
        );
    }

    #[test]
    fn a_moved_old_home_is_not_used() {
        assert_eq!(
            resolve_home(
                &defaults("/u"),
                &only(&[
                    "/u/.smithagents",
                    "/u/.smithagents/moved-to",
                    "/u/.helmsmith/runtime"
                ])
            ),
            home("/u/.helmsmith/runtime", HomeKind::New)
        );
    }

    /// A staging copy holds its own `moved-from`, naming the old home,
    /// before the switch: it is still never a home.
    #[test]
    fn a_staging_copy_is_never_a_home() {
        let staging = "/u/.helmsmith/runtime.moving-20261218T000000Z";
        assert_eq!(
            resolve_home(
                &defaults("/u"),
                &only(&["/u/.smithagents", "/u/.helmsmith", staging]).with_file(
                    "/u/.helmsmith/runtime.moving-20261218T000000Z/moved-from",
                    &moved_from("/u/.smithagents"),
                )
            ),
            home("/u/.smithagents", HomeKind::OldNotMoved)
        );
    }

    #[test]
    fn with_no_old_home_the_new_one_is_used() {
        assert_eq!(
            resolve_home(&defaults("/u"), &only(&[])),
            home("/u/.helmsmith/runtime", HomeKind::New)
        );
        assert_eq!(
            resolve_home(&defaults("/u"), &only(&["/u/.helmsmith/runtime"])),
            home("/u/.helmsmith/runtime", HomeKind::New)
        );
        // No user home known: the same rule, relative.
        let nobody = HomeInputs {
            user_home: None,
            ..defaults("/u")
        };
        assert_eq!(
            resolve_home(&nobody, &only(&[])),
            home(".helmsmith/runtime", HomeKind::New)
        );
    }

    #[test]
    fn a_given_home_wins_then_the_old_variable() {
        let both = HomeInputs {
            given: Some("/given".into()),
            old_given: Some("/old-given".into()),
            ..defaults("/u")
        };
        let everything = only(&["/u/.smithagents"]);
        assert_eq!(
            resolve_home(&both, &everything),
            home("/given", HomeKind::Given)
        );
        let old = HomeInputs {
            given: None,
            ..both.clone()
        };
        assert_eq!(
            resolve_home(&old, &everything),
            home("/old-given", HomeKind::Given)
        );
        // Given either way, the guard does not refuse it.
        let guarded = HomeInputs {
            no_real_home: true,
            ..old
        };
        assert_eq!(
            resolve_home(&guarded, &everything),
            home("/old-given", HomeKind::Given)
        );
    }

    #[test]
    fn helmsmith_home_is_never_read() {
        let inputs = home_inputs_from(
            &|k| (k == "HELMSMITH_HOME").then(|| "/t".into()),
            Some("/u".into()),
        );
        assert_eq!(inputs.given, None);
        assert_eq!(inputs.old_given, None);
        assert!(!inputs.no_real_home);
    }

    #[test]
    fn the_inputs_are_read_by_name_and_an_empty_value_is_unset() {
        let vars = |k: &str| match k {
            "HELMSMITH_RUNTIME_HOME" => Some("/new".into()),
            "SMITHAGENTS_HOME" => Some("/old".into()),
            "HELMSMITH_NO_REAL_HOME" => Some("1".into()),
            _ => None,
        };
        let inputs = home_inputs_from(&vars, Some("/u".into()));
        assert_eq!(inputs.given, Some("/new".into()));
        assert_eq!(inputs.old_given, Some("/old".into()));
        assert_eq!(inputs.user_home, Some(PathBuf::from("/u")));
        assert!(inputs.no_real_home);
        let empty = home_inputs_from(&|_| Some("".into()), None);
        assert_eq!((empty.given, empty.old_given), (None, None));
        assert!(!empty.no_real_home);
    }

    #[test]
    fn the_guard_refuses_both_defaults() {
        let exists = only(&["/u/.smithagents", "/u/.helmsmith/runtime"]).with_file(
            "/u/.helmsmith/runtime/moved-from",
            &moved_from("/u/.smithagents"),
        );
        let guarded = HomeInputs {
            no_real_home: true,
            ..defaults("/u")
        };
        assert_eq!(resolve_home(&guarded, &exists), Err(HomeRefused));
        let nobody = HomeInputs {
            user_home: None,
            ..guarded.clone()
        };
        assert_eq!(resolve_home(&nobody, &exists), Err(HomeRefused));
        assert_eq!(exists.asked.get(), 0, "no default folder is even looked at");
        let sentence = HomeRefused.to_string();
        assert_eq!(
            sentence,
            "this build may not open the default home; start it with --home or \
             HELMSMITH_RUNTIME_HOME (HELMSMITH_NO_REAL_HOME is set)"
        );
        assert!(sentence.contains(NO_REAL_HOME));
    }

    #[test]
    fn read_lockfile_absent_is_none() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_lockfile(dir.path()).unwrap(), None);
    }

    #[test]
    fn read_lockfile_parses_present_file() {
        let dir = tempfile::tempdir().unwrap();
        let info = DaemonInfo {
            pid: 42,
            port: 7777,
            token: "tok".into(),
            version: "0.1.0".into(),
            tls: None,
        };
        let path = lockfile_path(dir.path());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, serde_json::to_string(&info).unwrap()).unwrap();
        assert_eq!(read_lockfile(dir.path()).unwrap(), Some(info));
        assert_eq!(path, dir.path().join("run").join("daemon.json"));
    }
}
