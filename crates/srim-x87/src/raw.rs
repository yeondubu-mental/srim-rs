//! Infallible register-level operations: R8 operands in, one R8 store out.
//!
//! Domain faults give the same infinities and NaN bits as the ARM64 reference helper.
//! The basic operations take a host binary64 fast path only when the discarded
//! remainder proves that rounding through 64 bits cannot change the result.

use crate::tables::*;
use crate::F80;

const EXP: u64 = 0x7ff;
const FRAC: u64 = (1 << 52) - 1;
const IMPLICIT: u64 = 1 << 52;

#[inline(always)]
fn field(v: f64) -> u64 {
    v.to_bits() >> 52 & EXP
}

#[inline(always)]
fn mantissa(v: f64) -> u64 {
    v.to_bits() & FRAC | IMPLICIT
}

/// Exponent field with room for exact error terms on both sides.
#[inline(always)]
fn comfortable(e: u64) -> bool {
    e.wrapping_sub(100) < 1900
}

#[inline(always)]
pub fn add(a: f64, b: f64) -> f64 {
    let r = a + b;
    let e = field(r);
    if comfortable(e) && r.to_bits() & FRAC != 0 {
        // TwoSum: `error` is exact and at most half an ulp.
        let t = r - a;
        let error = (a - (r - t)) + (b - t);
        // 2^-10 below half an ulp; the double-rounding band is four times narrower.
        let half = f64::from_bits((e - 53) << 52);
        if error.abs() < half * (1.0 - 1.0 / 1024.0) {
            return r;
        }
    }
    add_register(a, b)
}

#[inline(never)]
fn add_register(a: f64, b: f64) -> f64 {
    (F80::from_f64(a) + F80::from_f64(b)).to_f64()
}

#[inline(always)]
pub fn sub(a: f64, b: f64) -> f64 {
    add(a, -b)
}

#[inline(always)]
pub fn mul(a: f64, b: f64) -> f64 {
    let r = a * b;
    if comfortable(field(a)) && comfortable(field(b)) && comfortable(field(r)) {
        // The 52 or 53 discarded product bits all lie in the low word. Only leading
        // twelve bits 7ff, 800 or 801 can become a midpoint after rounding to p64.
        let low = mantissa(a).wrapping_mul(mantissa(b));
        let near = |shift: u32| (low >> (shift - 12)).wrapping_sub(0x7ff) & 0xfff < 3;
        if !(near(52) | near(53)) {
            return r;
        }
    }
    mul_register(a, b)
}

#[inline(never)]
fn mul_register(a: f64, b: f64) -> f64 {
    (F80::from_f64(a) * F80::from_f64(b)).to_f64()
}

#[inline(always)]
pub fn div(a: f64, b: f64) -> f64 {
    let r = a / b;
    let (ea, eb, er) = (field(a), field(b), field(r));
    if comfortable(ea) && comfortable(eb) && comfortable(er) && r.to_bits() & FRAC != 0 {
        // a = r * b + rest * ulp, exact modulo 2^64 and |rest| <= b / 2.
        let shift = (ea + 1023 + 52).wrapping_sub(eb + er) as u32 & 63;
        let mb = mantissa(b);
        let rest = (mantissa(a) << shift).wrapping_sub(mantissa(r).wrapping_mul(mb)) as i64;
        if 2 * rest.unsigned_abs() < mb - (mb >> 10) {
            return r;
        }
    }
    div_register(a, b)
}

#[inline(never)]
fn div_register(a: f64, b: f64) -> f64 {
    (F80::from_f64(a) / F80::from_f64(b)).to_f64()
}

/// Round `v` (plus a sticky remainder) to `keep` significant bits, half to even.
/// The value stays on the same scale.
fn round_sig(v: u128, sticky: bool, keep: u32) -> u128 {
    let drop = (128 - v.leading_zeros()).saturating_sub(keep);
    if drop == 0 {
        return v;
    }
    let head = v >> drop;
    let rest = v & ((1 << drop) - 1);
    let half = 1u128 << (drop - 1);
    let up = rest > half || (rest == half && (sticky || head & 1 == 1));
    (head + u128::from(up)) << drop
}

