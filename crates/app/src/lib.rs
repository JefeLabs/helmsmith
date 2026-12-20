//! SmithAgents native app shell, built on GPUI through `gpui-kit`.
//!
//! [`run`] opens the main window: under the Kit's `Root`, the window's root
//! view ([`app_root::AppRoot`]), which owns the web engine
//! ([`engine::Engine`]) and the list of Workspaces ([`workspaces`]), and holds
//! the docked [`shell::Shell`] of the open Workspace, connected to its daemon
//! through a [`link::DaemonLink`], with its chat tabs ([`tabs::TabManager`])
//! on that engine. `host-desktop` stays a thin `main` that builds the
//! [`AppConfig`], picks the engine and calls [`run`].

pub mod app_lock;
pub mod app_root;
pub mod app_state;
pub mod appearance;
pub mod assets;
pub mod dot_shapes;
pub mod engine;
pub mod feedback;
pub mod layout_store;
pub mod link;
pub mod model;
pub mod notifier;
pub mod plugins_elements;
pub mod registry;
pub mod remote_runner;
pub mod settings;
pub mod shell;
pub mod shell_state;
pub mod tabs;
pub mod theme_adapter;
pub mod tool_icons;
pub mod update;
pub mod view_models;
pub mod views;

pub use helmsmith_agents_model::{
    agent_card_vm, agent_rows_vm, agent_tools_vm, chat_vm, working_copies_vm,
};
pub use helmsmith_desktop_model as desktop_model;
pub use helmsmith_desktop_model::{check_vm, install_vm, persistence, workspace_vm, workspaces};
pub use helmsmith_intents_model::intent_vm;
pub use helmsmith_isolation_model::{isolation_vm, record_vm, sandbox_vm};
pub use helmsmith_limits_model::limits_vm;
pub use helmsmith_monitors_model::{
    alert_marks, alert_notice_vm, alerts_vm, monitor_form_vm, monitors,
};
pub use helmsmith_operations_model::{
    call_vm, on_alert_vm, operation_form_vm, operations, operations_vm,
};
pub use helmsmith_plugins_model::{
    action_runs, action_runs_vm, actions_vm, detail_vm, fields_vm, filters_vm, form_vm,
    plugins_model, record_actions_vm, sheet_vm, table_vm, tools_vm,
};
pub use helmsmith_programs_model::programs_vm;
pub use helmsmith_repositories_model::{deliver_vm, hosts_vm, pull_request_vm};
pub use helmsmith_secrets_model::secrets_vm;
pub use helmsmith_sign_ins_model::sign_ins_vm;

use std::cell::RefCell;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::TitleBar;
use gpui_kit::{
    px, size, App, AppContext as _, Bounds, DisplayId, QuitMode, TitlebarOptions, WindowBounds,
    WindowOptions,
};
use helmsmith_capture::XcapCapturer;
use helmsmith_center_host::CenterTabHost;
use helmsmith_desktop_model::atomic_file;
use helmsmith_runtime_ssh::{BundleRoots, FindBundle, Remote, SshRemote};

use crate::app_lock::{AppLock, LockState};
use crate::app_root::{AppRoot, AppRootOptions, RemoteOptions, ShellFactory};
use crate::app_state::AppStateStore;
use crate::assets::AppAssets;
use crate::feedback::draft::DraftStore;
use crate::feedback::state::{native_file_picker, FeedbackOptions};
use crate::layout_store::{restored_window_bounds, LayoutStore, MIN_WINDOW_SIZE};
use crate::link::LinkConfig;
use crate::persistence::PersistenceWorker;
use crate::registry::Features;
use crate::settings::AppSettingsStore;
use crate::shell::{ShellOptions, TabHostFactory};
use crate::shell_state::Given;
use crate::tabs::{page_origin_from, PAGE_ORIGIN_ENV};
use crate::workspace_vm::runtime_in_sentence;
use crate::workspaces::{Place, Runtime, SshRuntime, Workspace};

/// The main window's title.
pub const WINDOW_TITLE: &str = "SmithAgents";

/// The variable that names the folder of the daemon's bundles for other kinds
/// of machine (`<os>-<arch>/` in it), in place of `<app home>/daemons`.
pub const DAEMONS_DIR_ENV: &str = "SMITHAGENTS_DAEMONS_DIR";

