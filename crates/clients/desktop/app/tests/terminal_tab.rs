//! The Terminal tab: it opens or attaches to an agent's terminal, draws what the shell writes,
//! answers what the shell asks but never a replayed question, comes back from a lost link, and
//! closes its terminal only when the person closes the tab. Headless (`#[gpui_kit::test]`): an
//! offline shell with a fake connection and fake terminal commands, no daemon, no shell, no
//! screen.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import would bring in
//! GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use common::intents::intent;
use common::steps::{frame, with_window};
use common::tab_groups::{open_tabs_shell_with, TabsShell};
use common::terminals::{AttachAnswer, FakeTerminals};
use common::ui::{agent, fake_connection, open_shell_options};
use gpui_kit::base::Placement;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size, AppContext as _, Entity, Focusable as _, TestAppContext};
use helmsmith_client::{ClientError, SentFrame, TerminalEvent};
use helmsmith_desktop_app::app::agent_tools_vm::UNAVAILABLE;
use helmsmith_desktop_app::app::app_state::AppStateStore;
use helmsmith_desktop_app::app::link::LinkError;
use helmsmith_desktop_app::app::model::{Action, CenterTab, Connection};
use helmsmith_desktop_app::app::terminals::view::{
    terminal_cells_id, terminal_grid_id, TerminalState, AT_MOST_FOUR, FLOW_STEP, NEW_SHELL_ID,
    NEW_SIDEKICK, NEW_SIDEKICK_ID, NEW_TERMINAL_ID, REPLACED, SIDEKICK_GONE, SIDEKICK_NOT_READY,
    SIDEKICK_STARTING, TERMINAL_BAR_ID, TERMINAL_PADDING,
};
use helmsmith_desktop_app::app::terminals::{PipeError, TerminalPanel, TerminalView};
use helmsmith_desktop_app::app::views::chat::{
    CHAT_ACTIONS_ID, CHAT_HEADER_ID, CHAT_SIDEKICK_ID, SIDEKICK,
};
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::agent::{Agent, Isolation};
use helmsmith_protocol::ids::{FlowRunId, TerminalId};
use helmsmith_protocol::intent::{FlowStepOrigin, Intent, IntentOrigin, IntentState, Phase};
use helmsmith_protocol::terminal::TerminalKind;

/// How long the shell waits after a change before it writes the layout.
const LAYOUT_SAVE_DELAY: Duration = Duration::from_millis(500);

/// A shell holding Mercury, connected, its terminal commands the fake.
struct Scene {
    shell: TabsShell,
    mercury: Agent,
    fake: Rc<FakeTerminals>,
}

fn options(fake: &Rc<FakeTerminals>) -> ShellOptions {
    ShellOptions {
        terminal_commands: Some(fake.clone()),
        ..Default::default()
    }
}

impl Scene {
    fn open(cx: &mut TestAppContext) -> Scene {
        Self::open_with(cx, agent("Mercury"), &[])
    }

    /// A shell holding `mercury` and `others`, connected, its terminal commands the fake.
    fn open_with(cx: &mut TestAppContext, mercury: Agent, others: &[&Agent]) -> Scene {
        let fake = Rc::new(FakeTerminals::default());
        let mut agents = vec![&mercury];
        agents.extend_from_slice(others);
        let shell = open_tabs_shell_with(cx, options(&fake), (1200., 800.), &agents, &[]);
        Scene {
            shell,
            mercury,
            fake,
        }
    }

    /// Opens Mercury's first terminal tab.
    fn open_terminal(&self, cx: &mut TestAppContext) {
        self.shell.dispatch(cx, self.opens(0));
    }

    fn opens(&self, slot: u8) -> Action {
        Action::OpenTerminal {
            agent: self.mercury.id,
            slot,
            kind: TerminalKind::Shell,
        }
    }

    fn opens_sidekick(&self, slot: u8) -> Action {
        Action::OpenTerminal {
            agent: self.mercury.id,
            slot,
            kind: TerminalKind::Sidekick,
        }
    }

    fn tab(&self, slot: u8) -> CenterTab {
        CenterTab::Terminal {
            agent: self.mercury.id,
            slot,
        }
    }

    /// The view of Mercury's terminal tab `slot`.
    fn view(&self, cx: &TestAppContext, slot: u8) -> Entity<TerminalView> {
        view_of(cx, &self.shell, self.tab(slot))
    }

    /// Pushes `event` on the pipe, then lets it be drawn.
    fn push(&self, cx: &mut TestAppContext, event: Result<TerminalEvent, PipeError>) {
        self.fake.push(event);
        frame(cx, self.shell.window);
    }

    fn bytes(&self, cx: &mut TestAppContext, bytes: &[u8]) {
        self.push(cx, Ok(TerminalEvent::Bytes(bytes.to_vec())));
    }

    fn replay(&self, cx: &mut TestAppContext, bytes: u64) {
        self.push(cx, Ok(TerminalEvent::Replay { cut: false, bytes }));
    }

    fn screen_text(&self, cx: &TestAppContext) -> String {
        let view = self.view(cx, 0);
        cx.read(|cx| view.read(cx).screen_text())
    }

    fn state(&self, cx: &TestAppContext) -> TerminalState {
        let view = self.view(cx, 0);
        cx.read(|cx| view.read(cx).state().clone())
    }

    /// The terminal Mercury's first tab holds.
    fn terminal(&self, cx: &TestAppContext) -> TerminalId {
        let view = self.view(cx, 0);
        let held = cx.read(|cx| view.read(cx).terminal());
        held.unwrap_or_else(|| panic!("the tab holds a terminal"))
    }

    /// Activates the window and puts the keyboard in the first terminal's grid: GPUI tells a
    /// view of focus changes only in an active window.
    fn focus_grid(&self, cx: &mut TestAppContext) {
        let view = self.view(cx, 0);
        let done = cx.update_window(self.shell.window.into(), |_, window, cx| {
            window.activate_window();
            view.read(cx).focus_handle(cx).focus(window, cx);
        });
        if let Err(e) = done {
            panic!("the shell's window: {e}");
        }
        frame(cx, self.shell.window);
    }

