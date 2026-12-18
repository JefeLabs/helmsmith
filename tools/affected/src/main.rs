//! `affected`: the check after a change. It reads the change from git and
//! the Cargo workspace from `cargo metadata`, then prints or runs the steps
//! its verdict plans and judges clippy's counted warnings against the
//! baselines. It builds once, `cargo test --workspace --no-run`, with the
//! workspace's own features, and runs the selected test executables from
//! that build itself, as `cargo test` would run them.
//!
//! `affected print --base <rev> [--layout-changes full|affected]`
//! `affected run --base <rev> --baselines <file> [--layout-changes …] [--write-baselines]`
//! `affected judge --clippy-log <file> --baselines <file> --base <rev> [--write-baselines]`
//!
//! `run` exits 0 when clean, 1 when a command failed or a lint count rose,
//! 2 when it could not read its inputs, and 3, printing `FULL CHECK NEEDED:
//! <reason>`, when the change asks for the full check. `judge` runs nothing:
//! it judges every crate's count in the clippy log the full check wrote, and
//! exits 0, 1 or 2 alike. Either writes the baselines only when asked and
//! only after a passing verdict.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::Instant;

use affected::{
    baselines_text, carried_baselines, changed_files, chosen_tests, config_env, counts_by_crate,
    dylib_search_path, gone_crates, judge, moved_crates, package_name, packages_from_metadata,
    parse_args, plan_commands, read_baselines, read_build, read_config, renamed_files,
    renamed_in_place, test_environment, updated_baselines, verdict, workspace_from_metadata,
    workspace_members, Action, Args, Baselines, Built, Change, CommandLine, RunEnv, Step,
    TestSelection, Verdict, Workspace, DYLIB_VAR, EXIT_CLEAN, EXIT_FAILED, EXIT_FULL, EXIT_TOOL,
    NO_CRATE, USAGE,
};

/// The check's config, from the repository's root.
const CONFIG: &str = "tools/affected/affected.toml";

/// The root files whose text the verdict reads, before and after.
const LAYOUT_FILES: [&str; 2] = ["Cargo.toml", "Cargo.lock"];

/// The cargo config whose `[env]` cargo gives every program it runs, from
/// Cargo's root.
const CARGO_CONFIG: &str = ".cargo/config.toml";

/// The Cargo workspace as `cargo metadata` gave it.
struct Cargo {
    ws: Workspace,
    /// Cargo's own root, as its manifest paths spell it.
    root: PathBuf,
    /// Its build folder (`target`).
    target: PathBuf,
    /// The metadata's text, for the packages' details the tests get.
    metadata: String,
}

fn main() -> ExitCode {
    let args = match parse_args(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(why) => {
            eprintln!("affected: {why}\n{USAGE}");
            return ExitCode::from(EXIT_TOOL);
        }
    };
    match check(&args) {
        Ok(code) => ExitCode::from(code),
        Err(why) => {
            eprintln!("affected: {why}");
            ExitCode::from(EXIT_TOOL)
        }
    }
}

fn check(args: &Args) -> Result<u8, String> {
    let root = PathBuf::from(git(&["rev-parse", "--show-toplevel"])?.trim());
    let dirty = git(&["status", "--porcelain", "--untracked-files=no"])?;
    if !dirty.trim().is_empty() {
        return Err(
            "tracked files have changes that are not committed: the check measures \
                    the base against HEAD, so commit them first"
                .to_owned(),
        );
    }
    let cargo = workspace(&root)?;
    let ws = &cargo.ws;
    // Before the verdict, so a rename in place, itself a full check, says
    // where its rows go.
    let lints = match args.action {
        Action::Judge => return judge_log(args, ws, &prepared_baselines(args, ws)?),
        Action::Run => Some(prepared_baselines(args, ws)?),
        Action::Print => None,
    };
    let config = read_config(&read(&root.join(CONFIG))?).map_err(|e| e.to_string())?;
    let changes = changes(&args.base)?;
    println!(
        "affected: {} changed files from {} to HEAD",
        changes.len(),
        args.base
    );
    let verdict = verdict(ws, &config, &changes, args.layout);
    let selected = match &verdict {
        Verdict::Full(reason) => {
            println!("FULL CHECK NEEDED: {reason}");
            return Ok(EXIT_FULL);
        }
        Verdict::Crates(crates) => crates.clone(),
        Verdict::Nothing => BTreeSet::new(),
    };
    let names: Vec<&str> = selected.iter().map(String::as_str).collect();
    if names.is_empty() {
        println!("selected: (none)");
    } else {
        println!("selected: {}", names.join(" "));
    }
    let steps = plan_commands(&verdict, &config);
    match lints {
        None => {
            for step in &steps {
                println!("{step}");
            }
            Ok(EXIT_CLEAN)
        }
        Some(lints) => run(args, &root, &cargo, &steps, &lints),
    }
}

