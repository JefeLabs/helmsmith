//! The tabs' area in the real shell, driven by the model's open tabs: a tab opens in the group
//! last used and leaves the others' shown tabs alone, a close shows the tab before it in its
//! group, the active agent stays the shown tab of the group last used, the keyboard stays in a
//! drawn chat, and the center's rectangle is the active chat's. The other way, a tab dropped
//! with the pointer, a group's split button and a press in a chat make their agent the active
//! one, so its group is the one last used, and the group a shown tab left shows the tab before
//! it. Some groups are arranged with the area's own moves, as a drop makes them. Headless, with
//! the fake connection seam and no daemon.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import would bring in
//! GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use common::panes::chat;
use common::steps::{click, frame, with_window};
use common::tab_groups::{at, drag, open_tabs_shell, open_tabs_shell_with, panel_id, TabsShell};
use common::ui::agent;
use gpui_kit::base::Placement;
use gpui_kit::component::dock::InsertTarget;
use gpui_kit::component::input::TextareaState;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ElementId, Entity, Focusable as _, Pixels, Point, TestAppContext, Window};
use helmsmith_center_host::PixelRect;
use helmsmith_desktop_app::app::model::{Action, CenterTab};
use helmsmith_desktop_app::app::shell::ShellOptions;
use helmsmith_desktop_app::app::view_models::center_rect;
use helmsmith_desktop_app::app::views::center::{EMPTY_HINT_ID, TABS_AREA_ID};
use helmsmith_desktop_app::app::views::chat::COMPOSER_INPUT_ID;
use helmsmith_desktop_app::app::views::chat_panel::{chat_content_id, chat_panel_id};
use helmsmith_desktop_app::app::views::tab_strip::{
    group_strip_id, list_button_id, split_button_id, strip_end_id, tab_id, tab_title_id,
    TOGGLE_AGENTS_ID,
};
use helmsmith_protocol::agent::Agent;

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

    shell.dispatch(cx, Action::CloseTab(CenterTab::Chat(venus.id)));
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
        shell.dispatch(cx, Action::CloseTab(CenterTab::Chat(agent.id)));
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
    // A tab's title is its accessibility label. The title drawn as plain text leaves no record
    // a test can read; only the kit's text components record theirs.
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

/// Clicks the box of `agent`'s chat, as the person does to type in it.
fn click_composer(cx: &mut TestAppContext, shell: &TabsShell, agent: &Agent) {
    with_window(cx, shell.window, |window, cx| {
        window
            .within(chat_content_id(agent.id))
            .click(COMPOSER_INPUT_ID, cx);
    });
    frame(cx, shell.window);
}

/// Drags `agent`'s tab by its title to `to`, and lets the drop land.
fn drag_tab(cx: &mut TestAppContext, shell: &TabsShell, agent: &Agent, to: Point<Pixels>) {
    let from = shell.bounds(cx, tab_title_id(agent.id)).center();
    drag(cx, shell.window, from, to);
}

#[gpui_kit::test]
fn a_tab_dropped_on_another_strip_is_shown_there_and_its_group_is_last_used(
    cx: &mut TestAppContext,
) {
    let [mercury, venus, mars, ceres] = planets();
    let all = [&mercury, &venus, &mars, &ceres];
    let shell = open_tabs_shell(cx, &all, &[&mercury, &venus, &mars]);
    shell.split(cx, &mars, 0, Placement::Right);
    assert_eq!(shell.text(cx), "H([Mercury,Venus*] | [Mars*])");
    assert_eq!(shell.active(cx), Some(mars.id));

    let end = shell.bounds(cx, strip_end_id(shell.group(cx, 1))).center();
    drag_tab(cx, &shell, &venus, end);
    assert_eq!(shell.text(cx), "H([Mercury*] | [Mars,Venus*])");
    assert_eq!(shell.active(cx), Some(venus.id), "the dropped tab's agent");

    shell.dispatch(cx, Action::OpenTab(ceres.id));
    assert_eq!(shell.text(cx), "H([Mercury*] | [Mars,Venus,Ceres*])");
}

