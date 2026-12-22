//! The side panels never change while the center's tabs split, take drops, stack and close.
//! The real shell in a test window, with its layout file in a temporary home: the left pane,
//! the bottom pane, the right dock and the rail keep their bounds; the shell's dock keeps its
//! tree, sizes and open states and never says its layout changed; no drop mark is painted over
//! a side panel; nothing dragged from one lands in the center; and the layout file stays as it
//! was. Headless, with the fake connection seam and no daemon.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import would bring in
//! GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use common::steps::{click, frame, with_window};
use common::tab_groups::{
    at, drag, groups, inside, move_held, open_tabs_shell_with, press_and_move, release, TabsShell,
};
use common::ui::agent;
use gpui_kit::base::{Placement, Root};
use gpui_kit::component::dock::{DockArea, DockEvent, DockPlacement, PaneNode, PaneRef};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    px, AppContext as _, Background, Bounds, Entity, Pixels, Point, TestAppContext, Window,
    WindowHandle,
};
use helmsmith_desktop_app::app::layout_store::LayoutStore;
use helmsmith_desktop_app::app::model::{Action, CenterTab};
use helmsmith_desktop_app::app::shell::{ShellOptions, LEFT_PANE_ID, SETTINGS_PANEL};
use helmsmith_desktop_app::app::views::bottom_pane::BOTTOM_PANE_ID;
use helmsmith_desktop_app::app::views::center::TABS_AREA_ID;
use helmsmith_desktop_app::app::views::chat_panel::{chat_panel_id, ChatPanel};
use helmsmith_desktop_app::app::views::rail::{RAIL_CHANGES_ID, RAIL_ID};
use helmsmith_desktop_app::app::views::tab_strip::{
    group_strip_id, split_button_id, tab_title_id, DROP_INDICATOR_ID,
};
use helmsmith_protocol::agent::Agent;
use tempfile::TempDir;

/// The tabs' arrangement once the split button and an edge drop have made three groups.
const THREE_GROUPS: &str = "H([Venus*,Mars] | [Ceres*] | [Mercury*])";

/// Where a tab is let go on each side panel: its middle and near each of its four edges.
const SPOTS: [(f32, f32); 5] = [
    (0.5, 0.5),
    (0.03, 0.5),
    (0.97, 0.5),
    (0.5, 0.03),
    (0.5, 0.97),
];

/// The side panels as drawn and as kept.
#[derive(Debug, PartialEq)]
struct Sides {
    left: Bounds<Pixels>,
    bottom: Bounds<Pixels>,
    right: Bounds<Pixels>,
    rail: Bounds<Pixels>,
    /// The shell dock's four regions, as text.
    regions: String,
    right_size: Option<Pixels>,
    right_open: bool,
    left_layout: String,
    bottom_layout: String,
    rail_active: String,
    /// The bytes the layout file would hold for the shell's dock.
    dump: Vec<u8>,
}

/// The shell the guard works, its layout file, and its side panels before the center moved.
struct Guard {
    shell: TabsShell,
    store: LayoutStore,
    _home: TempDir,
    /// Mercury, Venus, Mars and Ceres.
    planets: [Agent; 4],
    before: Sides,
    /// How often the shell's dock said its layout changed since `before` was taken.
    changes: Rc<Cell<usize>>,
    /// The layout file's bytes once the positive control had changed it.
    saved: Vec<u8>,
}

/// `node` of the shell's dock as text: a split's children in brackets, a group's panels by
/// the id the dock knows them by, and the place of the one it shows.
fn node_text(node: &PaneNode) -> String {
    match node.kind() {
        PaneRef::Split { axis, children, .. } => {
            let inner: Vec<String> = children.iter().map(node_text).collect();
            format!("{axis:?}({})", inner.join(" | "))
        }
        PaneRef::Tabs { panels, active_ix } => {
            let panels: Vec<String> = panels.iter().map(|p| p.as_u64().to_string()).collect();
            format!("[{}] shows {active_ix}", panels.join(","))
        }
    }
}

