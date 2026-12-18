//! The `affected` binary, run end to end on a scratch git repository with
//! two tiny crates, `shop-model` and `shop-app` on it, and a stand-in
//! `cargo` first on the scratch `PATH` that records its arguments, answers
//! `cargo metadata`, and answers the one build with the JSON lines of
//! stand-in test executables (scripts this file writes, which record that
//! they ran, where, and with what). Never the real Cargo workspace, never
//! the real cargo. Every process starts from a cleared environment with
//! only the variables it needs; git is the real one, reading no system or
//! user config.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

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
    baselines: PathBuf,
}

impl Shop {
    /// At the base, `crates/shop-model` holds a crate named `model_at_base`;
    /// at HEAD it is named `shop-model` and `shop-app` changed. The stand-in
    /// cargo exits 0 and prints no warning; `shop-app`'s integration test
    /// `flow` exits `test_exit`, every other test executable 0.
    fn new(model_at_base: &str, test_exit: u8, baselines: &str) -> Self {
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
            "[[always]]\npackage = \"shop-model\"\ntest = \"vocabulary\"\nfilters = [\"no_old_words\"]\n",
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

        let (runs, build_answer) = stand_in_tests(tmp.path(), &repo, test_exit);

        // The stand-in cargo: it records each call, answers `metadata`, and
        // answers the one build with the executables' lines.
        let calls = tmp.path().join("cargo-calls.txt");
        let answer = tmp.path().join("metadata.json");
        write(&answer, &metadata(&repo));
        shell_script(
            &bin.join("cargo"),
            &format!(
                "printf '%s\\n' \"$*\" >> '{}'\n[ \"$1\" = metadata ] && cat '{}'\n\
                 case \"$*\" in *--no-run*) [ -e '{}' ] && exit 101; cat '{}' ;; esac\nexit 0",
                calls.display(),
                answer.display(),
                tmp.path().join("build-fails").display(),
                build_answer.display()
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
            baselines: baselines_file,
        }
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
}

/// The stand-in test executables in `scratch`, which record each run in
/// the file returned first, and the build's JSON lines naming them, in the
/// file returned second. `shop-app`'s `flow` exits `test_exit`.
fn stand_in_tests(scratch: &Path, repo: &Path, test_exit: u8) -> (PathBuf, PathBuf) {
    let runs = scratch.join("test-runs.txt");
    let built = scratch.join("built");
    std::fs::create_dir_all(&built).unwrap_or_else(|e| panic!("making built: {e}"));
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
                "printf '%s|%s|%s|%s|%s\\n' '{name}' \"$(pwd -P)\" \"$CARGO_MANIFEST_DIR\" \
                 \"$SMITHAGENTS_NO_PROGRAM_LOOKUP\" \"$*\" >> '{}'\nexit {exit}",
                runs.display()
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
    (runs, build_answer)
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
    assert_eq!(
        shop.runs(),
        [
            format!("shop_app|{}|1|", folder("shop-app")),
            format!("flow|{}|1|", folder("shop-app")),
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