    /// Whether the `+` of the shown terminal is drawn disabled.
    fn plus_disabled(&self, cx: &mut TestAppContext) -> bool {
        common::steps::disabled(cx, self.shell.window, NEW_TERMINAL_ID)
    }

    /// Opens the `+` menu of the shown terminal and chooses `item`.
    fn choose_new(&self, cx: &mut TestAppContext, item: &'static str) {
        common::steps::click(cx, self.shell.window, NEW_TERMINAL_ID);
        common::steps::click(cx, self.shell.window, item);
    }

    /// Presses `key` in terminal tab `slot`'s grid.
    fn press(&self, cx: &mut TestAppContext, slot: u8, key: &str) {
        let view = self.view(cx, slot);
        let pressed = cx.update_window(self.shell.window.into(), |_, window, cx| {
            view.read(cx).focus_handle(cx).focus(window, cx);
            window.press(key, cx);
        });
        if let Err(e) = pressed {
            panic!("the shell's window: {e}");
        }
        frame(cx, self.shell.window);
    }

    /// Opens (or shows) `agent`'s chat tab.
    fn open_chat(&self, cx: &mut TestAppContext, agent: &Agent) {
        self.shell.dispatch(cx, Action::OpenTab(agent.id));
    }

    /// Presses the shown chat's Sidekick button.
    fn press_sidekick(&self, cx: &mut TestAppContext) {
        common::steps::click(cx, self.shell.window, CHAT_SIDEKICK_ID);
    }

    /// Whether the shown chat's Sidekick button is drawn disabled.
    fn sidekick_disabled(&self, cx: &mut TestAppContext) -> bool {
        common::steps::disabled(cx, self.shell.window, CHAT_SIDEKICK_ID)
    }

    /// The shown chat's Sidekick button's text and its tooltip, which is also its accessible
    /// description (a managed tooltip paints no text the harness records); `None` when it is
    /// not drawn.
    fn sidekick_button(&self, cx: &mut TestAppContext) -> Option<(String, String)> {
        with_window(cx, self.shell.window, |window, _| {
            let found = window.try_find(CHAT_SIDEKICK_ID)?;
            let text = found.label().unwrap_or_default().to_owned();
            let tooltip = found.description().unwrap_or_default().to_owned();
            Some((text, tooltip))
        })
    }

    /// The shell's active tab, and the kind its tabs keep for it.
    fn active(&self, cx: &TestAppContext) -> (Option<CenterTab>, TerminalKind) {
        cx.read(|cx| {
            let state = self.shell.state.read(cx);
            let tabs = state.services().tabs.read(cx);
            let active = tabs.active_tab();
            let kind = active.map_or(TerminalKind::Shell, |tab| tabs.terminal_kind(tab));
            (active, kind)
        })
    }

    /// The bar's text as the last frame drew it.
    fn bar(&self, cx: &mut TestAppContext) -> Option<String> {
        with_window(cx, self.shell.window, |window, _| {
            window
                .try_find(TERMINAL_BAR_ID)
                .and_then(|found| found.label().map(str::to_owned))
        })
    }
}

/// The view of open tab `tab` of `shell`.
fn view_of(cx: &TestAppContext, shell: &TabsShell, tab: CenterTab) -> Entity<TerminalView> {
    let found = cx.read(|cx| {
        let center = shell.shell.read(cx).center_panel().read(cx);
        let view = center.tab_view(tab)?;
        let panel = view.downcast::<TerminalPanel>().ok()?;
        Some(panel.read(cx).view().clone())
    });
    found.unwrap_or_else(|| panic!("the terminal tab is open"))
}

/// The cursor report a fresh screen gives.
const HOME_REPORT: &[u8] = b"\x1b[1;1R";

#[gpui_kit::test]
fn a_terminal_tab_opens_starts_and_draws_what_the_shell_writes(cx: &mut TestAppContext) {
    let scene = Scene::open(cx);
    scene.open_terminal(cx);
    let opens = scene.fake.opens();
    assert_eq!(opens.len(), 1);
    let (agent, size) = opens[0];
    assert_eq!(agent, scene.mercury.id);
    assert!(size.cols >= 2 && size.rows >= 1, "a measured size");
    assert_eq!(
        scene.fake.attaches(),
        [(scene.mercury.id, scene.terminal(cx))]
    );
    scene.replay(cx, 0);
    scene.bytes(cx, b"hello\r\n$ ");
    assert!(
        scene.screen_text(cx).starts_with("hello\n$"),
        "{}",
        scene.screen_text(cx)
    );
    assert_eq!(scene.state(cx), TerminalState::Live);
    assert_eq!(scene.shell.text(cx), "[Terminal · Mercury*]");
}

#[gpui_kit::test]
fn a_frame_with_wide_characters_and_colours_draws(cx: &mut TestAppContext) {
    let scene = Scene::open(cx);
    scene.open_terminal(cx);
    scene.replay(cx, 0);
    scene.bytes(cx, "\x1b[41m日本\x1b[0mx\r\n".as_bytes());
    // Focused, so the cursor is filled over the cell it is on.
    let view = scene.view(cx, 0);
    let focused = cx.update_window(scene.shell.window.into(), |_, window, cx| {
        view.read(cx).focus_handle(cx).focus(window, cx);
    });
    if let Err(e) = focused {
        panic!("the shell's window: {e}");
    }
    frame(cx, scene.shell.window);
    assert!(
        scene.screen_text(cx).starts_with("日本x"),
        "{}",
        scene.screen_text(cx)
    );
}

#[gpui_kit::test]
fn the_terminal_s_answers_go_back_as_input(cx: &mut TestAppContext) {
    let scene = Scene::open(cx);
    scene.open_terminal(cx);
    scene.replay(cx, 0);
    scene.bytes(cx, b"\x1b[6n");
    assert_eq!(scene.fake.written(), [HOME_REPORT.to_vec()]);
}

