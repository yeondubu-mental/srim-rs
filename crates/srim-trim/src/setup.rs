//! Constants of a run (`TRIMSTART`, 0x44efc0 and 0x44f8c0).

use crate::dat::{self, Field, Selection};
use crate::error::{Result, TrimError, DIVISION_BY_ZERO, SUBSCRIPT};
use crate::num::Num;
use srim_io::trimin::TrimInput;
use srim_io::VbNum;
use srim_sr::stopping::{layer_fractions, mean_mass, Coefficients, StoppingTables, GRID_POINTS};
use srim_x87::client::{cos, energy_axis, power, power_chain, sin};
use srim_x87::raw::{add, div, mul, sqrt};
use srim_x87::F80;

/// TRIM's value of pi.
pub const PI: f64 = 3.1415926;
/// Energy (eV) below which particles stop. The original's minimum over the
/// binding energies always ends at this floor.
pub const STOP_ENERGY: f64 = 1.0;
/// `Data/TRIM.cfg`: maximum number of secondary recoils.
pub const DEFAULT_RECOIL_LIMIT: f64 = 200000.0;

/// Calculation type inside TRIM: file types 6, 7 and 8 become 7, 8 and 6.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Quick = 1,
    Full = 2,
    Monolayer = 3,
    /// Ions from TRIM.DAT with Kinchin-Pease damage.
    DatQuick = 4,
    /// Ions from TRIM.DAT with full cascades.
    DatFull = 5,
    /// Recoils from TRIM.DAT with Kinchin-Pease damage.
    PkaQuick = 6,
    /// Recoils from TRIM.DAT with full cascades.
    PkaFull = 7,
    /// Ions from TRIM.DAT with monolayer steps.
    DatMonolayer = 8,
}

impl Mode {
    pub fn from_input(cascade: i32) -> Result<Mode> {
        Ok(match cascade {
            1 => Mode::Quick,
            2 => Mode::Full,
            3 => Mode::Monolayer,
            4 => Mode::DatQuick,
            5 => Mode::DatFull,
            6 => Mode::PkaFull,
            7 => Mode::DatMonolayer,
            8 => Mode::PkaQuick,
            _ => return Err(TrimError::input("TRIM.IN calculation type must be 1..=8")),
        })
    }

    pub fn number(self) -> i32 {
        self as i32
    }

    pub fn is_dat(self) -> bool {
        self.number() >= 4
    }

    pub fn is_pka(self) -> bool {
        matches!(self, Mode::PkaQuick | Mode::PkaFull)
    }

    /// Kinchin-Pease damage.
    pub fn is_quick(self) -> bool {
        matches!(self, Mode::Quick | Mode::DatQuick | Mode::PkaQuick)
    }

    pub fn is_monolayer(self) -> bool {
        matches!(self, Mode::Monolayer | Mode::DatMonolayer)
    }

    /// TRIM's damage flag: 1 Kinchin-Pease, 2 sputtering, 0 full cascades.
    pub fn damage_flag(self) -> i32 {
        if self.is_quick() { 1 } else if self == Mode::Monolayer { 2 } else { 0 }
    }
}

/// Averages of one layer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layer {
    /// atoms/Å³
    pub density: f64,
    /// Mean atomic distance, the cascade step.
    pub spacing: f64,
    pub p_max: f64,
    /// Ion screening length, reduced energy per eV and flight-path factor.
    pub screening: f64,
    pub epsilon: f64,
    pub gamma: f64,
    /// Straggling: energy slope and limit.
    pub slope: f64,
    pub limit: f64,
    /// Lindhard damage constants of the Kinchin-Pease estimate.
    pub kp_epsilon: f64,
    pub kp_k: f64,
}

/// Collision constants of a projectile and a target element.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Pair {
    pub mu: f64,
    pub gamma: f64,
    pub screening: f64,
    pub epsilon: f64,
}

