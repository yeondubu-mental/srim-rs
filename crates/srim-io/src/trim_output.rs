//! The eight distribution files TRIM writes at the end of a calculation:
//! `RANGE.txt`, `LATERAL.txt`, `IONIZ.txt`, `PHONON.txt`, `E2RECOIL.txt`,
//! `VACANCY.txt`, `NOVAC.txt` and `TDATA.txt`.
//!
//! Arithmetic follows the VB5 Variant rules of the native writers: the type of
//! each operand decides whether a result is Integer, Long, Single or Double,
//! and every operation runs with a 64-bit significand before its store.
//! None of these files contains the calculation date.

use crate::checkpoint::{RestoreArrays, Tally, Tdata, Variant};
use crate::num::numbers;
use crate::text::CrlfWriter;
use crate::trimin::TrimInput;
use crate::vbfmt::{lset, right_field, rset, vb_cstr, vb_format, vb_str};
use crate::x87::{power, F80};
use crate::{Error, Result, VbNum};
use std::path::Path;

const BINS: usize = 100;

/// Symbols in atomic-number order.
const SYMBOLS: &str = "H He Li Be B C N O F Ne Na Mg Al Si P S Cl Ar K Ca Sc Ti V Cr Mn Fe Co Ni Cu Zn Ga Ge As Se Br Kr \
    Rb Sr Y Zr Nb Mo Tc Ru Rh Pd Ag Cd In Sn Sb Te I Xe Cs Ba La Ce Pr Nd Pm Sm Eu Gd Tb Dy Ho Er Tm Yb Lu Hf Ta W Re Os \
    Ir Pt Au Hg Tl Pb Bi Po At Rn Fr Ra Ac Th Pa U";

/// Element symbol of atomic number `z` (1..=92), right-aligned in two columns.
pub fn symbol2(z: i32) -> Option<String> {
    let index = usize::try_from(z).ok()?.checked_sub(1)?;
    SYMBOLS.split_whitespace().nth(index).map(|s| rset(s, 2))
}

// ------------------------------------------------------ Variant arithmetic

#[derive(Clone, Copy, PartialEq)]
enum Op {
    Add,
    Sub,
    Mul,
    Div,
}

fn register(v: Variant) -> F80 {
    F80::from(v.as_f64())
}

fn binary(op: Op, a: Variant, b: Variant) -> Result<Variant> {
    if a == Variant::Null || b == Variant::Null {
        return Ok(Variant::Null);
    }
    let (x, y) = (register(a), register(b));
    let z = match op {
        Op::Add => x + y,
        Op::Sub => x - y,
        Op::Mul => x * y,
        Op::Div if b.as_f64() == 0.0 => return Err(Error::Runtime(11, "Division by zero")),
        Op::Div => x / y,
    };
    let is_single = |v| matches!(v, Variant::R4(_));
    let is_long = |v| matches!(v, Variant::I4(_));
    let is_double = |v| matches!(v, Variant::R8(_));
    if is_double(a) || is_double(b) {
        return Ok(Variant::R8(z.to_f64()));
    }
    if !is_long(a) && !is_long(b) && (op == Op::Div || is_single(a) || is_single(b)) {
        let single = z.to_f32();
        return Ok(if single.is_finite() { Variant::R4(single) } else { Variant::R8(z.to_f64()) });
    }
    let value = z.to_f64();
    if op == Op::Div || is_single(a) || is_single(b) || !(-2147483648.0..=2147483647.0).contains(&value) {
        return Ok(Variant::R8(value));
    }
    let value = value as i32;
    Ok(if is_long(a) || is_long(b) { Variant::I4(value) } else { VbNum::Int(value).into() })
}

fn add(a: Variant, b: Variant) -> Result<Variant> {
    binary(Op::Add, a, b)
}
fn sub(a: Variant, b: Variant) -> Result<Variant> {
    binary(Op::Sub, a, b)
}
fn mul(a: Variant, b: Variant) -> Result<Variant> {
    binary(Op::Mul, a, b)
}
fn div(a: Variant, b: Variant) -> Result<Variant> {
    binary(Op::Div, a, b)
}
fn square(a: Variant) -> Variant {
    Variant::R8(power(a.as_f64(), 2.0))
}
fn sqrt(v: f64) -> Result<f64> {
    if v < 0.0 {
        return Err(Error::Runtime(5, "Invalid procedure call or argument"));
    }
    Ok(F80::from(v).sqrt().to_f64())
}
fn int(v: i32) -> Variant {
    VbNum::Int(v).into()
}

/// Conversion to a Long, ties to even.
fn to_long(v: Variant) -> Result<i32> {
    let v = v.as_f64().round_ties_even();
    if !(-2147483648.0..=2147483647.0).contains(&v) {
        return Err(Error::Runtime(6, "Overflow"));
    }
    Ok(v as i32)
}

/// `Format$`; Empty and Null give the empty string.
fn format(v: Variant, mask: &str) -> Result<String> {
    if matches!(v, Variant::Empty | Variant::Null) { Ok(String::new()) } else { vb_format(v.to_num(), mask) }
}

fn cstr(v: Variant) -> String {
    vb_cstr(v.to_num())
}

fn str_value(v: Variant) -> String {
    vb_str(v.to_num())
}

fn left(s: &str, count: usize) -> String {
    s.chars().take(count).collect()
}

// ------------------------------------------------------------------- state

