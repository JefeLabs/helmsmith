//! Helpers for the tests of the tabs' area: an area of chat panels in a test window beside an
//! offline shell, the same area wearing the app's strip, a short text of its groups that does
//! not depend on the toolkit's tree, the shell opened with tabs in its own tabs' area, and a
//! held pointer for drags.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::base::{Placement, Root};
use gpui_kit::component::dock::{
    panel_handle, DockArea, DockLayout, DockPlacement, InsertTarget, NodeId, PaneNode, PaneRef,
    PanelHandle, PanelId,
};
use gpui_kit::test::{TestEventExt as _, TestWindowExt as _};
use gpui_kit::{
    point, px, size, App, AppContext as _, Axis, Bounds, Context, ElementId, Entity, MouseButton,
    Pixels, Point, TestAppContext, Window, WindowBounds, WindowHandle, WindowOptions,
};
use helmsmith_center_host::PixelRect;
use helmsmith_desktop_app::app::model::{Action, CenterTab, Connection, ShellModel};
use helmsmith_desktop_app::app::shell::{Shell, ShellOptions};
use helmsmith_desktop_app::app::shell_state::ShellState;
use helmsmith_desktop_app::app::views::agent_bar::AgentBar;
use helmsmith_desktop_app::app::views::chat_panel::ChatPanel;
use helmsmith_desktop_app::app::views::tab_strip::{
    TabOf, TabStrip, TabStripActions, TabsAreaSkin,
};
use helmsmith_protocol::agent::Agent;
use helmsmith_protocol::ids::AgentId;

use super::panes::chat_panel;
use super::steps::{frame, with_window};
use super::ui::{fake_connection, open_shell, open_shell_options};

/// A point `fx`, `fy` of the way across `bounds`.
pub fn at(bounds: Bounds<Pixels>, fx: f32, fy: f32) -> Point<Pixels> {
    point(
        bounds.origin.x + bounds.size.width * fx,
        bounds.origin.y + bounds.size.height * fy,
    )
}

/// Whether `inner` lies within `outer`, to half a pixel.
pub fn inside(inner: Bounds<Pixels>, outer: Bounds<Pixels>) -> bool {
    let slack = px(0.5);
    inner.left() >= outer.left() - slack
        && inner.right() <= outer.right() + slack
        && inner.top() >= outer.top() - slack
        && inner.bottom() <= outer.bottom() + slack
}

/// Presses at `from` in `window` and moves to `to` in eight steps, holding the button.
pub fn press_and_move(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    from: Point<Pixels>,
    to: Point<Pixels>,
) {
    with_window(cx, window, |window, cx| {
        window.pointer_move(from, None, cx);
        window.pointer_down(from, MouseButton::Left, cx);
        for step in 1..=8u8 {
            let fraction = f32::from(step) / 8.;
            let position = point(
                from.x + (to.x - from.x) * fraction,
                from.y + (to.y - from.y) * fraction,
            );
            window.pointer_move(position, Some(MouseButton::Left), cx);
        }
    });
}

/// Moves the held button on to `to`.
pub fn move_held(cx: &mut TestAppContext, window: WindowHandle<Root>, to: Point<Pixels>) {
    with_window(cx, window, |window, cx| {
        window.pointer_move(to, Some(MouseButton::Left), cx);
    });
}

/// Lets go of the held button at `at`, and lets the drop land.
pub fn release(cx: &mut TestAppContext, window: WindowHandle<Root>, at: Point<Pixels>) {
    with_window(cx, window, |window, cx| {
        window.pointer_up(at, MouseButton::Left, cx);
    });
    frame(cx, window);
}

/// Drags from `from` to `to` in `window`, and lets the drop land.
pub fn drag(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    from: Point<Pixels>,
    to: Point<Pixels>,
) {
    press_and_move(cx, window, from, to);
    release(cx, window, to);
}

/// The center of `area` as text. A group is `[Mercury,Venus*]`: its tabs in order, named as
/// their panels name them (a chat by its agent's name), the shown one starred. A horizontal
/// split is `H(a | b)` and a vertical one `V(a / b)`. A split with one child prints as that
/// child, and an empty center as an empty text.
pub fn describe(area: &Entity<DockArea>, cx: &App) -> String {
    let area = area.read(cx);
    area.layout(DockPlacement::Center)
        .map(|tree| node_text(area, tree.root(), cx))
        .unwrap_or_default()
}

