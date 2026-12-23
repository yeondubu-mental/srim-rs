use std::fmt;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// Malformed or unsupported input text or bytes.
    Format(String),
    /// Numeric value outside the range of its destination type.
    Overflow(String),
    /// A VB run-time error that stops native TRIM (code, message).
    Runtime(u16, &'static str),
    /// Input outside the range validated against native SRIM.
    Unsupported(String),
    /// Bytes are not the pinned SRIM-2013 stock file.
    SourceMismatch { expected: &'static str, actual: String },
    Io(std::io::ErrorKind, String),
}

impl Error {
    pub(crate) fn format(message: impl Into<String>) -> Self {
        Error::Format(message.into())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Format(m) | Error::Overflow(m) | Error::Unsupported(m) => f.write_str(m),
            Error::Runtime(code, m) => write!(f, "Run-time error '{code}': {m}"),
            Error::SourceMismatch { expected, actual } => {
                write!(f, "expected source SHA-256 {expected}, got {actual}")
            }
            Error::Io(_, m) => f.write_str(m),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e.kind(), e.to_string())
    }
}
