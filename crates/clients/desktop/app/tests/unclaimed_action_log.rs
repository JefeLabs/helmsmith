//! An action of the shell's that no registered feature takes is never
//! dropped silently: the shell logs it as an error, by its kind alone, and
//! changes nothing.
//!
//! A test binary of its own: it sets the process's one tracing subscriber.

mod common;

use std::io;
use std::sync::{Arc, Mutex, PoisonError};

use common::sandbox_part::secrets_of;
use common::ui::open_shell_options;
use gpui_kit::TestAppContext;
use helmsmith_desktop_app::accessors::SecretsOf;
use helmsmith_desktop_app::app::app_root::Features;
use helmsmith_desktop_app::app::model::Action;
use helmsmith_desktop_app::app::shell_state::ShellDispatcher;
use helmsmith_desktop_app::{ShellOptions, FEATURES};

#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Captured {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap_or_else(PoisonError::into_inner)).into_owned()
    }
}

impl io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The app's features, but none of them registers its actions' routes,
/// its subscribers to the daemon's events or what takes the shell's own
/// actions.
const NO_ACTIONS: Features = Features {
    actions: |_, _| {},
    ..FEATURES
};

#[gpui_kit::test]
fn an_action_no_feature_takes_is_logged_as_an_error_and_changes_nothing(cx: &mut TestAppContext) {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::set_global_default(subscriber)
        .unwrap_or_else(|e| panic!("the one subscriber: {e}"));
    let options = ShellOptions {
        features: Some(NO_ACTIONS),
        ..Default::default()
    };
    let (_window, shell) = open_shell_options(cx, options, (1200., 800.));
    cx.run_until_parked();
    let services = shell.read_with(cx, |shell, _| shell.services().clone());

    cx.update(|cx| {
        ShellDispatcher::dispatch(&services, Action::SecretsLoaded(secrets_of(&["TOKEN"])), cx)
    });
    cx.run_until_parked();

    assert!(
        services
            .secrets()
            .read_with(cx, |secrets, _| secrets.secrets().is_none()),
        "no secrets overview was taken in"
    );
    let logs = captured.text();
    let line = logs
        .lines()
        .find(|line| line.contains("an action no feature takes"))
        .unwrap_or_else(|| panic!("no error line for the action:\n{logs}"));
    assert!(line.contains("ERROR"), "{line}");
    assert!(line.contains("SecretsLoaded"), "{line}");
    assert!(
        !line.contains("TOKEN"),
        "the action's data is not logged: {line}"
    );
}
