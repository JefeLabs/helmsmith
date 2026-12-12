//! Headless checks of Settings' Sandbox part, under the Isolation group of
//! Agent defaults: the default sandbox, the container note, each tool's line
//! with Check, its warnings, its install page and what it records, Strands
//! Box's policy and tools, Docker Sandboxes' note, and the secrets list with
//! each variable's way in, each tool's unplaced routes and a route's editor.
//! Commands go to `FakeIntents` and `FakePrograms`, so no daemon runs, and
//! the shell's clock is fixed.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;

use common::intents::{fixed_clock, intent, model_with, FakeIntents, IntentCall};
use common::programs::{FakePrograms, ProgramCall};
use common::sandboxes::{inject, plain_route, sandbox_default, tool_status, with_tools};
use common::secrets::{design_overview, env, variable};
use common::sign_ins::claude_row;
use common::ui::open_shell_options;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, ElementId, Entity, Pixels, TestAppContext, WindowHandle};
use smithagents_app::app_state::AppStateStore;
use smithagents_app::model::Action;
use smithagents_app::sandbox_vm::{
    install_url, policy_help, records_text, HeaderChoice, WayChoice, CONTAINER_NOTE, DOCKER_NOTE,
    NOT_TRIED_HOST_TEXT, NOT_TRIED_KEY_TEXT, NO_SANDBOX_LABEL, SANDBOX_HELP, WAY_HELD_BACK,
    WAY_NOT_CARRIED, WAY_SIGN_IN,
};
use smithagents_app::shell::ShellOptions;
use smithagents_app::shell_state::ShellState;
use smithagents_app::views::settings::{
    box_policy_option_id, box_tool_id, edit_route_id, header_option_id, sandbox_option_id,
    secret_note_id, secret_way_id, tool_check_id, tool_error_id, tool_install_id, tool_line_id,
    tool_records_id, tool_warning_id, unplaced_line_id, way_option_id, BOX_POLICY_HELP_ID,
    DOCKER_NOTE_ID, ROUTE_CANCEL_ID, ROUTE_EDITOR_ID, ROUTE_ERROR_ID, ROUTE_HEADER_STORED_ID,
    ROUTE_HOSTS_ID, ROUTE_SAVE_ID, SANDBOX_CONTAINER_NOTE_ID, SANDBOX_ERROR_ID, SANDBOX_GROUP_ID,
    SANDBOX_HELP_ID, SANDBOX_PART_ID,
};
use smithagents_core::agent::{Agent, AgentProgram, Isolation};
use smithagents_core::intent::{AgentDefaults, IntentState, Phase};
use smithagents_core::program::ProgramsStatus;
use smithagents_core::sandbox::{not_installed, BoxPolicy, RouteHeader, SandboxKind, SandboxState};
use smithagents_core::secrets::SecretsOverview;
use smithagents_core::sign_ins::{SignIn, SignInChoice, SignInsOverview};

const NOW: &str = "2026-12-09T10:00:00-05:00";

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
/// `FakeIntents` and `FakePrograms` for its commands (`agent_defaults.rs`'
/// `open_isolation_with`, taller).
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

/// The height every Settings test window gives the Sandbox part beyond what
/// it gave before, so each control below Agent defaults is still drawn. A
/// part taller than this pushes a control out of some window: grow this and
/// every Settings test window by the same height.
const SANDBOX_PART_ROOM: f32 = 1600.;

/// The record the last change sent.
fn sent(opened: &Opened) -> AgentDefaults {
    match opened.intents.calls.borrow().last() {
        Some(IntentCall::SetDefaults(defaults)) => defaults.clone(),
        other => panic!("the last call is not a save: {}", other.is_some()),
    }
}

