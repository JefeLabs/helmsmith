//! The status dot an agent's row and marker, the chat's header, an intent's
//! card and a Workspace's card draw: a box that holds one child, which draws
//! the dot's fill ([`DotFill`]) in its runtime's shape ([`RuntimeShape`])
//! and whose id says which ([`dot_look_id`]).

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, point, px, Bounds, ContentMask, Div, ElementId, Hsla, InteractiveElement as _,
    ParentElement as _, Path, PathBuilder, Pixels, Point, Styled as _, TestSupportExt as _, Window,
};

use crate::dot_shapes::{band, extent, hole, outline};
use crate::view_models::{DotFill, DotStyle, SPLIT_BAND};
use crate::workspaces::RuntimeShape;

/// The opacity of a dimmed (quiet) dot.
const DIMMED: f32 = 0.5;
/// How far a shape reaches from its box's centre, as a share of the box: a
/// mask this wide never cuts a shape's overhang.
const REACH: f32 = 0.7;

/// A status dot of `size` px in `style`
/// ([`state_dot`](crate::view_models::state_dot)) and `shape`, painted in
/// `color` and dimmed at half opacity. Its one child fills the box and draws
/// the fill. The circle is drawn with quads:
/// - Solid: a disc;
/// - Ring: a 2 px ring;
/// - Half: the ring above the box's centre and the disc below it;
/// - Split: the disc but for an unpainted band [`SPLIT_BAND`] of the box
///   tall, across its middle.
///
/// Another shape is drawn as paths on a canvas, from its outline in
/// [`dot_shapes`](crate::dot_shapes), which may overhang the box:
/// - Solid: the outline filled;
/// - Ring: the outline and its hole filled as one path by the even-odd
///   rule, so the hole is left unpainted;
/// - Half: the ring above the box's centre and the filled outline below it;
/// - Split: the filled outline but for its band, across the middle of its
///   height.
pub(crate) fn status_dot(style: DotStyle, shape: RuntimeShape, size: f32, color: Hsla) -> Div {
    let look = if shape == RuntimeShape::Circle {
        circle(style.fill, size, color)
    } else {
        let fill = style.fill;
        div().relative().child(
            canvas(
                |_, _, _| (),
                move |bounds, (), window, _| {
                    paint_shape(shape, fill, size, color, bounds.origin, window);
                },
            )
            .absolute()
            .inset_0(),
        )
    };
    div()
        .flex_none()
        .size(px(size))
        .when(style.dimmed, |this| this.opacity(DIMMED))
        .child(
            look.size_full()
                .id(dot_look_id(shape, style.fill))
                .test_support(),
        )
}

/// The circle's look for `fill`, of `size` px in `color`, drawn with quads.
fn circle(fill: DotFill, size: f32, color: Hsla) -> Div {
    let disc = || div().size(px(size)).rounded_full().bg(color);
    let ring = || {
        div()
            .size(px(size))
            .rounded_full()
            .border_2()
            .border_color(color)
    };
    let middle = size / 2.;
    match fill {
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
    }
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

/// Paints `fill` on `shape` in `color`, in a box of `size` px whose top-left
/// is `origin`. Half's and Split's parts are the same paths, each cut to its
/// rows of the box by a content mask as wide as the shape may reach.
fn paint_shape(
    shape: RuntimeShape,
    fill: DotFill,
    size: f32,
    color: Hsla,
    origin: Point<Pixels>,
    window: &mut Window,
) {
    let at = |points: Vec<[f32; 2]>| -> Vec<Point<Pixels>> {
        points
            .into_iter()
            .map(|[x, y]| point(origin.x + px(x), origin.y + px(y)))
            .collect()
    };
    let solid = || filled(&[at(outline(shape, size))]);
    let ring = || filled(&[at(outline(shape, size)), at(hole(shape, size))]);
    let rows = |top: f32, bottom: f32| {
        let (left, right) = (size / 2. - REACH * size, size / 2. + REACH * size);
        ContentMask {
            bounds: Bounds::from_corners(
                point(origin.x + px(left), origin.y + px(top)),
                point(origin.x + px(right), origin.y + px(bottom)),
            ),
        }
    };
    let (top, bottom) = extent(shape, size);
    let middle = size / 2.;
    match fill {
        DotFill::Solid => paint(window, solid(), color, None),
        DotFill::Ring => paint(window, ring(), color, None),
        DotFill::Half => {
            paint(window, ring(), color, Some(rows(top, middle)));
            paint(window, solid(), color, Some(rows(middle, bottom)));
        }
        DotFill::Split => {
            let (gap_top, gap_bottom) = band(shape, size);
            paint(window, solid(), color, Some(rows(top, gap_top)));
            paint(window, solid(), color, Some(rows(gap_bottom, bottom)));
        }
    }
}

/// Paints `path` in `color` within `mask`; nothing when it was not built.
/// The dot's opacity reaches it through the window.
fn paint(window: &mut Window, path: Option<Path>, color: Hsla, mask: Option<ContentMask<Pixels>>) {
    if let Some(path) = path {
        window.with_content_mask(mask, |window| window.paint_path(path, color));
    }
}

/// One path that fills the closed `contours` by the even-odd rule (what
/// [`PathBuilder::fill`] makes), so a contour inside another is a hole;
/// `None` when it cannot be built.
fn filled(contours: &[Vec<Point<Pixels>>]) -> Option<Path> {
    let mut builder = PathBuilder::fill();
    for contour in contours {
        builder.add_polygon(contour, true);
    }
    builder.build().ok()
}

/// "dot-<shape>-<fill>", e.g. "dot-circle-half": the id of the child that
/// draws the dot.
pub fn dot_look_id(shape: RuntimeShape, fill: DotFill) -> ElementId {
    ElementId::Name(format!("dot-{}-{}", shape.as_str(), fill.as_str()).into())
}
