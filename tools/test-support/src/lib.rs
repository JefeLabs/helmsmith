//! Helpers shared by the integration tests of `crates/client` and
//! `crates/clients/desktop/app`: the daemon and `fake-ssh` binaries, a temporary home that
//! stops its daemon on drop, a daemon started on this computer, `fake-ssh`
//! with a fake remote machine in a scratch folder, with or without a daemon
//! put there by hand, a scripted `Remote` whose answers a test queues, git
//! fixtures, and a capture of the logs.
//!
//! Dev-only, and for integration tests (`tests/`) only: a dev-dependency of
//! those two crates, never a dependency of anything built into the app or
//! the daemon, and not published. A unit test inside `crates/client/src`
//! would see a second copy of the client's types. Each crate's
//! `tests/common` re-exports what its tests use from here. The server's
//! integration tests are a third user, of [`daemon_bin`], [`warm`], [`repo_root`],
//! [`no_program_looked_up`], [`no_mise_installed`], [`no_provider_named_in`],
//! [`FakeDocker`], [`FakeBox`] and [`FakeSbx`] alone;
//! the daemon's process tests (`crates/daemons/runtime/tests`) use
//! [`FakeDocker`] and [`repo_root`] too. Tests that run node find it through
//! [`node::node_program`].

mod daemon;
mod docker;
mod fake_box;
mod fake_sbx;
mod logs;
pub mod node;
mod provider_names;
mod remote;

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

pub use daemon::{
    drop_shell_keys, local_daemon, no_mise_installed, no_program_looked_up, pid_alive,
    runs_the_daemon_of, stop_a_starting_daemon, stop_daemon, wait_until_ended, without_shell_keys,
    TestHome, READY_PATIENCE, SHELL_KEYS,
};
pub use docker::{FakeDocker, FakeDockerCall};
pub use fake_box::{FakeBox, FakeBoxCall};
pub use fake_sbx::{FakeSbx, FakeSbxCall};
pub use logs::{log_capture, Captured};
pub use provider_names::{lines_over, lines_over_in, no_provider_named_in};
pub use remote::{
    check_report, https_on, machine_check, not_running, running, scripted_config, Asked,
    FakeRemote, FakeSsh, Forwards, ScriptedRemote,
};

/// The repository's folder: the nearest folder above this crate that holds
/// both `Cargo.lock` and a `Cargo.toml` with `[workspace]`, the Cargo
/// workspace's root. Tests join paths from it, never from their own crate's
/// folder, so a crate that moves deeper breaks none of them.
///
/// # Panics
///
/// If no folder above this crate is a Cargo workspace's root.
pub fn repo_root() -> &'static Path {
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    ROOT.get_or_init(|| {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .skip(1)
            .find(|dir| {
                dir.join("Cargo.lock").is_file()
                    && fs::read_to_string(dir.join("Cargo.toml"))
                        .is_ok_and(|text| text.contains("[workspace]"))
            })
            .map(Path::to_path_buf)
            .unwrap_or_else(|| panic!("no Cargo workspace root above {}", env!("CARGO_PKG_NAME")))
    })
}

/// The Cargo workspace's target folder, where the tests' own builds go.
/// A relative `CARGO_TARGET_DIR` is relative to where cargo ran: the root.
pub(crate) fn target_dir() -> PathBuf {
    let root = repo_root();
    std::env::var_os("CARGO_TARGET_DIR")
        .map(|dir| root.join(dir))
        .unwrap_or_else(|| root.join("target"))
}

/// The variable that names a folder holding the daemon and `fake-ssh`
/// already built, as the affected run sets it for each test executable it
/// starts: [`daemon_bin`] and [`fake_ssh_bin`] then take them from there
/// and run no cargo, so no build replaces a binary another test executable
/// is starting. Unset, as under `cargo test`, they build them as before.
pub const PREBUILT_BINS_VAR: &str = "HELMSMITH_TEST_PREBUILT_BINS";

/// The cargo build [`daemon_bin`] runs at the root when
/// [`PREBUILT_BINS_VAR`] is unset; the affected run runs the same before
/// its tests.
pub const DAEMON_BUILD: [&str; 6] = [
    "build",
    "--quiet",
    "-p",
    "helmsmith-runtime",
    "--bin",
    "helmsmithd",
];

/// The cargo build [`fake_ssh_bin`] runs at the root when
/// [`PREBUILT_BINS_VAR`] is unset; the affected run runs the same before
/// its tests.
pub const FAKE_SSH_BUILD: [&str; 6] = ["build", "--quiet", "-p", "fake-ssh", "--bin", "fake-ssh"];

