//! What a post writes: operations in order, each a tool, how it turns and where it goes.

use manufacture_geom::{Tool, Toolpath};
use serde::{Deserialize, Serialize};

use crate::error::{Result, invalid};

/// Most operations in one program.
pub const MAX_OPERATIONS: usize = 10_000;
/// Longest program or operation name kept.
pub const MAX_NAME: usize = 120;
/// Highest program number (`O` word).
pub const MAX_PROGRAM_NUMBER: u32 = 99_999;

/// One operation of a program.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProgramOp {
    /// Shown in the operation's comment.
    pub name: String,
    /// The tool it cuts with; its number is the `T` and `H` word.
    pub tool: Tool,
    /// Spindle speed (rev/min), clockwise (`M3`).
    pub spindle_rpm: f64,
    /// Whether flood coolant runs.
    pub coolant: bool,
    /// Work offset number, 54 to 59 (`G54` to `G59`).
    pub work_offset: u8,
    /// The height (work Z, mm) the tool comes down to after a tool change and before moving across.
    pub clearance: f64,
    /// Where the tool tip goes, in the setup's work coordinates (mm, mm/min).
    pub path: Toolpath,
}

/// A whole program.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Program {
    /// Program name, shown in its first comment.
    pub name: String,
    /// The `O` number, for controllers that keep programs by number.
    pub number: u32,
    /// In the order they run.
    pub operations: Vec<ProgramOp>,
}

impl Program {
    /// Sizes and numbers are in range. Each toolpath is checked as it is written.
    pub fn validate(&self) -> Result<()> {
        if self.operations.is_empty() {
            return invalid("there is nothing to post: the program has no operations");
        }
        if self.operations.len() > MAX_OPERATIONS {
            return invalid(format!("a program has at most {MAX_OPERATIONS} operations"));
        }
        if self.number > MAX_PROGRAM_NUMBER {
            return invalid(format!("the program number is at most {MAX_PROGRAM_NUMBER}"));
        }
        for op in &self.operations {
            op.tool.validate()?;
            if !(op.spindle_rpm > 0.0 && op.spindle_rpm <= 1.0e6) {
                return invalid(format!("operation `{}`: the spindle speed must be above 0", plain(&op.name)));
            }
            if !(54..=59).contains(&op.work_offset) {
                return invalid(format!("operation `{}`: the work offset is G54 to G59", plain(&op.name)));
            }
            if !op.clearance.is_finite() {
                return invalid(format!("operation `{}`: the clearance height must be a finite number", plain(&op.name)));
            }
        }
        Ok(())
    }
}

/// Text that is safe inside any comment style and in an `O` line: letters, digits and a few
/// marks, at most [`MAX_NAME`] characters.
pub fn plain(text: &str) -> String {
    text.chars().filter(|c| c.is_ascii_alphanumeric() || " ._-+/:=,#".contains(*c)).take(MAX_NAME).collect::<String>().trim().to_string()
}
