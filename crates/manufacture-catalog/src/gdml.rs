//! ESPRIT TNG library (`.gdml`): tool outlines only.
//!
//! XML. Each tool is an `<Annotation name="#cutterN">` whose text is a second, escaped XML
//! document holding `<Tool nodeName="EDP">`, one `<CutterShape>` (the fluted part, cutting) and
//! `<Shape>` elements (neck and shank). Each shape's `<Solid>` holds `<Revolve><Contour
//! startPoint="x y">` followed by `<Line endPoint>` and `<Arc endPoint arcCenter arcDirection>`.
//! Values are mm, `x` along the axis and `y` the radius; a `<Translation trans="a b c">` in the
//! solid's transformation shifts it along the axis by `c`.

use crate::xml::{self, Element};
use crate::{CatalogError, MAX_LENGTH, MAX_TOOLS_PER_FILE, OutlinePoint, OutlineSegment, OutlineSolid, Read, Skipped, check_size, refuse};

/// The most solids one tool's outline may have, and segments one solid.
const MAX_SOLIDS: usize = 64;
const MAX_SEGMENTS: usize = 10_000;

/// One tool's outline as a `.gdml` file draws it.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolOutline {
    pub maker: String,
    pub edp: String,
    pub solids: Vec<OutlineSolid>,
}

/// Reads a `.gdml` file's outlines. The file doesn't name its maker, so the caller passes it.
pub fn read_gdml(text: &str, maker: &str) -> Result<Read<ToolOutline>, CatalogError> {
    check_size(text)?;
    let doc = xml::parse(text).map_err(|e| CatalogError(format!("not an XML file: {e}")))?;
    let mut annotations = Vec::new();
    collect_cutters(&doc, &mut annotations);
    if annotations.len() > MAX_TOOLS_PER_FILE {
        return refuse(format!("the file holds more than {MAX_TOOLS_PER_FILE} tools"));
    }
    let mut out = Read::default();
    for (i, a) in annotations.into_iter().enumerate() {
        match outline(a, maker) {
            Ok(o) => out.items.push(o),
            Err((edp, reason)) => out.skipped.push(Skipped { at: i + 1, edp, reason }),
        }
    }
    Ok(out)
}

/// Every `<Annotation name="#cutter…">`, in document order. Other annotations (`Tool_N_Name`,
/// `Tool_N_Technology`, `ToolAssembly_*`) are passed over.
fn collect_cutters<'a>(e: &'a Element, out: &mut Vec<&'a Element>) {
    if e.name == "Annotation" && e.attr("name").is_some_and(|n| n.starts_with("#cutter")) {
        out.push(e);
        return;
    }
    for c in e.elements() {
        collect_cutters(c, out);
    }
}

fn outline(annotation: &Element, maker: &str) -> Result<ToolOutline, (Option<String>, String)> {
    // The annotation's text is the escaped inner document; the scanner has unescaped it once.
    let inner = annotation.text();
    let doc = xml::parse(&inner).map_err(|e| (None, format!("its tool document is not XML: {e}")))?;
    let tool = doc.find("Tool").ok_or((None, "its tool document has no <Tool>".to_string()))?;
    let edp = tool.attr("nodeName").map(str::trim).unwrap_or("").to_string();
    if edp.is_empty() {
        return Err((None, "its <Tool> has no nodeName".into()));
    }
    let fail = |reason: String| (Some(edp.clone()), reason);
    let mut shapes = Vec::new();
    collect_shapes(tool, &mut shapes);
    let mut solids = Vec::new();
    for (shape, cutting) in shapes {
        let mut found = Vec::new();
        collect_named(shape, "Solid", &mut found);
        for solid in found {
            if solids.len() >= MAX_SOLIDS {
                return Err(fail(format!("its outline has more than {MAX_SOLIDS} solids")));
            }
            let shift = match solid.find("Translation").or_else(|| shape_translation(shape)) {
                Some(t) => translation(t).map_err(fail)?,
                None => 0.0,
            };
            let contour = solid.find("Contour").ok_or_else(|| fail("a solid has no <Contour>".into()))?;
            solids.push(revolved(contour, cutting, shift).map_err(fail)?);
        }
    }
    if solids.is_empty() {
        return Err(fail("it has no shapes".into()));
    }
    Ok(ToolOutline { maker: maker.to_string(), edp, solids })
}

