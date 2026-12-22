//! Headless checks of the agents pane (the left pane's content) in both of
//! its modes, through gpui-kit's `test-support`. Agent commands go to a fake,
//! so no daemon runs.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use common::intents::{intent, model_with};
use common::operations::{call, loaded};
use common::panes::agents_pane;
use common::programs::{held, program_entry, programs_status, status_of};
use common::sandboxes::{tool_status, with_tools};
use common::steps::{
    as_drawn, click, disabled, drawn, frame, label_of, menu_entry, menu_open, name_of, with_window,
};
use common::tools::github_status;
use common::ui::{
    agent, assert_wraps, below_centre, dark_native, fake_connection, open_shell,
    open_shell_options, paint_at, painted_at, quad_at, show_runtime, studio_of_two, theme_state,
    todays_surface, token_background,
};
use futures::channel::oneshot;
use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use gpui_kit::base::{test_support, Root};
use gpui_kit::component::dock::DockPlacement;
use gpui_kit::component::{ActiveTheme as _, WindowExt as _};
use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    point, px, AppContext as _, Background, Bounds, ElementId, Entity, Hsla, MouseButton, Pixels,
    Quad, Role, ScrollDelta, TestAppContext, WindowHandle,
};
use helmsmith_client::ClientError;
use helmsmith_desktop_app::app::agent_rows_vm::AgentMark;
use helmsmith_desktop_app::app::app_state::{AppState, AppStateKey, AppStateStore};
use helmsmith_desktop_app::app::layout_store::{COMPACT_LEFT_PANE_WIDTH, MIN_LEFT_PANE_WIDTH};
use helmsmith_desktop_app::app::link::{AgentCommands, LinkError};
use helmsmith_desktop_app::app::model::{Action, CenterTab, Connection, ShellModel};
use helmsmith_desktop_app::app::operations::{OperationsAction, OperationsRead};
use helmsmith_desktop_app::app::plugins_model::PluginsAction;
use helmsmith_desktop_app::app::programs_vm::new_agent_item_text;
use helmsmith_desktop_app::app::shell::LEFT_PANE_ID;
use helmsmith_desktop_app::app::shell_state::ShellState;
use helmsmith_desktop_app::app::theme_adapter::{agent_accent, part_color, srgb_to_hsla, Region};
use helmsmith_desktop_app::app::view_models::{
    DotFill, LeftPaneMode, StatusKind, CLOSE_CONTAINER_TEXT, CONTAINER_COMMAND_TIMEOUT,
    DAEMON_SILENT_TEXT, MAKING_COPIES_TEXT, NEED_REPO_TEXT, NOT_CONNECTED_TEXT,
    SANDBOX_CREATE_TIMEOUT, SET_COPY_TIMEOUT,
};
use helmsmith_desktop_app::app::views::agents::{
    agent_mark_id, agent_marker_id, agent_name_id, agent_program_id, agent_row_id,
    agent_sidekick_mark_id, new_agent_program_item_id, program_repo_choice_id, ACCENT_BAR_ID,
    AGENTS_EMPTY_ID, AGENT_CARD_ID, AGENT_CARD_NOTE_ID, AGENT_CARD_WARNING_ID, AGENT_LIST_ID,
    CANCEL_CLOSE_ID, CANCEL_DISCARD_ID, CLOSE_AGENT_LABEL, CLOSE_DESCRIPTION_ID, CLOSE_TITLE_ID,
    CONFIRM_CLOSE_ID, CONFIRM_DISCARD_ID, DISCARD_DESCRIPTION_ID, DISCARD_TITLE_ID,
    LEFT_PANE_CONTENT_ID, NEW_AGENT_ID, NEW_AGENT_LABEL, NEW_AGENT_NOTE_ID, NEW_AGENT_PROGRAM_ID,
    NEW_AGENT_SET_NOTE_ID, NOTICE_ID, NO_AGENTS_TEXT, ROW_DETAIL_ID, SIDEKICK_OPEN, STATUS_DOT_ID,
    SWATCH_ID,
};
use helmsmith_desktop_app::app::views::rail::RailEntry;
use helmsmith_desktop_app::app::views::status_dot::dot_look_id;
use helmsmith_desktop_app::app::views::tab_strip::TOGGLE_AGENTS_ID;
use helmsmith_desktop_app::app::working_copies_vm::NEW_AGENTS_GET_A_SET;
use helmsmith_desktop_app::app::workspace_vm::THIS_COMPUTER;
use helmsmith_desktop_app::app::workspaces::{
    Place, Runtime, RuntimeShape, Workspace, WorkspaceId,
};
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::agent::{
    AddSourceControl, Agent, AgentProgram, AgentState, DeliverAnswer, Isolation, Repo,
    SourceControl,
};
use helmsmith_protocol::event::{Event, EventKind};
use helmsmith_protocol::ids::{AgentId, RepoId};
use helmsmith_protocol::intent::{AgentDefaults, Intent, IntentState, IsolationSettings, Phase};
use helmsmith_protocol::palette::AgentColor;
use helmsmith_protocol::program::{
    EngineState, HoldReason, ProgramState, ProgramStatus, ProgramsStatus,
};
use helmsmith_protocol::prompt_operation::{CallStarter, CallState};
use helmsmith_protocol::sandbox::{
    AgentSandbox, SandboxChoice, SandboxKind, SandboxSettings, SandboxState,
};
use helmsmith_protocol::terminal::TerminalKind;
use helmsmith_theme::native::NativeTheme;
use helmsmith_theme::regions::Part;
use helmsmith_theme::state::{AppearanceSettings, ThemeChoice};
use helmsmith_theme::tokens::{Appearance, ThemeSet};

/// Agent commands that record each call. A create answers with the next
/// queued result, or waits until the test answers it with
/// [`FakeCommands::answer_create`] (or forever); a close answers with the next
/// queued result, else `Ok`, unless `hold_closes` keeps it waiting forever.
#[derive(Default)]
struct FakeCommands {
    creates: RefCell<Vec<RepoId>>,
    /// The isolation each create sent, beside `creates`.
    isolations: RefCell<Vec<Option<Isolation>>>,
    /// The sandbox each create sent, beside `creates`.
    sandboxes: RefCell<Vec<Option<SandboxChoice>>>,
    /// The program each create sent, beside `creates`.
    programs: RefCell<Vec<Option<AgentProgram>>>,
    closes: RefCell<Vec<AgentId>>,
    discards: RefCell<Vec<AgentId>>,
    delivers: RefCell<Vec<AgentId>>,
    create_results: RefCell<VecDeque<Result<Agent, LinkError>>>,
    close_results: RefCell<VecDeque<Result<(), LinkError>>>,
    discard_results: RefCell<VecDeque<Result<(), LinkError>>>,
    deliver_results: RefCell<VecDeque<Result<DeliverAnswer, LinkError>>>,
    hold_closes: Cell<bool>,
    pending: RefCell<Vec<oneshot::Sender<Result<Agent, LinkError>>>>,
}

impl FakeCommands {
    fn answer_create(&self, result: Result<Agent, LinkError>) {
        let sender = self.pending.borrow_mut().remove(0);
        let _ = sender.send(result);
    }
}

impl AgentCommands for FakeCommands {
    fn create_agent(
        &self,
        repo_id: RepoId,
        isolation: Option<Isolation>,
        sandbox: Option<SandboxChoice>,
        program: Option<AgentProgram>,
    ) -> LocalBoxFuture<'static, Result<Agent, LinkError>> {
        self.creates.borrow_mut().push(repo_id);
        self.isolations.borrow_mut().push(isolation);
        self.sandboxes.borrow_mut().push(sandbox);
        self.programs.borrow_mut().push(program);
        if let Some(result) = self.create_results.borrow_mut().pop_front() {
            return async move { result }.boxed_local();
        }
        let (tx, rx) = oneshot::channel();
        self.pending.borrow_mut().push(tx);
        async move { rx.await.unwrap_or(Err(LinkError::Stopped)) }.boxed_local()
    }

    fn close_agent(&self, id: AgentId) -> LocalBoxFuture<'static, Result<(), LinkError>> {
        self.closes.borrow_mut().push(id);
        if self.hold_closes.get() {
            return futures::future::pending().boxed_local();
        }
        let result = self
            .close_results
            .borrow_mut()
            .pop_front()
            .unwrap_or(Ok(()));
        async move { result }.boxed_local()
    }

    fn close_agent_discarding(
        &self,
        id: AgentId,
    ) -> LocalBoxFuture<'static, Result<(), LinkError>> {
        self.discards.borrow_mut().push(id);
        let result = self
            .discard_results
            .borrow_mut()
            .pop_front()
            .unwrap_or(Ok(()));
        async move { result }.boxed_local()
    }

    fn deliver_agent(
        &self,
        id: AgentId,
    ) -> LocalBoxFuture<'static, Result<DeliverAnswer, LinkError>> {
        self.delivers.borrow_mut().push(id);
        match self.deliver_results.borrow_mut().pop_front() {
            Some(result) => async move { result }.boxed_local(),
            None => futures::future::pending().boxed_local(),
        }
    }

    /// The agents pane never adds a repository.
    fn add_repo(
        &self,
        path: &std::path::Path,
        _: AddSourceControl,
    ) -> LocalBoxFuture<'static, Result<Repo, LinkError>> {
        panic!("the agents pane added a repository: {}", path.display())
    }

    /// Nor does it switch one's source control.
    fn set_source_control(
        &self,
        id: RepoId,
        _: bool,
    ) -> LocalBoxFuture<'static, Result<Repo, LinkError>> {
        panic!("the agents pane switched the source control of {id}")
    }
}

/// An agent created `minutes` after the fixture start, with `hue` and `state`.
fn agent_with(name: &str, minutes: i64, hue: f32, state: AgentState) -> Agent {
    Agent {
        created_at: agent(name).created_at + chrono::Duration::minutes(minutes),
        color: AgentColor {
            l: 0.5,
            c: 0.2,
            h: hue,
        },
        state,
        ..agent(name)
    }
}

fn repo(path: &str, minutes: i64) -> Repo {
    let at: DateTime<Utc> = "2026-11-20T09:00:00Z".parse().unwrap();
    Repo {
        id: RepoId::new(),
        path: path.into(),
        source_control: Some(SourceControl::Git {
            default_branch: "main".into(),
        }),
        created_at: at + chrono::Duration::minutes(minutes),
    }
}

/// A connected model with these agents and repositories.
fn connected(agents: Vec<Agent>, repos: Vec<Repo>) -> ShellModel {
    let mut model = ShellModel::new();
    model.apply(Action::Snapshot {
        agents,
        repos,
        latest_seq: 1,
    });
    model.apply(Action::ConnectionChanged(Connection::Connected));
    model
}

/// Opens the shell on `model` with `fake` for its agent commands and a
/// connection seam answering a daemon port and token, so tabs open.
fn open_with_commands(
    cx: &mut TestAppContext,
    model: ShellModel,
    fake: &Rc<FakeCommands>,
    app_state: Option<AppStateStore>,
) -> (WindowHandle<Root>, Entity<ShellState>) {
    open_pane(
        cx,
        ShellOptions {
            model,
            commands: Some(fake.clone()),
            app_state,
            connection_info: Some(fake_connection()),
            ..Default::default()
        },
    )
}

/// Opens the shell from `options` in a 1200x800 window and draws a frame.
fn open_pane(
    cx: &mut TestAppContext,
    options: ShellOptions,
) -> (WindowHandle<Root>, Entity<ShellState>) {
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
    (window, state)
}

fn selected(cx: &mut TestAppContext, state: &Entity<ShellState>) -> Option<AgentId> {
    state.read_with(cx, |state, _| state.model().selected())
}

/// The text painted in the last frame inside the element `id`.
fn texts_within(window: &gpui_kit::Window, id: &ElementId) -> Vec<(String, Bounds<Pixels>)> {
    test_support::texts(window)
        .into_iter()
        .filter(|text| text.path().contains(id))
        .map(|text| (text.text().to_owned(), text.bounds()))
        .collect()
}

/// Sends the daemon's "agent created" event for `agent`.
fn agent_created(cx: &mut TestAppContext, state: &Entity<ShellState>, agent: &Agent, seq: u64) {
    state.update(cx, |state, cx| {
        state.dispatch(
            Action::Event(Event {
                seq,
                at: agent.created_at,
                kind: EventKind::AgentCreated(agent.clone()),
            }),
            cx,
        )
    });
}

/// What the status bar shows as the transient message (the connection is up
/// in these tests).
fn status(cx: &mut TestAppContext, state: &Entity<ShellState>) -> Option<(StatusKind, String)> {
    state.read_with(cx, |state, _| {
        state.status_message().map(|m| (m.kind, m.text))
    })
}

fn clear_status(cx: &mut TestAppContext, state: &Entity<ShellState>) {
    state.update(cx, |state, cx| state.clear_status(cx));
}

/// The pane's notification text, if one is showing.
fn notice(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Option<String> {
    let mut text = None;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        text = window
            .try_find(NOTICE_ID)
            .and_then(|notice| notice.value().map(str::to_owned));
    })
    .unwrap();
    text
}

/// The accessible description of `id`: a button's tooltip, which a managed tooltip gives
/// whether or not the button is disabled.
fn description_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Option<String> {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window.find(id).description().map(str::to_owned)
    })
}

#[gpui_kit::test]
fn the_expanded_pane_shows_a_row_per_agent_with_its_name(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let venus = agent_with("Venus", 1, 260.0, AgentState::Working);
    let fake = Rc::new(FakeCommands::default());
    let (window, _) = open_with_commands(
        cx,
        connected(vec![venus.clone(), mercury.clone()], vec![]),
        &fake,
        None,
    );
    cx.update_window(window.into(), |_, window, _| {
        assert!(window.try_find(AGENTS_EMPTY_ID).is_none());
        let rows = window.find_all_by_role(Role::ListBoxOption);
        let labels: Vec<_> = rows.iter().map(|row| row.label().unwrap()).collect();
        assert_eq!(
            labels,
            ["Mercury, Claude Code, idle", "Venus, Claude Code, working"],
            "oldest first"
        );
        for (agent, state) in [(&mercury, "idle"), (&venus, "working")] {
            let id = agent_row_id(agent.id);
            let row = window.find(id.clone());
            assert!(row.visible());
            assert_eq!(row.selected(), Some(false));
            let texts = texts_within(window, &id);
            let shown: Vec<&str> = texts.iter().map(|(text, _)| text.as_str()).collect();
            assert_eq!(shown, [agent.name.as_str(), state], "name and state words");
            for (text, bounds) in &texts {
                assert!(
                    row.bounds().contains(&bounds.origin),
                    "{text} is drawn in its row"
                );
            }
        }
    })
    .unwrap();
}

#[gpui_kit::test]
fn an_empty_pane_says_no_agents_yet(cx: &mut TestAppContext) {
    let fake = Rc::new(FakeCommands::default());
    let (window, _) = open_with_commands(cx, connected(vec![], vec![]), &fake, None);
    cx.update_window(window.into(), |_, window, _| {
        let hint = window.find(AGENTS_EMPTY_ID);
        assert!(hint.visible());
        assert_eq!(hint.role(), Some(Role::Label));
        assert_eq!(hint.value(), Some(NO_AGENTS_TEXT));
        assert!(window.find_all_by_role(Role::ListBoxOption).is_empty());
    })
    .unwrap();
}

/// The text painted in the last frame on the second line of the row `row`.
fn second_line(window: &gpui_kit::Window, row: &ElementId) -> Vec<String> {
    let detail = ElementId::from(ROW_DETAIL_ID);
    test_support::texts(window)
        .into_iter()
        .filter(|text| text.path().contains(row) && text.path().contains(&detail))
        .map(|text| text.text().to_owned())
        .collect()
}

/// `agent` started for `intent`.
fn working_on(agent: Agent, intent: &Intent) -> Agent {
    Agent {
        intent_id: Some(intent.id),
        ..agent
    }
}

#[gpui_kit::test]
fn the_status_dot_sits_left_of_the_name(cx: &mut TestAppContext) {
    let zoom = intent("fix-zoom", IntentState::Sent, Phase::Review);
    let mercury = working_on(agent_with("Mercury", 0, 200.0, AgentState::Working), &zoom);
    let fake = Rc::new(FakeCommands::default());
    let model = model_with(vec![zoom], vec![mercury.clone()], vec![]);
    let (window, _) = open_with_commands(cx, model, &fake, None);
    cx.update_window(window.into(), |_, window, _| {
        let row = agent_row_id(mercury.id);
        let dot = window.within(row.clone()).find(STATUS_DOT_ID).bounds();
        let texts = texts_within(window, &row);
        let (name, line) = &texts[0];
        assert_eq!(name, "Mercury");
        assert!(
            dot.right() <= line.left(),
            "the dot {dot:?} ends left of the name {line:?}"
        );
        let middle = dot.center().y;
        assert!(
            line.top() <= middle && middle <= line.bottom(),
            "the dot's centre {middle:?} lies within the name's line {line:?}"
        );
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
}

#[gpui_kit::test]
fn the_second_line_shows_the_intent_title_under_the_name(cx: &mut TestAppContext) {
    let zoom = intent("fix-zoom", IntentState::Sent, Phase::Review);
    let mercury = working_on(agent_with("Mercury", 0, 200.0, AgentState::Working), &zoom);
    let fake = Rc::new(FakeCommands::default());
    let model = model_with(vec![zoom], vec![mercury.clone()], vec![]);
    let (window, _) = open_with_commands(cx, model, &fake, None);
    cx.update_window(window.into(), |_, window, _| {
        let row = agent_row_id(mercury.id);
        let texts = texts_within(window, &row);
        let shown: Vec<&str> = texts.iter().map(|(text, _)| text.as_str()).collect();
        assert_eq!(shown, ["Mercury", "Fix zoom"], "the name, then the title");
        let name = texts[0].1;
        let detail = window.within(row).find(ROW_DETAIL_ID).bounds();
        assert!(
            detail.left() >= name.left(),
            "the second line {detail:?} starts under the name {name:?}, not under the dot"
        );
        assert!(
            detail.top() >= name.bottom(),
            "the second line {detail:?} is below the name {name:?}"
        );
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
}

#[gpui_kit::test]
fn without_an_intent_the_second_line_shows_the_state_words(cx: &mut TestAppContext) {
    // The intents are loaded; Mars was started for none of them.
    let zoom = intent("fix-zoom", IntentState::Sent, Phase::Review);
    let mars = agent_with("Mars", 0, 260.0, AgentState::Idle);
    let fake = Rc::new(FakeCommands::default());
    let model = model_with(vec![zoom], vec![mars.clone()], vec![]);
    let (window, _) = open_with_commands(cx, model, &fake, None);
    cx.update_window(window.into(), |_, window, _| {
        let row = agent_row_id(mars.id);
        let shown: Vec<String> = texts_within(window, &row)
            .into_iter()
            .map(|(text, _)| text)
            .collect();
        assert_eq!(shown, ["Mars", "idle"]);
        assert_eq!(second_line(window, &row), ["idle"], "on the second line");
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
}

#[gpui_kit::test]
fn the_title_appears_when_the_intents_arrive_and_follows_an_edit(cx: &mut TestAppContext) {
    let zoom = intent("fix-zoom", IntentState::Sent, Phase::Review);
    let mercury = working_on(agent_with("Mercury", 0, 200.0, AgentState::Working), &zoom);
    let fake = Rc::new(FakeCommands::default());
    // The agents arrive before the intents.
    let (window, state) =
        open_with_commands(cx, connected(vec![mercury.clone()], vec![]), &fake, None);
    let row = agent_row_id(mercury.id);
    let after_a_frame = |cx: &mut TestAppContext| {
        let mut shown = Vec::new();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            shown = texts_within(window, &row)
                .into_iter()
                .map(|(text, _)| text)
                .collect();
        })
        .unwrap_or_else(|e| panic!("the window: {e}"));
        shown
    };
    assert_eq!(
        after_a_frame(cx),
        ["Mercury", "working"],
        "before the intents"
    );

    state.update(cx, |state, cx| {
        state.dispatch(Action::IntentsLoaded(vec![zoom.clone()]), cx)
    });
    assert_eq!(
        after_a_frame(cx),
        ["Mercury", "Fix zoom"],
        "once they arrive"
    );

    // Edited in the Intents pane: the daemon sends the intent again.
    let mut edited = zoom.clone();
    edited.content.title = "Fix zoom again".into();
    edited.updated_at += chrono::Duration::minutes(1);
    state.update(cx, |state, cx| {
        state.dispatch(Action::IntentUpserted(edited), cx)
    });
    assert_eq!(
        after_a_frame(cx),
        ["Mercury", "Fix zoom again"],
        "after the edit"
    );

    // The intents are read again without it: the state's words come back.
    state.update(cx, |state, cx| {
        state.dispatch(Action::IntentsLoaded(vec![]), cx)
    });
    assert_eq!(
        after_a_frame(cx),
        ["Mercury", "working"],
        "once the intent is gone"
    );
}

#[gpui_kit::test]
fn a_click_opens_a_row_s_tab_and_a_click_on_another_makes_its_tab_active(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let venus = agent_with("Venus", 1, 260.0, AgentState::Idle);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) = open_with_commands(
        cx,
        connected(vec![mercury.clone(), venus.clone()], vec![]),
        &fake,
        None,
    );

    cx.update_window(window.into(), |_, window, cx| {
        window.click(agent_row_id(venus.id), cx)
    })
    .unwrap();
    assert_eq!(selected(cx, &state), Some(venus.id));
    state.read_with(cx, |state, _| {
        assert_eq!(state.model().tabs(), [CenterTab::Chat(venus.id)]);
        assert_eq!(state.model().active_tab(), Some(CenterTab::Chat(venus.id)));
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find(agent_row_id(venus.id)).selected(), Some(true));
        assert_eq!(
            window.find(agent_row_id(mercury.id)).selected(),
            Some(false)
        );
        window.click(agent_row_id(mercury.id), cx);
    })
    .unwrap();
    state.read_with(cx, |state, _| {
        assert_eq!(state.model().selected(), Some(mercury.id));
        assert_eq!(
            state.model().tabs(),
            [CenterTab::Chat(venus.id), CenterTab::Chat(mercury.id)]
        );
        assert_eq!(
            state.model().active_tab(),
            Some(CenterTab::Chat(mercury.id))
        );
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.click(agent_row_id(venus.id), cx)
    })
    .unwrap();
    state.read_with(cx, |state, _| {
        assert_eq!(state.model().selected(), Some(venus.id));
        assert_eq!(
            state.model().tabs(),
            [CenterTab::Chat(venus.id), CenterTab::Chat(mercury.id)]
        );
        assert_eq!(state.model().active_tab(), Some(CenterTab::Chat(venus.id)));
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.double_click(agent_row_id(mercury.id), cx)
    })
    .unwrap();
    state.read_with(cx, |state, _| {
        assert_eq!(state.model().selected(), Some(mercury.id));
        assert_eq!(
            state.model().tabs(),
            [CenterTab::Chat(venus.id), CenterTab::Chat(mercury.id)]
        );
        assert_eq!(
            state.model().active_tab(),
            Some(CenterTab::Chat(mercury.id))
        );
    });
}

#[gpui_kit::test]
fn arrows_move_the_selection_and_enter_opens_the_selected_row(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let venus = agent_with("Venus", 1, 260.0, AgentState::Idle);
    let earth = agent_with("Earth", 2, 300.0, AgentState::Idle);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) = open_with_commands(
        cx,
        connected(vec![mercury.clone(), venus.clone(), earth.clone()], vec![]),
        &fake,
        None,
    );

    cx.update_window(window.into(), |_, window, cx| {
        window.click(agent_row_id(mercury.id), cx);
        window.press("down", cx);
        window.press("down", cx);
        window.press("down", cx);
    })
    .unwrap();
    assert_eq!(selected(cx, &state), Some(earth.id), "stops at the last");
    cx.update_window(window.into(), |_, window, cx| {
        window.press("up", cx);
        assert_eq!(
            window.find(agent_row_id(venus.id)).focused(),
            Some(true),
            "the focus follows the selection"
        );
        window.press("enter", cx);
    })
    .unwrap();
    state.read_with(cx, |state, _| {
        assert_eq!(state.model().selected(), Some(venus.id));
        assert_eq!(
            state.model().tabs(),
            [CenterTab::Chat(mercury.id), CenterTab::Chat(venus.id)],
            "Enter opened Venus"
        );
        assert_eq!(state.model().active_tab(), Some(CenterTab::Chat(venus.id)));
    });
}

#[gpui_kit::test]
fn a_row_paints_its_agent_color_and_its_status_token(cx: &mut TestAppContext) {
    let agents = [
        agent_with("Mercury", 0, 200.0, AgentState::Working),
        agent_with("Venus", 1, 260.0, AgentState::Done),
        agent_with("Earth", 2, 300.0, AgentState::Dead),
        agent_with("Mars", 3, 330.0, AgentState::Quiet),
    ];
    // Quiet: the working color, dimmed.
    let tokens = ["status-ok", "status-warn", "status-error", "status-ok"];
    let fake = Rc::new(FakeCommands::default());
    let (window, _) = open_with_commands(cx, connected(agents.to_vec(), vec![]), &fake, None);
    let native = dark_native();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        for (agent, token) in agents.iter().zip(tokens) {
            let id = agent_row_id(agent.id);
            let bar = window.within(id.clone()).find(ACCENT_BAR_ID).bounds();
            assert!(bar.size.width > px(0.) && bar.size.height > px(0.));
            assert_eq!(
                painted_at(window, bar.center()),
                Background::from(srgb_to_hsla(agent_accent(&native, agent.color.h))),
                "{}'s accent bar",
                agent.name
            );
            let dot = window.within(id).find(STATUS_DOT_ID).bounds();
            let color = srgb_to_hsla(native.colors[token]);
            let want = if agent.state == AgentState::Quiet {
                color.opacity(0.5)
            } else {
                color
            };
            assert_eq!(
                painted_at(window, below_centre(dot)),
                Background::from(want),
                "{}'s status dot",
                agent.name
            );
        }
    })
    .unwrap();
}

