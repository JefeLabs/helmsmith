//! The `affected` binary, run end to end on a scratch git repository with
//! two tiny crates, `shop-model` and `shop-app` on it, and a stand-in
//! `cargo` first on `PATH` that records its arguments and answers
//! `cargo metadata`. Never the real Cargo workspace, never the real cargo.

use std::path::Path;
use std::process::Command;

use smithagents_test_support::{git, init_repo, shell_script};

fn write(path: &Path, text: &str) {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).unwrap_or_else(|e| panic!("making {}: {e}", dir.display()));
    }
    std::fs::write(path, text).unwrap_or_else(|e| panic!("writing {}: {e}", path.display()));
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
    let repo = tmp.path().join("shop");
    init_repo(&repo);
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
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "the shop"]);
    let base = git(&repo, &["rev-parse", "HEAD"]);
    write(
        &repo.join("crates/shop-app/src/lib.rs"),
        "//! A crate, changed.\n",
    );
    git(&repo, &["commit", "-q", "-am", "one change in shop-app"]);

    let bin = tmp.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap_or_else(|e| panic!("making the bin folder: {e}"));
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

    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs = vec![bin.clone()];
    dirs.extend(std::env::split_paths(&path));
    let out = Command::new(env!("CARGO_BIN_EXE_affected"))
        .args(["run", "--base", &base, "--baselines"])
        .arg(&baselines)
        .current_dir(&repo)
        .env(
            "PATH",
            std::env::join_paths(dirs).unwrap_or_else(|e| panic!("PATH: {e}")),
        )
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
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
