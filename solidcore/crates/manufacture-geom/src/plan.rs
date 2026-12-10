//! 2.5D toolpath planning: face, contour, pocket and drill. Every cut is a path at constant Z
//! (or a ramp or helix down to one), passes step down, and walls come out as true lines and
//! arcs from the [`Shape`] offsetter.
//!
//! Conventions: Z is the tool axis, up is positive. The spindle turns clockwise seen from above
//! (`M3`), so **climb milling keeps the wall on the right of the tool's travel**: clockwise
//! around the outside of a part, counter-clockwise inside a pocket or an opening.
//! Conventional milling is the other way round. Rapids between features go up to the clearance
//! height first, so no rapid crosses the part, and every path is checked by [`verify`] before
//! it is returned.

use std::f64::consts::{PI, TAU};

use cad_geom::det;
use cad_geom::prelude::*;
use cad_values::{Region2, Vec2, Vec3};
use serde::{Deserialize, Serialize};

use crate::check::{Heights, verify};
use crate::error::{GeomError, Result, finite, invalid};
use crate::frame::Stock;
use crate::offset::Shape;
use crate::path::{DrillCycle, MAX_MOVES, Move, Toolpath};
use crate::piece::{Piece, loop_length, reversed, start_at, turn};
use crate::tool::{Tool, ToolKind};

/// Default chord tolerance for curved outlines (mm).
pub const DEFAULT_TOLERANCE: f64 = 0.005;
/// Most depth passes one operation may have.
pub const MAX_LEVELS: usize = 2000;
/// Most offset rings of one pocket.
pub const MAX_RINGS: usize = 2000;
/// Most times a ramp goes round its loop; a loop too short for that is plunged into instead.
const MAX_RAMP_LAPS: f64 = 2000.0;
/// Most turns one helical entry may take.
const MAX_HELIX_TURNS: f64 = 400.0;
/// Points a helix circle is checked at.
const HELIX_SAMPLES: u32 = 36;

/// Which side of the outline the tool stays on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    /// Outside the outer outline and inside its holes: the finished part is the profile.
    #[default]
    Outside,
    /// Inside the outer outline and outside its holes: the profile is an opening.
    Inside,
    /// The tool centre follows the outline itself; the profile counts as the part, so climb
    /// runs clockwise around its outer outline.
    On,
}

/// How the cutter meets the material, with a clockwise (`M3`) spindle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    /// Wall on the right of the travel: clockwise around a part, counter-clockwise in a pocket.
    #[default]
    Climb,
    /// Wall on the left of the travel.
    Conventional,
}

/// How the cutter first goes down into the material at each depth.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryMode {
    /// Straight down at the plunge feed.
    Plunge,
    /// Slanting down along the outline at the ramp angle.
    Ramp,
    /// Spiralling down in a circle beside the outline at the helix angle.
    Helical,
}

impl EntryMode {
    /// The mode in words, for messages.
    pub fn label(self) -> &'static str {
        match self {
            EntryMode::Plunge => "plunge",
            EntryMode::Ramp => "ramp",
            EntryMode::Helical => "helical",
        }
    }
}

/// The way a contour or pocket enters each depth, with its numbers.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// Plunge, ramp or helix.
    pub mode: EntryMode,
    /// Ramp angle (degrees, 0 to 45).
    pub ramp_angle: f64,
    /// Helix angle (degrees, above 0 and at most 45).
    pub helix_angle: f64,
    /// Diameter of the circle the tool centre follows going down (mm); 0 is 90% of the tool
    /// diameter.
    pub helix_diameter: f64,
}

impl Entry {
    /// Straight down.
    pub const PLUNGE: Entry = Entry {
        mode: EntryMode::Plunge,
        ramp_angle: 0.0,
        helix_angle: 3.0,
        helix_diameter: 0.0,
    };

    /// The numbers are in range.
    pub fn validate(&self) -> Result<()> {
        finite(self.ramp_angle, "the ramp angle")?;
        if !(0.0..=45.0).contains(&self.ramp_angle) {
            return invalid("the ramp angle is between 0 and 45 degrees");
        }
        finite(self.helix_angle, "the helix angle")?;
        if !(self.helix_angle > 0.0 && self.helix_angle <= 45.0) {
            return invalid("the helix angle is above 0 and at most 45 degrees");
        }
        finite(self.helix_diameter, "the helix diameter")?;
        if !(0.0..=1000.0).contains(&self.helix_diameter) {
            return invalid("the helix diameter is between 0 (automatic) and 1000 mm");
        }
        if self.mode == EntryMode::Ramp && self.ramp_angle <= 0.0 {
            return invalid("a ramped entry needs a ramp angle above 0");
        }
        Ok(())
    }
}

