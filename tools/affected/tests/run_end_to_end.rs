//! The `affected` binary, run end to end on a scratch git repository with
//! two tiny crates, `shop-model` and `shop-app` on it, and a stand-in
//! `cargo` first on the scratch `PATH` that records its arguments, answers
//! `cargo metadata`, and answers the one build with the JSON lines of
//! stand-in test executables (scripts this file writes, which record that
//! they ran, where, and with what, and when each started and ended, and
//! print on both streams). Never the real Cargo workspace, never
//! the real cargo. Every process starts from a cleared environment with
//! only the variables it needs; git is the real one, reading no system or
//! user config.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use helmsmith_test_support::shell_script;

/// The scratch folder's pieces every process is started with.
struct Scratch {
    /// The stand-in's folder, then git's, then the system's.
    path: OsString,
    home: PathBuf,
    /// An empty file, given as git's user config.
    git_config: PathBuf,
}

impl Scratch {
    /// `program` with a cleared environment and only what it needs.
    fn command(&self, program: impl AsRef<OsStr>, cwd: &Path) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(cwd)
            .env_clear()
            .env("PATH", &self.path)
            .env("HOME", &self.home)
            .env("LC_ALL", "C")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", &self.git_config);
        command
    }

    fn git(&self, cwd: &Path, args: &[&str]) -> String {
        let out = self
            .command("git", cwd)
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .output()
            .unwrap_or_else(|e| panic!("git {args:?}: {e}"));
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }
}

fn write(path: &Path, text: &str) {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).unwrap_or_else(|e| panic!("making {}: {e}", dir.display()));
    }
    std::fs::write(path, text).unwrap_or_else(|e| panic!("writing {}: {e}", path.display()));
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("reading {}: {e}", path.display()))
}

/// The folder of the `git` this test process finds on its own `PATH`.
fn git_folder() -> PathBuf {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .find(|dir| dir.join("git").is_file())
        .unwrap_or_else(|| panic!("no git on this test's PATH"))
}

/// `cargo metadata --no-deps`'s answer for the scratch repository at `root`.
fn metadata(root: &Path) -> String {
    let root = root.display();
    let package = |name: &str, deps: &str| {
        format!(
            r#"{{"name": "{name}", "manifest_path": "{root}/crates/{name}/Cargo.toml", "features": {{}}, "dependencies": [{deps}]}}"#
        )
    };
    let on_model = format!(
        r#"{{"name": "shop-model", "rename": null, "kind": null, "features": [], "uses_default_features": true, "path": "{root}/crates/shop-model"}}"#
    );
    format!(
        r#"{{"workspace_root": "{root}", "packages": [{}, {}]}}"#,
        package("shop-model", ""),
        package("shop-app", &on_model)
    )
}

fn manifest(name: &str) -> String {
    format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n")
}

/// The scratch repository at two commits, the stand-in cargo and a
/// baselines file.
struct Shop {
    /// Holds the scratch folder until the test ends.
    tmp: tempfile::TempDir,
    scratch: Scratch,
    repo: PathBuf,
    /// The first commit.
    base: String,
    /// The stand-in's record of its calls, one line each.
    calls: PathBuf,
    /// The stand-in test executables' record of their runs, one line each.
    runs: PathBuf,
    /// Their record of each start and end, in order: `start <name>`,
    /// `end <name>`, and `alone <name>` when one waited for another in vain.
    events: PathBuf,
    baselines: PathBuf,
}

impl Shop {
    /// At the base, `crates/shop-model` holds a crate named `model_at_base`;
    /// at HEAD it is named `shop-model` and `shop-app` changed. The stand-in
    /// cargo exits 0 and prints no warning; `shop-app`'s integration test
    /// `flow` exits `test_exit`, every other test executable 0.
    fn new(model_at_base: &str, test_exit: u8, baselines: &str) -> Self {
        Self::configured(model_at_base, test_exit, baselines, "")
    }

