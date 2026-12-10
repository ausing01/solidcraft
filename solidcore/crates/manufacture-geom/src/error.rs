//! The crate's error type. Every failure is a value: nothing here panics on hostile input.

/// What can go wrong while offsetting, planning, checking or simulating.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum GeomError {
    /// A parameter, tool or outline is not usable as given.
    #[error("{0}")]
    Invalid(String),
    /// Valid, but outside what the planner does yet.
    #[error("not supported yet: {0}")]
    Unsupported(String),
    /// The request would take more work or memory than allowed.
    #[error("too large: {0}")]
    Limit(String),
    /// A toolpath that breaks a safety rule (a rapid through material, a cut below the bottom).
    /// Planners check their own output, so this reports a defect rather than bad input.
    #[error("unsafe toolpath: {0}")]
    Unsafe(String),
}

/// The crate's result.
pub type Result<T> = std::result::Result<T, GeomError>;

/// `Err(Invalid)` with a message.
pub(crate) fn invalid<T>(msg: impl Into<String>) -> Result<T> {
    Err(GeomError::Invalid(msg.into()))
}

/// `Ok(x)` when `x` is finite, else an error naming `what`.
pub(crate) fn finite(x: f64, what: &str) -> Result<f64> {
    if x.is_finite() {
        Ok(x)
    } else {
        invalid(format!("{what} must be a finite number"))
    }
}
