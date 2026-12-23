//! What the app and the code that reaches a daemon on another machine agree
//! on: [`Remote`], what the app does on the daemon's machine, and the values
//! it is given and answers with.
//!
//! A [`Destination`] and a [`RemoteHome`] are checked here, when they are
//! made, so neither can be read as an option of `ssh` or as anything but
//! itself inside the single quotes it travels in.
//!
//! Nothing here runs `ssh`, reads a file or opens a connection. The code
//! that does is the client's `remote` module: parsing an HTTPS listener's
//! address (`config.rs`), reading a [`Bundle`] or finding one
//! ([`BundleRoots`], `bundle.rs`), telling what a [`RemoteError`] says of
//! `ssh`'s line (`error.rs`), and `SshRemote`, which does what [`Remote`]
//! says over `ssh`.

use std::fmt;
use std::net::IpAddr;
use std::path::{Path, PathBuf};

use futures::future::BoxFuture;
use helmsmith_protocol::daemon::{DaemonInfo, DaemonVersion};
use serde::{Deserialize, Serialize};

/// What the app does on the daemon's machine. The link and (in plan 3) the start page take
/// it; tests use a scripted one.
pub trait Remote: Send + Sync + 'static {
    fn config(&self) -> &RemoteConfig;
    fn check(&self) -> BoxFuture<'_, Result<CheckReport, RemoteError>>;
    /// Starts the daemon (always safe); the lockfile of the daemon running now.
    fn start(&self) -> BoxFuture<'_, Result<DaemonInfo, RemoteError>>;
    fn route(&self) -> BoxFuture<'_, Result<Route, RemoteError>>;
    fn forward(&self, remote_port: u16) -> BoxFuture<'_, Result<Forward, RemoteError>>;
    /// Into <home>/bin.new, checked against `expected`'s line (stall 60 s, finish 60 s).
    fn copy<'a>(
        &'a self,
        bundle: &'a Bundle,
        expected: &'a DaemonVersion,
        progress: &'a (dyn Fn(u64) + Send + Sync),
    ) -> BoxFuture<'a, Result<(), RemoteError>>;
    /// Stops the daemon there, puts bin.new in bin's place, starts the daemon as start does
    /// (ACTIVATE_LIMIT, 60 s; its doc names what it can spend: the connection, stop's 17 s, the
    /// moves, the two questions' 7 s, the 10 s wait, the owner's login script).
    ///
    /// No start of the same home may run from before the copy until the activation has ended:
    /// the caller holds its link to that daemon off (see the client's `run_install`). A daemon still
    /// starting has no lockfile yet, so the stop does not see it, and a start between the stop's
    /// last look and the moves launches the old `bin`; the activation then answers Ok with the
    /// old program running.
    fn activate(&self) -> BoxFuture<'_, Result<DaemonInfo, RemoteError>>;
    /// STOP_LIMIT, 35 s (the connection, 15 s for SIGTERM, 2 s after SIGKILL, the looks between
    /// its ticks).
    fn stop(&self) -> BoxFuture<'_, Result<(), RemoteError>>;
    /// LOG_LIMIT, 20 s.
    fn log(&self) -> BoxFuture<'_, Result<DaemonLog, RemoteError>>;
    /// MACHINE_SCRIPT (home, the HTTPS port or empty, the mount table; MACHINE_LIMIT 30 s), then
    /// TOOLS_SCRIPT (the two FINDER_FIXED_DIRS; TOOLS_LIMIT 45 s), then OWN_CONNECTION_SCRIPT on
    /// a connection of its own (OWN_CONNECTION_LIMIT 20 s). Err: the first call's failure (SSH,
    /// NoCheck, BadAnswer), and nothing more is run.
    ///
    /// `connected` is called once, when the first call (MACHINE_SCRIPT) answered and was read,
    /// before the tools' call and the connection of its own. Never called when that call fails.
    fn check_machine<'a>(
        &'a self,
        connected: &'a (dyn Fn() + Send + Sync),
    ) -> BoxFuture<'a, Result<MachineCheck, RemoteError>>;
    /// What the daemon the lockfile `info` names says it is: one health request (5 s) over a path
    /// of its own (the whole question can take about 50 seconds: a route 10 s, then a pinned
    /// connection 5 s with its handshake 10 s, or a port-forward ready within 15 s, and one health
    /// request of 5 s), HTTPS pinned to `info`'s fingerprint where this runtime has HTTPS and the
    /// daemon listens, else an SSH port-forward to its loopback port. Its version and protocol,
    /// whatever they are. Err: it could not be reached, another pid answered, or no version
    /// (`NotAnswering { in_a_row: 1 }`), or SSH's own failure, or `NoLocalRelay` (the relay for
    /// it could not open on this computer). Changes nothing there; nothing of it is kept or
    /// logged.
    fn ask_running<'a>(
        &'a self,
        info: &'a DaemonInfo,
    ) -> BoxFuture<'a, Result<DaemonVersion, RemoteError>>;
}