    /// As [`Shop::new`], with `config` added to the check's config at the
    /// base: a change to it after the base would ask for the full check.
    fn configured(model_at_base: &str, test_exit: u8, baselines: &str, config: &str) -> Self {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch folder: {e}"));
        let bin = tmp.path().join("bin");
        let home = tmp.path().join("home");
        for dir in [&bin, &home] {
            std::fs::create_dir_all(dir)
                .unwrap_or_else(|e| panic!("making {}: {e}", dir.display()));
        }
        let git_config = tmp.path().join("gitconfig");
        write(&git_config, "");
        let folders = [bin.clone(), git_folder(), "/usr/bin".into(), "/bin".into()];
        let scratch = Scratch {
            path: std::env::join_paths(folders).unwrap_or_else(|e| panic!("PATH: {e}")),
            home,
            git_config,
        };

        let repo = tmp.path().join("shop");
        std::fs::create_dir_all(&repo).unwrap_or_else(|e| panic!("making the repository: {e}"));
        scratch.git(&repo, &["init", "-q", "-b", "main"]);
        write(
            &repo.join("Cargo.toml"),
            "[workspace]\nmembers = [\"crates/shop-app\", \"crates/shop-model\"]\n",
        );
        for (dir, name) in [("shop-model", model_at_base), ("shop-app", "shop-app")] {
            write(
                &repo.join(format!("crates/{dir}/Cargo.toml")),
                &manifest(name),
            );
            write(
                &repo.join(format!("crates/{dir}/src/lib.rs")),
                "//! A crate.\n",
            );
        }
        // cargo gives every program it runs this file's `[env]`.
        write(
            &repo.join(".cargo/config.toml"),
            "[env]\nSMITHAGENTS_NO_PROGRAM_LOOKUP = \"1\"\n",
        );
        write(
            &repo.join("tools/affected/affected.toml"),
            &format!(
                "[[always]]\npackage = \"shop-model\"\ntest = \"vocabulary\"\nfilters = [\"no_old_words\"]\n{config}"
            ),
        );
        scratch.git(&repo, &["add", "-A"]);
        scratch.git(&repo, &["commit", "-q", "-m", "the shop"]);
        let base = scratch.git(&repo, &["rev-parse", "HEAD"]);
        write(
            &repo.join("crates/shop-model/Cargo.toml"),
            &manifest("shop-model"),
        );
        write(
            &repo.join("crates/shop-app/src/lib.rs"),
            "//! A crate, changed.\n",
        );
        scratch.git(&repo, &["commit", "-q", "-am", "one change in shop-app"]);

        let (runs, events, build_answer) = stand_in_tests(tmp.path(), &repo, test_exit);

        // The stand-in cargo: it records each call, answers `metadata`,
        // answers the one build with the executables' lines, and makes a
        // `build`'s binary (its last argument) in `target/debug`.
        let calls = tmp.path().join("cargo-calls.txt");
        let answer = tmp.path().join("metadata.json");
        write(&answer, &metadata(&repo));
        shell_script(
            &bin.join("cargo"),
            &format!(
                "printf '%s\\n' \"$*\" >> '{}'\n[ \"$1\" = metadata ] && cat '{}'\n\
                 case \"$*\" in *--no-run*) [ -e '{}' ] && exit 101; cat '{}' ;; esac\n\
                 if [ \"$1\" = build ] && [ ! -e '{}' ]; then for last; do :; done; mkdir -p target/debug; \
                 printf 'built %s\\n' \"$last\" > \"target/debug/$last\"; fi\nexit 0",
                calls.display(),
                answer.display(),
                tmp.path().join("build-fails").display(),
                build_answer.display(),
                tmp.path().join("builds-make-nothing").display()
            ),
        );
        let baselines_file = tmp.path().join("baselines.toml");
        write(&baselines_file, baselines);
        Self {
            tmp,
            scratch,
            repo,
            base,
            calls,
            runs,
            events,
            baselines: baselines_file,
        }
    }

    /// From now on, each stand-in test executable waits, after its first
    /// lines, until two have started (for at most 20 s; then it records
    /// `alone <name>`): two run side by side, or the run says so.
    fn rendezvous(&self) {
        write(&self.tmp.path().join("rendezvous"), "");
    }

    /// From now on, `shop-app`'s `flow` leaves a process behind that holds
    /// its output open for 30 s.
    fn leak(&self) {
        write(&self.tmp.path().join("leak"), "");
    }

    /// From now on, `shop-app`'s library test kills itself with a signal
    /// after its first two lines.
    fn killed(&self) {
        write(&self.tmp.path().join("killed"), "");
    }

    /// `shop-model`'s `vocabulary` cannot start from now on: its file is
    /// not executable.
    fn unstartable(&self) {
        helmsmith_test_support::chmod(&self.tmp.path().join("built/vocabulary-0123"), 0o644);
    }

    /// Runs `affected run --all --baselines <file> <rest>`: no base.
    fn affected_all(&self, rest: &[&OsStr]) -> (String, Output) {
        let out = self
            .scratch
            .command(env!("CARGO_BIN_EXE_affected"), &self.repo)
            .args(["run", "--all", "--baselines"])
            .arg(&self.baselines)
            .args(rest)
            .output()
            .unwrap_or_else(|e| panic!("running affected: {e}"));
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        (stdout, out)
    }

    fn events(&self) -> Vec<String> {
        read(&self.events).lines().map(String::from).collect()
    }

    /// The timings file the run writes in the build folder.
    fn timings(&self) -> PathBuf {
        self.repo.join("target/affected-timings.json")
    }

    /// Commits `text` as the repository's file `path`.
    fn commit(&self, path: &str, text: &str) {
        write(&self.repo.join(path), text);
        self.scratch.git(&self.repo, &["add", "-A"]);
        self.scratch
            .git(&self.repo, &["commit", "-q", "-m", "one more change"]);
    }

