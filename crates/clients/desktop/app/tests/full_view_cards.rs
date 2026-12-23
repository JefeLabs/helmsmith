//! A full view that opens on cards: the shell's frame draws the add card and
//! a card per item, a card opens its page, the header says where the page
//! is, and ⌘[ and ⌘] step through the items. Headless
//! (`#[gpui_kit::test]`), with a stand-in view "Lists" registered through
//! the app's features, so no feature's own view is needed.

mod common;

use common::full_view_lists::*;
use common::steps::{click, drawn, frame, with_window};
use common::tab_groups::TabsShell;
use gpui_kit::component::WindowExt as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size, Bounds, Pixels, TestAppContext, VisualTestContext};
use helmsmith_desktop_app::app::app_state::AppStateStore;
use helmsmith_desktop_app::app::shell::NextItem;
use helmsmith_desktop_app::app::shell_state::FullViewAt;
use helmsmith_desktop_app::app::views::full_view_frame::ids::{
    add_card_id, back_id, card_id, cards_id, crumb_id, explainer_id, header_end_id, hide_menu_id,
    notes_id, page_id, slim_item_id, slim_list_id, switcher_backdrop_id, switcher_id,
    switcher_item_id, switcher_list_id, try_again_id,
};
use helmsmith_desktop_app::ShellOptions;

#[gpui_kit::test]
fn opening_shows_the_add_card_first_then_the_cards(cx: &mut TestAppContext) {
    let shell = open(cx, four(), (1200., 800.));
    open_view(cx, &shell);
    assert_eq!(at(cx, &shell), (Some(LISTS), FullViewAt::Cards));
    let order = [
        add_card_id(LISTS),
        card_id(LISTS, "alpha"),
        card_id(LISTS, "beta"),
        card_id(LISTS, "gamma"),
        card_id(LISTS, "delta"),
    ];
    let placed: Vec<Bounds<Pixels>> = order
        .iter()
        .map(|id| bounds(cx, shell.window, id.clone()))
        .collect();
    for pair in placed.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let (a_row, b_row) = (a.center().y, b.center().y);
        assert!(
            b_row > a_row + px(8.) || (b_row - a_row).abs() < px(8.) && b.left() > a.left(),
            "cards in reading order: {a:?} then {b:?}"
        );
    }
    assert!(
        has_focus(cx, shell.window, cards_id(LISTS)),
        "the grid has the keyboard"
    );
    assert_eq!(cursor(cx, &shell), 1, "the cursor is on the first item");
    assert_eq!(name(cx, shell.window, card_id(LISTS, "beta")), "Beta");
}

#[gpui_kit::test]
fn with_no_items_the_add_card_and_the_explainer_show(cx: &mut TestAppContext) {
    let shell = open(cx, Vec::new(), (1200., 800.));
    open_view(cx, &shell);
    assert!(drawn(cx, shell.window, add_card_id(LISTS)));
    assert_eq!(texts(cx, shell.window, explainer_id(LISTS)), [EXPLAINER]);
    assert_eq!(cursor(cx, &shell), 0, "the cursor is on the add card");
}

#[gpui_kit::test]
fn reading_and_a_failed_read_say_so_and_try_again_asks_again(cx: &mut TestAppContext) {
    let shell = open(cx, Vec::new(), (1200., 800.));
    change(cx, shell.window, |stand| {
        stand.read = false;
        stand.notes = vec!["Reading…".to_owned()];
    });
    open_view(cx, &shell);
    assert_eq!(texts(cx, shell.window, notes_id(LISTS)), ["Reading…"]);
    assert!(
        !drawn(cx, shell.window, explainer_id(LISTS)),
        "no explainer while reading"
    );
    assert!(!drawn(cx, shell.window, try_again_id(LISTS)));

    change(cx, shell.window, |stand| {
        stand.failed = true;
        stand.notes = vec!["The lists could not be read.".to_owned()];
    });
    assert_eq!(
        texts(cx, shell.window, notes_id(LISTS)),
        ["The lists could not be read."]
    );
    click(cx, shell.window, try_again_id(LISTS));
    assert_eq!(stand(|stand| stand.tried), 1);
}