/// The lint baselines a run judges against, and the crates at the base.
struct Lints {
    file: PathBuf,
    /// Each crate renamed in place counted under its new name.
    before: Baselines,
    /// Each crate's folder at the base, with its name now when it was
    /// renamed in place.
    at_base: Vec<(PathBuf, String)>,
}

/// Reads the baselines and carries each crate renamed in place to its new
/// name, so it is neither gone nor new. Nothing is written here: the carried
/// rows reach the file only with the counts of a passing verdict.
fn prepared_baselines(args: &Args, ws: &Workspace) -> Result<Lints, String> {
    let file = args
        .baselines
        .clone()
        .ok_or("run and judge need --baselines")?;
    let read_before = read_baselines(&read(&file)?).map_err(|e| e.to_string())?;
    let mut at_base = crates_at_base(&args.base);
    let renames = renamed_in_place(&at_base, ws);
    for (old, new) in &renames {
        println!("renamed in place: {old} -> {new}");
    }
    for (_, name) in &mut at_base {
        if let Some((_, new)) = renames.iter().find(|(old, _)| old == name) {
            name.clone_from(new);
        }
    }
    let before = carried_baselines(&read_before, &renames).map_err(|e| e.to_string())?;
    Ok(Lints {
        file,
        before,
        at_base,
    })
}

/// Takes the steps in order, all of them whatever fails, each with its
/// elapsed seconds, then judges every crate's lint count from clippy's run
/// and, when everything is clean and asked to, writes them into the
/// baselines.
fn run(
    args: &Args,
    root: &Path,
    cargo: &Cargo,
    steps: &[Step],
    lints: &Lints,
) -> Result<u8, String> {
    let mut failed = false;
    // `None` until the build passed: a failed build runs no test.
    let mut built: Option<Built> = None;
    let mut clippy_log = None;
    for step in steps {
        println!("$ {step}");
        let started = Instant::now();
        let code = match step {
            Step::Command(command) => inherited(command, root)?,
            Step::Build(command) => {
                let (code, json) = build(command, root)?;
                if code == 0 {
                    built =
                        Some(read_build(&json, &cargo.ws, &cargo.root).map_err(|e| e.to_string())?);
                }
                code
            }
            Step::Tests(selection) => run_tests(selection, built.as_ref(), cargo)?,
            Step::Lint(command) => {
                let (code, log) = captured(command, root)?;
                eprint!("{log}");
                clippy_log = Some(log);
                code
            }
        };
        println!("exit {code} ({:.1} s)", started.elapsed().as_secs_f64());
        failed |= code != 0;
    }
    let Some(log) = clippy_log else {
        return Ok(if failed { EXIT_FAILED } else { EXIT_CLEAN });
    };
    // clippy ran over the whole Cargo workspace: every crate is judged.
    let every: BTreeSet<String> = cargo
        .ws
        .crates
        .iter()
        .map(|krate| krate.name.clone())
        .collect();
    // Only the crates this change removed leave the baselines: a crate
    // another branch made is kept, though this Cargo workspace lacks it.
    let gone = gone_crates(lints.at_base.iter().map(|(_, name)| name), &cargo.ws);
    let (now, rose) = lint_counts(
        args,
        &cargo.ws,
        &every,
        &log,
        &lints.before,
        &lints.at_base,
        &gone,
    )?;
    if failed || rose {
        return Ok(EXIT_FAILED);
    }
    written_after_a_pass(args, lints, &now, &gone)?;
    Ok(EXIT_CLEAN)
}