    /// Runs `affected <action> --base <base> --baselines <file> <rest>`;
    /// what it printed, and its output.
    fn affected(&self, action: &str, rest: &[&OsStr]) -> (String, Output) {
        let out = self
            .scratch
            .command(env!("CARGO_BIN_EXE_affected"), &self.repo)
            .args([action, "--base", &self.base, "--baselines"])
            .arg(&self.baselines)
            .args(rest)
            .output()
            .unwrap_or_else(|e| panic!("running affected: {e}"));
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        (stdout, out)
    }

    fn calls(&self) -> Vec<String> {
        read(&self.calls).lines().map(String::from).collect()
    }

    /// The test executables' runs, as `name|cwd|CARGO_MANIFEST_DIR|switch|args`.
    fn runs(&self) -> Vec<String> {
        if !self.runs.exists() {
            return Vec::new();
        }
        read(&self.runs).lines().map(String::from).collect()
    }

    /// The runs in name order: side by side, they record in any order.
    fn sorted_runs(&self) -> Vec<String> {
        let mut runs = self.runs();
        runs.sort();
        runs
    }
}

/// The stand-in test executables in `scratch`, which record each run in
/// the file returned first and each start and end in the second, and the
/// build's JSON lines naming them, in the file returned third. Each prints
/// `out <name> 1` on its standard output, `err <name>` on its error stream
/// and `out <name> 2` on its standard output, in that order, with the
/// rendezvous ([`Shop::rendezvous`]) between. `shop-app`'s `flow` exits
/// `test_exit`.
fn stand_in_tests(scratch: &Path, repo: &Path, test_exit: u8) -> (PathBuf, PathBuf, PathBuf) {
    let runs = scratch.join("test-runs.txt");
    let events = scratch.join("test-events.txt");
    let started = scratch.join("started");
    let built = scratch.join("built");
    for dir in [&built, &started] {
        std::fs::create_dir_all(dir).unwrap_or_else(|e| panic!("making {}: {e}", dir.display()));
    }
    let flag = |name: &str| scratch.join(name).display().to_string();
    let mut artifacts = String::new();
    for (package, kind, name, exit) in [
        ("shop-app", "lib", "shop_app", 0),
        ("shop-app", "test", "flow", test_exit),
        ("shop-model", "lib", "shop_model", 0),
        ("shop-model", "test", "vocabulary", 0),
    ] {
        let path = built.join(format!("{name}-0123"));
        shell_script(
            &path,
            &format!(
                "printf 'start %s\\n' '{name}' >> '{events}'\n\
                 printf '%s|%s|%s|%s|%s\\n' '{name}' \"$(pwd -P)\" \"$CARGO_MANIFEST_DIR\" \
                 \"$SMITHAGENTS_NO_PROGRAM_LOOKUP\" \"$*\" >> '{runs}'\n\
                 printf '%s|%s\\n' '{name}' \"$HELMSMITH_TEST_PREBUILT_BINS\" >> '{prebuilt}'\n\
                 printf 'out %s 1\\n' '{name}'\nprintf 'err %s\\n' '{name}' >&2\n\
                 if [ -e '{rendezvous}' ]; then\n\
                 : > '{started}/{name}'\ni=0\n\
                 while set -- '{started}'/*; [ $# -lt 2 ]; do\n\
                 i=$((i + 1)); [ $i -ge 200 ] && {{ printf 'alone %s\\n' '{name}' >> '{events}'; break; }}\n\
                 sleep 0.1\ndone\nfi\n\
                 if [ -e '{leak}' ] && [ '{name}' = flow ]; then sleep 30 & fi\n\
                 if [ -e '{killed}' ] && [ '{name}' = shop_app ]; then kill -9 $$; fi\n\
                 printf 'out %s 2\\n' '{name}'\nprintf 'end %s\\n' '{name}' >> '{events}'\n\
                 exit {exit}",
                events = events.display(),
                runs = runs.display(),
                started = started.display(),
                rendezvous = flag("rendezvous"),
                leak = flag("leak"),
                killed = flag("killed"),
                prebuilt = flag("test-prebuilt.txt"),
            ),
        );
        artifacts.push_str(&artifact(repo, package, kind, name, true, &path));
    }
    // A library built for use, not a test: never run.
    artifacts.push_str(&artifact(
        repo,
        "shop-model",
        "lib",
        "shop_model",
        false,
        Path::new("/nowhere"),
    ));
    let build_answer = scratch.join("build.jsonl");
    write(&build_answer, &artifacts);
    (runs, events, build_answer)
}

