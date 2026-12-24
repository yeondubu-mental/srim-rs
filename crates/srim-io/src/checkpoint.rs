//! `SRIM Restore\*.sav`: tally arrays, stopping tables and `TDATA.sav`.
//!
//! The thirteen Variant files and `STOPPING.sav` hold VB `Put` records (type
//! tag, then payload; first index fastest). `YZRANGE#.sav` and `YZRADIAL#.sav`
//! are untagged Doubles. `TDATA.sav` and `TRIMIN.sav` are text.

use crate::num::{numbers, parse_vb_number, VbNum};
use crate::reader::VbReader;
use crate::text::{is_space, latin1_decode, latin1_encode, lstrip, split};
use crate::trimin::{TrimInput, TrimSettings};
use crate::vbfmt::{print_zones, vb_format, vb_print_num};
use crate::{Error, Result};
use std::io::Write;
use std::path::{Path, PathBuf};

// --------------------------------------------------------------- Variants

/// One Variant cell of a tally array.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Variant {
    /// Never written since `ReDim`; counts as 0.
    #[default]
    Empty,
    /// VB Null: a tally that received a `#NULL#` energy.
    Null,
    I2(i16),
    I4(i32),
    R4(f32),
    R8(f64),
}

impl Variant {
    pub fn tag(self) -> u16 {
        match self {
            Variant::Empty => 0,
            Variant::Null => 1,
            Variant::I2(_) => 2,
            Variant::I4(_) => 3,
            Variant::R4(_) => 4,
            Variant::R8(_) => 5,
        }
    }

    pub fn as_f64(self) -> f64 {
        self.to_num().as_f64()
    }

    /// Numeric value with its VB type; Empty is Integer 0, Null is NaN.
    pub fn to_num(self) -> VbNum {
        match self {
            Variant::Empty => VbNum::Int(0),
            Variant::Null => VbNum::Double(f64::NAN),
            Variant::I2(v) => VbNum::Int(v.into()),
            Variant::I4(v) => VbNum::Int(v),
            Variant::R4(v) => VbNum::Single(v),
            Variant::R8(v) => VbNum::Double(v),
        }
    }

    pub fn encode_into(self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.tag().to_le_bytes());
        match self {
            Variant::Empty | Variant::Null => {}
            Variant::I2(v) => out.extend_from_slice(&v.to_le_bytes()),
            Variant::I4(v) => out.extend_from_slice(&v.to_le_bytes()),
            Variant::R4(v) => out.extend_from_slice(&v.to_le_bytes()),
            Variant::R8(v) => out.extend_from_slice(&v.to_le_bytes()),
        }
    }
}

impl From<VbNum> for Variant {
    fn from(v: VbNum) -> Self {
        match v {
            VbNum::Int(v) => i16::try_from(v).map_or(Variant::I4(v), Variant::I2),
            VbNum::Single(v) => Variant::R4(v),
            VbNum::Double(v) => Variant::R8(v),
        }
    }
}

pub fn encode_variants(cells: &[Variant]) -> Vec<u8> {
    let mut out = Vec::with_capacity(cells.len() * 10);
    cells.iter().for_each(|c| c.encode_into(&mut out));
    out
}

/// Variant cells and the undecoded bytes after them.
#[derive(Debug, Clone, PartialEq)]
pub struct VariantStream {
    pub cells: Vec<Variant>,
    pub suffix: Vec<u8>,
}

impl VariantStream {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = encode_variants(&self.cells);
        out.extend_from_slice(&self.suffix);
        out
    }
}

