use cad_values::{Vec2, Vec3};
use manufacture_geom::{DrillCycle, Move, Tool, ToolKind, Toolpath};

use crate::{Machine, Post, PostError, Program, ProgramOp, Units, emit, parse, post};

fn tool(id: u32, kind: ToolKind, diameter: f64) -> Tool {
    Tool {
        id,
        name: format!("T{id}"),
        kind,
        diameter,
        flutes: 2,
        corner_radius: 0.0,
        tip_angle: 118.0,
        flute_length: None,
        shank_diameter: None,
        cutting: Default::default(),
    }
}

/// A 20 mm square with one rounded corner, cut at Z -2 after a rapid approach.
fn contour() -> Toolpath {
    let p = |x: f64, y: f64, z: f64| Vec3::new(x, y, z);
    Toolpath {
        moves: vec![
            Move::Rapid { to: p(0.0, 0.0, 25.0) },
            Move::Rapid { to: p(0.0, 0.0, 2.0) },
            Move::Feed { to: p(0.0, 0.0, -2.0), feed: 300.0 },
            Move::Feed { to: p(0.0, 20.0, -2.0), feed: 1200.0 },
            Move::Feed { to: p(15.0, 20.0, -2.0), feed: 1200.0 },
            Move::Arc { to: p(20.0, 15.0, -2.0), center: Vec2::new(15.0, 15.0), ccw: false, feed: 1200.0 },
            Move::Feed { to: p(20.0, 0.0, -2.0), feed: 1200.0 },
            Move::Feed { to: p(0.0, 0.0, -2.0), feed: 1200.0 },
            Move::Rapid { to: p(0.0, 0.0, 25.0) },
        ],
    }
}

fn holes() -> Toolpath {
    let hole = |x: f64, peck: Option<f64>, dwell: f64| {
        Move::Drill(DrillCycle { x, y: 10.0, top: 0.0, bottom: -8.0, retract: 2.0, peck, dwell, feed: 150.0 })
    };
    Toolpath {
        moves: vec![
            Move::Rapid { to: Vec3::new(5.0, 10.0, 25.0) },
            hole(5.0, None, 0.0),
            hole(10.0, Some(3.0), 0.0),
            hole(15.0, None, 0.5),
            Move::Rapid { to: Vec3::new(15.0, 10.0, 25.0) },
        ],
    }
}

fn program() -> Program {
    Program {
        name: "Bracket (top)".into(),
        number: 1001,
        operations: vec![
            ProgramOp {
                name: "Contour".into(),
                tool: tool(1, ToolKind::FlatEndMill, 6.0),
                spindle_rpm: 6000.0,
                coolant: true,
                work_offset: 54,
                clearance: 25.0,
                path: contour(),
            },
            ProgramOp {
                name: "Drill".into(),
                tool: tool(2, ToolKind::Drill, 5.0),
                spindle_rpm: 1500.0,
                coolant: true,
                work_offset: 54,
                clearance: 25.0,
                path: holes(),
            },
        ],
    }
}

fn haas() -> Machine {
    Machine::builtin("haas-3-axis").unwrap_or_else(|| panic!("built-in machine"))
}

const HAAS_GOLDEN: &str = "%
O01001 (BRACKET TOP)
G90 G94 G17 G21 G40 G49 G80
(CONTOUR: T1 D6 FLAT END MILL)
G53 G0 Z0.
T1 M6
G54
S6000 M3
G0 G43 H1 Z25.
M8
G0 X0. Y0.
G0 Z2.
G1 Z-2. F300.
G1 Y20. F1200.
G1 X15.
G2 X20. Y15. I0. J-5.
G1 Y0.
G1 X0.
G0 Z25.
(DRILL: T2 D5 DRILL)
M9
M5
G53 G0 Z0.
T2 M6
S1500 M3
G0 G43 H2 Z25.
M8
G0 X5. Y10.
G98
G81 X5. Y10. Z-8. R2. F150.
G83 X10. Y10. Z-8. R2. Q3. F150.
G82 X15. Y10. Z-8. R2. P500 F150.
G80
G0 Z25.
M9
M5
G53 G0 Z0.
G53 G0 Y0.
M30
%
";

#[test]
fn haas_program_matches_its_golden_file() {
    let out = emit(&program(), &Post::haas()).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(out.text, HAAS_GOLDEN, "\n{}", out.text);
}

