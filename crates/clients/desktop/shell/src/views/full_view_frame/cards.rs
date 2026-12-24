//! What a full view opens on: the notes, Try again after a failed read,
//! what the view draws over the cards, then the grid (the add card first,
//! then a card per item, the pinned first) or the view's own landing; with
//! no items, the explainer too.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Role, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
    Window,
};
use helmsmith_theme::native::NativeTheme;

use super::ids::{
    above_cards_id, add_card_id, card_id, cards_id, explainer_id, notes_id, try_again_id,
};
use super::{
    CardDown, CardFirst, CardLast, CardLeft, CardRight, CardUp, FullViewFrame, OpenCard,
    CARDS_KEY_CONTEXT,
};
use crate::desktop_model::full_view_vm::{
    columns, ordered, GridKey, ItemCard, CARD_GAP, CARD_LINES, CARD_MIN_WIDTH, GRID_PADDING,
};
use crate::theme_adapter::{region_token_paint, Region};

/// The words of Try again, after a failed read.
pub const TRY_AGAIN_LABEL: &str = "Try again";

/// A card's accessible name: its name, then its status when it has one.
pub fn card_label(card: &ItemCard) -> String {
    match &card.status {
        Some(status) => format!("{}, {}", card.name, status.text),
        None => card.name.clone(),
    }
}

/// The colors a card is drawn in.
#[derive(Clone, Copy)]
struct CardPaint {
    border: Hsla,
    ring: Hsla,
    muted: Hsla,
}

/// The cards of `frame`, or its landing.
pub(super) fn cards(
    frame: &mut FullViewFrame,
    native: Option<&NativeTheme>,
    window: &mut Window,
    cx: &mut Context<FullViewFrame>,
) -> AnyElement {
    let view = frame.view;
    let listing = frame.items.listing(cx);
    let landing = frame.items.landing(cx);
    let above = frame.items.above_cards(window, cx);
    let paint = CardPaint {
        border: region_token_paint(native, Region::Center, "border", cx),
        ring: region_token_paint(native, Region::Center, "ring", cx),
        muted: region_token_paint(native, Region::Center, "muted-foreground", cx),
    };
    let notes = (!listing.notes.is_empty()).then(|| {
        v_flex()
            .id(notes_id(view))
            .test_support()
            .gap_1()
            .text_sm()
            .text_color(paint.muted)
            .children(listing.notes.iter().map(|note| Label::new(note.clone())))
    });
    let try_again = listing.failed.then(|| {
        Button::new(try_again_id(view))
            .small()
            .label(TRY_AGAIN_LABEL)
            .on_click(cx.listener(|frame: &mut FullViewFrame, _, _, cx| {
                frame.items.clone().try_again(cx);
            }))
    });
    let above = above.map(|above| div().id(above_cards_id(view)).test_support().child(above));
    let explainer = (listing.read && listing.items.is_empty() && landing.is_none()).then(|| {
        div()
            .id(explainer_id(view))
            .test_support()
            .text_sm()
            .text_color(paint.muted)
            .child(Label::new(frame.copy.explainer))
    });
    let rest = match landing {
        Some(landing) => div()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(landing.view)
            .into_any_element(),
        None => grid(frame, &listing.items, (native, paint), window, cx),
    };
    v_flex()
        .flex_1()
        .min_h_0()
        .w_full()
        .child(
            v_flex()
                .flex_none()
                .px(px(GRID_PADDING))
                .pt(px(GRID_PADDING))
                .gap_2()
                .children(notes)
                .children(try_again)
                .children(above)
                .children(explainer),
        )
        .child(rest)
        .into_any_element()
}