/// Decode records until `limit` cells or the end of `data`.
///
/// With `allow_suffix`, an unknown tag or a lone trailing byte ends decoding
/// and the remaining bytes are kept. A known tag with a short payload always fails.
pub fn parse_variants(data: &[u8], allow_suffix: bool, limit: Option<usize>) -> Result<VariantStream> {
    let mut cells = Vec::new();
    let mut at = 0;
    while at < data.len() && limit != Some(cells.len()) {
        let tag = data.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
        let size = match tag {
            Some(0 | 1) => 0,
            Some(2) => 2,
            Some(3 | 4) => 4,
            Some(5) => 8,
            _ if allow_suffix => break,
            Some(tag) => return Err(Error::format(format!("unknown VB Variant tag 0x{tag:04x} at offset {at}"))),
            None => return Err(Error::format(format!("truncated VB Variant tag at offset {at}"))),
        };
        let payload = data
            .get(at + 2..at + 2 + size)
            .ok_or_else(|| Error::format(format!("truncated VB Variant payload at offset {at}")))?;
        cells.push(match tag {
            Some(1) => Variant::Null,
            Some(2) => Variant::I2(i16::from_le_bytes(payload.try_into().unwrap())),
            Some(3) => Variant::I4(i32::from_le_bytes(payload.try_into().unwrap())),
            Some(4) => Variant::R4(f32::from_le_bytes(payload.try_into().unwrap())),
            Some(5) => Variant::R8(f64::from_le_bytes(payload.try_into().unwrap())),
            _ => Variant::Empty,
        });
        at += 2 + size;
    }
    Ok(VariantStream { cells, suffix: data[at..].to_vec() })
}

/// VB `Get` of `count` cells: reads past the end of the file return zero bytes.
pub fn get_variants(data: &[u8], count: usize) -> Result<Vec<Variant>> {
    let mut padded = data.to_vec();
    padded.resize(data.len().max(count * 10), 0);
    let cells = parse_variants(&padded, true, Some(count))?.cells;
    if cells.len() < count {
        return Err(Error::format(format!("restore file holds {} of {count} cells", cells.len())));
    }
    Ok(cells)
}

/// VB `Get` of `count` untagged Doubles, zero-filled past the end.
pub fn get_doubles(data: &[u8], count: usize) -> Vec<f64> {
    let mut padded = data.to_vec();
    padded.resize(count * 8, 0);
    padded.as_chunks::<8>().0.iter().map(|b| f64::from_le_bytes(*b)).collect()
}

/// VB `Put` from offset 0: overwrites in place and keeps a longer old tail.
pub fn put(path: impl AsRef<Path>, data: &[u8]) -> Result<()> {
    let mut file = std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(path)?;
    Ok(file.write_all(data)?)
}

/// File in `directory` whose name matches without regard to case.
pub fn find_file(directory: impl AsRef<Path>, name: &str) -> Result<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(directory.as_ref())? {
        let entry = entry?;
        if entry.file_name().to_string_lossy().eq_ignore_ascii_case(name) {
            found.push(entry.path());
        }
    }
    match found.len() {
        1 => Ok(found.remove(0)),
        n => Err(Error::Io(std::io::ErrorKind::NotFound, format!("{name}: {n} matching restore files"))),
    }
}

// ---------------------------------------------------------- tally arrays

/// Tally arrays saved as Variants, in the order TRIM's reader lists them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tally {
    Range, Vacancy, E2Recoil, Ioniz, Phonon, NoVac, Sputter,
    Range3D, Recoil3D, Ioniz3D, Phonon3D, NoVac3D, Vac3D,
}

impl Tally {
    pub const ALL: [Tally; 13] = [
        Tally::Range, Tally::Vacancy, Tally::E2Recoil, Tally::Ioniz, Tally::Phonon, Tally::NoVac, Tally::Sputter,
        Tally::Range3D, Tally::Recoil3D, Tally::Ioniz3D, Tally::Phonon3D, Tally::NoVac3D, Tally::Vac3D,
    ];

