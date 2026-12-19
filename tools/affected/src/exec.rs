//! The tests a check runs without `cargo test`: the executables its one
//! build made, which of them it runs, and the environment `cargo test`
//! would give each. Running them is `main.rs`'s.
//!
//! What cargo sets for a test at run time (cargo 1.100, read from a probe
//! test that listed the names it was given): `CARGO`, `CARGO_MANIFEST_DIR`,
//! `CARGO_MANIFEST_PATH`, the fourteen `CARGO_PKG_*`, the library search
//! path ([`DYLIB_VAR`]), `CARGO_BIN_EXE_<bin>` for an integration test, and
//! the cargo config's `[env]`; the working folder is the package's. What it
//! sets only while compiling (`CARGO_CRATE_NAME`, `CARGO_PRIMARY_PACKAGE`,
//! `CARGO_TARGET_TMPDIR`, `CARGO_BIN_NAME`) is in the executable already,
//! through `env!`, and never in its environment. cargo would also give a
//! package's tests what its build script sets with `rustc-env`; no build
//! script of this repository sets any (the `env` of each
//! `build-script-executed` line is empty), so none is given here.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::run::{TestSelection, PREBUILT_BINS_VAR};
use crate::set::{SoloTest, Workspace};
use crate::AffectedError;

/// The variable that holds the library search path cargo gives the
/// programs it runs.
#[cfg(target_os = "macos")]
pub const DYLIB_VAR: &str = "DYLD_FALLBACK_LIBRARY_PATH";
/// The variable that holds the library search path cargo gives the
/// programs it runs.
#[cfg(windows)]
pub const DYLIB_VAR: &str = "PATH";
/// The variable that holds the library search path cargo gives the
/// programs it runs.
#[cfg(not(any(target_os = "macos", windows)))]
pub const DYLIB_VAR: &str = "LD_LIBRARY_PATH";

/// One test executable the build made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestExecutable {
    /// Its package's name.
    pub package: String,
    /// Its target's kind: `lib`, `bin`, `test`, and so on.
    pub kind: String,
    /// Its target's name: for a `test`, the `--test` name.
    pub name: String,
    pub path: PathBuf,
}

/// What the build's JSON lines tell the run.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Built {
    /// Every test executable, each package's in the order `cargo test`
    /// runs them: the library's, the binaries', then each other target's
    /// by kind and name.
    pub tests: Vec<TestExecutable>,
    /// Each package's binaries built for use, `(name, path)`: what its
    /// integration tests run.
    pub bins: BTreeMap<String, Vec<(String, PathBuf)>>,
    /// The folders build scripts link native libraries from.
    pub native_dirs: Vec<PathBuf>,
}

#[derive(Deserialize)]
struct Message {
    reason: String,
    #[serde(default)]
    manifest_path: Option<PathBuf>,
    #[serde(default)]
    target: Option<Target>,
    #[serde(default)]
    profile: Option<Profile>,
    #[serde(default)]
    executable: Option<PathBuf>,
    #[serde(default)]
    linked_paths: Vec<String>,
}

#[derive(Deserialize)]
struct Target {
    kind: Vec<String>,
    name: String,
}

#[derive(Deserialize)]
struct Profile {
    test: bool,
}

/// Reads the JSON lines of `cargo test --workspace --no-run
/// --message-format=json-render-diagnostics`: each `compiler-artifact` built
/// as a test with an executable is a test executable of the crate whose
/// manifest it names (a crate's folder is relative to `root`, Cargo's
/// root); each built for use with an executable, of a `bin` target, is a
/// binary its tests may run; each `build-script-executed` gives its linked
/// folders. Other messages are left alone.
///
/// # Errors
///
/// [`AffectedError::BuildOutput`] when a line is not one of cargo's JSON
/// messages.
pub fn read_build(json: &str, ws: &Workspace, root: &Path) -> Result<Built, AffectedError> {
    let mut built = Built::default();
    for line in json.lines().filter(|line| !line.trim().is_empty()) {
        let message: Message = serde_json::from_str(line).map_err(AffectedError::BuildOutput)?;
        match message.reason.as_str() {
            "compiler-artifact" => artifact(message, ws, root, &mut built),
            "build-script-executed" => {
                built
                    .native_dirs
                    .extend(message.linked_paths.iter().map(|path| {
                        PathBuf::from(path.split_once('=').map_or(path.as_str(), |(_, p)| p))
                    }))
            }
            _ => {}
        }
    }
    built.tests.sort_by(|a, b| {
        (
            a.package.as_str(),
            kind_rank(&a.kind),
            a.kind.as_str(),
            a.name.as_str(),
        )
            .cmp(&(
                b.package.as_str(),
                kind_rank(&b.kind),
                b.kind.as_str(),
                b.name.as_str(),
            ))
    });
    Ok(built)
}