#[gpui_kit::test]
fn a_card_opens_its_page_and_the_header_names_it(cx: &mut TestAppContext) {
    let shell = open(cx, four(), (1200., 800.));
    open_page(cx, &shell, "beta");
    assert_eq!(opened(), ["beta"]);
    assert_eq!(at(cx, &shell), (Some(LISTS), FullViewAt::Page));
    assert!(drawn(cx, shell.window, page_id(LISTS)));
    assert!(!drawn(cx, shell.window, cards_id(LISTS)), "the cards go");
    assert_eq!(name(cx, shell.window, crumb_id(LISTS)), "Back to Lists");
    assert_eq!(switcher_title(cx, shell.window), "Beta");
    assert_eq!(
        name(cx, shell.window, switcher_id(LISTS)),
        "Beta, choose another list"
    );
    assert!(
        has_focus(cx, shell.window, PAGE_BODY),
        "the page has the keyboard"
    );
}

#[gpui_kit::test]
fn an_item_with_no_page_keeps_the_cards(cx: &mut TestAppContext) {
    let shell = open(cx, four(), (1200., 800.));
    open_page(cx, &shell, "delta");
    assert_eq!(opened(), ["delta"]);
    assert_eq!(at(cx, &shell), (Some(LISTS), FullViewAt::Cards));
    assert!(drawn(cx, shell.window, cards_id(LISTS)));
}

#[gpui_kit::test]
fn the_crumb_goes_back_with_the_shown_card_under_the_cursor(cx: &mut TestAppContext) {
    let shell = open(cx, four(), (1200., 800.));
    open_page(cx, &shell, "beta");
    click(cx, shell.window, crumb_id(LISTS));
    assert_eq!(at(cx, &shell), (Some(LISTS), FullViewAt::Cards));
    assert_eq!(cursor(cx, &shell), 2, "beta's card");
    assert!(has_focus(cx, shell.window, cards_id(LISTS)));
}

#[gpui_kit::test]
fn a_wide_page_lists_the_items_and_a_click_switches(cx: &mut TestAppContext) {
    let shell = open(cx, four(), (1200., 800.));
    open_page(cx, &shell, "beta");
    assert!(drawn(cx, shell.window, slim_list_id(LISTS)));
    let selected = |cx: &mut TestAppContext, id: &str| {
        let id = slim_item_id(LISTS, id);
        with_window(cx, shell.window, |window, _| window.find(id).selected())
    };
    assert_eq!(selected(cx, "beta"), Some(true));
    assert_eq!(selected(cx, "alpha"), Some(false));
    click(cx, shell.window, slim_item_id(LISTS, "gamma"));
    assert_eq!(opened(), ["beta", "gamma"]);
    assert_eq!(selected(cx, "gamma"), Some(true));
    assert_eq!(switcher_title(cx, shell.window), "Gamma");
}

#[gpui_kit::test]
fn a_narrow_page_shows_the_page_alone_with_back(cx: &mut TestAppContext) {
    let shell = open(cx, four(), (900., 700.));
    open_page(cx, &shell, "beta");
    assert!(drawn(cx, shell.window, page_id(LISTS)));
    assert!(
        !drawn(cx, shell.window, slim_list_id(LISTS)),
        "no slim list"
    );
    assert!(!drawn(cx, shell.window, crumb_id(LISTS)), "no crumb");
    assert_eq!(name(cx, shell.window, back_id(LISTS)), "Back to Lists");
    click(cx, shell.window, back_id(LISTS));
    assert_eq!(at(cx, &shell), (Some(LISTS), FullViewAt::Cards));
    assert!(has_focus(cx, shell.window, cards_id(LISTS)));
}

