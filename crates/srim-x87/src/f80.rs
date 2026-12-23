//! 80-bit extended precision (64-bit significand, round to nearest even).

use core::cmp::Ordering;

const SIGN: u16 = 0x8000;
const EXP: u16 = 0x7fff;
const TOP: u64 = 1 << 63;
const BIAS: i32 = 16383;

/// An x87 register value: sign and exponent in `se`, explicit-integer-bit significand in `sig`.
///
/// Every operation rounds once to 64 bits, as the x87 does under `CW=137f`.
/// NaN results are the x87 "real indefinite" `ffff:c000000000000000`; NaN
/// payloads are not propagated. Compare raw bits with [`F80::to_bits`].
#[derive(Clone, Copy, Debug)]
pub struct F80 {
    se: u16,
    sig: u64,
}

/// A finite non-zero value: `sig * 2^(exp - BIAS - 63)` with the top bit of `sig` set.
#[derive(Clone, Copy)]
struct Unpacked {
    sign: u16,
    exp: i32,
    sig: u64,
}

/// A 113-bit intermediate, used where the reference passes through binary128.
#[derive(Clone, Copy)]
pub(crate) struct Quad {
    pub sign: u16,
    pub exp: i32,
    /// Bit 112 is the integer bit.
    pub sig: u128,
}

#[inline(always)]
fn shr_jam(v: u128, n: u32) -> u128 {
    if n == 0 {
        v
    } else if n < 128 {
        (v >> n) | u128::from(v << (128 - n) != 0)
    } else {
        u128::from(v != 0)
    }
}

/// Round `m` (bit 127 set, bit 0 sticky) to a register value; `exp` belongs to bit 127.
#[inline(always)]
fn round_pack(sign: u16, exp: i32, m: u128) -> F80 {
    if exp <= 0 || exp >= 0x7fff {
        return round_pack_extreme(sign, exp, m);
    }
    let (hi, lo) = ((m >> 64) as u64, m as u64);
    let up = lo > TOP || (lo == TOP && hi & 1 == 1);
    let (sig, carry) = hi.overflowing_add(u64::from(up));
    // A carry out of 7ffe yields 7fff:8000000000000000, which is infinity.
    F80 { se: sign | (exp as u16 + u16::from(carry)), sig: if carry { TOP } else { sig } }
}

#[cold]
fn round_pack_extreme(sign: u16, exp: i32, m: u128) -> F80 {
    if exp >= 0x7fff {
        return F80 { se: sign | EXP, sig: TOP };
    }
    let m = shr_jam(m, (1 - exp) as u32);
    let (hi, lo) = ((m >> 64) as u64, m as u64);
    let sig = hi + u64::from(lo > TOP || (lo == TOP && hi & 1 == 1));
    F80 { se: sign | (sig >> 63) as u16, sig }
}

#[inline(always)]
fn add_core(a: Unpacked, b: Unpacked) -> F80 {
    let (x, y) = if (a.exp, a.sig) >= (b.exp, b.sig) { (a, b) } else { (b, a) };
    let big = u128::from(x.sig) << 63;
    let small = shr_jam(u128::from(y.sig) << 63, (x.exp - y.exp) as u32);
    let total = if x.sign == y.sign { big + small } else { big - small };
    if total == 0 {
        return F80::ZERO;
    }
    let lz = total.leading_zeros();
    round_pack(x.sign, x.exp + 1 - lz as i32, total << lz)
}

#[inline(always)]
fn mul_core(a: Unpacked, b: Unpacked) -> F80 {
    let p = u128::from(a.sig) * u128::from(b.sig);
    let lz = p.leading_zeros();
    round_pack(a.sign ^ b.sign, a.exp + b.exp - BIAS + 1 - lz as i32, p << lz)
}

#[inline(always)]
fn div_core(a: Unpacked, b: Unpacked) -> F80 {
    let adjust = a.sig < b.sig;
    let n = u128::from(a.sig) << if adjust { 64 } else { 63 };
    let d = u128::from(b.sig);
    let (q, r) = (n / d, n % d);
    let tail = match (2 * r).cmp(&d) {
        _ if r == 0 => 0,
        Ordering::Less => 1,
        Ordering::Equal => TOP,
        Ordering::Greater => TOP | 1,
    };
    round_pack(a.sign ^ b.sign, a.exp - b.exp + BIAS - i32::from(adjust), (q << 64) | u128::from(tail))
}

