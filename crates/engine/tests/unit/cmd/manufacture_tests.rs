//! `manufacture.*` (crates/engine-manufacture): the job saved in the design and undone with it,
//! toolpaths from sketches, programs posted for a machine and read back, and the machining
//! simulation against the model.

use serde_json::{Value, json};

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn plate(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [0.0, 0.0], "p1": [40.0, 30.0]}));
    run(s, "sketch.finish", json!({}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "Holes"}));
    run(s, "sketch.circle.center", json!({"center": [10.0, 10.0], "diameter": 6.0}));
    run(s, "sketch.circle.center", json!({"center": [30.0, 20.0], "diameter": 6.0}));
    run(s, "sketch.finish", json!({}));
}

fn setup_job(s: &mut Session) {
    run(s, "manufacture.tool.set", json!({"id": 1, "diameter": 6.0}));
    run(s, "manufacture.tool.set", json!({"id": 2, "kind": "drill", "diameter": 6.0}));
    run(s, "manufacture.setup.set", json!({"id": 1, "plane": "XY", "stock": {"min": [-5.0, -5.0, -3.0], "max": [45.0, 35.0, 0.0]}}));
}

/// Speeds every built-in machine runs (their placeholder spindles all reach 5000 rev/min).
fn contour_and_drill(s: &mut Session) {
    run(
        s,
        "manufacture.operation.set",
        json!({"setup": 1, "tool": 1, "kind": {"type": "contour", "source": {"sketch": "Outline"}, "side": "outside"}, "top": 0.0, "bottom": -3.0, "feed": 600.0, "spindle_rpm": 5000.0}),
    );
    run(
        s,
        "manufacture.operation.set",
        json!({"setup": 1, "tool": 2, "kind": {"type": "drill", "points": {"from": "sketch", "sketch": "Holes"}}, "top": 0.0, "bottom": -3.0, "feed": 200.0, "spindle_rpm": 3000.0}),
    );
}

#[test]
fn job_round_trip_with_undo_and_save() {
    let mut s = Session::default();
    plate(&mut s);
    setup_job(&mut s);
    run(
        &mut s,
        "manufacture.operation.set",
        json!({"setup": 1, "tool": 1, "kind": {"type": "contour", "source": {"sketch": "Outline"}, "side": "outside"}, "top": 0.0, "bottom": -3.0, "feed": 600.0, "spindle_rpm": 8000.0}),
    );
    let job = run(&mut s, "manufacture.job", json!({}));
    assert_eq!(job["operations"].as_array().map(Vec::len), Some(1));
    assert_eq!(job["tools"].as_array().map(Vec::len), Some(2));
    assert_eq!(job["setups"][0]["work_offset"], "G54");
    // The job is part of the design's JSON, and comes back from it.
    let text = serde_json::to_string(&*s.doc).unwrap_or_default();
    let back: solidcraft_doc::Document = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(back.manufacture, s.doc.manufacture);
    run(&mut s, "edit.undo", json!({}));
    let job = run(&mut s, "manufacture.job", json!({}));
    assert_eq!(job["operations"].as_array().map(Vec::len), Some(0));
}

#[test]
fn a_design_without_a_job_saves_no_manufacture_key() {
    let mut s = Session::default();
    plate(&mut s);
    let text = serde_json::to_string(&*s.doc).unwrap_or_default();
    assert!(!text.contains("\"manufacture\""));
}

#[test]
fn work_offsets_take_a_number_or_a_code() {
    let mut s = Session::default();
    let r = run(&mut s, "manufacture.setup.set", json!({"work_offset": "G55"}));
    assert_eq!(r["setup"]["work_offset"], "G55");
    let r = run(&mut s, "manufacture.setup.set", json!({"id": 1, "work_offset": 57}));
    assert_eq!(r["setup"]["work_offset"], "G57");
    assert!(s.execute("manufacture.setup.set", &json!({"id": 1, "work_offset": "G60"})).is_err());
}