/// The reference's binary128 Newton step from the binary64 root, then p64 and R8 rounding.
#[inline(always)]
pub fn sqrt(v: f64) -> f64 {
    if v.is_nan() {
        return f64::from_bits(v.to_bits() | 1 << 51);
    }
    if v < 0.0 {
        return f64::from_bits(0x7ff8 << 48);
    }
    let seed = v.sqrt();
    if seed == 0.0 || seed == f64::INFINITY {
        return seed;
    }
    // v = n * 2^(2k) with the root in [2^52, 2^53).
    let (m, e) = split(v);
    let n = u128::from(m) << if e & 1 == 0 { 52 } else { 53 };
    let s = mantissa(seed);
    let diff = (n as u64).wrapping_sub(s.wrapping_mul(s)) as i64;
    // |sqrt(n) - s| = |diff| / 2s; only values next to a midpoint can move.
    if diff.unsigned_abs() < s - (s >> 10) {
        return seed;
    }
    sqrt_refine(n, seed)
}

#[inline(never)]
fn sqrt_refine(n: u128, seed: f64) -> f64 {
    let s = u128::from(mantissa(seed));
    let (int, rem) = (n / s, n % s);
    let quotient = (int << 64) | ((rem << 64) / s);
    let quotient = round_sig(quotient, (rem << 64) % s != 0, 113);
    let twice = round_sig((s << 64) + quotient, false, 113);
    let root = round_sig(round_sig(twice, false, 64), false, 53) >> 65;
    // `root` may have carried to 2^53, which moves into the exponent field.
    f64::from_bits((seed.to_bits() & !FRAC) + (root as u64 - IMPLICIT))
}

/// Finite positive `v = m * 2^(e - 52)` with bit 52 of `m` set.
#[inline(always)]
fn split(v: f64) -> (u64, i32) {
    let e = field(v) as i32;
    if e != 0 {
        return (mantissa(v), e - 1023);
    }
    let m = v.to_bits() & FRAC;
    let lz = m.leading_zeros() as i32 - 11;
    (m << lz, -1022 - lz)
}

#[inline(always)]
fn horner(coefficients: &[F80], x: F80) -> F80 {
    let mut result = coefficients[0];
    for &c in &coefficients[1..] {
        result = result.fma_register(x, c);
    }
    result
}

/// `fyl2x`: `multiplier * log2(value)` left in the register.
#[inline]
pub fn fyl2x(value: f64, multiplier: F80) -> F80 {
    if value == 0.0 {
        return -F80::INFINITY * multiplier;
    }
    if value.is_nan() || value < 0.0 {
        return F80::NAN;
    }
    if value == f64::INFINITY {
        return F80::INFINITY * multiplier;
    }
    let (m, e) = split(value);
    let mantissa = F80::from_parts(0x3fff, m << 11);
    let index = ((m & FRAC) + (1 << 44)) >> 45;
    let exponent = e + i32::from(index >= 64);
    let (reciprocal, correction) = LOG_CELLS[index as usize];
    let reduced = reciprocal.fma_register(mantissa, -F80::ONE);
    let squared = reduced * reduced;
    let polynomial = horner(&LOG_POLYNOMIAL, reduced);
    let (high, low);
    if exponent != 0 {
        let head = F80::from_bits(correction.to_bits() & !0xffff_ffff);
        high = F80::from_i64(i64::from(exponent)) + head;
        low = reduced.fma_register(LOG2E, squared.fma_register(polynomial, correction - head));
    } else {
        high = reduced.fma_register(LOG2E, correction);
        let product = reciprocal * mantissa;
        let product_error = reciprocal.fma_register(mantissa, -product);
        let reduced_tail = ((product - F80::ONE) - reduced) + product_error;
        let sum_tail = reduced.fma_register(LOG2E, correction - high);
        let linear = reduced.fma_register(LOG2E_TAIL, reduced_tail.fma_register(LOG2E, sum_tail));
        low = squared.fma_register(polynomial, linear);
    }
    multiplier.fma_register(high, multiplier * low)
}

/// Natural logarithm left in the register (`fldln2; fld x; fyl2x`).
#[inline]
pub fn ln_register(value: f64) -> F80 {
    fyl2x(value, LN2)
}

/// `Log(value) / divisor` with one R8 store.
#[inline]
pub fn log_over(value: f64, divisor: f64) -> f64 {
    (ln_register(value) / F80::from_f64(divisor)).to_f64()
}

#[inline]
pub fn ln(value: f64) -> f64 {
    ln_register(value).to_f64()
}

/// VB `Log(x) / Log(10)` with an R8 `Log(10)`.
#[inline]
pub fn log10vb(value: f64) -> f64 {
    /// `ln(10.0)`; pinned by a unit test.
    const LN_10: f64 = f64::from_bits(0x4002_6bb1_bbb5_5516);
    log_over(value, LN_10)
}