fn artifact(message: Message, ws: &Workspace, root: &Path, built: &mut Built) {
    let (Some(manifest), Some(target), Some(profile), Some(path)) = (
        message.manifest_path,
        message.target,
        message.profile,
        message.executable,
    ) else {
        return;
    };
    // A package outside the Cargo workspace has no tests to run.
    let Some(krate) = ws
        .crates
        .iter()
        .find(|krate| manifest.parent() == Some(root.join(&krate.dir).as_path()))
    else {
        return;
    };
    let kind = target.kind.first().cloned().unwrap_or_default();
    if profile.test {
        built.tests.push(TestExecutable {
            package: krate.name.clone(),
            kind,
            name: target.name,
            path,
        });
    } else if kind == "bin" {
        built
            .bins
            .entry(krate.name.clone())
            .or_default()
            .push((target.name, path));
    }
}

/// The library's tests first, then the binaries', then the rest.
fn kind_rank(kind: &str) -> u8 {
    match kind {
        "lib" | "rlib" | "dylib" | "cdylib" | "staticlib" | "proc-macro" => 0,
        "bin" => 1,
        _ => 2,
    }
}

/// One test executable to run, and the filters it is given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestRun {
    pub executable: TestExecutable,
    pub filters: Vec<String>,
}

/// The runs a selection asks of a build, and what it asked for that the
/// build did not make: each is a failure of the check.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Chosen {
    pub runs: Vec<TestRun>,
    pub missing: Vec<String>,
}

/// Every test executable of each selected package, unfiltered; then, for
/// each always-run target, its package's executable of that `--test` name
/// (every one of the package's when it names none) with its filters. A
/// selected package or target with no executable is missing, never
/// skipped.
#[must_use]
pub fn chosen_tests(selection: &TestSelection, built: &Built) -> Chosen {
    let mut chosen = Chosen::default();
    for package in &selection.packages {
        let found: Vec<&TestExecutable> = built
            .tests
            .iter()
            .filter(|test| test.package == *package)
            .collect();
        if found.is_empty() {
            chosen
                .missing
                .push(format!("{package}: the build made no test executable"));
        }
        chosen.runs.extend(found.into_iter().map(|test| TestRun {
            executable: test.clone(),
            filters: Vec::new(),
        }));
    }
    for target in &selection.always {
        let found: Vec<&TestExecutable> = built
            .tests
            .iter()
            .filter(|test| test.package == target.package)
            .filter(|test| {
                target
                    .test
                    .as_ref()
                    .is_none_or(|name| test.kind == "test" && test.name == *name)
            })
            .collect();
        if found.is_empty() {
            let what = match &target.test {
                Some(name) => format!(
                    "{} --test {name}: the build made no such test executable",
                    target.package
                ),
                None => format!("{}: the build made no test executable", target.package),
            };
            chosen.missing.push(what);
        }
        chosen.runs.extend(found.into_iter().map(|test| TestRun {
            executable: test.clone(),
            filters: target.filters.clone(),
        }));
    }
    chosen
}

/// Which of `runs` run alone, in their order: each whose executable an
/// entry of `solo` names, whatever its filters.
///
/// # Errors
///
/// [`AffectedError::UnknownSolo`], naming each entry of `solo` that names
/// no test executable the build made (`built` holds every one, chosen for
/// this run or not).
pub fn alone_runs(
    solo: &[SoloTest],
    built: &Built,
    runs: &[TestRun],
) -> Result<Vec<bool>, AffectedError> {
    let names = |entry: &SoloTest, test: &TestExecutable| {
        test.package == entry.package && test.kind == "test" && test.name == entry.test
    };
    let unknown: Vec<String> = solo
        .iter()
        .filter(|entry| !built.tests.iter().any(|test| names(entry, test)))
        .map(|entry| format!("{} --test {}", entry.package, entry.test))
        .collect();
    if !unknown.is_empty() {
        return Err(AffectedError::UnknownSolo(unknown.join(", ")));
    }
    Ok(runs
        .iter()
        .map(|run| solo.iter().any(|entry| names(entry, &run.executable)))
        .collect())
}

