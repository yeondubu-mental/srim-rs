//! `ATOMDATA` and `Compound.dat` as the GUI uses them.

use crate::error::{invalid, Result};
use crate::Phase;
use srim_io::tables::{embedded, parse_atomdata, parse_compounds, AtomDataRecord, CompoundRecord};
use srim_io::text::cp1252_decode;
use std::sync::OnceLock;

/// A compound by its exact `Compound.dat` name, `%` included.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompoundRef {
    pub name: String,
    /// Line of the data row, needed only for a name that occurs twice.
    pub source_line: Option<usize>,
}

impl From<&str> for CompoundRef {
    fn from(name: &str) -> Self {
        CompoundRef { name: name.into(), source_line: None }
    }
}

/// What TIN.exe fills in when an element is picked for a layer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ElementDefaults<'a> {
    pub z: i32,
    pub symbol: &'a str,
    pub name: &'a str,
    /// Natural atomic weight, the default for targets, in u.
    pub mass: f64,
    /// Mass of the most abundant isotope, the default for ions, in u.
    pub mai_mass: f64,
    /// Displacement energy in eV.
    pub ed: f64,
    /// Lattice binding energy in eV.
    pub el: f64,
    /// Surface binding energy in eV.
    pub es: f64,
    /// Density as a solid, in g/cm3.
    pub density: f64,
    /// Density as a gas, in g/cm3; 0 if the table has none.
    pub gas_density: f64,
    /// Solid for every element; a gas target is an explicit choice.
    pub phase: Phase,
}

#[derive(Debug, Clone)]
pub struct Catalog {
    atoms: Vec<AtomDataRecord>,
    compounds: Vec<CompoundRecord>,
    /// Blank lines after each compound's data row. Each one shifts the bonds
    /// SRIM reads by one slot.
    blank_lines: Vec<usize>,
}

impl Catalog {
    /// The tables SRIM-2013 ships, parsed once.
    pub fn stock() -> &'static Catalog {
        static STOCK: OnceLock<Catalog> = OnceLock::new();
        STOCK.get_or_init(|| Catalog::parse(embedded::ATOMDATA, embedded::COMPOUND).expect("embedded tables are valid"))
    }

    pub fn parse(atomdata: &[u8], compound: &[u8]) -> Result<Catalog> {
        let compounds = parse_compounds(compound)?;
        let text = cp1252_decode(compound)?;
        let lines: Vec<&str> = text.lines().collect();
        let blank_lines = compounds
            .iter()
            .map(|c| match lines.get(c.source_data_line - 1) {
                Some(line) if *line == c.raw_data_line => {
                    Ok(lines[c.source_data_line..].iter().take_while(|l| l.trim().is_empty()).count())
                }
                _ => Err(invalid(format!("Compound.dat line {}: unsupported line separator", c.source_data_line))),
            })
            .collect::<Result<_>>()?;
        Ok(Catalog { atoms: parse_atomdata(atomdata)?, compounds, blank_lines })
    }

    pub fn compounds(&self) -> &[CompoundRecord] {
        &self.compounds
    }

    pub fn atom(&self, z: i32) -> Result<&AtomDataRecord> {
        self.atoms.iter().find(|a| a.z == z).ok_or_else(|| invalid(format!("atomic number {z} must be in 1..92")))
    }

    pub fn element_defaults(&self, z: i32) -> Result<ElementDefaults<'_>> {
        let a = self.atom(z)?;
        let ed = match z {
            2 | 10 | 18 | 36 | 54 => 5.0,
            1 => 10.0,
            14 | 32 => 15.0,
            6..=8 => 28.0,
            _ => 25.0,
        };
        let el = match z {
            2 | 10 | 18 | 36 | 54 => 1.0,
            14 | 32 => 2.0,
            _ => 3.0,
        };
        Ok(ElementDefaults {
            z,
            symbol: &a.symbol,
            name: &a.name,
            mass: a.natural_weight,
            mai_mass: a.mai_weight,
            ed,
            el,
            es: if a.heat_sublimation == 0.0 { 2.0 } else { a.heat_sublimation },
            density: a.density_g_cm3,
            gas_density: a.gas_density_g_cm3,
            phase: Phase::Solid,
        })
    }

    /// The record `choice` names, with the blank lines after its data row.
    pub(crate) fn compound(&self, choice: &CompoundRef) -> Result<(&CompoundRecord, usize)> {
        let named: Vec<usize> = (0..self.compounds.len()).filter(|i| self.compounds[*i].name == choice.name).collect();
        let found: Vec<usize> = match choice.source_line {
            Some(line) => named.iter().copied().filter(|i| self.compounds[*i].source_data_line == line).collect(),
            None => named.clone(),
        };
        match (found.as_slice(), named.len()) {
            ([i], _) => Ok((&self.compounds[*i], self.blank_lines[*i])),
            (_, 0) => Err(invalid(format!("unknown exact compound name: {}", choice.name))),
            ([], _) => Err(invalid(format!("compound_source_line does not identify a record named {}", choice.name))),
            _ => Err(invalid(format!("ambiguous compound name, specify compound_source_line: {}", choice.name))),
        }
    }
}