/// `a * b + c` with an exact product, rounded to 113 bits.
#[inline(always)]
fn fma_core(a: Unpacked, b: Unpacked, c: Option<Unpacked>) -> Result<Quad, F80> {
    let p = u128::from(a.sig) * u128::from(b.sig);
    let lz = p.leading_zeros();
    let p = p << lz;
    let (ps, pe) = (a.sign ^ b.sign, a.exp + b.exp - BIAS + 1 - lz as i32);
    let Some(c) = c else {
        return Ok(quad_round(ps, pe, p, 0));
    };
    let z = u128::from(c.sig) << 64;
    let (sign, exp, big, small, diff, same) = if (pe, p) >= (c.exp, z) {
        (ps, pe, p, z, pe - c.exp, ps == c.sign)
    } else {
        (c.sign, c.exp, z, p, c.exp - pe, ps == c.sign)
    };
    // 256-bit alignment with one headroom bit and a sticky lowest bit.
    let (bh, bl) = (big >> 1, big << 127);
    let (sh, sl) = match diff as u32 + 1 {
        n @ 1..=127 => (small >> n, small << (128 - n)),
        n => (0, shr_jam(small, n - 128)),
    };
    let (mut hi, mut lo) = if same {
        let (l, carry) = bl.overflowing_add(sl);
        (bh + sh + u128::from(carry), l)
    } else {
        let (l, borrow) = bl.overflowing_sub(sl);
        (bh - sh - u128::from(borrow), l)
    };
    let mut exp = exp + 1;
    if hi == 0 {
        if lo == 0 {
            return Err(F80::ZERO);
        }
        hi = lo;
        lo = 0;
        exp -= 128;
    }
    let lz = hi.leading_zeros();
    if lz != 0 {
        hi = (hi << lz) | (lo >> (128 - lz));
        lo <<= lz;
    }
    Ok(quad_round(sign, exp - lz as i32, hi, lo))
}

/// `a * b + c` rounded to a register, using only the leading 128 bits.
///
/// Truncation loses less than 2^12 units of the final low word, and the binary128
/// step moves the value by at most 2^14. The answer is certain unless the low word
/// lies within 2^15 of a tie; that case and heavy cancellation return `None`.
#[inline(always)]
fn fma_fast(a: Unpacked, b: Unpacked, c: Unpacked) -> Option<F80> {
    let p = u128::from(a.sig) * u128::from(b.sig);
    let (ps, pe) = (a.sign ^ b.sign, a.exp + b.exp - BIAS + 1);
    let z = u128::from(c.sig) << 64;
    // `p` may have one leading zero, so a comparison by exponent alone can leave
    // the smaller operand first; a wrapped difference then has its top bit set.
    let (sign, exp, big, small, diff) = if pe > c.exp || (pe == c.exp && p >= z) {
        (ps, pe, p, z, pe - c.exp)
    } else {
        (c.sign, c.exp, z, p, c.exp - pe)
    };
    let small = if diff < 127 { small >> (diff + 1) } else { 0 };
    let total = if ps == c.sign { (big >> 1) + small } else { (big >> 1).wrapping_sub(small) };
    let lz = total.leading_zeros();
    let exp = exp + 1 - lz as i32;
    let m = total << (lz & 127);
    let (hi, lo) = ((m >> 64) as u64, m as u64);
    if lz > 10
        || lo.wrapping_sub(TOP - (1 << 15)) <= 1 << 16
        || (exp - 1) as u32 >= 0x7ffd
        || (ps != c.sign && total >> 127 != 0)
    {
        return None;
    }
    let (sig, carry) = hi.overflowing_add(lo >> 63);
    Some(F80 { se: sign | (exp as u16 + u16::from(carry)), sig: if carry { TOP } else { sig } })
}

#[inline(never)]
fn fma_exact(a: F80, b: F80, c: F80) -> F80 {
    match fma_core(a.raw(), b.raw(), Some(c.raw())) {
        Ok(q) => q.to_f80(),
        Err(zero) => zero,
    }
}