/// The daemon stores `defaults`: the change in flight is answered, and the
/// record reaches the model through the link (`agent_defaults.rs`' `store`).
fn answered(cx: &mut TestAppContext, opened: &Opened, defaults: AgentDefaults) {
    opened
        .intents
        .answer(Ok(intent("x", IntentState::Draft, Phase::Review)));
    dispatch(cx, opened, Action::AgentDefaultsLoaded(defaults));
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

fn label_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Option<String> {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window
            .try_find(id)
            .and_then(|element| element.value().or(element.label()).map(str::to_owned))
    })
}

fn is_shown(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| window.try_find(id).is_some())
}

fn disabled(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window.find(id).disabled() == Some(true)
    })
}

/// Whether the option labelled `label` of the radio group `group` is chosen.
fn checked(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    group: &'static str,
    label: &str,
) -> bool {
    with_window(cx, window, |window, _| {
        window.within(group).find_by_label(label).checked() == Some(true)
    })
}

fn dispatch(cx: &mut TestAppContext, opened: &Opened, action: Action) {
    opened
        .state
        .update(cx, |state, cx| state.dispatch(action, cx));
    frame(cx, opened.window);
}

#[gpui_kit::test]
fn the_part_shows_the_help_and_the_stored_default(cx: &mut TestAppContext) {
    let opened = open_with(
        cx,
        Setup {
            defaults: Some(sandbox_default(Some(SandboxKind::StrandsBox))),
            ..Setup::default()
        },
    );
    let window = opened.window;
    assert_eq!(
        label_of(cx, window, SANDBOX_HELP_ID).as_deref(),
        Some(SANDBOX_HELP)
    );
    assert!(checked(cx, window, SANDBOX_GROUP_ID, "Strands Box"));
    assert!(!checked(cx, window, SANDBOX_GROUP_ID, NO_SANDBOX_LABEL));
    assert!(!is_shown(cx, window, SANDBOX_CONTAINER_NOTE_ID));
}

#[gpui_kit::test]
fn choosing_none_saves_null_and_keeps_the_routes(cx: &mut TestAppContext) {
    let mut stored = sandbox_default(Some(SandboxKind::StrandsBox));
    stored.isolation.sandbox.routes = vec![plain_route("LOG_LEVEL")];
    let opened = open_with(
        cx,
        Setup {
            defaults: Some(stored.clone()),
            ..Setup::default()
        },
    );
    click(cx, opened.window, sandbox_option_id(None));
    let mut expected = stored;
    expected.isolation.sandbox.default = None;
    assert_eq!(
        *opened.intents.calls.borrow(),
        [IntentCall::SetDefaults(expected)]
    );
}

#[gpui_kit::test]
fn choosing_what_is_stored_sends_nothing(cx: &mut TestAppContext) {
    let opened = open_with(
        cx,
        Setup {
            defaults: Some(sandbox_default(Some(SandboxKind::StrandsBox))),
            ..Setup::default()
        },
    );
    click(
        cx,
        opened.window,
        sandbox_option_id(Some(SandboxKind::StrandsBox)),
    );
    assert!(opened.intents.calls.borrow().is_empty());
}

#[gpui_kit::test]
fn the_container_note_shows_under_a_container_default(cx: &mut TestAppContext) {
    let mut stored = sandbox_default(Some(SandboxKind::DockerSandboxes));
    stored.isolation.default = Isolation::Container;
    let opened = open_with(
        cx,
        Setup {
            defaults: Some(stored),
            ..Setup::default()
        },
    );
    assert_eq!(
        label_of(cx, opened.window, SANDBOX_CONTAINER_NOTE_ID).as_deref(),
        Some(CONTAINER_NOTE)
    );
}

#[gpui_kit::test]
fn a_refused_save_says_why_under_the_radio_and_the_stored_choice_stays(cx: &mut TestAppContext) {
    let opened = open_with(
        cx,
        Setup {
            defaults: Some(sandbox_default(None)),
            ..Setup::default()
        },
    );
    let window = opened.window;
    opened.intents.queue(Err(FakeIntents::api_error(
        400,
        "invalid_sandbox_settings",
        "The sandbox settings are not valid: a test's rule",
    )));
    click(cx, window, sandbox_option_id(Some(SandboxKind::StrandsBox)));
    assert_eq!(
        label_of(cx, window, SANDBOX_ERROR_ID).as_deref(),
        Some("The sandbox settings are not valid: a test's rule")
    );
    assert!(
        checked(cx, window, SANDBOX_GROUP_ID, NO_SANDBOX_LABEL),
        "the stored choice stays"
    );
}