/// The end of run/daemon.log there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DaemonLog {
    /// At most the last 200 lines of its last 256 KiB, each with every run of 64 or more ASCII
    /// hex digits replaced by "\[hidden\]", then text::line(line, 1000); blank ones dropped.
    pub lines: Vec<String>,
    /// The whole file's size; None when it was not read.
    pub bytes: Option<u64>,
}

/// What the owner types after `ssh`: `user@host`, or a Host of their SSH
/// configuration. 1 to 255 of `A-Z a-z 0-9 . _ @ : % [ ] -`, not starting
/// with `-`. With an `@`, the user (before the last one) and the host (after
/// it) are not empty, and the host does not start with `-` either: an older
/// `ssh` puts it in the owner's `ProxyCommand` as `%h`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Destination(String);

impl Destination {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<Destination> for String {
    fn from(destination: Destination) -> Self {
        destination.0
    }
}

/// The daemon's home on the remote: absolute or starting with `~/` (which
/// the remote expands), at most 1024 characters, no single quote, no
/// backslash, no exclamation mark, no line break (nor a NUL).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct RemoteHome(String);

impl RemoteHome {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<RemoteHome> for String {
    fn from(home: RemoteHome) -> Self {
        home.0
    }
}

/// The characters of a destination, and of an address with `@` too.
pub fn destination_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '@' | ':' | '%' | '[' | ']' | '-')
}

/// What cannot travel inside single quotes: a single quote ends them, a
/// backslash is an escape there for a `fish` login shell, an exclamation
/// mark is a history event there for `csh` and `tcsh` (`'[!0-9]'` is "0:
/// Event not found.", and nothing runs), a line break ends the command line
/// for `csh`, and a NUL cannot be passed in an argument at all. Without
/// these, POSIX shells, `csh`, `tcsh` and `fish` read the same word.
pub const fn unquotable(c: char) -> bool {
    matches!(c, '\'' | '\\' | '!' | '\n' | '\r' | '\0')
}

/// Why a destination, a home or an address was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum InvalidRemote {
    #[error("it is empty")]
    Empty,
    #[error("it has a character that is not allowed there")]
    Characters,
    #[error("it is too long")]
    TooLong,
    #[error("it is not an absolute path, nor one that starts with ~/")]
    NotAbsolute,
}

impl Destination {
    /// # Errors
    ///
    /// Why `text` is not a destination.
    pub fn parse(text: &str) -> Result<Self, InvalidRemote> {
        check_host(text, destination_char, 255)?;
        if let Some((user, host)) = text.rsplit_once('@') {
            if user.is_empty() || host.is_empty() || host.starts_with('-') {
                return Err(InvalidRemote::Characters);
            }
        }
        Ok(Self(text.to_owned()))
    }
}

impl TryFrom<String> for Destination {
    type Error = InvalidRemote;

    fn try_from(text: String) -> Result<Self, InvalidRemote> {
        Self::parse(&text)
    }
}

impl RemoteHome {
    /// # Errors
    ///
    /// Why `text` is not a home.
    pub fn parse(text: &str) -> Result<Self, InvalidRemote> {
        if text.is_empty() {
            return Err(InvalidRemote::Empty);
        }
        if text.chars().any(unquotable) {
            return Err(InvalidRemote::Characters);
        }
        if !(text.starts_with('/') || text.starts_with("~/")) {
            return Err(InvalidRemote::NotAbsolute);
        }
        if text.chars().count() > 1024 {
            return Err(InvalidRemote::TooLong);
        }
        Ok(Self(text.to_owned()))
    }
}

impl TryFrom<String> for RemoteHome {
    type Error = InvalidRemote;

    fn try_from(text: String) -> Result<Self, InvalidRemote> {
        Self::parse(&text)
    }
}

