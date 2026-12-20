//! The folder of a call's records file: under this daemon's home, outside
//! every worktree, readable by this user only, and removed once the call is
//! finished. Nothing here logs: a folder that could not be removed is
//! returned, by its call, for the caller to log.

use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};

use helmsmith_protocol::ids::OperationCallId;

use super::compose::{RecordsFile, FIELDS_FILE, RECORDS_FILE};
use crate::rows::operations::OperationRows;
use helmsmith_kernel::paths::{ensure_private_real_dir, replace_private_file, Paths};
use helmsmith_kernel::store::{Store, StoreError};

/// Writes `file` into `dir`: `dir`'s parent (`Paths::operations_dir`) and
/// `dir` made private with `ensure_private_real_dir`, 0700, which refuses a
/// link at either; the files 0600.
///
/// # Errors
///
/// The file system's, and a link, a file or another user's folder at
/// `dir` or its parent.
pub fn write_records(dir: &Path, file: &RecordsFile) -> io::Result<()> {
    if let Some(parent) = dir.parent() {
        ensure_private_real_dir(parent)?;
    }
    ensure_private_real_dir(dir)?;
    replace_private_file(&dir.join(RECORDS_FILE), &file.records_jsonl)?;
    replace_private_file(&dir.join(FIELDS_FILE), &file.fields_json)
}

/// What a sweep did: how many folders it removed, and each it could not
/// remove or list, by the call its folder names (`None` for a folder that
/// names none, and for the operations folder itself) and the error's kind.
#[derive(Debug, Default)]
pub struct Swept {
    pub removed: u64,
    pub failed: Vec<(Option<OperationCallId>, io::ErrorKind)>,
}

/// Removes `dir` and everything in it; a missing folder is not an error.
/// Nothing is removed unless `dir`'s parent, the operations folder, is a
/// real folder: never through a link.
///
/// # Errors
///
/// `NotADirectory` when the operations folder is a link or a file; else
/// the file system's, but `NotFound` and `NotADirectory` for `dir` itself
/// (nothing there).
pub fn remove_call_dir(dir: &Path) -> io::Result<()> {
    if let Some(parent) = dir.parent() {
        if !real_folder(parent)? {
            return Ok(());
        }
    }
    remove(dir).map(|_| ())
}

/// Removes the folder of every finished call (`Store::finished_call_ids`)
/// and every folder under `operations_dir` that names no call. A call that
/// is not finished keeps its folder even when this build cannot read its
/// row. A folder that cannot be removed does not stop the sweep: it is in
/// [`Swept::failed`]. An operations folder that is a link or a file is in
/// it too, with no call, and nothing is removed.
///
/// # Errors
///
/// The store's.
pub async fn sweep_call_dirs(store: &Store, paths: &Paths) -> Result<Swept, StoreError> {
    let mut swept = Swept::default();
    match real_folder(&paths.operations_dir()) {
        Ok(true) => {}
        Ok(false) => return Ok(swept),
        Err(e) => {
            swept.failed.push((None, e.kind()));
            return Ok(swept);
        }
    }
    for id in store.finished_call_ids().await? {
        swept.note(Some(id), remove(&paths.operation_call_dir(id)));
    }
    let dirs = match folders(&paths.operations_dir()) {
        Ok(dirs) => dirs,
        Err(e) => {
            swept.failed.push((None, e.kind()));
            Vec::new()
        }
    };
    for dir in dirs {
        let name = dir.file_name().unwrap_or_default();
        if !names_a_call(store, name).await? {
            swept.note(None, remove(&dir));
        }
    }
    Ok(swept)
}

impl Swept {
    /// Counts a folder removed, or keeps why it was not.
    fn note(&mut self, call: Option<OperationCallId>, removed: io::Result<bool>) {
        match removed {
            Ok(removed) => self.removed += u64::from(removed),
            Err(e) => self.failed.push((call, e.kind())),
        }
    }
}

/// Whether `dir` is a real folder (`true`) or nothing is there (`false`),
/// read without following a link.
///
/// # Errors
///
/// `NotADirectory` for a link or a file at `dir`, and the file system's.
fn real_folder(dir: &Path) -> io::Result<bool> {
    match std::fs::symlink_metadata(dir) {
        Ok(meta) if meta.is_dir() => Ok(true),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::NotADirectory,
            "not a real folder",
        )),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// The folders in `dir`; none when it is not there.
fn folders(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    Ok(entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .collect())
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

/// Removes `dir` and everything in it; whether there was one to remove (a
/// path under something that is not a folder holds none).
fn remove(dir: &Path) -> io::Result<bool> {
    match std::fs::remove_dir_all(dir) {
        Ok(()) => Ok(true),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(false)
        }
        Err(e) => Err(e),
    }
}