/// Feed rates (mm/min).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Feeds {
    /// Cutting feed.
    pub cut: f64,
    /// Straight plunges.
    pub plunge: f64,
    /// Ramped and helical entries.
    pub entry: f64,
}

impl Feeds {
    /// Every feed is above 0 and at most 1,000,000 mm/min.
    pub fn validate(&self) -> Result<()> {
        if [self.cut, self.plunge, self.entry]
            .iter()
            .all(|f| *f > 0.0 && *f <= 1.0e6)
        {
            Ok(())
        } else {
            invalid("the feed rates must be above 0 and at most 1,000,000 mm/min")
        }
    }
}

/// What every operation needs to cut.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cut {
    /// Clearance, retract, top and bottom.
    pub heights: Heights,
    /// Cutting, plunge and entry feeds.
    pub feeds: Feeds,
    /// Most material taken per depth pass (mm).
    pub stepdown: f64,
}

impl Cut {
    fn validate(&self) -> Result<()> {
        self.heights.validate()?;
        self.feeds.validate()?;
        finite(self.stepdown, "the stepdown")?;
        if !(self.stepdown > 0.0) {
            return invalid("the stepdown must be above 0");
        }
        Ok(())
    }
}

/// A contour's choices.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ContourParams {
    /// Which side of the outline the tool runs on.
    pub side: Side,
    /// Climb or conventional.
    pub direction: Direction,
    /// Material left on the walls (mm).
    pub allowance: f64,
    /// How each depth is entered.
    pub entry: Entry,
}

/// A pocket's choices.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PocketParams {
    /// Climb or conventional.
    pub direction: Direction,
    /// Distance between passes (mm), above 0 and at most the tool diameter.
    pub stepover: f64,
    /// Material left on the walls (mm).
    pub allowance: f64,
    /// A last full-depth pass along the walls (needs an allowance).
    pub finish: bool,
    /// How each depth is entered.
    pub entry: Entry,
}

/// A facing pass's choices.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct FaceParams {
    /// The stock whose top is skimmed.
    pub stock: Stock,
    /// Overhang beyond the stock edges (mm).
    pub margin: f64,
    /// Distance between passes (mm), above 0 and at most the tool diameter.
    pub stepover: f64,
}

/// A drilling operation's choices.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct DrillParams {
    /// Peck depth; none drills each hole in one go.
    pub peck: Option<f64>,
    /// Dwell at the bottom (seconds).
    pub dwell: f64,
}

/// A hole to drill: where, and its diameter when it is known (a circle in a sketch).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Site {
    /// Centre, work XY.
    pub at: Vec2,
    /// Diameter of the drawn hole, when known.
    pub diameter: Option<f64>,
}

/// A planned operation.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    /// The moves.
    pub toolpath: Toolpath,
    /// Things the user should know (a tool too big for a feature, a hole that needs milling…).
    pub warnings: Vec<String>,
}

/// The depth of each pass, from the first below `top` down to `bottom` (equal steps no deeper
/// than `stepdown`).
pub fn levels(top: f64, bottom: f64, stepdown: f64) -> Result<Vec<f64>> {
    let depth = top - bottom;
    if !(depth > 0.0 && stepdown > 0.0 && depth.is_finite() && stepdown.is_finite()) {
        return invalid("the depths are not usable");
    }
    let n = (depth / stepdown - 1e-9).ceil().max(1.0);
    if n > MAX_LEVELS as f64 {
        return Err(GeomError::Limit(format!(
            "{n} depth passes (at most {MAX_LEVELS}); raise the stepdown"
        )));
    }
    let n = n as usize;
    Ok((1..=n)
        .map(|k| {
            if k == n {
                bottom
            } else {
                top - depth * k as f64 / n as f64
            }
        })
        .collect())
}

/// The drilling sites of regions: every region whose outer outline is a circle.
pub fn circle_sites(regions: &[Region2]) -> Vec<Site> {
    regions
        .iter()
        .filter_map(|r| crate::frame::circle_of(&r.outer))
        .map(|(c, rad)| Site {
            at: c,
            diameter: Some(rad * 2.0),
        })
        .collect()
}

/// Collects moves, keeping the tool's position.
struct Builder {
    moves: Vec<Move>,
    pos: Option<Vec3>,
    h: Heights,
    feeds: Feeds,
}

impl Builder {
    fn new(cut: &Cut) -> Builder {
        Builder {
            moves: Vec::new(),
            pos: None,
            h: cut.heights,
            feeds: cut.feeds,
        }
    }

