//! `affected`: the check after a change. It reads the change from git and
//! the Cargo workspace from `cargo metadata`, then prints or runs the steps
//! its verdict plans and judges clippy's counted warnings against the
//! baselines. It builds once, `cargo test --workspace --no-run`, with the
//! workspace's own features, then the binaries test-support's helpers give
//! the tests (`HELPER_BUILDS`), each copied into the run's own folder
//! (`target/affected-bins/<run>`), which every test gets in
//! `HELMSMITH_TEST_PREBUILT_BINS`: the helpers then run no cargo. It runs
//! the selected test executables from that build itself, as `cargo test`
//! would run them: `--jobs` of them side by side (4 unless it says), the
//! longest a run before recorded first, each one's output held back and
//! printed whole when it ends, and every minute the ones still running
//! named with their time so far. `--jobs 1` runs them one after another in
//! the build's order, their output not held back. Whatever `--jobs` says,
//! the ones the config's `solo` names run last, one at a time. `run --all`
//! checks every crate, whatever changed.
//!
//! `affected print --base <rev> [--layout-changes full|affected]`
//! `affected run --base <rev> --baselines <file> [--layout-changes …] [--write-baselines] [--jobs <n>]`
//! `affected run --all --baselines <file> [--jobs <n>]`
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
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use affected::{
    alone_runs, baselines_text, carried_baselines, changed_files, chosen_tests, config_env,
    counts_by_crate, dylib_search_path, every_crate, gone_crates, judge, longest_first,
    moved_crates, package_name, packages_from_metadata, parse_args, plan_commands, read_baselines,
    read_build, read_config, renamed_files, renamed_in_place, run_id, side_by_side,
    stale_bin_folders, test_environment, timing_key, updated_baselines, verdict,
    workspace_from_metadata, workspace_members, Action, Args, Baselines, Built, Change,
    CommandLine, HelperBuild, PackageEnv, RunEnv, SoloTest, Step, TestRun, TestSelection, Timings,
    Verdict, Workspace, DYLIB_VAR, EXIT_CLEAN, EXIT_FAILED, EXIT_FULL, EXIT_TOOL, NO_CRATE,
    PREBUILT_FOLDER, TIMINGS_FILE, USAGE,
};

/// The check's config, from the repository's root.
const CONFIG: &str = "tools/affected/affected.toml";

/// The root files whose text the verdict reads, before and after.
const LAYOUT_FILES: [&str; 2] = ["Cargo.toml", "Cargo.lock"];

/// The cargo config whose `[env]` cargo gives every program it runs, from
/// Cargo's root.
const CARGO_CONFIG: &str = ".cargo/config.toml";

/// How long a run waits, after a test executable ended, for the end of its
/// held-back output: a process it started and left running may hold it
/// open.
const OUTPUT_GRACE: Duration = Duration::from_secs(5);

