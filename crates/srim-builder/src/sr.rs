//! `SR.IN`, the input of the `SR Module`, as SR.exe writes it.

use crate::catalog::{Catalog, CompoundRef};
use crate::chemistry::{correction, Correction};
use crate::error::{invalid, unsupported, Result};
use crate::json::Json;
use crate::tin::positive_single;
use crate::{CorrectionChoice, Ion, Phase};
use srim_io::text::cp1252_decode;
use srim_io::vbfmt::{cstr_digits, vb_cstr, vb_str};
use srim_sr::stopping::Coefficients;

/// Everything SR.exe needs for one `SR.IN`.
#[derive(Debug, Clone, PartialEq)]
pub struct SrChoice {
    pub ion: Ion,
    pub target: SrTarget,
    /// g/cm3
    pub density: f64,
    pub phase: Phase,
    /// `Keep` needs a dictionary compound.
    pub correction_choice: CorrectionChoice,
    /// Stopping unit, 1 to 8.
    pub units: u8,
    pub energies: SrEnergies,
    pub output_name: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SrTarget {
    Compound(CompoundRef),
    /// Atomic number and atom count of each element.
    Elements(Vec<(i32, f64)>),
}

/// Ion energies in keV.
#[derive(Debug, Clone, PartialEq)]
pub enum SrEnergies {
    /// SRIM's own table between two energies.
    Range { emin: f64, emax: f64 },
    /// Exactly these energies. The file then has 0 for both limits.
    List(Vec<f64>),
}

/// 15 significant digits.
fn decimal(v: f64) -> String {
    // srim-py writes a small `e`; what SR.exe writes there was not captured.
    cstr_digits(v, 15).replace('E', "e")
}

fn without_leading_zero(text: &str) -> &str {
    if text.starts_with("0.") { &text[1..] } else { text }
}

fn positive(name: &str, v: f64) -> Result<f64> {
    if v.is_finite() && v > 0.0 { Ok(v) } else { Err(invalid(format!("{name} must be positive and finite"))) }
}

impl SrChoice {
    /// The bytes of `SR.IN`.
    pub fn build(&self, catalog: &Catalog) -> Result<Vec<u8>> {
        let ion_mass = positive_single("ion.mass", self.ion.mass.value(catalog.atom(self.ion.z)?))?;
        let name = &self.output_name;
        if name.is_empty() || name.chars().count() > 120 {
            return Err(invalid("output_name must have 1 to 120 characters"));
        }
        if name.contains(|c: char| c < ' ' || matches!(c, '"' | '/' | '\\')) {
            return Err(invalid("output_name cannot contain controls, quotes or path separators"));
        }
        if !(1..=8).contains(&self.units) {
            return Err(invalid("units must be in 1..8"));
        }
        let density = decimal(positive("density", self.density)?);

        let (elements, record) = match &self.target {
            SrTarget::Compound(compound) => {
                let (record, blanks) = catalog.compound(compound)?;
                let elements = record.components.iter().map(|c| (c.atomic_number, c.percentage)).collect();
                (elements, Some((record, blanks)))
            }
            SrTarget::Elements(elements) => (elements.clone(), None),
        };
        for (i, (z, count)) in elements.iter().enumerate() {
            positive(&format!("compound[{i}].stoich"), *count)?;
            if elements[..i].iter().any(|(other, _)| other == z) {
                return Err(invalid("manual element selections cannot repeat an atomic number"));
            }
        }
        if !(1..=8).contains(&elements.len()) {
            return Err(invalid("SR takes one to eight target elements"));
        }
        if elements.iter().all(|(_, count)| *count == count.trunc())
            && (elements.iter().any(|(_, count)| *count > 2147483647.0)
                || elements.iter().map(|(_, count)| count).sum::<f64>() > 2147483648.0)
        {
            return Err(unsupported("integer stoichiometry exceeds the verified I4-to-R8 boundary"));
        }
        let mass_percent = record.is_some_and(|(r, _)| r.is_mass_percent);
        let counts: Vec<f64> = if mass_percent {
            // SRIM turns mass percent into atom percent with its own masses
            // and keeps the result as Single.
            let amounts: Vec<f64> = elements.iter().map(|(z, c)| c / Coefficients::stock().mass(*z as usize)).collect();
            let total: f64 = amounts.iter().sum();
            amounts.iter().map(|a| f64::from((a / total * 100.0) as f32)).collect()
        } else {
            elements.iter().map(|(_, count)| *count).collect()
        };
        let correction = match (self.correction_choice, record) {
            (CorrectionChoice::Unity, _) => Correction::unity(),
            (CorrectionChoice::Keep, Some((record, blanks))) => correction(record, blanks, self.ion.z, false)?,
            _ => return Err(unsupported("correction_choice keep needs a dictionary compound with bond data")),
        };

        let mut out: Vec<String> = vec![
            "---Stopping/Range Input Data (Number-format: Period = Decimal Point)".into(),
            "---Output File Name".into(),
            format!("\"{name}\""),
            "---Ion(Z), Ion Mass(u)".into(),
            format!("{}   {}", self.ion.z, vb_cstr(ion_mass)),
            "---Target Data: (Solid=0,Gas=1), Density(g/cm3), Compound Corr.".into(),
            format!(
                "{}    {}    {}",
                self.phase as i32,
                without_leading_zero(&density),
                without_leading_zero(&correction.text)
            ),
            "---Number of Target Elements".into(),
            format!(" {} ", elements.len()),
            "---Target Elements: (Z), Target name, Stoich, Target Mass(u)".into(),
        ];
        for ((z, _), count) in elements.iter().zip(counts) {
            let atom = catalog.atom(*z)?;
            let identity = format!("{z}   \"{}\"", atom.name);
            let stoich = if mass_percent || count == count.trunc() {
                vb_str(positive_single("stoich", count)?).trim().to_owned()
            } else {
                decimal(count)
            };
            // The mass follows at column 43 without a separator of its own.
            if identity.len() > 28 || stoich.len() > 13 {
                return Err(invalid(format!("stoich {stoich} of {} would run into the next SR.IN column", atom.name)));
            }
            out.push(format!("{identity:<29}{stoich:<14}{}", vb_cstr(atom.natural_weight as f32)));
        }
        out.push("---Output Stopping Units (1-8)".into());
        out.push(format!(" {}", self.units));
        out.push("---Ion Energy : E-Min(keV), E-Max(keV)".into());
        match &self.energies {
            SrEnergies::Range { emin, emax } => {
                out.push(format!(" {}    {}", decimal(positive("emin", *emin)?), decimal(positive("emax", *emax)?)));
            }
            SrEnergies::List(energies) => {
                if energies.is_empty() {
                    return Err(invalid("energies must have at least one value"));
                }
                out.push(" 0    0".into());
                for e in energies {
                    // 0 ends the list, so every energy has to be positive.
                    out.push(decimal(positive("energies", *e)?));
                }
                out.push("0".into());
            }
        }
        cp1252_encode(&(out.join("\r\n") + "\r\n"))
    }