#[test]
fn toolpath_and_post_for_every_built_in_machine() {
    let mut s = Session::default();
    plate(&mut s);
    setup_job(&mut s);
    contour_and_drill(&mut s);
    let t = run(&mut s, "manufacture.toolpath", json!({"operation": 2, "moves": true}));
    assert!(t["moves"].as_u64().unwrap_or(0) >= 2, "{t}");
    let machines = run(&mut s, "manufacture.machines", json!({}));
    let names: Vec<&str> = machines["machines"].as_array().into_iter().flatten().filter_map(|m| m["name"].as_str()).collect();
    assert!(names.contains(&"haas-3-axis"), "{machines}");
    for name in names {
        let r = run(&mut s, "manufacture.post", json!({"machine": name, "map_steps": true}));
        let gcode = r["gcode"].as_str().unwrap_or("");
        assert!(gcode.contains("M30"), "{name}: {gcode}");
        assert!(r["readback"]["max_deviation"].as_f64().unwrap_or(1.0) <= r["readback"]["allowed"].as_f64().unwrap_or(0.0), "{name}: {r}");
        assert!(r["step_lines"].as_array().is_some_and(|l| !l.is_empty()));
    }
    let haas = run(&mut s, "manufacture.post", json!({}));
    let gcode = haas["gcode"].as_str().unwrap_or("");
    assert!(gcode.starts_with("%\nO01001"), "{gcode}");
    assert!(gcode.contains("G81 ") && gcode.contains("G43 H1"), "{gcode}");
    // Climb around the outside of a part runs clockwise: a G2 for every corner of the round
    // offset, never a G3.
    assert!(gcode.contains("G2 ") && !gcode.contains("G3 "), "{gcode}");
}

#[test]
fn library_data_suppress_lock_and_setup_machine() {
    let mut s = Session::default();
    plate(&mut s);
    setup_job(&mut s);
    // A tool's cutting data: given keys change, a null clears one.
    let t = run(&mut s, "manufacture.tool.set", json!({"id": 1, "cutting": {"spindle_rpm": 7000.0, "feed": 900.0, "stepdown": 1.5}}));
    assert_eq!(t["tool"]["cutting"], json!({"spindle_rpm": 7000.0, "feed": 900.0, "stepdown": 1.5}), "{t}");
    let t = run(&mut s, "manufacture.tool.set", json!({"id": 1, "cutting": {"stepdown": null, "stepover": 0.4}}));
    assert_eq!(t["tool"]["cutting"], json!({"spindle_rpm": 7000.0, "feed": 900.0, "stepover": 0.4}), "{t}");
    assert!(s.execute("manufacture.tool.set", &json!({"id": 1, "cutting": {"feed": -1.0}})).is_err());
    assert!(s.execute("manufacture.tool.set", &json!({"id": 1, "cutting": {"speed": 1.0}})).is_err());
    // A new operation starts from them; its own values win.
    let o = run(
        &mut s,
        "manufacture.operation.set",
        json!({"setup": 1, "tool": 1, "kind": {"type": "pocket", "source": {"sketch": "Outline"}}, "top": 0.0, "bottom": -3.0, "feed": 500.0}),
    );
    assert_eq!((o["operation"]["spindle_rpm"].as_f64(), o["operation"]["feed"].as_f64()), (Some(7000.0), Some(500.0)), "{o}");
    assert_eq!(o["operation"]["kind"]["stepover"].as_f64(), Some(0.4), "{o}");
    // Locked: only name, locked and suppressed change.
    run(&mut s, "manufacture.operation.set", json!({"id": 1, "locked": true}));
    let e = s.execute("manufacture.operation.set", &json!({"id": 1, "feed": 700.0})).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(e.contains("locked"), "{e}");
    run(&mut s, "manufacture.operation.set", json!({"id": 1, "name": "Kept", "suppressed": true}));
    run(&mut s, "manufacture.operation.set", json!({"id": 1, "locked": false, "feed": 700.0}));
    // Suppressed: left out of posting and simulating.
    run(
        &mut s,
        "manufacture.operation.set",
        json!({"setup": 1, "tool": 2, "kind": {"type": "drill", "points": {"from": "sketch", "sketch": "Holes"}}, "top": 0.0, "bottom": -3.0, "feed": 200.0, "spindle_rpm": 3000.0}),
    );
    let posted = run(&mut s, "manufacture.post", json!({}));
    assert_eq!(posted["operations"], json!([2]), "{posted}");
    // The setup's machine is the one posting uses; null puts the default back.
    let machines = run(&mut s, "manufacture.machines", json!({}));
    let other = machines["machines"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| m["name"].as_str())
        .find(|n| *n != "haas-3-axis")
        .unwrap_or("haas-3-axis")
        .to_owned();
    let default = run(&mut s, "manufacture.post", json!({}))["machine"].clone();
    let x = run(&mut s, "manufacture.setup.set", json!({"id": 1, "machine": other}));
    assert_eq!(x["setup"]["machine"].as_str(), Some(other.as_str()), "{x}");
    let named = run(&mut s, "manufacture.post", json!({"machine": other}))["machine"].clone();
    assert_ne!(named, default, "the test needs a second built-in machine");
    assert_eq!(run(&mut s, "manufacture.post", json!({}))["machine"], named, "posting uses the setup's machine");
    assert!(s.execute("manufacture.setup.set", &json!({"id": 1, "machine": "no-such-machine"})).is_err());
    let x = run(&mut s, "manufacture.setup.set", json!({"id": 1, "machine": null}));
    assert!(x["setup"].get("machine").is_none(), "{x}");
    // Saved with the design.
    let job = run(&mut s, "manufacture.job", json!({}));
    assert_eq!(job["operations"][0]["suppressed"], json!(true), "{job}");
    assert_eq!(job["tools"][0]["cutting"]["feed"].as_f64(), Some(900.0), "{job}");
}

