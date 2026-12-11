//! The Manufacture workspace's window state and its Job panel: the job tree shown as a tab beside
//! the Browser, in place of the model tree while the Manufacture tab is open.
//!
//! The tree reads the job through `manufacture.job` and acts through the `manufacture.*`
//! commands, so the panel, scripts and the control channel do the same thing. The rows come from
//! [`crate::manufacture_tree::rows`]; this module only draws them and dispatches what the user
//! picks. Tools open the tool library, a setup opens the setup dialog, an operation opens the
//! operation panel docked on the right.

use std::collections::{BTreeSet, HashMap};
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};

use serde_json::{Value, json};
use solidcraft_engine_manufacture::PlanInputs;
use solidcraft_manufacture_model::{Job, Operation, Plan};

use crate::SolveApp;
use crate::manufacture_tree::{self as tree, Action, Flags, NodeKind, Status, Toolpaths};
use crate::ui_kit::Item;
use crate::ui_kit::browser::{self as panel, NodeMenu, Selectable};
pub use solidcraft_manufacture_view::forms::SetupTab;

/// The Job panel's instance id in the shared panel layout.
pub const PANEL_ID: &str = "manufacture-job";

/// The operation panel's instance id in the shared panel layout.
pub const OPERATION_PANEL_ID: &str = "manufacture-operation";

/// The job tree's presentation of its rows, apart from the model Browser's (0) and History's (1):
/// while the Job tab hides the Browser, the Browser ends the row drags of its own presentation
/// each frame, which cancelled the stock marker's drag.
const PRESENTATION: u64 = 0x4d46_4a42;

/// The ribbon tab whose workspace this is.
pub const TAB: &str = "MANUFACTURE";

/// What the Manufacture workspace keeps for the window: not saved in the design.
#[derive(Debug, Default)]
pub struct ManufactureUi {
    /// The Job panel's gesture state.
    pub browser: panel::BrowserState,
    /// Setups whose operations are folded away.
    pub folded: BTreeSet<u32>,
    /// The row selected in the tree; its toolpath is shown in the viewport.
    pub selected: Option<NodeKind>,
    /// Generated toolpaths and what they were generated from.
    pub paths: Toolpaths,
    /// Suppressed and locked operations, as of the job last read.
    pub flags: Flags,
    /// The Simulate dialog is open: its setup, resolution and last result.
    pub simulate: Option<crate::manufacture_output::SimulateForm>,
    /// The Post dialog is open: its values and last result.
    pub post: Option<crate::manufacture_output::PostForm>,
    /// The selection last taken into the operation panel's Geometry tab.
    pub picked: Vec<solidcraft_engine::Sel>,
    /// The tool library dialog is open.
    pub library_open: bool,
    /// The tool library dialog's search, filters and the tool being edited.
    pub library: crate::manufacture_dialogs::Library,
    /// The setup dialog's values as typed.
    pub setup_form: Option<crate::manufacture_dialogs::SetupForm>,
    /// The setup being edited in the setup dialog, and the tab it opened on.
    pub setup: Option<(u32, SetupTab)>,
    /// The operation panel's form, while an operation is being created or edited.
    pub op_form: Option<crate::manufacture_operation::OpForm>,
    /// The operation panel's preview: the typed values it was planned from (a fingerprint), its
    /// points in model space, and a plan still running.
    preview: Option<(u64, Arc<Vec<(cad_values::Vec3, bool)>>)>,
    preview_run: Option<(u64, solidcraft_manufacture_model::Setup, Receiver<Result<Plan, String>>)>,
    /// The last job read, to tell when to forget toolpaths of deleted operations.
    seen_revision: Option<u64>,
    /// Each operation's planned toolpath, kept while it is out of date (drawn dashed).
    pub plans: HashMap<u32, Arc<Plan>>,
    /// Per operation: the design revision its geometry was last read at, and a fingerprint of
    /// that geometry (or why it does not read).
    geometry: HashMap<u32, (u64, Result<u64, String>)>,
    /// Toolpaths being planned on worker threads.
    running: Vec<Running>,
    /// Each planned toolpath as points in model space, for the viewport: `(point, cutting)`.
    drawn: HashMap<u32, Arc<Vec<(cad_values::Vec3, bool)>>>,
    /// Operations whose drawn path is out of date (dashed), as of the Job panel's last frame.
    stale: BTreeSet<u32>,
    /// Each operation's setup, as of the Job panel's last frame.
    setup_of: HashMap<u32, u32>,
    /// The stock model, its markers and look, and the simulation while it plays.
    pub stock: crate::manufacture_stock::StockState,
}

