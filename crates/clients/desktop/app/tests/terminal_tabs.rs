//! Terminal tabs in the center: opened beside their agent's chat, saved and brought back with
//! the terminal each had, never given a web page, and closed only when the person closes them.
//! Headless (`#[gpui_kit::test]`): an offline shell with a fake connection, its terminal tabs a
//! stand-in panel, no daemon, no shell, no screen.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import would bring in
//! GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use common::steps::{click, frame};
use common::tab_groups::{open_tabs_shell, TabsShell};
use common::terminals::{stand_in_terminals, Made, Recorded};
use common::ui::{agent, fake_connection, open_shell_options};
use gpui_kit::base::Placement;
use gpui_kit::{AppContext as _, TestAppContext};
use helmsmith_center_host::{CenterTabHost, HostCall, RecordingHost};
use helmsmith_desktop_app::app::app_state::AppStateStore;
use helmsmith_desktop_app::app::model::{Action, CenterTab, Connection};
use helmsmith_desktop_app::app::shell::{NextTab, ShellOptions};
use helmsmith_desktop_app::app::tabs::SharedHost;
use helmsmith_desktop_app::app::views::chat_panel::chat_content_id;
use helmsmith_desktop_app::ShellOptions as AppShellOptions;
use helmsmith_protocol::agent::Agent;
use helmsmith_protocol::terminal::TerminalKind;

/// How long the shell waits after a change before it writes the layout.
const LAYOUT_SAVE_DELAY: Duration = Duration::from_millis(500);

/// The action that opens `agent`'s terminal tab number `slot`.
fn opens(agent: &Agent, slot: u8) -> Action {
    Action::OpenTerminal {
        agent: agent.id,
        slot,
        kind: TerminalKind::Shell,
    }
}

/// The action that opens a sidekick in `agent`'s terminal tab number `slot`.
fn opens_sidekick(agent: &Agent, slot: u8) -> Action {
    Action::OpenTerminal {
        agent: agent.id,
        slot,
        kind: TerminalKind::Sidekick,
    }
}

/// What `shell`'s tabs say of `agent`: whether it has a sidekick open, and `tab`'s kind.
fn kinds(
    cx: &TestAppContext,
    shell: &TabsShell,
    agent: &Agent,
    tab: CenterTab,
) -> (bool, TerminalKind) {
    cx.read(|cx| {
        let state = shell.state.read(cx);
        let tabs = state.services().tabs.read(cx);
        (tabs.has_sidekick(agent.id), tabs.terminal_kind(tab))
    })
}

/// `agent`'s terminal tab number `slot`.
fn terminal(agent: &Agent, slot: u8) -> CenterTab {
    CenterTab::Terminal {
        agent: agent.id,
        slot,
    }
}

/// The shell's active tab.
fn active_tab(cx: &TestAppContext, shell: &TabsShell) -> Option<CenterTab> {
    cx.read(|cx| {
        let state = shell.state.read(cx);
        state.services().tabs.read(cx).active_tab()
    })
}

/// A shell holding `agents`, none of their tabs open, its terminals on the stand-in.
fn shell_of(cx: &mut TestAppContext, agents: &[&Agent]) -> (TabsShell, Rc<Recorded>) {
    let shell = open_tabs_shell(cx, agents, &[]);
    let recorded = stand_in_terminals(cx, &shell, agents);
    (shell, recorded)
}

#[gpui_kit::test]
fn a_terminal_tab_opens_beside_its_agent_s_chat(cx: &mut TestAppContext) {
    let mercury = agent("Mercury");
    let (shell, recorded) = shell_of(cx, &[&mercury]);
    shell.dispatch(cx, Action::OpenTab(mercury.id));
    shell.dispatch(cx, opens(&mercury, 0));
    assert_eq!(shell.text(cx), "[Mercury,Terminal · Mercury*]");
    assert_eq!(active_tab(cx, &shell), Some(terminal(&mercury, 0)));
    assert_eq!(shell.active(cx), Some(mercury.id));
    let made = recorded.made();
    assert_eq!(made.len(), 1);
    assert_eq!(
        (made[0].agent, made[0].slot, made[0].saved),
        (mercury.id, 0, None)
    );

    shell.dispatch(cx, opens(&mercury, 1));
    assert_eq!(
        shell.text(cx),
        "[Mercury,Terminal · Mercury,Terminal 2 · Mercury*]"
    );
    shell.dispatch(cx, opens(&mercury, 0));
    assert_eq!(
        shell.text(cx),
        "[Mercury,Terminal · Mercury*,Terminal 2 · Mercury]",
        "an open terminal is shown again, not made again"
    );
    assert_eq!(recorded.made().len(), 2);
}