    pub fn file_name(self) -> &'static str {
        match self {
            Tally::Range => "XRANGE.sav",
            Tally::Vacancy => "VACANCY.sav",
            Tally::E2Recoil => "E2RECOIL.sav",
            Tally::Ioniz => "IONIZ.SAV",
            Tally::Phonon => "PHONON.sav",
            Tally::NoVac => "NOVAC.sav",
            Tally::Sputter => "SPUTTER.sav",
            Tally::Range3D => "Range3D.sav",
            Tally::Recoil3D => "Recoil3D.sav",
            Tally::Ioniz3D => "Ioniz3D.sav",
            Tally::Phonon3D => "Phonon3D.sav",
            Tally::NoVac3D => "NoVac3D.sav",
            Tally::Vac3D => "Vac3D.sav",
        }
    }

    /// Extents of the two VB dimensions for `elements` target elements.
    /// The first runs fastest; atom 1 is the ion.
    pub fn extents(self, elements: usize) -> (usize, usize) {
        match self {
            Tally::Range | Tally::Vacancy | Tally::E2Recoil => (elements + 1, 100),
            Tally::Ioniz | Tally::Phonon => (2, 100),
            Tally::NoVac => (100, 1),
            Tally::Sputter => (elements + 1, 200),
            _ => (100, 100),
        }
    }

    pub fn cell_count(self, elements: usize) -> usize {
        let (a, b) = self.extents(elements);
        a * b
    }
}

pub const YZ_CELLS: usize = 200;
/// Energies per species and layer in STOPPING.sav.
pub const STOPPING_ENERGIES: usize = 1000;

/// The binary files of a Restore directory.
#[derive(Debug, Clone, PartialEq)]
pub struct RestoreArrays {
    /// Number of target elements.
    pub elements: usize,
    /// Indexed by `Tally as usize`; cell `(i, j)` is `i-1 + extent1*(j-1)`.
    pub tallies: [Vec<Variant>; 13],
    /// YZRANGE#.sav and YZRADIAL#.sav, `(1..=2, 1..=100)`.
    pub yz_range: Vec<f64>,
    pub yz_radial: Vec<f64>,
    /// STOPPING.sav: species, then layer, then energy 1..=1000 (fastest).
    pub stopping: Vec<Variant>,
}

impl RestoreArrays {
    /// State after `ReDim`. `tabled` species have stopping tables
    /// (only the ion in a Kinchin-Pease run).
    pub fn new(elements: usize, layers: usize, tabled: usize) -> Self {
        RestoreArrays {
            elements,
            tallies: Tally::ALL.map(|t| vec![Variant::Empty; t.cell_count(elements)]),
            yz_range: vec![0.0; YZ_CELLS],
            yz_radial: vec![0.0; YZ_CELLS],
            stopping: vec![Variant::Empty; tabled * layers * STOPPING_ENERGIES],
        }
    }

    pub fn tally(&self, tally: Tally) -> &[Variant] {
        &self.tallies[tally as usize]
    }

    pub fn tally_mut(&mut self, tally: Tally) -> &mut Vec<Variant> {
        &mut self.tallies[tally as usize]
    }

    pub fn read(directory: impl AsRef<Path>, elements: usize, layers: usize, tabled: usize) -> Result<Self> {
        let read = |name: &str| -> Result<Vec<u8>> { Ok(std::fs::read(find_file(directory.as_ref(), name)?)?) };
        let mut out = Self::new(elements, layers, tabled);
        for tally in Tally::ALL {
            out.tallies[tally as usize] = get_variants(&read(tally.file_name())?, tally.cell_count(elements))?;
        }
        out.yz_range = get_doubles(&read("YZRANGE#.sav")?, YZ_CELLS);
        out.yz_radial = get_doubles(&read("YZRADIAL#.sav")?, YZ_CELLS);
        out.stopping = get_variants(&read("STOPPING.sav")?, out.stopping.len())?;
        Ok(out)
    }

