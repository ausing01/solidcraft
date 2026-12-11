//! The forms of the CAM interface as data: the tool library's filters and tool form, the setup
//! dialog's tabs and values, and the operation panel's tabs and operation. Each form edits what
//! a `manufacture.*` command takes, so OK only has to send [`ToolForm::params`],
//! [`SetupForm::params`] or [`OpForm::params`].

use serde_json::{Value, json};
use solidcraft_manufacture_model::{Job, Operation, Setup, Tool, ToolKind, WorkOffset};

use crate::tree::trim_number;

/// The setup dialog's tabs, in order; all can be visited in any order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SetupTab {
    #[default]
    Machine,
    Origin,
    Stock,
    Target,
    Fixtures,
}

impl SetupTab {
    pub const ALL: [SetupTab; 5] = [SetupTab::Machine, SetupTab::Origin, SetupTab::Stock, SetupTab::Target, SetupTab::Fixtures];

    pub fn label_key(self) -> &'static str {
        match self {
            SetupTab::Machine => "manufacture.setup.tab_machine",
            SetupTab::Origin => "manufacture.setup.tab_origin",
            SetupTab::Stock => "manufacture.setup.tab_stock",
            SetupTab::Target => "manufacture.setup.tab_target",
            SetupTab::Fixtures => "manufacture.setup.tab_fixtures",
        }
    }
}

/// One tool's values as typed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ToolForm {
    pub id: Option<u32>,
    pub name: String,
    pub kind: usize,
    pub diameter: f64,
    pub flutes: u32,
    pub corner_radius: f64,
    pub flute_length: f64,
    pub shank_diameter: f64,
    /// Library cutting data in [`CUTTING`]'s order; 0 = not given.
    pub cutting: [f64; 5],
}

/// The library's cutting data: its key in `cutting`, where an operation holds the value (a JSON
/// pointer), and its label.
pub const CUTTING: [(&str, &str, &str); 5] = [
    ("spindle_rpm", "/spindle_rpm", "manufacture.op.spindle"),
    ("feed", "/feed", "manufacture.op.feed"),
    ("plunge_feed", "/plunge_feed", "manufacture.op.plunge_feed"),
    ("stepdown", "/stepdown", "manufacture.op.stepdown"),
    ("stepover", "/kind/stepover", "manufacture.op.stepover"),
];

/// One of a tool's library values by its key in [`CUTTING`].
pub fn cutting_value(tool: &Tool, key: &str) -> Option<f64> {
    let c = tool.cutting;
    match key {
        "spindle_rpm" => c.spindle_rpm,
        "feed" => c.feed,
        "plunge_feed" => c.plunge_feed,
        "stepdown" => c.stepdown,
        "stepover" => c.stepover,
        _ => None,
    }
}

impl ToolForm {
    pub fn of(tool: &Tool) -> Self {
        ToolForm {
            id: Some(tool.id),
            name: tool.name.clone(),
            kind: ToolKind::ALL.iter().position(|k| *k == tool.kind).unwrap_or(0),
            diameter: tool.diameter,
            flutes: tool.flutes,
            corner_radius: tool.corner_radius,
            flute_length: tool.flute_length.unwrap_or(0.0),
            shank_diameter: tool.shank_diameter.unwrap_or(0.0),
            cutting: CUTTING.map(|(key, _, _)| cutting_value(tool, key).unwrap_or(0.0)),
        }
    }

    pub fn new_tool() -> Self {
        ToolForm { id: None, name: String::new(), kind: 0, diameter: 6.0, flutes: 2, ..Default::default() }
    }

