//! Manufacture: the design's tool library, setups and operations, and the toolpaths, G-code and
//! simulation they make (docs/manufacture.md). The job lives in the design (`manufacture`), so
//! it saves, reopens and undoes with it.
//!
//! Planning is `solidcraft_manufacture_model` over `manufacture_geom` (in solidcore); posting is
//! `solidcraft_manufacture_post`. These commands resolve sketches into work-coordinate outlines,
//! keep the job consistent and shape the replies.

use std::sync::Arc;

use cad_values::{Plane, Vec3};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use solidcraft_doc::{FeatureKind, ProfileSel, select_profiles};
use solidcraft_manufacture_model as mf;
use solidcraft_manufacture_post as post;

use solidcraft_engine::cmd::CommandSpec;
use solidcraft_engine::cmd::family_support::sketch_id;
use solidcraft_engine::params::bad;
use solidcraft_engine::schema::manufacture::{
    DeleteParams, DeleteResult, JobParams, JobResult, MachinesParams, MachinesResult, OperationSetParams, OperationSetResult, PostParams, PostResult,
    SetupSetParams, SetupSetResult, SimulateParams, SimulateResult, StockParams, StockResult, ToolSetParams, ToolSetResult, ToolpathParams,
    ToolpathResult,
};
use solidcraft_engine::schema::{TypedContract, output_schema_for};
use solidcraft_engine::{Result, Session};

/// Largest G-code text returned in a reply (bytes); more goes to a file with `path`.
const MAX_INLINE_GCODE: usize = 4 << 20;
/// Most moves listed in a toolpath reply.
const MAX_LISTED_MOVES: usize = 5000;
/// Most moves a `limit` can ask for.
const MAX_LISTED_MOVES_HARD: usize = 200_000;
/// Most triangles taken from the model for the part.
const MAX_PART_TRIANGLES: usize = 6_000_000;
/// The machine a program is posted for when none is named.
const DEFAULT_MACHINE: &str = "haas-3-axis";
/// Longest program name.
const MAX_PROGRAM_NAME: usize = 128;

const JOB: TypedContract<JobParams> = TypedContract::new();
const TOOL_SET: TypedContract<ToolSetParams> = TypedContract::new();
const DELETE: TypedContract<DeleteParams> = TypedContract::new();
const SETUP_SET: TypedContract<SetupSetParams> = TypedContract::new();
const OPERATION_SET: TypedContract<OperationSetParams> = TypedContract::new();
const TOOLPATH: TypedContract<ToolpathParams> = TypedContract::new();
const MACHINES: TypedContract<MachinesParams> = TypedContract::new();
const POST: TypedContract<PostParams> = TypedContract::new();
const SIMULATE: TypedContract<SimulateParams> = TypedContract::new();
const STOCK: TypedContract<StockParams> = TypedContract::new();

