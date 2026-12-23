use core::fmt;

/// Why an operation was rejected.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum X87Error {
    /// An operand was infinite or NaN.
    NonFiniteOperand,
    /// Finite operands outside the operation's domain.
    Domain,
    /// The stored result was infinite.
    Overflow,
    /// The stored result was NaN.
    Invalid,
}

impl fmt::Display for X87Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            X87Error::NonFiniteOperand => "x87 operands must be finite",
            X87Error::Domain => "x87 operand outside the operation's domain",
            X87Error::Overflow => "x87 operation overflowed",
            X87Error::Invalid => "x87 operation returned NaN",
        })
    }
}

impl std::error::Error for X87Error {}

pub type Result<T> = core::result::Result<T, X87Error>;

/// Reject a non-finite result.
#[inline(always)]
pub fn finite(value: f64) -> Result<f64> {
    if value.is_finite() {
        Ok(value)
    } else if value.is_nan() {
        Err(X87Error::Invalid)
    } else {
        Err(X87Error::Overflow)
    }
}

#[inline(always)]
pub(crate) fn operands(values: &[f64]) -> Result<()> {
    if values.iter().all(|v| v.is_finite()) {
        Ok(())
    } else {
        Err(X87Error::NonFiniteOperand)
    }
}

#[inline(always)]
pub(crate) fn require(condition: bool) -> Result<()> {
    if condition {
        Ok(())
    } else {
        Err(X87Error::Domain)
    }
}