/// The side panels of `shell` as they are now; `store` writes the dock's bytes.
fn sides(cx: &mut TestAppContext, shell: &TabsShell, store: &LayoutStore) -> Sides {
    let left = shell.bounds(cx, LEFT_PANE_ID);
    let bottom = shell.bounds(cx, BOTTOM_PANE_ID);
    let right = shell.bounds(cx, SETTINGS_PANEL);
    let rail = shell.bounds(cx, RAIL_ID);
    cx.read(|cx| {
        let shell = shell.shell.read(cx);
        let dock = shell.dock().read(cx);
        let placements = [
            DockPlacement::Left,
            DockPlacement::Center,
            DockPlacement::Right,
            DockPlacement::Bottom,
        ];
        let regions: Vec<String> = placements
            .iter()
            .map(|placement| {
                let tree = dock
                    .layout(*placement)
                    .map_or_else(|| "none".to_owned(), |tree| node_text(tree.root()));
                format!("{placement:?} {tree}")
            })
            .collect();
        let chrome = shell.services().chrome.read(cx);
        let dump = store
            .save_bytes(&dock.dump(cx))
            .unwrap_or_else(|e| panic!("the dock's layout serializes: {e}"));
        Sides {
            left,
            bottom,
            right,
            rail,
            regions: regions.join("; "),
            right_size: dock.dock_size(DockPlacement::Right),
            right_open: dock.is_dock_open(DockPlacement::Right),
            left_layout: format!("{:?}", chrome.left_pane_layout()),
            bottom_layout: format!("{:?}", chrome.bottom_layout()),
            rail_active: format!("{:?}", shell.rail_active(cx)),
            dump,
        }
    })
}

/// Counts each time `dock` says its layout changed, from now on.
fn count_layout_changes(cx: &mut TestAppContext, dock: &Entity<DockArea>) -> Rc<Cell<usize>> {
    let count = Rc::new(Cell::new(0));
    let sink = count.clone();
    cx.update(|cx| {
        cx.subscribe(dock, move |_, event: &DockEvent, _| {
            if matches!(event, DockEvent::LayoutChanged) {
                sink.set(sink.get() + 1);
            }
        })
        .detach();
    });
    count
}

/// Whether the last frame painted `colour` anywhere over `area`.
fn painted_over(window: &Window, area: Bounds<Pixels>, colour: Background) -> bool {
    let scale = window.scale_factor();
    let (left, top) = (
        f32::from(area.left()) * scale,
        f32::from(area.top()) * scale,
    );
    let (right, bottom) = (
        f32::from(area.right()) * scale,
        f32::from(area.bottom()) * scale,
    );
    window.painted_quads().into_iter().any(|quad| {
        let b = quad.bounds;
        quad.background == colour
            && b.origin.x.0 < right
            && b.origin.x.0 + b.size.width.0 > left
            && b.origin.y.0 < bottom
            && b.origin.y.0 + b.size.height.0 > top
    })
}

/// Whether a fresh frame of `window` paints the drop colour anywhere over `area`.
fn drop_mark_over(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    area: Bounds<Pixels>,
) -> bool {
    let colour = Background::from(cx.read(|cx| cx.theme().tokens.drop_target));
    with_window(cx, window, |window, _| painted_over(window, area, colour))
}