/// One `compiler-artifact` line of `cargo test --no-run
/// --message-format=json-render-diagnostics`, as cargo prints it.
fn artifact(
    repo: &Path,
    package: &str,
    kind: &str,
    name: &str,
    test: bool,
    executable: &Path,
) -> String {
    let executable = if test {
        format!("\"{}\"", executable.display())
    } else {
        "null".to_owned()
    };
    format!(
        r#"{{"reason":"compiler-artifact","package_id":"path+file://{root}/crates/{package}#0.1.0","manifest_path":"{root}/crates/{package}/Cargo.toml","target":{{"kind":["{kind}"],"crate_types":["{kind}"],"name":"{name}","src_path":"{root}/crates/{package}/src/lib.rs","edition":"2021","doc":true,"doctest":true,"test":true}},"profile":{{"opt_level":"0","debuginfo":2,"debug_assertions":true,"overflow_checks":true,"test":{test}}},"features":[],"filenames":[],"executable":{executable},"fresh":false}}"#,
        root = repo.display()
    ) + "\n"
}

/// What a run printed, both streams, for an assertion's message.
fn said(stdout: &str, out: &Output) -> String {
    format!("{stdout}\n{}", String::from_utf8_lossy(&out.stderr))
}

const METADATA: &str = "metadata --no-deps --format-version 1";

#[test]
fn a_run_after_a_one_crate_change_runs_the_planned_commands_with_cargo() {
    let counts = "total = 2\n\n[crates]\n\"shop-app\" = 0\n\"shop-model\" = 2\n";
    let shop = Shop::new("shop-model", 0, counts);
    let (stdout, out) = shop.affected("run", &[]);
    assert_eq!(out.status.code(), Some(0), "{}", said(&stdout, &out));
    assert!(stdout.contains("selected: shop-app\n"), "{stdout}");
    assert!(stdout.contains("lint counts: none rose"), "{stdout}");

    // One build of the whole workspace; no cargo test or clippy names a
    // package.
    let lints = "--force-warn=clippy::unwrap_used --force-warn=clippy::expect_used \
                 --force-warn=clippy::missing_errors_doc --force-warn=clippy::too_many_lines \
                 --force-warn=clippy::cognitive_complexity --force-warn=clippy::cast_possible_wrap";
    let clippy =
        format!("clippy --workspace --all-targets --message-format=short -- -D warnings {lints}");
    assert_eq!(
        shop.calls(),
        [
            METADATA,
            "fmt --all --check",
            "test --workspace --no-run --message-format=json-render-diagnostics",
            "build --quiet -p helmsmith-runtime --bin smithagentsd",
            "build --quiet -p fake-ssh --bin fake-ssh",
            "test --workspace --doc",
            clippy.as_str(),
            "run -q -p contractgen -- check",
        ]
    );
    // Only the changed crate's test executables, then the always test with
    // its filter, each in its package's folder with that folder as
    // `CARGO_MANIFEST_DIR` and the cargo config's `[env]`.
    let folder = |package: &str| {
        let dir = shop.repo.join("crates").join(package);
        let real = dir
            .canonicalize()
            .unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
        format!("{}|{}", real.display(), dir.display())
    };
    // Side by side (four at once by default), they record in any order.
    assert_eq!(
        shop.sorted_runs(),
        [
            format!("flow|{}|1|", folder("shop-app")),
            format!("shop_app|{}|1|", folder("shop-app")),
            format!("vocabulary|{}|1|no_old_words", folder("shop-model")),
        ]
    );
    // Without `--write-baselines`, the baselines are judged, never written.
    assert_eq!(read(&shop.baselines), counts);
}

#[test]
fn a_failing_run_writes_nothing_not_even_a_carried_row() {
    // `crates/shop-model` was `old-model` at the base: its row is carried.
    let counts = "total = 2\n\n[crates]\n\"old-model\" = 2\n\"shop-app\" = 0\n";
    let write = [OsStr::new("--write-baselines")];
    let shop = Shop::new("old-model", 1, counts);
    let (stdout, out) = shop.affected("run", &write);
    assert_eq!(out.status.code(), Some(1), "{}", said(&stdout, &out));
    assert!(
        stdout.contains("renamed in place: old-model -> shop-model\n"),
        "{stdout}"
    );
    // Every command and every test executable ran, though one failed.
    assert_eq!(
        shop.calls().last().map(String::as_str),
        Some("run -q -p contractgen -- check")
    );
    // The rename changed shop-model's manifest, so both crates are
    // selected: all four executables ran, the always one unfiltered.
    assert_eq!(shop.runs().len(), 4, "{:?}", shop.runs());
    assert!(
        stdout.contains("test executable shop-app test flow FAILED (exit 1)\n"),
        "{stdout}"
    );
    assert_eq!(read(&shop.baselines), counts);

    // The same run passing writes the counts, the carried row under its
    // new name.
    let passing = Shop::new("old-model", 0, counts);
    let (stdout, out) = passing.affected("run", &write);
    assert_eq!(out.status.code(), Some(0), "{}", said(&stdout, &out));
    let written = read(&passing.baselines);
    assert!(
        written.contains("total = 0\n") && written.contains("\"shop-model\" = 0\n"),
        "{written}"
    );
    assert!(!written.contains("old-model"), "{written}");
}

