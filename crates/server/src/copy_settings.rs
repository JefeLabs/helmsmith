//! A repository's Claude Code settings files, as the daemon reads or copies them for an
//! agent's working copies. A settings file is content: it is read only when it is a regular
//! file reached through no link, never past [`SETTINGS_FILE_MAX`], and never logged.

use std::io::ErrorKind;
use std::path::Path;

use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::git;

/// The most bytes of a settings file the daemon reads or copies.
pub const SETTINGS_FILE_MAX: u64 = 256 * 1024;
/// A repository's own settings, relative to its folder.
pub const PROJECT_SETTINGS: &str = ".claude/settings.json";
/// A repository's local settings, which git usually ignores.
pub const LOCAL_SETTINGS: &str = ".claude/settings.local.json";

/// The folder both settings files are in, relative to a repository's folder.
const CLAUDE_FOLDER: &str = ".claude";

/// What copying the local settings into a new copy did. `Left` carries a fixed class.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalCopy {
    Copied,
    NotThere,
    Left(&'static str),
}

/// Copies `repository`'s `LOCAL_SETTINGS` into `copy` (a working copy just made of it) when:
/// the source is a regular file (not a link, nor in a linked `.claude`) of at most
/// `SETTINGS_FILE_MAX` bytes; `copy`'s `.claude` is absent or a folder that is not a link;
/// nothing is at the target; and git, run in `copy`, ignores `LOCAL_SETTINGS` there. Written
/// new (never over a file), mode 0600.
pub async fn copy_local_settings(repository: &Path, copy: &Path) -> LocalCopy {
    let text = match read_source(repository).await {
        Ok(Some(text)) => text,
        Ok(None) => return LocalCopy::NotThere,
        Err(class) => return LocalCopy::Left(class),
    };
    let folder_there = match target_place(copy).await {
        Ok(there) => there,
        Err(class) => return LocalCopy::Left(class),
    };
    if let Err(class) = ignored_in(copy).await {
        return LocalCopy::Left(class);
    }
    match write_new(copy, folder_there, &text).await {
        Ok(()) => LocalCopy::Copied,
        Err(class) => LocalCopy::Left(class),
    }
}

/// The local settings file of `repository`, read whole; `None` when it or its `.claude` is
/// not there. A link (the file or its folder), anything but a regular file, or a file past
/// [`SETTINGS_FILE_MAX`] is refused by its class, before and after it is opened.
async fn read_source(repository: &Path) -> Result<Option<Vec<u8>>, &'static str> {
    for (path, folder) in [
        (repository.join(CLAUDE_FOLDER), true),
        (repository.join(LOCAL_SETTINGS), false),
    ] {
        match tokio::fs::symlink_metadata(&path).await {
            Ok(meta) if folder && meta.is_dir() => {}
            Ok(meta) if !folder && meta.is_file() => {
                if meta.len() > SETTINGS_FILE_MAX {
                    return Err("source_too_large");
                }
            }
            Ok(_) => return Err("source_not_a_file"),
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err("source_unreadable"),
        }
    }
    let mut file = tokio::fs::File::open(repository.join(LOCAL_SETTINGS))
        .await
        .map_err(|_| "source_unreadable")?;
    let opened = file.metadata().await.map_err(|_| "source_unreadable")?;
    if !opened.is_file() {
        return Err("source_not_a_file");
    }
    let mut text = Vec::new();
    let mut limited = (&mut file).take(SETTINGS_FILE_MAX + 1);
    limited
        .read_to_end(&mut text)
        .await
        .map_err(|_| "source_unreadable")?;
    if text.len() as u64 > SETTINGS_FILE_MAX {
        return Err("source_too_large");
    }
    Ok(Some(text))
}

/// Whether `copy`'s `.claude` is there as a folder (`false`: absent), with nothing at the
/// target; links are never followed.
async fn target_place(copy: &Path) -> Result<bool, &'static str> {
    let folder_there = match tokio::fs::symlink_metadata(copy.join(CLAUDE_FOLDER)).await {
        Ok(meta) if meta.is_dir() => true,
        Ok(_) => return Err("claude_folder_not_a_folder"),
        Err(e) if e.kind() == ErrorKind::NotFound => false,
        Err(_) => return Err("write_failed"),
    };
    if folder_there {
        match tokio::fs::symlink_metadata(copy.join(LOCAL_SETTINGS)).await {
            Ok(_) => return Err("target_there"),
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(_) => return Err("write_failed"),
        }
    }
    Ok(folder_there)
}

/// `Ok` when git, run in `copy` and never looking above it, ignores [`LOCAL_SETTINGS`] there.
async fn ignored_in(copy: &Path) -> Result<(), &'static str> {
    let top = tokio::fs::canonicalize(copy)
        .await
        .map_err(|_| "ignore_unknown")?;
    let names = [LOCAL_SETTINGS.to_owned()];
    let ignored = git::ignored_names(copy, &top, &names)
        .await
        .map_err(|_| "ignore_unknown")?;
    if ignored.contains(LOCAL_SETTINGS) {
        Ok(())
    } else {
        Err("not_ignored")
    }
}

/// Writes `text` as `copy`'s local settings, a new file of mode 0600; `.claude` is made first
/// when it was not there (one level, so a link put in its place meanwhile fails the making
/// rather than being followed). When the file is not written, a `.claude` made for it is
/// removed while it is empty.
async fn write_new(copy: &Path, folder_there: bool, text: &[u8]) -> Result<(), &'static str> {
    let folder = copy.join(CLAUDE_FOLDER);
    if !folder_there {
        tokio::fs::create_dir(&folder)
            .await
            .map_err(|_| "write_failed")?;
    }
    let written = write_file_new(&copy.join(LOCAL_SETTINGS), text).await;
    if written.is_err() && !folder_there {
        let _ = tokio::fs::remove_dir(&folder).await;
    }
    written
}

/// `text` written to `target`, which must not be there: anything there is `target_there`
/// and left as it is. A file this made and could not write whole is removed.
async fn write_file_new(target: &Path, text: &[u8]) -> Result<(), &'static str> {
    let mut file = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(target)
        .await
        .map_err(|e| match e.kind() {
            ErrorKind::AlreadyExists => "target_there",
            _ => "write_failed",
        })?;
    let written = match file.write_all(text).await {
        Ok(()) => file.flush().await,
        Err(e) => Err(e),
    };
    if written.is_err() {
        drop(file);
        let _ = tokio::fs::remove_file(target).await;
        return Err("write_failed");
    }
    Ok(())
}
