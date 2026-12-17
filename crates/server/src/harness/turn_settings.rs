//! A turn's settings file: the deny rules gathered for one turn, in a private
//! file Claude Code is given with `--settings`.

use std::io;
use std::path::{Path, PathBuf};

use crate::paths::{ensure_private_real_dir, write_private_file};

/// A turn's settings file, `<dir>/<uuid>.json` (0600, its folder 0700), removed when dropped.
/// A removal that fails is logged by its kind only.
pub struct TurnSettingsFile {
    path: PathBuf,
}

impl TurnSettingsFile {
    /// Makes `dir` and writes `{"permissions":{"deny":deny}}` there.
    ///
    /// # Errors
    /// The folder or the file cannot be written.
    pub fn write(dir: &Path, deny: &[String]) -> io::Result<TurnSettingsFile> {
        ensure_private_real_dir(dir)?;
        let path = dir.join(format!("{}.json", uuid::Uuid::new_v4()));
        let text = serde_json::json!({ "permissions": { "deny": deny } }).to_string();
        write_private_file(&path, text.as_bytes())?;
        Ok(TurnSettingsFile { path })
    }

    /// Where the file is.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// Two are the same file when their paths are.
impl PartialEq for TurnSettingsFile {
    fn eq(&self, other: &Self) -> bool {
        self.path == other.path
    }
}

impl Eq for TurnSettingsFile {}

/// Its type's name only: never its path.
impl std::fmt::Debug for TurnSettingsFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TurnSettingsFile")
    }
}

impl Drop for TurnSettingsFile {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_file(&self.path) {
            tracing::debug!("a turn's settings file was not removed: {:?}", e.kind());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    /// The permission bits of `path`.
    fn mode(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn the_file_holds_the_rules_privately_and_goes_when_dropped() {
        let tmp = tempfile::TempDir::new().unwrap();
        let dir = tmp.path().join("turn-settings");
        let file =
            TurnSettingsFile::write(&dir, &["Bash(rm*)".to_owned(), "Read(//w/x)".to_owned()])
                .unwrap();
        let text = std::fs::read_to_string(file.path()).unwrap();
        assert_eq!(
            text,
            r#"{"permissions":{"deny":["Bash(rm*)","Read(//w/x)"]}}"#
        );
        assert_eq!(mode(file.path()), 0o600);
        assert_eq!(mode(&dir), 0o700);
        let path = file.path().to_owned();
        drop(file);
        assert!(!path.exists());
    }

    #[test]
    fn the_file_prints_its_type_alone() {
        let tmp = tempfile::TempDir::new().unwrap();
        let file = TurnSettingsFile::write(&tmp.path().join("turn-settings"), &[]).unwrap();
        assert_eq!(format!("{file:?}"), "TurnSettingsFile");
    }
}
