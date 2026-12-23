//! A full view a feature gives the shell: its button on the left, between the
//! Workspace card and the agents, takes everything right of the left pane
//! while it is open. What leaves it is the person's act, never an action sent
//! by itself. Headless (`#[gpui_kit::test]`), with stand-in views registered
//! through the app's features, so no feature's own view is needed.

mod common;

use std::cell::{Cell, RefCell};
use std::num::NonZeroU32;
use std::rc::Rc;

use common::page::current_shell;
use common::root::{no_remote, offline_options_at};
use common::steps::{click, drawn, frame, with_window};
use common::tab_groups::{describe, open_tabs_shell_with, TabsShell};
use common::ui::{agent, open_shell_options};
use futures::future::{FutureExt as _, LocalBoxFuture};
use gpui_kit::assets::IconName;
use gpui_kit::base::{Placement, Root};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    div, px, size, App, AppContext as _, Bounds, Context, ElementId, Entity, FocusHandle,
    Focusable, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Pixels,
    Point, Render, SharedString, Styled as _, TestAppContext, TestSupportExt as _, Window,
    WindowBounds, WindowHandle, WindowOptions,
};
use helmsmith_desktop_app::app::app_lock::LockState;
use helmsmith_desktop_app::app::app_root::{AppRoot, AppRootOptions, Features, ShellFactory};
use helmsmith_desktop_app::app::app_state::AppStateStore;
use helmsmith_desktop_app::app::desktop_model::link_types::{LinkErrorKind, LinkFailure};
use helmsmith_desktop_app::app::layout_store::{saved_bottom_pane, saved_dock, LayoutStore};
use helmsmith_desktop_app::app::link::{AgentCommands, LinkError};
use helmsmith_desktop_app::app::model::{Action, CenterTab, Connection, ShellModel};
use helmsmith_desktop_app::app::registry::{FullView, FullViewPane, Registry, ViewMark};
use helmsmith_desktop_app::app::shell::{CHANGES_PANE, LEFT_PANE_ID};
use helmsmith_desktop_app::app::shell_state::{ChromeState, FullViewAt, ShellServices};
use helmsmith_desktop_app::app::view_models::LeftPaneMode;
use helmsmith_desktop_app::app::views::agents::{agent_row_id, LEFT_PANE_CONTENT_ID, NEW_AGENT_ID};
use helmsmith_desktop_app::app::views::banner::{
    BANNER_ID, BANNER_NOT_NOW_ID, BANNER_RESTART_ID, BANNER_RETRY_ID,
};
use helmsmith_desktop_app::app::views::center::CENTER_PANEL_ID;
use helmsmith_desktop_app::app::views::left_menu::LEFT_MENU_CONFIGS_TOGGLE_ID;
use helmsmith_desktop_app::app::views::rail::{RailEntry, RAIL_ID};
use helmsmith_desktop_app::app::workspaces::{RuntimeId, WorkspaceId, WORKSPACES_FILE};
use helmsmith_desktop_app::{ShellOptions, FEATURES};
use helmsmith_protocol::agent::{
    AddSourceControl, Agent, AgentProgram, Isolation, Repo, SourceControl,
};
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::ids::{AgentId, RepoId};
use helmsmith_protocol::sandbox::SandboxChoice;
use serde_json::json;

/// The first stand-in view's id, name and body.
const ONE: &str = "stand-in-one";
const ONE_NAME: &str = "Lists";
const ONE_BODY: &str = "stand-in-one-body";
/// The second's.
const TWO: &str = "stand-in-two";
const TWO_NAME: &str = "Boards";
const TWO_BODY: &str = "stand-in-two-body";

thread_local! {
    /// The keys each stand-in view was typed, by its id.
    static TYPED: RefCell<Vec<(&'static str, String)>> = const { RefCell::new(Vec::new()) };
    /// How many times each stand-in view was made.
    static MADE: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
    /// The first view's mark: none, or a count (0 is a dot).
    static MARK: Cell<Option<u32>> = const { Cell::new(None) };
}

/// A stand-in view: a box that takes the keyboard and records each key.
struct StandIn {
    id: &'static str,
    body: &'static str,
    focus: FocusHandle,
}

impl Focusable for StandIn {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for StandIn {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let id = self.id;
        div()
            .id(self.body)
            .test_support()
            .track_focus(&self.focus)
            .size_full()
            .on_key_down(move |event: &KeyDownEvent, _, _| {
                TYPED.with(|typed| {
                    typed.borrow_mut().push((id, event.keystroke.key.clone()));
                });
            })
            .child(id)
    }
}

/// The full view `id`, named `name`, drawing `body`.
fn stand_in(id: &'static str, name: &'static str, body: &'static str) -> FullView {
    let mark = (id == ONE).then(|| {
        Rc::new(|_: &App| {
            MARK.with(Cell::get).map(|count| ViewMark {
                count: NonZeroU32::new(count),
                token: "status-warn",
                words: SharedString::from(format!("{count} things need you")),
            })
        }) as Rc<dyn Fn(&App) -> Option<ViewMark>>
    });
    FullView {
        id,
        name,
        icon: if id == ONE {
            IconName::ListChecks
        } else {
            IconName::Target
        },
        mark,
        view: Box::new(move |_, cx| {
            MADE.with(|made| made.borrow_mut().push(id));
            let view = cx.new(|cx| StandIn {
                id,
                body,
                focus: cx.focus_handle(),
            });
            let focus = view.read(cx).focus.clone();
            FullViewPane {
                view: view.into(),
                focus,
                cards: None,
            }
        }),
    }
}

/// Registers the two stand-in views, in their order.
fn two_views(registry: &mut Registry, _: &ShellServices) {
    registry.full_view(stand_in(ONE, ONE_NAME, ONE_BODY));
    registry.full_view(stand_in(TWO, TWO_NAME, TWO_BODY));
}

/// The app's features with the two stand-in views in place of its own.
fn with_two() -> Features {
    Features {
        full_views: two_views,
        ..FEATURES
    }
}

/// The element id of the full view `id`'s button.
fn button(id: &str) -> ElementId {
    ElementId::Name(format!("full-view-{id}").into())
}

/// The element id of the mark on the full view `id`'s button.
fn mark(id: &str) -> ElementId {
    ElementId::Name(format!("full-view-{id}-mark").into())
}

/// Three agents, listed in this order (each made a minute after the one before).
fn planets() -> [Agent; 3] {
    let at = |name: &str, minutes: i64| {
        let made = agent(name);
        Agent {
            created_at: made.created_at + chrono::Duration::minutes(minutes),
            ..made
        }
    };
    [at("Mercury", 0), at("Venus", 1), at("Mars", 2)]
}

/// The shell with the stand-in views, `agents`, and `open` open in tabs, in order.
fn open_views(cx: &mut TestAppContext, agents: &[&Agent], open: &[&Agent]) -> TabsShell {
    open_views_with(cx, ShellOptions::default(), agents, open)
}

/// [`open_views`] from `options`.
fn open_views_with(
    cx: &mut TestAppContext,
    options: ShellOptions,
    agents: &[&Agent],
    open: &[&Agent],
) -> TabsShell {
    let options = ShellOptions {
        features: Some(with_two()),
        ..options
    };
    let shell = open_tabs_shell_with(cx, options, (1200., 800.), agents, open);
    frame(cx, shell.window);
    shell
}

fn chrome(cx: &TestAppContext, shell: &TabsShell) -> Entity<ChromeState> {
    shell
        .shell
        .read_with(cx, |shell, _| shell.services().chrome.clone())
}

/// The full view open, by its id.
fn open_view(cx: &TestAppContext, shell: &TabsShell) -> Option<&'static str> {
    chrome(cx, shell).read_with(cx, |chrome, _| chrome.full_view())
}

