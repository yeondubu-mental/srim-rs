//! VB numeric tokens and the Integer/Single/Double distinction.

use crate::text::{is_space, strip};
use crate::{Error, Result};
use std::fmt;

/// A number with the VB type it was read or stored as.
///
/// `Int` covers Integer (I2) and Long (I4); see [`VbNum::vartype`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum VbNum {
    Int(i32),
    Single(f32),
    Double(f64),
}

impl VbNum {
    pub fn as_f64(self) -> f64 {
        match self {
            VbNum::Int(v) => v.into(),
            VbNum::Single(v) => v.into(),
            VbNum::Double(v) => v,
        }
    }

    pub fn is_single(self) -> bool {
        matches!(self, VbNum::Single(_))
    }

    /// OLE type tag: 2 = I2, 3 = I4, 4 = R4, 5 = R8.
    pub fn vartype(self) -> u16 {
        match self {
            VbNum::Int(v) if i16::try_from(v).is_ok() => 2,
            VbNum::Int(_) => 3,
            VbNum::Single(_) => 4,
            VbNum::Double(_) => 5,
        }
    }

    /// Conversion to a VB Single; fails when the value overflows it.
    pub fn to_single(self) -> Result<f32> {
        let v = self.as_f64();
        let single = v as f32;
        if v.is_finite() && single.is_infinite() {
            return Err(Error::Overflow(format!("{v:e} does not fit a Single")));
        }
        Ok(single)
    }

    /// Truncation toward zero.
    pub fn trunc_i64(self) -> Result<i64> {
        match self {
            VbNum::Int(v) => Ok(v.into()),
            _ => {
                let v = self.as_f64().trunc();
                if !(-9223372036854775808.0..9223372036854775808.0).contains(&v) {
                    return Err(Error::Overflow(format!("{v:e} does not fit an integer")));
                }
                Ok(v as i64)
            }
        }
    }

    pub(crate) fn trunc_i32(self) -> Result<i32> {
        i32::try_from(self.trunc_i64()?).map_err(|_| Error::Overflow("value does not fit a Long".into()))
    }

    /// `Input #` into a Long variable: ties round to even, error 6 outside its range.
    pub(crate) fn to_long(self) -> Result<i32> {
        let v = self.as_f64().round_ties_even();
        if (-2147483648.0..=2147483647.0).contains(&v) { Ok(v as i32) } else { Err(Error::Runtime(6, "Overflow")) }
    }
}

impl From<i32> for VbNum {
    fn from(v: i32) -> Self {
        VbNum::Int(v)
    }
}
impl From<f32> for VbNum {
    fn from(v: f32) -> Self {
        VbNum::Single(v)
    }
}
impl From<f64> for VbNum {
    fn from(v: f64) -> Self {
        VbNum::Double(v)
    }
}

/// Shortest round-trip text (`10`, `0.5`, `10.0`, `1e-05`), used by the input writers.
impl fmt::Display for VbNum {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let v = match *self {
            VbNum::Int(v) => return write!(f, "{v}"),
            _ => self.as_f64(),
        };
        if !v.is_finite() {
            return f.write_str(if v.is_nan() { "nan" } else if v < 0.0 { "-inf" } else { "inf" });
        }
        let mut text = format!("{v:e}");
        // Two shortest candidates can be equally close (Singles often are);
        // take the even one, as correct rounding to that many digits does.
        let digits = text.bytes().take_while(|b| *b != b'e').filter(u8::is_ascii_digit).count();
        let even = format!("{v:.*e}", digits - 1);
        if even != text && even.parse() == Ok(v) {
            text = even;
        }
        let (mantissa, exponent) = text.split_once('e').unwrap();
        let exponent: i32 = exponent.parse().unwrap();
        if v != 0.0 && !(-4..16).contains(&exponent) {
            let sign = if exponent < 0 { '-' } else { '+' };
            return write!(f, "{mantissa}e{sign}{:02}", exponent.abs());
        }
        let places = (digits as i32 - 1 - exponent).max(1) as usize;
        write!(f, "{v:.places$}")
    }
}

