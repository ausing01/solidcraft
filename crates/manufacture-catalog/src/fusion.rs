//! Fusion tool library (`.json`): an object with a `data` array of tools.
//!
//! Each tool names `product-id`, `description`, `type`, `tapered-type`, `unit`, `vendor` and
//! `product-link`, and its geometry (`DC`, `RE`, `LCF`, `OAL`, `SFDM`, `NOF`, `TA`, `SIG`,
//! `tip-diameter`, and `shaft.segments` for a neck). A field is looked up on the tool and then in
//! its `geometry` object. `start-values` presets are placeholders and ignored, and `LB` is not the
//! reach (it includes the cone up to the shank).

use crate::description::Description;
use crate::json::{self, Value};
use crate::{CatalogError, CatalogTool, Kind, MAX_TOOLS_PER_FILE, Read, Skipped, Source, Units, check_size, flute_count, given, refuse};

/// Entry types that are not cutters and are passed over without a word.
const NOT_TOOLS: [&str; 2] = ["holder", "probe"];

/// Reads a Fusion `.json` tool library; `group` is the file's family.
pub fn read_fusion(file: &str, group: &str) -> Result<Read<CatalogTool>, CatalogError> {
    check_size(file)?;
    let doc = json::parse(file).map_err(|e| CatalogError(format!("not a JSON file: {e}")))?;
    let Some(data) = doc.get("data").and_then(Value::as_array) else {
        return refuse("not a Fusion tool library: it has no \"data\" array");
    };
    if data.len() > MAX_TOOLS_PER_FILE {
        return refuse(format!("the file holds more than {MAX_TOOLS_PER_FILE} tools"));
    }
    let mut out = Read::default();
    for (i, entry) in data.iter().enumerate() {
        let kind_text = text(entry, "type").unwrap_or("");
        if NOT_TOOLS.contains(&kind_text) {
            continue;
        }
        let edp = text(entry, "product-id").map(|s| s.trim().to_string());
        match tool(entry, edp.as_deref().unwrap_or(""), group) {
            Ok(t) => out.items.push(t),
            Err(reason) => out.skipped.push(Skipped { at: i + 1, edp, reason }),
        }
    }
    Ok(out)
}

/// A field of the tool, or of its `geometry`.
fn field<'a>(tool: &'a Value, name: &str) -> Option<&'a Value> {
    tool.get(name).or_else(|| tool.get("geometry").and_then(|g| g.get(name)))
}

fn text<'a>(tool: &'a Value, name: &str) -> Option<&'a str> {
    field(tool, name).and_then(Value::as_str)
}

/// A number field: a JSON number, or text holding one.
fn num_of(v: &Value, name: &str) -> Result<Option<f64>, String> {
    match v {
        Value::Number(n) => Ok(Some(*n)),
        Value::String(s) => crate::number(s, name),
        Value::Null => Ok(None),
        _ => Err(format!("its {name} is not a number")),
    }
}

fn num(tool: &Value, name: &str) -> Result<Option<f64>, String> {
    match field(tool, name) {
        Some(v) => num_of(v, name),
        None => Ok(None),
    }
}

