use srim_sr::SrError;
use srim_x87::X87Error;
use std::fmt;

pub type Result<T> = std::result::Result<T, TrimError>;

#[derive(Debug, Clone, PartialEq)]
pub enum TrimError {
    /// A VB run-time error: TRIM shows its box and stops. Files written so far are kept.
    Runtime(u16, &'static str),
    /// TRIM runs on without an end or a message.
    NonTermination,
    /// Invalid input or a request outside the reproduced range.
    Input(String),
    /// A formula left its domain; the original's behavior there is not known.
    Domain(String),
    Io(String),
}

pub(crate) const OVERFLOW: TrimError = TrimError::Runtime(6, "Overflow");
pub(crate) const SUBSCRIPT: TrimError = TrimError::Runtime(9, "Subscript out of range");
pub(crate) const DIVISION_BY_ZERO: TrimError = TrimError::Runtime(11, "Division by zero");
pub(crate) const TYPE_MISMATCH: TrimError = TrimError::Runtime(13, "Type mismatch");
pub(crate) const BAD_FILE: TrimError = TrimError::Runtime(52, "Bad file name or number");
pub(crate) const END_OF_FILE: TrimError = TrimError::Runtime(62, "Input past end of file");
pub(crate) const INVALID_NULL: TrimError = TrimError::Runtime(94, "Invalid use of Null");
pub(crate) const INVALID_CALL: TrimError = TrimError::Runtime(5, "Invalid procedure call or argument");

impl TrimError {
    /// The VB run-time error number.
    pub fn code(&self) -> Option<u16> {
        if let TrimError::Runtime(code, _) = self { Some(*code) } else { None }
    }

    pub(crate) fn input(text: impl Into<String>) -> Self {
        TrimError::Input(text.into())
    }
}

impl fmt::Display for TrimError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TrimError::Runtime(code, text) => write!(f, "Run-time error '{code}': {text}"),
            TrimError::NonTermination => {
                f.write_str("TRIM loops without end: an ion turns back in a plot window whose Xmin lies above Xmax")
            }
            TrimError::Input(t) | TrimError::Io(t) => f.write_str(t),
            TrimError::Domain(t) => write!(f, "calculation outside its domain: {t}"),
        }
    }
}

impl std::error::Error for TrimError {}

impl From<X87Error> for TrimError {
    fn from(e: X87Error) -> Self {
        TrimError::Domain(e.to_string())
    }
}

impl From<SrError> for TrimError {
    fn from(e: SrError) -> Self {
        match e {
            SrError::InvalidProcedureCall(_) => INVALID_CALL,
            SrError::Overflow(_) => OVERFLOW,
            SrError::DivisionByZero(_) => DIVISION_BY_ZERO,
            e => TrimError::Domain(e.to_string()),
        }
    }
}

impl From<srim_io::Error> for TrimError {
    fn from(e: srim_io::Error) -> Self {
        match e {
            srim_io::Error::Runtime(code, text) => TrimError::Runtime(code, text),
            srim_io::Error::Io(_, text) => TrimError::Io(text),
            e => TrimError::Input(e.to_string()),
        }
    }
}

impl From<std::io::Error> for TrimError {
    fn from(e: std::io::Error) -> Self {
        TrimError::Io(e.to_string())
    }
}
