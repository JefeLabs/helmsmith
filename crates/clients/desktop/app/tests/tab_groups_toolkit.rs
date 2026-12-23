//! Guards of the toolkit's dock behaviour that the tabs' area leans on, with chat panels in a
//! test window: what a panel saves, how a move takes a panel out and where it lands, which tab a
//! group shows after one leaves, and the two calls that put a second copy of a panel in the
//! area. Headless: no daemon, no screen.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import would bring in
//! GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use chrono::{DateTime, Utc};
use common::steps::with_window;
use common::tab_groups::{area_scene, describe, groups, panel_id, AreaScene};
use common::ui::agent;
use gpui_kit::base::Placement;
use gpui_kit::component::dock::{
    panel_handle, register_panel, BasePanel as _, DockArea, DockAreaState, DockEvent,
    DockPlacement, InsertTarget, NodeId, Panel as _, PanelInfo, PanelState,
};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Context, Entity, TestAppContext, Window};
use helmsmith_desktop_app::app::model::Action;
use helmsmith_desktop_app::app::views::agent_bar::AgentBar;
use helmsmith_desktop_app::app::views::chat_panel::{chat_panel_id, saved_agent, ChatPanel};
use helmsmith_protocol::agent::Agent;
use helmsmith_protocol::event::{Event, EventKind};
use helmsmith_protocol::ids::AgentId;
use serde_json::json;

/// The area's window.
const SIZE: (f32, f32) = (900., 500.);

/// The area's center as text.
fn text(cx: &TestAppContext, scene: &AreaScene) -> String {
    cx.read(|cx| describe(&scene.area, cx))
}

/// The center's group number `ix`, the left-most first.
fn group(cx: &TestAppContext, scene: &AreaScene, ix: usize) -> NodeId {
    let found = cx.read(|cx| groups(&scene.area, cx));
    let Some(node) = found.get(ix).copied() else {
        panic!("the area has {} groups, not {}", found.len(), ix + 1);
    };
    node
}

/// The panel of `agent` in the scene.
fn panel(scene: &AreaScene, agent: &Agent) -> Entity<ChatPanel> {
    let Some(panel) = scene.panels.get(&agent.id) else {
        panic!("the scene has no panel of {}", agent.name);
    };
    panel.clone()
}

/// Runs `edit` on the area in its window, then lets what it started run.
fn edit(
    cx: &mut TestAppContext,
    scene: &AreaScene,
    edit: impl FnOnce(&mut DockArea, &mut Window, &mut Context<DockArea>),
) {
    let area = scene.area.clone();
    cx.update_window(scene.window.into(), |_, window, cx| {
        area.update(cx, |area, cx| edit(area, window, cx));
    })
    .unwrap_or_else(|e| panic!("the area's window: {e}"));
    cx.run_until_parked();
}

/// Counts the area's `LayoutChanged` from now on.
fn layout_changes(cx: &mut TestAppContext, area: &Entity<DockArea>) -> Rc<Cell<usize>> {
    let count = Rc::new(Cell::new(0));
    let sink = count.clone();
    cx.update(|cx| {
        cx.subscribe(area, move |_, event: &DockEvent, _| {
            if matches!(event, DockEvent::LayoutChanged) {
                sink.set(sink.get() + 1);
            }
        })
        .detach();
    });
    count
}

/// `agent` joins the shell's agents, as the daemon's event of a new agent brings it.
fn agent_joins(cx: &mut TestAppContext, scene: &AreaScene, agent: &Agent) {
    let state = scene.shell.read_with(cx, |shell, _| shell.state().clone());
    let Ok(at) = "2026-11-24T10:00:00Z".parse::<DateTime<Utc>>() else {
        panic!("a time");
    };
    let event = Event {
        seq: 2,
        at,
        kind: EventKind::AgentCreated(agent.clone()),
    };
    state.update(cx, |state, cx| state.dispatch(Action::Event(event), cx));
    cx.run_until_parked();
}

/// A chat panel of `agent`, made in the area's window with a bar of its own and not added to
/// the area.
fn new_panel(cx: &mut TestAppContext, scene: &AreaScene, agent: &Agent) -> Entity<ChatPanel> {
    let services = scene
        .shell
        .read_with(cx, |shell, _| shell.services().clone());
    let id = agent.id;
    cx.update_window(scene.window.into(), |_, window, cx| {
        let bar = cx.new(|cx| AgentBar::new(services.clone(), cx));
        cx.new(|cx| ChatPanel::new(id, services, bar, window, cx))
    })
    .unwrap_or_else(|e| panic!("the area's window: {e}"))
}

