//! `TRIM.IN` as TIN.exe writes it.
//!
//! The layout follows the `Print #` statements of TIN.exe (0x47646e to
//! 0x47ae1c). A number field is `Right$(Space$(8) & Str$(x), width)`, which
//! has two consequences:
//!
//! - A field wider than 8 grows with its number: an energy takes 11 columns
//!   for `10` and 12 for `200`.
//! - Nothing separates two fields. A number that fills its field runs into the
//!   one before it (`92` and `235.0439` give `92235.0439`), so such a choice is
//!   an error here.
//!
//! `Str$` comes from `srim_io::vbfmt`, which agrees with the captured files.
//! Those were made under Wine. Microsoft's OLEAUT32 writes some small numbers
//! differently, `.000031` instead of `3.1E-05`; TRIM reads the same number.

use crate::catalog::{Catalog, CompoundRef};
use crate::chemistry::correction;
use crate::error::{invalid, unsupported, Result};
use crate::json::Json;
use crate::{CorrectionChoice, Ion, Mass, Phase};
use srim_io::tables::AtomDataRecord;
use srim_io::vbfmt::{lset, print_zones, vb_cstr, vb_print_num, vb_str};
use srim_io::VbNum;
use srim_x87::raw::{add, div, mul, sub};

/// Everything TIN.exe needs for one `TRIM.IN`.
#[derive(Debug, Clone, PartialEq)]
pub struct TrimChoice {
    pub ion: Ion,
    /// Cut to 40 characters in the file.
    pub title: String,
    pub layers: Vec<LayerChoice>,
    /// keV
    pub energy_kev: f64,
    /// Degrees from the surface normal.
    pub angle: f64,
    /// Number of ions.
    pub nions: u32,
    /// Ions between two automatic saves.
    pub autosave: u32,
    /// Correction on the ion line. By default that of the last layer, or 1 if
    /// it is outside 0.5 to 1.5.
    pub bragg_ion: Option<f64>,
    /// Damage calculation, 1 to 8.
    pub mode: u8,
    /// Random number seed and the "Reminders" number, which TIN.exe leaves 0.
    pub seeds: [i32; 2],
    pub files: FileFlags,
    /// Plot type (0 to 5) and depth window in Å. By default type 0 over the
    /// whole target.
    pub plot: Option<(u8, f64, f64)>,
    /// Number on the "Stopping Power Version" line.
    pub stopping_version: i32,
}

impl TrimChoice {
    /// A choice with the defaults of the choice format: 10 keV, 99999 ions,
    /// mode 1, no output files.
    pub fn new(ion: Ion, title: impl Into<String>, layers: Vec<LayerChoice>) -> Self {
        TrimChoice {
            ion,
            title: title.into(),
            layers,
            energy_kev: 10.0,
            angle: 0.0,
            nions: 99999,
            autosave: 10000,
            bragg_ion: None,
            mode: 1,
            seeds: [0, 0],
            files: FileFlags::default(),
            plot: None,
            stopping_version: 0,
        }
    }
}

/// Output files TRIM writes.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct FileFlags {
    pub ranges: bool,
    pub backscattered: bool,
    pub transmitted: bool,
    pub sputtered: bool,
    /// 0 none, 1 ion collisions, 2 ion and recoil collisions.
    pub collisions: u8,
    /// Energy step of `EXYZ.txt` in eV; 0 for no file.
    pub exyz: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LayerChoice {
    pub target: LayerTarget,
    /// Å
    pub width: f64,
    /// By default the compound name without `%`, or `Layer 1`.
    pub name: Option<String>,
    /// By default the compound's density, or a calculated one for element
    /// lists and changed counts.
    pub density: Option<Density>,
    /// By default gas for compounds below 0.1 g/cm3, solid for the rest.
    pub phase: Option<Phase>,
    pub correction_choice: CorrectionChoice,
    /// Replaces the correction `correction_choice` gives.
    pub correction: Option<f64>,
}

