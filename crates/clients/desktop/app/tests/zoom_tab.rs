//! Zooming a tab to fill the window, and back: by its key, by the strip's button and by a
//! double-click on the tab; Escape ends it, except in a terminal or a chat's composer, which
//! keep Escape. The layout comes back exactly and a zoom is never saved. Headless
//! (`#[gpui_kit::test]`): an offline shell with a fake connection, its terminals on a fake, no
//! daemon, no shell, no screen.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import would bring in
//! GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use common::steps::{click, frame, with_window};
use common::tab_groups::{open_tabs_shell_with, TabsShell};
use common::terminals::FakeTerminals;
use common::ui::agent;
use gpui_kit::base::Placement;
use gpui_kit::component::dock::DockPlacement;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, ElementId, Focusable as _, Pixels, TestAppContext};
use helmsmith_client::{SentFrame, TerminalEvent};
use helmsmith_desktop_app::app::app_state::AppStateStore;
use helmsmith_desktop_app::app::model::{Action, CenterTab};
use helmsmith_desktop_app::app::shell::LEFT_PANE_ID;
use helmsmith_desktop_app::app::terminals::{TerminalPanel, TerminalView};
use helmsmith_desktop_app::app::views::agents::agent_row_id;
use helmsmith_desktop_app::app::views::chat::COMPOSER_INPUT_ID;
use helmsmith_desktop_app::app::views::rail::RAIL_ID;
use helmsmith_desktop_app::app::views::settings::SETTINGS_TITLE_ID;
use helmsmith_desktop_app::app::views::tab_strip::{
    group_strip_id, tab_id, zoom_button_id, RESTORE, ZOOM,
};
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::agent::Agent;
use helmsmith_protocol::terminal::TerminalKind;

/// The app's zoom key on this platform.
const ZOOM_KEY: &str = if cfg!(target_os = "macos") {
    "cmd-shift-enter"
} else {
    "ctrl-shift-enter"
};

/// Mercury and Venus in two groups side by side, Settings in the right dock, and the
/// terminals on a fake.
struct Scene {
    shell: TabsShell,
    mercury: Agent,
    venus: Agent,
    fake: Rc<FakeTerminals>,
}

impl Scene {
    fn open(cx: &mut TestAppContext) -> Scene {
        let (mercury, venus) = (agent("Mercury"), agent("Venus"));
        let fake = Rc::new(FakeTerminals::default());
        let options = ShellOptions {
            terminal_commands: Some(fake.clone()),
            ..Default::default()
        };
        let shell = open_tabs_shell_with(
            cx,
            options,
            (1400., 900.),
            &[&mercury, &venus],
            &[&mercury, &venus],
        );
        shell.split(cx, &venus, 0, Placement::Right);
        // Settings shows in the right dock from the start.
        let scene = Scene {
            shell,
            mercury,
            venus,
            fake,
        };
        assert_eq!(scene.shell.text(cx), "H([Mercury*] | [Venus*])");
        scene
    }

    /// Makes Mercury's chat the active tab, with the keyboard in it.
    fn focus_mercury(&self, cx: &mut TestAppContext) {
        self.shell.dispatch(cx, Action::OpenTab(self.mercury.id));
        let panel = self.shell.panel(cx, &self.mercury);
        self.focus(cx, |cx| panel.read(cx).focus_handle(cx));
    }

    /// Activates the window and focuses what `handle` gives: GPUI tells a view of focus
    /// changes only in an active window.
    fn focus(
        &self,
        cx: &mut TestAppContext,
        handle: impl FnOnce(&gpui_kit::App) -> gpui_kit::FocusHandle,
    ) {
        let focused = cx.update_window(self.shell.window.into(), |_, window, cx| {
            window.activate_window();
            handle(cx).focus(window, cx);
        });
        if let Err(e) = focused {
            panic!("the shell's window: {e}");
        }
        frame(cx, self.shell.window);
    }

    fn press(&self, cx: &mut TestAppContext, key: &str) {
        with_window(cx, self.shell.window, |window, cx| window.press(key, cx));
        frame(cx, self.shell.window);
    }