#[inline(always)]
fn quad_round(sign: u16, mut exp: i32, mut hi: u128, mut lo: u128) -> Quad {
    let tiny = exp <= 0;
    if tiny {
        // Binary128 has the same exponent range, so it denormalizes here too.
        lo = u128::from(lo != 0);
        let n = (1 - exp) as u32;
        lo |= if n < 128 { hi << (128 - n) } else { 1 };
        hi = if n < 128 { hi >> n } else { 0 };
        exp = 1;
    }
    let mut sig = hi >> 15;
    let rest = hi as u16 & 0x7fff;
    sig += u128::from(rest > 0x4000 || (rest == 0x4000 && (lo != 0 || sig & 1 == 1)));
    if sig >> 113 != 0 {
        sig >>= 1;
        exp += 1;
    }
    Quad { sign, exp, sig }
}

impl Quad {
    /// Round the 113-bit significand to a register value.
    #[inline(always)]
    pub fn to_f80(self) -> F80 {
        if self.exp >= 0x7fff {
            return F80 { se: self.sign | EXP, sig: TOP };
        }
        let head = (self.sig >> 49) as u64;
        let rest = self.sig as u64 & ((1 << 49) - 1);
        let (sig, carry) =
            head.overflowing_add(u64::from(rest > 1 << 48 || (rest == 1 << 48 && head & 1 == 1)));
        if carry {
            F80 { se: self.sign | (self.exp as u16 + 1), sig: TOP }
        } else if sig >> 63 == 0 {
            F80 { se: self.sign, sig }
        } else {
            F80 { se: self.sign | self.exp as u16, sig }
        }
    }
}

impl F80 {
    pub const ZERO: F80 = F80 { se: 0, sig: 0 };
    pub const ONE: F80 = F80 { se: 0x3fff, sig: TOP };
    pub const INFINITY: F80 = F80 { se: EXP, sig: TOP };
    /// The x87 real indefinite.
    pub const NAN: F80 = F80 { se: 0xffff, sig: 0xc000_0000_0000_0000 };

    /// Build from the sign/exponent word and the significand word.
    #[inline]
    pub const fn from_parts(se: u16, sig: u64) -> F80 {
        F80 { se, sig }
    }

    /// The raw 80-bit pattern in the low bits.
    #[inline]
    pub const fn to_bits(self) -> u128 {
        (self.se as u128) << 64 | self.sig as u128
    }

    /// Reinterpret the low 80 bits.
    #[inline]
    pub const fn from_bits(bits: u128) -> F80 {
        F80 { se: (bits >> 64) as u16, sig: bits as u64 }
    }

    #[inline(always)]
    const fn exponent(self) -> i32 {
        (self.se & EXP) as i32
    }

    #[inline]
    pub const fn is_sign_negative(self) -> bool {
        self.se & SIGN != 0
    }

    #[inline]
    pub const fn is_zero(self) -> bool {
        self.exponent() == 0 && self.sig == 0
    }

    #[inline]
    pub const fn is_infinite(self) -> bool {
        self.exponent() == 0x7fff && self.sig == TOP
    }

    /// True for NaN and for the unsupported encodings the x87 rejects as invalid.
    #[inline]
    pub const fn is_nan(self) -> bool {
        self.exponent() != 0 && (self.sig < TOP || (self.exponent() == 0x7fff && self.sig != TOP))
    }

    #[inline]
    pub const fn is_finite(self) -> bool {
        !self.is_nan() && self.exponent() != 0x7fff
    }

    /// Normal finite encoding: the only case the arithmetic fast paths accept.
    #[inline(always)]
    const fn is_normal(self) -> bool {
        self.exponent().wrapping_sub(1) as u32 <= 0x7ffd && self.sig >= TOP
    }

    #[inline(always)]
    const fn raw(self) -> Unpacked {
        Unpacked { sign: self.se & SIGN, exp: self.exponent(), sig: self.sig }
    }

    /// Unpack a finite non-zero value, normalizing subnormals.
    #[inline]
    fn unpack(self) -> Unpacked {
        if self.exponent() != 0 {
            return self.raw();
        }
        let lz = self.sig.leading_zeros();
        Unpacked { sign: self.se & SIGN, exp: 1 - lz as i32, sig: self.sig << lz }
    }

    /// `fld m64`: exact.
    #[inline(always)]
    pub fn from_f64(v: f64) -> F80 {
        let bits = v.to_bits();
        let sign = (bits >> 48) as u16 & SIGN;
        let e = (bits >> 52) as i32 & 0x7ff;
        let frac = bits << 11 & (TOP - 1);
        if e.wrapping_sub(1) as u32 <= 0x7fd {
            return F80 { se: sign | (e + BIAS - 1023) as u16, sig: TOP | frac };
        }
        if e == 0x7ff {
            return if frac == 0 { F80 { se: sign | EXP, sig: TOP } } else { F80::NAN };
        }
        if frac == 0 {
            return F80 { se: sign, sig: 0 };
        }
        let lz = frac.leading_zeros();
        F80 { se: sign | (BIAS - 1022 - lz as i32) as u16, sig: frac << lz }
    }

