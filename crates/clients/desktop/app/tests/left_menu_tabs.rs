//! The left menu's "Agents | Configs" switch under the Workspace card: the
//! Agents tab holds the agents (with the count of those waiting on you), the
//! Configs tab the full views' buttons. The tab is kept for each Workspace,
//! the keyboard moves between the two, and opening a full view never
//! changes it. Headless (`#[gpui_kit::test]`), with a stand-in card and the
//! stand-in "Lists" view.

mod common;

use std::path::Path;

use common::full_view_lists::{button, four, with_lists, LISTS};
use common::steps::{click, drawn, frame, with_window};
use common::tab_groups::{open_tabs_shell_with, TabsShell};
use common::ui::agent;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::Focusable as _;
use gpui_kit::{
    div, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, TestAppContext,
    Window,
};
use helmsmith_desktop_app::app::app_state::AppStateStore;
use helmsmith_desktop_app::app::shell_state::{ChromeState, FullViewAt};
use helmsmith_desktop_app::app::view_models::LeftPaneMode;
use helmsmith_desktop_app::app::views::agents::LEFT_PANE_CONTENT_ID;
use helmsmith_desktop_app::app::views::full_view_frame::ids::{card_id, crumb_id};
use helmsmith_desktop_app::app::views::left_menu::{
    LEFT_MENU_TABS_ID, LEFT_MENU_TAB_AGENTS_ID, LEFT_MENU_TAB_CONFIGS_ID, LEFT_MENU_WAITING_ID,
};
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::agent::{Agent, AgentState};
use serde_json::Value;

/// A stand-in for the Workspace card.
struct Card;

impl Render for Card {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().child("Studio")
    }
}

/// A shell with a Workspace card, `agents` (the first open), the stand-in
/// view, and `options`.
fn open_with(cx: &mut TestAppContext, agents: &[Agent], options: ShellOptions) -> TabsShell {
    common::full_view_lists::stand(|stand| {
        *stand = common::full_view_lists::Stand {
            items: four(),
            read: true,
            ..Default::default()
        };
    });
    let options = ShellOptions {
        features: Some(with_lists()),
        ..options
    };
    let listed: Vec<&Agent> = agents.iter().collect();
    let shell = open_tabs_shell_with(cx, options, (1200., 800.), &listed, &listed[..1]);
    let card = cx.new(|_| Card);
    shell
        .shell
        .update(cx, |shell, cx| shell.set_workspace_card(card.into(), cx));
    frame(cx, shell.window);
    shell
}

fn open(cx: &mut TestAppContext) -> TabsShell {
    open_with(cx, &[agent("Mercury")], ShellOptions::default())
}

fn with_store(home: &Path) -> ShellOptions {
    ShellOptions {
        app_state: Some(AppStateStore::new(home)),
        ..ShellOptions::default()
    }
}

fn chrome(cx: &TestAppContext, shell: &TabsShell) -> Entity<ChromeState> {
    shell
        .shell
        .read_with(cx, |shell, _| shell.services().chrome.clone())
}

fn press(cx: &mut TestAppContext, shell: &TabsShell, key: &str) {
    with_window(cx, shell.window, |window, cx| window.press(key, cx));
    frame(cx, shell.window);
}

fn selected(cx: &mut TestAppContext, shell: &TabsShell, id: &'static str) -> Option<bool> {
    with_window(cx, shell.window, |window, _| {
        window.try_find(id).and_then(|tab| tab.selected())
    })
}

fn name(cx: &mut TestAppContext, shell: &TabsShell, id: &'static str) -> String {
    with_window(cx, shell.window, |window, _| {
        window.find(id).label().unwrap_or_default().to_owned()
    })
}

fn has_focus(cx: &mut TestAppContext, shell: &TabsShell, id: &'static str) -> bool {
    with_window(cx, shell.window, |window, _| {
        window
            .try_find(id)
            .is_some_and(|element| element.focused() == Some(true))
    })
}

/// The Agents tab shows (true) or the Configs tab.
fn on_agents(cx: &mut TestAppContext, shell: &TabsShell) -> bool {
    let agents = selected(cx, shell, LEFT_MENU_TAB_AGENTS_ID) == Some(true);
    let configs = selected(cx, shell, LEFT_MENU_TAB_CONFIGS_ID) == Some(true);
    assert_ne!(agents, configs, "exactly one tab is chosen");
    agents
}

fn kept_tab(home: &Path) -> Option<String> {
    let text = std::fs::read_to_string(home.join("app-state.json")).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    value["left_menu"]["tab"].as_str().map(str::to_owned)
}

fn with_state(name: &str, state: AgentState) -> Agent {
    Agent {
        state,
        ..agent(name)
    }
}

#[gpui_kit::test]
fn agents_show_first_and_configs_holds_the_full_views_kept_per_workspace(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch folder: {e}"));
    let other = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch folder: {e}"));
    let shell = open_with(cx, &[agent("Mercury")], with_store(home.path()));
    assert!(on_agents(cx, &shell), "the Agents tab first");
    assert_eq!(name(cx, &shell, LEFT_MENU_TAB_CONFIGS_ID), "Configs");
    assert!(drawn(cx, shell.window, LEFT_PANE_CONTENT_ID), "the agents");
    assert!(
        !drawn(cx, shell.window, button()),
        "no full views under Agents"
    );

    click(cx, shell.window, LEFT_MENU_TAB_CONFIGS_ID);
    assert!(!on_agents(cx, &shell));
    assert!(drawn(cx, shell.window, button()), "the full views");
    assert!(!drawn(cx, shell.window, LEFT_PANE_CONTENT_ID), "no agents");
    assert_eq!(kept_tab(home.path()).as_deref(), Some("configs"));

    let again = open_with(cx, &[agent("Mercury")], with_store(home.path()));
    assert!(!on_agents(cx, &again), "the Workspace keeps its tab");
    let elsewhere = open_with(cx, &[agent("Mercury")], with_store(other.path()));
    assert!(
        on_agents(cx, &elsewhere),
        "another Workspace starts on Agents"
    );
    assert_eq!(kept_tab(other.path()), None);
}

