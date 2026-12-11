//! NX tool library (`.dat`).
//!
//! Text lines: `FORMAT` names the columns (separated by whitespace), each `DATA` line holds the
//! values separated by `|` in that order, `#` lines are comments. Only the file name gives the
//! units (`IMPERIAL_…` inches, `METRIC_…` mm). `LIBRF` is `Maker_EDP`.

use std::collections::BTreeSet;

use crate::description::Description;
use crate::{
    Barrel, CatalogError, CatalogTool, Kind, MAX_TOOLS_PER_FILE, Read, Skipped, Source, Units, check_size, flute_count, given, number, refuse,
};

/// Reads a `.dat` file. `file_name` (with or without its folder) gives the units; `group` is the
/// file's family.
pub fn read_nx(text: &str, file_name: &str, group: &str) -> Result<Read<CatalogTool>, CatalogError> {
    check_size(text)?;
    let base = file_name.rsplit(['/', '\\']).next().unwrap_or(file_name).to_uppercase();
    let units = if base.starts_with("IMPERIAL_") {
        Units::Inch
    } else if base.starts_with("METRIC_") {
        Units::Mm
    } else {
        return refuse(format!("the file name \"{}\" doesn't say its units: NX tool libraries start IMPERIAL_ or METRIC_", crate::short(file_name)));
    };
    let mut out = Read::default();
    let mut columns: Option<Vec<String>> = None;
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for (n, raw) in text.lines().enumerate() {
        let line_no = n + 1;
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = keyword(line, "FORMAT") {
            let cols: Vec<String> = rest.split_whitespace().take(1000).map(str::to_string).collect();
            columns = Some(cols);
            continue;
        }
        let Some(rest) = keyword(line, "DATA") else { continue };
        let Some(cols) = &columns else {
            return refuse(format!("line {line_no} has DATA before any FORMAT line"));
        };
        if out.items.len() + out.skipped.len() >= MAX_TOOLS_PER_FILE {
            return refuse(format!("the file holds more than {MAX_TOOLS_PER_FILE} tools"));
        }
        let rest = rest.trim_start();
        let rest = rest.strip_prefix('|').unwrap_or(rest);
        let values: Vec<&str> = rest.split('|').map(str::trim).take(cols.len()).collect();
        let row = Row { cols, values: &values };
        let librf = row.text("LIBRF");
        let (maker, edp) = match librf.split_once('_') {
            Some((m, e)) if !m.trim().is_empty() && !e.trim().is_empty() => (m.trim(), e.trim()),
            _ => {
                let reason = format!("its LIBRF \"{}\" is not Maker_EDP", crate::short(librf));
                out.skipped.push(Skipped { at: line_no, edp: None, reason });
                continue;
            }
        };
        if seen.contains(edp) {
            // Kept for the catalogue's disagreement list: the first row stands.
            if let Ok(t) = tool(&row, maker, edp, units, group) {
                out.repeats.push(t);
            }
            let reason = "its EDP repeats an earlier row in this file".to_string();
            out.skipped.push(Skipped { at: line_no, edp: Some(edp.to_string()), reason });
            continue;
        }
        seen.insert(edp.to_string());
        match tool(&row, maker, edp, units, group) {
            Ok(t) => out.items.push(t),
            Err(reason) => out.skipped.push(Skipped { at: line_no, edp: Some(edp.to_string()), reason }),
        }
    }
    Ok(out)
}

/// The rest of `line` after `word` when it is the line's first word.
fn keyword<'a>(line: &'a str, word: &str) -> Option<&'a str> {
    let rest = line.strip_prefix(word)?;
    match rest.chars().next() {
        None => Some(rest),
        Some(c) if c.is_whitespace() || c == '|' => Some(rest),
        _ => None,
    }
}

/// Columns that may hold the description line.
const DESCRIPTION_COLUMNS: [&str; 5] = ["DES", "DESC", "DESCRIPTION", "DESCR", "TEXT"];

