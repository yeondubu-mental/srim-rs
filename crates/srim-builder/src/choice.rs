//! Choices `TRIM.IN` and `SR.IN` have in common.

use crate::catalog::CompoundRef;
use crate::error::{invalid, Result};
use crate::json::Json;
use srim_io::tables::AtomDataRecord;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ion {
    /// Atomic number, 1 to 92.
    pub z: i32,
    pub mass: Mass,
}

impl Ion {
    /// The most abundant isotope of element `z`.
    pub fn new(z: i32) -> Self {
        Ion { z, mass: Mass::Mai }
    }

    pub(crate) fn from_json(json: &Json) -> Result<Self> {
        json.members("ion")?;
        let mass = json.get("mass").map(Mass::from_json).transpose()?.unwrap_or(Mass::Mai);
        Ok(Ion { z: json.require("z")?.integer("ion.z")?, mass })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mass {
    /// Most abundant isotope.
    Mai,
    /// Natural isotope mix.
    Natural,
    /// u
    Value(f64),
}

impl Mass {
    pub(crate) fn value(self, atom: &AtomDataRecord) -> f64 {
        match self {
            Mass::Mai => atom.mai_weight,
            Mass::Natural => atom.natural_weight,
            Mass::Value(v) => v,
        }
    }

    pub(crate) fn from_json(json: &Json) -> Result<Self> {
        match json {
            Json::String(s) if s == "mai" => Ok(Mass::Mai),
            Json::String(s) if s == "natural" => Ok(Mass::Natural),
            v => Ok(Mass::Value(v.number("mass")?)),
        }
    }
}

/// The state of a target; the numbers are those SRIM writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Solid = 0,
    Gas = 1,
}

impl Phase {
    pub(crate) fn from_json(json: &Json) -> Result<Self> {
        let gas = match json {
            Json::String(s) if s.eq_ignore_ascii_case("solid") => 0,
            Json::String(s) if s.eq_ignore_ascii_case("gas") => 1,
            v => v.integer("phase").unwrap_or(2),
        };
        match gas {
            0 => Ok(Phase::Solid),
            1 => Ok(Phase::Gas),
            _ => Err(invalid("phase must be 0, 1, \"solid\" or \"gas\"")),
        }
    }
}

/// Answer to SRIM's question about the compound correction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CorrectionChoice {
    /// Use the calculated Core & Bond factor.
    Keep,
    /// Use 1.
    Unity,
}

impl CorrectionChoice {
    pub(crate) fn from_json(json: &Json) -> Result<Self> {
        match json.text("correction_choice")? {
            "keep" => Ok(CorrectionChoice::Keep),
            "unity" => Ok(CorrectionChoice::Unity),
            _ => Err(invalid("correction_choice must be keep or unity")),
        }
    }
}

impl CompoundRef {
    /// `name`, with `compound_source_line` from the object that holds it.
    pub(crate) fn from_json(name: &Json, owner: &Json) -> Result<Self> {
        let line = owner.non_null("compound_source_line").map(|v| v.integer::<u32>("compound_source_line")).transpose()?;
        if line == Some(0) {
            return Err(invalid("compound_source_line must be a positive integer"));
        }
        Ok(CompoundRef { name: name.text("compound")?.into(), source_line: line.map(|l| l as usize) })
    }
}