#[test]
fn judge_names_the_crate_that_rose_and_writes_only_after_a_pass() {
    // `old-model`'s row is carried to `shop-model`: 2 -> 1 fell, while
    // `shop-app` rose 1 -> 2.
    let counts = "total = 3\n\n[crates]\n\"old-model\" = 2\n\"shop-app\" = 1\n";
    let shop = Shop::new("old-model", 0, counts);
    let log = shop.tmp.path().join("gate.log.clippy");
    write(
        &log,
        "crates/shop-model/src/lib.rs:1:1: warning: used `unwrap()` on a `Result` value\n\
         crates/shop-app/src/lib.rs:1:1: warning: used `unwrap()` on a `Result` value\n\
         crates/shop-app/src/lib.rs:2:1: warning: used `expect()` on an `Option` value\n",
    );
    let rest = [
        OsStr::new("--clippy-log"),
        log.as_os_str(),
        OsStr::new("--write-baselines"),
    ];
    let (stdout, out) = shop.affected("judge", &rest);
    assert_eq!(out.status.code(), Some(1), "{}", said(&stdout, &out));
    assert!(
        stdout.contains("LINT COUNT ROSE: shop-app 1 -> 2\n"),
        "{stdout}"
    );
    assert!(!stdout.contains("LINT COUNT ROSE: shop-model"), "{stdout}");
    assert_eq!(read(&shop.baselines), counts);
    // It runs nothing: cargo is asked only for the metadata.
    assert_eq!(shop.calls(), [METADATA]);

    // With `shop-app` back at 1, it passes and writes every crate's count.
    write(
        &log,
        "crates/shop-model/src/lib.rs:1:1: warning: used `unwrap()` on a `Result` value\n\
         crates/shop-app/src/lib.rs:1:1: warning: used `unwrap()` on a `Result` value\n",
    );
    let (stdout, out) = shop.affected("judge", &rest);
    assert_eq!(out.status.code(), Some(0), "{}", said(&stdout, &out));
    assert!(stdout.contains("lint counts: none rose"), "{stdout}");
    assert_eq!(
        read(&shop.baselines)
            .lines()
            .filter(|line| !line.starts_with('#'))
            .collect::<Vec<_>>(),
        [
            "total = 2",
            "",
            "[crates]",
            "\"shop-app\" = 1",
            "\"shop-model\" = 1"
        ]
    );
}

#[test]
fn a_change_to_the_lock_asks_for_the_full_check_and_runs_nothing() {
    let counts = "total = 0\n\n[crates]\n";
    let shop = Shop::new("shop-model", 0, counts);
    shop.commit("Cargo.lock", "version = 4\n");
    let (stdout, out) = shop.affected("run", &[]);
    assert_eq!(out.status.code(), Some(3), "{}", said(&stdout, &out));
    assert!(
        stdout.contains("FULL CHECK NEEDED: Cargo.lock changed\n"),
        "{stdout}"
    );
    assert_eq!(shop.calls(), [METADATA]);
}

#[test]
fn a_failed_build_runs_no_test_executable_and_fails_the_run() {
    let counts = "total = 2\n\n[crates]\n\"shop-app\" = 0\n\"shop-model\" = 2\n";
    let shop = Shop::new("shop-model", 0, counts);
    // The stand-in cargo's one build exits 101 from now on.
    write(&shop.tmp.path().join("build-fails"), "");
    let (stdout, out) = shop.affected("run", &[]);
    assert_eq!(out.status.code(), Some(1), "{}", said(&stdout, &out));
    assert!(
        stdout.contains("test FAILED, not run: the build failed"),
        "{stdout}"
    );
    assert!(shop.runs().is_empty(), "{:?}", shop.runs());
    // Every later step still ran.
    assert_eq!(
        shop.calls().last().map(String::as_str),
        Some("run -q -p contractgen -- check")
    );
}

/// The block a run printed for the test executable whose line starts with
/// `header`: the lines after it, up to and with its exit line.
fn block<'a>(stdout: &'a str, header: &str) -> Vec<&'a str> {
    let lines: Vec<&str> = stdout.lines().collect();
    let Some(at) = lines.iter().position(|line| line.starts_with(header)) else {
        panic!("no block for {header}:\n{stdout}");
    };
    let rest = &lines[at + 1..];
    let end = rest
        .iter()
        .position(|line| line.starts_with("test executable exit "))
        .unwrap_or_else(|| panic!("the block for {header} has no exit line:\n{stdout}"));
    rest[..=end].to_vec()
}

