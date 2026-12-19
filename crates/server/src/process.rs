//! The command every program the daemon runs as a child of its own starts
//! from: an agent's, a sign-in check's and a sandbox tool's.

use std::path::Path;
use std::process::Stdio;

use tokio::process::Command;

/// `file` with `args` in `cwd`: its stdio piped, killed when dropped, and
/// leading a process group of its own (so it can be stopped together with
/// what it started, see [`GroupKiller`](crate::child_env::GroupKiller)). The
/// caller gives it its environment.
pub(crate) fn command(file: &Path, args: Vec<String>, cwd: &Path) -> Command {
    let mut cmd = Command::new(file);
    cmd.args(args)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true);
    cmd
}
