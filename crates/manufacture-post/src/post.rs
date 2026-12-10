//! The post file: how a program is written for one kind of controller. It is data (read from
//! JSON), not code: line templates around the motion, and switches for how the motion itself is
//! written. What the machine can do is the machine definition's business, not the post's.
//!
//! Templates may use these placeholders:
//!
//! - everywhere: `{program}` (program name), `{program_number}` (the `O` number, padded to
//!   `program_number_digits`), `{units}` (`G21` or `G20`), `{work_offset}` (`G54` to `G59`),
//!   `{tool}` (tool number), `{diameter}` (tool diameter in output units), `{rpm}` (spindle
//!   speed) and `{clearance}` (the operation's clearance height);
//! - the dwell template and drilling cycles: `{seconds}` and `{milliseconds}` (a whole number);
//! - drilling cycles: `{x}` `{y}` (hole), `{z}` (bottom), `{r}` (retract plane), `{q}` (peck
//!   depth) and `{feed}`.
//!
//! Lines that start with `%` or `O` are never given line numbers.

use serde::{Deserialize, Serialize};

use crate::error::{PostError, Result, invalid};
use crate::machine::FORMAT;

/// Most lines in one template block.
const MAX_TEMPLATE_LINES: usize = 64;
/// Longest template line.
const MAX_TEMPLATE_LEN: usize = 200;

/// Placeholders every template may use.
const GENERAL: &[&str] = &["program", "program_number", "units", "work_offset", "tool", "diameter", "rpm", "clearance"];
/// Placeholders of the dwell template.
const DWELL: &[&str] = &["seconds", "milliseconds"];
/// Placeholders of drilling cycles.
const CYCLE: &[&str] = &["x", "y", "z", "r", "q", "feed", "seconds", "milliseconds"];

/// Output units.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Units {
    /// Millimetres (`G21`).
    Mm,
    /// Inches (`G20`).
    Inch,
}

impl Units {
    /// Millimetres per output unit.
    pub fn mm(self) -> f64 {
        match self {
            Units::Mm => 1.0,
            Units::Inch => 25.4,
        }
    }
    /// The G code that selects them.
    pub fn code(self) -> &'static str {
        match self {
            Units::Mm => "G21",
            Units::Inch => "G20",
        }
    }
}

/// How comments are written.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommentStyle {
    /// `(comment)`
    Parentheses,
    /// `; comment`
    Semicolon,
    /// No comments are written.
    None,
}

/// Line numbers (`N10`, `N20`…).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LineNumbers {
    /// The first number.
    pub start: u32,
    /// The step between lines.
    pub step: u32,
}

/// Canned drilling cycles. Without them a post spells drilling out as moves.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Drilling {
    /// Written before the first hole of a run (a return-plane mode, say).
    #[serde(default)]
    pub start: Vec<String>,
    /// One hole drilled in one go.
    pub drill: String,
    /// One hole with a dwell at the bottom.
    pub dwell: String,
    /// One hole drilled in pecks.
    pub peck: String,
    /// Written after the last hole of a run (the cycle cancel).
    #[serde(default)]
    pub end: Vec<String>,
}

fn format_one() -> u32 {
    FORMAT
}
fn yes() -> bool {
    true
}
fn four() -> u8 {
    4
}
fn default_dwell() -> String {
    "G4 P{seconds}".into()
}