/// What `cargo metadata` says of a package that cargo gives its tests.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PackageEnv {
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub authors: Vec<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub homepage: Option<String>,
    #[serde(default)]
    pub repository: Option<String>,
    #[serde(default)]
    pub license: Option<String>,
    #[serde(default)]
    pub license_file: Option<String>,
    #[serde(default)]
    pub rust_version: Option<String>,
    #[serde(default)]
    pub readme: Option<String>,
    pub manifest_path: PathBuf,
}

#[derive(Deserialize)]
struct Packages {
    packages: Vec<PackageEnv>,
}

/// Each package of `cargo metadata --no-deps --format-version 1`'s output,
/// by name.
///
/// # Errors
///
/// [`AffectedError::Metadata`] when `json` is not metadata.
pub fn packages_from_metadata(json: &str) -> Result<BTreeMap<String, PackageEnv>, AffectedError> {
    let metadata: Packages = serde_json::from_str(json)?;
    Ok(metadata
        .packages
        .into_iter()
        .map(|package| (package.name.clone(), package))
        .collect())
}

/// What every test of a run is given alike.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunEnv {
    /// The cargo that ran the check: `CARGO`.
    pub cargo: OsString,
    /// The library search path ([`dylib_search_path`]).
    pub dylib_path: OsString,
    /// The cargo config's `[env]` ([`config_env`]).
    pub config: Vec<(String, OsString)>,
    /// The run's folder of prebuilt binaries, when it built them: every
    /// test gets it as [`PREBUILT_BINS_VAR`], so test-support's helpers
    /// run no cargo.
    pub prebuilt_bins: Option<PathBuf>,
}

/// The variables `cargo test` sets for `executable` of `package` at run
/// time, over the environment it was run in. `bins` are the package's
/// binaries built for use: an integration test (`test` or `bench`) gets
/// each as `CARGO_BIN_EXE_<name>`. Not cargo's: every test also gets the
/// run's folder of prebuilt binaries, when there is one.
#[must_use]
pub fn test_environment(
    package: &PackageEnv,
    executable: &TestExecutable,
    bins: &[(String, PathBuf)],
    shared: &RunEnv,
) -> Vec<(String, OsString)> {
    let text = |value: &Option<String>| OsString::from(value.as_deref().unwrap_or_default());
    let (major, minor, patch, pre) = version_parts(&package.version);
    let dir = package
        .manifest_path
        .parent()
        .map_or_else(OsString::new, |dir| dir.as_os_str().to_owned());
    let mut env: Vec<(String, OsString)> = vec![
        ("CARGO".into(), shared.cargo.clone()),
        ("CARGO_MANIFEST_DIR".into(), dir),
        (
            "CARGO_MANIFEST_PATH".into(),
            package.manifest_path.as_os_str().to_owned(),
        ),
        ("CARGO_PKG_AUTHORS".into(), package.authors.join(":").into()),
        ("CARGO_PKG_DESCRIPTION".into(), text(&package.description)),
        ("CARGO_PKG_HOMEPAGE".into(), text(&package.homepage)),
        ("CARGO_PKG_LICENSE".into(), text(&package.license)),
        ("CARGO_PKG_LICENSE_FILE".into(), text(&package.license_file)),
        ("CARGO_PKG_NAME".into(), package.name.as_str().into()),
        ("CARGO_PKG_README".into(), text(&package.readme)),
        ("CARGO_PKG_REPOSITORY".into(), text(&package.repository)),
        ("CARGO_PKG_RUST_VERSION".into(), text(&package.rust_version)),
        ("CARGO_PKG_VERSION".into(), package.version.as_str().into()),
        ("CARGO_PKG_VERSION_MAJOR".into(), major.into()),
        ("CARGO_PKG_VERSION_MINOR".into(), minor.into()),
        ("CARGO_PKG_VERSION_PATCH".into(), patch.into()),
        ("CARGO_PKG_VERSION_PRE".into(), pre.into()),
        (DYLIB_VAR.into(), shared.dylib_path.clone()),
    ];
    if executable.kind == "test" || executable.kind == "bench" {
        env.extend(
            bins.iter()
                .map(|(name, path)| (format!("CARGO_BIN_EXE_{name}"), path.as_os_str().to_owned())),
        );
    }
    env.extend(shared.config.iter().cloned());
    if let Some(folder) = &shared.prebuilt_bins {
        env.push((PREBUILT_BINS_VAR.to_owned(), folder.as_os_str().to_owned()));
    }
    env
}

