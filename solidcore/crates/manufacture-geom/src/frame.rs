//! Work coordinates: a setup's frame (origin and X and Y axes in model space; Z = X × Y is the
//! tool axis) and the maps between it, model space and a sketch's plane.

use std::f64::consts::TAU;

use cad_geom::det;
use cad_geom::prelude::*;
use cad_values::{Loop2, MAX_BEZIER_CTRL, Plane, Region2, Seg2, Vec2, Vec3};
use serde::{Deserialize, Serialize};

use crate::error::{Result, finite, invalid};

/// Largest coordinate of a frame origin or a stock corner (mm).
pub const MAX_COORD: f64 = 1.0e6;

/// The frame is usable as a work coordinate system: finite, within range, with perpendicular
/// unit axes.
pub fn check_frame(f: &Plane) -> Result<()> {
    if !(f.origin.is_finite() && f.x.is_finite() && f.y.is_finite()) {
        return invalid("the setup frame has a number that is not finite");
    }
    if f.origin.x.abs().max(f.origin.y.abs()).max(f.origin.z.abs()) > MAX_COORD {
        return invalid("the setup origin is within 1,000,000 mm of the model origin");
    }
    let unit = |v: Vec3| (v.len() - 1.0).abs() < 1e-6;
    if !(unit(f.x) && unit(f.y) && f.x.dot(f.y).abs() < 1e-6) {
        return invalid("the setup frame's axes must be perpendicular unit vectors");
    }
    Ok(())
}

/// A frame from an origin and two directions: `x` is normalised and `y` made perpendicular to
/// it. None when they are not finite or are parallel.
pub fn frame_from(origin: Vec3, x: Vec3, y: Vec3) -> Option<Plane> {
    let x = x.normalized()?;
    let y = (y - x * y.dot(x)).normalized()?;
    origin.is_finite().then_some(Plane { origin, x, y })
}

/// The frame's Z axis (the tool axis) in model space.
pub fn tool_axis(f: &Plane) -> Vec3 {
    f.normal()
}

/// A model-space point in the frame's coordinates.
pub fn to_local(f: &Plane, p: Vec3) -> Vec3 {
    let d = p - f.origin;
    Vec3::new(d.dot(f.x), d.dot(f.y), d.dot(f.normal()))
}

/// A point in the frame's coordinates, in model space.
pub fn to_model(f: &Plane, p: Vec3) -> Vec3 {
    f.origin + f.x * p.x + f.y * p.y + f.normal() * p.z
}

/// A direction in the frame's coordinates, in model space.
pub fn dir_to_model(f: &Plane, d: Vec3) -> Vec3 {
    f.x * d.x + f.y * d.y + f.normal() * d.z
}

/// A stock box in work coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stock {
    /// Lowest corner.
    pub min: [f64; 3],
    /// Highest corner.
    pub max: [f64; 3],
}

impl Stock {
    /// The box has a positive, finite size along every axis.
    pub fn validate(&self) -> Result<()> {
        for (lo, hi) in self.min.iter().zip(&self.max) {
            finite(*lo, "a stock limit")?;
            finite(*hi, "a stock limit")?;
            if lo >= hi {
                return invalid("the stock needs a positive size along every axis (min below max)");
            }
            if lo.abs().max(hi.abs()) > MAX_COORD {
                return invalid("the stock is within 1,000,000 mm of the work origin");
            }
        }
        Ok(())
    }

    /// The box around model-space points, in the frame's coordinates, grown by `margin` on
    /// every side but the bottom and by `top` above.
    pub fn around(
        f: &Plane,
        points: impl IntoIterator<Item = Vec3>,
        margin: f64,
        top: f64,
    ) -> Option<Stock> {
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for p in points {
            let w = to_local(f, p);
            for (k, v) in [w.x, w.y, w.z].into_iter().enumerate() {
                if let (Some(l), Some(h)) = (lo.get_mut(k), hi.get_mut(k)) {
                    *l = l.min(v);
                    *h = h.max(v);
                }
            }
        }
        let s = Stock {
            min: [lo[0] - margin, lo[1] - margin, lo[2]],
            max: [hi[0] + margin, hi[1] + margin, hi[2] + top],
        };
        s.validate().is_ok().then_some(s)
    }
}

