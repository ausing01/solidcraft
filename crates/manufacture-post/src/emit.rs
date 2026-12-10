//! Writing a [`Program`] through a [`Post`].

use cad_values::{Vec2, Vec3};
use manufacture_geom::path::{arc_center_offset, arc_points};
use manufacture_geom::{DrillCycle, Move, Toolpath};
use serde::{Deserialize, Serialize};

use crate::error::{PostError, Result, invalid};
use crate::post::{CommentStyle, Post, fill};
use crate::program::{Program, ProgramOp, plain};

/// A written program.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Emitted {
    /// The G-code.
    pub text: String,
    /// For every step of the program's toolpaths (drilling cycles spelled out, as
    /// `Toolpath::expanded` numbers them, all operations in order) the line (from 0) that
    /// starts it.
    pub step_lines: Vec<usize>,
}

/// `v` with at most `decimals` decimals and no trailing zeros.
fn number(v: f64, decimals: u8) -> String {
    let mut s = format!("{:.*}", usize::from(decimals), v);
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    if s == "-0" { "0".into() } else { s }
}

/// What the general placeholders stand for while one operation is written.
#[derive(Clone, Debug, Default)]
struct Values {
    program: String,
    program_number: String,
    units: String,
    work_offset: String,
    tool: String,
    diameter: String,
    rpm: String,
    clearance: String,
}

impl Values {
    fn get(&self, name: &str) -> Option<String> {
        Some(
            match name {
                "program" => &self.program,
                "program_number" => &self.program_number,
                "units" => &self.units,
                "work_offset" => &self.work_offset,
                "tool" => &self.tool,
                "diameter" => &self.diameter,
                "rpm" => &self.rpm,
                "clearance" => &self.clearance,
                _ => return None,
            }
            .clone(),
        )
    }
}

struct Writer<'a> {
    post: &'a Post,
    out: String,
    /// Lines written so far.
    count: usize,
    line: Option<u32>,
    /// The position as written (what the controller believes) and exactly.
    x: Option<String>,
    y: Option<String>,
    z: Option<String>,
    pos: Option<Vec3>,
    feed: Option<String>,
    /// Inside a run of canned cycles.
    in_cycle: bool,
}