/// `2^value` in the register, with the reference's cut-offs at 1025 and -1076.
#[inline]
pub fn exp2_register(value: F80) -> F80 {
    if value.is_nan() {
        return value;
    }
    if value > F80::from_parts(0x4009, 0x8020 << 48) {
        return F80::INFINITY;
    }
    if value < F80::from_parts(0xc009, 0x8680 << 48) {
        return F80::ZERO;
    }
    let integral = value.round_even_i32();
    let fraction = value - F80::from_i64(i64::from(integral));
    let size = fraction.abs();
    let grid = size.scale(7).round_even_i32();
    let index = grid as usize & 127;
    let factor = EXP2_FACTORS[index];
    let reduced = (size - F80::from_i64(i64::from(grid)).scale(-7)) + EXP2_CORRECTION[index];
    let small = reduced.fma_register(LN2, horner(&EXP2_POLYNOMIAL, reduced) * reduced);
    let minus_one = factor.fma_register(small, factor - F80::ONE);
    let two = minus_one + F80::ONE;
    let two = if fraction < F80::ZERO { F80::ONE / two } else { two };
    two.scale(integral)
}

#[inline]
pub fn exp(value: f64) -> f64 {
    exp2_register(F80::from_f64(value) * LOG2E).to_f64()
}

/// `base ^ exponent` for a positive base (`__vbaPowerR8`).
#[inline]
pub fn pow(base: f64, exponent: f64) -> f64 {
    exp2_register(fyl2x(base, F80::from_f64(exponent))).to_f64()
}

/// `R8(base ^ exponent) * factor / divisor` in registers, one R8 store.
#[inline]
pub fn powchain(base: f64, exponent: f64, factor: f64, divisor: f64) -> f64 {
    (F80::from_f64(pow(base, exponent)) * F80::from_f64(factor) / F80::from_f64(divisor)).to_f64()
}

/// `(value - offset) * scale` in registers, one R8 store.
#[inline]
pub fn scaled_difference(value: f64, offset: f64, scale: f64) -> f64 {
    ((F80::from_f64(value) - F80::from_f64(offset)) * F80::from_f64(scale)).to_f64()
}

/// `a * a + b * b` in registers, one R8 store.
#[inline]
pub fn sum_squares(a: f64, b: f64) -> f64 {
    let (a, b) = (F80::from_f64(a), F80::from_f64(b));
    (a * a + b * b).to_f64()
}

/// Reduction by the 66-bit x87 pi: (quadrant, register argument, first discarded bit).
#[inline(always)]
fn reduce(value: f64) -> (i64, F80, bool) {
    const HALF_PI: u128 = 0x3_243f_6a88_85a3_08d3; // pi/2 * 2^65
    let size = value.abs();
    if size < 0.5 {
        return (0, F80::from_f64(value), false);
    }
    let shift = field(size) as i32 - 1023 - 52 + 65;
    let fixed = u128::from(mantissa(size)) << shift;
    let mut quadrant = (fixed / HALF_PI) as i64;
    let mut rest = fixed % HALF_PI;
    let mut negative = value < 0.0;
    if 2 * rest > HALF_PI {
        quadrant += 1;
        rest = HALF_PI - rest;
        negative = !negative;
    }
    if value < 0.0 {
        quadrant = -quadrant;
    }
    // `rest` is never zero: no R8 value is a multiple of the odd 66-bit constant.
    let top = rest << rest.leading_zeros();
    let exponent = 16383 + 127 - rest.leading_zeros() as u16 - 65;
    let argument = F80::from_parts(exponent | u16::from(negative) << 15, (top >> 64) as u64);
    (quadrant, argument, top >> 63 & 1 != 0)
}

#[inline(always)]
fn trig_reduced(phase: i64, argument: F80, guard: bool) -> f64 {
    let squared = argument * argument;
    let result = if phase & 1 == 0 {
        sine_reduced(argument, squared, guard)
    } else {
        horner(&COSINE_POLYNOMIAL, squared).fma_register(squared, F80::ONE)
    };
    (if phase & 2 != 0 { -result } else { result }).to_f64()
}

#[inline(always)]
fn sine_reduced(argument: F80, squared: F80, reduction_guard: bool) -> F80 {
    let tail = horner(&SINE_POLYNOMIAL, squared) * squared;
    let Some(mut wide) = tail.fma_quad(argument, argument) else {
        return argument;
    };
    const GUARD: u128 = 1 << 48;
    let sticky = wide.sig & (GUARD - 1) != 0;
    let odd = wide.sig & (GUARD << 1) != 0;
    let up = (wide.sig & GUARD != 0 || reduction_guard) && (sticky || odd);
    wide.sig &= !((GUARD << 1) - 1);
    if up {
        wide.sig += GUARD << 1;
        if wide.sig >> 113 != 0 {
            wide.sig >>= 1;
            wide.exp += 1;
        }
    }
    wide.to_f80()
}

