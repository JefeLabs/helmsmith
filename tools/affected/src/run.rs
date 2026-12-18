//! What the check runs after a verdict, and the pieces of its command line
//! and of git's answers it reads. Running the commands is `main.rs`'s.

use std::collections::BTreeSet;
use std::fmt;
use std::path::{Path, PathBuf};

use crate::set::{owner, Config, FullReason, LayoutRule, TestTarget, Verdict, Workspace};

/// Every command ran and passed, and no lint count rose.
pub const EXIT_CLEAN: u8 = 0;
/// A command failed or a lint count rose.
pub const EXIT_FAILED: u8 = 1;
/// The check could not read its inputs or its arguments.
pub const EXIT_TOOL: u8 = 2;
/// The change asks for the full check; nothing was run.
pub const EXIT_FULL: u8 = 3;

/// The lints the full check keeps as counted warnings, as it gives them;
/// every other lint denies.
const COUNTED_LINTS: [&str; 6] = [
    "--force-warn=clippy::unwrap_used",
    "--force-warn=clippy::expect_used",
    "--force-warn=clippy::missing_errors_doc",
    "--force-warn=clippy::too_many_lines",
    "--force-warn=clippy::cognitive_complexity",
    "--force-warn=clippy::cast_possible_wrap",
];

/// How many test executables a run runs side by side unless `--jobs` says.
pub const DEFAULT_JOBS: usize = 4;

/// A binary test-support's helpers give the tests, and the cargo build
/// that makes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HelperBuild {
    /// The binary's name, in `target/debug`.
    pub bin: &'static str,
    /// The build's arguments after `cargo`.
    pub args: &'static [&'static str],
}

/// The binaries test-support's helpers give the tests (`daemon_bin()` and
/// `fake_ssh_bin()` in `tools/test-support/src/lib.rs`), each with the
/// cargo build they run when not given one, word for word: the same
/// package, binary, features and profile. Run after the one build and
/// before the tests, each binary is then copied into the run's own folder
/// ([`PREBUILT_FOLDER`]), which the tests are given in
/// [`PREBUILT_BINS_VAR`]: the helpers take them from there and run no
/// cargo, so no build replaces a binary a test is starting. A test in
/// `tests/run.rs` holds these to test-support's own.
pub const HELPER_BUILDS: [HelperBuild; 2] = [
    HelperBuild {
        bin: "smithagentsd",
        args: &[
            "build",
            "--quiet",
            "-p",
            "helmsmith-runtime",
            "--bin",
            "smithagentsd",
        ],
    },
    HelperBuild {
        bin: "fake-ssh",
        args: &["build", "--quiet", "-p", "fake-ssh", "--bin", "fake-ssh"],
    },
];

/// The variable that gives each test executable the run's folder of
/// prebuilt binaries: test-support's own name for it.
pub const PREBUILT_BINS_VAR: &str = "HELMSMITH_TEST_PREBUILT_BINS";

/// The folder, in the build folder, that holds each run's folder of
/// prebuilt binaries, named by [`run_id`]. Cargo never writes there.
pub const PREBUILT_FOLDER: &str = "affected-bins";

/// A run's name among [`PREBUILT_FOLDER`]'s folders: its start in seconds
/// since 1970 and its process id.
#[must_use]
pub fn run_id(seconds: u64, pid: u32) -> String {
    format!("{seconds}-{pid}")
}

/// The folders among `names` (in [`PREBUILT_FOLDER`]) that an earlier run
/// left, which a run removes: every name shaped as a [`run_id`] but
/// `current`. Any other name is never one of the run's, and is kept.
#[must_use]
pub fn stale_bin_folders<'a>(names: &[&'a str], current: &str) -> Vec<&'a str> {
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    names
        .iter()
        .copied()
        .filter(|name| *name != current)
        .filter(|name| {
            name.split_once('-')
                .is_some_and(|(seconds, pid)| digits(seconds) && digits(pid))
        })
        .collect()
}

/// The protocol's check of the web side's generated types, which no test
/// runs: every check runs it last.
const PROTOCOL_CHECK: [&str; 6] = ["run", "-q", "-p", "contractgen", "--", "check"];

/// One command to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandLine {
    pub program: String,
    pub args: Vec<String>,
}

impl CommandLine {
    fn cargo<'a>(args: impl IntoIterator<Item = &'a str>) -> Self {
        Self {
            program: "cargo".to_owned(),
            args: args.into_iter().map(String::from).collect(),
        }
    }
}