#[gpui_kit::test]
fn the_agents_tab_counts_the_agents_waiting_on_you(cx: &mut TestAppContext) {
    let none = open_with(
        cx,
        &[agent("Mercury"), with_state("Venus", AgentState::Working)],
        ShellOptions::default(),
    );
    assert!(
        !drawn(cx, none.window, LEFT_MENU_WAITING_ID),
        "no badge at 0"
    );
    assert_eq!(name(cx, &none, LEFT_MENU_TAB_AGENTS_ID), "Agents");

    let two = open_with(
        cx,
        &[
            with_state("Mercury", AgentState::Done),
            with_state("Venus", AgentState::Waiting),
            with_state("Mars", AgentState::Working),
        ],
        ShellOptions::default(),
    );
    assert!(drawn(cx, two.window, LEFT_MENU_WAITING_ID));
    assert_eq!(
        name(cx, &two, LEFT_MENU_TAB_AGENTS_ID),
        "Agents, 2 waiting on you"
    );
    // Kept on the Configs tab too.
    click(cx, two.window, LEFT_MENU_TAB_CONFIGS_ID);
    assert!(drawn(cx, two.window, LEFT_MENU_WAITING_ID));
}

#[gpui_kit::test]
fn the_keyboard_moves_between_the_tabs_and_tab_goes_into_the_list(cx: &mut TestAppContext) {
    let shell = open(cx);
    click(cx, shell.window, LEFT_MENU_TAB_AGENTS_ID);
    assert!(
        has_focus(cx, &shell, LEFT_MENU_TABS_ID),
        "the switch has the keyboard"
    );
    press(cx, &shell, "right");
    assert!(!on_agents(cx, &shell), "→ Configs");
    press(cx, &shell, "left");
    assert!(on_agents(cx, &shell), "← Agents");
    press(cx, &shell, "tab");
    assert!(
        !has_focus(cx, &shell, LEFT_MENU_TABS_ID),
        "Tab leaves the switch"
    );
    let pane = shell
        .shell
        .clone()
        .read_with(cx, |shell, _| common::panes::agents_pane(shell));
    let in_list = with_window(cx, shell.window, |window, cx| {
        pane.read(cx).focus_handle(cx).contains_focused(window, cx)
    });
    assert!(in_list, "the keyboard is in the agents list");
    let (agents_key, configs_key) = if cfg!(target_os = "macos") {
        ("cmd-1", "cmd-2")
    } else {
        ("ctrl-1", "ctrl-2")
    };
    press(cx, &shell, configs_key);
    assert!(!on_agents(cx, &shell), "⌘2 shows Configs");
    press(cx, &shell, agents_key);
    assert!(on_agents(cx, &shell), "⌘1 shows Agents");
}

#[gpui_kit::test]
fn opening_a_full_view_never_changes_the_tab(cx: &mut TestAppContext) {
    let shell = open(cx);
    // From elsewhere, on the Agents tab.
    common::full_view_lists::stand(|stand| stand.shown = Some("alpha".to_owned()));
    chrome(cx, &shell).update(cx, |chrome, cx| chrome.show_full_view_page(LISTS, cx));
    frame(cx, shell.window);
    click(cx, shell.window, crumb_id(LISTS));
    assert!(on_agents(cx, &shell), "still Agents");

    // From its button, on the Configs tab.
    press(
        cx,
        &shell,
        if cfg!(target_os = "macos") {
            "cmd-w"
        } else {
            "ctrl-w"
        },
    );
    click(cx, shell.window, LEFT_MENU_TAB_CONFIGS_ID);
    click(cx, shell.window, button());
    click(cx, shell.window, card_id(LISTS, "beta"));
    click(cx, shell.window, crumb_id(LISTS));
    let at = chrome(cx, &shell).read_with(cx, |chrome, _| chrome.full_view_at());
    assert_eq!(at, FullViewAt::Cards);
    assert!(!on_agents(cx, &shell), "still Configs");
}

#[gpui_kit::test]
fn icons_only_stacks_the_tabs_and_keeps_the_badge(cx: &mut TestAppContext) {
    let shell = open_with(
        cx,
        &[with_state("Mercury", AgentState::Done)],
        ShellOptions::default(),
    );
    chrome(cx, &shell).update(cx, |chrome, cx| {
        chrome.set_left_pane_mode(LeftPaneMode::Compact, cx)
    });
    frame(cx, shell.window);
    let bounds = |cx: &mut TestAppContext, id: &'static str| {
        with_window(cx, shell.window, |window, _| window.find(id).bounds())
    };
    let agents = bounds(cx, LEFT_MENU_TAB_AGENTS_ID);
    let configs = bounds(cx, LEFT_MENU_TAB_CONFIGS_ID);
    assert!(
        configs.top() >= agents.bottom(),
        "stacked: {agents:?} {configs:?}"
    );
    assert!(
        drawn(cx, shell.window, LEFT_MENU_WAITING_ID),
        "the badge stays"
    );
    assert_eq!(
        name(cx, &shell, LEFT_MENU_TAB_AGENTS_ID),
        "Agents, 1 waiting on you"
    );
    click(cx, shell.window, LEFT_MENU_TAB_CONFIGS_ID);
    assert!(drawn(cx, shell.window, button()), "the full views as icons");
}