#[gpui_kit::test]
fn a_drop_on_a_content_edge_starts_a_group_and_stacking_is_allowed(cx: &mut TestAppContext) {
    let [mercury, venus, mars, _] = planets();
    let three = [&mercury, &venus, &mars];
    let shell = open_tabs_shell(cx, &three, &three);
    shell.dispatch(cx, Action::OpenTab(venus.id));
    assert_eq!(shell.text(cx), "[Mercury,Venus*,Mars]");

    let low = at(shell.bounds(cx, chat_panel_id(venus.id)), 0.5, 0.9);
    drag_tab(cx, &shell, &mars, low);
    assert_eq!(shell.text(cx), "V([Mercury,Venus*] / [Mars*])");
    assert_eq!(shell.active(cx), Some(mars.id), "the dropped tab's agent");
}

#[gpui_kit::test]
fn the_split_button_moves_the_shown_tab_right_and_its_group_shows_the_tab_before(
    cx: &mut TestAppContext,
) {
    let [mercury, venus, mars, _] = planets();
    let three = [&mercury, &venus, &mars];
    let shell = open_tabs_shell(cx, &three, &three);
    assert_eq!(shell.text(cx), "[Mercury,Venus,Mars*]");

    click_composer(cx, &shell, &mars);
    click(cx, shell.window, split_button_id(shell.group(cx, 0)));
    assert_eq!(shell.text(cx), "H([Mercury,Venus*] | [Mars*])");
    assert_eq!(shell.active(cx), Some(mars.id));
    assert!(
        holds_keyboard(cx, &shell, &mars),
        "the keyboard is in Mars's chat"
    );
    let center = shell.bounds(cx, TABS_AREA_ID).size.width;
    for ix in 0..2 {
        let width = shell
            .bounds(cx, group_strip_id(shell.group(cx, ix)))
            .size
            .width;
        let off = (f32::from(width) - f32::from(center) / 2.).abs();
        assert!(
            off <= 1.,
            "group {ix} takes half the center: {width:?} of {center:?}"
        );
    }
}

#[gpui_kit::test]
fn the_split_button_hands_the_keyboard_in_the_area_to_the_chat_it_moved(cx: &mut TestAppContext) {
    let [mercury, venus, mars, _] = planets();
    let three = [&mercury, &venus, &mars];
    let shell = open_tabs_shell(cx, &three, &three);
    shell.split(cx, &mercury, 0, Placement::Right);
    shell.dispatch(cx, Action::OpenTab(mars.id));
    assert_eq!(shell.text(cx), "H([Venus,Mars*] | [Mercury*])");
    assert_eq!(shell.active(cx), Some(mars.id));

    // The keyboard is in Mercury's box, reached without a press; Mars, already the active
    // agent, is split off, so no change of the active agent moves the keyboard.
    focus_composer(cx, &shell, &mercury);
    assert_eq!(shell.active(cx), Some(mars.id));
    click(cx, shell.window, split_button_id(shell.group(cx, 0)));
    assert_eq!(shell.text(cx), "H([Venus*] | [Mars*] | [Mercury*])");
    assert_eq!(shell.active(cx), Some(mars.id));
    assert!(
        holds_keyboard(cx, &shell, &mars),
        "the keyboard is in Mars's chat"
    );
}

