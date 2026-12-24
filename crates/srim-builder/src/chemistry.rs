//! Core & Bond compound correction to Bragg's rule.
//!
//! The correction is `x * factor / y`: `x` sums the core and bond stopping of
//! the molecule for 125 keV H, `y` sums the elemental stopping of a reference
//! ion (H, He, or Li for every heavier ion), and `factor` scales between them.

use crate::catalog::{Catalog, CompoundRef};
use crate::error::{invalid, unsupported, Result};
use srim_io::tables::CompoundRecord;
use srim_io::vbfmt::cstr_digits;
use srim_sr::stopping::{stopping, Coefficients};

/// Core stopping by atomic number (SR.exe, 0x4301c8).
const CORES: [(i32, f64); 11] = [
    (1, 0.0),
    (2, 6.75),
    (3, 9.2),
    (4, 10.0),
    (5, 13.2),
    (6, 6.264),
    (7, 6.01915),
    (8, 5.3634),
    (9, 5.41912),
    (16, 34.275),
    (17, 29.3998),
];

/// Bond stopping in the slot order of `Compound.dat` (SR.exe, 0x42fe69).
const BONDS: [f64; 18] = [
    10.0486, 7.42294, 8.40785, 10.0852, 3.98202, 9.97349, 14.411, 5.1226, 5.76773, 14.2897, 10.9811, 3.72271, 21.1015,
    15.783, 22.0442, 4.5024, 1.66677, 2.0,
];

/// Which rule gave a correction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Branch {
    /// The compound has no bonds in the dictionary, so the factor is 1.
    NoBonds,
    /// Fixed values for water: 0.94 for H, 1.02 for He.
    Water,
    CoreAndBond,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Correction {
    pub branch: Branch,
    /// The factor before any rounding.
    pub scalar: f64,
    /// The factor as the GUI shows it, with 7 digits.
    pub text: String,
    /// The Single SRIM keeps after the text is read back.
    pub stored: f32,
}

impl Correction {
    fn new(branch: Branch, scalar: f64) -> Self {
        let text = cstr_digits(f64::from(scalar as f32), 7);
        let stored = text.parse::<f64>().unwrap() as f32;
        Correction { branch, scalar, text, stored }
    }

    pub(crate) fn unity() -> Self {
        Correction::new(Branch::NoBonds, 1.0)
    }
}

impl Catalog {
    /// The factor TIN.exe calculates for `TRIM.IN`.
    pub fn tin_correction(&self, compound: &CompoundRef, ion_z: i32) -> Result<Correction> {
        let (record, blanks) = self.compound(compound)?;
        correction(record, blanks, ion_z, true)
    }

    /// The factor SR.exe calculates for `SR.IN`. For ions other than H,
    /// compounds with a bonded atom outside the core table are unsupported.
    pub fn sr_correction(&self, compound: &CompoundRef, ion_z: i32) -> Result<Correction> {
        let (record, blanks) = self.compound(compound)?;
        correction(record, blanks, ion_z, false)
    }
}

pub(crate) fn correction(record: &CompoundRecord, blanks: usize, ion_z: i32, core_fallback: bool) -> Result<Correction> {
    if !(1..=92).contains(&ion_z) {
        return Err(invalid("ion.z must be an integer in 1..92"));
    }
    if blanks > 2 {
        return Err(unsupported("more than 2 blank lines after a compound's data row"));
    }
    let bonds = || std::iter::repeat_n(0.0, blanks).chain(record.bond_structure).zip(BONDS);
    if bonds().all(|(count, _)| count == 0.0) {
        return Ok(Correction::unity());
    }
    if record.is_mass_percent {
        return Err(unsupported("correction of a mass-percent compound with bonds"));
    }
    if record.components.iter().any(|c| c.percentage < 0.0) {
        return Err(unsupported("correction of a compound with negative counts"));
    }
    let elemental = |ion: usize, mass: f64, kev: f64, z: i32| {
        stopping(Coefficients::stock(), ion, mass, z as usize, kev, true, 1.0)
            .map_err(|e| invalid(format!("reference stopping: {e}")))
    };

    let mut x = 0.0;
    for c in &record.components {
        x += match CORES.iter().find(|(z, _)| *z == c.atomic_number) {
            Some((_, core)) => c.percentage * core,
            None if ion_z == 1 || core_fallback => {
                c.percentage * elemental(1, 1.0, 125.0, c.atomic_number)? / 10.0
            }
            None => return Err(unsupported("non-H unsupported core fallback is not reconstructed")),
        };
    }
    for (count, bond) in bonds() {
        x += count * bond;
    }

    let (ion, mass, kev, factor) = match ion_z {
        1 => (1, 1.0, 125.0, 1.0),
        2 => (2, 4.0, 500.0, 2.8207),
        _ => (3, 7.0, 175.0, 1.93),
    };
    let mut y = 0.0;
    for c in &record.components {
        y += c.percentage * elemental(ion, mass, kev, c.atomic_number)? / 10.0;
    }
    if !y.is_finite() || y == 0.0 {
        return Err(invalid("reference stopping denominator is not finite and nonzero"));
    }
    // SRIM looks for the word at the first and at the tenth character; no
    // stock name has it at the tenth.
    let water = record.name.starts_with("Water") || record.name.chars().skip(9).take(5).eq("Water".chars());
    Ok(match ion_z {
        1 if water => Correction::new(Branch::Water, 0.94),
        2 if water => Correction::new(Branch::Water, 1.02),
        _ => Correction::new(Branch::CoreAndBond, x * factor / y),
    })
}
