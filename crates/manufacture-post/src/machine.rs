//! The machine definition: what the machine is (axes and their travel, spindle speeds, feeds,
//! kinematics, tool changer, work offsets). Simulation, toolpath checks and the post all read
//! it. It names the post file that decides how the program is written; it says nothing about
//! the code itself.
//!
//! The built-in definitions are generic starting points with placeholder limits, not the
//! figures of any real machine: copy one and enter your machine's own.

use serde::{Deserialize, Serialize};

use crate::error::{PostError, Result, invalid};
use crate::program::{Program, plain};

/// The version of the machine and post file formats.
pub const FORMAT: u32 = 1;
/// Longest name kept.
const MAX_NAME: usize = 120;
/// Largest travel, speed and feed accepted (a sanity bound, not a machine figure).
const MAX_TRAVEL: f64 = 100_000.0;
const MAX_RPM: f64 = 1.0e6;
const MAX_RATE: f64 = 1.0e6;

/// How the axes move the tool against the part.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kinematics {
    /// Three linear axes, the spindle along Z: the toolpath's work coordinates are the
    /// machine's, shifted by the work offset.
    #[default]
    Mill3Axis,
}

impl Kinematics {
    /// Name shown in lists.
    pub fn label(self) -> &'static str {
        match self {
            Kinematics::Mill3Axis => "3-axis mill",
        }
    }
}

/// The travel of one linear axis, in machine coordinates (mm).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Travel {
    /// Lowest position.
    pub min: f64,
    /// Highest position.
    pub max: f64,
}

impl Travel {
    /// How far the axis can move.
    pub fn length(&self) -> f64 {
        self.max - self.min
    }

    fn validate(&self, axis: &str) -> Result<()> {
        if !(self.min.is_finite() && self.max.is_finite() && self.min < self.max) {
            return invalid(format!("the {axis} travel needs a finite minimum below its maximum"));
        }
        if self.length() > MAX_TRAVEL {
            return invalid(format!("the {axis} travel is at most {MAX_TRAVEL} mm"));
        }
        Ok(())
    }
}

/// The linear axes.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Axes {
    /// X travel.
    pub x: Travel,
    /// Y travel.
    pub y: Travel,
    /// Z travel (the spindle axis).
    pub z: Travel,
}

/// The spindle's speed range.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spindle {
    /// Slowest speed (rev/min).
    pub min_rpm: f64,
    /// Fastest speed (rev/min).
    pub max_rpm: f64,
}

/// An automatic tool changer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolChanger {
    /// Pockets: tool numbers 1 to this.
    pub pockets: u32,
}

fn format_one() -> u32 {
    FORMAT
}
fn yes() -> bool {
    true
}
fn six() -> u8 {
    6
}

/// A machine definition.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Machine {
    /// File format version ([`FORMAT`]).
    #[serde(default = "format_one")]
    pub format: u32,
    /// Name shown in lists.
    pub name: String,
    /// How the axes are arranged.
    #[serde(default)]
    pub kinematics: Kinematics,
    /// Travel of each axis.
    pub axes: Axes,
    /// Spindle speeds.
    pub spindle: Spindle,
    /// Fastest cutting feed (mm/min).
    pub max_feed: f64,
    /// Rapid traverse rate (mm/min), for run time estimates.
    pub rapid_rate: f64,
    /// The tool changer; `None` when tools are changed by hand.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_changer: Option<ToolChanger>,
    /// Whether the machine has flood coolant.
    #[serde(default = "yes")]
    pub coolant: bool,
    /// How many work offsets it has, from `G54` (1 to 6).
    #[serde(default = "six")]
    pub work_offsets: u8,
    /// The post file that writes its programs: a built-in post's name or a file the
    /// application resolves.
    pub post: String,
}

/// Placeholder axes shared by the built-in definitions.
fn axes(x: f64, y: f64, z: f64, home_at_max: bool) -> Axes {
    let t = |len: f64| if home_at_max { Travel { min: -len, max: 0.0 } } else { Travel { min: 0.0, max: len } };
    Axes { x: t(x), y: t(y), z: if home_at_max { t(z) } else { Travel { min: -z, max: 0.0 } } }
}

