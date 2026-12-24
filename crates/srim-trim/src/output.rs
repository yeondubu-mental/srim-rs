//! The files TRIM writes ion by ion: RANGE_3D, BACKSCAT, TRANSMIT, SPUTTER,
//! TRIMOUT, COLLISON and EXYZ.

use crate::error::{Result, TrimError};
use crate::num::Num;
use crate::setup::Setup;
use srim_io::trim_output::{run_title, symbol2};
use srim_io::trimin::TrimInput;
use srim_io::vbfmt::{vb_cstr, vb_format, vb_str};
use srim_io::VbNum;
use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

/// Date and time printed in file headers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timestamp {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

impl Timestamp {
    /// The present in UTC; the standard library has no local calendar.
    pub fn now_utc() -> Self {
        let date = srim_sr::CalcDate::today_utc();
        let seconds = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) % 86400;
        Timestamp {
            year: date.year,
            month: date.month,
            day: date.day,
            hour: (seconds / 3600) as u8,
            minute: (seconds / 60 % 60) as u8,
            second: (seconds % 60) as u8,
        }
    }

    /// `YYYY-MM-DD`, optionally with `Thh:mm:ss` (or a blank instead of `T`).
    pub fn parse(text: &str) -> Option<Self> {
        let (date, time) = text.split_once(['T', ' ']).unwrap_or((text, "00:00:00"));
        fn three(s: &str, separator: char) -> Option<[u16; 3]> {
            let v = s.split(separator).map(|v| v.parse().ok()).collect::<Option<Vec<u16>>>()?;
            v.try_into().ok()
        }
        let ([year, month, day], [hour, minute, second]) = (three(date, '-')?, three(time, ':')?);
        let valid = (1..=9999).contains(&year)
            && (1..=12).contains(&month)
            && (1..=31).contains(&day)
            && hour < 24
            && minute < 60
            && second < 60;
        valid.then_some(Timestamp {
            year,
            month: month as u8,
            day: day as u8,
            hour: hour as u8,
            minute: minute as u8,
            second: second as u8,
        })
    }

    fn date(&self) -> String {
        format!("{:02}-{:02}-{:04}", self.month, self.day, self.year)
    }

    fn time(&self) -> String {
        format!("{:02}:{:02}:{:02}", self.hour, self.minute, self.second)
    }
}

/// `Format$`; Null prints nothing.
pub fn fmt(v: impl Into<Num>, mask: &str) -> Result<String> {
    match v.into().print() {
        Some(v) => Ok(vb_format(v, mask)?),
        None => Ok(String::new()),
    }
}

impl From<f64> for Num {
    fn from(v: f64) -> Num {
        Num::R8(v)
    }
}

impl From<i32> for Num {
    fn from(v: i32) -> Num {
        Num::Int(v.into())
    }
}

/// A particle as the event files show it. y and z are Null after a Null input.
#[derive(Debug, Clone, Copy)]
pub struct Particle {
    pub e: Num,
    pub x: Num,
    pub y: Num,
    pub z: Num,
    /// cos x, cos y, cos z
    pub cosines: [f64; 3],
}

/// Fields shared by the COLLISON.txt lines of one ion collision.
pub struct CollisionRow {
    pub ion: i32,
    pub kev: Num,
    pub at: Particle,
    pub stopping: Num,
    pub z: i32,
    pub transfer: Num,
}

/// Displacements, vacancies, interstitials and replacements.
pub type Damage = [Num; 4];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventFile {
    Trimout,
    Backscat,
    Transmit,
    Sputter,
    Range3D,
    Collison,
    Exyz,
}

const SRIM_LINE: &str = "============================== SRIM-2013.00 ==============================";
const SIGNED: &str = "  0.0000E+00; -0.0000E+00";
pub(crate) const COLLISION_HEAD: [&str; 4] = [
    "======================================================================================================",
    "  Ion    Energy    Depth     Lateral Distance (A)   Se    Atom  Recoil    Target Target Target Target ",
    "  Numb   (keV)      (A)       Y Axis    Z Axis    (eV/A)  Hit  Energy(eV) DISP.  VAC.   REPLAC INTER  ",
    "------------------------------------------------------------------------------------------------------",
];