impl LayerChoice {
    pub fn new(target: LayerTarget, width: f64) -> Self {
        LayerChoice {
            target,
            width,
            name: None,
            density: None,
            phase: None,
            correction_choice: CorrectionChoice::Keep,
            correction: None,
        }
    }

    /// A dictionary compound.
    pub fn compound(compound: impl Into<CompoundRef>, width: f64) -> Self {
        LayerChoice::new(LayerTarget::Compound { compound: compound.into(), counts: None }, width)
    }

    /// Elements by atom count.
    pub fn elements(elements: Vec<ElementChoice>, width: f64) -> Self {
        LayerChoice::new(LayerTarget::Elements { elements, basis: Basis::Atom }, width)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum LayerTarget {
    Compound {
        compound: CompoundRef,
        /// Replaces the counts of the record, in its element order.
        counts: Option<Vec<f64>>,
    },
    Elements { elements: Vec<ElementChoice>, basis: Basis },
}

/// Whether element counts are numbers of atoms or masses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Basis {
    Atom,
    Mass,
}

/// Density in g/cm3.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Density {
    /// Elemental densities weighted by atom fraction, like the GUI.
    Calculated,
    Value(f64),
}

/// An element of a layer. `None` takes the [element default].
///
/// [element default]: crate::element_defaults
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ElementChoice {
    pub z: i32,
    pub count: VbNum,
    pub mass: Mass,
    /// Displacement, lattice and surface binding energy in eV.
    pub ed: Option<f64>,
    pub el: Option<f64>,
    pub es: Option<f64>,
}

impl ElementChoice {
    /// `count` atoms of natural isotope mix with default energies.
    pub fn new(z: i32, count: impl Into<VbNum>) -> Self {
        ElementChoice { z, count: count.into(), mass: Mass::Natural, ed: None, el: None, es: None }
    }
}

// ------------------------------------------------------------- resolution

struct Atom<'a> {
    data: &'a AtomDataRecord,
    mass: f32,
    /// Displacement, lattice and surface energy.
    energies: [f64; 3],
}

struct Layer<'a> {
    name: String,
    width: f64,
    density: f64,
    phase: Phase,
    correction: f32,
    atoms: Vec<Atom<'a>>,
    /// Atom fractions of `atoms`.
    shares: Vec<f64>,
}

/// `CSng` of a choice. A whole number must come through the 7 digits of its
/// `Str$` unchanged, so that no energy or depth is altered silently.
fn single(name: &str, value: f64) -> Result<f32> {
    let r4 = value as f32;
    if !value.is_finite() || r4.is_infinite() {
        return Err(invalid(format!("{name} is outside finite R4 range")));
    }
    if value == value.trunc() && vb_str(r4).trim().parse() != Ok(value) {
        return Err(invalid(format!("{name}: whole number {value} needs more than the 7 digits SRIM writes")));
    }
    Ok(r4)
}

fn positive(name: &str, value: f64) -> Result<f64> {
    if value.is_finite() && value > 0.0 { Ok(value) } else { Err(invalid(format!("{name} must be positive and finite"))) }
}

/// A positive value that is still positive as a Single.
pub(crate) fn positive_single(name: &str, value: f64) -> Result<f32> {
    let r4 = positive(name, value)? as f32;
    if r4 > 0.0 && r4.is_finite() { Ok(r4) } else { Err(invalid(format!("{name} is outside finite R4 range"))) }
}

/// Check edited counts of a dictionary compound against the range in which
/// TIN.exe was observed.
fn check_edited(counts: &[f64], expected: usize) -> Result<()> {
    if counts.len() != expected {
        return Err(invalid("counts must have one entry per stock compound component"));
    }
    if !counts.iter().all(|c| (-32768.0..=16777217.0).contains(c)) {
        return Err(invalid("counts must be in the supported range -32768..16777217"));
    }
    if counts.iter().any(|c| *c <= 0.0) {
        if counts.iter().any(|c| *c != c.trunc()) {
            return Err(unsupported("nonpositive stock counts require integral counts"));
        }
    } else if counts.iter().any(|c| *c < 1.0) {
        return Err(invalid("positive stock counts must be at least 1"));
    }
    if counts.iter().sum::<f64>() > 16777218.0 {
        return Err(unsupported("stock count total exceeds the largest captured input"));
    }
    Ok(())
}