/// Runs the selected test executables of the build one after another, each
/// in its package's folder with what `cargo test` would give it, all of them
/// whatever fails; then names each failure again. Its exit code: 1 when one
/// failed or was not built, else 0.
fn run_tests(
    selection: &TestSelection,
    built: Option<&Built>,
    cargo: &Cargo,
) -> Result<i32, String> {
    let Some(built) = built else {
        println!("test FAILED, not run: the build failed, so no test executable ran");
        return Ok(1);
    };
    let chosen = chosen_tests(selection, built);
    let packages = packages_from_metadata(&cargo.metadata).map_err(|e| e.to_string())?;
    let shared = run_env(built, cargo)?;
    let mut failures = Vec::new();
    for run in &chosen.runs {
        let test = &run.executable;
        let package = packages
            .get(&test.package)
            .ok_or_else(|| format!("cargo metadata has no package {}", test.package))?;
        let dir = package.manifest_path.parent().unwrap_or(&cargo.root);
        let bins = built.bins.get(&test.package).map_or(&[][..], Vec::as_slice);
        let shown = test.path.strip_prefix(&cargo.root).unwrap_or(&test.path);
        println!(
            "$ {} {} {}: {} {}",
            test.package,
            test.kind,
            test.name,
            shown.display(),
            run.filters.join(" ")
        );
        let started = Instant::now();
        let code = match Command::new(&test.path)
            .args(&run.filters)
            .current_dir(dir)
            .envs(test_environment(package, test, bins, &shared))
            .status()
        {
            Ok(status) => status.code().unwrap_or(-1),
            Err(e) => {
                println!("{} could not start: {e}", test.path.display());
                -1
            }
        };
        println!(
            "test executable exit {code} ({:.1} s)",
            started.elapsed().as_secs_f64()
        );
        if code != 0 {
            failures.push(format!(
                "test executable {} {} {} FAILED (exit {code})",
                test.package, test.kind, test.name
            ));
        }
    }
    failures.extend(
        chosen
            .missing
            .iter()
            .map(|missing| format!("test FAILED, not built: {missing}")),
    );
    println!(
        "test executables: {} run, {} failed or not built",
        chosen.runs.len(),
        failures.len()
    );
    for failure in &failures {
        println!("{failure}");
    }
    Ok(i32::from(!failures.is_empty()))
}

/// What every test gets alike: the cargo that runs the check, the library
/// search path, and the cargo config's `[env]`, as cargo gives them.
fn run_env(built: &Built, cargo: &Cargo) -> Result<RunEnv, String> {
    let config_file = cargo.root.join(CARGO_CONFIG);
    let config = if config_file.is_file() {
        config_env(&read(&config_file)?, &cargo.root, |name| {
            std::env::var_os(name).is_some()
        })
        .map_err(|e| e.to_string())?
    } else {
        Vec::new()
    };
    // macOS's own defaults, which a set value replaces; cargo adds them
    // when none is set.
    let fallback: Vec<PathBuf> = if cfg!(target_os = "macos") {
        std::env::var_os("HOME")
            .map(|home| PathBuf::from(home).join("lib"))
            .into_iter()
            .chain(["/usr/local/lib".into(), "/usr/lib".into()])
            .collect()
    } else {
        Vec::new()
    };
    let existing = std::env::var_os(DYLIB_VAR);
    Ok(RunEnv {
        cargo: std::env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo")),
        dylib_path: dylib_search_path(
            &built.native_dirs,
            &cargo.target.join("debug"),
            existing.as_deref(),
            &fallback,
        ),
        config,
    })
}

