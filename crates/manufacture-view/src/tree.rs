//! The Manufacture job tree as data: which rows the Job panel shows, in program order, and the
//! state of each operation's toolpath (up to date, out of date, failed and so on).
//!
//! Nothing here draws. The Job panel (`manufacture_job_panel`) paints these rows; the tests below
//! check the order, the status roll-up and when a toolpath goes out of date without a window.
//!
//! A toolpath is out of date when anything it was planned from has changed since it was made:
//! the operation's own values, its tool, its setup or the geometry it cuts. Each generated
//! toolpath keeps a fingerprint of those inputs ([`fingerprint`]); a different fingerprint now
//! means the old path is stale. Nothing regenerates on its own: a stale path stays, drawn dashed,
//! until the user generates it again.

use std::collections::{BTreeSet, HashMap};
use std::hash::{Hash, Hasher};

use serde_json::Value;
use solidcraft_manufacture_model::{Job, Operation};

/// The state of one operation's toolpath, as the tree's status icon shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    /// Generated from the current inputs.
    UpToDate,
    /// Never generated (a new operation, or one whose last run was cancelled).
    NotGenerated,
    /// Generated, but an input changed since: the old path is kept and drawn dashed.
    OutOfDate,
    /// Generating now, off the window thread.
    Generating,
    /// The last run failed; the reason is shown in the tooltip.
    Failed(String),
    /// Suppressed: skipped by Generate, Simulate and Post.
    Suppressed,
    /// Locked: kept as it is, never regenerated, even by Generate all.
    Locked,
}

impl Status {
    /// How much a row needs attention, for a setup's roll-up: the worst child wins. Suppressed
    /// operations do not count.
    fn severity(&self) -> u8 {
        match self {
            Status::Suppressed => 0,
            Status::UpToDate => 1,
            Status::Locked => 2,
            Status::Generating => 3,
            Status::NotGenerated => 4,
            Status::OutOfDate => 5,
            Status::Failed(_) => 6,
        }
    }

    /// The message id of the status, for tooltips and the scenario tests.
    pub fn label_key(&self) -> &'static str {
        match self {
            Status::UpToDate => "manufacture.status.up_to_date",
            Status::NotGenerated => "manufacture.status.not_generated",
            Status::OutOfDate => "manufacture.status.out_of_date",
            Status::Generating => "manufacture.status.generating",
            Status::Failed(_) => "manufacture.status.failed",
            Status::Suppressed => "manufacture.status.suppressed",
            Status::Locked => "manufacture.status.locked",
        }
    }

    /// True when the toolpath, if any, should be drawn dashed (it no longer matches its inputs).
    pub fn dashed(&self) -> bool {
        matches!(self, Status::OutOfDate)
    }
}

/// The worst status among `children` (suppressed ones ignored), or `None` when nothing counts.
/// A locked operation counts as up to date, so its lock is not shown on the setup as well.
pub fn roll_up<'a>(children: impl IntoIterator<Item = &'a Status>) -> Option<Status> {
    children
        .into_iter()
        .filter(|s| **s != Status::Suppressed)
        .map(|s| if *s == Status::Locked { &Status::UpToDate } else { s })
        .max_by_key(|s| s.severity())
        .cloned()
}

/// What a tree row stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NodeKind {
    /// The job itself (machine, post, units).
    Job,
    /// The tool library: opens the library dialog.
    Tools,
    /// The setups folder.
    Setups,
    /// One setup: opens the setup dialog; its operations are its children.
    Setup(u32),
    /// One operation: opens the operation panel.
    Operation(u32),
    /// Posted programs, one row per post run.
    Programs,
    /// A setup's stock marker: a row among its operations, dragged to show the stock the
    /// operations above it leave ([`crate::stock`]).
    Stock(u32),
}

impl NodeKind {
    /// The row's id in the tree widget: stable from frame to frame and unique in the job.
    pub fn node_id(self) -> u64 {
        match self {
            NodeKind::Job => 1,
            NodeKind::Tools => 2,
            NodeKind::Setups => 3,
            NodeKind::Programs => 4,
            NodeKind::Setup(id) => (1 << 32) | u64::from(id),
            NodeKind::Operation(id) => (2 << 32) | u64::from(id),
            NodeKind::Stock(id) => (3 << 32) | u64::from(id),
        }
    }