pub struct Output {
    directory: PathBuf,
    date: Timestamp,
    files: [Option<BufWriter<File>>; 7],
    /// Title of the run, or line 8 of TRIM.DAT.
    title: String,
    header: Vec<String>,
    symbol: String,
    ion_z: i32,
    file_cascade: i32,
    /// Line 8 of TRIM.DAT as it stands there.
    dat: Option<String>,
    pka: bool,
    /// Header lines of COLLISON.txt that a TRIM.DAT run still replaces.
    ion_lines_left: u8,
    /// A resumed run appends to its files.
    resumed: bool,
}

fn symbol(z: i32) -> Result<String> {
    symbol2(z).ok_or_else(|| TrimError::input(format!("unknown element Z={z}")))
}

/// Cosines pass through a string and are limited to seven nines.
fn cosine(c: f64, low: f64) -> f64 {
    let v: f64 = vb_cstr(c).parse().unwrap_or(0.0);
    if v > 0.9999999 {
        0.9999999
    } else if v < low {
        -0.9999999
    } else {
        v
    }
}

fn atom_line(tag: char, ion: i32, z: i32, p: &Particle, cosines: [f64; 3]) -> Result<String> {
    let number = "     ".to_owned() + &vb_str(ion);
    let mut s = format!("{tag}{}", &number[number.len() - 5..]);
    let z = format!(" {z}");
    s += &format!(" {} ", &z[z.len() - 2..]);
    for (v, mask) in [
        (p.e, ".0000000E+00 "),
        (p.x, "  ######0E+00 "),
        (p.y, " .0000E+00 ;-.0000E+00 "),
        (p.z, " .0000E+00;-.0000E+00"),
        (cosines[0].into(), "   .0000000 ;  -.0000000 "),
        (cosines[1].into(), " .0000000 ;-.0000000 "),
        (cosines[2].into(), " .0000000;-.0000000"),
    ] {
        s += &fmt(v, mask)?;
    }
    Ok(s)
}

impl Output {
    /// `input` holds the file switches in effect; no file is opened yet.
    pub fn new(
        directory: &Path,
        input: &TrimInput,
        setup: &Setup,
        date: Timestamp,
        dat_title: Option<&str>,
        resumed: bool,
    ) -> Result<Output> {
        let names: Vec<&str> = input.layers.iter().map(|l| l.name.as_str()).collect();
        let title = match dat_title {
            Some(t) if t.chars().count() > 1 => t.to_owned(),
            _ => run_title(input.ion_z, input.energy, &names, setup.total)?,
        };
        let header = [
            "===== TRIMOUT.txt: File of Transmitted / Backscattered / Sputtered Atoms =====",
            "=  This file tabulates the kinetics of ions or atoms leaving the target.     =",
            "=  Column #1: S= Sputtered Atom, B= Backscattered Ion, T= Transmitted Ion.   =",
            "=  Col.#2: Ion Number, Col.#3: Z of atom leaving, Col.#4: Atom energy (eV).  =",
            "=  Col.#5-7: Last location:  X= Depth into target, Y,Z= Transverse axes.     =",
            "=  Col.#8-10: Cosines of final trajectory.                                   =",
            "= *** This data file is in the same format as TRIM.DAT (see manual for uses).=",
            &title,
            " Ion  Atom   Energy        Depth       Lateral-Position        Atom Direction      ",
            " Numb Numb    (eV)          X(A)        Y(A)       Z(A)      Cos(X)  Cos(Y) Cos(Z) ",
        ]
        .map(str::to_owned)
        .to_vec();
        Ok(Output {
            directory: directory.to_owned(),
            date,
            files: [const { None }; 7],
            title,
            header,
            symbol: symbol(input.ion_z)?,
            ion_z: input.ion_z,
            file_cascade: input.cascade,
            dat: dat_title.map(str::to_owned),
            pka: setup.mode.is_pka(),
            ion_lines_left: 3,
            resumed,
        })
    }

    pub fn is_open(&self, file: EventFile) -> bool {
        self.files[file as usize].is_some()
    }

