//! The move of the data folder, as the app runs it: what the app knows of
//! its data folder ([`DataFolderMove`], a global set by `run` only, so no
//! test's app has one), and the steps that stop the daemons on this
//! computer and run `helmsmithd move-home` ([`DaemonSteps`]). What the card
//! says, and the order of the steps, are the desktop model's
//! ([`crate::desktop_model::data_folder`]).

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

use futures::channel::oneshot;
use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use gpui_kit::{App, AsyncApp, Global, WeakEntity};

use crate::app_root::AppRoot;
use crate::desktop_model::data_folder::{
    failure_line, move_state, plan_to_move, DataFolder, MovePlan, MoveState, MoveSteps,
};
use crate::workspaces::WorkspaceList;

/// What the card says when a daemon could not be stopped, for a reason
/// other than that it did not stop.
const STOP_FAILED: &str = "A daemon could not be stopped.";
/// The longest the app waits for a daemon to stop before a move.
const STOP_WITHIN: Duration = Duration::from_secs(30);

/// What the app knows of its data folder, for the card and Settings' Data
/// folder section. Set by [`crate::app::run`] when the home was not given.
pub struct DataFolderMove {
    pub folder: DataFolder,
    pub app_home: PathBuf,
    /// The daemon's program, which runs `move-home`.
    pub daemon_bin: PathBuf,
    /// The window's root, once it is made: it lets go of its links and its
    /// saves before a move.
    pub root: Option<WeakEntity<AppRoot>>,
}

impl Global for DataFolderMove {}

impl DataFolderMove {
    /// Whether the card has anything to offer, read from the disk alone:
    /// safe at any time, the root's list unread.
    pub fn offers(&self) -> bool {
        move_state(&self.folder, &self.app_home, &WorkspaceList::local_only()) != MoveState::Nothing
    }

    /// What the card offers now, read from the disk, Workspaces named as the
    /// root's list names them. It reads the root: never call it while the
    /// root is being updated (a shell is built inside such an update), only
    /// from a deferred call, a press or a task.
    pub fn state(&self, cx: &App) -> MoveState {
        match self.root.as_ref().and_then(WeakEntity::upgrade) {
            Some(root) => move_state(&self.folder, &self.app_home, root.read(cx).list()),
            None => move_state(&self.folder, &self.app_home, &WorkspaceList::local_only()),
        }
    }

    /// The plan of the move from the old folder. It reads the root, as
    /// [`DataFolderMove::state`] does.
    pub fn plan_to_move(&self, cx: &App) -> MovePlan {
        match self.root.as_ref().and_then(WeakEntity::upgrade) {
            Some(root) => plan_to_move(&self.folder, root.read(cx).list()),
            None => plan_to_move(&self.folder, &WorkspaceList::local_only()),
        }
    }

    /// The steps of a move, run from `cx`.
    pub fn steps(&self, cx: &App) -> DaemonSteps {
        let (root, app_home, async_cx) = (self.root.clone(), self.app_home.clone(), cx.to_async());
        DaemonSteps::new(
            self.daemon_bin.clone(),
            Box::new(move || release(&async_cx, root.as_ref(), &app_home)),
        )
        .with_app_home(self.app_home.clone())
    }
}

/// The root lets go of its link and its saves, and the returned future ends
/// once the link's thread has; with no root, only the saves under the app
/// home stop.
fn release(
    cx: &AsyncApp,
    root: Option<&WeakEntity<AppRoot>>,
    app_home: &std::path::Path,
) -> LocalBoxFuture<'static, ()> {
    crate::atomic_file::release_home(app_home);
    let joined = root.and_then(|root| {
        cx.update(|cx| root.update(cx, |root, cx| root.release_home(cx)))
            .unwrap_or_else(|_| {
                tracing::warn!("the window's root is gone; nothing else to let go of");
                None
            })
    });
    async move {
        if let Some(joined) = joined {
            joined.await;
        }
    }
    .boxed_local()
}

/// The steps of a move on this computer: the daemon's own stop (a SIGTERM
/// once it proved the home's token, never a SIGKILL) and `helmsmithd` run
/// with the move's arguments. Its output is never logged: it holds paths.
pub struct DaemonSteps {
    daemon_bin: PathBuf,
    release: Box<dyn Fn() -> LocalBoxFuture<'static, ()>>,
    /// The app home a press lets go of, once known.
    app_home: Option<PathBuf>,
}