/// One toolpath being planned off the window thread.
struct Running {
    op: u32,
    fingerprint: u64,
    /// The operation's setup: its clearance (where the time estimate starts) and work frame.
    setup: solidcraft_manufacture_model::Setup,
    done: Receiver<Result<Plan, String>>,
}

impl std::fmt::Debug for Running {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Running").field("op", &self.op).field("fingerprint", &self.fingerprint).finish_non_exhaustive()
    }
}

/// True while the Manufacture tab is the one shown.
pub fn active(app: &SolveApp) -> bool {
    app.ui.tab == TAB
}

/// The design's job, read through `manufacture.job`. A design without CAM has an empty job.
pub fn job(app: &mut SolveApp) -> Result<Job, String> {
    let reply = app.session.execute("manufacture.job", &json!({})).map_err(|e| e.to_string())?;
    parse_job(&reply)
}

/// `manufacture.job`'s reply as a job: the job itself, or `{job: …}`.
pub fn parse_job(reply: &Value) -> Result<Job, String> {
    let value = reply.get("job").unwrap_or(reply);
    serde_json::from_value(value.clone()).map_err(|e| e.to_string())
}

/// Chord error of curves for toolpaths planned from the tree (mm), as `manufacture.toolpath`.
const TOLERANCE: f64 = 0.005;
/// Rapid feed for the time estimate (mm/min), as `manufacture.toolpath`.
pub(crate) const RAPID_RATE: f64 = 10_000.0;
/// How closely arcs are followed when a toolpath is drawn (mm).
const DRAW_TOLERANCE: f64 = 0.05;
/// Most points drawn of one toolpath; a longer path is drawn cut short.
const MAX_DRAWN_POINTS: usize = 400_000;

/// Hashes anything with a `Debug` form: the planner's inputs print every number exactly.
fn debug_hash(value: &impl std::fmt::Debug) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    format!("{value:?}").hash(&mut hasher);
    hasher.finish()
}

/// A fingerprint of the geometry `op` cuts, read again only when the design changed. Editing the
/// job alone leaves the geometry, so only the operations whose own values changed go stale.
fn geometry_key(app: &mut SolveApp, op: u32) -> u64 {
    let revision = app.session.doc_revision();
    if let Some((at, key)) = app.manufacture.geometry.get(&op)
        && *at == revision
    {
        return key.as_ref().map_or(0, |k| *k);
    }
    let key =
        solidcraft_engine_manufacture::plan_inputs(&app.session, op, TOLERANCE).map(|inputs| debug_hash(&inputs.geometry)).map_err(|e| e.to_string());
    let out = key.as_ref().map_or(0, |k| *k);
    app.manufacture.geometry.insert(op, (revision, key));
    out
}

/// The fingerprint of everything `op`'s toolpath is planned from now.
fn fingerprint_now(app: &mut SolveApp, job: &Job, op: &Operation) -> u64 {
    let geometry = geometry_key(app, op.id);
    tree::fingerprint(job, op, geometry)
}

/// The state of `op`'s toolpath now.
pub fn status(app: &mut SolveApp, job: &Job, op: &Operation) -> Status {
    let now = fingerprint_now(app, job, op);
    app.manufacture.flags = Flags::of(job);
    let ui = &app.manufacture;
    ui.paths.status(op.id, now, &ui.flags)
}

/// The Job panel's contents: the job tree, or a short note when the job does not read.
pub(crate) fn panel_contents(app: &mut SolveApp, ui: &mut egui::Ui) {
    let job = match job(app) {
        Ok(job) => job,
        Err(error) => {
            ui.label(crate::tr!(app, "manufacture.job_unreadable", error = &error));
            return;
        }
    };
    if tick(app) {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
    }
    let revision = app.session.doc_revision();
    if app.manufacture.seen_revision != Some(revision) {
        app.manufacture.paths.retain(&job);
        app.manufacture.plans.retain(|id, _| job.operation(*id).is_some());
        app.manufacture.geometry.retain(|id, _| job.operation(*id).is_some());
        app.manufacture.seen_revision = Some(revision);
    }
    let statuses: Vec<(u32, Status)> = job.operations.iter().map(|op| (op.id, status(app, &job, op))).collect();
    app.manufacture.stale = statuses.iter().filter(|(_, s)| s.dashed()).map(|(id, _)| *id).collect();
    app.manufacture.setup_of = job.operations.iter().map(|op| (op.id, op.setup)).collect();
    let status_of = |op: &Operation| statuses.iter().find(|(id, _)| *id == op.id).map_or(Status::NotGenerated, |(_, s)| s.clone());
    if crate::manufacture_stock::update(app, &job) {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
    }
    let marker = |setup: u32| Some(crate::manufacture_stock::marker(app, setup));
    let rows = tree::rows_with_stock(&job, &status_of, &app.manufacture.folded, &marker);
    let selected = app.manufacture.selected;
    let stock_detail = crate::manufacture_stock::marker_detail(app);

    let mut state = std::mem::take(&mut app.manufacture.browser);
    let output = panel::Browser::new(&mut state, panel::Style::default(), app.session.uid)
        .presentation(PRESENTATION)
        .scroll(true)
        .keyboard(true)
        .show(ui, |out| {
            for row in &rows {
                draw_row(out, row, selected == Some(row.kind), &app.manufacture.folded, &stock_detail);
            }
        });
    app.manufacture.browser = state;
    for event in output.events {
        handle(app, &job, event);
    }
}