#[gpui_kit::test]
fn crossing_the_width_line_moves_the_slim_list_and_keeps_the_keyboard(cx: &mut TestAppContext) {
    let shell = open(cx, four(), (1200., 800.));
    open_page(cx, &shell, "beta");
    focus_switcher(cx, &shell);
    // Past the header's option, into the slim list.
    press(cx, shell.window, "tab");
    press(cx, shell.window, "tab");
    assert!(
        has_focus(cx, shell.window, slim_list_id(LISTS)),
        "the slim list has the keyboard"
    );

    let visual = VisualTestContext::from_window(shell.window.into(), cx);
    visual.simulate_resize(size(px(900.), px(800.)));
    frame(cx, shell.window);
    frame(cx, shell.window);
    assert!(
        !drawn(cx, shell.window, slim_list_id(LISTS)),
        "narrow: no slim list"
    );
    assert!(
        has_focus(cx, shell.window, PAGE_BODY),
        "the page has the keyboard"
    );

    let visual = VisualTestContext::from_window(shell.window.into(), cx);
    visual.simulate_resize(size(px(1200.), px(800.)));
    frame(cx, shell.window);
    frame(cx, shell.window);
    assert!(drawn(cx, shell.window, slim_list_id(LISTS)), "wide again");
}

#[gpui_kit::test]
fn the_grid_moves_with_the_arrows_by_rows_and_enter_opens(cx: &mut TestAppContext) {
    // Five cards (the add card and four items), three to a row.
    let shell = open(cx, four(), (1200., 800.));
    open_view(cx, &shell);
    assert_eq!(cursor(cx, &shell), 1);
    let steps = [
        ("right", 2),
        ("down", 2),
        ("left", 1),
        ("down", 4),
        ("up", 1),
        ("end", 4),
        ("home", 0),
    ];
    for (key, want) in steps {
        press(cx, shell.window, key);
        assert_eq!(cursor(cx, &shell), want, "after {key}");
    }
    press(cx, shell.window, "enter");
    assert_eq!(stand(|stand| stand.added), 1, "Enter on the add card adds");
    press(cx, shell.window, "escape");
    assert_eq!(
        at(cx, &shell),
        (Some(LISTS), FullViewAt::Cards),
        "Escape does nothing"
    );
    press(cx, shell.window, "right");
    press(cx, shell.window, "space");
    assert_eq!(opened(), ["alpha"], "Space opens the card under the cursor");
    assert_eq!(at(cx, &shell), (Some(LISTS), FullViewAt::Page));
}

#[gpui_kit::test]
fn cmd_brackets_step_through_the_pages_wrapping_and_skipping_delta(cx: &mut TestAppContext) {
    let shell = open(cx, four(), (1200., 800.));
    open_view(cx, &shell);
    press(cx, shell.window, "cmd-]");
    assert!(opened().is_empty(), "on the cards, ⌘] opens nothing");
    assert_eq!(cursor(cx, &shell), 1, "and the cursor stays");
    click(cx, shell.window, card_id(LISTS, "alpha"));
    for want in ["beta", "gamma", "alpha"] {
        press(cx, shell.window, "cmd-]");
        assert_eq!(stand(|stand| stand.shown.clone()).as_deref(), Some(want));
    }
    press(cx, shell.window, "cmd-[");
    assert_eq!(stand(|stand| stand.shown.clone()).as_deref(), Some("gamma"));
    assert_eq!(opened(), ["alpha", "beta", "gamma", "alpha", "gamma"]);
    assert!(has_focus(cx, shell.window, PAGE_BODY));
}

#[gpui_kit::test]
fn cmd_brackets_from_a_single_line_field_still_step_and_a_plain_multi_line_one_keeps_them(
    cx: &mut TestAppContext,
) {
    let shell = open(cx, four(), (1200., 800.));
    open_page(cx, &shell, "alpha");
    focus_field(cx, shell.window, false);
    press(cx, shell.window, "cmd-]");
    assert_eq!(stand(|stand| stand.shown.clone()).as_deref(), Some("beta"));

    focus_field(cx, shell.window, true);
    with_window(cx, shell.window, |window, cx| window.input("x", cx));
    frame(cx, shell.window);
    press(cx, shell.window, "cmd-]");
    let page = PAGES
        .with(|pages| pages.borrow().clone())
        .unwrap_or_else(|| panic!("the page is made"));
    let text = cx.read(|cx| page.read(cx).area.read(cx).value().to_string());
    assert_ne!(text, "x", "the field indented its line");
    assert!(text.ends_with('x'));
    assert_eq!(stand(|stand| stand.shown.clone()).as_deref(), Some("beta"));
}

