//! The Simulate and Post dialogs of the Manufacture workspace.
//!
//! Post writes the job's operations (suppressed ones left out) as a program for a machine:
//! the setup's machine unless another is picked. It shows the program, read back and checked
//! against the toolpaths, and saves it as a file. Simulate cuts one setup's stock with its
//! operations and lists what it removed and every collision. Both only run their command
//! (`manufacture.post`, `manufacture.simulate`) when asked; neither changes the design.

use serde_json::{Value, json};
use solidcraft_manufacture_model::Job;

use crate::SolveApp;
use crate::manufacture_tree::trim_number;
use crate::ui_kit;

/// Lines of the program the Post dialog shows; the rest is in the saved file.
const SHOWN_LINES: usize = 400;

/// The Post dialog's values and its last result.
#[derive(Clone, Debug, Default)]
pub struct PostForm {
    /// The machine, by built-in name; index into the names `manufacture.machines` lists.
    pub machine: usize,
    pub program_name: String,
    pub program_number: u32,
    /// The operations posted (an operation's or a setup's menu); `None`: every one not suppressed.
    pub operations: Option<Vec<u32>>,
    /// The last `manufacture.post` reply shown.
    pub result: Option<Value>,
}

/// The Simulate dialog's values and its last result.
#[derive(Clone, Debug, Default)]
pub struct SimulateForm {
    pub setup: u32,
    /// Size of the cells the stock is cut on (mm).
    pub resolution: f64,
    /// The setup's operations run, up to one picked from its menu; `None`: all not suppressed.
    pub operations: Option<Vec<u32>>,
    /// The last `manufacture.simulate` reply shown.
    pub result: Option<Value>,
}

/// The built-in machine definitions' names (`manufacture.machines`).
pub(crate) fn machine_names(app: &mut SolveApp) -> Vec<String> {
    let reply = app.session.execute("manufacture.machines", &json!({})).unwrap_or(Value::Null);
    reply["machines"].as_array().map(|a| a.iter().filter_map(|m| m["name"].as_str().map(str::to_owned)).collect()).unwrap_or_default()
}

/// Opens the Post dialog for `operations` (`None`: all not suppressed), on the machine of the
/// setup of the first of them that names one.
pub fn open_post(app: &mut SolveApp, job: &Job, operations: Option<Vec<u32>>) {
    let names = machine_names(app);
    let posted = |id: u32| operations.as_ref().is_none_or(|ops| ops.contains(&id));
    let machine = job
        .operations
        .iter()
        .filter(|o| posted(o.id))
        .find_map(|o| job.setup(o.setup).and_then(|s| s.machine.as_deref()))
        .and_then(|m| names.iter().position(|n| n == m))
        .unwrap_or(0);
    let program_name = app.session.doc.name.chars().take(64).collect();
    app.manufacture.post = Some(PostForm { machine, program_name, program_number: 1001, operations, result: None });
}

/// Opens the Simulate dialog on `setup`, or the first setup.
pub fn open_simulate(app: &mut SolveApp, job: &Job, setup: Option<u32>, operations: Option<Vec<u32>>) {
    let Some(setup) = setup.or_else(|| job.setups.first().map(|s| s.id)) else {
        app.set_status(crate::tr!(app, "manufacture.needs_setup").to_string(), true);
        return;
    };
    app.manufacture.simulate = Some(SimulateForm { setup, resolution: 0.5, operations, result: None });
}

/// Draws whichever of the two dialogs is open.
pub fn show(app: &mut SolveApp, ctx: &egui::Context, job: &Job) {
    if app.manufacture.post.is_some() {
        post_dialog(app, ctx, job);
    }
    if app.manufacture.simulate.is_some() {
        simulate_dialog(app, ctx, job);
    }
}

fn post_params(form: &PostForm, names: &[String]) -> Value {
    let mut p = json!({"program_name": form.program_name.trim(), "program_number": form.program_number});
    if let Some(ops) = &form.operations {
        p["operations"] = json!(ops);
    }
    if let Some(name) = names.get(form.machine) {
        p["machine"] = json!(name);
    }
    p
}