    fn push(&mut self, m: Move) -> Result<()> {
        if self.moves.len() >= MAX_MOVES {
            return Err(GeomError::Limit(format!(
                "the operation needs more than {MAX_MOVES} moves; raise the tolerance or the stepover"
            )));
        }
        if let Some(to) = m.target() {
            self.pos = Some(to);
        }
        self.moves.push(m);
        Ok(())
    }

    fn xy(&self) -> Option<Vec2> {
        self.pos.map(|p| Vec2::new(p.x, p.y))
    }

    fn at(&self, p: Vec2) -> bool {
        self.xy().is_some_and(|q| q.dist(p) <= 1e-9)
    }

    /// Up to the clearance height (if below it), then across to `p`.
    fn travel_to(&mut self, p: Vec2) -> Result<()> {
        if let Some(q) = self.pos {
            if self.at(p) && q.z >= self.h.clearance - 1e-9 {
                return Ok(());
            }
            if q.z < self.h.clearance - 1e-9 {
                self.push(Move::Rapid {
                    to: Vec3::new(q.x, q.y, self.h.clearance),
                })?;
            }
        }
        self.push(Move::Rapid {
            to: p.extend(self.h.clearance),
        })
    }

    /// Straight down to `z`: rapid to the retract height, then at the plunge feed.
    fn plunge_to(&mut self, z: f64) -> Result<()> {
        let Some(q) = self.pos else {
            return Err(GeomError::Unsafe(
                "a plunge before the first positioning move".into(),
            ));
        };
        if q.z > self.h.retract {
            self.push(Move::Rapid {
                to: Vec3::new(q.x, q.y, self.h.retract),
            })?;
        }
        if self.pos.is_some_and(|p| z < p.z - 1e-12) {
            self.push(Move::Feed {
                to: Vec3::new(q.x, q.y, z),
                feed: self.feeds.plunge,
            })?;
        }
        Ok(())
    }

    fn cut_to(&mut self, p: Vec2, z: f64) -> Result<()> {
        if self.at(p) && self.pos.is_some_and(|q| (q.z - z).abs() <= 1e-9) {
            return Ok(());
        }
        self.push(Move::Feed {
            to: p.extend(z),
            feed: self.feeds.cut,
        })
    }

    /// Cuts along `piece` from wherever the tool is (within the offsetting's joining tolerance
    /// of the piece's start), going evenly from depth `z0` to `z1` at `feed`.
    fn piece_at(&mut self, piece: &Piece, z0: f64, z1: f64, feed: f64) -> Result<()> {
        match *piece {
            Piece::Line { b, .. } => {
                if self.at(b) && self.pos.is_some_and(|q| (q.z - z1).abs() <= 1e-9) {
                    return Ok(());
                }
                self.push(Move::Feed {
                    to: b.extend(z1),
                    feed,
                })
            }
            Piece::Arc { c, sweep, .. } => {
                // Halves, so that no arc move comes near a full turn.
                let parts = if sweep.abs() > PI { 2 } else { 1 };
                for k in 1..=parts {
                    let t = f64::from(k) / f64::from(parts);
                    let to = piece.point_at(t).extend(z0 + (z1 - z0) * t);
                    self.push(Move::Arc {
                        to,
                        center: c,
                        ccw: sweep > 0.0,
                        feed,
                    })?;
                }
                Ok(())
            }
        }
    }

    fn cut_piece(&mut self, piece: &Piece, z: f64) -> Result<()> {
        self.piece_at(piece, z, z, self.feeds.cut)
    }

    fn cut_loop(&mut self, lp: &[Piece], z: f64) -> Result<()> {
        lp.iter().try_for_each(|piece| self.cut_piece(piece, z))
    }

    /// Goes down to `z` along `lp`, no steeper than `angle` degrees, round as often as that
    /// takes; the tool ends where the loop starts. Straight down when there is no angle or the
    /// loop is too short to ramp along.
    fn ramp_loop(&mut self, lp: &[Piece], z: f64, angle: f64) -> Result<()> {
        let Some(from) = self.pos.map(|p| p.z) else {
            return Err(GeomError::Unsafe(
                "a ramp before the first positioning move".into(),
            ));
        };
        let drop = from - z;
        if !(drop > 1e-9) {
            return Ok(());
        }
        let slope = det::tan(angle.to_radians());
        let length = loop_length(lp);
        let laps = (drop / slope / length - 1e-9).ceil().max(1.0);
        if !(slope > 0.0) || !(length > 1e-3) || !(laps <= MAX_RAMP_LAPS) {
            return self.plunge_to(z);
        }
        let total = laps * length;
        let mut done = 0.0;
        for _ in 0..laps as usize {
            for piece in lp {
                let z0 = from - drop * done / total;
                done += piece.length();
                self.piece_at(
                    piece,
                    z0,
                    from - drop * (done / total).min(1.0),
                    self.feeds.entry,
                )?;
            }
        }
        // Exactly at depth, whatever the rounding of the last step.
        match self.xy() {
            Some(p) => self.cut_to(p, z),
            None => Ok(()),
        }
    }