/// How often a run with more than one job says which test executables
/// still run, and for how long: a hung one prints nothing else.
const STILL_RUNNING_EVERY: Duration = Duration::from_secs(60);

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
    let verdict = if args.all {
        println!("affected: every crate, whatever changed (--all)");
        every_crate(ws)
    } else {
        let changes = changes(&args.base)?;
        println!(
            "affected: {} changed files from {} to HEAD",
            changes.len(),
            args.base
        );
        verdict(ws, &config, &changes, args.layout)
    };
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
        Some(lints) => run(args, &root, &cargo, &steps, &lints, &config.solo),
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
/// baselines. The test executables `solo` names run alone.
fn run(
    args: &Args,
    root: &Path,
    cargo: &Cargo,
    steps: &[Step],
    lints: &Lints,
    solo: &[SoloTest],
) -> Result<u8, String> {
    let mut failed = false;
    // `None` until the build passed: a failed build runs no test.
    let mut built: Option<Built> = None;
    let mut clippy_log = None;
    // The run's own folder of prebuilt binaries, once a helper's build
    // made it.
    let mut prebuilt: Option<PathBuf> = None;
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
            Step::Helper(helper) => {
                let folder = prebuilt.get_or_insert_with(|| run_folder(cargo));
                helper_build(*helper, root, cargo, folder)?
            }
            Step::Tests(selection) => run_tests(
                selection,
                built.as_ref(),
                cargo,
                args.jobs,
                solo,
                prebuilt.as_deref(),
            )?,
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

/// Runs the selected test executables of the build, each in its package's
/// folder with what `cargo test` would give it, all of them whatever fails:
/// `jobs` side by side, the longest a run before recorded first, each one's
/// output printed whole when it ends; or, at one job, one after another in
/// the build's order, their output not held back. Those `solo` names run
/// after all the others, one at a time. Then it records each one's time
/// and names each failure again. Its exit code: 1 when one failed or was
/// not built, else 0. An entry of `solo` the build made no test executable
/// for is an error, before any runs.
fn run_tests(
    selection: &TestSelection,
    built: Option<&Built>,
    cargo: &Cargo,
    jobs: usize,
    solo: &[SoloTest],
    prebuilt: Option<&Path>,
) -> Result<i32, String> {
    let Some(built) = built else {
        println!("test FAILED, not run: the build failed, so no test executable ran");
        return Ok(1);
    };
    let chosen = chosen_tests(selection, built);
    let alone = alone_runs(solo, built, &chosen.runs).map_err(|e| e.to_string())?;
    let packages = packages_from_metadata(&cargo.metadata).map_err(|e| e.to_string())?;
    let shared = run_env(built, cargo, prebuilt)?;
    let ready = chosen
        .runs
        .iter()
        .map(|run| ready(run, &packages, built, &shared, cargo))
        .collect::<Result<Vec<Ready>, String>>()?;
    let timings_file = cargo.target.join(TIMINGS_FILE);
    let mut timings = std::fs::read_to_string(&timings_file)
        .map(|text| Timings::read(&text))
        .unwrap_or_default();
    let codes = if jobs == 1 {
        one_at_a_time(&ready, &alone, &mut timings)
    } else {
        let order = longest_first(&chosen.runs, &timings);
        side_by_side_then_alone(&ready, &order, &alone, jobs, &mut timings)
    };
    write_timings(&timings_file, &timings);
    let mut failures: Vec<String> = ready
        .iter()
        .zip(&codes)
        .filter(|(_, code)| **code != 0)
        .map(|(test, code)| {
            let test = &test.run.executable;
            format!(
                "test executable {} {} {} FAILED (exit {code})",
                test.package, test.kind, test.name
            )
        })
        .collect();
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

/// Says which of `indexes` (into `ready`) run alone next, when any do.
fn say_alone(ready: &[Ready], indexes: &[usize]) {
    if indexes.is_empty() {
        return;
    }
    let names: Vec<String> = indexes
        .iter()
        .map(|&index| timing_key(ready[index].run))
        .collect();
    println!("alone, after the rest: {}", names.join(", "));
}

/// Runs `ready` one after another in the build's order, those `alone`
/// marks last, their output not held back; each one's exit code, in
/// `ready`'s order.
fn one_at_a_time(ready: &[Ready], alone: &[bool], timings: &mut Timings) -> Vec<i32> {
    let (rest, last): (Vec<usize>, Vec<usize>) = (0..ready.len()).partition(|&i| !alone[i]);
    let mut codes = vec![-1; ready.len()];
    for (position, &index) in rest.iter().chain(&last).enumerate() {
        if position == rest.len() {
            say_alone(ready, &last);
        }
        let test = &ready[index];
        println!("{}", test.header);
        let started = Instant::now();
        codes[index] = inherited_test(test);
        let seconds = started.elapsed().as_secs_f64();
        println!("test executable exit {} ({seconds:.1} s)", codes[index]);
        timings.record(test.run, seconds);
    }
    codes
}

/// Runs `ready` in `order` (indexes into it), `jobs` side by side, then
/// those `alone` marks one at a time, each one's output printed whole when
/// it ends; each one's exit code, in `ready`'s order.
fn side_by_side_then_alone(
    ready: &[Ready],
    order: &[usize],
    alone: &[bool],
    jobs: usize,
    timings: &mut Timings,
) -> Vec<i32> {
    let (pool, last): (Vec<usize>, Vec<usize>) = order.iter().partition(|&&i| !alone[i]);
    let mut codes = vec![-1; ready.len()];
    held_back_runs(ready, &pool, jobs, timings, &mut codes);
    say_alone(ready, &last);
    held_back_runs(ready, &last, 1, timings, &mut codes);
    codes
}

/// Runs the `indexes` of `ready`, in that order, `jobs` at once, keeping
/// each one's time and exit code.
fn held_back_runs(
    ready: &[Ready],
    indexes: &[usize],
    jobs: usize,
    timings: &mut Timings,
    codes: &mut [i32],
) {
    let ordered: Vec<&Ready> = indexes.iter().map(|&index| &ready[index]).collect();
    side_by_side(
        jobs,
        &ordered,
        |test| captured_test(test),
        |position, ran| {
            let index = indexes[position];
            print!("{}", ran.block(&ready[index].header));
            timings.record(ready[index].run, ran.seconds);
            codes[index] = ran.code;
        },
        STILL_RUNNING_EVERY,
        |running| {
            for (position, so_far) in running {
                println!(
                    "still running: {} ({} s)",
                    timing_key(ready[indexes[*position]].run),
                    so_far.as_secs()
                );
            }
        },
    );
}

/// One test executable ready to run: the run, its package's folder, what
/// it is given, and the line that names it.
struct Ready<'a> {
    run: &'a TestRun,
    dir: PathBuf,
    envs: Vec<(String, OsString)>,
    header: String,
}

fn ready<'a>(
    run: &'a TestRun,
    packages: &BTreeMap<String, PackageEnv>,
    built: &Built,
    shared: &RunEnv,
    cargo: &Cargo,
) -> Result<Ready<'a>, String> {
    let test = &run.executable;
    let package = packages
        .get(&test.package)
        .ok_or_else(|| format!("cargo metadata has no package {}", test.package))?;
    let dir = package
        .manifest_path
        .parent()
        .unwrap_or(&cargo.root)
        .to_path_buf();
    let bins = built.bins.get(&test.package).map_or(&[][..], Vec::as_slice);
    let shown = test.path.strip_prefix(&cargo.root).unwrap_or(&test.path);
    Ok(Ready {
        run,
        dir,
        envs: test_environment(package, test, bins, shared),
        header: format!(
            "$ {} {} {}: {} {}",
            test.package,
            test.kind,
            test.name,
            shown.display(),
            run.filters.join(" ")
        ),
    })
}

