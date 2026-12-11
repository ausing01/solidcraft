//! Tests of the machining geometry. Expected values are derived by hand in each test.

use std::f64::consts::PI;

use cad_geom::prelude::*;
use cad_values::{Loop2, Plane, Region2, Vec2, Vec3};

use super::*;
use crate::plan::{circle_sites, contour, drill, face, levels, pocket};

fn v(x: f64, y: f64) -> Vec2 {
    Vec2::new(x, y)
}

fn polygon(pts: &[(f64, f64)]) -> Region2 {
    Region2 {
        outer: Loop2::polygon(&pts.iter().map(|p| v(p.0, p.1)).collect::<Vec<_>>()),
        holes: vec![],
    }
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Region2 {
    polygon(&[(x0, y0), (x1, y0), (x1, y1), (x0, y1)])
}

fn area(loops: &[Loop2]) -> f64 {
    loops.iter().map(Loop2::signed_area).sum()
}

fn close(a: f64, b: f64, tol: f64) {
    assert!((a - b).abs() <= tol, "{a} is not within {tol} of {b}");
}

fn near(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

/// Every point of the offset loops is `d` from the boundary, and every loop is closed.
fn check_offset(regions: &[Region2], d: f64, loops: &[Loop2]) {
    let shape = Shape::from_regions(regions, 0.01).unwrap();
    for lp in loops {
        assert!(lp.is_closed(1e-3), "open loop");
        for p in lp.polyline(0.001).into_vec() {
            close(shape.dist(p), d.abs(), 1e-3);
        }
    }
}

fn tool(d: f64) -> Tool {
    Tool {
        id: 1,
        name: "T1".into(),
        kind: ToolKind::FlatEndMill,
        diameter: d,
        flutes: 2,
        corner_radius: 0.0,
        tip_angle: 118.0,
        flute_length: None,
        shank_diameter: None,
        cutting: Cutting::default(),
    }
}

fn drill_tool(d: f64) -> Tool {
    Tool {
        kind: ToolKind::Drill,
        ..tool(d)
    }
}

const FEEDS: Feeds = Feeds {
    cut: 600.0,
    plunge: 200.0,
    entry: 300.0,
};

fn cut(top: f64, bottom: f64, stepdown: f64) -> Cut {
    Cut {
        heights: Heights {
            clearance: 10.0,
            retract: top + 2.0,
            top,
            bottom,
        },
        feeds: FEEDS,
        stepdown,
    }
}

fn plunge_contour(side: Side, direction: Direction) -> ContourParams {
    ContourParams {
        side,
        direction,
        allowance: 0.0,
        entry: Entry::PLUNGE,
    }
}

fn plunge_pocket(stepover: f64, direction: Direction) -> PocketParams {
    PocketParams {
        direction,
        stepover,
        allowance: 0.0,
        finish: false,
        entry: Entry::PLUNGE,
    }
}

fn entry(mode: EntryMode, ramp: f64, helix: f64, dia: f64) -> Entry {
    Entry {
        mode,
        ramp_angle: ramp,
        helix_angle: helix,
        helix_diameter: dia,
    }
}

fn cutting_points(path: &Toolpath, below: f64) -> Vec<Vec3> {
    path.points(0.005)
        .into_iter()
        .filter(|(p, cutting)| *cutting && p.z < below)
        .map(|(p, _)| p)
        .collect()
}

fn lowest(path: &Toolpath) -> f64 {
    path.points(0.005)
        .iter()
        .fold(f64::INFINITY, |m, (p, _)| m.min(p.z))
}

/// Distance in XY from `q` to the nearest cut made entirely below `below`.
fn dist_to_cuts(path: &Toolpath, below: f64, q: Vec2) -> f64 {
    let flat = |p: Vec3| Vec3::new(p.x, p.y, 0.0);
    let pts = path.points(0.005);
    pts.windows(2)
        .filter(|w| w[1].1 && w[0].0.z < below && w[1].0.z < below)
        .map(|w| q.extend(0.0).dist_to_segment(flat(w[0].0), flat(w[1].0)))
        .fold(f64::INFINITY, f64::min)
}

/// Twice the signed area swept by the cutting points below `below`: negative when the tool runs
/// clockwise seen from above.
fn turning(path: &Toolpath, below: f64) -> f64 {
    let pts = cutting_points(path, below);
    pts.iter()
        .zip(pts.iter().cycle().skip(1))
        .map(|(a, b)| a.x * b.y - a.y * b.x)
        .sum()
}

/// The cutting moves that go down and sideways at once (ramps and helixes): start, end, feed,
/// and the arc's centre for an arc.
fn slanted(t: &Toolpath) -> Vec<(Vec3, Vec3, f64, Option<Vec2>)> {
    let mut at: Option<Vec3> = None;
    let mut out = Vec::new();
    for m in &t.expanded() {
        let (to, feed, centre) = match *m {
            Move::Feed { to, feed } => (to, feed, None),
            Move::Arc {
                to, center, feed, ..
            } => (to, feed, Some(center)),
            _ => {
                at = m.target().or(at);
                continue;
            }
        };
        if let Some(a) = at
            && a.z - to.z > 1e-9
            && (centre.is_some() || v(a.x, a.y).dist(v(to.x, to.y)) > 1e-9)
        {
            out.push((a, to, feed, centre));
        }
        at = Some(to);
    }
    out
}

// --------------------------------------------------------------------------------- offsetting

#[test]
fn square_offsets_to_a_smaller_square_and_to_a_rounded_larger_one() {
    let r = [rect(0.0, 0.0, 40.0, 30.0)];
    let inner = offset_regions(&r, 5.0, 0.01).unwrap();
    assert_eq!(inner.len(), 1);
    close(area(&inner), 30.0 * 20.0, 1e-6);
    check_offset(&r, 5.0, &inner);
    // Grown by d: area + perimeter × d + π d² (four quarter circles at the corners).
    let outer = offset_regions(&r, -5.0, 0.01).unwrap();
    assert_eq!(outer.len(), 1);
    close(area(&outer), 1200.0 + 140.0 * 5.0 + PI * 25.0, 1e-6);
    check_offset(&r, 5.0, &outer);
}

#[test]
fn inside_corner_of_an_l_shape_is_rounded() {
    // Two 30×10 arms that share a 10×10 square, plus the part of the 5×5 square at the inside
    // corner that is at least 5 from the corner.
    let l = [polygon(&[
        (0.0, 0.0),
        (40.0, 0.0),
        (40.0, 20.0),
        (20.0, 20.0),
        (20.0, 40.0),
        (0.0, 40.0),
    ])];
    let inner = offset_regions(&l, 5.0, 0.01).unwrap();
    assert_eq!(inner.len(), 1);
    close(area(&inner), 500.0 + 25.0 - 25.0 * PI / 4.0, 1e-6);
    check_offset(&l, 5.0, &inner);
}

#[test]
fn circles_and_holes_offset_exactly() {
    let disc = [Region2 {
        outer: Loop2::circle(v(3.0, -2.0), 10.0),
        holes: vec![],
    }];
    close(
        area(&offset_regions(&disc, 3.0, 0.01).unwrap()),
        49.0 * PI,
        1e-6,
    );
    close(
        area(&offset_regions(&disc, -3.0, 0.01).unwrap()),
        169.0 * PI,
        1e-6,
    );
    // A hole grows as its region shrinks.
    let plate = [Region2 {
        outer: rect(0.0, 0.0, 40.0, 40.0).outer,
        holes: vec![Loop2::circle(v(20.0, 20.0), 5.0).reversed()],
    }];
    let inner = offset_regions(&plate, 3.0, 0.01).unwrap();
    assert_eq!(inner.len(), 2);
    close(area(&inner), 34.0 * 34.0 - 64.0 * PI, 1e-6);
    check_offset(&plate, 3.0, &inner);
    // Hole loops given counter-clockwise are turned round.
    let ccw_hole = [Region2 {
        outer: rect(0.0, 0.0, 40.0, 40.0).outer,
        holes: vec![Loop2::circle(v(20.0, 20.0), 5.0)],
    }];
    close(
        area(&offset_regions(&ccw_hole, 3.0, 0.01).unwrap()),
        34.0 * 34.0 - 64.0 * PI,
        1e-6,
    );
}

#[test]
fn narrow_neck_splits_the_offset_and_a_small_region_vanishes() {
    let dumbbell = [polygon(&[
        (0.0, 0.0),
        (20.0, 0.0),
        (20.0, 8.0),
        (30.0, 8.0),
        (30.0, 0.0),
        (50.0, 0.0),
        (50.0, 20.0),
        (30.0, 20.0),
        (30.0, 12.0),
        (20.0, 12.0),
        (20.0, 20.0),
        (0.0, 20.0),
    ])];
    let inner = offset_regions(&dumbbell, 3.0, 0.01).unwrap();
    assert_eq!(
        inner.len(),
        2,
        "the 4 mm neck is too narrow for a 3 mm offset"
    );
    check_offset(&dumbbell, 3.0, &inner);
    for lp in &inner {
        // A 14×14 square plus a small bulge towards the neck.
        let a = lp.signed_area();
        assert!(a > 196.0 && a < 200.0, "{a}");
    }
    // At 1.5 the neck stays open.
    assert_eq!(offset_regions(&dumbbell, 1.5, 0.01).unwrap().len(), 1);
    assert!(
        offset_regions(&[rect(0.0, 0.0, 10.0, 10.0)], 6.0, 0.01)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn polygon_with_many_shallow_corners_offsets_to_one_loop() {
    // A regular 720-gon: neighbouring sides turn by half a degree.
    let (n, radius) = (720usize, 25.0);
    let pts: Vec<(f64, f64)> = (0..n)
        .map(|i| {
            let a = i as f64 * 2.0 * PI / n as f64;
            (
                radius * cad_geom::det::cos(a),
                radius * cad_geom::det::sin(a),
            )
        })
        .collect();
    let gon = [polygon(&pts)];
    let half = PI / n as f64;
    let (apothem, perimeter) = (
        radius * cad_geom::det::cos(half),
        2.0 * n as f64 * radius * cad_geom::det::sin(half),
    );
    let inner = offset_regions(&gon, 4.0, 0.01).unwrap();
    assert_eq!(inner.len(), 1);
    close(
        area(&inner),
        n as f64 * (apothem - 4.0) * (apothem - 4.0) * cad_geom::det::tan(half),
        1e-3,
    );
    let outer = offset_regions(&gon, -4.0, 0.01).unwrap();
    assert_eq!(outer.len(), 1);
    close(
        area(&outer),
        n as f64 * apothem * apothem * cad_geom::det::tan(half) + perimeter * 4.0 + PI * 16.0,
        1e-3,
    );
}

#[test]
fn hostile_offsets_are_errors_not_panics() {
    let r = [rect(0.0, 0.0, 10.0, 10.0)];
    for d in [f64::NAN, f64::INFINITY] {
        assert!(offset_regions(&r, d, 0.01).is_err());
    }
    for tol in [0.0, -1.0, f64::NAN] {
        assert!(offset_regions(&r, 1.0, tol).is_err());
    }
    assert!(
        offset_regions(
            &[polygon(&[(0.0, 0.0), (f64::NAN, 0.0), (1.0, 1.0)])],
            1.0,
            0.01
        )
        .is_err()
    );
    assert!(
        offset_regions(&[polygon(&[(0.0, 0.0), (1.0, 0.0), (2.0, 0.0)])], 1.0, 0.01).is_err(),
        "no area"
    );
    let many: Vec<(f64, f64)> = (0..5000)
        .map(|i| (f64::from(i), f64::from(i % 2)))
        .chain([(5000.0, 10.0), (0.0, 10.0)])
        .collect();
    assert!(
        offset_regions(&[polygon(&many)], 0.1, 0.01).is_err(),
        "too many pieces"
    );
}

// ------------------------------------------------------------------------------------ planning

#[test]
fn depth_passes_are_equal_and_end_on_the_bottom() {
    assert_eq!(levels(0.0, -6.0, 2.0).unwrap(), vec![-2.0, -4.0, -6.0]);
    let l = levels(0.0, -5.0, 2.0).unwrap();
    assert_eq!(l.len(), 3);
    close(l[0], -5.0 / 3.0, 1e-12);
    assert_eq!(l[2], -5.0);
    assert_eq!(levels(0.0, -1.0, 5.0).unwrap(), vec![-1.0]);
    assert!(
        levels(0.0, 0.0, 1.0).is_err()
            && levels(0.0, -1.0, 0.0).is_err()
            && levels(0.0, -1e9, 1e-3).is_err()
    );
}

#[test]
fn climb_runs_clockwise_around_a_part_and_counter_clockwise_in_a_pocket() {
    // With a clockwise (M3) spindle, climb milling has the wall on the right of the travel.
    let regions = [rect(0.0, 0.0, 40.0, 30.0)];
    let c = cut(0.0, -3.0, 3.0);
    let run = |side, direction| {
        contour(
            &regions,
            &tool(6.0),
            &plunge_contour(side, direction),
            &c,
            0.01,
        )
        .unwrap()
        .toolpath
    };
    assert!(
        turning(&run(Side::Outside, Direction::Climb), -2.9) < 0.0,
        "climb outside is clockwise"
    );
    assert!(
        turning(&run(Side::Outside, Direction::Conventional), -2.9) > 0.0,
        "conventional outside is counter-clockwise"
    );
    assert!(
        turning(&run(Side::Inside, Direction::Climb), -2.9) > 0.0,
        "climb inside an opening is counter-clockwise"
    );
    assert!(turning(&run(Side::Inside, Direction::Conventional), -2.9) < 0.0);
    assert!(
        turning(&run(Side::On, Direction::Climb), -2.9) < 0.0,
        "on the line, the profile is the part"
    );
    let pocketed = |direction| {
        pocket(
            &regions,
            &tool(6.0),
            &plunge_pocket(6.0, direction),
            &c,
            0.01,
        )
        .unwrap()
        .toolpath
    };
    // One ring only (the stepover is wider than the pocket): its turning is the whole sum.
    let one_ring = pocket(
        &[rect(0.0, 0.0, 12.0, 10.0)],
        &tool(6.0),
        &plunge_pocket(6.0, Direction::Climb),
        &c,
        0.01,
    )
    .unwrap()
    .toolpath;
    assert!(
        turning(&one_ring, -2.9) > 0.0,
        "climb in a pocket is counter-clockwise"
    );
    assert!(turning(&pocketed(Direction::Climb), -2.9) > 0.0);
    assert!(turning(&pocketed(Direction::Conventional), -2.9) < 0.0);
}

#[test]
fn an_outside_contour_stays_a_tool_radius_from_the_part_with_true_arcs() {
    let regions = [rect(0.0, 0.0, 40.0, 30.0)];
    let c = cut(0.0, -6.0, 3.0);
    let path = contour(
        &regions,
        &tool(6.0),
        &plunge_contour(Side::Outside, Direction::Climb),
        &c,
        0.01,
    )
    .unwrap()
    .toolpath;
    // Two passes round the rounded rectangle 3 mm outside the part, and 8 mm of plunging
    // (retract 2 → top 0 → −3 → −6).
    let stats = path.stats(Vec3::new(0.0, 0.0, 10.0), 5000.0);
    close(stats.feed_length, 2.0 * (140.0 + 6.0 * PI) + 8.0, 1e-6);
    close(
        stats.feed_minutes,
        2.0 * (140.0 + 6.0 * PI) / 600.0 + 8.0 / 200.0,
        1e-9,
    );
    // The corners are four arcs a pass, written as arc moves.
    assert_eq!(
        path.moves
            .iter()
            .filter(|m| matches!(m, Move::Arc { .. }))
            .count(),
        8
    );
    for p in cutting_points(&path, 0.0) {
        let outside = v(p.x.clamp(0.0, 40.0) - p.x, p.y.clamp(0.0, 30.0) - p.y).len();
        close(outside, 3.0, 1e-6);
    }
    // Inside an opening the tool must fit.
    let inside = plunge_contour(Side::Inside, Direction::Climb);
    assert!(contour(&[rect(0.0, 0.0, 5.0, 5.0)], &tool(6.0), &inside, &c, 0.01).is_err());
    let inner = contour(&regions, &tool(6.0), &inside, &c, 0.01)
        .unwrap()
        .toolpath;
    close(
        inner.stats(Vec3::ZERO, 5000.0).feed_length,
        2.0 * 2.0 * (34.0 + 24.0) + 8.0,
        1e-6,
    );
}

#[test]
fn an_outside_contour_of_a_part_with_a_hole_cuts_the_hole_first() {
    let part = Region2 {
        outer: rect(0.0, 0.0, 40.0, 40.0).outer,
        holes: vec![rect(15.0, 15.0, 25.0, 25.0).outer.reversed()],
    };
    let path = contour(
        &[part],
        &tool(4.0),
        &plunge_contour(Side::Outside, Direction::Climb),
        &cut(0.0, -2.0, 2.0),
        0.01,
    )
    .unwrap()
    .toolpath;
    let first = cutting_points(&path, -1.0)[0];
    assert!(
        first.x > 15.0 && first.x < 25.0 && first.y > 15.0 && first.y < 25.0,
        "{first:?}"
    );
}

#[test]
fn a_contour_without_outlines_or_with_a_drill_is_an_error() {
    let c = cut(0.0, -2.0, 1.0);
    let p = plunge_contour(Side::Outside, Direction::Climb);
    assert!(contour(&[], &tool(6.0), &p, &c, 0.01).is_err());
    assert!(
        contour(
            &[rect(0.0, 0.0, 10.0, 10.0)],
            &drill_tool(6.0),
            &p,
            &c,
            0.01
        )
        .is_err()
    );
    assert!(
        contour(
            &[rect(0.0, 0.0, 10.0, 10.0)],
            &tool(6.0),
            &ContourParams {
                allowance: 7.0,
                ..p
            },
            &c,
            0.01
        )
        .is_err()
    );
    assert!(contour(&[rect(0.0, 0.0, 10.0, 10.0)], &tool(6.0), &p, &c, 0.0).is_err());
}

#[test]
fn pocket_stays_inside_the_walls_and_clears_everything_the_tool_can_reach() {
    let regions = [rect(0.0, 0.0, 40.0, 30.0)];
    let path = pocket(
        &regions,
        &tool(6.0),
        &plunge_pocket(2.5, Direction::Climb),
        &cut(0.0, -5.0, 2.0),
        0.01,
    )
    .unwrap()
    .toolpath;
    close(lowest(&path), -5.0, 1e-12);
    for p in cutting_points(&path, 0.0) {
        assert!(
            p.x >= 3.0 - 1e-6 && p.x <= 37.0 + 1e-6 && p.y >= 3.0 - 1e-6 && p.y <= 27.0 + 1e-6,
            "gouge at {p:?}"
        );
    }
    for i in 0..=34 {
        for j in 0..=24 {
            let q = v(3.0 + f64::from(i), 3.0 + f64::from(j));
            let d = dist_to_cuts(&path, -5.0 + 1e-6, q);
            assert!(d <= 3.0 + 0.01, "{q:?} is {d} from the nearest pass");
        }
    }
}

#[test]
fn pocket_goes_round_an_island() {
    let island = Loop2::circle(v(30.0, 20.0), 5.0);
    let regions = [Region2 {
        outer: rect(0.0, 0.0, 60.0, 40.0).outer,
        holes: vec![island],
    }];
    let params = PocketParams {
        allowance: 0.5,
        ..plunge_pocket(3.0, Direction::Conventional)
    };
    let path = pocket(&regions, &tool(6.0), &params, &cut(0.0, -2.0, 2.0), 0.01)
        .unwrap()
        .toolpath;
    let shape = Shape::from_regions(&regions, 0.01).unwrap();
    for p in cutting_points(&path, 0.0) {
        // Tool radius 3 plus 0.5 left on the walls.
        assert!(shape.clear(v(p.x, p.y), 3.5 - 1e-4), "gouge at {p:?}");
    }
    for i in 0..=60 {
        for j in 0..=40 {
            let q = v(f64::from(i), f64::from(j));
            if shape.clear(q, 3.5 + 1e-3) {
                let d = dist_to_cuts(&path, 0.0, q);
                assert!(d <= 3.0 + 0.01, "{q:?} is {d} from the nearest pass");
            }
        }
    }
}

#[test]
fn pocket_with_passes_up_to_a_diameter_apart_still_clears_the_middle() {
    let regions = [rect(0.0, 0.0, 40.0, 30.0)];
    for stepover in [5.0, 6.0, 4.0] {
        let path = pocket(
            &regions,
            &tool(6.0),
            &plunge_pocket(stepover, Direction::Climb),
            &cut(0.0, -2.0, 2.0),
            0.01,
        )
        .unwrap()
        .toolpath;
        for p in cutting_points(&path, 0.0) {
            assert!(
                p.x >= 3.0 - 1e-6 && p.x <= 37.0 + 1e-6 && p.y >= 3.0 - 1e-6 && p.y <= 27.0 + 1e-6,
                "{stepover}: gouge at {p:?}"
            );
        }
        for i in 0..=68 {
            for j in 0..=48 {
                let q = v(3.0 + f64::from(i) * 0.5, 3.0 + f64::from(j) * 0.5);
                let d = dist_to_cuts(&path, -2.0 + 1e-6, q);
                assert!(
                    d <= 3.0 + 0.01,
                    "{stepover}: {q:?} is {d} from the nearest pass"
                );
            }
        }
    }
    assert!(
        pocket(
            &regions,
            &tool(6.0),
            &plunge_pocket(6.5, Direction::Climb),
            &cut(0.0, -2.0, 2.0),
            0.01
        )
        .is_err()
    );
}

#[test]
fn a_finish_pass_runs_along_the_walls_at_full_depth() {
    let regions = [rect(0.0, 0.0, 40.0, 30.0)];
    let params = PocketParams {
        allowance: 0.3,
        finish: true,
        ..plunge_pocket(2.5, Direction::Climb)
    };
    let plan = pocket(&regions, &tool(6.0), &params, &cut(0.0, -4.0, 2.0), 0.01).unwrap();
    // Some cut at full depth runs a tool radius from the wall.
    let pts = cutting_points(&plan.toolpath, -3.9);
    let at_wall = pts.windows(2).any(|w| {
        near(w[0].x, 3.0, 1e-6) && near(w[1].x, 3.0, 1e-6) && (w[0].y - w[1].y).abs() > 20.0
    });
    assert!(at_wall);
    let none = PocketParams {
        finish: true,
        ..plunge_pocket(2.5, Direction::Climb)
    };
    let warned = pocket(&regions, &tool(6.0), &none, &cut(0.0, -4.0, 2.0), 0.01).unwrap();
    assert!(warned.warnings.iter().any(|w| w.contains("finish")));
}

#[test]
fn rapids_between_features_go_through_the_clearance_height() {
    let regions = [rect(0.0, 0.0, 10.0, 10.0), rect(30.0, 0.0, 40.0, 10.0)];
    let path = pocket(
        &regions,
        &tool(4.0),
        &plunge_pocket(1.6, Direction::Climb),
        &cut(0.0, -2.0, 1.0),
        0.01,
    )
    .unwrap()
    .toolpath;
    let mut at: Option<Vec3> = None;
    for m in &path.moves {
        if let (Move::Rapid { to }, Some(a)) = (m, at)
            && v(a.x, a.y).dist(v(to.x, to.y)) > 1e-9
        {
            assert!(
                near(a.z, 10.0, 1e-9) && near(to.z, 10.0, 1e-9),
                "a rapid across at {a:?} → {to:?}"
            );
        }
        at = m.target().or(at);
    }
}

#[test]
fn ramps_never_go_steeper_than_asked_and_keep_the_floor_cleared() {
    let regions = [rect(0.0, 0.0, 40.0, 30.0)];
    let ramp = entry(EntryMode::Ramp, 3.0, 3.0, 0.0);
    let c = cut(0.0, -6.0, 3.0);
    let path = contour(
        &regions,
        &tool(6.0),
        &ContourParams {
            entry: ramp,
            ..plunge_contour(Side::Outside, Direction::Climb)
        },
        &c,
        0.01,
    )
    .unwrap()
    .toolpath;
    let lap = 140.0 + 6.0 * PI;
    // Each pass ramps once round the loop and cuts it flat; 2 mm from the retract plane to the top.
    close(
        path.stats(Vec3::ZERO, 1.0).feed_length,
        2.0 * (v(lap, 3.0).len() + lap) + 2.0,
        1e-6,
    );
    let slope = cad_geom::det::tan(3.0f64.to_radians());
    for (a, b, feed, centre) in slanted(&path) {
        let run = match centre {
            Some(c) => {
                v(a.x, a.y).dist(c)
                    * path::arc_sweep(a, b, c, true)
                        .abs()
                        .min(path::arc_sweep(a, b, c, false).abs())
            }
            None => v(a.x, a.y).dist(v(b.x, b.y)),
        };
        assert!((a.z - b.z) / run <= slope * 1.001, "steeper than 3 degrees");
        close(feed, 300.0, 0.0);
    }
    // In a pocket the first ring is short, so the ramp goes round it several times; the floor is
    // still cleared because the flat pass follows the ramp.
    let params = PocketParams {
        entry: ramp,
        ..plunge_pocket(2.5, Direction::Climb)
    };
    let path = pocket(&regions, &tool(6.0), &params, &cut(0.0, -5.0, 2.5), 0.01)
        .unwrap()
        .toolpath;
    close(lowest(&path), -5.0, 1e-12);
    assert!(!slanted(&path).is_empty());
    for i in 0..=34 {
        for j in 0..=24 {
            let q = v(3.0 + f64::from(i), 3.0 + f64::from(j));
            assert!(dist_to_cuts(&path, -5.0 + 1e-6, q) <= 3.0 + 0.01, "{q:?}");
        }
    }
}

#[test]
fn a_plunge_goes_straight_down() {
    let path = pocket(
        &[rect(0.0, 0.0, 60.0, 40.0)],
        &tool(6.0),
        &plunge_pocket(2.4, Direction::Climb),
        &cut(0.0, -4.0, 1.0),
        0.01,
    )
    .unwrap();
    assert!(
        slanted(&path.toolpath).is_empty(),
        "no move goes down and sideways together"
    );
    assert!(path.warnings.is_empty());
}

#[test]
fn a_helical_entry_spirals_down_inside_the_pocket_at_the_helix_angle() {
    let regions = [rect(0.0, 0.0, 60.0, 40.0)];
    let params = PocketParams {
        entry: entry(EntryMode::Helical, 3.0, 5.0, 0.0),
        ..plunge_pocket(2.4, Direction::Climb)
    };
    let p = pocket(&regions, &tool(6.0), &params, &cut(0.0, -4.0, 4.0), 0.01).unwrap();
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    let helix = slanted(&p.toolpath);
    assert!(!helix.is_empty());
    let pitch_per_radian = cad_geom::det::tan(5.0f64.to_radians());
    for (a, b, feed, centre) in &helix {
        // A circle of 90% of the tool diameter, at the entry feed, never steeper than asked,
        // and never closer to the walls than the tool radius.
        let c = centre.expect("a helix is arcs");
        close(v(b.x, b.y).dist(c), 2.7, 1e-6);
        close(v(a.x, a.y).dist(c), 2.7, 1e-6);
        assert!(
            c.x - 2.7 >= 3.0 - 1e-6
                && c.x + 2.7 <= 57.0 + 1e-6
                && c.y - 2.7 >= 3.0 - 1e-6
                && c.y + 2.7 <= 37.0 + 1e-6
        );
        assert!((a.z - b.z) / (2.7 * PI) <= pitch_per_radian * 1.001);
        close(*feed, 300.0, 0.0);
    }
    close(lowest(&p.toolpath), -4.0, 1e-12);
    // A bigger helix diameter makes a bigger circle.
    let wide = PocketParams {
        entry: entry(EntryMode::Helical, 3.0, 5.0, 8.0),
        ..params
    };
    let q = pocket(&regions, &tool(6.0), &wide, &cut(0.0, -4.0, 4.0), 0.01).unwrap();
    for (_, b, _, c) in slanted(&q.toolpath) {
        close(v(b.x, b.y).dist(c.unwrap()), 4.0, 1e-6);
    }
}

#[test]
fn a_helix_that_does_not_fit_ramps_and_says_so() {
    // 6.5 mm wide: the tool centre has 0.5 mm to move in, so no circle fits.
    let params = PocketParams {
        entry: entry(EntryMode::Helical, 3.0, 4.0, 0.0),
        ..plunge_pocket(2.4, Direction::Climb)
    };
    let p = pocket(
        &[rect(0.0, 0.0, 6.5, 40.0)],
        &tool(6.0),
        &params,
        &cut(0.0, -4.0, 1.0),
        0.01,
    )
    .unwrap();
    assert!(
        p.warnings.iter().any(|w| w.contains("helical")),
        "{:?}",
        p.warnings
    );
    close(lowest(&p.toolpath), -4.0, 1e-12);
    for q in cutting_points(&p.toolpath, 0.0) {
        assert!(q.x >= 3.0 - 1e-6 && q.x <= 3.5 + 1e-6, "{q:?}");
    }
}

#[test]
fn an_outside_contour_spirals_down_in_the_air_beside_the_part() {
    let regions = [rect(0.0, 0.0, 40.0, 20.0)];
    let shape = Shape::from_regions(&regions, 0.01).unwrap();
    let helical = entry(EntryMode::Helical, 3.0, 4.0, 0.0);
    let p = contour(
        &regions,
        &tool(6.0),
        &ContourParams {
            entry: helical,
            ..plunge_contour(Side::Outside, Direction::Climb)
        },
        &cut(0.0, -4.0, 2.0),
        0.01,
    )
    .unwrap();
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    let helix = slanted(&p.toolpath);
    assert!(!helix.is_empty());
    for q in p
        .toolpath
        .points(0.005)
        .into_iter()
        .filter(|(_, c)| *c)
        .map(|(q, _)| q)
    {
        assert!(
            shape.clear_outside(v(q.x, q.y), 3.0 - 1e-6),
            "{q:?} reaches the part"
        );
    }
    // Inside the outline it stays inside.
    let inside = contour(
        &regions,
        &tool(6.0),
        &ContourParams {
            entry: helical,
            ..plunge_contour(Side::Inside, Direction::Climb)
        },
        &cut(0.0, -4.0, 2.0),
        0.01,
    )
    .unwrap();
    assert!(!slanted(&inside.toolpath).is_empty());
    for q in cutting_points(&inside.toolpath, 0.0) {
        assert!(
            shape.clear(v(q.x, q.y), 3.0 - 1e-6),
            "{q:?} reaches the wall"
        );
    }
    // A contour that follows the line itself has no room for a helix and ramps.
    let on = contour(
        &regions,
        &tool(6.0),
        &ContourParams {
            entry: helical,
            ..plunge_contour(Side::On, Direction::Climb)
        },
        &cut(0.0, -4.0, 2.0),
        0.01,
    )
    .unwrap();
    assert!(on.warnings.iter().any(|w| w.contains("helical")));
}

#[test]
fn entry_settings_are_checked() {
    assert!(entry(EntryMode::Helical, 3.0, 4.0, 0.0).validate().is_ok());
    for (mode, ramp, helix, dia) in [
        (EntryMode::Ramp, 0.0, 3.0, 0.0),
        (EntryMode::Ramp, 60.0, 3.0, 0.0),
        (EntryMode::Helical, 3.0, 0.0, 0.0),
        (EntryMode::Helical, 3.0, 50.0, 0.0),
        (EntryMode::Helical, 3.0, f64::NAN, 0.0),
        (EntryMode::Helical, 3.0, 3.0, -1.0),
        (EntryMode::Helical, 3.0, 3.0, f64::INFINITY),
    ] {
        assert!(
            entry(mode, ramp, helix, dia).validate().is_err(),
            "{mode:?} ramp {ramp} helix {helix} diameter {dia}"
        );
    }
}

#[test]
fn facing_covers_the_stock_from_outside_it() {
    let stock = Stock {
        min: [0.0, 0.0, -10.0],
        max: [50.0, 30.0, 0.0],
    };
    let p = face(
        &tool(20.0),
        &FaceParams {
            stock,
            margin: 0.0,
            stepover: 12.0,
        },
        &cut(0.0, -1.0, 1.0),
    )
    .unwrap();
    let pts = cutting_points(&p.toolpath, 0.0);
    let (lo, hi) = pts
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), q| {
            (lo.min(q.x), hi.max(q.x))
        });
    assert!(
        lo < -10.0 && hi > 60.0,
        "the passes start and end clear of the stock"
    );
    // Every point of the top is within a radius of a pass.
    for j in 0..=30 {
        assert!(dist_to_cuts(&p.toolpath, -0.5, v(25.0, f64::from(j))) <= 10.0 + 1e-9);
    }
}

#[test]
fn drilling_visits_each_hole_once_and_warns_about_size() {
    let sites = [
        Site {
            at: v(10.0, 0.0),
            diameter: Some(6.0),
        },
        Site {
            at: v(30.0, 0.0),
            diameter: Some(10.0),
        },
        Site {
            at: v(20.0, 0.0),
            diameter: None,
        },
    ];
    let p = drill(
        &sites,
        &drill_tool(6.0),
        &DrillParams {
            peck: Some(2.0),
            dwell: 0.0,
        },
        &cut(0.0, -10.0, 1.0),
    )
    .unwrap();
    let holes: Vec<f64> = p
        .toolpath
        .moves
        .iter()
        .filter_map(|m| {
            if let Move::Drill(c) = m {
                Some(c.x)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(holes, vec![10.0, 20.0, 30.0], "nearest next hole first");
    assert!(p.warnings.iter().any(|w| w.contains("larger")));
    assert!(
        drill(
            &sites,
            &tool(6.0),
            &DrillParams {
                peck: None,
                dwell: 0.0
            },
            &cut(0.0, -10.0, 1.0)
        )
        .is_err(),
        "an end mill cannot drill"
    );
    assert!(
        drill(
            &[],
            &drill_tool(6.0),
            &DrillParams {
                peck: None,
                dwell: 0.0
            },
            &cut(0.0, -10.0, 1.0)
        )
        .is_err()
    );
    // Pecks spelled out: 2 mm each, back to the retract plane between them.
    let feeds = p
        .toolpath
        .expanded()
        .iter()
        .filter(|m| matches!(m, Move::Feed { .. }))
        .count();
    assert_eq!(feeds, 15);
}

#[test]
fn circles_are_found_as_drill_sites() {
    let regions = [
        Region2 {
            outer: Loop2::circle(v(5.0, 6.0), 3.0),
            holes: vec![],
        },
        rect(0.0, 0.0, 1.0, 1.0),
    ];
    let sites = circle_sites(&regions);
    assert_eq!(sites.len(), 1);
    assert!(near(sites[0].at.x, 5.0, 1e-12) && near(sites[0].diameter.unwrap(), 6.0, 1e-12));
}

#[test]
fn a_tiny_peck_does_not_explode_into_millions_of_moves() {
    let c = DrillCycle {
        x: 0.0,
        y: 0.0,
        top: 0.0,
        bottom: -10.0,
        retract: 2.0,
        peck: Some(1e-9),
        dwell: 0.0,
        feed: 100.0,
    };
    assert!(
        Toolpath {
            moves: vec![Move::Drill(c)]
        }
        .expanded()
        .len()
            < 10
    );
}

#[test]
fn stats_add_up() {
    let path = Toolpath {
        moves: vec![
            Move::Rapid {
                to: Vec3::new(0.0, 0.0, 10.0),
            },
            Move::Feed {
                to: Vec3::new(0.0, 0.0, 0.0),
                feed: 100.0,
            },
            Move::Feed {
                to: Vec3::new(30.0, 40.0, 0.0),
                feed: 500.0,
            },
            Move::Arc {
                to: Vec3::new(40.0, 50.0, 0.0),
                center: v(40.0, 40.0),
                ccw: false,
                feed: 500.0,
            },
            Move::Dwell { seconds: 6.0 },
        ],
    };
    let s = path.stats(Vec3::new(0.0, 0.0, 10.0), 1000.0);
    close(s.feed_length, 10.0 + 50.0 + 10.0 * PI / 2.0, 1e-9);
    close(
        s.feed_minutes,
        0.1 + 0.1 + 10.0 * PI / 2.0 / 500.0 + 0.1,
        1e-9,
    );
    close(s.max.x, 40.0, 1e-9);
}

#[test]
fn hostile_planning_input_is_an_error_not_a_panic() {
    let r = [rect(0.0, 0.0, 30.0, 30.0)];
    let bad_cuts = [
        Cut {
            stepdown: 0.0,
            ..cut(0.0, -2.0, 1.0)
        },
        Cut {
            stepdown: f64::NAN,
            ..cut(0.0, -2.0, 1.0)
        },
        cut(0.0, 1.0, 1.0),
        Cut {
            feeds: Feeds { cut: 0.0, ..FEEDS },
            ..cut(0.0, -2.0, 1.0)
        },
        Cut {
            heights: Heights {
                clearance: 1.0,
                retract: 2.0,
                top: 0.0,
                bottom: -1.0,
            },
            ..cut(0.0, -2.0, 1.0)
        },
        Cut {
            heights: Heights {
                clearance: f64::INFINITY,
                retract: 2.0,
                top: 0.0,
                bottom: -1.0,
            },
            ..cut(0.0, -2.0, 1.0)
        },
    ];
    for c in bad_cuts {
        assert!(
            contour(
                &r,
                &tool(6.0),
                &plunge_contour(Side::Outside, Direction::Climb),
                &c,
                0.01
            )
            .is_err(),
            "{c:?}"
        );
        assert!(
            pocket(
                &r,
                &tool(6.0),
                &plunge_pocket(2.0, Direction::Climb),
                &c,
                0.01
            )
            .is_err(),
            "{c:?}"
        );
    }
    for d in [0.0, -1.0, f64::NAN, 1e9] {
        assert!(
            pocket(
                &r,
                &tool(d),
                &plunge_pocket(2.0, Direction::Climb),
                &cut(0.0, -1.0, 1.0),
                0.01
            )
            .is_err()
        );
    }
    for s in [0.0, -1.0, f64::NAN, 7.0] {
        assert!(
            pocket(
                &r,
                &tool(6.0),
                &plunge_pocket(s, Direction::Climb),
                &cut(0.0, -1.0, 1.0),
                0.01
            )
            .is_err()
        );
    }
}

// --------------------------------------------------------------------------- safety and readback

#[test]
fn verify_refuses_unsafe_paths() {
    let h = Heights {
        clearance: 10.0,
        retract: 2.0,
        top: 0.0,
        bottom: -5.0,
    };
    let start = Move::Rapid {
        to: Vec3::new(0.0, 0.0, 10.0),
    };
    let ok = Toolpath {
        moves: vec![
            start,
            Move::Rapid {
                to: Vec3::new(0.0, 0.0, 2.0),
            },
            Move::Feed {
                to: Vec3::new(0.0, 0.0, -5.0),
                feed: 100.0,
            },
        ],
    };
    assert!(verify(&ok, &h).is_ok());
    let cases = [
        vec![Move::Rapid {
            to: Vec3::new(0.0, 0.0, 1.0),
        }],
        vec![
            start,
            Move::Rapid {
                to: Vec3::new(5.0, 0.0, 1.0),
            },
        ],
        vec![
            start,
            Move::Rapid {
                to: Vec3::new(0.0, 0.0, -1.0),
            },
        ],
        vec![
            start,
            Move::Feed {
                to: Vec3::new(0.0, 0.0, -6.0),
                feed: 100.0,
            },
        ],
        vec![
            start,
            Move::Feed {
                to: Vec3::new(0.0, 0.0, -1.0),
                feed: 0.0,
            },
        ],
        vec![
            start,
            Move::Feed {
                to: Vec3::new(f64::NAN, 0.0, 0.0),
                feed: 100.0,
            },
        ],
        vec![
            start,
            Move::Arc {
                to: Vec3::new(10.0, 0.0, 10.0),
                center: v(3.0, 0.0),
                ccw: true,
                feed: 100.0,
            },
        ],
        vec![start, Move::Dwell { seconds: -1.0 }],
        vec![Move::Feed {
            to: Vec3::new(0.0, 0.0, 0.0),
            feed: 100.0,
        }],
    ];
    for moves in cases {
        assert!(
            verify(
                &Toolpath {
                    moves: moves.clone()
                },
                &h
            )
            .is_err(),
            "{moves:?}"
        );
    }
}

#[test]
fn a_path_compared_with_itself_has_no_deviation_and_a_shifted_one_does() {
    let path = contour(
        &[rect(0.0, 0.0, 40.0, 30.0)],
        &tool(6.0),
        &plunge_contour(Side::Outside, Direction::Climb),
        &cut(0.0, -2.0, 2.0),
        0.01,
    )
    .unwrap()
    .toolpath;
    let allowed = readback::allowed_deviation(3, 1.0, 0.005);
    let same = readback::compare(&path.moves, &path.moves, allowed, 0.005).unwrap();
    assert!(same.within() && same.max_deviation < 1e-9);
    close(same.cut_length, same.planned_cut_length, 1e-9);
    let shifted: Vec<Move> = path
        .moves
        .iter()
        .map(|m| match *m {
            Move::Feed { to, feed } => Move::Feed {
                to: to + Vec3::new(0.1, 0.0, 0.0),
                feed,
            },
            other => other,
        })
        .collect();
    assert!(
        !readback::compare(&shifted, &path.moves, allowed, 0.005)
            .unwrap()
            .within()
    );
}

// --------------------------------------------------------------------------------- frames

#[test]
fn sketch_regions_map_into_work_coordinates() {
    let frame = Plane {
        origin: Vec3::new(10.0, 20.0, 5.0),
        x: Vec3::X,
        y: Vec3::Y,
    };
    let sketch = Plane {
        origin: Vec3::new(0.0, 0.0, 3.0),
        x: Vec3::X,
        y: Vec3::Y,
    };
    let (r, z) = frame::region_to_work(&rect(10.0, 20.0, 20.0, 30.0), &sketch, &frame).unwrap();
    close(z, -2.0, 1e-12);
    close(r.outer.signed_area(), 100.0, 1e-9);
    assert!(
        r.outer
            .polyline(0.01)
            .into_vec()
            .iter()
            .all(|p| p.x >= -1e-9 && p.x <= 10.0 + 1e-9)
    );
    // A tilted sketch is refused; a flipped one keeps its shape.
    let tilted = Plane {
        origin: Vec3::ZERO,
        x: Vec3::X,
        y: Vec3::Z,
    };
    assert!(frame::region_to_work(&rect(0.0, 0.0, 1.0, 1.0), &tilted, &frame).is_err());
    let flipped = Plane {
        origin: Vec3::ZERO,
        x: Vec3::X,
        y: Vec3::new(0.0, -1.0, 0.0),
    };
    let (f, _) = frame::region_to_work(
        &Region2 {
            outer: Loop2::circle(v(5.0, 5.0), 2.0),
            holes: vec![],
        },
        &flipped,
        &frame,
    )
    .unwrap();
    close(f.outer.signed_area().abs(), 4.0 * PI, 1e-9);
    assert!(frame::check_frame(&frame).is_ok());
    assert!(
        frame::check_frame(&Plane {
            origin: Vec3::ZERO,
            x: Vec3::X,
            y: Vec3::X
        })
        .is_err()
    );
    let p = Vec3::new(1.0, 2.0, 3.0);
    let back = frame::to_model(&frame, frame::to_local(&frame, p));
    close(back.dist(p), 0.0, 1e-12);
}

// ----------------------------------------------------------------------------------- simulation

fn box_triangles(lo: [f64; 3], hi: [f64; 3]) -> Vec<[Vec3; 3]> {
    let p = |x: usize, y: usize, z: usize| {
        Vec3::new(
            if x == 0 { lo[0] } else { hi[0] },
            if y == 0 { lo[1] } else { hi[1] },
            if z == 0 { lo[2] } else { hi[2] },
        )
    };
    let quads = [
        [p(0, 0, 0), p(0, 1, 0), p(1, 1, 0), p(1, 0, 0)],
        [p(0, 0, 1), p(1, 0, 1), p(1, 1, 1), p(0, 1, 1)],
        [p(0, 0, 0), p(1, 0, 0), p(1, 0, 1), p(0, 0, 1)],
        [p(1, 0, 0), p(1, 1, 0), p(1, 1, 1), p(1, 0, 1)],
        [p(1, 1, 0), p(0, 1, 0), p(0, 1, 1), p(1, 1, 1)],
        [p(0, 1, 0), p(0, 0, 0), p(0, 0, 1), p(0, 1, 1)],
    ];
    quads
        .iter()
        .flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]])
        .collect()
}
fn stock_box() -> Stock {
    Stock {
        min: [0.0, 0.0, -10.0],
        max: [60.0, 40.0, 0.0],
    }
}
fn sim_opts(cell: f64) -> SimOptions {
    SimOptions {
        cell,
        tolerance: None,
        until: None,
        clearance: 10.0,
    }
}
fn manual(moves: Vec<Move>) -> Toolpath {
    Toolpath { moves }
}
fn pocket_path(bottom: f64, e: Entry) -> Toolpath {
    let params = PocketParams {
        entry: e,
        ..plunge_pocket(2.4, Direction::Climb)
    };
    pocket(
        &[rect(10.0, 10.0, 50.0, 30.0)],
        &tool(6.0),
        &params,
        &cut(0.0, bottom, 1.0),
        0.005,
    )
    .unwrap()
    .toolpath
}

#[test]
fn tool_surfaces_by_kind() {
    let ball = Tool {
        kind: ToolKind::BallEndMill,
        ..tool(6.0)
    };
    assert!(near(ball.lift(0.0), 0.0, 1e-12) && near(ball.lift(3.0), 3.0, 1e-12));
    assert!(near(
        ball.lift(1.5),
        3.0 - cad_geom::det::sqrt(9.0 - 2.25),
        1e-12
    ));
    let bull = Tool {
        kind: ToolKind::BullNoseEndMill,
        corner_radius: 1.0,
        ..tool(6.0)
    };
    assert!(near(bull.lift(2.0), 0.0, 1e-12) && near(bull.lift(3.0), 1.0, 1e-12));
    let spot = Tool {
        kind: ToolKind::SpotDrill,
        tip_angle: 90.0,
        ..tool(6.0)
    };
    assert!(near(spot.lift(3.0), 3.0, 1e-9));
    assert!(near(tool(6.0).lift(2.0), 0.0, 0.0));
    assert!(
        Tool {
            flute_length: Some(-1.0),
            ..tool(6.0)
        }
        .validate()
        .is_err()
    );
    assert!(
        Tool {
            shank_diameter: Some(f64::NAN),
            ..tool(6.0)
        }
        .validate()
        .is_err()
    );
    for kind in ToolKind::ALL {
        let t = Tool {
            kind,
            flutes: kind.default_flutes(),
            tip_angle: kind.default_tip_angle(),
            ..tool(6.0)
        };
        t.validate().unwrap();
        let back: Tool = serde_json::from_str(&serde_json::to_string(&t).unwrap()).unwrap();
        assert_eq!(back, t);
    }
}

#[test]
fn a_pocket_removes_its_volume_without_collisions() {
    let t = tool(6.0);
    let path = pocket_path(-4.0, Entry::PLUNGE);
    let sim = simulate(
        &stock_box(),
        None,
        &[SimOp {
            operation: 1,
            tool: &t,
            toolpath: &path,
        }],
        &sim_opts(0.25),
    )
    .unwrap();
    assert!(sim.collisions.is_empty(), "{:?}", sim.collisions);
    // 40 x 20 x 4, less the corners a round tool cannot reach.
    assert!(
        near(sim.volumes.removed, 3200.0, 3200.0 * 0.03),
        "{}",
        sim.volumes.removed
    );
    assert!(near(
        sim.volumes.removed + sim.volumes.remaining,
        sim.volumes.stock,
        1e-6
    ));
    let g = sim.grid;
    let at = |x: f64, y: f64| {
        sim.heights[((y - g.y0) / g.cell) as usize * g.nx + ((x - g.x0) / g.cell) as usize]
    };
    assert!(near(f64::from(at(30.0, 20.0)), -4.0, 1e-4));
    assert!(near(f64::from(at(5.0, 5.0)), 0.0, 1e-9));
    assert_eq!(sim.steps, sim.total_steps);
}

#[test]
fn a_helical_pocket_removes_the_same_material_as_a_ramped_one_without_collisions() {
    let t = tool(6.0);
    let run = |e: Entry| {
        let path = pocket_path(-4.0, e);
        simulate(
            &stock_box(),
            None,
            &[SimOp {
                operation: 1,
                tool: &t,
                toolpath: &path,
            }],
            &sim_opts(0.25),
        )
        .unwrap()
    };
    let helical = run(entry(EntryMode::Helical, 3.0, 4.0, 0.0));
    let ramped = run(entry(EntryMode::Ramp, 3.0, 4.0, 0.0));
    assert!(helical.collisions.is_empty(), "{:?}", helical.collisions);
    assert!(
        near(
            helical.volumes.removed,
            ramped.volumes.removed,
            ramped.volumes.removed * 0.01
        ),
        "{} against {}",
        helical.volumes.removed,
        ramped.volumes.removed
    );
    let g = helical.grid;
    let at = |x: f64, y: f64| {
        helical.heights[((y - g.y0) / g.cell) as usize * g.nx + ((x - g.x0) / g.cell) as usize]
    };
    assert!(
        near(f64::from(at(8.0, 20.0)), 0.0, 1e-9) && near(f64::from(at(30.0, 20.0)), -4.0, 1e-4)
    );
}

#[test]
fn cutting_into_the_part_is_a_gouge() {
    let t = tool(6.0);
    let grid = Grid::new(&stock_box(), 0.25).unwrap();
    let part =
        Part::from_triangles(&grid, box_triangles([0.0, 0.0, -10.0], [60.0, 40.0, -6.0])).unwrap();
    assert_eq!(part.open_cells, 0);
    let deep = pocket_path(-8.0, Entry::PLUNGE);
    let sim = simulate(
        &stock_box(),
        Some(&part),
        &[SimOp {
            operation: 7,
            tool: &t,
            toolpath: &deep,
        }],
        &sim_opts(0.25),
    )
    .unwrap();
    let gouge = sim
        .collisions
        .iter()
        .find(|c| c.kind == CollisionKind::Gouge)
        .expect("a gouge");
    assert_eq!(gouge.operation, 7);
    assert!(
        sim.volumes.gouged > 40.0 * 20.0 * 1.5,
        "{}",
        sim.volumes.gouged
    );
    let exact = pocket_path(-6.0, Entry::PLUNGE);
    let ok = simulate(
        &stock_box(),
        Some(&part),
        &[SimOp {
            operation: 7,
            tool: &t,
            toolpath: &exact,
        }],
        &sim_opts(0.25),
    )
    .unwrap();
    assert_eq!(ok.counts, [0, 0, 0, 0], "{:?}", ok.collisions);
    assert!(near(
        ok.volumes.leftover,
        60.0 * 40.0 * 6.0 - ok.volumes.removed,
        1.0
    ));
}

#[test]
fn rapids_through_stock_the_floor_and_short_flutes_are_reported() {
    let t = tool(6.0);
    let crash = manual(vec![
        Move::Rapid {
            to: Vec3::new(30.0, 20.0, 10.0),
        },
        Move::Rapid {
            to: Vec3::new(30.0, 20.0, -5.0),
        },
    ]);
    let sim = simulate(
        &stock_box(),
        None,
        &[SimOp {
            operation: 1,
            tool: &t,
            toolpath: &crash,
        }],
        &sim_opts(0.25),
    )
    .unwrap();
    assert!(
        sim.counts[CollisionKind::Rapid.index()] >= 1,
        "{:?}",
        sim.collisions
    );
    let deep = manual(vec![
        Move::Rapid {
            to: Vec3::new(30.0, 20.0, 10.0),
        },
        Move::Feed {
            to: Vec3::new(30.0, 20.0, -12.0),
            feed: 100.0,
        },
    ]);
    let floor = simulate(
        &stock_box(),
        None,
        &[SimOp {
            operation: 1,
            tool: &t,
            toolpath: &deep,
        }],
        &sim_opts(0.25),
    )
    .unwrap();
    assert!(
        floor
            .collisions
            .iter()
            .any(|c| c.kind == CollisionKind::Floor && near(c.depth, 2.0, 0.2))
    );
    let side = manual(vec![
        Move::Rapid {
            to: Vec3::new(5.0, 20.0, 10.0),
        },
        Move::Feed {
            to: Vec3::new(5.0, 20.0, -6.0),
            feed: 100.0,
        },
        Move::Feed {
            to: Vec3::new(40.0, 20.0, -6.0),
            feed: 300.0,
        },
    ]);
    let short = Tool {
        flute_length: Some(3.0),
        ..tool(6.0)
    };
    let sim = simulate(
        &stock_box(),
        None,
        &[SimOp {
            operation: 1,
            tool: &short,
            toolpath: &side,
        }],
        &sim_opts(0.25),
    )
    .unwrap();
    assert!(
        sim.collisions
            .iter()
            .any(|c| c.kind == CollisionKind::Shank && near(c.depth, 3.0, 0.2)),
        "{:?}",
        sim.collisions
    );
}

#[test]
fn a_runner_follows_arcs_and_goes_back_to_saved_points() {
    let t = tool(6.0);
    let path = pocket_path(-4.0, entry(EntryMode::Helical, 3.0, 4.0, 0.0));
    let mut run = Runner::new(
        &stock_box(),
        &[SimOp {
            operation: 1,
            tool: &t,
            toolpath: &path,
        }],
        0.5,
        10.0,
        5000.0,
    )
    .unwrap();
    assert_eq!(run.total(), path.expanded().len());
    let arcs = run.segments().iter().filter(|s| s.arc.is_some()).count();
    assert!(arcs > 0);
    for s in run.segments() {
        close(s.point_at(1.0).dist(s.to), 0.0, 1e-6);
    }
    run.advance(run.total());
    let all = run.removed();
    run.advance(run.total() / 2);
    assert!(run.removed() < all);
    run.advance(run.total());
    close(run.removed(), all, 1e-6);
    assert!(run.duration() > 0.0);
}

#[test]
fn hostile_simulation_input_is_an_error() {
    let t = tool(6.0);
    let nan = manual(vec![Move::Rapid {
        to: Vec3::new(f64::NAN, 0.0, 0.0),
    }]);
    assert!(
        simulate(
            &stock_box(),
            None,
            &[SimOp {
                operation: 1,
                tool: &t,
                toolpath: &nan
            }],
            &sim_opts(0.5)
        )
        .is_err()
    );
    let far = manual(vec![Move::Rapid {
        to: Vec3::new(1e300, 0.0, 0.0),
    }]);
    assert!(
        simulate(
            &stock_box(),
            None,
            &[SimOp {
                operation: 1,
                tool: &t,
                toolpath: &far
            }],
            &sim_opts(0.5)
        )
        .is_err()
    );
    for cell in [0.0, -1.0, f64::NAN, f64::INFINITY, 1e-9] {
        assert!(
            simulate(&stock_box(), None, &[], &sim_opts(cell)).is_err(),
            "{cell}"
        );
    }
    for tol in [0.0, -1.0, f64::NAN, 1e9] {
        assert!(
            simulate(
                &stock_box(),
                None,
                &[],
                &SimOptions {
                    tolerance: Some(tol),
                    ..sim_opts(0.5)
                }
            )
            .is_err(),
            "{tol}"
        );
    }
    let huge = Stock {
        min: [0.0, 0.0, 0.0],
        max: [5000.0, 5000.0, 10.0],
    };
    assert!(Grid::new(&huge, 0.01).unwrap().cells() <= sim::MAX_CELLS);
    let other = Grid::new(&stock_box(), 1.0).unwrap();
    let part = Part::from_triangles(&other, box_triangles([0.0; 3], [1.0; 3])).unwrap();
    assert!(simulate(&stock_box(), Some(&part), &[], &sim_opts(0.5)).is_err());
    assert!(
        Part::from_triangles(
            &other,
            [[Vec3::new(f64::NAN, 0.0, 0.0), Vec3::ZERO, Vec3::X]]
        )
        .is_err()
    );
    let long = manual(
        (0..60_000)
            .flat_map(|i| {
                [
                    Move::Rapid {
                        to: Vec3::new(0.0, 0.0, 10.0),
                    },
                    Move::Rapid {
                        to: Vec3::new(59.0, f64::from(i % 39), 10.0),
                    },
                ]
            })
            .collect(),
    );
    assert!(
        simulate(
            &stock_box(),
            None,
            &[SimOp {
                operation: 1,
                tool: &t,
                toolpath: &long
            }],
            &sim_opts(0.05)
        )
        .is_err()
    );
}

#[test]
fn the_ir_round_trips_through_json() {
    let path = pocket_path(-2.0, entry(EntryMode::Helical, 3.0, 4.0, 0.0));
    let text = serde_json::to_string(&path).unwrap();
    let back: Toolpath = serde_json::from_str(&text).unwrap();
    assert_eq!(back, path);
    let drill = Toolpath {
        moves: vec![Move::Drill(DrillCycle {
            x: 1.0,
            y: 2.0,
            top: 0.0,
            bottom: -5.0,
            retract: 2.0,
            peck: None,
            dwell: 0.5,
            feed: 80.0,
        })],
    };
    assert_eq!(
        serde_json::from_str::<Toolpath>(&serde_json::to_string(&drill).unwrap()).unwrap(),
        drill
    );
    assert_eq!(IR_VERSION, 1);
}

#[test]
fn an_uncut_stock_mesh_is_its_box() {
    // 60 × 40 × 10 on 1 mm cells: each row's top is one run, so 40 tops and 40 floors (two
    // triangles each), and one merged wall per side: 2·40 + 2·40 + 4·2 = 168 triangles.
    let stock = stock_box();
    let grid = Grid::new(&stock, 1.0).unwrap();
    let heights = vec![0.0f32; grid.cells()];
    let mesh = height_mesh(&grid, &heights, -10.0).unwrap();
    assert_eq!(mesh.len(), 168);
    close(mesh.volume(), 60.0 * 40.0 * 10.0, 1e-6);
    for n in &mesh.normals {
        close(n.len(), 1.0, 1e-12);
    }
}

#[test]
fn a_stock_mesh_holds_the_volume_left_and_skips_cut_through_cells() {
    // A step: the left half cut 4 mm down, one cell cut through to the floor. The volume is
    // the sum of each column's height above the floor, cell area 1 mm².
    let stock = stock_box();
    let grid = Grid::new(&stock, 1.0).unwrap();
    let mut heights = vec![0.0f32; grid.cells()];
    for iy in 0..grid.ny {
        for ix in 0..grid.nx / 2 {
            heights[iy * grid.nx + ix] = -4.0;
        }
    }
    heights[5 * grid.nx + 40] = -10.0;
    let want: f64 = heights.iter().map(|h| f64::from(*h) + 10.0).sum();
    let mesh = height_mesh(&grid, &heights, -10.0).unwrap();
    close(mesh.volume(), want, 1e-6);
    close(want, 30.0 * 40.0 * 6.0 + 30.0 * 40.0 * 10.0 - 10.0, 1e-9);
    assert!(height_mesh(&grid, &heights[1..], -10.0).is_err());
    heights[0] = f32::NAN;
    assert!(height_mesh(&grid, &heights, -10.0).is_err());
}

#[test]
fn the_stock_after_each_operation_only_loses_material() {
    // Two pockets of the same outline, 2 mm then 4 mm deep: the first leaves more stock than
    // the second, and the last entry is what a whole run leaves.
    let t = tool(6.0);
    let (shallow, deep) = (
        pocket_path(-2.0, entry(EntryMode::Plunge, 3.0, 4.0, 0.0)),
        pocket_path(-4.0, entry(EntryMode::Plunge, 3.0, 4.0, 0.0)),
    );
    let ops = [
        SimOp {
            operation: 1,
            tool: &t,
            toolpath: &shallow,
        },
        SimOp {
            operation: 2,
            tool: &t,
            toolpath: &deep,
        },
    ];
    let (grid, after) = stock_after_operations(&stock_box(), &ops, 0.5, 10.0).unwrap();
    assert_eq!(after.len(), 2);
    let left = |h: &[f32]| height_mesh(&grid, h, -10.0).unwrap().volume();
    let (v1, v2) = (left(&after[0]), left(&after[1]));
    assert!(v1 < 60.0 * 40.0 * 10.0 && v2 < v1, "{v1} {v2}");
    for (a, b) in after[0].iter().zip(&after[1]) {
        assert!(b <= a);
    }
    let mut run = Runner::new(&stock_box(), &ops, 0.5, 10.0, 0.0).unwrap();
    run.advance(run.total());
    assert_eq!(run.heights(), after[1].as_slice());
}

#[test]
fn a_limited_advance_catches_up_in_parts() {
    let t = tool(6.0);
    let path = pocket_path(-4.0, entry(EntryMode::Plunge, 3.0, 4.0, 0.0));
    let ops = [SimOp {
        operation: 1,
        tool: &t,
        toolpath: &path,
    }];
    let mut whole = Runner::new(&stock_box(), &ops, 0.5, 10.0, 0.0).unwrap();
    whole.advance(whole.total());
    let mut parts = Runner::new(&stock_box(), &ops, 0.5, 10.0, 0.0).unwrap();
    let mut calls = 0;
    while !parts.advance_limited(parts.total(), 2000.0) {
        calls += 1;
        assert!(calls < 100_000);
    }
    assert!(calls > 1);
    assert_eq!(parts.heights(), whole.heights());
    assert_eq!(parts.operation_end(0), parts.total());
}

#[test]
fn a_tool_mesh_is_closed_with_the_volume_of_its_turned_profile() {
    // A flat 6 mm mill drawn with 3 diameters of flutes and 2.5 of shank: a prism over a
    // regular 32-gon, area n/2·r²·sin(2π/n), 33 mm tall.
    let t = tool(6.0);
    let n = 32.0;
    let mesh = tool_mesh(&t, 32).unwrap();
    let area = n / 2.0 * 9.0 * (2.0 * PI / n).sin();
    close(mesh.volume(), area * 33.0, 1e-6);
    // A ball mill loses the material under its tip: less volume, still positive.
    let ball = Tool {
        kind: ToolKind::BallEndMill,
        ..tool(6.0)
    };
    let v = tool_mesh(&ball, 32).unwrap().volume();
    assert!(v > 0.0 && v < area * 33.0, "{v}");
    assert!(
        tool_mesh(
            &Tool {
                diameter: f64::NAN,
                ..tool(6.0)
            },
            32
        )
        .is_err()
    );
}
