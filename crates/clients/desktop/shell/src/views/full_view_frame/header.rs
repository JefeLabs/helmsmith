//! The frame's header. On the cards: the heading, then what the view draws
//! at its end. On a page: where it is (the view's name, back to the cards,
//! and the switcher named for the page) when wide; Back and the switcher
//! when narrow; then the view's end.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{h_flex, Selectable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    Styled as _, TestSupportExt as _, Window,
};
use helmsmith_theme::native::NativeTheme;

use super::ids::{back_id, crumb_id, header_end_id, header_id, hide_menu_id, switcher_id};
use super::FullViewFrame;
use crate::desktop_model::full_view_vm::Breadth;
use crate::shell_state::FullViewAt;
use crate::theme_adapter::{region_token_paint, Region};
use crate::views::pane_heading;

/// The words a Back button and the breadcrumb's first part are named by.
pub fn back_label(view_name: &str) -> String {
    format!("Back to {view_name}")
}

/// The switcher button's accessible name.
pub fn switcher_label(title: &str, noun: &str) -> String {
    format!("{title}, choose another {noun}")
}

/// The header of `frame` at `at`.
pub(super) fn header(
    frame: &mut FullViewFrame,
    at: FullViewAt,
    native: Option<&NativeTheme>,
    window: &mut Window,
    cx: &mut Context<FullViewFrame>,
) -> AnyElement {
    let view = frame.view;
    let muted = region_token_paint(native, Region::Center, "muted-foreground", cx);
    let border = region_token_paint(native, Region::Center, "border", cx);
    let start = match at {
        FullViewAt::Cards => {
            let heading = frame
                .items
                .heading(cx)
                .unwrap_or_else(|| frame.name.to_owned());
            let (_, foreground) = crate::theme_adapter::region_paint(native, Region::Center, cx);
            h_flex()
                .child(pane_heading(
                    super::ids::heading_id(view),
                    heading,
                    foreground,
                ))
                .into_any_element()
        }
        FullViewAt::Page => where_it_is(frame, muted, cx),
    };
    let end = frame.items.header_end(at, window, cx).map(|end| {
        h_flex()
            .id(header_end_id(view))
            .test_support()
            .gap_2()
            .items_center()
            .child(end)
    });
    let option = hide_menu_option(frame, cx);
    h_flex()
        .id(header_id(view))
        .flex_none()
        .w_full()
        .min_h_10()
        .px_4()
        .py_2()
        .gap_2()
        .items_center()
        .border_b_1()
        .border_color(border)
        .child(start)
        .child(div().flex_1())
        .children(end)
        .child(option)
        .into_any_element()
}

/// The option's words: its tooltip and accessible name.
pub const HIDE_MENU_OPTION: &str = "Hide the left menu when this view opens";

/// The toggle at the header's end that hides the left menu each time the
/// view opens, pressed while on.
fn hide_menu_option(frame: &FullViewFrame, cx: &mut Context<FullViewFrame>) -> AnyElement {
    let view = frame.view;
    let on = frame.services.chrome.read(cx).hides_left_menu(view);
    Button::new(hide_menu_id(view))
        .ghost()
        .small()
        .icon(IconName::PanelLeftClose)
        .selected(on)
        .toggled(on)
        .tooltip(HIDE_MENU_OPTION)
        .accessibility_label(HIDE_MENU_OPTION)
        .on_click(cx.listener(move |frame: &mut FullViewFrame, _, _, cx| {
            tracing::debug!(view, hides = !on, "full view hides the left menu");
            frame
                .services
                .chrome
                .update(cx, |chrome, cx| chrome.set_hides_left_menu(view, !on, cx));
        }))
        .into_any_element()
}

/// On a page: the breadcrumb and the switcher when wide, Back and the
/// switcher when narrow.
fn where_it_is(
    frame: &FullViewFrame,
    muted: gpui_kit::Hsla,
    cx: &mut Context<FullViewFrame>,
) -> AnyElement {
    let view = frame.view;
    let title = frame.items.page_title(cx).unwrap_or_default();
    let back = cx.listener(|frame: &mut FullViewFrame, _, window, cx| {
        frame.back_to_cards(window, cx);
    });
    let first = match frame.breadth {
        Breadth::Wide => Button::new(crumb_id(view))
            .ghost()
            .small()
            .label(frame.name)
            .accessibility_label(back_label(frame.name))
            .on_click(back)
            .into_any_element(),
        Breadth::Narrow => Button::new(back_id(view))
            .ghost()
            .small()
            .icon(IconName::ArrowLeft)
            .label("Back")
            .accessibility_label(back_label(frame.name))
            .on_click(back)
            .into_any_element(),
    };
    let switcher = Button::new(switcher_id(view))
        .track_focus(&frame.switcher_focus)
        .ghost()
        .small()
        .label(title.clone())
        .accessibility_label(switcher_label(&title, frame.copy.noun))
        .on_click(cx.listener(|frame: &mut FullViewFrame, _, window, cx| {
            frame.toggle_switcher(window, cx);
        }));
    h_flex()
        .gap_1()
        .items_center()
        .min_w_0()
        .child(first)
        .when(frame.breadth == Breadth::Wide, |this| {
            // Drawn, not read: the two buttons say where they lead.
            this.child(div().text_sm().text_color(muted).child("›"))
        })
        .child(switcher)
        .into_any_element()
}
