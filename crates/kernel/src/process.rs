//! The command every program the daemon runs as a child of its own starts
//! from: an agent's, a sign-in check's and a sandbox tool's; and the one way
//! the daemon starts a program.
//!
//! A child gets every descriptor of the daemon that is not marked to close at
//! its start. A terminal's PTY is opened unmarked for a moment, and a child
//! that kept it could read the person's terminal and type into a shell that
//! runs outside any sandbox. So the daemon starts every program through
//! [`spawn`] or [`spawn_std`], which hold the fence while the child starts,
//! and opens a PTY only in [`with_no_program_starting`], which holds it alone.
//! A guard test of the runtime finds every other start in the daemon's code.

use std::io;
use std::path::Path;
use std::process::Stdio;
use std::sync::{RwLock, RwLockReadGuard};

use tokio::process::Command;

/// Held for reading while a program starts, for writing while a PTY is made.
static FENCE: RwLock<()> = RwLock::new(());

/// The fence held while a program starts: no PTY is made until it is dropped.
pub struct Starting(#[allow(dead_code)] RwLockReadGuard<'static, ()>);

/// Holds the fence while a program starts. Programs start side by side.
pub fn starting() -> Starting {
    // Nothing is guarded but the order, so a poisoned fence is still a fence.
    Starting(FENCE.read().unwrap_or_else(|e| e.into_inner()))
}

/// Runs `make` while no program starts: for making a PTY, whose descriptors are
/// not yet marked to close when a program starts.
pub fn with_no_program_starting<T>(make: impl FnOnce() -> T) -> T {
    let _alone = FENCE.write().unwrap_or_else(|e| e.into_inner());
    make()
}

/// Starts `cmd`, holding the fence until it has started: the program is
/// running, or has failed to start, when this returns.
///
/// # Errors
///
/// The start's error.
pub fn spawn(cmd: &mut Command) -> io::Result<tokio::process::Child> {
    let _starting = starting();
    cmd.spawn()
}

/// [`spawn`] for a command of the standard library.
///
/// # Errors
///
/// The start's error.
pub fn spawn_std(cmd: &mut std::process::Command) -> io::Result<std::process::Child> {
    let _starting = starting();
    cmd.spawn()
}

/// `file` with `args` in `cwd`: its stdio piped, killed when dropped, and
/// leading a process group of its own (so it can be stopped together with
/// what it started, see [`GroupKiller`](crate::child_env::GroupKiller)). The
/// caller gives it its environment.
pub fn command(file: &Path, args: Vec<String>, cwd: &Path) -> Command {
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

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;

    /// A program start holds the fence for as long as it starts, so a terminal's PTY is never
    /// opened while a child could inherit it.
    #[test]
    fn no_pty_opens_while_a_program_starts() {
        let starting = starting();
        let (opened, told) = mpsc::channel();
        let opening = std::thread::spawn(move || {
            with_no_program_starting(|| ());
            opened.send(()).unwrap();
        });
        assert!(told.recv_timeout(Duration::from_millis(300)).is_err());
        drop(starting);
        told.recv_timeout(Duration::from_secs(5)).unwrap();
        opening.join().unwrap();
    }

    #[test]
    fn programs_start_side_by_side() {
        let first = starting();
        let second = starting();
        drop((first, second));
    }
}