#[gpui_kit::test]
fn a_tab_leaving_the_middle_of_its_group_leaves_the_tab_before_shown(cx: &mut TestAppContext) {
    let [mercury, venus, mars, ceres] = planets();
    let all = [&mercury, &venus, &mars, &ceres];
    // Wide enough for the first group's two tabs once it is split twice.
    let shell = open_tabs_shell_with(cx, ShellOptions::default(), (1800., 800.), &all, &all);
    shell.split(cx, &ceres, 0, Placement::Right);
    shell.show(cx, &venus);
    assert_eq!(shell.text(cx), "H([Mercury,Venus*,Mars] | [Ceres*])");
    assert_eq!(shell.active(cx), Some(ceres.id));

    // The split button of a group not last used: the new group is the last used.
    click(cx, shell.window, split_button_id(shell.group(cx, 0)));
    assert_eq!(shell.text(cx), "H([Mercury*,Mars] | [Venus*] | [Ceres*])");
    assert_eq!(shell.active(cx), Some(venus.id));

    // Venus back between Mercury and Mars, dropped on Mars's tab; then Ceres's group used again.
    let first = shell.group(cx, 0);
    let fits = shell.try_bounds(cx, list_button_id(first)).is_none();
    assert!(fits, "the first group's tabs all show");
    let onto = shell.bounds(cx, tab_id(mars.id)).center();
    drag_tab(cx, &shell, &venus, onto);
    assert_eq!(shell.text(cx), "H([Mercury,Venus*,Mars] | [Ceres*])");
    shell.dispatch(cx, Action::OpenTab(ceres.id));

    // A drop from a group not last used.
    let end = shell.bounds(cx, strip_end_id(shell.group(cx, 1))).center();
    drag_tab(cx, &shell, &venus, end);
    assert_eq!(shell.text(cx), "H([Mercury*,Mars] | [Ceres,Venus*])");
    assert_eq!(shell.active(cx), Some(venus.id));
}

#[gpui_kit::test]
fn a_click_into_a_chat_marks_its_group_last_used(cx: &mut TestAppContext) {
    let [mercury, venus, mars, _] = planets();
    let shell = open_tabs_shell(cx, &[&mercury, &venus, &mars], &[&mercury, &venus]);
    shell.split(cx, &venus, 0, Placement::Right);
    assert_eq!(shell.text(cx), "H([Mercury*] | [Venus*])");
    assert_eq!(shell.active(cx), Some(venus.id));

    click(cx, shell.window, chat_content_id(mercury.id));
    assert_eq!(
        shell.active(cx),
        Some(mercury.id),
        "a press in Mercury's chat"
    );

    shell.dispatch(cx, Action::OpenTab(mars.id));
    assert_eq!(shell.text(cx), "H([Mercury,Mars*] | [Venus*])");
}

#[gpui_kit::test]
fn closing_the_focused_tab_never_makes_the_tab_after_it_active(cx: &mut TestAppContext) {
    let [mercury, venus, mars, ceres] = planets();
    let all = [&mercury, &venus, &mars, &ceres];
    let shell = open_tabs_shell(cx, &all, &all);
    // An active window, so a move of the keyboard is told to those who listen for it.
    with_window(cx, shell.window, |window, _| window.activate_window());
    cx.run_until_parked();
    shell.split(cx, &ceres, 0, Placement::Right);
    shell.show(cx, &venus);
    assert_eq!(shell.text(cx), "H([Mercury,Venus*,Mars] | [Ceres*])");
    assert_eq!(shell.active(cx), Some(ceres.id));

    click_composer(cx, &shell, &venus);
    press(cx, &shell, "cmd-w");
    assert_eq!(shell.text(cx), "H([Mercury*,Mars] | [Ceres*])");
    // The toolkit hands the keyboard to Mars, the tab after the closed one, but Mars is hidden
    // in the same pass and the model picks Mercury by itself: here this last check holds by
    // construction. That a focus change alone never makes an agent active is shown where the
    // keyboard reaches a drawn chat without a press (`a_model_change_that_moves_no_tab..`).
    cx.run_until_parked();
    frame(cx, shell.window);
    frame(cx, shell.window);
    assert_eq!(shell.active(cx), Some(mercury.id));
}