fn sum(values: &[f64]) -> f64 {
    values.iter().fold(0.0, |total, v| add(total, *v))
}

/// Counts as TIN.exe stores them, all in Double: numbers of atoms or, from
/// masses, the atom percentages `100 * q / sum(q)` with `q = m / sum(m) / A`
/// (0x48ac50 to 0x48b1b7).
fn chosen_counts(choices: &[ElementChoice], basis: Basis, atoms: &[Atom]) -> Result<Vec<f64>> {
    for e in choices {
        positive("count", e.count.as_f64())?;
    }
    let whole = |e: &ElementChoice| if let VbNum::Int(v) = e.count { Some(i64::from(v)) } else { None };
    if choices.iter().map(whole).sum::<Option<i64>>().is_some_and(|total| total > 2147483647) {
        return Err(unsupported("counts above a signed I4 total are not reproduced"));
    }
    let counts: Vec<f64> = choices.iter().map(|e| e.count.as_f64()).collect();
    if basis == Basis::Atom {
        return Ok(counts);
    }
    let total = sum(&counts);
    let moles: Vec<f64> =
        choices.iter().zip(atoms).map(|(e, a)| div(div(e.count.as_f64(), total), e.mass.value(a.data))).collect();
    let all = sum(&moles);
    Ok(moles.iter().map(|q| div(mul(100.0, *q), all)).collect())
}

/// The density the GUI calculates, from Single atom fractions. For edited
/// counts the counts and their running total are Single too.
fn calculated_density(counts: &[f64], edited: bool, atoms: &[Atom], phase: Phase) -> Result<f64> {
    let stored = |v: f64| if edited { f64::from(v as f32) } else { v };
    let total = counts.iter().fold(0.0, |t, c| stored(t + stored(*c)));
    let density = counts.iter().zip(atoms).fold(0.0, |sum, (count, atom)| {
        let rho = if phase == Phase::Gas { atom.data.gas_density_g_cm3 } else { atom.data.density_g_cm3 };
        sum + f64::from((stored(*count) / total) as f32) * rho
    });
    positive("calculated density", density)
}

/// Atom fractions as the writer normalizes them, in Double.
fn shares(counts: &[f64]) -> Result<Vec<f64>> {
    let total = positive("composition total", sum(counts))?;
    let factor = div(100.0, total);
    Ok(counts.iter().map(|c| div(mul(*c, factor), 100.0)).collect())
}

/// `x - (x * scale - Int(x * scale + 0.5)) / scale`
fn rounded(x: f64, scale: f64) -> f64 {
    let scaled = mul(x, scale);
    sub(x, div(sub(scaled, add(scaled, 0.5).floor()), scale))
}