    /// Spirals from the tool's position (on the circle) down to `z`, then one flat circle at
    /// depth to true the floor; ends where it started.
    fn helix_down(&mut self, h: &Helix, z: f64, angle: f64) -> Result<()> {
        let Some(p) = self.pos else {
            return Err(GeomError::Unsafe(
                "a helix before the first positioning move".into(),
            ));
        };
        let drop = p.z - z;
        let start = Vec2::new(p.x, p.y);
        let pitch = TAU * h.radius * det::tan(angle.to_radians());
        let turns = (drop / pitch).ceil().clamp(1.0, MAX_HELIX_TURNS) as usize;
        let opposite = h.centre * 2.0 - start;
        let halves = 2 * turns;
        for k in 1..=halves {
            let to = if k % 2 == 1 { opposite } else { start };
            let zk = p.z - drop * k as f64 / halves as f64;
            self.push(Move::Arc {
                to: to.extend(zk),
                center: h.centre,
                ccw: h.ccw,
                feed: self.feeds.entry,
            })?;
        }
        for to in [opposite, start] {
            self.push(Move::Arc {
                to: to.extend(z),
                center: h.centre,
                ccw: h.ccw,
                feed: self.feeds.cut,
            })?;
        }
        Ok(())
    }

    fn retract(&mut self) -> Result<()> {
        match self.pos {
            Some(q) if q.z < self.h.clearance => self.push(Move::Rapid {
                to: Vec3::new(q.x, q.y, self.h.clearance),
            }),
            _ => Ok(()),
        }
    }

    fn finish(mut self) -> Result<Toolpath> {
        self.retract()?;
        let path = Toolpath { moves: self.moves };
        verify(&path, &self.h)?;
        Ok(path)
    }
}

/// A circle the tool centre spirals down along.
#[derive(Clone, Copy, Debug)]
struct Helix {
    centre: Vec2,
    radius: f64,
    ccw: bool,
}

/// How an operation enters each depth, and where the tool centre may stand.
struct Dive<'a> {
    entry: Entry,
    tool_radius: f64,
    /// Whether the tool centre may stand at a point (a helix has to stay inside that); none
    /// when the tool centre follows the outline itself.
    room: Option<&'a dyn Fn(Vec2) -> bool>,
    /// How many helical entries did not fit and ramped instead.
    fallbacks: usize,
}