/// The ion or one target element.
#[derive(Debug, Clone, PartialEq)]
pub struct AtomState {
    /// Two characters.
    pub symbol: String,
    pub z: i32,
    pub mass: Variant,
    /// Displacement, lattice and surface energies (eV) used by the run.
    pub ed: Variant,
    pub lattice: Variant,
    pub surface: Variant,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LayerState {
    pub name: String,
    /// Angstrom
    pub width: Variant,
    /// Depth of the layer bottom.
    pub depth: Variant,
    /// g/cm3
    pub density: f32,
    /// Atoms per cubic Angstrom.
    pub number_density: Variant,
    /// Atomic fraction of each target element.
    pub fractions: Vec<f32>,
}

/// Scalars a calculation accumulates beside its tally arrays.
#[derive(Debug, Clone, PartialEq)]
pub struct RunTotals {
    /// Ions started.
    pub completed: i32,
    /// Remaining energy (eV) of the last ion.
    pub last_energy: Variant,
    pub backscattered: i32,
    pub transmitted: i32,
    pub vacancies: Variant,
    pub replacements: Variant,
    pub vacancies_per_ion: Variant,
    /// Projected, lateral and radial range, and their straggling.
    pub mean: [Variant; 3],
    pub spread: [Variant; 3],
    /// Sums of depth to the powers 1 to 4 over the stopped ions.
    pub moments: [f64; 4],
}

impl RunTotals {
    /// The totals as `TDATA.sav` keeps them.
    ///
    /// That file rounds sums to six digits and averages to five. Averages that
    /// agree with the sums are recomputed from them, which keeps one digit more.
    /// The skewness and kurtosis lines of RANGE.txt need the unrounded sums: from
    /// this source their last digits generally differ from the original file.
    pub fn from_tdata(tdata: &Tdata) -> Result<Self> {
        let missing = || Error::format("TDATA.sav: statistics are incomplete");
        let real = |v: &VbNum| v.as_f64();
        let line = |i: usize| -> Result<Vec<f64>> {
            Ok(numbers(tdata.lines.get(i).ok_or_else(missing)?)?.iter().map(real).collect())
        };
        let [range, straggling, vacancies_per_ion] = line(13)?[..] else { return Err(missing()) };
        let [radial, radial_spread, lateral, lateral_spread, ..] = line(18)?[..] else { return Err(missing()) };
        let sums: Vec<f64> = tdata.sums.iter().map(real).collect();
        let [m1, m2, m3, m4, vacancies, replacements, ..] = sums[..] else { return Err(missing()) };
        let [y1, y2, r1, r2] = tdata.lateral.iter().map(real).collect::<Vec<_>>()[..] else { return Err(missing()) };
        let last_energy = match tdata.ion.first() {
            Some(crate::checkpoint::InputItem::Number(v)) => (*v).into(),
            _ => return Err(missing()),
        };
        let stopped = f64::from(tdata.current) - f64::from(tdata.backscattered) - f64::from(tdata.transmitted);
        let refine = |saved: f64, value: f64| -> Variant {
            let text = |v: f64, mask| if v.is_finite() { vb_format(v, mask).ok() } else { None };
            let agrees = |mask| text(value, mask).is_some() && text(value, mask) == text(saved, mask);
            Variant::R8(if agrees("0.0000E+00") { value } else { saved })
        };
        Ok(RunTotals {
            completed: tdata.current,
            last_energy,
            backscattered: tdata.backscattered,
            transmitted: tdata.transmitted,
            vacancies: Variant::R8(vacancies),
            replacements: Variant::R8(replacements),
            vacancies_per_ion: Variant::R8(vacancies_per_ion),
            mean: [refine(range, m1 / stopped), refine(lateral, y1 / stopped), refine(radial, r1 / stopped)],
            spread: [
                refine(straggling, (m2 / stopped - (m1 / stopped).powi(2)).abs().sqrt()),
                refine(lateral_spread, (y2 / stopped).abs().sqrt()),
                refine(radial_spread, (r2 / stopped - (r1 / stopped).powi(2)).abs().sqrt()),
            ],
            moments: [m1, m2, m3, m4],
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DamageModel {
    /// Full cascades.
    Full,
    /// Kinchin-Pease estimates.
    KinchinPease,
    /// Monolayer (sputtering) steps.
    Monolayer,
}

impl DamageModel {
    /// Model of a TRIM.IN calculation type (1..=8).
    pub fn from_cascade(cascade: i32) -> Self {
        match cascade {
            1 | 4 | 8 => DamageModel::KinchinPease,
            3 => DamageModel::Monolayer,
            _ => DamageModel::Full,
        }
    }
}

/// Everything the writers read, with the VB type of every number.
#[derive(Debug, Clone, PartialEq)]
pub struct DistributionState<'a> {
    pub target_name: String,
    /// Second heading; not printed when empty.
    pub title: String,
    pub model: DamageModel,
    /// Calculation type 3 (sputtering).
    pub sputtering: bool,
    /// keV
    pub energy: Variant,
    pub angle: Variant,
    /// The ion, then the target elements.
    pub atoms: Vec<AtomState>,
    pub layers: Vec<LayerState>,
    /// Plotted depth window (Angstrom), bin width and its inverse.
    pub xmin: Variant,
    pub xmax: Variant,
    pub bin_width: Variant,
    pub inverse_bin_width: Variant,
    /// Mean lattice binding energy (eV).
    pub average_lattice: Variant,
    pub totals: RunTotals,
    pub arrays: &'a RestoreArrays,
}

/// `====== TRIM Calc.= ...` heading of a run.
pub fn run_title(ion_z: i32, energy_kev: VbNum, layer_names: &[&str], depth: f64) -> Result<String> {
    let short = |v: f64| left(&vb_cstr(v), 4);
    let scaled = |v: f64, scale: f64| (F80::from(v) / F80::from(scale)).to_f64();
    let ev = mul(energy_kev.into(), int(1000))?.as_f64();
    let energy = match ev {
        _ if ev >= 1e9 => short(scaled(ev, 1e9)) + " GeV",
        _ if ev >= 1e6 => short(scaled(ev, 1e6)) + " MeV",
        _ if ev >= 1e3 => short(scaled(ev, 1e3)) + " keV",
        _ => short(ev.round_ties_even()) + " eV ",
    };
    let size = depth.abs();
    let (value, unit) = [(1e13, " km"), (1e10, " m"), (1e7, " mm"), (1e4, " um")]
        .into_iter()
        .find(|(limit, _)| size >= *limit)
        .map_or((size.round_ties_even(), " A"), |(limit, unit)| (scaled(size, limit), unit));
    // The last four of at most five characters.
    let digits = left(&vb_str(value), 5);
    let digits = &digits[digits.len().saturating_sub(4)..];
    let sign = if depth >= 0.0 { ' ' } else { '-' };
    let symbol = symbol2(ion_z).ok_or_else(|| Error::format(format!("unknown element Z={ion_z}")))?;
    let names = left(&layer_names.join("+"), 24);
    let title = format!("====== TRIM Calc.= {symbol}({energy}) ==> {names}({sign}{digits}{unit}) ");
    Ok(left(&(title + &"=".repeat(78)), 78))
}

/// Plot window: xmin, xmax, bin width, inverse bin width.
fn plot_window(input: &TrimInput, total: f64) -> Result<[Variant; 4]> {
    let short = |v: VbNum| match v {
        VbNum::Int(v) => i16::try_from(v).ok().map(i32::from),
        _ => None,
    };
    let full = input.xmax.as_f64() == 0.0;
    let xmin = input.xmin.into();
    let xmax = if full { Variant::R8(total) } else { input.xmax.into() };
    let integral = if full {
        // An Integer sum that leaves the Integer range is a Double.
        let sum: Option<i32> = input.layers.iter().map(|l| short(l.width)).sum();
        sum.filter(|v| i16::try_from(*v).is_ok())
    } else {
        short(input.xmax)
    };
    let span = short(input.xmin).zip(integral).map(|(a, b)| b - a).filter(|v| i16::try_from(*v).is_ok());
    let width = match span {
        Some(span) => div(int(span), int(100))?,
        None => div(Variant::R8(sub(xmax, xmin)?.as_f64()), int(100))?,
    };
    Ok([xmin, xmax, width, div(int(1), width)?])
}

impl<'a> DistributionState<'a> {
    /// Resolve the run input as TRIM does: normalized stoichiometry, default
    /// energies, plot window and heading.
    ///
    /// `dat_title` is the eighth line of TRIM.DAT ([`crate::trimin::TrimDat::title`]),
    /// which replaces the heading in calculation types 4 to 8. Pass `None` otherwise.
    /// With an event file open, a line of fewer than two characters does not (`0x43bb0c`).
    pub fn new(input: &TrimInput, arrays: &'a RestoreArrays, totals: RunTotals, dat_title: Option<&str>) -> Result<Self> {
        let count = input.elements.len();
        let lengths = [arrays.elements, input.ed.len(), input.lattice.len(), input.surface.len()];
        if count == 0 || input.layers.is_empty() || lengths != [count; 4] || input.layers.iter().any(|l| l.stoich.len() != count) {
            return Err(Error::format("target elements do not match the tally arrays"));
        }
        for tally in Tally::ALL {
            if arrays.tally(tally).len() != tally.cell_count(count) {
                return Err(Error::format(format!("{} has the wrong size", tally.file_name())));
            }
        }
        if arrays.yz_range.len() != 2 * BINS || arrays.yz_radial.len() != 2 * BINS {
            return Err(Error::format("YZRANGE#/YZRADIAL# have the wrong size"));
        }
        let symbol = |z| symbol2(z).ok_or_else(|| Error::format(format!("unknown element Z={z}")));
        let zero = int(0);
        let mut atoms = vec![AtomState {
            symbol: symbol(input.ion_z)?,
            z: input.ion_z,
            mass: Variant::R4(input.ion_mass.to_single()?),
            ed: zero,
            lattice: zero,
            surface: zero,
        }];
        for (k, element) in input.elements.iter().enumerate() {
            let first_ed = if input.ed[0].as_f64() > 0.0 { input.ed[0] } else { 20.into() };
            let or = |v: VbNum, default: VbNum| if v.as_f64() > 0.0 { v } else { default };
            // The first element keeps lattice and surface energies that are not positive.
            let binding = |v: VbNum, default: i32| if k == 0 { v } else { or(v, default.into()) };
            atoms.push(AtomState {
                symbol: symbol(element.z)?,
                z: element.z,
                mass: element.mass.into(),
                ed: or(input.ed[k], first_ed).into(),
                lattice: binding(input.lattice[k], 2).into(),
                surface: binding(input.surface[k], 4).into(),
            });
        }
        let mut layers = Vec::with_capacity(input.layers.len());
        let mut depth = Variant::R8(0.0);
        for layer in &input.layers {
            let raw = layer.stoich.iter().map(|v| v.to_single()).collect::<Result<Vec<f32>>>()?;
            let total: f32 = raw.iter().fold(0.0, |sum, v| sum + v);
            let fractions: Vec<f32> = raw.iter().map(|v| v / total).collect();
            let mut mass = Variant::Empty;
            for (fraction, atom) in fractions.iter().zip(&atoms[1..]) {
                mass = add(mass, mul(Variant::R4(*fraction), atom.mass)?)?;
            }
            depth = match layer.bottom {
                Some(v) => v.into(),
                None => add(depth, layer.width.into())?,
            };
            let density = layer.density.to_single()?;
            layers.push(LayerState {
                name: layer.name.clone(),
                width: layer.width.into(),
                depth,
                density,
                number_density: div(mul(Variant::R4(density), Variant::R8(0.6022))?, mass)?,
                fractions,
            });
        }
        let event_files =
            [input.file_backscatt, input.file_transmit, input.file_sputtered].contains(&1) || input.file_collisions > 0;
        let title = match dat_title {
            Some(title) if title.chars().count() > 1 || !event_files => title.to_owned(),
            _ if event_files => {
                let names: Vec<&str> = input.layers.iter().map(|l| l.name.as_str()).collect();
                run_title(input.ion_z, input.energy, &names, depth.as_f64())?
            }
            _ => String::new(),
        };
        let mut average_lattice = Variant::Empty;
        for value in &input.lattice {
            average_lattice = add(average_lattice, div((*value).into(), int(count as i32))?)?;
        }
        let [xmin, xmax, bin_width, inverse_bin_width] = plot_window(input, depth.as_f64())?;
        Ok(DistributionState {
            target_name: input.target_name.clone(),
            title,
            model: DamageModel::from_cascade(input.cascade),
            sputtering: input.cascade == 3,
            energy: input.energy.into(),
            angle: input.angle.into(),
            atoms,
            layers,
            xmin,
            xmax,
            bin_width,
            inverse_bin_width,
            average_lattice,
            totals,
            arrays,
        })
    }

    /// State of a saved run. `input` is its `TRIMIN.sav`.
    ///
    /// See [`RunTotals::from_tdata`] for what the rounding in TDATA.sav loses.
    pub fn from_restore(input: &TrimInput, arrays: &'a RestoreArrays, tdata: &Tdata, dat_title: Option<&str>) -> Result<Self> {
        Self::new(input, arrays, RunTotals::from_tdata(tdata)?, dat_title)
    }

    /// Text of one file as Latin-1 bytes with CRLF line endings.
    pub fn render(&self, file: DistributionFile) -> Result<Vec<u8>> {
        let mut writer = Writer { state: self, ions: self.ion_count()?, out: CrlfWriter::new() };
        match file {
            DistributionFile::Range => writer.range(),
            DistributionFile::Lateral => writer.lateral(),
            DistributionFile::Ioniz => writer.ioniz(),
            DistributionFile::Phonon => writer.phonon(),
            DistributionFile::E2Recoil => writer.e2recoil(),
            DistributionFile::Vacancy => writer.vacancy(),
            DistributionFile::NoVac => writer.novac(),
            DistributionFile::Tdata => writer.tdata(),
        }?;
        writer.out.into_latin1()
    }

    /// Lines above the notes of a `*-3D.txt` file, which has the target block
    /// of IONIZ.txt: heading, ion, target and ion count.
    pub fn grid_header(&self, heading: &[&str]) -> Result<String> {
        let mut writer = Writer { state: self, ions: self.ion_count()?, out: CrlfWriter::new() };
        writer.heading(heading);
        writer.out.line(" See file :  SRIM Outputs\\TDATA.txt   for calculation data");
        writer.ion();
        writer.target(WidthLine { wide_number: false, mask: "00000.E+00", field: false, unit: " A ;", density: false })?;
        writer.total_ions("000000.00")?;
        Ok(writer.out.as_str().to_owned())
    }

    /// Write the eight files to `directory` in TRIM's order.
    pub fn write_all(&self, directory: impl AsRef<Path>) -> Result<()> {
        let directory = directory.as_ref();
        std::fs::create_dir_all(directory)?;
        for file in DistributionFile::ALL {
            std::fs::write(directory.join(file.file_name()), self.render(file)?)?;
        }
        Ok(())
    }

    /// Ions started, less the unfinished part of the last one.
    pub fn ion_count(&self) -> Result<Variant> {
        let remainder = div(div(self.totals.last_energy, int(1000))?, self.energy)?;
        let ions = sub(Variant::I4(self.totals.completed), remainder)?;
        Ok(if ions.as_f64() <= 0.0 { int(1) } else { ions })
    }
}

/// The distribution files, in the order TRIM writes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DistributionFile {
    Range,
    Lateral,
    Ioniz,
    Phonon,
    E2Recoil,
    Vacancy,
    NoVac,
    Tdata,
}

impl DistributionFile {
    pub const ALL: [DistributionFile; 8] = [
        DistributionFile::Range, DistributionFile::Lateral, DistributionFile::Ioniz, DistributionFile::Phonon,
        DistributionFile::E2Recoil, DistributionFile::Vacancy, DistributionFile::NoVac, DistributionFile::Tdata,
    ];

    pub fn file_name(self) -> &'static str {
        match self {
            DistributionFile::Range => "RANGE.txt",
            DistributionFile::Lateral => "LATERAL.txt",
            DistributionFile::Ioniz => "IONIZ.txt",
            DistributionFile::Phonon => "PHONON.txt",
            DistributionFile::E2Recoil => "E2RECOIL.txt",
            DistributionFile::Vacancy => "VACANCY.txt",
            DistributionFile::NoVac => "NOVAC.txt",
            DistributionFile::Tdata => "TDATA.txt",
        }
    }
}

// ----------------------------------------------------------------- writers

struct Writer<'s> {
    state: &'s DistributionState<'s>,
    ions: Variant,
    out: CrlfWriter,
}

/// Layout of the "Layer Width" lines.
struct WidthLine {
    /// Layer number in two columns.
    wide_number: bool,
    mask: &'static str,
    /// Right-align the width in ten columns.
    field: bool,
    unit: &'static str,
    /// Continue the line with the density.
    density: bool,
}

impl Writer<'_> {
    fn lines(&mut self, lines: &[&str]) {
        for line in lines {
            self.out.line(line);
        }
    }