/// Species are numbered as in TRIM: 1 is the ion, 2.. the target elements.
/// Layers count from 0 and depths are in Angstrom.
#[derive(Debug, Clone)]
pub struct Setup {
    pub mode: Mode,
    pub species: usize,
    pub z: Vec<i32>,
    pub mass: Vec<f64>,
    /// Displacement, lattice and surface energies with their input types.
    pub ed: Vec<Num>,
    pub lattice: Vec<Num>,
    pub surface: Vec<Num>,
    /// Layer bottoms, and as a Single recoil depth is compared with them.
    pub bottom: Vec<f64>,
    pub single_bottom: Vec<f64>,
    pub total: f64,
    pub xmin: Num,
    pub xmax: Num,
    pub bin_width: Num,
    /// eV
    pub e0: f64,
    /// Radians.
    pub angle: f64,
    /// Atom fractions of every layer by species; 0 and 1 are unused.
    pub fractions: Vec<Vec<f64>>,
    pub layers: Vec<Layer>,
    pub pairs: Vec<Vec<Pair>>,
    /// Logarithmic energy axis.
    pub step: f64,
    pub ratio: f64,
    /// Lower and upper energy of every bin, from bin 1.
    pub edges: Vec<(f64, f64)>,
    pub stopping: StoppingTables,
    /// Rows of TRIM.DAT.
    pub dat: Option<Selection>,
    /// Row number TRIM reports as its position in the file.
    pub dat_rows: i32,
    pub recoil_limit: f64,
}

/// Source of TRIM.DAT and the rows a resumed run has consumed.
#[derive(Debug, Clone, Copy)]
pub struct DatSource<'a> {
    pub bytes: &'a [u8],
    pub skip: i32,
}

fn single(v: f64) -> f64 {
    f64::from(v as f32)
}

/// `.5292 * .8853 / (z1 ^ .23 + z2 ^ .23)` with the sum and quotient in the register.
fn screening_length(z1: i32, z2: i32) -> Result<f64> {
    let p = |z: i32| -> Result<F80> { Ok(F80::from_f64(power(z.into(), 0.23)?)) };
    Ok((F80::from_f64(0.5292 * 0.8853) / (p(z1)? + p(z2)?)).to_f64())
}

/// Displacement energies fall back to the first element, the others to TRIM's defaults.
fn energies(raw: &[VbNum], default: i64, displacement: bool) -> Vec<Num> {
    let mut out = vec![Num::Int(0); 2];
    for (k, v) in raw.iter().enumerate() {
        // The first element keeps lattice and surface energies that are not positive.
        let keep = v.as_f64() > 0.0 || (k == 0 && !displacement);
        let fallback = if displacement && k > 0 { out[2] } else { Num::Int(default) };
        out.push(if keep { (*v).into() } else { fallback });
    }
    out
}

/// Bin width, a Single when the plot limits are Integers.
fn plot_width(input: &TrimInput, total: Num) -> (Num, Num, Num) {
    let short = |v: i64| i16::try_from(v).is_ok();
    let integer = |v: VbNum| if let VbNum::Int(v) = v { Some(i64::from(v)).filter(|v| short(*v)) } else { None };
    let xmin = Num::from(input.xmin);
    let given = input.xmax.as_f64() != 0.0;
    let xmax = if given { input.xmax.into() } else { total };
    let end = if given {
        integer(input.xmax)
    } else {
        input.layers.iter().map(|l| integer(l.width)).sum::<Option<i64>>().filter(|v| short(*v))
    };
    let span = end.zip(integer(input.xmin)).map(|(b, a)| b - a).filter(|v| short(*v));
    let width = match span {
        Some(span) => Num::F32((span as f64 / 100.0) as f32),
        None => Num::R8(div((xmax - xmin).v(), 100.0)),
    };
    (xmin, xmax, width)
}