fn post_dialog(app: &mut SolveApp, ctx: &egui::Context, job: &Job) {
    let Some(mut form) = app.manufacture.post.take() else { return };
    let names = machine_names(app);
    let title = crate::tr!("manufacture.post.title").to_owned();
    let window = ui_kit::Window::new(egui::Id::unique("sc_manufacture_post"), "export", &title).actions("", "ui.close", None).cards(2.5);
    let mut run = false;
    let mut save = false;
    let (closed, action) = window.show(ctx, true, |ui| {
        let labels: Vec<&str> = names.iter().map(String::as_str).collect();
        ui_kit::choice_row(ui, crate::tr!("manufacture.setup.machine"), "sc_manufacture_post_machine", &mut form.machine, &labels);
        ui_kit::text_row(ui, crate::tr!("manufacture.post.program_name"), &mut form.program_name, "");
        ui_kit::row(ui, crate::tr!("manufacture.post.program_number"), |ui| ui_kit::number_field(ui, &mut form.program_number, 0..=99_999, 1.0, ""));
        let posted = form.operations.as_ref().map_or_else(|| job.operations.iter().filter(|o| !o.suppressed).count(), Vec::len);
        let note = crate::tr!(app, "manufacture.post.operations", count = &posted.to_string());
        ui_kit::text(ui, &note, ui_kit::Text::Note("operations"));
        ui.horizontal(|ui| {
            run = ui_kit::primary_button(ui, crate::tr!("manufacture.post.run")).clicked();
            save = ui_kit::button(ui, crate::tr!("manufacture.post.save"), ui_kit::Button::Normal).clicked();
        });
        if let Some(result) = &form.result {
            let summary = crate::tr!(
                app,
                "manufacture.post.summary",
                lines = &result["lines"].as_u64().unwrap_or(0).to_string(),
                minutes = &trim_number(result["minutes"].as_f64().unwrap_or(0.0)),
                deviation = &trim_number(result.pointer("/readback/max_deviation").and_then(Value::as_f64).unwrap_or(0.0))
            );
            ui_kit::text(ui, &summary, ui_kit::Text::Note("summary"));
            for warning in result["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                ui_kit::text(ui, warning, ui_kit::Text::Report("warning", false));
            }
            if let Some(gcode) = result["gcode"].as_str() {
                let shown: String = gcode.lines().take(SHOWN_LINES).collect::<Vec<_>>().join("\n");
                egui::ScrollArea::vertical().max_height(ui_kit::row_height() * 14.0).show(ui, |ui| {
                    ui_kit::text(ui, &shown, ui_kit::Text::MonoNote("gcode"));
                });
            }
        }
    });
    if run {
        match app.run("manufacture.post", post_params(&form, &names)) {
            Ok(reply) => {
                form.result = Some(reply);
            }
            // `app.run` reports the error; the dialog drops the stale program.
            Err(_) => form.result = None,
        }
    }
    if save {
        let extension = form.result.as_ref().and_then(|r| r["extension"].as_str()).unwrap_or("nc").trim_start_matches('.').to_owned();
        let stem = if form.program_name.trim().is_empty() { app.session.save_as_name() } else { form.program_name.trim().to_owned() };
        let file = format!("{stem}.{extension}");
        let params = post_params(&form, &names);
        app.pick_save(&file, &[extension.as_str()], move |app, path| {
            let Some(path) = path else { return };
            let mut params = params;
            params["path"] = json!(path);
            params["overwrite"] = json!(true);
            match app.run("manufacture.post", params) {
                Ok(reply) => {
                    let written = reply["path"].as_str().unwrap_or(&path).to_owned();
                    let name = std::path::Path::new(&written).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(written);
                    app.set_localized_status(crate::tr!(app, "manufacture.post.saved", name = &name), false);
                }
                // `app.run` has reported it.
                Err(_) => {}
            }
        });
    }
    if !(closed || action == ui_kit::Action::Cancel) {
        app.manufacture.post = Some(form);
    }
}