/// Presses `key` in the shell's window and lets what it started run.
fn press(cx: &mut TestAppContext, window: WindowHandle<Root>, key: &str) {
    with_window(cx, window, |window, cx| window.press(key, cx));
    frame(cx, window);
}

fn bounds(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Bounds<Pixels> {
    let id = id.into();
    with_window(cx, window, |window, _| window.find(id).bounds())
}

/// The accessible name of `id`, when drawn.
fn name(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Option<String> {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window
            .try_find(id)
            .and_then(|e| e.label().map(str::to_owned))
    })
}

/// The tooltip of `id`, which is its accessible description.
fn tooltip(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Option<String> {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window
            .try_find(id)
            .and_then(|e| e.description().map(str::to_owned))
    })
}

/// The texts drawn inside `id`.
fn texts(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Vec<String> {
    let id = id.into();
    with_window(cx, window, |window, _| {
        gpui_kit::base::test_support::texts(window)
            .into_iter()
            .filter(|text| text.path().contains(&id))
            .map(|text| text.text().to_owned())
            .collect()
    })
}

/// Whether the focus is inside the stand-in view `body`.
fn view_has_focus(cx: &mut TestAppContext, window: WindowHandle<Root>, body: &'static str) -> bool {
    with_window(cx, window, |window, _| {
        window
            .try_find(body)
            .is_some_and(|element| element.focused() == Some(true))
    })
}

fn typed(id: &'static str) -> Vec<String> {
    TYPED.with(|typed| {
        typed
            .borrow()
            .iter()
            .filter(|(view, _)| *view == id)
            .map(|(_, key)| key.clone())
            .collect()
    })
}

fn made(id: &'static str) -> usize {
    MADE.with(|made| made.borrow().iter().filter(|view| **view == id).count())
}

fn select_rail(cx: &mut TestAppContext, shell: &TabsShell, entry: RailEntry) {
    let entity = shell.shell.clone();
    with_window(cx, shell.window, |window, cx| {
        entity.update(cx, |shell, cx| shell.select_rail_entry(entry, window, cx));
    });
    frame(cx, shell.window);
}

fn select_changes(cx: &mut TestAppContext, shell: &TabsShell) {
    let entity = shell.shell.clone();
    with_window(cx, shell.window, |window, cx| {
        entity.update(cx, |shell, cx| shell.select_changes(window, cx));
    });
    frame(cx, shell.window);
}

/// What the window shows under the view: the center's groups, the rail entry on screen, and
/// whether Changes is open in the bottom pane.
fn under(cx: &mut TestAppContext, shell: &TabsShell) -> (String, Option<RailEntry>, bool) {
    let area = shell.area(cx);
    let groups = cx.update(|cx| describe(&area, cx));
    let rail = shell.shell.read_with(cx, |shell, cx| shell.rail_active(cx));
    let changes = shell.shell.read_with(cx, |shell, _| shell.changes_shown());
    (groups, rail, changes)
}

#[gpui_kit::test]
fn the_button_opens_it_over_the_center_and_the_rail(cx: &mut TestAppContext) {
    let [mercury, venus, _] = planets();
    let shell = open_views(cx, &[&mercury, &venus], &[&mercury]);
    assert!(drawn(cx, shell.window, CENTER_PANEL_ID));
    assert!(drawn(cx, shell.window, RAIL_ID));
    assert_eq!(open_view(cx, &shell), None);

    click(cx, shell.window, button(ONE));
    assert_eq!(open_view(cx, &shell), Some(ONE));
    assert!(drawn(cx, shell.window, ONE_BODY), "the view is drawn");
    assert!(
        !drawn(cx, shell.window, CENTER_PANEL_ID),
        "the tabs are not"
    );
    assert!(!drawn(cx, shell.window, RAIL_ID), "nor the rail");
    let left = bounds(cx, shell.window, LEFT_PANE_ID);
    let body = bounds(cx, shell.window, ONE_BODY);
    let width = with_window(cx, shell.window, |window, _| window.viewport_size().width);
    assert!(
        (body.left() - left.right()).abs() < gpui_kit::px(1.),
        "it starts at the left pane's edge: {body:?} after {left:?}"
    );
    assert!(
        (body.right() - width).abs() < gpui_kit::px(1.),
        "it reaches the window's right edge: {body:?} of {width:?}"
    );
    assert!(
        drawn(cx, shell.window, LEFT_PANE_CONTENT_ID),
        "the agents stay"
    );
}

#[gpui_kit::test]
fn a_view_opens_on_its_cards_and_a_feature_can_show_its_page(cx: &mut TestAppContext) {
    let [mercury, _, _] = planets();
    let shell = open_views(cx, &[&mercury], &[&mercury]);
    let chrome = chrome(cx, &shell);
    let at = |cx: &mut TestAppContext| {
        chrome.read_with(cx, |chrome, _| (chrome.full_view(), chrome.full_view_at()))
    };
    assert_eq!(at(cx), (None, FullViewAt::Cards), "none open is on cards");

    chrome.update(cx, |chrome, cx| chrome.show_full_view(ONE, cx));
    assert_eq!(
        at(cx),
        (Some(ONE), FullViewAt::Cards),
        "it opens on its cards"
    );

    chrome.update(cx, |chrome, cx| chrome.show_full_view_page(ONE, cx));
    assert_eq!(
        at(cx),
        (Some(ONE), FullViewAt::Page),
        "a feature shows its page"
    );

    chrome.update(cx, |chrome, cx| chrome.show_full_view(ONE, cx));
    assert_eq!(
        at(cx),
        (Some(ONE), FullViewAt::Page),
        "showing the view open changes nothing"
    );

    chrome.update(cx, |chrome, cx| chrome.show_full_view_cards(cx));
    assert_eq!(at(cx), (Some(ONE), FullViewAt::Cards), "back to the cards");

    chrome.update(cx, |chrome, cx| chrome.show_full_view_page(ONE, cx));
    chrome.update(cx, |chrome, cx| chrome.show_full_view(TWO, cx));
    assert_eq!(
        at(cx),
        (Some(TWO), FullViewAt::Cards),
        "another view opens on its cards"
    );

    chrome.update(cx, |chrome, cx| chrome.leave_full_view(cx));
    assert_eq!(at(cx), (None, FullViewAt::Cards), "left, none is open");
    chrome.update(cx, |chrome, cx| chrome.show_full_view_cards(cx));
    assert_eq!(
        at(cx),
        (None, FullViewAt::Cards),
        "cards with none open do nothing"
    );

    chrome.update(cx, |chrome, cx| chrome.show_full_view_page(TWO, cx));
    assert_eq!(
        at(cx),
        (Some(TWO), FullViewAt::Page),
        "a feature's page opens its view"
    );
}

#[gpui_kit::test]
fn closing_it_puts_everything_back(cx: &mut TestAppContext) {
    let [mercury, venus, _] = planets();
    let shell = open_views(cx, &[&mercury, &venus], &[&mercury, &venus]);
    shell.split(cx, &venus, 0, Placement::Right);
    select_rail(cx, &shell, RailEntry::Intents);
    select_changes(cx, &shell);
    let before = under(cx, &shell);
    assert_eq!(before.1, Some(RailEntry::Intents));
    assert!(before.2, "Changes is open");
    assert!(before.0.starts_with("H("), "a split: {}", before.0);

    click(cx, shell.window, button(ONE));
    assert_eq!(open_view(cx, &shell), Some(ONE));
    click(cx, shell.window, button(ONE));
    assert_eq!(open_view(cx, &shell), None, "its button again closes it");
    assert_eq!(under(cx, &shell), before, "everything is as it was");
    assert!(drawn(cx, shell.window, CENTER_PANEL_ID));
    assert!(drawn(cx, shell.window, RAIL_ID));
    let changes = shell.shell.clone().read_with(cx, |shell, _| {
        shell.registry().bottom_view_of(CHANGES_PANE).is_some()
    });
    assert!(changes);
}

#[gpui_kit::test]
fn hiding_is_never_saved_as_the_layout(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch home: {e}"));
    let store = LayoutStore::new(home.path());
    let [mercury, _, _] = planets();
    let options = ShellOptions {
        layout: Some(store.clone()),
        ..Default::default()
    };
    let shell = open_views_with(cx, options, &[&mercury], &[&mercury]);
    select_changes(cx, &shell);
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(5));
    frame(cx, shell.window);
    let saved = |store: &LayoutStore| {
        let state = store
            .load()
            .unwrap_or_else(|| panic!("the layout was saved"));
        let right = saved_dock(&state, gpui_kit::component::dock::DockPlacement::Right)
            .map(|dock| dock.open);
        let bottom = saved_bottom_pane(&state).map(|bottom| bottom.open);
        (right, bottom)
    };
    let before = saved(&store);
    assert_eq!(before.1, Some(true), "the bottom pane is saved open");

    click(cx, shell.window, button(ONE));
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(5));
    frame(cx, shell.window);
    assert_eq!(saved(&store), before, "opening saved nothing of it");
    click(cx, shell.window, button(ONE));
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(5));
    frame(cx, shell.window);
    assert_eq!(saved(&store), before, "nor did closing");
}

