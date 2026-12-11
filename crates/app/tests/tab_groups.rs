//! The tabs' area in the real shell, driven by the model's open tabs: a tab opens in the group
//! last used and leaves the others' shown tabs alone, a close shows the tab before it in its
//! group, the active agent stays the shown tab of the group last used, the keyboard stays in a
//! drawn chat, and the center's rectangle is the active chat's. Groups are arranged with the
//! area's own moves, as a drop makes them. Headless, with the fake connection seam and no
//! daemon.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import would bring in
//! GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use common::steps::{click, frame, with_window};
use common::tab_groups::{open_tabs_shell, TabsShell};
use common::ui::agent;
use gpui_kit::base::Placement;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ElementId, Focusable as _, TestAppContext, Window};
use smithagents_app::model::Action;
use smithagents_app::view_models::center_rect;
use smithagents_app::views::center::{EMPTY_HINT_ID, TABS_AREA_ID};
use smithagents_app::views::chat::COMPOSER_INPUT_ID;
use smithagents_app::views::chat_panel::chat_content_id;
use smithagents_app::views::tab_strip::{group_strip_id, tab_id, tab_title_id, TOGGLE_AGENTS_ID};
use smithagents_center_host::PixelRect;
use smithagents_core::agent::Agent;

/// The four agents the tests open.
fn planets() -> [Agent; 4] {
    ["Mercury", "Venus", "Mars", "Ceres"].map(agent)
}

/// Presses `key` in the shell's window, then lets what it started run.
fn press(cx: &mut TestAppContext, shell: &TabsShell, key: &str) {
    with_window(cx, shell.window, |window, cx| window.press(key, cx));
    frame(cx, shell.window);
}

/// The element `id`'s painted bounds as the rectangle the web engine would be given.
fn rect_of(window: &Window, id: impl Into<ElementId>) -> PixelRect {
    let bounds = window.find(id).bounds();
    center_rect(
        bounds.origin.x.into(),
        bounds.origin.y.into(),
        bounds.size.width.into(),
        bounds.size.height.into(),
        window.scale_factor(),
    )
}

/// Whether the one agents toggle sits in the left-most group's strip, beside `agent`'s tab.
fn toggle_beside(cx: &mut TestAppContext, shell: &TabsShell, agent: &Agent) -> bool {
    let first = shell.group(cx, 0);
    with_window(cx, shell.window, |window, _| {
        let toggles = window.find_all(TOGGLE_AGENTS_ID).len();
        let strip = window.within(group_strip_id(first));
        toggles == 1
            && strip.try_find(TOGGLE_AGENTS_ID).is_some()
            && strip.try_find(tab_id(agent.id)).is_some()
    })
}

#[gpui_kit::test]
fn opening_tabs_fills_one_group_and_shows_the_last_opened(cx: &mut TestAppContext) {
    let [mercury, venus, ..] = planets();
    let shell = open_tabs_shell(cx, &[&mercury, &venus], &[&mercury, &venus]);
    assert_eq!(shell.text(cx), "[Mercury,Venus*]");
    assert_eq!(shell.active(cx), Some(venus.id));
}

#[gpui_kit::test]
fn opening_an_open_agent_shows_its_tab_and_adds_nothing(cx: &mut TestAppContext) {
    let [mercury, venus, ..] = planets();
    let shell = open_tabs_shell(cx, &[&mercury, &venus], &[&mercury, &venus]);
    shell.dispatch(cx, Action::OpenTab(mercury.id));
    assert_eq!(shell.text(cx), "[Mercury*,Venus]");
    assert_eq!(shell.active(cx), Some(mercury.id));
}

#[gpui_kit::test]
fn a_new_tab_opens_in_the_last_used_group_and_leaves_the_others_shown(cx: &mut TestAppContext) {
    let [mercury, venus, mars, ceres] = planets();
    let all = [&mercury, &venus, &mars, &ceres];
    let shell = open_tabs_shell(cx, &all, &[&mercury, &venus]);
    shell.split(cx, &venus, 0, Placement::Right);
    shell.dispatch(cx, Action::OpenTab(venus.id));
    assert_eq!(shell.text(cx), "H([Mercury*] | [Venus*])");

    shell.dispatch(cx, Action::OpenTab(mars.id));
    assert_eq!(shell.text(cx), "H([Mercury*] | [Venus,Mars*])");
    assert_eq!(shell.active(cx), Some(mars.id));

    shell.dispatch(cx, Action::OpenTab(mercury.id));
    shell.dispatch(cx, Action::OpenTab(ceres.id));
    assert_eq!(shell.text(cx), "H([Mercury,Ceres*] | [Venus,Mars*])");
    assert_eq!(shell.active(cx), Some(ceres.id));
}