impl fmt::Display for CommandLine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.program)?;
        for arg in &self.args {
            write!(f, " {arg}")?;
        }
        Ok(())
    }
}

/// The test executables a check runs from its one build: every one of the
/// selected packages, then each always-run target whose package is not
/// selected (a selected package's whole run holds it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestSelection {
    pub packages: BTreeSet<String>,
    pub always: Vec<TestTarget>,
}

impl fmt::Display for TestSelection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let packages: Vec<&str> = self.packages.iter().map(String::as_str).collect();
        if packages.is_empty() {
            write!(f, "the test executables of no selected package")?;
        } else {
            write!(f, "the test executables of {}", packages.join(" "))?;
        }
        for (index, target) in self.always.iter().enumerate() {
            write!(
                f,
                "{}{}",
                if index == 0 { "; then " } else { "; " },
                target.package
            )?;
            if let Some(test) = &target.test {
                write!(f, " --test {test}")?;
            }
            if !target.filters.is_empty() {
                write!(f, " -- {}", target.filters.join(" "))?;
            }
        }
        Ok(())
    }
}

/// One step of a check, in the order it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// A command run at the root with the check's own output.
    Command(CommandLine),
    /// The one build of every test target, with the Cargo workspace's
    /// features: its JSON lines name each test executable.
    Build(CommandLine),
    /// A binary test-support's helpers give the tests, built at the root
    /// and copied into the run's folder of prebuilt binaries.
    Helper(HelperBuild),
    /// The test executables the build made, run side by side (`--jobs`).
    Tests(TestSelection),
    /// clippy over the whole Cargo workspace: its output is kept, and every
    /// crate's count judged.
    Lint(CommandLine),
}

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Command(command) | Self::Build(command) | Self::Lint(command) => {
                write!(f, "{command}")
            }
            Self::Helper(helper) => {
                write!(f, "{}", CommandLine::cargo(helper.args.iter().copied()))
            }
            Self::Tests(selection) => write!(f, "{selection}"),
        }
    }
}

/// The steps of a check after `verdict`, in order: `cargo fmt`; ONE build
/// of every test target of the Cargo workspace (`cargo test --workspace
/// --no-run`); the builds of test-support's helpers' binaries, each copied
/// for the tests ([`HELPER_BUILDS`]);
/// the selected packages' test executables and the always-run targets',
/// from that build; the doc tests; clippy over the workspace; the
/// protocol's check. No cargo `test` or `clippy` names a package: a `-p`
/// list resolves other Cargo features than the workspace, so each new list
/// would build again. A full verdict plans nothing: the caller says the
/// full check is needed.
#[must_use]
pub fn plan_commands(verdict: &Verdict, config: &Config) -> Vec<Step> {
    let packages = match verdict {
        Verdict::Full(_) => return Vec::new(),
        Verdict::Crates(crates) => crates.clone(),
        Verdict::Nothing => BTreeSet::new(),
    };
    let always = config
        .always
        .iter()
        .filter(|target| !packages.contains(&target.package))
        .cloned()
        .collect();
    let mut steps = vec![
        Step::Command(CommandLine::cargo(["fmt", "--all", "--check"])),
        Step::Build(CommandLine::cargo([
            "test",
            "--workspace",
            "--no-run",
            "--message-format=json-render-diagnostics",
        ])),
    ];
    // After the one build, which puts its own feature set's daemon in the
    // build folder: the helpers' then stays there through the tests.
    steps.extend(HELPER_BUILDS.map(Step::Helper));
    steps.extend([
        Step::Tests(TestSelection { packages, always }),
        // Warm, the whole workspace's doc tests compiled nothing and took
        // about 6 s: no `-p` list is worth its other features.
        Step::Command(CommandLine::cargo(["test", "--workspace", "--doc"])),
        Step::Lint(CommandLine::cargo(
            [
                "clippy",
                "--workspace",
                "--all-targets",
                "--message-format=short",
                "--",
                "-D",
                "warnings",
            ]
            .into_iter()
            .chain(COUNTED_LINTS),
        )),
        Step::Command(CommandLine::cargo(PROTOCOL_CHECK)),
    ]);
    steps
}

impl fmt::Display for FullReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Lock => write!(f, "Cargo.lock changed"),
            Self::WorkspaceManifest => write!(f, "the root Cargo.toml changed"),
            Self::BuildScript(path) => write!(f, "the build script {} changed", path.display()),
            Self::Toolchain => write!(f, "the toolchain file changed"),
            Self::CargoConfig => write!(f, "a Cargo config changed"),
            Self::CheckTool => write!(f, "the check tool itself changed"),
            Self::UnknownFile(path) => write!(
                f,
                "{} is outside every crate, and no reader or ignore pattern names it",
                path.display()
            ),
        }
    }
}

