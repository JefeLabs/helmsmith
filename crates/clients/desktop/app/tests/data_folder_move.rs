//! The move of the data folder in the window's root: the card and the
//! Settings section never read the root, so they are made inside its
//! updates, and a released data folder stops the link, builds no shell and
//! is never written again. No daemon runs: the daemon's program named
//! here does not exist.

mod common;

use std::cell::Cell;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use common::root::{no_remote, offline_shells, open_root, recording_engine};
use common::ui::allow_link_threads;
use gpui_kit::{AppContext as _, Entity, TestAppContext};
use helmsmith_desktop_app::app::app_root::{AppRoot, AppRootOptions, ShellFactory};
use helmsmith_desktop_app::app::data_folder::DataFolderMove;
use helmsmith_desktop_app::app::shell::Quit;
use helmsmith_desktop_app::app::workspaces::{workspace_folder, WorkspaceId, WORKSPACES_FILE};
use helmsmith_desktop_app::app::{shell_options, AppConfig};
use helmsmith_desktop_model::data_folder::{DataFolder, HomeName, MoveState};
use helmsmith_protocol::daemon::HomeKind;
use serde_json::json;

/// Studio's id in the list the tests write.
const STUDIO: &str = "7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11";

fn studio() -> WorkspaceId {
    WorkspaceId::parse(STUDIO).unwrap_or_else(|| panic!("Studio's id"))
}

/// Writes `<home>/app-workspaces.json`: local, then Studio, local open.
fn write_list(home: &Path) {
    fs::create_dir_all(home).unwrap_or_else(|e| panic!("{e}"));
    let list = json!({"version": 1, "last_opened": null,
        "workspaces": [{"id": "local", "name": "Local", "runtime": {"kind": "local"}},
                       {"id": STUDIO, "name": "Studio", "runtime": {"kind": "local"}}]});
    fs::write(home.join(WORKSPACES_FILE), list.to_string()).unwrap_or_else(|e| panic!("{e}"));
}

/// Opens Workspace `id` in the root's window, then lets everything run.
fn open_workspace(
    cx: &mut TestAppContext,
    window: gpui_kit::WindowHandle<gpui_kit::base::Root>,
    root: &Entity<AppRoot>,
    id: &WorkspaceId,
) {
    cx.update_window(window.into(), |_, window, cx| {
        root.update(cx, |root, cx| root.open_workspace(id, window, cx))
    })
    .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    cx.run_until_parked();
}

/// Every file under `dir` and its bytes.
fn snapshot(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).unwrap_or_else(|e| panic!("a folder: {e}")) {
            let path = entry.unwrap_or_else(|e| panic!("an entry: {e}")).path();
            if path.is_dir() {
                folders.push(path);
            } else {
                files.insert(path.clone(), fs::read(&path).unwrap_or_default());
            }
        }
    }
    files
}

/// Shells as the app builds them ([`shell_options`]) with a daemon that does
/// not exist: each link fails to start it on its own thread, then waits an
/// hour before it tries again.
fn missing_daemon_shells(home: &Path) -> ShellFactory {
    let app = AppConfig {
        app_home: home.to_owned(),
        daemon_bin: home.join("bin").join("helmsmithd"),
        version: helmsmith_protocol::VERSION.to_owned(),
        ssh_program: home.join("bin").join("no-ssh"),
        data_folder: None,
    };
    Box::new(move |workspace, runtime, folder| {
        let mut options = shell_options(
            &app,
            helmsmith_desktop_app::FEATURES,
            workspace,
            runtime,
            folder,
        );
        if let Some(link) = options.link.as_mut() {
            link.backoff_min = Duration::from_secs(3600);
            link.backoff_max = Duration::from_secs(3600);
        }
        options
    })
}

/// The card on the Workspaces page and Settings' Data folder section are
/// made while the root is made, and the section again while a switch
/// builds a shell inside an update of the root: neither reads the root.
#[gpui_kit::test]
fn the_card_and_the_section_are_made_inside_an_update_of_the_root(cx: &mut TestAppContext) {
    allow_link_threads(cx);
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let user = tmp.path().join("user");
    let home = user.join(".smithagents");
    write_list(&home);
    cx.update(|cx| {
        cx.set_global(DataFolderMove {
            folder: DataFolder {
                user_home: user.clone(),
                kind: HomeKind::OldNotMoved,
            },
            app_home: home.clone(),
            daemon_bin: tmp.path().join("no-helmsmithd"),
            root: None,
        });
    });
    let (tab_host, _, _) = recording_engine();
    let (shells, _) = offline_shells(&home, |_| vec![]);
    let (window, root) = open_root(
        cx,
        AppRootOptions {
            app_home: home.clone(),
            tab_host: Some(tab_host),
            shells,
            list_read_only: false,
            remote: no_remote(&home),
        },
    );
    cx.update(|cx| {
        cx.global_mut::<DataFolderMove>().root = Some(root.downgrade());
    });
    cx.run_until_parked();
    open_workspace(cx, window, &root, &studio());
    assert_eq!(
        root.read_with(cx, |root, _| root.open_id().clone()),
        studio(),
        "the switch did not end"
    );
}

