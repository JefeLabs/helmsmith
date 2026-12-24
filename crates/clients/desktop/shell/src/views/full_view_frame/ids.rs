//! The element ids of a full view's frame, each `full-view-{view}-…` for the
//! view registered as `view`, and of the left menu's button and handle.

use gpui_kit::ElementId;

/// `full-view-{view}-{part}`.
fn part_id(view: &str, part: &str) -> ElementId {
    ElementId::Name(format!("full-view-{view}-{part}").into())
}

/// `full-view-{view}-frame`: the whole frame.
pub fn frame_id(view: &str) -> ElementId {
    part_id(view, "frame")
}

/// `full-view-{view}-cards`: the grid of cards.
pub fn cards_id(view: &str) -> ElementId {
    part_id(view, "cards")
}

/// `full-view-{view}-add`: the add card, first in the grid.
pub fn add_card_id(view: &str) -> ElementId {
    part_id(view, "add")
}

/// `full-view-{view}-card-{item}`: the card of the item `item`.
pub fn card_id(view: &str, item: &str) -> ElementId {
    part_id(view, &format!("card-{item}"))
}

/// `full-view-{view}-explainer`: what the view is for, with no items.
pub fn explainer_id(view: &str) -> ElementId {
    part_id(view, "explainer")
}

/// `full-view-{view}-notes`: the lines over the cards.
pub fn notes_id(view: &str) -> ElementId {
    part_id(view, "notes")
}

/// `full-view-{view}-above`: what the view draws over the grid, under the
/// notes.
pub fn above_cards_id(view: &str) -> ElementId {
    part_id(view, "above")
}

/// `full-view-{view}-try-again`: Try again, after a failed read.
pub fn try_again_id(view: &str) -> ElementId {
    part_id(view, "try-again")
}

/// `full-view-{view}-header`: the header, on the cards and on a page.
pub fn header_id(view: &str) -> ElementId {
    part_id(view, "header")
}

/// `full-view-{view}-heading`: the cards' heading.
pub fn heading_id(view: &str) -> ElementId {
    part_id(view, "heading")
}

/// `full-view-{view}-crumb`: the breadcrumb's first part on a wide page,
/// back to the cards.
pub fn crumb_id(view: &str) -> ElementId {
    part_id(view, "crumb")
}

/// `full-view-{view}-back`: Back to the cards, on a narrow page.
pub fn back_id(view: &str) -> ElementId {
    part_id(view, "back")
}

/// `full-view-{view}-switcher`: the switcher's button, named for the page.
pub fn switcher_id(view: &str) -> ElementId {
    part_id(view, "switcher")
}

/// `full-view-{view}-switcher-list`: the switcher's open list.
pub fn switcher_list_id(view: &str) -> ElementId {
    part_id(view, "switcher-list")
}

/// `full-view-{view}-switcher-backdrop`: the press-catcher behind the
/// switcher's open list.
pub fn switcher_backdrop_id(view: &str) -> ElementId {
    part_id(view, "switcher-backdrop")
}

/// `full-view-{view}-switcher-search`: the switcher's search field.
pub fn switcher_search_id(view: &str) -> ElementId {
    part_id(view, "switcher-search")
}

/// `full-view-{view}-switcher-item-{item}`: the item `item` in the
/// switcher's list.
pub fn switcher_item_id(view: &str, item: &str) -> ElementId {
    part_id(view, &format!("switcher-item-{item}"))
}

/// `full-view-{view}-slim`: the slim list beside a wide page.
pub fn slim_list_id(view: &str) -> ElementId {
    part_id(view, "slim")
}

/// `full-view-{view}-slim-{item}`: the item `item` in the slim list.
pub fn slim_item_id(view: &str, item: &str) -> ElementId {
    part_id(view, &format!("slim-{item}"))
}

/// `full-view-{view}-page`: the page, the feature's own view.
pub fn page_id(view: &str) -> ElementId {
    part_id(view, "page")
}

/// `full-view-{view}-hide-left-menu`: the option that hides the left menu
/// when the view opens.
pub fn hide_menu_id(view: &str) -> ElementId {
    part_id(view, "hide-left-menu")
}

/// `full-view-{view}-header-end`: what the view draws at the header's end.
pub fn header_end_id(view: &str) -> ElementId {
    part_id(view, "header-end")
}

/// The left menu's button at its foot, which cycles open, icons only and
/// hidden.
pub const LEFT_MENU_CYCLE_ID: &str = "left-menu-cycle";
/// The strip at the window's left edge that shows a hidden left menu.
pub const LEFT_MENU_HANDLE_ID: &str = "left-menu-handle";