/// 1 to `max` characters, each `allowed`, the first not `-`.
///
/// # Errors
///
/// Why `text` is refused.
pub fn check_host(text: &str, allowed: fn(char) -> bool, max: usize) -> Result<(), InvalidRemote> {
    if text.is_empty() {
        return Err(InvalidRemote::Empty);
    }
    if text.starts_with('-') || !text.chars().all(allowed) {
        return Err(InvalidRemote::Characters);
    }
    // ASCII only, by now: a byte is a character.
    if text.len() > max {
        return Err(InvalidRemote::TooLong);
    }
    Ok(())
}

/// The address the daemon's HTTPS listener binds on the remote. Port 0: the
/// system picks it (for tests; a runtime keeps 1 to 65535).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HttpsListen {
    pub ip: IpAddr,
    pub port: u16,
}

/// Everything the client needs to reach a daemon on another machine. It
/// holds no credential: the token and the fingerprint are read over SSH at
/// each connect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteConfig {
    /// The `ssh` program to run. There is no default here: the app names it.
    pub ssh_program: PathBuf,
    pub destination: Destination,
    /// `-p`; None: SSH decides.
    pub ssh_port: Option<u16>,
    pub home: RemoteHome,
    /// None: always the port-forward; the daemon opens no network port.
    pub https: Option<HttpsListen>,
    /// Where this computer connects for HTTPS; None: `ssh -G`'s hostname.
    pub https_address: Option<String>,
}

/// What is in the daemon home's `bin/helmsmithd` (or, from before the
/// rename, `bin/helmsmithd`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DaemonFound {
    /// Nothing there.
    Missing,
    /// It is there, but it cannot run, or does not say its version as a
    /// daemon of this app does.
    Unusable,
    Found(DaemonVersion),
}

/// What the check found. Its `Debug` shows no token and no fingerprint
/// ([`DaemonInfo`]'s hides both).
#[derive(Debug, Clone, PartialEq)]
pub struct CheckReport {
    /// Rust's names: "linux", "macos" (from `uname -s`), "x86_64", "aarch64" (from `uname -m`).
    pub os: String,
    pub arch: String,
    /// `$HOME` there; None when it is empty.
    pub user_home: Option<String>,
    /// The daemon home, `~/` expanded there.
    pub home: String,
    pub daemon: DaemonFound,
    /// The running daemon's lockfile; only when its pid is alive and runs the daemon's program.
    pub running: Option<DaemonInfo>,
}

/// How the remote is reached, as `ssh -G` resolves the destination.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    Direct {
        host: String,
    },
    /// Through another machine (`proxyjump` or `proxycommand`): `host` may
    /// not be reachable from this computer, and is only named (it is not
    /// checked as an address).
    Proxied {
        host: String,
    },
}

pub trait ForwardCleanup: Send + Sync {
    fn cleanup(self: Box<Self>);
    fn cleanup_in_background(self: Box<Self>);
}

struct AnyForwardGuard(Option<Box<dyn Send + Sync>>);

impl ForwardCleanup for AnyForwardGuard {
    fn cleanup(mut self: Box<Self>) {
        drop(self.0.take());
    }

    fn cleanup_in_background(mut self: Box<Self>) {
        drop(self.0.take());
    }
}

/// A port-forward held open; calling [`Forward::close`] awaits cleanup of the
/// `ssh` process and socket directory, and dropping it cleans up in the background.
pub struct Forward {
    socket: PathBuf,
    guard: Option<Box<dyn ForwardCleanup>>,
}

impl Forward {
    /// A forward whose local end is the Unix-domain socket `socket`, held
    /// open for as long as `guard` lives.
    pub fn new(socket: PathBuf, guard: impl Send + Sync + 'static) -> Self {
        Self {
            socket,
            guard: Some(Box::new(AnyForwardGuard(Some(Box::new(guard))))),
        }
    }

    pub fn from_cleanup(socket: PathBuf, cleanup: impl ForwardCleanup + 'static) -> Self {
        Self {
            socket,
            guard: Some(Box::new(cleanup)),
        }
    }

    /// The local end, for the client's `Upstream::Plain`.
    pub fn socket(&self) -> &Path {
        &self.socket
    }

    /// Close the port-forward cleanly, killing `ssh`, reaping it, and removing
    /// the socket directory before returning.
    pub async fn close(mut self) {
        if let Some(guard) = self.guard.take() {
            let _ = tokio::task::spawn_blocking(move || guard.cleanup()).await;
        }
    }
}

