//! The rules of a full view that opens on cards, with no window: what a card
//! and a listing are, which item is next or previous, what the switcher's
//! search keeps, whether the view is wide or narrow, how many cards fit in a
//! row, and where the grid's cursor moves. The shell's frame draws what these
//! answer; each feature fills the cards from its own state.

/// A full view at least this wide (in pixels) is wide: a page shows the slim
/// list of the other items beside it.
pub const WIDE_FROM: f32 = 760.0;
/// The slim list's width, in pixels.
pub const SLIM_LIST_WIDTH: f32 = 220.0;
/// The narrowest a card is drawn, in pixels.
pub const CARD_MIN_WIDTH: f32 = 240.0;
/// The room between two cards, in pixels.
pub const CARD_GAP: f32 = 12.0;
/// The room around the grid, in pixels.
pub const GRID_PADDING: f32 = 16.0;
/// The most lines a card shows under its name, each on one line.
pub const CARD_LINES: usize = 3;

/// One item's card: its id (never shown), its name, its status, its lines,
/// whether it has a page to open, whether it is drawn muted, and whether it
/// is pinned (pinned items come first).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemCard {
    pub id: String,
    pub name: String,
    pub status: Option<CardStatus>,
    pub lines: Vec<String>,
    pub opens: bool,
    pub muted: bool,
    pub pinned: bool,
}

/// A card's status: its words, and the theme token its chip is painted in
/// (for example `status-ok`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardStatus {
    pub text: String,
    pub token: &'static str,
}

/// What a full view lists: its items' cards, in the feature's order; the
/// lines said over the cards (reading, a failed read, where items are kept);
/// whether the items were read; and whether the last read failed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Listing {
    pub items: Vec<ItemCard>,
    pub notes: Vec<String>,
    pub read: bool,
    pub failed: bool,
}

/// Whether a full view is wide enough for the slim list beside its page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Breadth {
    Wide,
    Narrow,
}

/// A step from the item shown to the next or the previous.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Next,
    Previous,
}

/// A key that moves the grid's cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GridKey {
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
}

/// Wide from [`WIDE_FROM`]; a width that is not a finite number (not
/// measured yet) is wide.
pub fn breadth(width: f32) -> Breadth {
    if !width.is_finite() || width >= WIDE_FROM {
        Breadth::Wide
    } else {
        Breadth::Narrow
    }
}

/// How many whole cards of [`CARD_MIN_WIDTH`] fit in a row of `width`, with
/// [`GRID_PADDING`] on each side and [`CARD_GAP`] between two; at least one.
pub fn columns(width: f32) -> usize {
    let fit = ((width - 2.0 * GRID_PADDING + CARD_GAP) / (CARD_MIN_WIDTH + CARD_GAP)).floor();
    // `as` saturates; a width that is not a number fits one.
    if fit >= 1.0 {
        fit as usize
    } else {
        1
    }
}

/// `items`, the pinned first, each part in the order given.
pub fn ordered(items: &[ItemCard]) -> Vec<&ItemCard> {
    let pinned = items.iter().filter(|item| item.pinned);
    pinned
        .chain(items.iter().filter(|item| !item.pinned))
        .collect()
}

/// The id of the item a step from `shown` reaches, in [`ordered`] order,
/// wrapping at the ends and skipping items with no page. With `shown` none
/// or not listed, the first item that opens ([`Step::Next`]) or the last
/// ([`Step::Previous`]). None when no other item opens.
pub fn step_from<'a>(items: &'a [ItemCard], shown: Option<&str>, step: Step) -> Option<&'a str> {
    let mut order = ordered(items);
    if step == Step::Previous {
        order.reverse();
    }
    let at = shown.and_then(|id| order.iter().position(|item| item.id == id));
    let after = match at {
        // Every item after the shown one, wrapping, the shown one left out.
        Some(at) => order[at + 1..]
            .iter()
            .chain(&order[..at])
            .copied()
            .collect(),
        None => order,
    };
    after
        .into_iter()
        .find(|item| item.opens)
        .map(|item| item.id.as_str())
}

/// The items whose names hold `query` (trimmed, ASCII case ignored), in
/// [`ordered`] order; an empty query keeps them all.
pub fn matching<'a>(items: &'a [ItemCard], query: &str) -> Vec<&'a ItemCard> {
    let query = query.trim().to_ascii_lowercase();
    ordered(items)
        .into_iter()
        .filter(|item| item.name.to_ascii_lowercase().contains(&query))
        .collect()
}

/// Where the grid's cursor goes from `cursor` on `key`, among `cards` cards
/// (the add card counted) in rows of `columns`. Up and Down move a row and
/// stay put past an edge; Left and Right move one and stop at the ends; Home
/// is the first card and End the last. A cursor past the cards is taken as
/// the last; with no cards it is 0.
pub fn grid_move(cursor: usize, cards: usize, columns: usize, key: GridKey) -> usize {
    let Some(last) = cards.checked_sub(1) else {
        return 0;
    };
    let cursor = cursor.min(last);
    let columns = columns.max(1);
    match key {
        GridKey::Left => cursor.saturating_sub(1),
        GridKey::Right => (cursor + 1).min(last),
        GridKey::Up => cursor.checked_sub(columns).unwrap_or(cursor),
        GridKey::Down => Some(cursor + columns)
            .filter(|below| *below <= last)
            .unwrap_or(cursor),
        GridKey::Home => 0,
        GridKey::End => last,
    }
}
