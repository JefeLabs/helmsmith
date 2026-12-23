//! Helmsmith desktop host: the macOS binary that runs the native shell.

use std::path::PathBuf;

use helmsmith_center_host::CenterTabHost;
use helmsmith_desktop_app::app::app_root::Features;
use helmsmith_desktop_app::app::tabs::PlaceholderHost;
use helmsmith_desktop_app::app::AppConfig;
use helmsmith_desktop_app::pages::web_root;
use helmsmith_desktop_model::data_folder::DataFolder;

/// The daemon's executable. It sits next to this one: in a dev build both
/// land in `target/<profile>/`. `cargo run -p helmsmith-desktop-app` does not build
/// it; when it is missing the shell's banner shows the start error.
const DAEMON_BIN: &str = helmsmith_protocol::daemon::DAEMON_PROGRAM;

fn main() {
    init_logging();
    // The app home: the same home rule the daemon uses, made absolute like
    // the daemon does. It is the daemon home of the built-in Workspace's
    // runtime.
    // Under `HELMSMITH_NO_REAL_HOME` (every program cargo runs) the default
    // home is refused: the app stops with the refusal's sentence.
    let inputs = helmsmith_protocol::daemon::home_inputs_from_env();
    if inputs.reads_the_old_variable() {
        use helmsmith_protocol::env::{old_name_read, OLD_HOME, RUNTIME_HOME};
        tracing::info!("{}", old_name_read(OLD_HOME, RUNTIME_HOME));
    }
    let home = match helmsmith_protocol::daemon::resolve_home(
        &inputs,
        &helmsmith_protocol::daemon::RealDisk,
    ) {
        Ok(home) => home,
        Err(refused) => {
            eprintln!("helmsmith: {refused}");
            std::process::exit(1);
        }
    };
    // The move of the data folder is offered from a default home only, and
    // its paths are formed from the user's home read here, the one place:
    // never made canonical, as the daemon compares them.
    let data_folder = match (home.kind, inputs.user_home.clone()) {
        (helmsmith_protocol::daemon::HomeKind::Given, _) | (_, None) => None,
        (kind, Some(user_home)) => Some(DataFolder { user_home, kind }),
    };
    let app_home = std::path::absolute(&home.path).unwrap_or(home.path);
    let daemon_bin = daemon_bin();
    tracing::info!(
        "home {}, daemon {}",
        app_home.display(),
        daemon_bin.display()
    );
    // The daemon reports `helmsmith_protocol::VERSION`; the link refuses any
    // other version, so both sides use the same constant. It refuses another
    // `helmsmith_protocol::PROTOCOL` as well, which is what tells two builds of
    // one version apart.
    let app = AppConfig {
        app_home,
        daemon_bin,
        version: helmsmith_protocol::VERSION.to_owned(),
        // A runtime on another machine is reached with the system's
        // `ssh`, found on PATH: the only place it is named.
        ssh_program: "ssh".into(),
        data_folder,
    };
    // The real screen capturer and file dialog: given here and nowhere
    // else, so no test's shell has them.
    let features = Features {
        with_platform: platform_parts,
        ..helmsmith_desktop_app::FEATURES
    };
    // The document tabs' web engine, built once the GPUI app exists, over the built pages
    // when there are any; else a placeholder that draws nothing.
    if let Err(e) = helmsmith_desktop_app::app::run(app, features, tab_host) {
        eprintln!("helmsmith: {e}");
        std::process::exit(1);
    }
}

/// The platform's parts a shell gets from `main` alone: feedback's screen capturer and file
/// dialog, the routines' zone name and folder shower, then the flows' file dialogs.
fn platform_parts(given: &mut helmsmith_desktop_app::app::shell_state::Given) {
    helmsmith_desktop_app::register::with_platform(given);
    helmsmith_flows_desktop::with_platform(given);
}