/// What the app runs with. `host-desktop` builds it from the process's
/// environment; tests pass their own.
#[derive(Debug, Clone)]
pub struct AppConfig {
    /// Where the app keeps its files (`SMITHAGENTS_HOME` or `~/.smithagents`,
    /// made absolute): the list of Workspaces, the files every Workspace
    /// shares, and every Workspace's folder
    /// ([`workspace_folder`](workspaces::workspace_folder)). It is the
    /// built-in Workspace's folder and the daemon home of its runtime.
    pub app_home: PathBuf,
    /// The daemon's executable, which the link to a runtime on this computer
    /// starts when no daemon runs in its daemon home.
    pub daemon_bin: PathBuf,
    /// The daemon version this app expects.
    pub version: String,
    /// The `ssh` program a runtime on another machine is reached with.
    /// `host-desktop` names the system's `ssh`; tests name `fake-ssh`.
    pub ssh_program: PathBuf,
}

/// The shell of `workspace` at its usable runtime `runtime`, whose folder on
/// this computer is `folder`: its link, `app-state.json` and the feedback
/// draft in `folder`, the layout and the appearance settings in the app home.
/// No page origin, capturer or file picker: `run`'s factory adds those to
/// what this returns.
///
/// The link to a runtime on this computer is
/// `LinkConfig::new(folder, daemon_bin, version)`: `folder` is its daemon's
/// home, whatever the runtime's id. That to a runtime on another machine is
/// `LinkConfig::remote(SshRemote::new(runtime.remote_config(ssh_program)),
/// runtime_in_sentence(runtime), version)`: its daemon's home is on that
/// machine, and the Workspace's app files are in `folder` all the same.
/// Building it runs nothing: the link's thread does, once the shell starts
/// it. The link goes to `runtime` and to no other, and the shell's
/// `app_state` is `AppStateStore::for_runtime(folder, &workspace.id,
/// &runtime.id)`: for a Workspace's first runtime, the store it always had.
///
/// The one place a Workspace's paths are decided. For `local`, whose folder
/// is the app home, every path is the one the app used before there were
/// several Workspaces.
pub fn shell_options(
    app: &AppConfig,
    workspace: &Workspace,
    runtime: &Runtime,
    folder: &Path,
) -> ShellOptions {
    let link = match &runtime.place {
        Place::ThisComputer => LinkConfig::new(
            folder.to_owned(),
            app.daemon_bin.clone(),
            app.version.clone(),
        ),
        Place::Ssh(ssh) => LinkConfig::remote(
            Arc::new(SshRemote::new(ssh.remote_config(&app.ssh_program))),
            runtime_in_sentence(runtime),
            app.version.clone(),
        ),
    };
    ShellOptions {
        link: Some(link),
        layout: Some(LayoutStore::new(&app.app_home)),
        settings: Some(AppSettingsStore::new(&app.app_home)),
        app_state: Some(AppStateStore::for_runtime(
            folder,
            &workspace.id,
            &runtime.id,
        )),
        given: Given::default().with(FeedbackOptions {
            store: Some(DraftStore::new(folder)),
            ..Default::default()
        }),
        ..Default::default()
    }
}

/// How the root reaches another machine. `remotes`:
/// `SshRemote::new(ssh.remote_config(&app.ssh_program))`; `bundles`:
/// `BundleRoots::for_app(&app.app_home, <daemon_bin canonicalised, as given
/// when that fails>, daemons_dir_env)` (S14: a link to the daemon names the
/// folder it is in). `run` passes `std::env::var_os(DAEMONS_DIR_ENV)`;
/// nothing else reads it.
pub fn remote_options(app: &AppConfig, daemons_dir_env: Option<OsString>) -> RemoteOptions {
    let ssh_program = app.ssh_program.clone();
    let daemon_bin = app
        .daemon_bin
        .canonicalize()
        .unwrap_or_else(|_| app.daemon_bin.clone());
    RemoteOptions {
        remotes: Box::new(move |ssh: &SshRuntime| {
            Arc::new(SshRemote::new(ssh.remote_config(&ssh_program))) as Arc<dyn Remote>
        }),
        bundles: BundleRoots::for_app(&app.app_home, &daemon_bin, daemons_dir_env),
    }
}

/// Shared background coalescing persistence worker installed globally during
/// desktop [`run`] (and optionally in tests that want async background disk I/O).
#[derive(Clone)]
pub struct AppPersistence(pub Arc<PersistenceWorker>);

impl gpui_kit::Global for AppPersistence {}