/// The `<CutterShape>` (cutting) and `<Shape>` (not) elements under `e`, in document order.
fn collect_shapes<'a>(e: &'a Element, out: &mut Vec<(&'a Element, bool)>) {
    for c in e.elements() {
        match c.name.as_str() {
            "CutterShape" => out.push((c, true)),
            "Shape" => out.push((c, false)),
            _ => collect_shapes(c, out),
        }
    }
}

fn collect_named<'a>(e: &'a Element, name: &str, out: &mut Vec<&'a Element>) {
    for c in e.elements() {
        if c.name == name {
            out.push(c);
        } else {
            collect_named(c, name, out);
        }
    }
}

/// A `<Translation>` in the shape but outside its solids, when the solid has none of its own.
fn shape_translation(shape: &Element) -> Option<&Element> {
    fn walk(e: &Element) -> Option<&Element> {
        e.elements().filter(|c| c.name != "Solid").find_map(|c| if c.name == "Translation" { Some(c) } else { walk(c) })
    }
    walk(shape)
}

/// The shift along the axis: the third number of `trans`.
fn translation(t: &Element) -> Result<f64, String> {
    let trans = t.attr("trans").unwrap_or("");
    let values = numbers(trans, "trans")?;
    match values.get(2) {
        Some(c) => Ok(*c),
        None => Err(format!("a translation \"{}\" has fewer than three numbers", crate::short(trans))),
    }
}

/// The numbers in a space-separated attribute, each finite and within 10 m.
fn numbers(text: &str, what: &str) -> Result<Vec<f64>, String> {
    text.split([' ', ',', '\t', '\n', '\r'])
        .filter(|p| !p.is_empty())
        .take(16)
        .map(|p| match p.parse::<f64>() {
            Ok(v) if v.is_finite() && v.abs() <= MAX_LENGTH => Ok(v),
            _ => Err(format!("its {what} \"{}\" is not a number within 10 m", crate::short(p))),
        })
        .collect()
}

/// An `x y` attribute: (along the axis, radius as written).
fn pair(e: &Element, name: &str) -> Result<(f64, f64), String> {
    let text = e.attr(name).ok_or_else(|| format!("a <{}> has no {name}", e.name))?;
    let v = numbers(text, name)?;
    match (v.first(), v.get(1)) {
        (Some(x), Some(y)) => Ok((*x, *y)),
        _ => Err(format!("its {name} \"{}\" is not two numbers", crate::short(text))),
    }
}

/// One revolved solid from its contour. A mirrored outline (negative `y`) is folded over the axis
/// and its arcs turn the other way.
fn revolved(contour: &Element, cutting: bool, shift: f64) -> Result<OutlineSolid, String> {
    let start = pair(contour, "startPoint")?;
    let mut raw = Vec::new();
    for e in contour.elements() {
        if raw.len() >= MAX_SEGMENTS {
            return Err(format!("a contour has more than {MAX_SEGMENTS} segments"));
        }
        match e.name.as_str() {
            "Line" => raw.push((pair(e, "endPoint")?, None)),
            "Arc" => {
                let end = pair(e, "endPoint")?;
                let centre = pair(e, "arcCenter")?;
                let clockwise = match e.attr("arcDirection").map(str::trim) {
                    Some("CW") => true,
                    Some("CCW") => false,
                    other => {
                        return Err(format!("an arc's direction \"{}\" is neither CW nor CCW", other.unwrap_or("")));
                    }
                };
                raw.push((end, Some((centre, clockwise))));
            }
            _ => {}
        }
    }
    let mirrored = start.1 < -1e-9 || raw.iter().any(|((_, y), _)| *y < -1e-9);
    let point = |(x, y): (f64, f64)| OutlinePoint { z: x + shift, r: y.abs() };
    let segments = raw
        .into_iter()
        .map(|(end, arc)| match arc {
            None => OutlineSegment::Line { end: point(end) },
            Some((centre, clockwise)) => OutlineSegment::Arc { end: point(end), centre: point(centre), clockwise: clockwise != mirrored },
        })
        .collect();
    Ok(OutlineSolid { cutting, start: point(start), segments })
}
