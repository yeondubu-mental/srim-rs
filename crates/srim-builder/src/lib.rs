//! Input files for SRIM-2013 without its GUI: `TRIM.IN` as TIN.exe writes it,
//! `SR.IN` as SR.exe writes it, and `TRIM.cfg`.
//!
//! A choice holds what a user would pick on the screen: ion, compound or
//! elements, width, energy. The builders add what the GUI looks up or
//! calculates, such as masses, densities, damage energies and the Core & Bond
//! correction of compounds. Choices are Rust values or JSON in the format of
//! `srim-py`.
//!
//! ```
//! use srim_builder::{build_trim_in, Ion, LayerChoice, TrimChoice};
//!
//! let water = LayerChoice::compound("Water Liquid (ICRU-276)", 50_000.0);
//! let mut choice = TrimChoice::new(Ion::new(2), "He in water", vec![water]);
//! choice.energy_kev = 140.0;
//! let file = String::from_utf8(build_trim_in(&choice)?).unwrap();
//! assert_eq!(file.lines().nth(2).unwrap(), "     2   4.003         140       0   99999     1.02    10000");
//! # Ok::<(), srim_builder::BuildError>(())
//! ```
//!
//! A choice whose file SRIM would misread is an error, never a broken file.

mod catalog;
mod cfg;
mod chemistry;
mod choice;
mod error;
mod json;
mod sr;
mod tin;

pub use catalog::{Catalog, CompoundRef, ElementDefaults};
pub use cfg::{build_trim_cfg, build_trim_cfg_from_json, render_gui_exit_cfg};
pub use chemistry::{Branch, Correction};
pub use choice::{CorrectionChoice, Ion, Mass, Phase};
pub use error::{BuildError, Result};
pub use json::Json;
pub use sr::{SrChoice, SrEnergies, SrTarget};
pub use srim_io::tables::{CompoundComponent, CompoundRecord};
pub use srim_io::VbNum;
pub use tin::{Basis, Density, ElementChoice, FileFlags, LayerChoice, LayerTarget, TrimChoice};

/// `TRIM.IN` for a choice, with the stock tables.
pub fn build_trim_in(choice: &TrimChoice) -> Result<Vec<u8>> {
    choice.build(Catalog::stock())
}

/// `SR.IN` for a choice, with the stock tables.
pub fn build_sr_in(choice: &SrChoice) -> Result<Vec<u8>> {
    choice.build(Catalog::stock())
}

/// `TRIM.IN` for a choice in JSON.
pub fn build_trim_in_from_json(text: &str) -> Result<Vec<u8>> {
    build_trim_in(&TrimChoice::from_json(&Json::parse(text)?)?)
}

/// `SR.IN` for a choice in JSON.
///
/// ```
/// let file = srim_builder::build_sr_in_from_json(r#"{
///     "ion": {"z": 1}, "compound": [{"z": 14, "stoich": 1}], "density": 2.3212, "phase": 0,
///     "correction_choice": "unity", "units": 5, "energies": [10, 100, 1000], "output_name": "H in Si"
/// }"#)?;
/// assert!(file.ends_with(b"\r\n 0    0\r\n10\r\n100\r\n1000\r\n0\r\n"));
/// # Ok::<(), srim_builder::BuildError>(())
/// ```
pub fn build_sr_in_from_json(text: &str) -> Result<Vec<u8>> {
    build_sr_in(&SrChoice::from_json(&Json::parse(text)?)?)
}

/// The compound correction TIN.exe calculates for an ion of atomic number
/// `ion_z`.
pub fn tin_compound_correction(compound: impl Into<CompoundRef>, ion_z: i32) -> Result<Correction> {
    Catalog::stock().tin_correction(&compound.into(), ion_z)
}

/// The compound correction SR.exe calculates for an ion of atomic number
/// `ion_z`.
pub fn sr_compound_correction(compound: impl Into<CompoundRef>, ion_z: i32) -> Result<Correction> {
    Catalog::stock().sr_correction(&compound.into(), ion_z)
}

/// The stock compound dictionary, in file order.
pub fn list_compounds() -> &'static [CompoundRecord] {
    Catalog::stock().compounds()
}

/// What TIN.exe fills in for element `z`.
pub fn element_defaults(z: i32) -> Result<ElementDefaults<'static>> {
    Catalog::stock().element_defaults(z)
}