/// Errors returned by [`run`] when the desktop shell fails to start.
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("cannot open the main window: {0}")]
    Window(String),
}

/// Sets the app up for a shell: the shell's own key bindings and actions,
/// then each feature's (`features.init`).
pub fn init(features: Features, cx: &mut App) {
    shell::init(cx);
    (features.init)(cx);
}

/// Sets the app up for the window's root, after [`init`]: its key bindings,
/// then its start page's (`features.start_page_init`).
pub fn init_root(features: Features, cx: &mut App) {
    app_root::init(cx);
    (features.start_page_init)(cx);
}

/// Runs the app until it quits.
///
/// # Errors
/// Returns an [`AppError`] if the main window cannot be opened.
///
/// `app` says where the app keeps its files (the list of Workspaces, and
/// each Workspace's folder, which is its daemon's home and holds its own app
/// files) and how to start a daemon; the Workspace opened last opens.
/// `features` is what the app registers its features with, in every shell
/// it opens ([`registry::Features`]). `tab_host` builds the web engine for the chat tabs
/// ([`tabs::PlaceholderHost`] until a real one lands); it runs once the GPUI
/// app exists, as the main window's root view is built, and the root owns
/// the engine. The engine's [`CenterTabHost::shutdown`] runs once, when the
/// window closes or the app quits, after the shell has closed its tabs.
/// Pages load from `smithagents://app`; a debug build loads them from
/// `SMITHAGENTS_WEB_ORIGIN` when set (the Vite dev server,
/// `http://localhost:5173`).
///
/// Before the list of Workspaces is read, the app takes the app home's lock
/// ([`app_lock::AppLock`]) and holds it until the process ends. When another
/// app process holds it, this one still opens, shows the list and switches
/// Workspaces, but never saves the list, and says so.
///
/// The menu bar ([`shell::app_menus`]) has Workspaces… (⇧⌘O, the start
/// page), Quit (⌘Q), the pane toggles and Close Tab. The app quits when its
/// last window closes (not the macOS default, which keeps the app alive), on
/// Quit and, on Unix, on the first SIGTERM or SIGINT; each closes the window
/// first, so the layout is saved the same way. The daemon keeps running
/// either way.
pub fn run(
    app: AppConfig,
    features: Features,
    tab_host: impl FnOnce(&mut App) -> Box<dyn CenterTabHost> + 'static,
) -> Result<(), AppError> {
    // Held to the end of `run`, which is the end of the process.
    let app_lock = AppLock::take(&app.app_home);
    let list_read_only = app_lock.list_read_only();
    let lock = app_lock.state();
    // The one read of it.
    let daemons_dir_env = std::env::var_os(DAEMONS_DIR_ENV);
    let startup_error: Rc<RefCell<Option<AppError>>> = Rc::new(RefCell::new(None));
    let startup_error_in = startup_error.clone();
    gpui_kit::application()
        // The whole icon catalog; an icon it does not have draws blank.
        .with_assets(AppAssets)
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx| {
            gpui_kit::init(cx);
            match PersistenceWorker::start() {
                Ok(worker) => cx.set_global(AppPersistence(Arc::new(worker))),
                Err(err) => tracing::warn!(kind = ?err.kind(), "cannot start persistence worker"),
            }
            init(features, cx);
            init_root(features, cx);
            cx.set_menus(shell::app_menus());
            #[cfg(unix)]
            quit_on_termination_signals(cx);
            // The shell applies the saved theme as it opens, before the first
            // frame (the Kit's forced light default never paints).
            if let Err(e) = open_main_window(
                app,
                features,
                (list_read_only, lock),
                daemons_dir_env,
                Box::new(tab_host),
                cx,
            ) {
                *startup_error_in.borrow_mut() = Some(AppError::Window(format!("{e:#}")));
                cx.quit();
                return;
            }
            cx.activate(true);
        });
    drop(app_lock);
    if let Some(err) = startup_error.borrow_mut().take() {
        return Err(err);
    }
    Ok(())
}