const COUNTS: &str = "total = 2\n\n[crates]\n\"shop-app\" = 0\n\"shop-model\" = 2\n";

#[test]
fn side_by_side_every_executable_runs_and_each_prints_its_block_whole() {
    let shop = Shop::new("shop-model", 1, COUNTS);
    // shop_app and flow wait for each other: unless they run side by side,
    // one records `alone`, and their lines would mix if not held back.
    shop.rendezvous();
    let (stdout, out) = shop.affected("run", &[OsStr::new("--jobs"), OsStr::new("2")]);
    assert_eq!(out.status.code(), Some(1), "{}", said(&stdout, &out));
    assert_eq!(shop.sorted_runs().len(), 3, "{:?}", shop.runs());
    let events = shop.events();
    assert!(
        !events.iter().any(|event| event.starts_with("alone")),
        "{events:?}"
    );
    for (header, name, exit) in [
        ("$ shop-app lib shop_app: ", "shop_app", 0),
        ("$ shop-app test flow: ", "flow", 1),
        ("$ shop-model test vocabulary: ", "vocabulary", 0),
    ] {
        let lines = block(&stdout, header);
        assert_eq!(
            lines[..3],
            [
                format!("out {name} 1"),
                format!("err {name}"),
                format!("out {name} 2")
            ],
            "{stdout}"
        );
        assert!(
            lines[3].starts_with(&format!("test executable exit {exit} (")),
            "{stdout}"
        );
        assert_eq!(lines.len(), 4, "{stdout}");
    }
    assert!(
        stdout.contains(
            "test executables: 3 run, 1 failed or not built\n\
             test executable shop-app test flow FAILED (exit 1)\n"
        ),
        "{stdout}"
    );
    // Each one's time is recorded for the next run.
    let timings: serde_json::Value = serde_json::from_str(&read(&shop.timings()))
        .unwrap_or_else(|e| panic!("the timings file: {e}"));
    let mut keys: Vec<&str> = timings
        .as_object()
        .unwrap_or_else(|| panic!("the timings are not an object: {timings}"))
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "shop-app lib shop_app",
            "shop-app test flow",
            "shop-model test vocabulary -- no_old_words"
        ]
    );
    // Written whole through a file beside it, which is gone.
    let mut left = names_in(&shop.repo.join("target"));
    left.sort();
    assert_eq!(left, ["affected-bins", "affected-timings.json", "debug"]);
}

