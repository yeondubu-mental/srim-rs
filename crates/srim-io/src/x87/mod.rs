//! The x87 operations the distribution writers need: 64-bit significands,
//! round to nearest even, finite operands only.
//!
//! This is a private subset of the `srim-x87` crate, so that `srim-io` has no
//! dependencies. Results outside the normal register range are not modelled.

mod tables;

use std::cmp::Ordering;
use std::ops::{Add, Div, Mul, Neg, Sub};
use tables::*;

const TOP: u64 = 1 << 63;
const BIAS: i32 = 16383;

/// `(-1)^negative * sig * 2^(exp - 63)`; zero has `sig == 0`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct F80 {
    negative: bool,
    exp: i32,
    sig: u64,
}

/// `v` shifted right by `n`, with the lost bits collected in bit 0.
fn shr_jam(v: u128, n: u32) -> u128 {
    match n {
        0 => v,
        1..=127 => (v >> n) | u128::from(v << (128 - n) != 0),
        _ => u128::from(v != 0),
    }
}

/// Round `m` (bit 0 sticky) to 64 bits; `exp` belongs to bit 127.
fn round(negative: bool, exp: i32, m: u128) -> F80 {
    if m == 0 {
        return F80::ZERO;
    }
    let lz = m.leading_zeros();
    let (m, exp) = (m << lz, exp - lz as i32);
    let (hi, lo) = ((m >> 64) as u64, m as u64);
    let (sig, carry) = hi.overflowing_add(u64::from(lo > TOP || (lo == TOP && hi & 1 == 1)));
    F80 { negative, exp: exp + i32::from(carry), sig: if carry { TOP } else { sig } }
}

impl F80 {
    pub const ZERO: F80 = F80 { negative: false, exp: 0, sig: 0 };
    pub const ONE: F80 = F80 { negative: false, exp: 0, sig: TOP };

    /// From the sign/exponent and significand words of the 80-bit encoding.
    const fn from_parts(se: u16, sig: u64) -> F80 {
        F80 { negative: se >> 15 != 0, exp: (se & 0x7fff) as i32 - BIAS, sig }
    }

    pub fn from_i32(v: i32) -> F80 {
        F80::from(f64::from(v))
    }

    fn abs(self) -> F80 {
        F80 { negative: false, ..self }
    }

    fn scale(self, n: i32) -> F80 {
        F80 { exp: self.exp + n, ..self }
    }

    /// Nearest integer (ties to even) of a magnitude below 2^31.
    fn round_even(self) -> i32 {
        if self.sig == 0 || self.exp < -1 {
            return 0;
        }
        let fixed = u128::from(self.sig) << (self.exp + 1);
        let (int, frac) = ((fixed >> 64) as i64, fixed as u64);
        let r = int + i64::from(frac > TOP || (frac == TOP && int & 1 == 1));
        (if self.negative { -r } else { r }) as i32
    }

    /// Significand rounded to `bits`, as an integer times `2^(exp - bits + 1)`.
    /// Exponents below `min` lose bits (gradual underflow).
    fn store(self, bits: i32, min: i32) -> f64 {
        if self.sig == 0 {
            return if self.negative { -0.0 } else { 0.0 };
        }
        let exp = self.exp.max(min);
        let m = shr_jam(u128::from(self.sig) << 63, (64 - bits + exp - self.exp) as u32);
        let (head, rest) = ((m >> 63) as u64, m as u64 & (TOP - 1));
        let half = 1 << 62;
        let head = head + u64::from(rest > half || (rest == half && head & 1 == 1));
        // `head` has at most 53 bits, so both products are exact or overflow.
        let scale = exp - bits + 1;
        let low = scale.max(-1022);
        let v = head as f64 * power_of_two(low) * power_of_two(scale - low);
        if self.negative { -v } else { v }
    }

    /// `fstp m64`
    pub fn to_f64(self) -> f64 {
        self.store(53, -1022)
    }

