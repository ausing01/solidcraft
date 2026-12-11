//! The in-process stock and the cutting tool as triangles for drawing.
//!
//! The stock is the simulation's height map ([`crate::sim`]): one column of material per cell,
//! from the stock's floor up to the cell's height. [`height_mesh`] turns it into a closed,
//! outward-facing surface: a flat top over each run of equal cells along a row, the floor under
//! them, and a wall wherever two neighbouring columns (or a column and the outside) differ in
//! height, merged along the boundary while the two heights stay the same. Faced or pocketed
//! stock is mostly flat, so it stays a few thousand triangles.
//!
//! [`stock_after_operations`] runs one setup's operations once and keeps the stock after each,
//! so moving the stock marker from one operation to another needs no new run.
//!
//! [`tool_mesh`] is the tool turned about its axis: its tip shape ([`Tool::lift`]), the flutes,
//! then the shank, tip at the origin and the axis along +Z, as the simulation sees it.

use cad_geom::det;
use cad_geom::prelude::*;
use cad_values::Vec3;

use crate::error::{GeomError, Result, invalid};
use crate::frame::Stock;
use crate::sim::{Grid, Runner, SimOp};
use crate::tool::Tool;

/// Most triangles of one stock mesh.
pub const MAX_STOCK_TRIANGLES: usize = 4_000_000;

/// Triangles for drawing, three corners each, every corner with the face's outward normal.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tris {
    /// Corners, three per triangle, counter-clockwise seen from outside.
    pub positions: Vec<Vec3>,
    /// The outward unit normal of each corner's triangle.
    pub normals: Vec<Vec3>,
}

impl Tris {
    /// How many triangles.
    pub fn len(&self) -> usize {
        self.positions.len() / 3
    }

    /// No triangle.
    pub fn is_empty(&self) -> bool {
        self.positions.is_empty()
    }

    /// The volume the triangles enclose (mm³), by the divergence theorem: right for a closed,
    /// outward-wound surface.
    pub fn volume(&self) -> f64 {
        self.positions
            .chunks_exact(3)
            .map(|t| t[0].dot(t[1].cross(t[2])) / 6.0)
            .sum()
    }

    /// A flat quad `a b c d` (in order round its edge) facing `normal`: two triangles, wound
    /// counter-clockwise seen from that side whichever way the corners were given.
    fn quad(&mut self, [a, b, c, d]: [Vec3; 4], normal: Vec3) {
        let (b, d) = if (b - a).cross(c - a).dot(normal) < 0.0 {
            (d, b)
        } else {
            (b, d)
        };
        for p in [a, b, c, a, c, d] {
            self.positions.push(p);
            self.normals.push(normal);
        }
    }

    fn tri(&mut self, [a, b, c]: [Vec3; 3], outward: Vec3) {
        let n = (b - a).cross(c - a);
        let len = n.len();
        if !(len > 1e-12) {
            return;
        }
        let (n, b, c) = if n.dot(outward) < 0.0 {
            (n * (-1.0 / len), c, b)
        } else {
            (n * (1.0 / len), b, c)
        };
        for p in [a, b, c] {
            self.positions.push(p);
            self.normals.push(n);
        }
    }
}

