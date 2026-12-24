//! Variant arithmetic of the tally routines.
//!
//! The operand types decide the result: Single with Single or Integer stays a
//! Single, anything with an [`Num::R8`] runs through a 64-bit significand and
//! an R8 store. A comparison of a Single with a Double rounds the Double to a
//! Single first (MSVBVM50 0x741c70c0, 0x741c71d1).

use srim_io::checkpoint::Variant;
use srim_io::VbNum;
use srim_x87::raw;
use std::cmp::Ordering;
use std::ops::{Add, Div, Mul, Neg, Sub};

#[derive(Debug, Clone, Copy)]
pub enum Num {
    /// Integer; also an Empty cell, which counts as 0.
    Int(i64),
    /// A Long read back from a saved tally.
    Long(i32),
    F32(f32),
    R8(f64),
    Null,
}

use Num::{Int, Long, Null, F32, R8};

impl Num {
    /// Null gives NaN, so every comparison with it is false.
    #[inline(always)]
    pub fn v(self) -> f64 {
        match self {
            Int(v) => v as f64,
            Long(v) => v.into(),
            F32(v) => v.into(),
            R8(v) => v,
            Null => f64::NAN,
        }
    }

    fn integer(self) -> Option<i64> {
        match self {
            Int(v) => Some(v),
            Long(v) => Some(v.into()),
            _ => None,
        }
    }

    pub fn is_null(self) -> bool {
        matches!(self, Null)
    }

    /// `None` for Null, which prints as an empty string.
    pub fn print(self) -> Option<VbNum> {
        match self {
            Int(v) => Some(i32::try_from(v).map_or(VbNum::Double(v as f64), VbNum::Int)),
            Long(v) => Some(VbNum::Int(v)),
            F32(v) => Some(VbNum::Single(v)),
            R8(v) => Some(VbNum::Double(v)),
            Null => None,
        }
    }

    pub fn abs(self) -> Num {
        match self {
            Int(v) => Int(v.abs()),
            Long(v) => Int(i64::from(v).abs()),
            F32(v) => F32(v.abs()),
            R8(v) => R8(v.abs()),
            Null => Null,
        }
    }

    pub fn to_variant(self) -> Variant {
        match self {
            F32(v) => Variant::R4(v),
            R8(v) => Variant::R8(v),
            Long(v) => Variant::I4(v),
            Null => Variant::Null,
            Int(v) => i32::try_from(v).map_or(Variant::R8(v as f64), |v| VbNum::Int(v).into()),
        }
    }

    #[inline(always)]
    pub fn from_variant(v: Variant) -> Num {
        match v {
            Variant::R8(v) => R8(v),
            Variant::R4(v) => F32(v),
            Variant::Empty => Int(0),
            Variant::I2(v) => Int(v.into()),
            Variant::I4(v) => Long(v),
            Variant::Null => Null,
        }
    }

    #[cold]
    #[inline(never)]
    fn slow(self, other: Num, op: Op) -> Num {
        if self.is_null() || other.is_null() {
            return Null;
        }
        let (x, y) = (self.v(), other.v());
        let single = |n: Num| match n {
            F32(_) => true,
            _ => n.integer().is_some_and(|v| i16::try_from(v).is_ok()),
        };
        if matches!(self, R8(_)) || matches!(other, R8(_)) {
            return R8(op.x87(x, y));
        }
        if matches!(self, F32(_)) || matches!(other, F32(_)) {
            return if single(self) && single(other) { F32(op.ieee(x, y) as f32) } else { R8(op.x87(x, y)) };
        }
        let (Some(a), Some(b)) = (self.integer(), other.integer()) else { return R8(op.x87(x, y)) };
        let value = match op {
            Op::Add => a + b,
            Op::Sub => a - b,
            Op::Mul => a * b,
            Op::Div => return R8(raw::div(x, y)),
        };
        if matches!(self, Long(_)) || matches!(other, Long(_)) {
            return i32::try_from(value).map_or(R8(value as f64), Long);
        }
        Int(value)
    }
}

#[derive(Clone, Copy)]
enum Op {
    Add,
    Sub,
    Mul,
    Div,
}

impl Op {
    fn x87(self, a: f64, b: f64) -> f64 {
        match self {
            Op::Add => raw::add(a, b),
            Op::Sub => raw::sub(a, b),
            Op::Mul => raw::mul(a, b),
            Op::Div => raw::div(a, b),
        }
    }

    fn ieee(self, a: f64, b: f64) -> f64 {
        match self {
            Op::Add => a + b,
            Op::Sub => a - b,
            Op::Mul => a * b,
            Op::Div => a / b,
        }
    }
}

macro_rules! operator {
    ($($trait:ident $method:ident $op:tt;)*) => {$(
        impl $trait for Num {
            type Output = Num;
            #[inline(always)]
            fn $method(self, other: Num) -> Num {
                match (self, other) {
                    (R8(a), R8(b)) => R8(raw::$method(a, b)),
                    (F32(a), F32(b)) => F32((f64::from(a) $op f64::from(b)) as f32),
                    (F32(a), R8(b)) => R8(raw::$method(a.into(), b)),
                    (R8(a), F32(b)) => R8(raw::$method(a, b.into())),
                    _ => self.slow(other, Op::$trait),
                }
            }
        }
    )*};
}
operator! {
    Add add +;
    Sub sub -;
    Mul mul *;
    Div div /;
}

impl Neg for Num {
    type Output = Num;
    fn neg(self) -> Num {
        match self {
            Int(v) => Int(-v),
            Long(v) => Int(-i64::from(v)),
            F32(v) => F32(-v),
            R8(v) => R8(-v),
            Null => Null,
        }
    }
}

/// A Double as it is compared with a Single.
#[inline(always)]
pub fn to_single(v: f64) -> f64 {
    f64::from(v as f32)
}

impl Num {
    /// Both values as VB compares them.
    #[inline(always)]
    fn compared(self, other: Num) -> (f64, f64) {
        match (self, other) {
            (F32(a), R8(b)) => (a.into(), to_single(b)),
            (R8(a), F32(b)) => (to_single(a), b.into()),
            _ => (self.v(), other.v()),
        }
    }
}

impl PartialEq for Num {
    #[inline(always)]
    fn eq(&self, other: &Num) -> bool {
        let (a, b) = self.compared(*other);
        a == b
    }
}

impl PartialOrd for Num {
    #[inline(always)]
    fn partial_cmp(&self, other: &Num) -> Option<Ordering> {
        let (a, b) = self.compared(*other);
        a.partial_cmp(&b)
    }
}

impl From<VbNum> for Num {
    fn from(v: VbNum) -> Num {
        match v {
            VbNum::Int(v) => Int(v.into()),
            VbNum::Single(v) => F32(v),
            VbNum::Double(v) => R8(v),
        }
    }
}

/// `cell = cell + v`
#[inline(always)]
pub fn add_to(cell: &mut Variant, v: Num) {
    *cell = match (*cell, v) {
        (Variant::R8(a), R8(b)) => Variant::R8(raw::add(a, b)),
        (Variant::R4(a), F32(b)) => Variant::R4(a + b),
        (a, v) => (Num::from_variant(a) + v).to_variant(),
    };
}

/// VB power with its R8 result.
pub fn power(base: Num, exponent: f64) -> crate::Result<Num> {
    Ok(R8(srim_x87::client::power(base.v(), exponent)?))
}