#[gpui_kit::test]
fn a_reattach_answers_no_old_query(cx: &mut TestAppContext) {
    let scene = Scene::open(cx);
    scene.open_terminal(cx);
    let replay = b"\x1b[6n\x1b]11;?\x07\x1b]52;c;aGk=\x07old".to_vec();
    scene.replay(cx, replay.len() as u64);
    scene.bytes(cx, &replay);
    assert!(scene.fake.written().is_empty(), "nothing answered");
    assert_eq!(cx.read_from_clipboard(), None, "nothing copied");
    assert!(scene.screen_text(cx).starts_with("old"));
    scene.bytes(cx, b"\x1b[6n");
    assert_eq!(scene.fake.written(), [b"\x1b[1;4R".to_vec()]);
}

#[gpui_kit::test]
fn a_replay_split_across_events_is_cut_at_its_length(cx: &mut TestAppContext) {
    let scene = Scene::open(cx);
    scene.open_terminal(cx);
    scene.replay(cx, 6);
    scene.bytes(cx, b"\x1b[6na");
    scene.bytes(cx, b"b\x1b[6n");
    assert_eq!(scene.fake.written(), [b"\x1b[1;3R".to_vec()]);
}

#[gpui_kit::test]
fn a_zero_length_replay_feeds_everything_live(cx: &mut TestAppContext) {
    let scene = Scene::open(cx);
    scene.open_terminal(cx);
    scene.replay(cx, 0);
    scene.bytes(cx, b"\x1b[6n");
    assert_eq!(scene.fake.written(), [HOME_REPORT.to_vec()]);
}

/// A program's OSC 52 write of `text`, which is a multiple of 3 bytes of `a`.
fn osc52_of_as(count: usize) -> Vec<u8> {
    let mut bytes = b"\x1b]52;c;".to_vec();
    bytes.extend("YWFh".repeat(count / 3).into_bytes());
    bytes.push(0x07);
    bytes
}

#[gpui_kit::test]
fn an_osc52_copy_from_the_focused_tab_reaches_the_clipboard(cx: &mut TestAppContext) {
    let scene = Scene::open(cx);
    scene.open_terminal(cx);
    scene.replay(cx, 0);
    scene.focus_grid(cx);
    scene.bytes(cx, b"\x1b]52;c;aGk=\x07");
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some("hi"));
}

#[gpui_kit::test]
fn an_osc52_copy_from_a_tab_without_the_keyboard_is_dropped(cx: &mut TestAppContext) {
    let scene = Scene::open(cx);
    scene.open_terminal(cx);
    scene.replay(cx, 0);
    scene.bytes(cx, b"\x1b]52;c;aGk=\x07");
    assert_eq!(cx.read_from_clipboard(), None);
}

#[gpui_kit::test]
fn an_osc52_copy_from_a_tab_not_shown_is_dropped(cx: &mut TestAppContext) {
    let scene = Scene::open(cx);
    scene.open_terminal(cx);
    scene.replay(cx, 0);
    scene.focus_grid(cx);
    scene.shell.dispatch(cx, Action::OpenTab(scene.mercury.id));
    scene.bytes(cx, b"\x1b]52;c;aGk=\x07");
    assert_eq!(cx.read_from_clipboard(), None);
}

#[gpui_kit::test]
fn an_osc52_copy_too_large_is_dropped(cx: &mut TestAppContext) {
    let scene = Scene::open(cx);
    scene.open_terminal(cx);
    scene.replay(cx, 0);
    scene.focus_grid(cx);
    scene.bytes(cx, &osc52_of_as(300 * 1024));
    assert_eq!(cx.read_from_clipboard(), None);
    // So large an event is a turn's whole budget: the reader pauses after it.
    cx.executor().advance_clock(Duration::from_millis(10));
    scene.bytes(cx, &osc52_of_as(30));
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(
        copied.as_deref(),
        Some("a".repeat(30).as_str()),
        "a small one still goes"
    );
}

#[gpui_kit::test]
fn an_unfinished_synchronized_update_is_drawn_after_its_deadline(cx: &mut TestAppContext) {
    let scene = Scene::open(cx);
    scene.open_terminal(cx);
    scene.replay(cx, 0);
    scene.bytes(cx, b"\x1b[?2026hlate");
    assert!(!scene.screen_text(cx).contains("late"));
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    assert!(scene.screen_text(cx).contains("late"));
}

#[gpui_kit::test]
fn a_lost_link_reattaches_and_redraws(cx: &mut TestAppContext) {
    let scene = Scene::open(cx);
    scene.open_terminal(cx);
    let terminal = scene.terminal(cx);
    scene.replay(cx, 0);
    scene.bytes(cx, b"before");
    scene.push(
        cx,
        Err(PipeError::Link(LinkError::Client(ClientError::Transport(
            "reset".into(),
        )))),
    );
    assert_eq!(scene.state(cx), TerminalState::Reconnecting);
    assert_eq!(scene.bar(cx).as_deref(), Some("Reconnecting…"));
    // The link noticed too, and is back.
    scene
        .shell
        .dispatch(cx, Action::ConnectionChanged(Connection::Reconnecting));
    assert_eq!(scene.fake.attaches().len(), 1, "not while the link is away");
    scene
        .shell
        .dispatch(cx, Action::ConnectionChanged(Connection::Connected));
    assert_eq!(
        scene.fake.attaches(),
        [(scene.mercury.id, terminal), (scene.mercury.id, terminal)]
    );
    let replay = b"\x1b[2J\x1b[Hafter";
    scene.replay(cx, replay.len() as u64);
    scene.bytes(cx, replay);
    assert_eq!(scene.screen_text(cx).trim_end(), "after");
    assert_eq!(scene.state(cx), TerminalState::Live);
}

