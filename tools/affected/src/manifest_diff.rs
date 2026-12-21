//! Whether a change to the root `Cargo.toml` or to `Cargo.lock` only lays
//! the Cargo workspace's crates out anew: a crate moved, added or removed,
//! and nothing else.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use toml::{Table, Value};

/// The folders a layout-only change to the root `Cargo.toml` moved a crate
/// to or added: its new `members` entries, and its new or changed path-only
/// `[workspace.dependencies]` entries (`{ path = "..." }` and nothing more).
///
/// `None` when anything else differs, or when either side does not parse.
pub(crate) fn manifest_layout(before: &str, after: &str) -> Option<BTreeSet<PathBuf>> {
    let mut before: Table = toml::from_str(before).ok()?;
    let mut after: Table = toml::from_str(after).ok()?;
    let before_layout = take_layout(&mut before)?;
    let after_layout = take_layout(&mut after)?;
    if before != after {
        return None;
    }
    let mut moved: BTreeSet<PathBuf> = after_layout
        .members
        .difference(&before_layout.members)
        .cloned()
        .collect();
    for (name, path) in &after_layout.paths {
        if before_layout.paths.get(name) != Some(path) {
            moved.insert(path.clone());
        }
    }
    Some(moved)
}

/// The path packages (those with no `source`) a layout-only change to
/// `Cargo.lock` added, removed or gave a different `dependencies` list.
///
/// `None` when anything else differs: a package with a `source` (from a
/// registry or git) added, removed or changed, any other field of a path
/// package, or the lock's own fields. Also `None` when either side does not
/// parse.
pub(crate) fn lock_layout(before: &str, after: &str) -> Option<BTreeSet<String>> {
    let before = Lock::parse(before)?;
    let after = Lock::parse(after)?;
    if before.rest != after.rest || before.sourced != after.sourced {
        return None;
    }
    let names: BTreeSet<&String> = before.paths.keys().chain(after.paths.keys()).collect();
    let mut changed = BTreeSet::new();
    for name in names {
        match (before.paths.get(name), after.paths.get(name)) {
            (Some(was), Some(now)) => {
                if without_dependencies(was) != without_dependencies(now) {
                    return None;
                }
                if was != now {
                    changed.insert(name.clone());
                }
            }
            _ => {
                changed.insert(name.clone());
            }
        }
    }
    Some(changed)
}

/// The root manifest's layout, taken out of it.
struct Layout {
    members: BTreeSet<PathBuf>,
    /// Path-only `[workspace.dependencies]` entries: name to folder.
    paths: BTreeMap<String, PathBuf>,
}

/// Takes `workspace.members` and the path-only entries of
/// `[workspace.dependencies]` out of `manifest` and returns them. `None` when
/// `members` is not a list of strings.
fn take_layout(manifest: &mut Table) -> Option<Layout> {
    let Some(Value::Table(workspace)) = manifest.get_mut("workspace") else {
        return Some(Layout {
            members: BTreeSet::new(),
            paths: BTreeMap::new(),
        });
    };
    let members = match workspace.remove("members") {
        None => BTreeSet::new(),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| item.as_str().map(PathBuf::from))
            .collect::<Option<_>>()?,
        Some(_) => return None,
    };
    let mut paths = BTreeMap::new();
    if let Some(Value::Table(dependencies)) = workspace.get_mut("dependencies") {
        let names: Vec<String> = dependencies
            .iter()
            .filter(|(_, value)| path_only(value).is_some())
            .map(|(name, _)| name.clone())
            .collect();
        for name in names {
            if let Some(path) = dependencies.remove(&name).as_ref().and_then(path_only) {
                paths.insert(name, path);
            }
        }
        if dependencies.is_empty() {
            workspace.remove("dependencies");
        }
    }
    Some(Layout { members, paths })
}

/// The folder of a `{ path = "..." }` entry that says nothing more.
fn path_only(value: &Value) -> Option<PathBuf> {
    let table = value.as_table()?;
    if table.len() != 1 {
        return None;
    }
    table.get("path")?.as_str().map(PathBuf::from)
}

/// `Cargo.lock`, its packages split by whether they have a `source`.
struct Lock {
    /// Everything but the packages (`version`, `[metadata]`).
    rest: Table,
    /// Packages from a registry or git, in the lock's order.
    sourced: Vec<Table>,
    /// Path packages by name.
    paths: BTreeMap<String, Table>,
}

impl Lock {
    /// `None` when the text is not a lock this can read, or two path
    /// packages share a name.
    fn parse(text: &str) -> Option<Self> {
        let mut rest: Table = toml::from_str(text).ok()?;
        let packages = match rest.remove("package") {
            None => Vec::new(),
            Some(Value::Array(packages)) => packages,
            Some(_) => return None,
        };
        let mut sourced = Vec::new();
        let mut paths = BTreeMap::new();
        for package in packages {
            let Value::Table(package) = package else {
                return None;
            };
            if package.contains_key("source") {
                sourced.push(package);
                continue;
            }
            let name = package.get("name")?.as_str()?.to_owned();
            if paths.insert(name, package).is_some() {
                return None;
            }
        }
        Some(Self {
            rest,
            sourced,
            paths,
        })
    }
}

fn without_dependencies(package: &Table) -> Table {
    let mut package = package.clone();
    package.remove("dependencies");
    package
}
