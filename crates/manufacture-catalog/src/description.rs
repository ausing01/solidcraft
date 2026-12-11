//! What a maker's description line says: coating, helix, dimensions, included angle and kind.
//!
//! Lines look like `0.1250" (1/8) DIA X 0.375" LOC X ... 45° HELIX, ALTIN COATED`: dimensions are
//! the parts between ` X `, a number with `"` or no unit is inches, one followed by `MM` is mm.

use crate::{Kind, MM_PER_INCH};

/// The facts a description line gives, in millimetres and degrees.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Description {
    pub coating: Option<String>,
    pub helix_angle: Option<f64>,
    pub diameter: Option<f64>,
    pub tip_diameter: Option<f64>,
    pub corner_chamfer: Option<f64>,
    pub included_angle: Option<f64>,
    pub kind: Option<Kind>,
    /// It says CORNER CHAMFER.
    pub corner_chamfer_word: bool,
    /// It says END MILL.
    pub end_mill_word: bool,
}

impl Description {
    pub fn read(line: &str) -> Description {
        // Descriptions are one line; a hostile one is cut to a sane length first.
        let line: String = line.chars().take(4096).collect();
        let up = line.to_uppercase();
        let parts: Vec<&str> = up.split(" X ").collect();
        Description {
            coating: coating(&line),
            helix_angle: before_word(&up, "HELIX").filter(|a| (0.0..=90.0).contains(a)),
            diameter: dimension(&parts, Label::Dia),
            tip_diameter: dimension(&parts, Label::TipDia),
            corner_chamfer: dimension(&parts, Label::CornerChamfer),
            included_angle: before_word(&up, "INCLUDED").filter(|a| (0.0..=180.0).contains(a)),
            kind: kind(&up),
            corner_chamfer_word: up.contains("CORNER CHAMFER"),
            end_mill_word: up.contains("END MILL"),
        }
    }
}

/// The coating: the text after the last comma. `X COATED` is X, `UNCOATED` is "Uncoated", and a
/// short grade with no digits (`PCD`) is itself.
fn coating(line: &str) -> Option<String> {
    let (_, tail) = line.rsplit_once(',')?;
    let tail = tail.trim();
    let up = tail.to_uppercase();
    if up == "UNCOATED" {
        return Some("Uncoated".into());
    }
    let coated = tail.len() >= 7 && tail.get(tail.len() - 7..).is_some_and(|s| s.eq_ignore_ascii_case(" COATED"));
    if coated {
        let name = tail.get(..tail.len() - 7).unwrap_or("").trim();
        return (!name.is_empty()).then(|| name.to_string());
    }
    let short_grade = !tail.is_empty() && tail.chars().count() <= 10 && tail.chars().all(|c| c.is_alphabetic() || c == '-' || c == '+' || c == '/');
    short_grade.then(|| tail.to_string())
}

/// The angle written just before `word`: "45° HELIX", "45 DEG HELIX", "45Â° HELIX",
/// "90 DEG INCLUDED".
fn before_word(up: &str, word: &str) -> Option<f64> {
    let at = up.find(word)?;
    let head = up.get(..at)?.trim_end();
    let head = head.strip_suffix("DEG").map(str::trim_end).unwrap_or(head);
    let head = head.strip_suffix('°').unwrap_or(head);
    let head = head.strip_suffix('Â').unwrap_or(head).trim_end();
    trailing_number(head)
}

/// The number at the end of `text`, if it ends in one.
fn trailing_number(text: &str) -> Option<f64> {
    let start = text.rfind(|c: char| !(c.is_ascii_digit() || c == '.')).map(|i| i + 1).unwrap_or(0);
    let digits = text.get(start..)?;
    if digits.is_empty() || !digits.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    // `1/8` is a fraction, not the number 8; `-` would be a sign this format never writes.
    if text.get(..start).and_then(|h| h.chars().next_back()).is_some_and(|c| c == '/' || c == '-') {
        return None;
    }
    digits.parse::<f64>().ok().filter(|v| v.is_finite())
}

#[derive(Clone, Copy, PartialEq)]
enum Label {
    Dia,
    TipDia,
    CornerChamfer,
}

