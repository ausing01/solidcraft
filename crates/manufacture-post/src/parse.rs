//! Reading G-code back into moves: the subset the posts here write, which is how the output is
//! checked against its toolpaths.

use cad_values::{Vec2, Vec3};
use manufacture_geom::{DrillCycle, Move};

use crate::error::{PostError, Result};
use crate::post::Post;

/// Most lines read.
const MAX_LINES: usize = 5_000_000;
/// Most moves read.
const MAX_MOVES: usize = manufacture_geom::path::MAX_MOVES;

/// The words of one line: `(letter, value)`.
fn words(line: &str, n: usize) -> Result<Vec<(char, f64)>> {
    let mut out = Vec::new();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => {}
            ';' | '%' => break,
            '(' => {
                for d in chars.by_ref() {
                    if d == ')' {
                        break;
                    }
                }
            }
            c if c.is_ascii_alphabetic() => {
                let mut text = String::new();
                while let Some(d) = chars.peek().copied().filter(|d| d.is_ascii_digit() || "+-.".contains(*d)) {
                    text.push(d);
                    chars.next();
                }
                let value: f64 = text.parse().map_err(|_| PostError::Parse(n, format!("`{c}{text}` is not a word with a number")))?;
                if !value.is_finite() || value.abs() > 1.0e9 {
                    return Err(PostError::Parse(n, format!("`{c}{text}` is not a usable number")));
                }
                out.push((c.to_ascii_uppercase(), value));
            }
            other => return Err(PostError::Parse(n, format!("unexpected `{other}`"))),
        }
    }
    Ok(out)
}

/// A canned drilling cycle in force.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Cycle {
    Drill,
    Dwell,
    Peck,
}

/// What the reader knows between lines.
struct State {
    units: f64,
    incremental: bool,
    mode: Option<u8>,
    cycle: Option<Cycle>,
    /// `G98`: cycles return to the height the tool had when the run began; `G99`: to R.
    return_initial: bool,
    initial_z: Option<f64>,
    feed: Option<f64>,
    x: Option<f64>,
    y: Option<f64>,
    z: Option<f64>,
    /// Modal words of cycles (mm, seconds).
    r: Option<f64>,
    bottom: Option<f64>,
    q: Option<f64>,
    dwell: f64,
}

impl State {
    fn pos(&self) -> Option<Vec3> {
        Some(Vec3::new(self.x?, self.y?, self.z?))
    }
}