/// Switches the left pane to compact and renders.
fn compact(cx: &mut TestAppContext, window: WindowHandle<Root>, state: &Entity<ShellState>) {
    state.update(cx, |state, cx| {
        state.set_left_pane_mode(LeftPaneMode::Compact, cx)
    });
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
}

/// The border painted around the element at `bounds` in the last frame: its
/// color and its top, right, bottom and left widths in pixels, read from the
/// topmost bordered quad with those bounds (a round-cornered border is painted
/// as such quads, each masked to one edge); `None` when none has a border.
fn border_of(window: &gpui_kit::Window, bounds: Bounds<Pixels>) -> Option<(Hsla, [f32; 4])> {
    let scale = window.scale_factor();
    let near =
        |painted: f32, laid_out: Pixels| (painted - f32::from(laid_out) * scale).abs() <= 0.5;
    window
        .painted_quads()
        .into_iter()
        .filter(|quad| {
            let painted = quad.bounds;
            near(painted.origin.x.0, bounds.left())
                && near(painted.origin.y.0, bounds.top())
                && near(painted.size.width.0, bounds.size.width)
                && near(painted.size.height.0, bounds.size.height)
                && quad.border_widths.left.0 > 0.
        })
        .max_by_key(|quad| quad.order)
        .map(|quad| {
            let widths = quad.border_widths;
            (
                quad.border_color,
                [widths.top, widths.right, widths.bottom, widths.left].map(|width| width.0 / scale),
            )
        })
}

/// Asserts that `name`'s compact marker square at `swatch` is drawn as an
/// outline: a 2 px border in its color `accent`, and inside it the pane's
/// `surface`, not `accent`.
fn assert_outlined(
    window: &gpui_kit::Window,
    swatch: Bounds<Pixels>,
    accent: Hsla,
    surface: Background,
    name: &str,
) {
    assert_eq!(
        border_of(window, swatch),
        Some((accent, [2.; 4])),
        "{name}'s marker is outlined in its color"
    );
    let inside = painted_at(window, swatch.center());
    assert_ne!(
        inside,
        Background::from(accent),
        "{name}'s marker is not filled with its color"
    );
    assert_eq!(
        inside, surface,
        "{name}'s marker shows the pane's surface inside its outline"
    );
}

#[gpui_kit::test]
fn the_compact_strip_shows_a_marker_per_agent_and_nothing_overflows_it(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Working);
    let mars = agent_with("Mars", 1, 260.0, AgentState::Dead);
    let fake = Rc::new(FakeCommands::default());
    let mut model = connected(vec![mercury.clone(), mars.clone()], vec![]);
    model.apply(Action::SelectAgent(mars.id));
    let (window, state) = open_with_commands(cx, model, &fake, None);
    compact(cx, window, &state);
    let native = dark_native();
    let surface = todays_surface(&native, Region::LeftPane);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let strip = window.find(LEFT_PANE_ID).bounds();
        assert_eq!(strip.size.width, COMPACT_LEFT_PANE_WIDTH);
        assert!(window.try_find(agent_row_id(mercury.id)).is_none());

        // One marker each, told apart by the label though the initials match.
        let markers = window.find_all_by_role(Role::ListBoxOption);
        let labels: Vec<_> = markers.iter().map(|m| m.label().unwrap()).collect();
        assert_eq!(
            labels,
            [
                "Mercury, Claude Code, working",
                "Mars, Claude Code, stopped unexpectedly"
            ]
        );
        for (agent, initial) in [(&mercury, "M"), (&mars, "M")] {
            let id = agent_marker_id(agent.id);
            let marker = window.find(id.clone());
            assert!(marker.visible());
            let shown: Vec<String> = texts_within(window, &id)
                .into_iter()
                .map(|(text, _)| text)
                .collect();
            assert_eq!(shown, [initial], "only the initial is drawn");
            let swatch = window.within(id.clone()).find(SWATCH_ID).bounds();
            let accent = srgb_to_hsla(agent_accent(&native, agent.color.h));
            assert_outlined(window, swatch, accent, surface, &agent.name);
        }
        let dot = window
            .within(agent_marker_id(mars.id))
            .find(STATUS_DOT_ID)
            .bounds();
        assert_eq!(
            paint_at(window, below_centre(dot)),
            token_background(&native, "status-error")
        );
        assert_eq!(window.find(agent_marker_id(mars.id)).selected(), Some(true));
        assert_eq!(
            window.find(agent_marker_id(mercury.id)).selected(),
            Some(false)
        );

        // Nothing the pane draws reaches past the strip: every text, and
        // every quad clipped to the pane, lies inside it.
        let pane = window.find(LEFT_PANE_CONTENT_ID).bounds();
        let left = f32::from(strip.left());
        let right = f32::from(strip.right());
        for text in test_support::texts(window)
            .into_iter()
            .filter(|text| text.path().contains(&ElementId::from(LEFT_PANE_CONTENT_ID)))
        {
            let bounds = text.bounds();
            assert!(
                f32::from(bounds.left()) >= left && f32::from(bounds.right()) <= right,
                "text {:?} at {bounds:?} leaves the strip {strip:?}",
                text.text()
            );
        }
        let scale = window.scale_factor();
        let inside = |b: &Bounds<gpui_kit::ScaledPixels>| {
            b.origin.x.0 >= f32::from(pane.left()) * scale - 0.5
                && b.origin.x.0 + b.size.width.0 <= f32::from(pane.right()) * scale + 0.5
                && b.origin.y.0 >= f32::from(pane.top()) * scale - 0.5
                && b.origin.y.0 + b.size.height.0 <= f32::from(pane.bottom()) * scale + 0.5
        };
        let pane_quads: Vec<_> = window
            .painted_quads()
            .into_iter()
            .filter(|quad| inside(&quad.content_mask.bounds))
            .collect();
        assert!(
            pane_quads.len() >= 6,
            "markers, swatches and dots are painted"
        );
        for quad in pane_quads {
            let (x, w) = (
                quad.bounds.origin.x.0 / scale,
                quad.bounds.size.width.0 / scale,
            );
            assert!(
                x >= left - 0.5 && x + w <= right + 0.5,
                "a quad at x {x}..{} leaves the strip {left}..{right}",
                x + w
            );
        }
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_marker_opens_its_tab_on_click_or_enter(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let mars = agent_with("Mars", 1, 260.0, AgentState::Idle);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) = open_with_commands(
        cx,
        connected(vec![mercury.clone(), mars.clone()], vec![]),
        &fake,
        None,
    );
    compact(cx, window, &state);

    cx.update_window(window.into(), |_, window, cx| {
        window.click(agent_marker_id(mars.id), cx);
        assert_eq!(
            window.find(agent_marker_id(mars.id)).focused(),
            Some(true),
            "a marker takes the keyboard focus"
        );
    })
    .unwrap();
    assert_eq!(selected(cx, &state), Some(mars.id));
    state.read_with(cx, |state, _| {
        assert_eq!(state.model().tabs(), [CenterTab::Chat(mars.id)]);
        assert_eq!(state.model().active_tab(), Some(CenterTab::Chat(mars.id)));
    });

    cx.update_window(window.into(), |_, window, cx| {
        window.click(agent_marker_id(mercury.id), cx);
    })
    .unwrap();
    state.read_with(cx, |state, _| {
        assert_eq!(
            state.model().tabs(),
            [CenterTab::Chat(mars.id), CenterTab::Chat(mercury.id)]
        );
        assert_eq!(state.model().selected(), Some(mercury.id));
        assert_eq!(
            state.model().active_tab(),
            Some(CenterTab::Chat(mercury.id))
        );
    });

    cx.update_window(window.into(), |_, window, cx| {
        window.click(agent_marker_id(mars.id), cx);
    })
    .unwrap();
    state.read_with(cx, |state, _| {
        assert_eq!(
            state.model().tabs(),
            [CenterTab::Chat(mars.id), CenterTab::Chat(mercury.id)]
        );
        assert_eq!(state.model().active_tab(), Some(CenterTab::Chat(mars.id)));
    });

    cx.update_window(window.into(), |_, window, cx| {
        window.press("up", cx);
        assert_eq!(
            window.find(agent_marker_id(mercury.id)).focused(),
            Some(true)
        );
    })
    .unwrap();
    state.read_with(cx, |state, _| {
        assert_eq!(state.model().selected(), Some(mercury.id));
        assert_eq!(
            state.model().active_tab(),
            Some(CenterTab::Chat(mars.id)),
            "an arrow only selects"
        );
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.press("enter", cx);
    })
    .unwrap();
    state.read_with(cx, |state, _| {
        assert_eq!(
            state.model().tabs(),
            [CenterTab::Chat(mars.id), CenterTab::Chat(mercury.id)]
        );
        assert_eq!(
            state.model().active_tab(),
            Some(CenterTab::Chat(mercury.id)),
            "Enter opened Mercury"
        );
    });
}

/// Rests the pointer on the element `id` past the tooltip's delay.
fn rest_on(cx: &mut TestAppContext, window: WindowHandle<Root>, id: ElementId) {
    cx.update_window(window.into(), |_, window, cx| window.hover(id, cx))
        .unwrap_or_else(|e| panic!("the window: {e}"));
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
}

/// The text painted in the agent card in a new frame; `None` when no card
/// shows.
fn card_texts(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Option<Vec<String>> {
    let mut texts = None;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        texts = window.try_find(AGENT_CARD_ID).map(|_| {
            texts_within(window, &ElementId::from(AGENT_CARD_ID))
                .into_iter()
                .map(|(text, _)| text)
                .collect()
        });
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
    texts
}

#[gpui_kit::test]
fn hovering_a_row_shows_its_card(cx: &mut TestAppContext) {
    let zoom = intent("fix-zoom", IntentState::Sent, Phase::Review);
    let mercury = working_on(agent_with("Mercury", 0, 200.0, AgentState::Working), &zoom);
    let fake = Rc::new(FakeCommands::default());
    let model = model_with(vec![zoom], vec![mercury.clone()], vec![]);
    let (window, _) = open_with_commands(cx, model, &fake, None);
    assert_eq!(card_texts(cx, window), None, "no card before hovering");

    rest_on(cx, window, agent_row_id(mercury.id));
    let card = card_texts(cx, window).expect("the card shows");
    for text in ["Mercury · working", "Fix zoom", "Runtime", THIS_COMPUTER] {
        assert!(
            card.iter().any(|shown| shown == text),
            "the card holds {text:?}: {card:?}"
        );
    }
}

#[gpui_kit::test]
fn a_card_without_a_description_draws_no_empty_line(cx: &mut TestAppContext) {
    let mut zoom = intent("fix-zoom", IntentState::Sent, Phase::Review);
    zoom.content.current_behavior = " ".to_owned();
    zoom.seed.text = " ".to_owned();
    let mercury = working_on(agent_with("Mercury", 0, 200.0, AgentState::Working), &zoom);
    let fake = Rc::new(FakeCommands::default());
    let model = model_with(vec![zoom], vec![mercury.clone()], vec![]);
    let (window, _) = open_with_commands(cx, model, &fake, None);

    rest_on(cx, window, agent_row_id(mercury.id));
    let card = card_texts(cx, window).expect("the card shows");
    assert!(
        card.iter().any(|shown| shown == "Fix zoom"),
        "the card holds the title: {card:?}"
    );
    assert!(
        card.iter().all(|shown| !shown.trim().is_empty()),
        "the card draws no empty text: {card:?}"
    );
}

#[gpui_kit::test]
fn hovering_a_row_shows_its_runtime_s_name(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) =
        open_with_commands(cx, connected(vec![mercury.clone()], vec![]), &fake, None);
    let meta = state.read_with(cx, |state, _| state.services().meta.clone());
    let id = WorkspaceId::random();
    let mut runtime = Runtime::first_of(&id, Place::ThisComputer);
    runtime.name = Some("Build box".into());
    let workspace = Workspace::new(id, "Studio".into(), runtime.clone());
    meta.update(cx, |meta, cx| {
        meta.set_workspace(workspace, &runtime.id, cx)
    });

    rest_on(cx, window, agent_row_id(mercury.id));
    let card = card_texts(cx, window).expect("the card shows");
    assert!(
        card.iter().any(|shown| shown == "Build box"),
        "the card names the runtime: {card:?}"
    );
    assert!(
        !card.iter().any(|shown| shown == THIS_COMPUTER),
        "the card holds the fallback: {card:?}"
    );
}

#[gpui_kit::test]
fn hovering_a_marker_shows_its_card(cx: &mut TestAppContext) {
    // Same initial: the cards tell them apart.
    let zoom = intent("fix-zoom", IntentState::Sent, Phase::Review);
    let mercury = working_on(agent_with("Mercury", 0, 200.0, AgentState::Working), &zoom);
    let mars = agent_with("Mars", 1, 260.0, AgentState::Idle);
    let fake = Rc::new(FakeCommands::default());
    let model = model_with(vec![zoom], vec![mercury.clone(), mars.clone()], vec![]);
    let (window, state) = open_with_commands(cx, model, &fake, None);
    compact(cx, window, &state);
    assert_eq!(card_texts(cx, window), None, "no card before hovering");
    for (agent, shows, never) in [
        (&mercury, ["Mercury · working", "Fix zoom"], "Mars"),
        (&mars, ["Mars", "idle"], "Fix zoom"),
    ] {
        rest_on(cx, window, agent_marker_id(agent.id));
        let card = card_texts(cx, window).expect("the card shows");
        for text in shows {
            assert!(
                card.iter().any(|shown| shown == text),
                "{}'s card holds {text:?}: {card:?}",
                agent.name
            );
        }
        assert!(
            !card.iter().any(|shown| shown == never),
            "{}'s card holds {never:?}: {card:?}",
            agent.name
        );
    }
}

#[gpui_kit::test]
fn the_card_of_an_operation_s_agent_names_it(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Working);
    let mars = agent_with("Mars", 1, 260.0, AgentState::Idle);
    let model = connected(vec![mercury.clone(), mars.clone()], vec![]);
    let mut made = call(1, CallState::Started, CallStarter::Person);
    made.agent_id = Some(mercury.id);
    let actions = vec![
        Action::feature(PluginsAction::Loaded {
            plugins: vec![github_status()],
            tools: Vec::new(),
        }),
        Action::feature(OperationsAction::Read(OperationsRead {
            calls: Some(vec![made]),
            ..loaded()
        })),
    ];
    let fake = Rc::new(FakeCommands::default());
    let (window, _) = open_pane(
        cx,
        ShellOptions {
            model,
            actions,
            commands: Some(fake.clone()),
            connection_info: Some(fake_connection()),
            ..Default::default()
        },
    );

    rest_on(cx, window, agent_row_id(mercury.id));
    let card = card_texts(cx, window).unwrap_or_else(|| panic!("Mercury's card shows"));
    for text in ["Operation", "Triage this issue, on Issues 42"] {
        assert!(
            card.iter().any(|shown| shown == text),
            "the card holds {text:?}: {card:?}"
        );
    }
    let at = |text: &str| {
        card.iter()
            .position(|shown| shown == text)
            .unwrap_or_else(|| panic!("the card holds no {text:?}: {card:?}"))
    };
    assert!(
        at("Folder") < at("Operation"),
        "the Operation row comes after Folder: {card:?}"
    );
    rest_on(cx, window, agent_row_id(mars.id));
    let card = card_texts(cx, window).unwrap_or_else(|| panic!("Mars's card shows"));
    assert!(
        card.iter().any(|shown| shown == "Mars"),
        "Mars's card shows: {card:?}"
    );
    assert!(
        !card.iter().any(|shown| shown == "Operation"),
        "another agent's card names an operation: {card:?}"
    );
}

/// The texts painted inside the element `id` in the last frame.
fn shown_within(window: &gpui_kit::Window, id: &ElementId) -> Vec<String> {
    texts_within(window, id)
        .into_iter()
        .map(|(text, _)| text)
        .collect()
}

/// Asserts that the status dot inside `item` holds the circle's look for
/// `fill`, and paints `token` a quarter of its height below its centre.
fn assert_dot(window: &mut gpui_kit::Window, item: ElementId, fill: DotFill, token: Background) {
    let look = dot_look_id(RuntimeShape::Circle, fill);
    assert!(
        window
            .within(item.clone())
            .within(STATUS_DOT_ID)
            .try_find(look.clone())
            .is_some(),
        "{item:?}: the dot holds {look:?}"
    );
    let dot = window.within(item.clone()).find(STATUS_DOT_ID).bounds();
    assert_eq!(
        paint_at(window, below_centre(dot)),
        token,
        "{item:?}: the dot's paint below its centre"
    );
}