impl Drop for Forward {
    fn drop(&mut self) {
        if let Some(guard) = self.guard.take() {
            guard.cleanup_in_background();
        }
    }
}

/// It names no path: only that it is a forward.
impl fmt::Debug for Forward {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Forward").finish_non_exhaustive()
    }
}

/// The app's own daemon: this machine's kind and the folder its helmsmithd is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnDaemon {
    pub os: String,
    pub arch: String,
    pub folder: PathBuf,
}

/// Where bundles are looked for, in order: the app's own daemon, for a
/// machine of this one's kind, then `<daemons_dir>/<os>-<arch>/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleRoots {
    pub own: Option<OwnDaemon>,
    pub daemons_dir: PathBuf,
}

/// A file or a folder of a bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleFile {
    /// Relative to the bundle's folder: `helmsmithd`, `plugins`, `plugins/...`.
    pub path: PathBuf,
    pub dir: bool,
    /// The file's length; 0 for a folder.
    pub size: u64,
    /// As sent: 0700 for helmsmithd and every folder; a file under
    /// `plugins/` 0700 when it has an execute bit in the bundle, else 0600.
    pub mode: u32,
}

/// What [`Bundle::read`] found in a bundle's folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bundle {
    pub folder: PathBuf,
    /// helmsmithd, then `plugins/` walked in name order, each folder before
    /// what it holds.
    pub files: Vec<BundleFile>,
    /// The files' total length.
    pub size: u64,
}

/// What "Check the machine" found. Nothing in it is a secret but
/// `check.running`'s lockfile, whose Debug hides the token and the
/// fingerprint. Its `Debug` carries no tool's path ([`ToolFound`]), but it
/// does carry that machine's own words as they came: the check's `home`
/// and `user_home` (folders there), its `os` and `arch`, the names of
/// entries of `bin` ([`BinOthers`]), and an error's line: it is for a
/// test's failure, never for a log.
#[derive(Debug, Clone, PartialEq)]
pub struct MachineCheck {
    /// The link's check, as Remote::check answers it: the machine, the daemon there, the one
    /// running.
    pub check: CheckReport,
    pub machine: Machine,
    /// The tools' call; its failure leaves the rest.
    pub tools: Result<Tools, RemoteError>,
    /// A command on a connection of its own (ControlMaster=no, ControlPath=none), as the
    /// port-forward signs in.
    pub own_connection: Result<(), RemoteError>,
}

/// What the machine itself has, as the client's `MACHINE_SCRIPT` read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Machine {
    /// $SHELL there (text::line, 200); None when empty.
    pub login_shell: Option<String>,
    pub tar: bool,
    /// The daemon home exists there.
    pub home_exists: bool,
    /// What `bin` in the daemon home is there (`bin=`); None where it was not read (an answer
    /// without the line, or with another word). Only [`BinFolder::NotOurs`] stops a copy.
    pub bin: Option<BinFolder>,
    /// `test -w` of the home, or of the nearest folder above it that exists; None: none was
    /// found.
    pub writable: Option<bool>,
    /// Free bytes where the home is or would be (df -Pk); None when not read.
    pub free_bytes: Option<u64>,
    /// The machine has a usable `timeout` (Task 4's test). Without one, logind and the user
    /// manager are not asked (the three readings below are None), and the start launches the
    /// daemon inside the session.
    pub usable_timeout: bool,
    /// logind's KillUserProcesses (b true / b false); None where it cannot be read or is not
    /// asked. logind's KillExcludeUsers (root by default) and KillOnlyUsers also decide, and are
    /// not read, so this reading errs towards "ends them".
    pub ends_processes_at_logout: Option<bool>,
    /// This user's Linger (`lingers!`); None where it cannot be read or is not asked.
    pub lingers: Option<bool>,
    /// The user's own service manager answers (busctl --user, the systemd Manager's Version);
    /// asked only when the user lingers (and logind answered both of its questions), else None.
    pub user_manager: Option<bool>,
    /// Something listens on the daemon's HTTPS port (/proc/net/tcp and tcp6, state 0A); None
    /// where it cannot be read, or the runtime has no HTTPS.
    pub port_listening: Option<bool>,
    /// What `bin` holds that is not Helmsmith's own, read when `bin` is a real folder there
    /// that is not a link, can be listed and is not Helmsmith's own (`BinFolder::NotOurs`);
    /// None otherwise, or when the answer had no such lines.
    pub bin_others: Option<BinOthers>,
    /// Whether what is mounted in the daemon's folder there can be told at all (`mounts=`): by
    /// its mount table, else `df`, else `stat`. False only for `mounts=unknown`: a copy would
    /// then be refused, so the run stops before it (`RemoteError::CannotTellMounts`). An answer
    /// without the line (an older script's) reads as true.
    pub mounts_known: bool,
}

