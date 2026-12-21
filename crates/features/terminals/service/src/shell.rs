//! Which program a terminal runs.

use std::ffi::OsStr;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

use portable_pty::CommandBuilder;

/// The shell given by the daemon's flag is not an executable file. It names no path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the terminal shell given is not an executable file")]
pub struct ShellNotExecutable;

/// The program a terminal runs: `flag` when given; else `shell_var` (the daemon's `SHELL`)
/// when it is absolute and executable; else the password database's shell for the user the
/// daemon runs as, or `/bin/sh` when that one is missing or not executable.
///
/// # Errors
///
/// [`ShellNotExecutable`] when `flag` names no executable file.
pub fn resolve_shell(
    flag: Option<&Path>,
    shell_var: Option<&OsStr>,
) -> Result<PathBuf, ShellNotExecutable> {
    if let Some(flag) = flag {
        // Made absolute here, or it would be looked for in each agent's folder.
        let flag = std::path::absolute(flag).map_err(|_| ShellNotExecutable)?;
        return if is_program(&flag) {
            Ok(flag)
        } else {
            Err(ShellNotExecutable)
        };
    }
    let own = shell_var.map(Path::new);
    if let Some(own) = own.filter(|path| path.is_absolute() && is_program(path)) {
        return Ok(own.to_owned());
    }
    // With no variable it reads the password database alone.
    let mut builder = CommandBuilder::new_default_prog();
    builder.env_clear();
    Ok(builder.get_shell().into())
}

/// Whether `path` is a file someone may execute.
fn is_program(path: &Path) -> bool {
    std::fs::metadata(path)
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::fs;

    use helmsmith_test_support::shell_script;

    use super::{is_program, resolve_shell};

    #[test]
    fn the_shell_is_the_flag_then_an_absolute_shell_then_the_password_database() {
        let dir = tempfile::tempdir().unwrap();
        let given = shell_script(&dir.path().join("given"), "exit 0");
        let own = shell_script(&dir.path().join("own"), "exit 0");
        let plain = dir.path().join("plain");
        fs::write(&plain, "exit 0\n").unwrap();
        let missing = dir.path().join("missing");

        for shell_var in [Some(own.as_os_str()), Some(OsStr::new("sh")), None] {
            assert!(resolve_shell(Some(&given), shell_var).unwrap() == given);
            for not_one in [&plain, &missing, &dir.path().to_owned()] {
                let refused = resolve_shell(Some(not_one), shell_var).unwrap_err();
                assert_eq!(
                    refused.to_string(),
                    "the terminal shell given is not an executable file"
                );
            }
        }

        assert!(resolve_shell(None, Some(own.as_os_str())).unwrap() == own);
        // Which shell these give is the computer's own: only what it is, is checked.
        for shell_var in [
            None,
            Some(OsStr::new("sh")),
            Some(plain.as_os_str()),
            Some(missing.as_os_str()),
        ] {
            let found = resolve_shell(None, shell_var).unwrap();
            assert!(found.is_absolute() && is_program(&found));
            assert!(found != plain && found != missing);
        }
    }
}
