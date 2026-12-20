//! The geometry of the runtimes' dot shapes in the 8 px box every dot is
//! drawn in: each shape's outline, its ring's hole, the outline's height and
//! Split's band.

use helmsmith_desktop_app::app::dot_shapes::{band, extent, hole, outline};
use helmsmith_desktop_app::app::workspaces::RuntimeShape;

/// The dot's box, in px.
const D: f32 = 8.;
/// The box's centre.
const C: [f32; 2] = [D / 2., D / 2.];
/// How near two lengths, in px, count as equal.
const TOL: f32 = 1e-3 * D;

/// Every shape but the circle, which is drawn with quads and has no outline.
const DRAWN: [RuntimeShape; 4] = [
    RuntimeShape::Triangle,
    RuntimeShape::Square,
    RuntimeShape::Pentagon,
    RuntimeShape::Star,
];

/// The distance between `p` and `q`.
fn dist(p: [f32; 2], q: [f32; 2]) -> f32 {
    (p[0] - q[0]).hypot(p[1] - q[1])
}

/// The area inside the closed outline `points` (the shoelace formula).
fn area(points: &[[f32; 2]]) -> f32 {
    let next = points.iter().cycle().skip(1);
    let twice: f32 = points
        .iter()
        .zip(next)
        .map(|(p, q)| p[0] * q[1] - q[0] * p[1])
        .sum();
    twice.abs() / 2.
}

/// The least y of `points`.
fn least_y(points: &[[f32; 2]]) -> f32 {
    points.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min)
}

/// The points of `points` at their least y.
fn topmost(points: &[[f32; 2]]) -> Vec<[f32; 2]> {
    let top = least_y(points);
    points
        .iter()
        .copied()
        .filter(|p| (p[1] - top).abs() <= TOL)
        .collect()
}

#[test]
fn each_shape_has_its_vertices() {
    let lengths: Vec<usize> = RuntimeShape::ORDER
        .iter()
        .map(|&shape| outline(shape, D).len())
        .collect();
    assert_eq!(lengths, [0, 3, 4, 5, 12]);
}

#[test]
fn every_vertex_is_within_seven_tenths_of_the_box_from_its_centre() {
    for shape in RuntimeShape::ORDER {
        for p in outline(shape, D) {
            let far = dist(p, C);
            assert!(
                far <= 0.7 * D + TOL,
                "{shape:?}: {p:?} is {far} px from the centre"
            );
        }
    }
}

#[test]
fn each_shape_is_about_the_circle_s_area() {
    let circle = std::f32::consts::PI * (D / 2.).powi(2);
    for shape in DRAWN {
        let share = area(&outline(shape, D)) / circle;
        assert!(
            (0.80..=1.01).contains(&share),
            "{shape:?}: {share} of the circle's area"
        );
    }
}

#[test]
fn each_shape_reaches_its_radius_and_its_extent_is_its_outline_s() {
    let radii = [
        (RuntimeShape::Triangle, 0.7),
        (RuntimeShape::Square, 0.625),
        (RuntimeShape::Pentagon, 0.575),
        (RuntimeShape::Star, 0.675),
    ];
    for (shape, share) in radii {
        let points = outline(shape, D);
        let far = points.iter().map(|&p| dist(p, C)).fold(0., f32::max);
        assert!(
            (far - share * D).abs() <= TOL,
            "{shape:?}: the farthest vertex is {far} px from the centre, not {}",
            share * D
        );
        let greatest_y = points
            .iter()
            .map(|p| p[1])
            .fold(f32::NEG_INFINITY, f32::max);
        let (top, bottom) = extent(shape, D);
        assert!(
            (top - least_y(&points)).abs() <= TOL && (bottom - greatest_y).abs() <= TOL,
            "{shape:?}: the extent is {top}..{bottom}, the outline's {}..{greatest_y}",
            least_y(&points)
        );
    }
    let star = outline(RuntimeShape::Star, D);
    let near = star
        .iter()
        .map(|&p| dist(p, C))
        .fold(f32::INFINITY, f32::min);
    let inner = 0.675 * D / 3_f32.sqrt();
    assert!(
        (near - inner).abs() <= TOL,
        "the star's inner corners are {near} px from the centre, not {inner}"
    );
}

#[test]
fn the_square_has_a_flat_top_and_the_others_a_point_up() {
    let top = topmost(&outline(RuntimeShape::Square, D));
    assert_eq!(top.len(), 2, "the square's top edge: {top:?}");
    for shape in [
        RuntimeShape::Triangle,
        RuntimeShape::Pentagon,
        RuntimeShape::Star,
    ] {
        let top = topmost(&outline(shape, D));
        assert_eq!(top.len(), 1, "{shape:?}'s top: {top:?}");
        assert!(
            (top[0][0] - C[0]).abs() <= TOL,
            "{shape:?}'s point is at {:?}, not over the centre",
            top[0]
        );
    }
}

#[test]
fn the_hole_is_the_outline_halved_about_the_centre() {
    for shape in RuntimeShape::ORDER {
        let outline = outline(shape, D);
        let hole = hole(shape, D);
        assert_eq!(hole.len(), outline.len(), "{shape:?}");
        for (&h, o) in hole.iter().zip(&outline) {
            let want = [C[0] + (o[0] - C[0]) / 2., C[1] + (o[1] - C[1]) / 2.];
            assert!(
                dist(h, want) <= TOL,
                "{shape:?}: the hole has {h:?} for {want:?}"
            );
        }
    }
}

#[test]
fn split_s_band_is_a_quarter_of_the_box_on_the_middle_of_the_height() {
    let middles = [
        (RuntimeShape::Circle, D / 2.),
        (RuntimeShape::Triangle, D / 2. - 0.175 * D),
        (RuntimeShape::Square, D / 2.),
        (RuntimeShape::Pentagon, D / 2. - 0.055 * D),
        (RuntimeShape::Star, D / 2.),
    ];
    for (shape, want) in middles {
        let (top, bottom) = band(shape, D);
        assert!(
            (bottom - top - 0.25 * D).abs() <= TOL,
            "{shape:?}: the band is {} px tall",
            bottom - top
        );
        let middle = (top + bottom) / 2.;
        let (high, low) = extent(shape, D);
        assert!(
            (middle - (high + low) / 2.).abs() <= TOL,
            "{shape:?}: the band's middle {middle} is not the outline's, of {high}..{low}"
        );
        assert!(
            (middle - want).abs() <= 0.01 * D,
            "{shape:?}: the band's middle is {middle}, not {want}"
        );
    }
}

#[test]
fn no_part_of_a_fill_is_too_thin() {
    for shape in DRAWN {
        let (high, low) = extent(shape, D);
        let (top, bottom) = band(shape, D);
        assert!(
            top - high >= 0.3 * D - TOL,
            "{shape:?}: Split's upper part is {} px",
            top - high
        );
        assert!(
            low - bottom >= 0.3 * D - TOL,
            "{shape:?}: Split's lower part is {} px",
            low - bottom
        );
        assert!(
            low - D / 2. >= 0.35 * D - TOL,
            "{shape:?}: Half's filled part is {} px",
            low - D / 2.
        );
        let shown = D / 2. - least_y(&hole(shape, D));
        assert!(
            shown >= 0.2 * D - TOL,
            "{shape:?}: the hole shows {shown} px above Half's cut"
        );
    }
}