    fn open(&mut self, file: EventFile) -> Result<()> {
        let name = match file {
            EventFile::Trimout => "TRIMOUT.txt",
            EventFile::Backscat => "BACKSCAT.txt",
            EventFile::Transmit => "TRANSMIT.txt",
            EventFile::Sputter => "SPUTTER.txt",
            EventFile::Range3D => "RANGE_3D.txt",
            EventFile::Collison => "COLLISON.txt",
            EventFile::Exyz => "EXYZ.txt",
        };
        let append = self.resumed && !(file == EventFile::Collison && self.pka);
        let path = self.directory.join(name);
        let handle = OpenOptions::new().create(true).write(true).append(append).truncate(!append).open(path)?;
        self.files[file as usize] = Some(BufWriter::with_capacity(1 << 16, handle));
        let mark = match file {
            _ if !append => None,
            EventFile::Backscat | EventFile::Range3D => Some(('-', "Resuming the Calculation ")),
            EventFile::Sputter => Some(('=', "Resuming the Calculation ")),
            EventFile::Transmit | EventFile::Collison => Some(('=', "Resuming TRIM Calculation ")),
            _ => None,
        };
        if let Some((c, text)) = mark {
            let line = |n: usize| c.to_string().repeat(n);
            let first = format!("{}   {text}", line(21));
            let pad = line(74usize.saturating_sub(first.len()));
            let stamp = format!("{} on {}", self.date.time(), self.date.date());
            self.raw(file, " ")?;
            self.raw(file, &(first + &pad))?;
            self.raw(file, &format!("{}   {stamp}   {}", line(21), line(25)))?;
        }
        Ok(())
    }

    fn raw(&mut self, file: EventFile, line: &str) -> Result<()> {
        if let Some(f) = &mut self.files[file as usize] {
            if line.is_ascii() {
                f.write_all(line.as_bytes())?;
            } else {
                f.write_all(&srim_io::text::latin1_encode(line)?)?;
            }
            f.write_all(b"\r\n")?;
        }
        Ok(())
    }

    fn line(&mut self, file: EventFile, line: &str) -> Result<()> {
        if let (Some(title), EventFile::Collison, 1.., true) =
            (&self.dat, file, self.ion_lines_left, line.starts_with("\u{ba}     Ion "))
        {
            // TRIM.DAT runs replace the three ion lines; the last shows line 8, however short.
            let title: String = title.chars().take(58).collect();
            self.ion_lines_left -= 1;
            if self.ion_lines_left == 2 {
                self.raw(file, "======  Special Calculation based on TRIM.DAT file.  =======")?;
                self.raw(file, &format!("={:58}=", ""))?;
                self.raw(file, &format!("={title}="))?;
            }
            return Ok(());
        }
        self.raw(file, line)
    }

    fn all(&mut self, file: EventFile, lines: &[&str]) -> Result<()> {
        lines.iter().try_for_each(|l| self.line(file, l))
    }

    fn top(&mut self, file: EventFile) -> Result<()> {
        self.all(file, &[SRIM_LINE, &"=".repeat(78)])
    }

    /// Header lines from `first` on.
    fn table_head(&mut self, file: EventFile, first: usize) -> Result<()> {
        for k in first..self.header.len() {
            let line = self.header[k].clone();
            self.line(file, &line)?;
        }
        Ok(())
    }

    /// Open the files that `input` asks for.
    pub fn start(&mut self, input: &TrimInput, setup: &Setup) -> Result<()> {
        let (back, trans, sputter) = (input.file_backscatt == 1, input.file_transmit == 1, input.file_sputtered == 1);
        let fresh = !self.resumed;
        if back || trans || sputter {
            self.open(EventFile::Trimout)?;
            if fresh {
                self.top(EventFile::Trimout)?;
                self.table_head(EventFile::Trimout, 0)?;
            }
        }
        for (wanted, file, text) in [
            (back, EventFile::Backscat, "========== SRIM Outputs\\BACKSCATSRIM Outputs\\ : File of Backscattered Ions ============="),
            (trans, EventFile::Transmit, "=================  TRANSMIT.txt : File of Transmitted Ions  =================="),
        ] {
            if wanted {
                self.open(file)?;
                if fresh {
                    self.top(file)?;
                    self.line(file, text)?;
                    self.table_head(file, 1)?;
                }
            }
        }
        if sputter {
            self.sputter_header(input, setup)?;
        }
        if input.file_ranges == 1 {
            self.range_header(input, setup)?;
        }
        if fresh && input.file_exyz.as_f64() > 0.0 {
            self.exyz_header(input, setup)?;
        }
        if if self.resumed { input.file_collisions != 0 } else { input.file_collisions > 0 } {
            if fresh || self.pka {
                self.collision_header(input, setup)?;
            } else {
                self.open(EventFile::Collison)?;
                self.all(EventFile::Collison, &COLLISION_HEAD)?;
            }
        }
        Ok(())
    }