#[gpui_kit::test]
fn it_has_an_icon_in_the_compact_strip(cx: &mut TestAppContext) {
    let [mercury, _, _] = planets();
    let shell = open_views(cx, &[&mercury], &[]);
    let expanded = texts(cx, shell.window, button(ONE));
    assert!(
        expanded.iter().any(|text| text == ONE_NAME),
        "expanded, the name is drawn: {expanded:?}"
    );
    chrome(cx, &shell).update(cx, |chrome, cx| {
        chrome.set_left_pane_mode(LeftPaneMode::Compact, cx)
    });
    frame(cx, shell.window);
    assert!(
        drawn(cx, shell.window, button(ONE)),
        "its button is in the strip"
    );
    assert!(
        texts(cx, shell.window, button(ONE)).is_empty(),
        "an icon alone"
    );
    assert_eq!(
        tooltip(cx, shell.window, button(ONE)).as_deref(),
        Some(ONE_NAME)
    );
    assert_eq!(
        name(cx, shell.window, button(ONE)).as_deref(),
        Some(ONE_NAME)
    );
    let strip = bounds(cx, shell.window, LEFT_PANE_ID);
    let it = bounds(cx, shell.window, button(ONE));
    assert!(
        it.right() <= strip.right() + gpui_kit::px(0.5),
        "{it:?} in {strip:?}"
    );
    click(cx, shell.window, button(ONE));
    assert_eq!(open_view(cx, &shell), Some(ONE), "and it opens the view");
}

/// A link failure source answering `failure`, counting its reads.
fn failing(failure: LinkFailure, reads: &Rc<Cell<usize>>) -> ShellOptions {
    let reads = reads.clone();
    let mut model = ShellModel::new();
    model.apply(Action::ConnectionChanged(Connection::Reconnecting));
    ShellOptions {
        model,
        link_failure: Some(Rc::new(move || {
            reads.set(reads.get() + 1);
            Some(failure.clone())
        })),
        features: Some(with_two()),
        ..Default::default()
    }
}

#[gpui_kit::test]
fn the_connection_banner_is_drawn_over_it(cx: &mut TestAppContext) {
    let reads = Rc::new(Cell::new(0));
    let failure = LinkFailure::Other {
        message: "the daemon did not answer".into(),
        kind: LinkErrorKind::Unreachable,
    };
    let (window, _) = open_shell_options(cx, failing(failure, &reads), (1200., 800.));
    frame(cx, window);
    assert!(drawn(cx, window, BANNER_ID), "a banner over the center");
    click(cx, window, button(ONE));
    assert!(drawn(cx, window, ONE_BODY));
    assert!(
        drawn(cx, window, BANNER_ID),
        "the banner stays over the view"
    );
    let banner = bounds(cx, window, BANNER_ID);
    let body = bounds(cx, window, ONE_BODY);
    assert!(
        banner.bottom() <= body.top() + gpui_kit::px(0.5),
        "{banner:?} over {body:?}"
    );
}

#[gpui_kit::test]
fn the_banner_s_buttons_work_over_it(cx: &mut TestAppContext) {
    let reads = Rc::new(Cell::new(0));
    let asked = LinkFailure::RestartAsked {
        running_agents: 2,
        busy: Some(0),
        order: helmsmith_client::BuildOrder::Older,
    };
    let (window, _) = open_shell_options(cx, failing(asked, &reads), (1200., 800.));
    frame(cx, window);
    click(cx, window, button(ONE));
    assert!(drawn(cx, window, BANNER_RESTART_ID));
    assert!(drawn(cx, window, BANNER_NOT_NOW_ID));
    click(cx, window, BANNER_NOT_NOW_ID);
    assert!(
        !drawn(cx, window, BANNER_NOT_NOW_ID),
        "Not now leaves Restart alone"
    );
    assert!(drawn(cx, window, BANNER_RESTART_ID));
    click(cx, window, BANNER_RESTART_ID);
    assert!(
        drawn(cx, window, BANNER_NOT_NOW_ID),
        "Restart asks again: the question is back with Not now"
    );
    assert!(drawn(cx, window, ONE_BODY), "the view stays open");

    let failed = LinkFailure::Stopped {
        message: "The daemon could not be stopped.".into(),
        kind: LinkErrorKind::RestartFailed,
    };
    let retries = Rc::new(Cell::new(0));
    let (window, _) = open_shell_options(cx, failing(failed, &retries), (1200., 800.));
    frame(cx, window);
    click(cx, window, button(ONE));
    assert!(drawn(cx, window, BANNER_RETRY_ID));
    let before = retries.get();
    click(cx, window, BANNER_RETRY_ID);
    assert_eq!(
        retries.get(),
        before + 1,
        "Retry read the link's failure again"
    );
}

#[gpui_kit::test]
fn with_none_registered_the_window_is_as_before(cx: &mut TestAppContext) {
    let none = Features {
        full_views: |_, _| {},
        ..FEATURES
    };
    let [mercury, _, _] = planets();
    let options = ShellOptions {
        features: Some(none),
        ..Default::default()
    };
    let shell = open_tabs_shell_with(cx, options, (1200., 800.), &[&mercury], &[&mercury]);
    frame(cx, shell.window);
    assert!(!drawn(cx, shell.window, "full-views"), "no row of buttons");
    let left = bounds(cx, shell.window, LEFT_PANE_ID);
    let agents = bounds(cx, shell.window, LEFT_PANE_CONTENT_ID);
    assert!(
        (agents.top() - left.top()).abs() < gpui_kit::px(0.5),
        "the agents start at the pane's top: {agents:?} in {left:?}"
    );
}