/// The centre and radius of a loop that is one full circle.
pub fn circle_of(l: &Loop2) -> Option<(Vec2, f64)> {
    let mut c: Option<(Vec2, f64)> = None;
    let mut sweep = 0.0;
    for s in &l.segs {
        let Seg2::Arc {
            center,
            radius,
            sweep: sw,
            ..
        } = *s
        else {
            return None;
        };
        match c {
            None => c = Some((center, radius.abs())),
            Some((c0, r0)) => {
                if c0.dist(center) > 1e-6 * r0.max(1.0)
                    || (r0 - radius.abs()).abs() > 1e-6 * r0.max(1.0)
                {
                    return None;
                }
            }
        }
        sweep += sw.abs();
    }
    let (c, r) = c?;
    ((sweep - TAU).abs() < 1e-6 && r > 0.0).then_some((c, r))
}

/// A region drawn in `plane` (a sketch's plane), in `frame`'s work coordinates, and the work Z of
/// the plane. The plane must be parallel to the frame's XY plane: 2.5D cuts live in planes the
/// tool axis is perpendicular to. A frame mirrored against the sketch flips the region; planners
/// reorient outlines themselves.
pub fn region_to_work(region: &Region2, plane: &Plane, frame: &Plane) -> Result<(Region2, f64)> {
    let along = plane.normal().dot(tool_axis(frame));
    if !(along.abs() >= 1.0 - 1e-6) {
        let tilt = det::acos(along.abs().clamp(0.0, 1.0)).to_degrees();
        return invalid(format!(
            "the sketch is tilted {tilt:.1} degrees to the setup's XY plane: use a setup whose frame lies in the sketch's plane (or a parallel one)"
        ));
    }
    let map = |p: Vec2| {
        let w = to_local(frame, plane.to_world(p));
        Vec2::new(w.x, w.y)
    };
    let (o, ex, ey) = (map(Vec2::ZERO), map(Vec2::X), map(Vec2::Y));
    let flip = (ex - o).cross(ey - o) < 0.0;
    let seg = |s: &Seg2| -> Seg2 {
        match *s {
            Seg2::Line { a, b } => Seg2::Line {
                a: map(a),
                b: map(b),
            },
            Seg2::Arc {
                center,
                radius,
                start,
                sweep,
            } => {
                let c = map(center);
                let p = map(center + Vec2::from_angle(start) * radius);
                Seg2::Arc {
                    center: c,
                    radius,
                    start: (p - c).angle(),
                    sweep: if flip { -sweep } else { sweep },
                }
            }
            Seg2::Cubic { p0, p1, p2, p3 } => Seg2::Cubic {
                p0: map(p0),
                p1: map(p1),
                p2: map(p2),
                p3: map(p3),
            },
            Seg2::Conic { a, apex, b, w } => Seg2::Conic {
                a: map(a),
                apex: map(apex),
                b: map(b),
                w,
            },
            Seg2::Bezier { n, p } => {
                let mut q = [Vec2::ZERO; MAX_BEZIER_CTRL];
                for (d, v) in q.iter_mut().zip(p.iter()) {
                    *d = map(*v);
                }
                Seg2::Bezier { n, p: q }
            }
        }
    };
    let lp = |l: &Loop2| Loop2 {
        segs: l.segs.iter().map(&seg).collect(),
    };
    let z = to_local(frame, plane.origin).z;
    Ok((
        Region2 {
            outer: lp(&region.outer),
            holes: region.holes.iter().map(lp).collect(),
        },
        z,
    ))
}

/// A model-space triangle in the frame's coordinates.
pub fn triangle_to_local(f: &Plane, t: [Vec3; 3]) -> [Vec3; 3] {
    t.map(|p| to_local(f, p))
}

/// The triangles of `mesh` in the work frame `f`, appended to `out`; triangles naming a
/// vertex the mesh lacks are skipped. Refused when `out` would pass `max` triangles.
pub fn mesh_to_local(
    f: &Plane,
    mesh: &cad_mesh::Mesh,
    out: &mut Vec<[Vec3; 3]>,
    max: usize,
) -> Result<()> {
    if out.len().saturating_add(mesh.triangles.len()) > max {
        return Err(crate::GeomError::Limit(format!(
            "the model has more than {max} triangles to simulate against"
        )));
    }
    for t in &mesh.triangles {
        let at = |i: u32| mesh.positions.get(i as usize).map(|v| to_local(f, *v));
        if let [Some(a), Some(b), Some(c)] = t.map(at) {
            out.push([a, b, c]);
        }
    }
    Ok(())
}