#[gpui_kit::test]
fn the_page_returns_to_the_cards_when_it_shows_nothing(cx: &mut TestAppContext) {
    let shell = open(cx, four(), (1200., 800.));
    open_page(cx, &shell, "beta");
    assert!(has_focus(cx, shell.window, PAGE_BODY));
    change(cx, shell.window, |stand| {
        stand.shown = None;
        stand.items.retain(|item| item.id != "beta");
    });
    assert_eq!(at(cx, &shell), (Some(LISTS), FullViewAt::Cards));
    assert!(
        has_focus(cx, shell.window, cards_id(LISTS)),
        "the grid has the keyboard"
    );
    assert_eq!(cursor(cx, &shell), 0, "nothing shown: the add card");
}

#[gpui_kit::test]
fn a_feature_s_own_act_shows_its_page(cx: &mut TestAppContext) {
    let shell = open(cx, four(), (1200., 800.));
    // From outside the view, never opened yet.
    stand(|stand| stand.shown = Some("gamma".to_owned()));
    chrome(cx, &shell).update(cx, |chrome, cx| chrome.show_full_view_page(LISTS, cx));
    frame(cx, shell.window);
    assert!(drawn(cx, shell.window, page_id(LISTS)), "the page is drawn");
    assert_eq!(switcher_title(cx, shell.window), "Gamma");
    assert!(
        has_focus(cx, shell.window, PAGE_BODY),
        "the page has the keyboard"
    );

    // From the cards, with the keyboard on the grid.
    click(cx, shell.window, crumb_id(LISTS));
    assert!(has_focus(cx, shell.window, cards_id(LISTS)));
    stand(|stand| stand.shown = Some("alpha".to_owned()));
    chrome(cx, &shell).update(cx, |chrome, cx| chrome.show_full_view_page(LISTS, cx));
    frame(cx, shell.window);
    assert_eq!(switcher_title(cx, shell.window), "Alpha");
    assert!(
        has_focus(cx, shell.window, PAGE_BODY),
        "the page has the keyboard"
    );
}

#[gpui_kit::test]
fn the_button_opens_the_view_on_its_cards_again(cx: &mut TestAppContext) {
    let shell = open(cx, four(), (1200., 800.));
    open_page(cx, &shell, "gamma");
    open_view(cx, &shell);
    assert_eq!(
        at(cx, &shell),
        (None, FullViewAt::Cards),
        "the button closes it"
    );
    open_view(cx, &shell);
    assert_eq!(at(cx, &shell), (Some(LISTS), FullViewAt::Cards));
    assert_eq!(cursor(cx, &shell), 3, "gamma's card");
    assert!(has_focus(cx, shell.window, cards_id(LISTS)));
    press(cx, shell.window, "enter");
    assert_eq!(stand(|stand| stand.shown.clone()).as_deref(), Some("gamma"));
}

#[gpui_kit::test]
fn a_landing_hook_takes_the_grid_s_place(cx: &mut TestAppContext) {
    let shell = open(cx, four(), (1200., 800.));
    stand(|stand| {
        stand.landing = true;
        stand.end = true;
    });
    open_view(cx, &shell);
    assert!(drawn(cx, shell.window, LANDING_BODY));
    assert!(drawn(cx, shell.window, header_end_id(LISTS)));
    assert!(drawn(cx, shell.window, END_BODY));
    assert!(!drawn(cx, shell.window, cards_id(LISTS)), "no grid");
    assert!(
        has_focus(cx, shell.window, LANDING_BODY),
        "the landing has the keyboard"
    );
}

#[gpui_kit::test]
fn tab_goes_from_the_header_to_the_slim_list_to_the_page(cx: &mut TestAppContext) {
    let shell = open(cx, four(), (1200., 800.));
    open_page(cx, &shell, "beta");
    click(cx, shell.window, crumb_id(LISTS));
    click(cx, shell.window, card_id(LISTS, "beta"));
    // The switcher button, the header's option, the slim list, the page.
    focus_switcher(cx, &shell);
    press(cx, shell.window, "tab");
    assert!(
        has_focus(cx, shell.window, hide_menu_id(LISTS)),
        "the option"
    );
    press(cx, shell.window, "tab");
    assert!(
        has_focus(cx, shell.window, slim_list_id(LISTS)),
        "the slim list"
    );
    press(cx, shell.window, "tab");
    assert!(has_focus(cx, shell.window, PAGE_BODY), "the page");
}