    /// `Put` every file in the order TRIM does.
    pub fn write(&self, directory: impl AsRef<Path>) -> Result<()> {
        let directory = directory.as_ref();
        std::fs::create_dir_all(directory)?;
        let doubles = |v: &[f64]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
        let tally = |t: Tally| put(directory.join(t.file_name()), &encode_variants(self.tally(t)));
        put(directory.join("STOPPING.sav"), &encode_variants(&self.stopping))?;
        tally(Tally::Range)?;
        put(directory.join("YZRANGE#.sav"), &doubles(&self.yz_range))?;
        put(directory.join("YZRADIAL#.sav"), &doubles(&self.yz_radial))?;
        for t in [
            Tally::Ioniz, Tally::Vacancy, Tally::Phonon, Tally::E2Recoil, Tally::NoVac, Tally::Sputter, Tally::Range3D,
            Tally::Recoil3D, Tally::Ioniz3D, Tally::Phonon3D, Tally::Vac3D, Tally::NoVac3D,
        ] {
            tally(t)?;
        }
        Ok(())
    }
}

// ----------------------------------------------------------- TDATA.sav

const COLORS_HEADING: &str = "Plotting Colors from TRIM.CFG";
const PLOTS_HEADING: &str = "Collision Plots and Plot Positions";
const LAYERS_HEADING: &str = "TGT Layers: Name      Width(A),    Depth(A), Density(g/cm3), Stoichiometry (Tgt.Atoms)";
const PLOT_RANGE_HEADING: &str = "Plot Display Start Depth (A), End Depth(A), Depth Resolution (Ang.)";
const EVENT_HEADING: &str = " Special Neutron/Electron event number :";

const DEFAULT_COLORS: &str = " 16777215      255           6             16777215      255           16777215      16777215      16777215      255           8388608       65280         16776960 ";
const DAT_COLORS: &str = " 16777215      255           6             65535         255           16777215      0             16711680      255           8388608       65280         16776960 ";

/// The closing lines of TDATA.sav: cfg colors and GUI plot positions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiTail(pub Vec<String>);

impl UiTail {
    fn with_colors(colors: &str) -> Self {
        UiTail(
            [
                COLORS_HEADING,
                colors,
                " 16777215  4227327  15982183  16744703  16777088  13159423  16760769  8421376  6422724  8388736  4755857  9408399  16777215 ",
                " 255  837122  16417654  12519886  13814035  9673727  16711680  65280  12615935  16716287  8700353  12566463  255 ",
                PLOTS_HEADING,
                " 0             0             0             0             0             200           0             0             0             162           0             0 ",
                "Animated Collison Plot Position",
                " 2865          2935          3005          3075 ",
                "",
            ]
            .map(str::to_owned)
            .to_vec(),
        )
    }

    /// Tail of the first save of a run.
    pub fn first_save() -> Self {
        Self::with_colors(DAT_COLORS)
    }

    /// Tail of later saves in the same run.
    pub fn later_save() -> Self {
        Self::with_colors(DEFAULT_COLORS)
    }

    fn edit(&mut self, line: usize, change: impl FnOnce(&mut Vec<VbNum>)) -> Result<()> {
        let bad = || Error::format("unsupported TDATA plot line");
        let text = self.0.get_mut(line).ok_or_else(bad)?;
        let mut fields = numbers(text)?;
        if fields.len() < 12 {
            return Err(bad());
        }
        change(&mut fields);
        *text = print_zones(&fields.iter().map(|v| vb_print_num(*v)).collect::<Vec<_>>());
        Ok(())
    }

    /// Fields that TRIM keeps from TRIM.cfg.
    pub fn apply_settings(&mut self, settings: &TrimSettings) -> Result<()> {
        self.edit(1, |c| {
            c[2] = settings.label[0].into();
            for (slot, color) in c[8..12].iter_mut().zip(settings.distributions) {
                *slot = color.into();
            }
        })?;
        let row = |first: i32, k: usize| {
            std::iter::once(first).chain(settings.recoil_colors.iter().map(|r| r[k])).map(vb_print_num).collect::<String>()
        };
        self.0[2] = row(16777215, 1);
        self.0[3] = row(255, 2);
        Ok(())
    }

    /// Loading a saved run resets three animated-plot colors.
    pub fn apply_resume(&mut self) -> Result<()> {
        self.edit(1, |c| [3, 6, 7].into_iter().for_each(|k| c[k] = 16777215.into()))
    }