#[test]
fn every_built_in_post_reads_back_within_its_precision() {
    for name in Post::BUILTIN {
        let p = Post::builtin(name).unwrap_or_else(|| panic!("{name}"));
        let mut m = haas();
        m.post = (*name).into();
        let posted = post(&program(), &m, &p).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(posted.readback.within(), "{name}: {:?}", posted.readback);
        assert!((posted.readback.cut_length - posted.readback.planned_cut_length).abs() < 1.0, "{name}: {:?}", posted.readback);
        assert!(posted.minutes > 0.0);
    }
}

#[test]
fn inch_output_line_numbers_and_arcs_as_lines_read_back() {
    let p = Post {
        units: Units::Inch,
        decimals: 5,
        arcs: false,
        line_numbers: Some(crate::LineNumbers { start: 10, step: 10 }),
        two_digit_codes: true,
        ..Post::rs274()
    };
    let mut m = haas();
    m.post = "custom".into();
    let posted = post(&program(), &m, &p).unwrap_or_else(|e| panic!("{e}"));
    assert!(posted.text.contains("G20"), "{}", posted.text);
    assert!(posted.text.contains("N10 "), "{}", posted.text);
    assert!(!posted.text.contains("G02") && posted.text.contains("G01"), "{}", posted.text);
    assert!(posted.readback.within());
}

#[test]
fn step_lines_point_at_the_line_that_starts_each_step() {
    let prog = program();
    let out = emit(&prog, &Post::haas()).unwrap_or_else(|e| panic!("{e}"));
    let steps: usize = prog.operations.iter().map(|op| op.path.expanded().len()).sum();
    assert_eq!(out.step_lines.len(), steps);
    let lines: Vec<&str> = out.text.lines().collect();
    let at = |step: usize| lines.get(out.step_lines.get(step).copied().unwrap_or(usize::MAX)).copied().unwrap_or("");
    // Contour: the arc is step 5; drilling starts after the contour's 9 steps and a rapid.
    assert!(at(5).starts_with("G2 "), "{}", at(5));
    assert!(at(10).starts_with("G98") || at(10).starts_with("G81"), "{}", at(10));
    let peck_steps = (9..steps).filter(|&s| at(s).starts_with("G83")).count();
    assert!(peck_steps >= 3, "a pecked hole is several steps on one line");
}

#[test]
fn reading_back_catches_a_changed_coordinate() {
    let p = Post::haas();
    let out = emit(&program(), &p).unwrap_or_else(|e| panic!("{e}"));
    let tampered = out.text.replace("G1 X15.", "G1 X15.2");
    let written = parse(&tampered, &p).unwrap_or_else(|e| panic!("{e}"));
    let planned: Vec<Move> = program().operations.iter().flat_map(|op| op.path.moves.clone()).collect();
    let allowed = manufacture_geom::readback::allowed_deviation(p.decimals, 1.0, p.arc_tolerance);
    let rb = manufacture_geom::readback::compare(&written, &planned, allowed, p.arc_tolerance).unwrap_or_else(|e| panic!("{e}"));
    assert!(!rb.within(), "{rb:?}");
}

#[test]
fn the_machine_refuses_what_it_cannot_run() {
    let mut prog = program();
    prog.operations[0].spindle_rpm = 20_000.0;
    assert!(matches!(post(&prog, &haas(), &Post::haas()), Err(PostError::Machine(_))));

    let mut prog = program();
    prog.operations[1].tool.id = 40;
    assert!(matches!(haas().check(&prog), Err(PostError::Machine(_))));

    let mut prog = program();
    prog.operations[0].work_offset = 59;
    let mut m = haas();
    m.work_offsets = 2;
    assert!(matches!(m.check(&prog), Err(PostError::Machine(_))));

    let mut m = haas();
    m.axes.x.min = -10.0;
    assert!(matches!(m.check(&program()), Err(PostError::Machine(_))), "20 mm of X on a 10 mm axis");

    let mut m = haas();
    m.max_feed = 1000.0;
    m.coolant = false;
    let warnings = m.check(&program()).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(warnings.len(), 3, "{warnings:?}");
}