struct Row<'a> {
    cols: &'a [String],
    values: &'a [&'a str],
}

impl Row<'_> {
    fn text(&self, col: &str) -> &str {
        self.cols.iter().position(|c| c == col).and_then(|i| self.values.get(i)).copied().unwrap_or("")
    }

    fn num(&self, col: &str) -> Result<Option<f64>, String> {
        number(self.text(col), col)
    }
}

fn tool(row: &Row, maker: &str, edp: &str, units: Units, group: &str) -> Result<CatalogTool, String> {
    let s = units.scale();
    let len = |col: &str| -> Result<Option<f64>, String> { Ok(given(row.num(col)?).map(|v| v * s)) };
    // The description's column name varies; the first of these the file has is it.
    let description = DESCRIPTION_COLUMNS.iter().map(|c| row.text(c)).find(|t| !t.is_empty()).unwrap_or("").to_string();
    let desc = Description::read(&description);
    let corner = len("COR1")?;
    let taper = given(row.num("TAPA")?);
    let kind = match row.num("ST")?.map(|v| v as i64) {
        Some(1) => {
            if desc.corner_chamfer_word {
                Kind::CornerChamfer
            } else if taper.is_some_and(|a| a > 0.0) {
                if corner.is_some_and(|r| r > 0.0) { Kind::TaperedCornerRadius } else { Kind::TaperedFlat }
            } else if corner.is_some_and(|r| r > 0.0) {
                Kind::CornerRadius
            } else {
                Kind::Flat
            }
        }
        Some(3) => Kind::Ball,
        Some(5) => Kind::ChamferMill,
        Some(94) => Kind::OvalBarrel,
        Some(95) => Kind::TaperBarrel,
        Some(96) => Kind::LensBarrel,
        _ => desc.kind.unwrap_or(Kind::Other),
    };
    let diameter = len("DIA")?.ok_or("it has no DIA")?;
    let mut t = CatalogTool::new(maker, edp, kind, units, diameter, Source::Nx);
    t.description = description;
    t.group = group.to_string();
    t.flutes = flute_count(row.num("FN")?)?;
    let height = len("HEI")?;
    let barrel = matches!(kind, Kind::LensBarrel | Kind::OvalBarrel | Kind::TaperBarrel);
    t.length_of_cut = len("FLEN")?.or(if barrel { height } else { None });
    let neck = len("RD")?;
    if let (Some(neck), Some(h), Some(loc)) = (neck, height, t.length_of_cut)
        && neck > 0.0
        && h > loc
    {
        t.neck_diameter = Some(neck);
        t.reach = Some(h);
    }
    t.shank_diameter = len("TSDIA")?;
    t.overall_length = match (height, len("TSLEN")?) {
        (Some(h), Some(l)) => Some(h + l),
        _ => None,
    };
    t.helix_angle = given(row.num("HA")?).or(desc.helix_angle);
    match kind {
        Kind::Ball | Kind::TaperedBall => {}
        Kind::CornerChamfer => {
            t.chamfer_leg = len("CHAMFERLEN")?.or(desc.corner_chamfer);
            t.included_angle = desc.included_angle;
        }
        Kind::ChamferMill => {
            t.included_angle = taper.map(|a| a * 2.0).or(desc.included_angle);
            t.tip_diameter = desc.tip_diameter;
        }
        _ => t.corner_radius = corner,
    }
    if kind.is_tapered() {
        t.taper_angle = taper;
    }
    if t.included_angle.is_none() {
        t.included_angle = desc.included_angle;
    }
    if barrel {
        t.barrel =
            Barrel { profile_radius: len("BRAD")?, tip_radius: len("LCOR")?, upper_radius: len("UCOR")?, profile_angle: given(row.num("WRANG")?) };
        // A barrel's ends are its tip and upper radii, not a corner radius.
        t.corner_radius = None;
    }
    t.coating = desc.coating;
    t.check()?;
    Ok(t)
}
