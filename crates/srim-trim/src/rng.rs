//! L'Ecuyer's 1988 combined generator (`FUN_00469050`).

use srim_x87::raw;

const M1: i64 = 2147483563;
const M2: i64 = 2147483399;
const A1: i64 = 40014;
const A2: i64 = 40692;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rng {
    pub s1: i32,
    pub s2: i32,
    /// Numbers drawn.
    pub calls: u64,
}

impl Rng {
    /// Seeds of TRIM.IN; 0 stands for 16381 and 12345.
    pub fn new(s1: i32, s2: i32) -> Self {
        Rng { s1: if s1 == 0 { 16381 } else { s1 }, s2: if s2 == 0 { 12345 } else { s2 }, calls: 0 }
    }

    /// Numerator of the next number, 1..=2147483562, over 2147483563.
    #[inline(always)]
    fn step(&mut self) -> i64 {
        // TRIM uses Schrage's decomposition with a rounded quotient, which has the same residue.
        self.s1 = (A1 * i64::from(self.s1)).rem_euclid(M1) as i32;
        self.s2 = (A2 * i64::from(self.s2)).rem_euclid(M2) as i32;
        self.calls += 1;
        let z = i64::from(self.s1) - i64::from(self.s2);
        if z < 1 { z + M1 - 1 } else { z }
    }

    /// The quotient rounds to 64 significand bits, then to R8.
    #[inline(always)]
    pub fn draw(&mut self) -> f64 {
        raw::div(self.step() as f64, M1 as f64)
    }

    /// One binary64 multiplication instead of the x87 quotient.
    #[inline(always)]
    pub fn draw_fast(&mut self) -> f64 {
        self.step() as f64 * (1.0 / M1 as f64)
    }

    /// The state `n` draws ahead.
    pub fn skip(self, n: u64) -> Self {
        let power = |a: i64, m: i64| {
            let (mut base, mut n, mut out) = (a, n, 1i64);
            while n > 0 {
                if n & 1 == 1 {
                    out = out * base % m;
                }
                base = base * base % m;
                n >>= 1;
            }
            out
        };
        Rng {
            s1: (power(A1, M1) * i64::from(self.s1).rem_euclid(M1) % M1) as i32,
            s2: (power(A2, M2) * i64::from(self.s2).rem_euclid(M2) % M2) as i32,
            calls: 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_return_bits_and_skip() {
        for ((s1, s2), bits) in [((16381, 12345), 0x3fb2410d901f3302), ((2094441854, 55819077), 0x3fef42ae824247e2u64)] {
            assert_eq!(Rng::new(s1, s2).draw().to_bits(), bits);
        }
        assert_eq!(Rng::new(0, 0), Rng::new(16381, 12345));
        let mut a = Rng::new(16381, 12345);
        let b = a.skip(1000);
        for _ in 0..1000 {
            // Schrage's form as TRIM evaluates it.
            let schrage = |s: i32, a: i64, q: i64, r: i64, m: i64| {
                let k = (f64::from(s) / q as f64).round_ties_even() as i64;
                let v = a * (i64::from(s) - k * q) - k * r;
                (if v < 0 { v + m } else { v }) as i32
            };
            let want = (schrage(a.s1, A1, 53668, 12211, M1), schrage(a.s2, A2, 52774, 3791, M2));
            a.draw();
            assert_eq!((a.s1, a.s2), want);
        }
        assert_eq!((a.s1, a.s2), (b.s1, b.s2));
    }
}
