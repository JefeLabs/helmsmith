//! The status dot an agent's row and marker, the chat's header, an intent's
//! card and a Workspace's card draw: a box that holds one child, which draws
//! the dot's fill ([`DotFill`]) in its runtime's shape ([`RuntimeShape`])
//! and whose id says which ([`dot_look_id`]).

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, point, px, Bounds, ContentMask, Div, ElementId, FillOptions, FillRule, Hsla,
    InteractiveElement as _, ParentElement as _, Path, PathBuilder, PathStyle, Pixels, Point,
    Styled as _, TestSupportExt as _, Window,
};

use crate::dot_shapes::{band, extent, hole, outline};
use crate::view_models::{DotFill, DotStyle, SPLIT_BAND};
use crate::workspaces::RuntimeShape;

/// The opacity of a dimmed (quiet) dot.
const DIMMED: f32 = 0.5;
/// How far a shape reaches from its box's centre, as a share of the box: a
/// mask this wide never cuts a shape's overhang.
const REACH: f32 = 0.7;

/// A status dot of `size` px in `style` (an agent state's dot, made by the
/// agents' model) and `shape`, painted in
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

/// One part of a shape's fill: closed contours in the box's coordinates,
/// filled together as one path by the even-odd rule, and the rows of the box
/// it is cut to, top and bottom (`None`: every row).
struct Part {
    contours: Vec<Vec<[f32; 2]>>,
    rows: Option<(f32, f32)>,
}

/// The parts that paint `fill` on `shape` in a box of `size` px:
/// - Solid: the outline;
/// - Ring: the outline and its hole, in one part, so the hole is unpainted;
/// - Half: the ring from the outline's top to the box's centre, and the
///   outline from there to its bottom;
/// - Split: the outline above its band ([`band`]) and below it.
fn parts(shape: RuntimeShape, fill: DotFill, size: f32) -> Vec<Part> {
    let solid = || vec![outline(shape, size)];
    let ring = || vec![outline(shape, size), hole(shape, size)];
    let (top, bottom) = extent(shape, size);
    let middle = size / 2.;
    match fill {
        DotFill::Solid => vec![Part {
            contours: solid(),
            rows: None,
        }],
        DotFill::Ring => vec![Part {
            contours: ring(),
            rows: None,
        }],
        DotFill::Half => vec![
            Part {
                contours: ring(),
                rows: Some((top, middle)),
            },
            Part {
                contours: solid(),
                rows: Some((middle, bottom)),
            },
        ],
        DotFill::Split => {
            let (gap_top, gap_bottom) = band(shape, size);
            vec![
                Part {
                    contours: solid(),
                    rows: Some((top, gap_top)),
                },
                Part {
                    contours: solid(),
                    rows: Some((gap_bottom, bottom)),
                },
            ]
        }
    }
}

/// Paints `fill` on `shape` in `color`, in a box of `size` px whose top-left
/// is `origin`: each of its [`parts`] as one path, cut to its rows of the box
/// by a content mask as wide as the shape may reach.
fn paint_shape(
    shape: RuntimeShape,
    fill: DotFill,
    size: f32,
    color: Hsla,
    origin: Point<Pixels>,
    window: &mut Window,
) {
    let at = |[x, y]: [f32; 2]| point(origin.x + px(x), origin.y + px(y));
    let (left, right) = (size / 2. - REACH * size, size / 2. + REACH * size);
    for part in parts(shape, fill, size) {
        let contours: Vec<Vec<Point<Pixels>>> = part
            .contours
            .into_iter()
            .map(|contour| contour.into_iter().map(at).collect())
            .collect();
        let mask = part.rows.map(|(top, bottom)| ContentMask {
            bounds: Bounds::from_corners(at([left, top]), at([right, bottom])),
        });
        paint(window, filled(&contours), color, mask);
    }
}

/// Paints `path` in `color` within `mask`; nothing when it was not built.
/// The dot's opacity reaches it through the window.
fn paint(window: &mut Window, path: Option<Path>, color: Hsla, mask: Option<ContentMask<Pixels>>) {
    if let Some(path) = path {
        window.with_content_mask(mask, |window| window.paint_path(path, color));
    }
}

/// One path that fills the closed `contours` by the even-odd rule, so a
/// contour inside another is a hole. The rule is set here, not left to the
/// builder's default: under the non-zero rule a ring's hole, which winds as
/// its outline does, would be painted in. `None` when it cannot be built.
fn filled(contours: &[Vec<Point<Pixels>>]) -> Option<Path> {
    let mut builder = PathBuilder::fill().with_style(PathStyle::Fill(FillOptions {
        fill_rule: FillRule::EvenOdd,
    }));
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

#[cfg(test)]
mod tests {
    use super::parts;
    use crate::dot_shapes::band;
    use crate::view_models::DotFill;
    use crate::workspaces::RuntimeShape;

    const D: f32 = 8.;

    /// Whether `p` lies inside the closed polygon `contour` (ray casting).
    fn inside(contour: &[[f32; 2]], p: [f32; 2]) -> bool {
        let mut odd = false;
        for (i, a) in contour.iter().enumerate() {
            let b = contour[(i + 1) % contour.len()];
            if (a[1] > p[1]) != (b[1] > p[1])
                && p[0] < a[0] + (p[1] - a[1]) * (b[0] - a[0]) / (b[1] - a[1])
            {
                odd = !odd;
            }
        }
        odd
    }

    /// Whether `fill` paints `p` on `shape`: inside an odd number of a part's
    /// contours (the even-odd rule), within that part's rows.
    fn painted(shape: RuntimeShape, fill: DotFill, p: [f32; 2]) -> bool {
        parts(shape, fill, D).iter().any(|part| {
            part.rows
                .is_none_or(|(top, bottom)| (top..bottom).contains(&p[1]))
                && part.contours.iter().filter(|c| inside(c, p)).count() % 2 == 1
        })
    }

    #[test]
    fn each_fill_paints_its_own_part_of_every_shape() {
        let above = [D / 2., D / 2. - 0.1 * D];
        let below = [D / 2., D / 2. + 0.1 * D];
        for shape in [
            RuntimeShape::Triangle,
            RuntimeShape::Square,
            RuntimeShape::Pentagon,
            RuntimeShape::Star,
        ] {
            let (gap_top, gap_bottom) = band(shape, D);
            let in_band = [D / 2., (gap_top + gap_bottom) / 2.];
            assert!(painted(shape, DotFill::Solid, above), "{shape:?}: solid");
            assert!(
                !painted(shape, DotFill::Ring, above),
                "{shape:?}: the ring's hole"
            );
            assert!(
                !painted(shape, DotFill::Ring, below),
                "{shape:?}: the ring's hole"
            );
            assert!(
                !painted(shape, DotFill::Half, above),
                "{shape:?}: half's ring"
            );
            assert!(
                painted(shape, DotFill::Half, below),
                "{shape:?}: half's disc"
            );
            assert!(painted(shape, DotFill::Solid, in_band), "{shape:?}: inside");
            assert!(
                !painted(shape, DotFill::Split, in_band),
                "{shape:?}: the band"
            );
        }
    }
}
