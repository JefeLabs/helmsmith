//! The Skills view: a card per skill pack of the shown runtime, with New
//! skill pack first, and a pack's page under each card. Headless
//! (`#[gpui_kit::test]`), on fake skill packs commands that record each
//! call and can hold their answers.

mod common;

use common::skills::*;
use common::steps::{click, drawn, frame};
use common::ui::{show_runtime, studio_of_two};
use gpui_kit::{px, Bounds, Pixels, TestAppContext};
use helmsmith_desktop_app::app::model::{Action, Connection};
use helmsmith_desktop_app::app::shell_state::FullViewAt;
use helmsmith_desktop_app::app::view_models::SettingsSection;
use helmsmith_desktop_app::app::views::full_view_frame::ids::{
    add_card_id, card_id, cards_id, crumb_id, explainer_id, heading_id, notes_id, switcher_id,
    try_again_id,
};
use helmsmith_desktop_app::app::views::rail::RailEntry;
use helmsmith_protocol::skill_packs::{SkillPackState, SkillPacks};
use helmsmith_skill_packs_desktop::views::skills::{EXPLAINER_ID, PAGE_BODY_ID};
use helmsmith_skill_packs_desktop::SKILLS_VIEW;
use helmsmith_skill_packs_model::skills_vm::{
    added_line, cards_heading, skill_count, LIST_FAILED_TEXT, NOT_READ_COUNT_TEXT, NO_PACKS_TEXT,
    OLDER_SKILLS_TEXT, READING_SKILLS_TEXT, READ_FAILED_TEXT, SKILLS_EXPLAINER, SKILLS_LABEL,
};

const PACKS: [&str; 3] = ["superpowers", "mattpocock-skills", SHOP];

fn card(pack: &str) -> gpui_kit::ElementId {
    card_id(SKILLS_VIEW, pack)
}

/// The page the switcher names.
fn page_title(cx: &mut TestAppContext, shell: &SkillsShell) -> String {
    let label = name(cx, shell, switcher_id(SKILLS_VIEW));
    label
        .split_once(", ")
        .map_or(label.clone(), |(title, _)| title.to_owned())
}

#[gpui_kit::test]
fn skills_comes_before_flows_and_routines(cx: &mut TestAppContext) {
    let shell = open(cx);
    let views: Vec<(&str, &str)> = shell.shell.read_with(cx, |shell, _| {
        shell
            .registry()
            .full_views()
            .iter()
            .map(|view| (view.id, view.name))
            .collect()
    });
    let place = |id: &str| {
        views
            .iter()
            .position(|(view, _)| *view == id)
            .unwrap_or_else(|| panic!("{id} is registered: {views:?}"))
    };
    assert!(place(SKILLS_VIEW) < place("flows"), "{views:?}");
    assert!(place("flows") < place("routines"), "{views:?}");
    assert!(views.contains(&(SKILLS_VIEW, SKILLS_LABEL)));
}

#[gpui_kit::test]
fn with_no_packs_the_explainer_shows_once(cx: &mut TestAppContext) {
    let shell = open(cx);
    dispatch(
        cx,
        &shell,
        Action::SkillPacksLoaded(SkillPacks { packs: Vec::new() }),
    );
    show_skills(cx, &shell);
    assert_eq!(
        texts(cx, &shell, explainer_id(SKILLS_VIEW)),
        [NO_PACKS_TEXT]
    );
    assert!(!drawn(cx, shell.window, EXPLAINER_ID));
}

#[gpui_kit::test]
fn opening_skills_shows_new_skill_pack_first_then_a_card_per_pack(cx: &mut TestAppContext) {
    let shell = open(cx);
    show_skills(cx, &shell);
    assert_eq!(at(cx, &shell), (Some(SKILLS_VIEW), FullViewAt::Cards));
    let mut order = vec![add_card_id(SKILLS_VIEW)];
    order.extend(PACKS.iter().map(|pack| card(pack)));
    let placed: Vec<Bounds<Pixels>> = order
        .iter()
        .map(|id| bounds(cx, &shell, id.clone()))
        .collect();
    for pair in placed.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let (a_row, b_row) = (a.center().y, b.center().y);
        assert!(
            b_row > a_row + px(8.) || (b_row - a_row).abs() < px(8.) && b.left() > a.left(),
            "cards in reading order: {a:?} then {b:?}"
        );
    }
    assert_eq!(texts(cx, &shell, EXPLAINER_ID), [SKILLS_EXPLAINER]);
    assert_eq!(
        name(cx, &shell, heading_id(SKILLS_VIEW)),
        cards_heading(RUNTIME)
    );
    assert!(
        has_focus(cx, &shell, cards_id(SKILLS_VIEW)),
        "the grid has the keyboard"
    );
}

