//! A program's own sign-in folder of this daemon: `<home>/claude-config` for
//! Claude Code, `<home>/codex-home` for Codex. The daemon makes it and keeps
//! it private; the program writes its login into it. Nothing here reads,
//! writes, copies or removes anything inside it, and no message names a path.

use std::io;
use std::path::{Path, PathBuf};

use helmsmith_protocol::agent::AgentProgram;
use helmsmith_protocol::sign_ins::{KeptFolder, SignInChoice};

use super::record::SignInsRecord;

/// The folder of `program`: `stored` when the record holds one (a moved
/// home's program keeps the folder it signed in from), else the one under
/// `home`. agy has none here: its folder is its `--gemini_dir`, which the
/// daemon gives it apart from any sign-in, and its stored entry is read there.
pub fn own_folder(stored: Option<&Path>, home: &Path, program: AgentProgram) -> Option<PathBuf> {
    match program {
        AgentProgram::Agy => None,
        _ => stored
            .map(Path::to_path_buf)
            .or_else(|| home_own_folder(home, program)),
    }
}

/// Whether `program` signs in from a folder a move kept in the old data
/// folder, and whether that folder is still there (checked, never made):
/// Claude Code's and Codex's while their choice is `own_folder`, the only
/// choice that uses it; agy's whatever the choice, since agy runs in its
/// folder for every sign-in.
pub fn kept_folder(record: &SignInsRecord, program: AgentProgram) -> Option<KeptFolder> {
    let stored = record.own_folder_of(program)?;
    if program != AgentProgram::Agy && record.assignment(program).choice != SignInChoice::OwnFolder
    {
        return None;
    }
    Some(if stored_folder_is_there(stored).is_ok() {
        KeptFolder::There
    } else {
        KeptFolder::Gone
    })
}

/// The folder of `program` under `home`, whatever the record holds.
fn home_own_folder(home: &Path, program: AgentProgram) -> Option<PathBuf> {
    match program {
        AgentProgram::ClaudeCode => Some(home.join("claude-config")),
        AgentProgram::Codex => Some(home.join("codex-home")),
        AgentProgram::Agy => None,
    }
}

/// Checks that a stored folder (one a moved home's program kept signing in
/// from) is still a folder, never a link. It is never made: made again, it
/// would bring back the old home it was in, which a person may have
/// removed.
///
/// # Errors
/// An error that names no path, when it is gone, is a link or is not a
/// folder.
pub fn stored_folder_is_there(path: &Path) -> io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(found) if found.file_type().is_symlink() => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the sign-in folder is a link",
        )),
        Ok(found) if found.is_dir() => Ok(()),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "the sign-in folder is not a folder",
        )),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Err(io::Error::new(
            io::ErrorKind::NotFound,
            "the sign-in folder is not there",
        )),
        Err(e) => Err(e),
    }
}

/// Makes `path` (and its parents) and sets its mode to 0700 where the system
/// has modes, each time it is called. Reads, writes, copies and removes
/// nothing inside it.
///
/// # Errors
/// An error when `path` exists and is not a folder, or is a link (a link is
/// never followed), or when the folder cannot be made or its mode set. The
/// error names no path.
pub fn make_own_folder(path: &Path) -> io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(found) if found.file_type().is_symlink() => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the sign-in folder is a link",
            ));
        }
        Ok(found) if !found.is_dir() => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "the sign-in folder is not a folder",
            ));
        }
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => create_private(path)?,
        Err(e) => return Err(e),
    }
    private(path)
}

/// Makes the folder and its parents; on unix the folder itself is born 0700,
/// so there is no moment it has the umask's mode.
fn create_private(path: &Path) -> io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)
}

#[cfg(unix)]
fn private(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
}

