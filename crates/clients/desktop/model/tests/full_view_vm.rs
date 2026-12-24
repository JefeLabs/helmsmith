//! The full views' pure rules: wide or narrow, the grid's columns, the
//! pinned first, next and previous, the switcher's search and the grid's
//! cursor.

use helmsmith_desktop_model::full_view_vm::{
    breadth, columns, grid_move, matching, ordered, step_from, Breadth, GridKey, ItemCard, Step,
};

/// A card named for its id, with no status and no lines.
fn card(id: &str, opens: bool, pinned: bool) -> ItemCard {
    ItemCard {
        id: id.to_owned(),
        name: id.to_owned(),
        status: None,
        lines: Vec::new(),
        opens,
        muted: false,
        pinned,
    }
}

/// `a` to `e`: `c` has no page, `e` is pinned.
fn five() -> Vec<ItemCard> {
    vec![
        card("a", true, false),
        card("b", true, false),
        card("c", false, false),
        card("d", true, false),
        card("e", true, true),
    ]
}

fn ids<'a>(cards: &[&'a ItemCard]) -> Vec<&'a str> {
    cards.iter().map(|card| card.id.as_str()).collect()
}

#[test]
fn breadth_turns_wide_at_760() {
    assert_eq!(breadth(759.9), Breadth::Narrow);
    assert_eq!(breadth(760.0), Breadth::Wide);
    assert_eq!(breadth(f32::NAN), Breadth::Wide);
    assert_eq!(breadth(f32::INFINITY), Breadth::Wide);
}

#[test]
fn columns_fit_whole_cards() {
    assert_eq!(columns(0.0), 1);
    assert_eq!(columns(523.9), 1);
    assert_eq!(columns(524.0), 2);
    assert_eq!(columns(960.0), 3);
    assert_eq!(columns(1028.0), 4);
    assert_eq!(columns(f32::NAN), 1);
    assert_eq!(columns(-10.0), 1);
}

#[test]
fn pinned_items_come_first_and_the_rest_keep_their_order() {
    let items = five();
    assert_eq!(ids(&ordered(&items)), ["e", "a", "b", "c", "d"]);
}

#[test]
fn next_and_previous_wrap_and_skip_items_with_no_page() {
    let items = five();
    assert_eq!(step_from(&items, Some("b"), Step::Next), Some("d"));
    assert_eq!(step_from(&items, Some("d"), Step::Next), Some("e"));
    assert_eq!(step_from(&items, Some("e"), Step::Previous), Some("d"));
    assert_eq!(step_from(&items, Some("a"), Step::Previous), Some("e"));
    assert_eq!(step_from(&items, Some("d"), Step::Previous), Some("b"));

    let one = vec![
        card("a", true, false),
        card("b", false, false),
        card("c", false, false),
    ];
    assert_eq!(step_from(&one, Some("a"), Step::Next), None);
    assert_eq!(step_from(&one, Some("a"), Step::Previous), None);
    assert_eq!(step_from(&[], None, Step::Next), None);
}

#[test]
fn with_none_shown_next_is_the_first_and_previous_the_last() {
    let items = five();
    assert_eq!(step_from(&items, None, Step::Next), Some("e"));
    assert_eq!(step_from(&items, None, Step::Previous), Some("d"));
    assert_eq!(step_from(&items, Some("gone"), Step::Next), Some("e"));
    assert_eq!(step_from(&items, Some("gone"), Step::Previous), Some("d"));

    let one = vec![card("a", false, false), card("b", true, false)];
    assert_eq!(step_from(&one, None, Step::Next), Some("b"));
    // From an item with no page, the step still moves on.
    assert_eq!(step_from(&one, Some("a"), Step::Next), Some("b"));
}

#[test]
fn the_search_keeps_names_that_contain_it_in_any_case() {
    let mut items = five();
    items[1].name = "Beta".to_owned();
    assert_eq!(ids(&matching(&items, " B ")), ["b"]);
    assert_eq!(ids(&matching(&items, "ET")), ["b"]);
    assert_eq!(ids(&matching(&items, "")), ["e", "a", "b", "c", "d"]);
    assert_eq!(ids(&matching(&items, "   ")), ["e", "a", "b", "c", "d"]);
    assert!(matching(&items, "zz").is_empty());
}

#[test]
fn the_grid_cursor_moves_by_one_and_by_rows() {
    assert_eq!(grid_move(1, 6, 3, GridKey::Down), 4);
    assert_eq!(grid_move(4, 6, 3, GridKey::Down), 4);
    assert_eq!(grid_move(4, 6, 3, GridKey::Up), 1);
    assert_eq!(grid_move(1, 6, 3, GridKey::Up), 1);
    assert_eq!(grid_move(0, 6, 3, GridKey::Left), 0);
    assert_eq!(grid_move(5, 6, 3, GridKey::Right), 5);
    assert_eq!(grid_move(2, 6, 3, GridKey::Right), 3);
    assert_eq!(grid_move(3, 6, 3, GridKey::Left), 2);
    assert_eq!(grid_move(2, 6, 3, GridKey::End), 5);
    assert_eq!(grid_move(2, 6, 3, GridKey::Home), 0);
    // A shorter last row: Down from a column it lacks stays put.
    assert_eq!(grid_move(2, 5, 3, GridKey::Down), 2);
    // A cursor past the cards comes back within them; with none, 0.
    assert_eq!(grid_move(9, 6, 3, GridKey::Left), 4);
    assert_eq!(grid_move(0, 0, 3, GridKey::End), 0);
}
