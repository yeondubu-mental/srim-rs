//! `TRIM.IN`, `SR.IN`, `TRIM.cfg` and `TRIM.DAT`.

use crate::num::{number_prefix, parse_f64, VbNum};
use crate::reader::VbReader;
use crate::text::{byte_lines, is_space, latin1_decode, latin1_encode, split, splitlines, strip, universal_newlines};
use crate::vbfmt::{lset, vb_str};
use crate::{Error, Result};
use std::path::Path;

fn join<T: ToString>(items: impl IntoIterator<Item = T>) -> String {
    items.into_iter().map(|x| x.to_string()).collect::<Vec<_>>().join(" ")
}

// ---------------------------------------------------------------- TRIM.IN

#[derive(Debug, Clone, PartialEq)]
pub struct TrimElement {
    pub symbol: String,
    pub z: i32,
    pub mass: VbNum,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TrimLayer {
    pub name: String,
    /// Width in Angstrom.
    pub width: VbNum,
    /// Depth of the bottom, if TDATA.sav gave it. Otherwise the widths are added.
    pub bottom: Option<VbNum>,
    /// g/cm3; a Single when read from TRIM.IN.
    pub density: VbNum,
    /// One entry per target element; Singles when read from TRIM.IN.
    pub stoich: Vec<VbNum>,
    pub phase: i32,
    pub bragg: VbNum,
}

/// Content of a TRIM.IN file. Numeric fields keep the VB type `Input #` gave them.
#[derive(Debug, Clone, PartialEq)]
pub struct TrimInput {
    pub title: String,
    pub ion_z: i32,
    /// A Single when read from TRIM.IN.
    pub ion_mass: VbNum,
    /// keV
    pub energy: VbNum,
    /// Degrees from the surface normal.
    pub angle: VbNum,
    pub number_ions: VbNum,
    pub bragg_ion: VbNum,
    /// Ions between two saves; TRIM replaces 0 (see `autosave_interval`).
    pub autosave: i32,
    pub cascade: i32,
    pub seed1: i32,
    pub seed2: i32,
    pub file_ranges: i32,
    pub file_backscatt: i32,
    pub file_transmit: i32,
    pub file_sputtered: i32,
    pub file_collisions: i32,
    pub file_exyz: VbNum,
    pub target_name: String,
    pub plot_type: i32,
    pub xmin: VbNum,
    pub xmax: VbNum,
    pub elements: Vec<TrimElement>,
    pub layers: Vec<TrimLayer>,
    /// Displacement, lattice and surface energies in eV, one per element.
    pub ed: Vec<VbNum>,
    pub lattice: Vec<VbNum>,
    pub surface: Vec<VbNum>,
    pub stopping_version: i32,
}

const INVALID_CALL: Error = Error::Runtime(5, "Invalid procedure call or argument");
const TYPE_MISMATCH: Error = Error::Runtime(13, "Type mismatch");

fn variant_number(r: &mut VbReader) -> Result<VbNum> {
    r.num().map_err(|e| match e {
        Error::Format(_) => TYPE_MISMATCH,
        _ => e,
    })
}

/// `Atom n = Sym =      Z  mass`. `Input$(15)` drops a fixed 15 characters
/// (0x43af37), so a shorter label costs leading digits of Z: `Atom 1 = Si = 14 28.086`
/// is Z = 4. Then `Input #` reads the two numbers; the symbol itself is never used.
fn element(r: &mut VbReader) -> Result<(TrimElement, bool)> {
    let label: String = r.rest().iter().take(15).collect();
    r.advance(label.chars().count());
    let symbol = label.split('=').nth(1).unwrap_or_default().trim().to_owned();
    // The first destination is an Integer, the second a Variant. An empty
    // Integer at the line break consumes that delimiter and reads as zero.
    // The next token then supplies the mass, leaving the real mass unread.
    let line = r.rest().split(|&c| c == '\n').next().unwrap_or_default();
    let end = r.position() + line.len();
    let z = if line.iter().all(|c| matches!(c, ' ' | '\t')) {
        r.line();
        0
    } else {
        let z = numeric_field(r)?;
        if r.position() > end {
            return Err(INVALID_CALL);
        }
        z.trunc_i32()?
    };
    let start = r.position();
    let mass = variant_number(r)?;
    Ok((TrimElement { symbol, z, mass }, start > end || r.position() <= end))
}

/// `Input #` into a numeric variable reads a nonnumeric field as zero.
fn numeric_field(r: &mut VbReader) -> Result<VbNum> {
    match r.num() {
        Err(Error::Format(_)) if !r.at_end() => Ok(VbNum::Int(0)),
        n => n,
    }
}

fn count(n: i32) -> usize {
    n.max(0) as usize
}

impl TrimInput {
    pub fn read(path: impl AsRef<Path>) -> Result<Self> {
        Self::parse(&std::fs::read(path)?)
    }

    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let mut r = VbReader::from_latin1(bytes);
        let single = |r: &mut VbReader| -> Result<VbNum> { Ok(VbNum::Single(r.num()?.to_single()?)) };
        let title = r.line();
        r.line();
        let ion_z = r.int()?;
        let ion_mass = single(&mut r)?;
        let energy = r.num()?;
        let angle = r.num()?;
        let number_ions = r.num()?;
        let bragg_ion = r.num()?;
        let autosave = r.num()?.to_long()?;
        r.line();
        let cascade = r.int()?;
        let seed1 = r.int()?;
        let seed2 = r.int()?;
        r.line();
        let file_ranges = variant_number(&mut r)?.trunc_i32()?;
        let file_backscatt = variant_number(&mut r)?.trunc_i32()?;
        let file_transmit = variant_number(&mut r)?.trunc_i32()?;
        let file_sputtered = variant_number(&mut r)?.trunc_i32()?;
        let file_collisions = variant_number(&mut r)?.trunc_i32()?;
        let file_exyz = variant_number(&mut r)?;
        r.line();
        let target_name = r.string()?;
        let nel = count(r.int()?);
        let nlay = count(r.int()?);
        r.line();
        let plot_type = r.int()?;
        let xmin = r.num()?;
        let xmax = r.num()?;
        r.line();
        let mut elements = Vec::new();
        let mut shifted = false;
        for _ in 0..nel {
            if shifted {
                return Err(INVALID_CALL);
            }
            let (atom, extra) = element(&mut r)?;
            elements.push(atom);
            shifted = extra;
        }
        // At 0x43afea a surplus field consumes the first of the two Line
        // Input calls. The second heading is now read as layer data. Track
        // the cursor through the numeric fields and the String layer name:
        // a displaced header can still reach a Variant energy (error 13).
        r.line();
        r.line();
        let numeric = |r: &mut VbReader| if shifted { numeric_field(r) } else { r.num() };
        let layer_single = |r: &mut VbReader| -> Result<VbNum> { Ok(VbNum::Single(numeric(r)?.to_single()?)) };
        let mut layers = Vec::new();
        for _ in 0..nlay {
            numeric(&mut r)?; // layer number
            layers.push(TrimLayer {
                name: if shifted { r.string()? } else { r.token()? },
                width: variant_number(&mut r)?,
                bottom: None,
                density: layer_single(&mut r)?,
                stoich: (0..nel).map(|_| layer_single(&mut r)).collect::<Result<_>>()?,
                phase: 0,
                bragg: VbNum::Double(1.0),
            });
        }
        if shifted && layers.first().is_some_and(|l| l.stoich.iter().all(|s| s.as_f64() == 0.0)) {
            return Err(Error::Runtime(6, "Overflow"));
        }
        r.line();
        for layer in &mut layers {
            layer.phase = numeric(&mut r)?.trunc_i32()?;
        }
        r.line();
        for layer in &mut layers {
            layer.bragg = variant_number(&mut r)?;
        }
        let mut energies = || -> Result<Vec<VbNum>> {
            r.line();
            (0..nel).map(|_| variant_number(&mut r)).collect()
        };
        let ed = energies()?;
        let lattice = energies()?;
        let surface = energies()?;
        if elements.iter().any(|e| e.z == 0) || (shifted && layers.iter().any(|l| l.density.as_f64() == 0.0)) {
            return Err(INVALID_CALL);
        }
        r.line();
        // Files without the last record use stopping version 0.
        let stopping_version = match r.num() {
            Ok(v) => v.trunc_i32()?,
            Err(Error::Format(_)) => 0,
            Err(e) => return Err(e),
        };
        Ok(TrimInput {
            title, ion_z, ion_mass, energy, angle, number_ions, bragg_ion, autosave, cascade, seed1, seed2,
            file_ranges, file_backscatt, file_transmit, file_sputtered, file_collisions, file_exyz, target_name,
            plot_type, xmin, xmax, elements, layers, ed, lattice, surface, stopping_version,
        })
    }