/// The binary `name` a helper returns. With `prebuilt` (the value of
/// [`PREBUILT_BINS_VAR`]), the file of that name in that folder, and no
/// cargo runs. Without, `cargo` runs `build` at `root`, and the binary is
/// in `target`'s `debug` folder.
///
/// # Panics
///
/// With `prebuilt`, if it is not an absolute path (empty or relative, it
/// would be looked for from each test's own folder), or if the folder holds
/// no such file: the run that set it said it built it, so a build here
/// would hide that. Without, if cargo could not run or failed, or left no
/// such file.
fn helper_bin(
    name: &str,
    prebuilt: Option<&std::ffi::OsStr>,
    cargo: &std::ffi::OsStr,
    build: &[&str],
    root: &Path,
    target: &Path,
) -> PathBuf {
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    if let Some(dir) = prebuilt {
        assert!(
            Path::new(dir).is_absolute(),
            "{PREBUILT_BINS_VAR} is {dir:?}, not an absolute folder: the run that sets it gives \
             an absolute one, so no test of this process may look for {file} elsewhere or \
             build it instead"
        );
        let bin = Path::new(dir).join(&file);
        assert!(
            bin.is_file(),
            "{PREBUILT_BINS_VAR} names {}, which holds no {file}: the run that set it did \
             not build it there, so no test of this process may build it instead",
            Path::new(dir).display()
        );
        return bin;
    }
    let out = Command::new(cargo)
        .args(build)
        .current_dir(root)
        .output()
        .expect("could not run cargo");
    assert!(
        out.status.success(),
        "building {name} failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let bin = target.join("debug").join(&file);
    assert!(bin.is_file(), "no {name} binary at {}", bin.display());
    bin
}

/// The cargo that runs these tests.
fn cargo() -> OsString {
    std::env::var_os("CARGO").unwrap_or_else(|| env!("CARGO").into())
}

/// Builds `helmsmithd` once per test process ([`DAEMON_BUILD`]), or takes
/// it from [`PREBUILT_BINS_VAR`]'s folder, runs it once ([`warm_daemon`]),
/// and returns its path.
///
/// `CARGO_BIN_EXE_*` only exists for binaries of the package under test, and
/// the daemon lives in `helmsmith-runtime`, so the tests build it themselves.
///
/// The daemons the client's and the app's tests start come from this path,
/// so it is where such a test fails first unless
/// `HELMSMITH_NO_MISE_INSTALL` is exactly `1` in the test process
/// ([`mise_install_left_on`]): the daemon inherits it, and without it could
/// install mise into this computer's home. The server's own tests start
/// theirs from `CARGO_BIN_EXE_helmsmithd` (`daemon_process.rs`,
/// `plugin_e2e.rs`), where the presence test of `daemon_process.rs` holds
/// the variable instead.
///
/// It also panics when a `plugins` entry sits beside the binary, built or
/// prebuilt ([`packed_plugins_beside`]).
pub fn daemon_bin() -> &'static Path {
    let switch = std::env::var_os("HELMSMITH_NO_MISE_INSTALL");
    if let Some(refusal) = mise_install_left_on(switch.as_deref()) {
        panic!("{refusal}");
    }
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        let prebuilt = std::env::var_os(PREBUILT_BINS_VAR);
        let bin = helper_bin(
            "helmsmithd",
            prebuilt.as_deref(),
            &cargo(),
            &DAEMON_BUILD,
            repo_root(),
            &target_dir(),
        );
        if let Some(refusal) = packed_plugins_beside(&bin) {
            panic!("{refusal}");
        }
        warm_daemon(&bin);
        bin
    })
}

/// Why no test may start the daemon at `bin`, or `None` when it may: a
/// `plugins` entry beside it. The daemon reads the folder beside its own
/// executable as its built-in plugins, and a bundle pack writes them there
/// by default (`cargo plugins pack`). Each test daemon would then compile
/// them at its start, with an empty compile cache in its new home, often
/// past the start window, and could run the commands they declare (the
/// github plugin's `gh`), which no test may.
///
/// It fails closed: the folder is looked for beside `bin` as given and
/// beside the file `bin` resolves to through links, and an entry (or a
/// folder) that cannot be read is taken as one that is there.
fn packed_plugins_beside(bin: &Path) -> Option<String> {
    let resolved = match fs::canonicalize(bin) {
        Ok(resolved) => resolved,
        Err(e) => {
            return Some(format!(
                "{} cannot be resolved ({e}), so whether packed built-in plugins sit beside \
                 the test daemon cannot be told: no test daemon starts from there",
                bin.display()
            ))
        }
    };
    for bin in [bin, resolved.as_path()] {
        let Some(folder) = bin.parent() else {
            continue;
        };
        let plugins = folder.join("plugins");
        match fs::symlink_metadata(&plugins) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            _ => {
                return Some(format!(
                    "{} sits beside the test daemon, which would load and compile the packed \
                     built-in plugins there and could run their commands (the github plugin's \
                     gh): move that folder out, then run the tests again",
                    plugins.display()
                ))
            }
        }
    }
    None
}

/// Runs the daemon at `bin` once with `--version`, which prints its line
/// and exits before it logs, takes a lock or makes a home, in this test
/// process's own environment. macOS looks at a program the first time it
/// runs, which took seconds while tests ran (up to 4.6 s), against the 5 s
/// `ensure_daemon` gives a daemon's whole start (ten tests of
/// `crates/client/tests/ensure.rs` once failed at once in a full check, each
/// with an empty daemon log, and passed alone). Run here, untimed, that look
/// is over before any test times a start.
fn warm_daemon(bin: &Path) {
    let out = Command::new(bin)
        .arg("--version")
        .stdin(Stdio::null())
        .output()
        .unwrap_or_else(|e| panic!("could not run {}: {e}", bin.display()));
    assert!(
        out.status.success(),
        "{} --version failed: {out:?}",
        bin.display()
    );
}