/// The stock of `heights` (one per cell of `grid`, row by row from the low corner, as
/// [`Runner::heights`] gives them) standing on `floor`, as a closed surface in work coordinates.
/// A column at or below the floor is cut through and has no material.
pub fn height_mesh(grid: &Grid, heights: &[f32], floor: f64) -> Result<Tris> {
    let (nx, ny) = (grid.nx, grid.ny);
    if heights.len() != nx * ny {
        return invalid("the stock heights do not match the grid");
    }
    if !floor.is_finite() || heights.iter().any(|h| !h.is_finite()) {
        return invalid("a stock height is not finite");
    }
    let c = grid.cell;
    // A column's top, or `None` where it is cut through (or outside the grid).
    let top = |ix: isize, iy: isize| -> Option<f64> {
        if ix < 0 || iy < 0 || ix as usize >= nx || iy as usize >= ny {
            return None;
        }
        let h = f64::from(*heights.get(iy as usize * nx + ix as usize)?);
        (h > floor + 1e-6).then_some(h)
    };
    let x = |ix: usize| grid.x0 + ix as f64 * c;
    let y = |iy: usize| grid.y0 + iy as f64 * c;
    let mut out = Tris::default();
    let full = |out: &Tris| out.len() > MAX_STOCK_TRIANGLES;
    let up = Vec3::new(0.0, 0.0, 1.0);
    // Tops and floors: runs of equal columns along each row.
    for iy in 0..ny {
        let mut ix = 0usize;
        while ix < nx {
            let Some(h) = top(ix as isize, iy as isize) else {
                ix += 1;
                continue;
            };
            let start = ix;
            while ix < nx && top(ix as isize, iy as isize) == Some(h) {
                ix += 1;
            }
            let (x0, x1, y0, y1) = (x(start), x(ix), y(iy), y(iy + 1));
            out.quad(
                [
                    Vec3::new(x0, y0, h),
                    Vec3::new(x1, y0, h),
                    Vec3::new(x1, y1, h),
                    Vec3::new(x0, y1, h),
                ],
                up,
            );
            out.quad(
                [
                    Vec3::new(x0, y0, floor),
                    Vec3::new(x1, y0, floor),
                    Vec3::new(x1, y1, floor),
                    Vec3::new(x0, y1, floor),
                ],
                up * -1.0,
            );
        }
        if full(&out) {
            return too_many();
        }
    }
    // The wall between two columns, facing from the taller one toward the shorter.
    let wall = |a: Option<f64>, b: Option<f64>| -> Option<(f64, f64, bool)> {
        let (a, b) = (a.unwrap_or(floor), b.unwrap_or(floor));
        if a > b {
            Some((b, a, true))
        } else if b > a {
            Some((a, b, false))
        } else {
            None
        }
    };
    // Walls across X (at each x = x(ix)), merged along Y.
    for ix in 0..=nx {
        let mut iy = 0usize;
        while iy < ny {
            let key = wall(
                top(ix as isize - 1, iy as isize),
                top(ix as isize, iy as isize),
            );
            let Some((lo, hi, faces_plus)) = key else {
                iy += 1;
                continue;
            };
            let start = iy;
            while iy < ny
                && wall(
                    top(ix as isize - 1, iy as isize),
                    top(ix as isize, iy as isize),
                ) == key
            {
                iy += 1;
            }
            let (xw, y0, y1) = (x(ix), y(start), y(iy));
            let n = Vec3::new(if faces_plus { 1.0 } else { -1.0 }, 0.0, 0.0);
            out.quad(
                [
                    Vec3::new(xw, y0, lo),
                    Vec3::new(xw, y1, lo),
                    Vec3::new(xw, y1, hi),
                    Vec3::new(xw, y0, hi),
                ],
                n,
            );
        }
        if full(&out) {
            return too_many();
        }
    }
    // Walls across Y (at each y = y(iy)), merged along X.
    for iy in 0..=ny {
        let mut ix = 0usize;
        while ix < nx {
            let key = wall(
                top(ix as isize, iy as isize - 1),
                top(ix as isize, iy as isize),
            );
            let Some((lo, hi, faces_plus)) = key else {
                ix += 1;
                continue;
            };
            let start = ix;
            while ix < nx
                && wall(
                    top(ix as isize, iy as isize - 1),
                    top(ix as isize, iy as isize),
                ) == key
            {
                ix += 1;
            }
            let (yw, x0, x1) = (y(iy), x(start), x(ix));
            let n = Vec3::new(0.0, if faces_plus { 1.0 } else { -1.0 }, 0.0);
            out.quad(
                [
                    Vec3::new(x0, yw, lo),
                    Vec3::new(x1, yw, lo),
                    Vec3::new(x1, yw, hi),
                    Vec3::new(x0, yw, hi),
                ],
                n,
            );
        }
        if full(&out) {
            return too_many();
        }
    }
    Ok(out)
}