/// Length of the longest `[+-]?(d+(.d*)?|.d+)([exp][+-]?d+)?` prefix, or 0.
pub(crate) fn number_prefix(b: &[u8], exponent_letters: &[u8]) -> usize {
    let digits = |mut i: usize| {
        while b.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        i
    };
    let start = usize::from(matches!(b.first(), Some(b'+' | b'-')));
    let mut end = digits(start);
    if end > start {
        if b.get(end) == Some(&b'.') {
            end = digits(end + 1);
        }
    } else if b.get(end) == Some(&b'.') && digits(end + 1) > end + 1 {
        end = digits(end + 1);
    } else {
        return 0;
    }
    if b.get(end).is_some_and(|c| exponent_letters.contains(c)) {
        let from = end + 1 + usize::from(matches!(b.get(end + 1), Some(b'+' | b'-')));
        if digits(from) > from {
            end = digits(from);
        }
    }
    end
}

/// Read one VB5 `Input #` decimal token.
///
/// Whole decimal text in the Long range gives `Int` (so does `12.0`); E
/// notation always gives `Double`. A Double is built like OLEAUT32 does it:
/// digits accumulate in binary64 and are then scaled by at most 1e10 per step.
/// The result can differ from the correctly rounded value in the last bits.
pub fn parse_vb_number(token: &str) -> Result<VbNum> {
    let token = strip(token);
    let b = token.as_bytes();
    if b.is_empty() || number_prefix(b, b"eE") != b.len() {
        return Err(Error::format(format!("unsupported VB numeric token: {token:?}")));
    }
    let negative = b[0] == b'-';
    let body = token.trim_start_matches(['+', '-']);
    let (mantissa, exponent) = match body.find(['e', 'E']) {
        Some(i) => (&body[..i], Some(&body[i + 1..])),
        None => (body, None),
    };
    let fraction = mantissa.find('.').map_or(0, |i| mantissa.len() - i - 1);
    let mut power = -(fraction as i64);
    if let Some(e) = exponent {
        let e: i64 = e.parse().map_err(|_| Error::format(format!("exponent out of range: {token:?}")))?;
        power = power.saturating_add(e);
    }
    let mut digits: Vec<u8> = mantissa.bytes().filter(|c| *c != b'.').map(|c| c - b'0').collect();
    let leading = digits.iter().take_while(|d| **d == 0).count().min(digits.len() - 1);
    digits.drain(..leading);
    while digits.len() > 1 && digits.last() == Some(&0) {
        digits.pop();
        power = power.saturating_add(1);
    }
    if digits.len() > 30 {
        return Err(Error::format("VB numeric tokens above 30 significant digits are not reproduced"));
    }
    if exponent.is_none() && power >= 0 && (digits == [0] || digits.len() as i64 + power <= 10) {
        let mut v = digits.iter().fold(0i64, |v, d| v * 10 + i64::from(*d));
        if v != 0 {
            v *= 10i64.pow(power as u32);
        }
        if let Ok(v) = i32::try_from(if negative { -v } else { v }) {
            return Ok(VbNum::Int(v));
        }
    }
    const POWERS: [f64; 11] = [1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10];
    let mut value = digits.iter().fold(0.0f64, |v, d| v * 10.0 + f64::from(*d));
    while power > 0 && value != 0.0 {
        let step = power.min(10);
        value *= POWERS[step as usize];
        power -= step;
        if value.is_infinite() {
            return Err(Error::Overflow("VB numeric token exceeds the finite R8 converter".into()));
        }
    }
    while power < 0 && value != 0.0 {
        let step = (-power).min(10);
        value /= POWERS[step as usize];
        power += step;
    }
    Ok(VbNum::Double(if negative { -value } else { value }))
}

/// Correctly rounded decimal text to binary64, with the lexical rules of the
/// reference's `float()`: outer whitespace, `_` between digits, inf and nan.
pub(crate) fn parse_f64(token: &str) -> Option<f64> {
    let token = token.trim_matches(is_space);
    if !token.contains('_') {
        return token.parse().ok();
    }
    let b = token.as_bytes();
    let digit = |i: Option<usize>| i.and_then(|i| b.get(i)).is_some_and(u8::is_ascii_digit);
    for (i, c) in b.iter().enumerate() {
        if *c == b'_' && !(digit(i.checked_sub(1)) && digit(Some(i + 1))) {
            return None;
        }
    }
    token.replace('_', "").parse().ok()
}

pub(crate) fn numbers(line: &str) -> Result<Vec<VbNum>> {
    crate::text::split(line).into_iter().map(parse_vb_number).collect()
}
