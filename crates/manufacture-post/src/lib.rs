//! SolidCraft Manufacture's post: from toolpaths to a program a machine runs.
//!
//! Two files describe a machine. The **machine definition** ([`Machine`]) says what the machine
//! is (axes and travel, spindle speeds, feeds, kinematics, tool changer); simulation, toolpath
//! checks and the post all read it, and it names its **post file** ([`Post`]), which only
//! decides how the code is written. Both are JSON, and a few of each are built in.
//!
//! [`post`] checks a [`Program`] against the machine, writes it, reads the text back and holds
//! it against the toolpaths it came from, so what leaves for the machine is checked rather than
//! what was planned.
//!
//! Nothing here panics on hostile input: sizes are capped and every number is checked.

mod emit;
mod error;
pub mod machine;
mod parse;
pub mod post;
mod program;

pub use emit::{Emitted, emit};
pub use error::{PostError, Result};
pub use machine::{Axes, Kinematics, Machine, Spindle, ToolChanger, Travel};
pub use manufacture_geom::Readback;
pub use parse::parse;
pub use post::{CommentStyle, Drilling, LineNumbers, Post, Units};
pub use program::{MAX_PROGRAM_NUMBER, Program, ProgramOp, plain};
use serde::{Deserialize, Serialize};

/// A program written for a machine, and its checks.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Posted {
    /// The G-code.
    pub text: String,
    /// File extension without the dot.
    pub extension: String,
    /// For every simulation step, the line (from 0) that starts it: see [`Emitted::step_lines`].
    pub step_lines: Vec<usize>,
    /// Things the machine handles on its own that the user may want to know about.
    pub warnings: Vec<String>,
    /// How closely the written program follows its toolpaths.
    pub readback: Readback,
    /// Estimated run time on the machine (minutes), tool changes not counted.
    pub minutes: f64,
}

/// Checks `program` against `machine`, writes it through `post`, and reads it back. Fails when
/// the machine can't run it or the text strays from the toolpaths by more than the post's
/// precision explains.
pub fn post(program: &Program, machine: &Machine, post: &Post) -> Result<Posted> {
    post.validate()?;
    let warnings = machine.check(program)?;
    let emitted = emit(program, post)?;
    let written = parse(&emitted.text, post)?;
    let planned: Vec<manufacture_geom::Move> = program.operations.iter().flat_map(|op| op.path.moves.iter().copied()).collect();
    let allowed = manufacture_geom::readback::allowed_deviation(post.decimals, post.units.mm(), post.arc_tolerance);
    let readback = manufacture_geom::readback::compare(&written, &planned, allowed, post.arc_tolerance)?;
    if !readback.within() {
        return Err(PostError::Readback { deviation: readback.max_deviation, allowed });
    }
    Ok(Posted {
        text: emitted.text,
        extension: post.extension.clone(),
        step_lines: emitted.step_lines,
        warnings,
        readback,
        minutes: machine.minutes(program),
    })
}

/// The post a machine names, when it is a built-in one.
pub fn builtin_post_for(machine: &Machine) -> Option<Post> {
    Post::builtin(&machine.post)
}

#[cfg(test)]
mod tests;