/// Reads the motion of a program `post` wrote, in absolute coordinates: `G0`–`G3` with
/// `X Y Z I J F`, `G4`, `G20`/`G21`, and the canned drilling cycles `G81`–`G83` with
/// `G98`/`G99` and `G80`. Lines in machine coordinates (`G53`) or to the reference position
/// (`G28`) make the position unknown until the next move states it. Everything else (spindle,
/// tools, coolant, offsets) is skipped. The result is in millimetres and mm/min.
pub fn parse(text: &str, post: &Post) -> Result<Vec<Move>> {
    let dwell_ms = Post::in_milliseconds(&post.dwell);
    let cycle_ms = post.drilling.as_ref().is_some_and(|d| Post::in_milliseconds(&d.dwell));
    let mut s = State {
        units: 1.0,
        incremental: false,
        mode: None,
        cycle: None,
        return_initial: true,
        initial_z: None,
        feed: None,
        x: None,
        y: None,
        z: None,
        r: None,
        bottom: None,
        q: None,
        dwell: 0.0,
    };
    let mut moves = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let n = i + 1;
        if n > MAX_LINES {
            return Err(PostError::Parse(n, format!("a program read back has at most {MAX_LINES} lines")));
        }
        if moves.len() > MAX_MOVES {
            return Err(PostError::Parse(n, format!("a program read back has at most {MAX_MOVES} moves")));
        }
        let ws = words(line, n)?;
        let word = |letter: char| ws.iter().find(|(c, _)| *c == letter).map(|(_, v)| *v);
        let (mut dwell, mut machine, mut reference) = (false, false, false);
        for &(c, v) in &ws {
            if c != 'G' {
                continue;
            }
            match (v * 10.0).round() as i64 {
                0 => (s.mode, s.cycle) = (Some(0), None),
                10 => (s.mode, s.cycle) = (Some(1), None),
                20 => (s.mode, s.cycle) = (Some(2), None),
                30 => (s.mode, s.cycle) = (Some(3), None),
                40 => dwell = true,
                200 => s.units = 25.4,
                210 => s.units = 1.0,
                280 => reference = true,
                530 => machine = true,
                800 => s.cycle = None,
                810 => s.cycle = Some(Cycle::Drill),
                820 => s.cycle = Some(Cycle::Dwell),
                830 => s.cycle = Some(Cycle::Peck),
                900 => s.incremental = false,
                910 => s.incremental = true,
                980 => s.return_initial = true,
                990 => s.return_initial = false,
                _ => {}
            }
        }
        if dwell {
            let p = word('P').or(word('X')).unwrap_or(0.0).max(0.0);
            moves.push(Move::Dwell { seconds: if dwell_ms { p / 1000.0 } else { p } });
            continue;
        }
        if machine || reference {
            // The axes named go somewhere outside the work coordinates.
            for (letter, axis) in [('X', &mut s.x), ('Y', &mut s.y), ('Z', &mut s.z)] {
                if word(letter).is_some() {
                    *axis = None;
                }
            }
            continue;
        }
        let (tx, ty, tz, ti, tj) = (word('X'), word('Y'), word('Z'), word('I'), word('J'));
        let any = tx.is_some() || ty.is_some() || tz.is_some();
        if any && s.incremental {
            return Err(PostError::Parse(n, "not supported: moves in incremental coordinates (G91)".into()));
        }
        if let Some(f) = word('F') {
            s.feed = Some(f * s.units);
        }
        if let Some(cycle) = s.cycle {
            if let Some(r) = word('R') {
                s.r = Some(r * s.units);
            }
            if let Some(q) = word('Q') {
                s.q = Some(q * s.units);
            }
            if let Some(p) = word('P') {
                s.dwell = if cycle_ms { p / 1000.0 } else { p };
            }
            if let Some(z) = tz {
                s.bottom = Some(z * s.units);
            }
            if tx.is_none() && ty.is_none() && tz.is_none() {
                continue;
            }
            if s.initial_z.is_none() {
                s.initial_z = s.z;
            }
            s.x = tx.map(|v| v * s.units).or(s.x);
            s.y = ty.map(|v| v * s.units).or(s.y);
            let (Some(x), Some(y), Some(r), Some(bottom), Some(feed)) = (s.x, s.y, s.r, s.bottom, s.feed) else {
                return Err(PostError::Parse(n, "a drilling cycle without a position, R plane, depth or feed".into()));
            };
            moves.push(Move::Drill(DrillCycle {
                x,
                y,
                top: r,
                bottom,
                retract: r,
                peck: (cycle == Cycle::Peck).then_some(s.q).flatten(),
                dwell: if cycle == Cycle::Dwell { s.dwell } else { 0.0 },
                feed,
            }));
            s.z = Some(if s.return_initial { s.initial_z.unwrap_or(r).max(r) } else { r });
            continue;
        }
        s.initial_z = None;
        if !any && ti.is_none() && tj.is_none() {
            continue;
        }
        let Some(mode) = s.mode else { return Err(PostError::Parse(n, "coordinates before any G0, G1, G2 or G3".into())) };
        let from = s.pos();
        s.x = tx.map(|v| v * s.units).or(s.x);
        s.y = ty.map(|v| v * s.units).or(s.y);
        s.z = tz.map(|v| v * s.units).or(s.z);
        let Some(to) = s.pos() else { continue };
        match mode {
            0 => moves.push(Move::Rapid { to }),
            _ => {
                let Some(feed) = s.feed.filter(|f| *f > 0.0) else { return Err(PostError::Parse(n, "a cutting move without a feed rate".into())) };
                if mode == 1 {
                    moves.push(Move::Feed { to, feed });
                } else {
                    let Some(from) = from else { return Err(PostError::Parse(n, "an arc before the position is known".into())) };
                    if ti.is_none() && tj.is_none() {
                        return Err(PostError::Parse(n, "not supported: arcs without I and J".into()));
                    }
                    let offset = Vec2::new(ti.unwrap_or(0.0) * s.units, tj.unwrap_or(0.0) * s.units);
                    moves.push(Move::Arc { to, center: Vec2::new(from.x, from.y) + offset, ccw: mode == 3, feed });
                }
            }
        }
    }
    Ok(moves)
}
