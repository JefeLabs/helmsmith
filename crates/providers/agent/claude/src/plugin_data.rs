//! The empty data folder a skill pack's turn leaves behind.
//!
//! Claude Code, pointed at a pack with `--plugin-dir`, makes an empty
//! `plugins/data/<pack>-inline` folder in its configuration folder, and
//! nothing else. Once the last turn on a configuration folder has ended,
//! each such folder that was not there when the first of those turns began,
//! and is still empty, is removed. Nothing else there is touched.

use std::collections::{BTreeSet, HashMap};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};

/// The end of the name Claude Code gives a pack's data folder.
const INLINE: &str = "-inline";

/// The turns running on one configuration folder, and the names its data
/// folder held when the first of them began.
struct Watched {
    turns: usize,
    before: BTreeSet<OsString>,
}

/// Every watched configuration folder, by its path.
fn registry() -> &'static Mutex<HashMap<PathBuf, Watched>> {
    static REGISTRY: OnceLock<Mutex<HashMap<PathBuf, Watched>>> = OnceLock::new();
    REGISTRY.get_or_init(Mutex::default)
}

/// `<config>/plugins/data`.
fn data_of(config_dir: &Path) -> PathBuf {
    config_dir.join("plugins").join("data")
}

/// A turn's watch on its configuration folder: when the last watch on that
/// folder drops, the folder's new, empty pack data folders are removed
/// ([`sweep`]).
pub(crate) struct PluginDataWatch {
    config_dir: PathBuf,
}

/// Starts a turn's watch on `config_dir`. The first watch on a folder takes
/// the names its data folder holds now (none when it is missing).
pub(crate) fn watch(config_dir: &Path) -> PluginDataWatch {
    let mut watched = registry().lock().unwrap_or_else(PoisonError::into_inner);
    watched
        .entry(config_dir.to_owned())
        .or_insert_with(|| Watched {
            turns: 0,
            before: names_in(&data_of(config_dir)),
        })
        .turns += 1;
    PluginDataWatch {
        config_dir: config_dir.to_owned(),
    }
}

impl Drop for PluginDataWatch {
    fn drop(&mut self) {
        let mut watched = registry().lock().unwrap_or_else(PoisonError::into_inner);
        let Some(entry) = watched.get_mut(&self.config_dir) else {
            return;
        };
        entry.turns = entry.turns.saturating_sub(1);
        if entry.turns > 0 {
            return;
        }
        if let Some(ended) = watched.remove(&self.config_dir) {
            // Under the lock: a turn that begins now takes its names after the sweep.
            sweep(&data_of(&self.config_dir), &ended.before);
        }
    }
}

/// The names in `dir`; none when it cannot be read.
fn names_in(dir: &Path) -> BTreeSet<OsString> {
    std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|e| e.file_name())
                .collect()
        })
        .unwrap_or_default()
}

/// Removes, with `remove_dir` alone, each folder in `data` that is not in
/// `before`, whose name ends in `-inline`, and that is a folder and not a
/// link; answers the names removed. One that is not empty is left, and
/// logged at debug by its error's kind.
fn sweep(data: &Path, before: &BTreeSet<OsString>) -> Vec<OsString> {
    let mut removed = Vec::new();
    for name in names_in(data) {
        if before.contains(&name) || !name.to_str().is_some_and(|n| n.ends_with(INLINE)) {
            continue;
        }
        let path = data.join(&name);
        if !std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_dir()) {
            continue;
        }
        match std::fs::remove_dir(&path) {
            Ok(()) => removed.push(name),
            Err(e) => {
                tracing::debug!(kind = ?e.kind(), "a pack's data folder was left");
            }
        }
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(config: &Path) -> PathBuf {
        let data = data_of(config);
        std::fs::create_dir_all(&data).unwrap();
        data
    }

    #[test]
    fn an_empty_inline_folder_that_appeared_is_removed() {
        let tmp = tempfile::tempdir().unwrap();
        let data = data(tmp.path());
        let before = names_in(&data);
        std::fs::create_dir(data.join("superpowers-inline")).unwrap();
        assert_eq!(
            sweep(&data, &before),
            [OsString::from("superpowers-inline")]
        );
        assert!(!data.join("superpowers-inline").exists());
    }

    #[test]
    fn a_folder_that_was_there_a_non_empty_one_and_another_name_are_left() {
        let tmp = tempfile::tempdir().unwrap();
        let data = data(tmp.path());
        std::fs::create_dir(data.join("old-inline")).unwrap();
        let before = names_in(&data);
        std::fs::create_dir(data.join("full-inline")).unwrap();
        std::fs::write(data.join("full-inline").join("kept.json"), "{}").unwrap();
        std::fs::create_dir(data.join("shop-data")).unwrap();
        assert!(sweep(&data, &before).is_empty());
        for name in ["old-inline", "full-inline", "shop-data"] {
            assert!(data.join(name).is_dir(), "{name}");
        }
        assert!(data.join("full-inline").join("kept.json").exists());
    }

    #[test]
    fn a_link_named_like_one_is_left() {
        let tmp = tempfile::tempdir().unwrap();
        let data = data(tmp.path());
        let before = names_in(&data);
        let target = tmp.path().join("elsewhere");
        std::fs::create_dir(&target).unwrap();
        std::os::unix::fs::symlink(&target, data.join("x-inline")).unwrap();
        assert!(sweep(&data, &before).is_empty());
        assert!(std::fs::symlink_metadata(data.join("x-inline"))
            .unwrap()
            .file_type()
            .is_symlink());
        assert!(target.is_dir());
    }

    #[test]
    fn two_turns_on_one_folder_sweep_once_when_the_last_ends() {
        let tmp = tempfile::tempdir().unwrap();
        let data = data(tmp.path());
        let a = watch(tmp.path());
        let b = watch(tmp.path());
        std::fs::create_dir(data.join("superpowers-inline")).unwrap();
        drop(a);
        assert!(
            data.join("superpowers-inline").is_dir(),
            "swept while a turn ran"
        );
        drop(b);
        assert!(!data.join("superpowers-inline").exists());
    }

    #[test]
    fn a_folder_made_while_a_turn_ran_is_judged_against_the_first_turn_s_names() {
        let tmp = tempfile::tempdir().unwrap();
        let data = data(tmp.path());
        let a = watch(tmp.path());
        std::fs::create_dir(data.join("a-inline")).unwrap();
        let b = watch(tmp.path());
        drop(a);
        drop(b);
        assert!(!data.join("a-inline").exists());
    }

    #[test]
    fn a_missing_data_folder_is_no_error() {
        let tmp = tempfile::tempdir().unwrap();
        let (log, _capturing) = helmsmith_kernel::test_log::Log::capture();
        let turn = watch(tmp.path());
        drop(turn);
        assert!(!data_of(tmp.path()).exists());
        for level in ["INFO", "WARN", "ERROR"] {
            assert!(log.lines(level).is_empty(), "{level}");
        }
    }
}