#[gpui_kit::test]
fn a_lost_link_retries_while_connected(cx: &mut TestAppContext) {
    let scene = Scene::open(cx);
    scene.open_terminal(cx);
    scene.replay(cx, 0);
    scene.push(
        cx,
        Err(PipeError::Stream(
            helmsmith_client::TerminalStreamError::Silent,
        )),
    );
    assert_eq!(scene.state(cx), TerminalState::Reconnecting);
    assert_eq!(scene.fake.attaches().len(), 1);
    // The connection's state is told of other things: none of them is a reconnect.
    let connection = cx.read(|cx| scene.shell.state.read(cx).services().connection.clone());
    connection.update(cx, |_, cx| cx.notify());
    frame(cx, scene.shell.window);
    assert_eq!(scene.fake.attaches().len(), 1, "not before its wait");
    cx.executor().advance_clock(Duration::from_millis(1100));
    cx.run_until_parked();
    assert_eq!(scene.fake.attaches().len(), 2, "after 1 s");
}

#[gpui_kit::test]
fn a_reconnecting_link_reattaches_a_live_terminal(cx: &mut TestAppContext) {
    let scene = Scene::open(cx);
    scene.open_terminal(cx);
    let terminal = scene.terminal(cx);
    scene.replay(cx, 0);
    scene
        .shell
        .dispatch(cx, Action::ConnectionChanged(Connection::Reconnecting));
    assert_eq!(scene.state(cx), TerminalState::Reconnecting);
    scene
        .shell
        .dispatch(cx, Action::ConnectionChanged(Connection::Connected));
    assert_eq!(
        scene.fake.attaches(),
        [(scene.mercury.id, terminal), (scene.mercury.id, terminal)]
    );
}

#[gpui_kit::test]
fn taken_over_says_so_and_use_here_takes_it_back(cx: &mut TestAppContext) {
    let scene = Scene::open(cx);
    scene.open_terminal(cx);
    scene.replay(cx, 0);
    scene.push(
        cx,
        Err(PipeError::Stream(
            helmsmith_client::TerminalStreamError::TakenOver,
        )),
    );
    assert_eq!(scene.state(cx), TerminalState::TakenOver);
    assert_eq!(
        scene.bar(cx).as_deref(),
        Some("This terminal is open in another window.")
    );
    common::steps::click(
        cx,
        scene.shell.window,
        helmsmith_desktop_app::app::terminals::view::USE_HERE_ID,
    );
    assert_eq!(scene.fake.attaches().len(), 2);
    // The other window may have resized the terminal: this tab gives it its own size again.
    let (_, opened) = scene.fake.opens()[0];
    assert!(
        scene.fake.sent().contains(&SentFrame::Resize(opened)),
        "Use here sends the tab's size"
    );
}

/// A shell brought back with a saved terminal tab whose attach the daemon answers with a 404 of
/// `code`: the new terminal replaces it, with the notice.
fn a_gone_terminal_answered_with(cx: &mut TestAppContext, code: &'static str) {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch home: {e}"));
    let fake = Rc::new(FakeTerminals::default());
    let mercury = agent("Mercury");
    let (shell, gone) = saved_with_a_terminal(cx, home.path(), &mercury, &fake);
    close(cx, shell);
    let fake = Rc::new(FakeTerminals::default());
    fake.answer_attach(AttachAnswer::Refused(404, code));
    let again = open_over(cx, home.path(), &mercury, &fake);
    assert_eq!(fake.attaches(), [(mercury.id, gone)]);
    // Brought back behind the chat, it opens a new terminal once it is shown and has a size.
    again.dispatch(
        cx,
        Action::OpenTerminal {
            agent: mercury.id,
            slot: 0,
            kind: TerminalKind::Shell,
        },
    );
    assert_eq!(fake.opens().len(), 1, "a new terminal");
    let view = view_of(cx, &again, terminal_tab(&mercury));
    cx.read(|cx| {
        assert_eq!(view.read(cx).notice(), Some(REPLACED));
        assert_ne!(view.read(cx).terminal(), Some(gone));
    });
}

#[gpui_kit::test]
fn a_gone_terminal_is_replaced_with_a_notice(cx: &mut TestAppContext) {
    a_gone_terminal_answered_with(cx, "terminal_not_found");
}

/// Over a relay the upgrade's 404 can come without its body: its code is then `http_404`.
#[gpui_kit::test]
fn a_gone_remote_terminal_is_replaced_too(cx: &mut TestAppContext) {
    a_gone_terminal_answered_with(cx, "http_404");
}

#[gpui_kit::test]
fn a_refused_tab_tries_again_on_enter(cx: &mut TestAppContext) {
    let mercury = agent("Mercury");
    let fake = Rc::new(FakeTerminals::default());
    fake.refuse_open(409, "terminal_limit");
    let shell = open_tabs_shell_with(cx, options(&fake), (1200., 800.), &[&mercury], &[]);
    let scene = Scene {
        shell,
        mercury,
        fake,
    };
    scene.open_terminal(cx);
    assert!(matches!(scene.state(cx), TerminalState::Failed(_)));
    let view = scene.view(cx, 0);
    let pressed = cx.update_window(scene.shell.window.into(), |_, window, cx| {
        view.read(cx).focus_handle(cx).focus(window, cx);
        window.press("enter", cx);
    });
    if let Err(e) = pressed {
        panic!("the shell's window: {e}");
    }
    frame(cx, scene.shell.window);
    assert_eq!(scene.fake.opens().len(), 2, "tried again");
    assert_eq!(scene.fake.attaches().len(), 1, "and attached");
}

#[gpui_kit::test]
fn a_refused_step_agent_s_tab_says_why(cx: &mut TestAppContext) {
    let mercury = agent("Mercury");
    let fake = Rc::new(FakeTerminals::default());
    fake.refuse_open(409, "terminal_flow_step");
    let shell = open_tabs_shell_with(cx, options(&fake), (1200., 800.), &[&mercury], &[]);
    let scene = Scene {
        shell,
        mercury,
        fake,
    };
    scene.open_terminal(cx);
    assert_eq!(scene.state(cx), TerminalState::Failed(FLOW_STEP));
    assert_eq!(scene.bar(cx).as_deref(), Some(FLOW_STEP));
    assert!(scene.fake.attaches().is_empty());
}