    /// The row a tree widget id stands for.
    pub fn from_node_id(id: u64) -> Option<NodeKind> {
        let low = u32::try_from(id & 0xffff_ffff).ok()?;
        match id >> 32 {
            0 => match low {
                1 => Some(NodeKind::Job),
                2 => Some(NodeKind::Tools),
                3 => Some(NodeKind::Setups),
                4 => Some(NodeKind::Programs),
                _ => None,
            },
            1 => Some(NodeKind::Setup(low)),
            2 => Some(NodeKind::Operation(low)),
            3 => Some(NodeKind::Stock(low)),
            _ => None,
        }
    }

    /// The row's automation key: `job`, `tools`, `setup:3`, `operation:7` and so on.
    pub fn key(self) -> String {
        match self {
            NodeKind::Job => "job".into(),
            NodeKind::Tools => "tools".into(),
            NodeKind::Setups => "setups".into(),
            NodeKind::Programs => "programs".into(),
            NodeKind::Setup(id) => format!("setup:{id}"),
            NodeKind::Operation(id) => format!("operation:{id}"),
            NodeKind::Stock(id) => format!("stock:{id}"),
        }
    }
}

/// One row of the Job panel, already in drawing order.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub kind: NodeKind,
    /// Indent level: 0 for the job.
    pub depth: usize,
    /// The row's text: a name from the design, or `None` for a fixed row that the panel labels
    /// from the catalog (Tools, Setups, Programs).
    pub name: Option<String>,
    /// Extra text after the name, such as the tool of an operation ("T3 Ø6").
    pub detail: Option<String>,
    /// Toolpath state for operations, the roll-up for setups, `None` elsewhere.
    pub status: Option<Status>,
    /// True when the row has children.
    pub folder: bool,
}

/// The operations that are suppressed and locked, as the job saves them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Flags {
    pub suppressed: BTreeSet<u32>,
    pub locked: BTreeSet<u32>,
}

impl Flags {
    pub fn of(job: &Job) -> Self {
        Flags {
            suppressed: job.operations.iter().filter(|o| o.suppressed).map(|o| o.id).collect(),
            locked: job.operations.iter().filter(|o| o.locked).map(|o| o.id).collect(),
        }
    }
}

/// The rows of the Job panel for `job`, in program order: job, Tools, Setups with each setup's
/// operations under it (in the order they run), then Programs. `status` gives each operation's
/// toolpath state; `folded` holds the setups whose operations are hidden.
pub fn rows(job: &Job, status: &dyn Fn(&Operation) -> Status, folded: &BTreeSet<u32>) -> Vec<Row> {
    rows_with_stock(job, status, folded, &|_| None)
}

/// [`rows`] with each setup's stock marker among its operations where `marker` places it
/// (`None`: no marker for that setup). The marker row's detail is left for the panel to fill.
pub fn rows_with_stock(
    job: &Job,
    status: &dyn Fn(&Operation) -> Status,
    folded: &BTreeSet<u32>,
    marker: &dyn Fn(u32) -> Option<crate::stock::StockAt>,
) -> Vec<Row> {
    let mut out = vec![
        Row { kind: NodeKind::Job, depth: 0, name: None, detail: None, status: None, folder: true },
        Row { kind: NodeKind::Tools, depth: 1, name: None, detail: Some(job.tools.len().to_string()), status: None, folder: false },
        Row { kind: NodeKind::Setups, depth: 1, name: None, detail: None, status: None, folder: !job.setups.is_empty() },
    ];
    for setup in &job.setups {
        let ops: Vec<&Operation> = job.operations.iter().filter(|op| op.setup == setup.id).collect();
        let states: Vec<Status> = ops.iter().map(|op| status(op)).collect();
        out.push(Row {
            kind: NodeKind::Setup(setup.id),
            depth: 2,
            name: Some(setup.name.clone()),
            detail: Some(setup.work_offset.to_string()),
            status: roll_up(&states),
            folder: !ops.is_empty(),
        });
        if folded.contains(&setup.id) {
            continue;
        }
        let at = marker(setup.id).map(|m| crate::stock::marker_index(job, setup.id, m));
        let stock_row = Row { kind: NodeKind::Stock(setup.id), depth: 3, name: None, detail: None, status: None, folder: false };
        for (i, (op, state)) in ops.into_iter().zip(states).enumerate() {
            if at == Some(i) {
                out.push(stock_row.clone());
            }
            let detail = job.tool(op.tool).map(|t| format!("T{} \u{2300}{}", t.id, trim_number(t.diameter)));
            out.push(Row { kind: NodeKind::Operation(op.id), depth: 3, name: Some(op.name.clone()), detail, status: Some(state), folder: false });
        }
        if at.is_some_and(|i| i >= job.operations.iter().filter(|op| op.setup == setup.id).count()) {
            out.push(stock_row);
        }
    }
    out.push(Row { kind: NodeKind::Programs, depth: 1, name: None, detail: None, status: None, folder: false });
    out
}

