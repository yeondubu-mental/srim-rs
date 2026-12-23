//! Elementary functions of the fast mode.
//!
//! They use only binary64 +, -, *, / and bit operations, so a run gives the same
//! numbers on every platform. Relative errors stay below 1e-10.

const LN2_HI: f64 = 6.931_471_803_691_238e-1;
const LN2_LO: f64 = 1.908_214_929_270_587_7e-10;

/// `e^x`; the argument is limited to ±700.
#[inline(always)]
pub fn exp(x: f64) -> f64 {
    const SHIFT: f64 = 6_755_399_441_055_744.0; // 1.5 * 2^52
    let x = x.clamp(-700.0, 700.0);
    let shifted = x * std::f64::consts::LOG2_E + SHIFT;
    let k = shifted - SHIFT;
    let r = (x - k * LN2_HI) - k * LN2_LO;
    let mut p = 1.0 / 362_880.0;
    for c in [1.0 / 40320.0, 1.0 / 5040.0, 1.0 / 720.0, 1.0 / 120.0, 1.0 / 24.0, 1.0 / 6.0, 0.5, 1.0, 1.0] {
        p = p * r + c;
    }
    // The low bits of `shifted` hold k.
    p * f64::from_bits((shifted.to_bits() << 52).wrapping_add(1023 << 52))
}

/// Natural logarithm of a positive normal number.
#[inline(always)]
pub fn ln(x: f64) -> f64 {
    const SQRT_HALF: u64 = 0x3fe6_a09e_667f_3bcd;
    let bits = x.to_bits();
    let k = (bits.wrapping_sub(SQRT_HALF) as i64) >> 52;
    let m = f64::from_bits(bits.wrapping_sub((k << 52) as u64));
    let s = (m - 1.0) / (m + 1.0);
    let s2 = s * s;
    let mut p = 1.0 / 13.0;
    for c in [1.0 / 11.0, 1.0 / 9.0, 1.0 / 7.0, 1.0 / 5.0, 1.0 / 3.0, 1.0] {
        p = p * s2 + c;
    }
    let k = k as f64;
    k * LN2_HI + (2.0 * s * p + k * LN2_LO)
}

/// Sine and cosine of `2 pi t` for `t` in 0..=1.
#[inline(always)]
pub fn sin_cos_turn(t: f64) -> (f64, f64) {
    let quarter = (4.0 * t + 0.5) as i64;
    let a = (t - quarter as f64 * 0.25) * std::f64::consts::TAU;
    let a2 = a * a;
    let s = a * (1.0 + a2 * (-1.0 / 6.0 + a2 * (1.0 / 120.0 + a2 * (-1.0 / 5040.0 + a2 * (1.0 / 362_880.0 - a2 / 39_916_800.0)))));
    let c = 1.0 + a2 * (-0.5 + a2 * (1.0 / 24.0 + a2 * (-1.0 / 720.0 + a2 * (1.0 / 40320.0 + a2 * (-1.0 / 3_628_800.0 + a2 / 479_001_600.0)))));
    match quarter & 3 {
        0 => (s, c),
        1 => (c, -s),
        2 => (-s, -c),
        _ => (-c, s),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agrees_with_the_standard_library() {
        for i in 0..200_000 {
            let t = f64::from(i) / 200_000.0;
            let x = (t - 0.5) * 1300.0;
            assert!((exp(x) / x.exp() - 1.0).abs() < 1e-10, "exp {x}");
            let y = x.exp().max(1e-290);
            assert!((ln(y) - y.ln()).abs() <= 1e-10 * y.ln().abs().max(1e-3), "ln {y}");
            let (s, c) = (t * std::f64::consts::TAU).sin_cos();
            let (s1, c1) = sin_cos_turn(t);
            assert!((s - s1).abs() < 1e-9 && (c - c1).abs() < 1e-9, "sin, cos {t}");
        }
    }
}