impl LayerChoice {
    fn resolve<'a>(&self, catalog: &'a Catalog, ion_z: i32) -> Result<Layer<'a>> {
        let (choices, basis, record) = match &self.target {
            LayerTarget::Compound { compound, .. } => {
                let (record, blanks) = catalog.compound(compound)?;
                let choices = record.components.iter().map(|c| ElementChoice::new(c.atomic_number, c.percentage)).collect();
                (choices, if record.is_mass_percent { Basis::Mass } else { Basis::Atom }, Some((record, blanks)))
            }
            LayerTarget::Elements { elements, basis } => (elements.clone(), *basis, None),
        };
        if choices.is_empty() {
            return Err(invalid("custom layer needs at least one element"));
        }
        let atoms = choices
            .iter()
            .map(|e| {
                let data = catalog.atom(e.z)?;
                let d = catalog.element_defaults(e.z)?;
                Ok(Atom {
                    data,
                    mass: positive_single("target mass", e.mass.value(data))?,
                    energies: [e.ed.unwrap_or(d.ed), e.el.unwrap_or(d.el), e.es.unwrap_or(d.es)],
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let (counts, edited) = match &self.target {
            LayerTarget::Compound { counts: Some(counts), .. } => {
                check_edited(counts, atoms.len())?;
                (counts.clone(), true)
            }
            _ => (chosen_counts(&choices, basis, &atoms)?, false),
        };
        let shares = shares(&counts)?;

        let correction = match (self.correction, self.correction_choice, record) {
            (Some(value), ..) => value,
            (None, CorrectionChoice::Keep, Some((record, blanks))) => correction(record, blanks, ion_z, true)?.scalar,
            _ => 1.0,
        };
        let thin = record.is_some_and(|(r, _)| r.density_g_cm3 < 0.1);
        let phase = self.phase.unwrap_or(if thin { Phase::Gas } else { Phase::Solid });
        let density = match (self.density, record) {
            (Some(Density::Value(v)), _) => positive("density", v)?,
            (None, Some((record, _))) if !edited => record.density_g_cm3,
            _ => calculated_density(&counts, edited, &atoms, phase)?,
        };
        // The writer rounds the text of the density box, which has 15 digits.
        let density = rounded(vb_cstr(density).parse().unwrap(), 1e8);
        if density <= 0.0 {
            return Err(invalid("density rounds to 0 in the 8 decimals of TRIM.IN"));
        }
        Ok(Layer {
            name: match (&self.name, record) {
                (Some(name), _) => plain_text("layer name", name)?.into(),
                (None, Some((record, _))) => record.name.trim_start_matches('%').into(),
                (None, None) => "Layer 1".into(),
            },
            width: positive("width", self.width)?,
            density,
            phase,
            correction: positive_single("correction", correction)?,
            atoms,
            shares,
        })
    }
}

fn plain_text<'a>(name: &str, text: &'a str) -> Result<&'a str> {
    if text.contains(['"', '\r', '\n']) {
        return Err(invalid(format!("{name} cannot contain quotes or line breaks")));
    }
    Ok(text)
}

// ---------------------------------------------------------------- writing

/// Append `Right$(Space$(pad) & Str$(x), width)`.
fn field(line: &mut String, name: &str, x: impl Into<VbNum>, pad: usize, width: usize) -> Result<()> {
    let text = " ".repeat(pad) + &vb_str(x);
    let token = text.trim_start();
    if token.len() > width {
        return Err(invalid(format!("{name}: {token} does not fit its {width}-character field")));
    }
    if token.len() == width && !line.is_empty() && !line.ends_with(' ') {
        return Err(invalid(format!("{name}: {token} would run into the number before it in TRIM.IN")));
    }
    line.push_str(&text[text.len() - width.min(text.len())..]);
    Ok(())
}