    fn sputter_header(&mut self, input: &TrimInput, setup: &Setup) -> Result<()> {
        const F: EventFile = EventFile::Sputter;
        let rule = " =====================================================================";
        self.open(F)?;
        self.top(F)?;
        self.all(F, &[&"-".repeat(78), rule, "                       SPUTTERING   CALCULATION                       ", rule])?;
        if input.cascade == 3 {
            self.all(
                F,
                &[
                    "    >> Review plot of SPUTTERING YIELD vs. Surface Binding Energy <<  ",
                    "    >> for how yield changes with SBE (last plot of Menu of Plots)<<  ",
                ],
            )?;
        }
        self.all(
            F,
            &[
                rule,
                " =   AXIS DEFINITIONS: X=Depth, Y,Z= Lateral plane of target surface.=",
                " =   (If beam enters target at an angle, this tilt is in Y direction)=",
                " =   Shown are: Ion Number                                           =",
                " =              Sputtered atom type (atomic name) and energy (eV)    =",
                " =                 (Note: SBE is NOT subtracted from atom energy)    =",
                " =              Point of ejection relative to ion entrance point.    =",
                " =              Trajectional cosines of ejected atom.                =",
                " =                  Cosine (X) is negative indicating motion away    =",
                " =                     from the target surface.                      =",
                " =                  Cosine (Y) and Cosine (Z) are transverse motion. =",
                rule,
                " ==================  CALCULATION   DATA  =============================",
            ],
        )?;
        self.line(F, &format!("  Calculation Date= {}, Time= {}", self.date.date(), self.date.time()))?;
        self.line(F, "  Ion Data: Name,   Mass,   Energy (keV)")?;
        let (mass, energy) = (fmt(setup.mass[1], "###.#####")?, fmt(Num::from(input.energy), "#########.##")?);
        self.line(F, &format!("           {}    {mass} {energy}", self.symbol))?;
        if input.cascade != 3 {
            for a in 2..=setup.species {
                let s = symbol(setup.z[a])?;
                for (text, v) in [
                    ("  Displacement Energy of ", setup.ed[a]),
                    ("  Latt.Binding Energy of ", setup.lattice[a]),
                    ("  SurfaceBind. Energy of ", setup.surface[a]),
                ] {
                    self.line(F, &format!("{text}{s} = {} eV", fmt(v, "###0.00000")?))?;
                }
            }
        }
        self.line(F, &"=".repeat(78))?;
        self.table_head(F, 1)
    }

    fn range_header(&mut self, input: &TrimInput, setup: &Setup) -> Result<()> {
        const F: EventFile = EventFile::Range3D;
        self.open(F)?;
        self.top(F)?;
        self.all(F, &["====== SRIM Outputs\\RANGE_3D.txt : File of Final Ion Positions =====", ""])?;
        self.line(
            F,
            &format!("Ion = {} ({})   Ion Mass= {}", self.symbol, fmt(self.ion_z, "00")?, fmt(setup.mass[1], "000.0000")?),
        )?;
        self.line(F, &format!("Energy  = {} keV", fmt(Num::from(input.energy), "0000000.E+00")?))?;
        self.line(F, &format!("Ion Angle to Surface = {} degrees", fmt(Num::from(input.angle), "00.0")?))?;
        self.line(F, "==================== TARGET =======================")?;
        for (j, layer) in input.layers.iter().enumerate() {
            let head = format!("  Layer #{} - ", vb_str(j as i32 + 1));
            self.line(F, &format!("{head}{}", layer.name))?;
            self.line(F, &format!("{head}Bottom Depth={} A", fmt(setup.bottom[j], "000000.E+00")?))?;
            let density = VbNum::Double(layer.density.as_f64());
            self.line(F, &format!("{head}Density ={} g/cm3", vb_format(density, "0000.0000")?))?;
            for a in 2..=setup.species {
                let percent = (setup.fractions[j][a] * 100.0).round_ties_even() as i32;
                self.line(F, &format!("{head}{} % of {}", vb_str(percent), symbol(setup.z[a])?))?;
            }
            self.line(F, &"\u{cd}".repeat(52))?;
        }
        self.all(
            F,
            &[
                "                                            ",
                "Ion       Depth  X   Lateral Y   Lateral Z  ",
                "Number    (Angstrom) (Angstrom)  (Angstrom) ",
                "-------  ----------- ----------- -----------",
            ],
        )
    }