/// A version's major, minor and patch numbers and its pre-release, as
/// cargo splits it; build metadata (after `+`) is none of them.
fn version_parts(version: &str) -> (&str, &str, &str, &str) {
    let version = version.split_once('+').map_or(version, |(core, _)| core);
    let (core, pre) = version.split_once('-').unwrap_or((version, ""));
    let mut numbers = core.splitn(3, '.');
    let mut next = || numbers.next().unwrap_or_default();
    (next(), next(), next(), pre)
}

/// The `[env]` of a cargo config's text, as cargo gives it to the programs
/// it runs: a value is left out when `already_set` says the variable is
/// set, unless it is `force`d; a `relative` value is a path from `root`,
/// the folder that holds `.cargo`.
///
/// # Errors
///
/// [`AffectedError::CargoConfig`] when the text is not TOML or an entry is
/// neither a string nor a table with a string `value`: the check cannot
/// tell what cargo would give the tests.
pub fn config_env(
    config: &str,
    root: &Path,
    already_set: impl Fn(&str) -> bool,
) -> Result<Vec<(String, OsString)>, AffectedError> {
    let refused = |why: String| AffectedError::CargoConfig(why);
    let value: toml::Value = toml::from_str(config).map_err(|e| refused(e.to_string()))?;
    let Some(table) = value.get("env") else {
        return Ok(Vec::new());
    };
    let table = table
        .as_table()
        .ok_or_else(|| refused("[env] is not a table".to_owned()))?;
    let mut env = Vec::new();
    for (name, entry) in table {
        let (value, force, relative) = match entry {
            toml::Value::String(value) => (value.as_str(), false, false),
            toml::Value::Table(fields) => {
                let flag = |field: &str| {
                    fields
                        .get(field)
                        .is_some_and(|flag| flag.as_bool() == Some(true))
                };
                let value = fields
                    .get("value")
                    .and_then(toml::Value::as_str)
                    .ok_or_else(|| refused(format!("[env] {name} has no string value")))?;
                (value, flag("force"), flag("relative"))
            }
            _ => {
                return Err(refused(format!(
                    "[env] {name} is neither a string nor a table"
                )))
            }
        };
        if already_set(name) && !force {
            continue;
        }
        let value = if relative {
            root.join(value).into_os_string()
        } else {
            OsString::from(value)
        };
        env.push((name.clone(), value));
    }
    Ok(env)
}

/// The library search path cargo gives a test: the folders build scripts
/// link from inside `profile_dir` (the build's `target/<profile>`), then
/// `profile_dir`, then the value already set, less the folders named
/// before; when none is set, `fallback` (on macOS, the system's own
/// defaults, which a set value would replace).
#[must_use]
pub fn dylib_search_path(
    native: &[PathBuf],
    profile_dir: &Path,
    existing: Option<&OsStr>,
    fallback: &[PathBuf],
) -> OsString {
    let mut folders: Vec<PathBuf> = native
        .iter()
        .filter(|dir| dir.starts_with(profile_dir))
        .cloned()
        .collect();
    folders.push(profile_dir.to_path_buf());
    match existing.filter(|value| !value.is_empty()) {
        Some(value) => {
            for dir in std::env::split_paths(value) {
                if !folders.contains(&dir) {
                    folders.push(dir);
                }
            }
        }
        None => folders.extend(fallback.iter().cloned()),
    }
    std::env::join_paths(folders).unwrap_or_default()
}