/// Widens the right dock, which the shell writes to its layout file after its delay: the
/// file changes. Its bytes then.
fn widen_the_right_dock(
    cx: &mut TestAppContext,
    shell: &TabsShell,
    store: &LayoutStore,
) -> Vec<u8> {
    let earlier = std::fs::read(store.path()).ok();
    let dock = shell.shell.read_with(cx, |shell, _| shell.dock().clone());
    cx.update_window(shell.window.into(), |_, window, cx| {
        dock.update(cx, |dock, cx| {
            dock.set_dock_size(DockPlacement::Right, px(340.), window, cx);
        });
    })
    .unwrap_or_else(|e| panic!("the shell's window: {e}"));
    cx.executor().advance_clock(Duration::from_secs(1));
    frame(cx, shell.window);
    let saved =
        std::fs::read(store.path()).unwrap_or_else(|e| panic!("the shell saved its layout: {e}"));
    assert_ne!(
        Some(&saved),
        earlier.as_ref(),
        "the wider right dock was written"
    );
    saved
}

/// The shell with its layout file in a temporary home, all three side panels shown (the bottom
/// pane on Changes) and the tabs arranged `H([Mercury*,Venus,Mars] | [Ceres*])`. The layout
/// file's positive control has run, and the side panels are taken as they are.
fn open_guard(cx: &mut TestAppContext) -> Guard {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("a temporary home: {e}"));
    let store = LayoutStore::new(home.path());
    let options = ShellOptions {
        layout: Some(store.clone()),
        ..Default::default()
    };
    let planets = ["Mercury", "Venus", "Mars", "Ceres"].map(agent);
    let all: Vec<&Agent> = planets.iter().collect();
    let shell = open_tabs_shell_with(cx, options, (1400., 900.), &all, &all);
    click(cx, shell.window, RAIL_CHANGES_ID);
    let shown = shell
        .shell
        .read_with(cx, |shell, cx| shell.bottom_pane_shown(cx));
    assert!(shown, "the bottom pane shows");
    shell.split(cx, &planets[3], 0, Placement::Right);
    shell.dispatch(cx, Action::OpenTab(planets[0].id));
    assert_eq!(shell.text(cx), "H([Mercury*,Venus,Mars] | [Ceres*])");

    let saved = widen_the_right_dock(cx, &shell, &store);
    let dock = shell.shell.read_with(cx, |shell, _| shell.dock().clone());
    assert!(
        cx.read(|cx| dock.read(cx).is_locked()),
        "the shell's dock is locked"
    );
    let before = sides(cx, &shell, &store);
    let changes = count_layout_changes(cx, &dock);
    Guard {
        shell,
        store,
        _home: home,
        planets,
        before,
        changes,
        saved,
    }
}

impl Guard {
    /// The side panels are as they were, and the shell's dock never said its layout changed.
    fn unchanged(&self, cx: &mut TestAppContext, what: &str) {
        assert_eq!(
            sides(cx, &self.shell, &self.store),
            self.before,
            "after {what}"
        );
        assert_eq!(self.changes.get(), 0, "the shell's dock, after {what}");
    }

