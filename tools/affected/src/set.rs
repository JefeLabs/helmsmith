//! The set a change selects: the crates whose folders hold the changed
//! files, and every crate that depends on them, through Cargo's normal, dev
//! and build dependencies and the config's extra edges. Some changes reach
//! every crate; those ask for the full check instead.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::glob;
use crate::manifest_diff;
use crate::AffectedError;

/// The check tool's own code: a change to it asks for the full check. Its
/// config and test fixtures are not here, so a change to them selects the
/// tool's crate like any other file.
const CHECK_TOOL: [&str; 2] = ["tools/affected/src", "tools/affected/Cargo.toml"];

/// One crate of the Cargo workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrateInfo {
    pub name: String,
    /// Its folder, from the repository's root.
    pub dir: PathBuf,
    /// The crates it depends on by path: normal, dev and build.
    pub deps: Vec<String>,
    /// The path dependencies its manifest turns a feature on for (in
    /// `[features]` or on the dependency) or turns default features off
    /// for: a change to its manifest changes how they build.
    pub feature_deps: Vec<String>,
}

/// The Cargo workspace's crates, as `cargo metadata --no-deps` lists them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workspace {
    pub crates: Vec<CrateInfo>,
}

#[derive(Deserialize)]
struct Metadata {
    packages: Vec<Package>,
}

#[derive(Deserialize)]
struct Package {
    name: String,
    manifest_path: PathBuf,
    dependencies: Vec<Dependency>,
    #[serde(default)]
    features: BTreeMap<String, Vec<String>>,
}

#[derive(Deserialize)]
struct Dependency {
    name: String,
    path: Option<PathBuf>,
    #[serde(default)]
    rename: Option<String>,
    #[serde(default)]
    features: Vec<String>,
    #[serde(default = "default_features_on")]
    uses_default_features: bool,
}

fn default_features_on() -> bool {
    true
}

/// Reads `cargo metadata --no-deps --format-version 1`'s output. `root` is
/// the repository's root: each crate's folder is kept relative to it.
///
/// # Errors
///
/// [`AffectedError::Metadata`] when `json` is not metadata, and
/// [`AffectedError::OutsideRoot`] when a manifest is not under `root`.
pub fn workspace_from_metadata(json: &str, root: &Path) -> Result<Workspace, AffectedError> {
    let metadata: Metadata = serde_json::from_str(json)?;
    let crates = metadata
        .packages
        .into_iter()
        .map(|package| crate_info(package, root))
        .collect::<Result<_, _>>()?;
    Ok(Workspace { crates })
}

fn crate_info(package: Package, root: &Path) -> Result<CrateInfo, AffectedError> {
    let Some(dir) = package
        .manifest_path
        .parent()
        .and_then(|dir| dir.strip_prefix(root).ok())
    else {
        return Err(AffectedError::OutsideRoot {
            package: package.name,
        });
    };
    let dir = dir.to_path_buf();
    let path_deps: Vec<&Dependency> = package
        .dependencies
        .iter()
        .filter(|dependency| dependency.path.is_some())
        .collect();
    let deps = sorted(path_deps.iter().map(|dependency| dependency.name.clone()));
    let feature_deps = sorted(
        path_deps
            .iter()
            .filter(|dependency| {
                !dependency.features.is_empty()
                    || !dependency.uses_default_features
                    || enables_a_feature_on(&package.features, dependency)
            })
            .map(|dependency| dependency.name.clone()),
    );
    Ok(CrateInfo {
        name: package.name,
        dir,
        deps,
        feature_deps,
    })
}

/// Whether a `[features]` entry names `dependency/feature` (or
/// `dependency?/feature`), by the name the manifest gives it.
fn enables_a_feature_on(features: &BTreeMap<String, Vec<String>>, dependency: &Dependency) -> bool {
    let named = dependency.rename.as_deref().unwrap_or(&dependency.name);
    features.values().flatten().any(|value| {
        value
            .split_once('/')
            .is_some_and(|(dep, _)| dep.trim_end_matches('?') == named)
    })
}

