//! SRIM-2013 electronic stopping and the `SRModule.exe` calculation.
//!
//! | Module | Contents |
//! |---|---|
//! | [`stopping`] | TRIM electronic stopping and its per-layer tables (`STOPPING.sav`) |
//! | [`srmodule`] | SRModule stopping, range moments, table mode and list mode |
//! | [`sr_text`] | the output file, both SRModule and SR.exe GUI layouts |
//!
//! [`run`] goes from an `SR.IN` file to the output file; [`report`] does the
//! same in memory.
// The original programs use 3.1415926.
#![allow(clippy::approx_constant)]

mod error;
mod run;
pub mod sr_text;
pub mod srmodule;
pub mod stopping;

pub use error::{Result, SrError};
pub use run::{report, report_with, run, run_with, RunError, SrFailure, FLUSH_BYTES};
pub use sr_text::CalcDate;
pub use srmodule::{calculate, calculate_list, calculate_table, SrTable};
pub use stopping::{Coefficients, StoppingTables};
