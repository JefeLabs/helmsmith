//! The left menu under a Workspace card: the card, then the agents list, whose header's first button (the Configs toggle)
//! swaps the agents for the Workspace's configurations, the full views'
//! buttons in one order. The title says which list shows; New agent and its
//! chooser are drawn with the agents only; the count of agents waiting on
//! you sits beside "Agents", or on the toggle while the Configs show. The
//! list is kept for each Workspace and opening a full view never changes
//! it. Headless (`#[gpui_kit::test]`), with a stand-in card and stand-in
//! views.

mod common;

use std::path::Path;

use common::full_view_lists::{button, four, with_lists, LISTS};
use common::steps::{click, drawn, frame, with_window};
use common::tab_groups::{open_tabs_shell_with, TabsShell};
use common::ui::agent;
use gpui_kit::assets::IconName;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    div, AppContext as _, Bounds, Context, ElementId, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Render, TestAppContext, TestSupportExt as _, Window,
};
use helmsmith_desktop_app::app::app_root::Features;
use helmsmith_desktop_app::app::app_state::AppStateStore;
use helmsmith_desktop_app::app::registry::{FullView, FullViewPane, Registry};
use helmsmith_desktop_app::app::shell::LEFT_PANE_ID;
use helmsmith_desktop_app::app::shell_state::{ChromeState, FullViewAt, ShellServices};
use helmsmith_desktop_app::app::view_models::LeftPaneMode;
use helmsmith_desktop_app::app::views::agents::{
    EXPANDED_TITLE_ID, LEFT_PANE_CONTENT_ID, NEW_AGENT_ID, NEW_AGENT_PROGRAM_ID,
};
use helmsmith_desktop_app::app::views::full_view_frame::ids::{card_id, crumb_id};
use helmsmith_desktop_app::app::views::left_menu::{
    LEFT_MENU_CONFIGS_TOGGLE_ID, LEFT_MENU_WAITING_ID, SHOW_CONFIGS,
};
use helmsmith_desktop_app::{ShellOptions, FEATURES};
use helmsmith_protocol::agent::{Agent, AgentState};
use serde_json::Value;

/// The stand-in card's element id.
const CARD: &str = "stand-in-card";

/// A stand-in for the Workspace card.
struct Card;

impl Render for Card {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().id(CARD).test_support().child("Studio")
    }
}

