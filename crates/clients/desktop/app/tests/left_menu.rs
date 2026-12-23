//! The left menu: open, icons only or hidden. The edge button at its foot
//! cycles the three, ⌘\ hides it and brings it back as it was, the handle a
//! hidden menu leaves shows it open, and ⌘B and the tab strip's toggle show
//! a hidden menu as it was. The choice is kept for each Workspace. Headless
//! (`#[gpui_kit::test]`).

mod common;

use std::path::Path;

use common::full_view_lists::{four, open_view, with_lists, LISTS};
use common::steps::{click, drawn, frame, with_window};
use common::tab_groups::{open_tabs_shell_with, TabsShell};
use common::ui::agent;
use gpui_kit::component::dock::{DockAreaState, DockPlacement, DockState, PanelInfo, PanelState};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, Entity, Focusable as _, TestAppContext};
use helmsmith_desktop_app::app::app_state::AppStateStore;
use helmsmith_desktop_app::app::layout_store::{
    with_left_pane, LayoutStore, LeftPaneLayout, DEFAULT_LEFT_PANE_WIDTH, LAYOUT_VERSION,
};
use helmsmith_desktop_app::app::shell::LEFT_PANE_ID;
use helmsmith_desktop_app::app::shell_state::ChromeState;
use helmsmith_desktop_app::app::view_models::LeftPaneMode;
use helmsmith_desktop_app::app::views::full_view_frame::ids::{
    cards_id, LEFT_MENU_CYCLE_ID, LEFT_MENU_HANDLE_ID,
};
use helmsmith_desktop_app::app::views::left_menu::{
    HIDE_LEFT_MENU, SHOW_ICONS_ONLY, SHOW_LEFT_MENU,
};
use helmsmith_desktop_app::app::views::tab_strip::TOGGLE_AGENTS_ID;
use helmsmith_desktop_app::ShellOptions;
use serde_json::{json, Value};

/// The menu's key on this platform.
const HIDE_KEY: &str = if cfg!(target_os = "macos") {
    "cmd-\\"
} else {
    "ctrl-\\"
};
/// ⌘B.
const MODE_KEY: &str = if cfg!(target_os = "macos") {
    "cmd-b"
} else {
    "ctrl-b"
};

/// A shell with one agent open, the stand-in "Lists" view, and `options`.
fn open_with(cx: &mut TestAppContext, options: ShellOptions) -> TabsShell {
    common::full_view_lists::stand(|stand| {
        *stand = common::full_view_lists::Stand {
            items: four(),
            read: true,
            ..Default::default()
        };
    });
    let mercury = agent("Mercury");
    let options = ShellOptions {
        features: Some(with_lists()),
        ..options
    };
    let shell = open_tabs_shell_with(cx, options, (1200., 800.), &[&mercury], &[&mercury]);
    frame(cx, shell.window);
    shell
}

fn open(cx: &mut TestAppContext) -> TabsShell {
    open_with(cx, ShellOptions::default())
}

fn chrome(cx: &TestAppContext, shell: &TabsShell) -> Entity<ChromeState> {
    shell
        .shell
        .read_with(cx, |shell, _| shell.services().chrome.clone())
}

/// The menu as drawn: its mode, and whether it is hidden.
fn menu(cx: &TestAppContext, shell: &TabsShell) -> (LeftPaneMode, bool) {
    chrome(cx, shell).read_with(cx, |chrome, _| {
        (chrome.left_pane_mode(), chrome.left_menu_hidden())
    })
}

fn press(cx: &mut TestAppContext, shell: &TabsShell, key: &str) {
    with_window(cx, shell.window, |window, cx| window.press(key, cx));
    frame(cx, shell.window);
}

fn name(cx: &mut TestAppContext, shell: &TabsShell, id: &'static str) -> String {
    with_window(cx, shell.window, |window, _| {
        window.find(id).label().unwrap_or_default().to_owned()
    })
}

fn compact(cx: &mut TestAppContext, shell: &TabsShell) {
    chrome(cx, shell).update(cx, |chrome, cx| {
        chrome.set_left_pane_mode(LeftPaneMode::Compact, cx)
    });
    frame(cx, shell.window);
}

