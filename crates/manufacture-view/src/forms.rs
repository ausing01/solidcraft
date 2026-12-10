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
    /// Index into the built-in machine names.
    pub machine: usize,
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
            machine: 0,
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
    let tool = suitable_tools(job, kind).first().map(|t| (t.id, t.diameter));
    let (tool, diameter) = tool.unwrap_or((0, 6.0));
    json!({
        "name": name,
        "setup": setup,
        "tool": tool,
        "kind": kind_value(kind, sketch),
        "top": 0.0,
        "bottom": -5.0,
        "retract": 2.0,
        "stepdown": (diameter / 2.0).max(0.1),
        "spindle_rpm": 8000.0,
        "feed": 600.0,
        "plunge_feed": 200.0,
        "coolant": false,
    })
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