impl TrimChoice {
    /// The bytes of `TRIM.IN`.
    pub fn build(&self, catalog: &Catalog) -> Result<Vec<u8>> {
        let ion = catalog.atom(self.ion.z)?;
        let ion_mass = positive_single("ion.mass", self.ion.mass.value(ion))?;
        let layers = self.layers.iter().map(|l| l.resolve(catalog, ion.z)).collect::<Result<Vec<_>>>()?;
        let atoms: Vec<&Atom> = layers.iter().flat_map(|l| &l.atoms).collect();
        if !(1..=8).contains(&atoms.len()) {
            return Err(invalid("a target needs layers and 1..8 atom slots"));
        }
        if !(1..=8).contains(&self.mode) {
            return Err(invalid("mode must be in 1..8"));
        }
        if self.files.collisions > 2 {
            return Err(invalid("collision flag must be 0, 1 or 2"));
        }
        if self.nions == 0 {
            return Err(invalid("nions must be positive"));
        }
        if !(0.0..90.0).contains(&self.angle) {
            return Err(invalid("angle must be at least 0 and below 90 degrees"));
        }
        if self.files.exyz < 0.0 {
            return Err(invalid("EXYZ step must not be negative"));
        }
        let bragg = self.bragg_ion.unwrap_or_else(|| {
            let last = f64::from(layers[layers.len() - 1].correction);
            if (0.5..=1.5).contains(&last) { last } else { 1.0 }
        });
        let (plot_type, xmin, xmax) = self.plot.unwrap_or((0, 0.0, layers.iter().map(|l| l.width).sum()));
        if plot_type > 5 {
            return Err(invalid("plot type must be in 0..5"));
        }

        let mut out: Vec<String> = vec![
            "==> SRIM-2013.00 This file controls TRIM Calculations.".into(),
            "Ion: Z1 ,  M1,  Energy (keV), Angle,Number,Bragg Corr,AutoSave Number.".into(),
        ];
        let mut line = String::new();
        field(&mut line, "ion.z", ion.z, 8, 6)?;
        field(&mut line, "ion.mass", ion_mass, 8, 8)?;
        field(&mut line, "energy_kev", single("energy_kev", positive("energy_kev", self.energy_kev)?)?, 8, 12)?;
        field(&mut line, "angle", single("angle", self.angle)?, 8, 8)?;
        field(&mut line, "nions", f64::from(self.nions), 8, 8)?;
        line.push(' ');
        field(&mut line, "bragg_ion", single("bragg_ion", bragg)?, 8, 8)?;
        line.push(' ');
        field(&mut line, "autosave", f64::from(self.autosave), 8, 8)?;
        out.push(line);

        out.push("Cascades(1=No;2=Full;3=Sputt;4-5=Ions;6-7=Neutrons), Random Number Seed, Reminders".into());
        let mut line = " ".repeat(15);
        field(&mut line, "mode", i32::from(self.mode), 8, 8)?;
        line += &" ".repeat(20);
        field(&mut line, "seeds[0]", self.seeds[0], 16, 16)?;
        field(&mut line, "seeds[1]", self.seeds[1], 8, 8)?;
        out.push(line);

        out.push("Diskfiles (0=no,1=yes): Ranges, Backscatt, Transmit, Sputtered, Collisions(1=Ion;2=Ion+Recoils), Special EXYZ.txt file".into());
        let f = &self.files;
        let mut line = " ".repeat(19);
        for (gap, width, flag) in [
            (0, 8, i32::from(f.ranges)),
            (0, 8, i32::from(f.backscattered)),
            (8, 4, i32::from(f.transmitted)),
            (0, 8, i32::from(f.sputtered)),
            (8, 8, i32::from(f.collisions)),
        ] {
            line += &" ".repeat(gap);
            field(&mut line, "flags", flag, 8, width)?;
        }
        line += &" ".repeat(24);
        field(&mut line, "EXYZ step", single("EXYZ step", f.exyz)?, 8, 8)?;
        out.push(line);

        out.push("Target material : Number of Elements & Layers".into());
        let mut line = format!("\"{}\"", lset(plain_text("title", &self.title)?, 40));
        field(&mut line, "elements", atoms.len() as i32, 8, 8)?;
        line += &" ".repeat(8);
        field(&mut line, "layers", layers.len() as i32, 8, 8)?;
        out.push(line);

        out.push("PlotType (0-5); Plot Depths: Xmin, Xmax(Ang.) [=0 0 for Viewing Full Target]".into());
        let mut line = String::new();
        field(&mut line, "plot type", i32::from(plot_type), 8, 8)?;
        // TIN.exe pads Xmin before `Str$`, which drops the padding again.
        line += &" ".repeat(24);
        field(&mut line, "plot Xmin", single("plot Xmin", xmin)?, 0, 16)?;
        field(&mut line, "plot Xmax", single("plot Xmax", xmax)?, 16, 16)?;
        out.push(line);

        // TIN.exe keeps repeated elements apart and then writes the atom rows
        // without the print zone. An atom of a gas layer never counts as a
        // repeat of an earlier one.
        let slots: Vec<(Phase, &Atom)> = layers.iter().flat_map(|l| l.atoms.iter().map(|a| (l.phase, a))).collect();
        let repeats = slots.iter().enumerate().any(|(i, (phase, atom))| {
            let same = |(_, other): &(Phase, &Atom)| other.data.z == atom.data.z && other.mass == atom.mass;
            *phase == Phase::Solid && slots[..i].iter().any(same)
        });
        out.push("Target Elements:    Z   Mass(amu)".into());
        for (i, atom) in atoms.iter().enumerate() {
            let label = format!("Atom {} = {} =", i + 1, atom.data.symbol);
            let mut numbers = String::new();
            field(&mut numbers, "element z", atom.data.z, 8, 8)?;
            field(&mut numbers, "element mass", atom.mass, 8, 8)?;
            out.push(if repeats { label + &numbers } else { print_zones(&[label, numbers]) });
        }

        let mut line = String::from("Layer   Layer Name /               Width Density  ");
        for atom in &atoms {
            line += &format!("{:>8}", format!("{}({})", atom.data.symbol, atom.data.z));
        }
        out.push(line);
        out.push(String::from("Numb.   Description                (Ang) (g/cm3)  ") + &"  Stoich".repeat(atoms.len()));
        let mut start = 0;
        for (i, layer) in layers.iter().enumerate() {
            let mut line = lset(&vb_str(i as i32 + 1), 8) + "\"" + layer.name.trim_matches(' ') + "\"";
            line += &" ".repeat(10);
            line += &vb_str(single("width", layer.width)?);
            line.push(' ');
            line += &vb_str(layer.density);
            for slot in 0..atoms.len() {
                let share = slot.checked_sub(start).and_then(|k| layer.shares.get(k)).copied().unwrap_or(0.0);
                field(&mut line, "atom fraction", rounded(share, 1e6), 9, 8)?;
            }
            start += layer.atoms.len();
            out.push(line);
        }

        out.push("0  Target layer phases (0=Solid, 1=Gas)".into());
        out.push(layers.iter().map(|l| format!("{} ", l.phase as i32)).collect());
        out.push("Target Compound Corrections (Bragg)".into());
        out.push(layers.iter().map(|l| vb_str(l.correction) + "  ").collect());
        for (k, kind) in ["displacement", "lattice binding", "surface binding"].iter().enumerate() {
            out.push(format!("Individual target atom {kind} energies (eV)"));
            let name = format!("{kind} energy");
            let mut line = String::new();
            for atom in &atoms {
                field(&mut line, &name, single(&name, atom.energies[k])?, 8, 8)?;
            }
            out.push(line);
        }
        out.push("Stopping Power Version (1=2011, 0=2011)".into());
        out.push(vb_print_num(self.stopping_version));
        Ok(srim_io::text::latin1_encode(&(out.join("\r\n") + "\r\n"))?)
    }

