//! The chat's header: the agent's state as the agents pane draws it, in the
//! shown runtime's shape and a ring of the agent's hue, its name, and its
//! program with the runtime's defaults for it, the program named as the
//! agents pane names it while it is held or cannot run. It has no ×: the tab
//! has its own close.
//!
//! Its actions sit at its right end, in one box: the Sidekick button, which
//! opens a sidekick as the `+` menu of a terminal tab does, and beside it the
//! Chat | CLI toggle.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, Disableable as _, Sizable as _};
use gpui_kit::{
    div, px, AnyElement, App, ClickEvent, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Styled as _, TestSupportExt as _, Window,
};
use helmsmith_protocol::agent::Agent;

use super::{
    Paint, CHAT_ACTIONS_ID, CHAT_DETAIL_ID, CHAT_HEADER_ID, CHAT_RING_ID, CHAT_SIDEKICK_ID,
    CHAT_TITLE_ID, SIDEKICK,
};
use crate::view_models::DotStyle;
use crate::views::status_dot::status_dot;
use crate::workspaces::RuntimeShape;
use helmsmith_desktop_model::center_tabs::NEW_SIDEKICK;

/// The ring's size, and the status dot's inside it, in px.
const RING: f32 = 16.;
const DOT: f32 = 8.;

/// The header's actions, drawn in one box at its right end.
pub(super) struct Actions<F> {
    /// The slot a sidekick opens in, or why none does ([`super::sidekick_slot`]): the
    /// Sidekick button is off then, its tooltip the reason.
    pub(super) sidekick: Result<u8, &'static str>,
    /// The Sidekick button's press.
    pub(super) on_sidekick: F,
    /// The Chat | CLI toggle, beside the Sidekick button.
    pub(super) cli_toggle: AnyElement,
}

/// The header for `agent`; `detail` is its program, with why while it is
/// held or cannot run, and defaults ([`crate::chat_vm::header_detail`]), and
/// `dot` its status dot ([`crate::agent_rows_vm::agent_dot`]), drawn in
/// `shape` and painted in `paint.dot`; `actions` the Sidekick button and the
/// Chat | CLI toggle.
pub(super) fn header(
    agent: &Agent,
    detail: &str,
    dot: DotStyle,
    shape: RuntimeShape,
    paint: &Paint,
    actions: Actions<impl Fn(&ClickEvent, &mut Window, &mut App) + 'static>,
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
                .flex_1()
                .min_w_0()
                .truncate()
                .text_xs()
                .text_color(paint.muted_foreground),
        )
        .child(
            h_flex()
                .id(CHAT_ACTIONS_ID)
                .test_support()
                .flex_none()
                .gap_1()
                .items_center()
                .child(
                    Button::new(CHAT_SIDEKICK_ID)
                        .label(SIDEKICK)
                        .ghost()
                        .xsmall()
                        .disabled(actions.sidekick.is_err())
                        .tooltip(actions.sidekick.err().unwrap_or(NEW_SIDEKICK))
                        .on_click(actions.on_sidekick),
                )
                .child(actions.cli_toggle),
        )
}
