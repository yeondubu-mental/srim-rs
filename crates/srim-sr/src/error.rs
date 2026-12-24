use srim_x87::X87Error;
use std::fmt;

pub type Result<T> = std::result::Result<T, SrError>;

/// Why a calculation stopped.
///
/// The variants with a number are VB run-time errors of the original programs
/// and carry that number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SrError {
    /// 5, "Invalid procedure call": the square root of a negative lateral variance, or a
    /// logarithm that an edited SCOEF03.DAT gives an argument up to 0.
    InvalidProcedureCall(u16),
    /// 6, "Overflow".
    Overflow(u16),
    /// 9, "Subscript out of range": E-Max below the 1.1 eV entry energy.
    SubscriptOutOfRange(u16),
    /// 11, "Division by zero": SRModule calculates `1 / 0` to stop when an edited SCOEF03.DAT
    /// makes the electronic stopping of a target element negative. Zero coefficients can also
    /// be a divisor themselves.
    DivisionByZero(u16),
    /// The original keeps stepping to ever lower energies and never closes its file.
    NonTermination,
    /// The input is not a valid SR.IN calculation.
    InvalidInput(String),
    /// Valid input outside the range compared with the original programs.
    Unsupported(String),
    /// A formula left its domain; the original's behavior there is not known.
    Domain(String),
}

impl SrError {
    pub(crate) const OVERFLOW: SrError = SrError::Overflow(6);
    pub(crate) const DIVISION_BY_ZERO: SrError = SrError::DivisionByZero(11);

    /// The VB run-time error number.
    pub fn code(&self) -> Option<u16> {
        match self {
            SrError::InvalidProcedureCall(n)
            | SrError::Overflow(n)
            | SrError::SubscriptOutOfRange(n)
            | SrError::DivisionByZero(n) => Some(*n),
            _ => None,
        }
    }

    pub(crate) fn input(text: impl Into<String>) -> SrError {
        SrError::InvalidInput(text.into())
    }

    pub(crate) fn domain(text: impl Into<String>) -> SrError {
        SrError::Domain(text.into())
    }
}

impl fmt::Display for SrError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SrError::InvalidProcedureCall(n) => write!(f, "Run-time error '{n}': Invalid procedure call"),
            SrError::Overflow(n) => write!(f, "Run-time error '{n}': Overflow"),
            SrError::SubscriptOutOfRange(n) => write!(f, "Run-time error '{n}': Subscript out of range"),
            SrError::DivisionByZero(n) => write!(f, "Run-time error '{n}': Division by zero"),
            SrError::NonTermination => f.write_str("SRModule loops without exiting after reversed energy steps"),
            SrError::InvalidInput(t) => write!(f, "invalid input: {t}"),
            SrError::Unsupported(t) => write!(f, "unsupported input: {t}"),
            SrError::Domain(t) => write!(f, "calculation outside its domain: {t}"),
        }
    }
}

impl std::error::Error for SrError {}

impl From<X87Error> for SrError {
    fn from(e: X87Error) -> Self {
        match e {
            X87Error::Domain => SrError::InvalidProcedureCall(5),
            // Also `0 / 0`, and what is calculated with an overflowed value.
            _ => SrError::OVERFLOW,
        }
    }
}