/// A post file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Post {
    /// File format version.
    #[serde(default = "format_one")]
    pub format: u32,
    /// Name shown in lists.
    pub name: String,
    /// File extension without the dot.
    pub extension: String,
    /// Output units.
    pub units: Units,
    /// Decimals of coordinates (at most 6).
    pub decimals: u8,
    /// Decimals of feed rates (at most 4).
    pub feed_decimals: u8,
    /// Line numbers, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_numbers: Option<LineNumbers>,
    /// Comment style.
    pub comments: CommentStyle,
    /// Whether comments are written in capitals.
    #[serde(default)]
    pub upper_case_comments: bool,
    /// Digits `{program_number}` is padded to.
    #[serde(default = "four")]
    pub program_number_digits: u8,
    /// Written once at the start.
    pub header: Vec<String>,
    /// Written for each change of tool.
    pub tool_change: Vec<String>,
    /// Whether `tool_change` is also written for the program's first tool.
    pub tool_change_first: bool,
    /// Written when the work offset changes (and for the first operation).
    #[serde(default)]
    pub work_offset_change: Vec<String>,
    /// Starts the spindle; written when the speed changes.
    pub spindle_on: Vec<String>,
    /// Stops the spindle before a tool change and at the end.
    pub spindle_off: Vec<String>,
    /// Turns coolant on.
    pub coolant_on: Vec<String>,
    /// Turns coolant off.
    pub coolant_off: Vec<String>,
    /// Written before each operation's moves, after the spindle starts (the approach to the
    /// clearance height with tool length compensation, say).
    #[serde(default)]
    pub operation_start: Vec<String>,
    /// Written after each operation's moves.
    #[serde(default)]
    pub operation_end: Vec<String>,
    /// Written once at the end.
    pub footer: Vec<String>,
    /// Whether arcs are written as `G2`/`G3` with `I` `J`; otherwise as short lines.
    pub arcs: bool,
    /// Chord error of arcs written as lines (mm).
    pub arc_tolerance: f64,
    /// Whether an arc that also moves in Z (a helix) is written as an arc; otherwise as short lines.
    #[serde(default = "yes")]
    pub helical_arcs: bool,
    /// Whether whole numbers are written with a decimal point (`X10.`), for controllers that
    /// read `X10` as ten of their smallest unit.
    #[serde(default)]
    pub trailing_decimal: bool,
    /// Whether motion codes are written with two digits (`G01` rather than `G1`).
    #[serde(default)]
    pub two_digit_codes: bool,
    /// How a dwell is written.
    #[serde(default = "default_dwell")]
    pub dwell: String,
    /// Canned drilling cycles; `None` spells drilling out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drilling: Option<Drilling>,
}

fn lines(l: &[&str]) -> Vec<String> {
    l.iter().map(|s| (*s).to_string()).collect()
}

/// Drilling with `G98` return, `G81`/`G82`/`G83` and `G80`, the dwell in milliseconds.
fn fanuc_drilling() -> Drilling {
    Drilling {
        start: lines(&["G98"]),
        drill: "G81 X{x} Y{y} Z{z} R{r} F{feed}".into(),
        dwell: "G82 X{x} Y{y} Z{z} R{r} P{milliseconds} F{feed}".into(),
        peck: "G83 X{x} Y{y} Z{z} R{r} Q{q} F{feed}".into(),
        end: lines(&["G80"]),
    }
}