#[gpui_kit::test]
fn two_views_have_two_buttons_in_registration_order(cx: &mut TestAppContext) {
    let shell = open_views(cx, &[], &[]);
    let one = bounds(cx, shell.window, button(ONE));
    let two = bounds(cx, shell.window, button(TWO));
    assert!(
        one.bottom() <= two.top() + gpui_kit::px(0.5),
        "{one:?} above {two:?}"
    );
    let agents = bounds(cx, shell.window, LEFT_PANE_CONTENT_ID);
    assert!(
        two.bottom() <= agents.top() + gpui_kit::px(0.5),
        "over the agents"
    );
    assert_eq!(
        name(cx, shell.window, button(TWO)).as_deref(),
        Some(TWO_NAME)
    );
}

#[gpui_kit::test]
fn a_second_view_s_button_shows_it_in_place_of_the_first(cx: &mut TestAppContext) {
    let shell = open_views(cx, &[], &[]);
    click(cx, shell.window, button(ONE));
    click(cx, shell.window, button(TWO));
    assert_eq!(open_view(cx, &shell), Some(TWO));
    assert!(drawn(cx, shell.window, TWO_BODY));
    assert!(!drawn(cx, shell.window, ONE_BODY), "the first is hidden");
    click(cx, shell.window, button(ONE));
    assert_eq!(open_view(cx, &shell), Some(ONE));
    assert!(drawn(cx, shell.window, ONE_BODY));
    assert_eq!(
        (made(ONE), made(TWO)),
        (1, 1),
        "each was made once, then kept"
    );
}

#[gpui_kit::test]
fn a_mark_with_a_count_shows_the_pill_and_says_its_words(cx: &mut TestAppContext) {
    MARK.with(|mark| mark.set(Some(3)));
    let shell = open_views(cx, &[], &[]);
    assert_eq!(texts(cx, shell.window, mark(ONE)), ["3"]);
    assert_eq!(
        name(cx, shell.window, button(ONE)).as_deref(),
        Some("Lists, 3 things need you")
    );
    MARK.with(|mark| mark.set(Some(120)));
    frame(cx, shell.window);
    assert_eq!(texts(cx, shell.window, mark(ONE)), ["99+"]);
    chrome(cx, &shell).update(cx, |chrome, cx| {
        chrome.set_left_pane_mode(LeftPaneMode::Compact, cx)
    });
    frame(cx, shell.window);
    assert_eq!(
        tooltip(cx, shell.window, button(ONE)).as_deref(),
        Some("Lists, 120 things need you"),
        "the compact strip's tooltip says it too"
    );
    MARK.with(|mark| mark.set(Some(0)));
    frame(cx, shell.window);
    assert!(drawn(cx, shell.window, mark(ONE)), "with no count, a dot");
    assert!(
        texts(cx, shell.window, mark(ONE)).is_empty(),
        "never a pill of 0"
    );
}

#[gpui_kit::test]
fn no_mark_draws_nothing(cx: &mut TestAppContext) {
    MARK.with(|mark| mark.set(None));
    let shell = open_views(cx, &[], &[]);
    assert!(!drawn(cx, shell.window, mark(ONE)));
    assert!(
        !drawn(cx, shell.window, mark(TWO)),
        "a view with no mark source"
    );
    assert_eq!(
        name(cx, shell.window, button(ONE)).as_deref(),
        Some(ONE_NAME)
    );
}

#[gpui_kit::test]
fn an_agent_s_row_closes_it_and_shows_the_agent(cx: &mut TestAppContext) {
    let [mercury, venus, _] = planets();
    let shell = open_views(cx, &[&mercury, &venus], &[&mercury]);
    click(cx, shell.window, button(ONE));
    click(cx, shell.window, agent_row_id(venus.id));
    assert_eq!(open_view(cx, &shell), None);
    assert_eq!(shell.active(cx), Some(venus.id));
    assert!(drawn(cx, shell.window, CENTER_PANEL_ID));
}

#[gpui_kit::test]
fn the_active_agent_s_row_closes_it(cx: &mut TestAppContext) {
    let [mercury, venus, _] = planets();
    let shell = open_views(cx, &[&mercury, &venus], &[&mercury]);
    click(cx, shell.window, button(ONE));
    click(cx, shell.window, agent_row_id(mercury.id));
    assert_eq!(open_view(cx, &shell), None);
    assert_eq!(shell.active(cx), Some(mercury.id));
}

#[gpui_kit::test]
fn selecting_a_row_with_space_leaves_it_open(cx: &mut TestAppContext) {
    let [mercury, venus, _] = planets();
    let shell = open_views(cx, &[&mercury, &venus], &[&mercury]);
    click(cx, shell.window, button(ONE));
    let pane = shell
        .shell
        .clone()
        .read_with(cx, |shell, _| common::panes::agents_pane(shell));
    with_window(cx, shell.window, |window, cx| {
        let focus = pane.read(cx).focus_handle(cx);
        focus.focus(window, cx);
    });
    let before = shell
        .state
        .read_with(cx, |state, _| state.model().selected());
    assert_eq!(before, Some(mercury.id));
    let held = with_window(cx, shell.window, |window, cx| {
        pane.read(cx).focus_handle(cx).is_focused(window)
    });
    assert!(held, "the agents pane has the keyboard");
    press(cx, shell.window, "down");
    press(cx, shell.window, "space");
    assert_eq!(
        open_view(cx, &shell),
        Some(ONE),
        "the arrows and Space only select"
    );
    let selected = shell
        .state
        .read_with(cx, |state, _| state.model().selected());
    assert_eq!(selected, Some(venus.id));
}

/// Agent commands whose create never answers.
#[derive(Default)]
struct HeldCreates {
    creates: RefCell<Vec<RepoId>>,
}

impl AgentCommands for HeldCreates {
    fn create_agent(
        &self,
        repo_id: RepoId,
        _: Option<Isolation>,
        _: Option<SandboxChoice>,
        _: Option<AgentProgram>,
    ) -> LocalBoxFuture<'static, Result<Agent, LinkError>> {
        self.creates.borrow_mut().push(repo_id);
        futures::future::pending().boxed_local()
    }

    fn close_agent(&self, _: AgentId) -> LocalBoxFuture<'static, Result<(), LinkError>> {
        futures::future::pending().boxed_local()
    }

    fn close_agent_discarding(&self, _: AgentId) -> LocalBoxFuture<'static, Result<(), LinkError>> {
        futures::future::pending().boxed_local()
    }

    fn deliver_agent(
        &self,
        _: AgentId,
    ) -> LocalBoxFuture<'static, Result<helmsmith_protocol::agent::DeliverAnswer, LinkError>> {
        futures::future::pending().boxed_local()
    }

    fn add_repo(
        &self,
        _: &std::path::Path,
        _: AddSourceControl,
    ) -> LocalBoxFuture<'static, Result<Repo, LinkError>> {
        futures::future::pending().boxed_local()
    }

    fn set_source_control(
        &self,
        _: RepoId,
        _: bool,
    ) -> LocalBoxFuture<'static, Result<Repo, LinkError>> {
        futures::future::pending().boxed_local()
    }
}

#[gpui_kit::test]
fn new_agent_closes_it(cx: &mut TestAppContext) {
    let repo = Repo {
        id: RepoId::new(),
        path: "/src/shop-api".into(),
        source_control: Some(SourceControl::Git {
            default_branch: "main".into(),
        }),
        created_at: agent("x").created_at,
    };
    let mut model = ShellModel::new();
    model.apply(Action::Snapshot {
        agents: vec![],
        repos: vec![repo.clone()],
        latest_seq: 1,
    });
    model.apply(Action::ConnectionChanged(Connection::Connected));
    let commands = Rc::new(HeldCreates::default());
    let options = ShellOptions {
        model,
        commands: Some(commands.clone()),
        features: Some(with_two()),
        connection_info: Some(common::ui::fake_connection()),
        ..Default::default()
    };
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
    frame(cx, window);
    click(cx, window, button(ONE));
    click(cx, window, NEW_AGENT_ID);
    assert_eq!(*commands.creates.borrow(), [repo.id], "a create started");
    let chrome = shell.read_with(cx, |shell, _| shell.services().chrome.clone());
    assert_eq!(
        chrome.read_with(cx, |chrome, _| chrome.full_view()),
        None,
        "at the click, before the agent arrives"
    );
}