fn row_icon(kind: NodeKind) -> &'static str {
    match kind {
        NodeKind::Job => "cam",
        NodeKind::Tools => "library",
        NodeKind::Setups => "folder",
        NodeKind::Setup(_) => "origin",
        NodeKind::Operation(_) => "cam",
        NodeKind::Programs => "export",
        NodeKind::Stock(_) => "box",
    }
}

fn fixed_label(kind: NodeKind) -> &'static str {
    match kind {
        NodeKind::Job => "manufacture.tree.job",
        NodeKind::Tools => "manufacture.tree.tools",
        NodeKind::Setups => "manufacture.tree.setups",
        NodeKind::Programs => "manufacture.tree.programs",
        NodeKind::Stock(_) => "manufacture.tree.stock",
        NodeKind::Setup(_) | NodeKind::Operation(_) => "",
    }
}

fn menu_items(kind: NodeKind) -> Vec<Item> {
    tree::menu(kind).iter().map(|entry| Item::action(entry.action.id(), solidcraft_ui_text::tr_by_id(entry.label_key), "")).collect()
}

/// The drag class of a stock marker row: it drops only before or below its setup's operations.
const DRAG_STOCK: u32 = 0x5354_4f4b;

fn draw_row(out: &mut panel::Rows<'_>, row: &tree::Row, selected: bool, folded: &BTreeSet<u32>, stock_detail: &str) {
    let key = row.kind.key();
    let label = match &row.name {
        Some(name) => name.clone(),
        None => solidcraft_ui_text::tr_by_id(fixed_label(row.kind)).to_owned(),
    };
    let tip = row.status.as_ref().map(|s| match s {
        Status::Failed(reason) => format!("{}: {reason}", solidcraft_ui_text::tr_by_id(s.label_key())),
        other => solidcraft_ui_text::tr_by_id(other.label_key()).to_owned(),
    });
    let mark = match row.status {
        Some(Status::Failed(_)) => Some(crate::ui_kit::Status::Error),
        Some(Status::OutOfDate | Status::NotGenerated) => Some(crate::ui_kit::Status::Warning),
        _ => None,
    };
    let badges: &[&str] = if row.status == Some(Status::Locked) { &["lock"] } else { &[] };
    let fold = match row.kind {
        NodeKind::Setup(id) if row.folder => Some(!folded.contains(&id)),
        _ => None,
    };
    let kind = row.kind;
    let items = move || menu_items(kind);
    // The stock marker drags among its own setup's operations; an operation takes it before it
    // or (dropped onto it) below it.
    // (A drop on another setup's operation does nothing: see `stock::drop_marker`.)
    let accept = |d: &panel::Dragged, _zone: panel::Zone| {
        d.class == DRAG_STOCK && d.ids.iter().all(|id| matches!(NodeKind::from_node_id(*id), Some(NodeKind::Stock(_))))
    };
    let (drag, drops) = match kind {
        NodeKind::Stock(_) => (Some(DRAG_STOCK), panel::Drops::default()),
        NodeKind::Operation(_) => (None, panel::Drops { before: true, into: true }),
        _ => (None, panel::Drops::default()),
    };
    let detail = if matches!(kind, NodeKind::Stock(_)) { stock_detail } else { row.detail.as_deref().unwrap_or("") };
    out.row(panel::Node {
        id: row.kind.node_id(),
        key: &key,
        row: crate::ui_kit::Row {
            depth: row.depth,
            fold,
            icon: row_icon(row.kind),
            label: &label,
            name: row.name.is_some(),
            selected,
            dim: row.status == Some(Status::Suppressed),
            tip: tip.as_deref(),
            badges,
            status: mark,
            secondary: detail,
            ..Default::default()
        },
        select: Selectable::No,
        menu: NodeMenu::Items(&items),
        drag,
        drops,
        accept: matches!(kind, NodeKind::Operation(_)).then_some(&accept as &dyn Fn(&panel::Dragged, panel::Zone) -> bool),
        ..Default::default()
    });
}