/// `text_sm` and `text_xs`, in rems: the sizes of a row's name and of its
/// program's words.
const TEXT_SM: f32 = 0.875;
const TEXT_XS: f32 = 0.75;

/// How wide `text` is in one run of the theme's font at `rems` of the
/// window's rem size: its width when nothing cuts it.
fn run_width(window: &gpui_kit::Window, cx: &gpui_kit::App, text: &str, rems: f32) -> Pixels {
    let mut style = window.text_style();
    style.font_family = cx.theme().font_family.clone();
    window
        .text_system()
        .shape_line(
            text.to_owned().into(),
            window.rem_size() * rems,
            &[style.to_run(text.len())],
            None,
        )
        .width
}

#[gpui_kit::test]
fn a_held_programs_name_sits_after_the_agents_and_a_done_agent_is_blocked(cx: &mut TestAppContext) {
    let mut mercury = agent_with("Mercury", 0, 200.0, AgentState::Done);
    mercury.program = AgentProgram::Agy;
    mercury.isolation = Isolation::Container; // a mark, to pin the order against
    let status = |agy: ProgramStatus| {
        status_of(vec![
            program_entry(AgentProgram::ClaudeCode, ProgramState::Ok),
            agy,
        ])
    };
    let mut model = connected(vec![mercury.clone()], vec![]);
    model.apply(Action::ProgramsLoaded(status(program_entry(
        AgentProgram::Agy,
        ProgramState::Ok,
    ))));
    let fake = Rc::new(FakeCommands::default());
    let (window, state) = open_with_commands(cx, model, &fake, None);
    // Room for the name, "agy (held)" and the mark whole on line 1.
    state.update(cx, |state, cx| state.set_left_expanded_width(px(280.), cx));
    let native = dark_native();
    let row = agent_row_id(mercury.id);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        // Done: yellow. agy runs and the defaults are not read, so line 1
        // draws no program.
        let warn = token_background(&native, "status-warn");
        assert_dot(window, row.clone(), DotFill::Half, warn);
        assert!(window.try_find(agent_program_id(mercury.id)).is_none());
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));

    // agy is held after the pane's first frame: read in the frame the app
    // drew by itself.
    let held_agy = held(
        program_entry(AgentProgram::Agy, ProgramState::Ok),
        HoldReason::Refused,
        None,
    );
    state.update(cx, |state, cx| {
        state.dispatch(Action::ProgramsLoaded(status(held_agy)), cx)
    });
    as_drawn(cx, window, |window, _| {
        // Done while its program is held: blocked, red and cut across.
        let error = token_background(&native, "status-error");
        assert_dot(window, row.clone(), DotFill::Split, error);
        assert_eq!(
            shown_within(window, &agent_program_id(mercury.id)),
            ["agy (held)"]
        );
        let name = window.find(agent_name_id(mercury.id)).bounds();
        let program = window.find(agent_program_id(mercury.id)).bounds();
        let mark = window
            .find(agent_mark_id(mercury.id, AgentMark::Container))
            .bounds();
        assert!(name.right() <= program.left(), "the program after the name");
        assert!(
            program.right() <= mark.left(),
            "the program before the marks"
        );
    });
    rest_on(cx, window, row);
    let texts = card_texts(cx, window).unwrap_or_else(|| panic!("a card"));
    assert_eq!(
        texts.last().map(String::as_str),
        Some("agy is held: it refused its sign-in.")
    );
}

#[gpui_kit::test]
fn a_warned_program_is_named_in_its_label_and_blocks_an_idle_agent(cx: &mut TestAppContext) {
    let mercury = Agent {
        program: AgentProgram::Agy,
        ..agent_with("Mercury", 0, 200.0, AgentState::Working)
    };
    let venus = Agent {
        program: AgentProgram::Codex,
        ..agent_with("Venus", 1, 260.0, AgentState::Idle)
    };
    let status = |agy: ProgramStatus| {
        status_of(vec![
            program_entry(AgentProgram::ClaudeCode, ProgramState::Ok),
            agy,
            program_entry(AgentProgram::Codex, ProgramState::Unsupported),
        ])
    };
    let held_agy = held(
        program_entry(AgentProgram::Agy, ProgramState::Ok),
        HoldReason::Refused,
        None,
    );
    let mut model = connected(vec![mercury.clone(), venus.clone()], vec![]);
    // Claude Code is the default: agy and Codex are drawn on their rows.
    model.apply(Action::AgentDefaultsLoaded(AgentDefaults::default()));
    model.apply(Action::ProgramsLoaded(status(held_agy)));
    let fake = Rc::new(FakeCommands::default());
    let (window, state) = open_with_commands(cx, model, &fake, None);
    let native = dark_native();
    let ok = token_background(&native, "status-ok");
    let error = token_background(&native, "status-error");
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        // Working while its program is held: still green; line 1 says why.
        assert_dot(window, agent_row_id(mercury.id), DotFill::Solid, ok);
        assert_eq!(
            shown_within(window, &agent_program_id(mercury.id)),
            ["agy (held)"]
        );
        assert_eq!(
            window.find(agent_row_id(mercury.id)).label(),
            Some("Mercury, agy is held, working")
        );
        // Idle while its program cannot run: blocked.
        assert_dot(window, agent_row_id(venus.id), DotFill::Split, error);
        assert_eq!(
            shown_within(window, &agent_program_id(venus.id)),
            ["Codex (cannot run)"]
        );
        assert_eq!(
            window.find(agent_row_id(venus.id)).label(),
            Some("Venus, Codex cannot run, idle")
        );
        // No mark: the program's words are one line-1 gap after the name.
        for agent in [&mercury, &venus] {
            let name = window.find(agent_name_id(agent.id)).bounds();
            let program = window.find(agent_program_id(agent.id)).bounds();
            let gap = f32::from(program.left() - name.right());
            assert!(
                (gap - 6.).abs() <= 0.5,
                "{}: the program starts {gap} px after the name",
                agent.name
            );
        }
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));

    // agy runs again, still not the default: its name alone, muted, in the
    // frame the app drew by itself.
    let fine_agy = program_entry(AgentProgram::Agy, ProgramState::Ok);
    state.update(cx, |state, cx| {
        state.dispatch(Action::ProgramsLoaded(status(fine_agy)), cx)
    });
    as_drawn(cx, window, |window, _| {
        assert_eq!(shown_within(window, &agent_program_id(mercury.id)), ["agy"]);
        assert_eq!(
            window.find(agent_row_id(mercury.id)).label(),
            Some("Mercury, agy, working")
        );
        assert_dot(window, agent_row_id(mercury.id), DotFill::Solid, ok);
    });

    // The blocked agent's compact marker draws the same dot, in the frame
    // the app drew once the pane was made compact.
    state.update(cx, |state, cx| {
        state.set_left_pane_mode(LeftPaneMode::Compact, cx)
    });
    as_drawn(cx, window, |window, _| {
        assert_dot(window, agent_marker_id(venus.id), DotFill::Split, error);
    });
}

/// What a row's line 1 draws besides its dot and its name: the program's
/// words (whole, or its warning alone), and whether its mark is drawn.
#[derive(Debug, Clone, PartialEq, Eq)]
struct LineOne {
    program: Option<String>,
    mark: bool,
}

/// An agent of a walk down the pane's widths, with what its line 1 can
/// draw: its program's words whole, its warning alone (`None` for a program
/// that is fine) and its mark.
struct Walked {
    agent: Agent,
    words: &'static str,
    warning: Option<&'static str>,
    mark: AgentMark,
}

/// The gap between line 1's parts (`gap_1p5`), in rems.
const LINE_GAP: f32 = 0.375;
/// A row's status dot, in px.
const ROW_DOT: f32 = 8.;

/// Six agents with a mark each. Five have names longer than 4 rem: agy held
/// in a container, in Strands Box and in Docker Sandboxes; Codex, the
/// runtime's default, which cannot run, in a container; and Claude Code,
/// fine and not the default, in a container. The sixth, agy held in a
/// container, has a two-letter name, under 2 rem at every text size, so
/// its floors are its own width.
fn walked() -> Vec<Walked> {
    let contained = |name: &str, minutes: i64, program: AgentProgram| Agent {
        program,
        isolation: Isolation::Container,
        ..agent_with(name, minutes, 200.0, AgentState::Idle)
    };
    let sandboxed = |name: &str, minutes: i64, provider: SandboxKind| Agent {
        program: AgentProgram::Agy,
        sandbox: Some(AgentSandbox {
            provider,
            policy: None,
        }),
        ..agent_with(name, minutes, 200.0, AgentState::Idle)
    };
    let walked = |agent, words, warning, mark| Walked {
        agent,
        words,
        warning,
        mark,
    };
    let held_alone = Some("(held)");
    vec![
        walked(
            contained("Andromeda-1", 0, AgentProgram::Agy),
            "agy (held)",
            held_alone,
            AgentMark::Container,
        ),
        walked(
            contained("Andromeda-2", 1, AgentProgram::Codex),
            "Codex (cannot run)",
            Some("(cannot run)"),
            AgentMark::Container,
        ),
        walked(
            sandboxed("Andromeda-3", 2, SandboxKind::StrandsBox),
            "agy (held)",
            held_alone,
            AgentMark::StrandsBox,
        ),
        walked(
            sandboxed("Andromeda-4", 3, SandboxKind::DockerSandboxes),
            "agy (held)",
            held_alone,
            AgentMark::DockerSandboxes,
        ),
        walked(
            contained("Andromeda-5", 4, AgentProgram::ClaudeCode),
            "Claude Code",
            None,
            AgentMark::Container,
        ),
        walked(
            contained("Io", 5, AgentProgram::Agy),
            "agy (held)",
            held_alone,
            AgentMark::Container,
        ),
    ]
}

/// Opens the pane on `rows`' agents at `scale`, Codex the runtime's
/// default: agy is held and Codex cannot run.
fn open_walk(
    cx: &mut TestAppContext,
    rows: &[Walked],
    scale: f32,
) -> (WindowHandle<Root>, Entity<ShellState>) {
    let mut model = connected(rows.iter().map(|row| row.agent.clone()).collect(), vec![]);
    model.apply(Action::AgentDefaultsLoaded(AgentDefaults {
        program: AgentProgram::Codex,
        ..AgentDefaults::default()
    }));
    model.apply(Action::ProgramsLoaded(status_of(vec![
        program_entry(AgentProgram::ClaudeCode, ProgramState::Ok),
        held(
            program_entry(AgentProgram::Agy, ProgramState::Ok),
            HoldReason::Refused,
            None,
        ),
        program_entry(AgentProgram::Codex, ProgramState::Unsupported),
    ])));
    let fake = Rc::new(FakeCommands::default());
    let (window, state) = open_with_commands(cx, model, &fake, None);
    state.update(cx, |state, cx| {
        let mut settings = state.appearance_settings().clone();
        settings.text_scale = f64::from(scale);
        state.set_appearance(settings, cx);
    });
    cx.run_until_parked();
    (window, state)
}

/// What `row`'s line 1 draws as it narrows, widest first, each with the
/// width of line 1 it needs: the dot, then each part one gap after the one
/// before, the name at its least (whole beside the program's words, then
/// min(its width, 4 rem) beside the warning and the mark, then min(its
/// width, 2 rem) beside the warning), and last the name alone. Each text
/// takes its shaped width in the theme's font, rounded up as its box is.
fn stages_of(window: &gpui_kit::Window, cx: &gpui_kit::App, row: &Walked) -> Vec<(LineOne, f32)> {
    let rem = f32::from(window.rem_size());
    let gap = LINE_GAP * rem;
    let boxed = |text: &str, size: f32| f32::from(run_width(window, cx, text, size)).ceil();
    let name = boxed(&row.agent.name, TEXT_SM);
    let words = gap + boxed(row.words, TEXT_XS);
    let warning = row.warning.map_or(0., |alone| gap + boxed(alone, TEXT_XS));
    let mark = gap + boxed(row.mark.label(), TEXT_XS);
    let start = ROW_DOT + gap;
    let alone = row.warning.map(str::to_owned);
    let stage = |program: Option<String>, marked: bool| LineOne {
        program,
        mark: marked,
    };
    vec![
        (
            stage(Some(row.words.to_owned()), true),
            start + name + words + mark,
        ),
        (
            stage(alone.clone(), true),
            start + name.min(4. * rem) + warning + mark,
        ),
        (stage(alone, false), start + name.min(2. * rem) + warning),
        (stage(None, false), 0.),
    ]
}

/// The width of line 1 of `agent`'s row: from its dot's left edge to the
/// row's right edge, less the row's 1 px border and its right padding
/// (0.5 rem).
fn line_one_width(window: &mut gpui_kit::Window, agent: AgentId) -> f32 {
    let row = window.find(agent_row_id(agent)).bounds();
    let dot = window
        .within(agent_row_id(agent))
        .find(STATUS_DOT_ID)
        .bounds();
    f32::from(row.right() - dot.left()) - 1. - 0.5 * f32::from(window.rem_size())
}

/// What line 1 of `row`'s agent draws, read from the elements drawn (a
/// part's text is listed even when its box is 0 px wide).
fn line_one(window: &mut gpui_kit::Window, row: &Walked) -> LineOne {
    let id = row.agent.id;
    let program = window
        .try_find(agent_program_id(id))
        .is_some()
        .then(|| shown_within(window, &agent_program_id(id)).concat());
    let mark = window.try_find(agent_mark_id(id, row.mark)).is_some();
    LineOne { program, mark }
}

/// Each part `drawn` holds is whole: at least as wide as its words in one
/// run, with float slack only (a label narrower than its words is cut). The
/// name is whole beside the program's words, else at least its floor less
/// 1 px: min(its width, 4 rem) beside the mark, min(its width, 2 rem)
/// beside the warning alone.
fn assert_parts_whole(
    window: &mut gpui_kit::Window,
    cx: &gpui_kit::App,
    row: &Walked,
    drawn: &LineOne,
    what: &str,
) {
    let id = row.agent.id;
    let rem = f32::from(window.rem_size());
    let name_run = f32::from(run_width(window, cx, &row.agent.name, TEXT_SM));
    let mark_run = f32::from(run_width(window, cx, row.mark.label(), TEXT_XS));
    let words_run = drawn
        .program
        .as_deref()
        .map(|text| f32::from(run_width(window, cx, text, TEXT_XS)));
    let width = |window: &mut gpui_kit::Window, element: ElementId| {
        f32::from(window.find(element).bounds().size.width)
    };
    if let Some(run) = words_run {
        let drawn = width(window, agent_program_id(id));
        assert!(
            drawn >= run - 0.01,
            "{what}: the words are {drawn} of {run}"
        );
    }
    if drawn.mark {
        let drawn = width(window, agent_mark_id(id, row.mark));
        assert!(
            drawn >= mark_run - 0.01,
            "{what}: the mark is {drawn} of {mark_run}"
        );
    }
    let least = if drawn.program.as_deref() == Some(row.words) {
        name_run - 0.01
    } else if drawn.mark {
        name_run.ceil().min(4. * rem) - 1.
    } else if drawn.program.is_some() {
        name_run.ceil().min(2. * rem) - 1.
    } else {
        0.
    };
    let name = width(window, agent_name_id(id));
    assert!(name >= least, "{what}: the name is {name}, under {least}");
}

/// Walks the pane at `scale` from wider than any row's whole line 1 down to
/// its narrowest, two pixels at a time. At each width each row draws the first
/// of its stages ([`stages_of`]) whose need fits (where line 1 is more than
/// 1.5 px from every need: boxes are rounded), whole
/// ([`assert_parts_whole`]). Over the walk each row draws its stages in
/// their order, each once: no part leaves out of turn, and none comes back.
fn assert_line_one_s_parts_leave_in_order(cx: &mut TestAppContext, scale: f32) {
    let rows = walked();
    let (window, state) = open_walk(cx, &rows, scale);
    let mut stages = Vec::new();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.rem_size(), px(16. * scale), "the text scale");
        stages = rows.iter().map(|row| stages_of(window, cx, row)).collect();
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
    // Around line 1 a row has its two 1 px borders, its 3 px accent bar, the
    // gap after it and its right padding (0.5 rem each).
    let widest = stages.iter().map(|row| row[0].1).fold(0., f32::max);
    let mut width = (widest + 5. + 16. * scale).ceil() + 2.;
    let mut seen: Vec<Vec<LineOne>> = vec![Vec::new(); rows.len()];
    // Each row's line 1 at the narrowest width walked.
    let mut last = vec![0_f32; rows.len()];
    while width >= f32::from(MIN_LEFT_PANE_WIDTH) {
        state.update(cx, |state, cx| state.set_left_expanded_width(px(width), cx));
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            let pane = window.find(LEFT_PANE_ID).bounds().size.width;
            assert_eq!(pane, px(width), "the pane is drawn as wide as asked");
            for (((row, stages), seen), last) in
                rows.iter().zip(&stages).zip(&mut seen).zip(&mut last)
            {
                let line = line_one_width(window, row.agent.id);
                *last = line;
                let drawn = line_one(window, row);
                let what = format!("{} at line 1 {line} px", row.agent.name);
                if stages.iter().all(|(_, need)| (line - need).abs() > 1.5) {
                    let first = stages.iter().find(|(_, need)| *need <= line);
                    assert_eq!(Some(&drawn), first.map(|(stage, _)| stage), "{what}");
                }
                assert_parts_whole(window, cx, row, &drawn, &what);
                if seen.last() != Some(&drawn) {
                    seen.push(drawn);
                }
            }
        })
        .unwrap_or_else(|e| panic!("the window: {e}"));
        width -= 2.;
    }
    // The walk ends at MIN_LEFT_PANE_WIDTH, so each row's last stage must
    // fit the line 1 that floor leaves: Io's name alone is drawn once line 1
    // is under about 81 px at 100% text, and the floor gives about 79 to 80.
    // A larger MIN_LEFT_PANE_WIDTH turns this red with no stage out of turn.
    for (((row, stages), seen), last) in rows.iter().zip(&stages).zip(&seen).zip(&last) {
        let mut order: Vec<LineOne> = stages.iter().map(|(stage, _)| stage.clone()).collect();
        order.dedup();
        let needs: Vec<f32> = stages.iter().map(|(_, need)| *need).collect();
        assert_eq!(
            seen,
            &order,
            "{}: line 1 as it narrowed. Each stage is drawn from the width of line 1 it needs, \
             {needs:?} px; the walk ended at MIN_LEFT_PANE_WIDTH ({} px), with line 1 {last} px",
            row.agent.name,
            f32::from(MIN_LEFT_PANE_WIDTH)
        );
    }
}

#[gpui_kit::test]
fn as_line_1_narrows_its_parts_leave_in_order_and_none_comes_back(cx: &mut TestAppContext) {
    assert_line_one_s_parts_leave_in_order(cx, 1.);
}

#[gpui_kit::test]
fn at_the_largest_text_line_1_s_parts_leave_in_order_too(cx: &mut TestAppContext) {
    assert_line_one_s_parts_leave_in_order(cx, 1.5);
}

#[gpui_kit::test]
fn the_card_draws_its_programs_note_above_its_warning(cx: &mut TestAppContext) {
    let mercury = Agent {
        program: AgentProgram::Agy,
        ..agent_with("Mercury", 0, 200.0, AgentState::Idle)
    };
    let agy = held(
        program_entry(AgentProgram::Agy, ProgramState::UnknownVersion),
        HoldReason::Limit,
        None,
    );
    let mut model = connected(vec![mercury.clone()], vec![]);
    model.apply(Action::ProgramsLoaded(status_of(vec![
        program_entry(AgentProgram::ClaudeCode, ProgramState::Ok),
        agy,
    ])));
    let fake = Rc::new(FakeCommands::default());
    let (window, _) = open_with_commands(cx, model, &fake, None);
    rest_on(cx, window, agent_row_id(mercury.id));
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let text_of = |window: &gpui_kit::Window, id: &'static str| -> Vec<String> {
            texts_within(window, &ElementId::from(id))
                .into_iter()
                .map(|(text, _)| text)
                .collect()
        };
        assert_eq!(
            text_of(window, AGENT_CARD_NOTE_ID),
            ["agy did not say its version; Helmsmith runs it anyway."]
        );
        assert_eq!(
            text_of(window, AGENT_CARD_WARNING_ID),
            ["agy is held: its usage limit is reached."]
        );
        let note = window.find(AGENT_CARD_NOTE_ID).bounds();
        let warning = window.find(AGENT_CARD_WARNING_ID).bounds();
        assert!(note.bottom() <= warning.top(), "the note above the warning");
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
}

