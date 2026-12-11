//! ESPRIT technology library (`.etl`): the master.
//!
//! Plain text. A tool block runs from `BEGIN_OPERATION; …` to `END_OPERATION;`, one field a line,
//! `Name;code;value;CAPTION;…`. A text value follows its field as `BEGIN_STRING; code;;`, `:the
//! text`, `END_STRING`. Some files leave out `BEGIN_OPERATION`: a field line after an
//! `END_OPERATION`, with no begin line between, starts a new block.

use std::collections::BTreeMap;

use crate::description::{Description, tapered_kind};
use crate::{CatalogError, CatalogTool, Kind, MAX_TOOLS_PER_FILE, Read, Skipped, Source, Units, check_size, flute_count, given, number, refuse};

/// Blocks whose lines are skipped, by their begin and end words.
const SKIPPED_BLOCKS: [(&str, &str); 4] = [
    ("BEGIN_CUSTOM_GEO", "END_CUSTOM_GEO"),
    ("BEGIN_EXPRESSION", "END_EXPRESSION"),
    ("BEGIN_ATTRIBUTES", "END_ATTRIBUTES"),
    ("BEGIN_VERSION", "END_VERSION"),
];

#[derive(Clone, Copy, PartialEq)]
enum State {
    /// Before the first block: field lines are the file's header and ignored.
    Start,
    InBlock,
    /// After an `END_OPERATION`: a field line starts a block (the missing-begin defect).
    AfterEnd,
}

/// One block's fields: name to value, and the text that followed it.
#[derive(Default)]
struct Block {
    line: usize,
    fields: BTreeMap<String, (String, Option<String>)>,
    last: Option<String>,
}

/// Reads an `.etl` file. The files don't name their maker, so the caller passes it, and the
/// file's family (`group`, such as "Aluminum").
pub fn read_etl(text: &str, maker: &str, group: &str) -> Result<Read<CatalogTool>, CatalogError> {
    check_size(text)?;
    let mut out = Read::default();
    let mut state = State::Start;
    let mut block = Block::default();
    let mut skipping: Option<(&str, usize)> = None;
    let mut in_string = false;
    for (n, raw) in text.lines().enumerate() {
        let line_no = n + 1;
        let line = raw.trim();
        let word = line.split(';').next().unwrap_or("").trim();
        if let Some((end, depth)) = skipping {
            let begin = SKIPPED_BLOCKS.iter().find(|(_, e)| *e == end).map(|(b, _)| *b).unwrap_or("");
            // Some files run end markers together with no line break (`END_CUSTOM_GEO_ITEMEND_CUSTOM_GEO`).
            if word == end || word.ends_with(end) {
                skipping = if depth <= 1 { None } else { Some((end, depth - 1)) };
            } else if word == begin {
                skipping = Some((end, depth.saturating_add(1)));
            }
            continue;
        }
        if let Some((_, end)) = SKIPPED_BLOCKS.iter().find(|(b, _)| *b == word) {
            skipping = Some((end, 1));
            continue;
        }
        if word == "BEGIN_PROCESS" {
            continue;
        }
        if word == "BEGIN_STRING" {
            in_string = true;
            continue;
        }
        if word == "END_STRING" {
            in_string = false;
            continue;
        }
        if word == "BEGIN_OPERATION" {
            if state == State::InBlock {
                finish(&mut block, maker, group, &mut out)?;
            }
            block = Block { line: line_no, ..Block::default() };
            state = State::InBlock;
            continue;
        }
        if word == "END_OPERATION" {
            if state == State::InBlock {
                finish(&mut block, maker, group, &mut out)?;
            }
            state = State::AfterEnd;
            continue;
        }
        if let Some(text_value) = line.strip_prefix(':') {
            if state == State::InBlock
                && let Some(name) = &block.last
                && let Some((_, t)) = block.fields.get_mut(name)
            {
                match t {
                    Some(prev) => {
                        prev.push(' ');
                        prev.push_str(text_value.trim());
                    }
                    None => *t = Some(text_value.trim().to_string()),
                }
            }
            continue;
        }
        if in_string {
            continue;
        }
        let parts: Vec<&str> = line.split(';').collect();
        let is_field = parts.get(3).is_some_and(|p| p.trim() == "CAPTION");
        if !is_field {
            continue;
        }
        match state {
            State::Start => continue,
            State::AfterEnd => {
                block = Block { line: line_no, ..Block::default() };
                state = State::InBlock;
            }
            State::InBlock => {}
        }
        let name = parts.first().map(|p| p.trim()).unwrap_or("").to_string();
        let value = parts.get(2).map(|p| p.trim()).unwrap_or("").to_string();
        if block.fields.len() < 10_000 {
            block.fields.insert(name.clone(), (value, None));
        }
        block.last = Some(name);
    }
    if state == State::InBlock {
        finish(&mut block, maker, group, &mut out)?;
    }
    Ok(out)
}