#[gpui_kit::test]
fn a_card_says_its_count_and_origin(cx: &mut TestAppContext) {
    let shell = open(cx);
    show_skills(cx, &shell);
    let lines = texts(cx, &shell, card(SHOP));
    assert!(lines.contains(&skill_count(2)), "{lines:?}");
    assert!(
        lines.contains(&added_line("git.example.com", "1.0.0")),
        "{lines:?}"
    );
}

#[gpui_kit::test]
fn before_the_catalogue_the_cards_say_reading_and_a_failed_read_offers_try_again(
    cx: &mut TestAppContext,
) {
    let fake = FakeSkills::default();
    fake.hold_catalog.set(true);
    let shell = open_with(cx, fake, Vec::new());
    show_skills(cx, &shell);
    let lines = texts(cx, &shell, card(SHOP));
    assert!(lines.contains(&READING_SKILLS_TEXT.to_owned()), "{lines:?}");
    assert!(!drawn(cx, shell.window, try_again_id(SKILLS_VIEW)));

    *shell.fake.catalog.borrow_mut() = Reply::Status(500, "internal");
    shell.fake.release_catalogs();
    frame(cx, shell.window);
    assert_eq!(texts(cx, &shell, notes_id(SKILLS_VIEW)), [READ_FAILED_TEXT]);

    *shell.fake.catalog.borrow_mut() = Reply::Answer(catalog());
    shell.fake.hold_catalog.set(false);
    click(cx, shell.window, try_again_id(SKILLS_VIEW));
    assert_eq!(shell.fake.catalog_calls(), 2);
    assert!(!drawn(cx, shell.window, notes_id(SKILLS_VIEW)));
    assert!(texts(cx, &shell, card(SHOP)).contains(&skill_count(2)));
}