/// Moves `agent`'s tab last into the group at `ix`, showing it, as a drop would; the model is
/// not told.
fn move_into(cx: &mut TestAppContext, shell: &TabsShell, agent: &Agent, ix: usize) {
    let (moved, node) = (panel_id(&shell.panel(cx, agent)), shell.group(cx, ix));
    shell.edit(cx, |area, window, cx| {
        let last = InsertTarget::Tabs {
            node,
            ix: None,
            activate: true,
        };
        area.move_panel(moved, last, window, cx);
    });
}

/// Whether the keyboard is in `agent`'s chat.
fn holds_keyboard(cx: &mut TestAppContext, shell: &TabsShell, agent: &Agent) -> bool {
    let panel = shell.panel(cx, agent);
    with_window(cx, shell.window, |window, cx| {
        panel.read(cx).focus_handle(cx).contains_focused(window, cx)
    })
}

/// Puts the keyboard in the box of `agent`'s chat without a press, and draws; the box.
fn focus_composer(
    cx: &mut TestAppContext,
    shell: &TabsShell,
    agent: &Agent,
) -> Entity<TextareaState> {
    let composer = shell.shell.read_with(cx, |shell, cx| {
        let chat = chat(shell.center_panel().read(cx), agent.id, cx);
        chat.map(|chat| chat.read(cx).composer().clone())
    });
    let Some(composer) = composer else {
        panic!("{}'s tab has a chat", agent.name);
    };
    with_window(cx, shell.window, |window, cx| {
        composer.update(cx, |state, cx| state.focus(window, cx));
    });
    frame(cx, shell.window);
    composer
}

/// Whether the keyboard is in `composer`.
fn typing_in(cx: &mut TestAppContext, shell: &TabsShell, composer: &Entity<TextareaState>) -> bool {
    with_window(cx, shell.window, |window, cx| {
        composer.read(cx).focus_handle(cx).is_focused(window)
    })
}

#[gpui_kit::test]
fn a_model_change_that_moves_no_tab_leaves_the_keyboard_where_it_is(cx: &mut TestAppContext) {
    let [mercury, venus, mars, _] = planets();
    let three = [&mercury, &venus, &mars];
    let shell = open_tabs_shell(cx, &three, &[&mercury, &venus]);
    // An active window, so a move of the keyboard is told to those who listen for it.
    with_window(cx, shell.window, |window, _| window.activate_window());
    cx.run_until_parked();
    shell.split(cx, &venus, 0, Placement::Right);
    assert_eq!(shell.text(cx), "H([Mercury*] | [Venus*])");
    assert_eq!(shell.active(cx), Some(venus.id));

    // The keyboard reaches Mercury's box without a press, so Venus stays the active agent.
    let composer = focus_composer(cx, &shell, &mercury);
    assert_eq!(shell.active(cx), Some(venus.id));

    // The daemon's next snapshot holds the same agents.
    let agents = three.map(Agent::clone).to_vec();
    let snapshot = Action::Snapshot {
        agents,
        repos: Vec::new(),
        latest_seq: 2,
    };
    shell.dispatch(cx, snapshot);
    assert!(
        typing_in(cx, &shell, &composer),
        "the keyboard stays in Mercury's box"
    );
}

#[gpui_kit::test]
fn a_hidden_tab_closed_by_the_daemon_leaves_the_keyboard_where_it_is(cx: &mut TestAppContext) {
    let [mercury, venus, mars, ceres] = planets();
    let all = [&mercury, &venus, &mars, &ceres];
    let shell = open_tabs_shell(cx, &all, &all);
    shell.split(cx, &ceres, 0, Placement::Right);
    assert_eq!(shell.text(cx), "H([Mercury,Venus,Mars*] | [Ceres*])");
    assert_eq!(shell.active(cx), Some(ceres.id));

    // The keyboard reaches Mars's box, in the group not last used, without a press.
    let composer = focus_composer(cx, &shell, &mars);
    assert_eq!(shell.active(cx), Some(ceres.id));

    // The daemon's next snapshot no longer holds Venus, a hidden tab of Mars's group.
    let snapshot = Action::Snapshot {
        agents: vec![mercury.clone(), mars.clone(), ceres.clone()],
        repos: Vec::new(),
        latest_seq: 2,
    };
    shell.dispatch(cx, snapshot);
    assert_eq!(shell.text(cx), "H([Mercury,Mars*] | [Ceres*])");
    assert_eq!(shell.active(cx), Some(ceres.id));
    assert!(
        typing_in(cx, &shell, &composer),
        "the keyboard stays in Mars's box"
    );
}