    /// Ions between two saves of `SRIM Restore`: 0 becomes 999999 (0x43ac43),
    /// and values above 32000 become 32000 (0x44fd81). Negative ones stay.
    pub fn autosave_interval(&self) -> i32 {
        if self.autosave == 0 { 32000 } else { self.autosave.min(32000) }
    }

    /// Normalized TRIM.IN text with CRLF line endings.
    pub fn to_text(&self) -> Result<String> {
        let mut o = vec![
            self.title.clone(),
            "Ion: Z, Mass [amu], Energy [keV], Angle [degrees], Number Ions, Bragg Corr, AutoSave Number".into(),
            format!("{} {} {} {} {} {} {}", self.ion_z, self.ion_mass, self.energy, self.angle,
                self.number_ions.trunc_i64()?, self.bragg_ion, self.autosave),
            "Cascades(1=Kitchn-Peese, 2=Full-Cascade, 3=Sputtering, 4-5=Ions;6-7=Neutrons), Random Number Seed, Reminders".into(),
            format!("{} {} {}", self.cascade, self.seed1, self.seed2),
            "Diskfiles (0=no,1=yes): RANGES.txt, BACKSCATT.txt, TRANSMIT.txt, Sputtered, COLLISIONS.txt(0=no, 1=Ion, 2=Ion+Recoils), Special EXYZ.txt file".into(),
            format!("{} {} {} {} {} {}", self.file_ranges, self.file_backscatt, self.file_transmit,
                self.file_sputtered, self.file_collisions, self.file_exyz),
            "Target material : Number of Elements, Number of Layers".into(),
            format!("\"{}\" {} {}", self.target_name, self.elements.len(), self.layers.len()),
            "PlotType (0-5); Plot Depths: Xmin, Xmax(Ang.) [=0 0 for Viewing Full Target]".into(),
            format!("{} {} {}", self.plot_type, self.xmin, self.xmax),
            "Target Elements:    Z   Mass [amu]".into(),
        ];
        for (i, e) in self.elements.iter().enumerate() {
            o.push(format!("Atom {} = {} =     {} {}", i + 1, e.symbol, e.z, e.mass));
        }
        o.push("Layer    Layer Name   Width Density  ".to_owned()
            + &join(self.elements.iter().map(|e| format!("{}({})", e.symbol, e.z))));
        o.push("Number   Description  (Ang) (g/cm^3)".to_owned() + &join(self.elements.iter().map(|_| "Stoich")));
        for (j, l) in self.layers.iter().enumerate() {
            o.push(format!("{} \"{}\" {} {} {}", j + 1, l.name, l.width, l.density, join(&l.stoich)));
        }
        o.push("0  Target layer phases (0=Solid, 1=Gas)".into());
        o.push(join(self.layers.iter().map(|l| l.phase)));
        o.push("Target Compound Corrections (Bragg)".into());
        o.push(" ".to_owned() + &join(self.layers.iter().map(|l| l.bragg)));
        for (kind, values) in [("displacement", &self.ed), ("lattice binding", &self.lattice), ("surface binding", &self.surface)] {
            o.push(format!("Individual target atom {kind} energies (eV)"));
            o.push(" ".to_owned() + &join(values));
        }
        o.push("Stopping Power Version (1=2011, 0=2011)".into());
        o.push(self.stopping_version.to_string());
        Ok(o.join("\r\n") + "\r\n")
    }

