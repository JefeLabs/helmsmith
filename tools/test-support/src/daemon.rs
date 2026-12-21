//! A temporary Helmsmith home that stops its daemon on drop, the stop
//! itself (which signals only a process that is that home's daemon), and a
//! daemon started on this computer for a test.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use helmsmith_client::{ensure_daemon_with, EnsureError, SpawnOptions};
use helmsmith_protocol::daemon::{read_lockfile, DaemonInfo};
use helmsmith_protocol::plugin::{AGENT_COMMAND_LOOKED_UP, MISE_INSTALL_STARTED};
use helmsmith_protocol::VERSION;

use crate::{daemon_bin, fake_claude, no_agy_or_codex, stand_in_shell};

/// How long a stopped daemon gets to remove its lockfile before SIGKILL. Covers
/// the daemon's 5 s shutdown grace and its terminals' 3 s (2 s for their shells
/// to stop, then 1 s to say so).
const STOP_PATIENCE: Duration = Duration::from_secs(10);
/// How long a daemon that is still starting is waited for: asked again
/// while it starts, and waited for by a home being dropped until it has
/// finished starting. Only an upper bound, for a busy machine.
pub const READY_PATIENCE: Duration = Duration::from_secs(60);

/// A unique temporary Helmsmith home. Dropping it, however the test ends,
/// stops the daemon its lockfile names before the directory is deleted, one
/// that is still starting (it holds the home's instance lock and has not
/// yet written its lockfile) once it has, and then any other daemon of the
/// home still running (`stop_every_daemon_of`), so a failing test never
/// leaves a daemon running; then it fails if that daemon looked an agent
/// program up
/// ([`no_program_looked_up`]), or began to install mise
/// ([`no_mise_installed`]).
pub struct TestHome {
    home: PathBuf,
    tmp: tempfile::TempDir,
    /// [`TestHome::allow_program_lookup`].
    lookup_allowed: AtomicBool,
}

impl TestHome {
    #[expect(
        clippy::new_without_default,
        reason = "each home is a new scratch folder, which a default value would hide"
    )]
    pub fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        Self {
            home,
            tmp,
            lookup_allowed: AtomicBool::new(false),
        }
    }

    /// This home's test means to exercise the look-up of an agent program:
    /// its drop does not check the daemon's log for AGENT_COMMAND_LOOKED_UP.
    /// It still checks the log for MISE_INSTALL_STARTED, which no test may
    /// opt out of ([`no_mise_installed`]).
    pub fn allow_program_lookup(&self) {
        self.lookup_allowed.store(true, Ordering::SeqCst);
    }

    /// The home directory (not created until a daemon starts).
    pub fn path(&self) -> &Path {
        &self.home
    }

    /// Scratch space next to the home, for fixtures such as git repos.
    pub fn scratch(&self) -> &Path {
        self.tmp.path()
    }

    /// The daemon's stdout and stderr, as `ensure_daemon` redirects them.
    pub fn log(&self) -> String {
        std::fs::read_to_string(self.home.join("run").join("daemon.log")).unwrap_or_default()
    }
}

impl Drop for TestHome {
    fn drop(&mut self) {
        stop_daemon(&self.home);
        stop_a_starting_daemon(&self.home);
        stop_every_daemon_of(&self.home);
        if !self.lookup_allowed.load(Ordering::SeqCst) {
            no_program_looked_up(&self.home.join("run").join("daemon.log"));
        }
        no_mise_installed(&self.home.join("run").join("daemon.log"));
    }
}

/// Panics, naming `log`, when the daemon that wrote it looked an agent
/// provider's command up because no flag gave its file: a test's daemon
/// whose plugins are read is started with `--claude-bin`, `--agy-bin` and
/// `--codex-bin`, or it could run this computer's own program. Called once
/// the daemon has stopped; skipped while the thread panics. A log that is
/// not there is clean; one that cannot be read fails too.
pub fn no_program_looked_up(log: &Path) {
    let Some(text) = checked_log(log) else {
        return;
    };
    assert!(
        !text.contains(AGENT_COMMAND_LOOKED_UP),
        "{} says \"{AGENT_COMMAND_LOOKED_UP}\": start this test's daemon with \
         --claude-bin, --agy-bin and --codex-bin",
        log.display()
    );
}

