//! Contracts and result types for crates/engine-manufacture (`manufacture.*`): the design's
//! manufacturing job, its toolpaths, the G-code a machine runs, and the machining simulation
//! (docs/manufacture.md). Tools, setups and operations are given and returned as the objects
//! the design saves under `manufacture`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A tool's shape and use.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ToolKindParam {
    /// Flat end mill.
    FlatEndMill,
    /// Ball end mill.
    BallEndMill,
    /// Bull nose end mill (`corner_radius`).
    BullNoseEndMill,
    /// Twist drill (drill operations).
    Drill,
    /// Spot drill (drill operations).
    SpotDrill,
    /// Reamer (drill operations).
    Reamer,
    /// Shell mill.
    ShellMill,
    /// Face mill.
    FaceMill,
}

/// Show the design's manufacturing job: tool library, setups and operations.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct JobParams {}

/// The design's manufacturing job.
#[derive(Debug, Serialize, JsonSchema)]
pub struct JobResult {
    /// The tool library: `{id, name, kind, diameter, flutes, corner_radius, tip_angle, flute_length?, shank_diameter?}`.
    #[serde(default)]
    pub tools: Vec<Value>,
    /// The setups: `{id, name, frame, work_offset ("G54" to "G59"), stock?, clearance}`.
    #[serde(default)]
    pub setups: Vec<Value>,
    /// The operations: `{id, name, setup, tool, kind, top, bottom, retract, stepdown, spindle_rpm, feed, plunge_feed, coolant}`.
    #[serde(default)]
    pub operations: Vec<Value>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Add a tool to the design's tool library, or change one. Only the fields given change.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ToolSetParams {
    /// Tool number, the controller's `T` and `H`: 1 or more. Default: a new tool, numbered one past the highest.
    #[serde(default)]
    pub id: Option<u32>,
    /// Name shown in lists. Default for a new tool: `Tool <id>`.
    #[serde(default)]
    pub name: Option<String>,
    /// Shape and use. Drills, spot drills and reamers drill; the others mill. Default for a new tool: flat end mill.
    #[serde(default)]
    pub kind: Option<ToolKindParam>,
    /// Cutting diameter (mm, above 0, at most 500). Required for a new tool.
    #[serde(default)]
    pub diameter: Option<f64>,
    /// Cutting edges (1 to 16). Default for a new tool: the kind's usual number.
    #[serde(default)]
    pub flutes: Option<u32>,
    /// Corner radius of a bull nose mill (mm, at most half the diameter). Default: 0.
    #[serde(default)]
    pub corner_radius: Option<f64>,
    /// Point angle of a drill (degrees, between 0 and 180). Default for a new tool: 118, 90 for a spot drill.
    #[serde(default)]
    pub tip_angle: Option<f64>,
    /// Length of the cutting flutes from the tip (mm); the simulation reports the shank above it touching stock or the part. Default: the whole tool cuts.
    #[serde(default)]
    pub flute_length: Option<f64>,
    /// Shank diameter (mm). Default: the cutting diameter.
    #[serde(default)]
    pub shank_diameter: Option<f64>,
    /// The library's cutting data for the tool, `{spindle_rpm?, feed?, plunge_feed?, stepdown?, stepover?}` (rev/min, mm/min, mm, and stepover as a fraction of the diameter); a new operation with the tool starts from it. The keys given change, a null clears one, and the others stay.
    #[serde(default)]
    pub cutting: Option<Value>,
}

/// The tool as stored.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToolSetResult {
    /// The tool, as `manufacture.job` lists it.
    pub tool: Value,
    /// Whether the tool is new.
    pub created: bool,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Delete a tool, setup or operation by number. A tool or setup an operation still uses is refused.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct DeleteParams {
    /// Its number.
    pub id: u32,
}

