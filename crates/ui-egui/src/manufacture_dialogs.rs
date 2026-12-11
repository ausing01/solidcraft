//! The Manufacture workspace's two dialogs: the tool library (the Tools row of the job tree, or
//! the ribbon's Tool Library) and the setup dialog (a setup row). Both are forms over
//! `manufacture.*` commands: OK runs the command, so the same change can come from a script.
//!
//! The setup dialog's five tabs (machine, origin, stock, target, fixtures) can be visited in any
//! order; each starts from a working value, so OK at any point gives a usable setup.

use serde_json::{Value, json};
use solidcraft_manufacture_model::{Job, Tool, ToolKind, WorkOffset};
pub use solidcraft_manufacture_view::forms::{CUTTING, SetupForm, SetupTab, ToolForm, filter_tools, used_by};

use crate::SolveApp;
use crate::manufacture_tree::trim_number;
use crate::manufacture_ui;
use crate::ui_kit;

/// What the tool library dialog keeps while it is open.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Library {
    /// Search text over every field.
    pub query: String,
    /// Kind filter: 0 = all kinds, else `ToolKind::ALL[n - 1]`.
    pub kind: usize,
    /// Only the tools this job's operations use.
    pub used_only: bool,
    /// The tool being edited, as text fields, and its id (`None`: a new tool).
    pub editing: Option<ToolForm>,
}

fn kind_label(kind: ToolKind) -> &'static str {
    match kind {
        ToolKind::FlatEndMill => "manufacture.tool.flat_end_mill",
        ToolKind::BallEndMill => "manufacture.tool.ball_end_mill",
        ToolKind::BullNoseEndMill => "manufacture.tool.bull_nose_end_mill",
        ToolKind::Drill => "manufacture.tool.drill",
        ToolKind::SpotDrill => "manufacture.tool.spot_drill",
        ToolKind::Reamer => "manufacture.tool.reamer",
        ToolKind::ShellMill => "manufacture.tool.shell_mill",
        ToolKind::FaceMill => "manufacture.tool.face_mill",
    }
}

/// Draws the open dialogs. Called once per frame.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    if !app.manufacture.library_open && app.manufacture.setup.is_none() && app.manufacture.post.is_none() && app.manufacture.simulate.is_none() {
        return;
    }
    let job = match manufacture_ui::job(app) {
        Ok(job) => job,
        Err(error) => {
            app.set_status(error, true);
            app.manufacture.library_open = false;
            app.manufacture.setup = None;
            app.manufacture.post = None;
            app.manufacture.simulate = None;
            return;
        }
    };
    if app.manufacture.library_open {
        library(app, ctx, &job);
    }
    if app.manufacture.setup.is_some() {
        setup_dialog(app, ctx, &job);
    }
    crate::manufacture_output::show(app, ctx, &job);
}