impl Post {
    /// Names of the built-in posts.
    pub const BUILTIN: &'static [&'static str] = &["haas", "fanuc", "rs274", "grbl"];

    /// Haas-style controllers: `%` delimiters, five-digit `O` number, capital comments, a
    /// decimal point on every dimension, `T M6` tool changes with `G43 H` length offsets,
    /// canned drilling, and `G53` moves to the machine's home at tool changes and the end.
    pub fn haas() -> Post {
        Post {
            format: FORMAT,
            name: "Haas".into(),
            extension: "nc".into(),
            units: Units::Mm,
            decimals: 3,
            feed_decimals: 1,
            line_numbers: None,
            comments: CommentStyle::Parentheses,
            upper_case_comments: true,
            program_number_digits: 5,
            header: lines(&["%", "O{program_number} ({program})", "G90 G94 G17 {units} G40 G49 G80"]),
            tool_change: lines(&["G53 G0 Z0.", "T{tool} M6"]),
            tool_change_first: true,
            work_offset_change: lines(&["{work_offset}"]),
            spindle_on: lines(&["S{rpm} M3"]),
            spindle_off: lines(&["M5"]),
            coolant_on: lines(&["M8"]),
            coolant_off: lines(&["M9"]),
            operation_start: lines(&["G0 G43 H{tool} Z{clearance}"]),
            operation_end: Vec::new(),
            footer: lines(&["G53 G0 Z0.", "G53 G0 Y0.", "M30", "%"]),
            arcs: true,
            arc_tolerance: 0.005,
            helical_arcs: true,
            trailing_decimal: true,
            two_digit_codes: false,
            dwell: default_dwell(),
            drilling: Some(fanuc_drilling()),
        }
    }

    /// Fanuc-style controllers: as [`Post::haas`] with a four-digit `O` number and
    /// `G91 G28 Z0.` to reach the machine's Z home.
    pub fn fanuc() -> Post {
        Post {
            name: "Fanuc".into(),
            program_number_digits: 4,
            tool_change: lines(&["G91 G28 Z0.", "G90", "T{tool} M6"]),
            footer: lines(&["G91 G28 Z0.", "G90", "M30", "%"]),
            ..Post::haas()
        }
    }

    /// Controllers that follow the RS-274/NGC language closely (LinuxCNC and relatives):
    /// automatic tool change with tool length offsets.
    pub fn rs274() -> Post {
        Post {
            format: FORMAT,
            name: "RS-274 (LinuxCNC)".into(),
            extension: "ngc".into(),
            units: Units::Mm,
            decimals: 4,
            feed_decimals: 1,
            line_numbers: None,
            comments: CommentStyle::Parentheses,
            upper_case_comments: false,
            program_number_digits: 4,
            header: lines(&["({program})", "G17 {units} G40 G49 G80 G90 G94"]),
            tool_change: lines(&["T{tool} M6", "G43 H{tool}"]),
            tool_change_first: true,
            work_offset_change: lines(&["{work_offset}"]),
            spindle_on: lines(&["S{rpm} M3"]),
            spindle_off: lines(&["M5"]),
            coolant_on: lines(&["M8"]),
            coolant_off: lines(&["M9"]),
            operation_start: lines(&["G0 Z{clearance}"]),
            operation_end: Vec::new(),
            footer: lines(&["M30"]),
            arcs: true,
            arc_tolerance: 0.005,
            helical_arcs: true,
            trailing_decimal: false,
            two_digit_codes: false,
            dwell: default_dwell(),
            drilling: Some(Drilling { dwell: "G82 X{x} Y{y} Z{z} R{r} P{seconds} F{feed}".into(), ..fanuc_drilling() }),
        }
    }

    /// Grbl (hobby routers and small mills): no tool changer (a pause for the operator at each
    /// change), no tool length offsets, drilling spelled out.
    pub fn grbl() -> Post {
        Post {
            name: "Grbl".into(),
            extension: "gcode".into(),
            decimals: 3,
            header: lines(&["({program})", "{units} G90 G17 G94"]),
            tool_change: lines(&["(MSG, Change to tool {tool} and press cycle start)", "M0"]),
            tool_change_first: false,
            operation_start: lines(&["G0 Z{clearance}"]),
            drilling: None,
            ..Post::rs274()
        }
    }

    /// A built-in post by name.
    pub fn builtin(name: &str) -> Option<Post> {
        match name.trim().to_ascii_lowercase().as_str() {
            "haas" => Some(Post::haas()),
            "fanuc" => Some(Post::fanuc()),
            "rs274" | "linuxcnc" => Some(Post::rs274()),
            "grbl" => Some(Post::grbl()),
            _ => None,
        }
    }

    /// Reads a post file.
    pub fn from_json(text: &str) -> Result<Post> {
        let p: Post = serde_json::from_str(text).map_err(|e| PostError::Invalid(format!("the post file is not valid: {e}")))?;
        p.validate()?;
        Ok(p)
    }

    /// Whether the post writes the work offset anywhere.
    pub fn writes_work_offset(&self) -> bool {
        self.header.iter().chain(&self.tool_change).chain(&self.work_offset_change).chain(&self.operation_start).any(|l| l.contains("{work_offset}"))
    }

    /// Whether `{milliseconds}` (rather than `{seconds}`) gives the length of a dwell in `template`.
    pub(crate) fn in_milliseconds(template: &str) -> bool {
        template.contains("{milliseconds}")
    }

    /// Every switch is in range and every template only uses known placeholders.
    pub fn validate(&self) -> Result<()> {
        if self.format != FORMAT {
            return invalid(format!("post file format {} is not known (this version reads {FORMAT})", self.format));
        }
        if self.name.len() > MAX_TEMPLATE_LEN {
            return invalid("the post's name is too long");
        }
        if self.decimals > 6 || self.feed_decimals > 4 {
            return invalid("a post writes at most 6 decimals for coordinates and 4 for feeds");
        }
        if !(1..=8).contains(&self.program_number_digits) {
            return invalid("the program number has 1 to 8 digits");
        }
        if !(self.arc_tolerance > 0.0 && self.arc_tolerance <= 1.0) {
            return invalid("the post's arc tolerance must be above 0 and at most 1 mm");
        }
        if self.line_numbers.is_some_and(|n| n.step == 0) {
            return invalid("the post's line number step must be above 0");
        }
        if self.extension.is_empty() || self.extension.len() > 8 || !self.extension.chars().all(|c| c.is_ascii_alphanumeric()) {
            return invalid("the post's file extension must be 1 to 8 letters or digits");
        }
        check_line(&self.dwell, DWELL)?;
        let blocks = [
            &self.header,
            &self.tool_change,
            &self.work_offset_change,
            &self.spindle_on,
            &self.spindle_off,
            &self.coolant_on,
            &self.coolant_off,
            &self.operation_start,
            &self.operation_end,
            &self.footer,
        ];
        for block in blocks {
            check_block(block, GENERAL)?;
        }
        if let Some(d) = &self.drilling {
            check_block(&d.start, GENERAL)?;
            check_block(&d.end, GENERAL)?;
            for line in [&d.drill, &d.dwell, &d.peck] {
                check_line(line, CYCLE)?;
            }
        }
        Ok(())
    }
}