impl Dive<'_> {
    /// The slope of a ramped entry (degrees); 0 plunges.
    fn ramp_angle(&self) -> f64 {
        match self.entry.mode {
            EntryMode::Plunge => 0.0,
            EntryMode::Ramp => self.entry.ramp_angle,
            // A helix that does not fit ramps along the outline at the helix's own slope.
            EntryMode::Helical => self.entry.helix_angle,
        }
    }

    /// The helix that starts at the loop's first point, tangent to it, on the side with room;
    /// none when a helix is not asked for or does not fit.
    fn helix_for(&self, lp: &[Piece], drop: f64) -> Option<Helix> {
        if self.entry.mode != EntryMode::Helical || drop <= 1e-9 {
            return None;
        }
        let room = self.room?;
        let first = lp.first()?;
        let (s, t) = (first.start(), first.tangent_at(0.0));
        if t.len2() < 0.5 {
            return None;
        }
        let wanted = if self.entry.helix_diameter > 0.0 {
            self.entry.helix_diameter * 0.5
        } else {
            self.tool_radius * 0.9
        };
        let slope = det::tan(self.entry.helix_angle.to_radians());
        for shrink in [1.0, 0.8, 0.6, 0.45, 0.3] {
            let radius = wanted * shrink;
            if !(radius > 1e-3 && slope > 0.0) || drop / (TAU * radius * slope) > MAX_HELIX_TURNS {
                continue;
            }
            // Turning the way the loop goes on from its first point: centre on the left turns
            // counter-clockwise, on the right clockwise.
            for (side, ccw) in [(1.0, true), (-1.0, false)] {
                let centre = s + t.perp() * (side * radius);
                let fits = (0..HELIX_SAMPLES).all(|k| {
                    room(
                        centre
                            + Vec2::from_angle(TAU * f64::from(k) / f64::from(HELIX_SAMPLES))
                                * radius,
                    )
                });
                if fits {
                    return Some(Helix {
                        centre,
                        radius,
                        ccw,
                    });
                }
            }
        }
        None
    }

    /// The loop turned to start where a helix fits, nearest `here` first (a corner never has
    /// room: a circle touching one wall there cuts into the next). None when a helix is not
    /// asked for, or fits nowhere on the loop.
    fn helical_start(&self, lp: &[Piece], here: Vec2, drop: f64) -> Option<Vec<Piece>> {
        if self.entry.mode != EntryMode::Helical || self.room.is_none() || drop <= 1e-9 {
            return None;
        }
        let stride = (lp.len() / 24).max(1);
        let mut candidates: Vec<(f64, Vec2)> = Vec::new();
        for piece in lp.iter().step_by(stride) {
            for p in [piece.start(), piece.point_at(0.5)] {
                candidates.push((p.dist(here), p));
            }
        }
        candidates.sort_by(|a, b| a.0.total_cmp(&b.0));
        candidates
            .into_iter()
            .map(|(_, p)| start_at(lp, p, 1e-9))
            .find(|l| self.helix_for(l, drop).is_some())
    }

    /// From where the tool stands above the loop's start (at the level already cut) down to `z`:
    /// a helix beside the loop, a ramp along it, or a plunge. The tool ends at the loop's start.
    fn enter(&mut self, b: &mut Builder, lp: &[Piece], z: f64) -> Result<()> {
        let from = b.pos.map_or(z, |p| p.z);
        let drop = from - z;
        if self.entry.mode == EntryMode::Helical && drop > 1e-9 {
            if let Some(h) = self.helix_for(lp, drop) {
                return b.helix_down(&h, z, self.entry.helix_angle);
            }
            self.fallbacks += 1;
        }
        b.ramp_loop(lp, z, self.ramp_angle())
    }
}

fn check_allowance(v: f64, tool: &Tool) -> Result<()> {
    finite(v, "the allowance")?;
    if v < 0.0 || v > tool.diameter {
        return invalid("the allowance is between 0 and the tool diameter");
    }
    Ok(())
}

fn check_tolerance(tol: f64) -> Result<()> {
    if !(tol.is_finite() && (1e-4..=1.0).contains(&tol)) {
        return invalid("the tolerance is between 0.0001 and 1 mm");
    }
    Ok(())
}

/// A milling operation needs a tool that cuts with its side: a drill only cuts at its point.
fn mills(tool: &Tool, warnings: &mut Vec<String>) -> Result<()> {
    tool.validate()?;
    if tool.kind.is_drill() {
        return invalid("a drill cannot mill: pick an end mill for this operation");
    }
    if matches!(tool.kind, ToolKind::BallEndMill | ToolKind::BullNoseEndMill) {
        warnings.push(format!(
            "a {} is planned as if its whole diameter cut at every depth; walls will not be square",
            tool.kind.label()
        ));
    }
    Ok(())
}

fn helix_warning(fallbacks: usize, warnings: &mut Vec<String>) {
    if fallbacks > 0 {
        warnings.push(format!(
            "a helical entry did not fit in {fallbacks} place(s) (the outline is too narrow for the helix); a ramp was used there instead"
        ));
    }
}

