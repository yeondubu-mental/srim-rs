//! TRIM of SRIM-2013 in pure Rust.
//!
//! [`run`] reproduces the original byte for byte: random numbers, x87
//! rounding, Variant types, event files, distribution tables and the
//! `SRIM Restore` state, which [`resume`] continues. [`run_fast`] trades the
//! original rounding for speed on several threads.
// The original program uses 3.1415926.
#![allow(clippy::approx_constant)]

pub mod dat;
pub mod engine;
mod error;
mod fast;
mod fastmath;
pub mod num;
pub mod output;
pub mod output3d;
mod previous;
pub mod rng;
mod run;
pub mod setup;
pub mod tally;

pub use error::{Result, TrimError};
pub use fast::run_fast;
pub use output::Timestamp;
pub use output3d::FILES_3D;
pub use run::{resume, resume_with_distributions, run, Options, Resume, Summary, OUTPUT_FILES, RESTORE_DIRECTORY};