/// Judges every crate's count in the clippy log the full check wrote, which
/// linted every crate of the Cargo workspace; runs nothing.
fn judge_log(args: &Args, ws: &Workspace, lints: &Lints) -> Result<u8, String> {
    let file = args.clippy_log.as_ref().ok_or("judge needs --clippy-log")?;
    let log = read(file)?;
    let every: BTreeSet<String> = ws.crates.iter().map(|krate| krate.name.clone()).collect();
    let gone = gone_crates(lints.at_base.iter().map(|(_, name)| name), ws);
    let (now, rose) = lint_counts(args, ws, &every, &log, &lints.before, &lints.at_base, &gone)?;
    if rose {
        return Ok(EXIT_FAILED);
    }
    written_after_a_pass(args, lints, &now, &gone)?;
    Ok(EXIT_CLEAN)
}

/// With `--write-baselines`, writes the counts `now` into the baselines,
/// the carried rows with them. Called only after a passing verdict.
fn written_after_a_pass(
    args: &Args,
    lints: &Lints,
    now: &BTreeMap<String, usize>,
    gone: &BTreeSet<String>,
) -> Result<(), String> {
    if args.write_baselines {
        let after = updated_baselines(&lints.before, now, gone);
        write(&lints.file, &baselines_text(&after))?;
        println!(
            "baselines written: total {} -> {}",
            lints.before.total, after.total
        );
    }
    Ok(())
}

/// The linted crates' counts (and those no crate owns), printed and
/// judged; `true` when one rose. `at_base` holds the crates at the base,
/// each folder with its name, and `gone` those of them the change removed.
fn lint_counts(
    args: &Args,
    ws: &Workspace,
    selected: &BTreeSet<String>,
    log: &str,
    before: &Baselines,
    at_base: &[(PathBuf, String)],
    gone: &BTreeSet<String>,
) -> Result<(BTreeMap<String, usize>, bool), String> {
    let counts = counts_by_crate(log, ws);
    let now: BTreeMap<String, usize> = selected
        .iter()
        .chain(counts.keys().filter(|name| *name == NO_CRATE))
        .map(|name| (name.clone(), counts.get(name).copied().unwrap_or(0)))
        .collect();
    for (name, count) in &now {
        let was = before.crates.get(name).copied().unwrap_or(0);
        println!("clippy unique warnings {name} {count} (baseline {was})");
    }
    // A moved crate clippy did not lint, and that is not gone, cannot be
    // counted: it is left out, which judges the move more strictly.
    let moved: Vec<BTreeSet<String>> = moved(&args.base, at_base, ws)?
        .into_iter()
        .map(|pool| {
            pool.into_iter()
                .filter(|name| selected.contains(name) || gone.contains(name))
                .collect::<BTreeSet<String>>()
        })
        .filter(|pool| !pool.is_empty())
        .collect();
    for pool in &moved {
        let names: Vec<&str> = pool.iter().map(String::as_str).collect();
        println!("moved between: {}", names.join(", "));
    }
    match judge(before, &now, &moved) {
        Ok(()) => {
            println!("lint counts: none rose");
            Ok((now, false))
        }
        Err(rose) => {
            for line in rose {
                println!("LINT COUNT ROSE: {line}");
            }
            Ok((now, true))
        }
    }
}

/// The pools of crates whose files a rename moved from one to another since
/// `base`. Only a file kept nearly whole (90% alike) counts as moved.
fn moved(
    base: &str,
    at_base: &[(PathBuf, String)],
    ws: &Workspace,
) -> Result<Vec<BTreeSet<String>>, String> {
    let renames = renamed_files(&git(&[
        "diff",
        "-M90%",
        "--name-status",
        "-z",
        base,
        "HEAD",
    ])?);
    Ok(moved_crates(&renames, at_base, ws))
}

/// The crates at `base`, each folder with its name, from its root
/// manifest's members and their manifests.
fn crates_at_base(base: &str) -> Vec<(PathBuf, String)> {
    let Some(manifest) = show(base, "Cargo.toml") else {
        return Vec::new();
    };
    workspace_members(&manifest)
        .into_iter()
        .filter_map(|member| {
            let path = member.join("Cargo.toml");
            let name = show(base, &path.to_string_lossy()).and_then(|m| package_name(&m))?;
            Some((member, name))
        })
        .collect()
}