/// What `home`'s `app-state.json` keeps as the left menu.
fn kept(home: &Path) -> Option<Value> {
    let text = std::fs::read_to_string(home.join("app-state.json")).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    value.get("left_menu").cloned()
}

#[gpui_kit::test]
fn cmd_backslash_hides_the_menu_and_brings_it_back_as_it_was(cx: &mut TestAppContext) {
    let shell = open(cx);
    compact(cx, &shell);
    press(cx, &shell, HIDE_KEY);
    assert_eq!(menu(cx, &shell), (LeftPaneMode::Compact, true));
    assert!(!drawn(cx, shell.window, LEFT_PANE_ID), "no left menu");
    assert!(drawn(cx, shell.window, LEFT_MENU_HANDLE_ID), "its handle");
    assert_eq!(name(cx, &shell, LEFT_MENU_HANDLE_ID), SHOW_LEFT_MENU);
    let handle = with_window(cx, shell.window, |window, _| {
        window.find(LEFT_MENU_HANDLE_ID).bounds()
    });
    assert_eq!(handle.size.width, px(12.), "the handle's strip");
    press(cx, &shell, HIDE_KEY);
    assert_eq!(menu(cx, &shell), (LeftPaneMode::Compact, false));
    assert!(drawn(cx, shell.window, LEFT_PANE_ID));
    assert!(!drawn(cx, shell.window, LEFT_MENU_HANDLE_ID));
}

#[gpui_kit::test]
fn the_edge_button_cycles_and_the_handle_opens(cx: &mut TestAppContext) {
    let shell = open(cx);
    assert_eq!(name(cx, &shell, LEFT_MENU_CYCLE_ID), SHOW_ICONS_ONLY);
    click(cx, shell.window, LEFT_MENU_CYCLE_ID);
    assert_eq!(menu(cx, &shell), (LeftPaneMode::Compact, false));
    assert_eq!(name(cx, &shell, LEFT_MENU_CYCLE_ID), HIDE_LEFT_MENU);
    click(cx, shell.window, LEFT_MENU_CYCLE_ID);
    assert_eq!(menu(cx, &shell), (LeftPaneMode::Compact, true));
    click(cx, shell.window, LEFT_MENU_HANDLE_ID);
    assert_eq!(menu(cx, &shell), (LeftPaneMode::Expanded, false));
    assert!(drawn(cx, shell.window, LEFT_PANE_ID));
}

#[gpui_kit::test]
fn the_tab_strip_s_toggle_shows_a_hidden_menu_as_it_was(cx: &mut TestAppContext) {
    let shell = open(cx);
    compact(cx, &shell);
    press(cx, &shell, HIDE_KEY);
    click(cx, shell.window, TOGGLE_AGENTS_ID);
    assert_eq!(
        menu(cx, &shell),
        (LeftPaneMode::Compact, false),
        "as it was"
    );
    press(cx, &shell, HIDE_KEY);
    press(cx, &shell, MODE_KEY);
    assert_eq!(menu(cx, &shell), (LeftPaneMode::Compact, false), "⌘B too");
    press(cx, &shell, MODE_KEY);
    assert_eq!(menu(cx, &shell), (LeftPaneMode::Expanded, false));
}

#[gpui_kit::test]
fn hiding_with_the_keyboard_in_the_menu_gives_it_to_the_view(cx: &mut TestAppContext) {
    let shell = open(cx);
    open_view(cx, &shell);
    let pane = shell
        .shell
        .clone()
        .read_with(cx, |shell, _| common::panes::agents_pane(shell));
    with_window(cx, shell.window, |window, cx| {
        pane.read(cx).focus_handle(cx).focus(window, cx);
    });
    frame(cx, shell.window);
    press(cx, &shell, HIDE_KEY);
    assert!(menu(cx, &shell).1, "hidden");
    let on_grid = with_window(cx, shell.window, |window, _| {
        window.find(cards_id(LISTS)).focused() == Some(true)
    });
    assert!(on_grid, "the view's cards have the keyboard");
    press(cx, &shell, HIDE_KEY);
    assert!(!menu(cx, &shell).1, "⌘\\ still acts");

    // With no view open, the shell takes it.
    click(cx, shell.window, common::full_view_lists::button());
    with_window(cx, shell.window, |window, cx| {
        pane.read(cx).focus_handle(cx).focus(window, cx);
    });
    frame(cx, shell.window);
    press(cx, &shell, HIDE_KEY);
    assert!(menu(cx, &shell).1);
    let focused = with_window(cx, shell.window, |window, cx| window.focused(cx).is_some());
    assert!(focused, "the keyboard is not lost");
    press(cx, &shell, HIDE_KEY);
    assert!(!menu(cx, &shell).1, "⌘\\ still acts");
}

