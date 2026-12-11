//! The forms' filters, tabs and command parameters.

use serde_json::json;

use super::*;

fn job() -> Job {
    let value = json!({
        "tools": [
            {"id": 3, "name": "6 mm end mill", "kind": "flat_end_mill", "diameter": 6.0},
            {"id": 1, "name": "10 mm ball", "kind": "ball_end_mill", "diameter": 10.0},
            {"id": 7, "name": "5 mm drill", "kind": "drill", "diameter": 5.0}
        ],
        "setups": [{"id": 1, "name": "Top"}],
        "operations": [{
            "id": 1, "name": "Drill holes", "setup": 1, "tool": 7,
            "kind": {"type": "drill", "points": {"from": "points", "points": [[1.0, 1.0]]}},
            "top": 0.0, "bottom": -5.0, "retract": 2.0, "stepdown": 1.0,
            "spindle_rpm": 3000.0, "feed": 200.0, "plunge_feed": 100.0, "coolant": false
        }]
    });
    match serde_json::from_value(value) {
        Ok(job) => job,
        Err(e) => panic!("test job does not read: {e}"),
    }
}

fn ids(tools: &[&Tool]) -> Vec<u32> {
    tools.iter().map(|t| t.id).collect()
}

#[test]
fn the_library_lists_used_tools_first_then_by_number() {
    let job = job();
    assert_eq!(ids(&filter_tools(&job, "", None, false)), vec![7, 1, 3]);
    assert_eq!(ids(&filter_tools(&job, "", None, true)), vec![7], "Used in this job");
    assert_eq!(used_by(&job, 7), vec!["Drill holes"]);
    assert!(used_by(&job, 3).is_empty());
}

#[test]
fn the_library_searches_every_field_and_filters_by_kind() {
    let job = job();
    assert_eq!(ids(&filter_tools(&job, "BALL", None, false)), vec![1], "names and kinds, ignoring case");
    assert_eq!(ids(&filter_tools(&job, "t3", None, false)), vec![3], "tool numbers");
    assert_eq!(ids(&filter_tools(&job, "10", None, false)), vec![1], "diameters");
    assert_eq!(ids(&filter_tools(&job, "", Some(ToolKind::FlatEndMill), false)), vec![3]);
    assert!(filter_tools(&job, "nothing like it", None, false).is_empty());
}

#[test]
fn a_tool_form_round_trips_and_leaves_unknown_lengths_out() {
    let job = job();
    let Some(tool) = job.tool(3) else { panic!("tool 3") };
    let form = ToolForm::of(tool);
    let p = form.params();
    assert_eq!(p["id"], json!(3));
    assert_eq!(p["kind"], json!("flat_end_mill"));
    assert_eq!(p["diameter"], json!(6.0));
    assert!(p.get("flute_length").is_none(), "an unknown length is not sent as zero");
    let new = ToolForm::new_tool().params();
    assert!(new.get("id").is_none(), "a new tool takes the next free number");
    assert!(new.get("name").is_none());
}

#[test]
fn a_setup_form_sends_every_tab_and_marks_the_tabs_changed() {
    let job = job();
    let Some(setup) = job.setup(1) else { panic!("setup 1") };
    let start = SetupForm::of(setup, SetupTab::Machine);
    let mut form = start.clone();
    assert!(SetupTab::ALL.iter().all(|t| !form.tab_set(*t, &start)), "every tab starts on its default");
    assert!(!form.has_stock);
    assert!(form.params().get("stock").is_none());
    form.work_offset = 1;
    form.has_stock = true;
    assert!(form.tab_set(SetupTab::Origin, &start));
    assert!(form.tab_set(SetupTab::Stock, &start));
    assert!(!form.tab_set(SetupTab::Machine, &start));
    let p = form.params();
    assert_eq!(p["work_offset"], json!("G55"));
    assert_eq!(p["plane"], json!("XY"));
    assert_eq!(p["stock"], json!({"min": [0.0, 0.0, -10.0], "max": [100.0, 100.0, 0.0]}));
}