    /// Read the choice format of `srim-py`. Unknown members are ignored.
    pub fn from_json(json: &Json) -> Result<Self> {
        json.members("TRIM input")?;
        let layers = json.require("layers")?.array("layers")?.iter().map(LayerChoice::from_json).collect::<Result<_>>()?;
        let mut c = TrimChoice::new(Ion::from_json(json.require("ion")?)?, json.require("title")?.text("title")?, layers);
        if let Some(v) = json.get("energy_kev") {
            c.energy_kev = v.number("energy_kev")?;
        }
        if let Some(v) = json.get("angle") {
            c.angle = v.number("angle")?;
        }
        if let Some(v) = json.get("nions") {
            c.nions = v.whole("nions")?;
        }
        if let Some(v) = json.get("autosave") {
            c.autosave = v.whole("autosave")?;
        }
        c.bragg_ion = json.get("bragg_ion").map(|v| v.number("bragg_ion")).transpose()?;
        if let Some(v) = json.get("mode") {
            c.mode = v.integer("mode")?;
        }
        if let Some(v) = json.get("seeds") {
            let seeds = v.array("seeds")?.iter().map(|s| s.integer("seeds")).collect::<Result<Vec<_>>>()?;
            c.seeds = seeds.try_into().map_err(|_| invalid("seeds must be two integers"))?;
        }
        if let Some(v) = json.get("flags") {
            let [ranges, backscattered, transmitted, sputtered, collisions, exyz] = v.array("flags")? else {
                return Err(invalid("flags must be six file flags"));
            };
            let on = |v: &Json| match v.integer::<u8>("flags") {
                Ok(n @ 0..=1) => Ok(n == 1),
                _ => Err(invalid("the first four flags must be 0 or 1")),
            };
            c.files = FileFlags {
                ranges: on(ranges)?,
                backscattered: on(backscattered)?,
                transmitted: on(transmitted)?,
                sputtered: on(sputtered)?,
                collisions: collisions.integer("collision flag")?,
                exyz: exyz.number("EXYZ step")?,
            };
        }
        if let Some(v) = json.get("plot") {
            let [kind, xmin, xmax] = v.array("plot")? else {
                return Err(invalid("plot must be the plot type, Xmin and Xmax"));
            };
            c.plot = Some((kind.whole("plot type")?, xmin.number("plot Xmin")?, xmax.number("plot Xmax")?));
        }
        if let Some(v) = json.get("stopping_version") {
            c.stopping_version = v.integer("stopping_version")?;
        }
        Ok(c)
    }
}