    /// Record the TRIM.IN plot type. `standard` is false for a caller-supplied tail.
    pub fn apply_plot_type(&mut self, plot_type: i32, standard: bool) -> Result<()> {
        let line = 1 + self.0.iter().position(|l| l == PLOTS_HEADING).ok_or_else(|| Error::format("TDATA plot heading is missing"))?;
        if plot_type == 0 {
            let text = self.0.get_mut(line).filter(|t| t.is_char_boundary(2)).ok_or_else(|| Error::format("TDATA plot line is missing"))?;
            text.replace_range(..2, " 1");
        } else if standard && (1..=4).contains(&plot_type) {
            self.edit(line, |c| (0..4).for_each(|i| c[i] = i32::from(plot_type == 4 || plot_type == i as i32).into()))?;
        }
        Ok(())
    }

    /// Lines written before run-time error 5 stops a save whose plotted depth is at most 1 Angstrom.
    pub fn truncate_for_axis_error(&mut self) {
        let keep = self.0.len().saturating_sub(2);
        self.0.truncate(keep);
        self.0.push(String::new());
    }
}

/// One target element line. Energies are those used by the run, in eV.
#[derive(Debug, Clone, PartialEq)]
pub struct TdataElement {
    pub z: i32,
    pub mass: VbNum,
    pub ed: VbNum,
    pub lattice: VbNum,
    pub surface: VbNum,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TdataLayer {
    pub name: String,
    pub width: VbNum,
    /// Depth of the layer bottom.
    pub bottom: VbNum,
    pub density: VbNum,
    pub stoich: Vec<VbNum>,
}

/// Everything TRIM prints to TDATA.sav. `None` prints as an empty field.
///
/// The caller supplies finished statistics; this type does no physics.
#[derive(Debug, Clone, PartialEq)]
pub struct TdataState {
    pub target_name: String,
    pub ion_z: i32,
    pub ion_mass: VbNum,
    pub energy_kev: VbNum,
    pub angle: VbNum,
    pub current: i32,
    pub total: i32,
    pub autosave: i32,
    pub transmitted: i32,
    pub backscattered: i32,
    /// Energy (eV), x, y, z, cos x, cos y, cos z, sin x. A resumed run keeps
    /// text it could not read as a number.
    pub ion: [Option<InputItem>; 8],
    /// Mean range, straggling, vacancies per ion.
    pub averages: [Option<VbNum>; 3],
    pub sums: [Option<VbNum>; 8],
    pub lateral_sums: [Option<VbNum>; 4],
    /// Lateral and radial statistics, then the previous plot x.
    pub lateral: [Option<VbNum>; 5],
    /// Mode, sputter, ranges, backscatter, transmit, collisions, damage type, seed 1, seed 2.
    pub flags: [i32; 9],
    pub elements: Vec<TdataElement>,
    pub layers: Vec<TdataLayer>,
    pub lowest_energy: VbNum,
    pub ed_min: VbNum,
    /// Sputtered atoms and energy (eV) per target element.
    pub sputter: Vec<(VbNum, VbNum)>,
    pub xmin: VbNum,
    pub xmax: VbNum,
    pub bin_width: VbNum,
    /// Rows consumed from TRIM.DAT; present in modes 4 and above.
    pub dat_cursor: Option<i32>,
    pub ui_tail: UiTail,
}

fn field(v: Option<VbNum>, mask: &str) -> Result<String> {
    crate::vbfmt::vb_format_opt(v, mask)
}

fn fields(values: &[Option<VbNum>], mask: &str) -> Result<Vec<String>> {
    values.iter().map(|v| field(*v, mask)).collect()
}

/// Sums in print zones: a negative one, from a negative bin width, takes a blank less.
fn sums(values: &[Option<VbNum>]) -> Result<String> {
    Ok(print_zones(&fields(values, "0.00000E+000")?))
}

impl TdataState {
    pub fn to_text(&self) -> Result<String> {
        let rule = "=".repeat(60);
        let print = |v: VbNum| vb_print_num(v);
        let ion = self.ion.iter().enumerate().map(|(k, v)| match v {
            Some(InputItem::Text(t)) => Ok(t.clone()),
            Some(InputItem::Number(v)) => vb_format(*v, if k < 4 { "0.00000E+00" } else { "0.000000" }),
            None => Ok(String::new()),
        });
        let ion = ion.collect::<Result<Vec<_>>>()?;
        let mut o: Vec<String> = vec![
            rule.clone(),
            "                 Saved DATA File for TRIM                   ".into(),
            "       Changes will Modify Continued TRIM Calculations      ".into(),
            rule,
            "TRIM  Version  Number  /  Calculation Name ".into(),
            format!("\"SRIM-2013.00\"    \"{}\"", self.target_name),
            "ION DATA:At.Numb, Mass(amu), Energy (keV) , Angle to Target".into(),
            format!("          {}     {}  {}    {}", self.ion_z, vb_format(self.ion_mass, "0.0000")?,
                vb_format(self.energy_kev, "0.0000E+00")?, vb_format(self.angle, "00.0")?),
            "ION NUMB: Current, Total, AutoSave, Transmitted, Backscattered ".into(),
            format!("        {} {}  {}    {}    {}", self.current, self.total, self.autosave, self.transmitted, self.backscattered),
            "CURRENT ION: Energy(eV),  Depth (X,Y,Z), Trajectory: Cos(X,Y,Z), Sin(X)".into(),
            ion.join(" "),
            "ION AVGS:  Range,      Straggling,   Vacancies/Ion".into(),
            "        ".to_owned() + &fields(&self.averages, "0.0000E+00")?.join("   "),
            "ION SUMS:  Range,Straggling,(Vacancies,Replacements,Interstitials)/Ang.".into(),
            sums(&self.sums)?,
            "Ion Y-Z Lateral Data :  Range, Straggling, Kurtosis, Radial Dev.".into(),
            sums(&self.lateral_sums)?,
            sums(&self.lateral)?,
            "Cascade Type, FileFLAGS: Sputter, Ranges, Backscatter, Transmit, Collisions, Random Seeds(2)".into(),
            "  ".to_owned() + &self.flags.map(|v| v.to_string()).join(" "),
            "TGT DATA: ------- Numb.Elements, Numb.Layers -----------------".into(),
            format!("{:23}{}{:11}{}", "", self.elements.len(), "", self.layers.len()),
            "TGT DATA: Atomic Numb, Mass,  Disp., Binding, Surf. Energy(eV)".into(),
        ];
        for e in &self.elements {
            o.push(print_zones(&[
                print(e.z.into()), vb_format(e.mass, "0.0000")?, vb_format(e.ed, "0.00")?,
                vb_format(e.lattice, "0.00")?, vb_format(e.surface, "0.00")?,
            ]));
        }
        o.push(LAYERS_HEADING.into());
        for l in &self.layers {
            let mut second = vb_format(l.bottom, "0.0000E+00")? + "    " + &vb_format(l.density, "0.0000E+00")?;
            for v in &l.stoich {
                second += &vb_format(*v, " 0.00000E+00;- 0.00000E+00")?;
            }
            o.push(print_zones(&[format!("    \"{}\" {}", l.name, vb_format(l.width, "0.0000E+00")?), second]));
        }
        o.push(ENERGIES_HEADING.into());
        o.push(print_zones(&[print(self.lowest_energy), print(self.ed_min)]));
        o.push(format!("Total Sputtered Atoms and Energy (eV)     (Target Atoms 1 - {}  )", self.elements.len()));
        let mut sputter = String::new();
        for (atoms, energy) in &self.sputter {
            sputter += &format!("    {} {}", vb_format(*atoms, "0.000E+000")?, vb_format(*energy, "0.000E+000")?);
        }
        o.push(sputter + " ");
        o.push(PLOT_RANGE_HEADING.into());
        o.push(print_zones(&[print(self.xmin), print(self.xmax), print(self.bin_width)]));
        if let Some(cursor) = self.dat_cursor {
            o.push(EVENT_HEADING.into());
            o.push(print(cursor.into()));
        }
        o.extend(self.ui_tail.0.iter().cloned());
        Ok(o.join("\r\n"))
    }