    fn drawn(&self, cx: &mut TestAppContext, id: impl Into<ElementId>) -> bool {
        self.shell.try_bounds(cx, id).is_some()
    }

    fn zoomed(&self, cx: &TestAppContext) -> Option<CenterTab> {
        cx.read(|cx| {
            let state = self.shell.state.read(cx);
            state.services().tabs.read(cx).zoomed()
        })
    }

    /// What the zoom must leave as it was: the tabs' area, the left pane's mode and width, and
    /// the right dock's state and size.
    fn layout(&self, cx: &mut TestAppContext) -> (String, Pixels, bool, Option<Pixels>) {
        let text = self.shell.text(cx);
        let left = self.shell.bounds(cx, LEFT_PANE_ID).size.width;
        let dock = cx.read(|cx| self.shell.shell.read(cx).dock().clone());
        let (open, size) = cx.read(|cx| {
            let dock = dock.read(cx);
            (
                dock.is_dock_open(DockPlacement::Right),
                dock.dock_size(DockPlacement::Right),
            )
        });
        (text, left, open, size)
    }

    fn opens_terminal(&self, cx: &mut TestAppContext) -> gpui_kit::Entity<TerminalView> {
        self.shell.dispatch(
            cx,
            Action::OpenTerminal {
                agent: self.mercury.id,
                slot: 0,
                kind: TerminalKind::Shell,
            },
        );
        self.fake.push(Ok(TerminalEvent::Replay {
            cut: false,
            bytes: 0,
        }));
        frame(cx, self.shell.window);
        let tab = CenterTab::Terminal {
            agent: self.mercury.id,
            slot: 0,
        };
        let found = cx.read(|cx| {
            let center = self.shell.shell.read(cx).center_panel().read(cx);
            let view = center.tab_view(tab)?;
            let panel = view.downcast::<TerminalPanel>().ok()?;
            Some(panel.read(cx).view().clone())
        });
        found.unwrap_or_else(|| panic!("the terminal tab is open"))
    }
}

/// What the terminal was sent to write since the last read: its input frames, not the sizes a
/// zoom gives it.
fn typed(fake: &FakeTerminals) -> Vec<Vec<u8>> {
    fake.sent()
        .into_iter()
        .filter_map(|frame| match frame {
            SentFrame::Input(bytes) => Some(bytes),
            SentFrame::Resize(_) => None,
        })
        .collect()
}

#[gpui_kit::test]
fn the_zoom_key_fills_the_window_with_the_active_tab(cx: &mut TestAppContext) {
    let scene = Scene::open(cx);
    let venus_group = scene.shell.group(cx, 1);
    scene.focus_mercury(cx);
    for drawn in [LEFT_PANE_ID, RAIL_ID, SETTINGS_TITLE_ID] {
        assert!(scene.drawn(cx, drawn), "{drawn} is drawn before");
    }
    scene.press(cx, ZOOM_KEY);
    let mercury = CenterTab::Chat(scene.mercury.id);
    assert_eq!(scene.zoomed(cx), Some(mercury));
    for gone in [LEFT_PANE_ID, RAIL_ID, SETTINGS_TITLE_ID] {
        assert!(!scene.drawn(cx, gone), "{gone} is not drawn while zoomed");
    }
    assert!(
        !scene.drawn(cx, group_strip_id(venus_group)),
        "the other group is not drawn"
    );
    assert!(scene.drawn(cx, tab_id(mercury)), "the zoomed tab is");
}

#[gpui_kit::test]
fn a_second_press_restores_the_layout_exactly(cx: &mut TestAppContext) {
    let scene = Scene::open(cx);
    scene.focus_mercury(cx);
    let before = scene.layout(cx);
    scene.press(cx, ZOOM_KEY);
    assert!(scene.zoomed(cx).is_some());
    scene.press(cx, ZOOM_KEY);
    assert_eq!(scene.zoomed(cx), None);
    assert_eq!(scene.layout(cx), before);
    for drawn in [LEFT_PANE_ID, RAIL_ID, SETTINGS_TITLE_ID] {
        assert!(scene.drawn(cx, drawn), "{drawn} is drawn again");
    }
}