    fn kinchin_pease(&self) -> bool {
        self.state.model == DamageModel::KinchinPease
    }

    fn full(&self) -> bool {
        self.state.model == DamageModel::Full
    }

    fn heading(&mut self, lines: &[&str]) {
        let state = self.state;
        self.out.line(&format!("====== {} =======", state.target_name)).line("        SRIM-2013.00");
        self.lines(lines);
        if !state.title.is_empty() {
            self.out.line(&state.title).rule(78, '-');
        }
        if self.kinchin_pease() {
            self.out.rule(68, '-');
            self.out.line("    Recoil/Damage Calculations made with Kinchin-Pease Estimates    ");
            self.out.rule(68, '-');
        }
    }

    fn ion(&mut self) {
        let line = format!(" Ion    = {}   Energy ={} keV", self.state.atoms[0].symbol, str_value(self.state.energy));
        self.out.line(&line);
    }

    fn density(&mut self, index: usize, digits: usize) {
        let layer = &self.state.layers[index];
        let n = layer.number_density.as_f64();
        let (value, unit) = if n >= 0.01 {
            ((F80::from(n) * F80::from(100.0)).to_f64(), "E22")
        } else {
            ((F80::from(n) / F80::from(10.0)).to_f64(), "E19")
        };
        let line = format!(
            "  Layer #{}- Density ={}{unit} atoms/cm3 ={} g/cm3",
            vb_str(index as i32 + 1),
            left(&vb_str(value), 6),
            left(&vb_str(layer.density), digits)
        );
        self.out.line(&line);
    }

