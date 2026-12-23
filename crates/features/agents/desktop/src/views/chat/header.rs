//! The chat's header: the agent's state as the agents pane draws it, in the
//! shown runtime's shape and a ring of the agent's hue, its name, and its
//! program with the runtime's defaults for it, the program named as the
//! agents pane names it while it is held or cannot run; and at its right the
//! Chat | CLI toggle. It has no ×: the tab has its own close.

use gpui_kit::component::h_flex;
use gpui_kit::component::label::Label;
use gpui_kit::{
    div, px, AnyElement, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Styled as _, TestSupportExt as _,
};
use helmsmith_protocol::agent::Agent;

use super::{Paint, CHAT_DETAIL_ID, CHAT_HEADER_ID, CHAT_RING_ID, CHAT_TITLE_ID};
use crate::view_models::DotStyle;
use crate::views::status_dot::status_dot;
use crate::workspaces::RuntimeShape;

/// The ring's size, and the status dot's inside it, in px.
const RING: f32 = 16.;
const DOT: f32 = 8.;

/// The header for `agent`; `detail` is its program, with why while it is
/// held or cannot run, and defaults ([`crate::chat_vm::header_detail`]), and
/// `dot` its status dot ([`crate::agent_rows_vm::agent_dot`]), drawn in
/// `shape` and painted in `paint.dot`.
pub(super) fn header(
    agent: &Agent,
    detail: &str,
    dot: DotStyle,
    shape: RuntimeShape,
    paint: &Paint,
    toggle: AnyElement,
) -> impl IntoElement {
    h_flex()
        .id(CHAT_HEADER_ID)
        .test_support()
        .flex_none()
        .w_full()
        .min_w_0()
        .gap_2()
        .px_4()
        .py_2()
        .child(
            div()
                .id(CHAT_RING_ID)
                .test_support()
                .flex_none()
                .size(px(RING))
                .rounded_full()
                .border_2()
                .border_color(paint.accent)
                .flex()
                .items_center()
                .justify_center()
                .child(status_dot(dot, shape, DOT, paint.dot)),
        )
        .child(
            Label::new(agent.name.clone())
                .id(CHAT_TITLE_ID)
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(paint.chat_text),
        )
        .child(
            Label::new(detail.to_owned())
                .id(CHAT_DETAIL_ID)
                .min_w_0()
                .text_xs()
                .text_color(paint.muted_foreground),
        )
        // The Chat | CLI toggle, at the right.
        .child(div().flex_1())
        .child(toggle)
}
