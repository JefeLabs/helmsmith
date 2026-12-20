//! Headless checks of the caps' defaults of prompt-based operations, a group
//! of Settings' Agent defaults right under "Agents working at once": the two
//! menus read the caps as the daemon gave them, and `Unavailable` while they
//! are not read (never a default), with why; a change sends both caps, the
//! other as it was read, one change at a time; a refusal is said, and a
//! change that got no answer says so and the caps are read again, with an
//! open call sheet's `Start` still offered; the caps are read again each
//! time Agent defaults comes into view; after a drop the caps stay shown and
//! no change is offered until they are read again. The group fits the room
//! every Settings test window gives it.
//!
//! Every shell here is offline, its operation commands a [`FakeOperations`]
//! (or none at all); a wait is the test executor's clock.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use common::intents::FakeIntents;
use common::operations::{caps, operation, preview, FakeOperations, OpCommand};
use common::tools::github_status;
use common::ui::open_shell_options;
use gpui_kit::base::{test_support, Root};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, Bounds, ElementId, Entity, Pixels, Role, TestAppContext, WindowHandle,
};
use helmsmith_desktop_app::accessors::{OperationsIn, PluginsOf};
use helmsmith_desktop_app::app::link::OperationCommands;
use helmsmith_desktop_app::app::model::{Action, Connection};
use helmsmith_desktop_app::app::operation_form_vm::{
    ceiling_text, RECORD_CAP_DEFAULT_HELP, RUN_CAP_DEFAULT_HELP,
};
use helmsmith_desktop_app::app::operations::OperationsAction;
use helmsmith_desktop_app::app::operations_vm::{records_target, CalledOn};
use helmsmith_desktop_app::app::plugins_model::PluginsAction;
use helmsmith_desktop_app::app::shell_state::{
    ChromeState, PluginsState, ShellServices, ShellState,
};
use helmsmith_desktop_app::app::view_models::{
    SettingsSection, DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT,
};
use helmsmith_desktop_app::app::views::alerts_watch::REREAD_GAP;
use helmsmith_desktop_app::app::views::call_sheet::{self, CallRequest, CALL_START_ID};
use helmsmith_desktop_app::app::views::rail::RailEntry;
use helmsmith_desktop_app::app::views::settings::{
    cap_default_item_id, CAPS_CEILING_ID, CAPS_ERROR_ID, CAPS_NOTE_ID, CAPS_TRY_AGAIN_ID,
    ISOLATION_GROUP_ID, OPERATION_CAPS_GROUP_ID, QUEUE_LIMIT_HELP_ID, RECORD_CAP_DEFAULT_HELP_ID,
    RECORD_CAP_DEFAULT_ID, RUN_CAP_DEFAULT_HELP_ID, RUN_CAP_DEFAULT_ID,
};
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::prompt_operation::OperationScope;

/// The height every Settings test window gives the caps group beyond what it gave before; grow this and
/// every Settings test window by the same height.
const OPERATION_CAPS_ROOM: f32 = 450.;

const TIMEOUT: Duration = Duration::from_secs(5);

/// The daemon's sentence for a run cap out of its bounds.
const RUN_CAP_REFUSED: &str = "a run cap is 1 to 1000, or null for no limit";

fn frame(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    cx.run_until_parked();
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
    out.unwrap_or_else(|| panic!("the window's closure did not run"))
}

fn click(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) {
    let id = id.into();
    with_window(cx, window, |window, cx| window.click(id, cx));
    frame(cx, window);
}

/// What the element `id` reads to assistive technology: a `Label`'s text
/// (its value), else its name; `None` when it is not drawn.
fn text(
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

fn drawn(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| window.try_find(id).is_some())
}

/// Whether the control `id` is disabled; `None` when it is not drawn.
fn disabled(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Option<bool> {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window
            .try_find(id)
            .map(|element| element.disabled() == Some(true))
    })
}

fn bounds(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Option<Bounds<Pixels>> {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window.try_find(id).map(|element| element.bounds())
    })
}