    /// `fstp m32`; infinite on overflow.
    pub fn to_f32(self) -> f32 {
        self.store(24, -126) as f32
    }

    /// `fsqrt` of a value that is not negative.
    pub fn sqrt(self) -> F80 {
        if self.sig == 0 {
            return self;
        }
        // n in [2^126, 2^128): the integer root has exactly 64 bits.
        let n = u128::from(self.sig) << if self.exp & 1 != 0 { 64 } else { 63 };
        let (mut root, mut rem) = (0u128, 0u128);
        for i in (0..64).rev() {
            rem = rem << 2 | (n >> (2 * i) & 3);
            root <<= 1;
            if rem > root << 1 {
                rem -= root << 1 | 1;
                root |= 1;
            }
        }
        // The remaining fraction exceeds 1/2 exactly when rem > root.
        let tail = if rem == 0 { 0 } else if rem > root { TOP | 1 } else { 1 };
        round(false, self.exp >> 1, root << 64 | u128::from(tail))
    }

    /// `self * b + c`: exact, rounded to 113 bits and then to 64, as the
    /// reference kernels compute it.
    fn fma(self, b: F80, c: F80) -> F80 {
        let p = u128::from(self.sig) * u128::from(b.sig);
        let negative = self.negative != b.negative;
        if p == 0 {
            return c;
        }
        let lz = p.leading_zeros();
        let (p, pe) = (p << lz, self.exp + b.exp + 1 - lz as i32);
        let z = u128::from(c.sig) << 64;
        let c_first = z != 0 && (c.exp, z) > (pe, p);
        let (sign, exp, big, small, diff) = if c_first {
            (c.negative, c.exp, z, p, c.exp - pe)
        } else {
            (negative, pe, p, z, if z == 0 { 0 } else { pe - c.exp })
        };
        // 256-bit sum with one headroom bit and a sticky lowest bit.
        let (bh, bl) = (big >> 1, big << 127);
        let (sh, sl) = match diff as u32 + 1 {
            n @ 1..=127 => (small >> n, small << (128 - n)),
            n => (0, shr_jam(small, n - 128)),
        };
        let (mut hi, mut lo) = if negative == c.negative {
            let (l, carry) = bl.overflowing_add(sl);
            (bh + sh + u128::from(carry), l)
        } else {
            let (l, borrow) = bl.overflowing_sub(sl);
            (bh - sh - u128::from(borrow), l)
        };
        let mut exp = exp + 1;
        if hi == 0 {
            (hi, lo, exp) = (lo, 0, exp - 128);
        }
        if hi == 0 {
            return F80::ZERO;
        }
        let lz = hi.leading_zeros();
        if lz != 0 {
            hi = hi << lz | lo >> (128 - lz);
            lo <<= lz;
        }
        let head = hi >> 15;
        let rest = hi & 0x7fff;
        let head = head + u128::from(rest > 0x4000 || (rest == 0x4000 && (lo != 0 || head & 1 == 1)));
        // `head` has 113 bits, or 114 after a carry.
        round(sign, exp - lz as i32 + 1, head << 14)
    }
}

fn power_of_two(e: i32) -> f64 {
    if e < -1022 {
        // Only reached with an exact subnormal result.
        return f64::from_bits(1u64.checked_shl((e + 1074).max(0) as u32).unwrap_or(0));
    }
    if e > 1023 { f64::INFINITY } else { f64::from_bits(((e + 1023) as u64) << 52) }
}

impl From<f64> for F80 {
    /// `fld m64` of a finite value.
    fn from(v: f64) -> F80 {
        let bits = v.to_bits();
        let e = (bits >> 52) as i32 & 0x7ff;
        let frac = bits << 11 & (TOP - 1);
        let negative = v.is_sign_negative();
        if e != 0 {
            return F80 { negative, exp: e - 1023, sig: TOP | frac };
        }
        let lz = frac.leading_zeros();
        if frac == 0 { F80 { negative, ..F80::ZERO } } else { F80 { negative, exp: -1022 - lz as i32, sig: frac << lz } }
    }
}