/// The saved leaves (the panels) of `state`, in order.
fn leaves(state: &PanelState, out: &mut Vec<PanelState>) {
    match &state.info {
        PanelInfo::Stack { .. } | PanelInfo::Tabs { .. } => {
            for child in &state.children {
                leaves(child, out);
            }
        }
        PanelInfo::Panel(_) => out.push(state.clone()),
    }
}

#[gpui_kit::test]
fn a_chat_panel_saves_its_agent_under_chat(cx: &mut TestAppContext) {
    let (mercury, venus) = (agent("Mercury"), agent("Venus"));
    let scene = area_scene(cx, &[&[&mercury, &venus]], SIZE);
    assert_eq!(text(cx, &scene), "[Mercury*,Venus]");

    let saved = cx.read(|cx| scene.area.read(cx).dump(cx));
    let mut found = Vec::new();
    leaves(&saved.center, &mut found);
    let expected: Vec<PanelState> = [&mercury, &venus]
        .iter()
        .map(|agent| PanelState {
            panel_name: "Chat".into(),
            children: Vec::new(),
            info: PanelInfo::Panel(json!({ "agent": agent.id.0.to_string() })),
        })
        .collect();
    assert_eq!(found, expected, "each chat saves its agent under \"Chat\"");
    let agents: Vec<Option<AgentId>> = found.iter().map(saved_agent).collect();
    assert_eq!(agents, vec![Some(mercury.id), Some(venus.id)]);

    // A chat zooms to fill the window (cmd-shift-enter); the strip draws the control, so
    // the panel offers none of its own.
    let (zoomable, control) = cx.read(|cx| {
        let chat = panel(&scene, &mercury).read(cx);
        (chat.zoomable(cx), chat.zoom_control(cx))
    });
    assert!(zoomable, "a chat panel zooms");
    assert!(control.is_none(), "with no zoom control of its own");
}

#[gpui_kit::test]
fn a_move_leaves_no_copy_behind_and_the_emptied_group_closes(cx: &mut TestAppContext) {
    let (mercury, venus, mars) = (agent("Mercury"), agent("Venus"), agent("Mars"));
    let scene = area_scene(cx, &[&[&mercury, &venus], &[&mars]], SIZE);
    assert_eq!(text(cx, &scene), "H([Mercury*,Venus] | [Mars*])");

    let first = group(cx, &scene, 0);
    let moved = panel_id(&panel(&scene, &mars));
    let target = InsertTarget::Tabs {
        node: first,
        ix: Some(0),
        activate: true,
    };
    edit(cx, &scene, |area, window, cx| {
        area.move_panel(moved, target, window, cx);
    });
    assert_eq!(text(cx, &scene), "[Mars*,Mercury,Venus]");
}

#[gpui_kit::test]
fn a_move_ignores_a_panel_the_area_does_not_hold(cx: &mut TestAppContext) {
    let (mercury, venus, mars) = (agent("Mercury"), agent("Venus"), agent("Mars"));
    let ceres = agent("Ceres");
    let scene = area_scene(cx, &[&[&mercury, &venus], &[&mars]], SIZE);
    agent_joins(cx, &scene, &ceres);
    let stray = new_panel(cx, &scene, &ceres);
    let before = text(cx, &scene);
    let changes = layout_changes(cx, &scene.area);

    let first = group(cx, &scene, 0);
    let moved = panel_id(&stray);
    let target = InsertTarget::Tabs {
        node: first,
        ix: None,
        activate: true,
    };
    edit(cx, &scene, |area, window, cx| {
        area.move_panel(moved, target, window, cx);
    });
    assert_eq!(text(cx, &scene), before);
    assert_eq!(changes.get(), 0, "nothing changed, so no LayoutChanged");
}