/// Gives the switcher button the keyboard, as Tab from the crumb does.
fn focus_switcher(cx: &mut TestAppContext, shell: &TabsShell) {
    let frame_entity = frame_of(cx, shell);
    with_window(cx, shell.window, |window, cx| {
        frame_entity.read(cx).switcher_focus().focus(window, cx);
    });
    frame(cx, shell.window);
    assert!(
        has_focus(cx, shell.window, switcher_id(LISTS)),
        "the switcher button"
    );
}

/// Whether the switcher's search has the keyboard.
fn search_has_focus(cx: &mut TestAppContext, shell: &TabsShell) -> bool {
    let frame_entity = frame_of(cx, shell);
    with_window(cx, shell.window, |window, cx| {
        frame_entity.read(cx).search_focus(cx).is_focused(window)
    })
}

/// Opens the switcher's list by its button.
fn open_switcher(cx: &mut TestAppContext, shell: &TabsShell) {
    click(cx, shell.window, switcher_id(LISTS));
    assert!(
        drawn(cx, shell.window, switcher_list_id(LISTS)),
        "the list opens"
    );
}

/// The items the open switcher lists, top to bottom, and the one selected.
fn switcher_items(cx: &mut TestAppContext, shell: &TabsShell) -> (Vec<String>, Option<String>) {
    let ids = ["alpha", "beta", "gamma", "delta"];
    let mut drawn_items: Vec<(Pixels, String, bool)> = ids
        .iter()
        .filter_map(|id| {
            let element_id = switcher_item_id(LISTS, id);
            with_window(cx, shell.window, |window, _| {
                window.try_find(element_id).map(|element| {
                    (
                        element.bounds().top(),
                        (*id).to_owned(),
                        element.selected() == Some(true),
                    )
                })
            })
        })
        .collect();
    drawn_items.sort_by(|a, b| f32::from(a.0).total_cmp(&f32::from(b.0)));
    let selected = drawn_items
        .iter()
        .find(|(_, _, selected)| *selected)
        .map(|(_, id, _)| id.clone());
    (
        drawn_items.into_iter().map(|(_, id, _)| id).collect(),
        selected,
    )
}

/// Types `text` where the keyboard is.
fn type_text(cx: &mut TestAppContext, shell: &TabsShell, text: &str) {
    with_window(cx, shell.window, |window, cx| window.input(text, cx));
    frame(cx, shell.window);
}

#[gpui_kit::test]
fn the_switcher_lists_the_items_pinned_first_and_the_search_narrows_them(cx: &mut TestAppContext) {
    let mut items = four();
    items[2].pinned = true;
    let shell = open(cx, items, (1200., 800.));
    open_page(cx, &shell, "beta");
    open_switcher(cx, &shell);
    assert!(search_has_focus(cx, &shell), "the search has the keyboard");
    let (listed, selected) = switcher_items(cx, &shell);
    assert_eq!(listed, ["gamma", "alpha", "beta", "delta"], "pinned first");
    assert_eq!(selected.as_deref(), Some("beta"), "the shown item selected");
    type_text(cx, &shell, "GA");
    assert_eq!(switcher_items(cx, &shell).0, ["gamma"]);
    assert_eq!(
        name(cx, shell.window, switcher_item_id(LISTS, "gamma")),
        "Gamma"
    );
}