fn node_text(area: &DockArea, node: &PaneNode, cx: &App) -> String {
    match node.kind() {
        PaneRef::Split { axis, children, .. } => {
            let parts: Vec<String> = children
                .iter()
                .map(|child| node_text(area, child, cx))
                .filter(|text| !text.is_empty())
                .collect();
            if parts.len() < 2 {
                return parts.concat();
            }
            let (tag, between) = if axis == Axis::Horizontal {
                ("H", " | ")
            } else {
                ("V", " / ")
            };
            format!("{tag}({})", parts.join(between))
        }
        PaneRef::Tabs { panels, active_ix } => {
            let tabs: Vec<String> = panels
                .iter()
                .enumerate()
                .map(|(ix, panel)| {
                    let name = tab_name(area, *panel, cx);
                    if ix == active_ix {
                        format!("{name}*")
                    } else {
                        name
                    }
                })
                .collect();
            format!("[{}]", tabs.join(","))
        }
    }
}

/// The name `panel` gives its tab, or `?` for a panel that gives none.
fn tab_name(area: &DockArea, panel: PanelId, cx: &App) -> String {
    area.panel(panel)
        .and_then(PanelHandle::of)
        .and_then(|handle| handle.tab_name(cx))
        .map_or_else(|| "?".to_owned(), |name| name.to_string())
}

/// The id the area knows `panel` by.
pub fn panel_id(panel: &Entity<ChatPanel>) -> PanelId {
    PanelId::from(panel.entity_id())
}

/// The groups of `area`'s center, depth first: the left-most first.
pub fn groups(area: &Entity<DockArea>, cx: &App) -> Vec<NodeId> {
    let mut found = Vec::new();
    if let Some(tree) = area.read(cx).layout(DockPlacement::Center) {
        tree.root().walk(&mut |node| {
            if matches!(node.kind(), PaneRef::Tabs { .. }) {
                found.push(node.id());
            }
        });
    }
    found
}

/// An offline shell and, in a second test window, a tabs' area of chat panels.
pub struct AreaScene {
    /// The area's window.
    pub window: WindowHandle<Root>,
    pub shell: Entity<Shell>,
    pub area: Entity<DockArea>,
    /// The panel of each agent the scene was opened with.
    pub panels: HashMap<AgentId, Entity<ChatPanel>>,
}

/// A connected model holding `agents`.
fn connected(agents: Vec<Agent>) -> ShellModel {
    let mut model = ShellModel::new();
    model.apply(Action::Snapshot {
        agents,
        repos: Vec::new(),
        latest_seq: 1,
    });
    model.apply(Action::ConnectionChanged(Connection::Connected));
    model
}

/// Opens an offline shell holding the agents of `groups`, connected. Then, in a second test
/// window of `size`, an unlocked dock area with the shell's services: one group per slice of
/// `groups`, side by side, each showing its first tab, every panel sharing one agent bar.
pub fn area_scene(cx: &mut TestAppContext, groups: &[&[&Agent]], size: (f32, f32)) -> AreaScene {
    open_scene(cx, groups, size, None)
}

/// A call the strip made to one of its actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recorded {
    Select(CenterTab),
    Close(CenterTab),
    Split(CenterTab),
    Toggle,
    Drag(CenterTab),
}

/// An [`AreaScene`] whose area wears the app's skin, so each group draws the app's strip. The
/// strip's actions only record their calls, in order.
pub struct StripScene {
    pub scene: AreaScene,
    pub recorded: Rc<RefCell<Vec<Recorded>>>,
}

/// [`area_scene`] with [`TabsAreaSkin`] installed on the area.
pub fn strip_scene(cx: &mut TestAppContext, groups: &[&[&Agent]], size: (f32, f32)) -> StripScene {
    let recorded = Rc::new(RefCell::new(Vec::new()));
    let scene = open_scene(cx, groups, size, Some(recording(&recorded)));
    StripScene { scene, recorded }
}