    /// `manufacture.tool.set`'s parameters. Zero lengths are left out (not known).
    pub fn params(&self) -> Value {
        let kind = ToolKind::ALL.get(self.kind).copied().unwrap_or_default();
        let mut p = json!({
            "kind": kind,
            "diameter": self.diameter,
            "flutes": self.flutes,
            "corner_radius": self.corner_radius,
        });
        if let Some(id) = self.id {
            p["id"] = json!(id);
        }
        if !self.name.trim().is_empty() {
            p["name"] = json!(self.name.trim());
        }
        if self.flute_length > 0.0 {
            p["flute_length"] = json!(self.flute_length);
        }
        if self.shank_diameter > 0.0 {
            p["shank_diameter"] = json!(self.shank_diameter);
        }
        let cutting: serde_json::Map<String, Value> =
            CUTTING.iter().zip(self.cutting).map(|((key, _, _), v)| ((*key).to_owned(), if v > 0.0 { json!(v) } else { Value::Null })).collect();
        p["cutting"] = Value::Object(cutting);
        p
    }
}

/// The tools the library shows: those matching `query` (any field, ignoring case), of the kind
/// filter, and with `used_only` only those an operation uses. Tools the job uses come first,
/// then by tool number.
pub fn filter_tools<'a>(job: &'a Job, query: &str, kind: Option<ToolKind>, used_only: bool) -> Vec<&'a Tool> {
    let query = query.trim().to_lowercase();
    let used = |t: &Tool| job.operations.iter().any(|op| op.tool == t.id);
    let mut tools: Vec<&Tool> = job
        .tools
        .iter()
        .filter(|t| kind.is_none_or(|k| t.kind == k))
        .filter(|t| !used_only || used(t))
        .filter(|t| {
            query.is_empty()
                || [
                    format!("t{}", t.id),
                    t.name.to_lowercase(),
                    t.kind.label().to_owned(),
                    trim_number(t.diameter),
                    trim_number(t.corner_radius),
                    t.flutes.to_string(),
                ]
                .iter()
                .any(|field| field.contains(&query))
        })
        .collect();
    tools.sort_by_key(|t| (!used(t), t.id));
    tools
}

/// The operations that use tool `id`, by name, in job order.
pub fn used_by(job: &Job, id: u32) -> Vec<&str> {
    job.operations.iter().filter(|op| op.tool == id).map(|op| op.name.as_str()).collect()
}

/// The setup dialog's values as typed.
#[derive(Clone, Debug, PartialEq)]
pub struct SetupForm {
    pub id: u32,
    pub tab: SetupTab,
    pub name: String,
    /// The built-in machine, by name; `None` is the default machine.
    pub machine: Option<String>,
    /// 0 = XY, 1 = XZ, 2 = YZ.
    pub plane: usize,
    pub origin: [f64; 3],
    /// 0 = G54 … 5 = G59.
    pub work_offset: usize,
    pub clearance: f64,
    pub has_stock: bool,
    pub stock_min: [f64; 3],
    pub stock_max: [f64; 3],
}

impl SetupForm {
    pub fn of(setup: &Setup, tab: SetupTab) -> Self {
        let stock = setup.stock;
        SetupForm {
            id: setup.id,
            tab,
            name: setup.name.clone(),
            machine: setup.machine.clone(),
            plane: plane_index(setup),
            origin: [setup.frame.origin.x, setup.frame.origin.y, setup.frame.origin.z],
            work_offset: WorkOffset::ALL.iter().position(|w| *w == setup.work_offset).unwrap_or(0),
            clearance: setup.clearance,
            has_stock: stock.is_some(),
            stock_min: stock.map_or([0.0, 0.0, -10.0], |s| s.min),
            stock_max: stock.map_or([100.0, 100.0, 0.0], |s| s.max),
        }
    }

    /// Whether a tab still holds the value the setup started with (its title shows that).
    pub fn tab_set(&self, tab: SetupTab, start: &SetupForm) -> bool {
        match tab {
            SetupTab::Machine => self.machine != start.machine,
            SetupTab::Origin => {
                self.plane != start.plane || self.origin != start.origin || self.work_offset != start.work_offset || self.clearance != start.clearance
            }
            SetupTab::Stock => self.has_stock != start.has_stock || self.stock_min != start.stock_min || self.stock_max != start.stock_max,
            SetupTab::Target | SetupTab::Fixtures => false,
        }
    }