fn handle(app: &mut SolveApp, job: &Job, event: panel::Event) {
    match event {
        panel::Event::Click(id) => app.manufacture.selected = NodeKind::from_node_id(id),
        panel::Event::Open(id) => {
            if let Some(kind) = NodeKind::from_node_id(id) {
                app.manufacture.selected = Some(kind);
                if let Some(action) = tree::default_action(kind) {
                    act(app, job, kind, action);
                }
            }
        }
        panel::Event::Fold { id, open } => {
            if let Some(NodeKind::Setup(setup)) = NodeKind::from_node_id(id) {
                if open {
                    app.manufacture.folded.remove(&setup);
                } else {
                    app.manufacture.folded.insert(setup);
                }
            }
        }
        panel::Event::Action { id, action, .. } => {
            if let (Some(kind), Some(action)) = (NodeKind::from_node_id(id), Action::from_id(&action)) {
                act(app, job, kind, action);
            }
        }
        panel::Event::Move { ids, target, zone, .. } => {
            if let Some(NodeKind::Operation(op)) = NodeKind::from_node_id(target) {
                for id in ids {
                    if let Some(NodeKind::Stock(setup)) = NodeKind::from_node_id(id)
                        && let Some(at) = solidcraft_manufacture_view::stock::drop_marker(job, setup, op, zone == panel::Zone::Into)
                    {
                        app.manufacture.stock.markers.insert(setup, at);
                        app.manufacture.selected = Some(NodeKind::Stock(setup));
                    }
                }
            }
        }
        _ => {}
    }
}

/// A Manufacture ribbon button: what it opens or runs, the way the job tree's menus do. False
/// for any other command.
pub fn start(app: &mut SolveApp, id: &str) -> bool {
    let action = match id {
        "manufacture.setup.set" => Action::NewSetup,
        "manufacture.tool.set" => Action::OpenLibrary,
        "manufacture.toolpath" => Action::GenerateOutOfDate,
        "manufacture.operation.set" => Action::NewOperation,
        "manufacture.simulate" => Action::Simulate,
        "manufacture.post" => Action::Post,
        "manufacture.stock" => {
            let stock = &mut app.manufacture.stock;
            stock.look = stock.look.next();
            let look = solidcraft_ui_text::tr_by_id(stock.look.label_key()).to_owned();
            app.set_localized_status(crate::tr!(app, "manufacture.stock.now", look = &look), false);
            return true;
        }
        _ => return false,
    };
    let job = match job(app) {
        Ok(job) => job,
        Err(error) => {
            app.set_status(error, true);
            return true;
        }
    };
    let kind = match (action, app.manufacture.selected) {
        // A new operation goes into the selected setup, or the selected operation's setup.
        (Action::NewOperation, Some(NodeKind::Setup(id))) => NodeKind::Setup(id),
        (Action::NewOperation, Some(NodeKind::Operation(op))) => match job.operation(op) {
            Some(op) => NodeKind::Setup(op.setup),
            None => NodeKind::Job,
        },
        (Action::NewOperation, _) => match job.setups.first() {
            Some(setup) => NodeKind::Setup(setup.id),
            None => {
                app.set_status(crate::tr!(app, "manufacture.needs_setup").to_string(), true);
                return true;
            }
        },
        // Simulating runs one setup: the selected one, or the selected operation's.
        (Action::Simulate, Some(NodeKind::Setup(id) | NodeKind::Stock(id))) => NodeKind::Setup(id),
        (Action::Simulate, Some(NodeKind::Operation(op))) => job.operation(op).map_or(NodeKind::Job, |op| NodeKind::Setup(op.setup)),
        _ => NodeKind::Job,
    };
    act(app, &job, kind, action);
    true
}

