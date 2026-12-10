//! The toolpath IR: the machine-independent description of where the tool tip goes, in a
//! setup's work coordinates (millimetres, Z up along the tool axis, feeds in mm/min).
//!
//! Strategies only write it, posts only read it, and the simulation runs it. A move list is
//! versioned by [`IR_VERSION`]; a change that breaks old IR raises it.

use std::f64::consts::{FRAC_PI_4, TAU};

use cad_geom::prelude::*;
use cad_values::{Vec2, Vec3};
use serde::{Deserialize, Serialize};

use crate::piece::{arc_steps, wrap};

/// The version of the move format below.
pub const IR_VERSION: u32 = 1;
/// Most moves in one toolpath.
pub const MAX_MOVES: usize = 4_000_000;

/// A drilling cycle at one position. Posts either emit a canned cycle or spell it out.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct DrillCycle {
    /// Hole position, work X.
    pub x: f64,
    /// Hole position, work Y.
    pub y: f64,
    /// Where the hole starts (the surface).
    pub top: f64,
    /// Where the tip ends.
    pub bottom: f64,
    /// The plane the tool rapids down to and back to between holes.
    pub retract: f64,
    /// Peck depth (each peck goes this much deeper than the last); `None` drills in one go.
    pub peck: Option<f64>,
    /// Dwell at the bottom (seconds).
    pub dwell: f64,
    /// Feed (mm/min).
    pub feed: f64,
}

impl DrillCycle {
    /// Whether every number is finite.
    pub fn is_finite(&self) -> bool {
        [
            self.x,
            self.y,
            self.top,
            self.bottom,
            self.retract,
            self.dwell,
            self.feed,
        ]
        .iter()
        .all(|v| v.is_finite())
            && self.peck.is_none_or(f64::is_finite)
    }
}

/// One move.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "move", rename_all = "snake_case")]
pub enum Move {
    /// Positioning at the machine's rapid rate; never through material.
    Rapid {
        /// Where the tip goes.
        to: Vec3,
    },
    /// Straight cut at `feed` mm/min.
    Feed {
        /// Where the tip goes.
        to: Vec3,
        /// Feed (mm/min).
        feed: f64,
    },
    /// Circular cut about `center` in XY (a helix when Z changes), always less than a full turn:
    /// an arc that ends where it starts is no move at all.
    Arc {
        /// Where the tip goes.
        to: Vec3,
        /// Centre in XY.
        center: Vec2,
        /// Counter-clockwise seen from +Z (`G3`); clockwise is `G2`.
        ccw: bool,
        /// Feed (mm/min).
        feed: f64,
    },
    /// A drilling cycle (rapids to `retract` above the position, drills, returns).
    Drill(DrillCycle),
    /// Pause with the spindle running.
    Dwell {
        /// Length (seconds).
        seconds: f64,
    },
}

impl Move {
    /// Where the tool is after the move (`None`: it stays).
    pub fn target(&self) -> Option<Vec3> {
        match *self {
            Move::Rapid { to } | Move::Feed { to, .. } | Move::Arc { to, .. } => Some(to),
            Move::Drill(c) => Some(Vec3::new(c.x, c.y, c.retract)),
            Move::Dwell { .. } => None,
        }
    }
    /// Whether every number of the move is finite.
    pub fn is_finite(&self) -> bool {
        match *self {
            Move::Rapid { to } => to.is_finite(),
            Move::Feed { to, feed } => to.is_finite() && feed.is_finite(),
            Move::Arc {
                to, center, feed, ..
            } => to.is_finite() && center.is_finite() && feed.is_finite(),
            Move::Drill(c) => c.is_finite(),
            Move::Dwell { seconds } => seconds.is_finite(),
        }
    }
}

/// Signed angle (positive = counter-clockwise) of an arc move from `from` to `to`; zero when
/// the two coincide in XY.
pub fn arc_sweep(from: Vec3, to: Vec3, center: Vec2, ccw: bool) -> f64 {
    let (a, b) = (
        Vec2::new(from.x, from.y) - center,
        Vec2::new(to.x, to.y) - center,
    );
    if a.dist(b) <= 1e-9 {
        return 0.0;
    }
    let delta = wrap(b.angle() - a.angle());
    if ccw { delta } else { delta - TAU }
}

