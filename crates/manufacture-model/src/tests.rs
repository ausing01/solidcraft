//! Tests of the job model and its mapping onto the planner.

use cad_values::{Loop2, Plane, Region2, Vec2, Vec3};
use manufacture_geom::Move;

use super::*;

fn tool(id: u32, dia: f64) -> Tool {
    Tool {
        id,
        name: format!("{dia} mm end mill"),
        kind: ToolKind::FlatEndMill,
        diameter: dia,
        flutes: 2,
        corner_radius: 0.0,
        tip_angle: 118.0,
        flute_length: None,
        shank_diameter: None,
        cutting: Default::default(),
    }
}
fn drill_tool(id: u32, dia: f64) -> Tool {
    Tool { kind: ToolKind::Drill, ..tool(id, dia) }
}
fn setup() -> Setup {
    Setup {
        id: 1,
        name: "Top".into(),
        frame: Plane::XY,
        work_offset: WorkOffset::G54,
        stock: Some(Stock { min: [0.0, 0.0, -10.0], max: [60.0, 40.0, 0.0] }),
        clearance: 10.0,
        machine: None,
    }
}
fn op(kind: OpKind, tool: u32) -> Operation {
    Operation {
        id: 1,
        name: "Op".into(),
        setup: 1,
        tool,
        kind,
        top: 0.0,
        bottom: -4.0,
        retract: 2.0,
        stepdown: 2.0,
        spindle_rpm: 8000.0,
        feed: 600.0,
        plunge_feed: 200.0,
        coolant: false,
        suppressed: false,
        locked: false,
    }
}
fn source() -> Source {
    Source { sketch: 1, profiles: vec![] }
}
fn contour_op(side: Side, direction: Direction, allowance: f64) -> Operation {
    op(OpKind::Contour { source: source(), side, direction, allowance, ramp_angle: 3.0, entry: None, helix_angle: 3.0, helix_diameter: 0.0 }, 1)
}
fn pocket_op(stepover: f64, finish: bool, allowance: f64) -> Operation {
    op(
        OpKind::Pocket {
            source: source(),
            direction: Direction::Climb,
            stepover,
            allowance,
            finish,
            ramp_angle: 3.0,
            entry: None,
            helix_angle: 3.0,
            helix_diameter: 0.0,
        },
        1,
    )
}
fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Region2 {
    Region2 { outer: Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]), holes: vec![] }
}
fn geometry(regions: Vec<Region2>) -> Geometry {
    Geometry { regions, sites: vec![] }
}

#[test]
fn hostile_numbers_never_pass_validation() {
    for v in [f64::NAN, f64::INFINITY, -1.0, 0.0] {
        assert!(Tool { diameter: v, ..tool(1, 6.0) }.validate().is_err(), "diameter {v}");
        assert!(Operation { feed: v, ..contour_op(Side::On, Direction::Climb, 0.0) }.validate(&tool(1, 6.0), &setup()).is_err(), "feed {v}");
        assert!(Operation { spindle_rpm: v, ..contour_op(Side::On, Direction::Climb, 0.0) }.validate(&tool(1, 6.0), &setup()).is_err(), "rpm {v}");
    }
    let o = Operation { bottom: 1.0, ..contour_op(Side::On, Direction::Climb, 0.0) };
    assert!(o.validate(&tool(1, 6.0), &setup()).is_err(), "bottom above top");
    let o = Operation { top: 9.5, bottom: 0.0, ..contour_op(Side::On, Direction::Climb, 0.0) };
    assert!(o.validate(&tool(1, 6.0), &setup()).is_err(), "clearance below the feed plane");
    assert!(Setup { stock: Some(Stock { min: [0.0; 3], max: [0.0, 1.0, 1.0] }), ..setup() }.validate().is_err());
    let skewed = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::new(1.0, 1.0, 0.0) };
    assert!(Setup { frame: skewed, ..setup() }.validate().is_err());
}