/// The first dimension with `label` among the ` X ` parts, in millimetres.
fn dimension(parts: &[&str], label: Label) -> Option<f64> {
    parts.iter().find_map(|part| {
        let head = label_head(part, label)?;
        value_before(head)
    })
}

/// The text before `label` in `part`. A bare `DIA` must be a word of its own and not `SHANK DIA`,
/// `TIP DIA` or `NECK DIA`.
fn label_head(part: &str, label: Label) -> Option<&str> {
    let word = match label {
        Label::Dia | Label::TipDia => "DIA",
        Label::CornerChamfer => "CORNER CHAMFER",
    };
    let mut from = 0;
    while let Some(i) = part.get(from..).and_then(|rest| rest.find(word)) {
        let at = from + i;
        from = at + word.len();
        let after_ok = part.get(at + word.len()..).and_then(|r| r.chars().next()).is_none_or(|c| !c.is_alphanumeric());
        let head = part.get(..at)?;
        let before_ok = head.chars().next_back().is_none_or(|c| !c.is_alphanumeric());
        if !(after_ok && before_ok) {
            continue;
        }
        let prev = head.trim_end();
        let qualified = |q: &str| prev.ends_with(q);
        match label {
            Label::Dia => {
                if qualified("SHANK") || qualified("TIP") || qualified("NECK") {
                    continue;
                }
                return Some(head);
            }
            Label::TipDia => {
                if let Some(h) = prev.strip_suffix("TIP") {
                    return Some(h);
                }
            }
            Label::CornerChamfer => return Some(head),
        }
    }
    None
}

/// The value at the end of `head`: `0.1250" (1/8)`, `2.000 MM`, `0.0300`, `0.1180" (3 MM)`.
fn value_before(head: &str) -> Option<f64> {
    let mut h = head.trim_end();
    if h.ends_with(')')
        && let Some(open) = h.rfind('(')
    {
        h = h.get(..open)?.trim_end();
    }
    let mut mm = false;
    if let Some(rest) = h.strip_suffix("MM") {
        mm = true;
        h = rest.trim_end();
    }
    let inch_mark = h.strip_suffix('"');
    if let Some(rest) = inch_mark {
        h = rest.trim_end();
        mm = false;
    }
    let v = trailing_number(h)?;
    Some(if mm { v } else { v * MM_PER_INCH })
}

/// The kind the words say, in the order the rules list them.
fn kind(up: &str) -> Option<Kind> {
    let multi = up.contains("MULTI-AXIS");
    if multi && up.contains("LENS") {
        return Some(Kind::LensBarrel);
    }
    if multi && up.contains("OVAL") {
        return Some(Kind::OvalBarrel);
    }
    if up.contains("TAPER MULTI-AXIS") {
        return Some(Kind::TaperBarrel);
    }
    if up.contains("CORNER CHAMFER") {
        return Some(Kind::CornerChamfer);
    }
    if up.contains("CHAMFER MILL") {
        return Some(Kind::ChamferMill);
    }
    if up.contains("SPOT DRILL") {
        return Some(Kind::SpotDrill);
    }
    if up.contains("TAPERED") {
        if up.contains("BALL") {
            return Some(Kind::TaperedBall);
        }
        if up.contains("RADIUS") {
            return Some(Kind::TaperedCornerRadius);
        }
    }
    if up.contains("BALL") {
        return Some(Kind::Ball);
    }
    if up.contains("CORNER RADIUS") {
        return Some(Kind::CornerRadius);
    }
    if up.contains("SQUARE") {
        return Some(Kind::Flat);
    }
    None
}

/// For a tapered tool (ESPRIT style 10): ball, radius or flat from the words, if they say.
pub(crate) fn tapered_kind(up: &str) -> Option<Kind> {
    if up.contains("BALL") {
        Some(Kind::TaperedBall)
    } else if up.contains("RADIUS") {
        Some(Kind::TaperedCornerRadius)
    } else if up.contains("SQUARE") || up.contains("FLAT") {
        Some(Kind::TaperedFlat)
    } else {
        None
    }
}