impl Machine {
    /// What a `bin` that is not Helmsmith's own stops a copy with: `StrayInBin` when it holds the
    /// daemon's program (decision 95: the owner removes the others there), else `ForeignBin`;
    /// None for any other `bin`.
    pub fn bin_refusal(&self) -> Option<RemoteError> {
        if self.bin != Some(BinFolder::NotOurs) {
            return None;
        }
        Some(match &self.bin_others {
            Some(others) if others.has_daemon => RemoteError::StrayInBin {
                names: others.names.clone(),
                count: others.count,
            },
            _ => RemoteError::ForeignBin,
        })
    }
}

/// The entries of a `bin` there that are not Helmsmith's own (`bin_daemon=`, `bin_others=` and
/// `bin_other=`). Its `Debug` carries the other machine's names: it is for a test's failure,
/// never for a log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BinOthers {
    /// `bin/helmsmithd` is a plain file there, not a link.
    pub has_daemon: bool,
    /// Up to five entries that are not Helmsmith's own, in the order the shell listed them,
    /// each `text::line(name, 64)`, those with nothing left dropped: the other machine's words,
    /// shown in a sentence only and never logged.
    pub names: Vec<String>,
    /// How many such entries there are in all (digits alone; else the names' count), never
    /// fewer than the names.
    pub count: u64,
}

/// What `bin` in the daemon home is, as the client's `MACHINE_SCRIPT` read it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinFolder {
    /// Nothing is there (`bin=none`).
    Absent,
    /// A folder that is Helmsmith's own (`bin=ours`): a real folder, not a link, that could be
    /// listed and is empty or holds, hidden entries included, nothing but the daemon's program as
    /// a plain file that is not a link and the plugins' folder as a folder that is not a link,
    /// with nothing mounted at it or anywhere below it, as the first of these that can tell says:
    /// the mount table there, else `df -P` of it and of each folder in it (the file system and
    /// the mount point), else `stat`'s device numbers. The kind counts, not only the name: a
    /// folder or a link named as the program, a file or a link named as the plugins' folder, is
    /// not. An install may replace it.
    Ours,
    /// Anything else (`bin=other`): a folder that holds other files (the `bin` of `~/.local` or
    /// `/usr/local`), a hidden one included, or an entry of another kind than its name says, a
    /// folder with something mounted at it or below it (another file system, or a folder of the
    /// same one bound there), or one where nothing can tell, a folder that cannot be listed or
    /// whose `ls -A` lists another number of entries than the shell saw, a link, a file. No copy
    /// or activation touches it: an upgrade would remove what is mounted there with `bin.old`.
    /// A mount, and a listing that does not agree, name nothing (`ForeignBin`, whose sentence
    /// says to choose another folder: removing a mount point's contents is the harm this
    /// prevents).
    NotOurs,
}

/// A program the tools' check looks for there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Git,
    Mise,
    ClaudeCode,
    Agy,
    Codex,
}

impl Tool {
    /// Every tool, in the order the check asks for them and a line names
    /// them.
    pub const ALL: [Tool; 5] = [
        Tool::Git,
        Tool::Mise,
        Tool::ClaudeCode,
        Tool::Agy,
        Tool::Codex,
    ];
    /// The agent programs: Claude Code, agy and Codex.
    pub const AGENT_PROGRAMS: [Tool; 3] = [Tool::ClaudeCode, Tool::Agy, Tool::Codex];

    /// The command's name, as the check looks it up: "git", "mise",
    /// "claude", "agy", "codex".
    pub fn command(self) -> &'static str {
        match self {
            Tool::Git => "git",
            Tool::Mise => "mise",
            Tool::ClaudeCode => "claude",
            Tool::Agy => "agy",
            Tool::Codex => "codex",
        }
    }

    /// Its name as shown: "git", "mise", "Claude Code", "agy", "Codex".
    pub fn shown(self) -> &'static str {
        match self {
            Tool::Git => "git",
            Tool::Mise => "mise",
            Tool::ClaudeCode => "Claude Code",
            Tool::Agy => "agy",
            Tool::Codex => "Codex",
        }
    }
}

