//! Headless checks of Settings -> Agent defaults' Program menu and its Agent
//! programs group: the default program and what the menu offers, each
//! program's block with its status line, Install… with its question and its
//! answer, or where to install it by hand, agy's lines, its Model and Effort
//! menus and a held program's line with Try again, git's line, and Check
//! again. Commands go to `FakeIntents`, `FakePrograms` and `FakeSignIns`, so
//! no daemon runs and nothing is installed, and the shell's clock is fixed.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use common::intents::{fixed_clock, intent, model_with, FakeIntents, IntentCall};
use common::programs::{
    git_missing, held, limits_with_window, probing, program_entry, status_of, FakePrograms,
    ProgramCall,
};
use common::sign_ins::{agy_row, FakeSignIns, SignInCall, SignInReply};
use common::steps::{click, disabled, frame, label_of, with_window};
use common::ui::open_shell_options;
use gpui_kit::base::Root;
use gpui_kit::component::WindowExt as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ElementId, Entity, Pixels, Role, TestAppContext, WindowHandle};
use smithagents_app::app_state::AppStateStore;
use smithagents_app::model::Action;
use smithagents_app::programs_vm::{
    AGY_DEFAULT_NOTE, AGY_MODEL_NOTE, AGY_OWN_FOLDER_TEXT, CHECKING_LABEL, CHECK_AGAIN_LABEL,
    INSTALLING_LABEL, INSTALL_LABEL, PROGRAM_HELP,
};
use smithagents_app::shell::ShellOptions;
use smithagents_app::shell_state::ShellState;
use smithagents_app::sign_ins_vm::AGY_FAQ_TEXT;
use smithagents_app::view_models::DAEMON_SILENT_TEXT;
use smithagents_app::views::settings::{
    effort_item_id, model_item_id, program_item_id, program_part_id, ProgramPart,
    AGENT_PROGRAMS_GROUP_ID, AGY_DEFAULT_NOTE_ID, INSTALL_CANCEL_ID, INSTALL_CONFIRM_ID,
    INSTALL_QUESTION_ID, PROGRAMS_CHECK_ERROR_ID, PROGRAMS_CHECK_ID, PROGRAMS_GIT_ID,
    PROGRAM_HELP_ID, PROGRAM_MENU_ID,
};
use smithagents_client::LONG_OP_TOTAL_TIMEOUT;
use smithagents_core::agent::{AgentProgram, Effort};
use smithagents_core::intent::{AgentDefaults, IntentState, Phase};
use smithagents_core::limits::LimitsStatus;
use smithagents_core::plugin::{InstallAnswer, InstallItem, InstallPlan, PluginStatus};
use smithagents_core::program::{HoldReason, ProgramState, ProgramStatus, ProgramsStatus};
use smithagents_core::sign_ins::SignInsOverview;

/// The design's moment: Saturday 2026-11-28, on a machine five hours behind
/// UTC (`agent_defaults.rs`' own).
const NOW: &str = "2026-11-28T10:04:05-05:00";

/// The height every Settings test window gives the Program menu and the Agent programs group beyond what it gave
/// before. A group taller than this pushes a control out of some window: grow this and every Settings test window
/// by the same height.
const AGENT_PROGRAMS_ROOM: f32 = 1600.;
/// The tallest window `agent_defaults.rs` opens, and this group's room.
const WINDOW_HEIGHT: f32 = 5350. + AGENT_PROGRAMS_ROOM;

/// The shell [`open`] opened, and the fakes its commands go to.
struct Opened {
    window: WindowHandle<Root>,
    state: Entity<ShellState>,
    intents: Rc<FakeIntents>,
    programs: Rc<FakePrograms>,
    sign_ins: Rc<FakeSignIns>,
    _home: tempfile::TempDir,
}

/// Opens the shell, connected, its clock at [`NOW`], with `defaults` loaded,
/// `status` and `overview` loaded when given, and the Settings pane on
/// screen; its intent, program and sign-in commands go to fakes.
fn open(
    cx: &mut TestAppContext,
    defaults: AgentDefaults,
    status: Option<ProgramsStatus>,
    overview: Option<SignInsOverview>,
) -> Opened {
    open_on(cx, Some(defaults), status, overview, None, None)
}

/// [`open`] with `limits` loaded too, and no sign-ins overview.
fn open_with_limits(
    cx: &mut TestAppContext,
    defaults: AgentDefaults,
    status: Option<ProgramsStatus>,
    limits: LimitsStatus,
) -> Opened {
    open_on(cx, Some(defaults), status, None, Some(limits), None)
}

/// [`open`] with the stored defaults and no sign-ins overview, a command
/// unanswered for `timeout` timing out.
fn open_timed(
    cx: &mut TestAppContext,
    timeout: Duration,
    status: Option<ProgramsStatus>,
) -> Opened {
    open_on(
        cx,
        Some(AgentDefaults::default()),
        status,
        None,
        None,
        Some(timeout),
    )
}

/// [`open`], the agent defaults loaded only when given, `limits` loaded too
/// when given, and the shell's command timeout `timeout` when given.
fn open_on(
    cx: &mut TestAppContext,
    defaults: Option<AgentDefaults>,
    status: Option<ProgramsStatus>,
    overview: Option<SignInsOverview>,
    limits: Option<LimitsStatus>,
    timeout: Option<Duration>,
) -> Opened {
    let intents = Rc::new(FakeIntents::default());
    let programs = Rc::new(FakePrograms::default());
    let sign_ins = Rc::new(FakeSignIns::default());
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch home: {e}"));
    let mut model = model_with(vec![], vec![], vec![]);
    if let Some(defaults) = defaults {
        model.apply(Action::AgentDefaultsLoaded(defaults));
    }
    if let Some(status) = status {
        model.apply(Action::ProgramsLoaded(status));
    }
    if let Some(overview) = overview {
        model.apply(Action::SignInsLoaded(overview));
    }
    if let Some(limits) = limits {
        model.apply(Action::LimitsLoaded(limits));
    }
    let (window, shell) = open_shell_options(
        cx,
        ShellOptions {
            model,
            intent_commands: Some(intents.clone()),
            program_commands: Some(programs.clone()),
            sign_in_commands: Some(sign_ins.clone()),
            app_state: Some(AppStateStore::new(home.path())),
            clock: Some(fixed_clock(NOW)),
            command_timeout: timeout,
            ..Default::default()
        },
        (1200., WINDOW_HEIGHT),
    );
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    frame(cx, window);
    Opened {
        window,
        state,
        intents,
        programs,
        sign_ins,
        _home: home,
    }
}

