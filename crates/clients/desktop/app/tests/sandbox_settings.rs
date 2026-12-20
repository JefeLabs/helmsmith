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

use std::io;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use common::intents::{intent, FakeIntents, IntentCall};
use common::programs::ProgramCall;
use common::sandbox_part::{
    click, dispatch, frame, open_with, secrets_of, type_into, with_window, Opened, Setup,
};
use common::sandboxes::{
    inject, plain_route, sandbox_default, tool_status, with_agy_rule, with_tools,
};
use common::secrets::design_overview;
use common::sign_ins::claude_row;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ElementId, Pixels, TestAppContext, WindowHandle};
use helmsmith_desktop_app::app::model::Action;
use helmsmith_desktop_app::app::sandbox_vm::{
    install_url, policy_help, records_text, HeaderChoice, WayChoice, CONTAINER_NOTE, DOCKER_NOTE,
    NOT_TRIED_HOST_TEXT, NOT_TRIED_KEY_TEXT, NO_SANDBOX_LABEL, SANDBOX_HELP, WAY_HELD_BACK,
    WAY_NOT_CARRIED, WAY_SIGN_IN,
};
use helmsmith_desktop_app::app::view_models::{DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT};
use helmsmith_desktop_app::app::views::settings::{
    box_policy_option_id, box_tool_id, edit_route_id, header_option_id, sandbox_option_id,
    secret_note_id, secret_way_id, tool_check_id, tool_error_id, tool_install_id, tool_line_id,
    tool_records_id, tool_warning_id, unplaced_line_id, way_option_id, BOX_POLICY_ERROR_ID,
    BOX_POLICY_HELP_ID, BOX_TOOLS_ERROR_ID, DOCKER_NOTE_ID, ROUTE_CANCEL_ID, ROUTE_EDITOR_ID,
    ROUTE_ERROR_ID, ROUTE_HEADER_NAME_ID, ROUTE_HEADER_STORED_ID, ROUTE_HOSTS_HELP_ID,
    ROUTE_HOSTS_ID, ROUTE_PLAIN_NOTE_ID, ROUTE_SAVE_ID, SANDBOX_CONTAINER_NOTE_ID,
    SANDBOX_ERROR_ID, SANDBOX_GROUP_ID, SANDBOX_HELP_ID, SANDBOX_PART_ID,
};
use helmsmith_protocol::agent::{AgentProgram, Isolation};
use helmsmith_protocol::intent::{AgentDefaults, IntentState, Phase};
use helmsmith_protocol::program::ProgramsStatus;
use helmsmith_protocol::sandbox::{
    not_installed, BoxPolicy, RouteHeader, SandboxKind, SandboxState,
};
use helmsmith_protocol::sign_ins::{SignIn, SignInChoice, SignInsOverview};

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
    assert!(
        !is_shown(cx, window, tool_error_id(SandboxKind::StrandsBox)),
        "a new status clears the failed Check's line"
    );
}

#[gpui_kit::test]
fn a_failed_check_s_line_goes_with_its_check(cx: &mut TestAppContext) {
    let kind = SandboxKind::StrandsBox;
    let opened = open_with(
        cx,
        Setup {
            defaults: Some(sandbox_default(Some(kind))),
            programs: Some(with_tools(vec![tool_status(
                kind,
                SandboxState::Unknown,
                None,
                None,
                &[],
            )])),
            ..Setup::default()
        },
    );
    let window = opened.window;
    opened.programs.queue(Err(FakeIntents::api_error(
        503,
        "programs_unavailable",
        "the programs' status cannot be read on this runtime",
    )));
    click(cx, window, tool_check_id(kind));
    assert!(is_shown(cx, window, tool_error_id(kind)));
    click(cx, window, sandbox_option_id(None));
    answered(cx, &opened, sandbox_default(None));
    assert!(
        !is_shown(cx, window, tool_check_id(kind)),
        "no agent runs in it: it is not checked"
    );
    assert!(
        !is_shown(cx, window, tool_error_id(kind)),
        "the failure goes with its Check"
    );
}

#[gpui_kit::test]
fn a_check_the_daemon_does_not_answer_says_so_under_its_line(cx: &mut TestAppContext) {
    let kind = SandboxKind::StrandsBox;
    let opened = open_with(
        cx,
        Setup {
            defaults: Some(sandbox_default(Some(kind))),
            ..Setup::default()
        },
    );
    let window = opened.window;
    opened.state.update(cx, |state, _| {
        state.set_command_timeout(Duration::from_secs(5))
    });
    click(cx, window, tool_check_id(kind)); // nothing queued: no answer
    cx.executor().advance_clock(Duration::from_secs(6));
    frame(cx, window);
    assert_eq!(
        label_of(cx, window, tool_error_id(kind)).as_deref(),
        Some(DAEMON_SILENT_TEXT)
    );
    assert!(
        !disabled(cx, window, tool_check_id(kind)),
        "Check can be pressed again"
    );
}