/// Why no test daemon may start, given `HELMSMITH_NO_MISE_INSTALL`'s value
/// in the test process: `None` when it is exactly `1`, as
/// `.cargo/config.toml`'s `[env]` sets it. cargo keeps a value that is
/// already set, so another one came from the environment cargo was run in,
/// a shell that exported it. Only this switch: the program switch stays the
/// test's own (an ignored test that runs the real `claude` needs it off).
fn mise_install_left_on(value: Option<&std::ffi::OsStr>) -> Option<String> {
    let (why, then) = match value {
        Some(value) if value == "1" => return None,
        Some(value) => (
            format!(
                "is {:?} in this test process, not 1: a shell exported another value, and \
                 cargo keeps a value that is already set over its [env] (.cargo/config.toml)",
                value.to_string_lossy()
            ),
            "unset the variable, then run the tests again",
        ),
        None => (
            "is not set in this test process".to_owned(),
            "run the tests through cargo, which sets it to 1 for every program it runs \
             (.cargo/config.toml)",
        ),
    };
    Some(format!(
        "HELMSMITH_NO_MISE_INSTALL {why}. No test daemon is started, since it could \
         install mise into this computer's home: {then}"
    ))
}

/// Builds `fake-ssh` (`tools/fake-ssh`) once per test process
/// ([`FAKE_SSH_BUILD`]), or takes it from [`PREBUILT_BINS_VAR`]'s folder, and
/// returns its path, as [`daemon_bin`] does for the daemon.
pub fn fake_ssh_bin() -> &'static Path {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        let prebuilt = std::env::var_os(PREBUILT_BINS_VAR);
        helper_bin(
            "fake-ssh",
            prebuilt.as_deref(),
            &cargo(),
            &FAKE_SSH_BUILD,
            repo_root(),
            &target_dir(),
        )
    })
}

/// `crates/daemons/runtime/tests/bin/fake-claude`, the test double for the claude CLI.
pub fn fake_claude() -> PathBuf {
    repo_root().join("crates/daemons/runtime/tests/bin/fake-claude")
}

/// `--agy-bin` and `--codex-bin` at `dir/no-agy` and `dir/no-codex`, which
/// nothing makes: a daemon a test starts then finds neither program and
/// runs neither, not even for its version, when the app lists its plugins.
pub fn no_agy_or_codex(dir: &Path) -> Vec<OsString> {
    vec![
        "--agy-bin".into(),
        dir.join("no-agy").into(),
        "--codex-bin".into(),
        dir.join("no-codex").into(),
    ]
}

/// `crates/daemons/runtime/tests/bin/fake-agy`, the test double for the agy CLI.
pub fn fake_agy() -> PathBuf {
    repo_root().join("crates/daemons/runtime/tests/bin/fake-agy")
}

/// `crates/daemons/runtime/tests/fixtures/<name>`: an agy stream or `/usage` text that
/// fake-agy replays.
pub fn agy_fixture(name: &str) -> PathBuf {
    repo_root()
        .join("crates/daemons/runtime/tests/fixtures")
        .join(name)
}

/// `--codex-bin` at `dir/no-codex`, which nothing makes: a daemon a test
/// starts with a real `--agy-bin` then finds no Codex and runs none, not even
/// for its version.
pub fn no_codex(dir: &Path) -> Vec<OsString> {
    vec!["--codex-bin".into(), dir.join("no-codex").into()]
}

/// A claude stream-json transcript that fake-claude replays.
pub fn claude_fixture() -> PathBuf {
    repo_root().join("crates/daemons/runtime/tests/fixtures/claude_stream_hello.jsonl")
}

/// Writes an executable `sh` script, `body` after the shebang line and a
/// line that ends it at once when `STAND_IN_WARM_UP` is set, and runs it
/// once that way ([`warm`]), so a test that times its start times the start
/// alone. Returns `path`.
pub fn shell_script(path: &Path, body: &str) -> PathBuf {
    fs::write(path, stand_in_text(body))
        .unwrap_or_else(|e| panic!("could not write {}: {e}", path.display()));
    chmod(path, 0o755);
    warm(path);
    path.to_owned()
}

/// The shell a test daemon's terminals run: a stand-in that prints `ready`,
/// then answers each line it reads with `got:<line>`. Written once per test
/// process, so the system's look at a new program ([`warm`]) is paid once.
pub fn stand_in_shell() -> &'static Path {
    static SHELL: OnceLock<(tempfile::TempDir, PathBuf)> = OnceLock::new();
    let (_, shell) = SHELL.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
        let body = "printf 'ready\\n'\n\
                    while IFS= read -r line; do printf 'got:%s\\n' \"$line\"; done";
        let shell = shell_script(&dir.path().join("shell"), body);
        (dir, shell)
    });
    shell
}

/// A script's whole text: `body` after the shebang line and a line that
/// ends it at once when `STAND_IN_WARM_UP` is set ([`warm`]).
pub(crate) fn stand_in_text(body: &str) -> String {
    format!("#!/bin/sh\n[ -z \"$STAND_IN_WARM_UP\" ] || exit 0\n{body}\n")
}