#[gpui_kit::test]
fn nothing_can_be_chosen_before_the_defaults_load(cx: &mut TestAppContext) {
    let opened = open_with(cx, Setup::default());
    let window = opened.window;
    for id in [
        sandbox_option_id(None),
        sandbox_option_id(Some(SandboxKind::StrandsBox)),
        box_policy_option_id(BoxPolicy::Locked),
        box_tool_id("git"),
    ] {
        assert!(
            disabled(cx, window, id),
            "a control is available before the defaults load"
        );
    }
}

#[gpui_kit::test]
fn a_wanted_tool_is_checked_on_request_and_a_failure_shows_under_its_line(cx: &mut TestAppContext) {
    let opened = open_with(
        cx,
        Setup {
            defaults: Some(sandbox_default(Some(SandboxKind::StrandsBox))),
            programs: Some(with_tools(vec![tool_status(
                SandboxKind::StrandsBox,
                SandboxState::Unknown,
                None,
                None,
                &[],
            )])),
            ..Setup::default()
        },
    );
    let window = opened.window;
    assert_eq!(
        label_of(cx, window, tool_line_id(SandboxKind::StrandsBox)).as_deref(),
        Some("Strands Box has not been checked yet. Press Check.")
    );
    assert_eq!(
        label_of(cx, window, tool_line_id(SandboxKind::DockerSandboxes)).as_deref(),
        Some("Docker Sandboxes is checked only once it is chosen or an agent runs in it.")
    );
    assert!(!is_shown(
        cx,
        window,
        tool_check_id(SandboxKind::DockerSandboxes)
    ));
    opened.programs.queue(Err(FakeIntents::api_error(
        503,
        "programs_unavailable",
        "the programs' status cannot be read on this runtime",
    )));
    click(cx, window, tool_check_id(SandboxKind::StrandsBox));
    assert_eq!(*opened.programs.calls.borrow(), [ProgramCall::Check]);
    assert_eq!(
        label_of(cx, window, tool_error_id(SandboxKind::StrandsBox)).as_deref(),
        Some("The programs' status cannot be read on this runtime")
    );
    dispatch(
        cx,
        &opened,
        Action::ProgramsLoaded(with_tools(vec![tool_status(
            SandboxKind::StrandsBox,
            SandboxState::Ready,
            Some("0.3.3"),
            None,
            &[],
        )])),
    );
    assert_eq!(
        label_of(cx, window, tool_line_id(SandboxKind::StrandsBox)).as_deref(),
        Some("Strands Box 0.3.3 is ready.")
    );
}

#[gpui_kit::test]
fn a_tool_not_installed_says_its_sentence_its_warnings_and_opens_its_install_page(
    cx: &mut TestAppContext,
) {
    let kind = SandboxKind::StrandsBox;
    let opened = open_with(
        cx,
        Setup {
            defaults: Some(sandbox_default(Some(kind))),
            programs: Some(with_tools(vec![tool_status(
                kind,
                SandboxState::NotInstalled,
                None,
                Some(not_installed(kind)),
                &["A warning of the test's."],
            )])),
            ..Setup::default()
        },
    );
    let window = opened.window;
    assert_eq!(
        label_of(cx, window, tool_line_id(kind)).as_deref(),
        Some(not_installed(kind))
    );
    assert_eq!(
        label_of(cx, window, tool_warning_id(kind, 0)).as_deref(),
        Some("A warning of the test's.")
    );
    click(cx, window, tool_install_id(kind));
    assert_eq!(cx.opened_url().as_deref(), Some(install_url(kind)));
}