    /// `fld m32`: exact.
    #[inline(always)]
    pub fn from_f32(v: f32) -> F80 {
        F80::from_f64(f64::from(v))
    }

    /// `fild`: exact.
    #[inline(always)]
    pub fn from_i64(v: i64) -> F80 {
        if v == 0 {
            return F80::ZERO;
        }
        let m = v.unsigned_abs();
        let lz = m.leading_zeros();
        F80 { se: if v < 0 { SIGN } else { 0 } | (BIAS + 63 - lz as i32) as u16, sig: m << lz }
    }

    /// `fstp m64` (R8 store): one rounding, with gradual underflow and overflow to infinity.
    #[inline(always)]
    pub fn to_f64(self) -> f64 {
        let e = self.exponent() - (BIAS - 1023);
        let sign = u64::from(self.se & SIGN) << 48;
        if e.wrapping_sub(1) as u32 <= 0x7fd && self.sig >= TOP {
            let head = self.sig >> 11;
            let rest = self.sig & 0x7ff;
            let up = u64::from(rest > 0x400 || (rest == 0x400 && head & 1 == 1));
            // `head` carries the integer bit, which adds one to the exponent field.
            return f64::from_bits(sign | (((e as u64 - 1) << 52) + head + up));
        }
        self.store_extreme(sign, e, 11, 0x7ff << 52, 0xfff8 << 48)
    }

    #[cold]
    fn store_extreme(self, sign: u64, e: i32, drop: u32, inf: u64, nan: u64) -> f64 {
        f64::from_bits(self.store_bits(sign, e, drop, inf, nan))
    }

    fn store_bits(self, sign: u64, e: i32, drop: u32, inf: u64, nan: u64) -> u64 {
        if self.is_nan() {
            return nan;
        }
        if self.exponent() == 0x7fff || e >= (inf >> (63 - drop)) as i32 {
            return sign | inf;
        }
        // Subnormal in the destination (or zero): align to the fixed minimum exponent.
        let m = shr_jam(u128::from(self.sig) << 64, (1 - e) as u32 + drop);
        let (head, rest) = ((m >> 64) as u64, m as u64);
        sign | (head + u64::from(rest > TOP || (rest == TOP && head & 1 == 1)))
    }

    /// `fstp m32` (R4 store): one rounding from the register.
    #[inline]
    pub fn to_f32(self) -> f32 {
        let e = self.exponent() - (BIAS - 127);
        let sign = u64::from(self.se & SIGN) << 16;
        let bits = if (1..=0xfe).contains(&e) && self.sig >= TOP {
            let head = self.sig >> 40;
            let rest = self.sig & ((1 << 40) - 1);
            let up = u64::from(rest > 1 << 39 || (rest == 1 << 39 && head & 1 == 1));
            sign | (((e as u64 - 1) << 23) + head + up)
        } else {
            self.store_bits(sign, e, 40, 0xff << 23, 0xffc0 << 16)
        };
        f32::from_bits(bits as u32)
    }

    #[inline(always)]
    pub const fn abs(self) -> F80 {
        F80 { se: self.se & EXP, sig: self.sig }
    }

    /// `fsqrt`.
    pub fn sqrt(self) -> F80 {
        if self.is_nan() {
            return F80::NAN;
        }
        if self.is_zero() {
            return self;
        }
        if self.is_sign_negative() {
            return F80::NAN;
        }
        if self.is_infinite() {
            return self;
        }
        let u = self.unpack();
        let e = u.exp - BIAS;
        // n * 2^(2k) with n in [2^126, 2^128), so the root has exactly 64 bits.
        let n = u128::from(u.sig) << if e & 1 != 0 { 64 } else { 63 };
        let (mut root, mut rem) = (0u128, 0u128);
        for i in (0..64).rev() {
            rem = rem << 2 | (n >> (2 * i) & 3);
            let trial = root << 2 | 1;
            root <<= 1;
            if rem >= trial {
                rem -= trial;
                root |= 1;
            }
        }
        // sqrt(n) = root + f, and f > 1/2 exactly when rem > root; f = 1/2 is impossible.
        let tail = if rem == 0 { 0 } else if rem > root { TOP | 1 } else { 1 };
        round_pack(0, (e >> 1) + BIAS, root << 64 | u128::from(tail))
    }