/// The arc's centre less its start in XY: the `I` and `J` words of `G2`/`G3`.
pub fn arc_center_offset(from: Vec3, center: Vec2) -> Vec2 {
    center - Vec2::new(from.x, from.y)
}

/// Points along an arc move after `from`, within `tol` of the arc, `to` last; Z goes evenly.
pub fn arc_points(from: Vec3, to: Vec3, center: Vec2, ccw: bool, tol: f64) -> Vec<Vec3> {
    let start = Vec2::new(from.x, from.y) - center;
    let (r, sweep) = (start.len(), arc_sweep(from, to, center, ccw));
    let n = if tol > 0.0 && tol < r {
        arc_steps(r, sweep, tol)
    } else {
        ((sweep.abs() / FRAC_PI_4).ceil() as usize).clamp(1, 8)
    };
    let a0 = start.angle();
    let mut out: Vec<Vec3> = (1..n)
        .map(|i| i as f64 / n as f64)
        .map(|t| {
            (center + Vec2::from_angle(a0 + sweep * t) * r).extend(from.z + (to.z - from.z) * t)
        })
        .collect();
    out.push(to);
    out
}

/// Length of an arc move (a helix's along its slope).
pub fn arc_length(from: Vec3, to: Vec3, center: Vec2, ccw: bool) -> f64 {
    let r = Vec2::new(from.x, from.y).dist(center);
    Vec2::new(r * arc_sweep(from, to, center, ccw), to.z - from.z).len()
}

/// The moves of one operation.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Toolpath {
    /// In order.
    pub moves: Vec<Move>,
}

/// What a toolpath amounts to.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stats {
    /// Moves, drilling cycles counted once.
    pub moves: usize,
    /// Distance travelled at rapid (mm).
    pub rapid_length: f64,
    /// Distance travelled at feed (mm).
    pub feed_length: f64,
    /// Estimated run time (minutes): feed moves at their feed, rapids at the rate given, dwells.
    pub minutes: f64,
    /// Time at feed, dwells included (minutes).
    pub feed_minutes: f64,
    /// Lowest corner the tip reaches.
    pub min: Vec3,
    /// Highest corner the tip reaches.
    pub max: Vec3,
}

impl Toolpath {
    /// Whether there are no moves.
    pub fn is_empty(&self) -> bool {
        self.moves.is_empty()
    }

    /// The same path with every drilling cycle spelled out as rapids, feeds and dwells. This
    /// is the numbering of the simulation's steps.
    pub fn expanded(&self) -> Vec<Move> {
        let mut out = Vec::with_capacity(self.moves.len());
        for m in &self.moves {
            match m {
                Move::Drill(c) => expand_cycle(c, &mut out),
                other => out.push(*other),
            }
        }
        out
    }

    /// Lengths, time and extents. `rapid_rate` is the machine's rapid speed (mm/min); the tool
    /// is taken to start at `start`.
    pub fn stats(&self, start: Vec3, rapid_rate: f64) -> Stats {
        let mut at = start;
        let (mut rapid, mut feed_len, mut minutes, mut feed_minutes) = (0.0, 0.0, 0.0, 0.0);
        let (mut lo, mut hi) = (start, start);
        let rate = if rapid_rate.is_finite() && rapid_rate > 0.0 {
            rapid_rate
        } else {
            5000.0
        };
        for m in &self.expanded() {
            let (to, len, f) = match *m {
                Move::Rapid { to } => (to, at.dist(to), None),
                Move::Feed { to, feed } => (to, at.dist(to), Some(feed)),
                Move::Arc {
                    to,
                    center,
                    ccw,
                    feed,
                } => {
                    // The arc's bulge counts towards the extents too.
                    for p in arc_points(at, to, center, ccw, 0.01) {
                        lo = lo.min(p);
                        hi = hi.max(p);
                    }
                    (to, arc_length(at, to, center, ccw), Some(feed))
                }
                Move::Dwell { seconds } => {
                    minutes += seconds.max(0.0) / 60.0;
                    feed_minutes += seconds.max(0.0) / 60.0;
                    continue;
                }
                Move::Drill(_) => continue,
            };
            match f {
                None => {
                    rapid += len;
                    minutes += len / rate;
                }
                Some(f) => {
                    feed_len += len;
                    if f > 0.0 {
                        minutes += len / f;
                        feed_minutes += len / f;
                    }
                }
            }
            lo = lo.min(to);
            hi = hi.max(to);
            at = to;
        }
        Stats {
            moves: self.moves.len(),
            rapid_length: rapid,
            feed_length: feed_len,
            minutes,
            feed_minutes,
            min: lo,
            max: hi,
        }
    }

