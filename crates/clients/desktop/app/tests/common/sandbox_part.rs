//! Settings with the Sandbox part on screen, for its view tests and its log
//! test: [`open_with`] opens the shell connected, with what a [`Setup`]
//! loads, `FakeIntents` and `FakePrograms` for its commands, and a fixed
//! clock; the rest works its window. No daemon runs. Every value is made up.

use std::rc::Rc;

use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, ElementId, Entity, TestAppContext, WindowHandle};
use helmsmith_desktop_app::app::app_state::AppStateStore;
use helmsmith_desktop_app::app::model::Action;
use helmsmith_desktop_app::app::shell_state::ShellState;
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::agent::Agent;
use helmsmith_protocol::intent::AgentDefaults;
use helmsmith_protocol::program::ProgramsStatus;
use helmsmith_protocol::secrets::SecretsOverview;
use helmsmith_protocol::sign_ins::SignInsOverview;

use super::intents::{fixed_clock, model_with, FakeIntents};
use super::programs::FakePrograms;
use super::secrets::{design_overview, env, variable};
use super::ui::open_shell_options;

/// The shell's fixed time.
pub const NOW: &str = "2026-12-09T10:00:00-05:00";

/// The shell [`open_with`] opened, and the fakes its commands go to.
pub struct Opened {
    pub window: WindowHandle<Root>,
    pub state: Entity<ShellState>,
    pub intents: Rc<FakeIntents>,
    pub programs: Rc<FakePrograms>,
    _home: tempfile::TempDir,
}

/// What the shell holds when it opens.
#[derive(Default)]
pub struct Setup {
    pub defaults: Option<AgentDefaults>,
    pub programs: Option<ProgramsStatus>,
    pub agents: Vec<Agent>,
    pub secrets: Option<SecretsOverview>,
    pub sign_ins: Option<SignInsOverview>,
    /// The shell is given no program commands, as with no link.
    pub no_program_commands: bool,
}

/// The shell at [`NOW`], connected, with `setup` loaded, Settings on screen,
/// `FakeIntents` and `FakePrograms` for its commands (as `agent_defaults.rs`'
/// `open_isolation_with`).
pub fn open_with(cx: &mut TestAppContext, setup: Setup) -> Opened {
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
            program_commands: if setup.no_program_commands {
                None
            } else {
                Some(programs.clone())
            },
            app_state: Some(AppStateStore::new(home.path())),
            clock: Some(fixed_clock(NOW)),
            ..Default::default()
        },
        // Tall enough for every section, with the room the Program menu, the
        // Agent programs, caps, Isolation and Sandbox groups, agy's shared
        // sign-in sentence and the Prompt-based operations section take.
        (1200., 7050.),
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

/// `design_overview()` with these `[agent_env]` names, each from a variable
/// of the same name.
pub fn secrets_of(names: &[&str]) -> SecretsOverview {
    SecretsOverview {
        agent_env: names.iter().map(|name| variable(name, env(name))).collect(),
        ..design_overview()
    }
}

/// Runs what is pending, then draws a frame.
pub fn frame(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap_or_else(|e| panic!("the window is gone: {e}"));
}

/// Draws a frame, then gives `f` the window.
pub fn with_window<R>(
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

/// Clicks `id`, then draws the next frame.
pub fn click(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) {
    let id = id.into();
    with_window(cx, window, |window, cx| window.click(id, cx));
    frame(cx, window);
}

/// Clicks the field `id`, which gives it the focus, and types `typed`.
pub fn type_into(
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

/// Dispatches `action` to the shell, as the link would, then draws a frame.
pub fn dispatch(cx: &mut TestAppContext, opened: &Opened, action: Action) {
    opened
        .state
        .update(cx, |state, cx| state.dispatch(action, cx));
    frame(cx, opened.window);
}