/// The Manufacture commands.
pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("manufacture.job", "Manufacturing Job", solidcraft_engine::checked!("manufacture.job", job))
        .icon("list")
        .read_only()
        .noundo()
        .doc_only()
        .contract(&JOB)
        .output(output_schema_for::<JobResult>)
        .params("No parameters. Returns {tools, setups, operations}: the design's tool library, setups and operations. See docs/manufacture.md"),
    CommandSpec::new("manufacture.tool.set", "Tool Library", solidcraft_engine::checked!("manufacture.tool.set", tool_set))
        .icon("hole")
        .doc_only()
        .contract(&TOOL_SET)
        .output(output_schema_for::<ToolSetResult>)
        .params(
            "id?: tool number (new when omitted or unused; the controller's T and H number), name?, kind?: flat_end_mill|ball_end_mill|bull_nose_end_mill|drill|spot_drill|reamer|shell_mill|face_mill, \
             diameter (mm), flutes?, corner_radius?: 0, tip_angle?: 118, flute_length?, shank_diameter? (mm). Updates only the fields given. One undo step. Returns {tool, created}.",
        ),
    CommandSpec::new("manufacture.tool.delete", "Delete Tool", solidcraft_engine::checked!("manufacture.tool.delete", tool_delete))
        .icon("delete")
        .doc_only()
        .contract(&DELETE)
        .output(output_schema_for::<DeleteResult>)
        .params("id: tool number. Refused while an operation uses it."),
    CommandSpec::new("manufacture.setup.set", "New Setup", solidcraft_engine::checked!("manufacture.setup.set", setup_set))
        .icon("gear")
        .doc_only()
        .contract(&SETUP_SET)
        .output(output_schema_for::<SetupSetResult>)
        .params(
            "id?: setup number (new when omitted or unused), name?, plane?: XY|XZ|YZ, origin?: [x, y, z] (model space), frame?: {origin, x_dir, y_dir} (x_dir × y_dir is the tool axis), \
             work_offset?: 54-59 or \"G54\"-\"G59\", stock?: {min: [x, y, z], max: [x, y, z]} in work coordinates, clearance?: 10. Updates only the fields given. Returns {setup, created}.",
        ),
    CommandSpec::new("manufacture.setup.delete", "Delete Setup", solidcraft_engine::checked!("manufacture.setup.delete", setup_delete))
        .icon("delete")
        .doc_only()
        .contract(&DELETE)
        .output(output_schema_for::<DeleteResult>)
        .params("id: setup number. Refused while an operation is in it."),
    CommandSpec::new("manufacture.operation.set", "New Operation", solidcraft_engine::checked!("manufacture.operation.set", operation_set))
        .icon("extrude")
        .doc_only()
        .contract(&OPERATION_SET)
        .output(output_schema_for::<OperationSetResult>)
        .params(
            "id?: operation number (new when omitted or unused), name?, setup, tool, kind: {type: face, margin?, stepover?: 0.6} | {type: contour, source: {sketch, profiles?}, side?: outside|inside|on, \
             direction?: climb|conventional, allowance?, entry?: plunge|ramp|helical, ramp_angle?, helix_angle?, helix_diameter?} | {type: pocket, source, direction?, stepover?: 0.4, allowance?, finish?, \
             entry?, ramp_angle?, helix_angle?, helix_diameter?} | {type: drill, points: {from: sketch, sketch, profiles?} | {from: points, points: [[x, y]]}, peck?, dwell?}; top, bottom (work Z, mm), \
             retract?: 2, stepdown? (half the tool diameter), spindle_rpm, feed (mm/min), plunge_feed?, coolant?. Climb with the spindle turning clockwise (M3) runs clockwise around a part and \
             counter-clockwise inside a pocket. `sketch` may be an id or a name. Updates only the fields given. Returns {operation, created}.",
        ),
    CommandSpec::new("manufacture.operation.delete", "Delete Operation", solidcraft_engine::checked!("manufacture.operation.delete", operation_delete))
        .icon("delete")
        .doc_only()
        .contract(&DELETE)
        .output(output_schema_for::<DeleteResult>)
        .params("id: operation number."),
    CommandSpec::new("manufacture.toolpath", "Generate Toolpaths", solidcraft_engine::checked!("manufacture.toolpath", toolpath))
        .icon("measure")
        .read_only()
        .noundo()
        .contract(&TOOLPATH)
        .output(output_schema_for::<ToolpathResult>)
        .params(
            "operation, moves?: false (list the moves, at most `limit`: 5000), expanded?: false (drilling cycles as plain moves), tolerance?: 0.005 (mm), rapid_rate?: 10000 (mm/min). \
             Returns {operation, kind, moves, stats, warnings, toolpath?}. Does not change the design.",
        ),
    CommandSpec::new("manufacture.machines", "List Machines", solidcraft_engine::checked!("manufacture.machines", machines))
        .icon("list")
        .read_only()
        .noundo()
        .doc_only()
        .contract(&MACHINES)
        .output(output_schema_for::<MachinesResult>)
        .params("No parameters. Returns {machines: [{name, definition}], posts: [{name, file}]}: the built-in machine definitions (placeholder limits) and post files."),
    CommandSpec::new("manufacture.post", "Post Process", solidcraft_engine::checked!("manufacture.post", post_program))
        .icon("export")
        .noundo()
        .contract(&POST)
        .output(output_schema_for::<PostResult>)
        .params(
            "machine?: a built-in machine's name or a machine definition (default haas-3-axis), post?: a post file (default the machine's), operations?: [numbers] (all, in order), program_name?, \
             program_number?: 1001, map_steps?: false, tolerance?: 0.005, path? (write the program there), overwrite?: false. Checks the program against the machine, writes it, reads it back \
             and holds it against the toolpaths. Returns {machine, post, extension, operations, lines, bytes, warnings, readback, minutes, step_lines?, gcode? | path}. Does not change the design.",
        ),
    CommandSpec::new("manufacture.simulate", "Simulate Machining", solidcraft_engine::checked!("manufacture.simulate", simulate))
        .icon("play")
        .read_only()
        .noundo()
        .contract(&SIMULATE)
        .output(output_schema_for::<SimulateResult>)
        .params(
            "setup? (the first), operations?: [numbers] (all in the setup), resolution?: 0.5 (mm), tolerance?, until?, part?: true, bodies?: [names], surface?: 0, tolerance_chord?: 0.005. \
             Cuts the setup's stock away along the toolpaths (a height map) and reports gouges, shank hits, rapids through material and cuts below the stock, with volumes. Does not change the design.",
        ),
    CommandSpec::new("manufacture.stock", "Stock Model", solidcraft_engine::checked!("manufacture.stock", stock_model))
        .icon("box")
        .read_only()
        .noundo()
        .contract(&STOCK)
        .output(output_schema_for::<StockResult>)
        .params(
            "setup? (the first), after?: an operation of the setup (default the last; 0: the raw stock), resolution?: 1 (mm), surface?: 0. The in-process stock: the setup's stock as its \
             operations (suppressed ones left out) leave it after `after`. Returns {setup, operations, grid, volumes: {stock, left, removed}, triangles, surface?}. In the window the Stock button \
             shows it hidden, opaque or see-through. Does not change the design.",
        ),
];

// ------------------------------------------------------------------------------------- helpers

fn object<'a>(p: &'a Value, cmd: &str) -> Result<&'a Map<String, Value>> {
    p.as_object().ok_or_else(|| bad(cmd, "the parameters must be an object"))
}

fn number_id(v: &Value, what: &str, cmd: &str) -> Result<u32> {
    v.as_u64().and_then(|n| u32::try_from(n).ok()).filter(|n| *n > 0).ok_or_else(|| bad(cmd, format!("`{what}` must be a whole number of 1 or more")))
}

fn required_id(p: &Value, key: &str, cmd: &str) -> Result<u32> {
    number_id(p.get(key).ok_or_else(|| bad(cmd, format!("`{key}` is required")))?, key, cmd)
}

/// One past the largest number in use.
fn new_id(cmd: &str, ids: impl Iterator<Item = u32>) -> Result<u32> {
    ids.max().unwrap_or(0).checked_add(1).ok_or_else(|| bad(cmd, "no numbers left to give"))
}

/// The id a `set` command works on: the one given, or a new one.
fn id_of(m: &Map<String, Value>, ids: impl Iterator<Item = u32>, cmd: &str) -> Result<u32> {
    match m.get("id") {
        Some(v) => number_id(v, "id", cmd),
        None => new_id(cmd, ids),
    }
}

/// `base` (or nothing) with the fields of `p` laid over it, as a `T`. Unknown fields are
/// refused by `T`, so a misspelt one is an error, not a silent no-op.
fn patched<T: Serialize + DeserializeOwned>(base: Option<&T>, id: u32, p: &Map<String, Value>, cmd: &str) -> Result<T> {
    let mut m = match base {
        Some(b) => match serde_json::to_value(b) {
            Ok(Value::Object(m)) => m,
            _ => return Err(bad(cmd, "the stored item cannot be read")),
        },
        None => Map::new(),
    };
    for (k, v) in p {
        m.insert(k.clone(), v.clone());
    }
    m.insert("id".into(), json!(id));
    serde_json::from_value(Value::Object(m)).map_err(|e| bad(cmd, e.to_string()))
}