    pub fn write(&self, directory: impl AsRef<Path>) -> Result<()> {
        Ok(std::fs::write(directory.as_ref().join("TDATA.sav"), latin1_encode(&self.to_text()?)?)?)
    }
}

const ENERGIES_HEADING: &str = "Lowest E,  Ed(min)  (eV)";

/// An `Input #` item that may be left as text.
#[derive(Debug, Clone, PartialEq)]
pub enum InputItem {
    Number(VbNum),
    Text(String),
}

/// The TDATA.sav fields a resumed calculation reads.
#[derive(Debug, Clone, PartialEq)]
pub struct Tdata {
    pub current: i32,
    pub total: i32,
    pub autosave: i32,
    pub transmitted: i32,
    pub backscattered: i32,
    /// Energy (eV), x, y, z, cos x, cos y, cos z, sin x. Fields saved empty
    /// make `Input #` run on into the following lines, as in TRIM.
    pub ion: Vec<InputItem>,
    pub sums: Vec<VbNum>,
    pub lateral: Vec<VbNum>,
    pub previous_x: Option<VbNum>,
    /// Read separately from the rounded per-element entries (0x4613d6).
    pub lowest_energy: VbNum,
    pub ed_min: VbNum,
    pub seeds: (i32, i32),
    /// Sputter, ranges, backscatter, transmit, collisions.
    pub file_flags: [i32; 5],
    /// Atoms and energy alternating, per target element.
    pub sputter: Vec<VbNum>,
    pub dat_cursor: Option<i32>,
    pub ui_tail: UiTail,
    pub lines: Vec<String>,
}

fn whole_numbers(line: &str) -> Result<Vec<i32>> {
    split(line)
        .into_iter()
        .map(|t| t.parse().map_err(|_| Error::format(format!("not an integer: {t:?}"))))
        .collect()
}

impl Tdata {
    pub fn read(directory: impl AsRef<Path>) -> Result<Self> {
        Self::parse(&std::fs::read(find_file(directory, "TDATA.sav")?)?)
    }

    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let lines: Vec<String> = latin1_decode(bytes).split("\r\n").map(str::to_owned).collect();
        let bad = |what: &str| Error::format(format!("TDATA.sav: {what}"));
        if lines.len() < 24 {
            return Err(bad("file is too short"));
        }
        let position = |heading: &str| lines.iter().position(|l| l == heading);
        let counts = numbers(&lines[9])?.into_iter().map(VbNum::trunc_i32).collect::<Result<Vec<_>>>()?;
        let [current, total, autosave, transmitted, backscattered] =
            counts.try_into().map_err(|_| bad("expected five ion counts"))?;
        let flags = whole_numbers(&lines[20])?;
        if flags.len() < 6 {
            return Err(bad("expected nine flags"));
        }
        let mut reader = VbReader::new(&lines[11..].join("\r\n"));
        let mut ion = Vec::with_capacity(8);
        for _ in 0..8 {
            reader.skip_blank();
            let text = reader.peek().is_some_and(|c| !"+-.0123456789".contains(c));
            let token = if text { reader.string()? } else { reader.token()? };
            ion.push(match parse_vb_number(&token) {
                Ok(v) => InputItem::Number(v),
                Err(Error::Format(_)) => InputItem::Text(token),
                Err(e) => return Err(e),
            });
        }
        let sputter = lines
            .iter()
            .position(|l| l.starts_with("Total Sputtered Atoms and Energy (eV)"))
            .and_then(|i| lines.get(i + 1))
            .ok_or_else(|| bad("sputter totals are missing"))?;
        let dat_cursor = match position(EVENT_HEADING) {
            Some(i) => Some(parse_vb_number(lines.get(i + 1).map_or("", |l| l))?.trunc_i32()?),
            None => None,
        };
        let colors = position(COLORS_HEADING).ok_or_else(|| bad("plot colors are missing"))?;
        let energies = position(ENERGIES_HEADING).and_then(|i| lines.get(i + 1)).ok_or_else(|| bad("energy limits are missing"))?;
        let [lowest_energy, ed_min] = numbers(energies)?[..] else { return Err(bad("malformed energy limits")) };
        let mut ui_tail = lines[colors..lines.len().min(colors + 8)].to_vec();
        ui_tail.push(String::new());
        Ok(Tdata {
            current, total, autosave, transmitted, backscattered, ion,
            sums: numbers(&lines[15])?,
            lateral: numbers(&lines[17])?,
            previous_x: numbers(&lines[18])?.get(4).copied(),
            lowest_energy,
            ed_min,
            seeds: (flags[flags.len() - 2], flags[flags.len() - 1]),
            file_flags: flags[1..6].try_into().unwrap(),
            sputter: numbers(sputter)?,
            dat_cursor,
            ui_tail: UiTail(ui_tail),
            lines,
        })
    }