#[gpui_kit::test]
fn ctrl_tab_closes_it_and_shows_the_next_tab(cx: &mut TestAppContext) {
    let [mercury, venus, _] = planets();
    let shell = open_views(cx, &[&mercury, &venus], &[&mercury, &venus]);
    shell.dispatch(cx, Action::OpenTab(mercury.id));
    click(cx, shell.window, button(ONE));
    press(cx, shell.window, "ctrl-tab");
    assert_eq!(open_view(cx, &shell), None);
    assert_eq!(
        shell.active(cx),
        Some(venus.id),
        "the tab after the active one"
    );

    let none = open_views(cx, &[&mercury], &[]);
    click(cx, none.window, button(ONE));
    press(cx, none.window, "ctrl-tab");
    assert_eq!(
        open_view(cx, &none),
        Some(ONE),
        "with no tab, it does nothing"
    );
}

#[gpui_kit::test]
fn a_rail_key_closes_it_and_shows_the_entry(cx: &mut TestAppContext) {
    let [mercury, _, _] = planets();
    let shell = open_views(cx, &[&mercury], &[&mercury]);
    select_rail(cx, &shell, RailEntry::Settings);
    click(cx, shell.window, button(ONE));
    press(cx, shell.window, "cmd-alt-i");
    assert_eq!(open_view(cx, &shell), None);
    let rail = shell
        .shell
        .clone()
        .read_with(cx, |shell, cx| shell.rail_active(cx));
    assert_eq!(rail, Some(RailEntry::Intents));
}

#[gpui_kit::test]
fn a_rail_key_of_the_entry_open_under_it_shows_it(cx: &mut TestAppContext) {
    let [mercury, _, _] = planets();
    let shell = open_views(cx, &[&mercury], &[&mercury]);
    select_rail(cx, &shell, RailEntry::Intents);
    click(cx, shell.window, button(ONE));
    press(cx, shell.window, "cmd-alt-i");
    assert_eq!(open_view(cx, &shell), None);
    let entity = shell.shell.clone();
    let rail = entity.read_with(cx, |shell, cx| shell.rail_active(cx));
    assert_eq!(rail, Some(RailEntry::Intents), "shown, never closed");
    let pane = entity.read_with(cx, |shell, _| common::panes::intents_pane(shell));
    let focused = with_window(cx, shell.window, |window, cx| {
        pane.read(cx).focus_handle(cx).contains_focused(window, cx)
    });
    assert!(focused, "the entry has the keyboard");

    let changes = open_views(cx, &[&mercury], &[&mercury]);
    select_changes(cx, &changes);
    click(cx, changes.window, button(ONE));
    select_changes(cx, &changes);
    assert_eq!(open_view(cx, &changes), None);
    let shown = changes
        .shell
        .clone()
        .read_with(cx, |shell, _| shell.changes_shown());
    assert!(shown, "Changes shown, never closed");
}

#[gpui_kit::test]
fn cmd_w_closes_it_and_no_tab(cx: &mut TestAppContext) {
    let [mercury, _, _] = planets();
    let shell = open_views(cx, &[&mercury], &[&mercury]);
    click(cx, shell.window, button(ONE));
    press(cx, shell.window, "cmd-w");
    assert_eq!(open_view(cx, &shell), None);
    let tabs = shell
        .state
        .read_with(cx, |state, _| state.model().tabs().to_vec());
    assert_eq!(tabs, [CenterTab::Chat(mercury.id)], "no tab closed");

    let none = open_views(cx, &[&mercury], &[]);
    click(cx, none.window, button(ONE));
    press(cx, none.window, "cmd-w");
    assert_eq!(open_view(cx, &none), None, "with no tab too");
}

/// A shell over `home`'s `app-state.json`, with the stand-in views, offline and not given its
/// agents yet.
fn over(cx: &mut TestAppContext, home: &std::path::Path) -> TabsShell {
    let options = ShellOptions {
        app_state: Some(AppStateStore::new(home)),
        connection_info: Some(common::ui::fake_connection()),
        features: Some(with_two()),
        ..Default::default()
    };
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    frame(cx, window);
    TabsShell {
        window,
        shell,
        state,
    }
}

/// Gives `shell` its agents and the connection.
fn give(cx: &mut TestAppContext, shell: &TabsShell, agents: &[&Agent]) {
    let agents = agents.iter().map(|agent| (*agent).clone()).collect();
    shell.dispatch(
        cx,
        Action::Snapshot {
            agents,
            repos: Vec::new(),
            latest_seq: 1,
        },
    );
    shell.dispatch(cx, Action::ConnectionChanged(Connection::Connected));
}

/// Shuts `shell` down and closes its window, as the app's quit does.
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
fn tabs_that_come_back_leave_it_open(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch home: {e}"));
    let [mercury, venus, _] = planets();
    let first = over(cx, home.path());
    give(cx, &first, &[&mercury, &venus]);
    first.dispatch(cx, Action::OpenTab(mercury.id));
    first.dispatch(cx, Action::OpenTab(venus.id));
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(5));
    cx.run_until_parked();
    close(cx, first);

    let again = over(cx, home.path());
    click(cx, again.window, button(ONE));
    give(cx, &again, &[&mercury, &venus]);
    assert_eq!(
        again.text(cx),
        "[Mercury,Venus*]",
        "the saved tabs came back"
    );
    assert_eq!(open_view(cx, &again), Some(ONE));
    assert!(drawn(cx, again.window, ONE_BODY));
}

#[gpui_kit::test]
fn an_agent_that_goes_leaves_it_open(cx: &mut TestAppContext) {
    let [mercury, venus, _] = planets();
    let shell = open_views(cx, &[&mercury, &venus], &[&mercury, &venus]);
    click(cx, shell.window, button(ONE));
    let event = EventKind::AgentClosed { agent_id: venus.id };
    common::bar::agent_event(cx, &shell.state, event, 2);
    frame(cx, shell.window);
    assert_eq!(open_view(cx, &shell), Some(ONE));
    assert!(drawn(cx, shell.window, ONE_BODY));
}

#[gpui_kit::test]
fn an_open_tab_sent_by_nobody_leaves_it_open(cx: &mut TestAppContext) {
    let [mercury, venus, _] = planets();
    let shell = open_views(cx, &[&mercury, &venus], &[&mercury]);
    click(cx, shell.window, button(ONE));
    shell.dispatch(cx, Action::OpenTab(venus.id));
    frame(cx, shell.window);
    assert_eq!(open_view(cx, &shell), Some(ONE));
    assert_eq!(shell.active(cx), Some(venus.id), "its tab opens underneath");
}

#[gpui_kit::test]
fn its_keys_work_right_after_the_button(cx: &mut TestAppContext) {
    let shell = open_views(cx, &[], &[]);
    click(cx, shell.window, button(ONE));
    assert!(
        view_has_focus(cx, shell.window, ONE_BODY),
        "the view has the keyboard"
    );
    press(cx, shell.window, "x");
    assert_eq!(typed(ONE), ["x"]);
}