fn op_job() -> Job {
    let value = json!({
        "tools": [
            {"id": 2, "name": "10 mm end mill", "kind": "flat_end_mill", "diameter": 10.0},
            {"id": 5, "name": "6 mm end mill", "kind": "flat_end_mill", "diameter": 6.0},
            {"id": 7, "name": "5 mm drill", "kind": "drill", "diameter": 5.0}
        ],
        "setups": [{"id": 1, "name": "Top", "stock": {"min": [0.0, 0.0, -10.0], "max": [50.0, 50.0, 0.0]}}],
        "operations": []
    });
    match serde_json::from_value(value) {
        Ok(job) => job,
        Err(e) => panic!("test job does not read: {e}"),
    }
}

#[test]
fn every_type_keeps_the_tab_order_and_hides_what_does_not_apply() {
    assert_eq!(tabs_for("contour"), OpTab::ALL.to_vec());
    assert_eq!(tabs_for("pocket"), OpTab::ALL.to_vec());
    assert_eq!(tabs_for("face"), vec![OpTab::Tool, OpTab::Heights, OpTab::Cutting, OpTab::Feeds]);
    assert_eq!(tabs_for("drill"), vec![OpTab::Tool, OpTab::Geometry, OpTab::Heights, OpTab::Cutting, OpTab::Feeds]);
}

#[test]
fn drilling_lists_drills_and_milling_lists_mills() {
    let job = op_job();
    let ids = |kind: &str| suitable_tools(&job, kind).iter().map(|t| t.id).collect::<Vec<_>>();
    assert_eq!(ids("drill"), vec![7]);
    assert_eq!(ids("contour"), vec![2, 5]);
}

#[test]
fn a_new_operation_reads_as_an_operation_for_every_type() {
    let job = op_job();
    for kind in KINDS {
        let value = new_operation(&job, 1, kind, Some(42), "Op 1");
        let form = OpForm::create(value);
        let Some(op) = form.operation() else { panic!("a new {kind} does not read: {}", form.value) };
        assert_eq!(op.kind.label(), kind);
        assert_eq!(op.setup, 1);
        let expected_tool = if kind == "drill" { 7 } else { 2 };
        assert_eq!(op.tool, expected_tool, "{kind} takes the first suitable tool");
        assert!(form.params().get("id").is_none(), "a new operation takes the next free number");
        assert!(op.validate(job.tool(op.tool).unwrap_or(&job.tools[0]), &job.setups[0]).is_ok(), "{kind} starts valid");
    }
}

#[test]
fn changing_the_type_keeps_the_sketch() {
    let job = op_job();
    let mut value = new_operation(&job, 1, "contour", Some(42), "Op");
    set_kind(&mut value, "drill");
    assert_eq!(kind_of(&value), "drill");
    assert_eq!(value.pointer("/kind/points/sketch"), Some(&json!(42)));
    set_kind(&mut value, "pocket");
    assert_eq!(value.pointer("/kind/source/sketch"), Some(&json!(42)));
    set_kind(&mut value, "face");
    assert!(value.pointer("/kind/source").is_none());
}

#[test]
fn an_edited_operation_keeps_its_number() {
    let job = op_job();
    let mut value = new_operation(&job, 1, "pocket", Some(3), "Pocket");
    value["id"] = json!(9);
    let op: Operation = match serde_json::from_value(value) {
        Ok(op) => op,
        Err(e) => panic!("{e}"),
    };
    let mut form = OpForm::edit(&op);
    form.value["feed"] = json!(900.0);
    assert_eq!(form.params()["id"], json!(9));
    assert_eq!(form.operation().map(|op| op.feed), Some(900.0));
}

fn library_job() -> Job {
    let mut job = job();
    if let Some(t) = job.tools.iter_mut().find(|t| t.id == 3) {
        t.cutting.spindle_rpm = Some(12000.0);
        t.cutting.feed = Some(900.0);
        t.cutting.stepover = Some(0.3);
    }
    if let Some(t) = job.tools.iter_mut().find(|t| t.id == 1) {
        t.cutting.spindle_rpm = Some(6000.0);
        t.cutting.feed = Some(400.0);
    }
    job
}