#[gpui_kit::test]
fn closing_the_active_tab_of_a_later_group_activates_the_tab_it_shows_next(
    cx: &mut TestAppContext,
) {
    let [mercury, venus, mars, ceres] = planets();
    let all = [&mercury, &venus, &mars, &ceres];
    let shell = open_tabs_shell(cx, &all, &all);
    shell.split(cx, &mars, 0, Placement::Right);
    move_into(cx, &shell, &venus, 1);
    assert_eq!(shell.text(cx), "H([Mercury,Ceres*] | [Mars,Venus*])");
    shell.dispatch(cx, Action::OpenTab(venus.id));

    // The model alone would make Mercury, the tab opened before Venus, the active one.
    shell.dispatch(cx, Action::CloseTab(CenterTab::Chat(venus.id)));
    assert_eq!(shell.text(cx), "H([Mercury,Ceres*] | [Mars*])");
    assert_eq!(shell.active(cx), Some(mars.id));
}

#[gpui_kit::test]
fn closing_the_last_tab_of_a_later_group_activates_the_first_groups_shown_tab(
    cx: &mut TestAppContext,
) {
    let [mercury, venus, mars, ceres] = planets();
    let all = [&mercury, &venus, &mars, &ceres];
    let shell = open_tabs_shell(cx, &all, &all);
    shell.split(cx, &venus, 0, Placement::Right);
    shell.dispatch(cx, Action::OpenTab(ceres.id));
    shell.dispatch(cx, Action::OpenTab(venus.id));
    assert_eq!(shell.text(cx), "H([Mercury,Mars,Ceres*] | [Venus*])");

    // The model alone would make Mercury, the tab opened before Venus, the active one.
    shell.dispatch(cx, Action::CloseTab(CenterTab::Chat(venus.id)));
    assert_eq!(shell.text(cx), "[Mercury,Mars,Ceres*]");
    assert_eq!(shell.active(cx), Some(ceres.id));
}

#[gpui_kit::test]
fn the_keyboard_goes_to_the_tab_its_group_shows_after_a_close(cx: &mut TestAppContext) {
    let [mercury, venus, mars, ceres] = planets();
    let all = [&mercury, &venus, &mars, &ceres];
    let shell = open_tabs_shell(cx, &all, &[&mercury, &ceres, &venus, &mars]);
    shell.split(cx, &ceres, 0, Placement::Right);
    shell.dispatch(cx, Action::OpenTab(venus.id));
    assert_eq!(shell.text(cx), "H([Mercury,Venus*,Mars] | [Ceres*])");

    // The model makes Ceres, opened before Venus, the active one; Venus's group shows
    // Mercury, and the toolkit hands the keyboard to Mars, the tab after Venus.
    click_composer(cx, &shell, &venus);
    press(cx, &shell, "cmd-w");
    assert_eq!(shell.text(cx), "H([Mercury*,Mars] | [Ceres*])");
    assert_eq!(shell.active(cx), Some(mercury.id));
    assert!(
        holds_keyboard(cx, &shell, &mercury),
        "the keyboard is in Mercury's chat"
    );
}

/// The name of the active agent among `agents`, after each of `keys` is pressed in turn.
fn actives_after(
    cx: &mut TestAppContext,
    shell: &TabsShell,
    agents: &[&Agent],
    keys: &[&str],
) -> Vec<String> {
    let mut names = Vec::new();
    for key in keys {
        press(cx, shell, key);
        let active = shell.active(cx);
        let name = agents
            .iter()
            .find(|agent| Some(agent.id) == active)
            .map_or("none", |agent| agent.name.as_str());
        names.push(name.to_owned());
    }
    names
}