#[gpui_kit::test]
fn an_ended_shell_starts_again_on_enter(cx: &mut TestAppContext) {
    let scene = Scene::open(cx);
    scene.open_terminal(cx);
    scene.replay(cx, 0);
    scene.push(cx, Ok(TerminalEvent::Ended { code: Some(0) }));
    assert_eq!(scene.state(cx), TerminalState::Ended { code: Some(0) });
    assert_eq!(
        scene.bar(cx).as_deref(),
        Some("The shell ended (exit 0). Press Enter to start a new one.")
    );
    let view = scene.view(cx, 0);
    let focused = cx.update_window(scene.shell.window.into(), |_, window, cx| {
        view.read(cx).focus_handle(cx).focus(window, cx);
        window.press("enter", cx);
    });
    if let Err(e) = focused {
        panic!("the shell's window: {e}");
    }
    frame(cx, scene.shell.window);
    assert_eq!(scene.fake.opens().len(), 2, "a new terminal");
    assert_eq!(scene.state(cx), TerminalState::Starting);
}

#[gpui_kit::test]
fn closing_the_tab_closes_the_terminal(cx: &mut TestAppContext) {
    let scene = Scene::open(cx);
    scene.open_terminal(cx);
    let terminal = scene.terminal(cx);
    scene.shell.dispatch(cx, Action::CloseTab(scene.tab(0)));
    assert_eq!(scene.fake.closes(), [(scene.mercury.id, terminal)]);
}

#[gpui_kit::test]
fn quitting_closes_no_terminal(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch home: {e}"));
    let fake = Rc::new(FakeTerminals::default());
    let mercury = agent("Mercury");
    let (shell, _) = saved_with_a_terminal(cx, home.path(), &mercury, &fake);
    close(cx, shell);
    assert!(fake.closes().is_empty());
}

#[gpui_kit::test]
fn a_flood_leaves_the_window_its_turns(cx: &mut TestAppContext) {
    let mercury = agent("Mercury");
    let fake = Rc::new(FakeTerminals::default());
    fake.answer_attach(AttachAnswer::Flood(200));
    let shell = open_tabs_shell_with(cx, options(&fake), (1200., 800.), &[&mercury], &[]);
    let scene = Scene {
        shell,
        mercury,
        fake,
    };
    scene.open_terminal(cx);
    // 3 MiB came at once, and more is always ready: the reader stopped for the window.
    assert!(
        !scene.screen_text(cx).contains("the end"),
        "the flood was read in one go"
    );
    let view = scene.view(cx, 0);
    let typed = cx.update_window(scene.shell.window.into(), |_, window, cx| {
        view.read(cx).focus_handle(cx).focus(window, cx);
        window.press("ctrl-c", cx);
    });
    if let Err(e) = typed {
        panic!("the shell's window: {e}");
    }
    cx.run_until_parked();
    assert_eq!(
        scene.fake.written(),
        [vec![3]],
        "ctrl-c went during the flood"
    );
    for _ in 0..200 {
        if scene.screen_text(cx).contains("the end") {
            break;
        }
        cx.executor().advance_clock(Duration::from_millis(5));
        cx.run_until_parked();
    }
    assert!(
        scene.screen_text(cx).contains("the end"),
        "the flood is all drawn"
    );
}

#[gpui_kit::test]
fn a_tab_of_zero_size_sends_no_resize(cx: &mut TestAppContext) {
    let scene = Scene::open(cx);
    scene.open_terminal(cx);
    scene.replay(cx, 0);
    let _ = scene.fake.sent();
    cx.simulate_window_resize(scene.shell.window.into(), size(px(0.), px(0.)));
    frame(cx, scene.shell.window);
    let resizes: Vec<SentFrame> = scene
        .fake
        .sent()
        .into_iter()
        .filter(|frame| matches!(frame, SentFrame::Resize(_)))
        .collect();
    assert!(resizes.is_empty(), "{resizes:?}");

    cx.simulate_window_resize(scene.shell.window.into(), size(px(900.), px(600.)));
    frame(cx, scene.shell.window);
    let resized = scene
        .fake
        .sent()
        .into_iter()
        .any(|frame| matches!(frame, SentFrame::Resize(size) if size.cols >= 2));
    assert!(resized, "a non-zero size is sent");
}

#[gpui_kit::test]
fn no_terminal_opens_before_the_tab_has_a_size(cx: &mut TestAppContext) {
    let mercury = agent("Mercury");
    let fake = Rc::new(FakeTerminals::default());
    let shell = open_tabs_shell_with(cx, options(&fake), (0., 0.), &[&mercury], &[]);
    shell.dispatch(
        cx,
        Action::OpenTerminal {
            agent: mercury.id,
            slot: 0,
            kind: TerminalKind::Shell,
        },
    );
    assert!(fake.opens().is_empty());
    cx.simulate_window_resize(shell.window.into(), size(px(1000.), px(700.)));
    frame(cx, shell.window);
    assert_eq!(fake.opens().len(), 1);
}

#[gpui_kit::test]
fn a_saved_terminal_tab_reattaches_after_a_restart(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch home: {e}"));
    let fake = Rc::new(FakeTerminals::default());
    let mercury = agent("Mercury");
    let (shell, terminal) = saved_with_a_terminal(cx, home.path(), &mercury, &fake);
    close(cx, shell);

    let fake = Rc::new(FakeTerminals::default());
    let again = open_over(cx, home.path(), &mercury, &fake);
    assert_eq!(fake.attaches(), [(mercury.id, terminal)]);
    assert!(fake.opens().is_empty());
    assert_eq!(again.text(cx), "[Terminal · Mercury,Mercury*]");
}

fn terminal_tab(agent: &Agent) -> CenterTab {
    CenterTab::Terminal {
        agent: agent.id,
        slot: 0,
    }
}

/// Opens the shell over `home`, connected, holding `agent`, its terminal commands `fake`.
fn open_over(
    cx: &mut TestAppContext,
    home: &Path,
    agent: &Agent,
    fake: &Rc<FakeTerminals>,
) -> TabsShell {
    let options = ShellOptions {
        app_state: Some(AppStateStore::new(home)),
        connection_info: Some(fake_connection()),
        terminal_commands: Some(fake.clone()),
        ..Default::default()
    };
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    frame(cx, window);
    let opened = TabsShell {
        window,
        shell,
        state,
    };
    opened.dispatch(
        cx,
        Action::Snapshot {
            agents: vec![agent.clone()],
            repos: Vec::new(),
            latest_seq: 1,
        },
    );
    opened.dispatch(cx, Action::ConnectionChanged(Connection::Connected));
    opened
}