    fn components(&mut self, index: usize) -> Result<()> {
        let layer = &self.state.layers[index];
        let atoms = &self.state.atoms[1..];
        let mut total = int(0);
        let mut products = Vec::with_capacity(atoms.len());
        for (fraction, atom) in layer.fractions.iter().zip(atoms) {
            let product = mul(Variant::R4(*fraction), atom.mass)?;
            total = add(total, product)?;
            products.push(product);
        }
        for ((fraction, atom), product) in layer.fractions.iter().zip(atoms).zip(products) {
            if *fraction == 0.0 {
                continue;
            }
            let atomic = mul(Variant::R4(*fraction), int(100))?;
            let mass = mul(div(product, total)?, int(100))?;
            let line = format!(
                "  Layer #{}- {} ={} Atomic Percent ={} Mass Percent",
                vb_str(index as i32 + 1),
                atom.symbol,
                lset(&str_value(atomic), 5),
                lset(&str_value(mass), 5)
            );
            self.out.line(&line);
        }
        Ok(())
    }

    fn target(&mut self, layout: WidthLine) -> Result<()> {
        self.out.line("============= TARGET MATERIAL ======================================");
        for (index, layer) in self.state.layers.iter().enumerate() {
            let number = (index + 1).to_string();
            let number = if layout.wide_number { right_field(&number, 2) } else { number };
            self.out.line(&format!("Layer {number} : {}", layer.name));
            let width = format(layer.width, layout.mask)?;
            let width = if layout.field { rset(&width, 10) } else { width };
            self.out.print(&format!("Layer Width = {width}{}", layout.unit));
            if !layout.density {
                self.out.line("");
            }
            self.density(index, 6);
            self.components(index)?;
        }
        self.out.rule(68, '=');
        Ok(())
    }

