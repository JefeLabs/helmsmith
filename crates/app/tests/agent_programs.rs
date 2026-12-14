//! Headless checks of Settings -> Agent defaults' Program menu and its Agent
//! programs group: the default program and what the menu offers, each
//! program's block with its status line and agy's lines, git's line, and
//! Check again. Commands go to `FakeIntents`, `FakePrograms` and
//! `FakeSignIns`, so no daemon runs, and the shell's clock is fixed.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;

use common::intents::{fixed_clock, model_with, FakeIntents, IntentCall};
use common::programs::{git_missing, program_entry, status_of, FakePrograms, ProgramCall};
use common::sign_ins::{agy_row, FakeSignIns};
use common::steps::{click, disabled, frame, label_of, with_window};
use common::ui::open_shell_options;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ElementId, Entity, Pixels, Role, TestAppContext, WindowHandle};
use smithagents_app::app_state::AppStateStore;
use smithagents_app::model::Action;
use smithagents_app::programs_vm::{
    AGY_DEFAULT_NOTE, AGY_OWN_FOLDER_TEXT, CHECKING_LABEL, CHECK_AGAIN_LABEL, PROGRAM_HELP,
};
use smithagents_app::shell::ShellOptions;
use smithagents_app::shell_state::ShellState;
use smithagents_app::sign_ins_vm::AGY_FAQ_TEXT;
use smithagents_app::views::settings::{
    program_item_id, program_part_id, ProgramPart, AGENT_PROGRAMS_GROUP_ID, AGY_DEFAULT_NOTE_ID,
    PROGRAMS_CHECK_ERROR_ID, PROGRAMS_CHECK_ID, PROGRAMS_GIT_ID, PROGRAM_HELP_ID, PROGRAM_MENU_ID,
};
use smithagents_core::agent::AgentProgram;
use smithagents_core::intent::AgentDefaults;
use smithagents_core::program::{ProgramState, ProgramsStatus};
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
    let intents = Rc::new(FakeIntents::default());
    let programs = Rc::new(FakePrograms::default());
    let sign_ins = Rc::new(FakeSignIns::default());
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch home: {e}"));
    let mut model = model_with(vec![], vec![], vec![]);
    model.apply(Action::AgentDefaultsLoaded(defaults));
    if let Some(status) = status {
        model.apply(Action::ProgramsLoaded(status));
    }
    if let Some(overview) = overview {
        model.apply(Action::SignInsLoaded(overview));
    }
    let (window, shell) = open_shell_options(
        cx,
        ShellOptions {
            model,
            intent_commands: Some(intents.clone()),
            program_commands: Some(programs.clone()),
            sign_in_commands: Some(sign_ins),
            app_state: Some(AppStateStore::new(home.path())),
            clock: Some(fixed_clock(NOW)),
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
/// note each), Codex, git missing, and a refused check's line.
fn tallest() -> ProgramsStatus {
    let mut status = status_of(vec![
        program_entry(AgentProgram::ClaudeCode, ProgramState::Missing),
        program_entry(AgentProgram::Agy, ProgramState::Missing),
        program_entry(AgentProgram::Codex, ProgramState::Unsupported),
    ]);
    status.git = git_missing();
    status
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
    opened.programs.queue(Err(FakeIntents::api_error(
        409,
        "check_running",
        "A check is running.",
    )));
    click(cx, window, PROGRAMS_CHECK_ID);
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
