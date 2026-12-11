use serde_json::json;

use super::{
    DeleteParams, JobParams, JobResult, MachinesParams, OperationSetParams, PostParams, PostResult, SetupSetParams, SimulateParams, ToolSetParams,
    ToolpathParams, ToolpathResult,
};
use crate::schema::tests::{assert_keys, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(input_schema_for::<JobParams>(), &[]);
    assert_keys(input_schema_for::<MachinesParams>(), &[]);
    assert_keys(input_schema_for::<DeleteParams>(), &["id"]);
    assert_keys(
        input_schema_for::<ToolSetParams>(),
        &["corner_radius", "cutting", "diameter", "flute_length", "flutes", "id", "kind", "name", "shank_diameter", "tip_angle"],
    );
    assert_keys(input_schema_for::<SetupSetParams>(), &["clearance", "frame", "id", "machine", "name", "origin", "plane", "stock", "work_offset"]);
    assert_keys(
        input_schema_for::<OperationSetParams>(),
        &[
            "bottom",
            "coolant",
            "feed",
            "id",
            "kind",
            "locked",
            "name",
            "plunge_feed",
            "retract",
            "setup",
            "spindle_rpm",
            "stepdown",
            "suppressed",
            "tool",
            "top",
        ],
    );
    assert_keys(input_schema_for::<ToolpathParams>(), &["expanded", "limit", "moves", "operation", "rapid_rate", "tolerance"]);
    assert_keys(
        input_schema_for::<PostParams>(),
        &["machine", "map_steps", "operations", "overwrite", "path", "post", "program_name", "program_number", "tolerance"],
    );
    assert_keys(
        input_schema_for::<SimulateParams>(),
        &["bodies", "operations", "part", "resolution", "setup", "surface", "tolerance", "tolerance_chord", "until"],
    );
}

#[test]
fn replies_conform_to_their_output_schemas() {
    let mut s = crate::schema::tests::session_at(ParamCheck::Strict);
    let mut run = |id: &str, p: serde_json::Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run("sketch.create", json!({"plane": "XY", "name": "Outline"}));
    run("sketch.rectangle.two_point", json!({"p0": [0.0, 0.0], "p1": [40.0, 30.0]}));
    run("sketch.finish", json!({}));
    run("manufacture.tool.set", json!({"id": 1, "diameter": 6.0}));
    run("manufacture.setup.set", json!({"id": 1, "plane": "XY", "work_offset": "G54"}));
    run(
        "manufacture.operation.set",
        json!({"setup": 1, "tool": 1, "kind": {"type": "contour", "source": {"sketch": "Outline"}}, "top": 0.0, "bottom": -3.0, "feed": 600.0, "spindle_rpm": 6000.0}),
    );
    for (id, p, schema) in [
        ("manufacture.job", json!({}), output_schema_for::<JobResult>()),
        ("manufacture.toolpath", json!({"operation": 1, "moves": true, "limit": 3}), output_schema_for::<ToolpathResult>()),
        ("manufacture.post", json!({"map_steps": true}), output_schema_for::<PostResult>()),
    ] {
        let r = run(id, p);
        let schema = schema.as_value();
        assert!(conforms(schema, schema, &r), "{id}: {r} doesn't match {schema}");
    }
}

#[test]
fn strict_refuses_unknown_keys() {
    let mut s = crate::schema::tests::session_at(ParamCheck::Strict);
    for (id, p) in [
        ("manufacture.job", json!({"all": true})),
        ("manufacture.tool.set", json!({"diameter": 3.0, "length": 50.0})),
        ("manufacture.setup.set", json!({"offset": "G54"})),
        ("manufacture.post", json!({"dialect": "haas"})),
    ] {
        assert!(s.execute(id, &p).is_err(), "{id} {p}");
    }
}