/// The names in the folder `dir`.
fn names_in(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .map(|entry| {
            entry
                .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect()
}

#[test]
fn the_helpers_binaries_are_copied_for_the_tests_and_each_test_is_given_their_folder() {
    let shop = Shop::new("shop-model", 0, COUNTS);
    let bins = shop.repo.join("target/affected-bins");
    // An earlier run's folder, and a folder no run makes.
    write(&bins.join("1-2/smithagentsd"), "old\n");
    write(&bins.join("keep/note"), "kept\n");
    let (stdout, out) = shop.affected("run", &[OsStr::new("--jobs"), OsStr::new("2")]);
    assert_eq!(out.status.code(), Some(0), "{}", said(&stdout, &out));
    let mut folders = names_in(&bins);
    folders.sort();
    assert_eq!(folders.len(), 2, "{folders:?}");
    assert_eq!(folders[1], "keep");
    assert_ne!(folders[0], "1-2");
    let run = bins.join(&folders[0]);
    // A copy of each binary the build made, which the build folder keeps.
    for name in ["smithagentsd", "fake-ssh"] {
        assert_eq!(read(&run.join(name)), format!("built {name}\n"));
        assert!(shop.repo.join("target/debug").join(name).is_file());
        assert!(
            stdout.contains(&format!(
                "copied for the tests: {}\n",
                run.join(name).display()
            )),
            "{stdout}"
        );
    }
    // Every test executable was given the run's folder.
    let mut given: Vec<String> = read(&shop.tmp.path().join("test-prebuilt.txt"))
        .lines()
        .map(String::from)
        .collect();
    given.sort();
    assert_eq!(
        given,
        ["flow", "shop_app", "vocabulary"].map(|name| format!("{name}|{}", run.display()))
    );

    // The next run's folder replaces it.
    let (stdout, out) = shop.affected("run", &[OsStr::new("--jobs"), OsStr::new("1")]);
    assert_eq!(out.status.code(), Some(0), "{}", said(&stdout, &out));
    let mut after = names_in(&bins);
    after.sort();
    assert_eq!(after.len(), 2, "{after:?}");
    assert_eq!(after[1], "keep");
    assert_ne!(after[0], folders[0], "{after:?}");
}

#[test]
fn a_helper_binary_the_build_did_not_make_fails_the_run_and_no_test_builds_it() {
    let shop = Shop::new("shop-model", 0, COUNTS);
    // From now on the stand-in's builds make nothing.
    write(&shop.tmp.path().join("builds-make-nothing"), "");
    let (stdout, out) = shop.affected("run", &[]);
    assert_eq!(out.status.code(), Some(1), "{}", said(&stdout, &out));
    assert!(
        stdout.contains("smithagentsd not copied for the tests to "),
        "{stdout}"
    );
    // The tests were still given the folder, so a helper there fails
    // instead of building.
    assert!(read(&shop.tmp.path().join("test-prebuilt.txt"))
        .lines()
        .all(|line| line.contains("/target/affected-bins/")));
}

#[test]
fn side_by_side_a_test_a_signal_ended_and_one_that_cannot_start_fail_the_run() {
    let shop = Shop::new("shop-model", 0, COUNTS);
    shop.killed();
    shop.unstartable();
    let (stdout, out) = shop.affected("run", &[OsStr::new("--jobs"), OsStr::new("2")]);
    assert_eq!(out.status.code(), Some(1), "{}", said(&stdout, &out));
    // The killed one's lines before its end are kept.
    let killed = block(&stdout, "$ shop-app lib shop_app: ");
    assert_eq!(killed.len(), 3, "{stdout}");
    assert_eq!(killed[..2], ["out shop_app 1", "err shop_app"], "{stdout}");
    assert!(
        killed[2].starts_with("test executable exit -1 ("),
        "{stdout}"
    );
    let unstarted = block(&stdout, "$ shop-model test vocabulary: ");
    assert_eq!(unstarted.len(), 2, "{stdout}");
    assert!(
        unstarted[0].ends_with("vocabulary-0123 could not start: Permission denied (os error 13)"),
        "{stdout}"
    );
    assert!(
        unstarted[1].starts_with("test executable exit -1 ("),
        "{stdout}"
    );
    assert!(
        stdout.contains(
            "test executables: 3 run, 2 failed or not built\n\
             test executable shop-app lib shop_app FAILED (exit -1)\n\
             test executable shop-model test vocabulary FAILED (exit -1)\n"
        ),
        "{stdout}"
    );
    // flow ran and passed.
    assert!(block(&stdout, "$ shop-app test flow: ")
        .last()
        .is_some_and(|line| line.starts_with("test executable exit 0 (")));
}

#[test]
fn with_one_job_the_executables_run_one_at_a_time_as_before() {
    let shop = Shop::new("shop-model", 0, COUNTS);
    let (stdout, out) = shop.affected("run", &[OsStr::new("--jobs"), OsStr::new("1")]);
    assert_eq!(out.status.code(), Some(0), "{}", said(&stdout, &out));
    assert_eq!(
        shop.events(),
        [
            "start shop_app",
            "end shop_app",
            "start flow",
            "end flow",
            "start vocabulary",
            "end vocabulary"
        ]
    );
    // Its output is not held back: the error stream is the run's own.
    assert!(stdout.contains("out flow 1\nout flow 2\n"), "{stdout}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("err flow\n"),
        "{}",
        said(&stdout, &out)
    );
    assert!(shop.timings().is_file());
}

/// The test executable a run with two jobs started third, after `timings`
/// was written as the timings file (none when `None`).
fn started_third(timings: Option<&str>) -> String {
    let shop = Shop::new("shop-model", 0, COUNTS);
    if let Some(text) = timings {
        write(&shop.timings(), text);
    }
    // The first two wait for each other, so both start before either ends;
    // the third starts only once one has ended.
    shop.rendezvous();
    let (stdout, out) = shop.affected("run", &[OsStr::new("--jobs"), OsStr::new("2")]);
    assert_eq!(out.status.code(), Some(0), "{}", said(&stdout, &out));
    let events = shop.events();
    assert!(
        !events.iter().any(|event| event.starts_with("alone")),
        "the first two did not run side by side: {events:?}"
    );
    let starts: Vec<String> = events
        .into_iter()
        .filter_map(|event| event.strip_prefix("start ").map(String::from))
        .collect();
    assert_eq!(starts.len(), 3, "{starts:?}");
    // The file is whole again, whatever it held.
    let written = read(&shop.timings());
    assert!(
        serde_json::from_str::<serde_json::Value>(&written).is_ok(),
        "{written}"
    );
    starts[2].clone()
}

#[test]
fn the_next_run_starts_the_longest_first_and_a_broken_file_means_name_order() {
    // By name: shop-app's lib, shop-app's flow, then shop-model's
    // vocabulary.
    assert_eq!(started_third(None), "vocabulary");
    let recorded =
        r#"{"shop-model test vocabulary -- no_old_words": 9.0, "shop-app test flow": 5.0}"#;
    assert_eq!(started_third(Some(recorded)), "shop_app");
    assert_eq!(started_third(Some("{ broken")), "vocabulary");
}

#[test]
fn a_process_left_holding_the_output_does_not_hold_the_run() {
    let shop = Shop::new("shop-model", 0, COUNTS);
    shop.leak();
    let started = Instant::now();
    let (stdout, out) = shop.affected("run", &[OsStr::new("--jobs"), OsStr::new("2")]);
    assert!(
        started.elapsed() < Duration::from_secs(25),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(out.status.code(), Some(0), "{}", said(&stdout, &out));
    let lines = block(&stdout, "$ shop-app test flow: ");
    assert_eq!(
        lines[..3],
        ["out flow 1", "err flow", "out flow 2"],
        "{stdout}"
    );
    assert!(
        lines[3].contains("still open") && lines[4].starts_with("test executable exit 0 ("),
        "{stdout}"
    );
    // Its time ends at its exit: the wait for its output is not in it.
    let timings: serde_json::Value = serde_json::from_str(&read(&shop.timings()))
        .unwrap_or_else(|e| panic!("the timings file: {e}"));
    let flow = timings
        .get("shop-app test flow")
        .and_then(serde_json::Value::as_f64)
        .unwrap_or_else(|| panic!("no time for flow: {timings}"));
    assert!(flow < 4.0, "{flow}");
}

#[test]
fn a_run_of_every_crate_runs_every_package_s_tests_with_no_base() {
    let shop = Shop::new("shop-model", 0, COUNTS);
    let (stdout, out) = shop.affected_all(&[]);
    assert_eq!(out.status.code(), Some(0), "{}", said(&stdout, &out));
    assert!(
        stdout.contains("selected: shop-app shop-model\n"),
        "{stdout}"
    );
    assert!(stdout.contains("lint counts: none rose"), "{stdout}");
    let names: Vec<String> = shop
        .sorted_runs()
        .iter()
        .map(|run| {
            let fields: Vec<&str> = run.split('|').collect();
            format!("{} {}", fields[0], fields[fields.len() - 1])
        })
        .collect();
    // shop-model is selected, so its vocabulary runs whole.
    assert_eq!(names, ["flow ", "shop_app ", "shop_model ", "vocabulary "]);
    assert_eq!(
        shop.calls().first().map(String::as_str),
        Some(METADATA),
        "{:?}",
        shop.calls()
    );
    assert_eq!(shop.calls().len(), 8, "{:?}", shop.calls());
    assert_eq!(read(&shop.baselines), COUNTS);
}

/// `shop-app`'s `flow` named in the config's `solo`.
const FLOW_ALONE: &str = "\n[[solo]]\npackage = \"shop-app\"\ntest = \"flow\"\n";

#[test]
fn a_solo_executable_runs_alone_after_the_rest_at_any_jobs() {
    for jobs in ["4", "2", "1"] {
        let shop = Shop::configured("shop-model", 0, COUNTS, FLOW_ALONE);
        // Recorded as the longest, flow would start first in the pool.
        write(&shop.timings(), r#"{"shop-app test flow": 9.0}"#);
        if jobs != "1" {
            // The other two wait for each other: they still run side by
            // side, or one records `alone`.
            shop.rendezvous();
        }
        let (stdout, out) = shop.affected("run", &[OsStr::new("--jobs"), OsStr::new(jobs)]);
        assert_eq!(out.status.code(), Some(0), "{}", said(&stdout, &out));
        let events = shop.events();
        assert_eq!(events.len(), 6, "--jobs {jobs}: {events:?}");
        assert!(
            !events.iter().any(|event| event.starts_with("alone")),
            "--jobs {jobs}: {events:?}"
        );
        // flow starts once every other has ended, and none starts after.
        assert_eq!(
            events[4..],
            ["start flow", "end flow"],
            "--jobs {jobs}: {events:?}"
        );
        assert!(
            stdout.contains("alone, after the rest: shop-app test flow\n"),
            "{stdout}"
        );
        let lines = block(&stdout, "$ shop-app test flow: ");
        assert!(
            lines
                .last()
                .is_some_and(|line| line.starts_with("test executable exit 0 (")),
            "{stdout}"
        );
        assert!(
            stdout.contains("test executables: 3 run, 0 failed or not built\n"),
            "{stdout}"
        );
    }
}

#[test]
fn a_solo_entry_that_names_no_test_executable_fails_the_run_before_any_test() {
    let misnamed = "\n[[solo]]\npackage = \"shop-app\"\ntest = \"flows\"\n";
    let shop = Shop::configured("shop-model", 0, COUNTS, misnamed);
    let (stdout, out) = shop.affected("run", &[]);
    assert_eq!(out.status.code(), Some(2), "{}", said(&stdout, &out));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains(
            "affected: the config's solo names shop-app --test flows, and the build made no \
             such test executable\n"
        ),
        "{}",
        said(&stdout, &out)
    );
    assert!(shop.runs().is_empty(), "{:?}", shop.runs());
}