fn finish(block: &mut Block, maker: &str, group: &str, out: &mut Read<CatalogTool>) -> Result<(), CatalogError> {
    let b = std::mem::take(block);
    if b.fields.is_empty() {
        return Ok(());
    }
    if out.items.len() + out.skipped.len() >= MAX_TOOLS_PER_FILE {
        return refuse(format!("the file holds more than {MAX_TOOLS_PER_FILE} tools"));
    }
    let edp = text_of(&b, "ToolID").map(|s| s.trim().to_string());
    match tool(&b, maker, group, edp.as_deref().unwrap_or("")) {
        Ok(t) => out.items.push(t),
        Err(reason) => out.skipped.push(Skipped { at: b.line, edp, reason }),
    }
    Ok(())
}

fn text_of<'a>(b: &'a Block, name: &str) -> Option<&'a str> {
    b.fields.get(name).and_then(|(_, t)| t.as_deref())
}

fn num(b: &Block, name: &str) -> Result<Option<f64>, String> {
    match b.fields.get(name) {
        Some((v, _)) => number(v, name),
        None => Ok(None),
    }
}

fn tool(b: &Block, maker: &str, group: &str, edp: &str) -> Result<CatalogTool, String> {
    if edp.is_empty() {
        return Err("it has no ToolID".into());
    }
    let description = text_of(b, "Comment").unwrap_or("").trim().to_string();
    let desc = Description::read(&description);
    let up = description.to_uppercase();
    let units = match num(b, "ToolUnit")?.map(|u| u as i64) {
        Some(70) => Units::Inch,
        Some(71) => Units::Mm,
        Some(u) => return Err(format!("its ToolUnit {u} is neither 70 (inches) nor 71 (mm)")),
        None => return Err("it has no ToolUnit".into()),
    };
    let s = units.scale();
    let len = |name: &str| -> Result<Option<f64>, String> { Ok(given(num(b, name)?).map(|v| v * s)) };
    let radius = len("ToolRadius")?;
    let style = num(b, "ToolStyle")?.map(|v| v as i64);
    let kind = match style {
        Some(1) => Kind::Flat,
        Some(9) => Kind::Ball,
        Some(7) if desc.corner_chamfer_word => Kind::CornerChamfer,
        Some(7) => Kind::CornerRadius,
        Some(10) => tapered_kind(&up).unwrap_or(if radius.is_some_and(|r| r > 0.0) { Kind::TaperedCornerRadius } else { Kind::TaperedFlat }),
        _ => desc.kind.unwrap_or(Kind::Other),
    };
    let diameter = len("ToolDiameter")?.ok_or("it has no ToolDiameter")?;
    let mut t = CatalogTool::new(maker, edp, kind, units, diameter, Source::Esprit);
    t.description = description;
    t.group = group.to_string();
    t.length_of_cut = len("CuttingLength")?;
    t.overall_length = len("OverallLength")?;
    t.flutes = flute_count(num(b, "NumberOfFlutes")?)?;
    t.shank_diameter = len("ShankTopDiameter")?;
    match kind {
        Kind::CornerChamfer => {
            t.chamfer_leg = radius.or(desc.corner_chamfer);
            t.included_angle = given(num(b, "ShankAngle")?).map(|a| a * 2.0).or(desc.included_angle);
        }
        Kind::Ball | Kind::TaperedBall => {}
        _ => t.corner_radius = radius,
    }
    if kind.is_tapered() {
        t.taper_angle = given(num(b, "TaperAngle")?);
        t.tip_diameter = len("TipDiameter")?;
    }
    if num(b, "ShankType")?.map(|v| v as i64) == Some(1) {
        let neck = len("ShankDiameter")?;
        let reach = len("ShankBottomLength")?;
        if let (Some(neck), Some(reach), Some(shank), Some(loc)) = (neck, reach, t.shank_diameter, t.length_of_cut)
            && neck < shank
            && reach > loc
        {
            t.neck_diameter = Some(neck);
            t.reach = Some(reach);
        }
    }
    if t.included_angle.is_none() {
        t.included_angle = desc.included_angle;
    }
    t.helix_angle = desc.helix_angle;
    t.coating = desc.coating;
    t.check()?;
    Ok(t)
}