#[gpui_kit::test]
fn the_strip_s_button_and_a_double_click_zoom_and_restore(cx: &mut TestAppContext) {
    let scene = Scene::open(cx);
    let group = scene.shell.group(cx, 1);
    let button = zoom_button_id(group);
    let label = |cx: &mut TestAppContext| {
        with_window(cx, scene.shell.window, |window, _| {
            window
                .find(zoom_button_id(group))
                .label()
                .map(str::to_owned)
        })
    };
    assert_eq!(label(cx).as_deref(), Some(ZOOM));
    click(cx, scene.shell.window, button.clone());
    let venus = CenterTab::Chat(scene.venus.id);
    assert_eq!(
        scene.zoomed(cx),
        Some(venus),
        "the group's shown tab is zoomed"
    );
    assert_eq!(label(cx).as_deref(), Some(RESTORE));
    click(cx, scene.shell.window, button);
    assert_eq!(scene.zoomed(cx), None);

    let double_click = |cx: &mut TestAppContext| {
        with_window(cx, scene.shell.window, |window, cx| {
            window.double_click(tab_id(venus), cx)
        });
        frame(cx, scene.shell.window);
    };
    double_click(cx);
    assert_eq!(scene.zoomed(cx), Some(venus), "a double-click zooms");
    double_click(cx);
    assert_eq!(scene.zoomed(cx), None, "and again restores");
}

#[gpui_kit::test]
fn escape_restores_but_not_in_a_terminal(cx: &mut TestAppContext) {
    let scene = Scene::open(cx);
    scene.focus_mercury(cx);
    scene.press(cx, ZOOM_KEY);
    scene.press(cx, "escape");
    assert_eq!(scene.zoomed(cx), None, "Escape in a chat's tab restores");

    let view = scene.opens_terminal(cx);
    scene.focus(cx, |cx| view.read(cx).focus_handle(cx));
    scene.press(cx, ZOOM_KEY);
    assert!(scene.zoomed(cx).is_some());
    scene.fake.sent();
    scene.press(cx, "escape");
    assert!(scene.zoomed(cx).is_some(), "a terminal keeps Escape");
    assert_eq!(typed(&scene.fake), [b"\x1b".to_vec()]);
}

#[gpui_kit::test]
fn escape_in_a_chat_s_composer_is_the_composer_s(cx: &mut TestAppContext) {
    let scene = Scene::open(cx);
    scene.focus_mercury(cx);
    scene.press(cx, ZOOM_KEY);
    let mercury = CenterTab::Chat(scene.mercury.id);
    assert_eq!(scene.zoomed(cx), Some(mercury));
    click(cx, scene.shell.window, COMPOSER_INPUT_ID);
    scene.press(cx, "escape");
    assert_eq!(scene.zoomed(cx), Some(mercury), "the composer keeps Escape");
}

#[gpui_kit::test]
fn closing_the_zoomed_tab_restores(cx: &mut TestAppContext) {
    let scene = Scene::open(cx);
    scene.focus_mercury(cx);
    scene.press(cx, ZOOM_KEY);
    let mercury = CenterTab::Chat(scene.mercury.id);
    scene.shell.dispatch(cx, Action::CloseTab(mercury));
    assert_eq!(scene.zoomed(cx), None);
    for drawn in [LEFT_PANE_ID, RAIL_ID, SETTINGS_TITLE_ID] {
        assert!(scene.drawn(cx, drawn), "{drawn} is drawn again");
    }
}

#[gpui_kit::test]
fn the_zoom_key_is_the_app_s_in_a_terminal_too(cx: &mut TestAppContext) {
    let scene = Scene::open(cx);
    let view = scene.opens_terminal(cx);
    scene.focus(cx, |cx| view.read(cx).focus_handle(cx));
    scene.fake.sent();
    scene.press(cx, ZOOM_KEY);
    assert!(scene.zoomed(cx).is_some());
    assert!(
        typed(&scene.fake).is_empty(),
        "nothing is written to the shell"
    );
}