#[gpui_kit::test]
fn leaving_gives_the_keyboard_back_to_the_composer(cx: &mut TestAppContext) {
    let [mercury, _, _] = planets();
    let shell = open_views(cx, &[&mercury], &[&mercury]);
    let panel = shell.panel(cx, &mercury);
    let composer = with_window(cx, shell.window, |_, cx| {
        let chat =
            common::panes::chat(shell.shell.read(cx).center_panel().read(cx), mercury.id, cx);
        chat.map(|chat| chat.read(cx).composer().clone())
    });
    let Some(composer) = composer else {
        panic!("Mercury's tab has a chat");
    };
    with_window(cx, shell.window, |window, cx| {
        composer.update(cx, |state, cx| state.focus(window, cx));
    });
    frame(cx, shell.window);
    let held = with_window(cx, shell.window, |window, cx| {
        panel.read(cx).focus_handle(cx).contains_focused(window, cx)
    });
    assert!(held, "the composer has the keyboard before");
    click(cx, shell.window, button(ONE));
    assert!(view_has_focus(cx, shell.window, ONE_BODY));
    click(cx, shell.window, button(ONE));
    let back = with_window(cx, shell.window, |window, cx| {
        panel.read(cx).focus_handle(cx).contains_focused(window, cx)
    });
    assert!(back, "the composer has the keyboard again");

    click(cx, shell.window, button(ONE));
    press(cx, shell.window, "cmd-w");
    let back = with_window(cx, shell.window, |window, cx| {
        panel.read(cx).focus_handle(cx).contains_focused(window, cx)
    });
    assert!(back, "after ⌘W too");
}

/// Studio, with Laptop on this computer and build box.
fn studio_list() -> (serde_json::Value, WorkspaceId, RuntimeId) {
    const STUDIO: &str = "7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11";
    const BUILD_BOX: &str = "0d3f8a52-9a4e-4f1b-8c2d-5e6f7a8b9c0e";
    let list = json!({"version": 1, "last_opened": STUDIO, "workspaces": [
        {"id": STUDIO, "name": "Studio", "runtime": {"kind": "local", "name": "Laptop"},
            "more_runtimes": [{"id": BUILD_BOX, "kind": "ssh", "name": "build box",
                "destination": "dev@build.example", "port": null,
                "home": "~/.helmsmith/runtime", "data_path": "auto", "https_port": 7443,
                "https_listen": "0.0.0.0", "https_address": null}]},
    ]});
    let studio = WorkspaceId::parse(STUDIO).unwrap_or_else(|| panic!("a Workspace id"));
    let build_box = RuntimeId::parse(BUILD_BOX).unwrap_or_else(|| panic!("a runtime id"));
    (list, studio, build_box)
}

/// The root on `home`, its list `list`, with offline shells and the stand-in views, in a
/// 1200x800 window, drawn.
fn open_root(
    cx: &mut TestAppContext,
    home: &std::path::Path,
    list: &serde_json::Value,
) -> (WindowHandle<Root>, Entity<AppRoot>) {
    if !list.is_null() {
        std::fs::write(home.join(WORKSPACES_FILE), list.to_string())
            .unwrap_or_else(|e| panic!("write the list: {e}"));
    }
    let (options, _) = offline_options_at(home, |_| vec![]);
    let mut options = options;
    let shells: ShellFactory =
        Box::new(move |workspace, runtime, folder| options(workspace, runtime, folder).into());
    let root_options = AppRootOptions {
        app_home: home.to_owned(),
        tab_host: None,
        shells,
        list_read_only: false,
        remote: no_remote(home),
    };
    let opened = cx.update(|cx| {
        gpui_kit::init(cx);
        helmsmith_desktop_app::init(cx);
        helmsmith_desktop_app::init_root(cx);
        let bounds = Bounds {
            origin: Point::default(),
            size: size(px(1200.), px(800.)),
        };
        let window_options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..Default::default()
        };
        gpui_kit::open_window(window_options, cx, |window, cx| {
            cx.new(|cx| {
                let mut root = AppRoot::new(root_options, with_two(), window, cx);
                root.lock_is(LockState::Held, cx);
                root
            })
        })
    });
    let Ok((window, root)) = opened else {
        panic!("the root's window did not open");
    };
    let Some(window) = window.downcast::<Root>() else {
        panic!("the root's window has no Kit root");
    };
    frame(cx, window);
    // Under the Workspace card the full views are the Configs list.
    click(cx, window, LEFT_MENU_CONFIGS_TOGGLE_ID);
    (window, root)
}

fn root_view(cx: &TestAppContext, root: &Entity<AppRoot>) -> Option<&'static str> {
    let shell = root.read_with(cx, |root, _| root.shell().clone());
    let chrome = shell.read_with(cx, |shell, _| shell.services().chrome.clone());
    chrome.read_with(cx, |chrome, _| chrome.full_view())
}

#[gpui_kit::test]
fn switching_the_runtime_ends_the_view(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch home: {e}"));
    let home = dir.path().to_owned();
    let (list, _, build_box) = studio_list();
    let (window, root) = open_root(cx, &home, &list);
    click(cx, window, button(ONE));
    assert_eq!(root_view(cx, &root), Some(ONE));
    let before = current_shell(cx, &root);
    cx.update_window(window.into(), |_, window, cx| {
        root.update(cx, |root, cx| root.show_runtime(&build_box, window, cx))
    })
    .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    frame(cx, window);
    assert_ne!(current_shell(cx, &root), before, "a new shell");
    assert_eq!(root_view(cx, &root), None, "it opens on its agents");
    assert!(!drawn(cx, window, ONE_BODY));
}

#[gpui_kit::test]
fn it_does_not_come_back_after_a_restart(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch home: {e}"));
    let home = dir.path().to_owned();
    let (list, _, _) = studio_list();
    let (window, root) = open_root(cx, &home, &list);
    click(cx, window, button(ONE));
    assert_eq!(root_view(cx, &root), Some(ONE));
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(5));
    frame(cx, window);

    let (window, again) = open_root(cx, &home, &serde_json::Value::Null);
    assert_eq!(root_view(cx, &again), None, "the app opens on the agents");
    assert!(!drawn(cx, window, ONE_BODY));
}

// Its page: a stand-in view that opens a feature page of its own when it is first made, as
// the flows' view does, and draws it through the app's pages. The pages are `FakePages`, the
// host a recording one.

/// The paged stand-in's id, name and body.
const PAGED: &str = "stand-in-paged";
const PAGED_NAME: &str = "Pages";
const PAGED_BODY: &str = "stand-in-paged-body";

thread_local! {
    /// What each paged stand-in's listener was told, by its page's key.
    static HEARD: RefCell<Vec<(String, helmsmith_center_host::PageNews)>> =
        const { RefCell::new(Vec::new()) };
}

/// The key of a feature page's kind.
fn page_key(kind: &helmsmith_center_host::TabKind) -> String {
    match kind {
        helmsmith_center_host::TabKind::Feature { key, .. } => key.clone(),
        _ => panic!("a feature's page"),
    }
}

/// A stand-in view holding a page, or the sentence of its refusal.
struct PagedStandIn {
    page: Result<helmsmith_center_host::TabKind, String>,
    focus: FocusHandle,
}

impl Render for PagedStandIn {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use gpui_kit::IntoElement as _;
        use helmsmith_desktop_app::app::pages::{center_page, PageView};
        let body = match &self.page {
            Ok(kind) => match center_page(kind, gpui_kit::black(), window, cx) {
                PageView::Shown(page) => page,
                PageView::Unavailable(text) => div().child(text).into_any_element(),
            },
            Err(text) => div().child(text.clone()).into_any_element(),
        };
        div()
            .id(PAGED_BODY)
            .test_support()
            .track_focus(&self.focus)
            .size_full()
            .child(body)
    }
}