/// Strip actions that push each call onto `recorded` and do nothing else.
fn recording(recorded: &Rc<RefCell<Vec<Recorded>>>) -> TabStripActions {
    let push = |recorded: &Rc<RefCell<Vec<Recorded>>>| {
        let recorded = recorded.clone();
        move |entry: Recorded| recorded.borrow_mut().push(entry)
    };
    let (select, close, split) = (push(recorded), push(recorded), push(recorded));
    let (toggle, drag) = (push(recorded), push(recorded));
    TabStripActions {
        select: Rc::new(move |agent, _, _| select(Recorded::Select(agent))),
        close: Rc::new(move |agent, _, _| close(Recorded::Close(agent))),
        split: Rc::new(move |agent, _, _, _| split(Recorded::Split(agent))),
        toggle_agents: Rc::new(move |_, _| toggle(Recorded::Toggle)),
        drag_started: Rc::new(move |agent, _| drag(Recorded::Drag(agent))),
    }
}

/// The scene of [`area_scene`]; with `actions`, the area wears [`TabsAreaSkin`] with them.
fn open_scene(
    cx: &mut TestAppContext,
    groups: &[&[&Agent]],
    (width, height): (f32, f32),
    actions: Option<TabStripActions>,
) -> AreaScene {
    let agents = groups
        .iter()
        .flat_map(|group| group.iter().map(|agent| (*agent).clone()))
        .collect();
    let (_, shell) = open_shell(cx, connected(agents));
    let services = shell.read_with(cx, |shell, _| shell.services().clone());
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin: Point::default(),
            size: size(px(width), px(height)),
        })),
        ..Default::default()
    };
    let mut panels = HashMap::new();
    let opened = cx.update(|cx| {
        gpui_kit::open_window(options, cx, |window, cx| {
            let bar = cx.new(|cx| AgentBar::new(services.clone(), cx));
            let mut layout = DockLayout::h_split();
            for group in groups {
                let mut tabs = DockLayout::tabs();
                for agent in *group {
                    let panel = cx.new(|cx| {
                        ChatPanel::new(agent.id, services.clone(), bar.clone(), window, cx)
                    });
                    tabs = tabs.panel_view(panel_handle(panel.clone()), cx);
                    panels.insert(agent.id, panel);
                }
                layout = layout.child(tabs.active_index(0), None);
            }
            let area = cx.new(|cx| {
                let area = DockArea::new("tabs", Some(1), window, cx);
                let Some(actions) = actions else {
                    return area;
                };
                let tabs: HashMap<PanelId, CenterTab> = panels
                    .iter()
                    .map(|(agent, panel)| (panel_id(panel), CenterTab::Chat(*agent)))
                    .collect();
                let tab_of: TabOf = Rc::new(move |panel| tabs.get(&panel).copied());
                let strip = TabStrip::reading(cx.weak_entity(), services.clone(), actions, tab_of);
                area.with_renderer(Rc::new(TabsAreaSkin::new(strip, cx)))
            });
            area.update(cx, |area, cx| area.set_center(layout, window, cx));
            area
        })
    });
    let Ok((window, area)) = opened else {
        panic!("the area's window did not open");
    };
    let Some(window) = window.downcast::<Root>() else {
        panic!("the area's window has no root");
    };
    cx.run_until_parked();
    AreaScene {
        window,
        shell,
        area,
        panels,
    }
}

/// The shell as the tests of its tabs open it: its window, the shell and its state.
pub struct TabsShell {
    pub window: WindowHandle<Root>,
    pub shell: Entity<Shell>,
    pub state: Entity<ShellState>,
}

/// Opens the shell with the fake connection seam, then hands it a snapshot of `agents`, the
/// connection, and an `OpenTab` for each agent of `open`, in order.
pub fn open_tabs_shell(cx: &mut TestAppContext, agents: &[&Agent], open: &[&Agent]) -> TabsShell {
    open_tabs_shell_with(cx, ShellOptions::default(), (1200., 800.), agents, open)
}

/// [`open_tabs_shell`] with the shell's `options` (the fake connection seam put in them), in a
/// window of `size`.
pub fn open_tabs_shell_with(
    cx: &mut TestAppContext,
    options: impl Into<ShellOptions>,
    size: (f32, f32),
    agents: &[&Agent],
    open: &[&Agent],
) -> TabsShell {
    let options = ShellOptions {
        connection_info: Some(fake_connection()),
        ..options.into()
    };
    let (window, shell) = open_shell_options(cx, options, size);
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    let opened = TabsShell {
        window,
        shell,
        state,
    };
    let agents = agents.iter().map(|agent| (*agent).clone()).collect();
    opened.dispatch(
        cx,
        Action::Snapshot {
            agents,
            repos: Vec::new(),
            latest_seq: 1,
        },
    );
    opened.dispatch(cx, Action::ConnectionChanged(Connection::Connected));
    for agent in open {
        opened.dispatch(cx, Action::OpenTab(agent.id));
    }
    opened
}