#[gpui_kit::test]
fn ctrl_tab_goes_to_the_next_tab_on_screen_after_a_drag(cx: &mut TestAppContext) {
    let [mercury, venus, mars, ceres] = planets();
    let all = [&mercury, &venus, &mars, &ceres];
    let shell = open_tabs_shell(cx, &all, &[&mercury, &venus, &mars]);
    let onto = shell.bounds(cx, tab_id(mercury.id)).center();
    drag_tab(cx, &shell, &venus, onto);
    assert_eq!(shell.text(cx), "[Venus*,Mercury,Mars]");
    assert_eq!(
        actives_after(cx, &shell, &all, &["ctrl-tab", "ctrl-tab", "ctrl-tab"]),
        ["Mercury", "Mars", "Venus"],
        "the tab to the right, wrapping round"
    );
    assert_eq!(
        actives_after(cx, &shell, &all, &["ctrl-shift-tab"]),
        ["Mars"],
        "the tab to the left, wrapping round"
    );
}

#[gpui_kit::test]
fn ctrl_tab_goes_on_to_the_next_groups_tabs(cx: &mut TestAppContext) {
    let [mercury, venus, mars, ceres] = planets();
    let all = [&mercury, &venus, &mars, &ceres];
    let shell = open_tabs_shell(cx, &all, &[&mercury, &venus]);
    shell.split(cx, &venus, 0, Placement::Right);
    for agent in [&venus, &mars, &mercury, &ceres] {
        shell.dispatch(cx, Action::OpenTab(agent.id));
    }
    assert_eq!(shell.text(cx), "H([Mercury,Ceres*] | [Venus,Mars*])");
    assert_eq!(
        actives_after(cx, &shell, &all, &["ctrl-tab", "ctrl-tab", "ctrl-tab"]),
        ["Venus", "Mars", "Mercury"],
        "the last tab of a group is followed by the next group's first"
    );
    assert_eq!(
        actives_after(cx, &shell, &all, &["ctrl-shift-tab"]),
        ["Mars"]
    );
}

/// After each of `keys` is pressed in turn, the active agent twice, by name: as the model holds
/// it, and as the window paints it, that is, the agent among `agents` whose chat content, in a
/// fresh frame, is the rectangle the center gives the web engine. Only the active agent's chat
/// gives it, and only while its group shows it.
fn steps_after(
    cx: &mut TestAppContext,
    shell: &TabsShell,
    agents: &[&Agent],
    keys: &[&str],
) -> Vec<(String, String)> {
    let mut steps = Vec::new();
    for key in keys {
        for name in actives_after(cx, shell, agents, &[key]) {
            steps.push((name, painted_active(cx, shell, agents)));
        }
    }
    steps
}

/// The agent among `agents` whose chat content, in a fresh frame, is the center's rectangle.
fn painted_active(cx: &mut TestAppContext, shell: &TabsShell, agents: &[&Agent]) -> String {
    let state = shell.state.clone();
    with_window(cx, shell.window, |window, cx| {
        let center = state.read(cx).center_rect();
        agents
            .iter()
            .find(|agent| {
                let content = chat_content_id(agent.id);
                window.try_find(content.clone()).is_some()
                    && Some(rect_of(window, content)) == center
            })
            .map_or("none", |agent| agent.name.as_str())
            .to_owned()
    })
}

/// A step of [`steps_after`]: `name` active in the model and in the window.
fn step(name: &str) -> (String, String) {
    (name.to_owned(), name.to_owned())
}

// The tabs of each arrangement below are opened in an order other than the one they are drawn
// in, so a Ctrl-Tab that went in the order the tabs were opened would go elsewhere.