/// What the data folder offers, and the plan of its move, are read from
/// the disk alone: never from the root, so they can be read at any time,
/// inside an update of the root too (a shell is built in one). The
/// Workspaces are named as the list on disk names them.
#[gpui_kit::test]
fn the_data_folder_is_read_without_the_root_even_inside_its_update(cx: &mut TestAppContext) {
    allow_link_threads(cx);
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let user = tmp.path().join("user");
    let home = user.join(".smithagents");
    write_list(&home);
    let studio_home = workspace_folder(&home, &studio());
    fs::create_dir_all(&studio_home).unwrap_or_else(|e| panic!("{e}"));
    fs::write(studio_home.join("smithagents.db"), b"db").unwrap_or_else(|e| panic!("{e}"));
    let (tab_host, _, _) = recording_engine();
    let (shells, _) = offline_shells(&home, |_| vec![]);
    let (_window, root) = open_root(
        cx,
        AppRootOptions {
            app_home: home.clone(),
            tab_host: Some(tab_host),
            shells,
            list_read_only: false,
            remote: no_remote(&home),
        },
    );
    cx.update(|cx| {
        cx.set_global(DataFolderMove {
            folder: DataFolder {
                user_home: user.clone(),
                kind: HomeKind::OldNotMoved,
            },
            app_home: home.clone(),
            daemon_bin: tmp.path().join("no-helmsmithd"),
            root: Some(root.downgrade()),
        });
    });
    let (state, names) = root.update(cx, |_, cx| {
        let moves = cx.global::<DataFolderMove>();
        let names: Vec<HomeName> = moves
            .plan_to_move()
            .nested
            .into_iter()
            .map(|home| home.name)
            .collect();
        (moves.state(), names)
    });
    assert_eq!(state, MoveState::Offer);
    assert_eq!(names, [HomeName::Workspace("Studio".into())]);
}

/// A released data folder: the link's thread has ended when the release's
/// task does, a switch builds no shell, and a Quit writes nothing under the
/// app home.
#[gpui_kit::test]
fn a_released_data_folder_stops_the_link_builds_no_shell_and_is_never_written(
    cx: &mut TestAppContext,
) {
    allow_link_threads(cx);
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let home = tmp.path().join("home");
    write_list(&home);
    let (tab_host, _, _) = recording_engine();
    let (window, root) = open_root(
        cx,
        AppRootOptions {
            app_home: home.clone(),
            tab_host: Some(tab_host),
            shells: missing_daemon_shells(&home),
            list_read_only: false,
            remote: no_remote(&home),
        },
    );
    cx.run_until_parked();
    let shell = root.read_with(cx, |root, _| root.shell().entity_id());
    let state = root.read_with(cx, |root, cx| root.shell().read(cx).state().clone());
    assert!(
        state.read_with(cx, |state, _| state.link().is_some()),
        "the shell has no link to stop"
    );
    let before = snapshot(&home);

    let joined = root.update(cx, |root, cx| root.release_home(cx));
    let ended = Rc::new(Cell::new(false));
    let told = ended.clone();
    cx.spawn(async move |_| {
        if let Some(joined) = joined {
            joined.await;
        }
        told.set(true);
    })
    .detach();
    for _ in 0..200 {
        cx.run_until_parked();
        if ended.get() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(ended.get(), "the link's thread did not end");
    assert!(state.read_with(cx, |state, _| state.link().is_none()));

    open_workspace(cx, window, &root, &studio());
    assert_eq!(
        root.read_with(cx, |root, _| root.shell().entity_id()),
        shell,
        "a shell was built after the release"
    );
    cx.update(|cx| cx.dispatch_action(&Quit));
    cx.run_until_parked();
    assert!(
        snapshot(&home) == before,
        "the app home was written after the release"
    );
}
