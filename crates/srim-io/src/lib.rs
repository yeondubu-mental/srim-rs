//! SRIM-2013 file input/output: VB5 number formatting, input parsers, stock
//! data tables and `SRIM Restore` files. Pure Rust, no dependencies.
//!
//! All text is Latin-1 on disk. Parsers take raw bytes; writers return bytes.

pub mod checkpoint;
mod error;
pub mod event_input;
pub mod num;
pub mod reader;
mod sha256;
pub mod tables;
pub mod text;
pub mod trim_output;
pub mod trimin;
pub mod vbfmt;
mod x87;

pub use error::{Error, Result};
pub use num::VbNum;
pub use sha256::sha256_hex;
