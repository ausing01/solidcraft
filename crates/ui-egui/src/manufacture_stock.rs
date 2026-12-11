//! The stock in the Manufacture workspace: the stock model drawn while programming, and the
//! simulation that plays a setup's operations in the viewport.
//!
//! **The stock model.** Each setup's operations are run once over its stock, off the window
//! thread, from the toolpaths last generated (nothing is planned again: an out-of-date toolpath
//! cuts as it is drawn, dashed). The stock after each operation is kept, so the marker in the job
//! tree moves from one operation to another at once. The stock drawn is the one the operations
//! above the marker leave, hidden, opaque or see-through ([`StockLook`]).
//!
//! **The simulation.** Simulate opens a player along the bottom of the viewport: play, pause,
//! step to the previous or next operation, drag the time, change the speed. The stock is cut as
//! the tool moves; the tool and the moves done so far of the operation running are drawn. Check
//! Collisions opens the collision report (`manufacture.simulate`).
//!
//! The maths (the run, the height map, the meshes) is solidcore's `manufacture-geom`; the marker,
//! the looks and the player's clock are `solidcraft_manufacture_view::stock`. This module keeps
//! the window's state and draws.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};

use solidcraft_manufacture_model::{Grid, Job, Plan, Runner, Setup, SimOp, Stock, Tool, Tris};
use solidcraft_manufacture_view::stock::{self as logic, Player};
pub use solidcraft_manufacture_view::stock::{StockAt, StockLook};

use crate::SolveApp;
use crate::manufacture_tree::NodeKind;

/// Most cells of the stock model's grid (it is cut once per change of the toolpaths).
const STOCK_CELLS: f64 = 90_000.0;
/// Most cells of the simulation's grid (it is drawn again while it plays).
const SIM_CELLS: f64 = 60_000.0;
/// Smallest cell either uses (mm).
const MIN_CELL: f64 = 0.2;
/// Grid cells the simulation may cut in one frame; past it the stock catches up next frame.
const FRAME_WORK: f64 = 4.0e6;
/// Sides of the drawn tool.
const TOOL_SIDES: usize = 32;
/// Opacity of the see-through stock (0 to 255).
const SEE_THROUGH: u8 = 90;

/// Triangles in model space for the GPU: each corner's position and normal.
type Drawn = Arc<Vec<[[f32; 3]; 2]>>;

/// The stock after each operation of one setup.
struct StockRun {
    key: u64,
    setup: Setup,
    grid: Grid,
    floor: f64,
    top: f64,
    /// The operations run, in order, and the stock heights after each.
    ops: Vec<u32>,
    after: Vec<Vec<f32>>,
}

/// What the window keeps of the stock: not saved in the design.
#[derive(Default)]
pub struct StockState {
    /// How the stock model is drawn outside the simulation.
    pub look: StockLook,
    /// Each setup's stock marker; a setup not here has its marker at the end.
    pub markers: HashMap<u32, StockAt>,
    run: Option<StockRun>,
    pending: Option<(u64, Receiver<Result<StockRun, String>>)>,
    /// Why the last run failed, with its key (not run again until something changes).
    failed: Option<(u64, String)>,
    /// The stock model drawn, with the key it was built for.
    drawn: Option<(u64, Drawn)>,
    /// The simulation, while its player is open.
    pub sim: Option<SimView>,
}

impl std::fmt::Debug for StockState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StockState").field("look", &self.look).field("markers", &self.markers).finish_non_exhaustive()
    }
}

/// The simulation of one setup, played in the viewport.
pub struct SimView {
    pub setup: Setup,
    runner: Runner,
    pub player: Player,
    /// Each operation's start and end time, id and name.
    spans: Vec<(f64, f64)>,
    ops: Vec<(u32, String)>,
    /// Each operation's tool as triangles in work coordinates.
    tools: Vec<Option<Arc<Tris>>>,
    /// The stock drawn, with the move count it shows.
    drawn: Option<(usize, Drawn)>,
    /// The tool's tip now (work coordinates) and the operation running.
    tip: Option<(cad_values::Vec3, usize)>,
    last_ms: Option<f64>,
}