    fn total_ions(&mut self, mask: &str) -> Result<()> {
        let text = format(self.ions, mask)?;
        self.out.line(&format!(" Total Ions calculated ={text}"));
        Ok(())
    }

    /// Depth of the end of bin `bin` (from 0), plus 0.01 Angstrom.
    fn depth(&self, bin: usize) -> Result<Variant> {
        let offset = mul(self.state.bin_width, int(bin as i32 + 1))?;
        add(add(self.state.xmin, offset)?, Variant::R8(0.01))
    }

    fn cell(&self, tally: Tally, bin: usize, column: usize) -> Variant {
        let columns = if tally == Tally::NoVac { 1 } else { tally.extents(self.state.arrays.elements).0 };
        self.state.arrays.tally(tally)[bin * columns + column]
    }

    fn per_ion(&self, tally: Tally, bin: usize, column: usize) -> Result<Variant> {
        div(self.cell(tally, bin, column), self.ions)
    }

    /// Damage totals per ion; VACANCY.txt adds a note in monolayer runs.
    fn totals(&mut self, note: bool) -> Result<()> {
        let state = self.state;
        let ions = self.ions;
        let count = |v: Variant| -> Result<String> { Ok(vb_str(to_long(div(div(v, state.inverse_bin_width)?, ions)?)?)) };
        let (vacancies, replacements) = (state.totals.vacancies, state.totals.replacements);
        self.out.line(&format!(" Total Target Vacancies     ={} /Ion", count(vacancies)?));
        if note && state.model == DamageModel::Monolayer {
            self.sputtering_note();
        }
        if !self.kinchin_pease() {
            self.out.line(&format!(" Total Target Displacements ={} /Ion", count(add(vacancies, replacements)?)?));
            self.out.line(&format!(" Total Target Replacement Collisions ={} /Ion", count(replacements)?));
        }
        Ok(())
    }

    fn sputtering_note(&mut self) {
        self.out.rule(73, '=');
        self.lines(&[
            "  NOTE: Vacancies not accurately calculated in SPUTTERING calculation.   ",
            "  Atoms move if Energy > E(surface) instead of Energy > E(displacement)  ",
            "  Quick Fix for near-surface vacancies: Make E(surface)= E(displacement),",
            "      and use Monolayer Steps (TRIM Damage Setup). Not perfect, but OK.  ",
        ]);
        self.out.rule(73, '=');
    }

    fn averages(&mut self, mean: [Variant; 3], spread: [Variant; 3], mask: &str) -> Result<()> {
        for (k, name) in [" Ion Average Range", " Ion Lateral Range", " Ion Radial  Range"].iter().enumerate() {
            let (mean, spread) = (rset(&format(mean[k], mask)?, 11), rset(&format(spread[k], mask)?, 11));
            self.out.line(&format!("{name} = {mean} A   Straggling = {spread} A"));
        }
        Ok(())
    }

    /// Ions that stopped in the target.
    fn stopped(&self) -> Result<Variant> {
        let totals = &self.state.totals;
        sub(sub(self.ions, int(totals.backscattered))?, int(totals.transmitted))
    }

    /// Range and straggling as RANGE.txt recomputes them from the depth sums.
    /// LATERAL.txt and TDATA.txt, written later, print these values.
    fn refined_range(&self) -> Result<(Variant, Variant)> {
        let totals = &self.state.totals;
        let stopped = self.stopped()?;
        if stopped.as_f64() <= 3.0 {
            return Ok((totals.mean[0], totals.spread[0]));
        }
        let mean = div(Variant::R8(totals.moments[0]), stopped)?;
        let variance = sub(div(Variant::R8(totals.moments[1]), stopped)?, square(mean))?;
        let spread = sqrt(variance.as_f64().abs())?;
        Ok((mean, Variant::R8(if spread > 0.0 { spread } else { 1e-7 })))
    }

    fn range(&mut self) -> Result<()> {
        let state = self.state;
        self.heading(&[
            "==================================================",
            "      ION and final RECOIL ATOM Distributions     ",
            " See  SRIM Outputs\\TDATA.txt for calculation details",
            "==================================================",
        ]);
        if self.kinchin_pease() {
            self.out.rule(64, '-');
            self.out.line("  There are NO RECOILS unless a full TRIM calculation is made.   ");
            self.out.rule(64, '-');
        }
        self.out.line("See file :  SRIM Outputs\\TDATA.txt   for details of calculation");
        self.out.line(&format!(" Ion    = {}   Energy = {}  keV", state.atoms[0].symbol, cstr(state.energy)));
        self.target(WidthLine { wide_number: true, mask: "0.E+00", field: true, unit: " A ", density: true })?;
        self.total_ions("######.00")?;
        self.averages(state.totals.mean, state.totals.spread, "000.0E+00")?;
        let stopped = self.stopped()?;
        if stopped.as_f64() > 3.0 {
            self.shape(stopped)?;
        }
        self.out.rule(65, '=');
        self.out.line("  Table Distribution Units are >>>  (Atoms/cm3) / (Atoms/cm2)  <<<  ");
        self.out.rule(65, '=');
        let mut head = [
            format!("   DEPTH         {}    ", state.atoms[0].symbol),
            "   (Ang.)       Ions   ".to_owned(),
            "-----------  ----------".to_owned(),
        ];
        if self.full() {
            for atom in &state.atoms[1..] {
                head[0] += &format!("     {}    ", atom.symbol);
                head[1] += "  Tgt. Atoms";
                head[2] += "  ----------";
            }
        } else {
            head[0] += "   Recoil     ";
            head[1] += "  Distribution";
            head[2] += "  ------------";
        }
        self.lines(&head.each_ref().map(String::as_str));
        let columns = if self.full() { state.atoms.len() } else { 2 };
        for bin in 0..BINS {
            let mut line = format(self.depth(bin)?, "000000.E+00")?;
            for column in 0..columns {
                let density = div(mul(self.cell(Tally::Range, bin, column), Variant::R8(1e8))?, self.ions)?;
                line += &format(density, "  0.0000E+00")?;
            }
            self.out.line(&line);
        }
        Ok(())
    }