fn test_command(test: &Ready) -> Command {
    let mut command = Command::new(&test.run.executable.path);
    command
        .args(&test.run.filters)
        .current_dir(&test.dir)
        .envs(test.envs.iter().map(|(name, value)| (name, value)));
    command
}

/// Runs a test executable with this process's output; its exit code, -1
/// when a signal ended it, it could not start or the run lost track of it.
fn inherited_test(test: &Ready) -> i32 {
    let waited = match test_command(test).spawn() {
        Ok(mut child) => child.wait().map_err(|e| lost_track(test, &e)),
        Err(e) => Err(could_not_start(test, &e)),
    };
    match waited {
        Ok(status) => status.code().unwrap_or(-1),
        Err(said) => {
            println!("{said}");
            -1
        }
    }
}

fn could_not_start(test: &Ready, e: &std::io::Error) -> String {
    format!(
        "{} could not start: {e}",
        test.run.executable.path.display()
    )
}

/// Said when waiting for a test executable that started failed: whether
/// it ended, and how, is not known.
fn lost_track(test: &Ready, e: &std::io::Error) -> String {
    format!(
        "lost track of {} after it started: {e}",
        test.run.executable.path.display()
    )
}

/// A test executable's run with its output held back.
struct Ran {
    /// Its exit code; -1 when a signal ended it, it could not start or
    /// the run lost track of it.
    code: i32,
    /// Both its streams, as it wrote them, through one pipe.
    output: Vec<u8>,
    /// What the run adds: it could not start, the run lost track of it,
    /// or its output stayed open.
    note: Option<String>,
    /// From its start to its exit, without the wait for its output.
    seconds: f64,
}

impl Ran {
    /// The whole block printed for it: the line that names it, its output,
    /// the run's note, and its exit with its seconds.
    fn block(&self, header: &str) -> String {
        let mut output = String::from_utf8_lossy(&self.output).into_owned();
        if !output.is_empty() && !output.ends_with('\n') {
            output.push('\n');
        }
        let note = self
            .note
            .as_ref()
            .map_or_else(String::new, |note| format!("{note}\n"));
        format!(
            "{header}\n{output}{note}test executable exit {} ({:.1} s)\n",
            self.code, self.seconds
        )
    }
}

/// Runs a test executable with both its streams held back in one pipe, so
/// they keep the order it wrote them in. After it ends, the run waits at
/// most [`OUTPUT_GRACE`] for the pipe's end: a process it left running may
/// hold it open, and is not waited for.
fn captured_test(test: &Ready) -> Ran {
    let started = Instant::now();
    held_back(test, started).unwrap_or_else(|e| Ran {
        code: -1,
        output: Vec::new(),
        note: Some(could_not_start(test, &e)),
        seconds: started.elapsed().as_secs_f64(),
    })
}

