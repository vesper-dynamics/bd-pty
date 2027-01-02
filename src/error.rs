//! Failures to start, size or observe a PTY session.
use std::{fmt, io, path::PathBuf};

/// Why a PTY session operation failed.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// The shell or command does not exist.
    NotFound {
        /// Program that was requested.
        program: PathBuf,
    },
    /// The shell or command may not be executed.
    Denied {
        /// Program that was requested.
        program: PathBuf,
    },
    /// The child is not reading, and too much input already waits for it.
    InputFull,
    /// The system refused a PTY or process operation.
    Io {
        /// What was being attempted.
        action: &'static str,
        /// Underlying system error.
        source: io::Error,
    },
}

impl Error {
    /// Attach the attempted action to a system error.
    pub(crate) fn io(action: &'static str) -> impl FnOnce(io::Error) -> Self {
        move |source| Self::Io { action, source }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound { program } => write!(f, "{} was not found", program.display()),
            Self::Denied { program } => {
                write!(f, "{} may not be executed", program.display())
            }
            Self::InputFull => f.write_str("the program is not reading its input"),
            Self::Io { action, source } => write!(f, "could not {action}: {source}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::NotFound { .. } | Self::Denied { .. } | Self::InputFull => None,
        }
    }
}