/// What was deleted.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DeleteResult {
    /// The number deleted.
    pub deleted: u32,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Add a setup (a work frame, work offset, stock and clearance height), or change one. Only the fields given change.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SetupSetParams {
    /// Setup number, 1 or more. Default: a new setup, numbered one past the highest.
    #[serde(default)]
    pub id: Option<u32>,
    /// Name shown in lists. Default for a new setup: `Setup <id>`.
    #[serde(default)]
    pub name: Option<String>,
    /// The work frame's plane: `XY`, `XZ` or `YZ`; its normal is the tool axis. Not with `frame`.
    #[serde(default)]
    pub plane: Option<String>,
    /// The work frame's origin in model space `[x, y, z]` (mm), the program's zero. Not with `frame`.
    #[serde(default)]
    pub origin: Option<[f64; 3]>,
    /// A full work frame `{origin, x_dir, y_dir}` in model space (unit vectors); x_dir × y_dir is the tool axis. Not with `plane` or `origin`.
    #[serde(default)]
    pub frame: Option<Value>,
    /// Work offset: 54 to 59, or `"G54"` to `"G59"`. Default for a new setup: G54.
    #[serde(default)]
    pub work_offset: Option<Value>,
    /// Stock `{min: [x, y, z], max: [x, y, z]}` in work coordinates (mm); the simulation cuts it.
    #[serde(default)]
    pub stock: Option<Value>,
    /// Work Z the tool travels at between features (mm). Default for a new setup: 10.
    #[serde(default)]
    pub clearance: Option<f64>,
    /// The built-in machine the setup runs on, by name (see `manufacture.machines`); posting and simulating use it. Null: the default machine.
    #[serde(default)]
    pub machine: Option<Value>,
}

/// The setup as stored.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SetupSetResult {
    /// The setup, as `manufacture.job` lists it.
    pub setup: Value,
    /// Whether the setup is new.
    pub created: bool,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Add an operation (face, contour, pocket or drill), or change one. Only the fields given change; it is checked against its tool and setup.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct OperationSetParams {
    /// Operation number, 1 or more. Default: a new operation, numbered one past the highest.
    #[serde(default)]
    pub id: Option<u32>,
    /// Name shown in lists. Default for a new operation: its kind and number.
    #[serde(default)]
    pub name: Option<String>,
    /// The setup it runs in. Required for a new operation.
    #[serde(default)]
    pub setup: Option<u32>,
    /// The tool it cuts with. Required for a new operation.
    #[serde(default)]
    pub tool: Option<u32>,
    /// What it does: `{type: face, margin?, stepover?}`, `{type: contour, source: {sketch, profiles?}, side?: outside|inside|on,
    /// direction?: climb|conventional, allowance?, entry?: plunge|ramp|helical, ramp_angle?, helix_angle?, helix_diameter?}`,
    /// `{type: pocket, source, direction?, stepover?, allowance?, finish?, entry?, ramp_angle?, helix_angle?, helix_diameter?}` or
    /// `{type: drill, points: {from: sketch, sketch, profiles?} | {from: points, points: [[x, y]]}, peck?, dwell?}`. A sketch may be
    /// given by id or name. Stepovers are fractions of the tool diameter. Required for a new operation.
    #[serde(default)]
    pub kind: Option<Value>,
    /// Work Z of the surface (mm). Required for a new operation.
    #[serde(default)]
    pub top: Option<f64>,
    /// Work Z of the deepest cut (mm). Required for a new operation.
    #[serde(default)]
    pub bottom: Option<f64>,
    /// Feed plane above `top` (mm). Default: 2.
    #[serde(default)]
    pub retract: Option<f64>,
    /// Depth of each pass (mm). Default for a new operation: the tool's library stepdown, else half the tool diameter.
    #[serde(default)]
    pub stepdown: Option<f64>,
    /// Spindle speed (rev/min). Required for a new operation unless its tool's library data gives one.
    #[serde(default)]
    pub spindle_rpm: Option<f64>,
    /// Cutting feed (mm/min). Required for a new operation unless its tool's library data gives one.
    #[serde(default)]
    pub feed: Option<f64>,
    /// Plunge feed (mm/min); ramps and helixes run at it too. Default: half the feed for plunges, the feed for ramps.
    #[serde(default)]
    pub plunge_feed: Option<f64>,
    /// Whether flood coolant runs. Default: off.
    #[serde(default)]
    pub coolant: Option<bool>,
    /// Leave the operation out of posting and simulating. Default: off.
    #[serde(default)]
    pub suppressed: Option<bool>,
    /// Keep the operation as it is: while locked, only `locked`, `suppressed` and `name` change. Default: off.
    #[serde(default)]
    pub locked: Option<bool>,
}