#[test]
fn a_post_that_writes_no_offset_refuses_another_offset() {
    let mut prog = program();
    prog.operations[0].work_offset = 55;
    let p = Post { work_offset_change: Vec::new(), ..Post::grbl() };
    assert!(emit(&prog, &p).is_err());
    let out = emit(&prog, &Post::haas()).unwrap_or_else(|e| panic!("{e}"));
    assert!(out.text.contains("\nG55\n") && out.text.contains("\nG54\n"));
}

#[test]
fn machine_and_post_files_round_trip_and_hostile_files_are_refused() {
    for name in Machine::BUILTIN {
        let m = Machine::builtin(name).unwrap_or_else(|| panic!("{name}"));
        m.validate().unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(Post::builtin(&m.post).is_some(), "{name} names a built-in post");
        let text = serde_json::to_string(&m).unwrap_or_default();
        assert_eq!(Machine::from_json(&text).ok(), Some(m));
    }
    for name in Post::BUILTIN {
        let p = Post::builtin(name).unwrap_or_else(|| panic!("{name}"));
        let text = serde_json::to_string(&p).unwrap_or_default();
        assert_eq!(Post::from_json(&text).ok(), Some(p));
    }
    let mut p = Post::haas();
    p.header.push("G0 X{nope}".into());
    assert!(p.validate().is_err(), "unknown placeholder");
    p = Post::haas();
    p.footer.push("M30 {".into());
    assert!(p.validate().is_err(), "open brace");
    p = Post { format: 2, ..Post::haas() };
    assert!(p.validate().is_err(), "unknown format");
    p = Post { arc_tolerance: f64::NAN, ..Post::haas() };
    assert!(p.validate().is_err());
    assert!(Machine::from_json("{\"name\":1}").is_err());
    assert!(Post::from_json("[]").is_err());
    let mut m = haas();
    m.spindle.max_rpm = f64::INFINITY;
    assert!(m.validate().is_err());
    m = haas();
    m.axes.z = crate::Travel { min: 1.0, max: 0.0 };
    assert!(m.validate().is_err());
}

#[test]
fn the_reader_skips_reference_moves_and_refuses_incremental_moves_and_junk() {
    let p = Post::fanuc();
    let text = "%\nO0001\nG91 G28 Z0.\nG90\nG0 X1. Y2. Z3.\nG1 Z0. F100.\nG4 P0.5\n%\n";
    let moves = parse(text, &p).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(moves.len(), 3, "{moves:?}");
    assert!(matches!(moves[2], Move::Dwell { seconds } if (seconds - 0.5).abs() < 1e-12));
    assert!(parse("G91\nG1 X1. F100.\n", &p).is_err());
    assert!(parse("G0 X0 Y0 Z0\nG1 X1.\n", &p).is_err(), "no feed");
    assert!(parse("G0 X99999999999\n", &p).is_err());
    assert!(parse("G0 X--\n", &p).is_err());
    assert!(parse("G0 X1 Y1 Z1\nG2 X2 Y2\n", &p).is_err(), "arc without I J");
    assert!(parse("\u{0}\n", &p).is_err());
    assert!(parse("G81 X1. Y1. F10.\n", &p).is_err(), "cycle without R or Z");
}

#[test]
fn hostile_programs_never_panic() {
    let mut prog = program();
    prog.operations[0].path.moves.push(Move::Feed { to: Vec3::new(f64::NAN, 0.0, 0.0), feed: 100.0 });
    assert!(emit(&prog, &Post::haas()).is_err());
    let mut prog = program();
    prog.operations[0].path.moves.push(Move::Feed { to: Vec3::new(1.0, 0.0, 0.0), feed: 0.0 });
    assert!(emit(&prog, &Post::haas()).is_err());
    let mut prog = program();
    prog.operations[0].path.moves.insert(0, Move::Arc { to: Vec3::new(1.0, 0.0, 0.0), center: Vec2::new(0.0, 0.0), ccw: true, feed: 100.0 });
    assert!(emit(&prog, &Post::haas()).is_err(), "an arc before any position");
    let mut prog = program();
    prog.operations.clear();
    assert!(emit(&prog, &Post::haas()).is_err());
    let mut prog = program();
    prog.number = 1_000_000;
    assert!(emit(&prog, &Post::haas()).is_err());
    let mut prog = program();
    prog.operations[0].work_offset = 60;
    assert!(emit(&prog, &Post::haas()).is_err());
}