    fn exyz_header(&mut self, input: &TrimInput, setup: &Setup) -> Result<()> {
        const F: EventFile = EventFile::Exyz;
        self.open(F)?;
        self.line(F, &format!("Calc. Date= {}, Time= {}", self.date.date(), self.date.time()))?;
        let rule = " =====================================================================";
        self.all(
            F,
            &[
                SRIM_LINE,
                rule,
                " =                   Ion Energy vs Position File                     =",
                rule,
                " =   AXIS DEFINITIONS: X=Depth, Y,Z= Lateral plane of target surface.=",
                " =   (If beam enters target at an angle, this tilt is in Y direction)=",
                " =   Shown are: Ion Number, Energy (keV), X, Y, Z Position           =",
                " ==================  CALCULATION   DATA  =============================",
                "  Ion Data: Name, Mass,   Energy , Energy Interval",
            ],
        )?;
        self.line(
            F,
            &format!(
                "           {}     {}  {}keV    {}eV",
                self.symbol,
                fmt(setup.mass[1], "000.00")?,
                vb_format(input.energy, "##########")?,
                vb_format(input.file_exyz, "##########")?
            ),
        )?;
        self.all(
            F,
            &[
                rule,
                "Ion       Energy     Depth (X)     Y           Z       Electronic   Energy Lost to",
                "Number    (keV)    (Angstrom)  (Angstrom)  (Angstrom)  Stop.(eV/A)  Last Recoil(eV)",
                "------- ----------- ---------- ----------- ----------- -----------  ---------------",
            ],
        )
    }

    fn collision_header(&mut self, input: &TrimInput, setup: &Setup) -> Result<()> {
        const F: EventFile = EventFile::Collison;
        self.open(F)?;
        self.top(F)?;
        let dash = "-".repeat(78);
        let title = self.title.clone();
        self.all(F, &[&dash, &title, &dash, &"=".repeat(60)])?;
        let bar = '\u{ba}';
        self.line(F, &format!("{bar}     Ion Name   =     {}{:34}{bar}", self.symbol, ""))?;
        self.line(F, &format!("{bar}     Ion Mass   =    {} amu{:26}{bar}", fmt(setup.mass[1], "000.000")?, ""))?;
        let energy = fmt(Num::from(input.energy), "000000000.0")?;
        self.line(F, &format!("{bar}     Ion Energy ={energy} keV{:26}{bar}", ""))?;
        self.line(F, &"=".repeat(60))?;
        for a in 2..=setup.species {
            let s = symbol(setup.z[a])?;
            for (text, v) in [
                (format!(">     {s}  Displacement Energy of "), setup.ed[a]),
                ("  Latt.Binding Energy of ".into(), setup.lattice[a]),
                ("  SurfaceBind. Energy of ".into(), setup.surface[a]),
            ] {
                self.line(F, &format!("{text}{s} = {} eV", fmt(v, "0000.00000")?))?;
            }
        }
        self.line(F, &"=".repeat(60))?;
        if setup.mode.is_quick() {
            let rule = "=".repeat(74);
            let note = "\u{b3}=> Recoils Calculated with Kinchin-Pease Theory (Only Vacancies Calc) <=\u{b3}";
            self.all(F, &[&rule, note, &rule])?;
        }
        self.all(
            F,
            &[
                " ",
                "==========================  COLLISION HISTORY  =======================================================",
                "  NOTES: Only Ion Collisions which produce Displacements are tabulated.                               ",
                "         Atom Sums and Averages are Incomplete if Recoil Cascades Leave Target.                       ",
                "         Target DISPlacements = VACancies + REPLACement Collisions.                                   ",
                "         Target VACancies = INTERstitials + Sputtered + Transmitted Atoms.                            ",
                "                            Recoil Atoms which end at the surface, are not counted (see manual).      ",
            ],
        )?;
        self.all(F, &COLLISION_HEAD)
    }

    // --------------------------------------------------------- ion by ion

    pub fn range(&mut self, ion: i32, p: &Particle) -> Result<()> {
        if self.is_open(EventFile::Range3D) {
            let line = fmt(ion, "0000000")? + &fmt(p.x, "   0.0000E+00")? + &fmt(p.y, SIGNED)? + &fmt(p.z, SIGNED)?;
            self.line(EventFile::Range3D, &line)?;
        }
        Ok(())
    }