#[gpui_kit::test]
fn closing_the_shown_tab_shows_the_tab_before_in_its_group(cx: &mut TestAppContext) {
    let [mercury, venus, mars, ceres] = planets();
    let all = [&mercury, &venus, &mars, &ceres];
    let shell = open_tabs_shell(cx, &all, &all);
    shell.split(cx, &ceres, 0, Placement::Right);
    shell.dispatch(cx, Action::OpenTab(venus.id));
    assert_eq!(shell.text(cx), "H([Mercury,Venus*,Mars] | [Ceres*])");
    assert_eq!(shell.active(cx), Some(venus.id));

    shell.dispatch(cx, Action::CloseTab(venus.id));
    assert_eq!(shell.text(cx), "H([Mercury*,Mars] | [Ceres*])");
    assert_eq!(shell.active(cx), Some(mercury.id));
}

#[gpui_kit::test]
fn closing_a_groups_last_tab_closes_it_and_the_first_groups_shown_tab_is_active(
    cx: &mut TestAppContext,
) {
    let [mercury, venus, ..] = planets();
    let shell = open_tabs_shell(cx, &[&mercury, &venus], &[&mercury, &venus]);
    shell.split(cx, &venus, 0, Placement::Right);
    assert_eq!(shell.text(cx), "H([Mercury*] | [Venus*])");
    assert_eq!(shell.active(cx), Some(venus.id));

    press(cx, &shell, "cmd-w");
    assert_eq!(shell.text(cx), "[Mercury*]");
    assert_eq!(shell.active(cx), Some(mercury.id));
}

#[gpui_kit::test]
fn an_agent_closing_in_a_group_not_last_used_keeps_the_active_agent(cx: &mut TestAppContext) {
    let [mercury, venus, mars, _] = planets();
    let shell = open_tabs_shell(cx, &[&mercury, &venus, &mars], &[&mercury, &venus]);
    shell.split(cx, &venus, 0, Placement::Right);
    shell.dispatch(cx, Action::OpenTab(mars.id));
    shell.dispatch(cx, Action::OpenTab(mercury.id));
    assert_eq!(shell.text(cx), "H([Mercury*] | [Venus,Mars*])");
    assert_eq!(shell.active(cx), Some(mercury.id));

    // The daemon's next snapshot no longer holds Mars: the agent closed.
    shell.dispatch(
        cx,
        Action::Snapshot {
            agents: vec![mercury.clone(), venus.clone()],
            repos: Vec::new(),
            latest_seq: 2,
        },
    );
    assert_eq!(shell.text(cx), "H([Mercury*] | [Venus*])");
    assert_eq!(shell.active(cx), Some(mercury.id));
}

#[gpui_kit::test]
fn the_last_close_leaves_the_empty_center_with_the_toggle_and_the_hint(cx: &mut TestAppContext) {
    let [mercury, venus, ..] = planets();
    let shell = open_tabs_shell(cx, &[&mercury, &venus], &[&mercury, &venus]);
    shell.split(cx, &venus, 0, Placement::Right);
    for agent in [&mercury, &venus] {
        shell.dispatch(cx, Action::CloseTab(agent.id));
    }
    assert_eq!(shell.text(cx), "");

    let painted = with_window(cx, shell.window, |window, _| {
        assert!(window.find(EMPTY_HINT_ID).visible(), "the hint shows");
        let toggles = window.find_all(TOGGLE_AGENTS_ID).len();
        assert_eq!(toggles, 1, "the center draws the agents toggle once");
        rect_of(window, TABS_AREA_ID)
    });
    assert_eq!(
        shell.center_rect(cx),
        Some(painted),
        "with no tab open the rectangle is the whole tabs' area"
    );
}