#[gpui_kit::test]
fn without_a_repository_new_agent_is_disabled_and_its_line_opens_source_repositories(
    cx: &mut TestAppContext,
) {
    let fake = Rc::new(FakeCommands::default());
    let (window, shell) = open_shell_options(
        cx,
        ShellOptions {
            model: with_programs(connected(vec![], vec![])),
            commands: Some(fake.clone()),
            ..Default::default()
        },
        (1200., 800.),
    );
    let dock = shell.read_with(cx, |shell, _| shell.dock().clone());
    let open = |cx: &mut TestAppContext| {
        dock.read_with(cx, |dock, _| dock.is_dock_open(DockPlacement::Right))
    };
    // Hide the right dock first.
    click(cx, window, RailEntry::Settings.element_id());
    assert!(!open(cx));

    assert!(disabled(cx, window, NEW_AGENT_ID));
    assert!(disabled(cx, window, NEW_AGENT_PROGRAM_ID));
    assert_eq!(
        name_of(cx, window, NEW_AGENT_ID).as_deref(),
        Some(NEW_AGENT_LABEL)
    );
    assert_eq!(
        description_of(cx, window, NEW_AGENT_ID).as_deref(),
        Some(NEED_REPO_TEXT)
    );
    assert_eq!(
        label_of(cx, window, NEW_AGENT_NOTE_ID).as_deref(),
        Some(NEED_REPO_TEXT)
    );
    click(cx, window, NEW_AGENT_ID);
    assert!(fake.creates.borrow().is_empty());
    assert_eq!(notice(cx, window), None, "a disabled button says nothing");
    assert!(!open(cx), "the dock stays hidden");

    click(cx, window, NEW_AGENT_NOTE_ID);
    assert!(open(cx), "the Settings dock is shown");
    assert_eq!(notice(cx, window), None, "the line is the hint");
    assert!(fake.creates.borrow().is_empty());
}