    /// A backscattered (`B`) or transmitted (`T`) ion.
    pub fn exit(&mut self, transmitted: bool, ion: i32, p: &Particle) -> Result<()> {
        let (file, tag) = if transmitted { (EventFile::Transmit, 'T') } else { (EventFile::Backscat, 'B') };
        // TRIMOUT.txt only gets the atoms whose own file is written.
        if self.is_open(file) {
            let [x, y, z] = p.cosines;
            let cosines = [cosine(x, -0.999999), cosine(y, -0.9999999), cosine(z, -0.9999999)];
            let line = atom_line(tag, ion, self.ion_z, p, cosines)?;
            self.line(file, &line)?;
            self.line(EventFile::Trimout, &line)?;
        }
        Ok(())
    }

    pub fn sputtered(&mut self, ion: i32, z: i32, p: &Particle) -> Result<()> {
        // TRIMOUT.txt too depends on the flag of SPUTTER.txt (0x442855).
        if self.is_open(EventFile::Sputter) {
            let p = Particle { x: if p.x.v() < 0.0 { 0.into() } else { p.x }, ..*p };
            let line = atom_line('S', ion, z, &p, p.cosines.map(|c| c.clamp(-0.9999999, 0.9999999)))?;
            self.line(EventFile::Sputter, &line)?;
            self.line(EventFile::Trimout, &line)?;
        }
        Ok(())
    }

    /// One EXYZ.txt line; `recoil` is absent while its Variant is Empty.
    pub fn exyz(&mut self, ion: i32, kev: f64, at: [Num; 3], stopping: f64, recoil: Option<Num>) -> Result<()> {
        if self.is_open(EventFile::Exyz) {
            let mut line = fmt(ion, "0000000")? + &fmt(kev * 1000.0 / 1000.0, " 0.0000E+00")? + &fmt(at[0], "  0.0000E+00")?;
            line += &fmt(at[1], SIGNED)?;
            line += &fmt(at[2], SIGNED)?;
            line += &fmt(stopping, "  0.0000E+00")?;
            if let Some(t) = recoil {
                line += &fmt(t, "  0.0000E+00")?;
            }
            self.line(EventFile::Exyz, &line)?;
        }
        Ok(())
    }

    // -------------------------------------------------------- COLLISON.txt

    fn collision(&self, row: &CollisionRow) -> Result<String> {
        let b = '\u{b3}';
        Ok(format!(
            "{b}{}{b}{}{b}{}{b}{}{b}{}{b}{}{b} {} {b}{}",
            fmt(row.ion, "00000")?,
            fmt(row.kev, "00.00E+00")?,
            fmt(row.at.x, "00000.E+00")?,
            fmt(row.at.y, " 0000.E+00;-0000.E+00")?,
            fmt(row.at.z, " 0000.E+00;-0000.E+00")?,
            fmt(row.stopping, "0000.00")?,
            symbol(row.z)?,
            fmt(row.transfer, "00000.E+00")?
        ))
    }

    /// Displacements, vacancies, replacements, interstitials.
    fn counts([displaced, vacancies, interstitials, replaced]: &Damage) -> Result<String> {
        let mut s = String::new();
        for v in [displaced, vacancies, replaced, interstitials] {
            s += &fmt(*v, "000000")?;
            s.push('\u{b3}');
        }
        Ok(s)
    }

    pub fn collision_quick(&mut self, row: &CollisionRow, vacancies: Num) -> Result<()> {
        let line = self.collision(row)? + "\u{b3}" + &fmt(vacancies, "000000000.000")? + "\u{b3}      \u{b3}      \u{b3}";
        self.line(EventFile::Collison, &line)
    }

    pub fn collision_counts(&mut self, row: &CollisionRow, damage: &Damage) -> Result<()> {
        let line = self.collision(row)? + "\u{b3}" + &Self::counts(damage)?;
        self.line(EventFile::Collison, &line)
    }