/// The grid: the add card, then the items' cards in rows that fit.
fn grid(
    frame: &FullViewFrame,
    items: &[ItemCard],
    (native, paint): (Option<&NativeTheme>, CardPaint),
    window: &Window,
    cx: &mut Context<FullViewFrame>,
) -> AnyElement {
    let view = frame.view;
    let per_row = columns(frame.width.get().unwrap_or(f32::NAN));
    let focused = frame.grid_focus.is_focused(window);
    let cursor = frame.cursor.min(items.len());
    let mut cards = vec![add_card(frame, cursor == 0 && focused, paint, cx)];
    cards.extend(ordered(items).into_iter().enumerate().map(|(at, item)| {
        let under = cursor == at + 1;
        item_card(
            view,
            item,
            at + 1,
            (under, under && focused),
            (native, paint),
            cx,
        )
    }));
    let mut rows = Vec::new();
    let mut cards = cards.into_iter().peekable();
    while cards.peek().is_some() {
        let mut row: Vec<AnyElement> = cards.by_ref().take(per_row).collect();
        // The last row keeps the others' card width.
        while row.len() < per_row {
            row.push(div().flex_1().min_w(px(CARD_MIN_WIDTH)).into_any_element());
        }
        rows.push(h_flex().w_full().gap(px(CARD_GAP)).children(row));
    }
    v_flex()
        .id(cards_id(view))
        .test_support()
        .track_focus(&frame.grid_focus)
        .key_context(CARDS_KEY_CONTEXT)
        .on_action(cx.listener(|frame, _: &CardLeft, _, cx| frame.move_cursor(GridKey::Left, cx)))
        .on_action(cx.listener(|frame, _: &CardRight, _, cx| frame.move_cursor(GridKey::Right, cx)))
        .on_action(cx.listener(|frame, _: &CardUp, _, cx| frame.move_cursor(GridKey::Up, cx)))
        .on_action(cx.listener(|frame, _: &CardDown, _, cx| frame.move_cursor(GridKey::Down, cx)))
        .on_action(cx.listener(|frame, _: &CardFirst, _, cx| frame.move_cursor(GridKey::Home, cx)))
        .on_action(cx.listener(|frame, _: &CardLast, _, cx| frame.move_cursor(GridKey::End, cx)))
        .on_action(cx.listener(|frame, _: &OpenCard, window, cx| frame.press_cursor(window, cx)))
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scroll()
        .p(px(GRID_PADDING))
        .gap(px(CARD_GAP))
        .children(rows)
        .into_any_element()
}

/// The add card: off while the view cannot add.
fn add_card(
    frame: &FullViewFrame,
    ringed: bool,
    paint: CardPaint,
    cx: &mut Context<FullViewFrame>,
) -> AnyElement {
    let can_add = frame.items.can_add(cx);
    let button = Button::new(add_card_id(frame.view))
        .outline()
        .icon(IconName::Plus)
        .label(frame.copy.add_label)
        // The grid is the tab stop; the arrows reach this card.
        .tab_stop(false)
        .disabled(!can_add)
        .on_click(cx.listener(|frame: &mut FullViewFrame, _, window, cx| {
            frame.cursor = 0;
            frame.cursor_at_opening = false;
            frame.add(window, cx);
        }));
    div()
        .flex_1()
        .min_w(px(CARD_MIN_WIDTH))
        .min_h(px(96.))
        .flex()
        .rounded(px(8.))
        .border_2()
        .border_color(if ringed {
            paint.ring
        } else {
            gpui_kit::transparent_black()
        })
        .child(button.w_full().h_full())
        .into_any_element()
}

/// An item's card, `at` in the grid: its name and status, then its lines.
fn item_card(
    view: &'static str,
    item: &ItemCard,
    at: usize,
    (under, ringed): (bool, bool),
    (native, paint): (Option<&NativeTheme>, CardPaint),
    cx: &mut Context<FullViewFrame>,
) -> AnyElement {
    let id = item.id.clone();
    let status = item.status.as_ref().map(|status| {
        let color = region_token_paint(native, Region::Center, status.token, cx);
        h_flex()
            .flex_none()
            .gap_1()
            .items_center()
            .text_xs()
            .child(div().size(px(8.)).rounded_full().bg(color))
            .child(Label::new(status.text.clone()))
    });
    let lines = item.lines.iter().take(CARD_LINES).map(|line| {
        div()
            .w_full()
            .min_w_0()
            .truncate()
            .text_sm()
            .text_color(paint.muted)
            .child(Label::new(line.clone()).truncate())
    });
    v_flex()
        .id(card_id(view, &item.id))
        .role(Role::Button)
        .test_support()
        .aria_label(card_label(item))
        .aria_selected(under)
        .flex_1()
        .min_w(px(CARD_MIN_WIDTH))
        .min_h(px(96.))
        .p_3()
        .gap_1()
        .rounded(px(8.))
        .border_1()
        .border_color(if ringed { paint.ring } else { paint.border })
        .when(ringed, |this| this.border_2())
        .cursor_pointer()
        .when(item.muted, |this| this.text_color(paint.muted))
        .on_click(
            cx.listener(move |frame: &mut FullViewFrame, _, window, cx| {
                frame.cursor = at;
                frame.cursor_at_opening = false;
                frame.open_item(&id, window, cx);
            }),
        )
        .child(
            h_flex()
                .w_full()
                .gap_2()
                .items_center()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(Label::new(item.name.clone()).truncate()),
                )
                .children(status),
        )
        .children(lines)
        .into_any_element()
}
