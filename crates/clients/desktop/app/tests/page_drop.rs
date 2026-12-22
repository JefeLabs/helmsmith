//! A tab dropped over a page, in a tabs' area that wears the app's own skin. GPUI gives a
//! native view (a web page is one) a hitbox that keeps the pointer from everything behind it,
//! the group's own drop handling with it. The tests' pages are GPUI elements with a hitbox of
//! that same kind: making a native view takes `unsafe`, which no crate but the web host's one
//! function may use.

mod common;

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use common::steps::with_window;
use common::tab_groups::{at, describe, drag, move_held, press_and_move, release};
use common::ui::{agent, open_shell};
use gpui_kit::base::{Placement, Root};
use gpui_kit::component::dock::{
    panel_handle, AnyDrag, BasePanel, DockArea, DockEvent, DockLayout, Panel, PanelEvent, PanelId,
};
use gpui_kit::test::{TestSupportExt as _, TestWindowExt as _};
use gpui_kit::{
    div, px, size, App, AppContext as _, Bounds, Context, ElementId, Empty, Entity, EventEmitter,
    FocusHandle, Focusable, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    Point, Render, SharedString, StatefulInteractiveElement as _, Styled as _, TestAppContext,
    Window, WindowBounds, WindowHandle, WindowOptions,
};
use helmsmith_desktop::views::page_drop::PAGE_DROP_ID;
use helmsmith_desktop_app::app::model::{CenterTab, ShellModel};
use helmsmith_desktop_app::app::views::tab_strip::{
    tab_title_id, TabOf, TabStrip, TabStripActions, TabsAreaSkin,
};
use helmsmith_protocol::agent::Agent;
use helmsmith_protocol::ids::AgentId;

/// Something of the host's own to drag, beside the area.
const ITEM_ID: &str = "item";

/// A tab whose content is a page.
struct Page {
    agent: Agent,
    focus: FocusHandle,
}

fn page_id(agent: AgentId) -> ElementId {
    ElementId::Name(format!("page-{agent}").into())
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id(page_id(self.agent.id))
            .size_full()
            // As GPUI's native view does.
            .occlude()
            .test_support()
    }
}

impl BasePanel for Page {
    fn panel_name(&self) -> &'static str {
        "Page"
    }
}

impl Panel for Page {
    fn tab_name(&self, _: &App) -> Option<SharedString> {
        Some(self.agent.name.clone().into())
    }
}

impl EventEmitter<PanelEvent> for Page {}

impl Focusable for Page {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// The area, and above it the host's own thing to drag.
struct Beside {
    area: Entity<DockArea>,
}

impl Render for Beside {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .id(ITEM_ID)
                    .h(px(30.))
                    .w(px(30.))
                    .on_drag(AnyDrag::new("a file"), |_, _, _, cx| cx.new(|_| Empty))
                    .test_support(),
            )
            .child(div().flex_1().min_h_0().child(self.area.clone()))
    }
}

/// One group of two pages, the first shown.
struct Scene {
    window: WindowHandle<Root>,
    area: Entity<DockArea>,
    pages: [Agent; 2],
    /// Where each of the host's own things was dropped.
    items: Rc<Cell<Option<Option<Placement>>>>,
}

fn scene(cx: &mut TestAppContext) -> Scene {
    let pages = ["Mercury", "Venus"].map(agent);
    let (_, shell) = open_shell(cx, ShellModel::new());
    let services = shell.read_with(cx, |shell, _| shell.services().clone());
    let items = Rc::new(Cell::new(None));
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin: Point::default(),
            size: size(px(800.), px(600.)),
        })),
        ..Default::default()
    };
    let opened = cx.update(|cx| {
        gpui_kit::open_window(options, cx, |window, cx| {
            let mut layout = DockLayout::tabs();
            let mut tabs: HashMap<PanelId, CenterTab> = HashMap::new();
            for agent in &pages {
                let page = cx.new(|cx| Page {
                    agent: agent.clone(),
                    focus: cx.focus_handle(),
                });
                tabs.insert(PanelId::from(page.entity_id()), CenterTab::Chat(agent.id));
                layout = layout.panel_view(panel_handle(page), cx);
            }
            let tab_of: TabOf = Rc::new(move |panel| tabs.get(&panel).copied());
            let actions = TabStripActions {
                select: Rc::new(|_, _, _| {}),
                close: Rc::new(|_, _, _| {}),
                split: Rc::new(|_, _, _, _| {}),
                toggle_agents: Rc::new(|_, _| {}),
                drag_started: Rc::new(|_, _| {}),
            };
            let area = cx.new(|cx| {
                let strip = TabStrip::reading(cx.weak_entity(), services, actions, tab_of);
                DockArea::new("tabs", Some(1), window, cx)
                    .with_renderer(Rc::new(TabsAreaSkin::new(strip, cx)))
            });
            area.update(cx, |area, cx| area.set_center(layout, window, cx));
            let dropped = items.clone();
            cx.subscribe(&area, move |_, event: &DockEvent, _| {
                if let DockEvent::DragDrop { target, .. } = event {
                    dropped.set(Some(target.placement()));
                }
            })
            .detach();
            cx.new(|_| Beside { area })
        })
    });
    let Ok((window, beside)) = opened else {
        panic!("the window did not open");
    };
    let Some(window) = window.downcast::<Root>() else {
        panic!("the window has no root");
    };
    cx.run_until_parked();
    Scene {
        window,
        area: beside.read_with(cx, |beside, _| beside.area.clone()),
        pages,
        items,
    }
}