#[gpui_kit::test]
fn the_center_rect_is_the_active_chats_content(cx: &mut TestAppContext) {
    let [mercury, venus, ..] = planets();
    let shell = open_tabs_shell(cx, &[&mercury, &venus], &[&mercury, &venus]);
    shell.split(cx, &venus, 0, Placement::Right);
    assert_eq!(shell.text(cx), "H([Mercury*] | [Venus*])");
    assert_eq!(shell.active(cx), Some(venus.id));
    let at_venus = with_window(cx, shell.window, |window, _| {
        rect_of(window, chat_content_id(venus.id))
    });
    assert_eq!(shell.center_rect(cx), Some(at_venus), "Venus's chat");

    shell.dispatch(cx, Action::OpenTab(mercury.id));
    let at_mercury = with_window(cx, shell.window, |window, _| {
        rect_of(window, chat_content_id(mercury.id))
    });
    assert_ne!(at_mercury, at_venus, "the two chats lie side by side");
    assert_eq!(shell.center_rect(cx), Some(at_mercury), "Mercury's chat");
}

#[gpui_kit::test]
fn the_toggle_sits_in_the_left_most_group_only(cx: &mut TestAppContext) {
    let [mercury, venus, ..] = planets();
    let shell = open_tabs_shell(cx, &[&mercury, &venus], &[&mercury, &venus]);
    shell.split(cx, &venus, 0, Placement::Right);
    assert_eq!(shell.text(cx), "H([Mercury*] | [Venus*])");
    assert!(toggle_beside(cx, &shell, &mercury), "in Mercury's group");

    shell.split(cx, &venus, 0, Placement::Left);
    assert_eq!(shell.text(cx), "H([Venus*] | [Mercury*])");
    assert!(toggle_beside(cx, &shell, &venus), "in Venus's group");
}

#[gpui_kit::test]
fn a_renamed_agent_redraws_its_tab(cx: &mut TestAppContext) {
    let [mercury, venus, ..] = planets();
    let shell = open_tabs_shell(cx, &[&mercury, &venus], &[&mercury, &venus]);
    let opened = shell.panel(cx, &mercury);
    let mut hermes = mercury.clone();
    hermes.name = "Hermes".into();

    shell.dispatch(
        cx,
        Action::Snapshot {
            agents: vec![hermes, venus.clone()],
            repos: Vec::new(),
            latest_seq: 2,
        },
    );
    // A tab's title is its accessibility label.
    let title = with_window(cx, shell.window, |window, _| {
        window.find(tab_id(mercury.id)).label().map(str::to_owned)
    });
    assert_eq!(title.as_deref(), Some("Hermes"));
    assert_eq!(shell.text(cx), "[Hermes,Venus*]", "nothing moved");
    assert_eq!(shell.panel(cx, &mercury), opened, "the tab stayed open");
}

#[gpui_kit::test]
fn a_tab_click_then_cmd_w_closes_that_tab_and_the_next_cmd_w_the_next(cx: &mut TestAppContext) {
    let [mercury, venus, mars, _] = planets();
    let three = [&mercury, &venus, &mars];
    let shell = open_tabs_shell(cx, &three, &three);
    assert_eq!(shell.text(cx), "[Mercury,Venus,Mars*]");

    click(cx, shell.window, tab_title_id(venus.id));
    assert_eq!(shell.text(cx), "[Mercury,Venus*,Mars]");
    press(cx, &shell, "cmd-w");
    assert_eq!(shell.text(cx), "[Mercury*,Mars]");
    press(cx, &shell, "cmd-w");
    assert_eq!(shell.text(cx), "[Mars*]");

    let panel = shell.panel(cx, &mars);
    let focused = with_window(cx, shell.window, |window, cx| {
        panel.read(cx).focus_handle(cx).contains_focused(window, cx)
    });
    assert!(focused, "the keyboard is in Mars's chat");
}

#[gpui_kit::test]
fn cmd_w_twice_from_inside_a_chat_closes_two_tabs(cx: &mut TestAppContext) {
    let [mercury, venus, mars, _] = planets();
    let three = [&mercury, &venus, &mars];
    let shell = open_tabs_shell(cx, &three, &three);
    assert_eq!(shell.text(cx), "[Mercury,Venus,Mars*]");

    with_window(cx, shell.window, |window, cx| {
        window
            .within(chat_content_id(mars.id))
            .click(COMPOSER_INPUT_ID, cx);
    });
    frame(cx, shell.window);
    press(cx, &shell, "cmd-w");
    assert_eq!(shell.text(cx), "[Mercury,Venus*]");
    press(cx, &shell, "cmd-w");
    assert_eq!(shell.text(cx), "[Mercury*]");
}