fn sorted(names: impl Iterator<Item = String>) -> Vec<String> {
    let mut names: Vec<String> = names.collect();
    names.sort();
    names.dedup();
    names
}

/// The check's hand-kept config (`affected.toml`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Config {
    /// `(used, user)`: a dependency Cargo cannot see, such as a test that
    /// runs another crate's binary. Selecting `used` also selects `user`.
    pub extra_edges: Vec<(String, String)>,
    /// Tests every check runs, whatever changed.
    pub always: Vec<TestTarget>,
    /// `(pattern, crates)`: files those crates read from outside their own
    /// folders and their dependencies'. A changed file the pattern matches
    /// also selects them.
    pub readers: Vec<(String, Vec<String>)>,
    /// Patterns of files outside every crate that no check reads. Any other
    /// such file, read by no reader, asks for the full check.
    pub ignore: Vec<String>,
    /// Test executables that run alone, after every other one has ended,
    /// whatever `--jobs` says.
    pub solo: Vec<SoloTest>,
}

/// A test executable that runs alone: one package's `--test` target.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SoloTest {
    pub package: String,
    /// The `--test` name.
    pub test: String,
}

/// Tests to run: one `--test` target of a package, or all its tests, and
/// within them only the tests the filters name, if there are any.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TestTarget {
    pub package: String,
    /// The `--test` name; `None` runs the package's tests.
    #[serde(default)]
    pub test: Option<String>,
    /// Test names given to the test binary as filters; empty runs every
    /// test of the target.
    #[serde(default)]
    pub filters: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct ConfigFile {
    #[serde(default)]
    extra_edges: Vec<(String, String)>,
    #[serde(default)]
    always: Vec<TestTarget>,
    #[serde(default)]
    readers: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    ignore: IgnoreTable,
    #[serde(default)]
    solo: Vec<SoloTest>,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct IgnoreTable {
    #[serde(default)]
    paths: Vec<String>,
}

/// Reads the check's config: `extra-edges`, a list of `[used, user]` pairs;
/// `[readers]`, a table from a path pattern to the crates that read the
/// files it matches; `[ignore]`, whose `paths` lists patterns no check
/// reads; `always`, a list of `{ package, test, filters }` tables; and
/// `solo`, a list of `{ package, test }` tables.
///
/// # Errors
///
/// [`AffectedError::Config`] when `toml` is not that config.
pub fn read_config(toml: &str) -> Result<Config, AffectedError> {
    let file: ConfigFile = toml::from_str(toml)?;
    Ok(Config {
        extra_edges: file.extra_edges,
        always: file.always,
        readers: file.readers.into_iter().collect(),
        ignore: file.ignore.paths,
        solo: file.solo,
    })
}

/// What a change to the root `Cargo.toml` or `Cargo.lock` asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutRule {
    /// Any change to either asks for the full check.
    Full,
    /// A change that only lays the crates out anew (see `manifest_diff`)
    /// selects the crates whose folders moved or appeared, and the path
    /// packages whose lock entries changed; any other change still asks for
    /// the full check.
    Affected,
}

/// Why a change asks for the full check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FullReason {
    Lock,
    WorkspaceManifest,
    BuildScript(PathBuf),
    Toolchain,
    CargoConfig,
    CheckTool,
    /// A file outside every crate that no reader names and the config does
    /// not ignore: the tool cannot tell what reads it.
    UnknownFile(PathBuf),
}

/// What a check after a change runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Full(FullReason),
    Crates(BTreeSet<String>),
    Nothing,
}

/// One changed file, from the repository's root. `before` and `after` hold
/// the text of the root `Cargo.toml` and `Cargo.lock` only (`None` where the
/// file did not exist); other files need none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub path: PathBuf,
    pub before: Option<String>,
    pub after: Option<String>,
}

