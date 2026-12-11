//! Helpers for the tests of the tabs' area: an area of chat panels in a test window beside an
//! offline shell, the same area wearing the app's strip, and a short text of its groups that
//! does not depend on the toolkit's tree.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::base::Root;
use gpui_kit::component::dock::{
    panel_handle, DockArea, DockLayout, DockPlacement, NodeId, PaneNode, PaneRef, PanelHandle,
    PanelId,
};
use gpui_kit::{
    px, size, App, AppContext as _, Axis, Bounds, Entity, Point, TestAppContext, WindowBounds,
    WindowHandle, WindowOptions,
};
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_app::shell::Shell;
use smithagents_app::views::agent_bar::AgentBar;
use smithagents_app::views::chat_panel::ChatPanel;
use smithagents_app::views::tab_strip::{TabStrip, TabStripActions, TabsAreaSkin};
use smithagents_core::agent::Agent;
use smithagents_core::ids::AgentId;

use super::ui::open_shell;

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
    Select(AgentId),
    Close(AgentId),
    Split(AgentId),
    Toggle,
    Drag(AgentId),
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
                let strip = TabStrip::new(cx.weak_entity(), services.clone(), actions);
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
