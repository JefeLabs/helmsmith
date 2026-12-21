//! Clippy's counted warnings, per crate: how many a clippy log holds, the
//! baselines they are judged against, and the judgement.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

use serde::Deserialize;

use crate::set::{owner, Workspace};
use crate::AffectedError;

/// Where a warning whose file no crate's folder holds is counted. No
/// baseline names it, so one such warning is a rise.
pub const NO_CRATE: &str = "(no crate)";

/// The counted warnings of a clippy log, by crate: unique by place and
/// message, in short format or long (cargo replays a crate's cached warnings
/// in the format they were first printed in), as the full check counts
/// them. Each goes to the crate whose folder holds its file, or to
/// [`NO_CRATE`].
#[must_use]
pub fn counts_by_crate(clippy_log: &str, ws: &Workspace) -> BTreeMap<String, usize> {
    let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
    // The message of the last long-format warning, until its place is read.
    let mut message: Option<String> = None;
    for line in clippy_log.lines() {
        if let Some(found) = short_warning(line) {
            seen.insert(found);
        } else if let Some(rest) = header(line, "warning") {
            message = (!is_summary(line)).then(|| rest.to_owned());
        } else if ["error", "note", "help"]
            .iter()
            .any(|level| header(line, level).is_some())
        {
            message = None;
        } else if let Some(place) = long_place(line) {
            if let Some(text) = message.take() {
                seen.insert((place.to_owned(), text));
            }
        }
    }
    let mut counts = BTreeMap::new();
    for (place, _) in seen {
        let name = owner(ws, file_of(&place)).map_or(NO_CRATE, |krate| krate.name.as_str());
        *counts.entry(name.to_owned()).or_insert(0) += 1;
    }
    counts
}

/// `<file>.rs:<line>:<column>: warning: <message>`, as `(place, message)`.
/// The message stops at the next `: warning: ` and loses a trailing
/// `: help: …` or `: note: …`.
fn short_warning(line: &str) -> Option<(String, String)> {
    if line.starts_with(' ') {
        return None;
    }
    let mut parts = line.split(": warning: ");
    let place = parts.next()?;
    let message = parts.next()?;
    if !is_place(place) {
        return None;
    }
    let cut = [": help: ", ": note: "]
        .iter()
        .filter_map(|tail| message.find(tail))
        .min()
        .unwrap_or(message.len());
    Some((place.to_owned(), message[..cut].to_owned()))
}

/// Cargo's line after a crate's warnings, `warning: `shop-model` (lib)
/// generated 2 warnings`: it has no place.
fn is_summary(line: &str) -> bool {
    line.strip_prefix("warning: `")
        .and_then(|rest| rest.find('`').map(|end| rest[end..].starts_with("` (")))
        .unwrap_or(false)
}

/// The text after `<level>: ` or `<level>[<code>]: ` at the line's start.
fn header<'a>(line: &'a str, level: &str) -> Option<&'a str> {
    let rest = line.strip_prefix(level)?;
    let rest = match rest.strip_prefix('[') {
        Some(code) => &code[code.find(']')? + 1..],
        None => rest,
    };
    rest.strip_prefix(": ")
}

/// ` --> <file>.rs:<line>:<column>`, as the place.
fn long_place(line: &str) -> Option<&str> {
    let trimmed = line.trim_start_matches(' ');
    if trimmed.len() == line.len() {
        return None;
    }
    let place = trimmed.strip_prefix("--> ")?;
    is_place(place).then_some(place)
}

/// `<anything>.rs:<digits>:<digits>`.
fn is_place(place: &str) -> bool {
    let mut parts = place.rsplitn(3, ':');
    let column = parts.next().unwrap_or_default();
    let line = parts.next().unwrap_or_default();
    let file = parts.next().unwrap_or_default();
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    digits(column) && digits(line) && file.ends_with(".rs") && file.len() > ".rs".len()
}

fn file_of(place: &str) -> &Path {
    Path::new(place.rsplitn(3, ':').nth(2).unwrap_or(place))
}

/// The counted warnings each crate had when the last check passed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Baselines {
    pub crates: BTreeMap<String, usize>,
    /// The sum of `crates`: the Cargo workspace's count.
    pub total: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BaselinesFile {
    total: usize,
    crates: BTreeMap<String, usize>,
}

/// Reads a baselines file: `total = <n>` and a `[crates]` table of
/// `"<package>" = <count>`.
///
/// # Errors
///
/// [`AffectedError::Baselines`] when `toml` is not that file, and
/// [`AffectedError::BaselinesTotal`] when its counts do not add up to its
/// total.
pub fn read_baselines(toml: &str) -> Result<Baselines, AffectedError> {
    let file: BaselinesFile = toml::from_str(toml).map_err(AffectedError::Baselines)?;
    let sum: usize = file.crates.values().sum();
    if sum != file.total {
        return Err(AffectedError::BaselinesTotal {
            sum,
            total: file.total,
        });
    }
    Ok(Baselines {
        crates: file.crates,
        total: file.total,
    })
}