fn check_block(block: &[String], names: &[&str]) -> Result<()> {
    if block.len() > MAX_TEMPLATE_LINES {
        return invalid(format!("a post template has more than {MAX_TEMPLATE_LINES} lines"));
    }
    block.iter().try_for_each(|line| check_line(line, names))
}

fn check_line(line: &str, names: &[&str]) -> Result<()> {
    if line.len() > MAX_TEMPLATE_LEN || line.chars().any(char::is_control) {
        return invalid("a post template line is too long or has control characters");
    }
    // Catches unknown placeholders before any program is written.
    fill(line, |name| names.contains(&name).then(String::new)).map(|_| ())
}

/// `line` with each `{name}` replaced by `value(name)`; an error for a name it doesn't know.
pub(crate) fn fill(line: &str, value: impl Fn(&str) -> Option<String>) -> Result<String> {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(open) = rest.find('{') {
        let (before, after) = rest.split_at(open);
        out.push_str(before);
        let Some(close) = after.find('}') else { return invalid(format!("post template `{line}`: `{{` without `}}`")) };
        let (name, tail) = after.split_at(close);
        let name = name.strip_prefix('{').unwrap_or(name);
        let Some(v) = value(name) else { return invalid(format!("post template `{line}`: unknown placeholder `{{{name}}}`")) };
        out.push_str(&v);
        rest = tail.strip_prefix('}').unwrap_or(tail);
    }
    out.push_str(rest);
    Ok(out)
}