fn open_main_window(
    app: AppConfig,
    features: Features,
    (list_read_only, lock): (bool, LockState),
    daemons_dir_env: Option<OsString>,
    tab_host: TabHostFactory,
    cx: &mut App,
) -> gpui_kit::Result<()> {
    let page_origin = page_origin_from(
        std::env::var(PAGE_ORIGIN_ENV).ok().as_deref(),
        cfg!(debug_assertions),
    );
    tracing::info!(%page_origin, "chat pages load from this origin");
    let app_home = app.app_home.clone();
    let layout = LayoutStore::new(&app_home);
    // The saved place, on its display if that display is still attached.
    let placed = layout.load_window().and_then(|saved| {
        let display = cx
            .displays()
            .into_iter()
            .find(|display| display.uuid().ok().map(|uuid| uuid.to_string()) == saved.display)?;
        let bounds = restored_window_bounds(&saved, Some(display.bounds()))?;
        Some((bounds, display.id()))
    });
    let (window_bounds, display_id) = match placed {
        Some((bounds, display)) => (bounds, Some(display)),
        None => (
            WindowBounds::Windowed(Bounds::centered(None, size(px(1200.), px(760.)), cx)),
            None,
        ),
    };
    let options = main_window_options(Some(window_bounds), display_id);
    let remote = remote_options(&app, daemons_dir_env);
    let shells: ShellFactory = Box::new(move |workspace, runtime, folder| {
        let mut options = shell_options(&app, workspace, runtime, folder);
        options.page_origin = Some(page_origin.clone());
        // The only place the real capturer and the system's file dialog are
        // made: tests bring fakes.
        if let Some(feedback) = options.given.get::<FeedbackOptions>() {
            let feedback = FeedbackOptions {
                capturer: Some(Arc::new(XcapCapturer::new())),
                picker: Some(native_file_picker()),
                ..feedback.clone()
            };
            options.given.set(feedback);
        }
        // Also the only place the operating system's notifications are made.
        options.notifier = Some(Rc::new(crate::notifier::PlatformNotifier));
        options
    });
    gpui_kit::open_window(options, cx, |window, cx| {
        cx.new(|cx| {
            let mut root = AppRoot::new(
                AppRootOptions {
                    app_home,
                    tab_host: Some(tab_host),
                    shells,
                    list_read_only,
                    remote,
                },
                features,
                window,
                cx,
            );
            // Said once, here: a root never told runs no steps.
            root.lock_is(lock, cx);
            root
        })
    })?;
    Ok(())
}

/// The main window's options for `window_bounds` on `display_id`: the
/// app-drawn title bar (see `views::title_bar`; the window keeps only the
/// traffic lights and the app's title) and the minimum size
/// ([`MIN_WINDOW_SIZE`]), below which the title and the update chip would
/// meet.
pub fn main_window_options(
    window_bounds: Option<WindowBounds>,
    display_id: Option<DisplayId>,
) -> WindowOptions {
    WindowOptions {
        window_bounds,
        display_id,
        window_min_size: Some(MIN_WINDOW_SIZE),
        titlebar: Some(TitlebarOptions {
            title: Some(WINDOW_TITLE.into()),
            ..TitleBar::title_bar_options()
        }),
        app_owns_titlebar_drag: true,
        ..Default::default()
    }
}

/// Turns the first SIGTERM or SIGINT into a normal `App::quit`, so quit
/// handlers run. A second signal, if the quit hangs, terminates the process
/// the default way.
#[cfg(unix)]
fn quit_on_termination_signals(cx: &mut App) {
    use futures::channel::oneshot;
    use signal_hook::consts::{SIGINT, SIGTERM};
    use signal_hook::iterator::Signals;
    use signal_hook::low_level::emulate_default_handler;

    let mut signals = match Signals::new([SIGTERM, SIGINT]) {
        Ok(signals) => signals,
        Err(e) => {
            eprintln!("smithagents: cannot watch termination signals: {e}");
            return;
        }
    };
    let (tx, rx) = oneshot::channel::<i32>();
    let watcher = std::thread::Builder::new()
        .name("smithagents-signals".into())
        .spawn(move || {
            let mut pending = signals.forever();
            if let Some(signal) = pending.next() {
                // The receiver is gone only if the app already quit.
                let _ = tx.send(signal);
            }
            if let Some(signal) = pending.next() {
                if let Err(e) = emulate_default_handler(signal) {
                    eprintln!("smithagents: cannot terminate on signal {signal}: {e}");
                }
            }
        });
    if let Err(e) = watcher {
        eprintln!("smithagents: cannot start the signal watcher: {e}");
        return;
    }
    cx.spawn(async move |cx| {
        if let Ok(signal) = rx.await {
            eprintln!("smithagents: received signal {signal}, quitting");
            cx.update(shell::quit_app);
        }
    })
    .detach();
}