    /// Skewness and kurtosis of the depth distribution.
    fn shape(&mut self, stopped: Variant) -> Result<()> {
        let totals = &self.state.totals;
        self.out.rule(68, '=');
        if totals.transmitted + totals.backscattered > 0 {
            let transmitted = vb_format(totals.transmitted, "######")?;
            let backscattered = vb_format(totals.backscattered, "#####")?;
            self.out.line(&format!(" Transmitted Ions ={transmitted};  Backscattered Ions ={backscattered}"));
            self.lines(&[" (These are not included in Skewne- and Kurtosis below.)", ""]);
        }
        let (mean, spread) = self.refined_range()?;
        let (mean, spread) = (mean.as_f64(), spread.as_f64());
        // Products and sums stay in registers; `store` marks the R8 stores of the
        // native code (0x46fd34, 0x46fd68, 0x46feed, 0x46ff27, 0x46ff50).
        let store = |v: F80| F80::from(v.to_f64());
        let n = register(stopped);
        let a = F80::from(mean);
        let [m1, m2, m3, m4] = totals.moments.map(F80::from);
        let mean_to = |k: i32| F80::from(power(mean, f64::from(k)));
        let spread_to = |k: i32| F80::from(power(spread, f64::from(k)));
        let whole = F80::from_i32;
        let lead = store(m3 - (a * whole(3)) * m2 + (mean_to(2) * whole(3)) * m1);
        let numerator = store(lead - mean_to(3) * n);
        let skewness = (numerator / (spread_to(3) * n)).to_f64();
        let lead = store(m4 - (a * whole(4)) * m3 + (mean_to(2) * whole(6)) * m2);
        let middle = store(lead - (mean_to(3) * whole(4)) * m1);
        let numerator = store(middle + mean_to(4) * n);
        let kurtosis = (numerator / (spread_to(4) * n)).to_f64();
        let (skewness, kurtosis) = (vb_format(skewness, "000.0000")?, vb_format(kurtosis, "000.0000")?);
        self.out.line(&format!(" Range Skewne- = {skewness}  &= [-(X-Rp)^3]/[N*Straggle^3]"));
        self.out.line(&format!(" Range Kurtosis = {kurtosis}  &= [-(X-Rp)^4]/[N*Straggle^4]"));
        self.out.line(" Statistical definitions above are those used in VLSI implant modelling.");
        self.out.rule(68, '=');
        Ok(())
    }

    fn lateral(&mut self) -> Result<()> {
        let state = self.state;
        self.heading(&[
            "=====================================",
            "       LATERAL SPREAD OF IONS        ",
            " See SRIM Outputs\\TDATA.txt for calc. details   ",
            "\u{cc}===================================\u{ca}===================================",
            "  NOTE : The Projected LATERAL Spread is based on a projection on a     ",
            "  plane- just the way the XY or XZ displays look on the screen.  The    ",
            "  Lateral Projected Range is defined as the average of the absolute     ",
            "  values of the projected lateral displacements from the X-axis.        ",
            "  One use of this range: If a mask covers half of a target, the lateral ",
            "  range is the distance under the mask where the concentration drops to ",
            "  25% (at the mask edge the concentration= 50% of the uniform value).   ",
            "                                                                        ",
            "  The Radial Range is the mean radial displacement range from the       ",
            "  X-axis a-uming cylindrical symmetry.                                 ",
            "========================================================================",
        ]);
        self.out.line(" See file: SRIM Outputs\\TDATA.txt for data about the calculation");
        self.ion();
        self.total_ions("0.00")?;
        self.target(WidthLine { wide_number: true, mask: "00000.E+00", field: false, unit: " AAA ;", density: false })?;
        let (mean, spread) = self.refined_range()?;
        let [_, m1, m2] = state.totals.mean;
        let [_, s1, s2] = state.totals.spread;
        self.averages([mean, m1, m2], [spread, s1, s2], "000000.E+00")?;
        self.out.rule(68, '=');
        self.lines(&[
            "                LATERAL     Projected      LATERAL        Radial    ",
            "  TARGET       PROJ.RANGE   Straggling      RADIAL      Straggling  ",
            "  DEPTH (A)   (Angstroms)   (Angstroms)   (Angstroms)   (Angstroms) ",
            "------------ ------------- ------------- ------------- -------------",
        ]);
        for bin in 0..BINS {
            let n = div(self.cell(Tally::Range, bin, 0), state.inverse_bin_width)?;
            let mut values = [int(0); 4];
            if n.as_f64() != 0.0 {
                let mean_of = |array: &[f64], column: usize| div(Variant::R8(array[2 * bin + column]), n);
                let radial = mean_of(&state.arrays.yz_radial, 0)?;
                let variance = sub(mean_of(&state.arrays.yz_radial, 1)?, square(radial))?;
                values = [
                    mean_of(&state.arrays.yz_range, 0)?,
                    Variant::R8(sqrt(mean_of(&state.arrays.yz_range, 1)?.as_f64())?),
                    radial,
                    Variant::R8(sqrt(variance.as_f64().abs())?),
                ];
            }
            let mut line = rset(&format(self.depth(bin)?, "0000000.E+00 ")?, 13);
            for value in values {
                line += &rset(&format(value, "00000000.E+00 ")?, 14);
            }
            self.out.line(&line);
        }
        Ok(())
    }