/// The files of `git diff --name-only -z`.
#[must_use]
pub fn changed_files(name_only: &str) -> Vec<PathBuf> {
    name_only
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .collect()
}

/// The renamed files of `git diff -M --name-status -z`, as `(from, to)`.
#[must_use]
pub fn renamed_files(name_status: &str) -> Vec<(PathBuf, PathBuf)> {
    let mut fields = name_status.split('\0').filter(|field| !field.is_empty());
    let mut renames = Vec::new();
    while let Some(status) = fields.next() {
        // A rename or a copy names two paths; every other status one.
        if status.starts_with('R') || status.starts_with('C') {
            let (Some(from), Some(to)) = (fields.next(), fields.next()) else {
                break;
            };
            if status.starts_with('R') {
                renames.push((PathBuf::from(from), PathBuf::from(to)));
            }
        } else {
            fields.next();
        }
    }
    renames
}

/// Files every crate has, near-empty in a new one: git pairs a deleted
/// crate's with a new crate's, though no code moved. Never a move.
const BOILERPLATE: [&str; 5] = ["Cargo.toml", "build.rs", "lib.rs", "main.rs", "mod.rs"];

/// The pools of a move: for each renamed file whose crate at the base
/// (`at_base`: each crate's folder and name then) is another crate now, the
/// two crates are joined, and each group of crates joined this way is one
/// pool, in order. A rename of a [`BOILERPLATE`] file, or from or to a file
/// no crate holds, joins nothing. Every crate in no pool is judged alone.
#[must_use]
pub fn moved_crates(
    renames: &[(PathBuf, PathBuf)],
    at_base: &[(PathBuf, String)],
    ws: &Workspace,
) -> Vec<BTreeSet<String>> {
    let boilerplate = |path: &Path| {
        path.file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| BOILERPLATE.contains(&name))
    };
    let mut pools: Vec<BTreeSet<String>> = Vec::new();
    for (from, to) in renames {
        if boilerplate(from) || boilerplate(to) {
            continue;
        }
        let left = at_base
            .iter()
            .filter(|(dir, _)| from.starts_with(dir))
            .max_by_key(|(dir, _)| dir.components().count())
            .map(|(_, name)| name.clone());
        let joined = owner(ws, to).map(|krate| krate.name.clone());
        let (Some(left), Some(joined)) = (left, joined) else {
            continue;
        };
        if left == joined {
            continue;
        }
        // The pools either crate is in, merged with both.
        let mut pool: BTreeSet<String> = [left, joined].into();
        pools.retain(|other| {
            let meets = !other.is_disjoint(&pool);
            if meets {
                pool.extend(other.iter().cloned());
            }
            !meets
        });
        pools.push(pool);
    }
    pools.sort();
    pools
}

/// The folders `workspace.members` lists in a root `Cargo.toml`. A pattern
/// cannot be read without the files it matched: it is left out, so its
/// crates are judged alone.
#[must_use]
pub fn workspace_members(manifest: &str) -> Vec<PathBuf> {
    let Ok(value) = toml::from_str::<toml::Value>(manifest) else {
        return Vec::new();
    };
    value
        .get("workspace")
        .and_then(|workspace| workspace.get("members"))
        .and_then(toml::Value::as_array)
        .map(|members| {
            members
                .iter()
                .filter_map(toml::Value::as_str)
                .filter(|member| !member.contains(['*', '?', '[']))
                .map(PathBuf::from)
                .collect()
        })
        .unwrap_or_default()
}

/// The `[package]` name of a crate's `Cargo.toml`.
#[must_use]
pub fn package_name(manifest: &str) -> Option<String> {
    let value = toml::from_str::<toml::Value>(manifest).ok()?;
    value
        .get("package")?
        .get("name")?
        .as_str()
        .map(String::from)
}

/// What the check is asked to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Print the verdict and the commands it plans.
    Print,
    /// Run them and judge the lint counts.
    Run,
    /// Judge the lint counts of a clippy log the full check wrote, every
    /// crate's; run nothing.
    Judge,
}