    /// Overwrite the TRIMIN.sav fields that TRIM reads back from TDATA.sav.
    /// Phases and correction factors are not in TDATA and stay as they are.
    pub fn apply_to(&self, input: &mut TrimInput) -> Result<()> {
        let bad = |what: &str| Error::format(format!("TDATA.sav: {what}"));
        let line = |i: usize| self.lines.get(i).ok_or_else(|| bad("file is too short"));
        let mut title = VbReader::new(line(5)?);
        title.string()?;
        input.target_name = title.string()?;
        let [z, mass, energy, angle] = numbers(line(7)?)?[..] else { return Err(bad("malformed ion data")) };
        input.ion_z = z.trunc_i32()?;
        input.ion_mass = mass;
        input.energy = energy;
        input.angle = angle;
        input.number_ions = self.total.into();
        input.autosave = self.autosave;
        for (k, element) in input.elements.iter_mut().enumerate() {
            let [z, mass, ed, lattice, surface] = numbers(line(24 + k)?)?[..] else {
                return Err(bad("malformed target element"));
            };
            element.z = z.trunc_i32()?;
            element.mass = mass;
            for (list, v) in [(&mut input.ed, ed), (&mut input.lattice, lattice), (&mut input.surface, surface)] {
                *list.get_mut(k).ok_or_else(|| bad("target energies are missing"))? = v;
            }
        }
        let after = |heading: &str| {
            self.lines.iter().position(|l| l == heading).map(|i| i + 1).ok_or_else(|| bad("a section heading is missing"))
        };
        for (layer, text) in input.layers.iter_mut().zip(&self.lines[after(LAYERS_HEADING)?..]) {
            let malformed = || bad("malformed saved target layer");
            let body = lstrip(text).strip_prefix('"').ok_or_else(malformed)?;
            // The name may itself contain quotes; it ends at the last one before a blank.
            let end = body
                .match_indices('"')
                .map(|(i, _)| i)
                .rfind(|i| body[i + 1..].starts_with(is_space))
                .ok_or_else(malformed)?;
            let values = numbers(&body[end + 1..])?;
            let [width, bottom, density, ref stoich @ ..] = values[..] else { return Err(malformed()) };
            layer.name = body[..end].to_owned();
            layer.width = width;
            layer.bottom = Some(bottom); // 0x461286: not the sum of the rounded widths
            layer.density = density;
            layer.stoich = stoich.to_vec();
        }
        let [xmin, xmax, _] = numbers(line(after(PLOT_RANGE_HEADING)?)?)?[..] else {
            return Err(bad("malformed plot range"));
        };
        input.xmin = xmin;
        input.xmax = xmax;
        let [sputter, ranges, back, trans, collisions] = self.file_flags.map(|v| i32::from(v != 0));
        input.file_sputtered = sputter;
        input.file_ranges = ranges;
        input.file_backscatt = back;
        input.file_transmit = trans;
        input.file_collisions = collisions;
        input.file_exyz = 0.into();
        Ok(())
    }
}
