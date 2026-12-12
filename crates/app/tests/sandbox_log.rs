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
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use common::intents::{fixed_clock, intent, model_with, FakeIntents};
use common::programs::FakePrograms;
use common::sandboxes::{sandbox_default, tool_status, with_tools};
use common::secrets::{design_overview, env, variable};
use common::ui::open_shell_options;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, ElementId, Entity, TestAppContext, WindowHandle};
use smithagents_app::app_state::AppStateStore;
use smithagents_app::model::Action;
use smithagents_app::sandbox_vm::{HeaderChoice, WayChoice};
use smithagents_app::shell::ShellOptions;
use smithagents_app::shell_state::ShellState;
use smithagents_app::views::settings::{
    box_policy_option_id, box_tool_id, edit_route_id, header_option_id, sandbox_option_id,
    tool_check_id, way_option_id, ROUTE_HEADER_NAME_ID, ROUTE_HOSTS_ID, ROUTE_SAVE_ID,
};
use smithagents_core::agent::Agent;
use smithagents_core::intent::{AgentDefaults, IntentState, Phase};
use smithagents_core::program::ProgramsStatus;
use smithagents_core::sandbox::{BoxPolicy, SandboxKind, SandboxState};
use smithagents_core::secrets::SecretsOverview;
use smithagents_core::sign_ins::SignInsOverview;

const NOW: &str = "2026-12-09T10:00:00-05:00";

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

struct Opened {
    window: WindowHandle<Root>,
    state: Entity<ShellState>,
    intents: Rc<FakeIntents>,
    programs: Rc<FakePrograms>,
    _home: tempfile::TempDir,
}

/// What the shell holds when it opens.
#[derive(Default)]
struct Setup {
    defaults: Option<AgentDefaults>,
    programs: Option<ProgramsStatus>,
    agents: Vec<Agent>,
    secrets: Option<SecretsOverview>,
    sign_ins: Option<SignInsOverview>,
}

/// The shell at `NOW`, connected, with `setup` loaded, Settings on screen,
/// `FakeIntents` and `FakePrograms` for its commands (`sandbox_settings.rs`'
/// `open_with`).
fn open_with(cx: &mut TestAppContext, setup: Setup) -> Opened {
    let intents = Rc::new(FakeIntents::default());
    let programs = Rc::new(FakePrograms::default());
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch home: {e}"));
    let mut model = model_with(vec![], setup.agents, vec![]);
    if let Some(defaults) = setup.defaults {
        model.apply(Action::AgentDefaultsLoaded(defaults));
    }
    if let Some(status) = setup.programs {
        model.apply(Action::ProgramsLoaded(status));
    }
    if let Some(overview) = setup.secrets {
        model.apply(Action::SecretsLoaded(overview));
    }
    if let Some(overview) = setup.sign_ins {
        model.apply(Action::SignInsLoaded(overview));
    }
    let (window, shell) = open_shell_options(
        cx,
        ShellOptions {
            model,
            intent_commands: Some(intents.clone()),
            program_commands: Some(programs.clone()),
            app_state: Some(AppStateStore::new(home.path())),
            clock: Some(fixed_clock(NOW)),
            ..Default::default()
        },
        // Tall enough for every section: the Isolation and Sandbox groups
        // take `SANDBOX_PART_ROOM` more than the window had before.
        (1200., 4200.),
    );
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    frame(cx, window);
    Opened {
        window,
        state,
        intents,
        programs,
        _home: home,
    }
}

/// `design_overview()` with these `[agent_env]` names, each from a variable of the same name.
fn secrets_of(names: &[&str]) -> SecretsOverview {
    SecretsOverview {
        agent_env: names.iter().map(|name| variable(name, env(name))).collect(),
        ..design_overview()
    }
}

fn frame(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap_or_else(|e| panic!("the window is gone: {e}"));
}

fn with_window<R>(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    f: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App) -> R,
) -> R {
    let mut out = None;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        out = Some(f(window, cx));
    })
    .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    let Some(out) = out else {
        panic!("the window gave nothing back");
    };
    out
}

fn click(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) {
    let id = id.into();
    with_window(cx, window, |window, cx| window.click(id, cx));
    frame(cx, window);
}

/// Clicks the field `id`, which gives it the focus, and types `typed`.
fn type_into(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
    typed: &str,
) {
    let id = id.into();
    with_window(cx, window, |window, cx| {
        window.click(id, cx);
        window.input(typed, cx);
    });
    frame(cx, window);
}

fn dispatch(cx: &mut TestAppContext, opened: &Opened, action: Action) {
    opened
        .state
        .update(cx, |state, cx| state.dispatch(action, cx));
    frame(cx, opened.window);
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