/// Runs a tree action on `kind`. Each one is a `manufacture.*` command or opens a dialog.
pub fn act(app: &mut SolveApp, job: &Job, kind: NodeKind, action: Action) {
    let result = match (action, kind) {
        (Action::OpenLibrary, _) => {
            app.manufacture.library_open = true;
            Ok(())
        }
        (Action::Edit, NodeKind::Setup(id)) => {
            app.manufacture.setup = Some((id, SetupTab::Machine));
            Ok(())
        }
        (Action::EditStock, NodeKind::Setup(id)) => {
            app.manufacture.setup = Some((id, SetupTab::Stock));
            Ok(())
        }
        (Action::EditOrigin, NodeKind::Setup(id)) => {
            app.manufacture.setup = Some((id, SetupTab::Origin));
            Ok(())
        }
        (Action::Edit, NodeKind::Operation(id)) => {
            if let Some(op) = job.operation(id) {
                app.manufacture.op_form = Some(crate::manufacture_operation::OpForm::edit(op));
                app.manufacture.picked = app.session.selection.clone();
                app.manufacture.preview = None;
            }
            Ok(())
        }
        (Action::NewSetup, _) => new_setup(app, job),
        (Action::Generate, NodeKind::Operation(id)) => {
            generate(app, job, &[id]);
            Ok(())
        }
        (Action::GenerateAll, NodeKind::Setup(setup)) => {
            let ids: Vec<u32> = job.operations.iter().filter(|op| op.setup == setup).map(|op| op.id).collect();
            generate(app, job, &ids);
            Ok(())
        }
        (Action::GenerateAll, _) => {
            let ids: Vec<u32> = job.operations.iter().map(|op| op.id).collect();
            generate(app, job, &ids);
            Ok(())
        }
        (Action::GenerateOutOfDate, _) => {
            let ids: Vec<u32> =
                job.operations.iter().filter(|op| matches!(status(app, job, op), Status::OutOfDate | Status::NotGenerated)).map(|op| op.id).collect();
            generate(app, job, &ids);
            Ok(())
        }
        (Action::Suppress, NodeKind::Operation(id)) => {
            let on = job.operation(id).is_some_and(|op| !op.suppressed);
            app.run("manufacture.operation.set", json!({"id": id, "suppressed": on})).map(drop)
        }
        (Action::Lock, NodeKind::Operation(id)) => {
            let on = job.operation(id).is_some_and(|op| !op.locked);
            app.run("manufacture.operation.set", json!({"id": id, "locked": on})).map(drop)
        }
        (Action::Duplicate, NodeKind::Operation(id)) => duplicate(app, job, id),
        (Action::Delete, NodeKind::Operation(id)) => app.run("manufacture.operation.delete", json!({"id": id})).map(drop),
        (Action::Delete, NodeKind::Setup(id)) => app.run("manufacture.setup.delete", json!({"id": id})).map(drop),
        (Action::Rename, NodeKind::Operation(id) | NodeKind::Setup(id)) => {
            app.manufacture.browser.request_rename(kind.node_id());
            let _ = id;
            Ok(())
        }
        (Action::Simulate, NodeKind::Setup(setup) | NodeKind::Stock(setup)) => {
            crate::manufacture_stock::start_sim(app, job, setup, None);
            Ok(())
        }
        // An operation's menu: its setup's operations up to and including it.
        (Action::Simulate, NodeKind::Operation(id)) => {
            let setup = job.operation(id).map(|op| op.setup);
            let mut ops: Vec<u32> = job.operations.iter().filter(|o| Some(o.setup) == setup && !o.suppressed).map(|o| o.id).collect();
            if let Some(at) = ops.iter().position(|o| *o == id) {
                ops.truncate(at + 1);
            }
            if let Some(setup) = setup {
                crate::manufacture_stock::start_sim(app, job, setup, Some(ops));
            }
            Ok(())
        }
        (Action::Simulate, _) => {
            if let Some(setup) = job.setups.first() {
                crate::manufacture_stock::start_sim(app, job, setup.id, None);
            } else {
                app.set_status(crate::tr!(app, "manufacture.needs_setup").to_string(), true);
            }
            Ok(())
        }
        (Action::StockHere, NodeKind::Operation(id)) => {
            if let Some(op) = job.operation(id)
                && let Some(at) = solidcraft_manufacture_view::stock::drop_marker(job, op.setup, id, true)
            {
                app.manufacture.stock.markers.insert(op.setup, at);
                if app.manufacture.stock.look == crate::manufacture_stock::StockLook::Hidden {
                    app.manufacture.stock.look = crate::manufacture_stock::StockLook::Transparent;
                }
            }
            Ok(())
        }
        (Action::StockStart, NodeKind::Stock(setup)) => {
            app.manufacture.stock.markers.insert(setup, crate::manufacture_stock::StockAt::Start);
            Ok(())
        }
        (Action::StockEnd, NodeKind::Stock(setup)) => {
            app.manufacture.stock.markers.insert(setup, crate::manufacture_stock::StockAt::End);
            Ok(())
        }
        (Action::StockHidden, _) => {
            app.manufacture.stock.look = crate::manufacture_stock::StockLook::Hidden;
            Ok(())
        }
        (Action::StockOpaque, _) => {
            app.manufacture.stock.look = crate::manufacture_stock::StockLook::Opaque;
            Ok(())
        }
        (Action::StockTransparent, _) => {
            app.manufacture.stock.look = crate::manufacture_stock::StockLook::Transparent;
            Ok(())
        }
        (Action::Post, NodeKind::Operation(id)) => {
            crate::manufacture_output::open_post(app, job, Some(vec![id]));
            Ok(())
        }
        (Action::Post, NodeKind::Setup(setup)) => {
            let ops = job.operations.iter().filter(|o| o.setup == setup && !o.suppressed).map(|o| o.id).collect();
            crate::manufacture_output::open_post(app, job, Some(ops));
            Ok(())
        }
        (Action::Post, _) => {
            crate::manufacture_output::open_post(app, job, None);
            Ok(())
        }
        (Action::NewOperation, NodeKind::Setup(setup)) => {
            let sketch = app.session.doc.features.iter().find(|f| matches!(f.kind, solidcraft_engine::doc::FeatureKind::Sketch { .. })).map(|f| f.id);
            let name = crate::tr!(app, "manufacture.op.default_name", number = &(job.operations.len() + 1).to_string()).to_string();
            let value = crate::manufacture_operation::new_operation(job, setup, "contour", sketch, &name);
            app.manufacture.op_form = Some(crate::manufacture_operation::OpForm::create(value));
            app.manufacture.picked = app.session.selection.clone();
            app.manufacture.preview = None;
            Ok(())
        }
        _ => Ok(()),
    };
    if let Err(error) = result {
        app.set_status(error, true);
    }
}