#[gpui_kit::test]
fn one_repository_creates_once_even_when_clicked_twice_quickly(cx: &mut TestAppContext) {
    let only = repo("/src/app", 0);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) =
        open_with_commands(cx, connected(vec![], vec![only.clone()]), &fake, None);

    cx.update_window(window.into(), |_, window, cx| {
        window.click(NEW_AGENT_ID, cx);
        window.click(NEW_AGENT_ID, cx);
        window.double_click(NEW_AGENT_ID, cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(*fake.creates.borrow(), [only.id], "exactly one create");
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find(NEW_AGENT_ID).disabled(),
            Some(true),
            "disabled while the create runs"
        );
    })
    .unwrap();

    // The daemon answers; the agent itself arrives later as an event.
    let created = agent_with("Mercury", 5, 200.0, AgentState::Idle);
    fake.answer_create(Ok(created.clone()));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_ne!(window.find(NEW_AGENT_ID).disabled(), Some(true));
        assert!(
            window.try_find(agent_row_id(created.id)).is_none(),
            "not inserted locally"
        );
    })
    .unwrap();
    assert_eq!(selected(cx, &state), None);

    agent_created(cx, &state, &created, 2);
    cx.run_until_parked();
    assert_eq!(
        selected(cx, &state),
        Some(created.id),
        "selected when it appears"
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find(agent_row_id(created.id)).selected(), Some(true));
    })
    .unwrap();

    // A second create works once the first is done.
    cx.update_window(window.into(), |_, window, cx| {
        window.click(NEW_AGENT_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(fake.creates.borrow().len(), 2);
}

#[gpui_kit::test]
fn a_created_agent_does_not_take_the_selection_from_the_users_choice(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let only = repo("/src/app", 0);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) = open_with_commands(
        cx,
        connected(vec![mercury.clone()], vec![only.clone()]),
        &fake,
        None,
    );
    let venus = agent_with("Venus", 5, 260.0, AgentState::Idle);
    fake.create_results
        .borrow_mut()
        .push_back(Ok(venus.clone()));
    cx.update_window(window.into(), |_, window, cx| {
        window.click(NEW_AGENT_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    // The user picks Mercury before Venus shows up.
    cx.update_window(window.into(), |_, window, cx| {
        window.click(agent_row_id(mercury.id), cx)
    })
    .unwrap();
    agent_created(cx, &state, &venus, 2);
    cx.run_until_parked();
    assert_eq!(selected(cx, &state), Some(mercury.id));
}

#[gpui_kit::test]
fn new_agent_opens_the_created_agent_s_tab(cx: &mut TestAppContext) {
    let only = repo("/src/app", 0);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) =
        open_with_commands(cx, connected(vec![], vec![only.clone()]), &fake, None);
    let created = agent_with("Mercury", 5, 200.0, AgentState::Idle);
    fake.create_results
        .borrow_mut()
        .push_back(Ok(created.clone()));
    cx.update_window(window.into(), |_, window, cx| {
        window.click(NEW_AGENT_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    state.read_with(cx, |state, _| {
        assert!(state.model().tabs().is_empty(), "not before it appears");
    });

    agent_created(cx, &state, &created, 2);
    cx.run_until_parked();
    state.read_with(cx, |state, _| {
        assert_eq!(state.model().tabs(), [CenterTab::Chat(created.id)]);
        assert_eq!(
            state.model().active_tab(),
            Some(CenterTab::Chat(created.id))
        );
        assert_eq!(state.model().selected(), Some(created.id));
    });
}

#[gpui_kit::test]
fn new_agent_leaves_the_tabs_when_another_agent_was_chosen_meanwhile(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let only = repo("/src/app", 0);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) = open_with_commands(
        cx,
        connected(vec![mercury.clone()], vec![only.clone()]),
        &fake,
        None,
    );
    let venus = agent_with("Venus", 5, 260.0, AgentState::Idle);
    fake.create_results
        .borrow_mut()
        .push_back(Ok(venus.clone()));
    cx.update_window(window.into(), |_, window, cx| {
        window.click(NEW_AGENT_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.click(agent_row_id(mercury.id), cx)
    })
    .unwrap();
    agent_created(cx, &state, &venus, 2);
    cx.run_until_parked();
    state.read_with(cx, |state, _| {
        assert_eq!(state.model().tabs(), [CenterTab::Chat(mercury.id)]);
        assert_eq!(
            state.model().active_tab(),
            Some(CenterTab::Chat(mercury.id))
        );
        assert_eq!(state.model().selected(), Some(mercury.id));
    });
}

#[gpui_kit::test]
fn a_failed_create_shows_the_daemons_message(cx: &mut TestAppContext) {
    let only = repo("/src/app", 0);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) = open_with_commands(cx, connected(vec![], vec![only]), &fake, None);
    fake.create_results
        .borrow_mut()
        .push_back(Err(LinkError::Client(ClientError::Api {
            status: 409,
            code: "worktree_failed".into(),
            message: "cannot create the worktree: branch agent/mercury exists".into(),
        })));
    cx.update_window(window.into(), |_, window, cx| {
        window.click(NEW_AGENT_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        notice(cx, window).as_deref(),
        Some("cannot create the worktree: branch agent/mercury exists")
    );
    assert_eq!(
        status(cx, &state),
        Some((
            StatusKind::Error,
            "Could not create the agent: cannot create the worktree: branch agent/mercury exists"
                .into()
        ))
    );
    clear_status(cx, &state);

    fake.create_results
        .borrow_mut()
        .push_back(Err(LinkError::NotConnected));
    cx.update_window(window.into(), |_, window, cx| {
        window.click(NEW_AGENT_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        notice(cx, window).as_deref(),
        Some("Not connected to the daemon")
    );
    assert_eq!(
        status(cx, &state),
        None,
        "a connection failure sets no status"
    );
}

#[gpui_kit::test]
fn an_offline_shell_says_it_is_not_connected(cx: &mut TestAppContext) {
    // No link and no commands: nothing can create.
    let (window, shell) = open_shell(cx, connected(vec![], vec![repo("/src/app", 0)]));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(NEW_AGENT_ID, cx);
    })
    .unwrap();
    assert_eq!(notice(cx, window).as_deref(), Some(NOT_CONNECTED_TEXT));
    assert_eq!(status(cx, &state), None, "no link: no status");
}

#[gpui_kit::test]
fn new_agent_makes_the_agent_at_once_with_the_runtime_s_defaults(cx: &mut TestAppContext) {
    let (web, api) = (repo("/path/to/shop-web", 10), repo("/path/to/shop-api", 0));
    let notes = Repo {
        source_control: None,
        ..repo("/path/to/notes", -10)
    };
    let status = status_of(vec![
        held(
            program_entry(AgentProgram::ClaudeCode, ProgramState::Ok),
            HoldReason::Limit,
            None,
        ),
        program_entry(AgentProgram::Agy, ProgramState::Ok),
    ]);
    let fake = Rc::new(FakeCommands::default());
    // A container default: until now New agent opened its picker here.
    let model = connected_with(
        vec![web, notes, api.clone()],
        defaults_with(Isolation::Container),
        Some(status),
    );
    let (window, _) = open_with_commands(cx, model, &fake, None);
    assert!(
        !disabled(cx, window, NEW_AGENT_ID),
        "a held default program does not disable it"
    );
    click(cx, window, NEW_AGENT_ID);
    assert!(!menu_open(cx, window), "one click: no menu");
    assert_eq!(
        *fake.creates.borrow(),
        [api.id],
        "the oldest with source control"
    );
    assert_eq!(*fake.isolations.borrow(), [None]);
    assert_eq!(*fake.sandboxes.borrow(), [None]);
    assert_eq!(*fake.programs.borrow(), [None]);
}

#[gpui_kit::test]
fn new_agent_uses_the_repository_last_chosen_in_its_menu_on_this_runtime(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let store = AppStateStore::new(home.path());
    let (older, newer) = (repo("/path/to/shop-api", 0), repo("/path/to/shop-web", 10));
    let chosen = AppState {
        last_agent_repo_id: Some(older.id),
        ..Default::default()
    };
    store
        .save_key(&chosen, AppStateKey::LastAgentRepoId)
        .unwrap();
    let fake = Rc::new(FakeCommands::default());
    let model = with_programs(connected(vec![], vec![newer.clone(), older.clone()]));
    let (window, state) = open_with_commands(cx, model, &fake, Some(store.clone()));
    click(cx, window, NEW_AGENT_PROGRAM_ID);
    with_window(cx, window, |window, _| {
        let first = window
            .within("popup-menu")
            .find(program_repo_choice_id(AgentProgram::ClaudeCode, 0));
        assert_eq!(
            (first.role(), first.label()),
            (Some(Role::Group), Some("shop-api, /path/to/shop-api")),
            "the last chosen first, as a named node"
        );
    });
    click(
        cx,
        window,
        program_repo_choice_id(AgentProgram::ClaudeCode, 1),
    );
    assert_eq!(*fake.creates.borrow(), [newer.id]);
    assert_eq!(
        state.read_with(cx, |state, _| state.last_agent_repo_id()),
        Some(newer.id)
    );
    assert_eq!(
        state.read_with(cx, |state, _| state.last_repo_id()),
        Some(newer.id),
        "the key its other readers read is written as before"
    );
    assert_eq!(store.load().last_agent_repo_id, Some(newer.id), "saved");
    assert!(!menu_open(cx, window), "the chooser closed");
    fake.answer_create(Ok(agent_with("Mercury", 5, 200.0, AgentState::Idle)));
    cx.run_until_parked();
    click(cx, window, NEW_AGENT_ID);
    assert_eq!(
        *fake.creates.borrow(),
        [newer.id, newer.id],
        "the label follows the last choice, not the oldest"
    );
}

#[gpui_kit::test]
fn new_agent_does_not_follow_feedback_or_a_new_intent_s_repository(cx: &mut TestAppContext) {
    let (web, meta, api) = (
        repo("/path/to/shop-web", 0),
        repo("/path/to/shop-meta", 5),
        repo("/path/to/shop-api", 10),
    );
    let fake = Rc::new(FakeCommands::default());
    let model = with_programs(connected(vec![], vec![api, meta.clone(), web.clone()]));
    let (window, state) = open_with_commands(cx, model, &fake, None);
    // What a feedback's submission does: it remembers the repository the daemon named, META by
    // default.
    state.update(cx, |state, _| state.set_last_repo_id(meta.id));
    click(cx, window, NEW_AGENT_ID);
    assert_eq!(
        *fake.creates.borrow(),
        [web.id],
        "the oldest with source control, not META"
    );
    assert_eq!(
        state.read_with(cx, |state, _| state.last_agent_repo_id()),
        None,
        "one click writes nothing"
    );
}

#[gpui_kit::test]
fn new_agent_follows_the_connection(cx: &mut TestAppContext) {
    let web = repo("/path/to/shop-web", 0);
    let mut model = ShellModel::new();
    // Still connecting.
    model.apply(Action::Snapshot {
        agents: vec![],
        repos: vec![web],
        latest_seq: 1,
    });
    let fake = Rc::new(FakeCommands::default());
    let (window, state) = open_with_commands(cx, model, &fake, None);
    assert!(disabled(cx, window, NEW_AGENT_ID));
    assert!(disabled(cx, window, NEW_AGENT_PROGRAM_ID));
    assert_eq!(
        description_of(cx, window, NEW_AGENT_ID).as_deref(),
        Some(NOT_CONNECTED_TEXT)
    );
    assert_eq!(
        label_of(cx, window, NEW_AGENT_NOTE_ID).as_deref(),
        Some(NOT_CONNECTED_TEXT)
    );
    state.update(cx, |state, cx| {
        state.dispatch(Action::ConnectionChanged(Connection::Connected), cx)
    });
    frame(cx, window);
    assert!(
        !disabled(cx, window, NEW_AGENT_ID),
        "enabled once connected"
    );
    assert!(!drawn(cx, window, NEW_AGENT_NOTE_ID));
    assert_eq!(description_of(cx, window, NEW_AGENT_ID), None);
}

#[gpui_kit::test]
fn in_the_compact_strip_new_agent_stays_enabled_and_its_click_says_why(cx: &mut TestAppContext) {
    // Connected, with no repository.
    let fake = Rc::new(FakeCommands::default());
    let (window, shell) = open_shell_options(
        cx,
        ShellOptions {
            model: with_programs(connected(vec![], vec![])),
            commands: Some(fake.clone()),
            ..Default::default()
        },
        (1200., 800.),
    );
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    let dock = shell.read_with(cx, |shell, _| shell.dock().clone());
    let open = |cx: &mut TestAppContext| {
        dock.read_with(cx, |dock, _| dock.is_dock_open(DockPlacement::Right))
    };
    click(cx, window, RailEntry::Settings.element_id());
    assert!(!open(cx), "the right dock hidden first");
    compact(cx, window, &state);
    assert!(!disabled(cx, window, NEW_AGENT_ID));
    assert_eq!(
        description_of(cx, window, NEW_AGENT_ID).as_deref(),
        Some(NEW_AGENT_LABEL),
        "its tooltip, as while no create runs"
    );
    assert!(!drawn(cx, window, NEW_AGENT_NOTE_ID));
    assert!(disabled(cx, window, NEW_AGENT_PROGRAM_ID));
    click(cx, window, NEW_AGENT_ID);
    assert_eq!(notice(cx, window).as_deref(), Some(NEED_REPO_TEXT));
    assert!(open(cx), "the Settings dock is shown");
    assert!(fake.creates.borrow().is_empty());

    // Still connecting, with a repository.
    let mut model = ShellModel::new();
    model.apply(Action::Snapshot {
        agents: vec![],
        repos: vec![repo("/path/to/shop-web", 0)],
        latest_seq: 1,
    });
    let fake = Rc::new(FakeCommands::default());
    let (window, state) = open_with_commands(cx, model, &fake, None);
    compact(cx, window, &state);
    assert!(!disabled(cx, window, NEW_AGENT_ID));
    click(cx, window, NEW_AGENT_ID);
    assert_eq!(notice(cx, window).as_deref(), Some(NOT_CONNECTED_TEXT));
    assert!(fake.creates.borrow().is_empty());
}

#[gpui_kit::test]
fn one_click_shows_the_daemon_s_sentence_for_a_repository_it_cannot_use(cx: &mut TestAppContext) {
    let fake = Rc::new(FakeCommands::default());
    let (window, state) = open_with_commands(
        cx,
        connected(vec![], vec![repo("/path/to/shop-web", 0)]),
        &fake,
        None,
    );
    let sentence = "shop-web cannot be used: its folder is gone.";
    fake.create_results
        .borrow_mut()
        .push_back(Err(refusal("repository_unusable", sentence)));
    click(cx, window, NEW_AGENT_ID);
    assert_eq!(notice(cx, window).as_deref(), Some(sentence));
    assert_eq!(
        status(cx, &state),
        Some((
            StatusKind::Error,
            format!("Could not create the agent: {sentence}")
        ))
    );
}

/// The shell on a connected model with `repos` and `defaults`, its creates held by the fake
/// until answered; its left pane compact when `compact_strip`.
fn open_making(
    cx: &mut TestAppContext,
    repos: Vec<Repo>,
    defaults: AgentDefaults,
    compact_strip: bool,
) -> (WindowHandle<Root>, Rc<FakeCommands>) {
    let fake = Rc::new(FakeCommands::default());
    let (window, state) =
        open_with_commands(cx, connected_with(repos, defaults, None), &fake, None);
    if compact_strip {
        compact(cx, window, &state);
    }
    (window, fake)
}

#[gpui_kit::test]
fn while_new_agent_makes_working_copies_its_line_says_so(cx: &mut TestAppContext) {
    let two = || vec![repo("/path/to/shop-web", 0), repo("/path/to/shop-api", 1)];
    let worktree = || defaults_with(Isolation::Worktree);
    let (window, fake) = open_making(cx, two(), worktree(), false);
    click(cx, window, NEW_AGENT_ID);
    assert_eq!(
        label_of(cx, window, NEW_AGENT_NOTE_ID).as_deref(),
        Some(MAKING_COPIES_TEXT)
    );
    fake.answer_create(Ok(agent_with("Mercury", 5, 200.0, AgentState::Idle)));
    cx.run_until_parked();
    assert!(
        !drawn(cx, window, NEW_AGENT_NOTE_ID),
        "the answer takes it away"
    );

    // No line while a held create makes no set, or a set of one copy.
    let (window, fake) = open_making(cx, two(), defaults_with(Isolation::Container), false);
    click(cx, window, NEW_AGENT_ID);
    assert_eq!(fake.creates.borrow().len(), 1);
    assert!(!drawn(cx, window, NEW_AGENT_NOTE_ID), "a container");
    let notes = Repo {
        source_control: None,
        ..repo("/path/to/notes", 1)
    };
    let (window, fake) = open_making(
        cx,
        vec![repo("/path/to/shop-web", 0), notes],
        worktree(),
        false,
    );
    click(cx, window, NEW_AGENT_ID);
    assert_eq!(fake.creates.borrow().len(), 1);
    assert!(!drawn(cx, window, NEW_AGENT_NOTE_ID), "a set of one copy");

    // Compact: its tooltip says it.
    let (window, fake) = open_making(cx, two(), worktree(), true);
    click(cx, window, NEW_AGENT_ID);
    assert_eq!(
        description_of(cx, window, NEW_AGENT_ID).as_deref(),
        Some(MAKING_COPIES_TEXT)
    );
    fake.answer_create(Ok(agent_with("Mercury", 5, 200.0, AgentState::Idle)));
    cx.run_until_parked();
    assert_eq!(
        description_of(cx, window, NEW_AGENT_ID).as_deref(),
        Some(NEW_AGENT_LABEL)
    );
}

/// Right-clicks the item `id`, chooses "Close agent", and lets the
/// confirmation open.
fn ask_to_close(cx: &mut TestAppContext, window: WindowHandle<Root>, id: ElementId) {
    cx.update_window(window.into(), |_, window, cx| window.right_click(id, cx))
        .unwrap();
    // The context menu is built after the event, deferred.
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let item = window.find_by_label(CLOSE_AGENT_LABEL).bounds().center();
        window.pointer_down(item, MouseButton::Left, cx);
        window.pointer_up(item, MouseButton::Left, cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
}

fn dialog_open(cx: &mut TestAppContext, window: WindowHandle<Root>) -> bool {
    let mut open = false;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        open = window.has_active_dialog(cx);
    })
    .unwrap();
    open
}

#[gpui_kit::test]
fn the_close_confirmation_names_the_agent_and_enter_cancels(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) =
        open_with_commands(cx, connected(vec![mercury.clone()], vec![]), &fake, None);

    ask_to_close(cx, window, agent_row_id(mercury.id));
    assert!(dialog_open(cx, window), "a confirmation is showing");
    cx.update_window(window.into(), |_, window, cx| {
        assert_eq!(
            window.find(CLOSE_TITLE_ID).value(),
            Some("Close Mercury?"),
            "the title names the agent"
        );
        assert_eq!(
            window.find(CANCEL_CLOSE_ID).focused(),
            Some(true),
            "Cancel is the default"
        );
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(fake.closes.borrow().is_empty(), "Enter closes nothing");
    assert!(
        !dialog_open(cx, window),
        "Enter dismissed the dialog, like Cancel"
    );

    // Escape and Cancel dismiss too.
    ask_to_close(cx, window, agent_row_id(mercury.id));
    cx.update_window(window.into(), |_, window, cx| window.press("escape", cx))
        .unwrap();
    cx.run_until_parked();
    assert!(!dialog_open(cx, window));
    ask_to_close(cx, window, agent_row_id(mercury.id));
    cx.update_window(window.into(), |_, window, cx| {
        window.click(CANCEL_CLOSE_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert!(!dialog_open(cx, window));
    assert!(fake.closes.borrow().is_empty(), "nothing closed");
    assert_eq!(
        state.read_with(cx, |state, _| state.model().agents().len()),
        1
    );
}

#[gpui_kit::test]
fn closing_an_in_place_agent_does_not_speak_of_a_worktree(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let venus = Agent {
        branch: None,
        worktree_path: "/src/plain folder".into(),
        ..agent_with("Venus", 1, 60.0, AgentState::Idle)
    };
    assert!(venus.works_in_place() && !mercury.works_in_place());
    let fake = Rc::new(FakeCommands::default());
    let (window, _) = open_with_commands(
        cx,
        connected(vec![mercury.clone(), venus.clone()], vec![]),
        &fake,
        None,
    );
    let description = |cx: &mut TestAppContext| {
        let mut text = None;
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            text = window.find(CLOSE_DESCRIPTION_ID).value().map(str::to_owned);
            window.press("escape", cx);
        })
        .unwrap();
        cx.run_until_parked();
        text
    };

    ask_to_close(cx, window, agent_row_id(venus.id));
    assert_eq!(
        description(cx).as_deref(),
        Some("Its chat tab closes and it leaves the list. The folder is not touched.")
    );
    ask_to_close(cx, window, agent_row_id(mercury.id));
    assert_eq!(
        description(cx).as_deref(),
        Some("Its chat tab closes and it leaves the list. Its worktree stays on disk."),
        "as before"
    );
    assert!(fake.closes.borrow().is_empty());
}

#[gpui_kit::test]
fn close_agent_closes_once_even_when_asked_again_while_in_flight(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let fake = Rc::new(FakeCommands::default());
    // The daemon takes its time: the first close stays in flight.
    fake.hold_closes.set(true);
    let (window, state) =
        open_with_commands(cx, connected(vec![mercury.clone()], vec![]), &fake, None);

    ask_to_close(cx, window, agent_row_id(mercury.id));
    cx.update_window(window.into(), |_, window, cx| {
        window.double_click(CONFIRM_CLOSE_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(*fake.closes.borrow(), [mercury.id]);
    assert!(!dialog_open(cx, window));

    // Asked again, from the compact strip, before the daemon answered.
    compact(cx, window, &state);
    ask_to_close(cx, window, agent_marker_id(mercury.id));
    cx.update_window(window.into(), |_, window, cx| {
        window.click(CONFIRM_CLOSE_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(*fake.closes.borrow(), [mercury.id], "sent exactly once");
    // The agent leaves only when the daemon says so.
    assert_eq!(
        state.read_with(cx, |state, _| state.model().agents().len()),
        1
    );
}

#[gpui_kit::test]
fn a_failed_close_shows_the_daemons_message_and_keeps_the_row(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Working);
    let fake = Rc::new(FakeCommands::default());
    fake.close_results
        .borrow_mut()
        .push_back(Err(LinkError::Client(ClientError::Api {
            status: 409,
            code: "turn_in_progress".into(),
            message: "a turn is already in progress for this agent".into(),
        })));
    let (window, state) =
        open_with_commands(cx, connected(vec![mercury.clone()], vec![]), &fake, None);
    ask_to_close(cx, window, agent_row_id(mercury.id));
    cx.update_window(window.into(), |_, window, cx| {
        window.click(CONFIRM_CLOSE_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(*fake.closes.borrow(), [mercury.id]);
    assert_eq!(
        notice(cx, window).as_deref(),
        Some("a turn is already in progress for this agent")
    );
    assert_eq!(
        status(cx, &state),
        Some((
            StatusKind::Error,
            "Could not close the agent: a turn is already in progress for this agent".into()
        ))
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.find(agent_row_id(mercury.id)).visible(),
            "the row stays"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_close_that_cannot_reach_the_daemon_sets_no_status(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let fake = Rc::new(FakeCommands::default());
    fake.close_results
        .borrow_mut()
        .push_back(Err(LinkError::NotConnected));
    let (window, state) =
        open_with_commands(cx, connected(vec![mercury.clone()], vec![]), &fake, None);
    ask_to_close(cx, window, agent_row_id(mercury.id));
    cx.update_window(window.into(), |_, window, cx| {
        window.click(CONFIRM_CLOSE_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        notice(cx, window).as_deref(),
        Some("Not connected to the daemon")
    );
    assert_eq!(status(cx, &state), None);
}

#[gpui_kit::test]
fn a_successful_close_says_which_agent_closed(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) =
        open_with_commands(cx, connected(vec![mercury.clone()], vec![]), &fake, None);
    ask_to_close(cx, window, agent_row_id(mercury.id));
    cx.update_window(window.into(), |_, window, cx| {
        window.click(CONFIRM_CLOSE_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        status(cx, &state),
        Some((StatusKind::Info, "Agent Mercury closed".into()))
    );
}

#[gpui_kit::test]
fn a_close_of_an_agent_already_gone_says_agent_closed(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) =
        open_with_commands(cx, connected(vec![mercury.clone()], vec![]), &fake, None);
    ask_to_close(cx, window, agent_row_id(mercury.id));
    // The agent closes elsewhere while the confirmation is open.
    state.update(cx, |state, cx| {
        state.dispatch(
            Action::Event(Event {
                seq: 2,
                at: mercury.created_at,
                kind: EventKind::AgentClosed {
                    agent_id: mercury.id,
                },
            }),
            cx,
        )
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.click(CONFIRM_CLOSE_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        status(cx, &state),
        Some((StatusKind::Info, "Agent closed".into()))
    );
}

/// The topmost quads painted at the center of the status dot inside `item`
/// and 1 px inside its left edge (on a hollow dot's ring).
fn dot_quads(window: &mut gpui_kit::Window, item: ElementId) -> (Quad, Quad) {
    let dot = window.within(item).find(STATUS_DOT_ID).bounds();
    let edge = point(dot.left() + px(1.), dot.center().y);
    (quad_at(window, dot.center()), quad_at(window, edge))
}

#[gpui_kit::test]
fn idle_is_a_hollow_ring_and_working_a_filled_dot(cx: &mut TestAppContext) {
    let idle = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let working = agent_with("Venus", 1, 260.0, AgentState::Working);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) = open_with_commands(
        cx,
        connected(vec![idle.clone(), working.clone()], vec![]),
        &fake,
        None,
    );
    let native = dark_native();
    let muted = srgb_to_hsla(native.colors["muted-foreground"]);
    let ok = token_background(&native, "status-ok");
    // Neither row is selected and a marker's dot sits on a surface-colored
    // disc, so a hole shows the pane's surface.
    let surface = todays_surface(&native, Region::LeftPane);
    let check = |window: &mut gpui_kit::Window, idle_item: ElementId, working_item: ElementId| {
        let (center, edge) = dot_quads(window, idle_item);
        assert_eq!(
            center.background, surface,
            "idle: hollow, the surface shows"
        );
        assert_eq!(edge.border_color, muted, "idle: a muted ring");
        assert!(edge.border_widths.left.0 > 0.0, "idle: a ring");
        let (center, edge) = dot_quads(window, working_item);
        assert_eq!(center.background, ok, "working: filled");
        assert_eq!(edge.background, ok, "working: filled to the edge");
        assert_eq!(center.border_widths.left.0, 0.0, "working: no ring");
    };
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        check(window, agent_row_id(idle.id), agent_row_id(working.id));
    })
    .unwrap();
    compact(cx, window, &state);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        check(
            window,
            agent_marker_id(idle.id),
            agent_marker_id(working.id),
        );
    })
    .unwrap();
}

/// Each state's fill and token: green while it works, yellow while it waits
/// for the person, red when it stopped unexpectedly, clear while idle.
const STATE_FILLS: [(AgentState, DotFill, &str); 5] = [
    (AgentState::Idle, DotFill::Ring, "muted-foreground"),
    (AgentState::Working, DotFill::Solid, "status-ok"),
    (AgentState::Quiet, DotFill::Solid, "status-ok"),
    (AgentState::Done, DotFill::Half, "status-warn"),
    (AgentState::Dead, DotFill::Split, "status-error"),
];

/// Where a dot is read, in px from its 8 px box's top-left: top, upper,
/// lower, bottom and side, then above and below the middle by 1.5 px, which
/// bound Split's band to between 1 and 3 px.
const DOT_POINTS: [(f32, f32); 7] = [
    (4., 1.),
    (4., 3.5),
    (4., 4.5),
    (4., 7.),
    (1., 3.5),
    (4., 2.5),
    (4., 5.5),
];

/// Which of [`DOT_POINTS`] `fill` paints in its token; the others show the
/// surface under the dot.
fn painted_points(fill: DotFill) -> [bool; 7] {
    match fill {
        DotFill::Solid => [true; 7],
        DotFill::Ring => [true, false, false, true, true, false, false],
        DotFill::Half => [true, false, true, true, true, false, true],
        DotFill::Split => [true, false, false, true, false, true, true],
    }
}

/// Asserts that the status dot inside `item`, of an agent in `state`, holds
/// the circle's look for `fill`, and paints `fill`'s points in `token` (at
/// half opacity while quiet) and its other points in `surface`.
fn assert_dot_fill(
    window: &mut gpui_kit::Window,
    item: ElementId,
    state: AgentState,
    fill: DotFill,
    token: Hsla,
    surface: Background,
) {
    let look = dot_look_id(RuntimeShape::Circle, fill);
    assert!(
        window
            .within(item.clone())
            .within(STATUS_DOT_ID)
            .try_find(look.clone())
            .is_some(),
        "{state:?}: the dot holds {look:?}"
    );
    let dot = window.within(item).find(STATUS_DOT_ID).bounds();
    let token = if state == AgentState::Quiet {
        token.opacity(0.5)
    } else {
        token
    };
    for (&(x, y), painted) in DOT_POINTS.iter().zip(painted_points(fill)) {
        let at = point(dot.left() + px(x), dot.top() + px(y));
        let want = if painted {
            Background::from(token)
        } else {
            surface
        };
        assert_eq!(
            paint_at(window, at),
            want,
            "{state:?}: the {fill:?} dot at ({x}, {y}) is {}",
            if painted { "painted" } else { "the surface" }
        );
    }
}

/// Draws a frame and checks the dot of each of `agents` in the item
/// `item_of` names, in `native`'s tokens over `surface` ([`STATE_FILLS`]).
fn assert_fills(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    agents: &[Agent],
    native: &NativeTheme,
    surface: Background,
    item_of: fn(AgentId) -> ElementId,
) {
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        for agent in agents {
            let Some(&(state, fill, token)) = STATE_FILLS
                .iter()
                .find(|(state, _, _)| *state == agent.state)
            else {
                panic!("no fill for {:?}", agent.state);
            };
            let token = srgb_to_hsla(native.colors[token]);
            assert_dot_fill(window, item_of(agent.id), state, fill, token, surface);
        }
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
}

#[gpui_kit::test]
fn each_state_draws_its_own_fill_on_a_circle(cx: &mut TestAppContext) {
    // One runtime, five agents, none selected.
    let agents = [
        agent_with("Mercury", 0, 200.0, AgentState::Idle),
        agent_with("Venus", 1, 260.0, AgentState::Working),
        agent_with("Earth", 2, 300.0, AgentState::Quiet),
        agent_with("Mars", 3, 330.0, AgentState::Done),
        agent_with("Jupiter", 4, 230.0, AgentState::Dead),
    ];
    let fake = Rc::new(FakeCommands::default());
    let (window, state) = open_with_commands(cx, connected(agents.to_vec(), vec![]), &fake, None);
    let dark = dark_native();
    let surface = todays_surface(&dark, Region::LeftPane);
    assert_fills(cx, window, &agents, &dark, surface, agent_row_id);
    // A marker's dot sits on a disc of the pane's surface.
    compact(cx, window, &state);
    assert_fills(cx, window, &agents, &dark, surface, agent_marker_id);

    // Done and stopped keep their fills in the light theme.
    let light_state = theme_state(Appearance::Light);
    state.update(cx, |state, cx| {
        state.set_appearance(
            AppearanceSettings {
                theme: ThemeChoice::Id(light_state.theme.clone()),
                ..AppearanceSettings::default()
            },
            cx,
        )
    });
    let Ok(Some(light)) = ThemeSet::embedded().native(&light_state.theme) else {
        panic!("the light theme");
    };
    let surface = todays_surface(&light, Region::LeftPane);
    let done_and_stopped = &agents[3..];
    assert_fills(
        cx,
        window,
        done_and_stopped,
        &light,
        surface,
        agent_marker_id,
    );
    state.update(cx, |state, cx| {
        state.set_left_pane_mode(LeftPaneMode::Expanded, cx)
    });
    assert_fills(cx, window, done_and_stopped, &light, surface, agent_row_id);

    // On a selected row the band shows the row's own colour: it is left
    // unpainted, not painted in the pane's surface.
    let stopped = &agents[4];
    state.update(cx, |state, cx| {
        state.dispatch(Action::SelectAgent(stopped.id), cx)
    });
    let Some(selected_row) = part_color(&light, Part::SidebarSelectedRow) else {
        panic!("the light theme's selected row");
    };
    assert_fills(
        cx,
        window,
        std::slice::from_ref(stopped),
        &light,
        Background::from(selected_row),
        agent_row_id,
    );
}

/// Whether the status dot inside `item` holds the look of `fill` on `shape`.
fn dot_holds(
    window: &mut gpui_kit::Window,
    item: ElementId,
    shape: RuntimeShape,
    fill: DotFill,
) -> bool {
    window
        .within(item)
        .within(STATUS_DOT_ID)
        .try_find(dot_look_id(shape, fill))
        .is_some()
}

#[gpui_kit::test]
fn the_second_runtime_s_dots_are_its_shape(cx: &mut TestAppContext) {
    let working = agent_with("Mercury", 0, 200.0, AgentState::Working);
    let done = agent_with("Venus", 1, 260.0, AgentState::Done);
    let fake = Rc::new(FakeCommands::default());
    let model = connected(vec![working.clone(), done.clone()], vec![]);
    let (window, state) = open_with_commands(cx, model, &fake, None);
    let (list, studio, here, build_box) = studio_of_two();
    show_runtime(cx, &state, &list, &studio, &build_box);
    let native = dark_native();
    let surface = todays_surface(&native, Region::LeftPane);
    let check = |window: &mut gpui_kit::Window, item_of: fn(AgentId) -> ElementId| {
        for (agent, fill) in [(&working, DotFill::Solid), (&done, DotFill::Half)] {
            let item = item_of(agent.id);
            assert!(
                dot_holds(window, item.clone(), RuntimeShape::Triangle, fill),
                "{}: the dot is build box's triangle, {fill:?}",
                agent.name
            );
            let dot = window.within(item).find(STATUS_DOT_ID).bounds();
            assert_eq!(
                paint_at(window, dot.center()),
                surface,
                "{}: no circle's quad is painted",
                agent.name
            );
        }
    };
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        check(window, agent_row_id);
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
    compact(cx, window, &state);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        check(window, agent_marker_id);
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));

    // Showing this computer: its dots are circles.
    show_runtime(cx, &state, &list, &studio, &here);
    let ok = token_background(&native, "status-ok");
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let item = agent_marker_id(working.id);
        assert!(dot_holds(
            window,
            item.clone(),
            RuntimeShape::Circle,
            DotFill::Solid
        ));
        let dot = window.within(item).find(STATUS_DOT_ID).bounds();
        assert_eq!(paint_at(window, dot.center()), ok);
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
}

#[gpui_kit::test]
fn the_open_shell_s_dots_follow_the_workspace_s_runtimes(cx: &mut TestAppContext) {
    let working = agent_with("Mercury", 0, 200.0, AgentState::Working);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) =
        open_with_commands(cx, connected(vec![working.clone()], vec![]), &fake, None);
    let (mut list, studio, _, build_box) = studio_of_two();
    show_runtime(cx, &state, &list, &studio, &build_box);
    let row_holds = |window: &mut gpui_kit::Window, shape: RuntimeShape| {
        dot_holds(window, agent_row_id(working.id), shape, DotFill::Solid)
    };
    assert!(
        with_window(cx, window, |window, _| row_holds(
            window,
            RuntimeShape::Triangle
        )),
        "build box's triangle"
    );

    // This computer is removed: build box is left alone, and so the circle,
    // with no switch and no frame forced. The pane is not cached, so any
    // view told of the change draws it again; that the pane itself is told
    // is counted in the_agents_pane_is_told_when_the_workspace_s_runtimes_change.
    let first = list
        .get(&studio)
        .map(|workspace| workspace.runtimes()[0].reference(0))
        .unwrap_or_else(|| panic!("the list holds Studio"));
    assert_eq!(list.remove_runtime(&studio, &first), Ok(()));
    show_runtime(cx, &state, &list, &studio, &build_box);
    assert!(
        as_drawn(cx, window, |window, _| row_holds(
            window,
            RuntimeShape::Circle
        )),
        "the one runtime left is the circle, in the frame the app drew"
    );
}

#[gpui_kit::test]
fn the_agents_pane_is_told_when_the_workspace_s_runtimes_change(cx: &mut TestAppContext) {
    let working = agent_with("Mercury", 0, 200.0, AgentState::Working);
    let (_window, shell) = open_shell_options(
        cx,
        ShellOptions {
            model: connected(vec![working], vec![]),
            connection_info: Some(fake_connection()),
            ..Default::default()
        },
        (1200., 800.),
    );
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    let pane = shell.read_with(cx, |shell, _| agents_pane(shell));
    let told = Rc::new(Cell::new(0_u32));
    let _watch = cx.update(|cx| {
        let told = told.clone();
        cx.observe(&pane, move |_, _| told.set(told.get() + 1))
    });
    let (list, studio, _, build_box) = studio_of_two();
    show_runtime(cx, &state, &list, &studio, &build_box);
    assert!(told.get() > 0, "the agents pane is told to redraw");
}

/// An agent's label names the shown runtime while the Workspace has two
/// usable runtimes, and stops once a removal leaves one, with no switch. The
/// compact marker's read, the first after the removal, is the one that
/// proves the label follows it; the row's read comes right after the switch
/// to the expanded pane, which draws the row anew whether or not the removal
/// told it, so it checks the row's words.
#[gpui_kit::test]
fn the_label_follows_the_workspace_s_runtimes(cx: &mut TestAppContext) {
    let working = agent_with("Mercury", 0, 200.0, AgentState::Working);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) =
        open_with_commands(cx, connected(vec![working.clone()], vec![]), &fake, None);
    let (mut list, studio, _, build_box) = studio_of_two();
    show_runtime(cx, &state, &list, &studio, &build_box);
    let label_of = |window: &mut gpui_kit::Window, item: ElementId| {
        window.find(item).label().map(str::to_owned)
    };
    let on_build_box = "Mercury, Claude Code, working, on build box";
    assert_eq!(
        with_window(cx, window, |window, _| label_of(
            window,
            agent_row_id(working.id)
        ))
        .as_deref(),
        Some(on_build_box),
        "the row"
    );
    compact(cx, window, &state);
    assert_eq!(
        with_window(cx, window, |window, _| label_of(
            window,
            agent_marker_id(working.id)
        ))
        .as_deref(),
        Some(on_build_box),
        "the compact marker"
    );

    // This computer is removed: build box is left alone, so its name is no
    // longer said, with no switch and no frame forced.
    let first = list
        .get(&studio)
        .map(|workspace| workspace.runtimes()[0].reference(0))
        .unwrap_or_else(|| panic!("the list holds Studio"));
    assert_eq!(list.remove_runtime(&studio, &first), Ok(()));
    show_runtime(cx, &state, &list, &studio, &build_box);
    let alone = "Mercury, Claude Code, working";
    assert_eq!(
        as_drawn(cx, window, |window, _| label_of(
            window,
            agent_marker_id(working.id)
        ))
        .as_deref(),
        Some(alone),
        "the compact marker, in the frame the app drew"
    );
    state.update(cx, |state, cx| {
        state.set_left_pane_mode(LeftPaneMode::Expanded, cx)
    });
    assert_eq!(
        as_drawn(cx, window, |window, _| label_of(
            window,
            agent_row_id(working.id)
        ))
        .as_deref(),
        Some(alone),
        "the row, in the frame the app drew"
    );
}

#[gpui_kit::test]
fn the_selected_row_paints_the_selected_row_part(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let venus = agent_with("Venus", 1, 260.0, AgentState::Idle);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) = open_with_commands(
        cx,
        connected(vec![mercury.clone(), venus.clone()], vec![]),
        &fake,
        None,
    );
    let native = dark_native();
    let selected_row = native.regions.get(Part::SidebarSelectedRow).unwrap();
    assert_eq!(selected_row, native.colors["accent"], "today's accent");
    cx.update_window(window.into(), |_, window, cx| {
        window.click(agent_row_id(mercury.id), cx);
        window.render_frame(cx);
        // Past the text, inside the row's one-pixel border.
        let at = |row: Bounds<Pixels>| point(row.right() - px(6.), row.center().y);
        let chosen = window.find(agent_row_id(mercury.id)).bounds();
        let other = window.find(agent_row_id(venus.id)).bounds();
        assert_eq!(
            painted_at(window, at(chosen)),
            Background::from(srgb_to_hsla(selected_row))
        );
        assert_eq!(
            painted_at(window, at(other)),
            todays_surface(&native, Region::LeftPane)
        );
    })
    .unwrap();
    assert_eq!(selected(cx, &state), Some(mercury.id));
}

#[gpui_kit::test]
fn space_selects_the_focused_row_and_enter_opens_it(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let venus = agent_with("Venus", 1, 260.0, AgentState::Idle);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) = open_with_commands(
        cx,
        connected(vec![mercury.clone(), venus.clone()], vec![]),
        &fake,
        None,
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.click(agent_row_id(mercury.id), cx);
        // Tab moves the focus without selecting.
        window.press("tab", cx);
        assert_eq!(window.find(agent_row_id(venus.id)).focused(), Some(true));
    })
    .unwrap();
    assert_eq!(selected(cx, &state), Some(mercury.id));

    cx.update_window(window.into(), |_, window, cx| window.press("space", cx))
        .unwrap();
    state.read_with(cx, |state, _| {
        assert_eq!(state.model().selected(), Some(venus.id), "Space selected");
        assert_eq!(
            state.model().tabs(),
            [CenterTab::Chat(mercury.id)],
            "Space opens nothing"
        );
        assert_eq!(
            state.model().active_tab(),
            Some(CenterTab::Chat(mercury.id))
        );
    });
    cx.update_window(window.into(), |_, window, cx| window.press("enter", cx))
        .unwrap();
    state.read_with(cx, |state, _| {
        assert_eq!(
            state.model().tabs(),
            [CenterTab::Chat(mercury.id), CenterTab::Chat(venus.id)],
            "Enter opened it"
        );
        assert_eq!(state.model().active_tab(), Some(CenterTab::Chat(venus.id)));
    });
}

/// `count` idle agents, a minute apart.
fn many_agents(count: usize) -> Vec<Agent> {
    (0..count)
        .map(|ix| {
            agent_with(
                &format!("Agent {ix:02}"),
                ix as i64,
                200.0,
                AgentState::Idle,
            )
        })
        .collect()
}

/// Whether `item` lies wholly inside the agent list's visible area.
fn shown_in_list(window: &gpui_kit::Window, item: ElementId) -> bool {
    let list = window.find(AGENT_LIST_ID).bounds();
    let item = window.find(item).bounds();
    item.top() >= list.top() && item.bottom() <= list.bottom()
}

#[gpui_kit::test]
fn arrow_keys_scroll_the_selection_into_view(cx: &mut TestAppContext) {
    let agents = many_agents(30);
    let (first, last) = (agents[0].id, agents[29].id);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) = open_with_commands(cx, connected(agents, vec![]), &fake, None);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            !shown_in_list(window, agent_row_id(last)),
            "off screen at first"
        );
        window.click(agent_row_id(first), cx);
        for _ in 0..29 {
            window.press("down", cx);
        }
        window.render_frame(cx);
        assert!(
            shown_in_list(window, agent_row_id(last)),
            "the last row scrolled into view"
        );
        assert!(!shown_in_list(window, agent_row_id(first)));
    })
    .unwrap();
    assert_eq!(selected(cx, &state), Some(last));
}

#[gpui_kit::test]
fn a_long_compact_list_scrolls_and_new_agent_stays_reachable(cx: &mut TestAppContext) {
    let agents = many_agents(30);
    let last = agents[29].id;
    let fake = Rc::new(FakeCommands::default());
    let (window, state) = open_with_commands(cx, connected(agents, vec![]), &fake, None);
    compact(cx, window, &state);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(!shown_in_list(window, agent_marker_id(last)));
        window.scroll(
            AGENT_LIST_ID,
            ScrollDelta::Pixels(point(px(0.), px(-5000.))),
            cx,
        );
        window.render_frame(cx);
        assert!(
            shown_in_list(window, agent_marker_id(last)),
            "the wheel scrolls the strip"
        );
        let new_agent = window.find(NEW_AGENT_ID);
        assert!(new_agent.visible(), "New agent stays put above the list");
        assert!(new_agent.bounds().bottom() <= window.find(AGENT_LIST_ID).bounds().top());
        window.click(NEW_AGENT_ID, cx);
    })
    .unwrap();
    // No repository: the click still reaches the button.
    assert_eq!(notice(cx, window).as_deref(), Some(NEED_REPO_TEXT));
}

#[gpui_kit::test]
fn cmd_b_still_toggles_after_clicking_a_row_and_after_arrow_keys(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let venus = agent_with("Venus", 1, 260.0, AgentState::Idle);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) = open_with_commands(
        cx,
        connected(vec![mercury.clone(), venus.clone()], vec![]),
        &fake,
        None,
    );
    let mode = |cx: &mut TestAppContext| state.read_with(cx, |state, _| state.left_pane_mode());
    cx.update_window(window.into(), |_, window, cx| {
        window.click(agent_row_id(mercury.id), cx);
        window.press("cmd-b", cx);
    })
    .unwrap();
    assert_eq!(mode(cx), LeftPaneMode::Compact, "after a row click");
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.press("down", cx);
        assert_eq!(window.find(agent_marker_id(venus.id)).focused(), Some(true));
        window.press("cmd-b", cx);
    })
    .unwrap();
    assert_eq!(mode(cx), LeftPaneMode::Expanded, "after arrow keys");
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.press("up", cx);
        window.press("cmd-b", cx);
    })
    .unwrap();
    assert_eq!(mode(cx), LeftPaneMode::Compact);
    assert_eq!(selected(cx, &state), Some(mercury.id));
}