    pub fn write(&self, path: impl AsRef<Path>) -> Result<()> {
        Ok(std::fs::write(path, latin1_encode(&self.to_text()?)?)?)
    }
}

// ------------------------------------------------------------------ SR.IN

#[derive(Debug, Clone, PartialEq)]
pub struct SrElement {
    pub z: VbNum,
    pub name: String,
    pub stoich: VbNum,
    pub mass: VbNum,
}

/// Content of an SR.IN file.
#[derive(Debug, Clone, PartialEq)]
pub struct SrInput {
    pub output_name: String,
    pub ion_z: VbNum,
    pub ion_mass: VbNum,
    /// 0 solid, 1 gas
    pub phase: VbNum,
    /// g/cm3
    pub density: VbNum,
    /// Compound (Bragg) correction factor.
    pub correction: VbNum,
    pub elements: Vec<SrElement>,
    /// Output stopping unit, 1..=8.
    pub units: VbNum,
    /// keV
    pub emin: VbNum,
    pub emax: VbNum,
    /// Energies of list mode (`emin == emax == 0`), without the closing 0.
    pub energies: Vec<VbNum>,
}

impl SrInput {
    pub fn read(path: impl AsRef<Path>) -> Result<Self> {
        Self::parse(&std::fs::read(path)?)
    }

    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let mut r = VbReader::from_latin1(bytes);
        r.line();
        r.line();
        let output_name = r.string()?;
        r.line();
        let ion_z = r.num()?;
        let ion_mass = r.num()?;
        r.line();
        let phase = r.num()?;
        let density = r.num()?;
        let correction = r.num()?;
        r.line();
        let VbNum::Int(n) = r.num()? else {
            return Err(Error::format("the number of target elements must be an integer"));
        };
        r.line();
        let elements = (0..n)
            .map(|_| Ok(SrElement { z: r.num()?, name: r.string()?, stoich: r.num()?, mass: r.num()? }))
            .collect::<Result<Vec<_>>>()?;
        r.line();
        let units = r.num()?;
        r.line();
        let emin = r.num()?;
        let emax = r.num()?;
        let mut energies = Vec::new();
        if emin.as_f64() == 0.0 && emax.as_f64() == 0.0 {
            loop {
                match r.num() {
                    Ok(e) if e.as_f64() != 0.0 => energies.push(e),
                    Ok(_) | Err(Error::Format(_)) => break,
                    Err(e) => return Err(e),
                }
            }
        }
        Ok(SrInput { output_name, ion_z, ion_mass, phase, density, correction, elements, units, emin, emax, energies })
    }

    /// SR.IN text with CRLF line endings.
    pub fn to_text(&self) -> Result<String> {
        let mut o = vec![
            "---Stopping/Range Input Data (Number-format: Period = Decimal Point)".into(),
            "---Output File Name".into(),
            format!("\"{}\"", self.output_name),
            "---Ion(Z), Ion Mass(u)".into(),
            format!("{}   {}", self.ion_z, self.ion_mass),
            "---Target Data: (Solid=0,Gas=1), Density(g/cm3), Compound Corr.".into(),
            format!("{}    {}    {}", self.phase, self.density, self.correction),
            "---Number of Target Elements".into(),
            format!(" {} ", self.elements.len()),
            "---Target Elements: (Z), Target name, Stoich, Target Mass(u)".into(),
        ];
        for e in &self.elements {
            o.push(format!("{}   \"{}\"   {}   {}", e.z, e.name, e.stoich, e.mass));
        }
        o.push("---Output Stopping Units (1-8)".into());
        o.push(format!(" {}", self.units.trunc_i64()?));
        o.push("---Ion Energy : E-Min(keV), E-Max(keV)".into());
        o.push(format!(" {}    {}", self.emin, self.emax));
        if self.emin.as_f64() == 0.0 && self.emax.as_f64() == 0.0 {
            o.extend(self.energies.iter().map(|e| e.to_string()));
            o.push("0".into());
        }
        Ok(o.join("\r\n") + "\r\n")
    }

    pub fn write(&self, path: impl AsRef<Path>) -> Result<()> {
        Ok(std::fs::write(path, latin1_encode(&self.to_text()?)?)?)
    }
}