    /// The side panels and the rail, each named, as they were drawn before.
    fn panes(&self) -> [(&'static str, Bounds<Pixels>); 4] {
        [
            ("the left pane", self.before.left),
            ("the bottom pane", self.before.bottom),
            ("the right dock", self.before.right),
            ("the rail", self.before.rail),
        ]
    }

    /// The middle of `agent`'s tab title.
    fn title(&self, cx: &mut TestAppContext, agent: &Agent) -> Point<Pixels> {
        self.shell.bounds(cx, tab_title_id(agent.id)).center()
    }

    /// Whether the drop mark is drawn.
    fn drop_mark(&self, cx: &mut TestAppContext) -> bool {
        self.shell.try_bounds(cx, DROP_INDICATOR_ID).is_some()
    }

    /// Every group's strip and shown chat lie inside the tabs' area.
    fn groups_inside_the_center(&self, cx: &mut TestAppContext, what: &str) {
        let center = self.shell.bounds(cx, TABS_AREA_ID);
        let area = self.shell.area(cx);
        let count = cx.read(|cx| groups(&area, cx).len());
        for ix in 0..count {
            let strip = self
                .shell
                .bounds(cx, group_strip_id(self.shell.group(cx, ix)));
            assert!(inside(strip, center), "group {ix}'s strip after {what}");
        }
        for planet in &self.planets {
            if let Some(chat) = self.shell.try_bounds(cx, chat_panel_id(planet.id)) {
                assert!(inside(chat, center), "{}'s chat after {what}", planet.name);
            }
        }
    }
}

/// Part 1: the split button makes a third group, inside the tabs' area.
fn the_split_button(cx: &mut TestAppContext, guard: &Guard) {
    let first = guard.shell.group(cx, 0);
    click(cx, guard.shell.window, split_button_id(first));
    assert_eq!(
        guard.shell.text(cx),
        "H([Venus*,Mars] | [Mercury*] | [Ceres*])"
    );
    guard.groups_inside_the_center(cx, "a split");
    guard.unchanged(cx, "a split");
}

/// Part 2: a tab dropped on a group's right edge starts a group there; the group it left
/// closes.
fn an_edge_drop(cx: &mut TestAppContext, guard: &Guard) {
    let [_, venus, _, ceres] = &guard.planets;
    let edge = at(guard.shell.bounds(cx, chat_panel_id(venus.id)), 0.9, 0.5);
    let from = guard.title(cx, ceres);
    drag(cx, guard.shell.window, from, edge);
    assert_eq!(guard.shell.text(cx), THREE_GROUPS);
    guard.groups_inside_the_center(cx, "an edge drop");
    guard.unchanged(cx, "an edge drop");
}

/// Part 3: mid-drag over a group's edge, the drop mark is painted there and over no side panel.
/// Carried on to the rail and let go there, the mark goes and nothing moves.
fn a_drag_carried_off_to_the_rail(cx: &mut TestAppContext, guard: &Guard) {
    let [_, venus, _, ceres] = &guard.planets;
    let window = guard.shell.window;
    let target = guard.shell.bounds(cx, chat_panel_id(ceres.id));
    let from = guard.title(cx, venus);
    press_and_move(cx, window, from, at(target, 0.9, 0.5));
    assert!(
        guard.drop_mark(cx),
        "the drop mark shows over Ceres's group"
    );
    assert!(drop_mark_over(cx, window, target), "and is painted there");
    for (name, pane) in guard.panes() {
        assert!(!drop_mark_over(cx, window, pane), "none over {name}");
    }

    let rail = guard.before.rail.center();
    move_held(cx, window, rail);
    assert!(!guard.drop_mark(cx), "the drop mark left with the pointer");
    release(cx, window, rail);
    assert_eq!(guard.shell.text(cx), THREE_GROUPS);
    guard.unchanged(cx, "a drag carried off to the rail");
}

/// Part 4: a tab let go on each side panel and the rail, at its middle and its four edges: no drop
/// mark while it is over them, and nothing moves.
fn drops_on_the_side_panels(cx: &mut TestAppContext, guard: &Guard) {
    let venus = &guard.planets[1];
    let window = guard.shell.window;
    for (name, pane) in guard.panes() {
        for (fx, fy) in SPOTS {
            let spot = at(pane, fx, fy);
            let from = guard.title(cx, venus);
            press_and_move(cx, window, from, spot);
            assert!(!guard.drop_mark(cx), "a drop mark over {name} at {fx},{fy}");
            for (other, bounds) in guard.panes() {
                assert!(
                    !drop_mark_over(cx, window, bounds),
                    "the drop colour over {other}, held at {fx},{fy} of {name}"
                );
            }
            release(cx, window, spot);
            assert_eq!(guard.shell.text(cx), THREE_GROUPS, "{name} at {fx},{fy}");
            guard.unchanged(cx, &format!("a drop on {name} at {fx},{fy}"));
        }
    }
}

/// Part 5: a press-move started in each side panel and the rail, let go over a group's edge:
/// no drop mark, and nothing moves. Its positive control: the same press-move from a tab's
/// title does start a drag, with the drop mark over that edge (carried off to the rail and let
/// go there, it moves nothing).
fn drags_from_the_side_panels(cx: &mut TestAppContext, guard: &Guard) {
    let [_, venus, _, ceres] = &guard.planets;
    let window = guard.shell.window;
    let into = at(guard.shell.bounds(cx, chat_panel_id(venus.id)), 0.9, 0.5);
    let from = guard.title(cx, ceres);
    press_and_move(cx, window, from, into);
    assert!(
        guard.drop_mark(cx),
        "a drag from Ceres's tab shows the mark"
    );
    let rail = guard.before.rail.center();
    move_held(cx, window, rail);
    release(cx, window, rail);
    assert_eq!(
        guard.shell.text(cx),
        THREE_GROUPS,
        "the control moved nothing"
    );

    for (name, pane) in guard.panes() {
        let into = at(guard.shell.bounds(cx, chat_panel_id(venus.id)), 0.9, 0.5);
        press_and_move(cx, window, pane.center(), into);
        assert!(!guard.drop_mark(cx), "a drop mark for a drag from {name}");
        release(cx, window, into);
        assert_eq!(guard.shell.text(cx), THREE_GROUPS, "a drag from {name}");
        guard.unchanged(cx, &format!("a drag from {name}"));
    }
}

/// Part 6, stacking: a tab dropped on a group's bottom band splits that group top and bottom,
/// inside the tabs' area.
fn stacking(cx: &mut TestAppContext, guard: &Guard) {
    let [_, venus, _, ceres] = &guard.planets;
    let low = at(guard.shell.bounds(cx, chat_panel_id(ceres.id)), 0.5, 0.9);
    let from = guard.title(cx, venus);
    drag(cx, guard.shell.window, from, low);
    assert_eq!(
        guard.shell.text(cx),
        "H([Mars*] | V([Ceres*] / [Venus*]) | [Mercury*])"
    );
    guard.groups_inside_the_center(cx, "stacking");
    guard.unchanged(cx, "stacking");
}

/// Part 7: closing a group's only tab closes the group; then every tab closes.
fn closing(cx: &mut TestAppContext, guard: &Guard) {
    let [mercury, venus, mars, ceres] = &guard.planets;
    guard
        .shell
        .dispatch(cx, Action::CloseTab(CenterTab::Chat(ceres.id)));
    assert_eq!(guard.shell.text(cx), "H([Mars*] | [Venus*] | [Mercury*])");
    guard.unchanged(cx, "a group closing");
    for planet in [mars, venus, mercury] {
        guard
            .shell
            .dispatch(cx, Action::CloseTab(CenterTab::Chat(planet.id)));
    }
    assert_eq!(guard.shell.text(cx), "");
    guard.unchanged(cx, "every tab closing");
}

/// Part 8: the layout file is as the positive control left it, and names no chat.
fn the_layout_file(cx: &mut TestAppContext, guard: &Guard) {
    cx.executor().advance_clock(Duration::from_secs(1));
    frame(cx, guard.shell.window);
    let after = std::fs::read(guard.store.path())
        .unwrap_or_else(|e| panic!("the layout file is there: {e}"));
    assert_eq!(after, guard.saved, "the side panels' saved layout");
    assert!(
        !String::from_utf8_lossy(&after).contains(ChatPanel::NAME),
        "the layout file names no chat"
    );
}

#[gpui_kit::test]
fn the_side_panels_never_change_while_the_center_splits_stacks_and_closes(cx: &mut TestAppContext) {
    let guard = open_guard(cx);
    the_split_button(cx, &guard);
    an_edge_drop(cx, &guard);
    a_drag_carried_off_to_the_rail(cx, &guard);
    drops_on_the_side_panels(cx, &guard);
    drags_from_the_side_panels(cx, &guard);
    stacking(cx, &guard);
    closing(cx, &guard);
    the_layout_file(cx, &guard);
}