/// The operation as stored.
#[derive(Debug, Serialize, JsonSchema)]
pub struct OperationSetResult {
    /// The operation, as `manufacture.job` lists it.
    pub operation: Value,
    /// Whether the operation is new.
    pub created: bool,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Plan one operation's toolpath. Does not change the design.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ToolpathParams {
    /// The operation.
    pub operation: u32,
    /// Also list the moves. Default: false.
    #[serde(default)]
    pub moves: Option<bool>,
    /// Most moves listed (1 to 200000). Default: 5000.
    #[serde(default)]
    pub limit: Option<u64>,
    /// List drilling cycles as plain moves, as the simulation numbers its steps. Default: false.
    #[serde(default)]
    pub expanded: Option<bool>,
    /// Chord error of curves (mm, 0.0001 to 1). Default: 0.005.
    #[serde(default)]
    pub tolerance: Option<f64>,
    /// Rapid rate for the time estimate (mm/min). Default: 10000.
    #[serde(default)]
    pub rapid_rate: Option<f64>,
}

/// A planned toolpath.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToolpathResult {
    /// The operation.
    pub operation: u32,
    /// Its kind: face, contour, pocket or drill.
    pub kind: String,
    /// How many moves the toolpath has, drilling cycles counted once.
    pub moves: usize,
    /// `{moves, rapid_length, feed_length, minutes, feed_minutes, min, max}`.
    pub stats: Value,
    /// What the planner could not do as asked (a helix that did not fit, a ball mill's scallops).
    pub warnings: Vec<String>,
    /// The moves (toolpath IR version 1), with `moves: true`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub toolpath: Option<Vec<Value>>,
    /// Whether `limit` cut the list short.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub toolpath_truncated: Option<bool>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// List the built-in machine definitions and post files. Does not change the design.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MachinesParams {}

/// The built-in machines and posts.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MachinesResult {
    /// `{name, definition}`: each built-in machine definition, whose limits are placeholders to copy and edit.
    pub machines: Vec<Value>,
    /// `{name, file}`: each built-in post file.
    pub posts: Vec<Value>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Write the job's operations as a program for a machine, read it back and check it. Does not change the design.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct PostParams {
    /// The machine: a built-in definition's name (`manufacture.machines`) or a machine definition object. Default: the machine of the first operation's setup, else `haas-3-axis`.
    #[serde(default)]
    pub machine: Option<Value>,
    /// A post file object to write with. Default: the built-in post the machine names.
    #[serde(default)]
    pub post: Option<Value>,
    /// The operations, in order. Default: all, in the job's order.
    #[serde(default)]
    pub operations: Option<Vec<u32>>,
    /// Program name for its first comment. Default: the design's name.
    #[serde(default)]
    pub program_name: Option<String>,
    /// Program number, the `O` word (0 to 99999). Default: 1001.
    #[serde(default)]
    pub program_number: Option<u32>,
    /// Also return `step_lines`: the program line each simulation step runs from. Default: false.
    #[serde(default)]
    pub map_steps: Option<bool>,
    /// Chord error of curves (mm, 0.0001 to 1). Default: 0.005.
    #[serde(default)]
    pub tolerance: Option<f64>,
    /// Write the program to this file instead of returning it.
    #[serde(default)]
    pub path: Option<String>,
    /// Replace an existing file at `path`. Default: false (an existing file is kept and the call fails).
    #[serde(default)]
    pub overwrite: Option<bool>,
}