    fn ioniz(&mut self) -> Result<()> {
        self.heading(&[
            "========================================",
            "      Ion and Recoil IONIZATION     ",
            " See SRIM Outputs\\TDATA.txt for details   ",
            "========================================",
        ]);
        self.out.line(" See file :  SRIM Outputs\\TDATA.txt   for calculation data");
        self.ion();
        self.target(WidthLine { wide_number: false, mask: "00000.E+00", field: false, unit: " A ;", density: false })?;
        self.total_ions("000000.00")?;
        self.out.rule(63, '=');
        self.out.line("  Ionization Energy Units are  >>>>  eV /(Angstrom-Ion)  <<<<  ");
        self.out.rule(63, '=');
        if self.ions.as_f64() < 20.0 {
            self.out.rule(63, '-');
            self.out.line("-  NOTE: Because of the application of straggling to the ion  -");
            self.out.line("-  energy, Ionization is not accurate for less than 20 ions!  -");
            self.out.rule(63, '-');
        }
        self.lines(&[
            "",
            "  TARGET       IONIZ.       IONIZ.  ",
            "  DEPTH         by           by     ",
            "  (Ang)        IONS         RECOILS ",
            "-----------  -----------  -----------",
        ]);
        for bin in 0..BINS {
            let mut line = format(self.depth(bin)?, "000000.E+00")?;
            for column in 0..2 {
                line += &format(self.per_ion(Tally::Ioniz, bin, column)?, "  0000.00E+00")?;
            }
            self.out.line(&line);
        }
        Ok(())
    }

    fn phonon(&mut self) -> Result<()> {
        self.heading(&[
            "======================================== ",
            "       Ion and Recoil PHONONS        ",
            " See SRIM Outputs\\TDATA.txt for calc. details",
            "======================================== ",
        ]);
        self.out.line(" See file :  SRIM Outputs\\TDATA.txt calculation data");
        self.ion();
        self.target(WidthLine { wide_number: true, mask: "0.E+00", field: true, unit: " AAA ;", density: false })?;
        self.total_ions("0.00")?;
        self.out.rule(56, '=');
        self.out.line("  Table Units are  >>>> Phonons /(Angstrom-Ion)  <<<<  ");
        self.out.rule(56, '=');
        self.lines(&[
            "  DEPTH       PHONONS     PHONONS    ",
            "  (Ang.)      by ION      by RECOILS ",
            "-----------  -----------  -----------",
        ]);
        for bin in 0..BINS {
            let mut line = rset(&format(self.depth(bin)?, "000000.E+00")?, 11);
            for column in 0..2 {
                line += "  ";
                line += &rset(&format(self.per_ion(Tally::Phonon, bin, column)?, "000000.E+00")?, 11);
            }
            self.out.line(&line);
        }
        Ok(())
    }

    fn e2recoil(&mut self) -> Result<()> {
        let state = self.state;
        self.heading(&[
            "=======================================",
            "    Energy transferred to RECOILS      ",
            " See SRIM Outputs\\TDATA.txt for calc. details ",
            "=======================================",
        ]);
        self.out.line(" See file: SRIM Outputs\\TDATA.txt for data about the calculation");
        self.ion();
        self.target(WidthLine { wide_number: true, mask: "00000.E+00", field: false, unit: " AAA ;", density: false })?;
        self.total_ions("0.00")?;
        self.out.rule(59, '=');
        self.out.line("  Table Energy Units are  >>>>  eV /(Angstrom-Ion)  <<<<  ");
        self.out.rule(59, '=');
        let mut head = [
            "   DEPTH       ENERGY      ",
            "   DEPTH        from       ",
            "   (Ang.)       IONS       ",
            "----------   ------------  ",
        ]
        .map(str::to_owned);
        let (mask, width, columns) = match state.model {
            DamageModel::Full => {
                for atom in &state.atoms[1..] {
                    head[0] += "Energy       ";
                    head[1] += "Absorbed     ";
                    head[2] += &format!("by  {}       ", atom.symbol);
                    head[3] += "-----------  ";
                }
                ("0000.00E+00  ", 13, state.atoms.len())
            }
            DamageModel::KinchinPease => {
                for (line, text) in head.iter_mut().zip([" ENERGY    ", " Absorbed  ", " by Recoils", "-----------"]) {
                    *line += text;
                }
                ("0000.00E+00", 11, 2)
            }
            // TRIM leaves the mask of RANGE.txt and the field width of LATERAL.txt in place.
            DamageModel::Monolayer => ("  0.0000E+00", 14, 2),
        };
        self.lines(&head.each_ref().map(String::as_str));
        for bin in 0..BINS {
            let mut line = rset(&format(self.depth(bin)?, "000000.E+00  ")?, 13);
            // A negative value is one character too long and loses its last one.
            line += &rset(&format(self.per_ion(Tally::E2Recoil, bin, 0)?, "0000.00E+00  ")?, 13);
            for column in 1..columns {
                line += &rset(&format(self.per_ion(Tally::E2Recoil, bin, column)?, mask)?, width);
            }
            self.out.line(&line);
        }
        Ok(())
    }

