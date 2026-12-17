//! The `affected` binary, run end to end on a scratch git repository with
//! two tiny crates, `shop-model` and `shop-app` on it, and a stand-in
//! `cargo` first on the scratch `PATH` that records its arguments and
//! answers `cargo metadata`. Never the real Cargo workspace, never the real
//! cargo. Every process starts from a cleared environment with only the
//! variables it needs; git is the real one, reading no system or user
//! config.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Command;

use smithagents_test_support::shell_script;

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

#[test]
fn a_run_after_a_one_crate_change_runs_the_planned_commands_with_cargo() {
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch folder: {e}"));
    let bin = tmp.path().join("bin");
    let home = tmp.path().join("home");
    for dir in [&bin, &home] {
        std::fs::create_dir_all(dir).unwrap_or_else(|e| panic!("making {}: {e}", dir.display()));
    }
    let git_config = tmp.path().join("gitconfig");
    write(&git_config, "");
    let folders = [bin.clone(), git_folder(), "/usr/bin".into(), "/bin".into()];
    let scratch = Scratch {
        path: std::env::join_paths(folders).unwrap_or_else(|e| panic!("PATH: {e}")),
        home,
        git_config,
    };

    // The repository: `shop-app` on `shop-model`, one commit, then one
    // change in `shop-app` alone.
    let repo = tmp.path().join("shop");
    std::fs::create_dir_all(&repo).unwrap_or_else(|e| panic!("making the repository: {e}"));
    scratch.git(&repo, &["init", "-q", "-b", "main"]);
    write(
        &repo.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/shop-app\", \"crates/shop-model\"]\n",
    );
    for name in ["shop-model", "shop-app"] {
        write(
            &repo.join(format!("crates/{name}/Cargo.toml")),
            &format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"),
        );
        write(
            &repo.join(format!("crates/{name}/src/lib.rs")),
            "//! A crate.\n",
        );
    }
    write(
        &repo.join("tools/affected/affected.toml"),
        "[[always]]\npackage = \"shop-model\"\ntest = \"vocabulary\"\nfilters = [\"no_old_words\"]\n",
    );
    scratch.git(&repo, &["add", "-A"]);
    scratch.git(&repo, &["commit", "-q", "-m", "the shop"]);
    let base = scratch.git(&repo, &["rev-parse", "HEAD"]);
    write(
        &repo.join("crates/shop-app/src/lib.rs"),
        "//! A crate, changed.\n",
    );
    scratch.git(&repo, &["commit", "-q", "-am", "one change in shop-app"]);

    // The stand-in cargo: it records each call and answers `metadata`.
    let calls = tmp.path().join("cargo-calls.txt");
    let answer = tmp.path().join("metadata.json");
    write(&answer, &metadata(&repo));
    shell_script(
        &bin.join("cargo"),
        &format!(
            "printf '%s\\n' \"$*\" >> '{}'\n[ \"$1\" = metadata ] && cat '{}'\nexit 0",
            calls.display(),
            answer.display()
        ),
    );
    let baselines = tmp.path().join("baselines.toml");
    let counts = "total = 2\n\n[crates]\n\"shop-app\" = 0\n\"shop-model\" = 2\n";
    write(&baselines, counts);

    let out = scratch
        .command(env!("CARGO_BIN_EXE_affected"), &repo)
        .args(["run", "--base", &base, "--baselines"])
        .arg(&baselines)
        .output()
        .unwrap_or_else(|e| panic!("running affected: {e}"));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{stdout}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(stdout.contains("selected: shop-app\n"), "{stdout}");
    assert!(stdout.contains("lint counts: none rose"), "{stdout}");

    // Only the changed crate, then the always test and the protocol's check.
    let recorded = std::fs::read_to_string(&calls).unwrap_or_else(|e| panic!("the calls: {e}"));
    let lints = "--force-warn=clippy::unwrap_used --force-warn=clippy::expect_used \
                 --force-warn=clippy::missing_errors_doc --force-warn=clippy::too_many_lines \
                 --force-warn=clippy::cognitive_complexity --force-warn=clippy::cast_possible_wrap";
    let clippy =
        format!("clippy -p shop-app --all-targets --message-format=short -- -D warnings {lints}");
    assert_eq!(
        recorded.lines().collect::<Vec<_>>(),
        [
            "metadata --no-deps --format-version 1",
            "fmt --all --check",
            "test -p shop-app --no-fail-fast",
            clippy.as_str(),
            "test -p shop-model --test vocabulary -- no_old_words",
            "run -q -p contractgen -- check",
        ]
    );
    // Without `--write-baselines`, the baselines are judged, never written.
    assert_eq!(
        std::fs::read_to_string(&baselines).unwrap_or_else(|e| panic!("the baselines: {e}")),
        counts
    );
}