impl Neg for F80 {
    type Output = F80;
    fn neg(self) -> F80 {
        F80 { negative: !self.negative, ..self }
    }
}

impl Add for F80 {
    type Output = F80;
    fn add(self, b: F80) -> F80 {
        if self.sig == 0 || b.sig == 0 {
            let both_negative = self.negative && b.negative;
            return match (self.sig, b.sig) {
                (0, 0) => F80 { negative: both_negative, ..F80::ZERO },
                (0, _) => b,
                _ => self,
            };
        }
        let (x, y) = if (self.exp, self.sig) >= (b.exp, b.sig) { (self, b) } else { (b, self) };
        let big = u128::from(x.sig) << 63;
        let small = shr_jam(u128::from(y.sig) << 63, (x.exp - y.exp) as u32);
        round(x.negative, x.exp + 1, if x.negative == y.negative { big + small } else { big - small })
    }
}

impl Sub for F80 {
    type Output = F80;
    fn sub(self, b: F80) -> F80 {
        self + -b
    }
}

impl Mul for F80 {
    type Output = F80;
    fn mul(self, b: F80) -> F80 {
        let negative = self.negative != b.negative;
        F80 { negative, ..round(negative, self.exp + b.exp + 1, u128::from(self.sig) * u128::from(b.sig)) }
    }
}

impl Div for F80 {
    type Output = F80;
    /// The divisor must not be zero.
    fn div(self, b: F80) -> F80 {
        let negative = self.negative != b.negative;
        let less = self.sig < b.sig;
        let n = u128::from(self.sig) << if less { 64 } else { 63 };
        let d = u128::from(b.sig);
        let (q, r) = (n / d, n % d);
        let tail = match (2 * r).cmp(&d) {
            _ if r == 0 => 0,
            Ordering::Less => 1,
            Ordering::Equal => TOP,
            Ordering::Greater => TOP | 1,
        };
        F80 { negative, ..round(negative, self.exp - b.exp - i32::from(less), q << 64 | u128::from(tail)) }
    }
}

fn horner(coefficients: &[F80], x: F80) -> F80 {
    coefficients[1..].iter().fold(coefficients[0], |result, c| result.fma(x, *c))
}

/// `fyl2x`: `multiplier * log2(value)` for a positive value.
fn fyl2x(value: f64, multiplier: F80) -> F80 {
    let value = F80::from(value);
    let mantissa = F80 { exp: 0, ..value };
    let index = ((value.sig & (TOP - 1)) + (1 << 55)) >> 56;
    let exponent = value.exp + i32::from(index >= 64);
    let (reciprocal, correction) = LOG_CELLS[index as usize];
    let reduced = reciprocal.fma(mantissa, -F80::ONE);
    let squared = reduced * reduced;
    let polynomial = horner(&LOG_POLYNOMIAL, reduced);
    let (high, low);
    if exponent != 0 {
        let head = F80 { sig: correction.sig & !0xffff_ffff, ..correction };
        high = F80::from_i32(exponent) + head;
        low = reduced.fma(LOG2E, squared.fma(polynomial, correction - head));
    } else {
        high = reduced.fma(LOG2E, correction);
        let product = reciprocal * mantissa;
        let product_error = reciprocal.fma(mantissa, -product);
        let reduced_tail = ((product - F80::ONE) - reduced) + product_error;
        let sum_tail = reduced.fma(LOG2E, correction - high);
        let linear = reduced.fma(LOG2E_TAIL, reduced_tail.fma(LOG2E, sum_tail));
        low = squared.fma(polynomial, linear);
    }
    multiplier.fma(high, multiplier * low)
}