#[gpui_kit::test]
fn a_move_with_a_split_target_is_the_split_button(cx: &mut TestAppContext) {
    let (mercury, venus, mars) = (agent("Mercury"), agent("Venus"), agent("Mars"));
    let scene = area_scene(cx, &[&[&mercury, &venus], &[&mars]], SIZE);

    let first = group(cx, &scene, 0);
    let moved = panel_id(&panel(&scene, &venus));
    let target = InsertTarget::Split {
        node: first,
        placement: Placement::Right,
        size: None,
    };
    edit(cx, &scene, |area, window, cx| {
        area.move_panel(moved, target, window, cx);
    });
    assert_eq!(text(cx, &scene), "H([Mercury*] | [Venus*] | [Mars*])");

    let widths: Vec<f32> = [&mercury, &venus, &mars]
        .iter()
        .map(|agent| {
            let id = chat_panel_id(agent.id);
            with_window(cx, scene.window, |window, _| {
                f32::from(window.find(id).bounds().size.width)
            })
        })
        .collect();
    // The toolkit's group stretches the panel's root, so these are the split's widths, not a
    // size the chat panel sets.
    let expected = [225., 225., 450.];
    let near = widths
        .iter()
        .zip(expected)
        .all(|(width, want)| (width - want).abs() <= 1.);
    assert!(
        near,
        "the new group takes half its source's width: {widths:?}"
    );
}

#[gpui_kit::test]
fn split_at_puts_a_second_copy_of_a_panel_already_in_the_group(cx: &mut TestAppContext) {
    let (mercury, venus) = (agent("Mercury"), agent("Venus"));
    let scene = area_scene(cx, &[&[&mercury, &venus]], SIZE);

    let first = group(cx, &scene, 0);
    let split = panel_id(&panel(&scene, &venus));
    edit(cx, &scene, |area, window, cx| {
        area.split_at(first, split, Placement::Right, window, cx);
    });
    let text = text(cx, &scene);
    assert_eq!(
        text.matches("Venus").count(),
        2,
        "split_at leaves the panel in its group as well: {text}"
    );
}

#[gpui_kit::test]
fn removing_or_moving_a_shown_tab_leaves_the_tab_after_shown(cx: &mut TestAppContext) {
    let (mercury, venus, mars) = (agent("Mercury"), agent("Venus"), agent("Mars"));
    let ceres = agent("Ceres");

    // Removed from the middle: the tab after it is shown, not the one before.
    let scene = area_scene(cx, &[&[&mercury, &venus, &mars]], SIZE);
    let shown = panel(&scene, &venus);
    let shown_id = panel_id(&shown);
    edit(cx, &scene, |area, window, cx| {
        area.select_panel(shown_id, window, cx);
    });
    assert_eq!(text(cx, &scene), "[Mercury,Venus*,Mars]");
    edit(cx, &scene, |area, window, cx| {
        area.remove_panel(shown, window, cx);
    });
    assert_eq!(text(cx, &scene), "[Mercury,Mars*]");

    // Moved into another group: its source shows the tab after it too.
    let scene = area_scene(cx, &[&[&mercury, &venus, &mars], &[&ceres]], SIZE);
    let shown_id = panel_id(&panel(&scene, &venus));
    edit(cx, &scene, |area, window, cx| {
        area.select_panel(shown_id, window, cx);
    });
    assert_eq!(text(cx, &scene), "H([Mercury,Venus*,Mars] | [Ceres*])");
    let second = group(cx, &scene, 1);
    let target = InsertTarget::Tabs {
        node: second,
        ix: None,
        activate: true,
    };
    edit(cx, &scene, |area, window, cx| {
        area.move_panel(shown_id, target, window, cx);
    });
    assert_eq!(text(cx, &scene), "H([Mercury,Mars*] | [Ceres,Venus*])");

    // Removed from the end: the shown tab is clamped to the new last.
    let scene = area_scene(cx, &[&[&mercury, &venus]], SIZE);
    let shown = panel(&scene, &venus);
    let shown_id = panel_id(&shown);
    edit(cx, &scene, |area, window, cx| {
        area.select_panel(shown_id, window, cx);
    });
    assert_eq!(text(cx, &scene), "[Mercury,Venus*]");
    edit(cx, &scene, |area, window, cx| {
        area.remove_panel(shown, window, cx);
    });
    assert_eq!(text(cx, &scene), "[Mercury*]");
}