#[gpui_kit::test]
fn ctrl_tab_goes_down_a_column(cx: &mut TestAppContext) {
    let [mercury, venus, mars, ceres] = planets();
    let all = [&mercury, &venus, &mars, &ceres];
    let shell = open_tabs_shell(cx, &all, &[&mercury, &mars, &venus]);
    shell.split(cx, &venus, 0, Placement::Bottom);
    shell.split(cx, &mars, 1, Placement::Bottom);
    shell.dispatch(cx, Action::OpenTab(mercury.id));
    let column = "V([Mercury*] / [Venus*] / [Mars*])";
    assert_eq!(shell.text(cx), column);
    assert_eq!(shell.active(cx), Some(mercury.id));

    assert_eq!(
        steps_after(cx, &shell, &all, &["ctrl-tab", "ctrl-tab", "ctrl-tab"]),
        [step("Venus"), step("Mars"), step("Mercury")],
        "top to bottom, then round to the top"
    );
    assert_eq!(
        steps_after(cx, &shell, &all, &["ctrl-shift-tab", "ctrl-shift-tab"]),
        [step("Mars"), step("Venus")],
        "back from the top round to the bottom, then up one"
    );
    assert_eq!(shell.text(cx), column, "no tab moved");
}

#[gpui_kit::test]
fn ctrl_tab_goes_down_a_column_before_the_group_beside_it(cx: &mut TestAppContext) {
    let [mercury, venus, mars, ceres] = planets();
    let all = [&mercury, &venus, &mars, &ceres];
    let shell = open_tabs_shell(cx, &all, &[&mercury, &mars, &venus]);
    shell.split(cx, &mars, 0, Placement::Right);
    shell.split(cx, &venus, 0, Placement::Bottom);
    shell.dispatch(cx, Action::OpenTab(mercury.id));
    let row = "H(V([Mercury*] / [Venus*]) | [Mars*])";
    assert_eq!(shell.text(cx), row);
    assert_eq!(shell.active(cx), Some(mercury.id));

    assert_eq!(
        steps_after(cx, &shell, &all, &["ctrl-tab", "ctrl-tab", "ctrl-tab"]),
        [step("Venus"), step("Mars"), step("Mercury")],
        "down the column first, then the group beside it, then round"
    );
    assert_eq!(
        steps_after(cx, &shell, &all, &["ctrl-shift-tab", "ctrl-shift-tab"]),
        [step("Mars"), step("Venus")],
        "back from the column's top round to the last group, then up the column"
    );
    assert_eq!(shell.text(cx), row, "no tab moved");
}

#[gpui_kit::test]
fn ctrl_tab_goes_down_a_column_between_two_groups(cx: &mut TestAppContext) {
    let [mercury, venus, mars, ceres] = planets();
    let all = [&mercury, &venus, &mars, &ceres];
    let shell = open_tabs_shell(cx, &all, &[&ceres, &mars, &mercury, &venus]);
    shell.split(cx, &venus, 0, Placement::Right);
    shell.split(cx, &ceres, 1, Placement::Right);
    shell.split(cx, &mars, 1, Placement::Bottom);
    shell.dispatch(cx, Action::OpenTab(mercury.id));
    let row = "H([Mercury*] | V([Venus*] / [Mars*]) | [Ceres*])";
    assert_eq!(shell.text(cx), row);
    assert_eq!(shell.active(cx), Some(mercury.id));

    // Read level by level, the groups would go Mercury, Ceres, Venus, Mars.
    assert_eq!(
        steps_after(
            cx,
            &shell,
            &all,
            &["ctrl-tab", "ctrl-tab", "ctrl-tab", "ctrl-tab"]
        ),
        [step("Venus"), step("Mars"), step("Ceres"), step("Mercury")],
        "down the column before the group after it, then round"
    );
    assert_eq!(
        steps_after(cx, &shell, &all, &["ctrl-shift-tab", "ctrl-shift-tab"]),
        [step("Ceres"), step("Mars")],
        "back round to the last group, then to the column's foot"
    );
    assert_eq!(shell.text(cx), row, "no tab moved");
}