impl TabsShell {
    /// Hands the shell `action`, then draws a frame and lets what it started run.
    pub fn dispatch(&self, cx: &mut TestAppContext, action: Action) {
        self.state
            .update(cx, |state, cx| state.dispatch(action, cx));
        frame(cx, self.window);
    }

    /// The center's tabs' area.
    pub fn area(&self, cx: &TestAppContext) -> Entity<DockArea> {
        cx.read(|cx| {
            let center = self.shell.read(cx).center_panel().read(cx);
            center.tabs_area().clone()
        })
    }

    /// The tabs' area as [`describe`] writes it.
    pub fn text(&self, cx: &TestAppContext) -> String {
        let area = self.area(cx);
        cx.read(|cx| describe(&area, cx))
    }

    /// The model's active agent.
    pub fn active(&self, cx: &TestAppContext) -> Option<AgentId> {
        cx.read(|cx| self.state.read(cx).model().active_agent())
    }

    /// The rectangle the center last reported for the web engine.
    pub fn center_rect(&self, cx: &TestAppContext) -> Option<PixelRect> {
        cx.read(|cx| self.state.read(cx).center_rect())
    }

    /// The tabs' area's group number `ix`, the left-most first.
    pub fn group(&self, cx: &TestAppContext, ix: usize) -> NodeId {
        let area = self.area(cx);
        let found = cx.read(|cx| groups(&area, cx));
        let Some(node) = found.get(ix).copied() else {
            panic!("the tabs' area has {} groups, not {}", found.len(), ix + 1);
        };
        node
    }

    /// The panel of `agent`'s open tab.
    pub fn panel(&self, cx: &TestAppContext, agent: &Agent) -> Entity<ChatPanel> {
        let found = cx.read(|cx| {
            let center = self.shell.read(cx).center_panel().read(cx);
            chat_panel(center, agent.id)
        });
        let Some(panel) = found else {
            panic!("{} has no open tab", agent.name);
        };
        panel
    }

    /// Runs `edit` on the tabs' area in the shell's window, as a drop would, then draws a frame.
    pub fn edit(
        &self,
        cx: &mut TestAppContext,
        edit: impl FnOnce(&mut DockArea, &mut Window, &mut Context<DockArea>),
    ) {
        let area = self.area(cx);
        let edited = cx.update_window(self.window.into(), |_, window, cx| {
            area.update(cx, |area, cx| edit(area, window, cx));
        });
        if let Err(e) = edited {
            panic!("the shell's window: {e}");
        }
        frame(cx, self.window);
    }

    /// Shows `agent`'s tab in its group, as an edit of the area: the model is not told.
    pub fn show(&self, cx: &mut TestAppContext, agent: &Agent) {
        let shown = panel_id(&self.panel(cx, agent));
        self.edit(cx, |area, window, cx| area.select_panel(shown, window, cx));
    }

    /// The bounds of `id` in a fresh frame, when it is drawn.
    pub fn try_bounds(
        &self,
        cx: &mut TestAppContext,
        id: impl Into<ElementId>,
    ) -> Option<Bounds<Pixels>> {
        let id = id.into();
        with_window(cx, self.window, |window, _| {
            window.try_find(id).map(|found| found.bounds())
        })
    }

    /// The bounds of `id` in a fresh frame; it is drawn.
    pub fn bounds(&self, cx: &mut TestAppContext, id: impl Into<ElementId>) -> Bounds<Pixels> {
        let Some(found) = self.try_bounds(cx, id) else {
            panic!("an element the test reads is not drawn");
        };
        found
    }

    /// Moves `agent`'s tab into a new group on the `placement` side of group number `group`, as
    /// a drop on that edge of its content does.
    pub fn split(
        &self,
        cx: &mut TestAppContext,
        agent: &Agent,
        group: usize,
        placement: Placement,
    ) {
        let moved = panel_id(&self.panel(cx, agent));
        let target = InsertTarget::Split {
            node: self.group(cx, group),
            placement,
            size: None,
        };
        self.edit(cx, |area, window, cx| {
            area.move_panel(moved, target, window, cx);
        });
    }
}