/// The center tabs' host. On macOS with the built pages found, the web engine, which the
/// app's pages ([`WebPages`]) draw from; else the placeholder, and a document says it cannot
/// be shown. Whether the pages were found is logged, never where.
fn tab_host(cx: &mut gpui_kit::App) -> Box<dyn CenterTabHost> {
    let root = std::env::current_exe()
        .ok()
        .and_then(|exe| web_root(&exe, cfg!(debug_assertions), &repository_dist()));
    tracing::info!(found = root.is_some(), "the document pages");
    #[cfg(target_os = "macos")]
    if let Some(root) = root {
        use std::rc::Rc;

        use helmsmith_desktop_app::app::pages::CenterPagesGlobal;
        use helmsmith_desktop_app::pages::WebPages;
        use helmsmith_web_host::host::WebHost;

        let host = WebHost::new(root, cx);
        cx.set_global(CenterPagesGlobal(Rc::new(WebPages(host.clone()))));
        return Box::new(host);
    }
    let _ = (root, cx);
    Box::new(PlaceholderHost)
}

/// The repository's built pages, which a debug build outside a bundle uses: `web/dist` of
/// the folder it is run from, as `cargo run` at the repository's root runs it.
#[cfg(debug_assertions)]
fn repository_dist() -> PathBuf {
    std::env::current_dir()
        .unwrap_or_default()
        .join("web")
        .join("dist")
}

/// A release build never reads the repository's pages, and names no folder of it.
#[cfg(not(debug_assertions))]
fn repository_dist() -> PathBuf {
    PathBuf::new()
}

fn daemon_bin() -> PathBuf {
    let name = format!("{DAEMON_BIN}{}", std::env::consts::EXE_SUFFIX);
    match std::env::current_exe() {
        Ok(exe) => exe.with_file_name(name),
        Err(e) => {
            tracing::warn!("cannot locate this executable ({e}); starting {name} from PATH");
            PathBuf::from(name)
        }
    }
}

/// Logs go to stderr. `HELMSMITH_LOG` sets the level (`error`, `warn`,
/// `info`, `debug`, `trace`), or its name from before the rename,
/// `SMITHAGENTS_LOG`, when it is unset or empty (said once in the log); the default
/// is `info`.
///
/// Only `tracing` events are printed. The `log` crate is deliberately not
/// bridged (no `tracing-log`/`LogTracer`): tungstenite, under the daemon
/// client's event stream, logs the raw WebSocket handshake, including the
/// `Authorization` header with the daemon token, at `log::trace!`. If `log`
/// is ever bridged, cap it at `debug`.
///
/// So the subscriber is set with `set_global_default`, never with `init()`:
/// `init()` is itself the bridge whenever tracing-subscriber's `tracing-log`
/// feature is on, and any dependency can turn that feature on.
fn init_logging() {
    use helmsmith_protocol::env::{old_name_read, read_renamed, Renamed, LOG, OLD_LOG};

    let (value, old) = match read_renamed(LOG, OLD_LOG) {
        Renamed::New(value) => (Some(value), false),
        Renamed::Old(value) => (Some(value), true),
        Renamed::Unset => (None, false),
    };
    let level = value
        .and_then(|level| level.into_string().ok())
        .and_then(|level| level.parse::<tracing::Level>().ok())
        .unwrap_or(tracing::Level::INFO);
    log_at(level);
    if old {
        tracing::info!("{}", old_name_read(OLD_LOG, LOG));
    }
}

/// Sets this process's one subscriber: `tracing` events at `level` and above,
/// to stderr, and nothing from the `log` crate (see [`init_logging`]).
fn log_at(level: tracing::Level) {
    let subscriber = tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_max_level(level)
        .finish();
    if let Err(e) = tracing::subscriber::set_global_default(subscriber) {
        eprintln!("helmsmith: logging already initialized: {e}");
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn logging_does_not_forward_the_log_crate() {
        // tungstenite logs the WebSocket handshake, `Authorization` header
        // and daemon token included, through `log` at trace. Whatever
        // features tracing-subscriber was built with, nothing may carry
        // those records into this process's log. (That this build has the
        // feature that would carry them is checked in
        // tests/log_bridge_canary.rs.)
        super::log_at(tracing::Level::TRACE);
        assert_eq!(log::max_level(), log::LevelFilter::Off);
        assert!(!log::log_enabled!(log::Level::Error));
    }
}