/// The check's arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Args {
    pub action: Action,
    /// The revision the change is measured from; with `all`, `HEAD`: no
    /// change is measured.
    pub base: String,
    pub layout: LayoutRule,
    /// The lint baselines file; `run` and `judge` need one.
    pub baselines: Option<PathBuf>,
    /// The full check's clippy log; `judge` needs one.
    pub clippy_log: Option<PathBuf>,
    /// After a passing verdict, and only then, write the measured counts
    /// into the baselines.
    pub write_baselines: bool,
    /// `run --all`: check every crate, whatever changed, with no verdict;
    /// never writes the baselines.
    pub all: bool,
    /// How many test executables `run` runs side by side, at least one.
    /// One runs them as before: one after another, in the build's order,
    /// their output not held back.
    pub jobs: usize,
}

/// How the check is called.
pub const USAGE: &str = "usage: affected print --base <rev> [--layout-changes full|affected]\n       \
     affected run --base <rev> --baselines <file> [--layout-changes full|affected] [--write-baselines] [--jobs <n>]\n       \
     affected run --all --baselines <file> [--jobs <n>]\n       \
     affected judge --clippy-log <file> --baselines <file> --base <rev> [--write-baselines]";

/// Reads the arguments after the program's name.
///
/// # Errors
///
/// What is wrong with them, in a sentence: an unknown action or flag, a flag
/// without its value or not its action's, no base, `run` or `judge` without
/// its files, a `--jobs` that is not a whole number above 0, or `--all`
/// with a base, a layout rule or `--write-baselines`.
pub fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Args, String> {
    let mut args = args.into_iter();
    let action = match args.next().as_deref() {
        Some("print") => Action::Print,
        Some("run") => Action::Run,
        Some("judge") => Action::Judge,
        Some(other) => return Err(format!("unknown action {other}")),
        None => return Err("no action given".to_owned()),
    };
    let judges = action != Action::Print;
    let mut base = None;
    let mut layout = LayoutRule::Full;
    let mut baselines = None;
    let mut clippy_log = None;
    let mut write_baselines = false;
    let mut all = false;
    let mut layout_given = false;
    let mut jobs = DEFAULT_JOBS;
    while let Some(flag) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--base" => base = Some(value()?),
            "--baselines" if judges => baselines = Some(PathBuf::from(value()?)),
            "--write-baselines" if judges => write_baselines = true,
            "--clippy-log" if action == Action::Judge => clippy_log = Some(PathBuf::from(value()?)),
            "--all" if action == Action::Run => all = true,
            "--jobs" if action == Action::Run => {
                jobs = match value()?.parse::<usize>() {
                    Ok(jobs) if jobs > 0 => jobs,
                    _ => return Err("--jobs is a whole number above 0".to_owned()),
                }
            }
            "--layout-changes" if action != Action::Judge => {
                layout_given = true;
                layout = match value()?.as_str() {
                    "full" => LayoutRule::Full,
                    "affected" => LayoutRule::Affected,
                    other => {
                        return Err(format!("--layout-changes is full or affected, not {other}"))
                    }
                }
            }
            other => return Err(format!("unknown argument {other}")),
        }
    }
    let base = if all {
        if base.is_some() || layout_given || write_baselines {
            return Err(
                "run --all measures no change: it takes no --base or --layout-changes, \
                 and never writes the baselines"
                    .to_owned(),
            );
        }
        "HEAD".to_owned()
    } else {
        base.ok_or("no --base given")?
    };
    if judges && baselines.is_none() {
        return Err("run and judge need --baselines".to_owned());
    }
    if action == Action::Judge && clippy_log.is_none() {
        return Err("judge needs --clippy-log".to_owned());
    }
    Ok(Args {
        action,
        base,
        layout,
        baselines,
        clippy_log,
        write_baselines,
        all,
        jobs,
    })
}

/// The crates renamed in place since the base, as `(old, new)`: a crate at
/// the base (`at_base`: each folder with its name then) whose folder holds
/// a crate of another name now.
#[must_use]
pub fn renamed_in_place(at_base: &[(PathBuf, String)], ws: &Workspace) -> Vec<(String, String)> {
    at_base
        .iter()
        .filter_map(|(dir, old)| {
            let now = ws.crates.iter().find(|krate| krate.dir == *dir)?;
            (now.name != *old).then(|| (old.clone(), now.name.clone()))
        })
        .collect()
}

/// The crates among `names` that the Cargo workspace no longer holds.
#[must_use]
pub fn gone_crates<'a>(
    names: impl IntoIterator<Item = &'a String>,
    ws: &Workspace,
) -> BTreeSet<String> {
    names
        .into_iter()
        .filter(|name| !ws.crates.iter().any(|krate| krate.name == **name))
        .cloned()
        .collect()
}