/// The grid cell for `stock` with at most about `cells` cells.
fn cell_for(stock: &Stock, cells: f64) -> f64 {
    let area = (stock.max[0] - stock.min[0]).abs() * (stock.max[1] - stock.min[1]).abs();
    let cell = (area / cells).sqrt();
    if cell.is_finite() { cell.max(MIN_CELL) } else { 1.0 }
}

/// The setup's operations that cut, in order, with the generated plan and tool of each: those
/// not suppressed, with a toolpath, in `only` when given.
fn cutting_ops(app: &SolveApp, job: &Job, setup: u32, only: Option<&[u32]>) -> Vec<(u32, Tool, Arc<Plan>)> {
    logic::setup_operations(job, setup)
        .into_iter()
        .filter(|o| !o.suppressed && only.is_none_or(|ids| ids.contains(&o.id)))
        .filter_map(|o| Some((o.id, job.tool(o.tool)?.clone(), app.manufacture.plans.get(&o.id)?.clone())))
        .collect()
}

/// The setup whose stock is shown now: the operation being edited's, else the selection's.
fn current_setup(app: &SolveApp, job: &Job) -> Option<u32> {
    let editing = app.manufacture.op_form.as_ref().and_then(|f| f.id);
    let (setup, op) = match app.manufacture.selected {
        Some(NodeKind::Setup(id) | NodeKind::Stock(id)) => (Some(id), None),
        Some(NodeKind::Operation(id)) => (None, Some(id)),
        _ => (None, None),
    };
    logic::shown_setup(job, setup, editing.or(op))
}

/// The marker of `setup`.
pub fn marker(app: &SolveApp, setup: u32) -> StockAt {
    app.manufacture.stock.markers.get(&setup).copied().unwrap_or_default()
}

/// Keeps the stock model up to date for the job: starts a run when the toolpaths of the shown
/// setup changed, takes up a finished one and builds the mesh the marker asks for. Called each
/// frame the Job panel is drawn. True while a run is under way or the stock drawn changed (the
/// viewport, drawn before the panel, takes it up next frame).
pub fn update(app: &mut SolveApp, job: &Job) -> bool {
    take_up(app);
    if app.manufacture.stock.look == StockLook::Hidden || app.manufacture.stock.sim.is_some() {
        return app.manufacture.stock.pending.is_some();
    }
    let Some(setup_id) = current_setup(app, job) else {
        app.manufacture.stock.drawn = None;
        return false;
    };
    let Some(setup) = job.setup(setup_id).cloned() else { return false };
    let Some(stock) = setup.stock else {
        app.manufacture.stock.drawn = None;
        return false;
    };
    let ops = cutting_ops(app, job, setup_id, None);
    let key = {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        format!("{setup:?}").hash(&mut h);
        for (id, tool, plan) in &ops {
            (id, Arc::as_ptr(plan) as usize, format!("{tool:?}")).hash(&mut h);
        }
        h.finish()
    };
    let state = &mut app.manufacture.stock;
    let have = state.run.as_ref().is_some_and(|r| r.key == key);
    let waiting = state.pending.as_ref().is_some_and(|(k, _)| *k == key);
    let refused = state.failed.as_ref().is_some_and(|(k, _)| *k == key);
    if !have && !waiting && !refused {
        let cell = cell_for(&stock, STOCK_CELLS);
        let tools: Vec<Tool> = ops.iter().map(|(_, t, _)| t.clone()).collect();
        let plans: Vec<(u32, Arc<Plan>)> = ops.iter().map(|(id, _, p)| (*id, p.clone())).collect();
        let job_setup = setup.clone();
        let work = move || -> Result<StockRun, String> {
            let sim_ops: Vec<SimOp> =
                plans.iter().zip(&tools).map(|((id, plan), tool)| SimOp { operation: *id, tool, toolpath: &plan.toolpath }).collect();
            let (grid, after) =
                solidcraft_manufacture_model::stock_after_operations(&stock, &sim_ops, cell, job_setup.clearance).map_err(|e| e.to_string())?;
            Ok(StockRun {
                key,
                setup: job_setup,
                grid,
                floor: stock.min[2],
                top: stock.max[2],
                ops: plans.iter().map(|(id, _)| *id).collect(),
                after,
            })
        };
        match spawn(work) {
            Ok(rx) => state.pending = Some((key, rx)),
            Err(result) => finish(state, key, *result),
        }
    }
    // The mesh for the marker.
    let marker = marker(app, setup_id);
    let state = &mut app.manufacture.stock;
    let before = state.drawn.as_ref().map(|(k, _)| *k);
    if let Some(run) = state.run.as_ref().filter(|r| r.setup.id == setup_id) {
        let cut = logic::cut_by(job, setup_id, marker);
        let index = run.ops.iter().rposition(|id| cut.contains(id));
        let mesh_key = {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (run.key, index).hash(&mut h);
            h.finish()
        };
        if state.drawn.as_ref().is_none_or(|(k, _)| *k != mesh_key) {
            let raw;
            let heights: &[f32] = match index.and_then(|i| run.after.get(i)) {
                Some(h) => h,
                None => {
                    raw = vec![run.top as f32; run.grid.cells()];
                    &raw
                }
            };
            state.drawn = to_model(&run.setup, solidcraft_manufacture_model::height_mesh(&run.grid, heights, run.floor)).map(|m| (mesh_key, m));
        }
    } else {
        state.drawn = None;
    }
    let changed = state.drawn.as_ref().map(|(k, _)| *k) != before;
    state.pending.is_some() || changed
}