/// Registers the paged stand-in: at its first opening it opens its page and listens to it.
fn paged_view(registry: &mut Registry, services: &ShellServices) {
    let tabs = services.tabs.clone();
    registry.full_view(FullView {
        id: PAGED,
        name: PAGED_NAME,
        icon: IconName::Workflow,
        mark: None,
        view: Box::new(move |_, cx| {
            MADE.with(|made| made.borrow_mut().push(PAGED));
            let page = tabs
                .update(cx, |tabs, _| {
                    tabs.open_page(helmsmith_center_host::FeaturePage::Flow)
                })
                .map_err(|e| e.to_string());
            if let Ok(kind) = &page {
                let key = page_key(kind);
                let listener: helmsmith_desktop_app::app::pages::PageListener =
                    Rc::new(move |news, _| {
                        HEARD.with(|heard| heard.borrow_mut().push((key.clone(), news)));
                    });
                helmsmith_desktop_app::app::pages::listen_to_page(kind, listener, cx);
            }
            let view = cx.new(|cx| PagedStandIn {
                page,
                focus: cx.focus_handle(),
            });
            let focus = view.read(cx).focus.clone();
            FullViewPane {
                view: view.into(),
                focus,
                cards: None,
            }
        }),
    });
}

fn with_paged() -> Features {
    Features {
        full_views: paged_view,
        ..FEATURES
    }
}

/// A shell with the paged stand-in, its pages on a recording host (on an engine, as under the
/// app's root, when one is given), and `FakePages` as the app's pages.
struct Paged {
    shell: TabsShell,
    host: Rc<RefCell<helmsmith_center_host::RecordingHost>>,
    pages: common::pages::FakePages,
}

/// What `Paged` is opened with.
#[derive(Default)]
struct PagedWith<'a> {
    connected: bool,
    agents: &'a [&'a Agent],
    /// The engine to open the shell's pages on, and its host; else a host of its own.
    engine: Option<(
        helmsmith_desktop_app::app::engine::Engine,
        Rc<RefCell<helmsmith_center_host::RecordingHost>>,
    )>,
    pages: Option<common::pages::FakePages>,
}

impl Paged {
    fn open(cx: &mut TestAppContext, with: PagedWith<'_>) -> Paged {
        use helmsmith_desktop_app::app::shell::TabHostFactory;
        let pages = with
            .pages
            .unwrap_or_else(|| common::pages::FakePages::installed(cx));
        let engine = with.engine.as_ref().map(|(engine, _)| engine.clone());
        let (tab_host, host): (TabHostFactory, _) = match with.engine {
            Some((engine, host)) => (
                Box::new(move |_| {
                    Box::new(engine.shell_host()) as Box<dyn helmsmith_center_host::CenterTabHost>
                }),
                host,
            ),
            None => {
                let shared = helmsmith_desktop_app::app::tabs::SharedHost::new(
                    helmsmith_center_host::RecordingHost::default(),
                );
                let host = shared.handle();
                (
                    Box::new(move |_| {
                        Box::new(shared) as Box<dyn helmsmith_center_host::CenterTabHost>
                    }),
                    host,
                )
            }
        };
        let options = ShellOptions {
            connection_info: with.connected.then(common::ui::fake_connection),
            agent_tool_commands: Some(Rc::new(common::agent_tools::FakeAgentTools::default())),
            tab_host: Some(tab_host),
            engine,
            features: Some(with_paged()),
            ..Default::default()
        };
        let (window, shell) = open_shell_options(cx, options, (1200., 800.));
        let state = shell.read_with(cx, |shell, _| shell.state().clone());
        let shell = TabsShell {
            window,
            shell,
            state,
        };
        if with.connected {
            shell.dispatch(
                cx,
                Action::Snapshot {
                    agents: with.agents.iter().map(|agent| (*agent).clone()).collect(),
                    repos: Vec::new(),
                    latest_seq: 1,
                },
            );
            shell.dispatch(cx, Action::ConnectionChanged(Connection::Connected));
        }
        frame(cx, window);
        Paged { shell, host, pages }
    }

    /// The pages drawn in a new frame.
    fn drawn_pages(&self, cx: &mut TestAppContext) -> Vec<helmsmith_center_host::TabKind> {
        self.pages.take_asked();
        frame(cx, self.shell.window);
        self.pages.take_asked()
    }

    fn calls(&self) -> Vec<helmsmith_center_host::HostCall> {
        self.host.borrow().calls().to_vec()
    }

    /// The feature pages opened on the host: (the host's id, the kind, the boot).
    fn opened(
        &self,
    ) -> Vec<(
        helmsmith_center_host::TabId,
        helmsmith_center_host::TabKind,
        helmsmith_center_host::PageBoot,
    )> {
        self.calls()
            .into_iter()
            .filter_map(|call| match call {
                helmsmith_center_host::HostCall::Open { spec, boot }
                    if matches!(spec.kind, helmsmith_center_host::TabKind::Feature { .. }) =>
                {
                    Some((spec.id, spec.kind, boot))
                }
                _ => None,
            })
            .collect()
    }

    /// The one feature page opened.
    fn page(&self) -> (helmsmith_center_host::TabId, helmsmith_center_host::TabKind) {
        match self.opened().as_slice() {
            [(id, kind, _)] => (*id, kind.clone()),
            other => panic!("one page opened, not {}", other.len()),
        }
    }

    fn closed(&self, id: helmsmith_center_host::TabId) -> bool {
        self.calls()
            .iter()
            .any(|call| *call == helmsmith_center_host::HostCall::Close(id))
    }
}

#[gpui_kit::test]
fn pages_under_it_are_hidden_and_come_back(cx: &mut TestAppContext) {
    let [mercury, _, _] = planets();
    let paged = Paged::open(
        cx,
        PagedWith {
            connected: true,
            agents: &[&mercury],
            ..Default::default()
        },
    );
    paged.shell.dispatch(
        cx,
        Action::OpenDocument {
            agent: mercury.id,
            document: common::documents::file("src/login.rs"),
        },
    );
    let is_document = |kind: &helmsmith_center_host::TabKind| {
        matches!(kind, helmsmith_center_host::TabKind::Document { .. })
    };
    assert!(
        paged.drawn_pages(cx).iter().any(is_document),
        "the document's page is drawn"
    );

    click(cx, paged.shell.window, button(PAGED));
    let (_, page) = paged.page();
    let asked = paged.drawn_pages(cx);
    assert!(
        !asked.iter().any(is_document),
        "the document's page is not drawn under the view: {asked:?}"
    );
    assert!(asked.contains(&page), "the view's own page is");
    assert!(drawn(
        cx,
        paged.shell.window,
        common::pages::page_box(&page)
    ));

    click(cx, paged.shell.window, button(PAGED));
    let asked = paged.drawn_pages(cx);
    assert!(asked.iter().any(is_document), "the document's page is back");
    assert!(!asked.contains(&page), "the view's page is not drawn");
}

#[gpui_kit::test]
fn its_page_is_kept_while_it_is_closed(cx: &mut TestAppContext) {
    let paged = Paged::open(cx, PagedWith::default());
    click(cx, paged.shell.window, button(PAGED));
    let (id, page) = paged.page();
    click(cx, paged.shell.window, button(PAGED));
    assert!(!paged.closed(id), "leaving closes no page");
    assert!(!paged.drawn_pages(cx).contains(&page), "nor draws it");

    click(cx, paged.shell.window, button(PAGED));
    assert_eq!(
        paged.page(),
        (id, page.clone()),
        "the same page, opened once"
    );
    assert!(paged.drawn_pages(cx).contains(&page));
    assert_eq!(made(PAGED), 1, "the view is made once");
}