fn too_many<T>() -> Result<T> {
    Err(GeomError::Limit(
        "the stock is too detailed to draw; use a coarser resolution".into(),
    ))
}

/// The stock heights after each of `ops` (one setup, in order) has cut `stock`, on cells of
/// about `cell` mm, with the grid they are on. Entry `k` is the stock once operations `0..=k`
/// have run; an operation without moves leaves the stock as the one before it left it.
pub fn stock_after_operations(
    stock: &Stock,
    ops: &[SimOp],
    cell: f64,
    clearance: f64,
) -> Result<(Grid, Vec<Vec<f32>>)> {
    let mut run = Runner::new(stock, ops, cell, clearance, 0.0)?;
    let mut out = Vec::with_capacity(ops.len());
    for k in 0..run.operations().len() {
        run.advance(run.operation_end(k));
        out.push(run.heights().to_vec());
    }
    Ok((*run.grid(), out))
}

/// Length of the tool drawn above the flutes when the tool gives no flute length (in tool
/// diameters), and of the shank drawn above the flutes.
const DRAWN_FLUTES: f64 = 3.0;
const DRAWN_SHANK: f64 = 2.5;

/// The tool as a closed surface turned about +Z with `segments` sides (6 to 128), its tip at
/// the origin: the tip's shape, the flutes up to the flute length (three diameters when the
/// tool gives none), then the shank (two and a half diameters of it).
pub fn tool_mesh(tool: &Tool, segments: usize) -> Result<Tris> {
    tool.validate()?;
    let n = segments.clamp(6, 128);
    let r = tool.radius();
    let rs = tool.shank_radius();
    let flutes = tool.flute_length.unwrap_or(DRAWN_FLUTES * tool.diameter);
    let tip = tool.lift(r);
    let flute_top = flutes.max(tip + 1e-3);
    let top = flute_top + DRAWN_SHANK * tool.diameter.max(rs * 2.0);
    // The profile from the axis at the tip, out along the tip shape, up the side and back in.
    let mut profile: Vec<(f64, f64)> = Vec::new();
    const TIP_STEPS: usize = 8;
    for k in 0..=TIP_STEPS {
        let rk = r * k as f64 / TIP_STEPS as f64;
        profile.push((rk, tool.lift(rk)));
    }
    profile.push((r, flute_top));
    if (rs - r).abs() > 1e-9 {
        profile.push((rs, flute_top));
    }
    profile.push((rs, top));
    profile.push((0.0, top));
    let ring = |k: usize, (pr, pz): (f64, f64)| {
        let (s, c) = det::sin_cos(std::f64::consts::TAU * k as f64 / n as f64);
        Vec3::new(pr * c, pr * s, pz)
    };
    let mut out = Tris::default();
    for w in profile.windows(2) {
        let [a, b] = *w else { continue };
        for k in 0..n {
            let (p0, p1) = (ring(k, a), ring(k + 1, a));
            let (q0, q1) = (ring(k, b), ring(k + 1, b));
            // Outward: away from the axis, and down at the tip, up at the top.
            let mid = (p0 + p1 + q0 + q1) * 0.25;
            let radial = Vec3::new(mid.x, mid.y, 0.0);
            let outward = if (b.0 - a.0).abs() > 1e-12 && (b.1 - a.1).abs() < 1e-12 {
                Vec3::new(0.0, 0.0, if b.0 < a.0 { 1.0 } else { -1.0 })
            } else {
                let along = Vec3::new(0.0, 0.0, if b.1 >= a.1 { -1.0 } else { 1.0 });
                let dr = b.0 - a.0;
                let dz = b.1 - a.1;
                // The profile's normal turned to the outside: (dz, -dr) in (r, z).
                let nr = dz;
                let nz = -dr;
                let len = radial.len();
                let radial = if len > 1e-12 {
                    radial * (1.0 / len)
                } else {
                    along
                };
                radial * nr + Vec3::new(0.0, 0.0, nz)
            };
            out.tri([p0, p1, q1], outward);
            out.tri([p0, q1, q0], outward);
        }
    }
    Ok(out)
}