/// A tool found there. Its `Debug` leaves out `path` (as `SshOutput`'s leaves out stdout), so
/// anything that prints a MachineCheck's Debug carries no tool's path; it does carry the check's
/// folders (see [`MachineCheck`]).
#[derive(Clone, PartialEq, Eq)]
pub struct ToolFound {
    /// Where command -v found it under the login shell's PATH (text::line, 1024): never shown or
    /// logged here.
    pub path: String,
    /// The first line its --version printed (text::line, 200), when that bounded call exited 0
    /// (decision 13: 5 s by `timeout -k 1 5`, else the `perl` watch of its process group, else
    /// the call's own limit); None: nothing, a failure, or one ended by its limit.
    pub version_line: Option<String>,
}

impl ToolFound {
    /// The first word of the line that starts with a digit and holds a ".", without a trailing
    /// ")" or ","; else the whole line: "2.1.332 (Claude Code)" is "2.1.332", "git version 2.43.0"
    /// "2.43.0", "codex-cli 0.151.0" "0.151.0".
    pub fn version(&self) -> Option<&str> {
        let line = self.version_line.as_deref()?;
        let word = line
            .split_whitespace()
            .find(|word| word.starts_with(|c: char| c.is_ascii_digit()) && word.contains('.'));
        Some(word.map_or(line, |word| word.trim_end_matches([')', ','])))
    }
}

impl fmt::Debug for ToolFound {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ToolFound")
            .field("version_line", &self.version_line)
            .finish_non_exhaustive()
    }
}

/// The tools found there, one of each [`Tool`] at most.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tools {
    git: Option<ToolFound>,
    mise: Option<ToolFound>,
    claude_code: Option<ToolFound>,
    agy: Option<ToolFound>,
    codex: Option<ToolFound>,
}

impl Tools {
    pub fn get(&self, tool: Tool) -> Option<&ToolFound> {
        match tool {
            Tool::Git => self.git.as_ref(),
            Tool::Mise => self.mise.as_ref(),
            Tool::ClaudeCode => self.claude_code.as_ref(),
            Tool::Agy => self.agy.as_ref(),
            Tool::Codex => self.codex.as_ref(),
        }
    }

    /// These tools, with `tool` found as `found`.
    pub fn with(mut self, tool: Tool, found: ToolFound) -> Tools {
        let slot = match tool {
            Tool::Git => &mut self.git,
            Tool::Mise => &mut self.mise,
            Tool::ClaudeCode => &mut self.claude_code,
            Tool::Agy => &mut self.agy,
            Tool::Codex => &mut self.codex,
        };
        *slot = Some(found);
        self
    }
}