#[gpui_kit::test]
fn the_policy_and_the_tools_are_saved_and_the_last_tool_is_kept(cx: &mut TestAppContext) {
    let stored = sandbox_default(Some(SandboxKind::StrandsBox));
    let opened = open_with(
        cx,
        Setup {
            defaults: Some(stored.clone()),
            ..Setup::default()
        },
    );
    let window = opened.window;
    assert_eq!(
        label_of(cx, window, BOX_POLICY_HELP_ID).as_deref(),
        Some(policy_help(BoxPolicy::Scoped))
    );
    assert!(
        disabled(cx, window, box_tool_id("git")),
        "the last tool is kept"
    );
    click(cx, window, box_policy_option_id(BoxPolicy::Locked));
    let mut locked = stored;
    locked.isolation.sandbox.strands_box.policy = BoxPolicy::Locked;
    assert_eq!(sent(&opened), locked);
    answered(cx, &opened, locked.clone());
    assert_eq!(
        label_of(cx, window, BOX_POLICY_HELP_ID).as_deref(),
        Some(policy_help(BoxPolicy::Locked))
    );
    click(cx, window, box_tool_id("npm"));
    let mut tools = locked;
    tools.isolation.sandbox.strands_box.tools = vec!["git".into(), "npm".into()];
    assert_eq!(sent(&opened), tools);
}

#[gpui_kit::test]
fn the_part_fits_the_room_the_settings_windows_give_it(cx: &mut TestAppContext) {
    let kind = SandboxKind::StrandsBox;
    let opened = open_with(
        cx,
        Setup {
            defaults: Some(sandbox_default(Some(kind))),
            programs: Some(with_tools(vec![tool_status(
                kind,
                SandboxState::NotInstalled,
                None,
                Some(not_installed(kind)),
                &["A warning of the test's."],
            )])),
            secrets: Some(design_overview()),
            ..Setup::default()
        },
    );
    let height = with_window(cx, opened.window, |window, _| {
        window.find(SANDBOX_PART_ID).bounds().size.height
    });
    assert!(
        height <= Pixels::from(SANDBOX_PART_ROOM),
        "the part is {height:?}: grow SANDBOX_PART_ROOM and every window by it"
    );
}

#[gpui_kit::test]
fn docker_sandboxes_says_its_note_and_each_tool_what_it_records(cx: &mut TestAppContext) {
    let opened = open_with(
        cx,
        Setup {
            defaults: Some(sandbox_default(None)),
            ..Setup::default()
        },
    );
    let window = opened.window;
    assert_eq!(
        label_of(cx, window, DOCKER_NOTE_ID).as_deref(),
        Some(DOCKER_NOTE)
    );
    for kind in SandboxKind::ALL {
        assert_eq!(
            label_of(cx, window, tool_records_id(kind)).as_deref(),
            Some(records_text(kind))
        );
    }
}

#[gpui_kit::test]
fn the_secrets_list_says_each_variable_s_way_in(cx: &mut TestAppContext) {
    let mut stored = sandbox_default(Some(SandboxKind::StrandsBox));
    stored.isolation.sandbox.routes =
        vec![inject("GH_TOKEN", &["api.github.com"], RouteHeader::Bearer)];
    let opened = open_with(
        cx,
        Setup {
            defaults: Some(stored),
            secrets: Some(secrets_of(&["ANTHROPIC_API_KEY", "GH_TOKEN", "NPM_TOKEN"])),
            ..Setup::default()
        },
    );
    let window = opened.window;
    assert_eq!(
        label_of(cx, window, secret_way_id(0)).as_deref(),
        Some(WAY_SIGN_IN)
    );
    assert_eq!(
        label_of(cx, window, secret_note_id(0)).as_deref(),
        Some(NOT_TRIED_KEY_TEXT)
    );
    assert!(
        !is_shown(cx, window, edit_route_id(0)),
        "a sign-in has no route"
    );
    assert_eq!(
        label_of(cx, window, secret_way_id(1)).as_deref(),
        Some("Sent to api.github.com")
    );
    assert_eq!(
        label_of(cx, window, secret_note_id(1)).as_deref(),
        Some(NOT_TRIED_HOST_TEXT)
    );
    assert_eq!(
        label_of(cx, window, secret_way_id(2)).as_deref(),
        Some(WAY_HELD_BACK)
    );
    assert!(is_shown(cx, window, edit_route_id(2)));
}

