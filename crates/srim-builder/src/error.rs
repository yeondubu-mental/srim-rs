use std::fmt;

/// Why a choice cannot be turned into an input file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuildError {
    /// The JSON text is malformed. Line and column count from 1.
    Json { line: usize, column: usize, message: String },
    /// A choice is missing, out of range or contradictory, or SRIM would
    /// misread the file it gives.
    Invalid(String),
    /// SRIM accepts the choice, but what it writes is not reconstructed.
    Unsupported(String),
}

pub type Result<T> = std::result::Result<T, BuildError>;

pub(crate) fn invalid(message: impl Into<String>) -> BuildError {
    BuildError::Invalid(message.into())
}

pub(crate) fn unsupported(message: impl Into<String>) -> BuildError {
    BuildError::Unsupported(message.into())
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BuildError::Json { line, column, message } => write!(f, "JSON line {line}, column {column}: {message}"),
            BuildError::Invalid(message) => f.write_str(message),
            BuildError::Unsupported(message) => write!(f, "unsupported: {message}"),
        }
    }
}

impl std::error::Error for BuildError {}

impl From<srim_io::Error> for BuildError {
    fn from(e: srim_io::Error) -> Self {
        match e {
            srim_io::Error::Unsupported(message) => BuildError::Unsupported(message),
            e => BuildError::Invalid(e.to_string()),
        }
    }
}
