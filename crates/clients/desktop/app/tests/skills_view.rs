//! The Skills view: a card per skill pack of the shown runtime, with New
//! skill pack first, and a pack's page under each card: what a pack is,
//! where it is used, and its skills, whose text opens under each. Headless
//! (`#[gpui_kit::test]`), on fake skill packs commands that record each
//! call and can hold their answers.

mod common;

use common::intents::intent;
use common::skills::*;
use common::steps::{click, drawn, frame, with_window};
use common::ui::{agent, show_runtime, studio_of_two};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, Bounds, Pixels, TestAppContext};
use helmsmith_desktop::left_menu_state::CONFIGS_ORDER;
use helmsmith_desktop::views::full_views::full_view_button_id;
use helmsmith_desktop_app::app::model::{Action, Connection};
use helmsmith_desktop_app::app::shell_state::FullViewAt;
use helmsmith_desktop_app::app::view_models::SettingsSection;
use helmsmith_desktop_app::app::views::full_view_frame::ids::{
    add_card_id, card_id, cards_id, crumb_id, explainer_id, heading_id, notes_id, switcher_id,
    switcher_list_id, try_again_id,
};
use helmsmith_desktop_app::app::views::left_menu::LEFT_MENU_CONFIGS_TOGGLE_ID;
use helmsmith_desktop_app::app::views::rail::RailEntry;
use helmsmith_protocol::agent_files::FileText;
use helmsmith_protocol::intent::{IntentState, Phase};
use helmsmith_protocol::skill_packs::{
    PackSkills, RoleName, SkillCatalog, SkillPackState, SkillPacks,
};
use helmsmith_skill_packs_desktop::views::skills::{
    row_label, skill_row_id, skill_text_id, EXPLAINER_ID, PAGE_ABOUT_ID, PAGE_BODY_ID,
    PAGE_EXPLAINER_ID, PAGE_SKILLS_ID, PAGE_USES_ID,
};
use helmsmith_skill_packs_desktop::SKILLS_VIEW;
use helmsmith_skill_packs_model::skills_vm::{
    added_line, cards_heading, every_agent_ready_line, fetch_to_see_line, not_fetched_line,
    skill_count, BINARY_TEXT, CUT_TEXT, FLOWS_USE_TEXT, LIST_FAILED_TEXT, NOT_READ_COUNT_TEXT,
    NO_PACKS_TEXT, OLDER_SKILLS_TEXT, PACK_EXPLAINER, READING_SKILLS_TEXT, READ_FAILED_TEXT,
    SKILLS_EXPLAINER, SKILLS_LABEL, SKILL_GONE_TEXT, TEXT_FAILED_TEXT, TEXT_READING_TEXT,
    USES_HEADING,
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
fn the_configs_list_holds_skills_before_flows_and_opens_it(cx: &mut TestAppContext) {
    let shell = open(cx);
    with_card(cx, &shell);
    click(cx, shell.window, LEFT_MENU_CONFIGS_TOGGLE_ID);
    let place = |id: &str| {
        CONFIGS_ORDER
            .iter()
            .position(|known| *known == id)
            .unwrap_or_else(|| panic!("{id} is in the Configs order"))
    };
    assert!(place(SKILLS_VIEW) < place("flows"));
    assert!(
        drawn(cx, shell.window, full_view_button_id(SKILLS_VIEW)),
        "Skills & Tools is listed"
    );
    let skills = bounds(cx, &shell, full_view_button_id(SKILLS_VIEW));
    let flows = bounds(cx, &shell, full_view_button_id("flows"));
    assert!(
        skills.top() < flows.top() || skills.left() < flows.left(),
        "Skills & Tools is drawn before Flows: {skills:?} then {flows:?}"
    );
    let label = name(cx, &shell, full_view_button_id(SKILLS_VIEW));
    assert!(label.starts_with(SKILLS_LABEL), "{label}");
    click(cx, shell.window, full_view_button_id(SKILLS_VIEW));
    assert_eq!(at(cx, &shell), (Some(SKILLS_VIEW), FullViewAt::Cards));
    assert!(drawn(cx, shell.window, card(SHOP)));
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

#[gpui_kit::test]
fn a_shell_built_after_the_list_failed_offers_try_again(cx: &mut TestAppContext) {
    let shell = open_seeded(
        cx,
        FakeSkills::default(),
        Vec::new(),
        vec![Action::SkillPacksUnknown],
    );
    show_skills(cx, &shell);
    assert_eq!(texts(cx, &shell, notes_id(SKILLS_VIEW)), [LIST_FAILED_TEXT]);
    assert!(drawn(cx, shell.window, try_again_id(SKILLS_VIEW)));
    click(cx, shell.window, try_again_id(SKILLS_VIEW));
    assert!(shell.fake.calls().contains(&Call::Refresh));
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

/// Opens the Skills view at `pack`'s page by its card.
fn open_page(cx: &mut TestAppContext, shell: &SkillsShell, pack: &str) {
    show_skills(cx, shell);
    click(cx, shell.window, card(pack));
    assert_eq!(at(cx, shell), (Some(SKILLS_VIEW), FullViewAt::Page));
}

fn text(text: &str, truncated: bool) -> Reply<FileText> {
    Reply::Answer(FileText::Text {
        text: text.to_owned(),
        truncated,
    })
}

fn text_calls(shell: &SkillsShell) -> Vec<Call> {
    shell
        .fake
        .calls()
        .into_iter()
        .filter(|call| matches!(call, Call::Text(..)))
        .collect()
}

fn text_call(pack: &str, skill: &str) -> Call {
    Call::Text(pack.to_owned(), skill.to_owned())
}

#[gpui_kit::test]
fn the_page_explains_skill_packs_at_its_top(cx: &mut TestAppContext) {
    let shell = open(cx);
    open_page(cx, &shell, SHOP);
    assert_eq!(texts(cx, &shell, PAGE_EXPLAINER_ID), [PACK_EXPLAINER]);
    let explainer = bounds(cx, &shell, PAGE_EXPLAINER_ID);
    let uses = bounds(cx, &shell, PAGE_USES_ID);
    assert!(explainer.top() < uses.top(), "{explainer:?} then {uses:?}");
}

#[gpui_kit::test]
fn the_page_names_who_uses_the_pack(cx: &mut TestAppContext) {
    let mut mercury = agent("Mercury");
    mercury.role = RoleName::new("builder");
    let shell = open_with(cx, FakeSkills::default(), vec![mercury]);
    let mut fix = intent("fix-login", IntentState::Sent, Phase::Review);
    fix.skills = vec![format!("{SHOP}:refunds")];
    dispatch(cx, &shell, Action::IntentsLoaded(vec![fix]));
    open_page(cx, &shell, SHOP);
    let lines = texts(cx, &shell, PAGE_USES_ID);
    for line in [
        USES_HEADING.to_owned(),
        every_agent_ready_line(RUNTIME),
        "Mercury, Builder: checkout".to_owned(),
        "fix-login: refunds".to_owned(),
        FLOWS_USE_TEXT.to_owned(),
    ] {
        assert!(lines.contains(&line), "{line} in {lines:?}");
    }
}

#[gpui_kit::test]
fn a_skill_s_text_opens_under_it_from_the_keyboard(cx: &mut TestAppContext) {
    let fake = FakeSkills::default();
    fake.set_text(
        SHOP,
        "checkout",
        text("---\nname: checkout\n---\n# Checkout steps\n", false),
    );
    fake.hold_text.set(true);
    let shell = open_with(cx, fake, Vec::new());
    open_page(cx, &shell, SHOP);
    press(cx, &shell, "tab");
    let row = skill_row_id("checkout");
    assert!(
        has_focus(cx, &shell, row.clone()),
        "Tab reaches the first row"
    );
    assert_eq!(name(cx, &shell, row.clone()), row_label("checkout", false));
    press(cx, &shell, "enter");
    assert_eq!(text_calls(&shell), [text_call(SHOP, "checkout")]);
    assert_eq!(
        texts(cx, &shell, skill_text_id("checkout")),
        [TEXT_READING_TEXT]
    );
    shell.fake.release_texts();
    frame(cx, shell.window);
    let shown = texts(cx, &shell, skill_text_id("checkout")).join("\n");
    assert!(shown.contains("Checkout steps"), "{shown}");
    assert!(
        !shown.contains("name: checkout"),
        "no front matter: {shown}"
    );
    assert!(
        has_focus(cx, &shell, row.clone()),
        "the row keeps the keyboard"
    );
    assert_eq!(name(cx, &shell, row.clone()), row_label("checkout", true));
    press(cx, &shell, "space");
    assert!(
        !drawn(cx, shell.window, skill_text_id("checkout")),
        "Space closes it"
    );
    assert_eq!(text_calls(&shell).len(), 1);
}

#[gpui_kit::test]
fn opening_another_skill_closes_the_first(cx: &mut TestAppContext) {
    let fake = FakeSkills::default();
    fake.set_text(SHOP, "checkout", text("# Checkout\n", false));
    fake.set_text(SHOP, "refunds", text("# Refunds\n", false));
    let shell = open_with(cx, fake, Vec::new());
    open_page(cx, &shell, SHOP);
    click(cx, shell.window, skill_row_id("checkout"));
    assert!(drawn(cx, shell.window, skill_text_id("checkout")));
    click(cx, shell.window, skill_row_id("refunds"));
    assert!(!drawn(cx, shell.window, skill_text_id("checkout")));
    assert!(drawn(cx, shell.window, skill_text_id("refunds")));
}

/// The texts drawn for `checkout` once its read answers `reply`.
fn checkout_answered(cx: &mut TestAppContext, reply: Reply<FileText>) -> Vec<String> {
    let fake = FakeSkills::default();
    fake.set_text(SHOP, "checkout", reply);
    let shell = open_with(cx, fake, Vec::new());
    open_page(cx, &shell, SHOP);
    click(cx, shell.window, skill_row_id("checkout"));
    texts(cx, &shell, skill_text_id("checkout"))
}

#[gpui_kit::test]
fn a_cut_text_says_so(cx: &mut TestAppContext) {
    let shown = checkout_answered(cx, text("# Checkout\n", true));
    assert!(shown.contains(&CUT_TEXT.to_owned()), "{shown:?}");
}

#[gpui_kit::test]
fn a_binary_skill_file_says_so(cx: &mut TestAppContext) {
    let shown = checkout_answered(cx, Reply::Answer(FileText::Binary { size: 9 }));
    assert_eq!(shown, [BINARY_TEXT]);
}

#[gpui_kit::test]
fn a_gone_skill_says_so(cx: &mut TestAppContext) {
    let shown = checkout_answered(cx, Reply::Status(404, "skill_not_found"));
    assert_eq!(shown, [SKILL_GONE_TEXT]);
}

#[gpui_kit::test]
fn a_failed_text_read_says_so(cx: &mut TestAppContext) {
    let shown = checkout_answered(cx, Reply::Status(404, "not_found"));
    assert_eq!(shown, [TEXT_FAILED_TEXT]);
}

#[gpui_kit::test]
fn skill_text_fetches_no_remote_images(cx: &mut TestAppContext) {
    use gpui_kit::http_client::{FakeHttpClient, Response};
    use std::sync::{Arc, Mutex};
    let requested = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen = requested.clone();
    let client = FakeHttpClient::create(move |request| {
        seen.lock()
            .unwrap_or_else(|e| panic!("the request list: {e}"))
            .push(request.uri().to_string());
        async move { Ok(Response::builder().status(404).body(Default::default())?) }
    });
    cx.update(|cx| cx.set_http_client(client));
    let images = "# Checkout\n\n![x](https://example.invalid/a.png)\n\n\
                  <img src=\"https://example.invalid/b.gif\">\n";
    let fake = FakeSkills::default();
    fake.set_text(SHOP, "checkout", text(images, false));
    let shell = open_with(cx, fake, Vec::new());
    open_page(cx, &shell, SHOP);
    click(cx, shell.window, skill_row_id("checkout"));
    for _ in 0..3 {
        frame(cx, shell.window);
    }
    assert!(drawn(cx, shell.window, skill_text_id("checkout")));
    let requested = requested
        .lock()
        .unwrap_or_else(|e| panic!("the request list: {e}"))
        .clone();
    assert_eq!(requested, Vec::<String>::new());
}

/// Whether any drawn text holds `marker`.
fn shows(cx: &mut TestAppContext, shell: &SkillsShell, marker: &str) -> bool {
    all_texts(cx, shell)
        .iter()
        .any(|text| text.contains(marker))
}

#[gpui_kit::test]
fn a_text_answer_for_a_pack_left_is_dropped(cx: &mut TestAppContext) {
    let fake = FakeSkills::default();
    fake.hold_text.set(true);
    fake.set_text(SHOP, "checkout", text("first-marker\n", false));
    let shell = open_with(cx, fake, Vec::new());
    open_page(cx, &shell, SHOP);
    click(cx, shell.window, skill_row_id("checkout"));
    press(cx, &shell, "cmd-]");
    assert_eq!(page_title(cx, &shell), "superpowers");
    shell.fake.release_texts();
    frame(cx, shell.window);
    assert!(!shows(cx, &shell, "first-marker"));
    assert!(
        !drawn(cx, shell.window, skill_text_id("checkout")),
        "superpowers' checkout is not open"
    );

    // Leave and return with a read in flight, then ask again: the older
    // answer lands while the newer read is open, and is dropped.
    press(cx, &shell, "cmd-[");
    assert_eq!(page_title(cx, &shell), SHOP);
    let set = |marker: &str| shell.fake.set_text(SHOP, "checkout", text(marker, false));
    set("second-marker\n");
    click(cx, shell.window, skill_row_id("checkout"));
    press(cx, &shell, "cmd-]");
    press(cx, &shell, "cmd-[");
    assert_eq!(page_title(cx, &shell), SHOP);
    set("third-marker\n");
    click(cx, shell.window, skill_row_id("checkout"));
    shell.fake.release_first_text();
    frame(cx, shell.window);
    assert!(!shows(cx, &shell, "second-marker"), "its number is old");
    shell.fake.release_texts();
    frame(cx, shell.window);
    assert!(
        shows(cx, &shell, "third-marker"),
        "a read still wanted shows"
    );
}

#[gpui_kit::test]
fn a_fetch_finishing_while_the_page_shows_lists_its_skills(cx: &mut TestAppContext) {
    let fake = FakeSkills::default();
    let mut unread = catalog();
    for entry in &mut unread.packs {
        if entry.pack == SHOP {
            *entry = PackSkills {
                pack: SHOP.to_owned(),
                read: false,
                commit: None,
                description: None,
                skills: Vec::new(),
            };
        }
    }
    *fake.catalog.borrow_mut() = Reply::Answer(unread);
    let shell = open_with(cx, fake, Vec::new());
    let mut fetching = list();
    for status in &mut fetching.packs {
        if status.choice.pin.pack == SHOP {
            status.state = SkillPackState::Fetching;
        }
    }
    dispatch(cx, &shell, Action::SkillPacksLoaded(fetching));
    open_page(cx, &shell, SHOP);
    let skills = texts(cx, &shell, PAGE_SKILLS_ID);
    assert!(skills.contains(&fetch_to_see_line(RUNTIME)), "{skills:?}");
    assert!(!drawn(cx, shell.window, skill_row_id("checkout")));

    *shell.fake.catalog.borrow_mut() = Reply::Answer(catalog());
    dispatch(cx, &shell, Action::SkillPacksLoaded(list()));
    assert_eq!(at(cx, &shell), (Some(SKILLS_VIEW), FullViewAt::Page));
    assert!(drawn(cx, shell.window, skill_row_id("checkout")));
    assert!(drawn(cx, shell.window, skill_row_id("refunds")));
}

#[gpui_kit::test]
fn a_pack_not_fetched_says_how_and_reads_no_text(cx: &mut TestAppContext) {
    let fake = FakeSkills::default();
    *fake.catalog.borrow_mut() = Reply::Answer(SkillCatalog {
        packs: catalog()
            .packs
            .into_iter()
            .map(|entry| PackSkills {
                pack: entry.pack,
                read: false,
                commit: None,
                description: None,
                skills: Vec::new(),
            })
            .collect(),
    });
    let shell = open_with(cx, fake, Vec::new());
    dispatch(
        cx,
        &shell,
        Action::SkillPacksLoaded(list_in(SkillPackState::NotAsked)),
    );
    open_page(cx, &shell, SHOP);
    let about = texts(cx, &shell, PAGE_ABOUT_ID);
    assert!(about.contains(&not_fetched_line(RUNTIME)), "{about:?}");
    let skills = texts(cx, &shell, PAGE_SKILLS_ID);
    assert!(skills.contains(&fetch_to_see_line(RUNTIME)), "{skills:?}");
    assert!(!drawn(cx, shell.window, skill_row_id("checkout")));
    press(cx, &shell, "tab");
    press(cx, &shell, "enter");
    assert_eq!(text_calls(&shell), Vec::<Call>::new());
}

#[gpui_kit::test]
fn the_switcher_moves_between_packs(cx: &mut TestAppContext) {
    let shell = open(cx);
    open_page(cx, &shell, "superpowers");
    click(cx, shell.window, switcher_id(SKILLS_VIEW));
    assert!(drawn(cx, shell.window, switcher_list_id(SKILLS_VIEW)));
    with_window(cx, shell.window, |window, cx| window.input("shop", cx));
    frame(cx, shell.window);
    press(cx, &shell, "enter");
    assert_eq!(page_title(cx, &shell), SHOP);
}
