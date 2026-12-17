//! The set a change selects: the crates whose folders hold the changed
//! files, and every crate that depends on them, through Cargo's normal, dev
//! and build dependencies and the config's extra edges. Some changes reach
//! every crate; those ask for the full check instead.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::Deserialize;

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
}

#[derive(Deserialize)]
struct Dependency {
    name: String,
    path: Option<PathBuf>,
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
    let mut deps: Vec<String> = package
        .dependencies
        .into_iter()
        .filter(|dependency| dependency.path.is_some())
        .map(|dependency| dependency.name)
        .collect();
    deps.sort();
    deps.dedup();
    Ok(CrateInfo {
        name: package.name,
        dir,
        deps,
    })
}

/// The check's hand-kept config (`affected.toml`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Config {
    /// `(used, user)`: a dependency Cargo cannot see, such as a test that
    /// runs another crate's binary. Selecting `used` also selects `user`.
    pub extra_edges: Vec<(String, String)>,
    /// Tests every check runs, whatever changed.
    pub always: Vec<TestTarget>,
}

/// Tests to run: one `--test` target of a package, or all its tests.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TestTarget {
    pub package: String,
    /// The `--test` name; `None` runs the package's tests.
    #[serde(default)]
    pub test: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct ConfigFile {
    #[serde(default)]
    extra_edges: Vec<(String, String)>,
    #[serde(default)]
    always: Vec<TestTarget>,
}

/// Reads the check's config: `extra-edges`, a list of `[used, user]` pairs,
/// and `always`, a list of `{ package, test }` tables.
///
/// # Errors
///
/// [`AffectedError::Config`] when `toml` is not that config.
pub fn read_config(toml: &str) -> Result<Config, AffectedError> {
    let file: ConfigFile = toml::from_str(toml)?;
    Ok(Config {
        extra_edges: file.extra_edges,
        always: file.always,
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

/// What a check after `changes` runs. When several changes ask for the full
/// check, the reason given is the most basic one: the tool, the toolchain,
/// Cargo's config, a build script, then the manifest before the lock it
/// rewrites.
#[must_use]
pub fn verdict(ws: &Workspace, config: &Config, changes: &[Change], rule: LayoutRule) -> Verdict {
    let mut reasons = Vec::new();
    let mut seeds = BTreeSet::new();
    for change in changes {
        match touch(ws, change, rule) {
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
        FullReason::WorkspaceManifest => 4,
        FullReason::Lock => 5,
    }
}

fn touch(ws: &Workspace, change: &Change, rule: LayoutRule) -> Touch {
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
    Touch::Crates(owner(ws, path).into_iter().collect())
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
fn owner(ws: &Workspace, path: &Path) -> Option<String> {
    ws.crates
        .iter()
        .filter(|krate| path.starts_with(&krate.dir))
        .max_by_key(|krate| krate.dir.components().count())
        .map(|krate| krate.name.clone())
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