    /// `manufacture.setup.set`'s parameters.
    pub fn params(&self) -> Value {
        let plane = ["XY", "XZ", "YZ"].get(self.plane).copied().unwrap_or("XY");
        let offset = WorkOffset::ALL.get(self.work_offset).copied().unwrap_or_default().code();
        let mut p = json!({
            "id": self.id,
            "name": self.name.trim(),
            "plane": plane,
            "origin": self.origin,
            "work_offset": offset,
            "clearance": self.clearance,
            "machine": self.machine,
        });
        if self.has_stock {
            p["stock"] = json!({"min": self.stock_min, "max": self.stock_max});
        }
        p
    }
}

/// Which of XY, XZ and YZ the setup's frame lies in (0, 1, 2); XY for a tilted frame.
fn plane_index(setup: &Setup) -> usize {
    let (x, y) = (setup.frame.x, setup.frame.y);
    let along = |v: cad_values::Vec3, axis: usize| [v.x, v.y, v.z].get(axis).is_some_and(|c| (c.abs() - 1.0).abs() < 1e-9);
    if along(x, 0) && along(y, 2) {
        1
    } else if along(x, 1) && along(y, 2) {
        2
    } else {
        0
    }
}

/// The operation types the panel offers (M1: 2D and drilling).
pub const KINDS: [&str; 4] = ["face", "contour", "pocket", "drill"];

/// The panel's tabs, in their fixed order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OpTab {
    #[default]
    Tool,
    Geometry,
    Heights,
    Cutting,
    Entry,
    Feeds,
}

impl OpTab {
    pub const ALL: [OpTab; 6] = [OpTab::Tool, OpTab::Geometry, OpTab::Heights, OpTab::Cutting, OpTab::Entry, OpTab::Feeds];

    pub fn label_key(self) -> &'static str {
        match self {
            OpTab::Tool => "manufacture.op.tab_tool",
            OpTab::Geometry => "manufacture.op.tab_geometry",
            OpTab::Heights => "manufacture.op.tab_heights",
            OpTab::Cutting => "manufacture.op.tab_cutting",
            OpTab::Entry => "manufacture.op.tab_entry",
            OpTab::Feeds => "manufacture.op.tab_feeds",
        }
    }
}

/// The tabs an operation type shows, in the fixed order: facing has no picked geometry and no
/// entry, drilling no entry (its cycle is on Cutting).
pub fn tabs_for(kind: &str) -> Vec<OpTab> {
    OpTab::ALL.into_iter().filter(|tab| !matches!((kind, tab), ("face", OpTab::Geometry | OpTab::Entry) | ("drill", OpTab::Entry))).collect()
}

/// The tools that suit an operation type: drills, spot drills and reamers for drilling, the
/// others for milling. Tools the job already uses come first.
pub fn suitable_tools<'a>(job: &'a Job, kind: &str) -> Vec<&'a Tool> {
    let drilling = kind == "drill";
    let mut tools: Vec<&Tool> = job.tools.iter().filter(|t| t.kind.is_drill() == drilling).collect();
    tools.sort_by_key(|t| (!job.operations.iter().any(|op| op.tool == t.id), t.id));
    tools
}

/// The `kind` object of a new operation of type `kind`, taking `source` (a sketch id) for the
/// types that cut a sketch's outlines or holes.
fn kind_value(kind: &str, sketch: Option<u64>) -> Value {
    let source = json!({"sketch": sketch.unwrap_or(0)});
    match kind {
        "face" => json!({"type": "face", "margin": 2.0, "stepover": 0.6}),
        "pocket" => {
            json!({"type": "pocket", "source": source, "direction": "climb", "stepover": 0.4, "allowance": 0.0, "finish": false, "entry": "helical"})
        }
        "drill" => json!({"type": "drill", "points": {"from": "sketch", "sketch": sketch.unwrap_or(0)}, "dwell": 0.0}),
        _ => json!({"type": "contour", "source": source, "side": "outside", "direction": "climb", "allowance": 0.0, "entry": "ramp"}),
    }
}