impl Writer<'_> {
    fn push(&mut self, text: &str) {
        self.out.push_str(text);
        self.out.push('\n');
        self.count += 1;
    }

    fn block(&mut self, text: &str) {
        let numbered = !(text.starts_with('%') || text.starts_with('O'));
        if let (true, Some(n), Some(numbering)) = (numbered, self.line, self.post.line_numbers) {
            self.out.push_str(&format!("N{n} "));
            self.line = Some(n.saturating_add(numbering.step));
        }
        self.push(text);
    }

    fn comment(&mut self, text: &str) {
        let text = plain(text);
        let text = if self.post.upper_case_comments { text.to_ascii_uppercase() } else { text };
        match self.post.comments {
            CommentStyle::Parentheses => self.push(&format!("({text})")),
            CommentStyle::Semicolon => self.push(&format!("; {text}")),
            CommentStyle::None => {}
        }
    }

    fn template(&mut self, lines: &[String], values: &Values) -> Result<()> {
        for line in lines {
            let text = fill(line, |n| values.get(n))?;
            self.block(&text);
        }
        Ok(())
    }

    /// A number as the controller wants it: with a decimal point even when whole, if the post says so.
    fn value(&self, v: f64, decimals: u8) -> String {
        let s = number(v, decimals);
        if self.post.trailing_decimal && !s.contains('.') { format!("{s}.") } else { s }
    }

    fn coord(&self, mm: f64) -> String {
        self.value(mm / self.post.units.mm(), self.post.decimals)
    }

    fn feed_value(&self, mm_per_min: f64) -> String {
        self.value(mm_per_min / self.post.units.mm(), self.post.feed_decimals)
    }

    /// Forget where the tool is: the next move states every axis.
    fn reset(&mut self) {
        (self.x, self.y, self.z, self.pos, self.feed) = (None, None, None, None, None);
    }

    /// The word of motion code `n` (0–3): `G1`, or `G01` for a post that pads its codes.
    fn motion(&self, n: u8) -> String {
        if self.post.two_digit_codes { format!("G{n:02}") } else { format!("G{n}") }
    }

    /// A `G0`/`G1` block for the axes among `xy` and `z` that change; nothing if none does.
    fn linear(&mut self, code: u8, to: Vec3, xy: bool, z: bool, feed: Option<f64>) {
        let (nx, ny, nz) = (self.coord(to.x), self.coord(to.y), self.coord(to.z));
        let mut words = String::new();
        if xy && self.x.as_ref() != Some(&nx) {
            words.push_str(&format!(" X{nx}"));
            self.x = Some(nx);
        }
        if xy && self.y.as_ref() != Some(&ny) {
            words.push_str(&format!(" Y{ny}"));
            self.y = Some(ny);
        }
        if z && self.z.as_ref() != Some(&nz) {
            words.push_str(&format!(" Z{nz}"));
            self.z = Some(nz);
        }
        if words.is_empty() {
            return;
        }
        let feed = self.feed_word(feed);
        let code = self.motion(code);
        self.block(&format!("{code}{words}{feed}"));
    }

    /// ` F…` when the feed changes.
    fn feed_word(&mut self, feed: Option<f64>) -> String {
        let Some(feed) = feed else { return String::new() };
        let f = self.feed_value(feed);
        if self.feed.as_ref() == Some(&f) {
            return String::new();
        }
        self.feed = Some(f.clone());
        format!(" F{f}")
    }

    fn rapid(&mut self, to: Vec3) {
        // Never a diagonal rapid: up first when rising, across first when descending, and
        // straight up when the height is not yet known.
        if self.pos.is_none_or(|p| to.z > p.z) {
            self.linear(0, to, false, true, None);
            self.linear(0, to, true, false, None);
        } else {
            self.linear(0, to, true, false, None);
            self.linear(0, to, false, true, None);
        }
        self.pos = Some(to);
    }

    fn feed(&mut self, to: Vec3, feed: f64) {
        self.linear(1, to, true, true, Some(feed));
        self.pos = Some(to);
    }

    fn arc(&mut self, to: Vec3, center: Vec2, ccw: bool, feed: f64) -> Result<()> {
        let Some(from) = self.pos else { return Err(PostError::Invalid("a toolpath cuts an arc before its first positioning move".into())) };
        let (nx, ny) = (self.coord(to.x), self.coord(to.y));
        // An arc whose end is written the same as its start would be read as a full circle.
        if self.x.as_ref() == Some(&nx) && self.y.as_ref() == Some(&ny) {
            self.feed(to, feed);
            return Ok(());
        }
        let nz = self.coord(to.z);
        // A helix on a controller that only knows flat arcs goes out as lines too.
        let helix = self.z.as_ref() != Some(&nz);
        if !self.post.arcs || (helix && !self.post.helical_arcs) {
            for p in arc_points(from, to, center, ccw, self.post.arc_tolerance) {
                self.feed(p, feed);
            }
            return Ok(());
        }
        let mut words = format!("{} X{nx} Y{ny}", self.motion(if ccw { 3 } else { 2 }));
        if helix {
            words.push_str(&format!(" Z{nz}"));
        }
        let ij = arc_center_offset(from, center);
        words.push_str(&format!(" I{} J{}", self.coord(ij.x), self.coord(ij.y)));
        words.push_str(&self.feed_word(Some(feed)));
        (self.x, self.y, self.z, self.pos) = (Some(nx), Some(ny), Some(nz), Some(to));
        self.block(&words);
        Ok(())
    }

    fn end_cycle(&mut self, values: &Values) -> Result<()> {
        if self.in_cycle {
            self.in_cycle = false;
            if let Some(d) = &self.post.drilling {
                self.template(&d.end, values)?;
            }
        }
        Ok(())
    }

    /// One hole: a canned cycle when the post has them, otherwise spelled out.
    fn drill(&mut self, c: &DrillCycle, values: &Values) -> Result<()> {
        let Some(d) = &self.post.drilling else {
            for m in (Toolpath { moves: vec![Move::Drill(*c)] }).expanded() {
                match m {
                    Move::Rapid { to } => self.rapid(to),
                    Move::Feed { to, feed } => self.feed(to, feed),
                    Move::Dwell { seconds } => self.dwell(seconds)?,
                    Move::Arc { .. } | Move::Drill(_) => {}
                }
            }
            return Ok(());
        };
        if !self.in_cycle {
            self.template(&d.start, values)?;
            self.in_cycle = true;
        }
        let depth = c.top - c.bottom;
        let peck = c.peck.filter(|p| *p > 0.0 && *p < depth);
        let template = match peck {
            Some(_) => &d.peck,
            None if c.dwell > 0.0 => &d.dwell,
            None => &d.drill,
        };
        let (x, y, z, r) = (self.coord(c.x), self.coord(c.y), self.coord(c.bottom), self.coord(c.retract));
        let q = peck.map(|p| self.coord(p)).unwrap_or_default();
        let feed = self.feed_value(c.feed);
        let seconds = self.value(c.dwell, 3);
        let milliseconds = number((c.dwell * 1000.0).round(), 0);
        let text = fill(template, |n| {
            Some(match n {
                "x" => x.clone(),
                "y" => y.clone(),
                "z" => z.clone(),
                "r" => r.clone(),
                "q" => q.clone(),
                "feed" => feed.clone(),
                "seconds" => seconds.clone(),
                "milliseconds" => milliseconds.clone(),
                _ => return None,
            })
        })?;
        self.block(&text);
        // The cycle may return to the plane the tool started from rather than the retract
        // plane, so the next move states Z.
        (self.x, self.y, self.z, self.feed) = (Some(x), Some(y), None, None);
        self.pos = Some(Vec3::new(c.x, c.y, c.retract));
        Ok(())
    }

    fn dwell(&mut self, seconds: f64) -> Result<()> {
        if !(seconds >= 0.0 && seconds.is_finite()) {
            return invalid("a dwell must be 0 seconds or longer");
        }
        let (s, ms) = (self.value(seconds, 3), number((seconds * 1000.0).round(), 0));
        let text = fill(&self.post.dwell, |n| match n {
            "seconds" => Some(s.clone()),
            "milliseconds" => Some(ms.clone()),
            _ => None,
        })?;
        self.block(&text);
        Ok(())
    }

    /// The moves of one operation; `step_lines` gets the line each step starts at.
    fn moves(&mut self, op: &ProgramOp, values: &Values, step_lines: &mut Vec<usize>) -> Result<()> {
        for m in &op.path.moves {
            if !m.is_finite() {
                return invalid(format!("operation `{}` has a move with a number that is not finite", plain(&op.name)));
            }
            if !matches!(m, Move::Drill(_)) {
                self.end_cycle(values)?;
            }
            let here = self.count;
            let steps = match m {
                Move::Drill(c) => (Toolpath { moves: vec![Move::Drill(*c)] }).expanded().len(),
                _ => 1,
            };
            step_lines.extend(std::iter::repeat_n(here, steps));
            match *m {
                Move::Feed { feed, .. } | Move::Arc { feed, .. } if !(feed > 0.0) => {
                    return invalid(format!("operation `{}` has a feed that is not above 0", plain(&op.name)));
                }
                Move::Drill(c) if !(c.feed > 0.0) => {
                    return invalid(format!("operation `{}` has a drilling feed that is not above 0", plain(&op.name)));
                }
                Move::Rapid { to } => self.rapid(to),
                Move::Feed { to, feed } => self.feed(to, feed),
                Move::Arc { to, center, ccw, feed } => self.arc(to, center, ccw, feed)?,
                Move::Drill(c) => self.drill(&c, values)?,
                Move::Dwell { seconds } => self.dwell(seconds)?,
            }
        }
        self.end_cycle(values)
    }
}