    /// `self * b + c` with an exact product, rounded to binary128 and then to the register.
    ///
    /// This is the composite step of the software transcendental kernels, not an
    /// x87 instruction.
    #[inline(always)]
    pub fn fma_register(self, b: F80, c: F80) -> F80 {
        if self.is_normal() && b.is_normal() && c.is_normal() {
            return match fma_fast(self.raw(), b.raw(), c.raw()) {
                Some(v) => v,
                None => fma_exact(self, b, c),
            };
        }
        self.fma_special(b, c)
    }

    #[cold]
    fn fma_special(self, b: F80, c: F80) -> F80 {
        if !self.is_finite() || !b.is_finite() || !c.is_finite() || self.is_zero() || b.is_zero() {
            // The product is exact or special, so separate steps do not round twice.
            // A finite product must not overflow in front of an infinite `c`.
            if self.is_finite() && b.is_finite() && !c.is_finite() {
                return if c.is_nan() { F80::NAN } else { c };
            }
            return self * b + c;
        }
        let c = if c.is_zero() { None } else { Some(c.unpack()) };
        match fma_core(self.unpack(), b.unpack(), c) {
            Ok(q) => q.to_f80(),
            Err(zero) => zero,
        }
    }

    /// `self * b + c` for normal operands with a non-zero sum, kept at 113 bits.
    #[inline(always)]
    pub(crate) fn fma_quad(self, b: F80, c: F80) -> Option<Quad> {
        if self.is_normal() && b.is_normal() && c.is_normal() {
            fma_core(self.raw(), b.raw(), Some(c.raw())).ok()
        } else {
            None
        }
    }

    /// `frndint` for magnitudes below 2^31, as an integer; larger values saturate.
    #[inline(always)]
    pub fn round_even_i32(self) -> i32 {
        let e = self.exponent() - BIAS;
        if e < -1 {
            return 0;
        }
        if e > 30 {
            return if self.is_sign_negative() { i32::MIN } else { i32::MAX };
        }
        // Integer part in the high word, fraction in the low word.
        let fixed = u128::from(self.sig) << (e + 1);
        let (int, frac) = ((fixed >> 64) as i64, fixed as u64);
        let r = int + i64::from(frac > TOP || (frac == TOP && int & 1 == 1));
        let r = if self.is_sign_negative() { -r } else { r };
        r.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
    }

    /// Multiply by `2^n` (`fscale` with an integer scale).
    #[inline(always)]
    pub fn scale(self, n: i32) -> F80 {
        let e = self.exponent() + n;
        if self.is_normal() && (1..0x7fff).contains(&e) {
            return F80 { se: self.se & SIGN | e as u16, sig: self.sig };
        }
        if !self.is_finite() || self.is_zero() {
            return if self.is_nan() { F80::NAN } else { self };
        }
        let u = self.unpack();
        round_pack(u.sign, u.exp.saturating_add(n).clamp(-200, 0x7fff), u128::from(u.sig) << 64)
    }
}

macro_rules! binary {
    ($trait:ident, $method:ident, $core:ident, $special:ident) => {
        impl core::ops::$trait for F80 {
            type Output = F80;
            #[inline(always)]
            fn $method(self, rhs: F80) -> F80 {
                if self.is_normal() && rhs.is_normal() {
                    $core(self.raw(), rhs.raw())
                } else {
                    $special(self, rhs)
                }
            }
        }
    };
}
binary!(Add, add, add_core, add_special);
binary!(Mul, mul, mul_core, mul_special);
binary!(Div, div, div_core, div_special);

impl core::ops::Neg for F80 {
    type Output = F80;
    #[inline(always)]
    fn neg(self) -> F80 {
        F80 { se: self.se ^ SIGN, sig: self.sig }
    }
}

impl core::ops::Sub for F80 {
    type Output = F80;
    #[inline(always)]
    fn sub(self, rhs: F80) -> F80 {
        self + -rhs
    }
}

