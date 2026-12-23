//! The slim list beside a wide page: every item, the pinned first, the one
//! shown selected. A click opens an item; so do Up, Down and Enter.

use gpui_kit::component::label::Label;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
};
use helmsmith_theme::native::NativeTheme;

use super::cards::card_label;
use super::ids::{slim_item_id, slim_list_id};
use super::{FullViewFrame, ListDown, ListOpen, ListUp, LIST_KEY_CONTEXT};
use crate::desktop_model::full_view_vm::{ordered, SLIM_LIST_WIDTH};
use crate::theme_adapter::{region_token_paint, Region};

/// The slim list of `frame`'s items.
pub(super) fn slim_list(
    frame: &FullViewFrame,
    native: Option<&NativeTheme>,
    cx: &mut Context<FullViewFrame>,
) -> AnyElement {
    let view = frame.view;
    let listing = frame.items.listing(cx);
    let selected = frame.list_at(&listing, cx);
    let border = region_token_paint(native, Region::Center, "border", cx);
    let tile = region_token_paint(native, Region::Center, "accent", cx);
    let muted = region_token_paint(native, Region::Center, "muted-foreground", cx);
    let rows = ordered(&listing.items)
        .into_iter()
        .enumerate()
        .map(|(at, item)| {
            let id = item.id.clone();
            let chosen = selected == Some(at);
            div()
                .id(slim_item_id(view, &item.id))
                .role(Role::ListItem)
                .test_support()
                .aria_label(card_label(item))
                .aria_selected(chosen)
                .w_full()
                .px_3()
                .py_1()
                .rounded(px(6.))
                .truncate()
                .text_sm()
                .cursor_pointer()
                .when(chosen, |this| this.bg(tile))
                .when(!chosen, |this| this.hover(move |style| style.bg(tile)))
                .when(item.muted, |this| this.text_color(muted))
                .on_click(
                    cx.listener(move |frame: &mut FullViewFrame, _, window, cx| {
                        frame.open_item(&id, window, cx);
                    }),
                )
                .child(Label::new(item.name.clone()).truncate())
        });
    v_flex()
        .id(slim_list_id(view))
        .role(Role::List)
        .test_support()
        .track_focus(&frame.list_focus)
        .key_context(LIST_KEY_CONTEXT)
        .on_action(cx.listener(|frame, _: &ListUp, _, cx| frame.list_move(false, cx)))
        .on_action(cx.listener(|frame, _: &ListDown, _, cx| frame.list_move(true, cx)))
        .on_action(cx.listener(|frame, _: &ListOpen, window, cx| frame.list_open(window, cx)))
        .flex_none()
        .w(px(SLIM_LIST_WIDTH))
        .h_full()
        .p_2()
        .gap_0p5()
        .overflow_y_scroll()
        .border_r_1()
        .border_color(border)
        .children(rows)
        .into_any_element()
}