/// A number without trailing zeros: 6 → "6", 6.35 → "6.35".
pub fn trim_number(x: f64) -> String {
    if !x.is_finite() {
        return "?".into();
    }
    let s = format!("{x:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

/// A fingerprint of everything `op` is planned from: its own values (not its name), its tool,
/// its setup, and `geometry`, a revision of the design geometry it cuts (the caller passes the
/// document's model revision). Two equal fingerprints mean regenerating would give the same path.
pub fn fingerprint(job: &Job, op: &Operation, geometry: u64) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    // Only what shapes the path counts: not names, the flags, the library's suggested cutting
    // data (the operation holds its own values) or the machine the setup posts for.
    hash_value(&without(serde_json::to_value(op).unwrap_or(Value::Null), &["name", "suppressed", "locked"]), &mut hasher);
    hash_value(&without(job.tool(op.tool).and_then(|t| serde_json::to_value(t).ok()).unwrap_or(Value::Null), &["name", "cutting"]), &mut hasher);
    hash_value(&without(job.setup(op.setup).and_then(|s| serde_json::to_value(s).ok()).unwrap_or(Value::Null), &["name", "machine"]), &mut hasher);
    geometry.hash(&mut hasher);
    hasher.finish()
}

fn without(mut v: Value, keys: &[&str]) -> Value {
    if let Some(map) = v.as_object_mut() {
        for k in keys {
            map.remove(*k);
        }
    }
    v
}

/// Hashes JSON structurally, in key order, numbers by their bits.
fn hash_value(v: &Value, h: &mut impl Hasher) {
    match v {
        Value::Null => 0u8.hash(h),
        Value::Bool(b) => (1u8, b).hash(h),
        Value::Number(n) => {
            2u8.hash(h);
            n.as_f64().map(f64::to_bits).hash(h);
        }
        Value::String(s) => (3u8, s).hash(h),
        Value::Array(items) => {
            (4u8, items.len()).hash(h);
            for item in items {
                hash_value(item, h);
            }
        }
        Value::Object(map) => {
            (5u8, map.len()).hash(h);
            for (key, item) in map {
                key.hash(h);
                hash_value(item, h);
            }
        }
    }
}

/// What one toolpath run produced, as the tree tooltip and the panel's info strip show it.
#[derive(Clone, Debug, PartialEq)]
pub struct Summary {
    pub moves: usize,
    /// Cutting length in mm.
    pub length: f64,
    /// Estimated cycle time in minutes.
    pub minutes: f64,
    pub warnings: Vec<String>,
}

impl Summary {
    /// Reads `manufacture.toolpath`'s reply (`moves`, `stats: {feed_length, minutes}`,
    /// `warnings`). Missing or wrong numbers read as zero.
    pub fn from_reply(v: &Value) -> Self {
        let stats = v.get("stats").unwrap_or(&Value::Null);
        let num = |key: &str| stats.get(key).and_then(Value::as_f64).filter(|x| x.is_finite() && *x >= 0.0).unwrap_or(0.0);
        Summary {
            moves: v.get("moves").and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok()).unwrap_or(0),
            length: num("feed_length"),
            minutes: num("minutes"),
            warnings: v
                .get("warnings")
                .and_then(Value::as_array)
                .map(|w| w.iter().filter_map(Value::as_str).map(str::to_owned).collect())
                .unwrap_or_default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Outcome {
    Done(Summary),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
struct Entry {
    fingerprint: u64,
    outcome: Outcome,
}

/// The session's generated toolpaths: for each operation, the fingerprint it was made from and
/// what came out. Kept out of the design (it is rebuilt by generating), so undo never touches it.
#[derive(Clone, Debug, Default)]
pub struct Toolpaths {
    entries: HashMap<u32, Entry>,
    generating: BTreeSet<u32>,
}

impl Toolpaths {
    /// Marks `op` as generating (from inputs with `fingerprint`).
    pub fn start(&mut self, op: u32) {
        self.generating.insert(op);
    }

    /// Records a finished run of `op`.
    pub fn finish(&mut self, op: u32, fingerprint: u64, result: Result<Summary, String>) {
        self.generating.remove(&op);
        let outcome = match result {
            Ok(summary) => Outcome::Done(summary),
            Err(reason) => Outcome::Failed(reason),
        };
        self.entries.insert(op, Entry { fingerprint, outcome });
    }

    /// Drops a cancelled run; the previous result, if any, stays.
    pub fn cancel(&mut self, op: u32) {
        self.generating.remove(&op);
    }

    /// Forgets operations the job no longer has.
    pub fn retain(&mut self, job: &Job) {
        self.entries.retain(|id, _| job.operation(*id).is_some());
        self.generating.retain(|id| job.operation(*id).is_some());
    }

    /// The last result of `op`, if it generated successfully.
    pub fn summary(&self, op: u32) -> Option<&Summary> {
        match self.entries.get(&op).map(|e| &e.outcome) {
            Some(Outcome::Done(s)) => Some(s),
            _ => None,
        }
    }

    /// The state of `op` given the fingerprint of its inputs now and its flags.
    pub fn status(&self, op: u32, now: u64, flags: &Flags) -> Status {
        if flags.suppressed.contains(&op) {
            return Status::Suppressed;
        }
        if self.generating.contains(&op) {
            return Status::Generating;
        }
        let locked = flags.locked.contains(&op);
        match self.entries.get(&op) {
            None if locked => Status::Locked,
            None => Status::NotGenerated,
            Some(Entry { outcome: Outcome::Failed(reason), fingerprint }) => {
                if *fingerprint == now || locked {
                    Status::Failed(reason.clone())
                } else {
                    Status::OutOfDate
                }
            }
            Some(_) if locked => Status::Locked,
            Some(Entry { fingerprint, .. }) if *fingerprint == now => Status::UpToDate,
            Some(_) => Status::OutOfDate,
        }
    }

    /// The operations that Generate out of date would run: out of date, never generated or
    /// failed with changed inputs, skipping suppressed and locked ones, in job order.
    pub fn out_of_date(&self, job: &Job, geometry: u64, flags: &Flags) -> Vec<u32> {
        job.operations
            .iter()
            .filter(|op| matches!(self.status(op.id, fingerprint(job, op, geometry), flags), Status::OutOfDate | Status::NotGenerated))
            .map(|op| op.id)
            .collect()
    }
}

/// A right-click menu entry: the action id the panel dispatches and its message id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MenuEntry {
    pub action: Action,
    pub label_key: &'static str,
}

/// What a tree row's menu can do. Each maps to a `manufacture.*` command or opens a dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Action {
    Edit,
    Generate,
    GenerateOutOfDate,
    GenerateAll,
    Simulate,
    Post,
    Duplicate,
    Suppress,
    Lock,
    Rename,
    Delete,
    NewSetup,
    NewOperation,
    OpenLibrary,
    EditStock,
    EditOrigin,
    /// Moves the setup's stock marker below this operation.
    StockHere,
    StockStart,
    StockEnd,
    StockHidden,
    StockOpaque,
    StockTransparent,
}

impl Action {
    pub const ALL: &'static [Action] = &[
        Action::Edit,
        Action::Generate,
        Action::GenerateOutOfDate,
        Action::GenerateAll,
        Action::Simulate,
        Action::Post,
        Action::Duplicate,
        Action::Suppress,
        Action::Lock,
        Action::Rename,
        Action::Delete,
        Action::NewSetup,
        Action::NewOperation,
        Action::OpenLibrary,
        Action::EditStock,
        Action::EditOrigin,
        Action::StockHere,
        Action::StockStart,
        Action::StockEnd,
        Action::StockHidden,
        Action::StockOpaque,
        Action::StockTransparent,
    ];

    /// The menu entry's stable id (automation handles and the panel's events).
    pub fn id(self) -> &'static str {
        match self {
            Action::Edit => "edit",
            Action::Generate => "generate",
            Action::GenerateOutOfDate => "generate_out_of_date",
            Action::GenerateAll => "generate_all",
            Action::Simulate => "simulate",
            Action::Post => "post",
            Action::Duplicate => "duplicate",
            Action::Suppress => "suppress",
            Action::Lock => "lock",
            Action::Rename => "rename",
            Action::Delete => "delete",
            Action::NewSetup => "new_setup",
            Action::NewOperation => "new_operation",
            Action::OpenLibrary => "open_library",
            Action::EditStock => "edit_stock",
            Action::EditOrigin => "edit_origin",
            Action::StockHere => "stock_here",
            Action::StockStart => "stock_start",
            Action::StockEnd => "stock_end",
            Action::StockHidden => "stock_hidden",
            Action::StockOpaque => "stock_opaque",
            Action::StockTransparent => "stock_transparent",
        }
    }

    /// The action of a menu entry id.
    pub fn from_id(id: &str) -> Option<Action> {
        Action::ALL.iter().copied().find(|a| a.id() == id)
    }
}