#[gpui_kit::test]
fn a_press_in_a_chat_makes_it_the_active_tab_when_its_agent_s_terminal_was(
    cx: &mut TestAppContext,
) {
    let mercury = agent("Mercury");
    let (shell, _) = shell_of(cx, &[&mercury]);
    shell.dispatch(cx, Action::OpenTab(mercury.id));
    shell.dispatch(cx, opens(&mercury, 0));
    shell.split(cx, &mercury, 0, Placement::Right);
    shell.dispatch(cx, opens(&mercury, 0));
    assert_eq!(shell.text(cx), "H([Terminal · Mercury*] | [Mercury*])");
    assert_eq!(active_tab(cx, &shell), Some(terminal(&mercury, 0)));

    click(cx, shell.window, chat_content_id(mercury.id));
    assert_eq!(
        active_tab(cx, &shell),
        Some(CenterTab::Chat(mercury.id)),
        "a press in Mercury's chat, though Mercury was the active agent already"
    );
}

/// Opens the shell over `home`, connected, holding `agents`, its terminals on the stand-in,
/// which is put in place before the saved tabs can come back.
fn open_over(
    cx: &mut TestAppContext,
    home: &Path,
    agents: &[&Agent],
    named: &[&Agent],
) -> (TabsShell, Rc<Recorded>) {
    let options = ShellOptions {
        app_state: Some(AppStateStore::new(home)),
        connection_info: Some(fake_connection()),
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
    let recorded = stand_in_terminals(cx, &opened, named);
    opened.dispatch(
        cx,
        Action::Snapshot {
            agents: agents.iter().map(|agent| (*agent).clone()).collect(),
            repos: Vec::new(),
            latest_seq: 1,
        },
    );
    opened.dispatch(cx, Action::ConnectionChanged(Connection::Connected));
    (opened, recorded)
}

/// Waits out the layout's save.
fn saved(cx: &mut TestAppContext) {
    cx.executor().advance_clock(LAYOUT_SAVE_DELAY * 2);
    cx.run_until_parked();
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
fn a_terminal_tab_comes_back_after_a_restart_with_its_saved_terminal(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch home: {e}"));
    let mercury = agent("Mercury");
    let (shell, recorded) = open_over(cx, home.path(), &[&mercury], &[&mercury]);
    shell.dispatch(cx, Action::OpenTab(mercury.id));
    shell.dispatch(cx, opens(&mercury, 0));
    let Some(&Made {
        terminal: first, ..
    }) = recorded.made().first()
    else {
        panic!("the terminal tab was made");
    };
    saved(cx);
    close(cx, shell);

    let (again, recorded) = open_over(cx, home.path(), &[&mercury], &[&mercury]);
    assert_eq!(again.text(cx), "[Mercury,Terminal · Mercury*]");
    assert_eq!(
        recorded.made(),
        [Made {
            agent: mercury.id,
            slot: 0,
            saved: Some(first),
            terminal: first,
            kind: TerminalKind::Shell,
        }]
    );
    assert_eq!(active_tab(cx, &again), Some(terminal(&mercury, 0)));
}

#[gpui_kit::test]
fn a_terminal_tab_of_an_absent_agent_does_not_come_back(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch home: {e}"));
    let (mercury, venus) = (agent("Mercury"), agent("Venus"));
    let (shell, _) = open_over(cx, home.path(), &[&mercury, &venus], &[&mercury, &venus]);
    shell.dispatch(cx, Action::OpenTab(venus.id));
    shell.dispatch(cx, opens(&mercury, 0));
    assert_eq!(shell.text(cx), "[Venus,Terminal · Mercury*]");
    saved(cx);
    close(cx, shell);

    let (again, recorded) = open_over(cx, home.path(), &[&venus], &[&venus]);
    assert_eq!(again.text(cx), "[Venus*]");
    assert!(recorded.made().is_empty());
}

#[gpui_kit::test]
fn a_terminal_tab_opens_no_web_page(cx: &mut TestAppContext) {
    let mercury = agent("Mercury");
    let host = SharedHost::new(RecordingHost::default());
    let handle: Rc<RefCell<RecordingHost>> = host.handle();
    let options = AppShellOptions {
        connection_info: Some(fake_connection()),
        tab_host: Some(Box::new(move |_: &mut gpui_kit::App| {
            Box::new(host) as Box<dyn CenterTabHost>
        })),
        ..Default::default()
    };
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    let shell = TabsShell {
        window,
        shell,
        state,
    };
    stand_in_terminals(cx, &shell, &[&mercury]);
    shell.dispatch(
        cx,
        Action::Snapshot {
            agents: vec![mercury.clone()],
            repos: Vec::new(),
            latest_seq: 1,
        },
    );
    shell.dispatch(cx, Action::ConnectionChanged(Connection::Connected));
    let opens_before = page_opens(&handle);
    shell.dispatch(cx, opens(&mercury, 0));
    shell.dispatch(cx, Action::CloseTab(terminal(&mercury, 0)));
    assert_eq!(page_opens(&handle), opens_before, "no page opened");
    let tab_id = cx.read(|cx| shell.state.read(cx).tab_id(terminal(&mercury, 0)));
    assert_eq!(tab_id, None);

    // A chat still has its page.
    shell.dispatch(cx, Action::OpenTab(mercury.id));
    assert_eq!(page_opens(&handle), opens_before + 1);
}

/// How many pages the host was asked to open.
fn page_opens(host: &Rc<RefCell<RecordingHost>>) -> usize {
    host.borrow()
        .calls()
        .iter()
        .filter(|call| matches!(call, HostCall::Open { .. }))
        .count()
}

#[gpui_kit::test]
fn leaving_the_shell_does_not_close_a_terminal_tab(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch home: {e}"));
    let mercury = agent("Mercury");
    let (shell, recorded) = open_over(cx, home.path(), &[&mercury], &[&mercury]);
    shell.dispatch(cx, opens(&mercury, 0));
    close(cx, shell);
    assert_eq!(
        recorded.closed(),
        0,
        "closing the window closes no terminal"
    );

    let (again, recorded) = open_over(cx, home.path(), &[&mercury], &[&mercury]);
    again.dispatch(cx, opens(&mercury, 1));
    again.dispatch(cx, Action::CloseTab(terminal(&mercury, 1)));
    assert_eq!(recorded.closed(), 1, "closing the tab closes its terminal");
}

#[gpui_kit::test]
fn removing_an_agent_closes_its_terminal_tabs(cx: &mut TestAppContext) {
    let (mercury, venus) = (agent("Mercury"), agent("Venus"));
    let (shell, recorded) = shell_of(cx, &[&mercury, &venus]);
    shell.dispatch(cx, Action::OpenTab(venus.id));
    shell.dispatch(cx, Action::OpenTab(mercury.id));
    shell.dispatch(cx, opens(&mercury, 0));
    shell.dispatch(cx, opens(&mercury, 1));
    shell.dispatch(
        cx,
        Action::Event(helmsmith_protocol::event::Event {
            seq: 2,
            at: chrono::Utc::now(),
            kind: helmsmith_protocol::event::EventKind::AgentClosed {
                agent_id: mercury.id,
            },
        }),
    );
    assert_eq!(shell.text(cx), "[Venus*]");
    assert_eq!(recorded.closed(), 2);
}

#[gpui_kit::test]
fn next_tab_moves_between_a_chat_and_its_terminal(cx: &mut TestAppContext) {
    let mercury = agent("Mercury");
    let (shell, _) = shell_of(cx, &[&mercury]);
    shell.dispatch(cx, Action::OpenTab(mercury.id));
    shell.dispatch(cx, opens(&mercury, 0));
    let next = |cx: &mut TestAppContext| {
        let done = cx.update_window(shell.window.into(), |_, window, cx| {
            window.dispatch_action(Box::new(NextTab), cx);
        });
        if let Err(e) = done {
            panic!("the shell's window: {e}");
        }
        frame(cx, shell.window);
    };
    next(cx);
    assert_eq!(active_tab(cx, &shell), Some(CenterTab::Chat(mercury.id)));
    next(cx);
    assert_eq!(active_tab(cx, &shell), Some(terminal(&mercury, 0)));
    assert_eq!(shell.text(cx), "[Mercury,Terminal · Mercury*]");
}

#[gpui_kit::test]
fn a_sidekick_tab_is_titled_and_kept_by_its_kind(cx: &mut TestAppContext) {
    let mercury = agent("Mercury");
    let (shell, recorded) = shell_of(cx, &[&mercury]);
    shell.dispatch(cx, opens(&mercury, 0));
    shell.dispatch(cx, opens_sidekick(&mercury, 1));
    shell.dispatch(cx, opens_sidekick(&mercury, 2));
    assert_eq!(
        shell.text(cx),
        "[Terminal · Mercury,Sidekick · Mercury,Sidekick 2 · Mercury*]"
    );
    let made: Vec<TerminalKind> = recorded.made().iter().map(|made| made.kind).collect();
    use TerminalKind::{Shell, Sidekick};
    assert_eq!(made, [Shell, Sidekick, Sidekick]);
    assert_eq!(
        kinds(cx, &shell, &mercury, terminal(&mercury, 1)),
        (true, Sidekick)
    );
    assert_eq!(kinds(cx, &shell, &mercury, terminal(&mercury, 0)).1, Shell);

    // Opened again as a shell, an open sidekick is shown as it is.
    shell.dispatch(cx, opens(&mercury, 1));
    assert_eq!(
        kinds(cx, &shell, &mercury, terminal(&mercury, 1)).1,
        Sidekick
    );
    assert_eq!(recorded.made().len(), 3, "nothing new is made");

    // The rank follows the open sidekicks, not the slot.
    shell.dispatch(cx, Action::CloseTab(terminal(&mercury, 1)));
    assert_eq!(shell.text(cx), "[Terminal · Mercury*,Sidekick · Mercury]");
    shell.dispatch(cx, Action::CloseTab(terminal(&mercury, 2)));
    assert_eq!(
        kinds(cx, &shell, &mercury, terminal(&mercury, 2)),
        (false, Shell)
    );

    // A slot a sidekick had opens as what it is asked for.
    shell.dispatch(cx, opens(&mercury, 1));
    assert_eq!(kinds(cx, &shell, &mercury, terminal(&mercury, 1)).1, Shell);
    assert_eq!(shell.text(cx), "[Terminal · Mercury,Terminal 2 · Mercury*]");
}

#[gpui_kit::test]
fn a_saved_sidekick_comes_back_as_one(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch home: {e}"));
    let mercury = agent("Mercury");
    let (shell, _) = open_over(cx, home.path(), &[&mercury], &[&mercury]);
    shell.dispatch(cx, opens(&mercury, 0));
    shell.dispatch(cx, opens_sidekick(&mercury, 1));
    saved(cx);
    close(cx, shell);

    let (again, recorded) = open_over(cx, home.path(), &[&mercury], &[&mercury]);
    assert_eq!(again.text(cx), "[Terminal · Mercury,Sidekick · Mercury*]");
    let made: Vec<(u8, TerminalKind)> = recorded
        .made()
        .iter()
        .map(|made| (made.slot, made.kind))
        .collect();
    assert_eq!(
        made,
        [(0, TerminalKind::Shell), (1, TerminalKind::Sidekick)]
    );
    let sidekick = terminal(&mercury, 1);
    assert_eq!(
        kinds(cx, &again, &mercury, sidekick),
        (true, TerminalKind::Sidekick)
    );
}
