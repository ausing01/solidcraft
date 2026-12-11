//! The operation panel: creating or editing one operation, docked on the right while the job tree
//! stays on the left and the model stays uncovered between them.
//!
//! Every operation type has the same six tabs in the same order (Tool, Geometry, Heights,
//! Cutting, Entry and exit, Feeds); a tab that does not apply to a type is hidden, never moved.
//! The form edits the operation as `manufacture.operation.set` takes it, and OK runs that
//! command. With Preview on, the edited values are planned in the background and drawn.

use serde_json::{Value, json};
use solidcraft_manufacture_model::Job;
pub use solidcraft_manufacture_view::forms::{
    KINDS, OpForm, OpTab, change_tool, kind_of, library_value, new_operation, num, overridden, picked, reset_to_library, set, set_kind,
    suitable_tools, tabs_for,
};

use crate::SolveApp;
use crate::manufacture_tree::trim_number;
use crate::ui_kit;

/// The sketches of the design: id and name, in history order.
fn sketches(app: &SolveApp) -> Vec<(u64, String)> {
    app.session
        .doc
        .features
        .iter()
        .filter(|f| matches!(f.kind, solidcraft_engine::doc::FeatureKind::Sketch { .. }))
        .map(|f| (f.id, f.name.clone()))
        .collect()
}

fn number_row(ui: &mut egui::Ui, label_key: &str, op: &mut Value, pointer: &str, default: f64, range: std::ops::RangeInclusive<f64>, suffix: &str) {
    let mut v = num(op, pointer, default);
    let before = v;
    ui_kit::row(ui, solidcraft_ui_text::tr_by_id(label_key), |ui| ui_kit::number_field(ui, &mut v, range, 0.1, suffix));
    if v != before {
        set(op, pointer, json!(v));
    }
}

/// A number the tool's library can give (`key` in its cutting data): the field, then the library
/// value under it, marked when the operation's own value differs, with a button that puts the
/// library value back.
#[allow(clippy::too_many_arguments)]
fn library_row(
    app: &SolveApp,
    ui: &mut egui::Ui,
    job: &Job,
    op: &mut Value,
    key: &str,
    pointer: &str,
    label_key: &str,
    default: f64,
    range: std::ops::RangeInclusive<f64>,
    suffix: &str,
) {
    number_row(ui, label_key, op, pointer, default, range, suffix);
    let Some(lib) = library_value(job, op, key) else { return };
    let value = format!("{}{suffix}", trim_number(lib));
    if overridden(job, op, key, pointer) {
        let note = crate::tr!(app, "manufacture.op.overridden", value = &value);
        let mut reset = false;
        ui.horizontal(|ui| {
            ui_kit::text(ui, &note, ui_kit::Text::Report("override", false));
            reset = ui_kit::button(ui, crate::tr!("manufacture.op.use_library"), ui_kit::Button::Normal).clicked();
        });
        if reset {
            reset_to_library(job, op, key, pointer);
        }
    } else {
        let note = crate::tr!(app, "manufacture.op.from_library", value = &value);
        ui_kit::text(ui, &note, ui_kit::Text::Note("library"));
    }
}

fn choice(ui: &mut egui::Ui, label_key: &str, id: &str, op: &mut Value, pointer: &str, values: &[&str], labels: &[&str]) {
    let current = op.pointer(pointer).and_then(Value::as_str).unwrap_or("");
    let mut index = values.iter().position(|v| *v == current).unwrap_or(0);
    let before = index;
    ui_kit::choice_row(ui, solidcraft_ui_text::tr_by_id(label_key), id, &mut index, labels);
    if index != before
        && let Some(v) = values.get(index)
    {
        set(op, pointer, json!(v));
    }
}