    /// The path as points for display and checking: `(point, cutting)`, where `cutting` says
    /// whether the tool reached the point at feed. Arcs are followed within `tol`, drilling
    /// cycles spelled out.
    pub fn points(&self, tol: f64) -> Vec<(Vec3, bool)> {
        let mut out = Vec::new();
        let mut pos: Option<Vec3> = None;
        for m in &self.expanded() {
            match *m {
                Move::Rapid { to } => out.push((to, false)),
                Move::Feed { to, .. } => out.push((to, true)),
                Move::Arc {
                    to, center, ccw, ..
                } => match pos {
                    Some(p) => out.extend(
                        arc_points(p, to, center, ccw, tol.max(1e-6))
                            .into_iter()
                            .map(|q| (q, true)),
                    ),
                    None => out.push((to, true)),
                },
                Move::Drill(_) | Move::Dwell { .. } => {}
            }
            if let Some(to) = m.target() {
                pos = Some(to);
            }
        }
        out
    }
}

/// A cycle as plain moves: rapid to the retract plane, feed down (in pecks, retracting to the
/// retract plane between them), dwell, then rapid out.
fn expand_cycle(c: &DrillCycle, out: &mut Vec<Move>) {
    let at = |z: f64| Vec3::new(c.x, c.y, z);
    out.push(Move::Rapid { to: at(c.retract) });
    let depth = (c.top - c.bottom).max(0.0);
    // Pecks smaller than a ten-thousandth of the depth are taken as no pecking: a hostile value
    // must not turn one hole into millions of moves.
    let peck = c
        .peck
        .filter(|p| p.is_finite() && *p >= depth / 10_000.0 && *p < depth);
    let mut reached = 0.0;
    while reached < depth - 1e-12 {
        let next = match peck {
            Some(p) => (reached + p).min(depth),
            None => depth,
        };
        if reached > 0.0 {
            // Back down to just above where the last peck ended.
            out.push(Move::Rapid {
                to: at((c.top - reached + 0.5).min(c.retract)),
            });
        }
        out.push(Move::Feed {
            to: at(c.top - next),
            feed: c.feed,
        });
        reached = next;
        if reached < depth - 1e-12 {
            out.push(Move::Rapid { to: at(c.retract) });
        }
    }
    if c.dwell > 0.0 {
        out.push(Move::Dwell { seconds: c.dwell });
    }
    out.push(Move::Rapid { to: at(c.retract) });
}

/// The lowest and highest corners the tip reaches over all of `paths` (arcs' bulges included),
/// each path taken to start at its first move's target; `None` when no path moves.
pub fn extents<'a>(paths: impl IntoIterator<Item = &'a Toolpath>) -> Option<(Vec3, Vec3)> {
    let mut out: Option<(Vec3, Vec3)> = None;
    for path in paths {
        let Some(start) = path.moves.iter().find_map(Move::target) else {
            continue;
        };
        let s = path.stats(start, 1.0);
        out = Some(out.map_or((s.min, s.max), |(lo, hi)| (lo.min(s.min), hi.max(s.max))));
    }
    out
}