/// A new setup named after the next free number, opened in the setup dialog.
fn new_setup(app: &mut SolveApp, job: &Job) -> Result<(), String> {
    let n = job.setups.len() + 1;
    let name = crate::tr!(app, "manufacture.setup.default_name", number = &n.to_string()).to_string();
    let reply = app.run("manufacture.setup.set", json!({"name": name}))?;
    let id = reply.pointer("/setup/id").or_else(|| reply.get("id")).and_then(Value::as_u64).and_then(|id| u32::try_from(id).ok());
    if let Some(id) = id {
        app.manufacture.selected = Some(NodeKind::Setup(id));
        app.manufacture.setup = Some((id, SetupTab::Machine));
    }
    Ok(())
}

/// A copy of operation `id`, placed after it in its setup.
fn duplicate(app: &mut SolveApp, job: &Job, id: u32) -> Result<(), String> {
    let Some(op) = job.operation(id) else { return Ok(()) };
    let mut params = serde_json::to_value(op).map_err(|e| e.to_string())?;
    if let Some(map) = params.as_object_mut() {
        map.remove("id");
        let copy = crate::tr!(app, "manufacture.operation.copy_name", name = &op.name).to_string();
        map.insert("name".into(), Value::String(copy));
    }
    app.run("manufacture.operation.set", params).map(drop)
}