#[gpui_kit::test]
fn opening_into_a_second_group_is_add_move_then_select(cx: &mut TestAppContext) {
    let (mercury, venus, mars) = (agent("Mercury"), agent("Venus"), agent("Mars"));
    let ceres = agent("Ceres");
    let scene = area_scene(cx, &[&[&mercury, &venus], &[&mars]], SIZE);
    agent_joins(cx, &scene, &ceres);
    let opened = new_panel(cx, &scene, &ceres);
    let changes = layout_changes(cx, &scene.area);

    let handle = panel_handle(opened.clone());
    edit(cx, &scene, |area, window, cx| {
        area.add_panel_view(handle, DockPlacement::Center, None, window, cx);
    });
    assert_eq!(
        text(cx, &scene),
        "H([Mercury,Venus,Ceres*] | [Mars*])",
        "an added panel joins the first group"
    );
    let second = group(cx, &scene, 1);
    let opened_id = panel_id(&opened);
    let target = InsertTarget::Tabs {
        node: second,
        ix: None,
        activate: true,
    };
    edit(cx, &scene, |area, window, cx| {
        area.move_panel(opened_id, target, window, cx);
    });
    assert_eq!(text(cx, &scene), "H([Mercury,Venus*] | [Mars,Ceres*])");
    let first_shown = panel_id(&panel(&scene, &mercury));
    edit(cx, &scene, |area, window, cx| {
        area.select_panel(first_shown, window, cx);
    });
    assert_eq!(text(cx, &scene), "H([Mercury*,Venus] | [Mars,Ceres*])");
    assert_eq!(changes.get(), 3, "one LayoutChanged per edit");

    // The area does not check: a panel it holds, added again, is in it twice.
    let again = panel_handle(panel(&scene, &mercury));
    edit(cx, &scene, |area, window, cx| {
        area.add_panel_view(again, DockPlacement::Center, None, window, cx);
    });
    let text = text(cx, &scene);
    assert_eq!(text.matches("Mercury").count(), 2, "{text}");
}

/// Loads `saved` into the scene's area, as the toolkit's own restore does.
fn load(cx: &mut TestAppContext, scene: &AreaScene, saved: &DockAreaState) {
    let saved = saved.clone();
    edit(cx, scene, |area, window, cx| {
        if let Err(e) = area.load(saved, window, cx) {
            panic!("the area did not load: {e}");
        }
    });
}

/// Why the app walks a saved layout with its own code: the toolkit's restore keeps a stand-in
/// for a panel no builder answers to, and a builder registered for chats is asked for every
/// saved chat, a gone agent's too, and must hand back a panel.
#[gpui_kit::test]
fn load_keeps_an_unknown_panel_and_a_registered_builder_cannot_decline(cx: &mut TestAppContext) {
    let (mercury, venus) = (agent("Mercury"), agent("Venus"));
    let scene = area_scene(cx, &[&[&mercury, &venus]], SIZE);
    // Venus's tab is saved under an agent the shell does not hold: a gone agent.
    let gone = AgentId::new();
    let mut saved = cx.read(|cx| scene.area.read(cx).dump(cx));
    let Some(group) = saved.center.children.first_mut() else {
        panic!("the saved center has no group");
    };
    let Some(tab) = group.children.get_mut(1) else {
        panic!("the saved group has no second tab");
    };
    tab.info = PanelInfo::Panel(json!({ "agent": gone.0.to_string() }));

    // No builder answers to "Chat": each saved chat becomes a stand-in that keeps its state.
    load(cx, &scene, &saved);
    assert_eq!(text(cx, &scene), "[?*,?]", "stand-ins, which name no tab");
    let again = cx.read(|cx| scene.area.read(cx).dump(cx));
    let (mut before, mut after) = (Vec::new(), Vec::new());
    leaves(&saved.center, &mut before);
    leaves(&again.center, &mut after);
    assert_eq!(after, before, "the stand-in keeps the gone agent's tab");

    // A registered builder is asked for every saved chat, the gone agent's included.
    let services = scene
        .shell
        .read_with(cx, |shell, _| shell.services().clone());
    let asked = Rc::new(RefCell::new(Vec::new()));
    let sink = asked.clone();
    cx.update(|cx| {
        register_panel(cx, ChatPanel::NAME, move |context, window, cx| {
            let PanelInfo::Panel(info) = context.info() else {
                panic!("a chat's state is a panel's");
            };
            let Some(Ok(agent)) = info["agent"].as_str().map(str::parse::<AgentId>) else {
                panic!("a chat names its agent");
            };
            sink.borrow_mut().push(agent);
            let bar = cx.new(|cx| AgentBar::new(services.clone(), cx));
            let services = services.clone();
            panel_handle(cx.new(|cx| ChatPanel::new(agent, services, bar, window, cx)))
        });
    });
    load(cx, &scene, &saved);
    assert_eq!(*asked.borrow(), vec![mercury.id, gone]);
    assert_eq!(
        text(cx, &scene),
        "[Mercury*,?]",
        "the gone agent got a panel all the same"
    );
}