#[gpui_kit::test]
fn its_page_opens_with_no_agent_and_no_connection(cx: &mut TestAppContext) {
    let paged = Paged::open(cx, PagedWith::default());
    click(cx, paged.shell.window, button(PAGED));
    let opened = paged.opened();
    let [(_, kind, boot)] = opened.as_slice() else {
        panic!("one page opened, not {}", opened.len());
    };
    assert!(matches!(
        kind,
        helmsmith_center_host::TabKind::Feature {
            page: helmsmith_center_host::FeaturePage::Flow,
            ..
        }
    ));
    assert_eq!(boot.page_url(), "helmsmith://app/flow.html");
    assert_eq!(boot.daemon_port(), None, "no port");
    assert!(boot.token().is_none(), "no token");
    assert!(paged.pages.listened(kind), "its listener was given");
    assert!(drawn(cx, paged.shell.window, common::pages::page_box(kind)));
}

#[gpui_kit::test]
fn a_theme_change_reaches_its_page_with_no_agent_tab(cx: &mut TestAppContext) {
    let paged = Paged::open(cx, PagedWith::default());
    click(cx, paged.shell.window, button(PAGED));
    let before = paged.calls().len();
    paged.shell.state.update(cx, |state, cx| {
        let settings = helmsmith_theme::state::AppearanceSettings {
            theme: helmsmith_theme::state::ThemeChoice::Id("smith-light".into()),
            ..state.appearance_settings().clone()
        };
        state.set_appearance(settings, cx);
    });
    frame(cx, paged.shell.window);
    let pushed = paged.calls()[before..]
        .iter()
        .filter(|call| matches!(call, helmsmith_center_host::HostCall::PushTheme(state) if state.theme == "smith-light"))
        .count();
    assert_eq!(pushed, 1, "one push reaches the page");
}

#[gpui_kit::test]
fn a_shell_that_goes_closes_its_page(cx: &mut TestAppContext) {
    let shared = helmsmith_desktop_app::app::tabs::SharedHost::new(
        helmsmith_center_host::RecordingHost::default(),
    );
    let handle = shared.handle();
    let engine = helmsmith_desktop_app::app::engine::Engine::new(Box::new(shared));
    let paged = Paged::open(
        cx,
        PagedWith {
            engine: Some((engine.clone(), handle)),
            ..Default::default()
        },
    );
    click(cx, paged.shell.window, button(PAGED));
    let (id, _) = paged.page();
    assert!(!paged.closed(id));
    let shell = paged.shell.shell.clone();
    shell.update(cx, |shell, cx| shell.shut_down(None, cx));
    assert!(paged.closed(id), "its page is closed with the shell's tabs");
    assert!(
        !engine.is_shut_down(),
        "the engine stays up for the next shell"
    );
}

#[gpui_kit::test]
fn two_shells_same_flow_have_two_pages(cx: &mut TestAppContext) {
    use helmsmith_center_host::{PageMessage, PageNews};
    let shared = helmsmith_desktop_app::app::tabs::SharedHost::new(
        helmsmith_center_host::RecordingHost::default(),
    );
    let handle = shared.handle();
    let engine = helmsmith_desktop_app::app::engine::Engine::new(Box::new(shared));
    let one = Paged::open(
        cx,
        PagedWith {
            engine: Some((engine.clone(), handle.clone())),
            ..Default::default()
        },
    );
    let two = Paged::open(
        cx,
        PagedWith {
            engine: Some((engine.clone(), handle)),
            pages: Some(one.pages.clone()),
            ..Default::default()
        },
    );
    click(cx, one.shell.window, button(PAGED));
    click(cx, two.shell.window, button(PAGED));
    let opened = one.opened();
    let [(first_id, first, _), (second_id, second, _)] = opened.as_slice() else {
        panic!("two pages opened, not {}", opened.len());
    };
    assert_ne!(first_id, second_id, "two pages on the engine");
    assert_ne!(page_key(first), page_key(second), "with two keys");

    HEARD.with(|heard| heard.borrow_mut().clear());
    cx.update(|cx| {
        one.pages.say(first, PageNews::Said(PageMessage::Ready), cx);
    });
    let heard = HEARD.with(|heard| heard.borrow().clone());
    assert_eq!(
        heard,
        [(page_key(first), PageNews::Said(PageMessage::Ready))],
        "the first shell's listener alone is told"
    );
}

#[gpui_kit::test]
fn switching_the_runtime_ends_the_view_and_its_page(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch home: {e}"));
    let home = dir.path().to_owned();
    let (list, _, build_box) = studio_list();
    std::fs::write(home.join(WORKSPACES_FILE), list.to_string())
        .unwrap_or_else(|e| panic!("write the list: {e}"));
    let pages = common::pages::FakePages::installed(cx);
    let (tab_host, host, _) = common::root::recording_engine();
    let (options, _) = offline_options_at(&home, |_| vec![]);
    let mut options = options;
    let shells: ShellFactory =
        Box::new(move |workspace, runtime, folder| options(workspace, runtime, folder).into());
    let root_options = AppRootOptions {
        app_home: home.clone(),
        tab_host: Some(tab_host),
        shells,
        list_read_only: false,
        remote: no_remote(&home),
    };
    let opened = cx.update(|cx| {
        gpui_kit::init(cx);
        helmsmith_desktop_app::init(cx);
        helmsmith_desktop_app::init_root(cx);
        let bounds = Bounds {
            origin: Point::default(),
            size: size(px(1200.), px(800.)),
        };
        let window_options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..Default::default()
        };
        gpui_kit::open_window(window_options, cx, |window, cx| {
            cx.new(|cx| {
                let mut root = AppRoot::new(root_options, with_paged(), window, cx);
                root.lock_is(LockState::Held, cx);
                root
            })
        })
    });
    let Ok((window, root)) = opened else {
        panic!("the root's window did not open");
    };
    let Some(window) = window.downcast::<Root>() else {
        panic!("the root's window has no Kit root");
    };
    frame(cx, window);
    click(cx, window, LEFT_MENU_CONFIGS_TOGGLE_ID);
    click(cx, window, button(PAGED));
    assert_eq!(root_view(cx, &root), Some(PAGED));
    let opened: Vec<_> = host
        .borrow()
        .calls()
        .iter()
        .filter_map(|call| match call {
            helmsmith_center_host::HostCall::Open { spec, .. }
                if matches!(spec.kind, helmsmith_center_host::TabKind::Feature { .. }) =>
            {
                Some((spec.id, spec.kind.clone()))
            }
            _ => None,
        })
        .collect();
    let [(id, kind)] = opened.as_slice() else {
        panic!("one page opened, not {}", opened.len());
    };
    assert!(pages.take_asked().contains(kind));

    cx.update_window(window.into(), |_, window, cx| {
        root.update(cx, |root, cx| root.show_runtime(&build_box, window, cx))
    })
    .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    frame(cx, window);
    assert_eq!(root_view(cx, &root), None, "it opens on its agents");
    let closed = host
        .borrow()
        .calls()
        .iter()
        .any(|call| *call == helmsmith_center_host::HostCall::Close(*id));
    assert!(closed, "the page is closed with its shell");
    assert!(!pages.take_asked().contains(kind), "and not drawn");
}