const fn entry(action: Action, label_key: &'static str) -> MenuEntry {
    MenuEntry { action, label_key }
}

/// The right-click menu of a row, in display order.
pub fn menu(kind: NodeKind) -> &'static [MenuEntry] {
    const JOB: &[MenuEntry] = &[
        entry(Action::NewSetup, "manufacture.menu.new_setup"),
        entry(Action::GenerateOutOfDate, "manufacture.menu.generate_out_of_date"),
        entry(Action::GenerateAll, "manufacture.menu.generate_all"),
        entry(Action::Simulate, "manufacture.menu.simulate"),
        entry(Action::Post, "manufacture.menu.post"),
    ];
    const TOOLS: &[MenuEntry] = &[entry(Action::OpenLibrary, "manufacture.menu.open_library")];
    const SETUPS: &[MenuEntry] = &[entry(Action::NewSetup, "manufacture.menu.new_setup")];
    const SETUP: &[MenuEntry] = &[
        entry(Action::Edit, "manufacture.menu.edit_setup"),
        entry(Action::NewOperation, "manufacture.menu.new_operation"),
        entry(Action::GenerateAll, "manufacture.menu.generate_setup"),
        entry(Action::Simulate, "manufacture.menu.simulate_setup"),
        entry(Action::Post, "manufacture.menu.post_setup"),
        entry(Action::EditStock, "manufacture.menu.edit_stock"),
        entry(Action::EditOrigin, "manufacture.menu.edit_origin"),
        entry(Action::Rename, "manufacture.menu.rename"),
        entry(Action::Delete, "manufacture.menu.delete"),
    ];
    const OPERATION: &[MenuEntry] = &[
        entry(Action::Edit, "manufacture.menu.edit"),
        entry(Action::Generate, "manufacture.menu.generate"),
        entry(Action::Simulate, "manufacture.menu.simulate_to_here"),
        entry(Action::StockHere, "manufacture.menu.stock_here"),
        entry(Action::Post, "manufacture.menu.post_this"),
        entry(Action::Duplicate, "manufacture.menu.duplicate"),
        entry(Action::Suppress, "manufacture.menu.suppress"),
        entry(Action::Lock, "manufacture.menu.lock"),
        entry(Action::Rename, "manufacture.menu.rename"),
        entry(Action::Delete, "manufacture.menu.delete"),
    ];
    const PROGRAMS: &[MenuEntry] = &[entry(Action::Post, "manufacture.menu.post")];
    const STOCK: &[MenuEntry] = &[
        entry(Action::StockOpaque, "manufacture.menu.stock_opaque"),
        entry(Action::StockTransparent, "manufacture.menu.stock_transparent"),
        entry(Action::StockHidden, "manufacture.menu.stock_hidden"),
        entry(Action::StockStart, "manufacture.menu.stock_start"),
        entry(Action::StockEnd, "manufacture.menu.stock_end"),
        entry(Action::Simulate, "manufacture.menu.simulate_setup"),
    ];
    match kind {
        NodeKind::Job => JOB,
        NodeKind::Tools => TOOLS,
        NodeKind::Setups => SETUPS,
        NodeKind::Setup(_) => SETUP,
        NodeKind::Operation(_) => OPERATION,
        NodeKind::Programs => PROGRAMS,
        NodeKind::Stock(_) => STOCK,
    }
}

/// What a double-click (or Enter) on a row opens.
pub fn default_action(kind: NodeKind) -> Option<Action> {
    match kind {
        NodeKind::Tools => Some(Action::OpenLibrary),
        NodeKind::Setup(_) | NodeKind::Operation(_) => Some(Action::Edit),
        NodeKind::Job | NodeKind::Setups | NodeKind::Programs | NodeKind::Stock(_) => None,
    }
}

#[cfg(test)]
#[path = "tree_tests.rs"]
mod tests;