/// The panel's contents: name, type, the tabs, then OK, Cancel and Preview. Returns what the user
/// asked for: `Some(true)` OK, `Some(false)` Cancel.
pub fn contents(app: &mut SolveApp, ui: &mut egui::Ui, job: &Job, form: &mut OpForm) -> Option<bool> {
    let tr = solidcraft_ui_text::tr_by_id;
    let mut name = form.value.get("name").and_then(Value::as_str).unwrap_or("").to_owned();
    if ui_kit::text_row(ui, crate::tr!("manufacture.op.name"), &mut name, "").0 {
        form.value["name"] = json!(name);
    }
    let kind = kind_of(&form.value).to_owned();
    let kind_labels: Vec<&str> = KINDS.iter().map(|k| tr(kind_key(k))).collect();
    let mut kind_index = KINDS.iter().position(|k| *k == kind).unwrap_or(1);
    if form.id.is_none()
        && ui_kit::choice_row(ui, crate::tr!("manufacture.op.type"), "sc_manufacture_op_type", &mut kind_index, &kind_labels).changed()
        && let Some(k) = KINDS.get(kind_index)
    {
        set_kind(&mut form.value, k);
    }
    let kind = kind_of(&form.value).to_owned();
    let tabs = tabs_for(&kind);
    if !tabs.contains(&form.tab) {
        form.tab = OpTab::Tool;
    }
    let labels: Vec<&str> = tabs.iter().map(|t| tr(t.label_key())).collect();
    let mut page = tabs.iter().position(|t| *t == form.tab).unwrap_or(0);
    if ui_kit::segmented(ui, &mut page, &labels, ui_kit::Segments { page_switch: true, ..Default::default() }) {
        form.tab = tabs.get(page).copied().unwrap_or_default();
    }
    if form.value.get("locked").and_then(Value::as_bool).unwrap_or(false) {
        ui_kit::text(ui, crate::tr!("manufacture.op.locked_note"), ui_kit::Text::Report("locked", false));
    }
    let op = &mut form.value;
    match form.tab {
        OpTab::Tool => {
            let tools = suitable_tools(job, &kind);
            let names: Vec<String> = tools.iter().map(|t| format!("T{} {} \u{2300}{}", t.id, t.name, trim_number(t.diameter))).collect();
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            let current = op.get("tool").and_then(Value::as_u64).unwrap_or(0);
            let mut index = tools.iter().position(|t| u64::from(t.id) == current).unwrap_or(0);
            if tools.is_empty() {
                ui_kit::text(ui, crate::tr!("manufacture.op.no_tool"), ui_kit::Text::Note("no_tool"));
            } else if ui_kit::choice_row(ui, crate::tr!("manufacture.op.tool"), "sc_manufacture_op_tool", &mut index, &names).changed()
                && let Some(tool) = tools.get(index)
            {
                change_tool(job, op, tool.id);
            }
            if ui_kit::button(ui, crate::tr!("manufacture.library.new_tool"), ui_kit::Button::Normal).clicked() {
                app.manufacture.library_open = true;
            }
            let mut coolant = op.get("coolant").and_then(Value::as_bool).unwrap_or(false);
            if ui_kit::checkbox(ui, crate::tr!("manufacture.op.coolant"), &mut coolant).changed() {
                op["coolant"] = json!(coolant);
            }
        }
        OpTab::Geometry => {
            let sketches = sketches(app);
            let names: Vec<&str> = sketches.iter().map(|(_, n)| n.as_str()).collect();
            let pointer = if kind == "drill" { "/kind/points/sketch" } else { "/kind/source/sketch" };
            let profiles_at = if kind == "drill" { "/kind/points/profiles" } else { "/kind/source/profiles" };
            let current = op.pointer(pointer).and_then(Value::as_u64).unwrap_or(0);
            let mut index = sketches.iter().position(|(id, _)| *id == current).unwrap_or(0);
            if sketches.is_empty() {
                ui_kit::text(ui, crate::tr!("manufacture.op.no_sketch"), ui_kit::Text::Note("no_sketch"));
            } else {
                let changed = ui_kit::choice_row(ui, crate::tr!("manufacture.op.sketch"), "sc_manufacture_op_sketch", &mut index, &names).changed();
                if (changed || current == 0)
                    && let Some((id, _)) = sketches.get(index)
                {
                    set(op, pointer, json!(id));
                    set(op, profiles_at, json!([]));
                }
                ui_kit::text(ui, crate::tr!("manufacture.op.pick_note"), ui_kit::Text::Hint("pick"));
                if let Some((sketch, profiles)) = picked(op) {
                    let name = sketches.iter().find(|(id, _)| *id == sketch).map_or("", |(_, n)| n.as_str());
                    let text = if profiles.is_empty() {
                        crate::tr!(app, "manufacture.op.picked_all", sketch = name)
                    } else {
                        crate::tr!(app, "manufacture.op.picked_some", sketch = name, count = &profiles.len().to_string())
                    };
                    let mut all = false;
                    ui.horizontal(|ui| {
                        ui_kit::text(ui, &text, ui_kit::Text::Note("picked"));
                        if !profiles.is_empty() {
                            all = ui_kit::button(ui, crate::tr!("manufacture.op.all_profiles"), ui_kit::Button::Normal).clicked();
                        }
                    });
                    if all {
                        set(op, profiles_at, json!([]));
                    }
                }
            }
            if kind == "contour" {
                let labels = [crate::tr!("manufacture.op.outside"), crate::tr!("manufacture.op.inside"), crate::tr!("manufacture.op.on")];
                choice(ui, "manufacture.op.side", "sc_manufacture_op_side", op, "/kind/side", &["outside", "inside", "on"], &labels);
            }
        }
        OpTab::Heights => {
            number_row(ui, "manufacture.op.top", op, "/top", 0.0, -1.0e4..=1.0e4, " mm");
            number_row(ui, "manufacture.op.bottom", op, "/bottom", -5.0, -1.0e4..=1.0e4, " mm");
            number_row(ui, "manufacture.op.retract", op, "/retract", 2.0, 0.0..=1000.0, " mm");
            let setup = op.get("setup").and_then(Value::as_u64).and_then(|s| u32::try_from(s).ok()).and_then(|s| job.setup(s));
            if let Some(setup) = setup {
                let note = crate::tr!(app, "manufacture.op.clearance_from_setup", height = &trim_number(setup.clearance));
                ui_kit::text(ui, &note, ui_kit::Text::Note("clearance"));
            }
        }
        OpTab::Cutting => {
            match kind.as_str() {
                "face" => {
                    library_row(app, ui, job, op, "stepover", "/kind/stepover", "manufacture.op.stepover", 0.6, 0.05..=1.0, "");
                    number_row(ui, "manufacture.op.margin", op, "/kind/margin", 2.0, 0.0..=1000.0, " mm");
                }
                "drill" => {
                    let mut pecking = op.pointer("/kind/peck").is_some_and(|p| !p.is_null());
                    if ui_kit::checkbox(ui, crate::tr!("manufacture.op.peck"), &mut pecking).changed() {
                        set(op, "/kind/peck", if pecking { json!(1.0) } else { Value::Null });
                    }
                    if pecking {
                        number_row(ui, "manufacture.op.peck_depth", op, "/kind/peck", 1.0, 0.01..=1000.0, " mm");
                    }
                    number_row(ui, "manufacture.op.dwell", op, "/kind/dwell", 0.0, 0.0..=60.0, " s");
                }
                _ => {
                    if kind == "pocket" {
                        library_row(app, ui, job, op, "stepover", "/kind/stepover", "manufacture.op.stepover", 0.4, 0.05..=1.0, "");
                        let mut finish = op.pointer("/kind/finish").and_then(Value::as_bool).unwrap_or(false);
                        if ui_kit::checkbox(ui, crate::tr!("manufacture.op.finish_pass"), &mut finish).changed() {
                            set(op, "/kind/finish", json!(finish));
                        }
                    }
                    let labels = [crate::tr!("manufacture.op.climb"), crate::tr!("manufacture.op.conventional")];
                    choice(ui, "manufacture.op.direction", "sc_manufacture_op_direction", op, "/kind/direction", &["climb", "conventional"], &labels);
                    number_row(ui, "manufacture.op.allowance", op, "/kind/allowance", 0.0, -100.0..=100.0, " mm");
                }
            }
            library_row(app, ui, job, op, "stepdown", "/stepdown", "manufacture.op.stepdown", 1.0, 0.01..=1000.0, " mm");
        }
        OpTab::Entry => {
            let labels = [crate::tr!("manufacture.op.plunge"), crate::tr!("manufacture.op.ramp"), crate::tr!("manufacture.op.helical")];
            choice(ui, "manufacture.op.entry", "sc_manufacture_op_entry", op, "/kind/entry", &["plunge", "ramp", "helical"], &labels);
            match op.pointer("/kind/entry").and_then(Value::as_str) {
                Some("ramp") => number_row(ui, "manufacture.op.ramp_angle", op, "/kind/ramp_angle", 3.0, 1.0..=45.0, "\u{b0}"),
                Some("helical") => {
                    number_row(ui, "manufacture.op.helix_angle", op, "/kind/helix_angle", 3.0, 1.0..=45.0, "\u{b0}");
                    number_row(ui, "manufacture.op.helix_diameter", op, "/kind/helix_diameter", 0.0, 0.0..=500.0, " mm");
                }
                _ => {}
            }
        }
        OpTab::Feeds => {
            library_row(app, ui, job, op, "spindle_rpm", "/spindle_rpm", "manufacture.op.spindle", 8000.0, 1.0..=100_000.0, " rpm");
            library_row(app, ui, job, op, "feed", "/feed", "manufacture.op.feed", 600.0, 1.0..=100_000.0, " mm/min");
            library_row(app, ui, job, op, "plunge_feed", "/plunge_feed", "manufacture.op.plunge_feed", 200.0, 0.0..=100_000.0, " mm/min");
        }
    }
    if let Some(error) = &form.error {
        ui_kit::text(ui, error, ui_kit::Text::Report("error", true));
    }
    if let Some(id) = form.id
        && let Some(summary) = app.manufacture.paths.summary(id)
    {
        let info = crate::tr!(
            app,
            "manufacture.op.summary",
            moves = &summary.moves.to_string(),
            length = &trim_number(summary.length),
            minutes = &trim_number(summary.minutes)
        );
        ui_kit::text(ui, &info, ui_kit::Text::Note("summary"));
        for warning in &summary.warnings {
            ui_kit::text(ui, warning, ui_kit::Text::Report("warning", false));
        }
    }
    ui_kit::checkbox(ui, crate::tr!("manufacture.op.preview"), &mut form.preview);
    let mut answer = None;
    ui.horizontal(|ui| {
        if ui_kit::primary_button(ui, crate::tr!("ui.heading_ok")).clicked() {
            answer = Some(true);
        }
        if ui_kit::button(ui, crate::tr!("manufacture.op.cancel"), ui_kit::Button::Normal).clicked() {
            answer = Some(false);
        }
    });
    answer
}

fn kind_key(kind: &str) -> &'static str {
    match kind {
        "face" => "manufacture.op.kind_face",
        "pocket" => "manufacture.op.kind_pocket",
        "drill" => "manufacture.op.kind_drill",
        _ => "manufacture.op.kind_contour",
    }
}