/// Starts generating the toolpaths of `ids` off the window thread, skipping suppressed and locked
/// operations and those already being generated. Each result is recorded with the fingerprint of
/// what it was planned from ([`tick`] takes them up). In the browser, or when no thread can start,
/// it plans here.
pub fn generate(app: &mut SolveApp, job: &Job, ids: &[u32]) {
    app.manufacture.flags = Flags::of(job);
    for &id in ids {
        // A locked operation keeps the toolpath it has; one it has none of yet (toolpaths are not
        // saved) is generated once.
        let flags = &app.manufacture.flags;
        let locked_with_path = flags.locked.contains(&id) && app.manufacture.plans.contains_key(&id);
        if flags.suppressed.contains(&id) || locked_with_path || app.manufacture.running.iter().any(|r| r.op == id) {
            continue;
        }
        let Some(op) = job.operation(id) else { continue };
        let fingerprint = fingerprint_now(app, job, op);
        let inputs = match solidcraft_engine_manufacture::plan_inputs(&app.session, id, TOLERANCE) {
            Ok(inputs) => inputs,
            Err(e) => {
                app.manufacture.paths.finish(id, fingerprint, Err(e.to_string()));
                continue;
            }
        };
        app.manufacture.paths.start(id);
        match spawn(inputs.clone()) {
            Some(done) => app.manufacture.running.push(Running { op: id, fingerprint, setup: inputs.setup.clone(), done }),
            None => {
                let result = inputs.run().map_err(|e| e.to_string());
                take_up(app, id, fingerprint, &inputs.setup, result);
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn spawn(inputs: PlanInputs) -> Option<Receiver<Result<Plan, String>>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("toolpath".into())
        .spawn(move || {
            let _ = tx.send(inputs.run().map_err(|e| e.to_string()));
        })
        .ok()
        .map(|_| rx)
}

#[cfg(target_arch = "wasm32")]
fn spawn(_inputs: PlanInputs) -> Option<Receiver<Result<Plan, String>>> {
    None
}

/// Records a finished plan of `op`: its summary for the tree and the path for the viewport.
fn take_up(app: &mut SolveApp, op: u32, fingerprint: u64, setup: &solidcraft_manufacture_model::Setup, result: Result<Plan, String>) {
    match result {
        Ok(plan) => {
            let points: Vec<(cad_values::Vec3, bool)> =
                plan.toolpath.points(DRAW_TOLERANCE).into_iter().take(MAX_DRAWN_POINTS).map(|(p, cut)| (setup.to_model(p), cut)).collect();
            app.manufacture.drawn.insert(op, Arc::new(points));
            let start = cad_values::Vec3::new(0.0, 0.0, setup.clearance);
            let stats = plan.toolpath.stats(start, RAPID_RATE);
            let summary = tree::Summary::from_reply(&json!({
                "moves": plan.toolpath.moves.len(),
                "stats": serde_json::to_value(stats).unwrap_or(Value::Null),
                "warnings": plan.warnings,
            }));
            app.manufacture.plans.insert(op, Arc::new(plan));
            app.manufacture.paths.finish(op, fingerprint, Ok(summary));
        }
        Err(e) => app.manufacture.paths.finish(op, fingerprint, Err(e)),
    }
}

/// Takes up the toolpaths the workers have finished. True while any is still being planned.
pub fn tick(app: &mut SolveApp) -> bool {
    let running = std::mem::take(&mut app.manufacture.running);
    let mut still = Vec::new();
    for run in running {
        match run.done.try_recv() {
            Ok(result) => take_up(app, run.op, run.fingerprint, &run.setup, result),
            Err(TryRecvError::Empty) => still.push(run),
            Err(TryRecvError::Disconnected) => app.manufacture.paths.cancel(run.op),
        }
    }
    app.manufacture.running = still;
    !app.manufacture.running.is_empty()
}

/// The operations whose toolpaths the viewport shows: the selected operation, the operations of
/// the selected setup, or every operation.
fn shown(ui: &ManufactureUi, op: u32) -> bool {
    match ui.selected {
        Some(NodeKind::Operation(id)) => id == op,
        Some(NodeKind::Setup(id)) => ui.setup_of.get(&op) == Some(&id),
        _ => true,
    }
}

/// Draws the toolpaths in the viewport while the Manufacture tab is open: cutting moves in the
/// accent colour, rapids thin and dim, and an out-of-date path dashed until it is generated again.
pub(crate) fn paint(app: &SolveApp, painter: &egui::Painter, proj: &crate::viewport::Proj) {
    if !active(app) {
        return;
    }
    if crate::manufacture_stock::paint_sim(app, painter, proj) {
        return;
    }
    let t = solidcraft_theme::Tokens::get();
    let ui = &app.manufacture;
    let editing = ui.op_form.as_ref().and_then(|f| f.id);
    let preview = ui.preview.as_ref().filter(|_| ui.op_form.as_ref().is_some_and(|f| f.preview)).map(|(_, points)| (u32::MAX, points));
    for (op, points) in ui.drawn.iter().map(|(op, points)| (*op, points)).chain(preview) {
        let op = &op;
        let replaced = preview.is_some() && editing == Some(*op);
        if replaced || (*op != u32::MAX && (ui.flags.suppressed.contains(op) || !shown(ui, *op))) {
            continue;
        }
        let dashed = ui.stale.contains(op);
        let mut last: Option<egui::Pos2> = None;
        for (p, cut) in points.iter() {
            let Some(at) = proj.to_screen(*p) else {
                last = None;
                continue;
            };
            if let Some(from) = last {
                let stroke = if *cut { egui::Stroke::new(1.6, t.accent) } else { egui::Stroke::new(0.8, t.text_dim) };
                if dashed {
                    painter.extend(egui::Shape::dashed_line(&[from, at], stroke, 4.0, 3.0));
                } else {
                    painter.line_segment([from, at], stroke);
                }
            }
            last = Some(at);
        }
    }
}

/// The operation panel docked on the right: the form, then on OK `manufacture.operation.set` and
/// a fresh toolpath for it (unless it is locked). Cancel leaves the job as it was.
pub(crate) fn operation_panel(app: &mut SolveApp, ui: &mut egui::Ui) {
    let Some(mut form) = app.manufacture.op_form.take() else { return };
    let job = match job(app) {
        Ok(job) => job,
        Err(error) => {
            ui.label(crate::tr!(app, "manufacture.job_unreadable", error = &error));
            app.manufacture.op_form = Some(form);
            return;
        }
    };
    take_view_picks(app, &mut form);
    match crate::manufacture_operation::contents(app, ui, &job, &mut form) {
        Some(true) => match app.run("manufacture.operation.set", form.params()) {
            Ok(reply) => {
                app.manufacture.preview = None;
                app.manufacture.preview_run = None;
                let id = reply.pointer("/operation/id").or_else(|| reply.get("id")).and_then(Value::as_u64).and_then(|id| u32::try_from(id).ok());
                if let (Some(id), Ok(job)) = (id.or(form.id), self::job(app)) {
                    app.manufacture.selected = Some(NodeKind::Operation(id));
                    generate(app, &job, &[id]);
                }
                return;
            }
            Err(error) => form.error = Some(error),
        },
        Some(false) => {
            app.manufacture.preview = None;
            app.manufacture.preview_run = None;
            return;
        }
        None => {}
    }
    if preview(app, &job, &form) {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
    }
    app.manufacture.op_form = Some(form);
}

/// While the Geometry tab is open, a new selection of sketch profiles in the view (or of a sketch
/// in the Browser) becomes the operation's geometry. The selection the panel opened with is not
/// taken: only what is picked after.
fn take_view_picks(app: &mut SolveApp, form: &mut crate::manufacture_operation::OpForm) {
    use solidcraft_engine::Sel;
    if form.tab != crate::manufacture_operation::OpTab::Geometry || app.session.selection == app.manufacture.picked {
        return;
    }
    app.manufacture.picked = app.session.selection.clone();
    let doc = &app.session.doc;
    let picks: Vec<(u64, Option<usize>)> = app
        .session
        .selection
        .iter()
        .filter_map(|sel| match sel {
            Sel::Profile { sketch, index } => Some((*sketch, Some(*index))),
            Sel::Feature { id } if matches!(doc.feature(*id).map(|f| &f.kind), Some(solidcraft_engine::doc::FeatureKind::Sketch { .. })) => {
                Some((*id, None))
            }
            _ => None,
        })
        .collect();
    solidcraft_manufacture_view::forms::take_picks(&mut form.value, &picks);
}

/// Plans the typed values in the background when they changed (an edited operation only: a new
/// one has no geometry read yet). True while a preview is being planned.
fn preview(app: &mut SolveApp, job: &Job, form: &crate::manufacture_operation::OpForm) -> bool {
    if let Some((key, setup, done)) = app.manufacture.preview_run.take() {
        match done.try_recv() {
            Ok(Ok(plan)) => {
                let points =
                    plan.toolpath.points(DRAW_TOLERANCE).into_iter().take(MAX_DRAWN_POINTS).map(|(p, cut)| (setup.to_model(p), cut)).collect();
                app.manufacture.preview = Some((key, Arc::new(points)));
            }
            Ok(Err(_)) | Err(TryRecvError::Disconnected) => app.manufacture.preview = None,
            Err(TryRecvError::Empty) => {
                app.manufacture.preview_run = Some((key, setup, done));
                return true;
            }
        }
    }
    let (Some(id), true, Some(op)) = (form.id, form.preview, form.operation()) else {
        app.manufacture.preview = None;
        return false;
    };
    let key = debug_hash(&form.value);
    if app.manufacture.preview.as_ref().is_some_and(|(k, _)| *k == key) {
        return false;
    }
    let Ok(mut inputs) = solidcraft_engine_manufacture::plan_inputs(&app.session, id, TOLERANCE) else { return false };
    if let Some(tool) = job.tool(op.tool) {
        inputs.tool = tool.clone();
    }
    inputs.operation = op;
    let setup = inputs.setup.clone();
    match spawn(inputs.clone()) {
        Some(done) => {
            app.manufacture.preview_run = Some((key, setup, done));
            true
        }
        None => {
            if let Ok(plan) = inputs.run() {
                let points =
                    plan.toolpath.points(DRAW_TOLERANCE).into_iter().take(MAX_DRAWN_POINTS).map(|(p, cut)| (setup.to_model(p), cut)).collect();
                app.manufacture.preview = Some((key, Arc::new(points)));
            }
            false
        }
    }
}