#[test]
fn a_job_round_trips_and_checks_its_references() {
    let job = Job { tools: vec![tool(1, 6.0)], setups: vec![setup()], operations: vec![contour_op(Side::Outside, Direction::Climb, 0.2)] };
    job.validate().unwrap();
    let text = serde_json::to_string(&job).unwrap();
    assert!(text.contains(r#""work_offset":"G54""#), "{text}");
    assert_eq!(serde_json::from_str::<Job>(&text).unwrap(), job);

    let mut bad = job.clone();
    bad.operations[0].tool = 9;
    assert!(bad.validate().is_err());
    let mut dup = job.clone();
    dup.tools.push(tool(1, 8.0));
    assert!(dup.validate().is_err());
    assert!(serde_json::from_str::<Job>(r#"{"tools": [], "mystery": 1}"#).is_err());
    assert!(Job::default().is_empty());
}

#[test]
fn work_offsets_are_written_as_codes_and_older_numbers_still_read() {
    for (text, n) in [("G54", 54), ("g55", 55), (" G 56 ", 56), ("57", 57), ("G59", 59)] {
        assert_eq!(WorkOffset::parse(text).map(WorkOffset::number), Some(n), "{text}");
    }
    for text in ["G53", "G60", "G54.1", "", "G", "54x", "H54"] {
        assert!(WorkOffset::parse(text).is_none(), "{text}");
    }
    assert_eq!(WorkOffset::default().code(), "G54");
    let older: Setup = serde_json::from_str(r#"{"id": 1, "name": "A", "work_offset": 56}"#).unwrap();
    assert_eq!(older.work_offset.code(), "G56");
    let newer: Setup = serde_json::from_str(r#"{"id": 1, "name": "A", "work_offset": "G57"}"#).unwrap();
    assert_eq!(serde_json::to_value(&newer).unwrap()["work_offset"], "G57");
    assert!(serde_json::from_str::<Setup>(r#"{"id": 1, "name": "A", "work_offset": 60}"#).is_err());
    assert!(serde_json::from_str::<Setup>(r#"{"id": 1, "name": "A", "work_offset": "G60"}"#).is_err());
    assert_eq!(serde_json::from_str::<Setup>(r#"{"id": 1, "name": "A"}"#).unwrap().work_offset, WorkOffset::G54);
}

#[test]
fn designs_from_before_the_entry_setting_ramp_or_plunge_by_their_angle() {
    let kind = r#"{"type": "pocket", "source": {"sketch": 1}, "ramp_angle": 3.0}"#;
    let k: OpKind = serde_json::from_str(kind).unwrap();
    assert_eq!(k.entry().map(|e| e.mode), Some(EntryMode::Ramp));
    let k: OpKind = serde_json::from_str(r#"{"type": "contour", "source": {"sketch": 1}, "ramp_angle": 0.0}"#).unwrap();
    assert_eq!(k.entry().map(|e| e.mode), Some(EntryMode::Plunge));
    assert!(OpKind::Face { margin: 0.0, stepover: 0.5 }.entry().is_none());
    let again = serde_json::to_value(serde_json::from_str::<OpKind>(kind).unwrap()).unwrap();
    assert!(again.get("entry").is_none());
}

#[test]
fn a_pocket_steps_over_a_fraction_of_the_tool_diameter() {
    // A 0.5 stepover of a 6 mm tool is 3 mm: rings 3 and 6 from the walls of a 30 × 20 pocket,
    // and nothing at 9 (the 12 × 2 strip left is narrower than... still 2 mm wide, so a ring).
    let p = plan(&setup(), &tool(1, 6.0), &pocket_op(0.5, false, 0.0), &geometry(vec![rect(0.0, 0.0, 30.0, 20.0)]), 0.005).unwrap();
    let xs: std::collections::BTreeSet<i64> =
        p.toolpath.moves.iter().filter_map(|m| if let Move::Feed { to, .. } = m { Some((to.x * 1000.0).round() as i64) } else { None }).collect();
    assert!(xs.contains(&3000) && xs.contains(&6000), "{xs:?}");
    assert!(xs.iter().all(|x| *x >= 3000 && *x <= 27000));
}

#[test]
fn climb_contours_run_clockwise_round_the_part() {
    let p =
        plan(&setup(), &tool(1, 6.0), &contour_op(Side::Outside, Direction::Climb, 0.0), &geometry(vec![rect(0.0, 0.0, 40.0, 30.0)]), 0.005).unwrap();
    let pts: Vec<Vec3> = p.toolpath.points(0.01).into_iter().filter(|(q, c)| *c && q.z < -3.9).map(|(q, _)| q).collect();
    let turning: f64 = pts.iter().zip(pts.iter().cycle().skip(1)).map(|(a, b)| a.x * b.y - a.y * b.x).sum();
    assert!(turning < 0.0, "climb with an M3 spindle is clockwise around a part");
}

#[test]
fn facing_needs_stock_and_drilling_needs_a_drill() {
    let face = Operation { bottom: -1.0, stepdown: 1.0, ..op(OpKind::Face { margin: 0.0, stepover: 0.6 }, 1) };
    assert!(plan(&setup(), &tool(1, 20.0), &face, &Geometry::default(), 0.005).is_ok());
    assert!(plan(&Setup { stock: None, ..setup() }, &tool(1, 20.0), &face, &Geometry::default(), 0.005).is_err());
    let drill = op(OpKind::Drill { points: DrillPoints::Points { points: vec![[10.0, 10.0], [20.0, 10.0]] }, peck: None, dwell: 0.0 }, 2);
    let p = plan(&setup(), &drill_tool(2, 5.0), &drill, &Geometry::default(), 0.005).unwrap();
    assert_eq!(p.toolpath.moves.iter().filter(|m| matches!(m, Move::Drill(_))).count(), 2);
    assert!(drill.validate(&tool(1, 5.0), &setup()).is_err(), "an end mill cannot drill");
    assert!(plan(&setup(), &tool(1, 6.0), &contour_op(Side::Outside, Direction::Climb, 0.0), &Geometry::default(), 0.005).is_err());
}

#[test]
fn sketches_map_into_the_setup() {
    let s = Setup { frame: Plane { origin: Vec3::new(10.0, 0.0, 5.0), x: Vec3::X, y: Vec3::Y }, ..setup() };
    let (r, z) = region_to_work(&rect(10.0, 0.0, 20.0, 10.0), &Plane::XY, &s).unwrap();
    assert!((z + 5.0).abs() < 1e-12);
    assert!(r.outer.segs.iter().all(|seg| matches!(seg, cad_values::Seg2::Line { a, .. } if a.x >= -1e-9 && a.x <= 10.0 + 1e-9)));
    assert!((s.to_model(s.to_local(Vec3::new(1.0, 2.0, 3.0))).x - 1.0).abs() < 1e-12);
}

#[test]
fn new_fields_round_trip_and_stay_out_of_older_files() {
    // Unset, they are not written, so a job without them saves as before.
    let v = serde_json::to_value(op(OpKind::Face { margin: 1.0, stepover: 0.5 }, 1)).unwrap();
    assert!(v.get("suppressed").is_none() && v.get("locked").is_none());
    let v = serde_json::to_value(setup()).unwrap();
    assert!(v.get("machine").is_none());
    let v = serde_json::to_value(tool(1, 6.0)).unwrap();
    assert!(v.get("cutting").is_none());
    // Set, they come back.
    let o = Operation { suppressed: true, locked: true, ..op(OpKind::Face { margin: 1.0, stepover: 0.5 }, 1) };
    let back: Operation = serde_json::from_value(serde_json::to_value(&o).unwrap()).unwrap();
    assert_eq!(back, o);
    let t = Tool { cutting: crate::Cutting { spindle_rpm: Some(9000.0), feed: Some(800.0), ..Default::default() }, ..tool(1, 6.0) };
    let back: Tool = serde_json::from_value(serde_json::to_value(&t).unwrap()).unwrap();
    assert_eq!(back, t);
    assert!(Tool { cutting: crate::Cutting { stepover: Some(1.5), ..Default::default() }, ..tool(1, 6.0) }.validate().is_err());
    assert!(Tool { cutting: crate::Cutting { feed: Some(f64::NAN), ..Default::default() }, ..tool(1, 6.0) }.validate().is_err());
    assert!(Setup { machine: Some(String::new()), ..setup() }.validate().is_err());
}