#[gpui_kit::test]
fn another_program_s_sign_in_is_not_given_and_has_no_route(cx: &mut TestAppContext) {
    let agy = SignIn {
        id: "agents:agy".into(),
        program: Some(AgentProgram::Agy),
        name: "agy".into(),
        ..claude_row(SignInChoice::Secrets, &["GEMINI_API_KEY"])
    };
    let opened = open_with(
        cx,
        Setup {
            defaults: Some(sandbox_default(None)),
            secrets: Some(secrets_of(&["GEMINI_API_KEY"])),
            sign_ins: Some(SignInsOverview {
                interval_mins: None,
                sign_ins: vec![agy],
            }),
            ..Setup::default()
        },
    );
    assert_eq!(
        label_of(cx, opened.window, secret_way_id(0)).as_deref(),
        Some(WAY_NOT_CARRIED)
    );
    assert!(!is_shown(cx, opened.window, edit_route_id(0)));
}

#[gpui_kit::test]
fn the_secrets_list_says_each_tool_s_unplaced_routes(cx: &mut TestAppContext) {
    let mut stored = sandbox_default(None);
    stored.isolation.sandbox.routes = vec![inject(
        "NPM_TOKEN",
        &["registry.npmjs.org"],
        RouteHeader::Token,
    )];
    let opened = open_with(
        cx,
        Setup {
            defaults: Some(stored),
            secrets: Some(secrets_of(&["NPM_TOKEN"])),
            ..Setup::default()
        },
    );
    let window = opened.window;
    assert_eq!(
        label_of(cx, window, unplaced_line_id(0)).as_deref(),
        Some("Strands Box cannot place the header of NPM_TOKEN: change each route's header to bearer or a named header.")
    );
    assert!(
        !is_shown(cx, window, unplaced_line_id(1)),
        "Docker Sandboxes places a token header"
    );
}

#[gpui_kit::test]
fn a_route_is_edited_in_place_and_a_refusal_keeps_what_was_typed(cx: &mut TestAppContext) {
    let stored = sandbox_default(None);
    let opened = open_with(
        cx,
        Setup {
            defaults: Some(stored.clone()),
            secrets: Some(secrets_of(&["NPM_TOKEN"])),
            ..Setup::default()
        },
    );
    let window = opened.window;
    click(cx, window, edit_route_id(0));
    click(cx, window, way_option_id(WayChoice::Sent));
    type_into(cx, window, ROUTE_HOSTS_ID, "registry.npmjs.org");
    click(cx, window, header_option_id(HeaderChoice::Bearer));
    opened.intents.queue(Err(FakeIntents::api_error(
        400,
        "invalid_sandbox_settings",
        "The sandbox settings are not valid: a test's rule",
    )));
    click(cx, window, ROUTE_SAVE_ID);
    let mut expected = stored;
    expected.isolation.sandbox.routes = vec![inject(
        "NPM_TOKEN",
        &["registry.npmjs.org"],
        RouteHeader::Bearer,
    )];
    assert_eq!(sent(&opened), expected);
    assert!(
        is_shown(cx, window, ROUTE_EDITOR_ID),
        "a refusal keeps the editor"
    );
    assert_eq!(
        label_of(cx, window, ROUTE_ERROR_ID).as_deref(),
        Some("The sandbox settings are not valid: a test's rule")
    );
    assert_eq!(
        label_of(cx, window, ROUTE_HOSTS_ID).as_deref(),
        Some("registry.npmjs.org"),
        "what was typed stays"
    );
    click(cx, window, ROUTE_SAVE_ID);
    assert!(
        is_shown(cx, window, ROUTE_EDITOR_ID),
        "open while the save runs"
    );
    answered(cx, &opened, expected);
    assert!(
        !is_shown(cx, window, ROUTE_EDITOR_ID),
        "a stored route closes the editor"
    );
    assert_eq!(
        label_of(cx, window, secret_way_id(0)).as_deref(),
        Some("Sent to registry.npmjs.org")
    );
}

