//! The shell's GPUI views, and the start page ([`workspaces`]) the window's
//! root draws over it. Colors come only from the active gpui-component
//! theme (`cx.theme()`) and, for regions, tokens and agent accents, from
//! [`crate::theme_adapter`]; nothing here writes a literal color.

pub mod action_runs_watch;
pub mod action_start;
pub mod agent_bar;
pub mod agent_tools;
pub mod agents;
pub mod alerts;
pub mod alerts_watch;
pub mod banner;
pub mod bottom_pane;
pub mod call_sheet;
pub mod center;
pub mod changes;
pub mod chat;
pub mod chat_panel;
pub mod command_slot;
pub(crate) mod dock_skin;
pub mod feedback;
pub mod fields_sheet;
pub mod filter_bar;
pub mod hosts_watch;
pub mod input_form;
pub mod intents;
pub(crate) mod keys;
pub(crate) mod model_text;
pub mod monitor_sheet;
pub mod on_alert_sheet;
pub mod operation_buttons;
pub mod operation_sheet;
pub mod operations_watch;
pub(crate) mod overlay;
pub mod pull_request_form;
pub(crate) mod question;
pub mod rail;
pub mod record_pane;
pub mod record_sheet;
pub(crate) mod row_programs;
pub mod run_sheet;
pub mod settings;
mod sheet_menu;
pub mod sign_ins;
pub mod status_bar;
pub mod status_dot;
pub(crate) mod tab_layout;
pub mod tab_strip;
pub(crate) mod tabs_area;
pub mod title_bar;
pub mod tool_table;
pub mod tool_view;
pub mod workspaces;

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
pub(crate) async fn answered<T>(command: LocalBoxFuture<'static, T>, timer: Task<()>) -> Option<T> {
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
pub(crate) fn close_own_dialog(content: &FocusHandle, window: &mut Window, cx: &mut App) -> bool {
    if !content.contains_focused(window, cx) {
        return false;
    }
    window.close_dialog(cx);
    true
}

/// A pane's heading: `title` in small semibold type in `color`, a heading
/// named `title` for assistive technology. The caller places it (padding,
/// truncation).
pub(crate) fn pane_heading(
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