// --------------------------------------------------------------- TRIM.cfg

const STACK_LINE: usize = 29;

/// TRIM.cfg with its original bytes.
#[derive(Debug, Clone, PartialEq)]
pub struct TrimSettings {
    pub raw: Vec<u8>,
    /// MOVE, STOP
    pub ion_colors: [i32; 2],
    /// Index, MOVE, STOP
    pub recoil_colors: [[i32; 3]; 12],
    /// Size, color
    pub label: [i32; 2],
    pub distributions: [i32; 4],
    pub background: [i32; 5],
    /// Maximum number of secondary recoils; may be fractional in an edited file.
    pub recoil_limit: VbNum,
}

impl TrimSettings {
    pub fn read(path: impl AsRef<Path>) -> Result<Self> {
        Self::parse(&std::fs::read(path)?)
    }

    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let text = latin1_decode(bytes);
        let lines = splitlines(&text);
        fn row<const N: usize>(lines: &[&str], index: usize) -> Result<[f64; N]> {
            let bad = || Error::format(format!("unsupported TRIM.cfg record at line {}", index + 1));
            let line = lines.get(index).ok_or_else(bad)?.replace(',', " ");
            let values = split(&line).into_iter().map(parse_f64).collect::<Option<Vec<_>>>().ok_or_else(bad)?;
            if values.iter().any(|v| !v.is_finite()) {
                return Err(bad());
            }
            values.try_into().map_err(|_| bad())
        }
        fn integers<const N: usize>(lines: &[&str], index: usize) -> Result<[i32; N]> {
            let mut out = [0; N];
            for (o, v) in out.iter_mut().zip(row::<N>(lines, index)?) {
                *o = VbNum::Double(v.round_ties_even()).trunc_i32()?;
            }
            Ok(out)
        }
        let [limit] = row::<1>(&lines, STACK_LINE)?;
        // ReDim takes the bound as a rounded Long, with lower bound 1.
        let rounded = limit.round_ties_even();
        if !(-2147483648.0..=2147483647.0).contains(&rounded) {
            return Err(Error::Runtime(6, "Overflow"));
        }
        if rounded < 1.0 {
            return Err(Error::Runtime(9, "Subscript out of range"));
        }
        if rounded > 500000.0 {
            return Err(Error::Unsupported("configured engine stacks above 500000 are not validated".into()));
        }
        let mut recoil_colors = [[0; 3]; 12];
        let ion_colors = integers(&lines, 3)?;
        for (i, colors) in recoil_colors.iter_mut().enumerate() {
            *colors = integers(&lines, 6 + i)?;
        }
        Ok(TrimSettings {
            raw: bytes.to_vec(),
            ion_colors,
            recoil_colors,
            label: integers(&lines, 20)?,
            distributions: integers(&lines, 23)?,
            background: integers(&lines, 26)?,
            recoil_limit: if limit == limit.trunc() { VbNum::Int(limit as i32) } else { VbNum::Double(limit) },
        })
    }

    /// The file TRIM's GUI writes on exit with a black (0) or white (16777215)
    /// plot background. `base` supplies the lines the GUI leaves unchanged.
    pub fn render_gui_exit(&self, background: i32, base: &[u8]) -> Result<Vec<u8>> {
        if background != 0 && background != 16777215 {
            return Err(Error::format("GUI background must be black (0) or white (16777215)"));
        }
        let foreground = 16777215 - background;
        let mut lines: Vec<Vec<u8>> = byte_lines(base)
            .iter()
            .map(|l| l.iter().copied().filter(|b| !matches!(b, b'\r' | b'\n')).collect())
            .collect();
        if lines.len() <= STACK_LINE {
            return Err(Error::format("base cfg is too short"));
        }
        let zones = |values: &[VbNum]| {
            let (last, first) = values.split_last().unwrap();
            let first: String = first.iter().map(|v| pad14(&vb_str(*v))).collect();
            (first + &vb_str(*last) + " ").into_bytes()
        };
        let ints = |values: &[i32]| zones(&values.iter().map(|v| VbNum::Int(*v)).collect::<Vec<_>>());
        lines[3] = ints(&[foreground, 255]);
        for (i, [_, moving, stop]) in self.recoil_colors.iter().enumerate() {
            lines[6 + i] = ints(&[i as i32 + 1, *moving, *stop]);
        }
        lines[20] = ints(&[self.label[0], 8388608]);
        lines[23] = ints(&self.distributions);
        lines[26] = format!("{background}  255  {foreground}  {foreground}  {foreground}").into_bytes();
        lines[STACK_LINE] = zones(&[self.recoil_limit]);
        Ok(lines.into_iter().flat_map(|l| l.into_iter().chain(*b"\r\n")).collect())
    }
}