impl LayerChoice {
    fn from_json(json: &Json) -> Result<Self> {
        json.members("layer")?;
        let target = match json.get("compound") {
            Some(name) => LayerTarget::Compound {
                compound: CompoundRef::from_json(name, json)?,
                counts: json.get("counts").map(|v| v.numbers("counts")).transpose()?,
            },
            None if json.get("counts").is_some() => {
                return Err(invalid("counts override requires a stock compound selection"));
            }
            None => LayerTarget::Elements {
                elements: json.require("elements")?.array("elements")?.iter().map(ElementChoice::from_json).collect::<Result<_>>()?,
                basis: match json.get("basis").map(|v| v.text("basis")).transpose()? {
                    None | Some("atom") => Basis::Atom,
                    Some("mass") => Basis::Mass,
                    _ => return Err(invalid("basis must be atom or mass")),
                },
            },
        };
        let mut c = LayerChoice::new(target, json.require("width")?.number("width")?);
        c.name = json.get("name").map(|v| v.text("name").map(String::from)).transpose()?;
        c.density = match json.non_null("density") {
            None => None,
            Some(Json::String(s)) if s == "calculated" => Some(Density::Calculated),
            Some(v) => Some(Density::Value(v.number("density")?)),
        };
        c.phase = json.get("phase").map(Phase::from_json).transpose()?;
        if let Some(v) = json.get("correction_choice") {
            c.correction_choice = CorrectionChoice::from_json(v)?;
        }
        c.correction = json.get("correction").map(|v| v.number("correction")).transpose()?;
        Ok(c)
    }
}

impl ElementChoice {
    fn from_json(json: &Json) -> Result<Self> {
        json.members("element")?;
        let count = match json.get("count") {
            None => VbNum::Int(1),
            Some(v) => count_from_json(v, "count")?,
        };
        let mut c = ElementChoice::new(json.require("z")?.integer("element z")?, count);
        if let Some(v) = json.get("mass") {
            c.mass = Mass::from_json(v)?;
        }
        let energy = |key: &str| json.get(key).map(|v| v.number(key)).transpose();
        (c.ed, c.el, c.es) = (energy("ed")?, energy("el")?, energy("es")?);
        Ok(c)
    }
}

/// A count keeps whether it was written as an integer.
fn count_from_json(v: &Json, name: &str) -> Result<VbNum> {
    let number = v.number(name)?;
    match v {
        Json::Number(text) if !text.contains(['.', 'e', 'E']) => match text.parse::<i32>() {
            Ok(n) => Ok(VbNum::Int(n)),
            Err(_) if number > 0.0 => Err(unsupported("counts above a signed I4 total are not reproduced")),
            Err(_) => Err(invalid(format!("{name} must be positive and finite"))),
        },
        _ => Ok(VbNum::Double(number)),
    }
}