/// What a change to one file asks for.
enum Touch {
    Full(FullReason),
    Crates(BTreeSet<String>),
}

/// Every crate of the Cargo workspace, whatever changed: what `run --all`
/// checks. No crate at all is [`Verdict::Nothing`].
#[must_use]
pub fn every_crate(ws: &Workspace) -> Verdict {
    let crates: BTreeSet<String> = ws.crates.iter().map(|krate| krate.name.clone()).collect();
    if crates.is_empty() {
        Verdict::Nothing
    } else {
        Verdict::Crates(crates)
    }
}

/// What a check after `changes` runs. When several changes ask for the full
/// check, the reason given is the most basic one: the tool, the toolchain,
/// Cargo's config, a build script, an unknown file, then the manifest
/// before the lock it rewrites.
#[must_use]
pub fn verdict(ws: &Workspace, config: &Config, changes: &[Change], rule: LayoutRule) -> Verdict {
    let mut reasons = Vec::new();
    let mut seeds = BTreeSet::new();
    for change in changes {
        match touch(ws, config, change, rule) {
            Touch::Full(reason) => reasons.push(reason),
            Touch::Crates(names) => seeds.extend(names),
        }
    }
    if let Some(reason) = reasons.into_iter().min_by_key(rank) {
        return Verdict::Full(reason);
    }
    let selected = closure(ws, config, seeds);
    if selected.is_empty() {
        Verdict::Nothing
    } else {
        Verdict::Crates(selected)
    }
}

/// The crates nothing depends on (a crate's dependency on itself aside) that
/// are not the used side of any extra edge: a change to one would run no
/// test that uses it, so the config must say which crates do.
#[must_use]
pub fn crates_missing_an_edge(ws: &Workspace, config: &Config) -> Vec<String> {
    let depended_on: BTreeSet<&str> = ws
        .crates
        .iter()
        .flat_map(|krate| {
            krate
                .deps
                .iter()
                .filter(move |dep| **dep != krate.name)
                .map(String::as_str)
        })
        .collect();
    let in_table: BTreeSet<&str> = config
        .extra_edges
        .iter()
        .map(|(used, _)| used.as_str())
        .collect();
    let mut missing: Vec<String> = ws
        .crates
        .iter()
        .map(|krate| krate.name.as_str())
        .filter(|name| !depended_on.contains(name) && !in_table.contains(name))
        .map(String::from)
        .collect();
    missing.sort();
    missing
}

fn rank(reason: &FullReason) -> u8 {
    match reason {
        FullReason::CheckTool => 0,
        FullReason::Toolchain => 1,
        FullReason::CargoConfig => 2,
        FullReason::BuildScript(_) => 3,
        FullReason::UnknownFile(_) => 4,
        FullReason::WorkspaceManifest => 5,
        FullReason::Lock => 6,
    }
}

fn touch(ws: &Workspace, config: &Config, change: &Change, rule: LayoutRule) -> Touch {
    let path = change.path.as_path();
    if CHECK_TOOL.iter().any(|tool| path.starts_with(tool)) {
        return Touch::Full(FullReason::CheckTool);
    }
    if path.file_name() == Some("build.rs".as_ref()) {
        return Touch::Full(FullReason::BuildScript(path.to_path_buf()));
    }
    if path == Path::new("rust-toolchain.toml") || path == Path::new("rust-toolchain") {
        return Touch::Full(FullReason::Toolchain);
    }
    if is_cargo_config(path) {
        return Touch::Full(FullReason::CargoConfig);
    }
    if path == Path::new("Cargo.toml") {
        return manifest_touch(ws, change, rule);
    }
    if path == Path::new("Cargo.lock") {
        return lock_touch(ws, change, rule);
    }
    file_touch(ws, config, path)
}