fn pad14(s: &str) -> String {
    if s.len() < 14 { lset(s, 14) } else { s.to_owned() }
}

/// Replace the recoil stack limit in `base`, keeping every other byte.
pub fn build_trim_cfg(recoil_limit: i32, base: &[u8]) -> Result<Vec<u8>> {
    if recoil_limit < 2 {
        return Err(Error::Unsupported("supported recoil limit is a Long of at least 2".into()));
    }
    let lines = byte_lines(base);
    let bad = || Error::format("base cfg does not use the supported stack record layout");
    let line = lines.get(STACK_LINE).ok_or_else(bad)?;
    let blank = |b: &&u8| matches!(b, b' ' | b'\t');
    let lead = line.iter().take_while(blank).count();
    let sign = usize::from(matches!(line.get(lead), Some(b'+' | b'-')));
    let digits = line[lead + sign..].iter().take_while(|b| b.is_ascii_digit()).count();
    let tail = &line[lead + sign + digits..];
    let end = &tail[tail.iter().take_while(blank).count()..];
    if digits == 0 || !matches!(end, b"" | b"\r" | b"\n" | b"\r\n") {
        return Err(bad());
    }
    let mut out = lines[..STACK_LINE].concat();
    out.extend_from_slice(&line[..lead]);
    out.extend_from_slice(recoil_limit.to_string().as_bytes());
    out.extend_from_slice(tail);
    out.extend(lines[STACK_LINE + 1..].concat());
    Ok(out)
}

