//! The status dot an agent's row and marker, the chat's header, an intent's
//! card and a Workspace's card draw: a box that holds one child, which draws
//! the dot's fill ([`DotFill`]) and whose id says which ([`dot_look_id`]).

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, Div, ElementId, Hsla, InteractiveElement as _, ParentElement as _, Styled as _,
    TestSupportExt as _,
};

use crate::view_models::{DotFill, DotStyle, SPLIT_BAND};
use crate::workspaces::RuntimeShape;

/// The opacity of a dimmed (quiet) dot.
const DIMMED: f32 = 0.5;

/// A status dot of `size` px in `style`
/// ([`state_dot`](crate::view_models::state_dot)), painted in `color` and
/// dimmed at half opacity. Its one child fills the box and draws the fill on
/// a circle with quads:
/// - Solid: a disc;
/// - Ring: a 2 px ring;
/// - Half: the ring above the box's centre and the disc below it;
/// - Split: the disc but for an unpainted band [`SPLIT_BAND`] of the box
///   tall, across its middle.
pub(crate) fn status_dot(style: DotStyle, size: f32, color: Hsla) -> Div {
    let disc = || div().size(px(size)).rounded_full().bg(color);
    let ring = || {
        div()
            .size(px(size))
            .rounded_full()
            .border_2()
            .border_color(color)
    };
    let middle = size / 2.;
    let look = match style.fill {
        DotFill::Solid => disc(),
        DotFill::Ring => ring(),
        DotFill::Half => div()
            .relative()
            .child(piece(ring(), 0., middle))
            .child(piece(disc(), middle, middle)),
        DotFill::Split => {
            let band = SPLIT_BAND * size;
            let height = middle - band / 2.;
            div()
                .relative()
                .child(piece(disc(), 0., height))
                .child(piece(disc(), middle + band / 2., height))
        }
    };
    div()
        .flex_none()
        .size(px(size))
        .when(style.dimmed, |this| this.opacity(DIMMED))
        .child(
            look.size_full()
                .id(dot_look_id(RuntimeShape::Circle, style.fill))
                .test_support(),
        )
}

/// The part of `whole`, a div of the dot's size, from `top` px down and
/// `height` px tall: a box across the dot's width that hides the rest.
fn piece(whole: Div, top: f32, height: f32) -> Div {
    div()
        .absolute()
        .left_0()
        .top(px(top))
        .w_full()
        .h(px(height))
        .overflow_hidden()
        .child(whole.absolute().left_0().top(px(-top)))
}

/// "dot-<shape>-<fill>", e.g. "dot-circle-half": the id of the child that
/// draws the dot.
pub fn dot_look_id(shape: RuntimeShape, fill: DotFill) -> ElementId {
    ElementId::Name(format!("dot-{}-{}", shape.as_str(), fill.as_str()).into())
}