/// A new operation of type `kind` in `setup`, with the first suitable tool and working values,
/// as `manufacture.operation.set` takes it (no id: the command gives the next free one).
pub fn new_operation(job: &Job, setup: u32, kind: &str, sketch: Option<u64>, name: &str) -> Value {
    let tool = suitable_tools(job, kind).first().copied();
    let diameter = tool.map_or(6.0, |t| t.diameter);
    let mut op = json!({
        "name": name,
        "setup": setup,
        "tool": tool.map_or(0, |t| t.id),
        "kind": kind_value(kind, sketch),
        "top": 0.0,
        "bottom": -5.0,
        "retract": 2.0,
        "stepdown": (diameter / 2.0).max(0.1),
        "spindle_rpm": 8000.0,
        "feed": 600.0,
        "plunge_feed": 200.0,
        "coolant": false,
    });
    if let Some(t) = tool {
        for (key, pointer, _) in CUTTING {
            if let Some(v) = cutting_value(t, key)
                && op.pointer(pointer).is_some()
            {
                set(&mut op, pointer, json!(v));
            }
        }
    }
    op
}

/// The library value of `key` for the tool `op` uses.
pub fn library_value(job: &Job, op: &Value, key: &str) -> Option<f64> {
    let tool = op.get("tool").and_then(Value::as_u64).and_then(|t| u32::try_from(t).ok()).and_then(|t| job.tool(t))?;
    cutting_value(tool, key)
}

/// The operation's value at `pointer` differs from its tool's library value for `key` (and the
/// library gives one).
pub fn overridden(job: &Job, op: &Value, key: &str, pointer: &str) -> bool {
    match (library_value(job, op, key), op.pointer(pointer).and_then(Value::as_f64)) {
        (Some(lib), Some(v)) => (lib - v).abs() > 1e-9 * lib.abs().max(1.0),
        _ => false,
    }
}

/// Puts the library value of `key` back at `pointer`, when the tool has one.
pub fn reset_to_library(job: &Job, op: &mut Value, key: &str, pointer: &str) {
    if let Some(v) = library_value(job, op, key)
        && op.pointer(pointer).is_some()
    {
        set(op, pointer, json!(v));
    }
}

/// Picks tool `id` for the operation. Values that followed the old tool's library (or that it
/// had none for) take the new tool's library values; values typed over the library stay.
pub fn change_tool(job: &Job, op: &mut Value, id: u32) {
    let kept: Vec<bool> = CUTTING.iter().map(|(key, pointer, _)| overridden(job, op, key, pointer)).collect();
    op["tool"] = json!(id);
    for ((key, pointer, _), kept) in CUTTING.iter().zip(kept) {
        if !kept {
            reset_to_library(job, op, key, pointer);
        }
    }
}

/// Where an operation of type `kind` names its sketch, and its profiles list; `None` for facing.
pub fn source_pointers(kind: &str) -> Option<(&'static str, &'static str)> {
    match kind {
        "face" => None,
        "drill" => Some(("/kind/points/sketch", "/kind/points/profiles")),
        _ => Some(("/kind/source/sketch", "/kind/source/profiles")),
    }
}

