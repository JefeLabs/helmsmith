//! The shell's GPUI views. Colors come only from the active gpui-component
//! theme (`cx.theme()`) and, for regions, tokens and agent accents, from
//! [`crate::theme_adapter`]; nothing here writes a literal color.

pub mod banner;
pub mod bottom_pane;
pub mod center;
pub mod command_slot;
pub(crate) mod dock_skin;
pub mod full_view_frame;
pub mod full_views;
pub mod input_form;
pub mod keys;
pub mod left_menu;
pub mod model_text;
pub mod overlay;
pub mod page_drop;
pub mod question;
pub mod rail;
pub mod settings;
pub mod sheet_menu;
pub mod status_bar;
pub mod status_dot;
pub(crate) mod tab_layout;
pub mod tab_strip;
pub(crate) mod tabs_area;
pub mod title_bar;

use futures::future::{select, Either, LocalBoxFuture};
use gpui_kit::component::WindowExt as _;
use gpui_kit::{
    div, App, ElementId, FocusHandle, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled, Task,
    TestSupportExt as _, Window,
};

/// `command`'s answer, or `None` if `timer` (the command timeout) ends first.
/// Giving up drops the future; the daemon may still finish the command, and
/// its result then arrives through its events.
pub async fn answered<T>(command: LocalBoxFuture<'static, T>, timer: Task<()>) -> Option<T> {
    match select(command, timer).await {
        Either::Left((answer, _)) => Some(answer),
        Either::Right(((), _)) => None,
    }
}

/// Closes the dialog whose content tracks `content` only while it is the newest dialog, and
/// says whether it did. The kit closes the newest dialog still open and cannot close a given
/// one; the newest holds the keyboard (a dialog takes it when it opens and keeps it inside),
/// so a dialog with the keyboard somewhere in `content` is the newest. A dialog under
/// another, or with the keyboard outside `content`, stays open: its caller keeps it drawn
/// until the person closes it.
pub fn close_own_dialog(content: &FocusHandle, window: &mut Window, cx: &mut App) -> bool {
    if !content.contains_focused(window, cx) {
        return false;
    }
    window.close_dialog(cx);
    true
}

/// A pane's heading: `title` in small semibold type in `color`, a heading
/// named `title` for assistive technology. The caller places it (padding,
/// truncation).
pub fn pane_heading(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    color: Hsla,
) -> impl IntoElement + Styled {
    let title = title.into();
    div()
        .id(id)
        // A node needs an id and a role to reach assistive technology.
        .role(Role::Heading)
        .test_support()
        .aria_label(title.clone())
        .text_sm()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color)
        .child(title)
}