#[test]
fn a_tools_cutting_data_round_trips_through_its_form() {
    let job = library_job();
    let tool = job.tool(3).unwrap_or_else(|| panic!("no tool 3"));
    let form = ToolForm::of(tool);
    assert_eq!(form.cutting, [12000.0, 900.0, 0.0, 0.0, 0.3]);
    let p = form.params();
    assert_eq!(p["cutting"], json!({"spindle_rpm": 12000.0, "feed": 900.0, "plunge_feed": null, "stepdown": null, "stepover": 0.3}));
}

#[test]
fn a_new_operation_starts_from_its_tools_library_data() {
    let job = library_job();
    let op = new_operation(&job, 1, "pocket", Some(4), "Pocket");
    // The pocket takes tool 1 (the first suitable by number after used ones), whose library has
    // speed and feed but no stepover: the pocket keeps its working stepover.
    assert_eq!(op["tool"], json!(1));
    assert_eq!((op["spindle_rpm"].as_f64(), op["feed"].as_f64()), (Some(6000.0), Some(400.0)));
    assert_eq!(op.pointer("/kind/stepover").and_then(Value::as_f64), Some(0.4));
    assert!(!overridden(&job, &op, "feed", "/feed"));
}

#[test]
fn changing_tool_follows_the_library_but_keeps_typed_values() {
    let job = library_job();
    let mut op = new_operation(&job, 1, "pocket", Some(4), "Pocket");
    // A typed feed is an override; the speed still follows the library.
    set(&mut op, "/feed", json!(350.0));
    assert!(overridden(&job, &op, "feed", "/feed"));
    change_tool(&job, &mut op, 3);
    assert_eq!(op["tool"], json!(3));
    assert_eq!(op["spindle_rpm"].as_f64(), Some(12000.0), "followed the library");
    assert_eq!(op["feed"].as_f64(), Some(350.0), "kept as typed");
    assert_eq!(op.pointer("/kind/stepover").and_then(Value::as_f64), Some(0.3), "the new tool's library stepover");
    reset_to_library(&job, &mut op, "feed", "/feed");
    assert_eq!(op["feed"].as_f64(), Some(900.0));
    assert!(!overridden(&job, &op, "feed", "/feed"));
}

#[test]
fn picks_in_the_view_become_the_operations_geometry() {
    let job = job();
    let mut op = new_operation(&job, 1, "contour", Some(4), "Contour");
    assert!(take_picks(&mut op, &[(9, Some(2)), (9, Some(0)), (9, Some(2)), (5, Some(1))]));
    assert_eq!(picked(&op), Some((9, vec![0, 2])), "the first pick's sketch, its profiles sorted once");
    assert!(take_picks(&mut op, &[(5, None)]));
    assert_eq!(picked(&op), Some((5, vec![])), "a whole sketch: all its profiles");
    let mut drill = new_operation(&job, 1, "drill", Some(4), "Drill");
    assert!(take_picks(&mut drill, &[(6, Some(1))]));
    assert_eq!(picked(&drill), Some((6, vec![1])));
    let mut face = new_operation(&job, 1, "face", None, "Face");
    assert!(!take_picks(&mut face, &[(6, Some(1))]), "facing takes no geometry");
    assert!(!take_picks(&mut op, &[]));
    // The picked operation still reads as an operation.
    assert!(OpForm::create(op).operation().is_some());
}

#[test]
fn the_setup_form_saves_its_machine() {
    let job = job();
    let setup = job.setup(1).unwrap_or_else(|| panic!("no setup"));
    let mut form = SetupForm::of(setup, SetupTab::Machine);
    assert_eq!(form.params()["machine"], Value::Null, "the default machine");
    form.machine = Some("haas-3-axis".into());
    assert!(form.tab_set(SetupTab::Machine, &SetupForm::of(setup, SetupTab::Machine)));
    assert_eq!(form.params()["machine"], json!("haas-3-axis"));
}