impl Scene {
    fn bounds(&self, cx: &mut TestAppContext, id: impl Into<ElementId>) -> Bounds<Pixels> {
        with_window(cx, self.window, |window, cx| {
            window.render_frame(cx);
            window.find(id).bounds()
        })
    }

    fn text(&self, cx: &TestAppContext) -> String {
        cx.read(|cx| describe(&self.area, cx))
    }

    /// The first page's tab and content.
    fn first(&self, cx: &mut TestAppContext) -> Bounds<Pixels> {
        self.bounds(cx, page_id(self.pages[0].id))
    }

    fn second_tab(&self, cx: &mut TestAppContext) -> Point<Pixels> {
        self.bounds(cx, tab_title_id(self.pages[1].id)).center()
    }
}

#[gpui_kit::test]
fn a_tab_dropped_on_a_page_s_edge_starts_a_group_there(cx: &mut TestAppContext) {
    let scene = scene(cx);
    assert_eq!(scene.text(cx), "[Mercury*,Venus]");
    let (from, page) = (scene.second_tab(cx), scene.first(cx));
    drag(cx, scene.window, from, at(page, 0.95, 0.5));
    assert_eq!(scene.text(cx), "H([Mercury*] | [Venus*])");

    // And back, over the middle of the other page.
    let (from, page) = (scene.second_tab(cx), scene.first(cx));
    drag(cx, scene.window, from, at(page, 0.5, 0.5));
    assert_eq!(scene.text(cx), "[Mercury,Venus*]");
}

#[gpui_kit::test]
fn something_of_the_host_s_own_dropped_on_a_page_says_where(cx: &mut TestAppContext) {
    let scene = scene(cx);
    let (from, page) = (scene.bounds(cx, ITEM_ID).center(), scene.first(cx));
    drag(cx, scene.window, from, at(page, 0.5, 0.95));
    assert_eq!(scene.items.get(), Some(Some(Placement::Bottom)));
    drag(cx, scene.window, from, at(page, 0.5, 0.5));
    assert_eq!(scene.items.get(), Some(None));
    assert_eq!(scene.text(cx), "[Mercury*,Venus]");
}

/// A native view has the pointer only while nothing that takes it lies in front, so what lies
/// over a page for a drop must be there during a drag alone.
#[gpui_kit::test]
fn nothing_lies_over_a_page_but_while_a_tab_is_dragged_over_it(cx: &mut TestAppContext) {
    let scene = scene(cx);
    let covers = |cx: &mut TestAppContext| {
        with_window(cx, scene.window, |window, cx| {
            window.render_frame(cx);
            window.find_all(PAGE_DROP_ID).len()
        })
    };
    let (tab, page) = (scene.second_tab(cx), scene.first(cx).center());
    assert_eq!(covers(cx), 0);
    press_and_move(cx, scene.window, tab, page);
    assert_eq!(covers(cx), 1);
    // Off the area, still held; back over the page; and let go outside.
    let outside = scene.bounds(cx, ITEM_ID).center();
    move_held(cx, scene.window, outside);
    assert_eq!(covers(cx), 0);
    move_held(cx, scene.window, page);
    assert_eq!(covers(cx), 1);
    move_held(cx, scene.window, outside);
    release(cx, scene.window, outside);
    assert_eq!(
        (covers(cx), scene.text(cx).as_str()),
        (0, "[Mercury*,Venus]")
    );

    drag(cx, scene.window, tab, page);
    assert_eq!(covers(cx), 0);
}