#[cfg(not(unix))]
fn private(_path: &Path) -> io::Result<()> {
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use helmsmith_protocol::agent::AgentProgram;

    use super::*;

    #[test]
    fn an_own_folder_is_made_private_and_nothing_inside_it_is_touched() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let path = own_folder(None, tmp.path(), AgentProgram::Codex).unwrap();
        assert!(
            path.ends_with("codex-home")
                && own_folder(None, tmp.path(), AgentProgram::Agy).is_none()
        );
        make_own_folder(&path).unwrap();
        std::fs::write(path.join("auth.json"), b"stand-in").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        make_own_folder(&path).unwrap();
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(std::fs::read(path.join("auth.json")).unwrap(), b"stand-in");
        let file = tmp.path().join("claude-config");
        std::fs::write(&file, b"x").unwrap();
        assert!(make_own_folder(&file).is_err());
        let link = tmp.path().join("linked");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert!(make_own_folder(&link).is_err());
    }

    #[test]
    fn a_stored_folder_is_checked_never_made() {
        let tmp = tempfile::tempdir().unwrap();
        let gone = tmp.path().join("old").join("claude-config");
        let e = stored_folder_is_there(&gone).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::NotFound);
        assert!(!tmp.path().join("old").exists(), "the old home was made");
        assert!(!e.to_string().contains(tmp.path().to_str().unwrap()));
        std::fs::create_dir_all(&gone).unwrap();
        stored_folder_is_there(&gone).unwrap();
    }

    #[test]
    fn a_kept_folder_is_reported_where_it_is_used_and_checked_never_made() {
        use crate::assignment::Assignment;
        use helmsmith_protocol::sign_ins::SignInChoice;
        let tmp = tempfile::tempdir().unwrap();
        let kept = tmp.path().join("old").join("claude-config");
        let mut record = SignInsRecord::default();
        assert_eq!(kept_folder(&record, AgentProgram::ClaudeCode), None);
        record.set_own_folder(AgentProgram::ClaudeCode, kept.clone());
        record.set_own_folder(AgentProgram::Agy, tmp.path().join("old").join("agy-home"));
        // Claude Code's kept folder is used only with the choice own_folder;
        // agy's always.
        assert_eq!(kept_folder(&record, AgentProgram::ClaudeCode), None);
        assert_eq!(
            kept_folder(&record, AgentProgram::Agy),
            Some(KeptFolder::Gone)
        );
        let own = Assignment {
            choice: SignInChoice::OwnFolder,
            ..Assignment::default()
        };
        record.set_assignment(AgentProgram::ClaudeCode, &own);
        assert_eq!(
            kept_folder(&record, AgentProgram::ClaudeCode),
            Some(KeptFolder::Gone)
        );
        assert!(!tmp.path().join("old").exists(), "a kept folder was made");
        std::fs::create_dir_all(&kept).unwrap();
        assert_eq!(
            kept_folder(&record, AgentProgram::ClaudeCode),
            Some(KeptFolder::There)
        );
    }

    #[test]
    fn a_stored_folder_wins_and_agy_has_none_here() {
        let home = Path::new("/path/to/new");
        let old = Path::new("/path/to/old/claude-config");
        assert_eq!(
            own_folder(Some(old), home, AgentProgram::ClaudeCode),
            Some(old.to_path_buf())
        );
        assert_eq!(
            own_folder(None, home, AgentProgram::ClaudeCode),
            Some(home.join("claude-config"))
        );
        assert_eq!(own_folder(Some(old), home, AgentProgram::Agy), None);
    }

    #[test]
    fn claude_codes_folder_is_claude_config_and_an_error_names_no_path() {
        let tmp = tempfile::tempdir().unwrap();
        let path = own_folder(None, tmp.path(), AgentProgram::ClaudeCode).unwrap();
        assert!(path.ends_with("claude-config"));
        std::fs::write(&path, b"x").unwrap();
        let e = make_own_folder(&path).unwrap_err();
        assert!(!e.to_string().contains(tmp.path().to_str().unwrap()));
    }
}