#[gpui_kit::test]
fn a_zoom_is_never_saved(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch home: {e}"));
    let mercury = agent("Mercury");
    let open = |cx: &mut TestAppContext| {
        let options = ShellOptions {
            app_state: Some(AppStateStore::new(home.path())),
            ..Default::default()
        };
        open_tabs_shell_with(cx, options, (1400., 900.), &[&mercury], &[&mercury])
    };
    let shell = open(cx);
    let panel = shell.panel(cx, &mercury);
    let focused = cx.update_window(shell.window.into(), |_, window, cx| {
        window.activate_window();
        panel.read(cx).focus_handle(cx).focus(window, cx);
    });
    if let Err(e) = focused {
        panic!("the shell's window: {e}");
    }
    with_window(cx, shell.window, |window, cx| window.press(ZOOM_KEY, cx));
    frame(cx, shell.window);
    let zoomed = |cx: &TestAppContext, shell: &TabsShell| {
        cx.read(|cx| {
            let state = shell.state.read(cx);
            state.services().tabs.read(cx).zoomed()
        })
    };
    assert!(zoomed(cx, &shell).is_some());
    // Past the shell's delay, the layout is written while zoomed.
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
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

    let again = open(cx);
    assert_eq!(zoomed(cx, &again), None, "a restart starts unzoomed");
    assert!(again.try_bounds(cx, LEFT_PANE_ID).is_some());
    assert!(again.try_bounds(cx, RAIL_ID).is_some());
}

#[gpui_kit::test]
fn the_keys_still_work_after_zooming_from_the_agents_pane(cx: &mut TestAppContext) {
    let scene = Scene::open(cx);
    let row = agent_row_id(scene.mercury.id);
    with_window(cx, scene.shell.window, |window, cx| {
        window.activate_window();
        window.click(row.clone(), cx);
    });
    frame(cx, scene.shell.window);
    let in_row = with_window(cx, scene.shell.window, |window, _| {
        window.find(agent_row_id(scene.mercury.id)).focused()
    });
    assert_eq!(in_row, Some(true), "the keyboard is in the row");
    scene.press(cx, ZOOM_KEY);
    assert!(
        scene.zoomed(cx).is_some(),
        "the key zooms from an agent's row"
    );
    scene.press(cx, ZOOM_KEY);
    assert_eq!(
        scene.zoomed(cx),
        None,
        "and again restores, the row hidden meanwhile"
    );

    with_window(cx, scene.shell.window, |window, cx| window.click(row, cx));
    frame(cx, scene.shell.window);
    scene.press(cx, ZOOM_KEY);
    assert!(scene.zoomed(cx).is_some());
    scene.press(cx, "escape");
    assert_eq!(scene.zoomed(cx), None, "Escape restores too");
}

#[gpui_kit::test]
fn the_zoomed_tab_s_agent_leaving_restores(cx: &mut TestAppContext) {
    let scene = Scene::open(cx);
    scene.focus_mercury(cx);
    scene.press(cx, ZOOM_KEY);
    assert!(scene.zoomed(cx).is_some());
    scene.shell.dispatch(
        cx,
        Action::Snapshot {
            agents: vec![scene.venus.clone()],
            repos: Vec::new(),
            latest_seq: 2,
        },
    );
    assert_eq!(scene.zoomed(cx), None);
    for drawn in [LEFT_PANE_ID, RAIL_ID, SETTINGS_TITLE_ID] {
        assert!(scene.drawn(cx, drawn), "{drawn} is drawn again");
    }
    // Mercury coming back is not zoomed again.
    scene.shell.dispatch(
        cx,
        Action::Snapshot {
            agents: vec![scene.mercury.clone(), scene.venus.clone()],
            repos: Vec::new(),
            latest_seq: 3,
        },
    );
    scene.shell.dispatch(cx, Action::OpenTab(scene.mercury.id));
    assert_eq!(scene.zoomed(cx), None);
}