/// Runs the script at `path` once, with `STAND_IN_WARM_UP` added to this
/// test process's environment (whose two switches it keeps), so one
/// [`shell_script`] wrote ends at its first line having done nothing; a
/// copied test double must end there the same way (the server's `fake-gh`
/// does). macOS looks at a program the first time it runs: a script just
/// written took 0.15 s at the median and up to 2.5 s, and up to 4.6 s while
/// tests ran, against a few milliseconds for its second run, and it looks
/// again at a copy, which is a new file. That is near or over the 5 s a
/// daemon's start or a command's check gets, so a program a test wrote or
/// copied is run once here, where nothing is timed. Only this run has the
/// variable: no test process sets it for itself.
///
/// It runs only a stand-in: before anything runs, the file must not be a
/// symbolic link, it must be a `#!` script with a guard line (one holding
/// both `STAND_IN_WARM_UP` and `exit`) in its first five lines, and it must sit
/// under the system's temporary folder or this Cargo workspace's target
/// folder; otherwise it panics and runs nothing. A start that fails with
/// "text file busy" (a writer of the file has not closed it yet) is tried
/// again a few times.
pub fn warm(path: &Path) {
    let roots = [std::env::temp_dir(), target_dir()];
    if let Err(why) = warm_refusal(path, &roots) {
        panic!("warm will not run {}: {why}", path.display());
    }
    let warmed =
        warm_status(path).unwrap_or_else(|e| panic!("could not run {}: {e}", path.display()));
    assert!(warmed.success(), "{}: {warmed:?}", path.display());
}

/// Why `path` may not be run by [`warm`], or `Ok` when it may: not a
/// symbolic link, a script (`#!` first line) with the `STAND_IN_WARM_UP`
/// guard in its first five lines, and under one
/// of `roots` once both are resolved (macOS's `/var` is `/private/var`).
fn warm_refusal(path: &Path, roots: &[PathBuf]) -> Result<(), String> {
    let meta = fs::symlink_metadata(path).map_err(|e| format!("cannot look at it: {e}"))?;
    if meta.file_type().is_symlink() {
        return Err("it is a symbolic link".to_owned());
    }
    let text = fs::read(path).map_err(|e| format!("cannot read it: {e}"))?;
    // A stand-in is a script that opens with `#!` and ends at its guard line
    // within its first lines (`stand_in_text` has it on the second); a
    // binary, or a file that only mentions the word, is not one.
    let head: Vec<&[u8]> = text.split(|&b| b == b'\n').take(5).collect();
    let script = head.first().is_some_and(|line| line.starts_with(b"#!"));
    let guard = b"STAND_IN_WARM_UP";
    let has = |line: &[u8], word: &[u8]| line.windows(word.len()).any(|w| w == word);
    let guarded = head
        .iter()
        .any(|line| has(line, guard) && has(line, b"exit"));
    if !script || !guarded {
        return Err(
            "it is not a script with a STAND_IN_WARM_UP guard in its first lines, so it is not a stand-in"
                .to_owned(),
        );
    }
    let real = fs::canonicalize(path).map_err(|e| format!("cannot resolve it: {e}"))?;
    let under = roots
        .iter()
        .filter_map(|root| fs::canonicalize(root).ok())
        .any(|root| real.starts_with(root));
    if under {
        Ok(())
    } else {
        Err("it is outside the temporary folder and the target folder".to_owned())
    }
}