#[gpui_kit::test]
fn a_check_with_no_program_commands_says_it_is_not_connected(cx: &mut TestAppContext) {
    let kind = SandboxKind::StrandsBox;
    let opened = open_with(
        cx,
        Setup {
            defaults: Some(sandbox_default(Some(kind))),
            no_program_commands: true,
            ..Setup::default()
        },
    );
    let window = opened.window;
    click(cx, window, tool_check_id(kind));
    assert_eq!(
        label_of(cx, window, tool_error_id(kind)).as_deref(),
        Some(NOT_CONNECTED_TEXT)
    );
    assert!(opened.programs.calls.borrow().is_empty());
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
fn a_refused_policy_or_tools_change_says_why_under_its_control(cx: &mut TestAppContext) {
    const POLICY_REFUSED: &str = "The sandbox settings are not valid: a test's policy rule";
    const TOOLS_REFUSED: &str = "The sandbox settings are not valid: a test's tools rule";
    let opened = open_with(
        cx,
        Setup {
            defaults: Some(sandbox_default(Some(SandboxKind::StrandsBox))),
            ..Setup::default()
        },
    );
    let window = opened.window;
    opened.intents.queue(Err(FakeIntents::api_error(
        400,
        "invalid_sandbox_settings",
        POLICY_REFUSED,
    )));
    click(cx, window, box_policy_option_id(BoxPolicy::Locked));
    assert_eq!(
        label_of(cx, window, BOX_POLICY_ERROR_ID).as_deref(),
        Some(POLICY_REFUSED)
    );
    opened.intents.queue(Err(FakeIntents::api_error(
        400,
        "invalid_sandbox_settings",
        TOOLS_REFUSED,
    )));
    click(cx, window, box_tool_id("npm"));
    assert_eq!(
        label_of(cx, window, BOX_TOOLS_ERROR_ID).as_deref(),
        Some(TOOLS_REFUSED)
    );
    assert!(
        !is_shown(cx, window, BOX_POLICY_ERROR_ID),
        "only the last refusal shows"
    );
}

#[gpui_kit::test]
fn the_part_s_controls_wait_while_a_change_runs(cx: &mut TestAppContext) {
    let stored = sandbox_default(Some(SandboxKind::StrandsBox));
    let opened = open_with(
        cx,
        Setup {
            defaults: Some(stored.clone()),
            ..Setup::default()
        },
    );
    let window = opened.window;
    let controls = [
        sandbox_option_id(None),
        sandbox_option_id(Some(SandboxKind::DockerSandboxes)),
        box_policy_option_id(BoxPolicy::Open),
        box_tool_id("npm"),
    ];
    click(cx, window, box_policy_option_id(BoxPolicy::Locked)); // no answer yet: in flight
    for id in controls.clone() {
        assert!(
            disabled(cx, window, id),
            "a control is available while a change runs"
        );
    }
    let mut locked = stored;
    locked.isolation.sandbox.strands_box.policy = BoxPolicy::Locked;
    answered(cx, &opened, locked);
    for id in controls {
        assert!(
            !disabled(cx, window, id),
            "a control stays locked once the change ends"
        );
    }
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

/// No agent uses agy, so no agents row names its variables; the programs
/// status says what its provider declares, and the list follows it when it
/// arrives.
#[gpui_kit::test]
fn a_loaded_program_s_sign_ins_are_not_given_though_no_agent_uses_it(cx: &mut TestAppContext) {
    let opened = open_with(
        cx,
        Setup {
            defaults: Some(sandbox_default(None)),
            secrets: Some(secrets_of(&[
                "NPM_TOKEN",
                "SA_OCTO_AGENT_HOME",
                "SA_OCTO_AGENT_KEY",
            ])),
            programs: Some(with_agy_rule(&[], None)),
            ..Setup::default()
        },
    );
    let window = opened.window;
    for row in 0..3 {
        assert_eq!(
            label_of(cx, window, secret_way_id(row)).as_deref(),
            Some(WAY_HELD_BACK),
            "a status with no rule leaves row {row} as it was"
        );
        assert!(is_shown(cx, window, edit_route_id(row)), "row {row}");
    }
    dispatch(
        cx,
        &opened,
        Action::ProgramsLoaded(with_agy_rule(
            &["SA_OCTO_AGENT_KEY"],
            Some("SA_OCTO_AGENT_HOME"),
        )),
    );
    for row in [1, 2] {
        assert_eq!(
            label_of(cx, window, secret_way_id(row)).as_deref(),
            Some(WAY_NOT_CARRIED),
            "row {row} is agy's"
        );
        assert!(!is_shown(cx, window, edit_route_id(row)), "row {row}");
    }
    assert_eq!(
        label_of(cx, window, secret_way_id(0)).as_deref(),
        Some(WAY_HELD_BACK)
    );
    assert!(is_shown(cx, window, edit_route_id(0)));
}

/// A log writer that keeps everything written to it.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Captured {
    fn text(&self) -> String {
        let bytes = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        String::from_utf8_lossy(&bytes).into_owned()
    }

    /// How many lines say that a status's sign-in rules are not used.
    fn rules_left_out(&self) -> usize {
        self.text()
            .lines()
            .filter(|line| line.contains("are not used"))
            .count()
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

/// A status whose sign-in rules overlap, which no daemon sends: agy's row
/// names `name`, and a twin row of another program names it too.
fn overlapping(name: &str) -> ProgramsStatus {
    let mut status = with_agy_rule(&[name], None);
    let mut twin = status.programs[0].clone();
    twin.program = AgentProgram::Codex;
    status.programs.push(twin);
    status
}

/// A status whose sign-in rules overlap is logged once, when it arrives,
/// however often the list is drawn, and never with the name the rows share;
/// another such status is logged again.
#[gpui_kit::test]
fn an_overlapping_status_is_logged_once_and_never_its_name(cx: &mut TestAppContext) {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    // This thread's: the shell draws on the test's thread.
    let _log = tracing::subscriber::set_default(subscriber);
    let opened = open_with(
        cx,
        Setup {
            defaults: Some(sandbox_default(None)),
            programs: Some(overlapping("SA_OCTO_SHARED_KEY")),
            secrets: Some(secrets_of(&["NPM_TOKEN"])),
            ..Setup::default()
        },
    );
    frame(cx, opened.window);
    // A change of the defaults draws the list again with the same status.
    dispatch(
        cx,
        &opened,
        Action::AgentDefaultsLoaded(sandbox_default(Some(SandboxKind::StrandsBox))),
    );
    assert_eq!(captured.rules_left_out(), 1, "one line for one status");
    assert!(captured
        .text()
        .contains("the programs status's sign-in rules overlap: they are not used"));
    assert!(
        captured
            .text()
            .lines()
            .filter(|line| line.contains("are not used"))
            .all(|line| line.contains("DEBUG")),
        "the line is logged at DEBUG"
    );
    dispatch(
        cx,
        &opened,
        Action::ProgramsLoaded(overlapping("SA_OCTO_OTHER_KEY")),
    );
    frame(cx, opened.window);
    assert_eq!(captured.rules_left_out(), 2, "another status is said again");
    let log = captured.text();
    assert!(
        !log.contains("SA_OCTO_SHARED_KEY") && !log.contains("SA_OCTO_OTHER_KEY"),
        "the log names a variable"
    );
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

/// The refusal the route saves below meet.
const ROUTE_REFUSED: &str = "The sandbox settings are not valid: a test's route rule";

/// Two rows, `NPM_TOKEN` then `OCTO_TOKEN`, no route stored, and `NPM_TOKEN`'s
/// editor open on a route sent to `registry.npmjs.org`.
fn open_editing_npm(cx: &mut TestAppContext) -> Opened {
    let opened = open_with(
        cx,
        Setup {
            defaults: Some(sandbox_default(None)),
            secrets: Some(secrets_of(&["NPM_TOKEN", "OCTO_TOKEN"])),
            ..Setup::default()
        },
    );
    let window = opened.window;
    click(cx, window, edit_route_id(0));
    click(cx, window, way_option_id(WayChoice::Sent));
    type_into(cx, window, ROUTE_HOSTS_ID, "registry.npmjs.org");
    opened
}

/// A programs status that makes the open editor's variable a program's
/// sign-in closes the editor: its row offers no route any more, and the
/// editor does not come back with the route.
#[gpui_kit::test]
fn an_open_editor_goes_when_a_new_status_makes_its_variable_a_sign_in(cx: &mut TestAppContext) {
    let opened = open_editing_npm(cx);
    let window = opened.window;
    assert!(is_shown(cx, window, ROUTE_EDITOR_ID));
    dispatch(
        cx,
        &opened,
        Action::ProgramsLoaded(with_agy_rule(&["NPM_TOKEN"], None)),
    );
    assert!(!is_shown(cx, window, edit_route_id(0)), "no route to edit");
    dispatch(
        cx,
        &opened,
        Action::ProgramsLoaded(with_agy_rule(&[], None)),
    );
    assert!(is_shown(cx, window, edit_route_id(0)), "the route is back");
    assert!(
        !is_shown(cx, window, ROUTE_EDITOR_ID),
        "the editor went with its route"
    );
}

/// The daemon refuses the route save in flight.
fn refuse_route(cx: &mut TestAppContext, opened: &Opened) {
    opened.intents.answer(Err(FakeIntents::api_error(
        400,
        "invalid_sandbox_settings",
        ROUTE_REFUSED,
    )));
    frame(cx, opened.window);
}

/// The open editor's variable leaves the list, then comes back: the editor
/// went with its row and does not come back with it.
#[gpui_kit::test]
fn an_open_editor_goes_with_its_row(cx: &mut TestAppContext) {
    let opened = open_editing_npm(cx);
    let window = opened.window;
    assert!(is_shown(cx, window, ROUTE_EDITOR_ID));
    dispatch(
        cx,
        &opened,
        Action::SecretsLoaded(secrets_of(&["OCTO_TOKEN"])),
    );
    assert!(!is_shown(cx, window, ROUTE_EDITOR_ID));
    dispatch(
        cx,
        &opened,
        Action::SecretsLoaded(secrets_of(&["NPM_TOKEN", "OCTO_TOKEN"])),
    );
    assert!(is_shown(cx, window, edit_route_id(0)), "the row is back");
    assert!(
        !is_shown(cx, window, ROUTE_EDITOR_ID),
        "the editor went with its row"
    );
}

#[gpui_kit::test]
fn a_refusal_while_the_editor_saves_shows_under_it(cx: &mut TestAppContext) {
    let opened = open_editing_npm(cx);
    let window = opened.window;
    click(cx, window, ROUTE_SAVE_ID); // no answer yet: in flight
    click(cx, window, ROUTE_CANCEL_ID);
    click(cx, window, edit_route_id(1));
    refuse_route(cx, &opened);
    assert_eq!(
        label_of(cx, window, ROUTE_ERROR_ID).as_deref(),
        Some(ROUTE_REFUSED),
        "neither Cancel nor another row took the saving editor away"
    );
    assert_eq!(
        label_of(cx, window, ROUTE_HOSTS_ID).as_deref(),
        Some("registry.npmjs.org"),
        "the editor is the one that saved"
    );
}

#[gpui_kit::test]
fn the_editor_s_controls_wait_while_it_saves(cx: &mut TestAppContext) {
    let opened = open_editing_npm(cx);
    let window = opened.window;
    click(cx, window, header_option_id(HeaderChoice::Named));
    type_into(cx, window, ROUTE_HEADER_NAME_ID, "X-Test-Header");
    click(cx, window, ROUTE_SAVE_ID); // no answer yet: in flight
    for id in [
        ElementId::from(ROUTE_CANCEL_ID),
        edit_route_id(0),
        edit_route_id(1),
        way_option_id(WayChoice::Given),
        header_option_id(HeaderChoice::Bearer),
    ] {
        assert!(
            disabled(cx, window, id),
            "a control of the editor is available while it saves"
        );
    }
    click(cx, window, way_option_id(WayChoice::Given));
    type_into(cx, window, ROUTE_HOSTS_ID, ".more");
    type_into(cx, window, ROUTE_HEADER_NAME_ID, "-more");
    assert_eq!(
        label_of(cx, window, ROUTE_HOSTS_ID).as_deref(),
        Some("registry.npmjs.org"),
        "the hosts wait"
    );
    assert_eq!(
        label_of(cx, window, ROUTE_HEADER_NAME_ID).as_deref(),
        Some("X-Test-Header"),
        "the header's name waits"
    );
    refuse_route(cx, &opened);
    assert!(
        !disabled(cx, window, ROUTE_CANCEL_ID),
        "a refusal frees the editor"
    );
    replace_text(cx, window, ROUTE_HOSTS_ID, "npm.example.com");
    assert_eq!(
        label_of(cx, window, ROUTE_HOSTS_ID).as_deref(),
        Some("npm.example.com"),
        "the hosts take typing again"
    );
}

#[gpui_kit::test]
fn edit_route_on_the_open_row_keeps_what_was_typed(cx: &mut TestAppContext) {
    let opened = open_editing_npm(cx);
    let window = opened.window;
    click(cx, window, edit_route_id(0));
    assert_eq!(
        label_of(cx, window, ROUTE_HOSTS_ID).as_deref(),
        Some("registry.npmjs.org")
    );
    assert!(opened.intents.calls.borrow().is_empty());
}

/// The accessible name of `id`, which its caption says.
fn name_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Option<String> {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window
            .try_find(id)
            .and_then(|element| element.label().map(str::to_owned))
    })
}

#[gpui_kit::test]
fn a_route_sent_to_hosts_says_its_fields(cx: &mut TestAppContext) {
    let opened = open_editing_npm(cx);
    let window = opened.window;
    assert_eq!(
        name_of(cx, window, ROUTE_HOSTS_ID).as_deref(),
        Some("Hosts")
    );
    assert_eq!(
        label_of(cx, window, ROUTE_HOSTS_HELP_ID).as_deref(),
        Some("Host names such as api.example.com, separated by commas.")
    );
    assert!(
        !is_shown(cx, window, ROUTE_HEADER_NAME_ID),
        "a bearer header has no name to give"
    );
    click(cx, window, header_option_id(HeaderChoice::Named));
    assert_eq!(
        name_of(cx, window, ROUTE_HEADER_NAME_ID).as_deref(),
        Some("Header name")
    );
}

#[gpui_kit::test]
fn a_route_given_as_it_is_says_so_and_is_saved_plain(cx: &mut TestAppContext) {
    let opened = open_editing_npm(cx);
    let window = opened.window;
    click(cx, window, way_option_id(WayChoice::Given));
    assert_eq!(
        label_of(cx, window, ROUTE_PLAIN_NOTE_ID).as_deref(),
        Some("The agent can read this value.")
    );
    assert!(!is_shown(cx, window, ROUTE_HOSTS_ID), "no hosts to give");
    click(cx, window, ROUTE_SAVE_ID);
    let mut expected = sandbox_default(None);
    expected.isolation.sandbox.routes = vec![plain_route("NPM_TOKEN")];
    assert_eq!(sent(&opened), expected);
}

#[gpui_kit::test]
fn held_back_removes_a_stored_route(cx: &mut TestAppContext) {
    let mut stored = sandbox_default(None);
    stored.isolation.sandbox.routes = vec![inject(
        "NPM_TOKEN",
        &["registry.npmjs.org"],
        RouteHeader::Bearer,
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
    click(cx, window, edit_route_id(0));
    click(cx, window, way_option_id(WayChoice::HeldBack));
    click(cx, window, ROUTE_SAVE_ID);
    assert_eq!(sent(&opened), sandbox_default(None), "the route is gone");
    answered(cx, &opened, sandbox_default(None));
    assert!(!is_shown(cx, window, ROUTE_EDITOR_ID));
    assert_eq!(
        label_of(cx, window, secret_way_id(0)).as_deref(),
        Some(WAY_HELD_BACK)
    );
}

#[gpui_kit::test]
fn another_row_s_edit_route_opens_its_editor_in_place_of_the_first(cx: &mut TestAppContext) {
    let mut stored = sandbox_default(None);
    stored.isolation.sandbox.routes = vec![inject(
        "OCTO_TOKEN",
        &["api.octo.example.com"],
        RouteHeader::Bearer,
    )];
    let opened = open_with(
        cx,
        Setup {
            defaults: Some(stored),
            secrets: Some(secrets_of(&["NPM_TOKEN", "OCTO_TOKEN"])),
            ..Setup::default()
        },
    );
    let window = opened.window;
    click(cx, window, edit_route_id(0));
    assert!(
        !is_shown(cx, window, ROUTE_HOSTS_ID),
        "NPM_TOKEN is held back"
    );
    click(cx, window, edit_route_id(1));
    assert_eq!(
        label_of(cx, window, ROUTE_HOSTS_ID).as_deref(),
        Some("api.octo.example.com"),
        "the one editor is OCTO_TOKEN's"
    );
}

#[gpui_kit::test]
fn a_new_editor_shows_no_old_refusal(cx: &mut TestAppContext) {
    let opened = open_editing_npm(cx);
    let window = opened.window;
    opened.intents.queue(Err(FakeIntents::api_error(
        400,
        "invalid_sandbox_settings",
        ROUTE_REFUSED,
    )));
    click(cx, window, ROUTE_SAVE_ID);
    assert_eq!(
        label_of(cx, window, ROUTE_ERROR_ID).as_deref(),
        Some(ROUTE_REFUSED)
    );
    click(cx, window, ROUTE_CANCEL_ID);
    click(cx, window, edit_route_id(0));
    assert!(is_shown(cx, window, ROUTE_EDITOR_ID));
    assert!(
        !is_shown(cx, window, ROUTE_ERROR_ID),
        "the refusal was the editor's before"
    );
}
