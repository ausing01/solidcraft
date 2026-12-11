//! SolidCraft Manufacture's tool catalogue: tool makers' published tool library files, read and
//! merged into one catalogue with one entry per maker and catalogue number (EDP).
//!
//! Four readers, each taking the file's text:
//! - [`read_etl`]: an ESPRIT technology library (`.etl`), the master;
//! - [`read_nx`]: an NX tool library (`.dat`);
//! - [`read_fusion`]: a Fusion tool library (`.json`);
//! - [`read_gdml`]: an ESPRIT TNG library (`.gdml`), outlines only.
//!
//! [`Catalogue`] merges what they read ([`Catalogue::build`]): ESPRIT outranks NX, which outranks
//! Fusion; a lower-ranked value only fills an empty field, and every value two sources disagree on
//! is recorded. Reading order does not matter.
//!
//! Units are millimetres and degrees. Every input is hostile: sizes are capped, every number is
//! checked, and a bad tool is skipped with a reason while the rest of the file is read. There is no
//! cutting data here (speeds and feeds): none of these formats carries real values.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable, clippy::indexing_slicing)]

mod description;
mod etl;
mod fusion;
mod gdml;
mod json;
mod merge;
mod nx;
mod xml;

pub use description::Description;
pub use etl::read_etl;
pub use fusion::read_fusion;
pub use gdml::{ToolOutline, read_gdml};
pub use merge::{Built, Catalogue, Disagreement, maker_key};
pub use nx::read_nx;

/// The largest file text a reader takes, in bytes.
pub const MAX_TEXT: usize = 512 * 1024 * 1024;
/// The most tools (or outlines) one file may hold.
pub const MAX_TOOLS_PER_FILE: usize = 1_000_000;
/// The most tools a catalogue takes, over all its files.
pub const MAX_CATALOGUE: usize = 5_000_000;
/// The longest length any tool may have: 10 m, in millimetres.
pub const MAX_LENGTH: f64 = 10_000.0;
/// The longest EDP, in characters.
pub const MAX_EDP: usize = 64;
/// Millimetres in an inch.
pub const MM_PER_INCH: f64 = 25.4;

/// A file a reader refuses as a whole (too large, not the format, or broken beyond reading).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogError(pub String);

impl std::fmt::Display for CatalogError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for CatalogError {}

/// `Err(CatalogError)` with a message.
pub(crate) fn refuse<T>(msg: impl Into<String>) -> Result<T, CatalogError> {
    Err(CatalogError(msg.into()))
}

/// Refuses text over [`MAX_TEXT`].
pub(crate) fn check_size(text: &str) -> Result<(), CatalogError> {
    if text.len() > MAX_TEXT {
        return refuse(format!("the file is {} bytes; the most a tool library may be is {MAX_TEXT}", text.len()));
    }
    Ok(())
}

/// What one reader made of one file: the items it read, and the ones it skipped and why.
#[derive(Debug, Clone, PartialEq)]
pub struct Read<T> {
    pub items: Vec<T>,
    pub skipped: Vec<Skipped>,
    /// Rows skipped because their EDP repeats an earlier row of the same file (NX), as read: the
    /// catalogue records where they disagree with the row that stands.
    pub repeats: Vec<T>,
}

impl<T> Default for Read<T> {
    fn default() -> Self {
        Read { items: Vec::new(), skipped: Vec::new(), repeats: Vec::new() }
    }
}

/// One tool a reader skipped: where it was (a line, or a position in the file's list, from 1),
/// its EDP when known, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    pub at: usize,
    pub edp: Option<String>,
    pub reason: String,
}

/// The formats, highest rank first ([`Source::rank`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Source {
    /// ESPRIT technology library (`.etl`), the master.
    Esprit,
    /// NX tool library (`.dat`).
    Nx,
    /// Fusion tool library (`.json`).
    Fusion,
    /// ESPRIT TNG library (`.gdml`): outlines only.
    Gdml,
}

impl Source {
    /// 0 is the highest rank.
    pub fn rank(self) -> u8 {
        match self {
            Source::Esprit => 0,
            Source::Nx => 1,
            Source::Fusion => 2,
            Source::Gdml => 3,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Source::Esprit => "esprit",
            Source::Nx => "nx",
            Source::Fusion => "fusion",
            Source::Gdml => "gdml",
        }
    }
}

/// The units a tool was listed in. Every value here is stored in millimetres either way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Units {
    Inch,
    Mm,
}

impl Units {
    /// Millimetres per unit.
    pub fn scale(self) -> f64 {
        match self {
            Units::Inch => MM_PER_INCH,
            Units::Mm => 1.0,
        }
    }
}