/// The run of a test executable that started; an error only when it could
/// not start.
fn held_back(test: &Ready, started: Instant) -> std::io::Result<Ran> {
    let (mut reader, writer) = std::io::pipe()?;
    let mut child = {
        let mut command = test_command(test);
        command.stdout(writer.try_clone()?).stderr(writer);
        command.spawn()?
        // The command, and with it this process's ends of the pipe, is
        // dropped here: the pipe ends when the test's own ends close.
    };
    let (chunks, received) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buffer = [0; 8192];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => {
                    if chunks.send(buffer[..read].to_vec()).is_err() {
                        break;
                    }
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
    });
    let (code, lost) = match child.wait() {
        Ok(status) => (status.code().unwrap_or(-1), None),
        Err(e) => (-1, Some(lost_track(test, &e))),
    };
    let seconds = started.elapsed().as_secs_f64();
    let mut output = Vec::new();
    let deadline = Instant::now() + OUTPUT_GRACE;
    let held_open = loop {
        match received.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(chunk) => output.extend(chunk),
            Err(RecvTimeoutError::Disconnected) => break None,
            Err(RecvTimeoutError::Timeout) => {
                break Some(format!(
                    "its output was still open {} s after it ended: a process it started \
                     holds it, and what that prints is not shown",
                    OUTPUT_GRACE.as_secs()
                ))
            }
        }
    };
    let note = match (lost, held_open) {
        (Some(lost), Some(open)) => Some(format!("{lost}\n{open}")),
        (lost, open) => lost.or(open),
    };
    Ok(Ran {
        code,
        output,
        note,
        seconds,
    })
}

/// Writes the timings for the next run, whole: into a file of this
/// process's own beside it, then renamed over it, so a run killed while
/// writing, or another run's write, never leaves it half written. The run
/// does not depend on them: a failure is said, never a failure of the run.
fn write_timings(file: &Path, timings: &Timings) {
    let mut name = file.file_name().unwrap_or_default().to_owned();
    name.push(format!(".{}.tmp", std::process::id()));
    let temporary = file.with_file_name(name);
    let written = file
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&temporary, timings.text()))
        .and_then(|()| std::fs::rename(&temporary, file));
    if let Err(e) = written {
        // What it wrote, if anything, is of no use now.
        std::fs::remove_file(&temporary).ok();
        println!("test timings not written to {}: {e}", file.display());
    }
}

/// This run's folder of prebuilt binaries, made empty, after the folders
/// earlier runs left beside it are removed: each by its exact path in the
/// build folder, and only a name shaped as a run's ([`stale_bin_folders`]).
/// A failure is said: the helpers then find no binary there and fail their
/// tests, never building one instead.
fn run_folder(cargo: &Cargo) -> PathBuf {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    let id = run_id(seconds, std::process::id());
    let parent = cargo.target.join(PREBUILT_FOLDER);
    let names: Vec<String> = std::fs::read_dir(&parent)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    for stale in stale_bin_folders(&names, &id) {
        let old = parent.join(stale);
        if let Err(e) = std::fs::remove_dir_all(&old) {
            println!(
                "an earlier run's binaries not removed from {}: {e}",
                old.display()
            );
        }
    }
    let folder = parent.join(id);
    if let Err(e) = std::fs::create_dir_all(&folder) {
        println!(
            "the folder for the tests' binaries not made at {}: {e}",
            folder.display()
        );
    }
    folder
}

/// Builds a helper's binary at the root, then copies it into the run's
/// folder of prebuilt binaries, where cargo never replaces it; its exit
/// code: the build's, or 1 when the copy failed.
fn helper_build(
    helper: HelperBuild,
    root: &Path,
    cargo: &Cargo,
    folder: &Path,
) -> Result<i32, String> {
    let command = CommandLine {
        program: "cargo".to_owned(),
        args: helper.args.iter().map(|arg| (*arg).to_owned()).collect(),
    };
    let code = inherited(&command, root)?;
    if code != 0 {
        return Ok(code);
    }
    let file = format!("{}{}", helper.bin, std::env::consts::EXE_SUFFIX);
    let from = cargo.target.join("debug").join(&file);
    let to = folder.join(&file);
    match std::fs::copy(&from, &to) {
        Ok(_) => {
            println!("copied for the tests: {}", to.display());
            Ok(0)
        }
        Err(e) => {
            println!(
                "{} not copied for the tests to {}: {e}",
                from.display(),
                to.display()
            );
            Ok(1)
        }
    }
}

/// What every test gets alike: the cargo that runs the check, the library
/// search path, the cargo config's `[env]`, as cargo gives them, and the
/// run's folder of prebuilt binaries.
fn run_env(built: &Built, cargo: &Cargo, prebuilt: Option<&Path>) -> Result<RunEnv, String> {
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
        prebuilt_bins: prebuilt.map(Path::to_path_buf),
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