impl Setup {
    pub fn new(input: &TrimInput, dat_source: Option<DatSource>, recoil_limit: f64, k: &Coefficients) -> Result<Setup> {
        let mode = Mode::from_input(input.cascade)?;
        let species = input.elements.len() + 1;
        let n = input.elements.len();
        if n == 0 || input.layers.is_empty() || [input.ed.len(), input.lattice.len(), input.surface.len()] != [n; 3] {
            return Err(TrimError::input("TRIM.IN needs target elements, layers and their energies"));
        }
        let mut z = vec![0, input.ion_z];
        z.extend(input.elements.iter().map(|e| e.z));
        // TRIM holds the ion mass as a Single.
        let ion_mass = f64::from(input.ion_mass.to_single()?);
        let mut mass = vec![0.0, ion_mass];
        mass.extend(input.elements.iter().map(|e| e.mass.as_f64()));

        let mut bottom = Vec::with_capacity(input.layers.len());
        let mut total = Num::Int(0);
        for layer in &input.layers {
            total = layer.bottom.map_or_else(|| total + layer.width.into(), Num::from);
            if total.v() > f64::from(i32::MAX) {
                total = Num::R8(total.v());
            }
            bottom.push(total);
        }
        let (xmin, xmax, bin_width) = plot_width(input, total);
        // Xmin = Xmax: TRIM divides by the bin width before it opens a file.
        if bin_width.v() == 0.0 {
            return Err(DIVISION_BY_ZERO);
        }
        // Whole-number widths add up to a Long, which a Single meets as a Double.
        let single_bottom = bottom.iter().map(|b| if let Num::Int(v) = b { *v as f64 } else { single(b.v()) }).collect();
        let (bottom, total): (Vec<f64>, f64) = (bottom.into_iter().map(Num::v).collect(), total.v());
        let e0 = mul(input.energy.as_f64(), 1000.0);
        let angle = input.angle.as_f64();
        let angle = div(mul(PI, if (0.0..90.0).contains(&angle) { angle } else { 0.0 }), 180.0);

        let masses: Vec<VbNum> = input.elements.iter().map(|e| e.mass).collect();
        let (z1, m1) = (input.ion_z, ion_mass);
        let third = |n: f64| div(n, 3.0);
        let mut fractions = Vec::new();
        let mut layers = Vec::new();
        for layer in &input.layers {
            let stoich = layer.stoich.iter().map(|s| Ok(s.to_single()?.into())).collect::<Result<Vec<f64>>>()?;
            let c = layer_fractions(&stoich)?;
            let (m2, m2_single) = mean_mass(&c, &masses)?;
            // CInt of a Single sum after every element.
            let z2 = c.iter().zip(&input.elements).fold(0i32, |sum, (c, e)| {
                let product = single(f64::from(*c) * f64::from(e.z));
                single(product + f64::from(sum)).round_ties_even() as i32
            });
            let mut row = vec![0.0, 0.0];
            row.extend(c.iter().map(|c| f64::from(*c)));
            fractions.push(row);

            let density = div(mul(layer.density.to_single()?.into(), 0.6022), m2);
            let spacing = power(density, single(-1.0 / 3.0))?;
            let z2f = f64::from(z2);
            let mu = if m2_single { single(m1 / m2) } else { div(m1, m2) };
            let screening = screening_length(z1, z2)?;
            let mass_sum = if m2_single { single(m1 + m2) } else { add(m1, m2) };
            let epsilon = div(mul(m2, screening), mul(mass_sum, mul(f64::from(z1 * z2), 14.4)));
            let (plus, four) = if m2_single { (single(1.0 + mu), single(4.0 * mu)) } else { (add(mu, 1.0), mul(mu, 4.0)) };
            layers.push(Layer {
                density,
                spacing,
                p_max: div(spacing, sqrt(PI)),
                screening,
                epsilon,
                gamma: div(mul(power(plus, 2.0)?, mul(epsilon, 5.0)), four),
                slope: power(
                    mul(div(mul(3.2 * 12.0, density), single(1000.0 * m1)), power(f64::from(z1 + z2), third(8.0))?),
                    0.5,
                )?,
                limit: mul(f64::from(z1 * 177), sqrt(mul(density, z2f))),
                kp_epsilon: power_chain(z2f, third(-7.0), 0.01, 1.0)?,
                kp_k: power_chain(z2f, third(2.0), 0.1334, sqrt(m2))?,
            });
        }

        // An Integer or Single mass pair divides to a Single.
        let short_mass = |a: usize| a == 1 || matches!(masses[a - 2].vartype(), 2 | 4);
        let mut pairs = vec![vec![Pair::default(); species + 1]; species + 1];
        for a in 1..=species {
            for b in 2..=species {
                let is_single = short_mass(a) && short_mass(b);
                let mu = if is_single { single(mass[a] / mass[b]) } else { div(mass[a], mass[b]) };
                let plus = if is_single { single(1.0 + mu) } else { add(mu, 1.0) };
                let screening = screening_length(z[a], z[b])?;
                pairs[a][b] = Pair {
                    mu,
                    gamma: div(mul(mu, 4.0), power(plus, 2.0)?),
                    screening,
                    epsilon: div(screening, mul(mul(f64::from(z[a] * z[b]), 14.41), plus)),
                };
            }
        }

        let axis = energy_axis(input.energy.as_f64(), 1.0)?;
        let xl = (0..=GRID_POINTS).map(|l| Ok(power(axis.es, l as f64)?)).collect::<Result<Vec<_>>>()?;
        let edges = xl.iter().map(|v| (*v, mul(axis.es, *v))).collect();

        let mut setup = Setup {
            mode,
            species,
            mass,
            ed: energies(&input.ed, 20, true),
            lattice: energies(&input.lattice, 2, false),
            surface: energies(&input.surface, 4, false),
            bottom,
            single_bottom,
            total,
            xmin,
            xmax,
            bin_width,
            e0,
            angle,
            fractions,
            layers,
            pairs,
            step: axis.step,
            ratio: axis.es,
            edges,
            stopping: StoppingTables::from_trim_input_with(k, input)?,
            dat: None,
            dat_rows: 0,
            recoil_limit,
            z,
        };
        if mode.is_dat() {
            let source = dat_source.ok_or_else(|| TrimError::input("calculation types 4 to 8 need a TRIM.DAT file"))?;
            let lines = dat::lines(source.bytes)?;
            let (rows, error) = dat::rows(&lines, source.skip as usize, !mode.is_pka());
            setup.dat_rows = source.skip + rows.len() as i32;
            setup.dat = Some(if mode.is_pka() {
                dat::select_recoils(rows, error, source.skip, total, e0, &setup.z[1..])
            } else {
                dat::select_ions(rows, error, source.skip, total, e0)
            });
        }
        Ok(setup)
    }