/// Any other file: the crate that owns it (and, for its manifest, the crates
/// it turns a feature on for), plus the crates that read it from outside.
/// A file nothing owns or reads, and the config does not ignore, asks for
/// the full check.
fn file_touch(ws: &Workspace, config: &Config, path: &Path) -> Touch {
    let mut crates = BTreeSet::new();
    if let Some(krate) = owner(ws, path) {
        crates.insert(krate.name.clone());
        if path == krate.dir.join("Cargo.toml") {
            crates.extend(krate.feature_deps.iter().cloned());
        }
    }
    for (pattern, readers) in &config.readers {
        if glob::matches(pattern, path) {
            crates.extend(readers.iter().cloned());
        }
    }
    if crates.is_empty()
        && !config
            .ignore
            .iter()
            .any(|pattern| glob::matches(pattern, path))
    {
        return Touch::Full(FullReason::UnknownFile(path.to_path_buf()));
    }
    Touch::Crates(crates)
}

/// `.cargo/config.toml` (or the older `.cargo/config`) in any folder: Cargo
/// reads every one above where it runs.
fn is_cargo_config(path: &Path) -> bool {
    let in_cargo_folder = path
        .parent()
        .and_then(Path::file_name)
        .is_some_and(|folder| folder == ".cargo");
    let named = path
        .file_name()
        .is_some_and(|name| name == "config.toml" || name == "config");
    in_cargo_folder && named
}

fn manifest_touch(ws: &Workspace, change: &Change, rule: LayoutRule) -> Touch {
    let full = Touch::Full(FullReason::WorkspaceManifest);
    if rule == LayoutRule::Full {
        return full;
    }
    let (Some(before), Some(after)) = (&change.before, &change.after) else {
        return full;
    };
    let Some(folders) = manifest_diff::manifest_layout(before, after) else {
        return full;
    };
    // A folder no crate is in now cannot be checked by name.
    let crates: Option<BTreeSet<String>> = folders
        .iter()
        .map(|folder| {
            ws.crates
                .iter()
                .find(|krate| krate.dir == *folder)
                .map(|krate| krate.name.clone())
        })
        .collect();
    crates.map_or(full, Touch::Crates)
}

fn lock_touch(ws: &Workspace, change: &Change, rule: LayoutRule) -> Touch {
    let full = Touch::Full(FullReason::Lock);
    if rule == LayoutRule::Full {
        return full;
    }
    let (Some(before), Some(after)) = (&change.before, &change.after) else {
        return full;
    };
    let Some(names) = manifest_diff::lock_layout(before, after) else {
        return full;
    };
    // A package the lock no longer holds is gone from the Cargo workspace
    // too; the crates that used it changed their own entries.
    Touch::Crates(
        names
            .into_iter()
            .filter(|name| ws.crates.iter().any(|krate| krate.name == *name))
            .collect(),
    )
}

/// The crate whose folder holds `path`: the longest folder that does, so a
/// crate inside another crate's folder owns its own files.
pub(crate) fn owner<'a>(ws: &'a Workspace, path: &Path) -> Option<&'a CrateInfo> {
    ws.crates
        .iter()
        .filter(|krate| path.starts_with(&krate.dir))
        .max_by_key(|krate| krate.dir.components().count())
}

/// `seeds` and every crate that depends on one of them, transitively.
fn closure(ws: &Workspace, config: &Config, seeds: BTreeSet<String>) -> BTreeSet<String> {
    let mut users: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for krate in &ws.crates {
        for dep in &krate.deps {
            users.entry(dep).or_default().insert(&krate.name);
        }
    }
    for (used, user) in &config.extra_edges {
        users.entry(used).or_default().insert(user);
    }
    let mut selected = BTreeSet::new();
    let mut queue: Vec<String> = seeds.into_iter().collect();
    while let Some(name) = queue.pop() {
        if let Some(found) = users.get(name.as_str()) {
            queue.extend(
                found
                    .iter()
                    .filter(|user| !selected.contains(**user) && **user != name)
                    .map(|user| (*user).to_owned()),
            );
        }
        selected.insert(name);
    }
    selected
}