#[gpui_kit::test]
fn the_switcher_works_from_the_keyboard_and_gives_the_keyboard_back(cx: &mut TestAppContext) {
    let shell = open(cx, four(), (1200., 800.));
    open_page(cx, &shell, "alpha");
    focus_switcher(cx, &shell);
    press(cx, shell.window, "enter");
    assert!(
        drawn(cx, shell.window, switcher_list_id(LISTS)),
        "Enter opens it"
    );
    assert!(search_has_focus(cx, &shell));
    assert_eq!(switcher_items(cx, &shell).1.as_deref(), Some("alpha"));
    press(cx, shell.window, "down");
    press(cx, shell.window, "down");
    assert_eq!(switcher_items(cx, &shell).1.as_deref(), Some("gamma"));
    press(cx, shell.window, "up");
    assert_eq!(switcher_items(cx, &shell).1.as_deref(), Some("beta"));
    press(cx, shell.window, "enter");
    assert!(
        !drawn(cx, shell.window, switcher_list_id(LISTS)),
        "it closes"
    );
    assert_eq!(stand(|stand| stand.shown.clone()).as_deref(), Some("beta"));
    assert!(
        has_focus(cx, shell.window, PAGE_BODY),
        "the page has the keyboard"
    );

    focus_switcher(cx, &shell);
    press(cx, shell.window, "space");
    assert!(
        drawn(cx, shell.window, switcher_list_id(LISTS)),
        "Space opens it"
    );
    press(cx, shell.window, "escape");
    assert!(
        !drawn(cx, shell.window, switcher_list_id(LISTS)),
        "Escape closes it"
    );
    assert!(
        has_focus(cx, shell.window, switcher_id(LISTS)),
        "the keyboard is back on the button"
    );
    assert_eq!(
        at(cx, &shell),
        (Some(LISTS), FullViewAt::Page),
        "the view stays"
    );
}

#[gpui_kit::test]
fn with_no_match_the_switcher_says_so(cx: &mut TestAppContext) {
    let shell = open(cx, four(), (1200., 800.));
    open_page(cx, &shell, "alpha");
    open_switcher(cx, &shell);
    type_text(cx, &shell, "zz");
    assert!(switcher_items(cx, &shell).0.is_empty());
    assert!(texts(cx, shell.window, switcher_list_id(LISTS))
        .iter()
        .any(|text| text == "No list matches."));
    press(cx, shell.window, "enter");
    assert_eq!(opened(), ["alpha"], "Enter with no match opens nothing");
}

#[gpui_kit::test]
fn a_press_outside_closes_the_switcher(cx: &mut TestAppContext) {
    let shell = open(cx, four(), (1200., 800.));
    open_page(cx, &shell, "alpha");
    open_switcher(cx, &shell);
    click(cx, shell.window, switcher_backdrop_id(LISTS));
    assert!(!drawn(cx, shell.window, switcher_list_id(LISTS)));
    assert_eq!(opened(), ["alpha"], "the press opens nothing");
    assert!(has_focus(cx, shell.window, switcher_id(LISTS)));
}

#[gpui_kit::test]
fn the_switcher_follows_the_items_while_it_is_open(cx: &mut TestAppContext) {
    let shell = open(cx, four(), (1200., 800.));
    open_page(cx, &shell, "alpha");
    open_switcher(cx, &shell);
    for _ in 0..3 {
        press(cx, shell.window, "down");
    }
    assert_eq!(switcher_items(cx, &shell).1.as_deref(), Some("delta"));
    change(cx, shell.window, |stand| {
        stand.items.retain(|item| item.id != "delta");
    });
    let (listed, selected) = switcher_items(cx, &shell);
    assert_eq!(listed, ["alpha", "beta", "gamma"], "the gone item goes");
    assert_eq!(
        selected.as_deref(),
        Some("gamma"),
        "the selection stays within"
    );
    change(cx, shell.window, |stand| {
        stand.items.push(item("epsilon", true));
    });
    assert!(
        drawn(cx, shell.window, switcher_item_id(LISTS, "epsilon")),
        "a new one comes"
    );
}

#[gpui_kit::test]
fn a_page_shown_from_a_dialog_gets_the_keyboard_when_the_dialog_closes(cx: &mut TestAppContext) {
    let shell = open(cx, four(), (1200., 800.));
    stand(|stand| stand.add_opens_dialog = true);
    open_view(cx, &shell);
    click(cx, shell.window, add_card_id(LISTS));
    assert!(
        common::steps::dialog_open(cx, shell.window),
        "the add card's dialog"
    );
    // The dialog's confirmation shows the new item's page, then the dialog
    // closes and hands the keyboard back to a card no longer drawn.
    stand(|stand| stand.shown = Some("alpha".to_owned()));
    chrome(cx, &shell).update(cx, |chrome, cx| chrome.show_full_view_page(LISTS, cx));
    with_window(cx, shell.window, |window, cx| window.close_dialog(cx));
    frame(cx, shell.window);
    frame(cx, shell.window);
    assert_eq!(at(cx, &shell), (Some(LISTS), FullViewAt::Page));
    assert!(
        has_focus(cx, shell.window, PAGE_BODY),
        "the page has the keyboard"
    );
}

