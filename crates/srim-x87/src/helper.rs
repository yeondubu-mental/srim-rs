//! Operations with the native helper's operand checks.
//!
//! Each function returns `Err` exactly when `x87_math` prints an `ERROR` line.
//! Following the helper, `pow`, `atan2`, `lnquot`, `log10vb` and the cosine pair may
//! return `Ok` with an infinite or NaN value; [`crate::client`] rejects those too.

use crate::error::{finite, operands, require, Result, X87Error};
use crate::raw::{self, add, div, mul, sqrt, sub};

/// `exp`: finite operand; an infinite result is [`X87Error::Overflow`].
#[inline]
pub fn exp(x: f64) -> Result<f64> {
    operands(&[x])?;
    finite(raw::exp(x))
}

/// `pow`: positive finite base, finite exponent.
#[inline]
pub fn pow(base: f64, exponent: f64) -> Result<f64> {
    operands(&[base, exponent])?;
    require(base > 0.0)?;
    Ok(raw::pow(base, exponent))
}

/// `powchain`: `R8(base ^ exponent) * factor / divisor`.
#[inline]
pub fn powchain(base: f64, exponent: f64, factor: f64, divisor: f64) -> Result<f64> {
    operands(&[base, exponent, factor, divisor])?;
    require(base > 0.0 && divisor != 0.0)?;
    finite(raw::powchain(base, exponent, factor, divisor))
}

/// `scaled_difference`: `(value - offset) * scale`.
#[inline]
pub fn scaled_difference(value: f64, offset: f64, scale: f64) -> Result<f64> {
    operands(&[value, offset, scale])?;
    finite(raw::scaled_difference(value, offset, scale))
}

/// `lnquot`: `Log(value) / divisor`.
#[inline]
pub fn lnquot(value: f64, divisor: f64) -> Result<f64> {
    require(value > 0.0 && divisor != 0.0)?;
    Ok(raw::log_over(value, divisor))
}

/// `log10vb`: `Log(value) / Log(10)`.
#[inline]
pub fn log10vb(value: f64) -> Result<f64> {
    require(value > 0.0)?;
    Ok(raw::log10vb(value))
}

/// `flight`: arguments `[energy, epsilon_scale, gamma, screening_length, density, pi]`.
/// Returns `[epsilon, sqrt(epsilon * gamma), length, impact scale]`.
#[inline]
pub fn flight(v: [f64; 6]) -> Result<[f64; 4]> {
    operands(&v)?;
    require(v.iter().all(|&x| x > 0.0))?;
    let first = mul(v[0], v[1]);
    let root = sqrt(mul(first, v[2]));
    let denominator = add(add(root, sqrt(root)), mul(0.125, raw::pow(root, 0.1)));
    let length = div(v[3], denominator);
    let last = div(1.0, mul(mul(mul(v[5], length), length), v[4]));
    Ok([finite(first)?, finite(root)?, finite(length)?, finite(last)?])
}

/// `impact`: `Sqr(random / (pi * length * density))`.
#[inline]
pub fn impact(random: f64, pi: f64, length: f64, density: f64) -> Result<f64> {
    operands(&[random, pi, length, density])?;
    require(random >= 0.0 && pi > 0.0 && length > 0.0 && density > 0.0)?;
    finite(sqrt(div(random, mul(mul(pi, length), density))))
}

/// `position`: `origin + length * direction`.
#[inline]
pub fn position(origin: [f64; 3], length: f64, direction: [f64; 3]) -> Result<[f64; 3]> {
    operands(&origin)?;
    operands(&direction)?;
    operands(&[length])?;
    let step = |i: usize| finite(add(origin[i], mul(length, direction[i])));
    Ok([step(0)?, step(1)?, step(2)?])
}

/// Logarithmic energy axis at one energy.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Axis {
    pub step: f64,
    /// 1..=999
    pub index: i32,
    pub xl: f64,
    pub xl1: f64,
    pub es: f64,
}

#[inline]
fn bin_index(energy: f64, step: f64) -> Result<i32> {
    operands(&[energy, step])?;
    require(step > 0.0)?;
    let energy = if energy < 0.001 { 0.001 } else { energy };
    let quotient = finite(div(raw::ln(energy), step))?;
    Ok((raw::floor(quotient) + 1.0).clamp(1.0, 999.0) as i32)
}

/// `bin`: energy bin 1..=999.
#[inline]
pub fn bin(energy: f64, step: f64) -> Result<i32> {
    bin_index(energy, step)
}

/// `axis`.
#[inline]
pub fn axis(initial_energy_kev: f64, energy: f64) -> Result<Axis> {
    operands(&[initial_energy_kev, energy])?;
    require(initial_energy_kev > 0.0)?;
    let step = raw::log_over(add(mul(initial_energy_kev, 1000.0), 1.0), 999.0);
    let es = raw::exp(step);
    let index = bin_index(energy, step).map_err(|e| match e {
        // The operands were finite, so the step itself overflowed.
        X87Error::NonFiniteOperand => X87Error::Overflow,
        e => e,
    })?;
    let xl = raw::pow(es, f64::from(index - 1));
    let xl1 = mul(es, xl);
    Ok(Axis { step, index, xl: finite(xl)?, xl1: finite(xl1)?, es: finite(es)? })
}