#[gpui_kit::test]
fn a_catalogue_404_says_the_daemon_is_older_and_is_not_retried(cx: &mut TestAppContext) {
    let fake = FakeSkills::default();
    *fake.catalog.borrow_mut() = Reply::Status(404, "not_found");
    let shell = open_with(cx, fake, Vec::new());
    show_skills(cx, &shell);
    assert_eq!(
        texts(cx, &shell, notes_id(SKILLS_VIEW)),
        [OLDER_SKILLS_TEXT]
    );
    assert!(!drawn(cx, shell.window, try_again_id(SKILLS_VIEW)));
    let lines = texts(cx, &shell, card(SHOP));
    assert!(lines.contains(&NOT_READ_COUNT_TEXT.to_owned()), "{lines:?}");
    assert_eq!(shell.fake.catalog_calls(), 1);

    dispatch(
        cx,
        &shell,
        Action::SkillPacksLoaded(list_in(SkillPackState::NotNow)),
    );
    assert_eq!(shell.fake.catalog_calls(), 1, "a list change reads no more");

    dispatch(
        cx,
        &shell,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    dispatch(cx, &shell, Action::ConnectionChanged(Connection::Connected));
    assert_eq!(shell.fake.catalog_calls(), 2, "a new connection reads it");

    let (list, studio, here, build_box) = studio_of_two();
    show_runtime(cx, &shell.state, &list, &studio, &here);
    frame(cx, shell.window);
    let before = shell.fake.catalog_calls();
    show_runtime(cx, &shell.state, &list, &studio, &build_box);
    frame(cx, shell.window);
    assert_eq!(
        shell.fake.catalog_calls(),
        before + 1,
        "another runtime reads it"
    );
}

#[gpui_kit::test]
fn a_list_that_never_came_offers_try_again(cx: &mut TestAppContext) {
    let shell = open(cx);
    dispatch(cx, &shell, Action::SkillPacksUnknown);
    show_skills(cx, &shell);
    assert_eq!(texts(cx, &shell, notes_id(SKILLS_VIEW)), [LIST_FAILED_TEXT]);
    click(cx, shell.window, try_again_id(SKILLS_VIEW));
    let refreshes = shell
        .fake
        .calls()
        .into_iter()
        .filter(|call| *call == Call::Refresh)
        .count();
    assert_eq!(refreshes, 1);
    assert!(drawn(cx, shell.window, card(SHOP)), "the list came");
}

/// Whether Settings shows, at its Skill packs section, with the full view
/// closed.
fn settings_at_skill_packs(cx: &mut TestAppContext, shell: &SkillsShell) {
    assert_eq!(at(cx, shell).0, None, "the full view is closed");
    assert_eq!(
        shell.shell.read_with(cx, |shell, cx| shell.rail_active(cx)),
        Some(RailEntry::Settings)
    );
    assert!(chrome(cx, shell).read_with(cx, |chrome, _| {
        chrome.settings_section_expanded(SettingsSection::SkillPacks)
    }));
}

#[gpui_kit::test]
fn new_skill_pack_opens_settings_at_skill_packs(cx: &mut TestAppContext) {
    let shell = open(cx);
    show_skills(cx, &shell);
    click(cx, shell.window, add_card_id(SKILLS_VIEW));
    settings_at_skill_packs(cx, &shell);
}

#[gpui_kit::test]
fn new_skill_pack_opens_settings_from_the_keyboard(cx: &mut TestAppContext) {
    let shell = open(cx);
    show_skills(cx, &shell);
    press(cx, &shell, "home");
    press(cx, &shell, "enter");
    settings_at_skill_packs(cx, &shell);
}

#[gpui_kit::test]
fn a_card_opens_the_pack_s_page_with_the_keyboard_in_it(cx: &mut TestAppContext) {
    let shell = open(cx);
    show_skills(cx, &shell);
    click(cx, shell.window, card(SHOP));
    assert_eq!(at(cx, &shell), (Some(SKILLS_VIEW), FullViewAt::Page));
    let crumb = name(cx, &shell, crumb_id(SKILLS_VIEW));
    assert!(crumb.ends_with(SKILLS_LABEL), "{crumb}");
    assert_eq!(page_title(cx, &shell), SHOP);
    assert!(
        has_focus(cx, &shell, PAGE_BODY_ID),
        "the page has the keyboard"
    );
}

#[gpui_kit::test]
fn cmd_brackets_step_between_packs(cx: &mut TestAppContext) {
    let shell = open(cx);
    show_skills(cx, &shell);
    click(cx, shell.window, card("superpowers"));
    for pack in ["mattpocock-skills", SHOP, "superpowers"] {
        press(cx, &shell, "cmd-]");
        assert_eq!(page_title(cx, &shell), pack);
    }
}

#[gpui_kit::test]
fn a_pack_removed_while_its_page_shows_returns_to_the_cards(cx: &mut TestAppContext) {
    let shell = open(cx);
    show_skills(cx, &shell);
    click(cx, shell.window, card(SHOP));
    assert_eq!(at(cx, &shell), (Some(SKILLS_VIEW), FullViewAt::Page));
    let mut without = list();
    without
        .packs
        .retain(|status| status.choice.pin.pack != SHOP);
    dispatch(cx, &shell, Action::SkillPacksLoaded(without));
    assert_eq!(at(cx, &shell), (Some(SKILLS_VIEW), FullViewAt::Cards));
    assert!(has_focus(cx, &shell, cards_id(SKILLS_VIEW)));
    assert!(!drawn(cx, shell.window, card(SHOP)));
}

#[gpui_kit::test]
fn the_catalogue_is_read_again_when_the_list_changes(cx: &mut TestAppContext) {
    let shell = open(cx);
    show_skills(cx, &shell);
    assert_eq!(shell.fake.catalog_calls(), 1);
    dispatch(
        cx,
        &shell,
        Action::SkillPacksLoaded(list_in(SkillPackState::Fetching)),
    );
    assert_eq!(shell.fake.catalog_calls(), 2);
}