fn is_shown(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| window.try_find(id).is_some())
}

/// Applies `action` to the shell's model, then draws a frame.
fn dispatch(cx: &mut TestAppContext, opened: &Opened, action: Action) {
    opened
        .state
        .update(cx, |state, cx| state.dispatch(action, cx));
    frame(cx, opened.window);
}

/// The open menu's entry `id`: its accessible label, and whether its menu item is checked. The Kit's menu item
/// does not tell assistive technology that it is disabled: a disabled one is known by a click that leaves the menu
/// open ([`menu_open`]), as an item that can be chosen closes it.
fn menu_entry(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Option<(String, bool)> {
    let id = id.into();
    with_window(cx, window, |window, _| {
        let menu = window.within("popup-menu");
        let entry = menu.try_find(id)?;
        let item = menu
            .find_all_by_role(Role::MenuItem)
            .into_iter()
            .find(|item| entry.path().starts_with(item.path()))?;
        Some((
            entry.label().unwrap_or_default().to_owned(),
            item.checked() == Some(true),
        ))
    })
}

/// Whether a menu is open.
fn menu_open(cx: &mut TestAppContext, window: WindowHandle<Root>) -> bool {
    is_shown(cx, window, "popup-menu")
}

fn three_programs() -> ProgramsStatus {
    status_of(vec![
        program_entry(AgentProgram::ClaudeCode, ProgramState::Ok),
        program_entry(AgentProgram::Agy, ProgramState::Missing),
        program_entry(AgentProgram::Codex, ProgramState::Unsupported),
    ])
}

/// An overview with agy's agents row on the machine's own sign-in and no API key.
fn agy_overview() -> SignInsOverview {
    SignInsOverview {
        interval_mins: Some(15),
        sign_ins: vec![agy_row(&[])],
    }
}

/// The group at its tallest so far: agy the default (its note), Claude Code and agy missing (Install… and its
/// note each), each with its Model menu, Claude Code's Effort menu and agy's note under its Model, Claude Code
/// gone while held for failing runs (its line and Try again), Codex, git missing, an install's `Installed:` line
/// and a refused press's line.
fn tallest() -> ProgramsStatus {
    let mut status = status_of(vec![
        held(
            program_entry(AgentProgram::ClaudeCode, ProgramState::Missing),
            HoldReason::Failing,
            Some(utc("2026-11-28T19:40:00Z")),
        ),
        program_entry(AgentProgram::Agy, ProgramState::Missing),
        program_entry(AgentProgram::Codex, ProgramState::Unsupported),
    ]);
    status.git = git_missing();
    status
}

/// Claude Code and agy, each `ok`.
fn ready_programs() -> ProgramsStatus {
    status_of(vec![
        program_entry(AgentProgram::ClaudeCode, ProgramState::Ok),
        program_entry(AgentProgram::Agy, ProgramState::Ok),
    ])
}

/// What the daemon answers it would install of agy: mise first, then agy.
fn agy_plan() -> InstallPlan {
    InstallPlan {
        will_install: vec![
            InstallItem::mise("2026.11.9", "~/.local/bin/mise"),
            InstallItem::command("agy", "agy"),
        ],
    }
}

/// A plugin's status of `id` as the install route answers it: a built-in
/// command plugin, ready (as the client's tests of the route build theirs).
fn plugin_status(id: &str) -> PluginStatus {
    serde_json::from_value(serde_json::json!({
        "id": id, "name": id, "version": "1.0.0", "host": "command", "builtin": true,
        "enabled": true, "state": {"kind": "ready"}, "hosts": [], "secrets": [],
        "settings": [], "resources": []
    }))
    .unwrap_or_else(|e| panic!("a plugin's status: {e}"))
}

/// The install's answer: agy's plugin, and all of [`agy_plan`] installed.
fn agy_installed() -> InstallAnswer {
    InstallAnswer {
        plugin: plugin_status("agy"),
        installed: agy_plan().will_install,
    }
}

/// [`three_programs`] once agy is installed: agy `ok`.
fn agy_ready() -> ProgramsStatus {
    let mut status = three_programs();
    status.programs[1] = program_entry(AgentProgram::Agy, ProgramState::Ok);
    status
}

/// Presses agy's Install…, which the daemon answers with [`agy_plan`], then
/// the question's Install.
fn install_agy(cx: &mut TestAppContext, opened: &Opened) {
    opened.programs.queue_plan(Ok(agy_plan()));
    click(
        cx,
        opened.window,
        program_part_id(AgentProgram::Agy, ProgramPart::Install),
    );
    click(cx, opened.window, INSTALL_CONFIRM_ID);
}

/// agy's `Installed:` line, or the line of its install's failure.
fn agy_install_result(cx: &mut TestAppContext, opened: &Opened) -> Option<String> {
    label_of(
        cx,
        opened.window,
        program_part_id(AgentProgram::Agy, ProgramPart::InstallResult),
    )
}

/// `text` (RFC 3339) as a time.
fn utc(text: &str) -> DateTime<Utc> {
    text.parse()
        .unwrap_or_else(|e| panic!("{text} is not a time: {e}"))
}

/// The daemon stores `defaults`: the change in flight is answered, and the
/// stored record reaches the model through the link.
fn store(cx: &mut TestAppContext, opened: &Opened, defaults: AgentDefaults) {
    opened
        .intents
        .answer(Ok(intent("x", IntentState::Draft, Phase::Review)));
    dispatch(cx, opened, Action::AgentDefaultsLoaded(defaults));
}

fn set_defaults(opened: &Opened) -> Vec<AgentDefaults> {
    opened
        .intents
        .calls
        .borrow()
        .iter()
        .filter_map(|call| match call {
            IntentCall::SetDefaults(defaults) => Some(defaults.clone()),
            _ => None,
        })
        .collect()
}

#[gpui_kit::test]
fn the_group_fits_its_room(cx: &mut TestAppContext) {
    let agy_default = AgentDefaults {
        program: AgentProgram::Agy,
        ..AgentDefaults::default()
    };
    let opened = open(cx, agy_default, Some(tallest()), Some(agy_overview()));
    let window = opened.window;
    opened.programs.queue_install(Ok(agy_installed()));
    install_agy(cx, &opened);
    opened.programs.queue(Err(FakeIntents::api_error(
        409,
        "check_running",
        "A check is running.",
    )));
    click(cx, window, PROGRAMS_CHECK_ID);
    // Only the last press's failure is kept: Try again's takes the check's place.
    opened
        .sign_ins
        .queue(SignInReply::Failed(FakeIntents::api_error(
            409,
            "not_held",
            "Claude Code is not held.",
        )));
    let claude = |part| program_part_id(AgentProgram::ClaudeCode, part);
    click(cx, window, claude(ProgramPart::TryAgain));
    assert!(is_shown(cx, window, claude(ProgramPart::TryAgainError)));
    assert!(
        agy_install_result(cx, &opened).is_some_and(|line| line.starts_with("Installed: ")),
        "a later press keeps the install's line"
    );
    let height = with_window(cx, window, |window, _| {
        window.find(AGENT_PROGRAMS_GROUP_ID).bounds().size.height
    });
    assert!(
        height <= Pixels::from(AGENT_PROGRAMS_ROOM),
        "the group is {height:?}: grow AGENT_PROGRAMS_ROOM and every window by it"
    );
}

#[gpui_kit::test]
fn the_program_menu_sets_the_default_and_says_what_it_does(cx: &mut TestAppContext) {
    let mut status = three_programs();
    status.programs[1] = program_entry(AgentProgram::Agy, ProgramState::Ok);
    let stored = AgentDefaults {
        queue_limit: Some(3),
        ..AgentDefaults::default()
    };
    let opened = open(cx, stored.clone(), Some(status), None);
    let window = opened.window;
    assert_eq!(
        label_of(cx, window, PROGRAM_MENU_ID).as_deref(),
        Some("Claude Code")
    );
    assert_eq!(
        label_of(cx, window, PROGRAM_HELP_ID).as_deref(),
        Some(PROGRAM_HELP)
    );
    click(cx, window, PROGRAM_MENU_ID);
    assert_eq!(
        menu_entry(cx, window, program_item_id(AgentProgram::ClaudeCode)),
        Some(("Claude Code".into(), true))
    );
    assert_eq!(
        menu_entry(cx, window, program_item_id(AgentProgram::Agy)),
        Some(("agy".into(), false))
    );
    click(cx, window, program_item_id(AgentProgram::Agy));
    assert!(!menu_open(cx, window), "a choice closes the menu");
    assert_eq!(
        set_defaults(&opened),
        [AgentDefaults {
            program: AgentProgram::Agy,
            ..stored
        }]
    );
}

#[gpui_kit::test]
fn codex_is_shown_disabled_in_the_program_menu(cx: &mut TestAppContext) {
    let opened = open(cx, AgentDefaults::default(), Some(three_programs()), None);
    let window = opened.window;
    click(cx, window, PROGRAM_MENU_ID);
    assert_eq!(
        menu_entry(cx, window, program_item_id(AgentProgram::Codex)),
        Some(("Codex, This daemon cannot run Codex yet.".into(), false))
    );
    assert_eq!(
        menu_entry(cx, window, program_item_id(AgentProgram::Agy)),
        Some(("agy, Not installed on this computer.".into(), false))
    );
    click(cx, window, program_item_id(AgentProgram::Codex));
    assert!(menu_open(cx, window), "Codex's item is disabled");
    click(cx, window, program_item_id(AgentProgram::Agy));
    assert!(menu_open(cx, window), "a missing agy's item is disabled");
    assert!(set_defaults(&opened).is_empty());
}

#[gpui_kit::test]
fn no_status_no_program_choice(cx: &mut TestAppContext) {
    let opened = open(cx, AgentDefaults::default(), None, None);
    assert!(disabled(cx, opened.window, PROGRAM_MENU_ID));
    assert!(!is_shown(
        cx,
        opened.window,
        program_part_id(AgentProgram::ClaudeCode, ProgramPart::Block)
    ));
}

#[gpui_kit::test]
fn agy_as_the_default_says_intents_are_not_polished(cx: &mut TestAppContext) {
    let agy_default = AgentDefaults {
        program: AgentProgram::Agy,
        ..AgentDefaults::default()
    };
    let opened = open(cx, agy_default, Some(three_programs()), None);
    assert_eq!(
        label_of(cx, opened.window, AGY_DEFAULT_NOTE_ID).as_deref(),
        Some(AGY_DEFAULT_NOTE)
    );
    dispatch(
        cx,
        &opened,
        Action::AgentDefaultsLoaded(AgentDefaults::default()),
    );
    assert!(!is_shown(cx, opened.window, AGY_DEFAULT_NOTE_ID));
}

#[gpui_kit::test]
fn each_program_has_its_block_and_line(cx: &mut TestAppContext) {
    let opened = open(
        cx,
        AgentDefaults::default(),
        Some(three_programs()),
        Some(agy_overview()),
    );
    let window = opened.window;
    let status = |cx: &mut TestAppContext, program| {
        label_of(cx, window, program_part_id(program, ProgramPart::Status))
    };
    assert_eq!(
        status(cx, AgentProgram::ClaudeCode).as_deref(),
        Some("Version 2.1.331 · /path/to/claude")
    );
    assert_eq!(
        status(cx, AgentProgram::Agy).as_deref(),
        Some("Not installed on this computer.")
    );
    assert_eq!(
        status(cx, AgentProgram::Codex).as_deref(),
        Some("This daemon cannot run Codex yet.")
    );
    let agy_line = |cx: &mut TestAppContext, n| {
        label_of(
            cx,
            window,
            program_part_id(AgentProgram::Agy, ProgramPart::AgyLine(n)),
        )
    };
    assert_eq!(agy_line(cx, 0).as_deref(), Some(AGY_FAQ_TEXT));
    assert!(agy_line(cx, 1).is_some_and(|t| t.contains("any runtime you add here later")));
    assert_eq!(agy_line(cx, 2).as_deref(), Some(AGY_OWN_FOLDER_TEXT));
    assert_eq!(
        label_of(cx, window, PROGRAMS_GIT_ID).as_deref(),
        Some("git 2.47.1 · /path/to/git")
    );
}

#[gpui_kit::test]
fn check_again_checks_once(cx: &mut TestAppContext) {
    let opened = open(cx, AgentDefaults::default(), Some(three_programs()), None);
    let window = opened.window;
    click(cx, window, PROGRAMS_CHECK_ID);
    assert_eq!(
        label_of(cx, window, PROGRAMS_CHECK_ID).as_deref(),
        Some(CHECKING_LABEL)
    );
    assert!(disabled(cx, window, PROGRAMS_CHECK_ID));
    click(cx, window, PROGRAMS_CHECK_ID);
    assert_eq!(*opened.programs.calls.borrow(), [ProgramCall::Check]);
}

#[gpui_kit::test]
fn a_refused_check_says_so_until_the_status_changes(cx: &mut TestAppContext) {
    let opened = open(cx, AgentDefaults::default(), Some(three_programs()), None);
    let window = opened.window;
    opened.programs.queue(Err(FakeIntents::api_error(
        409,
        "check_running",
        "A check is running.",
    )));
    click(cx, window, PROGRAMS_CHECK_ID);
    assert_eq!(
        label_of(cx, window, PROGRAMS_CHECK_ERROR_ID).as_deref(),
        Some("A check is running.")
    );
    assert_eq!(
        label_of(cx, window, PROGRAMS_CHECK_ID).as_deref(),
        Some(CHECK_AGAIN_LABEL)
    );
    let mut changed = three_programs();
    changed.programs[1] = program_entry(AgentProgram::Agy, ProgramState::Ok);
    dispatch(cx, &opened, Action::ProgramsLoaded(changed));
    assert!(
        !is_shown(cx, window, PROGRAMS_CHECK_ERROR_ID),
        "a new status drops it"
    );
}

#[gpui_kit::test]
fn a_refusal_that_begins_with_agy_keeps_it_lower_case(cx: &mut TestAppContext) {
    let opened = open(cx, AgentDefaults::default(), Some(three_programs()), None);
    let window = opened.window;
    opened.programs.queue(Err(FakeIntents::api_error(
        503,
        "check_unfinished",
        "agy did not answer its check in time.",
    )));
    click(cx, window, PROGRAMS_CHECK_ID);
    assert_eq!(
        label_of(cx, window, PROGRAMS_CHECK_ERROR_ID).as_deref(),
        Some("agy did not answer its check in time.")
    );
}

#[gpui_kit::test]
fn model_and_effort_wait_for_the_agent_defaults(cx: &mut TestAppContext) {
    // The defaults' read has not answered: the programs status is known, the stored record is not.
    let opened = open_on(cx, None, Some(ready_programs()), None, None, None);
    let window = opened.window;
    let part = |part| program_part_id(AgentProgram::ClaudeCode, part);
    assert!(is_shown(cx, window, part(ProgramPart::Model)));
    assert!(disabled(cx, window, part(ProgramPart::Model)));
    assert!(disabled(cx, window, part(ProgramPart::Effort)));
    assert!(disabled(
        cx,
        window,
        program_part_id(AgentProgram::Agy, ProgramPart::Model)
    ));
    dispatch(
        cx,
        &opened,
        Action::AgentDefaultsLoaded(AgentDefaults::default()),
    );
    assert!(!disabled(cx, window, part(ProgramPart::Model)));
    assert!(!disabled(cx, window, part(ProgramPart::Effort)));
}

#[gpui_kit::test]
fn a_model_chosen_is_saved_for_its_program_alone_and_the_first_item_clears_it(
    cx: &mut TestAppContext,
) {
    let mut stored = AgentDefaults::default();
    stored.programs.agy.model = Some("gemini-4-carbon-high".into());
    let opened = open(cx, stored.clone(), Some(ready_programs()), None);
    let window = opened.window;
    let part = |part| program_part_id(AgentProgram::ClaudeCode, part);
    assert_eq!(
        label_of(cx, window, part(ProgramPart::Model)).as_deref(),
        Some("Default")
    );
    click(cx, window, part(ProgramPart::Model));
    let labels: Vec<String> = (0..6)
        .filter_map(|ix| {
            menu_entry(cx, window, model_item_id(AgentProgram::ClaudeCode, ix)).map(|entry| entry.0)
        })
        .collect();
    assert_eq!(
        labels,
        [
            "Default",
            "Claude Opus",
            "Claude Sonnet",
            "Claude Haiku",
            "Claude Opus · 1M context",
            "Claude Sonnet · 1M context"
        ]
    );
    click(cx, window, model_item_id(AgentProgram::ClaudeCode, 2));
    let mut want = stored.clone();
    want.programs.claude_code.model = Some("sonnet".into());
    assert_eq!(set_defaults(&opened), [want.clone()]);
    store(cx, &opened, want);
    assert_eq!(
        label_of(cx, window, part(ProgramPart::Model)).as_deref(),
        Some("Claude Sonnet")
    );

    // A refusal shows under its own menu.
    opened.intents.queue(Err(FakeIntents::api_error(
        400,
        "invalid_model",
        "That model is not one this runtime knows.",
    )));
    click(cx, window, part(ProgramPart::Model));
    click(cx, window, model_item_id(AgentProgram::ClaudeCode, 3));
    assert_eq!(
        label_of(cx, window, part(ProgramPart::ModelError)).as_deref(),
        Some("That model is not one this runtime knows.")
    );
    assert!(!is_shown(
        cx,
        window,
        program_part_id(AgentProgram::Agy, ProgramPart::ModelError)
    ));

    // The first item clears it.
    click(cx, window, part(ProgramPart::Model));
    click(cx, window, model_item_id(AgentProgram::ClaudeCode, 0));
    assert_eq!(
        set_defaults(&opened)
            .last()
            .map(|defaults| defaults.programs.claude_code.model.clone()),
        Some(None)
    );
    assert_eq!(
        set_defaults(&opened)
            .last()
            .and_then(|defaults| defaults.programs.agy.model.clone())
            .as_deref(),
        Some("gemini-4-carbon-high"),
        "agy's is kept"
    );
}

#[gpui_kit::test]
fn agys_model_menu_names_its_default_and_it_has_a_note_and_no_effort(cx: &mut TestAppContext) {
    let opened = open(cx, AgentDefaults::default(), Some(ready_programs()), None);
    let window = opened.window;
    let part = |part| program_part_id(AgentProgram::Agy, part);
    assert_eq!(
        label_of(cx, window, part(ProgramPart::Model)).as_deref(),
        Some("Default (Gemini 4 Carbon (Medium))")
    );
    assert_eq!(
        label_of(cx, window, part(ProgramPart::ModelNote)).as_deref(),
        Some(AGY_MODEL_NOTE)
    );
    assert!(!is_shown(cx, window, part(ProgramPart::Effort)));
    click(cx, window, part(ProgramPart::Model));
    assert_eq!(
        menu_entry(cx, window, model_item_id(AgentProgram::Agy, 2)),
        Some(("Gemini 4 Carbon (High)".into(), false))
    );
}

#[gpui_kit::test]
fn an_effort_chosen_is_saved_and_the_default_clears_it(cx: &mut TestAppContext) {
    let opened = open(cx, AgentDefaults::default(), Some(ready_programs()), None);
    let window = opened.window;
    let effort = program_part_id(AgentProgram::ClaudeCode, ProgramPart::Effort);
    click(cx, window, effort.clone());
    let labels: Vec<String> = std::iter::once(None)
        .chain(Effort::ALL.map(Some))
        .filter_map(|level| {
            menu_entry(cx, window, effort_item_id(AgentProgram::ClaudeCode, level))
                .map(|entry| entry.0)
        })
        .collect();
    assert_eq!(
        labels,
        [
            "Default thinking",
            "Low thinking",
            "Medium thinking",
            "High thinking",
            "Extra high thinking",
            "Max thinking"
        ]
    );
    click(
        cx,
        window,
        effort_item_id(AgentProgram::ClaudeCode, Some(Effort::Xhigh)),
    );
    let mut want = AgentDefaults::default();
    want.programs.claude_code.effort = Some(Effort::Xhigh);
    assert_eq!(set_defaults(&opened), [want.clone()]);
    store(cx, &opened, want);
    assert_eq!(
        label_of(cx, window, effort.clone()).as_deref(),
        Some("Extra high thinking")
    );
    click(cx, window, effort);
    click(cx, window, effort_item_id(AgentProgram::ClaudeCode, None));
    assert_eq!(
        set_defaults(&opened)
            .last()
            .map(|defaults| defaults.programs.claude_code.effort),
        Some(None)
    );
}

#[gpui_kit::test]
fn a_held_program_says_until_when_and_try_again_lifts_it(cx: &mut TestAppContext) {
    // The shell's clock is agent_defaults.rs' `NOW` (10:04 AM, five hours west of UTC).
    let mut status = ready_programs();
    status.programs[0] = held(
        status.programs[0].clone(),
        HoldReason::Limit,
        Some(utc("2026-11-28T17:40:00Z")),
    );
    let its_window = limits_with_window(
        AgentProgram::ClaudeCode,
        "five_hour",
        Some("2026-11-28T17:40:00Z"),
    );
    let opened = open_with_limits(
        cx,
        AgentDefaults::default(),
        Some(status.clone()),
        its_window,
    );
    let window = opened.window;
    let part = |part| program_part_id(AgentProgram::ClaudeCode, part);
    assert_eq!(
        label_of(cx, window, part(ProgramPart::Held)).as_deref(),
        Some("Claude Code is held: its usage limit is reached, until it resets at 12:40 PM.")
    );
    let mut trying = status;
    trying.programs[0] = probing(trying.programs[0].clone());
    opened
        .sign_ins
        .queue(SignInReply::Programs(Box::new(trying.clone())));
    click(cx, window, part(ProgramPart::TryAgain));
    assert_eq!(
        *opened.sign_ins.calls.borrow(),
        [SignInCall::TryAgain(AgentProgram::ClaudeCode)]
    );
    // The link sends the answered status; the fake leaves that to the test.
    dispatch(cx, &opened, Action::ProgramsLoaded(trying));
    assert_eq!(
        label_of(cx, window, part(ProgramPart::Held)).as_deref(),
        Some("Claude Code is being tried again with one intent.")
    );
    assert!(!is_shown(cx, window, part(ProgramPart::TryAgain)));
}

#[gpui_kit::test]
fn a_failing_hold_has_try_again_and_a_gone_one_has_not(cx: &mut TestAppContext) {
    let mut status = ready_programs();
    status.programs[1] = held(
        status.programs[1].clone(),
        HoldReason::Failing,
        Some(utc("2026-11-28T19:40:00Z")),
    );
    status.programs[0] = held(status.programs[0].clone(), HoldReason::Gone, None);
    let opened = open(cx, AgentDefaults::default(), Some(status), None);
    let window = opened.window;
    assert_eq!(
        label_of(
            cx,
            window,
            program_part_id(AgentProgram::ClaudeCode, ProgramPart::Held)
        )
        .as_deref(),
        Some("Claude Code's agents wait until its sign-in is fixed.")
    );
    assert!(!is_shown(
        cx,
        window,
        program_part_id(AgentProgram::ClaudeCode, ProgramPart::TryAgain)
    ));
    let agy = |part| program_part_id(AgentProgram::Agy, part);
    assert!(is_shown(cx, window, agy(ProgramPart::TryAgain)));
    opened
        .sign_ins
        .queue(SignInReply::Failed(FakeIntents::api_error(
            409,
            "not_held",
            "agy is not held.",
        )));
    click(cx, window, agy(ProgramPart::TryAgain));
    assert_eq!(
        label_of(cx, window, agy(ProgramPart::TryAgainError)).as_deref(),
        Some("agy is not held.")
    );
}

#[gpui_kit::test]
fn install_asks_with_what_the_daemon_will_install_then_installs(cx: &mut TestAppContext) {
    let opened = open(cx, AgentDefaults::default(), Some(three_programs()), None);
    let window = opened.window;
    let part = |part| program_part_id(AgentProgram::Agy, part);
    assert_eq!(
        label_of(cx, window, part(ProgramPart::InstallNote)).as_deref(),
        Some("Installs agy on this runtime with mise, and mise itself (in ~/.local/bin) when it is not there.")
    );
    opened.programs.queue_plan(Ok(agy_plan()));
    click(cx, window, part(ProgramPart::Install));
    with_window(cx, window, |window, cx| {
        assert!(window.has_active_dialog(cx), "a question first");
        assert_eq!(
            window.find(INSTALL_QUESTION_ID).value(),
            Some("Install on this runtime, with mise: mise 2026.11.9 (in ~/.local/bin), agy (agy)? It can take a few minutes.")
        );
        assert_eq!(
            window.find(INSTALL_CANCEL_ID).focused(),
            Some(true),
            "Cancel is the default"
        );
    });
    assert_eq!(
        *opened.programs.calls.borrow(),
        [ProgramCall::InstallPlan],
        "nothing installed before the answer"
    );
    click(cx, window, INSTALL_CONFIRM_ID);
    assert_eq!(
        label_of(cx, window, part(ProgramPart::Install)).as_deref(),
        Some(INSTALLING_LABEL)
    );
    assert_eq!(
        *opened.programs.calls.borrow(),
        [ProgramCall::InstallPlan, ProgramCall::Install]
    );
    assert_eq!(
        opened.programs.installs(),
        [
            ("agy".to_owned(), "agy".to_owned()),
            ("agy".to_owned(), "agy".to_owned())
        ]
    );
}

#[gpui_kit::test]
fn an_answered_install_says_what_it_installed(cx: &mut TestAppContext) {
    let opened = open(cx, AgentDefaults::default(), Some(three_programs()), None);
    opened.programs.queue_install(Ok(agy_installed()));
    install_agy(cx, &opened);
    assert_eq!(
        agy_install_result(cx, &opened).as_deref(),
        Some("Installed: mise 2026.11.9, agy.")
    );
    assert_eq!(
        label_of(
            cx,
            opened.window,
            program_part_id(AgentProgram::Agy, ProgramPart::Install)
        )
        .as_deref(),
        Some(INSTALL_LABEL)
    );
}

#[gpui_kit::test]
fn an_older_daemons_answer_shows_no_installed_line(cx: &mut TestAppContext) {
    let opened = open(cx, AgentDefaults::default(), Some(three_programs()), None);
    opened.programs.queue_install(Ok(InstallAnswer {
        plugin: plugin_status("agy"),
        installed: vec![],
    }));
    install_agy(cx, &opened);
    assert_eq!(
        *opened.programs.calls.borrow(),
        [ProgramCall::InstallPlan, ProgramCall::Install]
    );
    assert!(!is_shown(
        cx,
        opened.window,
        program_part_id(AgentProgram::Agy, ProgramPart::InstallResult)
    ));
}

#[gpui_kit::test]
fn cancel_and_enter_install_nothing(cx: &mut TestAppContext) {
    let opened = open(cx, AgentDefaults::default(), Some(three_programs()), None);
    let window = opened.window;
    for close in ["enter", "cancel"] {
        opened.programs.queue_plan(Ok(agy_plan()));
        click(
            cx,
            window,
            program_part_id(AgentProgram::Agy, ProgramPart::Install),
        );
        if close == "enter" {
            with_window(cx, window, |window, cx| window.press("enter", cx));
            frame(cx, window);
        } else {
            click(cx, window, INSTALL_CANCEL_ID);
        }
        with_window(cx, window, |window, cx| {
            assert!(!window.has_active_dialog(cx), "{close} dismisses")
        });
    }
    assert_eq!(
        *opened.programs.calls.borrow(),
        [ProgramCall::InstallPlan, ProgramCall::InstallPlan]
    );
}

#[gpui_kit::test]
fn a_refused_question_asks_nothing(cx: &mut TestAppContext) {
    let opened = open(cx, AgentDefaults::default(), Some(three_programs()), None);
    let window = opened.window;
    opened.programs.queue_plan(Err(FakeIntents::api_error(
        409,
        "install_running",
        "An install is running on this runtime.",
    )));
    click(
        cx,
        window,
        program_part_id(AgentProgram::Agy, ProgramPart::Install),
    );
    with_window(cx, window, |window, cx| {
        assert!(!window.has_active_dialog(cx))
    });
    assert_eq!(
        agy_install_result(cx, &opened).as_deref(),
        Some("An install is running on this runtime.")
    );
    assert_eq!(*opened.programs.calls.borrow(), [ProgramCall::InstallPlan]);
}

#[gpui_kit::test]
fn a_refused_install_that_begins_with_mise_keeps_it_lower_case(cx: &mut TestAppContext) {
    let opened = open(cx, AgentDefaults::default(), Some(three_programs()), None);
    // The daemon's sentence when mise ends with an exit status.
    opened.programs.queue_install(Err(FakeIntents::api_error(
        502,
        "install_failed",
        "mise failed with exit status 1",
    )));
    install_agy(cx, &opened);
    assert_eq!(
        agy_install_result(cx, &opened).as_deref(),
        Some("mise failed with exit status 1")
    );
}

#[gpui_kit::test]
fn an_install_not_answered_in_time_says_so_and_sends_nothing_more(cx: &mut TestAppContext) {
    // The shell's command timeout is 50 ms (`ShellOptions::command_timeout`); the install is never answered.
    let opened = open_timed(cx, Duration::from_millis(50), Some(three_programs()));
    let window = opened.window;
    let part = |part| program_part_id(AgentProgram::Agy, part);
    install_agy(cx, &opened);
    cx.executor().advance_clock(Duration::from_secs(5));
    frame(cx, window);
    assert_eq!(
        label_of(cx, window, part(ProgramPart::Install)).as_deref(),
        Some(INSTALLING_LABEL),
        "it waits longer than a command"
    );
    assert!(disabled(cx, window, PROGRAMS_CHECK_ID));
    assert!(disabled(cx, window, part(ProgramPart::Install)));
    click(cx, window, PROGRAMS_CHECK_ID);
    click(cx, window, part(ProgramPart::Install));
    assert_eq!(
        *opened.programs.calls.borrow(),
        [ProgramCall::InstallPlan, ProgramCall::Install]
    );
    cx.executor().advance_clock(LONG_OP_TOTAL_TIMEOUT);
    frame(cx, window);
    assert_eq!(
        label_of(cx, window, part(ProgramPart::InstallResult)).as_deref(),
        Some(DAEMON_SILENT_TEXT)
    );
    assert_eq!(
        label_of(cx, window, part(ProgramPart::Install)).as_deref(),
        Some(INSTALL_LABEL)
    );
}

#[gpui_kit::test]
fn a_held_programs_try_again_waits_for_an_install(cx: &mut TestAppContext) {
    let mut status = three_programs();
    status.programs[0] = held(
        status.programs[0].clone(),
        HoldReason::Failing,
        Some(utc("2026-11-28T19:40:00Z")),
    );
    let opened = open(cx, AgentDefaults::default(), Some(status), None);
    let window = opened.window;
    install_agy(cx, &opened);
    let try_again = program_part_id(AgentProgram::ClaudeCode, ProgramPart::TryAgain);
    assert!(disabled(cx, window, try_again.clone()));
    click(cx, window, try_again);
    assert!(opened.sign_ins.calls.borrow().is_empty());
}

#[gpui_kit::test]
fn a_program_without_mise_shows_how_to_install_it_by_hand(cx: &mut TestAppContext) {
    // As the daemon sends a missing program it cannot install (`Unusable::for_message`'s `MissingWhy::NotFound` arm).
    let mut status = three_programs();
    status.programs[0] = ProgramStatus {
        installable: false,
        message: Some("Claude Code is not installed on this runtime: no claude where the daemon looks for it. Install it there by hand (https://code.claude.com/docs/en/setup), then Check again in Settings, Agent defaults.".into()),
        ..program_entry(AgentProgram::ClaudeCode, ProgramState::Missing)
    };
    let opened = open(cx, AgentDefaults::default(), Some(status), None);
    let window = opened.window;
    let by_hand = program_part_id(AgentProgram::ClaudeCode, ProgramPart::ByHand);
    assert_eq!(
        label_of(cx, window, by_hand.clone()).as_deref(),
        Some("Install Claude Code by hand on this runtime: https://code.claude.com/docs/en/setup")
    );
    assert!(!is_shown(
        cx,
        window,
        program_part_id(AgentProgram::ClaudeCode, ProgramPart::Install)
    ));
    click(cx, window, by_hand);
    assert_eq!(
        cx.opened_url().as_deref(),
        Some("https://code.claude.com/docs/en/setup")
    );
}

#[gpui_kit::test]
fn a_by_hand_address_that_is_not_a_web_page_opens_nothing(cx: &mut TestAppContext) {
    // The address is the daemon's, a machine's of its own for a remote
    // runtime: only an http or https one opens.
    let mut status = three_programs();
    status.programs[0] = ProgramStatus {
        installable: false,
        install_url: Some("file:///path/to/setup".into()),
        ..program_entry(AgentProgram::ClaudeCode, ProgramState::Missing)
    };
    let opened = open(cx, AgentDefaults::default(), Some(status), None);
    let window = opened.window;
    let by_hand = program_part_id(AgentProgram::ClaudeCode, ProgramPart::ByHand);
    assert_eq!(
        label_of(cx, window, by_hand.clone()).as_deref(),
        Some("Install Claude Code by hand on this runtime: file:///path/to/setup")
    );
    click(cx, window, by_hand);
    assert_eq!(cx.opened_url(), None, "a file address opens nothing");
}

/// [`agy_ready`] with git missing: a status after the one the install's
/// line stands against.
fn later_status() -> ProgramsStatus {
    let mut status = agy_ready();
    status.git = git_missing();
    status
}

#[gpui_kit::test]
fn the_installed_line_stays_when_the_status_read_again_comes_after_the_answer(
    cx: &mut TestAppContext,
) {
    let opened = open(cx, AgentDefaults::default(), Some(three_programs()), None);
    opened.programs.queue_install(Ok(agy_installed()));
    install_agy(cx, &opened);
    let installed = Some("Installed: mise 2026.11.9, agy.");
    assert_eq!(agy_install_result(cx, &opened).as_deref(), installed);
    // The link reads the status again once the install answered; the view
    // may apply it after the answer.
    dispatch(cx, &opened, Action::ProgramsLoaded(agy_ready()));
    assert_eq!(
        agy_install_result(cx, &opened).as_deref(),
        installed,
        "the status read again is the one the line stands against"
    );
    dispatch(cx, &opened, Action::ProgramsLoaded(later_status()));
    assert_eq!(
        agy_install_result(cx, &opened),
        None,
        "a later status ends it"
    );
}

#[gpui_kit::test]
fn the_installed_line_stays_when_the_status_read_again_comes_before_the_answer(
    cx: &mut TestAppContext,
) {
    let opened = open(cx, AgentDefaults::default(), Some(three_programs()), None);
    install_agy(cx, &opened);
    assert_eq!(
        *opened.programs.calls.borrow(),
        [ProgramCall::InstallPlan, ProgramCall::Install]
    );
    // The status read again reaches the view first, then the answer.
    dispatch(cx, &opened, Action::ProgramsLoaded(agy_ready()));
    opened.programs.answer_install(Ok(agy_installed()));
    frame(cx, opened.window);
    assert_eq!(
        agy_install_result(cx, &opened).as_deref(),
        Some("Installed: mise 2026.11.9, agy.")
    );
    dispatch(cx, &opened, Action::ProgramsLoaded(later_status()));
    assert_eq!(
        agy_install_result(cx, &opened),
        None,
        "a later status ends it"
    );
}

#[gpui_kit::test]
fn when_the_status_is_not_read_again_the_next_one_keeps_the_installed_line(
    cx: &mut TestAppContext,
) {
    let opened = open(cx, AgentDefaults::default(), Some(three_programs()), None);
    opened.programs.queue_install(Ok(agy_installed()));
    install_agy(cx, &opened);
    // The read after the install failed: nothing came. Check again brings
    // the status that shows agy installed.
    opened.programs.queue(Ok(agy_ready()));
    click(cx, opened.window, PROGRAMS_CHECK_ID);
    dispatch(cx, &opened, Action::ProgramsLoaded(agy_ready()));
    let installed = Some("Installed: mise 2026.11.9, agy.");
    assert_eq!(
        agy_install_result(cx, &opened).as_deref(),
        installed,
        "the first status to show the install is the one the line stands against"
    );
    dispatch(cx, &opened, Action::ProgramsLoaded(later_status()));
    assert_eq!(
        agy_install_result(cx, &opened),
        None,
        "a later status ends it"
    );
}

#[gpui_kit::test]
fn an_installed_line_waits_for_a_status_whose_entry_of_its_program_changed(
    cx: &mut TestAppContext,
) {
    let opened = open(cx, AgentDefaults::default(), Some(three_programs()), None);
    opened.programs.queue_install(Ok(agy_installed()));
    install_agy(cx, &opened);
    let installed = Some("Installed: mise 2026.11.9, agy.");
    // The status read again after the install has not come yet: a status
    // that changes only git's line leaves agy's entry as it was.
    let mut git_gone = three_programs();
    git_gone.git = git_missing();
    dispatch(cx, &opened, Action::ProgramsLoaded(git_gone.clone()));
    assert_eq!(
        agy_install_result(cx, &opened).as_deref(),
        installed,
        "a status that leaves agy's entry as it was keeps the line"
    );
    let mut ready = git_gone;
    ready.programs[1] = program_entry(AgentProgram::Agy, ProgramState::Ok);
    dispatch(cx, &opened, Action::ProgramsLoaded(ready.clone()));
    assert_eq!(
        agy_install_result(cx, &opened).as_deref(),
        installed,
        "agy's entry showing the install is the status the line stands against"
    );
    let mut newer = ready;
    newer.programs[1].version = Some("1.6.0".into());
    dispatch(cx, &opened, Action::ProgramsLoaded(newer));
    assert_eq!(
        agy_install_result(cx, &opened),
        None,
        "a later change of agy's own entry ends it"
    );
}

#[gpui_kit::test]
fn a_status_published_during_the_install_keeps_the_installed_line(cx: &mut TestAppContext) {
    let opened = open(cx, AgentDefaults::default(), Some(three_programs()), None);
    opened.programs.queue_install(Ok(agy_installed()));
    install_agy(cx, &opened);
    let installed = Some("Installed: mise 2026.11.9, agy.");
    // Published while agy was installed (Claude Code's hold began), it
    // reaches the view after the answer, agy's entry as it was before.
    let mut during = three_programs();
    during.programs[0] = held(
        during.programs[0].clone(),
        HoldReason::Failing,
        Some(utc("2026-11-28T19:40:00Z")),
    );
    dispatch(cx, &opened, Action::ProgramsLoaded(during.clone()));
    assert_eq!(
        agy_install_result(cx, &opened).as_deref(),
        installed,
        "a status from during the install keeps the line"
    );
    let mut read_again = during;
    read_again.programs[1] = program_entry(AgentProgram::Agy, ProgramState::Ok);
    dispatch(cx, &opened, Action::ProgramsLoaded(read_again.clone()));
    assert_eq!(
        agy_install_result(cx, &opened).as_deref(),
        installed,
        "the status read again after the install is the one the line stands against"
    );
    let mut later = read_again;
    later.git = git_missing();
    dispatch(cx, &opened, Action::ProgramsLoaded(later));
    assert_eq!(
        agy_install_result(cx, &opened),
        None,
        "a later status ends it"
    );
}

/// [`three_programs`] once agy's commands were checked again, agy still
/// missing: its entry differs only by when it was checked.
fn agy_checked_again() -> ProgramsStatus {
    let mut status = three_programs();
    status.programs[1].checked_at = Some(utc("2026-11-28T15:05:00Z"));
    status
}

#[gpui_kit::test]
fn a_due_installed_line_sets_aside_a_change_of_when_agy_was_checked(cx: &mut TestAppContext) {
    let opened = open(cx, AgentDefaults::default(), Some(three_programs()), None);
    opened.programs.queue_install(Ok(agy_installed()));
    install_agy(cx, &opened);
    let installed = Some("Installed: mise 2026.11.9, agy.");
    // agy's commands were checked again while it was installed; the status
    // read again after the install has not come yet.
    dispatch(cx, &opened, Action::ProgramsLoaded(agy_checked_again()));
    assert_eq!(
        agy_install_result(cx, &opened).as_deref(),
        installed,
        "a status that changes only when agy was checked keeps the line"
    );
    dispatch(cx, &opened, Action::ProgramsLoaded(agy_ready()));
    assert_eq!(
        agy_install_result(cx, &opened).as_deref(),
        installed,
        "the status that shows the install is the one the line stands against"
    );
    let mut newer = agy_ready();
    newer.programs[1].version = Some("1.6.0".into());
    dispatch(cx, &opened, Action::ProgramsLoaded(newer));
    assert_eq!(
        agy_install_result(cx, &opened),
        None,
        "a later change of another field of agy's entry ends it"
    );
}

#[gpui_kit::test]
fn a_change_of_when_agy_was_checked_before_the_answer_is_not_the_status_read_again(
    cx: &mut TestAppContext,
) {
    let opened = open(cx, AgentDefaults::default(), Some(three_programs()), None);
    install_agy(cx, &opened);
    // agy's commands were checked again while it was installed, and that
    // status reaches the view before the answer.
    dispatch(cx, &opened, Action::ProgramsLoaded(agy_checked_again()));
    opened.programs.answer_install(Ok(agy_installed()));
    frame(cx, opened.window);
    let installed = Some("Installed: mise 2026.11.9, agy.");
    assert_eq!(agy_install_result(cx, &opened).as_deref(), installed);
    dispatch(cx, &opened, Action::ProgramsLoaded(agy_ready()));
    assert_eq!(
        agy_install_result(cx, &opened).as_deref(),
        installed,
        "the status read again after the install is the one the line stands against"
    );
    dispatch(cx, &opened, Action::ProgramsLoaded(later_status()));
    assert_eq!(
        agy_install_result(cx, &opened),
        None,
        "a later status ends it"
    );
}