/// Operands of the electronic-loss step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LossInput {
    pub energy: f64,
    pub length: f64,
    pub mass: f64,
    pub step: f64,
    /// 1..=999
    pub index: i32,
    pub s0: f64,
    pub s1: f64,
    pub xl: f64,
    pub xl1: f64,
    pub p754: f64,
    pub p758: f64,
    pub random: f64,
    pub mass_is_single: bool,
    /// A Single energy: the loss is rounded to a Single to compare them.
    pub energy_is_single: bool,
    pub relativistic_no_sqrt: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Loss {
    pub energy_loss: f64,
    pub deviation: f64,
    /// The loss exceeded the energy and was capped (the extra field of `lossv`).
    pub capped: bool,
}

/// `loss` / `lossv`.
pub fn loss(v: &LossInput) -> Result<Loss> {
    operands(&[
        v.energy, v.length, v.mass, v.step, v.s0, v.s1, v.xl, v.xl1, v.p754, v.p758, v.random,
    ])?;
    require((1..=999).contains(&v.index))?;
    let energy = if v.energy < 0.001 { 0.001 } else { v.energy };

    let numerator = mul(sub(v.s1, v.s0), sub(energy, v.xl));
    let stopping = add(v.s0, div(numerator, sub(v.xl1, v.xl)));
    let mean = mul(v.length, stopping);

    let mut w = mul(v.p754, energy);
    if w > v.p758 {
        let mass_kev = if v.mass_is_single {
            f64::from(raw::r4(v.mass * 1000.0))
        } else {
            mul(v.mass, 1000.0)
        };
        let base = add(1.0, div(energy, mul(mass_kev, 931494.0)));
        let beta_squared = sub(1.0, div(1.0, raw::pow(base, 2.0)));
        let inverse = div(1.0, beta_squared);
        let factor = div(sub(inverse, 0.5), sub(inverse, 1.0));
        w = mul(v.p758, if v.relativistic_no_sqrt { factor } else { sqrt(factor) });
    }

    let mut deviation = mul(mul(sub(v.random, 0.5), w), sqrt(v.length));
    if deviation.abs() > mean {
        deviation = if deviation > 0.0 { mean } else { -mean };
    }
    let total = add(mean, deviation);
    let compared = if v.energy_is_single { f64::from(total as f32) } else { total };
    let capped = compared > energy;
    Ok(Loss {
        energy_loss: finite(if capped { energy } else { total })?,
        deviation: finite(deviation)?,
        capped,
    })
}

#[inline]
fn magic_pow(base: f64, exponent: f64) -> f64 {
    if base == 0.0 {
        return if exponent > 0.0 { 0.0 } else { f64::INFINITY };
    }
    raw::pow(base, exponent)
}

/// VB `x ^ 2`.
#[inline]
fn square(x: f64) -> f64 {
    if x == 0.0 {
        0.0
    } else {
        raw::pow(if x < 0.0 { -x } else { x }, 2.0)
    }
}

fn magic_initial(eps: f64, x: f64) -> f64 {
    mul(raw::ln(add(mul(eps, x).abs(), 1.0e-8)), -2.7)
}

fn low_magic(eps: f64, b: f64) -> (f64, f64) {
    const AI: [f64; 4] = [0.18175, 0.50986, 0.28022, 0.02817];
    const BI: [f64; 4] = [3.1998, 0.94229, 0.4029, 0.20162];
    const C1: f64 = 0.99229;
    const C2: f64 = 0.011615;
    const C3: f64 = 0.0071222;
    const C4: f64 = 9.3066;
    const C5: f64 = 14.813;
    let mut x = b;
    let mut t = magic_initial(eps, b);
    if t > b {
        t = magic_initial(eps, t);
        if t > b {
            x = t;
        }
    }

    let (mut v, mut vp) = (0.0, 0.0);
    let b2 = mul(b, b);
    for i in 1..=14 {
        if x > 200.0 {
            x = 200.0;
        }
        let e: [f64; 4] = core::array::from_fn(|j| mul(AI[j], raw::exp(mul(BI[j], -x))));
        v = div(add(add(add(e[0], e[1]), e[2]), e[3]), x);
        let vp_sum = (0..4).fold(v, |sum, j| add(sum, mul(BI[j], e[j])));
        vp = div(-vp_sum, x);

        let f = sub(add(div(b2, x), div(mul(v, x), eps)), x);
        let fp = sub(add(div(-b2, mul(x, x)), div(add(v, mul(vp, x)), eps)), 1.0);
        let d = div(f, fp);
        x = sub(x, d);
        if i >= 14 || div(d, x).abs() < 3.0e-4 {
            break;
        }
    }

    let rho = div(mul(-2.0, sub(eps, v)), vp);
    let sq = sqrt(eps);
    let beta = div(add(C2, sq), add(C3, sq));
    let alpha = add(1.0, div(C1, sq));
    let a = mul(mul(mul(2.0, eps), alpha), magic_pow(b, beta));
    let g0 = sub(sqrt(add(magic_pow(a, 2.0), 1.0)), a);
    let g = mul(div(add(C4, eps), add(C5, eps)), g0);
    let delta = div(mul(mul(sub(x, b), a), g), add(g, 1.0));
    let cos_half = div(add(add(b, delta), rho), add(x, rho));
    let squared = square(cos_half);
    (sub(1.0, squared), sub(mul(2.0, squared), 1.0))
}