fn to_json<T: Serialize>(v: &T, cmd: &str) -> Result<Value> {
    serde_json::to_value(v).map_err(|e| bad(cmd, e.to_string()))
}

/// Checks the job and stores it, unless it is what the design already has.
fn store(s: &mut Session, job: mf::Job, cmd: &str) -> Result<()> {
    job.validate().map_err(|e| bad(cmd, e.to_string()))?;
    if *s.doc.manufacture != job {
        s.doc_mut().manufacture = Arc::new(job);
    }
    Ok(())
}

fn job_of(s: &Session) -> mf::Job {
    (*s.doc.manufacture).clone()
}

fn upsert<T>(list: &mut Vec<T>, item: T, same: impl Fn(&T) -> bool) {
    match list.iter_mut().find(|x| same(x)) {
        Some(slot) => *slot = item,
        None => list.push(item),
    }
}

/// The operations a request names (`operations`), or `all`.
fn operation_ids(p: &Value, all: impl Iterator<Item = u32>, cmd: &str) -> Result<Vec<u32>> {
    match p.get("operations") {
        None | Some(Value::Null) => Ok(all.collect()),
        Some(Value::Array(a)) => a.iter().map(|v| number_id(v, "operations", cmd)).collect(),
        Some(_) => Err(bad(cmd, "`operations` is a list of operation numbers")),
    }
}

fn tolerance(p: &Value, key: &str, cmd: &str) -> Result<f64> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(mf::DEFAULT_TOLERANCE),
        Some(v) => {
            v.as_f64().filter(|t| t.is_finite() && (1e-4..=1.0).contains(t)).ok_or_else(|| bad(cmd, format!("`{key}` is between 0.0001 and 1 mm")))
        }
    }
}

// ------------------------------------------------------------------------------------- job

fn job(s: &mut Session, _p: &Value) -> Result<Value> {
    let job = &*s.doc.manufacture;
    Ok(json!({
        "tools": to_json(&job.tools, "manufacture.job")?,
        "setups": to_json(&job.setups, "manufacture.job")?,
        "operations": to_json(&job.operations, "manufacture.job")?,
    }))
}

// -------------------------------------------------------------------------------------- tools

fn tool_set(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "manufacture.tool.set";
    let mut m = object(p, cmd)?.clone();
    let mut job = job_of(s);
    let id = id_of(&m, job.tools.iter().map(|t| t.id), cmd)?;
    let existing = job.tool(id).cloned();
    if existing.is_none() && !m.contains_key("name") {
        m.insert("name".into(), json!(format!("Tool {id}")));
    }
    // A new tool of a kind starts with what that kind usually has.
    if existing.is_none() {
        let kind = match m.get("kind") {
            Some(k) => serde_json::from_value::<mf::ToolKind>(k.clone()).map_err(|e| bad(cmd, format!("`kind`: {e}")))?,
            None => mf::ToolKind::default(),
        };
        m.entry("flutes").or_insert_with(|| json!(kind.default_flutes()));
        m.entry("tip_angle").or_insert_with(|| json!(kind.default_tip_angle()));
    }
    // `cutting` changes the keys it gives; a null clears one.
    if let Some(given) = m.get("cutting").cloned() {
        let Value::Object(given) = given else {
            return Err(bad(cmd, "`cutting` is an object {spindle_rpm?, feed?, plunge_feed?, stepdown?, stepover?}"));
        };
        let mut merged = match existing.as_ref().map(|t| serde_json::to_value(t.cutting)) {
            Some(Ok(Value::Object(old))) => old,
            _ => Map::new(),
        };
        for (k, v) in given {
            if v.is_null() {
                merged.remove(&k);
            } else {
                merged.insert(k, v);
            }
        }
        m.insert("cutting".into(), Value::Object(merged));
    }
    let tool: mf::Tool = patched(existing.as_ref(), id, &m, cmd)?;
    tool.validate().map_err(|e| bad(cmd, e.to_string()))?;
    upsert(&mut job.tools, tool.clone(), |t| t.id == id);
    store(s, job, cmd)?;
    Ok(json!({"tool": to_json(&tool, cmd)?, "created": existing.is_none()}))
}

fn tool_delete(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "manufacture.tool.delete";
    let id = required_id(p, "id", cmd)?;
    let mut job = job_of(s);
    if job.tool(id).is_none() {
        return Err(bad(cmd, format!("there is no tool {id}")));
    }
    let users: Vec<u32> = job.operations.iter().filter(|o| o.tool == id).map(|o| o.id).collect();
    if !users.is_empty() {
        return Err(bad(cmd, format!("tool {id} is used by operations {users:?}: delete them or give them another tool first")));
    }
    job.tools.retain(|t| t.id != id);
    store(s, job, cmd)?;
    Ok(json!({"deleted": id}))
}

// ------------------------------------------------------------------------------------- setups

fn setup_set(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "manufacture.setup.set";
    let mut m = object(p, cmd)?.clone();
    let mut job = job_of(s);
    let id = id_of(&m, job.setups.iter().map(|x| x.id), cmd)?;
    let existing = job.setup(id).cloned();
    if existing.is_none() && !m.contains_key("name") {
        m.insert("name".into(), json!(format!("Setup {id}")));
    }
    // `plane` and `origin` are shorthands for the frame.
    let (plane, origin) = (m.remove("plane"), m.remove("origin"));
    if plane.is_some() || origin.is_some() {
        if m.contains_key("frame") {
            return Err(bad(cmd, "give `frame`, or `plane` and `origin`, not both"));
        }
        let mut frame = match &plane {
            Some(Value::String(n)) => Plane::named(n).ok_or_else(|| bad(cmd, "`plane` is XY, XZ or YZ"))?,
            Some(_) => return Err(bad(cmd, "`plane` is XY, XZ or YZ")),
            None => existing.as_ref().map_or(Plane::XY, |e| e.frame),
        };
        if let Some(o) = origin {
            frame.origin = serde_json::from_value::<Vec3>(o).map_err(|_| bad(cmd, "`origin` is [x, y, z]"))?;
        }
        m.insert("frame".into(), to_json(&frame, cmd)?);
    }
    match m.get("machine") {
        // A null clears it: the patch writes null, which reads as no machine.
        None | Some(Value::Null) => {}
        Some(Value::String(name)) => {
            if post::Machine::builtin(name).is_none() {
                return Err(bad(
                    cmd,
                    format!("there is no built-in machine `{}`: use one of {}", post::plain(name), post::Machine::BUILTIN.join(", ")),
                ));
            }
        }
        Some(_) => return Err(bad(cmd, "`machine` is a built-in machine's name, or null for the default")),
    }
    let setup: mf::Setup = patched(existing.as_ref(), id, &m, cmd)?;
    setup.validate().map_err(|e| bad(cmd, e.to_string()))?;
    upsert(&mut job.setups, setup.clone(), |x| x.id == id);
    store(s, job, cmd)?;
    Ok(json!({"setup": to_json(&setup, cmd)?, "created": existing.is_none()}))
}