// --------------------------------------------------------------- TRIM.DAT

const END_OF_FILE: Error = Error::Runtime(62, "Input past end of file");

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DatValue {
    /// `None` is VB Null (`#NULL#`).
    pub value: Option<f64>,
    /// Quoted energy or depth: Input# stored a String, which compares
    /// differently from a number.
    pub quoted: bool,
}

/// Z, energy (eV), x, y, z (Angstrom), cos x, cos y, cos z.
pub type DatRow = [DatValue; 8];

/// Header length of a native TRANSMIT/BACKSCAT/SPUTTER report, if `lines` is one.
pub fn native_event_header_lines<S: AsRef<str>>(lines: &[S]) -> Option<usize> {
    let line = |i: usize| lines[i].as_ref();
    if lines.len() < 12 || !line(0).contains("SRIM-2013.00") {
        return None;
    }
    let last = if strip(line(4)) == "SPUTTERING   CALCULATION" { lines.len() } else { 12 };
    (11..last)
        .find(|&end| {
            line(end).starts_with(" Numb Numb ")
                && line(end - 1).starts_with(" Ion  Atom ")
                && line(end - 3).starts_with("= *** This data file is in the same format as TRIM.DAT")
        })
        .map(|end| end + 1)
}

/// Rows of a TRIM.DAT file, read one at a time as TRIM does.
///
/// Iteration ends after the first error; TRIM still runs the rows before it.
#[derive(Debug, Clone)]
pub struct TrimDat {
    lines: Vec<String>,
    reader: VbReader,
    ignore_atomic_number: bool,
    done: bool,
}