/// Runs `path` as a warm-up, trying again a few times while the system says
/// the file is busy (ETXTBSY).
fn warm_status(path: &Path) -> std::io::Result<std::process::ExitStatus> {
    retry_busy(|| {
        Command::new(path)
            .env("STAND_IN_WARM_UP", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
    })
}

/// `start`, again up to 5 times (50 ms apart) while it fails with ETXTBSY;
/// any other result, or the sixth ETXTBSY, is returned as it is.
fn retry_busy<T>(mut start: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    let busy = rustix::io::Errno::TXTBSY.raw_os_error();
    let mut tries = 0;
    loop {
        match start() {
            Err(e) if e.raw_os_error() == Some(busy) && tries < 5 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            other => return other,
        }
    }
}

/// Sets the permission bits of `path` to `mode`.
pub fn chmod(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

/// Runs git with a fixed identity and C locale, and no hook (the machine
/// user's global hooks never run on a test's own commits), panicking on
/// failure; returns its trimmed stdout.
pub fn git(cwd: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .current_dir(cwd)
        .env("LC_ALL", "C")
        .env("LANGUAGE", "C")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// Creates a git repo on `main` with one empty commit.
pub fn init_repo(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "-b", "main"]);
    git(dir, &["commit", "--allow-empty", "-m", "init"]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    /// A script that leaves a mark file when it runs for real, and ends at
    /// once under the warm-up variable only when `guarded`.
    fn marking_script(dir: &Path, name: &str, guarded: bool) -> (PathBuf, PathBuf) {
        let (script, mark) = (dir.join(name), dir.join(format!("{name}.mark")));
        let guard = if guarded {
            "[ -z \"$STAND_IN_WARM_UP\" ] || exit 0\n"
        } else {
            ""
        };
        let text = format!("#!/bin/sh\n{guard}: > '{}'\n", mark.display());
        fs::write(&script, text).unwrap();
        chmod(&script, 0o755);
        (script, mark)
    }

    fn refused(path: &Path) -> bool {
        std::panic::catch_unwind(|| warm(path)).is_err()
    }

    #[test]
    fn warm_runs_a_script_made_by_shell_script() {
        let dir = tempfile::tempdir().unwrap();
        let mark = dir.path().join("ran");
        let body = format!(": > '{}'\nexit 7", mark.display());
        let script = shell_script(&dir.path().join("ok"), &body);
        // Run again here, it ends at its guard: exit 0 and no mark, though
        // its body would leave a mark and exit 7.
        warm(&script);
        assert!(!mark.exists(), "the warm-up ran the body");
        let plain = Command::new(&script).status().unwrap();
        assert_eq!(plain.code(), Some(7), "without the variable it runs");
        assert!(mark.exists());
    }

    #[test]
    fn a_busy_start_is_tried_again_a_few_times_then_given_up() {
        let busy = || std::io::Error::from_raw_os_error(rustix::io::Errno::TXTBSY.raw_os_error());
        let mut calls = 0;
        let got = retry_busy(|| {
            calls += 1;
            if calls <= 2 {
                Err(busy())
            } else {
                Ok(calls)
            }
        });
        assert_eq!(got.unwrap(), 3, "two busy starts, then it starts");
        let mut calls = 0;
        let got: std::io::Result<()> = retry_busy(|| {
            calls += 1;
            Err(busy())
        });
        assert!(got.is_err());
        assert_eq!(calls, 6, "the first start and five more");
        let mut calls = 0;
        let got: std::io::Result<()> = retry_busy(|| {
            calls += 1;
            Err(std::io::Error::from(std::io::ErrorKind::NotFound))
        });
        assert!(got.is_err());
        assert_eq!(calls, 1, "another failure is not tried again");
    }

    #[test]
    fn a_file_that_only_mentions_the_guard_or_is_a_binary_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let roots = [dir.path().to_owned()];
        // The word on the sixth line only.
        let late = dir.path().join("late");
        fs::write(&late, "#!/bin/sh\n:\n:\n:\n:\n# STAND_IN_WARM_UP\n").unwrap();
        let why = warm_refusal(&late, &roots).unwrap_err();
        assert!(why.contains("not a stand-in"), "{why}");
        // A comment that holds the word is no guard line.
        let comment = dir.path().join("comment");
        fs::write(&comment, "#!/bin/sh\n# STAND_IN_WARM_UP\n: > mark\n").unwrap();
        assert!(warm_refusal(&comment, &roots).is_err(), "a comment passed");
        // No `#!` line, the word on the first.
        let bare = dir.path().join("bare");
        fs::write(&bare, "STAND_IN_WARM_UP\n").unwrap();
        assert!(warm_refusal(&bare, &roots).is_err());
        // A compiled binary: this test's own, which holds the word and sits
        // under `target/`.
        let exe = std::env::current_exe().unwrap();
        let in_target = [target_dir()];
        assert!(warm_refusal(&exe, &in_target).is_err());
        // The same text with the guard on the second line passes.
        let good = dir.path().join("good");
        fs::write(&good, stand_in_text("exit 1")).unwrap();
        assert_eq!(warm_refusal(&good, &roots), Ok(()));
    }

    #[test]
    fn warm_refuses_a_file_without_the_guard_before_running_it() {
        let dir = tempfile::tempdir().unwrap();
        let (script, mark) = marking_script(dir.path(), "bare", false);
        assert!(refused(&script));
        assert!(!mark.exists(), "the refused file ran");
    }

    #[test]
    fn warm_refuses_a_link_to_a_stand_in_before_running_it() {
        let dir = tempfile::tempdir().unwrap();
        let (script, mark) = marking_script(dir.path(), "real", true);
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&script, &link).unwrap();
        assert!(refused(&link));
        assert!(!mark.exists(), "the refused link ran its target");
        // The same stand-in, not through a link, is run.
        warm(&script);
    }

    #[test]
    fn warm_refuses_a_file_outside_the_temporary_and_target_folders() {
        let (inside, elsewhere) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (script, mark) = marking_script(elsewhere.path(), "far", true);
        let roots = [inside.path().to_owned()];
        let why = warm_refusal(&script, &roots).unwrap_err();
        assert!(why.contains("outside"), "{why}");
        assert!(!mark.exists());
        let roots = [inside.path().to_owned(), elsewhere.path().to_owned()];
        assert_eq!(warm_refusal(&script, &roots), Ok(()));
    }

    /// A stand-in cargo in `dir` that records its arguments and folder in
    /// `cargo-calls`, then makes `target/debug/<last argument>` under `dir`
    /// and exits 0, or exits 1 when `fails`.
    fn stand_in_cargo(dir: &Path, fails: bool) -> PathBuf {
        let calls = dir.join("cargo-calls");
        let body = if fails {
            format!(
                "printf '%s|%s\\n' \"$*\" \"$(pwd -P)\" >> '{}'\necho broken >&2\nexit 1",
                calls.display()
            )
        } else {
            format!(
                "printf '%s|%s\\n' \"$*\" \"$(pwd -P)\" >> '{calls}'\n\
                 for last; do :; done\nmkdir -p '{dir}/target/debug'\n\
                 : > '{dir}/target/debug/'\"$last\"",
                calls = calls.display(),
                dir = dir.display()
            )
        };
        shell_script(&dir.join("cargo"), &body)
    }

    fn calls(dir: &Path) -> Vec<String> {
        fs::read_to_string(dir.join("cargo-calls"))
            .map(|text| text.lines().map(String::from).collect())
            .unwrap_or_default()
    }

    #[test]
    fn a_prebuilt_folder_gives_the_binary_and_runs_no_cargo() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let bins = dir.path().join("bins");
        fs::create_dir_all(&bins).unwrap_or_else(|e| panic!("{e}"));
        fs::write(bins.join("helmsmithd"), "").unwrap_or_else(|e| panic!("{e}"));
        // A cargo that fails: had it run, the helper would have panicked.
        let cargo = stand_in_cargo(dir.path(), true);
        let bin = helper_bin(
            "helmsmithd",
            Some(bins.as_os_str()),
            cargo.as_os_str(),
            &DAEMON_BUILD,
            dir.path(),
            &dir.path().join("target"),
        );
        assert_eq!(bin, bins.join("helmsmithd"));
        assert!(calls(dir.path()).is_empty(), "{:?}", calls(dir.path()));
    }

    #[test]
    fn a_daemon_with_packed_plugins_beside_it_is_refused() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let bin = dir.path().join("helmsmithd");
        fs::write(&bin, "").unwrap_or_else(|e| panic!("{e}"));
        let plugins = dir.path().join("plugins");
        fs::create_dir(&plugins).unwrap_or_else(|e| panic!("{e}"));
        let refusal = packed_plugins_beside(&bin)
            .unwrap_or_else(|| panic!("a daemon beside a plugins folder was taken"));
        assert_eq!(
            refusal,
            format!(
                "{} sits beside the test daemon, which would load and compile the packed \
                 built-in plugins there and could run their commands (the github plugin's \
                 gh): move that folder out, then run the tests again",
                plugins.display()
            )
        );
        // Any entry of that name, not only a folder.
        fs::remove_dir(&plugins).unwrap_or_else(|e| panic!("{e}"));
        fs::write(&plugins, "").unwrap_or_else(|e| panic!("{e}"));
        assert!(packed_plugins_beside(&bin).is_some(), "a plugins file");
    }

    /// A daemon reached through a link is judged where the link leads too:
    /// the folder beside the file it runs.
    #[cfg(unix)]
    #[test]
    fn a_linked_daemon_with_packed_plugins_beside_its_file_is_refused() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let (built, linked) = (dir.path().join("built"), dir.path().join("linked"));
        fs::create_dir(&built).unwrap_or_else(|e| panic!("{e}"));
        fs::create_dir(&linked).unwrap_or_else(|e| panic!("{e}"));
        fs::write(built.join("helmsmithd"), "").unwrap_or_else(|e| panic!("{e}"));
        let bin = linked.join("helmsmithd");
        std::os::unix::fs::symlink(built.join("helmsmithd"), &bin)
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(packed_plugins_beside(&bin), None, "nothing beside either");
        fs::create_dir(built.join("plugins")).unwrap_or_else(|e| panic!("{e}"));
        let refusal = packed_plugins_beside(&bin)
            .unwrap_or_else(|| panic!("a linked daemon beside a plugins folder was taken"));
        assert!(
            refusal.starts_with(&format!(
                "{} sits beside",
                fs::canonicalize(&built)
                    .unwrap_or_else(|e| panic!("{e}"))
                    .join("plugins")
                    .display()
            )),
            "{refusal}"
        );
    }

    /// A daemon whose folder cannot be read is refused: whether packed
    /// plugins sit beside it cannot be told.
    #[cfg(unix)]
    #[test]
    fn a_daemon_in_a_folder_that_cannot_be_read_is_refused() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let closed = dir.path().join("closed");
        fs::create_dir(&closed).unwrap_or_else(|e| panic!("{e}"));
        let bin = closed.join("helmsmithd");
        fs::write(&bin, "").unwrap_or_else(|e| panic!("{e}"));
        let mode = |m| fs::Permissions::from_mode(m);
        fs::set_permissions(&closed, mode(0o000)).unwrap_or_else(|e| panic!("{e}"));
        let refusal = packed_plugins_beside(&bin);
        fs::set_permissions(&closed, mode(0o755)).unwrap_or_else(|e| panic!("{e}"));
        assert!(
            refusal.is_some(),
            "a daemon in a folder that cannot be read was taken"
        );
    }

    #[test]
    fn a_daemon_without_plugins_beside_it_is_taken() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let bin = dir.path().join("helmsmithd");
        fs::write(&bin, "").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(packed_plugins_beside(&bin), None);
    }

    #[test]
    fn a_prebuilt_folder_without_the_binary_panics_and_runs_no_cargo() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let bins = dir.path().join("bins");
        fs::create_dir_all(&bins).unwrap_or_else(|e| panic!("{e}"));
        // This cargo would build it: the helper must not fall back to it.
        let cargo = stand_in_cargo(dir.path(), false);
        let panicked = std::panic::catch_unwind(|| {
            helper_bin(
                "fake-ssh",
                Some(bins.as_os_str()),
                cargo.as_os_str(),
                &FAKE_SSH_BUILD,
                dir.path(),
                &dir.path().join("target"),
            )
        })
        .err()
        .unwrap_or_else(|| panic!("the helper did not panic"));
        let said = panicked
            .downcast_ref::<String>()
            .cloned()
            .unwrap_or_default();
        assert!(
            said.starts_with(&format!(
                "HELMSMITH_TEST_PREBUILT_BINS names {}, which holds no fake-ssh",
                bins.display()
            )),
            "{said}"
        );
        assert!(calls(dir.path()).is_empty(), "{:?}", calls(dir.path()));
    }

    #[test]
    fn without_a_prebuilt_folder_cargo_builds_at_the_root_as_before() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let cargo = stand_in_cargo(dir.path(), false);
        let target = dir.path().join("target");
        let bin = helper_bin(
            "helmsmithd",
            None,
            cargo.as_os_str(),
            &DAEMON_BUILD,
            dir.path(),
            &target,
        );
        assert_eq!(bin, target.join("debug/helmsmithd"));
        let root = fs::canonicalize(dir.path()).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            calls(dir.path()),
            [format!(
                "build --quiet -p helmsmith-runtime --bin helmsmithd|{}",
                root.display()
            )]
        );
        // A cargo that fails is said.
        let failing = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let cargo = stand_in_cargo(failing.path(), true);
        let panicked = std::panic::catch_unwind(|| {
            helper_bin(
                "fake-ssh",
                None,
                cargo.as_os_str(),
                &FAKE_SSH_BUILD,
                failing.path(),
                &failing.path().join("target"),
            )
        })
        .err()
        .unwrap_or_else(|| panic!("the helper did not panic"));
        let said = panicked
            .downcast_ref::<String>()
            .cloned()
            .unwrap_or_default();
        assert_eq!(said, "building fake-ssh failed:\nbroken\n");
        assert_eq!(calls(failing.path()).len(), 1);
    }

    #[test]
    fn an_empty_or_relative_prebuilt_folder_panics_and_runs_no_cargo() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        // This cargo would build it: the helper must not fall back to it.
        let cargo = stand_in_cargo(dir.path(), false);
        for value in ["", "bins", "./bins"] {
            let panicked = std::panic::catch_unwind(|| {
                helper_bin(
                    "fake-ssh",
                    Some(OsStr::new(value)),
                    cargo.as_os_str(),
                    &FAKE_SSH_BUILD,
                    dir.path(),
                    &dir.path().join("target"),
                )
            })
            .err()
            .unwrap_or_else(|| panic!("{value:?} was taken as a folder"));
            let said = panicked
                .downcast_ref::<String>()
                .cloned()
                .unwrap_or_default();
            assert_eq!(
                said,
                format!(
                    "HELMSMITH_TEST_PREBUILT_BINS is {value:?}, not an absolute folder: the \
                     run that sets it gives an absolute one, so no test of this process may \
                     look for fake-ssh elsewhere or build it instead"
                )
            );
        }
        assert!(calls(dir.path()).is_empty(), "{:?}", calls(dir.path()));
    }

    /// Names, in a run of this executable, the helper
    /// [`helper_called_by_a_run_of_this_executable`] calls.
    const HELPER_CHILD_VAR: &str = "HELMSMITH_TEST_SUPPORT_HELPER_CHILD";

    /// What the child prints before the path its helper gave.
    const HELPER_GAVE: &str = "helper gave: ";

    /// Not a test of its own: the body of the runs of this executable that
    /// [`each_helper_reads_the_variable_and_builds_only_its_own_build`]
    /// starts, which name the helper to call in [`HELPER_CHILD_VAR`]. The
    /// helpers keep what they give for the process and read the process's
    /// environment, so only a process of its own can call them with and
    /// without the variable. Without [`HELPER_CHILD_VAR`] it does nothing.
    #[test]
    fn helper_called_by_a_run_of_this_executable() {
        let Some(helper) = std::env::var_os(HELPER_CHILD_VAR) else {
            return;
        };
        let bin = match helper.to_str() {
            Some("helmsmithd") => daemon_bin(),
            Some("fake-ssh") => fake_ssh_bin(),
            other => panic!("no helper named {other:?}"),
        };
        println!("{HELPER_GAVE}{}", bin.display());
    }

    /// A stand-in cargo in `dir` that records its arguments, its folder and
    /// the names (never the values) of its environment in `cargo-calls`,
    /// then makes an executable that exits 0 at
    /// `$CARGO_TARGET_DIR/debug/<last argument>`. The shell's own names and
    /// the one macOS may add are left out.
    fn recording_cargo(dir: &Path) -> PathBuf {
        let body = format!(
            "names=$(awk 'BEGIN {{ for (k in ENVIRON) if (k != \"PWD\" && k != \"SHLVL\" \
             && k != \"_\" && k != \"OLDPWD\" && k != \"__CF_USER_TEXT_ENCODING\") print k }}' \
             | sort | paste -sd, -)\n\
             printf '%s|%s|%s\\n' \"$*\" \"$(pwd -P)\" \"$names\" >> '{calls}'\n\
             for last; do :; done\nmkdir -p \"$CARGO_TARGET_DIR/debug\"\n\
             printf '#!/bin/sh\\nexit 0\\n' > \"$CARGO_TARGET_DIR/debug/$last\"\n\
             chmod 755 \"$CARGO_TARGET_DIR/debug/$last\"",
            calls = dir.join("cargo-calls").display()
        );
        shell_script(&dir.join("cargo"), &body)
    }

    /// Runs [`helper_called_by_a_run_of_this_executable`] in a run of this
    /// executable with only the variables named here, `cargo` as its cargo
    /// and `dir/target` as its target folder, and `prebuilt` in
    /// [`PREBUILT_BINS_VAR`] when given. Returns the path the helper gave.
    fn helper_in_a_child(
        helper: &str,
        dir: &Path,
        cargo: &Path,
        prebuilt: Option<&Path>,
    ) -> PathBuf {
        let exe = std::env::current_exe().unwrap_or_else(|e| panic!("{e}"));
        let mut child = Command::new(exe);
        child
            .args([
                "--exact",
                "tests::helper_called_by_a_run_of_this_executable",
                "--nocapture",
                "--test-threads=1",
            ])
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("CARGO", cargo)
            .env("CARGO_TARGET_DIR", dir.join("target"))
            .env("HELMSMITH_NO_MISE_INSTALL", "1")
            .env(HELPER_CHILD_VAR, helper)
            .stdin(Stdio::null());
        if let Some(folder) = prebuilt {
            child.env(PREBUILT_BINS_VAR, folder);
        }
        let out = child.output().unwrap_or_else(|e| panic!("{e}"));
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success(),
            "the child calling {helper} failed: {:?}\n{stdout}\n{}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
        let gave = stdout
            .split_once(HELPER_GAVE)
            .and_then(|(_, rest)| rest.lines().next())
            .unwrap_or_else(|| panic!("the child said no path:\n{stdout}"));
        PathBuf::from(gave)
    }

    // Each helper as the tests call it, in a process of its own: dropping
    // its read of the variable, or building another call than its constant
    // (other words, another folder, a variable added to or taken from
    // cargo's environment), fails here.
    #[test]
    fn each_helper_reads_the_variable_and_builds_only_its_own_build() {
        let root = fs::canonicalize(repo_root()).unwrap_or_else(|e| panic!("{e}"));
        for (helper, build) in [
            ("helmsmithd", &DAEMON_BUILD[..]),
            ("fake-ssh", &FAKE_SSH_BUILD[..]),
        ] {
            // With the variable: the folder's file, and no cargo.
            let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
            let cargo = recording_cargo(dir.path());
            let bins = dir.path().join("bins");
            fs::create_dir_all(&bins).unwrap_or_else(|e| panic!("{e}"));
            shell_script(&bins.join(helper), "exit 0");
            let gave = helper_in_a_child(helper, dir.path(), &cargo, Some(&bins));
            assert_eq!(gave, bins.join(helper), "{helper}");
            assert!(
                calls(dir.path()).is_empty(),
                "{helper}: {:?}",
                calls(dir.path())
            );
            // Without: its own build at the root, in the environment the
            // test process has, and nothing more.
            let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
            let cargo = recording_cargo(dir.path());
            let gave = helper_in_a_child(helper, dir.path(), &cargo, None);
            assert_eq!(
                gave,
                dir.path().join("target/debug").join(helper),
                "{helper}"
            );
            assert_eq!(
                calls(dir.path()),
                [format!(
                    "{}|{}|CARGO,CARGO_TARGET_DIR,HELMSMITH_NO_MISE_INSTALL,\
                     {HELPER_CHILD_VAR},PATH",
                    build.join(" "),
                    root.display()
                )],
                "{helper}"
            );
        }
    }

    // A function of the variable's value: no variable is set here.
    #[test]
    fn a_test_daemon_starts_only_where_installing_mise_is_taken_away() {
        assert_eq!(mise_install_left_on(Some(OsStr::new("1"))), None);
        for value in ["0", "", "true", " 1", "1 "] {
            let refusal = mise_install_left_on(Some(OsStr::new(value))).expect(value);
            assert!(
                refusal.starts_with(&format!(
                    "HELMSMITH_NO_MISE_INSTALL is {value:?} in this test process, not 1: \
                     a shell exported another value"
                )),
                "{refusal}"
            );
            assert!(
                refusal.ends_with(
                    "No test daemon is started, since it could install mise into this \
                     computer's home: unset the variable, then run the tests again"
                ),
                "{refusal}"
            );
        }
        assert_eq!(
            mise_install_left_on(None).as_deref(),
            Some(
                "HELMSMITH_NO_MISE_INSTALL is not set in this test process. No test daemon \
                 is started, since it could install mise into this computer's home: run the \
                 tests through cargo, which sets it to 1 for every program it runs \
                 (.cargo/config.toml)"
            )
        );
    }
}