    /// The empty file of a fresh run: `EOF` returns before the first `Input #`,
    /// so TRIM runs one ion from unset Variants, or fails for recoils.
    pub fn first_eof(&mut self) -> bool {
        let (rows, end) = (self.dat_rows, self.stopping.grid_end());
        let (pka, z1) = (self.mode.is_pka(), self.z[1]);
        let Some(dat) = self.dat.as_mut().filter(|d| rows == 0 && d.error.is_none()) else { return false };
        if pka {
            dat.error = Some(SUBSCRIPT);
        } else {
            let mut row = [Field::Num(Num::Int(0)); 8];
            row[0] = Field::Num(Num::Int(z1.into()));
            row[1] = Field::Num(Num::R8(end));
            dat.rows.push(row);
            dat.sources.push(0);
        }
        true
    }

    /// Layer containing depth `x`; the last one from its bottom downwards.
    #[inline(always)]
    pub fn layer_of(&self, x: f64) -> usize {
        let last = self.bottom.len() - 1;
        (0..last).find(|i| x < self.bottom[*i]).unwrap_or(last)
    }

    /// Layer of a recoil, whose depth is a Single; `None` below the target.
    #[inline(always)]
    pub fn recoil_layer(&self, x: f32) -> Option<usize> {
        let (x, last) = (f64::from(x), self.single_bottom.len() - 1);
        if x > self.single_bottom[last] {
            return None;
        }
        Some((0..last).find(|i| x < self.single_bottom[*i]).unwrap_or(last))
    }

    /// Entry direction (cos x, cos y, cos z, sin x).
    pub fn beam(&self) -> Result<[f64; 4]> {
        let (c, s) = (cos(self.angle)?, sin(self.angle)?);
        Ok([c, s, 0.0, s])
    }
}