/// The text of a baselines file, as [`read_baselines`] reads it.
#[must_use]
pub fn baselines_text(baselines: &Baselines) -> String {
    let mut text = String::from(
        "# Clippy's counted warnings per package, unique by place and message, each given to the\n\
         # package whose folder holds the warning's file. Written by `affected run` or `affected judge`\n\
         # with `--write-baselines`, after a passing verdict; the counts sum to the total.\n",
    );
    let _ = writeln!(text, "total = {}\n\n[crates]", baselines.total);
    for (name, count) in &baselines.crates {
        let _ = writeln!(text, "\"{name}\" = {count}");
    }
    text
}

/// The baselines with each crate renamed in place (`(old, new)`) counted
/// under its new name, so it is never judged as a new crate with none.
/// Every carry is read from `before` at once, so two crates that swap names
/// each keep their own row; an old name without a row carries nothing.
///
/// # Errors
///
/// [`AffectedError::CarryOntoRow`] when a carried row's new name keeps a
/// row of its own: the two are never added.
pub fn carried_baselines(
    before: &Baselines,
    renames: &[(String, String)],
) -> Result<Baselines, AffectedError> {
    let carried: Vec<(&String, &String, usize)> = renames
        .iter()
        .filter_map(|(old, new)| Some((old, new, *before.crates.get(old)?)))
        .collect();
    let mut crates: BTreeMap<String, usize> = before
        .crates
        .iter()
        .filter(|(name, _)| !carried.iter().any(|(old, _, _)| old == name))
        .map(|(name, count)| (name.clone(), *count))
        .collect();
    for (old, new, count) in carried {
        if crates.insert(new.clone(), count).is_some() {
            return Err(AffectedError::CarryOntoRow {
                old: old.clone(),
                new: new.clone(),
            });
        }
    }
    Ok(Baselines {
        crates,
        total: before.total,
    })
}

/// The baselines after a clean run: the measured crates take their counts,
/// the crates gone from the Cargo workspace leave, and every other crate,
/// which clippy did not lint, keeps its own. [`NO_CRATE`] is never kept.
#[must_use]
pub fn updated_baselines(
    before: &Baselines,
    now: &BTreeMap<String, usize>,
    gone: &BTreeSet<String>,
) -> Baselines {
    let mut crates: BTreeMap<String, usize> = before
        .crates
        .iter()
        .filter(|(name, _)| !gone.contains(*name))
        .map(|(name, count)| (name.clone(), *count))
        .collect();
    for (name, count) in now {
        if name != NO_CRATE {
            crates.insert(name.clone(), *count);
        }
    }
    let total = crates.values().sum();
    Baselines { crates, total }
}

/// Whether the counts `now` (the crates clippy linted) stayed at or below
/// `before`. A crate the baselines do not hold had none. The crates of each
/// pool of moves (`pools`) are judged together: their sum may not rise, so
/// a warning may pass from the crate a file left to the crate it joined,
/// but never from one pool to another; a moved crate `now` does not hold is
/// gone and has none.
///
/// # Errors
///
/// Each count that rose, as `<crate> <before> -> <now>`, then each pool's,
/// as `moved <crate>, <crate> <before> -> <now>`.
pub fn judge(
    before: &Baselines,
    now: &BTreeMap<String, usize>,
    pools: &[BTreeSet<String>],
) -> Result<(), Vec<String>> {
    let was = |name: &str| before.crates.get(name).copied().unwrap_or(0);
    let pooled = |name: &String| pools.iter().any(|pool| pool.contains(name));
    let mut rose: Vec<String> = now
        .iter()
        .filter(|(name, count)| !pooled(name) && **count > was(name))
        .map(|(name, count)| format!("{name} {} -> {count}", was(name)))
        .collect();
    for pool in pools {
        let pool_before: usize = pool.iter().map(|name| was(name)).sum();
        let pool_now: usize = pool
            .iter()
            .map(|name| now.get(name).copied().unwrap_or(0))
            .sum();
        if pool_now > pool_before {
            let names: Vec<&str> = pool.iter().map(String::as_str).collect();
            rose.push(format!(
                "moved {} {pool_before} -> {pool_now}",
                names.join(", ")
            ));
        }
    }
    if rose.is_empty() {
        Ok(())
    } else {
        Err(rose)
    }
}