/// What kind of cutter a tool is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Flat,
    Ball,
    /// Bull nose.
    CornerRadius,
    CornerChamfer,
    TaperedFlat,
    TaperedBall,
    TaperedCornerRadius,
    ChamferMill,
    SpotDrill,
    Drill,
    LensBarrel,
    OvalBarrel,
    TaperBarrel,
    Other,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Flat => "flat",
            Kind::Ball => "ball",
            Kind::CornerRadius => "corner_radius",
            Kind::CornerChamfer => "corner_chamfer",
            Kind::TaperedFlat => "tapered_flat",
            Kind::TaperedBall => "tapered_ball",
            Kind::TaperedCornerRadius => "tapered_corner_radius",
            Kind::ChamferMill => "chamfer_mill",
            Kind::SpotDrill => "spot_drill",
            Kind::Drill => "drill",
            Kind::LensBarrel => "lens_barrel",
            Kind::OvalBarrel => "oval_barrel",
            Kind::TaperBarrel => "taper_barrel",
            Kind::Other => "other",
        }
    }

    pub fn is_ball(self) -> bool {
        matches!(self, Kind::Ball | Kind::TaperedBall)
    }

    pub fn is_barrel(self) -> bool {
        matches!(self, Kind::LensBarrel | Kind::OvalBarrel | Kind::TaperBarrel)
    }

    pub fn is_tapered(self) -> bool {
        matches!(self, Kind::TaperedFlat | Kind::TaperedBall | Kind::TaperedCornerRadius)
    }
}

/// A circle-segment (barrel) cutter's profile, in millimetres and degrees.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Barrel {
    pub profile_radius: Option<f64>,
    pub tip_radius: Option<f64>,
    pub upper_radius: Option<f64>,
    pub profile_angle: Option<f64>,
}

impl Barrel {
    pub fn is_empty(&self) -> bool {
        self.profile_radius.is_none() && self.tip_radius.is_none() && self.upper_radius.is_none() && self.profile_angle.is_none()
    }
}

/// A point of an outline: `z` along the tool's axis from the tip, `r` from the axis (mm).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OutlinePoint {
    pub z: f64,
    pub r: f64,
}

/// One piece of an outline, from where the last one ended.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum OutlineSegment {
    Line { end: OutlinePoint },
    Arc { end: OutlinePoint, centre: OutlinePoint, clockwise: bool },
}

impl OutlineSegment {
    pub fn end(&self) -> OutlinePoint {
        match *self {
            OutlineSegment::Line { end } | OutlineSegment::Arc { end, .. } => end,
        }
    }
}

/// One revolved solid of a tool's outline: the fluted part (`cutting`), or a neck or shank.
#[derive(Debug, Clone, PartialEq)]
pub struct OutlineSolid {
    pub cutting: bool,
    pub start: OutlinePoint,
    pub segments: Vec<OutlineSegment>,
}

impl OutlineSolid {
    /// The largest distance from the axis of its start and segment ends.
    pub fn widest(&self) -> f64 {
        self.segments.iter().map(|s| s.end().r).fold(self.start.r, f64::max)
    }
}

/// One catalogue entry: one tool, in millimetres and degrees.
#[derive(Debug, Clone, PartialEq)]
pub struct CatalogTool {
    pub maker: String,
    pub edp: String,
    /// The maker's description line, as written.
    pub description: String,
    /// The file's family, such as "Aluminum".
    pub group: String,
    pub kind: Kind,
    /// The units the tool was listed in.
    pub units: Units,
    /// The cutting diameter (for a tapered ball, the ball's).
    pub diameter: f64,
    pub corner_radius: Option<f64>,
    pub chamfer_leg: Option<f64>,
    pub tip_diameter: Option<f64>,
    pub flutes: Option<u32>,
    pub length_of_cut: Option<f64>,
    /// Necked tools only: from the tip to where the neck meets the shank.
    pub reach: Option<f64>,
    pub neck_diameter: Option<f64>,
    pub overall_length: Option<f64>,
    pub shank_diameter: Option<f64>,
    /// Per side.
    pub taper_angle: Option<f64>,
    pub included_angle: Option<f64>,
    pub helix_angle: Option<f64>,
    pub coating: Option<String>,
    pub barrel: Barrel,
    pub product_link: Option<String>,
    pub outline: Vec<OutlineSolid>,
    /// The formats that contributed, highest rank first.
    pub sources: Vec<Source>,
}

impl CatalogTool {
    /// An entry with only its identity and diameter.
    pub fn new(maker: &str, edp: &str, kind: Kind, units: Units, diameter: f64, source: Source) -> Self {
        CatalogTool {
            maker: maker.to_string(),
            edp: edp.to_string(),
            description: String::new(),
            group: String::new(),
            kind,
            units,
            diameter,
            corner_radius: None,
            chamfer_leg: None,
            tip_diameter: None,
            flutes: None,
            length_of_cut: None,
            reach: None,
            neck_diameter: None,
            overall_length: None,
            shank_diameter: None,
            taper_angle: None,
            included_angle: None,
            helix_angle: None,
            coating: None,
            barrel: Barrel::default(),
            product_link: None,
            outline: Vec::new(),
            sources: vec![source],
        }
    }

