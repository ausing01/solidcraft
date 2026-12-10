//! One operation of a job, with the outlines it cuts, to a toolpath: the job's choices turned
//! into the geometry core's parameters. The planning itself is `manufacture_geom::plan`.

use cad_values::{Plane, Region2};
use manufacture_geom::plan::{self as geom, ContourParams, Cut, DrillParams, FaceParams, Feeds, PocketParams, Site};
use manufacture_geom::{Heights, Plan, Tool, frame};

use crate::job::{DrillPoints, Entry, OpKind, Operation, Setup};
use crate::{Result, invalid};

pub use manufacture_geom::plan::{DEFAULT_TOLERANCE, circle_sites, levels};

/// What an operation cuts, in the setup's work coordinates.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Geometry {
    /// Closed outlines (contours and pockets).
    pub regions: Vec<Region2>,
    /// Holes (drilling from a sketch).
    pub sites: Vec<Site>,
}

/// A region drawn in a sketch's `plane`, in `setup`'s work coordinates, and the work Z of the
/// plane (see `manufacture_geom::frame::region_to_work`).
pub fn region_to_work(region: &Region2, plane: &Plane, setup: &Setup) -> Result<(Region2, f64)> {
    frame::region_to_work(region, plane, &setup.frame)
}

/// The heights, feeds and stepdown of `op` in `setup`.
pub fn cut_of(setup: &Setup, op: &Operation) -> Cut {
    Cut {
        heights: Heights { clearance: setup.clearance, retract: op.top + op.retract, top: op.top, bottom: op.bottom },
        feeds: Feeds { cut: op.feed, plunge: op.plunge(), entry: op.entry_feed() },
        stepdown: op.stepdown,
    }
}

/// Plans `op` with `tool` in `setup` over `geometry`. `tolerance` bounds the chord error of
/// spline outlines.
pub fn plan(setup: &Setup, tool: &Tool, op: &Operation, geometry: &Geometry, tolerance: f64) -> Result<Plan> {
    op.validate(tool, setup)?;
    let cut = cut_of(setup, op);
    let entry = op.kind.entry().unwrap_or(Entry::PLUNGE);
    match &op.kind {
        OpKind::Face { margin, stepover } => {
            let Some(stock) = setup.stock else { return invalid("facing needs the setup's stock: give the setup a stock box") };
            geom::face(tool, &FaceParams { stock, margin: *margin, stepover: stepover * tool.diameter }, &cut)
        }
        OpKind::Contour { side, direction, allowance, .. } => {
            if geometry.regions.is_empty() {
                return invalid("the contour has no closed outline to follow");
            }
            let p = ContourParams { side: *side, direction: *direction, allowance: *allowance, entry };
            geom::contour(&geometry.regions, tool, &p, &cut, tolerance)
        }
        OpKind::Pocket { direction, stepover, allowance, finish, .. } => {
            if geometry.regions.is_empty() {
                return invalid("the pocket has no closed outline to clear");
            }
            let p = PocketParams { direction: *direction, stepover: stepover * tool.diameter, allowance: *allowance, finish: *finish, entry };
            geom::pocket(&geometry.regions, tool, &p, &cut, tolerance)
        }
        OpKind::Drill { points, peck, dwell } => {
            let sites: Vec<Site> = match points {
                DrillPoints::Sketch { .. } => geometry.sites.clone(),
                DrillPoints::Points { points } => points.iter().map(|p| Site { at: cad_values::Vec2::new(p[0], p[1]), diameter: None }).collect(),
            };
            geom::drill(&sites, tool, &DrillParams { peck: *peck, dwell: *dwell }, &cut)
        }
    }
}