#[gpui_kit::test]
fn new_agent_s_line_keeps_an_open_settings_dock_open(cx: &mut TestAppContext) {
    let fake = Rc::new(FakeCommands::default());
    let (window, shell) = open_shell_options(
        cx,
        ShellOptions {
            model: connected(vec![], vec![]),
            commands: Some(fake.clone()),
            ..Default::default()
        },
        (1200., 800.),
    );
    let dock = shell.read_with(cx, |shell, _| shell.dock().clone());
    let open = |cx: &mut TestAppContext| {
        dock.read_with(cx, |dock, _| dock.is_dock_open(DockPlacement::Right))
    };
    assert!(open(cx), "the Settings dock starts open");
    for click in 1..=2 {
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click(NEW_AGENT_NOTE_ID, cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(open(cx), "click {click}: still open, not toggled closed");
        let mut count = usize::MAX;
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            count = window.notifications(cx).len();
        })
        .unwrap();
        assert_eq!(count, 0, "click {click}: the line is the hint");
    }
}

#[gpui_kit::test]
fn a_theme_switch_recolors_the_row_accents(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Working);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) =
        open_with_commands(cx, connected(vec![mercury.clone()], vec![]), &fake, None);
    let accent_and_dot = |cx: &mut TestAppContext| {
        let mut painted = None;
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            let row = agent_row_id(mercury.id);
            let bar = window.within(row.clone()).find(ACCENT_BAR_ID).bounds();
            let dot = window.within(row).find(STATUS_DOT_ID).bounds();
            painted = Some((
                painted_at(window, bar.center()),
                painted_at(window, dot.center()),
            ));
        })
        .unwrap();
        painted.unwrap()
    };
    let dark = accent_and_dot(cx);
    let set = ThemeSet::embedded();
    let light_state = theme_state(Appearance::Light);
    // The user's choice, through the state's ThemeController.
    state.update(cx, |state, cx| {
        state.set_appearance(
            AppearanceSettings {
                theme: ThemeChoice::Id(light_state.theme.clone()),
                ..AppearanceSettings::default()
            },
            cx,
        )
    });
    let light = accent_and_dot(cx);
    let native = set.native(&light_state.theme).unwrap().unwrap();
    assert_eq!(
        light.0,
        Background::from(srgb_to_hsla(agent_accent(&native, mercury.color.h)))
    );
    assert_eq!(light.1, token_background(&native, "status-ok"));
    assert_ne!(dark.0, light.0, "the accent follows the theme");
}

