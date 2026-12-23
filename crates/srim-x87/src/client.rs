//! The contract of `srim/x87_math.py`: finite operands in, finite results out.
//!
//! This is the layer the engines should call.

use crate::error::{finite, operands, require, Result, X87Error};
use crate::{helper, raw};

pub use crate::helper::{
    axis as energy_axis, bin as energy_bin, exp as exponential, flight as free_flight,
    impact as impact_parameter, loss as electronic_loss, magic as collision_kinematics,
    position as advance_position, powchain as power_chain, scaled_difference,
};

/// VB5 power. A zero base gives 0 or 1 for non-negative exponents; a negative
/// base needs an integral exponent.
#[inline]
pub fn power(base: f64, exponent: f64) -> Result<f64> {
    operands(&[base, exponent])?;
    if base == 0.0 && exponent >= 0.0 {
        return Ok(if exponent == 0.0 { 1.0 } else { 0.0 });
    }
    if base < 0.0 {
        require(raw::floor(exponent) == exponent)?;
        let value = finite(raw::pow(-base, exponent))?;
        // From 2^53 upwards every binary64 integer is even.
        let odd = exponent.abs() < 9007199254740992.0 && exponent as i64 & 1 != 0;
        return Ok(if odd { -value } else { value });
    }
    finite(helper::pow(base, exponent)?)
}

/// COSINES; `single` selects the R4 intermediate store.
#[inline]
pub fn new_direction(v: [f64; 6], single: bool) -> Result<[f64; 4]> {
    let r = if single { helper::cosines4(v)? } else { helper::cosines(v)? };
    for x in r {
        finite(x)?;
    }
    Ok(r)
}

macro_rules! unary {
    ($($(#[$doc:meta])* $name:ident => $raw:ident;)*) => {$(
        $(#[$doc])*
        #[inline]
        pub fn $name(x: f64) -> Result<f64> {
            operands(&[x])?;
            finite(raw::$raw(x))
        }
    )*};
}
unary! {
    /// VB `Cos`.
    cos => cos;
    /// VB `Sin`.
    sin => sin;
    /// VB `Atn`.
    atan => atan;
    /// VB `Sqr`; a negative operand is [`X87Error::Invalid`].
    sqrt => sqrt;
}

/// VB `Log`; the zero pole and negative operands are [`X87Error::Domain`].
#[inline]
pub fn log(x: f64) -> Result<f64> {
    operands(&[x])?;
    require(x > 0.0)?;
    finite(raw::ln(x))
}

/// `Log(value) / divisor` with one store.
#[inline]
pub fn log_quotient(value: f64, divisor: f64) -> Result<f64> {
    operands(&[value, divisor])?;
    finite(helper::lnquot(value, divisor)?)
}

/// `Log(value) / Log(10)`.
#[inline]
pub fn log10(value: f64) -> Result<f64> {
    operands(&[value])?;
    finite(helper::log10vb(value)?)
}

macro_rules! binary {
    ($($name:ident => $raw:ident;)*) => {$(
        #[inline]
        pub fn $name(a: f64, b: f64) -> Result<f64> {
            operands(&[a, b])?;
            finite(raw::$raw(a, b))
        }
    )*};
}
binary! {
    addition => add;
    subtract => sub;
    multiply => mul;
    atan2 => atan2;
}

/// Division; a zero divisor is [`X87Error::Domain`].
#[inline]
pub fn divide(a: f64, b: f64) -> Result<f64> {
    operands(&[a, b])?;
    if b == 0.0 {
        return Err(X87Error::Domain);
    }
    finite(raw::div(a, b))
}