/// Follows the outlines of `regions` on the chosen side, one loop after the other (inner loops
/// first, so the part stays held for as long as possible), each down through every depth pass
/// before the next. `tol` bounds the chord error of spline outlines.
pub fn contour(
    regions: &[Region2],
    tool: &Tool,
    p: &ContourParams,
    cut: &Cut,
    tol: f64,
) -> Result<Plan> {
    let mut warnings = Vec::new();
    mills(tool, &mut warnings)?;
    cut.validate()?;
    check_tolerance(tol)?;
    check_allowance(p.allowance, tool)?;
    p.entry.validate()?;
    let shape = Shape::from_regions(regions, tol)?;
    let away = tool.radius() + p.allowance;
    let mut loops = match p.side {
        Side::Outside => shape.offset(-away)?,
        Side::Inside => shape.offset(away)?,
        Side::On => shape.loops().to_vec(),
    };
    if loops.is_empty() {
        return invalid("no contour toolpath: the tool does not fit the outline");
    }
    // Loops come with the regions on their left. Inside an opening that puts the wall on the
    // right of the travel (climb); around a part, or on its outline, on the left (conventional).
    let natural_is_climb = p.side == Side::Inside;
    let climb = p.direction == Direction::Climb;
    loops.sort_by(|a, b| loop_length(a).total_cmp(&loop_length(b)));
    let outside = |q: Vec2| shape.clear_outside(q, away);
    let inside = |q: Vec2| shape.clear(q, away);
    let room: Option<&dyn Fn(Vec2) -> bool> = match p.side {
        Side::Outside => Some(&outside),
        Side::Inside => Some(&inside),
        Side::On => None,
    };
    let mut dive = Dive {
        entry: p.entry,
        tool_radius: tool.radius(),
        room,
        fallbacks: 0,
    };
    let lv = levels(cut.heights.top, cut.heights.bottom, cut.stepdown)?;
    let mut b = Builder::new(cut);
    for lp in &loops {
        let lp = if climb == natural_is_climb {
            lp.clone()
        } else {
            reversed(lp)
        };
        let here = b.xy().unwrap_or(Vec2::ZERO);
        let mut lp = start_at(&lp, here, 1e-9);
        if let Some(&first) = lv.first() {
            lp = dive
                .helical_start(&lp, here, cut.heights.top - first)
                .unwrap_or(lp);
        }
        let Some(start) = lp.first().map(Piece::start) else {
            continue;
        };
        b.travel_to(start)?;
        b.plunge_to(cut.heights.top)?;
        for &z in &lv {
            dive.enter(&mut b, &lp, z)?;
            b.cut_loop(&lp, z)?;
            b.cut_to(start, z)?;
        }
        b.retract()?;
    }
    helix_warning(dive.fallbacks, &mut warnings);
    Ok(Plan {
        toolpath: b.finish()?,
        warnings,
    })
}