/// Panics, naming `log`, when the daemon that wrote it began to install mise
/// into this computer's user's home (MISE_INSTALL_STARTED). Called once the
/// daemon has stopped, after `no_program_looked_up`, whatever the home opted
/// out of; skipped while the thread panics. A log that is not there is clean;
/// one that cannot be read fails.
pub fn no_mise_installed(log: &Path) {
    let Some(text) = checked_log(log) else {
        return;
    };
    assert!(
        !text.contains(MISE_INSTALL_STARTED),
        "{} says \"{MISE_INSTALL_STARTED}\": a test's daemon began to install mise \
         for this computer's user, which no test may do",
        log.display()
    );
}

/// A daemon's `log` as a drop's check reads it ([`no_program_looked_up`],
/// [`no_mise_installed`]): `None` while the thread panics, when no check is
/// made; empty when the log is not there, which is clean; and a panic
/// naming it when it is there and cannot be read.
fn checked_log(log: &Path) -> Option<String> {
    if std::thread::panicking() {
        return None;
    }
    let text = match fs::read(log) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        read => read.unwrap_or_else(|e| panic!("{} could not be read: {e}", log.display())),
    };
    Some(String::from_utf8_lossy(&text).into_owned())
}

/// When a daemon holds `home`'s instance lock and no lockfile names it yet,
/// it is still starting (a test gave up on it first): waits, up to 60 s,
/// until it writes its lockfile, then stops it, or until it lets the lock go.
pub fn stop_a_starting_daemon(home: &Path) {
    let lock = home.join("run").join("daemon.lock");
    let deadline = Instant::now() + READY_PATIENCE;
    while Instant::now() < deadline && held_by_another(&lock) {
        if matches!(read_lockfile(home), Ok(Some(_))) {
            stop_daemon(home);
            return;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// Stops every daemon still running for `home` once the daemon its
/// lockfile names, and one still starting, are stopped: each process whose
/// command line (`ps -A -ww -o pid=,args=`, which reads and signals nothing)
/// names a daemon program ([`names_a_daemon_program`]) and `--home` with
/// this whole path, asked again
/// ([`runs_the_daemon_of`]) right before it is signalled; SIGTERM, then
/// SIGKILL to one still running after [`STOP_PATIENCE`]. Several starts at
/// once leave one behind: `ensure_daemon` answers as soon as a daemon is
/// ready, while a start that lost may still be asking for the instance lock
/// (a daemon asks again for about 0.2 s before it gives up), and the lock
/// is free the moment the ready daemon is stopped.
fn stop_every_daemon_of(home: &Path) {
    use rustix::process::{kill_process, Pid, Signal};

    let Some(text) = home.to_str() else {
        return;
    };
    // Every start makes the home first: none began where there is none.
    if !home.exists() {
        return;
    }
    let Ok(out) = Command::new("ps")
        .args(["-A", "-ww", "-o", "pid=,args="])
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    else {
        return;
    };
    let named = format!("--home {text}");
    let own = std::process::id();
    let signalled: Vec<(u32, Pid)> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let (pid, args) = line.trim_start().split_once(' ')?;
            let (_, after) = args.split_once(&named)?;
            let whole = after.is_empty() || after.starts_with(' ');
            let pid: u32 = pid.parse().ok()?;
            (whole && names_a_daemon_program(args) && pid != own).then_some(pid)
        })
        .filter(|&pid| runs_the_daemon_of(pid, home))
        .filter_map(|pid| {
            let raw = Pid::from_raw(i32::try_from(pid).ok()?)?;
            kill_process(raw, Signal::TERM).ok().map(|()| (pid, raw))
        })
        .collect();
    for (pid, raw) in signalled {
        if wait_until_ended(pid, STOP_PATIENCE).is_err() && runs_the_daemon_of(pid, home) {
            let _ = kill_process(raw, Signal::KILL);
        }
    }
}

/// Whether another process holds the lock on `path`: a daemon's instance
/// lock. The look takes the lock for a moment when it is free.
fn held_by_another(path: &Path) -> bool {
    let Ok(file) = fs::File::open(path) else {
        return false;
    };
    matches!(file.try_lock(), Err(fs::TryLockError::WouldBlock))
}

/// Stops the daemon named by `home`'s lockfile: SIGTERM, wait for it to remove
/// its lockfile, SIGKILL if it does not. Only a process that is this home's
/// daemon is ever signalled ([`runs_the_daemon_of`]): a lockfile left by a
/// daemon that crashed can name a pid another program has by now, and a
/// test may plant one naming any process.
pub fn stop_daemon(home: &Path) {
    use rustix::process::{kill_process, Pid, Signal};

    let Ok(Some(info)) = read_lockfile(home) else {
        return;
    };
    // A test may plant a lockfile naming this very process.
    if info.pid == std::process::id() || !runs_the_daemon_of(info.pid, home) {
        return;
    }
    let Some(pid) = i32::try_from(info.pid).ok().and_then(Pid::from_raw) else {
        return;
    };
    if kill_process(pid, Signal::TERM).is_err() {
        // Already gone (or a planted pid that never existed).
        return;
    }
    let deadline = Instant::now() + STOP_PATIENCE;
    while Instant::now() < deadline {
        let current = read_lockfile(home).ok().flatten().map(|i| i.pid);
        if current != Some(info.pid) {
            return;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    // Asked again: in 10 s the daemon may have died and its pid gone to
    // another program.
    if runs_the_daemon_of(info.pid, home) {
        let _ = kill_process(pid, Signal::KILL);
    }
}

/// Whether a command line names a daemon program: one of its words is a
/// path whose file name is `helmsmithd`, or `smithagentsd` (a daemon
/// installed before the rename).
pub fn names_a_daemon_program(args: &str) -> bool {
    args.split_whitespace()
        .any(helmsmith_protocol::daemon::is_daemon_program)
}

/// Whether `pid` is a daemon started for `home`: its command line
/// (`ps -p <pid> -o args=`, which reads and signals nothing) names a daemon
/// program ([`names_a_daemon_program`]) and holds the home's path, up to its first character that
/// is not printable ASCII (`ps` may show those otherwise). The path is a
/// test's own scratch folder, which no other process names.
pub fn runs_the_daemon_of(pid: u32, home: &Path) -> bool {
    let Some(home) = home.to_str() else {
        return false;
    };
    let printable: String = home
        .chars()
        .take_while(|c| c.is_ascii_graphic() || *c == ' ')
        .collect();
    let Ok(out) = Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "args="])
        .env("LC_ALL", "C")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
    else {
        return false;
    };
    let args = String::from_utf8_lossy(&out.stdout);
    out.status.success() && names_a_daemon_program(&args) && args.contains(&printable)
}

/// Whether a process with this pid exists, via `kill(pid, 0)` as the client
/// crate checks it. A child of this process that exited but was not reaped yet
/// (tokio reaps the daemons `ensure_daemon` started while the runtime runs)
/// still counts as alive.
pub fn pid_alive(pid: u32) -> bool {
    use rustix::io::Errno;
    use rustix::process::{test_kill_process, Pid};

    let Some(pid) = i32::try_from(pid).ok().and_then(Pid::from_raw) else {
        return false;
    };
    // EPERM means it exists but belongs to someone else.
    !matches!(test_kill_process(pid), Err(Errno::SRCH))
}

/// Waits up to `within` for the process `pid` to have ended, looking every
/// 20 ms: gone, or a zombie (it ended, and waits for its parent, or launchd,
/// or init, to reap it, which for an orphan is a moment later on Linux). A
/// zombie's state is `Z`: on Linux the field after the command's closing
/// parenthesis in `/proc/<pid>/stat`; on macOS, which has no `/proc`, the
/// first letter of `ps -o stat= -p <pid>`. Err: still running then, with
/// what `ps` says of it.
pub fn wait_until_ended(pid: u32, within: Duration) -> Result<(), String> {
    let deadline = Instant::now() + within;
    loop {
        if !pid_alive(pid) || zombie(pid) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            let ps = Command::new("/bin/ps")
                .args(["-o", "pid,ppid,stat,command", "-p", &pid.to_string()])
                .output()
                .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
                .unwrap_or_default();
            return Err(ps);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Whether the process `pid` is a zombie (see [`wait_until_ended`]).
fn zombie(pid: u32) -> bool {
    let state = match fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => stat
            .rsplit_once(')')
            .map(|(_, rest)| rest.trim_start().to_owned())
            .unwrap_or_default(),
        Err(_) => Command::new("/bin/ps")
            .args(["-o", "stat=", "-p", &pid.to_string()])
            .output()
            .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_owned())
            .unwrap_or_default(),
    };
    state.starts_with('Z')
}

/// The lockfile of a daemon started on this computer in `home`, with
/// fake-claude and no agy or Codex ([`no_agy_or_codex`]), asked again while
/// it is still starting, for up to 60 s. The home stops it on drop.
pub async fn local_daemon(home: &TestHome) -> DaemonInfo {
    let options = local_daemon_options(home.path());
    let deadline = Instant::now() + READY_PATIENCE;
    loop {
        match ensure_daemon_with(home.path(), daemon_bin(), VERSION, &options).await {
            Ok(_) => break,
            Err(EnsureError::StartTimeout { .. }) if Instant::now() < deadline => {}
            Err(e) => panic!(
                "ensure_daemon_with failed: {e}; daemon log:\n{}",
                home.log()
            ),
        }
    }
    read_lockfile(home.path())
        .unwrap()
        .expect("the daemon wrote its lockfile")
}

/// How [`local_daemon`] starts the daemon of `home`: fake-claude, no agy or
/// Codex, a stand-in for the person's shell ([`stand_in_shell`]), two minutes
/// idle before it stops, and no key from the shell ([`without_shell_keys`]).
fn local_daemon_options(home: &Path) -> SpawnOptions {
    let mut options = SpawnOptions {
        args: vec![
            "--claude-bin".into(),
            fake_claude().into(),
            "--idle-timeout-secs".into(),
            "120".into(),
            "--terminal-shell".into(),
            stand_in_shell().into(),
        ],
        env: Vec::new(),
    };
    options.args.extend(no_agy_or_codex(home));
    without_shell_keys(&options)
}

/// The keys of the shell that runs the tests that a test's daemon is never
/// given: on a key, agy's key use publishes one more `limits_updated` at the
/// start, and the start's events a test counts would depend on the shell (a
/// test daemon never sees the shell's real keys).
pub const SHELL_KEYS: [&str; 2] = ["GEMINI_API_KEY", "GOOGLE_API_KEY"];

/// `cmd`, a test's own start of the daemon, with [`SHELL_KEYS`] removed from
/// the environment it inherits. A test's own `env` of one, set after this,
/// wins.
pub fn drop_shell_keys(cmd: &mut Command) -> &mut Command {
    for key in SHELL_KEYS {
        cmd.env_remove(key);
    }
    cmd
}

/// `options` with [`SHELL_KEYS`] given empty values first, for a start
/// through `ensure_daemon_with` or a link config, so no key of the shell
/// reaches the daemon. A pair of `options` that names one comes later and
/// wins. `SpawnOptions` can only add a variable, so an empty value stands for
/// none: agy's key use reads an empty `GEMINI_API_KEY` as no key.
pub fn without_shell_keys(options: &SpawnOptions) -> SpawnOptions {
    let mut env: Vec<(OsString, OsString)> = SHELL_KEYS
        .into_iter()
        .map(|name| (name.into(), OsString::new()))
        .collect();
    env.extend(options.env.iter().cloned());
    SpawnOptions {
        args: options.args.clone(),
        env,
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::path::Path;

    use helmsmith_client::SpawnOptions;

    use super::{drop_shell_keys, local_daemon_options, stand_in_shell, without_shell_keys};

    #[test]
    fn a_tests_own_start_drops_the_shells_keys() {
        let mut cmd = std::process::Command::new("/made-up/helmsmithd");
        drop_shell_keys(&mut cmd).env("GOOGLE_API_KEY", "made-up-key");
        let envs: Vec<(String, Option<String>)> = cmd
            .get_envs()
            .map(|(name, value)| {
                (
                    name.to_string_lossy().into_owned(),
                    value.map(|v| v.to_string_lossy().into_owned()),
                )
            })
            .collect();
        assert_eq!(
            envs,
            [
                ("GEMINI_API_KEY".to_owned(), None),
                ("GOOGLE_API_KEY".to_owned(), Some("made-up-key".to_owned())),
            ],
            "both removed; the test's own, set after, wins"
        );
    }

    #[test]
    fn a_local_daemon_gets_no_key_from_the_shell() {
        let options = local_daemon_options(Path::new("/made-up-home"));
        let empty = |name: &str| (OsString::from(name), OsString::new());
        assert_eq!(
            options.env,
            [empty("GEMINI_API_KEY"), empty("GOOGLE_API_KEY")],
            "both keys empty, so none of the shell's reaches the daemon"
        );
        assert!(
            options.args.iter().any(|arg| arg == "--agy-bin"),
            "{:?}",
            options.args
        );
        assert!(
            options
                .args
                .windows(2)
                .any(|two| two[0] == "--terminal-shell" && two[1] == stand_in_shell()),
            "no terminal of a test runs the person's shell"
        );
    }

    #[test]
    fn a_tests_own_key_comes_after_the_empties_and_wins() {
        let given = SpawnOptions {
            args: vec!["--made-up".into()],
            env: vec![("GEMINI_API_KEY".into(), "made-up-key".into())],
        };
        let options = without_shell_keys(&given);
        let names: Vec<&OsString> = options.env.iter().map(|(name, _)| name).collect();
        assert_eq!(
            names,
            ["GEMINI_API_KEY", "GOOGLE_API_KEY", "GEMINI_API_KEY"]
        );
        assert_eq!(options.env[2], given.env[0], "the test's own pair is last");
        assert_eq!(options.args, given.args);
    }
}
