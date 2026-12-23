//! Bit-exact software x87 arithmetic for the SRIM-2013 engines.
//!
//! Everything is integer arithmetic on `u64`/`u128` plus IEEE-exact binary64
//! `+ - * / sqrt` and conversions, so results do not depend on the OS, the CPU
//! or a math library. The reference is the ARM64 `x87_math` helper of `srim-py`
//! (`CW=137f`: 64-bit significand, round to nearest even).
//!
//! | Module | Contract |
//! |---|---|
//! | [`F80`] | register values and `+ - * /`, `sqrt`, stores |
//! | [`raw`] | R8 operands, R8 store, no error reporting |
//! | [`helper`] | typed errors exactly where the helper prints `ERROR` |
//! | [`client`] | `x87_math.py`: finite in, finite out; use this from the engines |
//! | [`round`] | `x87_round.py` |
//! | [`protocol`] | dispatch by helper operation name and raw bits |
#![forbid(unsafe_code)]
// Reference constants keep their source spelling.
#![allow(clippy::approx_constant, clippy::excessive_precision)]

mod error;
mod f80;
mod tables;

pub mod client;
pub mod helper;
pub mod protocol;
pub mod raw;
pub mod round;

pub use error::{finite, Result, X87Error};
pub use f80::F80;
