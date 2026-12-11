//! Machining geometry on plain values, the computing core of SolidCraft's Manufacture
//! workspace: it knows no document, command or kernel, and builds and tests on its own.
//!
//! Everything works in a setup's work coordinates: millimetres, tool axis along +Z, feeds in
//! mm/min, a spindle turning clockwise (`M3`).
//!
//! - [`piece`] and [`offset`]: region offsetting of our own that keeps lines and arcs as lines
//!   and true arcs: every boundary piece is offset, corners that open away from the offset side
//!   get a joining arc, the pieces are cut where they cross, and a piece is kept when its
//!   midpoint is no closer to the boundary than the offset distance.
//! - [`path`]: the toolpath IR every strategy writes and every post and the simulation read.
//! - [`plan`]: face, contour, pocket and drill toolpaths, with plunge, ramp and helical entries.
//! - [`check`]: the safety rules every toolpath is held to before it is returned.
//! - [`readback`]: a written program, read back, held against the toolpaths it came from.
//! - [`sim`]: material removal on a height map, with gouge, shank, rapid and floor checks.
//! - [`stock`]: the in-process stock after each operation, and the stock and tool as
//!   triangles for drawing.
//! - [`frame`] and [`tool`]: work coordinates, the stock box and cutting tools.
//!
//! Nothing here panics on hostile input: sizes and work are capped and every number is checked.

// `!(x > 0.0)` is how a check here refuses NaN as well as a number out of range.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

pub mod check;
mod error;
pub mod frame;
pub mod offset;
pub mod path;
pub mod piece;
pub mod plan;
pub mod readback;
pub mod sim;
pub mod stock;
pub mod tool;

pub use check::{Heights, verify};
pub use error::{GeomError, Result};
pub use frame::Stock;
pub use offset::{Shape, offset_regions};
pub use path::{DrillCycle, IR_VERSION, Move, Stats, Toolpath};
pub use plan::{
    ContourParams, Cut, Direction, DrillParams, Entry, EntryMode, FaceParams, Feeds, Plan,
    PocketParams, Side, Site,
};
pub use readback::Readback;
pub use sim::{
    Collision, CollisionKind, Grid, Part, RunOp, RunSeg, Runner, SimOp, SimOptions, Simulation,
    Surface, Volumes, simulate,
};
pub use stock::{Tris, height_mesh, stock_after_operations, tool_mesh};
pub use tool::{Cutting, Tool, ToolKind};

#[cfg(test)]
mod tests;