/// A shell with a Workspace card, `agents` (the first open) and `options`
/// (the stand-in "Lists" view unless they name features).
fn open_with(cx: &mut TestAppContext, agents: &[Agent], options: ShellOptions) -> TabsShell {
    common::full_view_lists::stand(|stand| {
        *stand = common::full_view_lists::Stand {
            items: four(),
            read: true,
            ..Default::default()
        };
    });
    let options = ShellOptions {
        features: options.features.or(Some(with_lists())),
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

fn name(cx: &mut TestAppContext, shell: &TabsShell, id: &'static str) -> String {
    with_window(cx, shell.window, |window, _| {
        window.find(id).label().unwrap_or_default().to_owned()
    })
}

fn bounds(cx: &mut TestAppContext, shell: &TabsShell, id: impl Into<ElementId>) -> Bounds<Pixels> {
    let id = id.into();
    with_window(cx, shell.window, |window, _| window.find(id).bounds())
}

fn has_focus(cx: &mut TestAppContext, shell: &TabsShell, id: &'static str) -> bool {
    with_window(cx, shell.window, |window, _| {
        window
            .try_find(id)
            .is_some_and(|element| element.focused() == Some(true))
    })
}

/// The toggle's pressed state.
fn pressed(cx: &mut TestAppContext, shell: &TabsShell) -> Option<bool> {
    with_window(cx, shell.window, |window, _| {
        window
            .try_find(LEFT_MENU_CONFIGS_TOGGLE_ID)
            .and_then(|toggle| toggle.checked())
    })
}

/// The agents show (true), or the Configs; checked against what is drawn.
fn on_agents(cx: &mut TestAppContext, shell: &TabsShell) -> bool {
    let agents = name(cx, shell, EXPANDED_TITLE_ID).starts_with("Agents");
    assert_eq!(
        pressed(cx, shell),
        Some(!agents),
        "pressed while Configs show"
    );
    assert_eq!(drawn(cx, shell.window, NEW_AGENT_ID), agents, "New agent");
    assert_eq!(
        drawn(cx, shell.window, NEW_AGENT_PROGRAM_ID),
        agents,
        "the chooser"
    );
    assert_eq!(drawn(cx, shell.window, button()), !agents, "the full views");
    agents
}

fn kept_list(home: &Path) -> Option<String> {
    let text = std::fs::read_to_string(home.join("app-state.json")).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    value["left_menu"]["list"].as_str().map(str::to_owned)
}

fn with_state(name: &str, state: AgentState) -> Agent {
    Agent {
        state,
        ..agent(name)
    }
}

#[gpui_kit::test]
fn the_toggle_swaps_the_list_and_the_title_and_is_kept_per_workspace(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch folder: {e}"));
    let other = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch folder: {e}"));
    let shell = open_with(cx, &[agent("Mercury")], with_store(home.path()));
    assert!(on_agents(cx, &shell), "the agents first");
    assert_eq!(name(cx, &shell, EXPANDED_TITLE_ID), "Agents");
    assert_eq!(name(cx, &shell, LEFT_MENU_CONFIGS_TOGGLE_ID), SHOW_CONFIGS);
    // Toggle, then New agent, then the chooser.
    let toggle = bounds(cx, &shell, LEFT_MENU_CONFIGS_TOGGLE_ID);
    let new = bounds(cx, &shell, NEW_AGENT_ID);
    let chooser = bounds(cx, &shell, NEW_AGENT_PROGRAM_ID);
    assert!(toggle.right() <= new.left() && new.right() <= chooser.left() + gpui_kit::px(1.));

    click(cx, shell.window, LEFT_MENU_CONFIGS_TOGGLE_ID);
    assert!(!on_agents(cx, &shell));
    assert_eq!(name(cx, &shell, EXPANDED_TITLE_ID), "Configs");
    assert_eq!(kept_list(home.path()).as_deref(), Some("configs"));

    let again = open_with(cx, &[agent("Mercury")], with_store(home.path()));
    assert!(!on_agents(cx, &again), "the Workspace keeps its list");
    click(cx, again.window, LEFT_MENU_CONFIGS_TOGGLE_ID);
    assert!(on_agents(cx, &again), "pressed again, the agents");
    let elsewhere = open_with(cx, &[agent("Mercury")], with_store(other.path()));
    assert!(
        on_agents(cx, &elsewhere),
        "another Workspace shows the agents"
    );
    assert_eq!(kept_list(other.path()), None);
}

#[gpui_kit::test]
fn a_tab_key_an_earlier_build_wrote_is_not_read(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch folder: {e}"));
    let kept =
        serde_json::json!({"left_menu": {"mode": "expanded", "hidden": false, "tab": "configs"}});
    std::fs::write(home.path().join("app-state.json"), kept.to_string())
        .unwrap_or_else(|e| panic!("write the state: {e}"));
    let shell = open_with(cx, &[agent("Mercury")], with_store(home.path()));
    assert!(on_agents(cx, &shell), "the agents, as with no list kept");
}

#[gpui_kit::test]
fn the_count_of_agents_waiting_on_you_sits_beside_agents_or_on_the_toggle(cx: &mut TestAppContext) {
    let none = open_with(
        cx,
        &[
            agent("Mercury"),
            with_state("Venus", AgentState::Waiting),
            with_state("Mars", AgentState::Working),
        ],
        ShellOptions::default(),
    );
    assert!(
        !drawn(cx, none.window, LEFT_MENU_WAITING_ID),
        "none at 0; an agent queued at the gate does not wait on you"
    );
    assert_eq!(name(cx, &none, EXPANDED_TITLE_ID), "Agents");

    let two = open_with(
        cx,
        &[
            with_state("Mercury", AgentState::Done),
            with_state("Venus", AgentState::Done),
            with_state("Mars", AgentState::Waiting),
        ],
        ShellOptions::default(),
    );
    assert_eq!(
        name(cx, &two, EXPANDED_TITLE_ID),
        "Agents, 2 waiting on you"
    );
    let title = bounds(cx, &two, EXPANDED_TITLE_ID);
    let badge = bounds(cx, &two, LEFT_MENU_WAITING_ID);
    assert!(badge.left() >= title.right(), "beside the title");
    click(cx, two.window, LEFT_MENU_CONFIGS_TOGGLE_ID);
    let toggle = bounds(cx, &two, LEFT_MENU_CONFIGS_TOGGLE_ID);
    let badge = bounds(cx, &two, LEFT_MENU_WAITING_ID);
    assert!(
        toggle.intersects(&badge),
        "on the toggle while the Configs show: {toggle:?} {badge:?}"
    );
}

#[gpui_kit::test]
fn the_keyboard_reaches_the_toggle(cx: &mut TestAppContext) {
    let shell = open(cx);
    let entity = shell.shell.clone();
    with_window(cx, shell.window, |window, cx| {
        entity.update(cx, |shell, cx| shell.focus(window, cx));
    });
    frame(cx, shell.window);
    let mut reached = false;
    for _ in 0..24 {
        press(cx, &shell, "tab");
        if has_focus(cx, &shell, LEFT_MENU_CONFIGS_TOGGLE_ID) {
            reached = true;
            break;
        }
    }
    assert!(reached, "Tab reaches the toggle");
    press(cx, &shell, "space");
    assert!(!on_agents(cx, &shell), "Space presses it");
    press(cx, &shell, "enter");
    assert!(on_agents(cx, &shell), "Enter presses it again");
}

#[gpui_kit::test]
fn opening_a_full_view_never_changes_the_list(cx: &mut TestAppContext) {
    let shell = open(cx);
    common::full_view_lists::stand(|stand| stand.shown = Some("alpha".to_owned()));
    chrome(cx, &shell).update(cx, |chrome, cx| chrome.show_full_view_page(LISTS, cx));
    frame(cx, shell.window);
    click(cx, shell.window, crumb_id(LISTS));
    assert!(on_agents(cx, &shell), "still the agents");

    let close = if cfg!(target_os = "macos") {
        "cmd-w"
    } else {
        "ctrl-w"
    };
    press(cx, &shell, close);
    click(cx, shell.window, LEFT_MENU_CONFIGS_TOGGLE_ID);
    click(cx, shell.window, button());
    click(cx, shell.window, card_id(LISTS, "beta"));
    click(cx, shell.window, crumb_id(LISTS));
    let at = chrome(cx, &shell).read_with(cx, |chrome, _| chrome.full_view_at());
    assert_eq!(at, FullViewAt::Cards);
    assert!(!on_agents(cx, &shell), "still the Configs");
}

#[gpui_kit::test]
fn icons_only_puts_the_toggle_first(cx: &mut TestAppContext) {
    let shell = open_with(
        cx,
        &[with_state("Mercury", AgentState::Done)],
        ShellOptions::default(),
    );
    chrome(cx, &shell).update(cx, |chrome, cx| {
        chrome.set_left_pane_mode(LeftPaneMode::Compact, cx)
    });
    frame(cx, shell.window);
    let toggle = bounds(cx, &shell, LEFT_MENU_CONFIGS_TOGGLE_ID);
    let new = bounds(cx, &shell, NEW_AGENT_ID);
    assert!(toggle.bottom() <= new.top(), "the toggle over New agent");
    click(cx, shell.window, LEFT_MENU_CONFIGS_TOGGLE_ID);
    assert!(drawn(cx, shell.window, button()), "the full views as icons");
    assert!(!drawn(cx, shell.window, NEW_AGENT_ID));
    assert!(
        drawn(cx, shell.window, LEFT_MENU_WAITING_ID),
        "the count on the toggle"
    );
}

#[gpui_kit::test]
fn the_card_comes_first_then_the_list_s_header_with_no_title_over_it(cx: &mut TestAppContext) {
    let shell = open(cx);
    let menu = bounds(cx, &shell, LEFT_PANE_ID);
    let card = bounds(cx, &shell, CARD);
    let header = bounds(cx, &shell, EXPANDED_TITLE_ID);
    assert!(
        card.top() <= menu.top() + gpui_kit::px(0.5),
        "the card first: {card:?} in {menu:?}"
    );
    assert!(
        card.bottom() <= header.top() + gpui_kit::px(0.5),
        "{card:?} over {header:?}"
    );
    let pane = bounds(cx, &shell, LEFT_PANE_CONTENT_ID);
    assert!(
        header.top() >= pane.top(),
        "the list's header heads the agents pane"
    );
    let words = with_window(cx, shell.window, |window, _| {
        gpui_kit::base::test_support::texts(window)
            .into_iter()
            .filter(|text| text.path().contains(&ElementId::from(LEFT_PANE_ID)))
            .map(|text| text.text().to_owned())
            .collect::<Vec<_>>()
    });
    assert!(
        !words
            .iter()
            .any(|text| text.contains("WORKSPACE") || text.contains("Pinned")),
        "no title over the card and no Pinned heading: {words:?}"
    );
}

/// A plain full view `id`, for the Configs order.
fn plain(id: &'static str, name: &'static str) -> FullView {
    struct Plain(FocusHandle);
    impl Render for Plain {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().track_focus(&self.0)
        }
    }
    FullView {
        id,
        name,
        icon: IconName::ListChecks,
        mark: None,
        view: Box::new(|_, cx| {
            let view = cx.new(|cx| Plain(cx.focus_handle()));
            let focus = view.read(cx).0.clone();
            FullViewPane {
                view: view.into(),
                focus,
                cards: None,
            }
        }),
    }
}

/// Views registered out of order: Boards, an unknown one, Flows, Skills.
fn out_of_order(registry: &mut Registry, _: &ShellServices) {
    registry.full_view(plain("boards", "Boards"));
    registry.full_view(plain("lists", "Lists"));
    registry.full_view(plain("flows", "Flows"));
    registry.full_view(plain("skills", "Skills"));
}

#[gpui_kit::test]
fn the_configs_list_follows_the_configs_order(cx: &mut TestAppContext) {
    let options = ShellOptions {
        features: Some(Features {
            full_views: out_of_order,
            ..FEATURES
        }),
        ..ShellOptions::default()
    };
    let shell = open_with(cx, &[agent("Mercury")], options);
    click(cx, shell.window, LEFT_MENU_CONFIGS_TOGGLE_ID);
    let tops: Vec<Pixels> = ["skills", "flows", "boards", "lists"]
        .iter()
        .map(|id| {
            bounds(
                cx,
                &shell,
                ElementId::Name(format!("full-view-{id}").into()),
            )
            .top()
        })
        .collect();
    assert!(
        tops.windows(2).all(|pair| pair[0] < pair[1]),
        "Skills, Flows, Boards, then the rest: {tops:?}"
    );
}
