//! What Settings' Sandbox part logs: the control a save changes and the kind
//! of a route's way in and header, never a variable's name, a host, a
//! header's name, a tool's name of the owner's or a refusal's sentence,
//! through the default chosen, a check refused, the policy and the tools
//! changed, and a route refused and then saved. Headless
//! (`#[gpui_kit::test]`): no daemon, no real window.
//!
//! A test binary of its own, with one test: `tracing` keeps, for each log
//! line, one record of whether anyone wants it, shared by every thread. The
//! capture is the process's global subscriber at TRACE, as the app sets its
//! own. No failure message here prints the log or a marker.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::io;
use std::sync::{Arc, Mutex, PoisonError};

use common::intents::{intent, FakeIntents};
use common::sandbox_part::{click, dispatch, open_with, secrets_of, type_into, Setup};
use common::sandboxes::{sandbox_default, tool_status, with_tools};
use gpui_kit::TestAppContext;
use helmsmith_desktop_app::app::model::Action;
use helmsmith_desktop_app::app::sandbox_vm::{HeaderChoice, WayChoice};
use helmsmith_desktop_app::app::views::settings::{
    box_policy_option_id, box_tool_id, edit_route_id, header_option_id, sandbox_option_id,
    tool_check_id, way_option_id, ROUTE_HEADER_NAME_ID, ROUTE_HOSTS_ID, ROUTE_SAVE_ID,
};
use helmsmith_protocol::intent::{IntentState, Phase};
use helmsmith_protocol::sandbox::{BoxPolicy, SandboxKind, SandboxState};

/// The sentences the daemon refuses with: each holds its own marker, and
/// neither may be in the log.
const CHECK_REFUSAL: &str = "a check refusal marker 7f3a";
const ROUTE_REFUSAL: &str = "The sandbox settings are not valid: a route refusal marker 9c2e";

/// A log writer that keeps everything written to it.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Captured {
    fn text(&self) -> String {
        let bytes = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        String::from_utf8_lossy(&bytes).into_owned()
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

/// Makes the process's global subscriber one at TRACE that writes to the
/// buffer it gives back.
fn capture() -> Captured {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::set_global_default(subscriber)
        .unwrap_or_else(|e| panic!("the one subscriber: {e}"));
    captured
}

#[gpui_kit::test]
fn the_sandbox_part_logs_the_control_and_never_a_route(cx: &mut TestAppContext) {
    let captured = capture();
    let opened = open_with(
        cx,
        Setup {
            defaults: Some(sandbox_default(None)),
            programs: Some(with_tools(vec![tool_status(
                SandboxKind::StrandsBox,
                SandboxState::Unknown,
                None,
                None,
                &[],
            )])),
            secrets: Some(secrets_of(&["OCTO_TOKEN"])),
            ..Setup::default()
        },
    );
    let window = opened.window;
    let stored = || Ok(intent("x", IntentState::Draft, Phase::Review));
    opened.intents.queue(stored());
    click(cx, window, sandbox_option_id(Some(SandboxKind::StrandsBox)));
    dispatch(
        cx,
        &opened,
        Action::AgentDefaultsLoaded(sandbox_default(Some(SandboxKind::StrandsBox))),
    );
    opened
        .programs
        .queue(Err(FakeIntents::api_error(500, "internal", CHECK_REFUSAL)));
    click(cx, window, tool_check_id(SandboxKind::StrandsBox));
    opened.intents.queue(stored());
    click(cx, window, box_policy_option_id(BoxPolicy::Locked));
    opened.intents.queue(stored());
    click(cx, window, box_tool_id("npm"));
    click(cx, window, edit_route_id(0));
    click(cx, window, way_option_id(WayChoice::Sent));
    type_into(cx, window, ROUTE_HOSTS_ID, "octo.example.invalid");
    click(cx, window, header_option_id(HeaderChoice::Named));
    type_into(cx, window, ROUTE_HEADER_NAME_ID, "X-Octo-Marker");
    opened.intents.queue(Err(FakeIntents::api_error(
        400,
        "invalid_sandbox_settings",
        ROUTE_REFUSAL,
    )));
    click(cx, window, ROUTE_SAVE_ID);
    opened.intents.queue(stored());
    click(cx, window, ROUTE_SAVE_ID);
    let log = captured.text();
    for control in ["Sandbox", "BoxPolicy", "BoxTools", "Route"] {
        assert!(
            log.contains(&format!("control={control}")),
            "no line for {control}"
        );
    }
    for marker in [
        "OCTO_TOKEN",
        "octo.example.invalid",
        "X-Octo-Marker",
        "7f3a",
        "9c2e",
        "npm",
    ] {
        assert!(!log.contains(marker), "the log holds a marker it must not");
    }
}