#[cold]
fn add_special(a: F80, b: F80) -> F80 {
    if a.is_nan() || b.is_nan() {
        return F80::NAN;
    }
    match (a.is_infinite(), b.is_infinite()) {
        (true, true) if a.se != b.se => return F80::NAN,
        (true, _) => return a,
        (_, true) => return b,
        _ => {}
    }
    match (a.is_zero(), b.is_zero()) {
        (true, true) => F80 { se: a.se & b.se, sig: 0 },
        (true, false) => b,
        (false, true) => a,
        _ => add_core(a.unpack(), b.unpack()),
    }
}

#[cold]
fn mul_special(a: F80, b: F80) -> F80 {
    let sign = (a.se ^ b.se) & SIGN;
    let zero = a.is_zero() || b.is_zero();
    let infinite = a.is_infinite() || b.is_infinite();
    if a.is_nan() || b.is_nan() || (zero && infinite) {
        F80::NAN
    } else if infinite {
        F80 { se: sign | EXP, sig: TOP }
    } else if zero {
        F80 { se: sign, sig: 0 }
    } else {
        mul_core(a.unpack(), b.unpack())
    }
}

#[cold]
fn div_special(a: F80, b: F80) -> F80 {
    let sign = (a.se ^ b.se) & SIGN;
    if a.is_nan() || b.is_nan() || (a.is_zero() && b.is_zero()) || (a.is_infinite() && b.is_infinite())
    {
        F80::NAN
    } else if a.is_infinite() || b.is_zero() {
        F80 { se: sign | EXP, sig: TOP }
    } else if a.is_zero() || b.is_infinite() {
        F80 { se: sign, sig: 0 }
    } else {
        div_core(a.unpack(), b.unpack())
    }
}

/// Numeric comparison (`fcom`): `-0 == +0`, NaN is unordered.
impl PartialEq for F80 {
    #[inline]
    fn eq(&self, other: &F80) -> bool {
        self.partial_cmp(other) == Some(Ordering::Equal)
    }
}

impl PartialOrd for F80 {
    #[inline(always)]
    fn partial_cmp(&self, other: &F80) -> Option<Ordering> {
        if self.is_nan() || other.is_nan() {
            return None;
        }
        if self.is_zero() && other.is_zero() {
            return Some(Ordering::Equal);
        }
        let magnitude = (self.exponent(), self.sig).cmp(&(other.exponent(), other.sig));
        Some(match (self.is_sign_negative(), other.is_sign_negative()) {
            (false, false) => magnitude,
            (true, true) => magnitude.reverse(),
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
        })
    }
}

impl From<f64> for F80 {
    #[inline(always)]
    fn from(v: f64) -> F80 {
        F80::from_f64(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fast_fma_equals_exact_fma() {
        let mut state = 0x1234_5678_9abc_def1u64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state.wrapping_mul(0x2545_f491_4f6c_dd1d)
        };
        let (mut fast, mut exact) = (0u64, 0u64);
        for _ in 0..20_000_000u32 {
            let (x, y, z, k) = (next(), next(), next(), next());
            let sparse = |v: u64, k: u64| TOP | match k & 7 {
                0 => 0,
                1 => 1 << (v & 63),
                2 => v & 0xf,
                3 => !(v & 0xf),
                4 => v << (k >> 3 & 63),
                _ => v,
            };
            let a = F80 { se: 16383 | (k as u16 & SIGN), sig: sparse(x, k >> 16) };
            let b = F80 { se: 16383, sig: sparse(y, k >> 25) };
            // Offsets -160..160 with a strong weight on cancellation.
            let gap = if k >> 34 & 1 == 0 { (k >> 35 & 7) as i32 - 3 } else { (k >> 35) as i32 % 160 };
            let product = a * b;
            let sig = if k >> 50 & 3 == 0 { product.sig ^ (z & 3) } else { sparse(z, k >> 52) };
            let c = F80 { se: (16383 + gap) as u16 | (z as u16 & SIGN), sig };
            for (p, q, r) in [(a, b, c), (b, a, -c)] {
                let want = fma_exact(p, q, r).to_bits();
                match fma_fast(p.raw(), q.raw(), r.raw()) {
                    Some(v) => {
                        assert_eq!(v.to_bits(), want, "{p:x?} {q:x?} {r:x?}");
                        fast += 1;
                    }
                    None => exact += 1,
                }
            }
        }
        println!("fma: {fast} fast, {exact} deferred to the exact path");
        assert!(fast > 0 && exact > 0);
    }
}