/// Why reaching a remote daemon failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RemoteError {
    /// The `ssh` program could not be started.
    #[error("the ssh program could not be started")]
    SshMissing,
    /// `ssh` exited 255 (it could not connect, or the remote's shell could
    /// not run the command), or was ended by a signal: the last line it
    /// printed on stderr, cleaned and bounded (see the client's `Ssh::run`).
    #[error("ssh failed: {last_line}")]
    SshFailed { last_line: String },
    /// No answer within the call's limit; the call was killed.
    #[error("ssh did not answer in time")]
    SshTimedOut,
    /// The machine answered, but not with the check's marker: it has no
    /// POSIX sh to run it.
    #[error("the check could not run on that machine")]
    NoCheck,
    /// No daemon in the home there.
    #[error("the daemon is not installed there")]
    NotInstalled,
    /// A daemon is there, but it cannot run or say its version.
    #[error("the daemon there cannot be used")]
    Unusable,
    /// This app's daemon is there and not running, and the connect was told
    /// not to start it.
    #[error("the daemon there is not running")]
    NotRunning,
    #[error("the daemon there is older ({} protocol {})", .running.version, .running.protocol)]
    Older {
        running: DaemonVersion,
        needed: DaemonVersion,
    },
    #[error("the daemon there is newer ({} protocol {})", .running.version, .running.protocol)]
    Newer {
        running: DaemonVersion,
        needed: DaemonVersion,
    },
    /// No daemon started: the exit code of what ended, and the log's last
    /// lines (cleaned and bounded). What ended is the daemon, before it
    /// wrote its lockfile, or the command that could not prepare its folder
    /// (its own message is then the last line). `exit` is None only when no
    /// lockfile came within the start's 10 s and the daemon had not ended:
    /// one still starting, which a later start finds.
    #[error("the daemon did not start")]
    DidNotStart { exit: Option<i32>, log: Vec<String> },
    /// The daemon exited 4: its HTTPS port is taken there.
    #[error("port {port} is already in use there")]
    PortInUse { port: u16 },
    /// Health failed on both paths, this many times in a row.
    #[error("the daemon is not answering ({in_a_row} in a row)")]
    NotAnswering { in_a_row: u32 },
    /// The port-forward's `ssh` ended, or was not ready in time: the last
    /// line it printed, as for [`RemoteError::SshFailed`].
    #[error("the SSH port-forward failed: {last_line}")]
    ForwardFailed { last_line: String },
    /// An answer that does not read as the contract says (a lock line that
    /// is not JSON). The text says what was wrong, never what was answered:
    /// an answer can hold the token.
    #[error("the answer could not be read: {0}")]
    BadAnswer(String),
    /// The daemon's bundle could not be copied there, or put in the daemon's
    /// place: the last line of what failed (a command there, `ssh`, or what
    /// was sent), cleaned and bounded as `ssh`'s last line is. It can name a
    /// folder of either machine, so the `Display` leaves it out.
    #[error("the daemon could not be copied there")]
    CopyFailed { last_line: String },
    /// The daemon copied from the bundle in `folder` (on this computer)
    /// printed `got` for its `--version` there, cleaned and bounded (None
    /// when it printed nothing: not a program that machine can run), not
    /// this app's `needed`. The copy was removed there.
    #[error("the daemon copied there is not the one this app needs")]
    WrongBundle {
        folder: std::path::PathBuf,
        got: Option<String>,
        needed: DaemonVersion,
    },
    /// The daemon there was still running 2 s after its SIGKILL.
    #[error("the daemon there did not stop")]
    DidNotStop,
    /// The machine has no `tar` to unpack the daemon's bundle with.
    #[error("tar is not installed there")]
    NoTar,
    /// No bundle on this computer for the kind of machine `os` and `arch`
    /// name (the other machine's own words, as the check read them: shown
    /// only bounded and cleaned). `folder`: where a bundle would go; None
    /// when the kind's names cannot name a folder.
    #[error("there is no daemon on this computer for that kind of machine")]
    NoBundle {
        os: String,
        arch: String,
        folder: Option<std::path::PathBuf>,
    },
    /// The bundle in `path` (on this computer) cannot be copied: `reason`
    /// is `<the file, relative to it>: <what is wrong>`, each part cleaned
    /// and bounded as `ssh`'s last line is.
    #[error("the daemon's bundle on this computer cannot be copied")]
    BadBundle {
        path: std::path::PathBuf,
        reason: String,
    },
    /// The daemon's folder there, or the folder it would be made in, cannot
    /// be written.
    #[error("the daemon's folder there cannot be written")]
    NotWritable,
    /// Less free there, in bytes, than the bundle and 100 MB.
    #[error("not enough free space there ({free} bytes free, {needed} needed)")]
    NoRoom { free: u64, needed: u64 },
    /// The daemon's folder there has a `bin` that is not Helmsmith's own
    /// ([`BinFolder::NotOurs`]: a folder holding other files, a
    /// link, a file, a folder with something mounted at it or below it),
    /// which a copy and an activation would replace: no install goes there.
    /// A real folder that could be listed, has nothing mounted in it and
    /// holds the daemon's program as a plain file is
    /// [`RemoteError::StrayInBin`] instead ([`Machine::bin_refusal`]).
    #[error("the daemon's folder there has a bin folder that is not Helmsmith's own")]
    ForeignBin,
    /// The daemon's own `bin` there also holds entries that are not Helmsmith's own: `names` (up to
    /// five, cleaned and cut) of `count` in all. Nothing is removed for the owner (decision 95). Not
    /// retried; the `Display` names none of them.
    #[error("the daemon's bin folder there holds entries that are not Helmsmith's own")]
    StrayInBin { names: Vec<String>, count: u64 },
    /// What is mounted in the daemon's folder there cannot be told: neither its mount table,
    /// nor `df`, nor `stat` there can say it (the machine check's `mounts=unknown`, read as
    /// [`Machine::mounts_known`]). The copy and the activation would then read every
    /// folder they meet there as not Helmsmith's own, so no copy is sent. Not retried; the
    /// `Display` names no folder.
    #[error("what is mounted in the daemon's folder there cannot be told")]
    CannotTellMounts,
    /// An install found a daemon running whose program file there is missing or cannot be used:
    /// an install stops no daemon. Not retried.
    #[error("a daemon runs there whose program is missing or cannot be used")]
    RunsWithoutProgram,
    /// A daemon runs there and did not answer what it is, and the run would have stopped it. Not
    /// retried.
    #[error("the daemon there did not answer")]
    DidNotAnswer,
    /// The relay that carries a question to the daemon there could not be opened on this
    /// computer (its loopback listener): nothing was asked there. Not retried; the `Display`
    /// names no port and no path.
    #[error("the relay on this computer could not be opened")]
    NoLocalRelay,
    /// A daemon runs there, and the owner's question said that nothing ran there
    /// ([`Asked::nothing_runs`]): the run ended at the check, before that daemon was
    /// asked anything and before anything was copied or stopped. Not retried.
    #[error("a daemon runs there")]
    RunsThere,
    /// Another remote daemon lifecycle operation (`start`, `copy`, `activate`, `stop`)
    /// is already holding the remote control lock for this daemon home. Not retried
    /// automatically by the link.
    #[error("another remote daemon operation is already in progress")]
    OperationInProgress,
}