#[gpui_kit::test]
fn a_page_that_may_not_step_takes_no_step_and_the_menu_item_is_off(cx: &mut TestAppContext) {
    let shell = open(cx, four(), (1200., 800.));
    open_page(cx, &shell, "alpha");
    let available = |cx: &mut TestAppContext| {
        with_window(cx, shell.window, |window, cx| {
            window.is_action_available(&NextItem, cx)
        })
    };
    assert!(available(cx), "on a page, Next Item is on");
    stand(|stand| stand.no_steps = true);
    frame(cx, shell.window);
    assert!(!available(cx), "Next Item is off");
    // As the View menu sends it.
    with_window(cx, shell.window, |window, cx| {
        window.dispatch_action(Box::new(NextItem), cx);
    });
    frame(cx, shell.window);
    press(cx, shell.window, "cmd-]");
    assert_eq!(stand(|stand| stand.shown.clone()).as_deref(), Some("alpha"));
    stand(|stand| stand.no_steps = false);
    frame(cx, shell.window);
    with_window(cx, shell.window, |window, cx| {
        window.dispatch_action(Box::new(NextItem), cx);
    });
    frame(cx, shell.window);
    assert_eq!(stand(|stand| stand.shown.clone()).as_deref(), Some("beta"));
}

/// The menu's key on this platform.
const HIDE_KEY: &str = if cfg!(target_os = "macos") {
    "cmd-\\"
} else {
    "ctrl-\\"
};

fn menu_hidden(cx: &TestAppContext, shell: &TabsShell) -> bool {
    chrome(cx, shell).read_with(cx, |chrome, _| chrome.left_menu_hidden())
}

fn option_on(cx: &mut TestAppContext, shell: &TabsShell) -> Option<bool> {
    with_window(cx, shell.window, |window, _| {
        window
            .try_find(hide_menu_id(LISTS))
            .and_then(|option| option.checked())
    })
}

/// Leaves the view as ⌘W does.
fn leave(cx: &mut TestAppContext, shell: &TabsShell) {
    let close = if cfg!(target_os = "macos") {
        "cmd-w"
    } else {
        "ctrl-w"
    };
    press(cx, shell.window, close);
    assert_eq!(at(cx, shell).0, None, "the view is left");
}

/// What `home`'s `app-state.json` holds at `key`.
fn kept(home: &std::path::Path, key: &str) -> Option<serde_json::Value> {
    let text = std::fs::read_to_string(home.join("app-state.json")).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    value.get(key).cloned()
}

#[gpui_kit::test]
fn the_option_hides_the_menu_each_time_the_view_opens(cx: &mut TestAppContext) {
    let shell = open(cx, four(), (1200., 800.));
    open_view(cx, &shell);
    assert_eq!(option_on(cx, &shell), Some(false));
    assert_eq!(
        name(cx, shell.window, hide_menu_id(LISTS)),
        "Hide the left menu when this view opens"
    );
    click(cx, shell.window, hide_menu_id(LISTS));
    assert_eq!(option_on(cx, &shell), Some(true));
    assert!(menu_hidden(cx, &shell), "turning it on hides the menu now");
    leave(cx, &shell);
    assert!(!menu_hidden(cx, &shell), "leaving shows it");
    open_view(cx, &shell);
    assert!(menu_hidden(cx, &shell), "opening again hides it");
    click(cx, shell.window, card_id(LISTS, "beta"));
    assert!(menu_hidden(cx, &shell), "the page too");
    leave(cx, &shell);
    assert!(!menu_hidden(cx, &shell), "shown as before");

    // Off: the view's hiding stops at once.
    open_view(cx, &shell);
    click(cx, shell.window, hide_menu_id(LISTS));
    assert_eq!(option_on(cx, &shell), Some(false));
    assert!(
        !menu_hidden(cx, &shell),
        "turning it off stops the view's hiding"
    );
}