#[gpui_kit::test]
fn a_create_the_daemon_never_answers_is_given_up_after_the_timeout(cx: &mut TestAppContext) {
    let only = repo("/src/app", 0);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) = open_pane(
        cx,
        ShellOptions {
            model: connected(vec![], vec![only.clone()]),
            commands: Some(fake.clone()),
            command_timeout: Some(Duration::from_secs(5)),
            ..Default::default()
        },
    );
    let disabled = |cx: &mut TestAppContext| {
        let mut disabled = None;
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            disabled = window.find(NEW_AGENT_ID).disabled();
        })
        .unwrap();
        disabled == Some(true)
    };
    cx.update_window(window.into(), |_, window, cx| {
        window.click(NEW_AGENT_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert!(disabled(cx));
    // Before the defaults load, a create waits as for a set of one working copy, which the
    // daemon may make under its own worktree default.
    cx.executor()
        .advance_clock(SET_COPY_TIMEOUT + Duration::from_secs(59));
    cx.run_until_parked();
    assert!(disabled(cx), "still waiting before the timeout");
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    assert!(!disabled(cx), "given up after the timeout");
    assert_eq!(notice(cx, window).as_deref(), Some(DAEMON_SILENT_TEXT));
    assert_eq!(status(cx, &state), None, "a silent daemon sets no status");
    // The fake still holds the first create; a new one can start.
    cx.update_window(window.into(), |_, window, cx| {
        window.click(NEW_AGENT_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(fake.creates.borrow().len(), 2);
}

#[gpui_kit::test]
fn a_create_waiting_when_the_connection_drops_is_given_up(cx: &mut TestAppContext) {
    let only = repo("/src/app", 0);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) =
        open_with_commands(cx, connected(vec![], vec![only.clone()]), &fake, None);
    cx.update_window(window.into(), |_, window, cx| {
        window.click(NEW_AGENT_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    state.update(cx, |state, cx| {
        state.dispatch(Action::ConnectionChanged(Connection::Reconnecting), cx)
    });
    cx.run_until_parked();
    assert_eq!(notice(cx, window).as_deref(), Some(DAEMON_SILENT_TEXT));
    // Disabled now for the connection, not for the create.
    assert_eq!(
        description_of(cx, window, NEW_AGENT_ID).as_deref(),
        Some(NOT_CONNECTED_TEXT)
    );
    state.update(cx, |state, cx| {
        state.dispatch(Action::ConnectionChanged(Connection::Connected), cx)
    });
    cx.run_until_parked();
    assert!(
        !disabled(cx, window, NEW_AGENT_ID),
        "the create was given up, not left running"
    );
    click(cx, window, NEW_AGENT_ID);
    assert_eq!(fake.creates.borrow().len(), 2);
}

#[gpui_kit::test]
fn enter_never_closes_even_on_the_focused_close_button_but_space_does(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let fake = Rc::new(FakeCommands::default());
    let (window, _) = open_with_commands(cx, connected(vec![mercury.clone()], vec![]), &fake, None);
    ask_to_close(cx, window, agent_row_id(mercury.id));
    cx.update_window(window.into(), |_, window, cx| {
        window.press("tab", cx);
        assert_eq!(window.find(CONFIRM_CLOSE_ID).focused(), Some(true));
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(fake.closes.borrow().is_empty(), "Enter still dismisses");
    assert!(!dialog_open(cx, window));

    // The keyboard can still close: Space activates the focused button.
    ask_to_close(cx, window, agent_row_id(mercury.id));
    cx.update_window(window.into(), |_, window, cx| {
        window.press("tab", cx);
        window.press("space", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(*fake.closes.borrow(), [mercury.id]);
    assert!(!dialog_open(cx, window));
}

#[gpui_kit::test]
fn backspace_or_delete_on_a_focused_row_or_marker_asks_to_close(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let fake = Rc::new(FakeCommands::default());
    let (window, state) =
        open_with_commands(cx, connected(vec![mercury.clone()], vec![]), &fake, None);
    for (key, compact) in [("backspace", false), ("delete", false), ("backspace", true)] {
        let mode = if compact {
            LeftPaneMode::Compact
        } else {
            LeftPaneMode::Expanded
        };
        state.update(cx, |state, cx| state.set_left_pane_mode(mode, cx));
        let item = if compact {
            agent_marker_id(mercury.id)
        } else {
            agent_row_id(mercury.id)
        };
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click(item.clone(), cx);
            assert_eq!(window.find(item.clone()).focused(), Some(true));
            window.press(key, cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(
            dialog_open(cx, window),
            "{key} on the {mode:?} item asks first"
        );
        cx.update_window(window.into(), |_, window, cx| {
            assert_eq!(window.find(CLOSE_TITLE_ID).value(), Some("Close Mercury?"));
            assert_eq!(
                window.find(CANCEL_CLOSE_ID).focused(),
                Some(true),
                "Cancel is the default"
            );
            window.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(!dialog_open(cx, window), "Enter dismissed it");
    }
    assert!(fake.closes.borrow().is_empty(), "Enter never closes");

    // Without a focused item the key does nothing.
    cx.update_window(window.into(), |_, window, cx| {
        window.click(TOGGLE_AGENTS_ID, cx);
        window.press("backspace", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(!dialog_open(cx, window));
}

#[gpui_kit::test]
fn when_the_focused_agent_goes_the_focus_moves_to_a_neighbour_then_to_new_agent(
    cx: &mut TestAppContext,
) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let venus = agent_with("Venus", 1, 260.0, AgentState::Idle);
    let earth = agent_with("Earth", 2, 140.0, AgentState::Idle);
    let fake = Rc::new(FakeCommands::default());
    // A repository, so New agent is enabled.
    let (window, state) = open_with_commands(
        cx,
        connected(
            vec![mercury.clone(), venus.clone(), earth.clone()],
            vec![repo("/path/to/shop-web", 0)],
        ),
        &fake,
        None,
    );
    let closed = |cx: &mut TestAppContext, agent: &Agent, seq: u64| {
        state.update(cx, |state, cx| {
            state.dispatch(
                Action::Event(Event {
                    seq,
                    at: agent.created_at,
                    kind: EventKind::AgentClosed { agent_id: agent.id },
                }),
                cx,
            )
        });
        cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
            .unwrap();
    };
    let focused = |cx: &mut TestAppContext, id: ElementId| {
        let mut focused = None;
        cx.update_window(window.into(), |_, window, _| {
            focused = window.find(id).focused();
        })
        .unwrap();
        focused
    };
    cx.update_window(window.into(), |_, window, cx| {
        window.click(agent_row_id(venus.id), cx)
    })
    .unwrap();

    // The middle one goes: the one below takes the focus.
    closed(cx, &venus, 2);
    assert_eq!(focused(cx, agent_row_id(earth.id)), Some(true));
    // The list keys still work from there (nothing is selected: Up starts
    // at the last agent).
    cx.update_window(window.into(), |_, window, cx| {
        window.press("up", cx);
        window.press("up", cx);
    })
    .unwrap();
    assert_eq!(selected(cx, &state), Some(mercury.id));
    assert_eq!(focused(cx, agent_row_id(mercury.id)), Some(true));

    // The first one goes: the one below again.
    closed(cx, &mercury, 3);
    assert_eq!(focused(cx, agent_row_id(earth.id)), Some(true));
    // The last one goes: the New agent button.
    closed(cx, &earth, 4);
    assert_eq!(focused(cx, NEW_AGENT_ID.into()), Some(true));
}

#[gpui_kit::test]
fn when_new_agent_is_disabled_the_focus_falls_to_the_pane(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let fake = Rc::new(FakeCommands::default());
    // No repository: New agent is disabled in the expanded pane.
    let (window, state) =
        open_with_commands(cx, connected(vec![mercury.clone()], vec![]), &fake, None);
    click(cx, window, agent_row_id(mercury.id));
    state.update(cx, |state, cx| {
        state.dispatch(
            Action::Event(Event {
                seq: 2,
                at: mercury.created_at,
                kind: EventKind::AgentClosed {
                    agent_id: mercury.id,
                },
            }),
            cx,
        )
    });
    let focused = |cx: &mut TestAppContext, id: &'static str| {
        with_window(cx, window, |window, _| window.find(id).focused())
    };
    assert_eq!(focused(cx, LEFT_PANE_CONTENT_ID), Some(true));
    assert_ne!(focused(cx, NEW_AGENT_ID), Some(true));
}

#[gpui_kit::test]
fn while_a_create_runs_the_focus_falls_to_the_pane(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let fake = Rc::new(FakeCommands::default());
    // A repository: only the create in flight disables New agent.
    let (window, state) = open_with_commands(
        cx,
        connected(vec![mercury.clone()], vec![repo("/path/to/shop-web", 0)]),
        &fake,
        None,
    );
    click(cx, window, NEW_AGENT_ID);
    assert_eq!(fake.creates.borrow().len(), 1, "the create is held");
    assert!(disabled(cx, window, NEW_AGENT_ID));
    click(cx, window, agent_row_id(mercury.id));
    state.update(cx, |state, cx| {
        state.dispatch(
            Action::Event(Event {
                seq: 2,
                at: mercury.created_at,
                kind: EventKind::AgentClosed {
                    agent_id: mercury.id,
                },
            }),
            cx,
        )
    });
    let focused = |cx: &mut TestAppContext, id: &'static str| {
        with_window(cx, window, |window, _| window.find(id).focused())
    };
    assert_eq!(focused(cx, LEFT_PANE_CONTENT_ID), Some(true));
    assert_ne!(focused(cx, NEW_AGENT_ID), Some(true));
}

/// The controls of the pane's header and the line under it that `key` reaches in turn from the
/// pane's root, which a click on its empty list focuses: for each press, the one of New agent,
/// its caret and the line that is focused.
fn tabbed_from_the_pane(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    key: &str,
    presses: usize,
) -> Vec<Option<&'static str>> {
    click(cx, window, AGENTS_EMPTY_ID);
    let root = with_window(cx, window, |window, _| {
        window.find(LEFT_PANE_CONTENT_ID).focused()
    });
    assert_eq!(root, Some(true), "the pane's root has the focus");
    (0..presses)
        .map(|_| {
            with_window(cx, window, |window, cx| {
                window.press(key, cx);
                window.render_frame(cx);
                [NEW_AGENT_ID, NEW_AGENT_PROGRAM_ID, NEW_AGENT_NOTE_ID]
                    .into_iter()
                    .find(|id| window.try_find(*id).and_then(|e| e.focused()) == Some(true))
            })
        })
        .collect()
}

#[gpui_kit::test]
fn tab_reaches_only_the_controls_new_agent_can_use_in_order(cx: &mut TestAppContext) {
    // No repository: New agent and its caret are disabled, and Tab skips them both ways.
    let fake = Rc::new(FakeCommands::default());
    let (window, _) = open_with_commands(cx, with_programs(connected(vec![], vec![])), &fake, None);
    assert!(disabled(cx, window, NEW_AGENT_ID) && disabled(cx, window, NEW_AGENT_PROGRAM_ID));
    assert_eq!(
        tabbed_from_the_pane(cx, window, "tab", 1),
        [Some(NEW_AGENT_NOTE_ID)],
        "Tab lands on the line that opens Source repositories"
    );
    assert_eq!(
        tabbed_from_the_pane(cx, window, "shift-tab", 1),
        [None],
        "Shift-Tab leaves the header for what comes before it"
    );

    // A repository: New agent, then its caret.
    let (window, _) = open_with_commands(
        cx,
        with_programs(connected(vec![], vec![repo("/path/to/shop-web", 0)])),
        &fake,
        None,
    );
    assert_eq!(
        tabbed_from_the_pane(cx, window, "tab", 2),
        [Some(NEW_AGENT_ID), Some(NEW_AGENT_PROGRAM_ID)]
    );
}

fn defaults_with(isolation: Isolation) -> AgentDefaults {
    AgentDefaults {
        isolation: IsolationSettings {
            default: isolation,
            ..IsolationSettings::default()
        },
        ..AgentDefaults::default()
    }
}

/// `connected`, with no agents, these repositories, `defaults` and, when given, the
/// programs status loaded.
fn connected_with(
    repos: Vec<Repo>,
    defaults: AgentDefaults,
    programs: Option<ProgramsStatus>,
) -> ShellModel {
    let mut model = connected(vec![], repos);
    model.apply(Action::AgentDefaultsLoaded(defaults));
    if let Some(status) = programs {
        model.apply(Action::ProgramsLoaded(status));
    }
    model
}

/// [`connected_with`], and a container agent open: the engine is wanted under a
/// worktree default only then.
fn connected_with_container_agent(
    repos: Vec<Repo>,
    defaults: AgentDefaults,
    programs: Option<ProgramsStatus>,
) -> ShellModel {
    let mercury = container(agent_with("Mercury", 0, 200.0, AgentState::Idle));
    let mut model = connected(vec![mercury], repos);
    model.apply(Action::AgentDefaultsLoaded(defaults));
    if let Some(status) = programs {
        model.apply(Action::ProgramsLoaded(status));
    }
    model
}

/// Opens New agent's chooser, checks the label of the default program's entry `ix`, and chooses it.
fn choose_entry(cx: &mut TestAppContext, window: WindowHandle<Root>, ix: usize, label: &str) {
    click(cx, window, NEW_AGENT_PROGRAM_ID);
    let id = program_repo_choice_id(AgentProgram::ClaudeCode, ix);
    assert_eq!(
        menu_entry(cx, window, id.clone()).map(|e| e.0).as_deref(),
        Some(label)
    );
    click(cx, window, id);
}

/// `status`, with Claude Code able to run agents: the chooser opens only with a programs
/// status that lists a program that can run.
fn claude_ok(mut status: ProgramsStatus) -> ProgramsStatus {
    status
        .programs
        .push(program_entry(AgentProgram::ClaudeCode, ProgramState::Ok));
    status
}

#[gpui_kit::test]
fn a_container_default_offers_the_worktree_entry_and_sends_it(cx: &mut TestAppContext) {
    let alpha = repo("/path/to/alpha", 0);
    let fake = Rc::new(FakeCommands::default());
    let model = connected_with(
        vec![alpha.clone()],
        defaults_with(Isolation::Container),
        Some(claude_ok(programs_status(EngineState::Unknown))),
    );
    let (window, _state) = open_with_commands(cx, model, &fake, None);
    click(cx, window, NEW_AGENT_PROGRAM_ID);
    assert_eq!(
        menu_entry(
            cx,
            window,
            program_repo_choice_id(AgentProgram::ClaudeCode, 0)
        )
        .map(|e| e.0)
        .as_deref(),
        Some("alpha, /path/to/alpha")
    );
    with_window(cx, window, |window, cx| window.press("escape", cx));
    cx.run_until_parked();
    choose_entry(cx, window, 1, "alpha in a worktree, /path/to/alpha");
    assert_eq!(*fake.creates.borrow(), [alpha.id]);
    assert_eq!(*fake.isolations.borrow(), [Some(Isolation::Worktree)]);
}

#[gpui_kit::test]
fn a_worktree_default_with_docker_unknown_creates_at_once_as_today(cx: &mut TestAppContext) {
    let alpha = repo("/path/to/alpha", 0);
    let fake = Rc::new(FakeCommands::default());
    let model = connected_with(
        vec![alpha.clone()],
        defaults_with(Isolation::Worktree),
        Some(programs_status(EngineState::Unknown)),
    );
    let (window, _state) = open_with_commands(cx, model, &fake, None);
    cx.update_window(window.into(), |_, window, cx| {
        window.click(NEW_AGENT_ID, cx)
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
    cx.run_until_parked();
    assert_eq!(*fake.creates.borrow(), [alpha.id]);
    assert_eq!(*fake.isolations.borrow(), [None]);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("popup-menu").is_none(), "no picker");
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
}

/// A ready engine held from an earlier Check, and one worktree agent open but
/// no container agent: the engine is not wanted under a Worktree default, so
/// there is no second entry and no picker.
#[gpui_kit::test]
fn a_worktree_default_with_a_ready_engine_and_no_container_agent_creates_at_once(
    cx: &mut TestAppContext,
) {
    let alpha = repo("/path/to/alpha", 0);
    let fake = Rc::new(FakeCommands::default());
    let mut model = connected(
        vec![agent_with("Venus", 0, 200.0, AgentState::Idle)],
        vec![alpha.clone()],
    );
    model.apply(Action::AgentDefaultsLoaded(defaults_with(
        Isolation::Worktree,
    )));
    model.apply(Action::ProgramsLoaded(programs_status(EngineState::Ready)));
    let (window, _state) = open_with_commands(cx, model, &fake, None);
    cx.update_window(window.into(), |_, window, cx| {
        window.click(NEW_AGENT_ID, cx)
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
    cx.run_until_parked();
    assert_eq!(*fake.creates.borrow(), [alpha.id]);
    assert_eq!(*fake.isolations.borrow(), [None]);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("popup-menu").is_none(), "no picker");
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
}

#[gpui_kit::test]
fn a_container_create_is_not_given_up_at_the_command_timeout(cx: &mut TestAppContext) {
    let alpha = repo("/path/to/alpha", 0);
    let fake = Rc::new(FakeCommands::default());
    // A ready engine under the worktree default with a container agent open:
    // `alpha in a container` is offered.
    let (window, state) = open_pane(
        cx,
        ShellOptions {
            model: connected_with_container_agent(
                vec![alpha.clone()],
                defaults_with(Isolation::Worktree),
                Some(claude_ok(programs_status(EngineState::Ready))),
            ),
            commands: Some(fake.clone()),
            command_timeout: Some(Duration::from_secs(5)),
            ..Default::default()
        },
    );
    choose_entry(cx, window, 1, "alpha in a container, /path/to/alpha");
    assert_eq!(*fake.isolations.borrow(), [Some(Isolation::Container)]);
    cx.executor().advance_clock(Duration::from_secs(6));
    cx.run_until_parked();
    assert_eq!(
        notice(cx, window),
        None,
        "not given up at the command timeout"
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find(NEW_AGENT_ID).disabled(),
            Some(true),
            "still waiting"
        );
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
    // Still waiting one second before the create wait (the clone's ten minutes and a
    // minute more), given up when it is over.
    cx.executor()
        .advance_clock(CONTAINER_COMMAND_TIMEOUT - Duration::from_secs(6 + 1));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find(NEW_AGENT_ID).disabled(),
            Some(true),
            "still waiting just before the container timeout"
        );
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(notice(cx, window).as_deref(), Some(DAEMON_SILENT_TEXT));
    assert_eq!(status(cx, &state), None, "a silent daemon sets no status");
}

#[gpui_kit::test]
fn new_agent_waits_for_each_working_copy(cx: &mut TestAppContext) {
    let fake = Rc::new(FakeCommands::default());
    let (window, _state) = open_pane(
        cx,
        ShellOptions {
            model: connected_with(
                vec![repo("/path/to/shop-web", 0), repo("/path/to/shop-api", 1)],
                defaults_with(Isolation::Worktree),
                None,
            ),
            commands: Some(fake.clone()),
            command_timeout: Some(Duration::from_secs(5)),
            ..Default::default()
        },
    );
    click(cx, window, NEW_AGENT_ID);
    assert_eq!(fake.creates.borrow().len(), 1, "the create is held");
    // Two copies, made one after the other: ten minutes each and a minute more.
    cx.executor().advance_clock(Duration::from_secs(1259));
    cx.run_until_parked();
    assert!(disabled(cx, window, NEW_AGENT_ID), "still waiting");
    assert_eq!(notice(cx, window), None, "not given up yet");
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    assert_eq!(notice(cx, window).as_deref(), Some(DAEMON_SILENT_TEXT));
}

/// Before the defaults load, New agent's create waits as for a set, which the daemon may make
/// under its own worktree default; its line does not say working copies are being made, which
/// is not known yet.
#[gpui_kit::test]
fn before_the_defaults_load_new_agent_waits_as_for_a_set_and_says_nothing_of_copies(
    cx: &mut TestAppContext,
) {
    let fake = Rc::new(FakeCommands::default());
    let (window, _state) = open_pane(
        cx,
        ShellOptions {
            model: connected(
                vec![],
                vec![repo("/path/to/shop-web", 0), repo("/path/to/shop-api", 1)],
            ),
            commands: Some(fake.clone()),
            command_timeout: Some(Duration::from_secs(5)),
            ..Default::default()
        },
    );
    click(cx, window, NEW_AGENT_ID);
    assert_eq!(fake.creates.borrow().len(), 1, "the create is held");
    assert!(
        !drawn(cx, window, NEW_AGENT_NOTE_ID),
        "no line: a set is not known yet"
    );
    cx.executor().advance_clock(Duration::from_secs(1259));
    cx.run_until_parked();
    assert!(disabled(cx, window, NEW_AGENT_ID), "still waiting");
    assert_eq!(notice(cx, window), None, "not given up yet");
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    assert_eq!(notice(cx, window).as_deref(), Some(DAEMON_SILENT_TEXT));
}

#[gpui_kit::test]
fn new_agent_in_docker_sandboxes_sends_its_sandbox_and_waits_for_its_set(cx: &mut TestAppContext) {
    let alpha = repo("/path/to/alpha", 0);
    let fake = Rc::new(FakeCommands::default());
    // Docker Sandboxes' held status is ready: its entry is offered, with no agent in it.
    let mut model = connected(vec![], vec![alpha.clone()]);
    model.apply(Action::AgentDefaultsLoaded(defaults_with(
        Isolation::Worktree,
    )));
    model.apply(Action::ProgramsLoaded(claude_ok(with_tools(vec![
        tool_status(
            SandboxKind::DockerSandboxes,
            SandboxState::Ready,
            Some("0.55.0"),
            None,
            &[],
        ),
    ]))));
    let (window, _state) = open_pane(
        cx,
        ShellOptions {
            model,
            commands: Some(fake.clone()),
            command_timeout: Some(Duration::from_secs(5)),
            ..Default::default()
        },
    );
    choose_entry(cx, window, 1, "alpha in Docker Sandboxes, /path/to/alpha");
    assert_eq!(*fake.isolations.borrow(), [None]);
    assert_eq!(
        *fake.sandboxes.borrow(),
        [Some(SandboxChoice::DockerSandboxes)]
    );
    // A worktree agent gets the set in Docker Sandboxes too: one copy's ten minutes and a
    // minute more, past Docker Sandboxes' own ten minutes.
    let wait = SET_COPY_TIMEOUT + Duration::from_secs(60);
    assert!(wait > SANDBOX_CREATE_TIMEOUT);
    cx.executor().advance_clock(wait - Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(
        notice(cx, window),
        None,
        "still waited for a second before eleven minutes"
    );
    // A notice hides itself after a while: the button says the wait goes on.
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find(NEW_AGENT_ID).disabled(),
            Some(true),
            "still waiting just before eleven minutes"
        );
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(notice(cx, window).as_deref(), Some(DAEMON_SILENT_TEXT));
}

#[gpui_kit::test]
fn a_close_refused_while_its_sandbox_is_cleared_up_says_the_daemon_s_sentence(
    cx: &mut TestAppContext,
) {
    const CLEARING: &str =
        "This agent's sandbox is being cleared up after its last turn; try again in a moment.";
    let mercury = Agent {
        sandbox: Some(AgentSandbox {
            provider: SandboxKind::DockerSandboxes,
            policy: None,
        }),
        ..agent_with("Mercury", 0, 200.0, AgentState::Done)
    };
    let fake = Rc::new(FakeCommands::default());
    fake.close_results
        .borrow_mut()
        .push_back(Err(LinkError::Client(ClientError::Api {
            status: 409,
            code: "turn_in_progress".into(),
            message: CLEARING.into(),
        })));
    let (window, _state) =
        open_with_commands(cx, connected(vec![mercury.clone()], vec![]), &fake, None);
    ask_to_close(cx, window, agent_row_id(mercury.id));
    cx.update_window(window.into(), |_, window, cx| {
        window.click(CONFIRM_CLOSE_ID, cx)
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
    cx.run_until_parked();
    assert_eq!(notice(cx, window).as_deref(), Some(CLEARING));
}

#[gpui_kit::test]
fn a_container_agent_s_row_shows_its_mark(cx: &mut TestAppContext) {
    let mercury = Agent {
        isolation: Isolation::Container,
        ..agent_with("Mercury", 0, 200.0, AgentState::Idle)
    };
    let venus = agent_with("Venus", 5, 260.0, AgentState::Idle);
    let fake = Rc::new(FakeCommands::default());
    let (window, _state) = open_with_commands(
        cx,
        connected(vec![mercury.clone(), venus.clone()], vec![]),
        &fake,
        None,
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let mark: ElementId = agent_mark_id(mercury.id, AgentMark::Container);
        let texts: Vec<String> = texts_within(window, &mark)
            .into_iter()
            .map(|(text, _)| text)
            .collect();
        assert_eq!(texts, ["Container"]);
        assert!(
            window
                .try_find(agent_mark_id(venus.id, AgentMark::Container))
                .is_none(),
            "a worktree agent's row has no mark"
        );
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
}

#[gpui_kit::test]
fn a_sandboxed_agent_s_row_shows_its_tool_s_mark(cx: &mut TestAppContext) {
    let mercury = Agent {
        sandbox: Some(AgentSandbox {
            provider: SandboxKind::DockerSandboxes,
            policy: None,
        }),
        ..agent_with("Mercury", 0, 200.0, AgentState::Idle)
    };
    let venus = agent_with("Venus", 5, 260.0, AgentState::Idle);
    let fake = Rc::new(FakeCommands::default());
    let (window, _state) = open_with_commands(
        cx,
        connected(vec![mercury.clone(), venus.clone()], vec![]),
        &fake,
        None,
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let mark: ElementId = agent_mark_id(mercury.id, AgentMark::DockerSandboxes);
        let texts: Vec<String> = texts_within(window, &mark)
            .into_iter()
            .map(|(text, _)| text)
            .collect();
        assert_eq!(texts, ["Docker Sandboxes"]);
        assert!(
            window
                .try_find(agent_mark_id(mercury.id, AgentMark::Container))
                .is_none(),
            "a sandboxed agent is not in a container"
        );
        for mark in [AgentMark::StrandsBox, AgentMark::DockerSandboxes] {
            assert!(
                window.try_find(agent_mark_id(venus.id, mark)).is_none(),
                "an agent with no sandbox has no tool's mark"
            );
        }
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
}

#[gpui_kit::test]
fn a_refused_container_create_shows_the_daemon_s_sentence(cx: &mut TestAppContext) {
    let alpha = repo("/path/to/alpha", 0);
    let fake = Rc::new(FakeCommands::default());
    let sentence = "Docker is installed but not running. Start it, then press Check.";
    fake.create_results
        .borrow_mut()
        .push_back(Err(LinkError::Client(ClientError::Api {
            status: 409,
            code: "container_unavailable".into(),
            message: sentence.into(),
        })));
    // A choice the engine cannot meet is still offered (a container agent is open).
    let model = connected_with_container_agent(
        vec![alpha.clone()],
        defaults_with(Isolation::Worktree),
        Some(claude_ok(programs_status(EngineState::NotRunning))),
    );
    let (window, state) = open_with_commands(cx, model, &fake, None);
    choose_entry(cx, window, 1, "alpha in a container, /path/to/alpha");
    assert_eq!(*fake.isolations.borrow(), [Some(Isolation::Container)]);
    assert_eq!(notice(cx, window).as_deref(), Some(sentence));
    assert_eq!(
        status(cx, &state),
        Some((
            StatusKind::Error,
            format!("Could not create the agent: {sentence}")
        ))
    );
}

#[gpui_kit::test]
fn a_container_clone_refused_with_a_row_s_words_shows_them_on_one_line(cx: &mut TestAppContext) {
    let alpha = repo("/path/to/alpha", 0);
    let fake = Rc::new(FakeCommands::default());
    fake.create_results
        .borrow_mut()
        .push_back(Err(LinkError::Client(ClientError::Api {
            status: 409,
            code: "container_clone_failed".into(),
            message: "The clone needs a token for example.invalid. Host Plug's sign-in on this runtime: No login\non this computer.".into(),
        })));
    let model = connected_with_container_agent(
        vec![alpha.clone()],
        defaults_with(Isolation::Worktree),
        Some(claude_ok(programs_status(EngineState::NotRunning))),
    );
    let (window, state) = open_with_commands(cx, model, &fake, None);
    choose_entry(cx, window, 1, "alpha in a container, /path/to/alpha");
    let one_line = "The clone needs a token for example.invalid. Host Plug's sign-in on this runtime: No login on this computer.";
    assert_eq!(notice(cx, window).as_deref(), Some(one_line));
    assert_eq!(
        status(cx, &state),
        Some((
            StatusKind::Error,
            format!("Could not create the agent: {one_line}")
        ))
    );
}

#[gpui_kit::test]
fn a_default_changed_after_the_pane_opened_reaches_new_agent(cx: &mut TestAppContext) {
    let alpha = repo("/path/to/alpha", 0);
    let fake = Rc::new(FakeCommands::default());
    let model = connected_with(
        vec![alpha.clone()],
        defaults_with(Isolation::Worktree),
        Some(claude_ok(programs_status(EngineState::Unknown))),
    );
    let (window, state) = open_with_commands(cx, model, &fake, None);
    // Drawn under the worktree default (one entry: the chooser lists programs alone), then
    // the default changes, as Settings' save sends it.
    state.update(cx, |state, cx| {
        state.dispatch(
            Action::AgentDefaultsLoaded(defaults_with(Isolation::Container)),
            cx,
        )
    });
    cx.run_until_parked();
    click(cx, window, NEW_AGENT_PROGRAM_ID);
    assert_eq!(
        menu_entry(
            cx,
            window,
            program_repo_choice_id(AgentProgram::ClaudeCode, 1)
        )
        .map(|e| e.0)
        .as_deref(),
        Some("alpha in a worktree, /path/to/alpha"),
        "the chooser offers the other isolation"
    );
    assert!(
        fake.creates.borrow().is_empty(),
        "opening it created nothing"
    );
}

/// `agent`, in a container.
fn container(agent: Agent) -> Agent {
    Agent {
        isolation: Isolation::Container,
        ..agent
    }
}

/// The daemon's 409 answer with `code` and `message`.
fn refusal(code: &str, message: &str) -> LinkError {
    LinkError::Client(ClientError::Api {
        status: 409,
        code: code.into(),
        message: message.into(),
    })
}

const UNDELIVERED: &str = "This agent's container holds work that was not delivered. Deliver it first, or close it and discard the work.";

#[gpui_kit::test]
fn closing_a_container_agent_says_its_work_is_removed(cx: &mut TestAppContext) {
    let mercury = container(agent_with("Mercury", 0, 200.0, AgentState::Idle));
    let fake = Rc::new(FakeCommands::default());
    let (window, _state) =
        open_with_commands(cx, connected(vec![mercury.clone()], vec![]), &fake, None);
    ask_to_close(cx, window, agent_row_id(mercury.id));
    cx.update_window(window.into(), |_, window, cx| {
        assert_eq!(
            window.find(CLOSE_DESCRIPTION_ID).value(),
            Some(CLOSE_CONTAINER_TEXT)
        );
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(!dialog_open(cx, window));
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(agent_row_id(mercury.id), cx);
        window.press("backspace", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(dialog_open(cx, window), "backspace asks first");
    cx.update_window(window.into(), |_, window, _| {
        assert_eq!(
            window.find(CLOSE_DESCRIPTION_ID).value(),
            Some(CLOSE_CONTAINER_TEXT)
        );
    })
    .unwrap();
    assert!(fake.closes.borrow().is_empty(), "nothing was closed");
}

#[gpui_kit::test]
fn undelivered_work_asks_again_and_only_close_and_discard_discards(cx: &mut TestAppContext) {
    let mercury = container(agent_with("Mercury", 0, 200.0, AgentState::Idle));
    let fake = Rc::new(FakeCommands::default());
    for _ in 0..2 {
        fake.close_results
            .borrow_mut()
            .push_back(Err(refusal("undelivered_work", UNDELIVERED)));
    }
    let (window, state) =
        open_with_commands(cx, connected(vec![mercury.clone()], vec![]), &fake, None);
    ask_to_close(cx, window, agent_row_id(mercury.id));
    cx.update_window(window.into(), |_, window, cx| {
        window.click(CONFIRM_CLOSE_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert!(dialog_open(cx, window), "a second question");
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find(DISCARD_TITLE_ID).value(),
            Some("Discard the work of Mercury?")
        );
        assert_eq!(
            window.find(DISCARD_DESCRIPTION_ID).value(),
            Some(UNDELIVERED)
        );
        assert_eq!(
            window.find(CANCEL_DISCARD_ID).focused(),
            Some(true),
            "Cancel is the default"
        );
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(!dialog_open(cx, window), "Enter dismissed it");
    assert!(fake.discards.borrow().is_empty(), "Enter discards nothing");
    assert_eq!(
        notice(cx, window),
        None,
        "the refusal is asked, not noticed"
    );

    ask_to_close(cx, window, agent_row_id(mercury.id));
    cx.update_window(window.into(), |_, window, cx| {
        window.click(CONFIRM_CLOSE_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(CONFIRM_DISCARD_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(*fake.closes.borrow(), [mercury.id, mercury.id]);
    assert_eq!(*fake.discards.borrow(), [mercury.id]);
    assert_eq!(
        status(cx, &state),
        Some((StatusKind::Info, "Agent Mercury closed".into()))
    );
}

#[gpui_kit::test]
fn undelivered_work_with_the_engine_s_sentence_shows_that_sentence(cx: &mut TestAppContext) {
    let sentence = "Docker is installed but not running. Start it, then press Check.";
    let mercury = container(agent_with("Mercury", 0, 200.0, AgentState::Idle));
    let fake = Rc::new(FakeCommands::default());
    fake.close_results
        .borrow_mut()
        .push_back(Err(refusal("undelivered_work", sentence)));
    let (window, _state) =
        open_with_commands(cx, connected(vec![mercury.clone()], vec![]), &fake, None);
    ask_to_close(cx, window, agent_row_id(mercury.id));
    cx.update_window(window.into(), |_, window, cx| {
        window.click(CONFIRM_CLOSE_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert!(dialog_open(cx, window), "a second question");
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find(DISCARD_DESCRIPTION_ID).value(), Some(sentence));
        assert!(
            window.try_find(CONFIRM_DISCARD_ID).is_some(),
            "Close and discard is offered"
        );
    })
    .unwrap();
    assert!(
        fake.discards.borrow().is_empty(),
        "nothing discarded until it is chosen"
    );
}

#[gpui_kit::test]
fn another_refusal_of_a_close_offers_no_discard(cx: &mut TestAppContext) {
    let mercury = container(agent_with("Mercury", 0, 200.0, AgentState::Working));
    let fake = Rc::new(FakeCommands::default());
    fake.close_results.borrow_mut().push_back(Err(refusal(
        "turn_in_progress",
        "a turn is already in progress for this agent",
    )));
    let (window, state) =
        open_with_commands(cx, connected(vec![mercury.clone()], vec![]), &fake, None);
    ask_to_close(cx, window, agent_row_id(mercury.id));
    cx.update_window(window.into(), |_, window, cx| {
        window.click(CONFIRM_CLOSE_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert!(!dialog_open(cx, window), "no second question");
    assert_eq!(
        notice(cx, window).as_deref(),
        Some("a turn is already in progress for this agent")
    );
    assert_eq!(
        status(cx, &state),
        Some((
            StatusKind::Error,
            "Could not close the agent: a turn is already in progress for this agent".into()
        ))
    );
    cx.update_window(window.into(), |_, window, _| {
        assert!(window.try_find(DISCARD_TITLE_ID).is_none())
    })
    .unwrap();
    assert!(fake.discards.borrow().is_empty());
}

#[gpui_kit::test]
fn a_discarding_close_refused_for_undelivered_work_shows_the_refusal_and_asks_no_more(
    cx: &mut TestAppContext,
) {
    let mercury = container(agent_with("Mercury", 0, 200.0, AgentState::Idle));
    let fake = Rc::new(FakeCommands::default());
    fake.close_results
        .borrow_mut()
        .push_back(Err(refusal("undelivered_work", UNDELIVERED)));
    fake.discard_results
        .borrow_mut()
        .push_back(Err(refusal("undelivered_work", UNDELIVERED)));
    let (window, state) =
        open_with_commands(cx, connected(vec![mercury.clone()], vec![]), &fake, None);
    ask_to_close(cx, window, agent_row_id(mercury.id));
    cx.update_window(window.into(), |_, window, cx| {
        window.click(CONFIRM_CLOSE_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(CONFIRM_DISCARD_ID, cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        *fake.discards.borrow(),
        [mercury.id],
        "the discard was sent"
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find(DISCARD_TITLE_ID).is_none(),
            "the question is not asked again"
        );
    })
    .unwrap();
    assert!(!dialog_open(cx, window), "no dialog is left open");
    assert_eq!(notice(cx, window).as_deref(), Some(UNDELIVERED));
    assert_eq!(
        status(cx, &state),
        Some((
            StatusKind::Error,
            format!("Could not close the agent: {UNDELIVERED}")
        ))
    );
    assert_eq!(
        *fake.closes.borrow(),
        [mercury.id],
        "no other close was sent"
    );
    assert_eq!(
        *fake.discards.borrow(),
        [mercury.id],
        "no other discard was sent"
    );
}

/// The accessible labels in the open menu, in reading order.
fn menu_labels(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Vec<String> {
    with_window(cx, window, |window, _| {
        window
            .within("popup-menu")
            .elements()
            .into_iter()
            .filter_map(|element| element.label().map(str::to_owned))
            .collect()
    })
}

fn with_programs(mut model: ShellModel) -> ShellModel {
    model.apply(Action::ProgramsLoaded(status_of(vec![
        program_entry(AgentProgram::ClaudeCode, ProgramState::Ok),
        program_entry(AgentProgram::Agy, ProgramState::Ok),
        program_entry(AgentProgram::Codex, ProgramState::Unsupported),
    ])));
    model
}

#[gpui_kit::test]
fn a_program_chosen_creates_its_agent_under_it(cx: &mut TestAppContext) {
    let fake = Rc::new(FakeCommands::default());
    let one = repo("/path/to/alpha", 0);
    let (window, _) = open_with_commands(
        cx,
        with_programs(connected(vec![], vec![one.clone()])),
        &fake,
        None,
    );
    click(cx, window, NEW_AGENT_PROGRAM_ID);
    assert_eq!(
        menu_entry(
            cx,
            window,
            new_agent_program_item_id(AgentProgram::ClaudeCode)
        )
        .map(|e| e.0)
        .as_deref(),
        Some("New agent with Claude Code (default)")
    );
    click(cx, window, new_agent_program_item_id(AgentProgram::Agy));
    assert_eq!(*fake.creates.borrow(), [one.id]);
    assert_eq!(*fake.programs.borrow(), [Some(AgentProgram::Agy)]);
}

#[gpui_kit::test]
fn new_agents_own_click_leaves_the_program_to_the_daemon(cx: &mut TestAppContext) {
    let fake = Rc::new(FakeCommands::default());
    let (window, _) = open_with_commands(
        cx,
        with_programs(connected(vec![], vec![repo("/path/to/alpha", 0)])),
        &fake,
        None,
    );
    click(cx, window, NEW_AGENT_ID);
    assert_eq!(*fake.programs.borrow(), [None]);
}

#[gpui_kit::test]
fn with_several_repositories_each_program_lists_them(cx: &mut TestAppContext) {
    let fake = Rc::new(FakeCommands::default());
    // Entry 0 is New agent's repository: with nothing chosen yet, the oldest with source
    // control.
    let (alpha, beta) = (repo("/path/to/alpha", 0), repo("/path/to/beta", 1));
    let (window, _) = open_with_commands(
        cx,
        with_programs(connected(vec![], vec![alpha.clone(), beta.clone()])),
        &fake,
        None,
    );
    click(cx, window, NEW_AGENT_PROGRAM_ID);
    assert!(menu_entry(
        cx,
        window,
        program_repo_choice_id(AgentProgram::ClaudeCode, 1)
    )
    .is_some());
    let (alpha_entry, beta_entry) = ("alpha, /path/to/alpha", "beta, /path/to/beta");
    assert_eq!(
        menu_labels(cx, window),
        [
            new_agent_item_text(AgentProgram::ClaudeCode, AgentProgram::ClaudeCode).as_str(),
            alpha_entry,
            beta_entry,
            new_agent_item_text(AgentProgram::Agy, AgentProgram::ClaudeCode).as_str(),
            alpha_entry,
            beta_entry,
            "New agent with Codex, This daemon cannot run Codex yet.",
        ],
        "each program heads its own entries"
    );
    click(cx, window, program_repo_choice_id(AgentProgram::Agy, 0));
    assert_eq!(*fake.creates.borrow(), [alpha.id]);
    assert_eq!(*fake.programs.borrow(), [Some(AgentProgram::Agy)]);
}

#[gpui_kit::test]
fn the_chooser_ticks_no_entry(cx: &mut TestAppContext) {
    let fake = Rc::new(FakeCommands::default());
    let (alpha, beta) = (repo("/path/to/alpha", 0), repo("/path/to/beta", 1));
    let (window, _) = open_with_commands(
        cx,
        with_programs(connected(vec![], vec![alpha, beta])),
        &fake,
        None,
    );
    click(cx, window, NEW_AGENT_PROGRAM_ID);
    for program in [AgentProgram::ClaudeCode, AgentProgram::Agy] {
        for ix in 0..2 {
            assert_eq!(
                menu_entry(cx, window, program_repo_choice_id(program, ix)).map(|e| e.1),
                Some(false),
                "{program:?}'s entry {ix} is not ticked"
            );
        }
    }
}

/// New agent's chooser open at `scale` on `repos`, the programs status loaded and a worktree
/// default with no sandbox, so it ends with its last line.
fn chooser_at(
    cx: &mut TestAppContext,
    repos: Vec<Repo>,
    scale: f64,
    fake: &Rc<FakeCommands>,
) -> WindowHandle<Root> {
    let model = with_programs(connected_with(
        repos,
        defaults_with(Isolation::Worktree),
        None,
    ));
    let (window, state) = open_with_commands(cx, model, fake, None);
    state.update(cx, |state, cx| {
        let mut settings = state.appearance_settings().clone();
        settings.text_scale = scale;
        state.set_appearance(settings, cx);
    });
    cx.run_until_parked();
    click(cx, window, NEW_AGENT_PROGRAM_ID);
    window
}

/// Codex's line in New agent's chooser: Codex cannot run, so its item draws this under its name.
const CODEX_LINE: &str = "This daemon cannot run Codex yet.";

/// One drawn line of the chooser's `text_xs` at `scale`: Codex's item (its name over its line)
/// less a one-line program item's height, both built by the same function. Each text's run is
/// narrower than its item, so each is drawn on one line.
fn one_text_xs_line_in_the_chooser(cx: &mut TestAppContext, scale: f64) -> Pixels {
    let fake = Rc::new(FakeCommands::default());
    let window = chooser_at(cx, vec![repo("/path/to/shop-web", 0)], scale, &fake);
    with_window(cx, window, |window, cx| {
        let codex = window
            .find(new_agent_program_item_id(AgentProgram::Codex))
            .bounds();
        let claude = window
            .find(new_agent_program_item_id(AgentProgram::ClaudeCode))
            .bounds();
        let name = new_agent_item_text(AgentProgram::ClaudeCode, AgentProgram::ClaudeCode);
        assert!(
            run_width(window, cx, &name, TEXT_SM) < claude.size.width
                && run_width(window, cx, CODEX_LINE, TEXT_XS) < codex.size.width,
            "each text of the two items fits one line: {claude:?}, {codex:?}"
        );
        codex.size.height - claude.size.height
    })
}

/// The chooser's last line in `window` wraps inside the menu: drawn on as many lines of `line`
/// as its sentence needs ([`assert_wraps`]), and drawn once, last.
fn assert_the_set_note_wraps(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    line: Pixels,
    what: &str,
) {
    let labels = menu_labels(cx, window);
    assert_eq!(
        labels
            .iter()
            .filter(|label| *label == NEW_AGENTS_GET_A_SET)
            .count(),
        1,
        "{what}: the line, once"
    );
    assert_eq!(
        labels.last().map(String::as_str),
        Some(NEW_AGENTS_GET_A_SET),
        "{what}: the last line"
    );
    with_window(cx, window, |window, cx| {
        let note = window.find(NEW_AGENT_SET_NOTE_ID).bounds();
        let menu = window.find("popup-menu").bounds();
        assert!(
            note.left() >= menu.left()
                && note.right() <= menu.right()
                && note.bottom() <= menu.bottom(),
            "{what}: {note:?} is not inside {menu:?}"
        );
        let needed = run_width(window, cx, NEW_AGENTS_GET_A_SET, TEXT_XS);
        assert_wraps(needed, note, line, &format!("chooser's last line ({what})"));
    });
}

#[gpui_kit::test]
fn the_chooser_s_last_line_says_new_agents_get_a_working_copy_of_every_repository(
    cx: &mut TestAppContext,
) {
    let (web, api) = (repo("/path/to/shop-web", 0), repo("/path/to/shop-api", 1));
    let line = one_text_xs_line_in_the_chooser(cx, 1.);
    // One repository: program items alone; two: program headings over the entries.
    for (what, repos) in [
        ("one repository", vec![web.clone()]),
        ("two", vec![web.clone(), api.clone()]),
    ] {
        let fake = Rc::new(FakeCommands::default());
        let window = chooser_at(cx, repos, 1., &fake);
        assert_eq!(
            menu_entry(cx, window, NEW_AGENT_SET_NOTE_ID),
            Some((NEW_AGENTS_GET_A_SET.to_owned(), false)),
            "{what}"
        );
        // Wider than the menu's widest (420 px) in one run of its size (`text_xs`).
        assert_the_set_note_wraps(cx, window, line, what);
        click(cx, window, NEW_AGENT_SET_NOTE_ID);
        assert!(
            menu_open(cx, window),
            "{what}: the sentence is not an entry"
        );
        assert!(fake.creates.borrow().is_empty(), "{what}");
    }
}

/// The largest text the Settings pane offers.
const LARGEST: f64 = 1.5;

#[gpui_kit::test]
fn the_chooser_s_last_line_wraps_in_the_menu_at_the_largest_text(cx: &mut TestAppContext) {
    let (web, api) = (repo("/path/to/shop-web", 0), repo("/path/to/shop-api", 1));
    let line = one_text_xs_line_in_the_chooser(cx, LARGEST);
    for (what, repos) in [
        ("one repository", vec![web.clone()]),
        ("two", vec![web.clone(), api.clone()]),
    ] {
        let fake = Rc::new(FakeCommands::default());
        let window = chooser_at(cx, repos, LARGEST, &fake);
        let rem = with_window(cx, window, |window, _| window.rem_size());
        assert_eq!(rem, px(16. * LARGEST as f32), "{what}: the text scale");
        assert_the_set_note_wraps(cx, window, line, what);
    }
}

#[gpui_kit::test]
fn the_chooser_says_nothing_of_working_copies_when_new_agents_get_none(cx: &mut TestAppContext) {
    let git = || vec![repo("/path/to/shop-web", 0), repo("/path/to/shop-api", 1)];
    let plain = || {
        git()
            .into_iter()
            .map(|r| Repo {
                source_control: None,
                ..r
            })
            .collect::<Vec<_>>()
    };
    for (what, model) in [
        (
            "a container default",
            connected_with(git(), defaults_with(Isolation::Container), None),
        ),
        ("no defaults loaded", connected(vec![], git())),
        (
            "no source control",
            connected_with(plain(), defaults_with(Isolation::Worktree), None),
        ),
    ] {
        let fake = Rc::new(FakeCommands::default());
        let (window, _state) = open_with_commands(cx, with_programs(model), &fake, None);
        click(cx, window, NEW_AGENT_PROGRAM_ID);
        assert!(menu_open(cx, window), "{what}: the chooser opens");
        assert_eq!(
            menu_entry(cx, window, NEW_AGENT_SET_NOTE_ID),
            None,
            "{what}"
        );
        assert!(
            menu_entry(
                cx,
                window,
                program_repo_choice_id(AgentProgram::ClaudeCode, 0)
            )
            .is_some(),
            "{what}: the entries as before"
        );
    }
}

#[gpui_kit::test]
fn the_chooser_s_last_line_shows_under_a_sandbox_default(cx: &mut TestAppContext) {
    // A worktree agent in Strands Box or Docker Sandboxes gets the set, as one with none does.
    let git = || vec![repo("/path/to/shop-web", 0), repo("/path/to/shop-api", 1)];
    for kind in [SandboxKind::StrandsBox, SandboxKind::DockerSandboxes] {
        let sandboxed = AgentDefaults {
            isolation: IsolationSettings {
                sandbox: SandboxSettings {
                    default: Some(kind),
                    ..Default::default()
                },
                ..defaults_with(Isolation::Worktree).isolation
            },
            ..Default::default()
        };
        let model = connected_with(git(), sandboxed, None);
        let fake = Rc::new(FakeCommands::default());
        let (window, _state) = open_with_commands(cx, with_programs(model), &fake, None);
        click(cx, window, NEW_AGENT_PROGRAM_ID);
        assert!(menu_open(cx, window), "{kind:?}: the chooser opens");
        assert_eq!(
            menu_entry(cx, window, NEW_AGENT_SET_NOTE_ID),
            Some((NEW_AGENTS_GET_A_SET.to_owned(), false)),
            "{kind:?}"
        );
    }
}

#[gpui_kit::test]
fn one_repository_with_a_sandbox_offered_lists_its_entries_under_each_program(
    cx: &mut TestAppContext,
) {
    let fake = Rc::new(FakeCommands::default());
    // Docker Sandboxes' held status is ready: the chooser lists its entries, while New agent's
    // own click still makes the agent at once.
    let mut status = status_of(vec![
        program_entry(AgentProgram::ClaudeCode, ProgramState::Ok),
        program_entry(AgentProgram::Agy, ProgramState::Ok),
    ]);
    status.sandboxes = vec![tool_status(
        SandboxKind::DockerSandboxes,
        SandboxState::Ready,
        Some("0.55.0"),
        None,
        &[],
    )];
    let mut model = connected(vec![], vec![repo("/path/to/alpha", 0)]);
    model.apply(Action::ProgramsLoaded(status));
    let (window, _) = open_with_commands(cx, model, &fake, None);
    click(cx, window, NEW_AGENT_PROGRAM_ID);
    assert_eq!(
        menu_entry(cx, window, program_repo_choice_id(AgentProgram::Agy, 1))
            .map(|e| e.0)
            .as_deref(),
        Some("alpha in Docker Sandboxes, /path/to/alpha")
    );
    click(cx, window, program_repo_choice_id(AgentProgram::Agy, 1));
    assert_eq!(*fake.programs.borrow(), [Some(AgentProgram::Agy)]);
    assert_eq!(
        *fake.sandboxes.borrow(),
        [Some(SandboxChoice::DockerSandboxes)]
    );
}

#[gpui_kit::test]
fn codex_is_shown_disabled_and_never_created(cx: &mut TestAppContext) {
    let fake = Rc::new(FakeCommands::default());
    let (window, _) = open_with_commands(
        cx,
        with_programs(connected(vec![], vec![repo("/path/to/alpha", 0)])),
        &fake,
        None,
    );
    click(cx, window, NEW_AGENT_PROGRAM_ID);
    assert_eq!(
        menu_entry(cx, window, new_agent_program_item_id(AgentProgram::Codex)),
        Some((
            "New agent with Codex, This daemon cannot run Codex yet.".into(),
            false
        ))
    );
    click(cx, window, new_agent_program_item_id(AgentProgram::Codex));
    assert!(menu_open(cx, window), "the menu stays open");
    assert!(fake.creates.borrow().is_empty());
}

#[gpui_kit::test]
fn no_status_no_program_menu(cx: &mut TestAppContext) {
    let fake = Rc::new(FakeCommands::default());
    let (window, _) = open_with_commands(
        cx,
        connected(vec![], vec![repo("/path/to/alpha", 0)]),
        &fake,
        None,
    );
    let disabled = cx
        .update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.find(NEW_AGENT_PROGRAM_ID).disabled() == Some(true)
        })
        .unwrap_or_else(|e| panic!("the window: {e}"));
    assert!(disabled);
    click(cx, window, NEW_AGENT_ID);
    assert_eq!(*fake.programs.borrow(), [None]);
}

#[gpui_kit::test]
fn without_a_status_a_press_on_the_program_menu_opens_nothing(cx: &mut TestAppContext) {
    let fake = Rc::new(FakeCommands::default());
    let (window, _) = open_with_commands(
        cx,
        connected(vec![], vec![repo("/path/to/alpha", 0)]),
        &fake,
        None,
    );
    click(cx, window, NEW_AGENT_PROGRAM_ID);
    assert!(!menu_open(cx, window), "a press on it opens no menu");
    assert!(fake.creates.borrow().is_empty());
}

#[gpui_kit::test]
fn while_a_create_runs_a_press_on_the_program_menu_opens_nothing(cx: &mut TestAppContext) {
    let fake = Rc::new(FakeCommands::default());
    let one = repo("/path/to/alpha", 0);
    let (window, _) = open_with_commands(
        cx,
        with_programs(connected(vec![], vec![one.clone()])),
        &fake,
        None,
    );
    // The fake leaves the create unanswered.
    click(cx, window, NEW_AGENT_ID);
    click(cx, window, NEW_AGENT_PROGRAM_ID);
    assert!(!menu_open(cx, window), "a press on it opens no menu");
    assert_eq!(*fake.creates.borrow(), [one.id], "nothing more is created");
    assert_eq!(*fake.programs.borrow(), [None]);
    assert!(disabled(cx, window, NEW_AGENT_PROGRAM_ID));
}

#[gpui_kit::test]
fn the_agent_row_marks_an_open_sidekick(cx: &mut TestAppContext) {
    let mercury = agent_with("Mercury", 0, 200.0, AgentState::Idle);
    let venus = agent_with("Venus", 1, 260.0, AgentState::Idle);
    let fake = Rc::new(FakeCommands::default());
    let model = connected(vec![mercury.clone(), venus.clone()], vec![]);
    let (window, state) = open_with_commands(cx, model, &fake, None);
    let open = |kind| Action::OpenTerminal {
        agent: mercury.id,
        slot: 0,
        kind,
    };
    let mark = |cx: &mut TestAppContext| {
        let mut found = (None, false);
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            found = (
                window
                    .try_find(agent_sidekick_mark_id(mercury.id))
                    .and_then(|mark| mark.label().map(str::to_owned)),
                window.try_find(agent_sidekick_mark_id(venus.id)).is_some(),
            );
        })
        .unwrap_or_else(|e| panic!("the window: {e}"));
        found
    };
    state.update(cx, |state, cx| {
        state.dispatch(open(TerminalKind::Shell), cx)
    });
    assert_eq!(mark(cx), (None, false), "a shell is no sidekick");
    let shell = CenterTab::Terminal {
        agent: mercury.id,
        slot: 0,
    };
    state.update(cx, |state, cx| state.dispatch(Action::CloseTab(shell), cx));
    state.update(cx, |state, cx| {
        state.dispatch(open(TerminalKind::Sidekick), cx)
    });
    assert_eq!(mark(cx), (Some(SIDEKICK_OPEN.to_owned()), false));
    state.update(cx, |state, cx| state.dispatch(Action::CloseTab(shell), cx));
    assert_eq!(mark(cx), (None, false), "gone at its close");
}