fn finish(state: &mut StockState, key: u64, result: Result<StockRun, String>) {
    match result {
        Ok(run) => {
            state.run = Some(run);
            state.failed = None;
        }
        Err(e) => state.failed = Some((key, e)),
    }
}

fn take_up(app: &mut SolveApp) {
    let state = &mut app.manufacture.stock;
    let Some((key, rx)) = state.pending.take() else { return };
    match rx.try_recv() {
        Ok(result) => finish(state, key, result),
        Err(TryRecvError::Empty) => state.pending = Some((key, rx)),
        Err(TryRecvError::Disconnected) => state.failed = Some((key, String::new())),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn spawn(
    work: impl FnOnce() -> Result<StockRun, String> + Send + 'static,
) -> Result<Receiver<Result<StockRun, String>>, Box<Result<StockRun, String>>> {
    let (tx, rx) = std::sync::mpsc::channel();
    // The work moves into the thread; when no thread starts it is run here instead.
    let work = Arc::new(std::sync::Mutex::new(Some(work)));
    let mine = work.clone();
    let started = std::thread::Builder::new().name("stock".into()).spawn(move || {
        if let Some(job) = mine.lock().ok().and_then(|mut w| w.take()) {
            let _ = tx.send(job());
        }
    });
    match started {
        Ok(_) => Ok(rx),
        Err(_) => {
            let job = work.lock().ok().and_then(|mut w| w.take());
            Err(Box::new(job.map_or_else(|| Err(String::new()), |job| job())))
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn spawn(
    work: impl FnOnce() -> Result<StockRun, String> + Send + 'static,
) -> Result<Receiver<Result<StockRun, String>>, Box<Result<StockRun, String>>> {
    Err(Box::new(work()))
}

/// Triangles in a setup's work coordinates, moved to model space for drawing.
fn to_model(setup: &Setup, tris: solidcraft_manufacture_model::Result<Tris>) -> Option<Drawn> {
    let tris = tris.ok()?;
    Some(Arc::new(tris.positions.iter().zip(&tris.normals).map(|(p, n)| [setup.to_model(*p).to_f32(), setup.dir_to_model(*n).to_f32()]).collect()))
}

/// What the stock drawn depends on, for the viewport's highlight scene key.
pub fn scene_key(app: &SolveApp) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let state = &app.manufacture.stock;
    if !crate::manufacture_ui::active(app) {
        return 0;
    }
    if let Some(sim) = &state.sim {
        sim.drawn.as_ref().map(|(step, m)| (*step, Arc::as_ptr(m) as usize)).hash(&mut h);
        sim.tip.map(|(p, op)| ([p.x, p.y, p.z].map(f64::to_bits), op)).hash(&mut h);
    } else {
        state.look.hash(&mut h);
        state.drawn.as_ref().map(|(k, _)| *k).hash(&mut h);
    }
    h.finish()
}

/// Draws the stock (and, while simulating, the tool) into the viewport's highlight scene.
pub fn draw(app: &SolveApp, sc: &mut crate::gpu::GpuScene) {
    if !crate::manufacture_ui::active(app) {
        return;
    }
    let t = solidcraft_theme::Tokens::get();
    let state = &app.manufacture.stock;
    let stock = t.preview_new;
    if let Some(sim) = &state.sim {
        if let Some((_, mesh)) = &sim.drawn {
            let c = sc.color([stock.r(), stock.g(), stock.b(), 255]);
            for [p, n] in mesh.iter() {
                sc.tri(*p, *n, c);
            }
        }
        if let Some((tip, op)) = sim.tip
            && let Some(Some(tool)) = sim.tools.get(op)
        {
            let ink = t.manipulator;
            let c = sc.color([ink.r(), ink.g(), ink.b(), 255]);
            for (p, n) in tool.positions.iter().zip(&tool.normals) {
                sc.tri(sim.setup.to_model(*p + tip).to_f32(), sim.setup.dir_to_model(*n).to_f32(), c);
            }
        }
        return;
    }
    let Some((_, mesh)) = &state.drawn else { return };
    match state.look {
        StockLook::Hidden => {}
        StockLook::Opaque => {
            let c = sc.color([stock.r(), stock.g(), stock.b(), 255]);
            for [p, n] in mesh.iter() {
                sc.tri(*p, *n, c);
            }
        }
        StockLook::Transparent => {
            let c = sc.color([stock.r(), stock.g(), stock.b(), SEE_THROUGH]);
            for [p, n] in mesh.iter() {
                sc.trans_tri(*p, *n, c);
            }
        }
    }
}

/// Starts the simulation of `setup`'s operations (only those of `only` when given) from their
/// generated toolpaths. Operations without one are generated first and the simulation waits.
pub fn start_sim(app: &mut SolveApp, job: &Job, setup: u32, only: Option<Vec<u32>>) {
    let Some(s) = job.setup(setup).cloned() else { return };
    let Some(stock) = s.stock else {
        app.set_status(crate::tr!(app, "manufacture.sim.no_stock").to_string(), true);
        return;
    };
    let wanted: Vec<u32> = logic::setup_operations(job, setup)
        .into_iter()
        .filter(|o| !o.suppressed && only.as_ref().is_none_or(|ids| ids.contains(&o.id)))
        .map(|o| o.id)
        .collect();
    if wanted.is_empty() {
        app.set_status(crate::tr!(app, "manufacture.sim.no_operations").to_string(), true);
        return;
    }
    let missing: Vec<u32> = wanted.iter().copied().filter(|id| !app.manufacture.plans.contains_key(id)).collect();
    if !missing.is_empty() {
        crate::manufacture_ui::generate(app, job, &missing);
        app.set_status(crate::tr!(app, "manufacture.sim.generate_first").to_string(), true);
        return;
    }
    let ops = cutting_ops(app, job, setup, Some(&wanted));
    let sim_ops: Vec<SimOp> = ops.iter().map(|(id, tool, plan)| SimOp { operation: *id, tool, toolpath: &plan.toolpath }).collect();
    let runner = match Runner::new(&stock, &sim_ops, cell_for(&stock, SIM_CELLS), s.clearance, crate::manufacture_ui::RAPID_RATE) {
        Ok(r) => r,
        Err(e) => {
            app.set_status(e.to_string(), true);
            return;
        }
    };
    let spans = logic::operation_spans(runner.times(), &runner.operations().iter().map(|o| (o.first_step, o.steps)).collect::<Vec<_>>());
    let names = ops.iter().map(|(id, _, _)| (*id, job.operation(*id).map(|o| o.name.clone()).unwrap_or_default())).collect();
    let tools = ops.iter().map(|(_, tool, _)| solidcraft_manufacture_model::tool_mesh(tool, TOOL_SIDES).ok().map(Arc::new)).collect();
    let mut player = Player::new(runner.duration());
    player.playing = true;
    app.manufacture.stock.sim = Some(SimView { setup: s, runner, player, spans, ops: names, tools, drawn: None, tip: None, last_ms: None });
    // The other dialogs and the operation panel close: the simulation has the viewport.
    app.manufacture.simulate = None;
}

/// Moves the simulation on: the clock, the stock cut to it (a few frames to catch up after a
/// long jump), the tool's place and the stock mesh. True while it needs more frames.
pub fn tick_sim(app: &mut SolveApp) -> bool {
    let Some(sim) = app.manufacture.stock.sim.as_mut() else { return false };
    let now = crate::now_ms();
    if let Some(last) = sim.last_ms {
        sim.player.tick((now - last) / 1000.0);
    }
    sim.last_ms = Some(now);
    let seconds = sim.player.seconds;
    let done = sim.runner.step_at(seconds);
    let caught_up = sim.runner.advance_limited(done, FRAME_WORK);
    // The tool: part way along the move under way.
    let times = sim.runner.times();
    sim.tip = sim.runner.segments().get(done).map(|seg| {
        let start = if done == 0 { 0.0 } else { times.get(done - 1).copied().unwrap_or(0.0) };
        let end = times.get(done).copied().unwrap_or(start);
        let t = if end > start { (seconds - start) / (end - start) } else { 1.0 };
        (seg.point_at(t), seg.op)
    });
    if sim.tip.is_none()
        && let Some(last) = sim.runner.segments().last()
    {
        sim.tip = Some((last.to, last.op));
    }
    let step = sim.runner.step();
    if sim.drawn.as_ref().is_none_or(|(s, _)| *s != step) {
        let mesh = solidcraft_manufacture_model::height_mesh(sim.runner.grid(), sim.runner.heights(), sim.runner.floor());
        sim.drawn = to_model(&sim.setup, mesh).map(|m| (step, m));
    }
    sim.player.playing || !caught_up
}

/// Draws the moves done so far of the operation running, while simulating: cutting moves in the
/// accent colour, rapids thin and dim. True when the simulation is drawn (the toolpaths are not).
pub fn paint_sim(app: &SolveApp, painter: &egui::Painter, proj: &crate::viewport::Proj) -> bool {
    let Some(sim) = &app.manufacture.stock.sim else { return false };
    let t = solidcraft_theme::Tokens::get();
    let Some((tip, op)) = sim.tip else { return true };
    let done = sim.runner.step_at(sim.player.seconds);
    let Some(run_op) = sim.runner.operations().get(op) else { return true };
    let segs = sim.runner.segments();
    let to_screen = |p: cad_values::Vec3| proj.to_screen(sim.setup.to_model(p));
    for seg in segs.iter().skip(run_op.first_step).take(done.saturating_sub(run_op.first_step).min(run_op.steps) + 1) {
        let last = std::ptr::eq(seg, segs.get(done).unwrap_or(seg)) && done < segs.len();
        let mut points = vec![seg.from];
        if last {
            points.push(tip);
        } else {
            points.extend(seg.points(0.05));
        }
        let stroke = if seg.rapid { egui::Stroke::new(0.8, t.text_dim) } else { egui::Stroke::new(1.6, t.accent) };
        for w in points.windows(2) {
            if let [a, b] = w
                && let (Some(a), Some(b)) = (to_screen(*a), to_screen(*b))
            {
                painter.line_segment([a, b], stroke);
            }
        }
    }
    true
}

/// Formats machine time as minutes and seconds.
fn clock(seconds: f64) -> String {
    let s = seconds.max(0.0).round() as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

/// A transport button: a compact button with its mark drawn on it.
fn transport(ui: &mut egui::Ui, what: &str, tip: &str) -> egui::Response {
    let r = crate::ui_kit::compact_button(ui, " ", tip, true, false);
    let ink = solidcraft_theme::Tokens::get().text;
    crate::ui_kit::icons::glyphs::transport_glyph(ui.painter(), r.rect.center(), what, ink);
    r
}

/// The simulation's player along the bottom of the viewport.
pub fn player(app: &mut SolveApp, ctx: &egui::Context, proj: &crate::viewport::Proj) {
    if !crate::manufacture_ui::active(app) {
        app.manufacture.stock.sim = None;
        return;
    }
    if tick_sim(app) {
        ctx.request_repaint();
    }
    let Some(mut sim) = app.manufacture.stock.sim.take() else { return };
    let tk = solidcraft_theme::Tokens::get();
    let available = crate::shell::workspace_content(app, crate::shell::content_rect(app, proj.rect));
    let width = (tk.form_card_width * 3.0).min(available.width() - 2.0 * tk.space_16).max(0.0);
    let at = egui::pos2(available.center().x - width * 0.5, available.bottom() - tk.space_16);
    let mut close = false;
    let mut check = false;
    let running = logic::operation_at(&sim.spans, sim.player.seconds);
    let op_name = running.and_then(|i| sim.ops.get(i)).map_or("", |(_, n)| n.as_str()).to_owned();
    let count = sim.ops.len();
    let shown = crate::ui_kit::Container::new(ctx, crate::ui_kit::Surface::Canvas)
        .area(egui::Id::unique("sc_manufacture_player"))
        .fixed_pos(at)
        .pivot(egui::Align2::LEFT_BOTTOM)
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            crate::ui_kit::Container::popup_frame(ui.style()).fill(tk.dialog_body).inner_margin(tk.space_8).show(ui, |ui| {
                crate::ui_kit::scope(ui, |ui| {
                    ui.set_width(width);
                    let title = crate::tr!(
                        app,
                        "manufacture.sim.now",
                        operation = &op_name,
                        index = &running.map_or(0, |i| i + 1).to_string(),
                        count = &count.to_string()
                    );
                    // The operation running, with Check Collisions and Close at the right. Widths are
                    // measured and the row runs left to right, so nothing is squeezed or elided.
                    let check_label = crate::tr!("manufacture.sim.check");
                    let close_label = crate::tr!("manufacture.sim.close");
                    ui.horizontal(|ui| {
                        let gap = ui.spacing().item_spacing.x;
                        let buttons =
                            crate::ui_kit::ContentWidth::button(ui, check_label) + crate::ui_kit::ContentWidth::button(ui, close_label) + gap;
                        // Kit text fills the width it is given, so the title gets only what the buttons leave.
                        fixed(ui, ui.available_width() - buttons - gap, |ui| crate::ui_kit::text(ui, &title, crate::ui_kit::Text::Note("operation")));
                        check = crate::ui_kit::button(ui, check_label, crate::ui_kit::Button::Normal).clicked();
                        close = crate::ui_kit::button(ui, close_label, crate::ui_kit::Button::Normal).clicked();
                    });
                    // The transport, the time, the scrubber filling the rest, and the speed.
                    ui.horizontal(|ui| {
                        if transport(ui, "first", crate::tr!("manufacture.sim.previous")).clicked()
                            && let Some(s) = logic::step_operation(&sim.spans, sim.player.seconds, false)
                        {
                            sim.player.seek(s);
                        }
                        let (what, tip) = if sim.player.playing {
                            ("pause", crate::tr!("manufacture.sim.pause"))
                        } else {
                            ("play", crate::tr!("manufacture.sim.play"))
                        };
                        if transport(ui, what, tip).clicked() {
                            sim.player.toggle();
                        }
                        if transport(ui, "last", crate::tr!("manufacture.sim.next")).clicked()
                            && let Some(s) = logic::step_operation(&sim.spans, sim.player.seconds, true)
                        {
                            sim.player.seek(s);
                        }
                        let time = format!("{} / {}", clock(sim.player.seconds), clock(sim.player.duration));
                        let time_width = crate::ui_kit::ContentWidth::monospace(ui, &format!("{0} / {0}", clock(sim.player.duration)));
                        fixed(ui, time_width, |ui| crate::ui_kit::text(ui, &time, crate::ui_kit::Text::MonoNote("time")));
                        let gap = ui.spacing().item_spacing.x;
                        let speed = format!("{}\u{d7}", sim.player.rate());
                        // The widest rate keeps the row still while the speed changes.
                        let speed_width = crate::ui_kit::ContentWidth::monospace(ui, "100\u{d7}");
                        let tail = 2.0 * tk.control_height + speed_width + 4.0 * gap;
                        let rest = (ui.available_width() - tail).max(tk.control_height);
                        ui.allocate_ui_with_layout(egui::vec2(rest, tk.control_height), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.set_width(rest);
                            ui.spacing_mut().slider_width = rest;
                            let mut seconds = sim.player.seconds;
                            let duration = sim.player.duration.max(1e-3);
                            if crate::ui_kit::slider(
                                ui,
                                &mut seconds,
                                0.0..=duration,
                                crate::ui_kit::Slider { format: |_| String::new(), show_value: false, ..Default::default() },
                            )
                            .changed()
                            {
                                sim.player.seek(seconds);
                            }
                        });
                        if crate::ui_kit::compact_button(ui, "\u{2212}", crate::tr!("manufacture.sim.slower"), sim.player.speed > 0, false).clicked()
                        {
                            sim.player.change_speed(false);
                        }
                        fixed(ui, speed_width, |ui| crate::ui_kit::text(ui, &speed, crate::ui_kit::Text::MonoNote("speed")));
                        if crate::ui_kit::compact_button(
                            ui,
                            "+",
                            crate::tr!("manufacture.sim.faster"),
                            sim.player.speed + 1 < logic::SPEEDS.len(),
                            false,
                        )
                        .clicked()
                        {
                            sim.player.change_speed(true);
                        }
                    });
                });
            });
        });
    crate::scenario::publish_rect("manufacture_player", shown.response.rect);
    if check {
        let ops: Vec<u32> = sim.ops.iter().map(|(id, _)| *id).collect();
        let setup = sim.setup.id;
        if let Ok(job) = crate::manufacture_ui::job(app) {
            crate::manufacture_output::open_simulate(app, &job, Some(setup), Some(ops));
        }
    }
    if !close {
        app.manufacture.stock.sim = Some(sim);
    }
}

/// Lay `add` out in exactly `width` points of the row, since kit text takes all the width it is given.
fn fixed<R>(ui: &mut egui::Ui, width: f32, add: impl FnOnce(&mut egui::Ui) -> R) {
    let width = width.max(0.0);
    let height = solidcraft_theme::Tokens::get().control_height;
    ui.allocate_ui_with_layout(egui::vec2(width, height), egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.set_width(width);
        add(ui);
    });
}

/// The marker row's detail: its look ("See-through") or that the stock is being cut.
pub fn marker_detail(app: &SolveApp) -> String {
    let state = &app.manufacture.stock;
    if state.pending.is_some() {
        return crate::tr!(app, "manufacture.stock.cutting").to_string();
    }
    if let Some((_, e)) = &state.failed
        && !e.is_empty()
    {
        return e.clone();
    }
    solidcraft_ui_text::tr_by_id(state.look.label_key()).to_owned()
}