/// Takes picked geometry into the operation: `picks` are `(sketch, profile)` pairs, a whole
/// sketch with no profile. The first pick's sketch becomes the source; its picked profiles
/// (sorted, each once) become the profiles cut, none meaning all of them. False when nothing
/// applies (no picks, or facing).
pub fn take_picks(op: &mut Value, picks: &[(u64, Option<usize>)]) -> bool {
    let Some((sketch_at, profiles_at)) = source_pointers(kind_of(op)) else { return false };
    let Some(&(sketch, _)) = picks.first() else { return false };
    let whole = picks.iter().any(|(s, p)| *s == sketch && p.is_none());
    let mut profiles: Vec<usize> = if whole { Vec::new() } else { picks.iter().filter(|(s, _)| *s == sketch).filter_map(|(_, p)| *p).collect() };
    profiles.sort_unstable();
    profiles.dedup();
    set(op, sketch_at, json!(sketch));
    set(op, profiles_at, json!(profiles));
    true
}

/// The sketch and profiles the operation cuts now (profiles empty: all of them).
pub fn picked(op: &Value) -> Option<(u64, Vec<usize>)> {
    let (sketch_at, profiles_at) = source_pointers(kind_of(op))?;
    let sketch = op.pointer(sketch_at).and_then(Value::as_u64)?;
    let profiles = op
        .pointer(profiles_at)
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_u64).filter_map(|p| usize::try_from(p).ok()).collect())
        .unwrap_or_default();
    Some((sketch, profiles))
}

/// Changes the operation's type, keeping the sketch it cuts.
pub fn set_kind(op: &mut Value, kind: &str) {
    let sketch = op.pointer("/kind/source/sketch").or_else(|| op.pointer("/kind/points/sketch")).and_then(Value::as_u64);
    op["kind"] = kind_value(kind, sketch);
}

/// The operation's type (`face`, `contour`, …).
pub fn kind_of(op: &Value) -> &str {
    op.pointer("/kind/type").and_then(Value::as_str).unwrap_or("contour")
}

/// The number at `pointer` in `op`, or `default` when it is missing or not finite.
pub fn num(op: &Value, pointer: &str, default: f64) -> f64 {
    op.pointer(pointer).and_then(Value::as_f64).filter(|x| x.is_finite()).unwrap_or(default)
}

/// Puts `value` at `pointer` in `op`, adding the last key when its parent object exists.
pub fn set(op: &mut Value, pointer: &str, value: Value) {
    if let Some(slot) = op.pointer_mut(pointer) {
        *slot = value;
    } else if let Some((parent, key)) = pointer.rsplit_once('/')
        && let Some(Value::Object(map)) = op.pointer_mut(parent)
    {
        map.insert(key.to_owned(), value);
    }
}

/// What the operation panel keeps while it is open.
#[derive(Clone, Debug, PartialEq)]
pub struct OpForm {
    /// The operation edited, `None` for a new one.
    pub id: Option<u32>,
    pub tab: OpTab,
    /// The operation as typed, in `manufacture.operation.set`'s form.
    pub value: Value,
    /// Plan the typed values in the background and draw them.
    pub preview: bool,
    /// Why the last OK was refused.
    pub error: Option<String>,
}

impl OpForm {
    pub fn edit(op: &Operation) -> Self {
        OpForm { id: Some(op.id), tab: OpTab::Tool, value: serde_json::to_value(op).unwrap_or(Value::Null), preview: true, error: None }
    }

    pub fn create(value: Value) -> Self {
        OpForm { id: None, tab: OpTab::Tool, value, preview: true, error: None }
    }

    /// The typed operation as the model reads it, when it reads (the preview plans it).
    pub fn operation(&self) -> Option<Operation> {
        let mut value = self.value.clone();
        if value.get("id").is_none() {
            value["id"] = json!(self.id.unwrap_or(u32::MAX));
        }
        serde_json::from_value(value).ok()
    }

    /// `manufacture.operation.set`'s parameters.
    pub fn params(&self) -> Value {
        let mut p = self.value.clone();
        if let Some(id) = self.id {
            p["id"] = json!(id);
        } else if let Some(map) = p.as_object_mut() {
            map.remove("id");
        }
        p
    }
}

#[cfg(test)]
#[path = "forms_tests.rs"]
mod tests;