impl TrimDat {
    pub fn open(path: impl AsRef<Path>, start_cursor: usize, ignore_atomic_number: bool) -> Result<Self> {
        Self::parse(&std::fs::read(path)?, start_cursor, ignore_atomic_number)
    }

    /// `start_cursor` rows are skipped by line (resumed runs). The ion modes
    /// 4, 5 and 8 set `ignore_atomic_number`: column Z then reads as 0.
    pub fn parse(bytes: &[u8], start_cursor: usize, ignore_atomic_number: bool) -> Result<Self> {
        let text = universal_newlines(&latin1_decode(bytes));
        let mut lines: Vec<String> = text.split('\n').map(str::to_owned).collect();
        if lines.last().is_some_and(String::is_empty) {
            lines.pop();
        }
        if lines.len() < 10 {
            return Err(END_OF_FILE);
        }
        match native_event_header_lines(&lines) {
            Some(12) => return Err(END_OF_FILE),
            Some(_) => return Err(TYPE_MISMATCH),
            None => {}
        }
        let rows = lines.get(10 + start_cursor..).ok_or(END_OF_FILE)?;
        let reader = VbReader::new(&rows.join("\n"));
        lines.truncate(10);
        Ok(TrimDat { lines, reader, ignore_atomic_number, done: false })
    }

    /// The eighth header line, which TRIM keeps as the run title.
    pub fn title(&self) -> &str {
        &self.lines[7]
    }

    /// The ten header lines.
    pub fn header(&self) -> &[String] {
        &self.lines
    }

    fn row(&mut self) -> Result<Option<DatRow>> {
        let line = loop {
            if self.reader.at_end() {
                return Ok(None);
            }
            let line: String = self.reader.rest().iter().take_while(|c| **c != '\n').collect();
            if !strip(&line).is_empty() {
                break line;
            }
            self.reader.line();
        };
        if self.reader.rest().len() < 6 {
            return Err(END_OF_FILE);
        }
        if line.starts_with("B ") {
            // BACKSCAT separates the minus sign of the depth from its digits.
            let tail: String = line.chars().skip(6).map(|c| if c == ',' { ' ' } else { c }).collect();
            let tokens = split(&tail);
            if tokens.len() == 9 && tokens[2] == "-" && tokens[3].starts_with(|c: char| c.is_ascii_digit() || "²³¹".contains(c)) {
                return Err(END_OF_FILE);
            }
        }
        self.reader.advance(6); // ion label, Input$(6)
        let mut row = [DatValue { value: Some(0.0), quoted: false }; 8];
        for (field, cell) in row.iter_mut().enumerate() {
            self.reader.skip_blank();
            let quoted = match self.reader.peek() {
                None => return Err(END_OF_FILE),
                Some(c) => c == '"',
            };
            let token = match self.date_token() {
                Some(token) => token,
                None => self.reader.token().map_err(|_| END_OF_FILE)?,
            };
            if field == 0 && self.ignore_atomic_number {
                continue;
            }
            *cell = DatValue {
                value: if quoted { Some(finite(&token)?) } else { dat_number(&token)? },
                quoted: quoted && (field == 1 || field == 2),
            };
        }
        Ok(Some(row))
    }

    /// `#...#` literal, which may contain blanks.
    fn date_token(&mut self) -> Option<String> {
        let rest = self.reader.rest();
        if rest.first() != Some(&'#') {
            return None;
        }
        let end = 1 + rest[1..].iter().position(|c| matches!(c, '#' | ',' | '\n'))?;
        if rest[end] != '#' {
            return None;
        }
        let token = rest[..=end].iter().collect();
        self.reader.advance(end + 1);
        self.reader.skip_delimiter();
        Some(token)
    }
}

impl Iterator for TrimDat {
    type Item = Result<DatRow>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        let row = self.row().transpose();
        self.done = !matches!(row, Some(Ok(_)));
        row
    }
}

fn finite(token: &str) -> Result<f64> {
    parse_f64(token).filter(|v| v.is_finite()).ok_or(TYPE_MISMATCH)
}