fn tool(entry: &Value, edp: &str, group: &str) -> Result<CatalogTool, String> {
    if edp.is_empty() {
        return Err("it has no product-id".into());
    }
    let units = match text(entry, "unit").map(str::trim) {
        Some("inches") => Units::Inch,
        Some("millimeters") => Units::Mm,
        Some(u) => return Err(format!("its unit \"{}\" is neither inches nor millimeters", crate::short(u))),
        None => return Err("it has no unit".into()),
    };
    let s = units.scale();
    let len = |name: &str| -> Result<Option<f64>, String> { Ok(given(num(entry, name)?).map(|v| v * s)) };
    let description = text(entry, "description").unwrap_or("").trim().to_string();
    let desc = Description::read(&description);
    let corner = len("RE")?;
    let kind = match text(entry, "type").unwrap_or("") {
        _ if desc.corner_chamfer_word => Kind::CornerChamfer,
        "flat end mill" => Kind::Flat,
        "ball end mill" => Kind::Ball,
        "bull nose end mill" => Kind::CornerRadius,
        "tapered mill" => {
            if text(entry, "tapered-type") == Some("tapered_ball") {
                Kind::TaperedBall
            } else if corner.is_some_and(|r| r > 0.0) {
                Kind::TaperedCornerRadius
            } else {
                Kind::TaperedFlat
            }
        }
        "chamfer mill" => Kind::ChamferMill,
        // Diamond-cut routers are listed as spot drills.
        "spot drill" if desc.end_mill_word => Kind::Other,
        "spot drill" => Kind::SpotDrill,
        "drill" => Kind::Drill,
        _ => Kind::Other,
    };
    let dc = len("DC")?;
    // A tapered ball's DC is where the ball meets the taper; the ball's own diameter is the
    // description's DIA.
    let diameter = if kind == Kind::TaperedBall { desc.diameter.or(dc) } else { dc };
    let diameter = diameter.ok_or("it has no DC")?;
    let maker = text(entry, "vendor").unwrap_or("").trim();
    if maker.is_empty() {
        return Err("it has no vendor".into());
    }
    let mut t = CatalogTool::new(maker, edp, kind, units, diameter, Source::Fusion);
    t.description = description;
    t.group = group.to_string();
    t.length_of_cut = len("LCF")?;
    t.overall_length = len("OAL")?;
    t.shank_diameter = len("SFDM")?;
    t.flutes = flute_count(num(entry, "NOF")?)?;
    let taper = given(num(entry, "TA")?);
    match kind {
        Kind::Ball | Kind::TaperedBall => {}
        Kind::CornerChamfer => {
            t.chamfer_leg = desc.corner_chamfer;
            t.included_angle = desc.included_angle;
        }
        Kind::ChamferMill => {
            t.included_angle = taper.map(|a| a * 2.0).or(desc.included_angle);
            t.tip_diameter = len("tip-diameter")?;
        }
        Kind::SpotDrill | Kind::Drill => t.included_angle = given(num(entry, "SIG")?),
        _ => t.corner_radius = corner,
    }
    if kind.is_tapered() {
        t.taper_angle = taper;
        t.tip_diameter = len("tip-diameter")?;
    } else if let (Some(shank), Some(loc)) = (t.shank_diameter, t.length_of_cut) {
        neck(entry, s, shank, loc, &mut t)?;
    }
    if t.included_angle.is_none() {
        t.included_angle = desc.included_angle;
    }
    t.product_link = text(entry, "product-link").map(str::trim).filter(|l| !l.is_empty()).map(str::to_string);
    t.helix_angle = desc.helix_angle;
    t.coating = desc.coating;
    t.check()?;
    Ok(t)
}

/// The neck from `shaft.segments` (going up from the flutes): the first segment's lower diameter
/// when it is narrower than the shank, reaching the length of cut plus the leading segments whose
/// upper diameter is still narrower than the shank. No height means a cone straight from the
/// flutes to the shank, and no neck.
fn neck(entry: &Value, scale: f64, shank: f64, loc: f64, t: &mut CatalogTool) -> Result<(), String> {
    let Some(segments) = field(entry, "shaft").and_then(|s| s.get("segments")).and_then(Value::as_array) else {
        return Ok(());
    };
    let seg = |v: &Value, name: &str| -> Result<Option<f64>, String> {
        match v.get(name) {
            Some(x) => Ok(num_of(x, name)?.map(|n| n * scale)),
            None => Ok(None),
        }
    };
    let Some(first) = segments.first() else { return Ok(()) };
    let Some(neck) = seg(first, "lower-diameter")? else { return Ok(()) };
    if !(neck < shank) {
        return Ok(());
    }
    let mut extra = 0.0;
    for s in segments.iter().take(1000) {
        match seg(s, "upper-diameter")? {
            Some(upper) if upper < shank => extra += seg(s, "height")?.unwrap_or(0.0),
            _ => break,
        }
    }
    if extra > 0.0 && extra.is_finite() {
        t.neck_diameter = Some(neck);
        t.reach = Some(loc + extra);
    }
    Ok(())
}