/// Clears `regions` (holes are islands) with rings parallel to the walls, from the inside out,
/// level by level; a finish pass along the walls at full depth takes off the allowance.
pub fn pocket(
    regions: &[Region2],
    tool: &Tool,
    p: &PocketParams,
    cut: &Cut,
    tol: f64,
) -> Result<Plan> {
    let mut warnings = Vec::new();
    mills(tool, &mut warnings)?;
    cut.validate()?;
    check_tolerance(tol)?;
    check_allowance(p.allowance, tool)?;
    p.entry.validate()?;
    let r = tool.radius();
    finite(p.stepover, "the stepover")?;
    if !(p.stepover > 0.0) || !(p.stepover <= tool.diameter + 1e-9) {
        return invalid("the stepover must be above 0 and at most the tool diameter");
    }
    let shape = Shape::from_regions(regions, tol)?;
    let wall = r + p.allowance;
    let mut rings: Vec<Vec<Vec<Piece>>> = Vec::new();
    loop {
        let ring = shape.offset(wall + p.stepover * rings.len() as f64)?;
        if ring.is_empty() {
            break;
        }
        rings.push(ring);
        if rings.len() > MAX_RINGS {
            return Err(GeomError::Limit(format!(
                "the pocket needs more than {MAX_RINGS} passes; use a larger stepover"
            )));
        }
    }
    if rings.is_empty() {
        return invalid("no pocket toolpath: the tool does not fit the pocket");
    }
    // Rings more than a radius apart leave material wherever the next ring in does not run
    // within a radius: the middle of a part of the pocket it no longer fits in, a passage that
    // narrows. A ring a radius further in clears it; it is cut where some stretch of it is out
    // of the next ring's reach (corners between rings are cleared by the spurs below).
    if p.stepover > r + 1e-9 {
        let mut passes = Vec::new();
        for (k, ring) in rings.iter().enumerate() {
            passes.push(ring.clone());
            let next: Vec<&Piece> = rings.get(k + 1).into_iter().flatten().flatten().collect();
            let reached = |q: Vec2| next.iter().any(|piece| piece.dist(q) <= r + 1e-6);
            let extra: Vec<Vec<Piece>> = shape
                .offset(wall + p.stepover * k as f64 + r)?
                .into_iter()
                .filter(|lp| {
                    lp.iter().any(|piece| {
                        [0.25, 0.5, 0.75]
                            .iter()
                            .any(|t| !reached(piece.point_at(*t)))
                    })
                })
                .collect();
            if !extra.is_empty() {
                passes.push(extra);
            }
        }
        rings = passes;
    }
    if p.finish && p.allowance <= 0.0 {
        warnings.push(
            "a finish pass needs an allowance on the walls; none is left, so none is cut".into(),
        );
    }
    let climb = p.direction == Direction::Climb;
    let room = |q: Vec2| shape.clear(q, wall);
    let mut dive = Dive {
        entry: p.entry,
        tool_radius: r,
        room: Some(&room),
        fallbacks: 0,
    };
    let mut b = Builder::new(cut);
    // The depth already cut wherever this level's rings run.
    let mut cleared = cut.heights.top;
    for z in levels(cut.heights.top, cut.heights.bottom, cut.stepdown)? {
        // Where the tool is down in this level's cut.
        let mut down: Option<Vec2> = None;
        for lp in rings.iter().rev().flatten() {
            // Offset loops keep the pocket on their left, so the wall is on the right: climb.
            let lp = if climb { lp.clone() } else { reversed(lp) };
            let here = down.or_else(|| b.xy()).unwrap_or(Vec2::ZERO);
            let mut lp = start_at(&lp, here, 1e-9);
            let linked = down
                .zip(lp.first().map(Piece::start))
                .is_some_and(|(from, to)| link_is_clear(&shape, from, to, wall, r));
            if linked {
                if let Some(start) = lp.first().map(Piece::start) {
                    b.cut_to(start, z)?;
                }
            } else {
                lp = dive.helical_start(&lp, here, cleared - z).unwrap_or(lp);
                let Some(start) = lp.first().map(Piece::start) else {
                    continue;
                };
                b.travel_to(start)?;
                b.plunge_to(cleared)?;
                dive.enter(&mut b, &lp, z)?;
            }
            let Some(start) = lp.first().map(Piece::start) else {
                continue;
            };
            // Rings far apart do not reach into a sharp corner between them: there the tool
            // steps towards the next ring's corner and back.
            let inward = if climb { 1.0 } else { -1.0 };
            for (piece, next) in lp.iter().zip(lp.iter().cycle().skip(1)) {
                b.cut_piece(piece, z)?;
                if let Some(to) = corner_spur(piece, next, inward, p.stepover, r)
                    .filter(|to| link_is_clear(&shape, piece.end(), *to, wall, r))
                {
                    b.cut_to(to, z)?;
                    b.cut_to(piece.end(), z)?;
                }
            }
            b.cut_to(start, z)?;
            down = Some(start);
        }
        cleared = z;
        b.retract()?;
    }
    if p.finish && p.allowance > 0.0 {
        // The walls at a tool radius, closer than the passes before: down at their start
        // (through the allowance only) and once round at full depth.
        for lp in shape.offset(r)? {
            let lp = if climb { lp } else { reversed(&lp) };
            let here = b.xy().unwrap_or(Vec2::ZERO);
            let lp = start_at(&lp, here, 1e-9);
            let Some(start) = lp.first().map(Piece::start) else {
                continue;
            };
            b.travel_to(start)?;
            b.plunge_to(cut.heights.bottom)?;
            b.cut_loop(&lp, cut.heights.bottom)?;
            b.cut_to(start, cut.heights.bottom)?;
            b.retract()?;
        }
    }
    helix_warning(dive.fallbacks, &mut warnings);
    Ok(Plan {
        toolpath: b.finish()?,
        warnings,
    })
}

/// Where to step to from the corner between `piece` and `next` so that the corner between
/// this ring and the next one in (`gap` away) is cleared: along the corner's bisector, to within
/// a radius of the next ring's corner. `inward`: 1 with the pocket on the loop's left, −1 on
/// its right. `None` where the rings' own passes already clear the corner.
fn corner_spur(piece: &Piece, next: &Piece, inward: f64, gap: f64, r: f64) -> Option<Vec2> {
    let (t_in, t_out) = (piece.tangent_at(1.0), next.tangent_at(0.0));
    let bend = turn(t_in, t_out);
    // Half the corner's inside angle has this sine.
    let sharp = det::cos(bend.abs() * 0.5);
    if bend * inward <= 1e-6 || sharp < 0.05 || gap <= r * (1.0 + sharp) + 1e-9 {
        return None;
    }
    let dir = (t_out - t_in).normalized()?;
    Some(piece.end() + dir * (gap / sharp - r))
}

/// Whether the tool can feed straight from `a` to `b` without touching a wall.
fn link_is_clear(shape: &Shape, a: Vec2, b: Vec2, wall: f64, r: f64) -> bool {
    let n = (a.dist(b) / (r * 0.25).max(1e-3)).ceil().clamp(1.0, 2000.0) as usize;
    (0..=n).all(|i| shape.clear(a.lerp(b, i as f64 / n as f64), wall))
}