    /// The catalogue's checks: `Err` names the first one this entry fails.
    pub fn check(&self) -> Result<(), String> {
        let edp = self.edp.trim();
        if edp.is_empty() {
            return Err("it has no EDP".into());
        }
        if edp.chars().count() > MAX_EDP {
            return Err(format!("its EDP is longer than {MAX_EDP} characters"));
        }
        positive(self.diameter, "diameter")?;
        let lengths = [
            (self.corner_radius, "corner radius", false),
            (self.chamfer_leg, "chamfer leg", false),
            (self.tip_diameter, "tip diameter", false),
            (self.length_of_cut, "length of cut", true),
            (self.reach, "reach", true),
            (self.neck_diameter, "neck diameter", false),
            (self.overall_length, "overall length", true),
            (self.shank_diameter, "shank diameter", true),
            (self.barrel.profile_radius, "barrel profile radius", false),
            (self.barrel.tip_radius, "barrel tip radius", false),
            (self.barrel.upper_radius, "barrel upper radius", false),
        ];
        for (value, what, above_zero) in lengths {
            if let Some(v) = value {
                if above_zero { positive(v, what)? } else { length(v, what)? }
            }
        }
        angle(self.taper_angle, "taper angle", 90.0)?;
        angle(self.helix_angle, "helix angle", 90.0)?;
        angle(self.included_angle, "included angle", 180.0)?;
        angle(self.barrel.profile_angle, "barrel profile angle", 180.0)?;
        if let Some(r) = self.corner_radius
            && r > self.diameter / 2.0 + 1e-9
        {
            return Err(format!("its corner radius {r} mm is more than half its diameter {} mm", self.diameter));
        }
        if let Some(n) = self.flutes
            && !(1..=64).contains(&n)
        {
            return Err(format!("its flute count {n} is not 1 to 64"));
        }
        for solid in &self.outline {
            let points = std::iter::once(solid.start).chain(solid.segments.iter().flat_map(|s| match *s {
                OutlineSegment::Line { end } => [end, end],
                OutlineSegment::Arc { end, centre, .. } => [end, centre],
            }));
            for p in points {
                if !(p.z.is_finite() && p.r.is_finite() && p.z.abs() <= MAX_LENGTH && p.r.abs() <= MAX_LENGTH) {
                    return Err("its outline has a point that is not a number or is further than 10 m".into());
                }
            }
        }
        Ok(())
    }
}

/// A length: finite, at least 0 and at most 10 m.
fn length(v: f64, what: &str) -> Result<(), String> {
    if !(v.is_finite() && (0.0..=MAX_LENGTH).contains(&v)) {
        return Err(format!("its {what} ({v} mm) is not a length from 0 to 10 m"));
    }
    Ok(())
}

/// A length above 0 and at most 10 m.
fn positive(v: f64, what: &str) -> Result<(), String> {
    length(v, what)?;
    if !(v > 0.0) {
        return Err(format!("its {what} must be above 0"));
    }
    Ok(())
}

fn angle(v: Option<f64>, what: &str, most: f64) -> Result<(), String> {
    if let Some(a) = v
        && !(a.is_finite() && (0.0..=most).contains(&a))
    {
        return Err(format!("its {what} ({a}°) is not from 0 to {most}°"));
    }
    Ok(())
}

/// A number field's text: `Ok(None)` when empty, `Err` when it is not a finite number.
pub(crate) fn number(text: &str, what: &str) -> Result<Option<f64>, String> {
    let t = text.trim();
    if t.is_empty() {
        return Ok(None);
    }
    match t.parse::<f64>() {
        Ok(v) if v.is_finite() => Ok(Some(v)),
        _ => Err(format!("its {what} \"{}\" is not a number", short(t))),
    }
}

/// An optional value where 0 means "not given".
pub(crate) fn given(v: Option<f64>) -> Option<f64> {
    v.filter(|x| *x != 0.0)
}

/// A flute count: a whole number, 0 meaning not given.
pub(crate) fn flute_count(v: Option<f64>) -> Result<Option<u32>, String> {
    match given(v) {
        None => Ok(None),
        Some(n) if n.fract() == 0.0 && (1.0..=64.0).contains(&n) => Ok(Some(n as u32)),
        Some(n) => Err(format!("its flute count {n} is not a whole number from 1 to 64")),
    }
}

/// At most 40 characters of `t`, for messages.
pub(crate) fn short(t: &str) -> String {
    let mut s: String = t.chars().take(40).collect();
    if t.chars().count() > 40 {
        s.push('…');
    }
    s
}

#[cfg(test)]
mod tests;
