//! The strip each group of the tabs' area draws: where its parts sit, each tab's colour, the
//! split and list buttons, what reaches the strip's actions, and the toolkit's tab drags and
//! drops through it. Chat panels in a test window beside an offline shell; the strip's actions
//! only record their calls. Headless: no daemon, no screen.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import would bring in
//! GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use common::steps::{click, disabled, frame, name_of, with_window};
use common::tab_groups::{describe, groups, panel_id, strip_scene, Recorded, StripScene};
use common::ui::{agent, painted_at};
use gpui_kit::component::dock::{InsertTarget, NodeId};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    point, px, AppContext as _, Background, Bounds, ElementId, Hsla, MouseButton, Pixels, Point,
    Role, TestAppContext,
};
use smithagents_app::theme_adapter::{agent_accent, srgb_to_hsla};
use smithagents_app::views::chat_panel::chat_panel_id;
use smithagents_app::views::tab_strip::{
    close_button_id, group_strip_id, list_button_id, split_button_id, strip_end_id, tab_accent_id,
    tab_id, tab_title_id, ALL_TABS, DROP_INDICATOR_ID, SPLIT_DISABLED, SPLIT_RIGHT,
    TAB_ACCENT_FADED, TAB_ACCENT_HEIGHT, TOGGLE_AGENTS_ID,
};
use smithagents_core::agent::Agent;

/// The area's window.
const SIZE: (f32, f32) = (900., 500.);

/// A test agent named `name` whose colour has the hue `hue`, so no two agents share a colour.
fn coloured(name: &str, hue: f32) -> Agent {
    let mut agent = agent(name);
    agent.color.h = hue;
    agent
}

/// The area's center as text.
fn text(cx: &TestAppContext, strip: &StripScene) -> String {
    cx.read(|cx| describe(&strip.scene.area, cx))
}

/// The center's group number `ix`, the left-most first.
fn group(cx: &TestAppContext, strip: &StripScene, ix: usize) -> NodeId {
    let found = cx.read(|cx| groups(&strip.scene.area, cx));
    let Some(node) = found.get(ix).copied() else {
        panic!("the area has {} groups, not {}", found.len(), ix + 1);
    };
    node
}

/// The calls the strip's actions recorded so far.
fn recorded(strip: &StripScene) -> Vec<Recorded> {
    strip.recorded.borrow().clone()
}

/// The bounds of `id` in a fresh frame, when it is drawn.
fn bounds_of(
    cx: &mut TestAppContext,
    strip: &StripScene,
    id: impl Into<ElementId>,
) -> Option<Bounds<Pixels>> {
    let id = id.into();
    with_window(cx, strip.scene.window, |window, _| {
        window.try_find(id).map(|found| found.bounds())
    })
}

/// The bounds of `id`, which is drawn.
fn bounds(cx: &mut TestAppContext, strip: &StripScene, id: impl Into<ElementId>) -> Bounds<Pixels> {
    let Some(found) = bounds_of(cx, strip, id) else {
        panic!("an element the test reads is not drawn");
    };
    found
}

/// Whether `inner` lies within `outer`, to half a pixel.
fn inside(inner: Bounds<Pixels>, outer: Bounds<Pixels>) -> bool {
    let slack = px(0.5);
    inner.left() >= outer.left() - slack
        && inner.right() <= outer.right() + slack
        && inner.top() >= outer.top() - slack
        && inner.bottom() <= outer.bottom() + slack
}

/// A point `fx`, `fy` of the way across `bounds`.
fn at(bounds: Bounds<Pixels>, fx: f32, fy: f32) -> Point<Pixels> {
    point(
        bounds.origin.x + bounds.size.width * fx,
        bounds.origin.y + bounds.size.height * fy,
    )
}

/// The accessible description of `id`, which for a button is its hover text.
fn description(
    cx: &mut TestAppContext,
    strip: &StripScene,
    id: impl Into<ElementId>,
) -> Option<String> {
    let id = id.into();
    with_window(cx, strip.scene.window, |window, _| {
        window.find(id).description().map(str::to_owned)
    })
}

/// The names of the open menu's items, top to bottom; none while no menu is open.
fn menu_items(cx: &mut TestAppContext, strip: &StripScene) -> Vec<String> {
    with_window(cx, strip.scene.window, |window, _| {
        if window.try_find("popup-menu").is_none() {
            return Vec::new();
        }
        window
            .within("popup-menu")
            .find_all_by_role(Role::MenuItem)
            .into_iter()
            .map(|item| item.label().unwrap_or_default().to_owned())
            .collect()
    })
}