/// Numeric, date, Boolean, Null, radix and D-exponent forms seen through Input#.
fn dat_number(token: &str) -> Result<Option<f64>> {
    let upper = token.to_ascii_uppercase();
    match upper.as_str() {
        "#NULL#" => return Ok(None),
        "" | "#FALSE#" => return Ok(Some(0.0)),
        "#TRUE#" => return Ok(Some(-1.0)),
        _ => {}
    }
    if let Some(v) = upper.strip_prefix('#').and_then(|t| t.strip_suffix('#')).and_then(ole_date) {
        return Ok(Some(v));
    }
    if let Some(v) = radix(&upper) {
        return Ok(Some(v));
    }
    // A D exponent is dropped: 1.5D3 reads as 1.5.
    let b = token.as_bytes();
    if number_prefix(b, b"dD") == b.len() {
        if let Some(i) = token.find(['d', 'D']) {
            return finite(&token[..i]).map(Some);
        }
    }
    finite(token).map(Some)
}

/// `&H`/`&O` literal in upper case, as a signed Integer or Long.
pub fn radix(upper: &str) -> Option<f64> {
    let digits = upper.strip_prefix(['+', '-']).unwrap_or(upper).strip_prefix('&')?;
    let base = match digits.chars().next()? {
        'H' => 16,
        'O' => 8,
        _ => return None,
    };
    let digits = &digits[1..];
    if digits.starts_with('+') {
        return None;
    }
    let significant = digits.trim_start_matches('0');
    let v = if significant.is_empty() && !digits.is_empty() { 0 } else { u32::from_str_radix(significant, base).ok()? };
    Some(if v <= 0xffff { f64::from(v as u16 as i16) } else { f64::from(v as i32) })
}

/// OLE date of `m/d/Y`, `Y-m-d`, `m/d/Y H:M` or `H:M`.
pub fn ole_date(text: &str) -> Option<f64> {
    fn field(s: &str, min: i64, max: i64) -> Option<i64> {
        let ok = (1..=2).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit());
        s.parse().ok().filter(|v| ok && (min..=max).contains(v))
    }
    fn day(s: &str) -> Option<i64> {
        match s.strip_prefix(' ') {
            Some(d) if d.len() == 1 => field(d, 1, 9),
            _ => field(s, 1, 31),
        }
    }
    fn year(s: &str) -> Option<i64> {
        let ok = s.len() == 4 && s.bytes().all(|b| b.is_ascii_digit());
        s.parse().ok().filter(|v| ok && *v >= 1)
    }
    fn clock(s: &str) -> Option<i64> {
        let (h, m) = s.split_once(':')?;
        Some(field(h, 0, 23)? * 3600 + field(m, 0, 59)? * 60)
    }
    fn days(y: i64, m: i64, d: i64) -> Option<i64> {
        let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
        let length = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][(m - 1) as usize];
        if d > length {
            return None;
        }
        // Days since 0000-03-01, then relative to 1899-12-30.
        let (y, m) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) };
        Some(365 * y + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + d - 1 - 693899)
    }
    fn us(s: &str) -> Option<i64> {
        let mut p = s.splitn(3, '/');
        let (m, d, y) = (p.next()?, p.next()?, p.next()?);
        days(year(y)?, field(m, 1, 12)?, day(d)?)
    }
    let iso = |s: &str| {
        let mut p = s.splitn(3, '-');
        let (y, m, d) = (p.next()?, p.next()?, p.next()?);
        days(year(y)?, field(m, 1, 12)?, day(d)?)
    };
    if let Some(d) = us(text).or_else(|| iso(text)) {
        return Some(d as f64);
    }
    if let Some(seconds) = clock(text) {
        return Some(seconds as f64 / 86400.0);
    }
    let time = text.rfind(is_space)?;
    let d = us(text[..time].trim_end_matches(is_space))?;
    let fraction = clock(&text[time + text[time..].chars().next()?.len_utf8()..])? as f64 / 86400.0;
    // Before the epoch the time of day counts away from zero.
    Some(d as f64 + if d < 0 { -fraction } else { fraction })
}