#[gpui_kit::test]
fn the_choice_is_kept_per_workspace(cx: &mut TestAppContext) {
    let a = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch folder: {e}"));
    let b = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch folder: {e}"));
    let with_store = |home: &Path| ShellOptions {
        app_state: Some(AppStateStore::new(home)),
        ..ShellOptions::default()
    };
    let in_a = open_with(cx, with_store(a.path()));
    let _in_b = open_with(cx, with_store(b.path()));
    press(cx, &in_a, HIDE_KEY);
    assert_eq!(
        kept(a.path()),
        Some(json!({"mode": "expanded", "hidden": true, "views_open": false}))
    );
    assert_eq!(kept(b.path()), None, "the other Workspace keeps nothing");

    let again_a = open_with(cx, with_store(a.path()));
    assert_eq!(
        menu(cx, &again_a),
        (LeftPaneMode::Expanded, true),
        "hidden in A"
    );
    assert!(drawn(cx, again_a.window, LEFT_MENU_HANDLE_ID));
    let again_b = open_with(cx, with_store(b.path()));
    assert_eq!(
        menu(cx, &again_b),
        (LeftPaneMode::Expanded, false),
        "open in B"
    );
}

#[gpui_kit::test]
fn without_a_kept_choice_the_layout_file_s_mode_is_used(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch folder: {e}"));
    let layout = LayoutStore::new(home.path());
    let panel = |name: &str| PanelState {
        panel_name: name.into(),
        children: vec![],
        info: PanelInfo::panel(serde_json::Value::Null),
    };
    layout
        .save(&with_left_pane(
            DockAreaState {
                version: Some(LAYOUT_VERSION),
                center: panel("Center"),
                left_dock: None,
                right_dock: Some(DockState::new(
                    panel("Settings"),
                    DockPlacement::Right,
                    px(300.),
                    true,
                )),
                bottom_dock: None,
            },
            LeftPaneLayout {
                mode: LeftPaneMode::Compact,
                expanded_width: DEFAULT_LEFT_PANE_WIDTH,
                hidden: false,
            },
        ))
        .unwrap_or_else(|e| panic!("the layout is written: {e}"));
    let shell = open_with(
        cx,
        ShellOptions {
            layout: Some(layout),
            app_state: Some(AppStateStore::new(home.path())),
            ..ShellOptions::default()
        },
    );
    assert_eq!(menu(cx, &shell), (LeftPaneMode::Compact, false));
    assert_eq!(kept(home.path()), None, "nothing written until it changes");
}

#[gpui_kit::test]
fn zoom_leaves_the_hidden_menu_hidden(cx: &mut TestAppContext) {
    let shell = open(cx);
    press(cx, &shell, HIDE_KEY);
    let zoom = if cfg!(target_os = "macos") {
        "cmd-shift-enter"
    } else {
        "ctrl-shift-enter"
    };
    press(cx, &shell, zoom);
    let zoomed = shell.shell.read_with(cx, |shell, cx| shell.zoomed(cx));
    assert!(zoomed, "the tab is zoomed");
    assert!(
        !drawn(cx, shell.window, LEFT_MENU_HANDLE_ID),
        "zoom hides the handle"
    );
    assert!(menu(cx, &shell).1, "and leaves the menu hidden");
    press(cx, &shell, zoom);
    assert!(
        drawn(cx, shell.window, LEFT_MENU_HANDLE_ID),
        "the handle is back"
    );
}