/// Writes `program` for the controller `post` describes.
pub fn emit(program: &Program, post: &Post) -> Result<Emitted> {
    post.validate()?;
    program.validate()?;
    if program.operations.iter().any(|op| op.work_offset != 54) && !post.writes_work_offset() {
        return invalid(format!(
            "post `{}` writes no work offset, so the program would run in whatever offset the machine is in rather than the setup's",
            plain(&post.name)
        ));
    }
    let mut w = Writer {
        post,
        out: String::new(),
        count: 0,
        line: post.line_numbers.map(|n| n.start),
        x: None,
        y: None,
        z: None,
        pos: None,
        feed: None,
        in_cycle: false,
    };
    let name = plain(&program.name);
    let mut values = Values {
        program: if post.upper_case_comments { name.to_ascii_uppercase() } else { name },
        program_number: format!("{:0width$}", program.number, width = usize::from(post.program_number_digits)),
        units: post.units.code().into(),
        ..Values::default()
    };
    if let Some(first) = program.operations.first() {
        values.work_offset = format!("G{}", first.work_offset);
    }
    w.template(&post.header, &values)?;
    let mut step_lines = Vec::new();
    let (mut tool, mut rpm, mut offset): (Option<u32>, Option<String>, Option<u8>) = (None, None, None);
    let mut coolant = false;
    for op in &program.operations {
        let speed = number(op.spindle_rpm.round(), 0);
        values.tool = op.tool.id.to_string();
        values.diameter = w.coord(op.tool.diameter);
        values.rpm = speed.clone();
        values.clearance = w.coord(op.clearance);
        values.work_offset = format!("G{}", op.work_offset);
        w.comment(&format!("{}: T{} D{} {}", op.name, op.tool.id, number(op.tool.diameter, 3), op.tool.kind.label()));
        if tool != Some(op.tool.id) {
            if tool.is_some() {
                if coolant {
                    w.template(&post.coolant_off, &values)?;
                    coolant = false;
                }
                w.template(&post.spindle_off, &values)?;
            }
            if tool.is_some() || post.tool_change_first {
                w.template(&post.tool_change, &values)?;
            }
            // A tool change stops the spindle.
            rpm = None;
            tool = Some(op.tool.id);
        }
        if offset != Some(op.work_offset) {
            w.template(&post.work_offset_change, &values)?;
            offset = Some(op.work_offset);
        }
        if rpm.as_ref() != Some(&speed) {
            w.template(&post.spindle_on, &values)?;
            rpm = Some(speed);
        }
        w.reset();
        w.template(&post.operation_start, &values)?;
        if post.operation_start.iter().any(|l| l.contains("{clearance}")) {
            // The approach put the tool at the clearance height.
            w.z = Some(values.clearance.clone());
        }
        if op.coolant != coolant {
            w.template(if op.coolant { &post.coolant_on } else { &post.coolant_off }, &values)?;
            coolant = op.coolant;
        }
        w.moves(op, &values, &mut step_lines)?;
        w.template(&post.operation_end, &values)?;
    }
    if coolant {
        w.template(&post.coolant_off, &values)?;
    }
    w.template(&post.spindle_off, &values)?;
    w.template(&post.footer, &values)?;
    Ok(Emitted { text: w.out, step_lines })
}
