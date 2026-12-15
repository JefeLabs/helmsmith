//! The geometry of a status dot drawn in its runtime's shape
//! ([`RuntimeShape`]): each shape's closed outline in the dot's box, the
//! ring's hole, the outline's top and bottom, and Split's unpainted band.
//! Plain numbers, so the drawing and its tests read the same points.
//!
//! Points are `[x, y]` in px from the box's top-left, y downwards. Each shape
//! is regular about the box's centre, set by its circumradius as a share of
//! the box, so that its area is about the circle's (the triangle's is 81%:
//! its radius is capped) and no vertex lies further than 0.7 of the box from
//! the centre. A shape may so overhang its 8 px box by up to 1.6 px, and
//! still fits a 12 px disc about it. Sizes are px: they do not follow the
//! text size. The circle has no outline here: it is drawn with quads.

use crate::view_models::SPLIT_BAND;
use crate::workspaces::RuntimeShape;

/// The triangle's circumradius, as a share of the box: capped, so its points
/// stay within 0.7 of the box from the centre.
const TRIANGLE_RADIUS: f32 = 0.7;
/// The square's circumradius, as a share of the box (its side is 0.884).
const SQUARE_RADIUS: f32 = 0.625;
/// The pentagon's circumradius, as a share of the box.
const PENTAGON_RADIUS: f32 = 0.575;
/// The star's outer points' radius, as a share of the box; its inner points
/// lie at this over √3.
const STAR_RADIUS: f32 = 0.675;

/// The closed outline of `shape` in a box of `size` px, about the box's
/// centre; empty for the circle.
/// - Triangle and pentagon: regular, a point up.
/// - Square: its top edge flat.
/// - Star: six points, the first up, each followed by an inner corner.
pub fn outline(shape: RuntimeShape, size: f32) -> Vec<[f32; 2]> {
    let centre = size / 2.;
    match shape {
        RuntimeShape::Circle => Vec::new(),
        RuntimeShape::Triangle => polygon(centre, TRIANGLE_RADIUS * size, 3, -90.),
        RuntimeShape::Square => polygon(centre, SQUARE_RADIUS * size, 4, -135.),
        RuntimeShape::Pentagon => polygon(centre, PENTAGON_RADIUS * size, 5, -90.),
        RuntimeShape::Star => star(centre, STAR_RADIUS * size),
    }
}

/// The outline at half the size, about the box's centre (the ring's hole);
/// empty for the circle.
pub fn hole(shape: RuntimeShape, size: f32) -> Vec<[f32; 2]> {
    let centre = size / 2.;
    outline(shape, size)
        .into_iter()
        .map(|[x, y]| [centre + (x - centre) / 2., centre + (y - centre) / 2.])
        .collect()
}

/// The outline's top and bottom (the circle's: 0 and `size`).
pub fn extent(shape: RuntimeShape, size: f32) -> (f32, f32) {
    if shape == RuntimeShape::Circle {
        return (0., size);
    }
    outline(shape, size).into_iter().fold(
        (f32::INFINITY, f32::NEG_INFINITY),
        |(top, bottom), [_, y]| (top.min(y), bottom.max(y)),
    )
}

/// Split's unpainted band, top and bottom: [`SPLIT_BAND`] × `size` tall,
/// centred on the middle of the extent ([`extent`]).
pub fn band(shape: RuntimeShape, size: f32) -> (f32, f32) {
    let (top, bottom) = extent(shape, size);
    let middle = (top + bottom) / 2.;
    let half = SPLIT_BAND * size / 2.;
    (middle - half, middle + half)
}

/// The `sides` corners of a regular polygon of circumradius `radius` about
/// (`centre`, `centre`), the first at `first` degrees.
fn polygon(centre: f32, radius: f32, sides: u16, first: f32) -> Vec<[f32; 2]> {
    let step = 360. / f32::from(sides);
    (0..sides)
        .map(|k| corner(centre, radius, first + f32::from(k) * step))
        .collect()
}

/// A six-point star about (`centre`, `centre`): its points at `radius`, the
/// first straight up, each followed 30° on by an inner corner at
/// `radius / √3`.
fn star(centre: f32, radius: f32) -> Vec<[f32; 2]> {
    let inner = radius / 3_f32.sqrt();
    (0..6_u16)
        .flat_map(|k| {
            let angle = -90. + f32::from(k) * 60.;
            [
                corner(centre, radius, angle),
                corner(centre, inner, angle + 30.),
            ]
        })
        .collect()
}

/// The point `radius` from (`centre`, `centre`) at `degrees`, which turn
/// clockwise from the x axis since y runs downwards.
fn corner(centre: f32, radius: f32, degrees: f32) -> [f32; 2] {
    let (sin, cos) = degrees.to_radians().sin_cos();
    [centre + radius * cos, centre + radius * sin]
}
