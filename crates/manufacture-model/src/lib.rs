//! SolidCraft Manufacture's job model: what a design saves under `manufacture` (a tool library,
//! setups and operations), its checks, and how one operation becomes a toolpath.
//!
//! The geometry (offsets, toolpaths, simulation) is `manufacture_geom`, in solidcore; posting is
//! `solidcraft_manufacture_post`. Units are millimetres; Z is the tool axis, up is positive.
//!
//! Nothing here panics on hostile input: sizes are capped and every number is checked.

pub mod job;
pub mod plan;
mod work_offset;

pub use job::{Direction, DrillPoints, Entry, EntryMode, Job, OpKind, Operation, Setup, Side, Source};
pub use manufacture_geom::{Cutting, GeomError as ManufactureError, Plan, Result, Stock, Tool, ToolKind};
/// The stock removal the Manufacture workspace draws: a run to watch, the stock after each
/// operation, and the stock and tool as triangles.
pub use manufacture_geom::{Grid, RunSeg, Runner, SimOp, Tris, height_mesh, stock_after_operations, tool_mesh};
pub use plan::{DEFAULT_TOLERANCE, Geometry, circle_sites, levels, plan, region_to_work};
pub use work_offset::WorkOffset;

/// `Err(Invalid)` with a message.
pub(crate) fn invalid<T>(msg: impl Into<String>) -> Result<T> {
    Err(ManufactureError::Invalid(msg.into()))
}

/// `Ok(x)` when `x` is finite, else an error naming `what`.
pub(crate) fn finite(x: f64, what: &str) -> Result<f64> {
    if x.is_finite() { Ok(x) } else { invalid(format!("{what} must be a finite number")) }
}

#[cfg(test)]
mod tests;