/// Skims the stock's top in parallel passes along X, beyond the stock on both ends.
pub fn face(tool: &Tool, p: &FaceParams, cut: &Cut) -> Result<Plan> {
    let mut warnings = Vec::new();
    mills(tool, &mut warnings)?;
    cut.validate()?;
    p.stock.validate()?;
    finite(p.margin, "the margin")?;
    if !(0.0..=1000.0).contains(&p.margin) {
        return invalid("the margin is between 0 and 1000 mm");
    }
    finite(p.stepover, "the stepover")?;
    if !(p.stepover > 0.0) || !(p.stepover <= tool.diameter + 1e-9) {
        return invalid("the stepover must be above 0 and at most the tool diameter");
    }
    let s = p.stock;
    let r = tool.radius();
    let (x0, x1) = (s.min[0] - p.margin, s.max[0] + p.margin);
    let (y0, y1) = (s.min[1] - p.margin, s.max[1] + p.margin);
    let (xa, xb) = (x0 - r - 1.0, x1 + r + 1.0);
    let (first, last) = (y0 + r * 0.5, y1 - r * 0.5);
    let ys: Vec<f64> = if last <= first {
        vec![(y0 + y1) * 0.5]
    } else {
        let n = ((last - first) / p.stepover - 1e-9).ceil().max(1.0);
        if n > 100_000.0 {
            return Err(GeomError::Limit(
                "too many facing passes; raise the stepover".into(),
            ));
        }
        let n = n as usize;
        (0..=n)
            .map(|k| first + (last - first) * k as f64 / n as f64)
            .collect()
    };
    let mut b = Builder::new(cut);
    for z in levels(cut.heights.top, cut.heights.bottom, cut.stepdown)? {
        let mut forward = true;
        for (k, y) in ys.iter().enumerate() {
            let (from, to) = if forward { (xa, xb) } else { (xb, xa) };
            if k == 0 {
                b.travel_to(Vec2::new(from, *y))?;
                // Outside the stock there is nothing to hit: down at the plunge feed.
                b.plunge_to(z)?;
            } else {
                b.cut_to(Vec2::new(from, *y), z)?;
            }
            b.cut_to(Vec2::new(to, *y), z)?;
            forward = !forward;
        }
        b.retract()?;
    }
    Ok(Plan {
        toolpath: b.finish()?,
        warnings,
    })
}

/// Drills `sites`, nearest next hole first from the work origin.
pub fn drill(sites: &[Site], tool: &Tool, p: &DrillParams, cut: &Cut) -> Result<Plan> {
    tool.validate()?;
    if !tool.kind.is_drill() {
        return invalid("a drill operation needs a drill, spot drill or reamer");
    }
    cut.validate()?;
    if let Some(peck) = p.peck {
        finite(peck, "the peck depth")?;
        if !(peck > 0.0) {
            return invalid("the peck depth must be above 0");
        }
    }
    finite(p.dwell, "the dwell")?;
    if !(0.0..=60.0).contains(&p.dwell) {
        return invalid("the dwell is between 0 and 60 seconds");
    }
    let mut left: Vec<Site> = sites.iter().copied().filter(|s| s.at.is_finite()).collect();
    if left.is_empty() {
        return invalid(
            "the drill operation has no holes: the sketch needs circles, or give points",
        );
    }
    let mut warnings = Vec::new();
    for s in &left {
        if let Some(dia) = s.diameter {
            if dia > tool.diameter * 1.05 {
                warnings.push(format!("a {dia:.3} mm hole is larger than the {} mm drill: it needs milling (a pocket or a contour)", tool.diameter));
            } else if dia < tool.diameter * 0.95 {
                warnings.push(format!(
                    "a {dia:.3} mm hole is smaller than the {} mm drill",
                    tool.diameter
                ));
            }
        }
    }
    warnings.dedup();
    let h = cut.heights;
    let mut b = Builder::new(cut);
    let mut at = Vec2::ZERO;
    while !left.is_empty() {
        let i = left
            .iter()
            .enumerate()
            .min_by(|a, c| a.1.at.dist(at).total_cmp(&c.1.at.dist(at)))
            .map_or(0, |(i, _)| i);
        let s = left.swap_remove(i);
        if b.pos.is_none() {
            b.travel_to(s.at)?;
        }
        b.push(Move::Drill(DrillCycle {
            x: s.at.x,
            y: s.at.y,
            top: h.top,
            bottom: h.bottom,
            retract: h.retract,
            peck: p.peck,
            dwell: p.dwell,
            feed: b.feeds.cut,
        }))?;
        at = s.at;
    }
    Ok(Plan {
        toolpath: b.finish()?,
        warnings,
    })
}