/// `__vbaPowerR8` with an R8 store, for finite operands and a base that is
/// positive or has an integer exponent.
pub(crate) fn power(base: f64, exponent: f64) -> f64 {
    if base == 0.0 {
        return base.powf(exponent);
    }
    let value = fyl2x(base.abs(), F80::from(exponent));
    let magnitude = if value.exp >= 11 {
        if value.negative { 0.0 } else { f64::INFINITY }
    } else {
        let integral = value.round_even();
        let fraction = value - F80::from_i32(integral);
        let size = fraction.abs();
        let grid = size.scale(7).round_even();
        let index = grid as usize;
        let factor = EXP2_FACTORS[index];
        let reduced = (size - F80::from_i32(grid).scale(-7)) + EXP2_CORRECTION[index];
        let small = reduced.fma(LN2, horner(&EXP2_POLYNOMIAL, reduced) * reduced);
        let two = factor.fma(small, factor - F80::ONE) + F80::ONE;
        let two = if fraction.negative && fraction.sig != 0 { F80::ONE / two } else { two };
        two.scale(integral).to_f64()
    };
    if base < 0.0 && exponent.abs() % 2.0 == 1.0 { -magnitude } else { magnitude }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deterministic values over a wide exponent range.
    fn values(count: usize, spread: i32) -> Vec<f64> {
        let mut s = 0x1234_5678_9abc_def1u64;
        (0..count)
            .map(|_| {
                s ^= s << 13;
                s ^= s >> 7;
                s ^= s << 17;
                let e = (s >> 40) as i32 % spread - spread / 2;
                f64::from_bits((s & 0x800f_ffff_ffff_ffff) | ((1023 + e) as u64) << 52)
            })
            .collect()
    }

    #[test]
    fn stores_and_basic_operations() {
        for v in values(200_000, 2000).into_iter().chain([0.0, -0.0, 5e-324, -1.5e-310, f64::MAX, f64::MIN_POSITIVE]) {
            assert_eq!(F80::from(v).to_f64().to_bits(), v.to_bits(), "{v:e}");
            assert_eq!(F80::from(v).to_f32().to_bits(), (v as f32).to_bits(), "{v:e}");
        }
        let v = values(200_001, 40);
        let mut double_rounded = 0;
        for w in v.windows(2) {
            let (a, b) = (w[0], w[1]);
            let (x, y) = (F80::from(a), F80::from(b));
            for (soft, hard) in [(x + y, a + b), (x - y, a - b), (x * y, a * b), (x / y, a / b), (x.abs().sqrt(), a.abs().sqrt())] {
                // Two roundings may differ from one by a unit in the last place.
                let gap = soft.to_f64().to_bits().abs_diff(hard.to_bits());
                assert!(gap <= 1, "{a:e} {b:e}");
                double_rounded += gap;
            }
        }
        assert!((1..2000).contains(&double_rounded), "{double_rounded}");
    }

    /// Written by tools/gen_distributions.py with the native x87 helper.
    #[test]
    fn powers_match_the_reference() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/power.tsv");
        let text = std::fs::read_to_string(path).unwrap();
        for line in text.lines() {
            let v: Vec<f64> = line.split('\t').map(|s| f64::from_bits(u64::from_str_radix(s, 16).unwrap())).collect();
            assert_eq!(power(v[0], v[1]).to_bits(), v[2].to_bits(), "{:e} ^ {}", v[0], v[1]);
            assert_eq!(F80::from(v[0].abs()).sqrt().to_f64().to_bits(), v[3].to_bits(), "sqrt {:e}", v[0]);
        }
        assert!(text.lines().count() >= 3000);
    }

    #[test]
    fn small_powers() {
        assert_eq!((power(3.0, 2.0), power(-2.0, 3.0), power(0.0, 2.0)), (9.0, -8.0, 0.0));
        for v in values(100_000, 60) {
            let gap = power(v, 2.0).to_bits().abs_diff((v * v).to_bits());
            assert!(gap <= 1, "{v:e}");
        }
    }
}
