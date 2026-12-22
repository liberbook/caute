//! Errors a use case can end with.

use std::fmt;

/// Why an action did not happen. The text is meant for the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppError {
    /// A rule of the domain forbids it (not your message, role too low, ...).
    NotAllowed(String),
    /// The thing acted on no longer exists.
    NotFound(String),
    /// The chat core refused or failed.
    Core(String),
    /// A local file or the system could not be used.
    Io(String),
    /// Not available in this program or with this version of the core.
    Unsupported(String),
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAllowed(text) | Self::Core(text) | Self::Io(text) => f.write_str(text),
            Self::NotFound(what) => write!(f, "{what} was not found"),
            Self::Unsupported(what) => write!(f, "{what} is not supported"),
        }
    }
}

impl std::error::Error for AppError {}

pub type Result<T> = std::result::Result<T, AppError>;