/// A shell over `home` with `agent`'s terminal tab open behind its chat, its layout saved;
/// the terminal it holds.
fn saved_with_a_terminal(
    cx: &mut TestAppContext,
    home: &Path,
    agent: &Agent,
    fake: &Rc<FakeTerminals>,
) -> (TabsShell, TerminalId) {
    saved_with(cx, home, agent, fake, TerminalKind::Shell)
}

/// [`saved_with_a_terminal`], the tab running `kind`.
fn saved_with(
    cx: &mut TestAppContext,
    home: &Path,
    agent: &Agent,
    fake: &Rc<FakeTerminals>,
    kind: TerminalKind,
) -> (TabsShell, TerminalId) {
    let shell = open_over(cx, home, agent, fake);
    shell.dispatch(
        cx,
        Action::OpenTerminal {
            agent: agent.id,
            slot: 0,
            kind,
        },
    );
    shell.dispatch(cx, Action::OpenTab(agent.id));
    let view = view_of(cx, &shell, terminal_tab(agent));
    let terminal = cx
        .read(|cx| view.read(cx).terminal())
        .unwrap_or_else(|| panic!("the tab holds a terminal"));
    cx.executor().advance_clock(LAYOUT_SAVE_DELAY * 2);
    cx.run_until_parked();
    (shell, terminal)
}

/// Shuts `shell` down and closes its window.
fn close(cx: &mut TestAppContext, shell: TabsShell) {
    shell
        .shell
        .update(cx, |shell, cx| shell.shut_down(None, cx));
    let window = shell.window;
    drop(shell);
    let closed = cx.update_window(window.into(), |_, window, _| window.remove_window());
    if let Err(e) = closed {
        panic!("the shell's window: {e}");
    }
    cx.run_until_parked();
}

#[gpui_kit::test]
fn plus_opens_a_second_terminal_up_to_four(cx: &mut TestAppContext) {
    let scene = Scene::open(cx);
    scene.open_terminal(cx);
    for _ in 0..3 {
        assert!(!scene.plus_disabled(cx), "+ is enabled below four");
        scene.choose_new(cx, NEW_SHELL_ID);
    }
    assert_eq!(
        scene.shell.text(cx),
        "[Terminal · Mercury,Terminal 2 · Mercury,Terminal 3 · Mercury,Terminal 4 · Mercury*]"
    );
    assert_eq!(scene.fake.opens().len(), 4);
    assert!(scene.plus_disabled(cx), "+ is disabled at four");
    scene.shell.dispatch(cx, Action::CloseTab(scene.tab(1)));
    assert!(!scene.plus_disabled(cx), "a slot is free again");
    scene.choose_new(cx, NEW_SHELL_ID);
    assert_eq!(
        scene.shell.text(cx),
        "[Terminal · Mercury,Terminal 3 · Mercury,Terminal 4 · Mercury,Terminal 2 · Mercury*]",
        "the lowest free slot"
    );
}

#[gpui_kit::test]
fn removing_an_agent_closes_its_terminals_and_asks_the_daemon(cx: &mut TestAppContext) {
    let scene = Scene::open(cx);
    scene.open_terminal(cx);
    scene.shell.dispatch(cx, scene.opens(1));
    let held: Vec<TerminalId> = [0, 1]
        .into_iter()
        .map(|slot| {
            let view = scene.view(cx, slot);
            cx.read(|cx| view.read(cx).terminal())
                .unwrap_or_else(|| panic!("terminal {slot} is held"))
        })
        .collect();
    scene.shell.dispatch(
        cx,
        Action::Event(helmsmith_protocol::event::Event {
            seq: 2,
            at: chrono::Utc::now(),
            kind: helmsmith_protocol::event::EventKind::AgentClosed {
                agent_id: scene.mercury.id,
            },
        }),
    );
    assert_eq!(scene.shell.text(cx), "");
    // Both closed, in no order: the tabs close together.
    let mut closed: Vec<String> = scene
        .fake
        .closes()
        .into_iter()
        .map(|(_, id)| id.to_string())
        .collect();
    let mut held: Vec<String> = held.iter().map(TerminalId::to_string).collect();
    closed.sort();
    held.sort();
    assert_eq!(closed, held);
}

#[gpui_kit::test]
fn the_text_keeps_off_the_tab_s_edges(cx: &mut TestAppContext) {
    let scene = Scene::open(cx);
    scene.open_terminal(cx);
    let grid = scene
        .shell
        .bounds(cx, terminal_grid_id(scene.mercury.id, 0));
    let cells = scene
        .shell
        .bounds(cx, terminal_cells_id(scene.mercury.id, 0));
    assert_eq!(cells.left() - grid.left(), TERMINAL_PADDING);
    assert_eq!(grid.right() - cells.right(), TERMINAL_PADDING);
    assert!(cells.top() > grid.top(), "room above the first line");
}

#[gpui_kit::test]
fn the_plus_menu_opens_a_shell_or_a_sidekick(cx: &mut TestAppContext) {
    let scene = Scene::open(cx);
    scene.open_terminal(cx);
    scene.choose_new(cx, NEW_SIDEKICK_ID);
    assert_eq!(
        scene.shell.text(cx),
        "[Terminal · Mercury,Sidekick · Mercury*]"
    );
    scene.choose_new(cx, NEW_SHELL_ID);
    assert_eq!(
        scene.shell.text(cx),
        "[Terminal · Mercury,Sidekick · Mercury,Terminal 3 · Mercury*]"
    );
    use TerminalKind::{Shell, Sidekick};
    assert_eq!(scene.fake.open_kinds(), [Shell, Sidekick, Shell]);
    scene.choose_new(cx, NEW_SIDEKICK_ID);
    assert!(scene.plus_disabled(cx), "a sidekick counts among the four");
}