    fn vacancy(&mut self) -> Result<()> {
        let state = self.state;
        self.heading(&[
            "==========================================",
            "    Ion and Target VACANCY production     ",
            "  See SRIM Outputs\\TDATA.txt for calc. details",
            "==========================================",
        ]);
        self.out.line(" See file :  SRIM Outputs\\TDATA.txt for calculation data");
        self.ion();
        self.target(WidthLine { wide_number: true, mask: "0.E+00", field: true, unit: " A ;", density: false })?;
        self.total_ions("0.00")?;
        self.totals(true)?;
        self.out.line("");
        if self.full() {
            self.out.line("!!!! NOTE : 2nd Column below is number of Primary Knock-Ons !!!!");
            self.out.line("           ( PKO are number of Target Atoms Recoiling from the Ion. )");
        }
        self.out.rule(58, '=');
        self.out.line("  Table Units are  >>>> Vacancies/(Angstrom-Ion)  <<<<  ");
        self.out.rule(58, '=');
        let mut head = ["   TARGET    ", "   DEPTH     ", "   (Ang.)    ", "-----------  "].map(str::to_owned);
        if self.full() {
            for (k, atom) in state.atoms.iter().enumerate() {
                head[1] += &format!("    {}       ", atom.symbol);
                head[2] += if k == 0 { " Knock-Ons   " } else { " Vacancies   " };
                head[3] += "-----------  ";
            }
        }
        if state.sputtering || self.kinchin_pease() {
            let texts = [" VACANCIES     VACANCIES ", "    by            by     ", "   IONS         RECOILS  ", "-----------  ------------"];
            for (line, text) in head.iter_mut().zip(texts) {
                *line += text;
            }
        }
        self.lines(&head.each_ref().map(String::as_str));
        let columns = if self.full() && !state.sputtering { state.atoms.len() } else { 2 };
        for bin in 0..BINS {
            let mut line = rset(&format(self.depth(bin)?, "000000.E+00  ")?, 13);
            for column in 0..columns {
                line += &rset(&format(self.per_ion(Tally::Vacancy, bin, column)?, "0000.00E+00  ")?, 13);
            }
            self.out.line(&line);
        }
        self.out.line("");
        self.out.line(&format!(
            " To convert to Energy Lost - multiply by Average Binding Energy =  {}  eV/Vacancy",
            cstr(state.average_lattice)
        ));
        Ok(())
    }

    fn novac(&mut self) -> Result<()> {
        self.heading(&[
            "=========================================",
            "        Replacement Collisions       ",
            " See SRIM Outputs\\TDATA.txt for calc. details   ",
            "=========================================",
        ]);
        if self.kinchin_pease() {
            self.lines(&[
                "",
                " There are NO Replacement Collisions calculated.",
                " You must execute a full TRIM cascade calculation for these.",
            ]);
            return Ok(());
        }
        self.out.line(" See file: SRIM Outputs\\TDATA.txt for data about the calculation");
        self.ion();
        self.target(WidthLine { wide_number: true, mask: "0.E+00", field: true, unit: " AAA ;", density: false })?;
        self.total_ions("0.00")?;
        self.totals(false)?;
        self.out.rule(64, '=');
        self.out.line("   Table Vacancy Units are  >>>>  Number /(Angstrom-Ion)  <<<<  ");
        self.out.rule(64, '=');
        self.lines(&["  DEPTH (A)      Number", "------------   -----------"]);
        for bin in 0..BINS {
            let depth = rset(&format(self.depth(bin)?, "0000000.E+00   ")?, 15);
            let number = rset(&format(self.per_ion(Tally::NoVac, bin, 0)?, "0000.000000")?, 11);
            self.out.line(&(depth + &number));
        }
        Ok(())
    }

    fn tdata(&mut self) -> Result<()> {
        let state = self.state;
        self.heading(&[
            "=======================================",
            "      Data  of  TRIM  Calculation      ",
            "=======================================",
        ]);
        let ion = &state.atoms[0];
        self.out.line(&format!(
            "Ion = {} ({})   Ion Mass= {}",
            ion.symbol,
            right_field(&vb_str(ion.z), 2),
            format(ion.mass, "000.0000")?
        ));
        self.out.line(&format!("Energy  = {} keV", rset(&format(state.energy, "0000000.E+00")?, 12)));
        self.out.line(&format!("Ion Angle to Surface = {} degrees", cstr(state.angle)));
        self.out.line("============= TARGET MATERIAL ======================================");
        for (index, layer) in state.layers.iter().enumerate() {
            let number = index + 1;
            self.out.line(&format!("  Layer # {number} - {}", layer.name));
            let depth = rset(&format(layer.depth, "0.E+00")?, 11);
            self.out.line(&format!("  Layer # {number} - Bottom Depth={depth} A"));
            self.density(index, if layer.density < 0.001 { 11 } else { 6 });
            self.components(index)?;
            self.out.rule(68, '=');
        }
        for atom in &state.atoms[1..] {
            let number = |v: Variant| (if v.as_f64() >= 0.0 { " " } else { "" }).to_owned() + &cstr(v);
            self.out.line(&format!("Target energies for target atom = {}", atom.symbol));
            self.out.line(&format!(
                "    Displacement ={} eV, Binding ={} eV, Surface ={} eV",
                number(atom.ed),
                number(atom.lattice),
                number(atom.surface)
            ));
        }
        self.out.rule(68, '=');
        let field = |v: Variant, mask: &str| -> Result<String> { Ok(rset(&format(v, mask)?, 11)) };
        let (xmin, xmax) = (field(state.xmin, "000000.E+00")?, field(state.xmax, "000000.E+00")?);
        self.out.line(&format!("Depth Range of Tabulated Data=  {xmin}  -  {xmax}  Angstroms"));
        self.out.rule(68, '=');
        self.out.line(&format!("Total Ions calculated =  {}", format(self.ions, "000000")?));
        let (mean, spread) = self.refined_range()?;
        self.out.line(&format!("Average Range         =  {} Angstroms", field(mean, "00000.E+00")?));
        self.out.line(&format!("Average Straggling    =  {} Angstroms", field(spread, "00000.E+00")?));
        self.out.line(&format!("Average Vacancy/Ion   =  {}", field(state.totals.vacancies_per_ion, "00000.E+00")?));
        self.out.rule(68, '=');
        self.out.line(&format!("Total Backscattered Ions=  {} ", state.totals.backscattered));
        self.out.line(&format!("Total Transmitted Ions  =  {} ", state.totals.transmitted));
        self.out.rule(68, '=');
        self.lines(&[
            "See files SRIM Outputs\\*.txt for tables :",
            "   TDATA.txt    -- Details of the calculation.",
            "   RANGE.txt    -- Final distribution of Ions/Recoils",
            "   VACANCY.txt  -- Distribution of Vacancies",
            "   IONIZ.txt    -- Distribution of Ionization",
            "   PHONON.txt   -- Distribution of Phonons",
            "   E2RECOIL.txt -- Energy transferred to recoils",
            "   NOVAC.txt    -- Replacement collisions",
            "   LATERAL.txt  -- Lateral Spread of Ions",
        ]);
        Ok(())
    }
}