/// A posted program.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PostResult {
    /// The machine definition's name.
    pub machine: String,
    /// The post file's name.
    pub post: String,
    /// File extension the post writes, without the dot.
    pub extension: String,
    /// The operations posted, in order.
    pub operations: Vec<u32>,
    /// Lines in the program.
    pub lines: usize,
    /// Size of the program (bytes).
    pub bytes: usize,
    /// Planner and machine warnings.
    pub warnings: Vec<String>,
    /// `{max_deviation, allowed, reach, cut_length, planned_cut_length, cut_minutes, planned_cut_minutes}`: the program read back against its toolpaths.
    pub readback: Value,
    /// Estimated run time on the machine (minutes), tool changes not counted.
    pub minutes: f64,
    /// With `map_steps: true`: for every simulation step, the program line (from 0) it runs from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_lines: Option<Vec<usize>>,
    /// The program, unless it was written to `path`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gcode: Option<String>,
    /// Where the program was written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Cut a setup's stock away along its toolpaths (a height map) and report collisions and volumes. Does not change the design.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SimulateParams {
    /// The setup. Default: the first.
    #[serde(default)]
    pub setup: Option<u32>,
    /// The operations, in order, all in the setup. Default: all of the setup's.
    #[serde(default)]
    pub operations: Option<Vec<u32>>,
    /// Cell size (mm, 0.01 to 100). Default: 0.5.
    #[serde(default)]
    pub resolution: Option<f64>,
    /// How deep an overlap counts as a collision (mm). Default: one cell, at least 0.05.
    #[serde(default)]
    pub tolerance: Option<f64>,
    /// Stop after this many steps.
    #[serde(default)]
    pub until: Option<u64>,
    /// Check against the model's bodies (their display meshes); false: stock only. Default: true.
    #[serde(default)]
    pub part: Option<bool>,
    /// The bodies the part is made of. Default: all.
    #[serde(default)]
    pub bodies: Option<Vec<String>>,
    /// Most cells of the cut stock's surface to return for drawing (at most 250000). Default: none.
    #[serde(default)]
    pub surface: Option<u64>,
    /// Chord error of the toolpaths' curves (mm, 0.0001 to 1). Default: 0.005.
    #[serde(default)]
    pub tolerance_chord: Option<f64>,
}

/// A simulation's report.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SimulateResult {
    /// The setup.
    pub setup: u32,
    /// Work frame in model space: `{origin, x, y, z}`.
    pub frame: Value,
    /// Stock `{min, max}` in work coordinates.
    pub stock: Value,
    /// The height map's size and cell.
    pub grid: Value,
    /// Steps run.
    pub steps: usize,
    /// Steps in all.
    pub total_steps: usize,
    /// `{operation, first_step}` for each operation.
    pub operations: Vec<Value>,
    /// Volumes removed and left over (mm³).
    pub volumes: Value,
    /// Collisions by kind: `{gouge, shank, rapid, floor}`.
    pub counts: Value,
    /// `{operation, step, kind, at, depth}` for each collision found.
    pub collisions: Vec<Value>,
    /// Cells the part's mesh left open (counted as no part).
    pub open_cells: usize,
    /// The collision depth used (mm).
    pub tolerance: f64,
    /// The cut stock's surface for drawing, with `surface`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<Value>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// The in-process stock: a setup's stock as its operations leave it, up to and including one. Does not change the design.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct StockParams {
    /// The setup. Default: the first.
    #[serde(default)]
    pub setup: Option<u32>,
    /// The stock after this operation (of the setup). Default: after the last; 0: the raw stock.
    #[serde(default)]
    pub after: Option<u32>,
    /// Cell size (mm, 0.01 to 100). Default: 1.
    #[serde(default)]
    pub resolution: Option<f64>,
    /// Most cells of the stock's surface to return for drawing (at most 250000). Default: none.
    #[serde(default)]
    pub surface: Option<u64>,
}

/// The in-process stock.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StockResult {
    /// The setup.
    pub setup: u32,
    /// The operations that cut it, in order (suppressed ones left out).
    pub operations: Vec<u32>,
    /// The height map's size and cell.
    pub grid: Value,
    /// `{stock, left, removed}` (mm³).
    pub volumes: Value,
    /// The triangles that draw it (a closed surface).
    pub triangles: usize,
    /// The stock's surface for drawing, with `surface`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<Value>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