#[gpui_kit::test]
fn a_starting_sidekick_says_so(cx: &mut TestAppContext) {
    let scene = Scene::open(cx);
    scene.shell.dispatch(cx, scene.opens_sidekick(0));
    assert_eq!(scene.state(cx), TerminalState::Starting);
    assert_eq!(scene.bar(cx).as_deref(), Some(SIDEKICK_STARTING));
}

#[gpui_kit::test]
fn a_refused_sidekick_says_claude_code_is_not_ready(cx: &mut TestAppContext) {
    let scene = Scene::open(cx);
    scene.fake.refuse_open(409, "sidekick_unavailable");
    scene.shell.dispatch(cx, scene.opens_sidekick(0));
    assert_eq!(scene.state(cx), TerminalState::Failed(SIDEKICK_NOT_READY));
    assert_eq!(scene.bar(cx).as_deref(), Some(SIDEKICK_NOT_READY));
    assert!(scene.fake.attaches().is_empty());
}

#[gpui_kit::test]
fn an_ended_sidekick_starts_again_on_enter_as_a_sidekick(cx: &mut TestAppContext) {
    let scene = Scene::open(cx);
    scene.shell.dispatch(cx, scene.opens_sidekick(0));
    scene.replay(cx, 0);
    scene.push(cx, Ok(TerminalEvent::Ended { code: Some(2) }));
    assert_eq!(
        scene.bar(cx).as_deref(),
        Some("The sidekick ended (exit 2). Press Enter to start a new one.")
    );
    scene.press(cx, 0, "enter");
    use TerminalKind::Sidekick;
    assert_eq!(scene.fake.open_kinds(), [Sidekick, Sidekick]);
    assert_eq!(scene.state(cx), TerminalState::Starting);
}

#[gpui_kit::test]
fn a_restored_gone_sidekick_waits_for_enter(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch home: {e}"));
    let fake = Rc::new(FakeTerminals::default());
    let mercury = agent("Mercury");
    let (shell, gone) = saved_with(cx, home.path(), &mercury, &fake, TerminalKind::Sidekick);
    close(cx, shell);
    let fake = Rc::new(FakeTerminals::default());
    fake.answer_attach(AttachAnswer::Refused(404, "terminal_not_found"));
    let again = open_over(cx, home.path(), &mercury, &fake);
    assert_eq!(fake.attaches(), [(mercury.id, gone)]);
    let scene = Scene {
        shell: again,
        mercury,
        fake,
    };
    scene.shell.dispatch(cx, scene.opens(0));
    assert_eq!(scene.state(cx), TerminalState::Failed(SIDEKICK_GONE));
    assert_eq!(scene.bar(cx).as_deref(), Some(SIDEKICK_GONE));
    assert!(scene.fake.opens().is_empty(), "no session starts unasked");
    scene.press(cx, 0, "enter");
    assert_eq!(scene.fake.open_kinds(), [TerminalKind::Sidekick]);
}

#[gpui_kit::test]
fn the_chat_s_sidekick_button_opens_a_sidekick_for_its_agent(cx: &mut TestAppContext) {
    let venus = agent("Venus");
    let scene = Scene::open_with(cx, agent("Mercury"), &[&venus]);
    scene.open_chat(cx, &scene.mercury);
    scene.open_chat(cx, &venus);
    assert_eq!(
        scene.sidekick_button(cx),
        Some((SIDEKICK.to_owned(), NEW_SIDEKICK.to_owned())),
        "the button says what the menu's entry says"
    );
    scene.press_sidekick(cx);
    let venus_sidekick = CenterTab::Terminal {
        agent: venus.id,
        slot: 0,
    };
    assert_eq!(
        scene.active(cx),
        (Some(venus_sidekick), TerminalKind::Sidekick)
    );
    let opened: Vec<_> = scene.fake.opens().iter().map(|(agent, _)| *agent).collect();
    assert_eq!(opened, [venus.id], "the shown chat's agent, not Mercury");
    assert_eq!(scene.fake.open_kinds(), [TerminalKind::Sidekick]);
    // A second press opens a second sidekick in the next free slot.
    scene.open_chat(cx, &venus);
    scene.press_sidekick(cx);
    assert_eq!(
        scene.active(cx).0,
        Some(CenterTab::Terminal {
            agent: venus.id,
            slot: 1,
        })
    );
}

#[gpui_kit::test]
fn pressing_sidekick_puts_the_keyboard_in_the_new_terminal(cx: &mut TestAppContext) {
    let scene = Scene::open(cx);
    scene.open_chat(cx, &scene.mercury);
    // The person is in the chat's box, as the `+` menu's person is in a terminal's grid.
    let id = scene.mercury.id;
    let chat = cx
        .read(|cx| common::panes::chat(scene.shell.shell.read(cx).center_panel().read(cx), id, cx));
    let chat = chat.unwrap_or_else(|| panic!("Mercury's chat is open"));
    let typing = cx.update_window(scene.shell.window.into(), |_, window, cx| {
        window.activate_window();
        chat.read(cx)
            .composer()
            .read(cx)
            .focus_handle(cx)
            .focus(window, cx);
    });
    if let Err(e) = typing {
        panic!("the shell's window: {e}");
    }
    frame(cx, scene.shell.window);
    scene.press_sidekick(cx);
    let view = scene.view(cx, 0);
    let focused = cx.update_window(scene.shell.window.into(), |_, window, cx| {
        view.read(cx).focus_handle(cx).is_focused(window)
    });
    assert_eq!(
        focused.ok(),
        Some(true),
        "the sidekick's grid takes the keys"
    );
}