/// What a run does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallKind {
    /// Puts this app's daemon there where none is, or one that cannot be
    /// used, and starts it; stops at an older one (the owner goes through
    /// [`InstallKind::Upgrade`], which asks first).
    Install,
    /// As [`InstallKind::Install`], and replaces an older daemon too.
    Upgrade,
    /// Copies this app's daemon there whatever is there, but a newer one.
    Reinstall,
    /// Stops this app's daemon there and starts it again; copies nothing.
    Restart,
}

/// What a run does with a daemon that runs there and did not answer its question, when the
/// run would stop it (B3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unanswered {
    /// It ends at the check with `DidNotAnswer`: the owner is asked again first.
    Refuse,
    /// It goes on: the owner said yes to a question that said it did not answer.
    Proceed,
}

/// What the owner was asked before this run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Asked {
    /// What the run does with a daemon that runs there and does not answer.
    pub unanswered: Unanswered,
    /// The question said that nothing runs there, so nothing would be
    /// stopped: a daemon found running there ends the run at the check
    /// with `RunsThere`.
    pub nothing_runs: bool,
}

/// The client's steps; the app adds "Connect" and "Add the repository".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Ssh,
    Check,
    Copy,
    Start,
}

impl InstallKind {
    /// Its steps, in order: a restart has no copy.
    pub fn steps(self) -> &'static [Step] {
        match self {
            InstallKind::Restart => &[Step::Ssh, Step::Check, Step::Start],
            InstallKind::Install | InstallKind::Upgrade | InstallKind::Reinstall => {
                &[Step::Ssh, Step::Check, Step::Copy, Step::Start]
            }
        }
    }
}

/// Why the relay carries to an SSH port-forward rather than to HTTPS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ForwardReason {
    /// The runtime always uses the forward. `still_listens` is the HTTPS
    /// port the running daemon's lockfile names, when it was started with
    /// `--listen` (with HTTPS chosen then): the choice takes effect at its
    /// next start, and until then it listens there. A number read over SSH,
    /// nothing else of the lockfile.
    Always { still_listens: Option<u16> },
    /// The running daemon was started without `--listen`.
    NoHttps,
    /// The machine is reached through another one (`ssh -G` names a
    /// `proxyjump` or a `proxycommand`): `host` may not be reachable from
    /// this computer.
    Proxied { host: String },
    /// The HTTPS port cannot be reached: refused, unreachable, closed before
    /// its handshake ended (a daemon's listener that is full closes one at
    /// accept), or silent through it.
    Unreachable { host: String, port: u16 },
    /// The HTTPS port is answered by something other than this runtime's
    /// daemon: another certificate, or no TLS 1.3.
    Impostor { host: String, port: u16 },
}

impl ForwardReason {
    /// What a log says of it: "always", "no HTTPS", "proxied", "unreachable", "impostor".
    /// Never its host, which names a machine.
    pub fn logged(&self) -> &'static str {
        match self {
            Self::Always { .. } => "always",
            Self::NoHttps => "no HTTPS",
            Self::Proxied { .. } => "proxied",
            Self::Unreachable { .. } => "unreachable",
            Self::Impostor { .. } => "impostor",
        }
    }
}