/// Clears the field `id` and types `typed`, as `agent_defaults.rs` clears its image field.
fn replace_text(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
    typed: &str,
) {
    let id = id.into();
    with_window(cx, window, |window, cx| {
        window.click(id, cx);
        window.press("cmd-a", cx);
        window.press("backspace", cx);
        window.input(typed, cx);
    });
    frame(cx, window);
}

#[gpui_kit::test]
fn a_stored_basic_auth_route_is_kept_and_a_change_to_it_shows_the_daemon_s_refusal(
    cx: &mut TestAppContext,
) {
    // The daemon's answer to a route a save changes that no tool can place.
    const REFUSED: &str = "The sandbox settings are not valid: each route is one at least one sandbox tool can give (Strands Box gives a header as bearer or a named header, Docker Sandboxes as bearer, token or a named header, and neither gives a variable it sets itself).";
    let mut stored = sandbox_default(None);
    stored.isolation.sandbox.routes = vec![inject(
        "NPM_TOKEN",
        &["registry.npmjs.org"],
        RouteHeader::BasicAuth,
    )];
    let opened = open_with(
        cx,
        Setup {
            defaults: Some(stored.clone()),
            secrets: Some(secrets_of(&["NPM_TOKEN"])),
            ..Setup::default()
        },
    );
    let window = opened.window;
    assert_eq!(
        label_of(cx, window, unplaced_line_id(1)).as_deref(),
        Some("Docker Sandboxes cannot place the header of NPM_TOKEN: change each route's header to bearer, token or a named header.")
    );
    click(cx, window, edit_route_id(0));
    assert_eq!(
        label_of(cx, window, ROUTE_HEADER_STORED_ID).as_deref(),
        Some("Basic auth")
    );
    replace_text(
        cx,
        window,
        ROUTE_HOSTS_ID,
        "registry.npmjs.org, npm.example.com",
    );
    opened.intents.queue(Err(FakeIntents::api_error(
        400,
        "invalid_sandbox_settings",
        REFUSED,
    )));
    click(cx, window, ROUTE_SAVE_ID);
    let mut expected = stored;
    expected.isolation.sandbox.routes = vec![inject(
        "NPM_TOKEN",
        &["registry.npmjs.org", "npm.example.com"],
        RouteHeader::BasicAuth,
    )];
    assert_eq!(
        sent(&opened),
        expected,
        "the stored header is sent as it is"
    );
    assert_eq!(
        label_of(cx, window, ROUTE_ERROR_ID).as_deref(),
        Some(REFUSED)
    );
    assert!(
        is_shown(cx, window, ROUTE_EDITOR_ID),
        "a refusal keeps the editor"
    );
}

#[gpui_kit::test]
fn cancel_sends_nothing_and_save_waits_while_another_change_runs(cx: &mut TestAppContext) {
    let opened = open_with(
        cx,
        Setup {
            defaults: Some(sandbox_default(Some(SandboxKind::StrandsBox))),
            secrets: Some(secrets_of(&["NPM_TOKEN"])),
            ..Setup::default()
        },
    );
    let window = opened.window;
    click(cx, window, edit_route_id(0));
    click(cx, window, ROUTE_CANCEL_ID);
    assert!(!is_shown(cx, window, ROUTE_EDITOR_ID));
    assert!(opened.intents.calls.borrow().is_empty());
    click(cx, window, box_policy_option_id(BoxPolicy::Locked)); // no answer queued: in flight
    click(cx, window, edit_route_id(0));
    assert!(
        disabled(cx, window, ROUTE_SAVE_ID),
        "one change of the record at a time"
    );
}
