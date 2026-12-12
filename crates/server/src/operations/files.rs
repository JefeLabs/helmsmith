//! The folder of a call's records file: under this daemon's home, outside
//! every worktree, readable by this user only, and removed once the call is
//! finished. Nothing here logs.

use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};

use smithagents_core::ids::OperationCallId;

use super::compose::{RecordsFile, FIELDS_FILE, RECORDS_FILE};
use crate::paths::{ensure_private_dir, replace_private_file, Paths};
use crate::store::{Store, StoreError};

/// Writes `file` into `dir`: `dir`'s parent (`Paths::operations_dir`) and
/// `dir` made private with `ensure_private_dir`, 0700; the files 0600.
///
/// # Errors
///
/// The file system's.
pub fn write_records(dir: &Path, file: &RecordsFile) -> io::Result<()> {
    if let Some(parent) = dir.parent() {
        ensure_private_dir(parent)?;
    }
    ensure_private_dir(dir)?;
    replace_private_file(&dir.join(RECORDS_FILE), &file.records_jsonl)?;
    replace_private_file(&dir.join(FIELDS_FILE), &file.fields_json)
}

/// Removes `dir` and everything in it; a missing folder is not an error.
pub fn remove_call_dir(dir: &Path) {
    remove(dir);
}

/// Removes the folder of every finished call (`Store::finished_call_ids`)
/// and every folder under `operations_dir` that names no call; how many. A
/// call that is not finished keeps its folder even when this build cannot
/// read its row.
///
/// # Errors
///
/// The store's.
pub async fn sweep_call_dirs(store: &Store, paths: &Paths) -> Result<u64, StoreError> {
    let mut removed = 0;
    for id in store.finished_call_ids().await? {
        removed += u64::from(remove(&paths.operation_call_dir(id)));
    }
    for dir in folders(&paths.operations_dir()) {
        let name = dir.file_name().unwrap_or_default();
        if !names_a_call(store, name).await? {
            removed += u64::from(remove(&dir));
        }
    }
    Ok(removed)
}

/// The folders in `dir`; none when it cannot be read.
fn folders(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .collect()
}

/// Whether `name` is the id of a call this daemon keeps, written as
/// `Paths::operation_call_dir` writes it.
async fn names_a_call(store: &Store, name: &OsStr) -> Result<bool, StoreError> {
    let id = name.to_str().and_then(|name| {
        name.parse::<OperationCallId>()
            .ok()
            .filter(|id| id.to_string() == name)
    });
    let Some(id) = id else {
        return Ok(false);
    };
    match store.call(id).await {
        Ok(call) => Ok(call.is_some()),
        // Its row is there, though this build cannot read it.
        Err(StoreError::Corrupt(_)) => Ok(true),
        Err(e) => Err(e),
    }
}

/// Removes `dir` and everything in it; whether there was one to remove.
fn remove(dir: &Path) -> bool {
    std::fs::remove_dir_all(dir).is_ok()
}