#[gpui_kit::test]
fn showing_the_menu_inside_the_view_lasts_until_it_is_left(cx: &mut TestAppContext) {
    let shell = open(cx, four(), (1200., 800.));
    chrome(cx, &shell).update(cx, |chrome, cx| chrome.set_hides_left_menu(LISTS, true, cx));
    open_page(cx, &shell, "alpha");
    assert!(menu_hidden(cx, &shell));
    press(cx, shell.window, HIDE_KEY);
    assert!(!menu_hidden(cx, &shell), "the person shows it");
    press(cx, shell.window, "cmd-]");
    assert_eq!(stand(|stand| stand.shown.clone()).as_deref(), Some("beta"));
    assert!(!menu_hidden(cx, &shell), "a step keeps it shown");
    click(cx, shell.window, slim_item_id(LISTS, "gamma"));
    assert!(!menu_hidden(cx, &shell), "a slim list click keeps it shown");
    click(cx, shell.window, crumb_id(LISTS));
    click(cx, shell.window, card_id(LISTS, "alpha"));
    assert!(
        !menu_hidden(cx, &shell),
        "the cards and a card keep it shown"
    );
    leave(cx, &shell);
    open_view(cx, &shell);
    assert!(menu_hidden(cx, &shell), "the next opening hides it again");
}

#[gpui_kit::test]
fn the_option_is_kept_per_workspace_and_never_writes_the_menu_s_choice(cx: &mut TestAppContext) {
    let a = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch folder: {e}"));
    let b = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch folder: {e}"));
    let with_store = |home: &std::path::Path| ShellOptions {
        app_state: Some(AppStateStore::new(home)),
        ..ShellOptions::default()
    };
    let in_a = open_with(cx, four(), (1200., 800.), with_store(a.path()));
    open_view(cx, &in_a);
    click(cx, in_a.window, hide_menu_id(LISTS));
    assert!(menu_hidden(cx, &in_a));
    assert_eq!(
        kept(a.path(), "hide_left_menu_in"),
        Some(serde_json::json!([LISTS]))
    );
    assert_eq!(
        kept(a.path(), "left_menu"),
        None,
        "the menu's choice is not written"
    );

    let again_a = open_with(cx, four(), (1200., 800.), with_store(a.path()));
    assert!(!menu_hidden(cx, &again_a), "shown until the view opens");
    open_view(cx, &again_a);
    assert!(menu_hidden(cx, &again_a), "the option is kept for A");
    let in_b = open_with(cx, four(), (1200., 800.), with_store(b.path()));
    open_view(cx, &in_b);
    assert!(!menu_hidden(cx, &in_b), "B has no option on");
    assert_eq!(kept(b.path(), "hide_left_menu_in"), None);
}

#[gpui_kit::test]
fn a_list_that_arrives_after_the_view_opens_puts_the_cursor_on_its_first_card(
    cx: &mut TestAppContext,
) {
    let shell = open(cx, Vec::new(), (1200., 800.));
    change(cx, shell.window, |stand| stand.read = false);
    open_view(cx, &shell);
    assert_eq!(cursor(cx, &shell), 0, "only the add card");
    change(cx, shell.window, |stand| {
        stand.read = true;
        stand.items = four();
    });
    assert_eq!(cursor(cx, &shell), 1, "the first card, once listed");
    // Not again: a later change keeps where the cursor is.
    press(cx, shell.window, "right");
    change(cx, shell.window, |stand| {
        stand.items.push(item("epsilon", true))
    });
    assert_eq!(cursor(cx, &shell), 2);
}

#[gpui_kit::test]
fn a_list_that_arrives_after_a_key_leaves_the_cursor_where_it_was(cx: &mut TestAppContext) {
    let shell = open(cx, Vec::new(), (1200., 800.));
    change(cx, shell.window, |stand| stand.read = false);
    open_view(cx, &shell);
    press(cx, shell.window, "right");
    change(cx, shell.window, |stand| {
        stand.read = true;
        stand.items = four();
    });
    assert_eq!(cursor(cx, &shell), 0, "the person's place stays");
}