fn setup_delete(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "manufacture.setup.delete";
    let id = required_id(p, "id", cmd)?;
    let mut job = job_of(s);
    if job.setup(id).is_none() {
        return Err(bad(cmd, format!("there is no setup {id}")));
    }
    let users: Vec<u32> = job.operations.iter().filter(|o| o.setup == id).map(|o| o.id).collect();
    if !users.is_empty() {
        return Err(bad(cmd, format!("setup {id} holds operations {users:?}: delete them first")));
    }
    job.setups.retain(|x| x.id != id);
    store(s, job, cmd)?;
    Ok(json!({"deleted": id}))
}

// --------------------------------------------------------------------------------- operations

/// A sketch given by name becomes its id, wherever an operation names one.
fn resolve_sketch_names(s: &Session, m: &mut Map<String, Value>, cmd: &str) -> Result<()> {
    let Some(Value::Object(kind)) = m.get_mut("kind") else { return Ok(()) };
    for key in ["source", "points"] {
        if let Some(Value::Object(inner)) = kind.get_mut(key)
            && let Some(v) = inner.get_mut("sketch")
            && v.is_string()
        {
            let id = sketch_id(s, Some(v), cmd, "sketch")?;
            *v = json!(id);
        }
    }
    Ok(())
}

fn operation_sketch(op: &mf::Operation) -> Option<u64> {
    match &op.kind {
        mf::OpKind::Contour { source, .. } | mf::OpKind::Pocket { source, .. } => Some(source.sketch),
        mf::OpKind::Drill { points: mf::DrillPoints::Sketch { sketch, .. }, .. } => Some(*sketch),
        mf::OpKind::Face { .. } | mf::OpKind::Drill { .. } => None,
    }
}

fn operation_set(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "manufacture.operation.set";
    let mut m = object(p, cmd)?.clone();
    resolve_sketch_names(s, &mut m, cmd)?;
    let mut job = job_of(s);
    let id = id_of(&m, job.operations.iter().map(|x| x.id), cmd)?;
    let existing = job.operation(id).cloned();
    if let Some(e) = existing.as_ref().filter(|e| e.locked && m.get("locked") != Some(&json!(false)))
        && let Some(k) = m.keys().find(|k| !matches!(k.as_str(), "id" | "name" | "locked" | "suppressed"))
    {
        return Err(bad(cmd, format!("operation {} is locked: unlock it (`locked`: false) to change `{k}`", e.id)));
    }
    if existing.is_none() {
        // A new operation starts from its tool's library data where it gives no value.
        let tool = m.get("tool").and_then(Value::as_u64).and_then(|t| u32::try_from(t).ok()).and_then(|t| job.tool(t)).cloned();
        if let Some(t) = &tool {
            let c = t.cutting;
            for (key, value) in [("spindle_rpm", c.spindle_rpm), ("feed", c.feed), ("plunge_feed", c.plunge_feed), ("stepdown", c.stepdown)] {
                if let Some(v) = value {
                    m.entry(key).or_insert_with(|| json!(v));
                }
            }
            if let (Some(v), Some(Value::Object(kind))) = (c.stepover, m.get_mut("kind"))
                && matches!(kind.get("type").and_then(Value::as_str), Some("face" | "pocket"))
            {
                kind.entry("stepover").or_insert_with(|| json!(v));
            }
        }
        if !m.contains_key("name") {
            let kind = m.get("kind").and_then(|k| k.get("type")).and_then(Value::as_str).unwrap_or("operation");
            let kind: String = kind.chars().filter(char::is_ascii_alphanumeric).take(16).collect();
            m.insert("name".into(), json!(format!("{kind} {id}")));
        }
        if !m.contains_key("stepdown") {
            let tool = m.get("tool").and_then(Value::as_u64).and_then(|t| u32::try_from(t).ok()).and_then(|t| job.tool(t));
            if let Some(t) = tool {
                m.insert("stepdown".into(), json!((t.diameter * 0.5).max(0.1)));
            }
        }
    }
    let op: mf::Operation = patched(existing.as_ref(), id, &m, cmd)?;
    if let Some(sk) = operation_sketch(&op)
        && !matches!(s.doc.feature(sk).map(|f| &f.kind), Some(FeatureKind::Sketch { .. }))
    {
        return Err(bad(cmd, format!("there is no sketch {sk}")));
    }
    upsert(&mut job.operations, op.clone(), |x| x.id == id);
    store(s, job, cmd)?;
    Ok(json!({"operation": to_json(&op, cmd)?, "created": existing.is_none()}))
}

fn operation_delete(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "manufacture.operation.delete";
    let id = required_id(p, "id", cmd)?;
    let mut job = job_of(s);
    if job.operation(id).is_none() {
        return Err(bad(cmd, format!("there is no operation {id}")));
    }
    job.operations.retain(|x| x.id != id);
    store(s, job, cmd)?;
    Ok(json!({"deleted": id}))
}

// ------------------------------------------------------------------------------------ planning