/// The text painted inside the caps group.
fn group_texts(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Vec<String> {
    let group = ElementId::from(OPERATION_CAPS_GROUP_ID);
    with_window(cx, window, |window, _| {
        test_support::texts(window)
            .into_iter()
            .filter(|text| text.path().contains(&group))
            .map(|text| text.text().to_owned())
            .collect()
    })
}

/// The group is no taller than the room the Settings windows give it.
fn assert_fits(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    let height = bounds(cx, window, OPERATION_CAPS_GROUP_ID).map(|group| group.size.height);
    assert!(
        height.is_some_and(|height| height <= Pixels::from(OPERATION_CAPS_ROOM)),
        "the group is {height:?}: grow OPERATION_CAPS_ROOM and every window by it"
    );
}

struct Opened {
    window: WindowHandle<Root>,
    state: Entity<ShellState>,
    chrome: Entity<ChromeState>,
    plugins: Entity<PluginsState>,
    services: ShellServices,
}

/// An offline shell, connected when `connected`, whose operation commands
/// are `fake` (none at all for `None`) and whose runtime is `build box`, with
/// GitHub's plugin held and Settings shown with Agent defaults expanded, in a
/// window as tall as the Settings windows with the caps group's room, the
/// room the Program menu and the Agent programs group take and agy's shared
/// sign-in sentence's; the agent defaults are left unread.
fn open(cx: &mut TestAppContext, fake: Option<&FakeOperations>, connected: bool) -> Opened {
    cx.update(|cx| cx.set_reduce_motion(true));
    let mut options = ShellOptions {
        operation_commands: fake.map(|fake| Rc::new(fake.clone()) as Rc<dyn OperationCommands>),
        intent_commands: Some(Rc::new(FakeIntents::default())),
        command_timeout: Some(TIMEOUT),
        runtime_name: Some("build box".to_owned()),
        actions: vec![Action::feature(PluginsAction::Loaded {
            plugins: vec![github_status()],
            tools: Vec::new(),
        })],
        ..Default::default()
    };
    if connected {
        options
            .model
            .apply(Action::ConnectionChanged(Connection::Connected));
    }
    let (window, shell) = open_shell_options(cx, options, (1200., 7050.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    let chrome = shell.read_with(cx, |shell, _| shell.services().chrome.clone());
    let services = shell.read_with(cx, |shell, _| shell.services().clone());
    let plugins = services.plugins().clone();
    frame(cx, window);
    state.update(cx, |state, cx| state.reveal(RailEntry::Settings, cx));
    frame(cx, window);
    let opened = Opened {
        window,
        state,
        chrome,
        plugins,
        services,
    };
    expand_agent_defaults(cx, &opened, true);
    opened
}

fn expand_agent_defaults(cx: &mut TestAppContext, opened: &Opened, expanded: bool) {
    opened.chrome.update(cx, |chrome, cx| {
        chrome.set_settings_section_expanded(SettingsSection::AgentDefaults, expanded, cx)
    });
    frame(cx, opened.window);
}

/// A fake that answers the connect's reads, the caps `2000` and `5`.
fn answering() -> FakeOperations {
    let fake = FakeOperations::default();
    fake.answer_operations(Ok(Vec::new()));
    fake.answer_follow_ups(Ok(Vec::new()));
    fake.answer_caps(Ok(caps(Some(2000), Some(5))));
    fake.answer_calls(Ok(Vec::new()));
    fake
}

fn dispatch(cx: &mut TestAppContext, opened: &Opened, action: Action) {
    opened
        .state
        .update(cx, |state, cx| state.dispatch(action, cx));
    frame(cx, opened.window);
}

fn count(fake: &FakeOperations, wanted: &OpCommand) -> usize {
    fake.sent()
        .iter()
        .filter(|command| *command == wanted)
        .count()
}

/// The changes sent so far.
fn changes(fake: &FakeOperations) -> Vec<OpCommand> {
    fake.sent()
        .into_iter()
        .filter(|command| matches!(command, OpCommand::SetCaps(_)))
        .collect()
}

/// Opens menu `menu` (one of the two buttons) and picks `cap`.
fn choose(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    menu: &'static str,
    cap: Option<u32>,
) {
    assert_eq!(disabled(cx, window, menu), Some(false), "{menu} is offered");
    click(cx, window, menu);
    with_window(cx, window, |window, cx| {
        window
            .within("popup-menu")
            .click(cap_default_item_id(menu, cap), cx)
    });
    frame(cx, window);
}

/// The open menu's entries with these ids, in this order, with each one's
/// text and whether it is checked; an id the menu lacks is left out.
fn entries(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    ids: Vec<ElementId>,
) -> Vec<(String, bool)> {
    with_window(cx, window, |window, _| {
        let menu = window.within("popup-menu");
        let items = menu.find_all_by_role(Role::MenuItem);
        ids.into_iter()
            .filter_map(|id| {
                let entry = menu.try_find(id)?;
                let item = items
                    .iter()
                    .find(|item| entry.path().starts_with(item.path()))?;
                Some((
                    entry.label().unwrap_or_default().to_owned(),
                    item.checked() == Some(true),
                ))
            })
            .collect()
    })
}

fn the_reads_refused() -> FakeOperations {
    let fake = FakeOperations::default();
    fake.answer_operations(Ok(Vec::new()));
    fake.answer_follow_ups(Ok(Vec::new()));
    fake.answer_caps(Err(FakeOperations::api_error(
        500,
        "internal",
        "internal error",
    )));
    fake.answer_calls(Ok(Vec::new()));
    fake
}

/// Both buttons read `Unavailable`, are off, and the note says `note`.
fn assert_unavailable(cx: &mut TestAppContext, window: WindowHandle<Root>, note: &str) {
    for id in [RECORD_CAP_DEFAULT_ID, RUN_CAP_DEFAULT_ID] {
        assert_eq!(text(cx, window, id).as_deref(), Some("Unavailable"), "{id}");
        assert_eq!(disabled(cx, window, id), Some(true), "{id}");
    }
    assert_eq!(text(cx, window, CAPS_NOTE_ID).as_deref(), Some(note));
}

#[gpui_kit::test]
fn the_group_fits_the_room_the_settings_windows_give_it(cx: &mut TestAppContext) {
    let fake = answering();
    let opened = open(cx, Some(&fake), true);
    let window = opened.window;
    assert_eq!(
        text(cx, window, RECORD_CAP_DEFAULT_ID).as_deref(),
        Some("2000")
    );
    fake.hold_answers();
    choose(cx, window, RECORD_CAP_DEFAULT_ID, Some(500));
    cx.executor()
        .advance_clock(TIMEOUT + Duration::from_millis(1));
    frame(cx, window);
    assert_eq!(
        text(cx, window, CAPS_ERROR_ID).as_deref(),
        Some(DAEMON_SILENT_TEXT)
    );
    // The silent change's late answer, then the read again: its caps refused.
    fake.answer_caps(Ok(caps(Some(500), Some(5))));
    fake.answer_operations(Ok(Vec::new()));
    fake.answer_follow_ups(Ok(Vec::new()));
    fake.answer_caps(Err(FakeOperations::api_error(
        500,
        "internal",
        "internal error",
    )));
    cx.executor().advance_clock(REREAD_GAP);
    frame(cx, window);
    fake.release();
    frame(cx, window);
    assert_eq!(
        text(cx, window, CAPS_NOTE_ID).as_deref(),
        Some("The caps could not be read: internal error")
    );
    assert!(drawn(cx, window, CAPS_TRY_AGAIN_ID));
    assert_eq!(
        text(cx, window, CAPS_ERROR_ID).as_deref(),
        Some(DAEMON_SILENT_TEXT)
    );
    assert_fits(cx, window);
}

#[gpui_kit::test]
fn the_read_group_fits_the_room_too(cx: &mut TestAppContext) {
    let fake = answering();
    let opened = open(cx, Some(&fake), true);
    let window = opened.window;
    fake.answer_caps(Err(FakeOperations::api_error(
        400,
        "invalid_caps",
        RUN_CAP_REFUSED,
    )));
    choose(cx, window, RUN_CAP_DEFAULT_ID, Some(10));
    assert_eq!(
        text(cx, window, CAPS_ERROR_ID).as_deref(),
        Some(RUN_CAP_REFUSED)
    );
    assert_fits(cx, window);
}

#[gpui_kit::test]
fn the_caps_are_read_again_when_agent_defaults_comes_into_view(cx: &mut TestAppContext) {
    let fake = answering();
    let opened = open(cx, Some(&fake), true);
    let window = opened.window;
    assert_eq!(
        text(cx, window, RECORD_CAP_DEFAULT_ID).as_deref(),
        Some("2000")
    );
    let reads = count(&fake, &OpCommand::Caps);
    expand_agent_defaults(cx, &opened, false);
    fake.answer_caps(Ok(caps(Some(500), Some(5))));
    expand_agent_defaults(cx, &opened, true);
    assert_eq!(count(&fake, &OpCommand::Caps), reads + 1);
    assert_eq!(
        text(cx, window, RECORD_CAP_DEFAULT_ID).as_deref(),
        Some("500")
    );

    // A refusal of that read changes nothing shown.
    expand_agent_defaults(cx, &opened, false);
    fake.answer_caps(Err(FakeOperations::api_error(
        500,
        "internal",
        "internal error",
    )));
    expand_agent_defaults(cx, &opened, true);
    assert_eq!(count(&fake, &OpCommand::Caps), reads + 2);
    assert_eq!(
        text(cx, window, RECORD_CAP_DEFAULT_ID).as_deref(),
        Some("500")
    );
    assert_eq!(text(cx, window, RUN_CAP_DEFAULT_ID).as_deref(), Some("5"));
    assert!(!drawn(cx, window, CAPS_NOTE_ID));
    assert!(!drawn(cx, window, CAPS_ERROR_ID));
}

#[gpui_kit::test]
fn the_caps_sit_under_agents_working_at_once(cx: &mut TestAppContext) {
    let fake = answering();
    let opened = open(cx, Some(&fake), true);
    let window = opened.window;
    assert_eq!(
        text(cx, window, RECORD_CAP_DEFAULT_ID).as_deref(),
        Some("2000")
    );
    assert_eq!(text(cx, window, RUN_CAP_DEFAULT_ID).as_deref(), Some("5"));
    assert_eq!(
        text(cx, window, RECORD_CAP_DEFAULT_HELP_ID).as_deref(),
        Some(RECORD_CAP_DEFAULT_HELP)
    );
    assert_eq!(
        text(cx, window, RUN_CAP_DEFAULT_HELP_ID).as_deref(),
        Some(RUN_CAP_DEFAULT_HELP)
    );
    assert_eq!(
        text(cx, window, CAPS_CEILING_ID),
        Some(ceiling_text("build box"))
    );
    let help = bounds(cx, window, QUEUE_LIMIT_HELP_ID);
    let isolation = bounds(cx, window, ISOLATION_GROUP_ID);
    for id in [RECORD_CAP_DEFAULT_ID, RUN_CAP_DEFAULT_ID] {
        let cap = bounds(cx, window, id);
        assert!(
            cap.zip(help)
                .is_some_and(|(cap, help)| cap.top() >= help.bottom()),
            "{id} at {cap:?} is below the queue limit's help at {help:?}"
        );
        assert!(
            cap.zip(isolation)
                .is_some_and(|(cap, isolation)| cap.bottom() <= isolation.top()),
            "{id} at {cap:?} is above the isolation group at {isolation:?}"
        );
    }
    // The menu: No limit first, then the choices, the cap read checked.
    click(cx, window, RECORD_CAP_DEFAULT_ID);
    let ids = [None, Some(100), Some(2000), Some(100_000)]
        .map(|cap| cap_default_item_id(RECORD_CAP_DEFAULT_ID, cap))
        .to_vec();
    assert_eq!(
        entries(cx, window, ids),
        [
            ("No limit".to_owned(), false),
            ("100".to_owned(), false),
            ("2000".to_owned(), true),
            ("100000".to_owned(), false),
        ]
    );
}

#[gpui_kit::test]
fn an_unread_cap_is_unavailable_and_never_two_thousand(cx: &mut TestAppContext) {
    // Not connected.
    let fake = answering();
    let offline = open(cx, Some(&fake), false);
    assert_unavailable(cx, offline.window, NOT_CONNECTED_TEXT);
    // Connected with no operation commands.
    let bare = open(cx, None, true);
    assert_unavailable(cx, bare.window, NOT_CONNECTED_TEXT);

    // Connected, the caps' read refused.
    let fake = the_reads_refused();
    let opened = open(cx, Some(&fake), true);
    let window = opened.window;
    assert_unavailable(cx, window, "The caps could not be read: internal error");
    let texts = group_texts(cx, window);
    assert!(
        !texts.iter().any(|text| text == "2000" || text == "5"),
        "a default is shown for what was not read: {texts:?}"
    );
    // Try again reads them.
    fake.answer_operations(Ok(Vec::new()));
    fake.answer_follow_ups(Ok(Vec::new()));
    fake.answer_caps(Ok(caps(None, Some(5))));
    click(cx, window, CAPS_TRY_AGAIN_ID);
    assert_eq!(
        text(cx, window, RECORD_CAP_DEFAULT_ID).as_deref(),
        Some("No limit")
    );
    assert_eq!(disabled(cx, window, RECORD_CAP_DEFAULT_ID), Some(false));
    assert!(!drawn(cx, window, CAPS_NOTE_ID));
}

#[gpui_kit::test]
fn a_change_writes_both_caps_as_read(cx: &mut TestAppContext) {
    let fake = answering();
    let opened = open(cx, Some(&fake), true);
    let window = opened.window;
    fake.answer_caps(Ok(caps(Some(2000), Some(10))));
    choose(cx, window, RUN_CAP_DEFAULT_ID, Some(10));
    assert_eq!(
        changes(&fake),
        [OpCommand::SetCaps(caps(Some(2000), Some(10)))]
    );
    assert_eq!(text(cx, window, RUN_CAP_DEFAULT_ID).as_deref(), Some("10"));

    fake.answer_caps(Ok(caps(None, Some(10))));
    choose(cx, window, RECORD_CAP_DEFAULT_ID, None);
    assert_eq!(
        changes(&fake),
        [
            OpCommand::SetCaps(caps(Some(2000), Some(10))),
            OpCommand::SetCaps(caps(None, Some(10))),
        ]
    );
    assert_eq!(
        text(cx, window, RECORD_CAP_DEFAULT_ID).as_deref(),
        Some("No limit")
    );
}

#[gpui_kit::test]
fn one_change_at_a_time_and_a_refusal_is_said(cx: &mut TestAppContext) {
    let fake = answering();
    let opened = open(cx, Some(&fake), true);
    let window = opened.window;
    fake.hold_answers();
    choose(cx, window, RUN_CAP_DEFAULT_ID, Some(10));
    assert_eq!(disabled(cx, window, RECORD_CAP_DEFAULT_ID), Some(true));
    assert_eq!(disabled(cx, window, RUN_CAP_DEFAULT_ID), Some(true));
    fake.answer_caps(Err(FakeOperations::api_error(
        400,
        "invalid_caps",
        RUN_CAP_REFUSED,
    )));
    fake.release();
    frame(cx, window);
    assert_eq!(
        text(cx, window, CAPS_ERROR_ID).as_deref(),
        Some(RUN_CAP_REFUSED)
    );
    assert_eq!(
        text(cx, window, RECORD_CAP_DEFAULT_ID).as_deref(),
        Some("2000")
    );
    assert_eq!(text(cx, window, RUN_CAP_DEFAULT_ID).as_deref(), Some("5"));
    assert_eq!(disabled(cx, window, RUN_CAP_DEFAULT_ID), Some(false));

    // A new change clears the line.
    fake.answer_caps(Ok(caps(Some(2000), Some(20))));
    choose(cx, window, RUN_CAP_DEFAULT_ID, Some(20));
    assert!(!drawn(cx, window, CAPS_ERROR_ID));
    assert_eq!(text(cx, window, RUN_CAP_DEFAULT_ID).as_deref(), Some("20"));
}

#[gpui_kit::test]
fn a_silent_change_reads_the_caps_again(cx: &mut TestAppContext) {
    let fake = answering();
    let opened = open(cx, Some(&fake), true);
    let window = opened.window;
    fake.hold_answers();
    choose(cx, window, RECORD_CAP_DEFAULT_ID, Some(500));
    let reads = count(&fake, &OpCommand::Caps);
    cx.executor()
        .advance_clock(TIMEOUT + Duration::from_millis(1));
    frame(cx, window);
    assert_eq!(
        text(cx, window, CAPS_ERROR_ID).as_deref(),
        Some(DAEMON_SILENT_TEXT)
    );
    cx.executor().advance_clock(REREAD_GAP);
    frame(cx, window);
    assert_eq!(count(&fake, &OpCommand::Caps), reads + 1);
}

#[gpui_kit::test]
fn a_silent_change_leaves_a_call_sheet_s_start_offered(cx: &mut TestAppContext) {
    let fake = FakeOperations::default();
    let triage = operation("triage", OperationScope::Row);
    fake.answer_operations(Ok(vec![triage.clone()]));
    fake.answer_follow_ups(Ok(Vec::new()));
    fake.answer_caps(Ok(caps(Some(2000), Some(5))));
    fake.answer_calls(Ok(Vec::new()));
    let opened = open(cx, Some(&fake), true);
    let window = opened.window;
    fake.hold_answers();
    choose(cx, window, RUN_CAP_DEFAULT_ID, Some(10));
    // A call sheet opened while the change is out: its preview answers alone.
    fake.answer_preview(Ok(preview(1, 0, false)));
    let request = CallRequest {
        operation: triage,
        target: records_target("github", "issue", vec!["42".into()]),
        on: CalledOn::Record {
            resource: "Issues".into(),
            id: "42".into(),
        },
        on_started: None,
    };
    let services = opened.services.clone();
    with_window(cx, window, |window, cx| {
        call_sheet::open(services, request, window, cx)
    });
    frame(cx, window);
    fake.release_last();
    frame(cx, window);
    assert_eq!(disabled(cx, window, CALL_START_ID), Some(false));
    // The change gets no answer: only the caps and follow-ups are read
    // again, and the operations stay current.
    cx.executor()
        .advance_clock(TIMEOUT + Duration::from_millis(1));
    frame(cx, window);
    assert_eq!(
        text(cx, window, CAPS_ERROR_ID).as_deref(),
        Some(DAEMON_SILENT_TEXT)
    );
    assert_eq!(
        disabled(cx, window, CALL_START_ID),
        Some(false),
        "the caps' silence held the call sheet's Start off"
    );
}

#[gpui_kit::test]
fn a_change_out_is_not_read_over_when_agent_defaults_comes_into_view(cx: &mut TestAppContext) {
    let fake = answering();
    let opened = open(cx, Some(&fake), true);
    let window = opened.window;
    fake.hold_answers();
    choose(cx, window, RUN_CAP_DEFAULT_ID, Some(10));
    let reads = count(&fake, &OpCommand::Caps);
    expand_agent_defaults(cx, &opened, false);
    expand_agent_defaults(cx, &opened, true);
    assert_eq!(count(&fake, &OpCommand::Caps), reads);
    // The change still waits for its answer, and takes it.
    fake.answer_caps(Ok(caps(Some(2000), Some(10))));
    fake.release();
    frame(cx, window);
    assert_eq!(text(cx, window, RUN_CAP_DEFAULT_ID).as_deref(), Some("10"));
    assert_eq!(disabled(cx, window, RUN_CAP_DEFAULT_ID), Some(false));
}

#[gpui_kit::test]
fn no_change_is_offered_while_the_read_on_coming_into_view_is_out(cx: &mut TestAppContext) {
    let fake = answering();
    let opened = open(cx, Some(&fake), true);
    let window = opened.window;
    fake.hold_answers();
    expand_agent_defaults(cx, &opened, false);
    expand_agent_defaults(cx, &opened, true);
    for id in [RECORD_CAP_DEFAULT_ID, RUN_CAP_DEFAULT_ID] {
        assert_eq!(
            disabled(cx, window, id),
            Some(true),
            "{id} is offered while the caps are read"
        );
    }
    // The read brings another client's run cap.
    fake.answer_caps(Ok(caps(Some(2000), Some(7))));
    fake.release();
    frame(cx, window);
    assert_eq!(text(cx, window, RUN_CAP_DEFAULT_ID).as_deref(), Some("7"));
    fake.answer_caps(Ok(caps(Some(500), Some(7))));
    choose(cx, window, RECORD_CAP_DEFAULT_ID, Some(500));
    assert_eq!(
        changes(&fake),
        [OpCommand::SetCaps(caps(Some(500), Some(7)))]
    );
}

#[gpui_kit::test]
fn after_a_drop_the_caps_stay_shown_and_change_only_once_read_again(cx: &mut TestAppContext) {
    let fake = answering();
    let opened = open(cx, Some(&fake), true);
    let window = opened.window;
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    for (id, read) in [(RECORD_CAP_DEFAULT_ID, "2000"), (RUN_CAP_DEFAULT_ID, "5")] {
        assert_eq!(text(cx, window, id).as_deref(), Some(read), "{id}");
        assert_eq!(disabled(cx, window, id), Some(true), "{id}");
    }
    // Why they are off; the reconnect reads them again by itself.
    assert_eq!(
        text(cx, window, CAPS_NOTE_ID).as_deref(),
        Some(NOT_CONNECTED_TEXT),
        "the buttons are off with no line"
    );
    assert!(!drawn(cx, window, CAPS_TRY_AGAIN_ID));
    // Agent defaults coming into view while the link is down reads nothing.
    let reads = count(&fake, &OpCommand::Caps);
    expand_agent_defaults(cx, &opened, false);
    expand_agent_defaults(cx, &opened, true);
    assert_eq!(count(&fake, &OpCommand::Caps), reads);

    // Connected again, the read out: still nothing offered.
    fake.hold_answers();
    fake.answer_operations(Ok(Vec::new()));
    fake.answer_follow_ups(Ok(Vec::new()));
    fake.answer_caps(Ok(caps(Some(1000), Some(5))));
    fake.answer_calls(Ok(Vec::new()));
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Connected),
    );
    assert_eq!(count(&fake, &OpCommand::Caps), reads + 1);
    assert_eq!(disabled(cx, window, RECORD_CAP_DEFAULT_ID), Some(true));
    assert_eq!(disabled(cx, window, RUN_CAP_DEFAULT_ID), Some(true));
    // Read again: offered, as read.
    fake.release();
    frame(cx, window);
    assert_eq!(
        text(cx, window, RECORD_CAP_DEFAULT_ID).as_deref(),
        Some("1000")
    );
    assert_eq!(disabled(cx, window, RECORD_CAP_DEFAULT_ID), Some(false));
    assert_eq!(disabled(cx, window, RUN_CAP_DEFAULT_ID), Some(false));
    assert!(!drawn(cx, window, CAPS_NOTE_ID));
}

#[gpui_kit::test]
fn a_drop_during_a_change_says_it_got_no_answer(cx: &mut TestAppContext) {
    let fake = answering();
    let opened = open(cx, Some(&fake), true);
    let window = opened.window;
    fake.hold_answers();
    choose(cx, window, RUN_CAP_DEFAULT_ID, Some(10));
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    // At once, not after the command's time-out.
    assert_eq!(
        text(cx, window, CAPS_ERROR_ID).as_deref(),
        Some(DAEMON_SILENT_TEXT)
    );
    assert_eq!(text(cx, window, RUN_CAP_DEFAULT_ID).as_deref(), Some("5"));
}

#[gpui_kit::test]
fn caps_read_during_a_change_are_read_again_before_the_next(cx: &mut TestAppContext) {
    let fake = answering();
    let opened = open(cx, Some(&fake), true);
    let window = opened.window;
    fake.hold_answers();
    choose(cx, window, RUN_CAP_DEFAULT_ID, Some(10));
    // A mark while the change is out: the watch reads the lists during it.
    let reads = count(&fake, &OpCommand::Caps);
    dispatch(
        cx,
        &opened,
        Action::feature(OperationsAction::FollowUpsStale),
    );
    cx.executor().advance_clock(REREAD_GAP);
    frame(cx, window);
    assert_eq!(count(&fake, &OpCommand::Caps), reads + 1);
    // The change's answer, and the read's with the caps from before it.
    fake.answer_caps(Ok(caps(Some(2000), Some(10))));
    fake.answer_operations(Ok(Vec::new()));
    fake.answer_follow_ups(Ok(Vec::new()));
    fake.answer_caps(Ok(caps(Some(2000), Some(5))));
    fake.release();
    frame(cx, window);
    // The fake answers in the order the commands were sent, and the app's
    // foreground tasks run in that order: the change's answer lands first
    // and the read's last, the order the older caps come back in.
    assert_eq!(
        text(cx, window, RUN_CAP_DEFAULT_ID).as_deref(),
        Some("5"),
        "the read's answer landed before the change's"
    );
    assert_eq!(
        disabled(cx, window, RUN_CAP_DEFAULT_ID),
        Some(true),
        "a change is offered over caps read while the last was out"
    );
    // Only the caps wait: the operations stay current, so nothing else
    // (a call sheet's Start) is held off.
    assert!(
        opened
            .plugins
            .read_with(cx, |plugins, _| plugins.operations().operations_current()),
        "the operations are no longer current"
    );
    // Read once more: what the daemon holds now is offered.
    fake.answer_operations(Ok(Vec::new()));
    fake.answer_follow_ups(Ok(Vec::new()));
    fake.answer_caps(Ok(caps(Some(2000), Some(10))));
    cx.executor().advance_clock(REREAD_GAP);
    frame(cx, window);
    assert_eq!(count(&fake, &OpCommand::Caps), reads + 2);
    assert_eq!(text(cx, window, RUN_CAP_DEFAULT_ID).as_deref(), Some("10"));
    assert_eq!(disabled(cx, window, RUN_CAP_DEFAULT_ID), Some(false));
}

#[gpui_kit::test]
fn caps_read_before_a_change_answers_leave_the_change_s_caps_offered(cx: &mut TestAppContext) {
    let fake = answering();
    let opened = open(cx, Some(&fake), true);
    let window = opened.window;
    fake.hold_answers();
    choose(cx, window, RUN_CAP_DEFAULT_ID, Some(10));
    // A read during the change, as in the test above.
    let reads = count(&fake, &OpCommand::Caps);
    dispatch(
        cx,
        &opened,
        Action::feature(OperationsAction::FollowUpsStale),
    );
    cx.executor().advance_clock(REREAD_GAP);
    frame(cx, window);
    assert_eq!(count(&fake, &OpCommand::Caps), reads + 1);
    // The daemon answers the read first, with the caps from before the
    // change: the read's three commands, the last ones sent, answer alone.
    fake.answer_operations(Ok(Vec::new()));
    fake.answer_follow_ups(Ok(Vec::new()));
    fake.answer_caps(Ok(caps(Some(2000), Some(5))));
    fake.answer_caps(Ok(caps(Some(2000), Some(10))));
    let read_state = |cx: &mut TestAppContext| {
        opened.plugins.read_with(cx, |plugins, _| {
            let operations = plugins.operations();
            (operations.reading(), operations.reread_wanted())
        })
    };
    assert_eq!(read_state(cx), (true, false), "the read is out");
    for _ in 0..3 {
        fake.release_last();
    }
    frame(cx, window);
    assert_eq!(
        read_state(cx),
        (false, false),
        "the read's answer has not landed alone"
    );
    assert_eq!(
        text(cx, window, RUN_CAP_DEFAULT_ID).as_deref(),
        Some("5"),
        "the read's caps are not shown"
    );
    // Off only because the change is still out.
    assert_eq!(
        disabled(cx, window, RUN_CAP_DEFAULT_ID),
        Some(true),
        "a change is offered while one is out"
    );
    // Then the change's: the caps it set are shown and offered, and nothing
    // is read again, as no read was out when it answered.
    fake.release();
    frame(cx, window);
    assert_eq!(text(cx, window, RUN_CAP_DEFAULT_ID).as_deref(), Some("10"));
    assert_eq!(disabled(cx, window, RUN_CAP_DEFAULT_ID), Some(false));
    cx.executor().advance_clock(REREAD_GAP);
    frame(cx, window);
    assert_eq!(
        count(&fake, &OpCommand::Caps),
        reads + 1,
        "the caps were read again after a read that came before the change's answer"
    );
}