impl Machine {
    /// Names of the built-in definitions.
    pub const BUILTIN: &'static [&'static str] = &["haas-3-axis", "fanuc-3-axis", "linuxcnc-3-axis", "grbl-router"];

    /// A built-in definition by name. Their limits are placeholders: copy one and enter your
    /// machine's own figures.
    pub fn builtin(name: &str) -> Option<Machine> {
        let mill = |name: &str, post: &str| Machine {
            format: FORMAT,
            name: name.into(),
            kinematics: Kinematics::Mill3Axis,
            axes: axes(500.0, 400.0, 400.0, true),
            spindle: Spindle { min_rpm: 100.0, max_rpm: 8000.0 },
            max_feed: 10_000.0,
            rapid_rate: 15_000.0,
            tool_changer: Some(ToolChanger { pockets: 20 }),
            coolant: true,
            work_offsets: 6,
            post: post.into(),
        };
        match name.trim().to_ascii_lowercase().as_str() {
            "haas-3-axis" | "haas" => Some(mill("Haas 3-axis mill (placeholder limits)", "haas")),
            "fanuc-3-axis" | "fanuc" => Some(mill("Fanuc 3-axis mill (placeholder limits)", "fanuc")),
            "linuxcnc-3-axis" | "linuxcnc" | "rs274" => Some(Machine {
                name: "LinuxCNC 3-axis mill (placeholder limits)".into(),
                axes: axes(300.0, 200.0, 200.0, false),
                spindle: Spindle { min_rpm: 100.0, max_rpm: 6000.0 },
                max_feed: 3000.0,
                rapid_rate: 5000.0,
                tool_changer: None,
                ..mill("", "rs274")
            }),
            "grbl-router" | "grbl" => Some(Machine {
                name: "Grbl router (placeholder limits)".into(),
                axes: axes(600.0, 400.0, 80.0, false),
                spindle: Spindle { min_rpm: 1000.0, max_rpm: 24_000.0 },
                max_feed: 5000.0,
                rapid_rate: 5000.0,
                tool_changer: None,
                ..mill("", "grbl")
            }),
            _ => None,
        }
    }

    /// Reads a machine definition file.
    pub fn from_json(text: &str) -> Result<Machine> {
        let m: Machine = serde_json::from_str(text).map_err(|e| PostError::Invalid(format!("the machine definition is not valid: {e}")))?;
        m.validate()?;
        Ok(m)
    }

    /// Every number is in range.
    pub fn validate(&self) -> Result<()> {
        if self.format != FORMAT {
            return invalid(format!("machine definition format {} is not known (this version reads {FORMAT})", self.format));
        }
        if self.name.len() > MAX_NAME || self.post.len() > MAX_NAME {
            return invalid(format!("a machine's name and post name are at most {MAX_NAME} bytes"));
        }
        if self.post.trim().is_empty() {
            return invalid("the machine definition names no post");
        }
        self.axes.x.validate("X")?;
        self.axes.y.validate("Y")?;
        self.axes.z.validate("Z")?;
        let s = self.spindle;
        if !(s.min_rpm >= 0.0 && s.max_rpm > 0.0 && s.min_rpm <= s.max_rpm && s.max_rpm <= MAX_RPM) {
            return invalid(format!("the spindle needs a speed range from 0 up to at most {MAX_RPM} rev/min"));
        }
        for (rate, what) in [(self.max_feed, "fastest feed"), (self.rapid_rate, "rapid rate")] {
            if !(rate > 0.0 && rate <= MAX_RATE) {
                return invalid(format!("the machine's {what} must be above 0 and at most {MAX_RATE} mm/min"));
            }
        }
        if self.tool_changer.is_some_and(|t| t.pockets == 0) {
            return invalid("a tool changer has at least one pocket");
        }
        if !(1..=6).contains(&self.work_offsets) {
            return invalid("a machine has 1 to 6 work offsets (G54 to G59)");
        }
        Ok(())
    }

    /// Whether the machine can run `program`. Hard limits (spindle speed, tool numbers, work
    /// offsets, the size of the work against the travel) are errors; things the controller
    /// handles on its own (a feed above the fastest, which it clamps; coolant it doesn't have)
    /// come back as warnings.
    pub fn check(&self, program: &Program) -> Result<Vec<String>> {
        self.validate()?;
        program.validate()?;
        let mut warnings = Vec::new();
        for op in &program.operations {
            let name = plain(&op.name);
            let s = self.spindle;
            if op.spindle_rpm < s.min_rpm || op.spindle_rpm > s.max_rpm {
                return Err(PostError::Machine(format!(
                    "operation `{name}` turns the spindle at {} rev/min; the machine runs {} to {} rev/min",
                    op.spindle_rpm.round(),
                    s.min_rpm.round(),
                    s.max_rpm.round()
                )));
            }
            if let Some(t) = self.tool_changer
                && op.tool.id > t.pockets
            {
                return Err(PostError::Machine(format!(
                    "operation `{name}` uses tool {}; the tool changer holds tools 1 to {}",
                    op.tool.id, t.pockets
                )));
            }
            if op.work_offset.saturating_sub(53) > self.work_offsets {
                return Err(PostError::Machine(format!(
                    "operation `{name}` uses G{}; the machine has G54 to G{}",
                    op.work_offset,
                    53 + self.work_offsets
                )));
            }
            if op.coolant && !self.coolant {
                warnings.push(format!("operation `{name}` asks for coolant, which the machine has none of"));
            }
            let fastest = op
                .path
                .moves
                .iter()
                .filter_map(|m| match *m {
                    manufacture_geom::Move::Feed { feed, .. } | manufacture_geom::Move::Arc { feed, .. } => Some(feed),
                    manufacture_geom::Move::Drill(c) => Some(c.feed),
                    _ => None,
                })
                .fold(0.0_f64, f64::max);
            if fastest > self.max_feed {
                warnings.push(format!(
                    "operation `{name}` feeds at up to {} mm/min; the machine's fastest is {} mm/min and the controller will slow it down",
                    fastest.round(),
                    self.max_feed.round()
                ));
            }
        }
        if let Some((lo, hi)) = manufacture_geom::path::extents(program.operations.iter().map(|op| &op.path)) {
            let span = hi - lo;
            for (len, travel, axis) in [(span.x, self.axes.x, "X"), (span.y, self.axes.y, "Y"), (span.z, self.axes.z, "Z")] {
                if len > travel.length() + 1e-9 {
                    return Err(PostError::Machine(format!(
                        "the program moves {len:.1} mm in {axis}; the machine travels {:.1} mm",
                        travel.length()
                    )));
                }
            }
        }
        Ok(warnings)
    }

    /// Estimated run time of `program` on this machine (minutes): feeds at their rates, rapids
    /// at the rapid rate, dwells; tool changes not counted.
    pub fn minutes(&self, program: &Program) -> f64 {
        program
            .operations
            .iter()
            .filter_map(|op| op.path.moves.iter().find_map(manufacture_geom::Move::target).map(|start| op.path.stats(start, self.rapid_rate).minutes))
            .sum()
    }
}