/// The changed files since `base`, a rename as a removal and an addition,
/// with the root manifest's and lock's text on both sides.
fn changes(base: &str) -> Result<Vec<Change>, String> {
    let names = git(&["diff", "--name-only", "--no-renames", "-z", base, "HEAD"])?;
    Ok(changed_files(&names)
        .into_iter()
        .map(|path| {
            let layout = LAYOUT_FILES.iter().any(|file| path == Path::new(file));
            let text = |rev: &str| layout.then(|| show(rev, &path.to_string_lossy())).flatten();
            Change {
                before: text(base),
                after: text("HEAD"),
                path,
            }
        })
        .collect())
}

fn workspace(root: &Path) -> Result<Cargo, String> {
    let metadata = output(
        Command::new("cargo")
            .args(["metadata", "--no-deps", "--format-version", "1"])
            .current_dir(root),
    )?;
    let value = serde_json::from_str::<serde_json::Value>(&metadata).ok();
    let field = |name: &str| {
        value
            .as_ref()
            .and_then(|value| value.get(name)?.as_str().map(PathBuf::from))
    };
    // Cargo's own root, as its manifest paths spell it.
    let cargo_root = field("workspace_root").unwrap_or_else(|| root.to_path_buf());
    let target = field("target_directory").unwrap_or_else(|| cargo_root.join("target"));
    let ws = workspace_from_metadata(&metadata, &cargo_root).map_err(|e| e.to_string())?;
    Ok(Cargo {
        ws,
        root: cargo_root,
        target,
        metadata,
    })
}

/// A file's text at `rev`, or `None` where it did not exist.
fn show(rev: &str, path: &str) -> Option<String> {
    git(&["show", &format!("{rev}:{path}")]).ok()
}

fn git(args: &[&str]) -> Result<String, String> {
    output(Command::new("git").args(args))
}

/// A command's standard output; an error when it fails.
fn output(command: &mut Command) -> Result<String, String> {
    let done = command
        .output()
        .map_err(|e| format!("{command:?} could not start: {e}"))?;
    if !done.status.success() {
        return Err(format!(
            "{command:?} failed ({}): {}",
            done.status,
            String::from_utf8_lossy(&done.stderr).trim()
        ));
    }
    String::from_utf8(done.stdout).map_err(|e| format!("{command:?} printed no text: {e}"))
}

/// Runs a command at the root with this process's output; its exit code.
fn inherited(command: &CommandLine, root: &Path) -> Result<i32, String> {
    let status = Command::new(&command.program)
        .args(&command.args)
        .current_dir(root)
        .status()
        .map_err(|e| format!("{command} could not start: {e}"))?;
    Ok(status.code().unwrap_or(-1))
}

/// Runs the build at the root and keeps its standard output, cargo's JSON
/// lines; what it says of its work (`Compiling …`, the diagnostics) goes to
/// this process's own error stream. Its exit code and the JSON.
fn build(command: &CommandLine, root: &Path) -> Result<(i32, String), String> {
    let done = Command::new(&command.program)
        .args(&command.args)
        .current_dir(root)
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .output()
        .map_err(|e| format!("{command} could not start: {e}"))?;
    let json =
        String::from_utf8(done.stdout).map_err(|e| format!("{command} printed no text: {e}"))?;
    Ok((done.status.code().unwrap_or(-1), json))
}

/// Runs a command at the root and keeps what it printed, both streams; its
/// exit code.
fn captured(command: &CommandLine, root: &Path) -> Result<(i32, String), String> {
    let done = Command::new(&command.program)
        .args(&command.args)
        .current_dir(root)
        .output()
        .map_err(|e| format!("{command} could not start: {e}"))?;
    let mut log = String::from_utf8_lossy(&done.stdout).into_owned();
    log.push_str(&String::from_utf8_lossy(&done.stderr));
    Ok((done.status.code().unwrap_or(-1), log))
}

fn read(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("reading {}: {e}", path.display()))
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    std::fs::write(path, text).map_err(|e| format!("writing {}: {e}", path.display()))
}