/// What an operation cuts, from its sketch, in the setup's work coordinates.
fn geometry(s: &Session, setup: &mf::Setup, op: &mf::Operation, cmd: &str) -> Result<mf::Geometry> {
    let (sketch, profiles, drilling) = match &op.kind {
        mf::OpKind::Contour { source, .. } | mf::OpKind::Pocket { source, .. } => (source.sketch, &source.profiles, false),
        mf::OpKind::Drill { points: mf::DrillPoints::Sketch { sketch, profiles }, .. } => (*sketch, profiles, true),
        mf::OpKind::Face { .. } | mf::OpKind::Drill { .. } => return Ok(mf::Geometry::default()),
    };
    let st = s.model.state();
    let solved = st.sketch(sketch).ok_or_else(|| bad(cmd, format!("sketch {sketch} is not evaluated (is it after the timeline marker?)")))?;
    let selection = if profiles.is_empty() { ProfileSel::All } else { ProfileSel::Indices { indices: profiles.clone() } };
    let regions = select_profiles(solved, &selection).map_err(|e| bad(cmd, format!("operation {}: {e}", op.id)))?;
    let mut mapped = Vec::with_capacity(regions.len());
    for r in &regions {
        mapped.push(mf::region_to_work(r, &solved.plane, setup).map_err(|e| bad(cmd, format!("operation {}: {e}", op.id)))?.0);
    }
    if drilling {
        let sites = mf::circle_sites(&mapped);
        if sites.is_empty() {
            return Err(bad(cmd, format!("operation {}: the sketch has no circular profile to drill (draw circles, or give points)", op.id)));
        }
        return Ok(mf::Geometry { regions: Vec::new(), sites });
    }
    Ok(mf::Geometry { regions: mapped, sites: Vec::new() })
}

/// One operation planned: its tool, setup and plan.
struct Planned<'a> {
    op: &'a mf::Operation,
    tool: &'a mf::Tool,
    setup: &'a mf::Setup,
    plan: mf::Plan,
}

fn plan_operation<'a>(s: &Session, job: &'a mf::Job, id: u32, tol: f64, cmd: &str) -> Result<Planned<'a>> {
    let op = job.operation(id).ok_or_else(|| bad(cmd, format!("there is no operation {id}")))?;
    let tool = job.tool(op.tool).ok_or_else(|| bad(cmd, format!("operation {id} uses tool {}, which is not in the library", op.tool)))?;
    let setup = job.setup(op.setup).ok_or_else(|| bad(cmd, format!("operation {id} is in setup {}, which does not exist", op.setup)))?;
    let geometry = geometry(s, setup, op, cmd)?;
    let plan = mf::plan(setup, tool, op, &geometry, tol).map_err(|e| bad(cmd, format!("operation {id}: {e}")))?;
    Ok(Planned { op, tool, setup, plan })
}

/// Everything planning one operation needs, copied out of the session, so the plan can run on
/// another thread (it can take a while) while the window carries on.
#[derive(Clone, Debug)]
pub struct PlanInputs {
    /// The operation's setup.
    pub setup: mf::Setup,
    /// Its tool.
    pub tool: mf::Tool,
    /// The operation.
    pub operation: mf::Operation,
    /// What it cuts, in work coordinates.
    pub geometry: mf::Geometry,
    /// Chord error of curves (mm).
    pub tolerance: f64,
}

impl PlanInputs {
    /// Plans the toolpath. Needs no session.
    pub fn run(&self) -> mf::Result<mf::Plan> {
        mf::plan(&self.setup, &self.tool, &self.operation, &self.geometry, self.tolerance)
    }
}

/// What planning operation `operation` needs, read from the session (cheap: the sketch is
/// already evaluated). `tolerance` is the chord error of curves (mm, 0.0001 to 1).
pub fn plan_inputs(s: &Session, operation: u32, tolerance: f64) -> Result<PlanInputs> {
    let cmd = "manufacture.toolpath";
    if !(tolerance.is_finite() && (1e-4..=1.0).contains(&tolerance)) {
        return Err(bad(cmd, "the tolerance is between 0.0001 and 1 mm"));
    }
    let job = &*s.doc.manufacture;
    let op = job.operation(operation).ok_or_else(|| bad(cmd, format!("there is no operation {operation}")))?;
    let tool = job.tool(op.tool).ok_or_else(|| bad(cmd, format!("operation {operation} uses tool {}, which is not in the library", op.tool)))?;
    let setup = job.setup(op.setup).ok_or_else(|| bad(cmd, format!("operation {operation} is in setup {}, which does not exist", op.setup)))?;
    let geometry = geometry(s, setup, op, cmd)?;
    Ok(PlanInputs { setup: setup.clone(), tool: tool.clone(), operation: op.clone(), geometry, tolerance })
}

