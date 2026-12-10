//! What can go wrong while posting. Every failure is a value: nothing here panics on hostile
//! input (a hand-written machine or post file, a toolpath with odd numbers).

use manufacture_geom::GeomError;

/// Why a program could not be written.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum PostError {
    /// A machine definition, post file or program is not usable as given.
    #[error("{0}")]
    Invalid(String),
    /// A line of G-code that the read-back check could not read.
    #[error("line {0}: {1}")]
    Parse(usize, String),
    /// The program asks for something the machine definition says it can't do.
    #[error("the machine can't run this program: {0}")]
    Machine(String),
    /// From the geometry core (a tool or toolpath check).
    #[error(transparent)]
    Geom(#[from] GeomError),
    /// The program as written does not follow its toolpaths closely enough.
    #[error("the written program is {deviation:.4} mm from its toolpaths, more than the {allowed:.4} mm the post's precision allows")]
    Readback {
        /// Largest distance found (mm).
        deviation: f64,
        /// Largest distance the post's precision accounts for (mm).
        allowed: f64,
    },
}

/// The crate's result.
pub type Result<T> = std::result::Result<T, PostError>;

/// `Err(Invalid)` with a message.
pub(crate) fn invalid<T>(msg: impl Into<String>) -> Result<T> {
    Err(PostError::Invalid(msg.into()))
}