#[gpui_kit::test]
fn the_button_and_the_menu_open_the_same_sidekick(cx: &mut TestAppContext) {
    // Slots 0 and 2 open: each way lands its sidekick in slot 1, the lowest free.
    fn by_the_menu(scene: &Scene, cx: &mut TestAppContext) {
        scene.shell.dispatch(cx, scene.opens(0));
        scene.choose_new(cx, NEW_SIDEKICK_ID);
    }
    fn by_the_button(scene: &Scene, cx: &mut TestAppContext) {
        scene.open_chat(cx, &scene.mercury);
        scene.press_sidekick(cx);
    }
    for route in [by_the_menu, by_the_button] {
        let scene = Scene::open(cx);
        scene.open_terminal(cx);
        scene.shell.dispatch(cx, scene.opens(2));
        route(&scene, cx);
        assert_eq!(
            scene.active(cx),
            (Some(scene.tab(1)), TerminalKind::Sidekick)
        );
        use TerminalKind::{Shell, Sidekick};
        assert_eq!(scene.fake.open_kinds(), [Shell, Shell, Sidekick]);
    }
}

#[gpui_kit::test]
fn the_chat_s_sidekick_button_is_off_at_four_terminals(cx: &mut TestAppContext) {
    let scene = Scene::open(cx);
    for slot in 0..4 {
        scene.shell.dispatch(cx, scene.opens(slot));
    }
    scene.open_chat(cx, &scene.mercury);
    assert!(scene.sidekick_disabled(cx));
    assert_eq!(
        scene.sidekick_button(cx),
        Some((SIDEKICK.to_owned(), AT_MOST_FOUR.to_owned())),
        "the reason the menu's + gives"
    );
    scene.press_sidekick(cx);
    assert_eq!(scene.fake.opens().len(), 4, "nothing more opens");
}

#[gpui_kit::test]
fn the_chat_s_sidekick_button_comes_back_when_a_terminal_closes(cx: &mut TestAppContext) {
    let scene = Scene::open(cx);
    for slot in 0..4 {
        scene.shell.dispatch(cx, scene.opens(slot));
    }
    scene.open_chat(cx, &scene.mercury);
    assert!(scene.sidekick_disabled(cx));
    scene.shell.dispatch(cx, Action::CloseTab(scene.tab(2)));
    scene.open_chat(cx, &scene.mercury);
    assert!(!scene.sidekick_disabled(cx));
    scene.press_sidekick(cx);
    assert_eq!(
        scene.active(cx),
        (Some(scene.tab(2)), TerminalKind::Sidekick)
    );
}

#[gpui_kit::test]
fn the_button_follows_a_terminal_closed_in_another_group(cx: &mut TestAppContext) {
    let scene = Scene::open(cx);
    for slot in 0..4 {
        scene.shell.dispatch(cx, scene.opens(slot));
    }
    scene.open_chat(cx, &scene.mercury);
    scene.shell.split(cx, &scene.mercury, 0, Placement::Right);
    assert!(scene.sidekick_disabled(cx));
    // The chat stays shown in its own group while the terminal closes in the other.
    scene.shell.dispatch(cx, Action::CloseTab(scene.tab(2)));
    assert!(!scene.sidekick_disabled(cx));
}

#[gpui_kit::test]
fn a_closed_agent_s_chat_has_no_sidekick_button(cx: &mut TestAppContext) {
    let scene = Scene::open(cx);
    scene.open_chat(cx, &scene.mercury);
    assert!(scene.sidekick_button(cx).is_some());
    scene.shell.dispatch(
        cx,
        Action::Event(helmsmith_protocol::event::Event {
            seq: 2,
            at: chrono::Utc::now(),
            kind: helmsmith_protocol::event::EventKind::AgentClosed {
                agent_id: scene.mercury.id,
            },
        }),
    );
    // Its tabs close with it, the chat among them: there is no button to press.
    assert_eq!(scene.shell.text(cx), "");
    assert_eq!(scene.sidekick_button(cx), None);
    assert!(scene.fake.opens().is_empty());
}

#[gpui_kit::test]
fn the_chat_s_sidekick_button_is_off_for_an_agent_with_no_terminal(cx: &mut TestAppContext) {
    let boxed = Agent {
        isolation: Isolation::Container,
        ..agent("Mercury")
    };
    let scene = Scene::open_with(cx, boxed, &[]);
    scene.open_chat(cx, &scene.mercury);
    assert!(scene.sidekick_disabled(cx));
    assert_eq!(
        scene.sidekick_button(cx),
        Some((SIDEKICK.to_owned(), UNAVAILABLE.to_owned())),
        "the reason the rail's Terminal gives"
    );
    scene.press_sidekick(cx);
    assert!(scene.fake.opens().is_empty());
}

#[gpui_kit::test]
fn the_chat_s_sidekick_button_is_off_for_a_flow_run_s_step_agent(cx: &mut TestAppContext) {
    let step = Intent {
        origin: Some(IntentOrigin::FlowStep(FlowStepOrigin {
            run_id: FlowRunId::new(),
            node_id: "build".into(),
        })),
        ..intent("a-step", IntentState::Sent, Phase::Review)
    };
    let stepping = Agent {
        intent_id: Some(step.id),
        ..agent("Mercury")
    };
    let scene = Scene::open_with(cx, stepping, &[]);
    scene.open_chat(cx, &scene.mercury);
    assert!(!scene.sidekick_disabled(cx), "its intent is not known yet");
    // The intents come later: the chat follows them with no other change.
    scene.shell.dispatch(cx, Action::IntentsLoaded(vec![step]));
    assert!(scene.sidekick_disabled(cx));
    assert_eq!(
        scene.sidekick_button(cx),
        Some((SIDEKICK.to_owned(), FLOW_STEP.to_owned())),
        "the reason the rail's Terminal gives"
    );
}

#[gpui_kit::test]
fn the_chat_header_keeps_its_actions_at_its_right_end(cx: &mut TestAppContext) {
    let scene = Scene::open(cx);
    scene.open_chat(cx, &scene.mercury);
    let header = scene.shell.bounds(cx, CHAT_HEADER_ID);
    let actions = scene.shell.bounds(cx, CHAT_ACTIONS_ID);
    let button = scene.shell.bounds(cx, CHAT_SIDEKICK_ID);
    assert!(
        actions.right() <= header.right() && actions.right() > header.right() - gpui_kit::px(40.)
    );
    assert!(button.left() >= actions.left() && button.right() <= actions.right());
}