fn toolpath(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "manufacture.toolpath";
    let id = required_id(p, "operation", cmd)?;
    let tol = tolerance(p, "tolerance", cmd)?;
    let job = s.doc.manufacture.clone();
    let planned = plan_operation(s, &job, id, tol, cmd)?;
    let rapid = match p.get("rapid_rate") {
        None | Some(Value::Null) => 10_000.0,
        Some(v) => v
            .as_f64()
            .filter(|r| r.is_finite() && *r > 0.0 && *r <= 1.0e6)
            .ok_or_else(|| bad(cmd, "`rapid_rate` is above 0 and at most 1000000 mm/min"))?,
    };
    let path = &planned.plan.toolpath;
    let stats = path.stats(Vec3::new(0.0, 0.0, planned.setup.clearance), rapid);
    let mut out = json!({
        "operation": id,
        "kind": planned.op.kind.label(),
        "moves": path.moves.len(),
        "stats": to_json(&stats, cmd)?,
        "warnings": planned.plan.warnings,
    });
    if p.get("moves").and_then(Value::as_bool).unwrap_or(false) {
        let limit = match p.get("limit") {
            None | Some(Value::Null) => MAX_LISTED_MOVES,
            Some(v) => v
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .filter(|n| (1..=MAX_LISTED_MOVES_HARD).contains(n))
                .ok_or_else(|| bad(cmd, format!("`limit` is 1 to {MAX_LISTED_MOVES_HARD}")))?,
        };
        // Drilling cycles spelled out, as the simulation numbers its steps.
        let moves = if p.get("expanded").and_then(Value::as_bool).unwrap_or(false) { path.expanded() } else { path.moves.clone() };
        let listed: Vec<_> = moves.iter().take(limit).collect();
        out["toolpath"] = to_json(&listed, cmd)?;
        out["toolpath_truncated"] = json!(moves.len() > listed.len());
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------- post

fn machines(_s: &mut Session, _p: &Value) -> Result<Value> {
    let cmd = "manufacture.machines";
    let machines = post::Machine::BUILTIN
        .iter()
        .filter_map(|n| post::Machine::builtin(n).map(|m| (n, m)))
        .map(|(n, m)| Ok(json!({"name": n, "definition": to_json(&m, cmd)?})))
        .collect::<Result<Vec<_>>>()?;
    let posts = post::Post::BUILTIN
        .iter()
        .filter_map(|n| post::Post::builtin(n).map(|p| (n, p)))
        .map(|(n, p)| Ok(json!({"name": n, "file": to_json(&p, cmd)?})))
        .collect::<Result<Vec<_>>>()?;
    Ok(json!({"machines": machines, "posts": posts}))
}

/// The machine a request names, and the post it writes with.
fn machine_and_post(p: &Value, cmd: &str) -> Result<(post::Machine, post::Post)> {
    let machine = match p.get("machine") {
        None | Some(Value::Null) => post::Machine::builtin(DEFAULT_MACHINE).ok_or_else(|| bad(cmd, "the default machine is missing"))?,
        Some(Value::String(name)) => post::Machine::builtin(name).ok_or_else(|| {
            bad(cmd, format!("there is no built-in machine `{}`: use one of {}", post::plain(name), post::Machine::BUILTIN.join(", ")))
        })?,
        Some(v @ Value::Object(_)) => {
            let m: post::Machine = serde_json::from_value(v.clone()).map_err(|e| bad(cmd, format!("`machine`: {e}")))?;
            m.validate().map_err(|e| bad(cmd, format!("`machine`: {e}")))?;
            m
        }
        Some(_) => return Err(bad(cmd, "`machine` is a built-in machine's name or a machine definition")),
    };
    let post_file = match p.get("post") {
        None | Some(Value::Null) => post::Post::builtin(&machine.post).ok_or_else(|| {
            bad(
                cmd,
                format!(
                    "machine `{}` names post `{}`, which is not built in: give its post file as `post`",
                    post::plain(&machine.name),
                    post::plain(&machine.post)
                ),
            )
        })?,
        Some(v @ Value::Object(_)) => {
            let f: post::Post = serde_json::from_value(v.clone()).map_err(|e| bad(cmd, format!("`post`: {e}")))?;
            f.validate().map_err(|e| bad(cmd, format!("`post`: {e}")))?;
            f
        }
        Some(_) => return Err(bad(cmd, "`post` is a post file object")),
    };
    Ok((machine, post_file))
}

fn post_program(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "manufacture.post";
    object(p, cmd)?;
    let tol = tolerance(p, "tolerance", cmd)?;
    let job = s.doc.manufacture.clone();
    let ids = operation_ids(p, job.operations.iter().filter(|o| !o.suppressed).map(|o| o.id), cmd)?;
    // With no machine given, the setup of the first operation names it.
    let mut p = p.clone();
    if p.get("machine").is_none_or(Value::is_null)
        && let Some(name) = ids.first().and_then(|id| job.operation(*id)).and_then(|o| job.setup(o.setup)).and_then(|x| x.machine.clone())
        && let Value::Object(map) = &mut p
    {
        map.insert("machine".into(), json!(name));
    }
    let p = &p;
    let (machine, post_file) = machine_and_post(p, cmd)?;
    if ids.is_empty() {
        return Err(bad(cmd, "the job has no operations to post"));
    }
    let name = match p.get("program_name") {
        None | Some(Value::Null) => s.doc.name.chars().take(64).collect(),
        Some(n) => n
            .as_str()
            .filter(|n| n.len() <= MAX_PROGRAM_NAME)
            .ok_or_else(|| bad(cmd, format!("`program_name` is text of at most {MAX_PROGRAM_NAME} bytes")))?
            .to_string(),
    };
    let number = match p.get("program_number") {
        None | Some(Value::Null) => 1001,
        Some(n) => n
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| *n <= post::MAX_PROGRAM_NUMBER)
            .ok_or_else(|| bad(cmd, "`program_number` is 0 to 99999"))?,
    };
    let mut warnings = Vec::new();
    let mut operations = Vec::with_capacity(ids.len());
    for id in &ids {
        let planned = plan_operation(s, &job, *id, tol, cmd)?;
        warnings.extend(planned.plan.warnings.iter().map(|w| format!("operation {id}: {w}")));
        operations.push(post::ProgramOp {
            name: planned.op.name.clone(),
            tool: planned.tool.clone(),
            spindle_rpm: planned.op.spindle_rpm,
            coolant: planned.op.coolant,
            work_offset: planned.setup.work_offset.number(),
            clearance: planned.setup.clearance,
            path: planned.plan.toolpath,
        });
    }
    let program = post::Program { name, number, operations };
    let posted = post::post(&program, &machine, &post_file).map_err(|e| bad(cmd, e.to_string()))?;
    warnings.extend(posted.warnings.iter().cloned());
    let mut out = json!({
        "machine": machine.name,
        "post": post_file.name,
        "extension": posted.extension,
        "operations": ids,
        "lines": posted.text.lines().count(),
        "bytes": posted.text.len(),
        "warnings": warnings,
        "readback": to_json(&posted.readback, cmd)?,
        "minutes": posted.minutes,
    });
    // For following the program along a simulation: the line each step of it runs from.
    if p.get("map_steps").and_then(Value::as_bool).unwrap_or(false) {
        out["step_lines"] = json!(posted.step_lines);
    }
    match p.get("path") {
        Some(Value::String(path)) => {
            if path.is_empty() || path.len() > 4096 || path.chars().any(char::is_control) {
                return Err(bad(cmd, "`path` must be a file path of at most 4096 characters"));
            }
            solidcraft_io::vfs::check(path).map_err(|e| bad(cmd, e.to_string()))?;
            let target = std::path::Path::new(path);
            let overwrite = p.get("overwrite").and_then(Value::as_bool).unwrap_or(false);
            let written = if overwrite {
                solidcraft_io::write_atomic(target, posted.text.as_bytes(), false)
            } else {
                solidcraft_io::safe_write::create_atomic(target, posted.text.as_bytes())
            };
            written.map_err(|e| bad(cmd, format!("could not write the program: {e}")))?;
            out["path"] = json!(path);
        }
        None | Some(Value::Null) => {
            if posted.text.len() > MAX_INLINE_GCODE {
                return Err(bad(cmd, format!("the program is {} bytes: give a `path` to write it to a file", posted.text.len())));
            }
            out["gcode"] = json!(posted.text);
        }
        Some(_) => return Err(bad(cmd, "`path` must be text")),
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------- simulation

/// A run of a setup's operations to watch: the stock being cut away step by step.
pub struct WatchRun {
    /// Steps the stock through the toolpaths.
    pub runner: manufacture_geom::Runner,
    /// Work coordinates to model coordinates: origin and the X, Y and Z axes.
    pub frame: [Vec3; 4],
    /// The setup's stock, in work coordinates.
    pub stock: mf::Stock,
    /// The setup.
    pub setup: u32,
    /// Spindle speed of each operation of the runner (rev/min).
    pub rpm: Vec<f64>,
}

/// The setup a request names (`setup`), or the first.
fn setup_of<'a>(job: &'a mf::Job, setup: Option<u32>, cmd: &str) -> Result<&'a mf::Setup> {
    let id = match setup {
        Some(id) => id,
        None => job.setups.first().map(|x| x.id).ok_or_else(|| bad(cmd, "the job has no setup"))?,
    };
    job.setup(id).ok_or_else(|| bad(cmd, format!("there is no setup {id}")))
}

/// Plans the operations of a setup (the first one when `setup` is `None`) and sets up its stock
/// to be cut on cells of about `cell` mm. Does not change the design.
pub fn watch_run(s: &mut Session, setup: Option<u32>, cell: f64, rapid_rate: f64) -> Result<WatchRun> {
    let cmd = "manufacture.simulate";
    let job = s.doc.manufacture.clone();
    let setup = setup_of(&job, setup, cmd)?;
    let stock = setup.stock.ok_or_else(|| bad(cmd, format!("setup {} has no stock: give it `stock` {{min, max}} to simulate", setup.id)))?;
    let ids: Vec<u32> = job.operations.iter().filter(|o| o.setup == setup.id && !o.suppressed).map(|o| o.id).collect();
    if ids.is_empty() {
        return Err(bad(cmd, format!("setup {} has no operations to simulate", setup.id)));
    }
    let planned = ids.iter().map(|id| plan_operation(s, &job, *id, mf::DEFAULT_TOLERANCE, cmd)).collect::<Result<Vec<_>>>()?;
    let ops: Vec<manufacture_geom::SimOp> =
        planned.iter().map(|p| manufacture_geom::SimOp { operation: p.op.id, tool: p.tool, toolpath: &p.plan.toolpath }).collect();
    let runner = manufacture_geom::Runner::new(&stock, &ops, cell, setup.clearance, rapid_rate).map_err(|e| bad(cmd, e.to_string()))?;
    Ok(WatchRun {
        runner,
        frame: [setup.frame.origin, setup.frame.x, setup.frame.y, setup.tool_axis()],
        stock,
        setup: setup.id,
        rpm: planned.iter().map(|p| p.op.spindle_rpm).collect(),
    })
}

/// The model's bodies (all, or those named) as triangles in the setup's work coordinates. The
/// simulation checks the tool against them; their display meshes are close enough for a
/// preview of what the cutter would hit.
fn part_triangles(s: &Session, setup: &mf::Setup, names: Option<&[String]>, cmd: &str) -> Result<Vec<[Vec3; 3]>> {
    let world = s.world_state()?;
    let mut triangles: Vec<[Vec3; 3]> = Vec::new();
    for body in &world.bodies {
        if names.is_some_and(|n| !n.contains(&body.name)) {
            continue;
        }
        manufacture_geom::frame::mesh_to_local(&setup.frame, &body.mesh(), &mut triangles, MAX_PART_TRIANGLES)
            .map_err(|e| bad(cmd, format!("{e}; pick `bodies` or use `part: false`")))?;
    }
    Ok(triangles)
}

fn stock_model(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "manufacture.stock";
    object(p, cmd)?;
    let job = s.doc.manufacture.clone();
    let setup_id = match p.get("setup") {
        None | Some(Value::Null) => None,
        Some(v) => Some(number_id(v, "setup", cmd)?),
    };
    let setup = setup_of(&job, setup_id, cmd)?;
    let stock = setup.stock.ok_or_else(|| bad(cmd, format!("setup {} has no stock: give it `stock` {{min, max}}", setup.id)))?;
    let in_setup: Vec<&mf::Operation> = job.operations.iter().filter(|o| o.setup == setup.id).collect();
    let upto = match p.get("after") {
        None | Some(Value::Null) => in_setup.len(),
        Some(v) => {
            let id =
                v.as_u64().and_then(|n| u32::try_from(n).ok()).ok_or_else(|| bad(cmd, "`after` is an operation number, or 0 for the raw stock"))?;
            if id == 0 {
                0
            } else {
                in_setup
                    .iter()
                    .position(|o| o.id == id)
                    .map(|i| i + 1)
                    .ok_or_else(|| bad(cmd, format!("operation {id} is not in setup {}", setup.id)))?
            }
        }
    };
    let cell = match p.get("resolution") {
        None | Some(Value::Null) => 1.0,
        Some(v) => v
            .as_f64()
            .filter(|r| r.is_finite() && (manufacture_geom::sim::MIN_CELL..=100.0).contains(r))
            .ok_or_else(|| bad(cmd, "`resolution` is between 0.01 and 100 mm"))?,
    };
    let ids: Vec<u32> = in_setup.iter().take(upto).filter(|o| !o.suppressed).map(|o| o.id).collect();
    let planned = ids.iter().map(|id| plan_operation(s, &job, *id, mf::DEFAULT_TOLERANCE, cmd)).collect::<Result<Vec<_>>>()?;
    let ops: Vec<manufacture_geom::SimOp> =
        planned.iter().map(|pl| manufacture_geom::SimOp { operation: pl.op.id, tool: pl.tool, toolpath: &pl.plan.toolpath }).collect();
    let (grid, after) = manufacture_geom::stock_after_operations(&stock, &ops, cell, setup.clearance).map_err(|e| bad(cmd, e.to_string()))?;
    let heights = after.last().cloned().unwrap_or_else(|| vec![stock.max[2] as f32; grid.cells()]);
    let mesh = manufacture_geom::height_mesh(&grid, &heights, stock.min[2]).map_err(|e| bad(cmd, e.to_string()))?;
    let full = (stock.max[0] - stock.min[0]) * (stock.max[1] - stock.min[1]) * (stock.max[2] - stock.min[2]);
    let left = mesh.volume();
    let mut out = json!({
        "setup": setup.id,
        "operations": ids,
        "grid": to_json(&grid, cmd)?,
        "volumes": {"stock": full, "left": left, "removed": (full - left).max(0.0)},
        "triangles": mesh.len(),
    });
    if let Some(n) = p.get("surface").and_then(Value::as_u64).filter(|n| *n > 0) {
        let sim = manufacture_geom::Surface::of(&grid, &heights, usize::try_from(n).unwrap_or(usize::MAX).min(250_000));
        out["surface"] = to_json(&sim, cmd)?;
    }
    Ok(out)
}

fn simulate(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "manufacture.simulate";
    object(p, cmd)?;
    let job = s.doc.manufacture.clone();
    let setup_id = match p.get("setup") {
        None | Some(Value::Null) => None,
        Some(v) => Some(number_id(v, "setup", cmd)?),
    };
    let setup = setup_of(&job, setup_id, cmd)?;
    let stock = setup.stock.ok_or_else(|| bad(cmd, format!("setup {} has no stock: give it `stock` {{min, max}} to simulate", setup.id)))?;
    let ids = operation_ids(p, job.operations.iter().filter(|o| o.setup == setup.id && !o.suppressed).map(|o| o.id), cmd)?;
    if ids.is_empty() {
        return Err(bad(cmd, format!("setup {} has no operations to simulate", setup.id)));
    }
    let chord = tolerance(p, "tolerance_chord", cmd)?;
    let mut planned = Vec::with_capacity(ids.len());
    for id in &ids {
        let pl = plan_operation(s, &job, *id, chord, cmd)?;
        if pl.op.setup != setup.id {
            return Err(bad(cmd, format!("operation {id} is in setup {}, not {}", pl.op.setup, setup.id)));
        }
        planned.push(pl);
    }
    let cell = match p.get("resolution") {
        None | Some(Value::Null) => 0.5,
        Some(v) => v
            .as_f64()
            .filter(|r| r.is_finite() && (manufacture_geom::sim::MIN_CELL..=100.0).contains(r))
            .ok_or_else(|| bad(cmd, "`resolution` is between 0.01 and 100 mm"))?,
    };
    let tolerance = match p.get("tolerance") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_f64().filter(|t| t.is_finite()).ok_or_else(|| bad(cmd, "`tolerance` must be a number"))?),
    };
    let until = match p.get("until") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or_else(|| bad(cmd, "`until` is a step number"))?),
    };
    let grid = manufacture_geom::Grid::new(&stock, cell).map_err(|e| bad(cmd, e.to_string()))?;
    let part = if p.get("part").and_then(Value::as_bool).unwrap_or(true) {
        let names: Option<Vec<String>> = match p.get("bodies") {
            None | Some(Value::Null) => None,
            Some(Value::Array(a)) => {
                Some(a.iter().map(|v| v.as_str().map(str::to_owned).ok_or_else(|| bad(cmd, "`bodies` is a list of names"))).collect::<Result<_>>()?)
            }
            Some(_) => return Err(bad(cmd, "`bodies` is a list of names")),
        };
        let triangles = part_triangles(s, setup, names.as_deref(), cmd)?;
        Some(manufacture_geom::Part::from_triangles(&grid, triangles).map_err(|e| bad(cmd, e.to_string()))?)
    } else {
        None
    };
    let ops: Vec<manufacture_geom::SimOp> =
        planned.iter().map(|pl| manufacture_geom::SimOp { operation: pl.op.id, tool: pl.tool, toolpath: &pl.plan.toolpath }).collect();
    let options = manufacture_geom::SimOptions { cell, tolerance, until, clearance: setup.clearance };
    let sim = manufacture_geom::simulate(&stock, part.as_ref(), &ops, &options).map_err(|e| bad(cmd, e.to_string()))?;
    let collisions: Vec<Value> =
        sim.collisions.iter().map(|c| json!({"operation": c.operation, "step": c.step, "kind": c.kind, "at": c.at, "depth": c.depth})).collect();
    let mut out = json!({
        "setup": setup.id,
        "frame": {"origin": setup.frame.origin, "x": setup.frame.x, "y": setup.frame.y, "z": setup.tool_axis()},
        "stock": {"min": stock.min, "max": stock.max},
        "grid": to_json(&sim.grid, cmd)?,
        "steps": sim.steps,
        "total_steps": sim.total_steps,
        "operations": sim.starts.iter().map(|(o, st)| json!({"operation": o, "first_step": st})).collect::<Vec<_>>(),
        "volumes": to_json(&sim.volumes, cmd)?,
        "counts": {"gouge": sim.counts[0], "shank": sim.counts[1], "rapid": sim.counts[2], "floor": sim.counts[3]},
        "collisions": collisions,
        "open_cells": sim.open_cells,
        "tolerance": sim.tolerance,
    });
    if let Some(n) = p.get("surface").and_then(Value::as_u64).filter(|n| *n > 0) {
        out["surface"] = to_json(&sim.surface(usize::try_from(n).unwrap_or(usize::MAX).min(250_000)), cmd)?;
    }
    Ok(out)
}