    /// `z` and `site` belong to the first stack entry.
    pub fn cascade_start(&mut self, row: &CollisionRow, dat_row: i32, z: i32, site: [Num; 3]) -> Result<()> {
        const F: EventFile = EventFile::Collison;
        let line = self.collision(row)? + "\u{b3} <== Start of New Cascade  \u{b3}";
        self.line(F, &line)?;
        self.line(F, &"=".repeat(81))?;
        let ion = fmt(row.ion, " 00000")?;
        self.line(F, &format!("  Recoil Atom Energy(eV)   X (A)      Y (A)      Z (A)   Vac Repl Ion Numb{ion}="))?;
        let recoil = Self::recoil(1, z, row.transfer, site, true)?;
        let label = if self.dat.is_some() && matches!(self.file_cascade, 6 | 8) {
            // The label counts the rows of TRIM.DAT, the rest of the file the accepted ones.
            format!("<\u{c4}Cascade{}\u{db}", fmt(dat_row, "00000")?)
        } else {
            "<\u{c4}Prime Recoil\u{db}".to_owned()
        };
        self.line(F, &(recoil + &label))
    }

    fn recoil(number: i32, z: i32, e: Num, [x, y, zz]: [Num; 3], vacancy: bool) -> Result<String> {
        Ok(format!(
            "\u{db} {}{}{}{}{}{}{}{}",
            fmt(number, "00000   ")?,
            fmt(z, "00  ")?,
            fmt(e, "00000.E+00 ")?,
            fmt(x, "0000.E+00 ")?,
            fmt(y, " 0000.E+00 ;-0000.E+00 ")?,
            fmt(zz, " 0000.E+00  ;-0000.E+00  ")?,
            fmt(i32::from(vacancy), "0   ")?,
            fmt(i32::from(!vacancy), "00 \u{db}")?
        ))
    }

    /// A recoil that left a vacancy or replaced an atom.
    pub fn cascade_row(&mut self, number: i32, z: i32, e: Num, site: [Num; 3], vacancy: bool) -> Result<()> {
        let line = Self::recoil(number, z, e, site, vacancy)?;
        self.line(EventFile::Collison, &line)
    }

    pub fn cascade_end(&mut self) -> Result<()> {
        self.line(EventFile::Collison, &"=".repeat(66))
    }

    pub fn cascade_summary(&mut self, transfer: Num, damage: &Damage) -> Result<()> {
        let head = "\u{b3}                                Summary of Above Cascade ==> \u{b3}";
        let line = format!("{head}{}\u{b3}{}", fmt(transfer, "00000.E+00")?, Self::counts(damage)?);
        self.line(EventFile::Collison, &line)
    }

    /// Damage of one ion and the averages so far; sputtered and transmitted
    /// atoms as (this ion, average).
    pub fn ion_summary(&mut self, ion: i32, this: &Damage, average: &Damage, sputtered: [Num; 2], transmitted: [Num; 2]) -> Result<()> {
        const F: EventFile = EventFile::Collison;
        if !self.is_open(F) {
            return Ok(());
        }
        let end = "                         \u{ba}";
        self.line(F, COLLISION_HEAD[0])?;
        self.line(
            F,
            &format!(
                "- For Ion {}:               For All Ions to date :                                              \u{ba}",
                fmt(ion, "0000000")?
            ),
        )?;
        self.line(
            F,
            &format!(
                "- Displacements     = {}   Average Displacements/Ion     = {}{end}",
                fmt(this[0], "000000.0")?,
                fmt(average[0], "0000000.000")?
            ),
        )?;
        for (a, v, b, w) in [
            ("- Replacements      = ", this[3], "   Average Replacements/Ion      = ", average[3]),
            ("- Vacancies         = ", this[1], "   Average Vacancies/Ion         = ", average[1]),
            ("- Interstitials     = ", this[2], "   Average Interstitials/Ion     = ", average[2]),
            ("- Sputtered Atoms   = ", sputtered[0], "   Average Sputter Atoms/Ion     = ", sputtered[1]),
            ("- Transmitted Atoms = ", transmitted[0], "   Average Transmitted Atoms/Ion = ", transmitted[1]),
        ] {
            self.line(F, &format!("{a}{}{b}{}00{end}", fmt(v, "000000.0")?, fmt(w, "0000000.0")?))?;
        }
        self.all(F, &COLLISION_HEAD)
    }

    /// Write what has been buffered, so that a killed run leaves every ion of its checkpoint.
    pub fn flush(&mut self) -> Result<()> {
        Ok(self.files.iter_mut().flatten().try_for_each(Write::flush)?)
    }

    pub fn finish(&mut self) -> Result<()> {
        for file in &mut self.files {
            if let Some(mut f) = file.take() {
                f.flush()?;
            }
        }
        Ok(())
    }
}