    /// Read the choice format of `srim-py`. `energies`, a list in keV, may
    /// stand in for `emin` and `emax`.
    pub fn from_json(json: &Json) -> Result<Self> {
        const FIELDS: [&str; 11] = [
            "ion", "compound", "compound_source_line", "density", "phase", "correction_choice", "units", "emin",
            "emax", "energies", "output_name",
        ];
        json.only("SR input", &FIELDS)?;
        let ion = json.require("ion")?;
        ion.only("ion", &["z", "mass"])?;
        let target = match json.require("compound")? {
            Json::Array(items) => {
                if json.non_null("compound_source_line").is_some() {
                    return Err(invalid("compound_source_line requires a named stock compound"));
                }
                let element = |item: &Json| {
                    item.only("compound element", &["z", "stoich"])?;
                    Ok((item.require("z")?.integer("compound z")?, item.require("stoich")?.number("stoich")?))
                };
                SrTarget::Elements(items.iter().map(element).collect::<Result<_>>()?)
            }
            name => SrTarget::Compound(CompoundRef::from_json(name, json)?),
        };
        let energies = match json.get("energies") {
            None => SrEnergies::Range {
                emin: json.require("emin")?.number("emin")?,
                emax: json.require("emax")?.number("emax")?,
            },
            Some(list) => {
                for key in ["emin", "emax"] {
                    if json.get(key).map(|v| v.number(key)).transpose()?.is_some_and(|v| v != 0.0) {
                        return Err(invalid(format!("{key} must be 0 or absent when energies is given")));
                    }
                }
                SrEnergies::List(list.numbers("energies")?)
            }
        };
        Ok(SrChoice {
            ion: Ion::from_json(ion)?,
            target,
            density: json.require("density")?.number("density")?,
            phase: Phase::from_json(json.require("phase")?)?,
            correction_choice: CorrectionChoice::from_json(json.require("correction_choice")?)?,
            units: json.require("units")?.integer("units")?,
            energies,
            output_name: json.require("output_name")?.text("output_name")?.into(),
        })
    }
}

/// Windows-1252, the code page of the original.
fn cp1252_encode(text: &str) -> Result<Vec<u8>> {
    let encode = |c: char| match u8::try_from(c) {
        Ok(b @ (0..=0x7f | 0xa0..)) => Some(b),
        _ => (0x80..=0x9f).find(|b| cp1252_decode(&[*b]).is_ok_and(|s| s.starts_with(c))),
    };
    let bytes: Option<Vec<u8>> = text.chars().map(encode).collect();
    bytes.ok_or_else(|| invalid("output_name must be representable in Windows-1252"))
}