/// Presses at `from` and moves to `to` in eight steps, holding the button.
fn press_and_move(
    cx: &mut TestAppContext,
    strip: &StripScene,
    from: Point<Pixels>,
    to: Point<Pixels>,
) {
    with_window(cx, strip.scene.window, |window, cx| {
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

/// Lets go of the held button at `at`, and lets the drop land.
fn release(cx: &mut TestAppContext, strip: &StripScene, at: Point<Pixels>) {
    with_window(cx, strip.scene.window, |window, cx| {
        window.pointer_up(at, MouseButton::Left, cx);
    });
    frame(cx, strip.scene.window);
}

/// Drags from `from` to `to`, and lets the drop land.
fn drag(cx: &mut TestAppContext, strip: &StripScene, from: Point<Pixels>, to: Point<Pixels>) {
    press_and_move(cx, strip, from, to);
    release(cx, strip, to);
}

/// Shows `agent`'s tab in its group, as an edit of the area.
fn show(cx: &mut TestAppContext, strip: &StripScene, agent: &Agent) {
    let Some(panel) = strip.scene.panels.get(&agent.id) else {
        panic!("the scene has no panel of {}", agent.name);
    };
    let (area, panel) = (strip.scene.area.clone(), panel_id(panel));
    cx.update_window(strip.scene.window.into(), |_, window, cx| {
        area.update(cx, |area, cx| area.select_panel(panel, window, cx));
    })
    .unwrap_or_else(|e| panic!("the area's window: {e}"));
    frame(cx, strip.scene.window);
}

#[gpui_kit::test]
fn each_group_draws_its_strip_with_the_split_button_pinned_right(cx: &mut TestAppContext) {
    let (mercury, venus, mars) = (agent("Mercury"), agent("Venus"), agent("Mars"));
    let strip = strip_scene(cx, &[&[&mercury, &venus], &[&mars]], SIZE);
    assert_eq!(text(cx, &strip), "H([Mercury*,Venus] | [Mars*])");
    let (first, second) = (group(cx, &strip, 0), group(cx, &strip, 1));

    for (node, shown) in [(first, &mercury), (second, &mars)] {
        let Some(split) = bounds_of(cx, &strip, split_button_id(node)) else {
            panic!("{}'s group draws a split button", shown.name);
        };
        let panel = bounds(cx, &strip, chat_panel_id(shown.id));
        let gap = (f32::from(split.right()) - f32::from(panel.right())).abs();
        assert!(
            gap <= 1.,
            "{}'s split button ends at its group's right edge: {gap}",
            shown.name
        );
    }
    for (node, tabs) in [(first, vec![&mercury, &venus]), (second, vec![&mars])] {
        let Some(row) = bounds_of(cx, &strip, group_strip_id(node)) else {
            panic!("each group draws its strip");
        };
        for agent in tabs {
            let tab = bounds_of(cx, &strip, tab_id(agent.id));
            assert!(
                tab.is_some_and(|tab| inside(tab, row)),
                "{}'s tab lies in its own group's strip",
                agent.name
            );
        }
    }

    let toggles = with_window(cx, strip.scene.window, |window, _| {
        window
            .find_all(TOGGLE_AGENTS_ID)
            .iter()
            .map(|found| found.bounds())
            .collect::<Vec<_>>()
    });
    assert_eq!(toggles.len(), 1, "one agents toggle in the whole area");
    let first_strip = bounds(cx, &strip, group_strip_id(first));
    assert!(
        inside(toggles[0], first_strip),
        "the toggle sits in the left-most group's strip"
    );
    let lists = with_window(cx, strip.scene.window, |window, _| {
        window.find_all_by_role(Role::TabList).len()
    });
    assert_eq!(lists, 2, "each group's tabs are one tab list");
}

#[gpui_kit::test]
fn each_tab_carries_its_agents_colour_as_a_top_border(cx: &mut TestAppContext) {
    let mercury = coloured("Mercury", 20.);
    let venus = coloured("Venus", 140.);
    let mars = coloured("Mars", 260.);
    let strip = strip_scene(cx, &[&[&mercury, &venus], &[&mars]], SIZE);
    assert_eq!(text(cx, &strip), "H([Mercury*,Venus] | [Mars*])");
    let accents: Vec<Hsla> = cx.read(|cx| {
        let services = strip.scene.shell.read(cx).services();
        let Some(native) = services.appearance.read(cx).native_theme() else {
            panic!("the shell has a theme");
        };
        [&mercury, &venus, &mars]
            .iter()
            .map(|agent| srgb_to_hsla(agent_accent(native, agent.color.h)))
            .collect()
    });
    assert!(
        accents[0] != accents[1] && accents[1] != accents[2],
        "three colours"
    );

    for ((agent, shown), accent) in [(&mercury, true), (&venus, false), (&mars, true)]
        .into_iter()
        .zip(accents)
    {
        let Some(border) = bounds_of(cx, &strip, tab_accent_id(agent.id)) else {
            panic!("{}'s tab draws its colour", agent.name);
        };
        let tab = bounds(cx, &strip, tab_id(agent.id));
        assert_eq!(
            border.top(),
            tab.top(),
            "{}'s colour runs along its top",
            agent.name
        );
        assert_eq!(
            border.size.width, tab.size.width,
            "{}'s colour spans its tab",
            agent.name
        );
        assert_eq!(border.size.height, TAB_ACCENT_HEIGHT);
        let painted = with_window(cx, strip.scene.window, |window, _| {
            painted_at(window, point(tab.left() + px(2.), tab.top() + px(1.)))
        });
        let expected = match shown {
            true => accent,
            false => accent.opacity(TAB_ACCENT_FADED),
        };
        assert_eq!(
            painted,
            Background::from(expected),
            "{}'s top border",
            agent.name
        );
    }
}

#[gpui_kit::test]
fn the_split_button_is_disabled_on_a_one_tab_group_and_says_why(cx: &mut TestAppContext) {
    let (mercury, venus, mars) = (agent("Mercury"), agent("Venus"), agent("Mars"));
    let strip = strip_scene(cx, &[&[&mercury, &venus], &[&mars]], SIZE);
    let window = strip.scene.window;
    let (first, second) = (group(cx, &strip, 0), group(cx, &strip, 1));

    // A button's hover text is its accessible description: the text of a tooltip itself is
    // not observable headlessly.
    assert_eq!(
        description(cx, &strip, split_button_id(second)).as_deref(),
        Some(SPLIT_DISABLED),
        "the one-tab group's button says why"
    );
    assert_eq!(
        description(cx, &strip, split_button_id(first)).as_deref(),
        Some(SPLIT_RIGHT),
        "the two-tab group's button says what it does"
    );
    for node in [first, second] {
        assert_eq!(
            name_of(cx, window, split_button_id(node)).as_deref(),
            Some(SPLIT_RIGHT)
        );
    }
    assert!(
        disabled(cx, window, split_button_id(second)),
        "one tab: disabled"
    );
    assert!(
        !disabled(cx, window, split_button_id(first)),
        "two tabs: enabled"
    );

    click(cx, window, split_button_id(second));
    assert!(recorded(&strip).is_empty(), "a disabled split does nothing");
    click(cx, window, split_button_id(first));
    assert_eq!(
        recorded(&strip),
        [Recorded::Split(mercury.id)],
        "the shown tab splits off"
    );
}

#[gpui_kit::test]
fn a_tab_click_a_close_and_the_toggle_reach_the_actions(cx: &mut TestAppContext) {
    let (mercury, venus, mars) = (agent("Mercury"), agent("Venus"), agent("Mars"));
    let strip = strip_scene(cx, &[&[&mercury, &venus], &[&mars]], SIZE);
    let window = strip.scene.window;
    let before = text(cx, &strip);
    assert_eq!(
        name_of(cx, window, tab_id(venus.id)).as_deref(),
        Some("Venus")
    );
    assert_eq!(
        name_of(cx, window, close_button_id(venus.id)).as_deref(),
        Some("Close Venus")
    );

    click(cx, window, tab_title_id(venus.id));
    assert_eq!(recorded(&strip), [Recorded::Select(venus.id)]);
    click(cx, window, close_button_id(venus.id));
    assert_eq!(
        recorded(&strip),
        [Recorded::Select(venus.id), Recorded::Close(venus.id)],
        "a close selects nothing"
    );
    click(cx, window, TOGGLE_AGENTS_ID);
    assert_eq!(
        recorded(&strip),
        [
            Recorded::Select(venus.id),
            Recorded::Close(venus.id),
            Recorded::Toggle
        ]
    );
    assert_eq!(text(cx, &strip), before, "the strip edits nothing itself");
}

#[gpui_kit::test]
fn dragging_a_tab_reorders_it_and_moves_it_to_another_strip(cx: &mut TestAppContext) {
    let (mercury, venus, mars) = (agent("Mercury"), agent("Venus"), agent("Mars"));
    let strip = strip_scene(cx, &[&[&mercury, &venus], &[&mars]], SIZE);

    let from = bounds(cx, &strip, tab_title_id(venus.id)).center();
    let onto = bounds(cx, &strip, tab_id(mercury.id)).center();
    drag(cx, &strip, from, onto);
    assert_eq!(text(cx, &strip), "H([Venus*,Mercury] | [Mars*])");
    assert_eq!(recorded(&strip), [Recorded::Drag(venus.id)]);

    let second = group(cx, &strip, 1);
    let from = bounds(cx, &strip, tab_title_id(mercury.id)).center();
    let onto = bounds(cx, &strip, strip_end_id(second)).center();
    drag(cx, &strip, from, onto);
    assert_eq!(text(cx, &strip), "H([Venus*] | [Mars,Mercury*])");
    assert_eq!(
        recorded(&strip),
        [Recorded::Drag(venus.id), Recorded::Drag(mercury.id)]
    );
}

#[gpui_kit::test]
fn dragging_a_tab_onto_a_content_edge_starts_a_group_beside_or_below(cx: &mut TestAppContext) {
    let (mercury, venus, mars) = (agent("Mercury"), agent("Venus"), agent("Mars"));
    let strip = strip_scene(cx, &[&[&mercury, &venus], &[&mars]], SIZE);
    let drop_target = cx.read(|cx| cx.theme().tokens.drop_target);

    let from = bounds(cx, &strip, tab_title_id(venus.id)).center();
    let content = bounds(cx, &strip, chat_panel_id(mars.id));
    let edge = at(content, 0.9, 0.5);
    press_and_move(cx, &strip, from, edge);
    let Some(indicator) = bounds_of(cx, &strip, DROP_INDICATOR_ID) else {
        panic!("a held tab over a content edge shows where it lands");
    };
    assert!(
        inside(indicator, content),
        "over the second group's content"
    );
    let painted = with_window(cx, strip.scene.window, |window, _| {
        painted_at(window, indicator.center())
    });
    assert_eq!(painted, Background::from(drop_target));
    release(cx, &strip, edge);
    assert_eq!(text(cx, &strip), "H([Mercury*] | [Mars*] | [Venus*])");
    assert_eq!(
        bounds_of(cx, &strip, DROP_INDICATOR_ID),
        None,
        "gone with the drop"
    );

    let from = bounds(cx, &strip, tab_title_id(mars.id)).center();
    let low = at(bounds(cx, &strip, chat_panel_id(mercury.id)), 0.5, 0.9);
    drag(cx, &strip, from, low);
    assert_eq!(text(cx, &strip), "H(V([Mercury*] / [Mars*]) | [Venus*])");
}

#[gpui_kit::test]
fn a_narrow_group_clips_scrolls_and_lists_its_tabs(cx: &mut TestAppContext) {
    let names = ["Mercury", "Venus", "Earth", "Jupiter", "Saturn", "Uranus"];
    let narrow: Vec<Agent> = names.iter().map(|name| agent(name)).collect();
    let (mars, ceres) = (agent("Mars"), agent("Ceres"));
    let first: Vec<&Agent> = narrow.iter().collect();
    let strip = strip_scene(cx, &[&first, &[&mars], &[&ceres]], SIZE);
    let window = strip.scene.window;

    // Shown from its first tab, the narrow group's tabs run on past its edge, under the next
    // group's tab: the group clips what it draws, so a press there reaches that tab alone.
    click(cx, window, tab_id(mars.id));
    assert_eq!(
        recorded(&strip),
        [Recorded::Select(mars.id)],
        "the narrow group's clip keeps the press off its own hidden tab"
    );

    show(cx, &strip, &narrow[5]);
    strip.recorded.borrow_mut().clear();
    assert_eq!(
        text(cx, &strip),
        "H([Mercury,Venus,Earth,Jupiter,Saturn,Uranus*] | [Mars*] | [Ceres*])"
    );
    let (g0, g1) = (group(cx, &strip, 0), group(cx, &strip, 1));
    assert!(
        bounds_of(cx, &strip, list_button_id(g0)).is_some(),
        "its tabs overflow"
    );
    assert_eq!(
        bounds_of(cx, &strip, list_button_id(g1)),
        None,
        "Mars's tab fits"
    );
    let shown = bounds(cx, &strip, tab_id(narrow[5].id));
    let row = bounds(cx, &strip, group_strip_id(g0));
    assert!(
        inside(shown, row),
        "the shown tab is scrolled into view: {shown:?} in {row:?}"
    );
    let split = bounds(cx, &strip, split_button_id(g0));
    assert!(
        inside(split, row),
        "the split button stays in its strip while the tabs overflow: {split:?} in {row:?}"
    );

    click(cx, window, tab_id(mars.id));
    assert_eq!(
        recorded(&strip),
        [Recorded::Select(mars.id)],
        "the narrow group's clip keeps the press off its own scrolled tabs"
    );

    assert_eq!(
        description(cx, &strip, list_button_id(g0)).as_deref(),
        Some(ALL_TABS)
    );
    assert_eq!(
        name_of(cx, window, list_button_id(g0)).as_deref(),
        Some(ALL_TABS)
    );

    click(cx, window, list_button_id(g0));
    let listed = menu_items(cx, &strip);
    assert_eq!(
        listed, names,
        "the list holds every tab of the group, in order"
    );
    with_window(cx, window, |window, cx| {
        let item = window
            .within("popup-menu")
            .find_by_label("Venus")
            .bounds()
            .center();
        window.pointer_down(item, MouseButton::Left, cx);
        window.pointer_up(item, MouseButton::Left, cx);
    });
    frame(cx, window);
    assert_eq!(
        recorded(&strip),
        [Recorded::Select(mars.id), Recorded::Select(narrow[1].id)]
    );
}

#[gpui_kit::test]
fn a_group_whose_tabs_first_overflow_keeps_its_shown_tab_in_view(cx: &mut TestAppContext) {
    let [mercury, venus, earth, jupiter, mars] =
        ["Mercury", "Venus", "Earth", "Jupiter", "Mars"].map(agent);
    let groups: [&[&Agent]; 3] = [&[&mercury, &venus], &[&earth, &jupiter], &[&mars]];
    let strip = strip_scene(cx, &groups, SIZE);
    let g0 = group(cx, &strip, 0);
    assert_eq!(
        bounds_of(cx, &strip, list_button_id(g0)),
        None,
        "Mercury's group fits"
    );

    // Earth joins Mercury's group and shows there: its row overflows for the first time.
    move_into(cx, &strip, &earth, g0);
    assert_eq!(
        text(cx, &strip),
        "H([Mercury,Venus,Earth*] | [Jupiter*] | [Mars*])"
    );
    let (shown, list) = with_window(cx, strip.scene.window, |window, _| {
        let list = window
            .try_find(list_button_id(g0))
            .map(|found| found.bounds());
        (window.find(tab_id(earth.id)).bounds(), list)
    });
    let Some(list) = list else {
        panic!("the list button shows once the tabs overflow");
    };
    assert!(
        shown.right() <= list.left() + px(0.5),
        "the shown tab lies in the row, left of the list button: {shown:?}, list at {list:?}"
    );
}

/// Moves `agent`'s tab to the end of `group`, shown there, as an edit of the area.
fn move_into(cx: &mut TestAppContext, strip: &StripScene, agent: &Agent, group: NodeId) {
    let Some(panel) = strip.scene.panels.get(&agent.id) else {
        panic!("the scene has no panel of {}", agent.name);
    };
    let (area, panel) = (strip.scene.area.clone(), panel_id(panel));
    let into = InsertTarget::Tabs {
        node: group,
        ix: None,
        activate: true,
    };
    cx.update_window(strip.scene.window.into(), |_, window, cx| {
        area.update(cx, |area, cx| area.move_panel(panel, into, window, cx));
    })
    .unwrap_or_else(|e| panic!("the area's window: {e}"));
    frame(cx, strip.scene.window);
}