/// FSIN and FCOS leave ST0 unchanged from 2^63 upwards.
#[inline(always)]
fn trig_unchanged(value: f64) -> bool {
    field(value) >= 1023 + 63
}

/// `fsin` with an R8 store.
#[inline]
pub fn sin(value: f64) -> f64 {
    if trig_unchanged(value) || value == 0.0 {
        return value;
    }
    let (quadrant, argument, guard) = reduce(value);
    trig_reduced(quadrant & 3, argument, guard)
}

/// `fcos` with an R8 store.
#[inline]
pub fn cos(value: f64) -> f64 {
    if trig_unchanged(value) {
        return value;
    }
    if value == 0.0 {
        return 1.0;
    }
    let (quadrant, argument, guard) = reduce(value);
    trig_reduced((quadrant + 1) & 3, argument, guard)
}

/// `(sin, cos)` sharing one argument reduction; identical to [`sin`] and [`cos`].
#[inline]
pub fn sin_cos(value: f64) -> (f64, f64) {
    if trig_unchanged(value) {
        return (value, value);
    }
    if value == 0.0 {
        return (value, 1.0);
    }
    let (quadrant, argument, guard) = reduce(value);
    (
        trig_reduced(quadrant & 3, argument, guard),
        trig_reduced((quadrant + 1) & 3, argument, guard),
    )
}

/// `sin / cos` from the two R8 results. VB `Tan` is not used by the reference
/// engines and the helper has no `tan` operation, so this is a composition only.
#[inline]
pub fn tan(value: f64) -> f64 {
    let (s, c) = sin_cos(value);
    div(s, c)
}

/// `fpatan` with an R8 store.
#[inline]
pub fn atan2(y: f64, x: f64) -> f64 {
    if x == 0.0 || y == 0.0 || field(x) == EXP || field(y) == EXP {
        return atan2_special(y, x);
    }
    let (ay, ax) = (F80::from_f64(y.abs()), F80::from_f64(x.abs()));
    let reverse = y.abs() > x.abs();
    let negative = (x < 0.0) != reverse;
    let direct = |v: F80| if negative { -v } else { v };
    let (mut head, mut tail) = if reverse {
        (PI_HEAD.scale(-1), PI_TAIL.scale(-1))
    } else if x < 0.0 {
        (PI_HEAD, PI_TAIL)
    } else {
        (F80::ZERO, -F80::ZERO)
    };
    let (mut numerator, mut denominator) = if reverse { (ax, ay) } else { (ay, ax) };
    let mut denominator_tail = F80::ZERO;
    for (i, &(_, step_head, step_tail)) in ATAN_STEPS.iter().enumerate() {
        // The tangents are 1/2, 1/4 and 1/8.
        let n = -1 - i as i32;
        let threshold = denominator.scale(n);
        if numerator >= threshold {
            let scaled = numerator.scale(n);
            let sum = denominator + scaled;
            denominator_tail = ((denominator - sum) + scaled) + denominator_tail;
            numerator = numerator - threshold;
            denominator = sum;
            head = head + direct(step_head);
            tail = tail + direct(step_tail);
        }
    }
    let numerator = direct(numerator);
    let ratio = numerator / denominator;
    let squared = ratio * ratio;
    let polynomial_tail = ((horner(&ATAN_POLYNOMIAL, squared) * squared) * squared) * ratio;
    let residual = (-ratio).fma_register(denominator, numerator);
    let ratio_tail = (-ratio).fma_register(denominator_tail, residual) / denominator;

    let cubic = ATAN_CUBIC * squared;
    let factor = F80::ONE + cubic;
    let factor_tail = (F80::ONE - factor) + cubic;
    let leading = ratio * factor;
    let leading_tail = ratio.fma_register(factor, -leading);
    let low = (tail + polynomial_tail)
        + ratio_tail.fma_register(factor, ratio.fma_register(factor_tail, leading_tail));
    let angle = head + leading;
    let result = angle + (((head - angle) + leading) + low);
    (if y < 0.0 { -result } else { result }).to_f64()
}