fn simulate_dialog(app: &mut SolveApp, ctx: &egui::Context, job: &Job) {
    let Some(mut form) = app.manufacture.simulate.take() else { return };
    let title = crate::tr!("manufacture.sim.title").to_owned();
    let window = ui_kit::Window::new(egui::Id::unique("sc_manufacture_simulate"), "play", &title).actions("", "ui.close", None).cards(2.0);
    let mut run = false;
    let (closed, action) = window.show(ctx, true, |ui| {
        let setups: Vec<&str> = job.setups.iter().map(|s| s.name.as_str()).collect();
        let mut index = job.setups.iter().position(|s| s.id == form.setup).unwrap_or(0);
        if ui_kit::choice_row(ui, crate::tr!("manufacture.sim.setup"), "sc_manufacture_sim_setup", &mut index, &setups).changed()
            && let Some(s) = job.setups.get(index)
        {
            form.setup = s.id;
            form.operations = None;
            form.result = None;
        }
        ui_kit::row(ui, crate::tr!("manufacture.sim.resolution"), |ui| ui_kit::number_field(ui, &mut form.resolution, 0.05..=10.0, 0.01, " mm"));
        run = ui_kit::primary_button(ui, crate::tr!("manufacture.sim.run")).clicked();
        if let Some(result) = &form.result {
            let volume = |key: &str| trim_number(result.pointer(&format!("/volumes/{key}")).and_then(Value::as_f64).unwrap_or(0.0).round());
            let summary = crate::tr!(
                app,
                "manufacture.sim.summary",
                removed = &volume("removed"),
                stock = &volume("stock"),
                leftover = &volume("leftover"),
                steps = &result["steps"].as_u64().unwrap_or(0).to_string()
            );
            ui_kit::text(ui, &summary, ui_kit::Text::Note("summary"));
            let collisions = result["collisions"].as_array().cloned().unwrap_or_default();
            if collisions.is_empty() {
                ui_kit::text(ui, crate::tr!("manufacture.sim.no_collisions"), ui_kit::Text::SuccessReport("collisions"));
            } else {
                let count = crate::tr!(app, "manufacture.sim.collisions", count = &collisions.len().to_string());
                ui_kit::text(ui, &count, ui_kit::Text::Report("collisions", true));
                egui::ScrollArea::vertical().max_height(ui_kit::row_height() * 8.0).show(ui, |ui| {
                    for c in collisions.iter().take(200) {
                        let operation = c["operation"]
                            .as_u64()
                            .and_then(|o| u32::try_from(o).ok())
                            .and_then(|o| job.operation(o))
                            .map_or("", |o| o.name.as_str());
                        let row = crate::tr!(
                            app,
                            "manufacture.sim.collision_row",
                            operation = operation,
                            kind = &collision_kind(app, c["kind"].as_str().unwrap_or("")),
                            step = &c["step"].as_u64().unwrap_or(0).to_string(),
                            depth = &trim_number(c["depth"].as_f64().unwrap_or(0.0))
                        );
                        ui_kit::text(ui, &row, ui_kit::Text::Cell);
                    }
                });
            }
            ui_kit::text(ui, crate::tr!("manufacture.sim.modes_note"), ui_kit::Text::Hint("modes"));
        }
    });
    if run {
        let mut params = json!({"setup": form.setup, "resolution": form.resolution});
        if let Some(ops) = &form.operations {
            params["operations"] = json!(ops);
        }
        match app.run("manufacture.simulate", params) {
            Ok(reply) => {
                form.result = Some(reply);
            }
            Err(_) => form.result = None,
        }
    }
    if !(closed || action == ui_kit::Action::Cancel) {
        app.manufacture.simulate = Some(form);
    }
}

/// A collision's kind in words.
fn collision_kind(app: &SolveApp, kind: &str) -> String {
    match kind {
        "gouge" => crate::tr!(app, "manufacture.sim.kind_gouge"),
        "shank" => crate::tr!(app, "manufacture.sim.kind_shank"),
        "rapid" => crate::tr!(app, "manufacture.sim.kind_rapid"),
        "floor" => crate::tr!(app, "manufacture.sim.kind_floor"),
        _ => kind,
    }
    .to_owned()
}