fn high_magic(eps: f64, b: f64) -> (f64, f64) {
    let factor = add(1.0, mul(b, add(1.0, b)));
    let squared = magic_pow(mul(mul(2.0, eps), b), 2.0);
    let denominator = add(1.0, mul(factor, squared));
    let sin2h = div(1.0, denominator);
    // The original stores 1 - sin2h before doubling; 1 - 2 * sin2h rounds differently.
    (sin2h, sub(mul(2.0, sub(1.0, sin2h)), 1.0))
}

/// Result of a binary collision (`magic`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Collision {
    pub transfer: f64,
    pub psi: f64,
    pub phi: f64,
    pub psi_recoil: f64,
    pub phi_recoil: f64,
    pub sin2_half: f64,
    pub cos_theta: f64,
}

/// `magic`.
pub fn magic(
    energy: f64,
    impact: f64,
    ep: f64,
    au: f64,
    mu: f64,
    gamma: f64,
    random: f64,
) -> Result<Collision> {
    const PI: f64 = 3.1415926;
    const HALF_PI: f64 = PI / 2.0;
    operands(&[energy, impact, ep, au, mu, gamma, random])?;
    require(ep > 0.0 && au > 0.0 && impact >= 0.0)?;
    let eps = mul(ep, energy);
    let b = div(impact, au);
    require(eps > 0.0)?;
    let (sin2_half, cos_theta) = if eps > 10.0 { high_magic(eps, b) } else { low_magic(eps, b) };
    let cos_theta = if cos_theta > 1.0 { 1.0 } else { cos_theta };
    finite(sin2_half)?;
    finite(cos_theta)?;

    let sin_theta = sqrt(sub(1.0, mul(cos_theta, cos_theta)));
    let den = add(cos_theta, mu);
    let mut psi = if den == 0.0 { HALF_PI } else { raw::atan(div(sin_theta, den)) };
    if psi < 0.0 {
        psi = add(psi, PI);
    }
    let psi_recoil = if cos_theta == 1.0 {
        HALF_PI
    } else {
        raw::atan(div(sin_theta, sub(1.0, cos_theta)))
    };
    let phi = mul(mul(2.0, PI), random);
    let phi_recoil = sub(phi, PI);
    let transfer = mul(mul(gamma, sin2_half), energy);
    Ok(Collision {
        transfer: finite(transfer)?,
        psi: finite(psi)?,
        phi: finite(phi)?,
        psi_recoil: finite(psi_recoil)?,
        phi_recoil: finite(phi_recoil)?,
        sin2_half,
        cos_theta,
    })
}

#[inline]
fn direction(v: [f64; 6], single: bool) -> Result<[f64; 4]> {
    operands(&v)?;
    let [cx, cy, cz, sa, phi, theta] = v;
    let (s5, c5) = raw::sin_cos(phi);
    let (s6, c6) = raw::sin_cos(theta);
    let (nx, ny, nz);
    if sa == 0.0 || cx == 1.0 || cx == -1.0 {
        nx = mul(cx, c6);
        ny = -mul(s6, c5);
        nz = -mul(s6, s5);
    } else {
        nx = add(mul(cx, c6), mul(mul(c5, s6), sa));
        let (mut cxy, mut cxz) = (mul(cx, cy), mul(cx, cz));
        if single {
            cxy = f64::from(raw::r4(cxy));
            cxz = f64::from(raw::r4(cxz));
        }
        let ratio = div(s6, sa);
        ny = sub(mul(cy, c6), mul(ratio, sub(mul(cxy, c5), mul(cz, s5))));
        nz = sub(mul(cz, c6), mul(ratio, add(mul(cxz, c5), mul(cy, s5))));
    }
    let norm = sqrt(add(add(square(nx), square(ny)), square(nz)));
    let (nx, ny, nz) = (div(nx, norm), div(ny, norm), div(nz, norm));
    let s = sub(1.0, mul(nx, nx));
    Ok([nx, ny, nz, sqrt(if s < 0.0 { -s } else { s })])
}

/// `cosines`: arguments `[cx, cy, cz, sa, phi, theta]`, result `[cx, cy, cz, sa]`.
#[inline]
pub fn cosines(v: [f64; 6]) -> Result<[f64; 4]> {
    direction(v, false)
}

/// `cosines4`: as [`cosines`], with the two direction products stored as R4.
#[inline]
pub fn cosines4(v: [f64; 6]) -> Result<[f64; 4]> {
    direction(v, true)
}