/// Zero, infinite and NaN operands follow binary64 `atan2` with ARM NaN selection.
#[cold]
fn atan2_special(y: f64, x: f64) -> f64 {
    use core::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};
    if x.is_nan() || y.is_nan() {
        return nan_sum(y, x);
    }
    let size = if y == 0.0 {
        if x.is_sign_negative() { PI } else { 0.0 }
    } else if x == 0.0 {
        FRAC_PI_2
    } else if x.is_infinite() {
        match (y.is_infinite(), x > 0.0) {
            (true, true) => FRAC_PI_4,
            (true, false) => 3.0 * PI / 4.0,
            (false, true) => 0.0,
            (false, false) => PI,
        }
    } else {
        FRAC_PI_2
    };
    size.copysign(y)
}

/// ARM `fadd` NaN selection: first signaling operand, else first quiet one, quieted.
fn nan_sum(a: f64, b: f64) -> f64 {
    const QUIET: u64 = 1 << 51;
    let signaling = |v: f64| v.is_nan() && v.to_bits() & QUIET == 0;
    let pick = if signaling(a) {
        a
    } else if signaling(b) {
        b
    } else if a.is_nan() {
        a
    } else {
        b
    };
    f64::from_bits(pick.to_bits() | QUIET)
}

/// `Atn(value)` (`fld x; fld1; fpatan`).
#[inline]
pub fn atan(value: f64) -> f64 {
    atan2(value, 1.0)
}

/// R4 store of an R8 value (`CSng`).
#[inline(always)]
pub fn r4(value: f64) -> f32 {
    value as f32
}

/// R8 store of a register value.
#[inline(always)]
pub fn r8(value: F80) -> f64 {
    value.to_f64()
}

/// `floor` without the platform math library.
#[inline]
pub fn floor(value: f64) -> f64 {
    let e = field(value) as i32 - 1023;
    if e >= 52 {
        return value;
    }
    if e < 0 {
        return if value == 0.0 {
            value
        } else if value < 0.0 {
            -1.0
        } else {
            0.0
        };
    }
    let mask = FRAC >> e;
    let bits = value.to_bits();
    if bits & mask == 0 {
        return value;
    }
    // A carry out of the fraction correctly bumps the exponent.
    f64::from_bits((if value < 0.0 { bits + mask } else { bits }) & !mask)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_ln_10_is_the_software_value() {
        assert_eq!(ln(10.0).to_bits(), 0x4002_6bb1_bbb5_5516);
    }

    /// Host fast paths against the pure integer path, crowded around R8 midpoints.
    #[test]
    fn fast_paths_equal_register_paths() {
        let mut state = 1u64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let mut moved = [0u32; 3];
        for i in 0..4_000_000u64 {
            let (x, y, z) = (next(), next(), next());
            let sparse = |v: u64| match v >> 60 {
                0..=3 => v & FRAC,
                4..=7 => FRAC ^ (v & 0xff),
                8..=11 => v & 0xff,
                _ => FRAC & (v << (v >> 54 & 31)),
            };
            let near = 1023 - 30 + (z & 63);
            let wide = |v: u64| v & 0x7ff;
            let (ea, eb) = if i % 4 == 0 { (wide(z), wide(z >> 11)) } else { (1023, near) };
            let a = f64::from_bits(ea << 52 | sparse(x) | (z >> 62 & 1) << 63);
            let b = f64::from_bits(eb << 52 | sparse(y) | (z >> 63) << 63);
            // Third operand 53..55 or 64..66 binades below `a`, where sums hit midpoints.
            let gap = [53, 54, 55, 64, 65, 66, 1, 0][(z >> 40 & 7) as usize];
            let c = f64::from_bits((ea.saturating_sub(gap)) << 52 | sparse(y) | b.to_bits() & 1 << 63);
            for (n, (fast, slow, host)) in [
                (add(a, c), add_register(a, c), a + c),
                (mul(a, b), mul_register(a, b), a * b),
                (div(a, b), div_register(a, b), a / b),
            ]
            .into_iter()
            .enumerate()
            {
                assert_eq!(fast.to_bits(), slow.to_bits(), "op {n}: {a:e} {b:e} {c:e}");
                moved[n] += u32::from(slow.to_bits() != host.to_bits() && !host.is_nan());
            }
            let v = f64::from_bits((a * a).to_bits().wrapping_add(z & 3));
            for v in [v, a.abs()] {
                if !v.is_nan() {
                    assert_eq!(sqrt(v).to_bits(), F80::from_f64(v).sqrt().to_f64().to_bits());
                }
            }
        }
        println!("results changed by double rounding (add, mul, div): {moved:?}");
        assert!(moved[0] > 0 && moved[1] > 0);
    }
}