fn library(app: &mut SolveApp, ctx: &egui::Context, job: &Job) {
    let mut lib = std::mem::take(&mut app.manufacture.library);
    let title = solidcraft_ui_text::tr_by_id("manufacture.library.title").to_owned();
    let window = ui_kit::Window::new(egui::Id::unique("sc_manufacture_library"), "library", &title).actions("", "ui.close", None).cards(2.5);
    let mut run: Option<(&'static str, Value)> = None;
    let (closed, action) = window.show(ctx, true, |ui| {
        let mut kinds: Vec<&str> = vec![solidcraft_ui_text::tr_by_id("manufacture.library.all_kinds")];
        kinds.extend(ToolKind::ALL.iter().map(|k| solidcraft_ui_text::tr_by_id(kind_label(*k))));
        ui_kit::text_row(ui, solidcraft_ui_text::tr_by_id("manufacture.library.search"), &mut lib.query, "");
        ui_kit::choice_row(ui, solidcraft_ui_text::tr_by_id("manufacture.library.kind"), "sc_manufacture_library_kind", &mut lib.kind, &kinds);
        ui_kit::checkbox(ui, solidcraft_ui_text::tr_by_id("manufacture.library.used_only"), &mut lib.used_only);
        let kind = lib.kind.checked_sub(1).and_then(|i| ToolKind::ALL.get(i).copied());
        let tools = filter_tools(job, &lib.query, kind, lib.used_only);
        egui::ScrollArea::both().max_height(ui_kit::row_height() * 10.0).show(ui, |ui| {
            // Cells keep their whole text (names, kinds and headings are short); a wide table
            // scrolls sideways instead of eliding the tool names.
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            egui::Grid::new("sc_manufacture_library_table").striped(true).num_columns(6).show(ui, |ui| {
                for key in [
                    "manufacture.library.number",
                    "manufacture.library.name",
                    "manufacture.library.kind",
                    "manufacture.library.diameter",
                    "manufacture.library.flutes",
                    "manufacture.library.used_by",
                ] {
                    ui.label(egui::RichText::new(solidcraft_ui_text::tr_by_id(key)).weak());
                }
                ui.end_row();
                for tool in tools {
                    let selected = lib.editing.as_ref().is_some_and(|f| f.id == Some(tool.id));
                    if ui.selectable_label(selected, format!("T{}", tool.id)).clicked() {
                        lib.editing = Some(ToolForm::of(tool));
                    }
                    if ui.selectable_label(selected, &tool.name).clicked() {
                        lib.editing = Some(ToolForm::of(tool));
                    }
                    ui.label(solidcraft_ui_text::tr_by_id(kind_label(tool.kind)));
                    ui.label(format!("\u{2300}{}", trim_number(tool.diameter)));
                    ui.label(tool.flutes.to_string());
                    ui.label(used_by(job, tool.id).join(", "));
                    ui.end_row();
                }
            });
        });
        ui.horizontal(|ui| {
            if ui_kit::button(ui, solidcraft_ui_text::tr_by_id("manufacture.library.new_tool"), ui_kit::Button::Normal).clicked() {
                lib.editing = Some(ToolForm::new_tool());
            }
            if let Some(id) = lib.editing.as_ref().and_then(|f| f.id)
                && ui_kit::button(ui, solidcraft_ui_text::tr_by_id("manufacture.library.delete_tool"), ui_kit::Button::DangerOutlined).clicked()
            {
                run = Some(("manufacture.tool.delete", json!({"id": id})));
            }
        });
        if let Some(form) = &mut lib.editing {
            tool_editor(ui, form);
            if ui_kit::primary_button(ui, solidcraft_ui_text::tr_by_id("manufacture.library.save_tool")).clicked() {
                run = Some(("manufacture.tool.set", form.params()));
            }
        }
    });
    if let Some((cmd, params)) = run {
        match app.run(cmd, params) {
            Ok(reply) if cmd == "manufacture.tool.delete" => {
                let _ = reply;
                lib.editing = None;
            }
            Ok(reply) => {
                if let Some(tool) = reply.get("tool").cloned().and_then(|t| serde_json::from_value::<Tool>(t).ok()) {
                    lib.editing = Some(ToolForm::of(&tool));
                }
            }
            Err(error) => app.set_status(error, true),
        }
    }
    app.manufacture.library = lib;
    if closed || action == ui_kit::Action::Cancel {
        app.manufacture.library_open = false;
    }
}

fn tool_editor(ui: &mut egui::Ui, form: &mut ToolForm) {
    let kinds: Vec<&str> = ToolKind::ALL.iter().map(|k| solidcraft_ui_text::tr_by_id(kind_label(*k))).collect();
    ui_kit::text_row(ui, solidcraft_ui_text::tr_by_id("manufacture.library.name"), &mut form.name, "");
    ui_kit::choice_row(ui, solidcraft_ui_text::tr_by_id("manufacture.library.kind"), "sc_manufacture_tool_kind", &mut form.kind, &kinds);
    let mm = " mm";
    ui_kit::row(ui, solidcraft_ui_text::tr_by_id("manufacture.library.diameter"), |ui| {
        ui_kit::number_field(ui, &mut form.diameter, 0.01..=500.0, 0.1, mm)
    });
    ui_kit::row(ui, solidcraft_ui_text::tr_by_id("manufacture.library.flutes"), |ui| ui_kit::number_field(ui, &mut form.flutes, 1..=32, 0.1, ""));
    ui_kit::row(ui, solidcraft_ui_text::tr_by_id("manufacture.library.corner_radius"), |ui| {
        ui_kit::number_field(ui, &mut form.corner_radius, 0.0..=250.0, 0.05, mm)
    });
    ui_kit::row(ui, solidcraft_ui_text::tr_by_id("manufacture.library.flute_length"), |ui| {
        ui_kit::number_field(ui, &mut form.flute_length, 0.0..=1000.0, 0.5, mm)
    });
    ui_kit::row(ui, solidcraft_ui_text::tr_by_id("manufacture.library.shank_diameter"), |ui| {
        ui_kit::number_field(ui, &mut form.shank_diameter, 0.0..=500.0, 0.1, mm)
    });
    ui_kit::text(ui, crate::tr!("manufacture.library.cutting_data"), ui_kit::Text::Heading("cutting"));
    ui_kit::text(ui, crate::tr!("manufacture.library.cutting_note"), ui_kit::Text::Note("cutting"));
    let units = [" rpm", " mm/min", " mm/min", " mm", ""];
    let ranges = [0.0..=100_000.0, 0.0..=100_000.0, 0.0..=100_000.0, 0.0..=1000.0, 0.0..=1.0];
    for ((((_, _, label), value), unit), range) in CUTTING.iter().zip(form.cutting.iter_mut()).zip(units).zip(ranges) {
        ui_kit::row(ui, solidcraft_ui_text::tr_by_id(label), |ui| ui_kit::number_field(ui, value, range, 0.1, unit));
    }
}

fn setup_dialog(app: &mut SolveApp, ctx: &egui::Context, job: &Job) {
    let Some((id, tab)) = app.manufacture.setup else { return };
    let Some(setup) = job.setup(id) else {
        app.manufacture.setup = None;
        app.manufacture.setup_form = None;
        return;
    };
    let start = SetupForm::of(setup, tab);
    let mut form = match app.manufacture.setup_form.take() {
        Some(form) if form.id == id => form,
        _ => start.clone(),
    };
    if form.tab != tab {
        form.tab = tab;
    }
    let machines = crate::manufacture_output::machine_names(app);
    let title = solidcraft_ui_text::tr_by_id("manufacture.setup.title").to_owned();
    let window = ui_kit::Window::new(egui::Id::unique("sc_manufacture_setup"), "origin", &title);
    let (closed, action) = window.show(ctx, !form.name.trim().is_empty(), |ui| {
        ui_kit::text_row(ui, solidcraft_ui_text::tr_by_id("manufacture.setup.name"), &mut form.name, "");
        let labels: Vec<String> = SetupTab::ALL
            .iter()
            .map(|t| {
                let label = solidcraft_ui_text::tr_by_id(t.label_key());
                if form.tab_set(*t, &start) { format!("{label} \u{2022}") } else { label.to_owned() }
            })
            .collect();
        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
        let mut page = SetupTab::ALL.iter().position(|t| *t == form.tab).unwrap_or(0);
        if ui_kit::segmented(ui, &mut page, &labels, ui_kit::Segments { page_switch: true, ..Default::default() }) {
            form.tab = SetupTab::ALL.get(page).copied().unwrap_or_default();
        }
        match form.tab {
            SetupTab::Machine => {
                // The first choice is the default machine (none saved).
                let default = crate::tr!("manufacture.setup.default_machine");
                let names: Vec<&str> = std::iter::once(default).chain(machines.iter().map(String::as_str)).collect();
                let mut index = form.machine.as_ref().and_then(|m| machines.iter().position(|n| n == m)).map_or(0, |i| i + 1);
                if ui_kit::choice_row(ui, crate::tr!("manufacture.setup.machine"), "sc_manufacture_machine", &mut index, &names).changed() {
                    form.machine = index.checked_sub(1).and_then(|i| machines.get(i)).cloned();
                }
                ui_kit::text(ui, solidcraft_ui_text::tr_by_id("manufacture.setup.machine_note"), ui_kit::Text::Note("machine"));
            }
            SetupTab::Origin => {
                ui_kit::choice_row(
                    ui,
                    solidcraft_ui_text::tr_by_id("manufacture.setup.plane"),
                    "sc_manufacture_plane",
                    &mut form.plane,
                    &["XY", "XZ", "YZ"],
                );
                for (axis, value) in ["X", "Y", "Z"].iter().zip(form.origin.iter_mut()) {
                    let label = format!("{} {axis}", solidcraft_ui_text::tr_by_id("manufacture.setup.origin"));
                    ui_kit::row(ui, &label, |ui| ui_kit::number_field(ui, value, -1.0e5..=1.0e5, 0.1, " mm"));
                }
                let offsets: Vec<String> = WorkOffset::ALL.iter().map(|w| w.code()).collect();
                let offsets: Vec<&str> = offsets.iter().map(String::as_str).collect();
                ui_kit::choice_row(
                    ui,
                    solidcraft_ui_text::tr_by_id("manufacture.setup.work_offset"),
                    "sc_manufacture_offset",
                    &mut form.work_offset,
                    &offsets,
                );
                ui_kit::row(ui, solidcraft_ui_text::tr_by_id("manufacture.setup.clearance"), |ui| {
                    ui_kit::number_field(ui, &mut form.clearance, 0.0..=1000.0, 0.5, " mm")
                });
            }
            SetupTab::Stock => {
                ui_kit::checkbox(ui, solidcraft_ui_text::tr_by_id("manufacture.setup.stock_box"), &mut form.has_stock);
                if form.has_stock {
                    for (i, axis) in ["X", "Y", "Z"].iter().enumerate() {
                        let label = format!("{} {axis}", solidcraft_ui_text::tr_by_id("manufacture.setup.stock_from_to"));
                        ui_kit::row(ui, &label, |ui| {
                            ui.horizontal(|ui| {
                                if let Some(v) = form.stock_min.get_mut(i) {
                                    ui_kit::number_field(ui, v, -1.0e5..=1.0e5, 0.1, " mm");
                                }
                                if let Some(v) = form.stock_max.get_mut(i) {
                                    ui_kit::number_field(ui, v, -1.0e5..=1.0e5, 0.1, " mm");
                                }
                            })
                        });
                    }
                }
            }
            SetupTab::Target => {
                ui_kit::text(ui, solidcraft_ui_text::tr_by_id("manufacture.setup.target_note"), ui_kit::Text::Note("target"));
            }
            SetupTab::Fixtures => {
                ui_kit::text(ui, solidcraft_ui_text::tr_by_id("manufacture.setup.fixtures_note"), ui_kit::Text::Note("fixtures"));
            }
        }
    });
    if closed || action == ui_kit::Action::Cancel {
        app.manufacture.setup = None;
        return;
    }
    if action == ui_kit::Action::Ok {
        match app.run("manufacture.setup.set", form.params()) {
            Ok(_) => {
                app.manufacture.setup = None;
                return;
            }
            Err(error) => app.set_status(error, true),
        }
    }
    app.manufacture.setup = Some((id, form.tab));
    app.manufacture.setup_form = Some(form);
}