impl DaemonSteps {
    /// Steps that run `daemon_bin` and let the app go of its folder with
    /// `release`.
    pub fn new(
        daemon_bin: PathBuf,
        release: Box<dyn Fn() -> LocalBoxFuture<'static, ()>>,
    ) -> DaemonSteps {
        DaemonSteps {
            daemon_bin,
            release,
            app_home: None,
        }
    }

    /// These steps, for the app home `app_home`: once it is let go of, no
    /// press runs.
    #[must_use]
    pub fn with_app_home(mut self, app_home: PathBuf) -> DaemonSteps {
        self.app_home = Some(app_home);
        self
    }
}

impl MoveSteps for DaemonSteps {
    fn released(&self) -> bool {
        self.app_home
            .as_deref()
            .is_some_and(crate::atomic_file::is_released)
    }

    fn release(&self) -> LocalBoxFuture<'static, ()> {
        (self.release)()
    }

    fn stop_daemon(&self, home: PathBuf) -> LocalBoxFuture<'static, Result<(), String>> {
        let (tx, rx) = oneshot::channel();
        let started = std::thread::Builder::new()
            .name("helmsmith-move-stop".into())
            .spawn(move || {
                let stopped = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|e| {
                        tracing::warn!(kind = ?e.kind(), "a daemon could not be stopped");
                        STOP_FAILED.to_owned()
                    })
                    .and_then(|runtime| {
                        runtime
                            .block_on(helmsmith_client::stop_daemon(&home, STOP_WITHIN))
                            .map_err(|e| stop_failure(&e))
                    });
                let _ = tx.send(stopped);
            });
        async move {
            if started.is_err() {
                return Err(STOP_FAILED.to_owned());
            }
            rx.await.unwrap_or_else(|_| Err(STOP_FAILED.to_owned()))
        }
        .boxed_local()
    }

    fn run(&self, args: Vec<OsString>) -> LocalBoxFuture<'static, Result<String, String>> {
        let (tx, rx) = oneshot::channel();
        let bin = self.daemon_bin.clone();
        let started = std::thread::Builder::new()
            .name("helmsmith-move-run".into())
            .spawn(move || {
                let ran = Command::new(&bin)
                    .args(&args)
                    .stdin(Stdio::null())
                    .output()
                    .map_err(|e| {
                        tracing::warn!(kind = ?e.kind(), "the daemon's program could not be run");
                        "The daemon's program could not be run.".to_owned()
                    })
                    .and_then(|out| {
                        if out.status.success() {
                            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
                        } else {
                            Err(failure_line(&String::from_utf8_lossy(&out.stderr)))
                        }
                    });
                let _ = tx.send(ran);
            });
        async move {
            if started.is_err() {
                return Err("The daemon's program could not be run.".to_owned());
            }
            rx.await
                .unwrap_or_else(|_| Err("The daemon's program could not be run.".to_owned()))
        }
        .boxed_local()
    }
}

/// What the card says when a daemon could not be stopped: the client's
/// sentence that it did not stop, which names no path, or else a fixed one,
/// with only the error's kind logged (the client's other errors name a
/// path).
fn stop_failure(e: &helmsmith_client::EnsureError) -> String {
    use helmsmith_client::EnsureError;
    match e {
        EnsureError::DaemonDidNotStop => e.to_string(),
        EnsureError::Io { what, source, .. } => {
            tracing::warn!(what, kind = ?source.kind(), "a daemon could not be stopped");
            STOP_FAILED.to_owned()
        }
        _ => {
            tracing::warn!("a daemon could not be stopped");
            STOP_FAILED.to_owned()
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use helmsmith_client::EnsureError;

    use super::stop_failure;

    /// The card says why a daemon did not stop in a sentence that names no
    /// path, whatever the client's error held.
    #[test]
    fn a_daemon_that_could_not_be_stopped_is_said_with_no_path() {
        let place = "/path/to/home/run/daemon.lock";
        for e in [
            EnsureError::Io {
                what: "could not probe",
                path: PathBuf::from(place),
                source: std::io::Error::from(std::io::ErrorKind::PermissionDenied),
            },
            EnsureError::StartTimeout {
                log: PathBuf::from(place),
            },
        ] {
            let said = stop_failure(&e);
            assert!(!said.contains("/path/to"), "a sentence names a path");
            assert_eq!(said, "A daemon could not be stopped.");
        }
        assert_eq!(
            stop_failure(&EnsureError::DaemonDidNotStop),
            EnsureError::DaemonDidNotStop.to_string()
        );
    }
}