#[test]
fn post_takes_a_machine_definition_and_post_file() {
    let mut s = Session::default();
    plate(&mut s);
    setup_job(&mut s);
    contour_and_drill(&mut s);
    let machines = run(&mut s, "manufacture.machines", json!({}));
    let mut machine = machines["machines"][0]["definition"].clone();
    machine["name"] = json!("Shop mill");
    machine["spindle"]["max_rpm"] = json!(4000.0);
    // 5000 rpm is beyond this machine.
    assert!(s.execute("manufacture.post", &json!({"machine": machine})).is_err());
    machine["spindle"]["max_rpm"] = json!(10000.0);
    let mut file = machines["posts"][0]["file"].clone();
    file["line_numbers"] = json!({"start": 10, "step": 10});
    let r = run(&mut s, "manufacture.post", json!({"machine": machine, "post": file}));
    assert_eq!(r["machine"], "Shop mill");
    assert!(r["gcode"].as_str().unwrap_or("").contains("N10 "), "{r}");
}

#[test]
fn post_writes_a_file_and_keeps_an_existing_one() {
    let mut s = Session::default();
    plate(&mut s);
    setup_job(&mut s);
    contour_and_drill(&mut s);
    let dir = std::env::temp_dir().join(format!("solidcraft-post-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("part.nc");
    let _ = std::fs::remove_file(&path);
    let p = path.to_string_lossy().to_string();
    let r = run(&mut s, "manufacture.post", json!({"path": p}));
    assert!(r.get("gcode").is_none() && r["path"] == json!(p));
    assert!(std::fs::read_to_string(&path).unwrap_or_default().contains("M30"));
    assert!(s.execute("manufacture.post", &json!({"path": p})).is_err(), "an existing file is kept");
    run(&mut s, "manufacture.post", json!({"path": p, "overwrite": true}));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn plan_inputs_run_off_the_session() {
    let mut s = Session::default();
    plate(&mut s);
    setup_job(&mut s);
    contour_and_drill(&mut s);
    let inputs = solidcraft_engine_app::manufacture::plan_inputs(&s, 1, 0.005).unwrap_or_else(|e| panic!("{e}"));
    let plan = std::thread::spawn(move || inputs.run()).join().unwrap_or_else(|_| panic!("the planning thread")).unwrap_or_else(|e| panic!("{e}"));
    let listed = run(&mut s, "manufacture.toolpath", json!({"operation": 1}));
    assert_eq!(listed["moves"].as_u64(), Some(plan.toolpath.moves.len() as u64));
    assert!(solidcraft_engine_app::manufacture::plan_inputs(&s, 9, 0.005).is_err());
    assert!(solidcraft_engine_app::manufacture::plan_inputs(&s, 1, f64::NAN).is_err());
}

#[test]
fn hostile_params_are_errors() {
    let mut s = Session::default();
    plate(&mut s);
    setup_job(&mut s);
    for (id, p) in [
        ("manufacture.tool.set", json!({"diameter": -1.0})),
        ("manufacture.tool.set", json!({"diameter": 1e300})),
        ("manufacture.tool.set", json!({"id": 0, "diameter": 3.0})),
        ("manufacture.tool.set", json!({"diameter": 3.0, "bogus": 1})),
        ("manufacture.tool.set", json!({"diameter": 3.0, "kind": "laser"})),
        ("manufacture.tool.delete", json!({"id": 99})),
        ("manufacture.setup.set", json!({"plane": "QQ"})),
        ("manufacture.setup.set", json!({"clearance": 1e308})),
        ("manufacture.setup.set", json!({"plane": "XY", "frame": {}})),
        (
            "manufacture.operation.set",
            json!({"setup": 1, "tool": 1, "kind": {"type": "face"}, "top": 0.0, "bottom": 1.0, "feed": 1.0, "spindle_rpm": 1.0}),
        ),
        ("manufacture.operation.set", json!({"setup": 9, "tool": 1})),
        (
            "manufacture.operation.set",
            json!({"setup": 1, "tool": 1, "kind": {"type": "pocket", "source": {"sketch": "Nope"}}, "top": 0.0, "bottom": -1.0, "feed": 100.0, "spindle_rpm": 1000.0}),
        ),
        ("manufacture.toolpath", json!({"operation": 99})),
        ("manufacture.toolpath", json!({"operation": 1, "tolerance": 0.0})),
        ("manufacture.post", json!({"machine": "mach3"})),
        ("manufacture.post", json!({"machine": 5})),
        ("manufacture.post", json!({"machine": {"name": "x"}})),
        ("manufacture.post", json!({"post": {"name": "x"}})),
        ("manufacture.post", json!({})),
        ("manufacture.post", json!([])),
    ] {
        assert!(s.execute(id, &p).is_err(), "{id} {p}");
    }
}

#[test]
fn delete_refused_while_used() {
    let mut s = Session::default();
    plate(&mut s);
    setup_job(&mut s);
    run(
        &mut s,
        "manufacture.operation.set",
        json!({"setup": 1, "tool": 1, "kind": {"type": "face"}, "top": 0.0, "bottom": -1.0, "feed": 600.0, "spindle_rpm": 8000.0}),
    );
    assert!(s.execute("manufacture.tool.delete", &json!({"id": 1})).is_err());
    assert!(s.execute("manufacture.setup.delete", &json!({"id": 1})).is_err());
    run(&mut s, "manufacture.operation.delete", json!({"id": 1}));
    run(&mut s, "manufacture.tool.delete", json!({"id": 1}));
    run(&mut s, "manufacture.setup.delete", json!({"id": 1}));
}

fn block_with_pocket_job(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XY", "name": "Plate"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [0.0, 0.0], "p1": [40.0, 30.0]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"distance": 10.0}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "Pocket"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [10.0, 8.0], "p1": [30.0, 22.0]}));
    run(s, "sketch.finish", json!({}));
    run(s, "manufacture.tool.set", json!({"id": 1, "diameter": 4.0}));
    // Work Z = 0 at the part's top (model Z = 10).
    run(
        s,
        "manufacture.setup.set",
        json!({"id": 1, "plane": "XY", "origin": [0.0, 0.0, 10.0], "stock": {"min": [-5.0, -5.0, -10.0], "max": [45.0, 35.0, 3.0]}}),
    );
    run(
        s,
        "manufacture.operation.set",
        json!({"setup": 1, "tool": 1, "kind": {"type": "pocket", "source": {"sketch": "Pocket"}, "stepover": 0.5}, "top": 0.0, "bottom": -4.0, "feed": 500.0, "spindle_rpm": 8000.0}),
    );
}

#[test]
fn simulate_reports_gouges_into_the_model_and_volumes() {
    let mut s = Session::default();
    block_with_pocket_job(&mut s);
    let r = run(&mut s, "manufacture.simulate", json!({"resolution": 0.5, "surface": 400}));
    // The pocket is cut out of a solid block: that is a gouge 4 mm deep over the 20 x 14 mm pocket.
    assert!(r["counts"]["gouge"].as_u64().unwrap_or(0) >= 1, "{r}");
    let gouged = r["volumes"]["gouged"].as_f64().unwrap_or(0.0);
    assert!((gouged - 20.0 * 14.0 * 4.0).abs() < 20.0 * 14.0 * 4.0 * 0.15, "{gouged}");
    assert!(r["collisions"].as_array().into_iter().flatten().any(|c| c["kind"] == "gouge" && c["operation"] == 1));
    assert_eq!(r["steps"], r["total_steps"]);
    // Stock alone: the same cut, no collisions, and a stop part way removes less.
    let free = run(&mut s, "manufacture.simulate", json!({"part": false}));
    assert_eq!(free["counts"]["gouge"], 0);
    let removed = free["volumes"]["removed"].as_f64().unwrap_or(0.0);
    // The pocket, plus the 3 mm of stock standing above the part's top.
    assert!((removed - 20.0 * 14.0 * 7.0).abs() < 20.0 * 14.0 * 7.0 * 0.1, "{removed}");
    let early = run(&mut s, "manufacture.simulate", json!({"part": false, "until": 40}));
    assert!(early["volumes"]["removed"].as_f64().unwrap_or(f64::MAX) < removed && early["steps"] == 40);
    // It does not change the design.
    let before = s.doc.clone();
    run(&mut s, "manufacture.simulate", json!({}));
    assert!(std::sync::Arc::ptr_eq(&before, &s.doc));
    // The step-by-step runner has the same steps.
    let watch = solidcraft_engine_app::manufacture::watch_run(&mut s, None, 0.5, 10_000.0).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(watch.setup, 1);
    assert_eq!(watch.rpm, vec![8000.0]);
}

#[test]
fn simulate_refuses_bad_requests() {
    let mut s = Session::default();
    block_with_pocket_job(&mut s);
    for p in [
        json!({"resolution": 0.0}),
        json!({"resolution": -1.0}),
        json!({"resolution": 1e9}),
        json!({"tolerance": "deep"}),
        json!({"tolerance": 1e9}),
        json!({"until": -1}),
        json!({"setup": 9}),
        json!({"operations": "all"}),
        json!({"operations": [99]}),
        json!({"bodies": 3}),
        json!({"tolerance_chord": 0.0}),
        json!([]),
    ] {
        assert!(s.execute("manufacture.simulate", &p).is_err(), "{p}");
    }
    // A setup without stock cannot be simulated.
    run(&mut s, "manufacture.setup.set", json!({"id": 2, "plane": "XY"}));
    assert!(s.execute("manufacture.simulate", &json!({"setup": 2})).is_err());
}

#[test]
fn stock_shows_what_the_operations_up_to_one_leave() {
    let mut s = Session::default();
    block_with_pocket_job(&mut s);
    // Stock 50 × 40 × 13 mm.
    let full = 50.0 * 40.0 * 13.0;
    let raw = run(&mut s, "manufacture.stock", json!({"after": 0}));
    assert_eq!(raw["operations"], json!([]));
    assert!((raw["volumes"]["left"].as_f64().unwrap_or(0.0) - full).abs() < 1e-6, "{raw}");
    // After the pocket: 20 × 14 mm cut 7 mm down (the 3 mm above the part's top and 4 mm of
    // pocket), within the grid's roughness.
    let cut = run(&mut s, "manufacture.stock", json!({"resolution": 0.5, "surface": 100}));
    assert_eq!(cut["operations"], json!([1]));
    let removed = cut["volumes"]["removed"].as_f64().unwrap_or(0.0);
    assert!((removed - 20.0 * 14.0 * 7.0).abs() < 20.0 * 14.0 * 7.0 * 0.1, "{removed}");
    assert!(cut["surface"]["z"].as_array().is_some_and(|z| !z.is_empty()));
    // The same as the simulation removes.
    let sim = run(&mut s, "manufacture.simulate", json!({"part": false, "resolution": 0.5}));
    let simulated = sim["volumes"]["removed"].as_f64().unwrap_or(0.0);
    assert!((removed - simulated).abs() < 1e-3 * full, "{removed} {simulated}");
    // A suppressed operation cuts nothing.
    run(&mut s, "manufacture.operation.set", json!({"id": 1, "suppressed": true}));
    let off = run(&mut s, "manufacture.stock", json!({}));
    assert_eq!(off["operations"], json!([]));
    for p in [json!({"after": 9}), json!({"after": "last"}), json!({"resolution": 0.0}), json!({"setup": 7}), json!([])] {
        assert!(s.execute("manufacture.stock", &p).is_err(), "{p}");
    }
}
