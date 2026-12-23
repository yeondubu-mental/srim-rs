//! `srim/x87_round.py`: R8 Variant arithmetic with p64-then-R8 rounding.
//!
//! `add`, `sub`, `mul`, `div`, `sqrt` and `sum_squares` are the operations of
//! [`crate::raw`]. Where Python raises (zero divisor, negative root, overflow of
//! an exact fraction) these return the x87 infinity or NaN instead.

use crate::F80;

pub use crate::raw::{add, div, mul, sqrt, sub, sum_squares};

/// The exact value `±numerator / denominator * 2^exponent` rounded to the register.
///
/// Returns `None` for a zero denominator.
pub fn p64(negative: bool, numerator: u128, denominator: u128, exponent: i32) -> Option<F80> {
    if denominator == 0 {
        return None;
    }
    let sign = u16::from(negative) << 15;
    if numerator == 0 {
        return Some(F80::ZERO);
    }
    let (ln, ld) = (numerator.leading_zeros(), denominator.leading_zeros());
    let (mut rem, d) = (numerator << ln, denominator << ld);
    let mut scale = i64::from(ld) - i64::from(ln) + i64::from(exponent);
    // Restoring division; `rem < 2 * d` on entry, tracked with an explicit carry bit.
    let mut carry = false;
    if rem < d {
        carry = rem >> 127 != 0;
        rem <<= 1;
        scale -= 1;
    }
    let mut q = 0u64;
    for i in 0..64 {
        let bit = carry || rem >= d;
        if bit {
            rem = rem.wrapping_sub(d);
        }
        q = q << 1 | u64::from(bit);
        if i < 63 {
            carry = rem >> 127 != 0;
            rem <<= 1;
        }
    }
    // Round from the exact remainder: compare 2 * rem with d.
    let up = rem > d - rem || (rem == d - rem && q & 1 == 1);
    let (q, over) = q.overflowing_add(u64::from(up));
    let (q, scale) = if over { (1 << 63, scale + 1) } else { (q, scale) };
    let unit = F80::from_parts(sign | 16383, q);
    Some(unit.scale(scale.clamp(-40000, 40000) as i32))
}

/// [`p64`] followed by the R8 store.
#[inline]
pub fn round_p64(negative: bool, numerator: u128, denominator: u128, exponent: i32) -> Option<f64> {
    p64(negative, numerator, denominator, exponent).map(F80::to_f64)
}
