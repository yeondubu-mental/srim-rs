//! TRIM.exe electronic stopping (`FUN_004ee710` and helpers).
//!
//! Energies are keV/amu unless noted. Core cross sections are in
//! eV/(1e15 atoms/cm2); the TRIM-internal unit is eV·Å², ten times that.
//! Every `+ - * / ^` is a Variant operation (p64, then an R8 store) in the
//! operand order of the original.

use crate::error::{Result, SrError};
use srim_io::checkpoint::{encode_variants, Variant};
use srim_io::tables::{ScoefTable, SCOEF_COLUMNS};
use srim_io::trimin::TrimInput;
use srim_io::VbNum;
use srim_x87::client::{exponential, log, log10, log_quotient, power as pow, scaled_difference};
use srim_x87::raw::{add, div, mul, sqrt, sub};
use std::path::Path;
use std::sync::OnceLock;

/// Energies in one stopping table.
pub const GRID_POINTS: usize = 1000;
/// Environment variable with the path of an edited SCOEF03.DAT.
pub const SCOEF03_VARIABLE: &str = "SRIM_SCOEF03";

/// SCOEF03 as binary64 cells plus the texts SR output prints.
#[derive(Debug, Clone, PartialEq)]
pub struct Coefficients {
    cells: Vec<[f64; SCOEF_COLUMNS]>,
    labels: Vec<(String, String)>,
}

impl Coefficients {
    pub fn new(table: &ScoefTable) -> Self {
        let cells = table.rows.iter().map(|r| std::array::from_fn(|c| r.coefficients[c].as_f64())).collect();
        let labels = table.rows.iter().map(|r| (r.symbol_padded.clone(), r.name.clone())).collect();
        Coefficients { cells, labels }
    }

    /// The stock table, parsed once.
    pub fn stock() -> &'static Coefficients {
        static STOCK: OnceLock<Coefficients> = OnceLock::new();
        STOCK.get_or_init(|| Coefficients::new(&ScoefTable::stock().expect("embedded SCOEF03.DAT is valid")))
    }

    /// An edited SCOEF03.DAT: the 92 elements of the stock table with any coefficients.
    pub fn read(path: impl AsRef<Path>) -> srim_io::Result<Coefficients> {
        Ok(Coefficients::new(&ScoefTable::parse_edited(&std::fs::read(path)?, &ScoefTable::stock()?)?))
    }

    /// The table at `path`, or else the one that `SRIM_SCOEF03` names; `None` is the stock table.
    pub fn selected(path: Option<&Path>) -> srim_io::Result<Option<Coefficients>> {
        let variable = std::env::var_os(SCOEF03_VARIABLE).filter(|v| !v.is_empty());
        let Some(path) = path.or(variable.as_deref().map(Path::new)) else { return Ok(None) };
        let named = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
        Coefficients::read(path).map(Some).map_err(|e| match &e {
            srim_io::Error::Io(kind, _) => srim_io::Error::Io(*kind, named(&e)),
            _ => srim_io::Error::Format(named(&e)),
        })
    }

    /// Column `column` (1..=93) of element `z` (1..=92).
    #[inline]
    pub fn k(&self, z: usize, column: usize) -> f64 {
        self.cells[z - 1][column - 1]
    }

    /// Atomic mass SR output uses for the mass percentages.
    pub fn mass(&self, z: usize) -> f64 {
        self.k(z, 4)
    }

    pub(crate) fn symbol(&self, z: usize) -> &str {
        &self.labels[z - 1].0
    }

    pub(crate) fn name(&self, z: usize) -> &str {
        &self.labels[z - 1].1
    }

    pub(crate) fn check_z(&self, z: usize) -> Result<()> {
        if (1..=self.cells.len()).contains(&z) {
            Ok(())
        } else {
            Err(SrError::input(format!("atomic number {z} is not in 1..=92")))
        }
    }
}

/// Elements that are gases in nature.
pub fn is_natural_gas(z: usize) -> bool {
    matches!(z, 1 | 2 | 7 | 8 | 9 | 10 | 17 | 18 | 35 | 36 | 53 | 54 | 85 | 86)
}

/// Noble gases have no phase correction.
pub fn is_noble(z: usize) -> bool {
    matches!(z, 2 | 10 | 18 | 36 | 54 | 86)
}

/// Solid/gas scale of a target element before the energy fade.
pub(crate) fn phase_scale(z2: usize, gas: bool) -> f64 {
    let natural = is_natural_gas(z2);
    if is_noble(z2) || natural == gas {
        1.0
    } else if natural {
        0.92
    } else {
        1.0 / 0.92
    }
}

/// `x^0 .. x^12`, shared by the polynomials of one energy.
struct Powers([f64; 13]);

impl Powers {
    fn new(x: f64, n: usize) -> Result<Self> {
        let mut p = [1.0; 13];
        for (j, v) in p.iter_mut().enumerate().take(n).skip(1) {
            *v = pow(x, j as f64)?;
        }
        Ok(Powers(p))
    }

    /// `sum k(z, first + j) * x^j`, accumulated upwards.
    fn poly(&self, k: &Coefficients, z: usize, first: usize, n: usize) -> f64 {
        (0..n).fold(0.0, |acc, j| add(mul(self.0[j], k.k(z, first + j)), acc))
    }
}

/// Bethe-Bloch with shell, Barkas and Bloch terms (`FUN_004f0f20`).
pub fn bethe(k: &Coefficients, z1: usize, z2: usize, e: f64, gas: bool) -> Result<f64> {
    let (zp, zt) = (z1 as f64, z2 as f64);
    let em = div(e, 1000.0);
    let b2 = sub(1.0, div(1.0, pow(add(div(e, 931494.0), 1.0), 2.0)?));
    let l = sub(log(div(mul(b2, 1022000.0), sub(1.0, b2)))?, b2);
    let powers = Powers::new(log(em)?, 11)?;
    let y_shell = powers.poly(k, z2, 70, 11);
    let x_shell = if gas { 0.0 } else { powers.poly(k, z2, 81, 8) };
    let ionization = k.k(z2, if !gas { 67 } else if z1 == 1 { 68 } else { 69 });
    let l0 = add(add(add(l, -x_shell), -y_shell), -log(ionization)?);
    let x = mul(e, 0.001);
    let y = if gas {
        div(1.35, pow(e, 0.4)?)
    } else {
        add(div(45000.0, mul(pow(e, 1.6)?, zt)), div(1.5, pow(e, 0.4)?))
    };
    let l1 = div(mul(y, mul(x, zp)), add(y, x));
    let yb = div(pow(div(zp, 137.036), 2.0)?, b2);
    let inner = add(mul(yb, mul(yb, 0.343)), add(mul(yb, -0.8549), 1.042));
    let l2 = mul(sub(1.20206, mul(inner, yb)), -yb);
    let coefficient = div(mul(zt, zp * zp), mul(1961.16, b2));
    Ok(mul(add(add(l0, l1), l2), coefficient))
}

/// Upper end of the fitted range of H, He and Li, keV/amu.
fn light_limit(z1: usize) -> f64 {
    if z1 == 1 {
        1000.0
    } else {
        2000.0
    }
}

/// `a / b` where edited coefficients can make the divisor zero.
fn quotient(a: f64, b: f64) -> Result<f64> {
    match (a, b) {
        (0.0, 0.0) => Err(SrError::OVERFLOW),
        (_, 0.0) => Err(SrError::DIVISION_BY_ZERO),
        _ => Ok(div(a, b)),
    }
}

/// The fitted curve of H, He and Li at `ec`, which lies between 2 and the limit.
fn light_fit(k: &Coefficients, z1: usize, z2: usize, ec: f64) -> Result<f64> {
    let c = |j: usize| k.k(z2, 10 * z1 + j);
    let low = add(mul(pow(ec, c(4))?, c(3)), mul(pow(ec, c(2))?, c(1)));
    let low = add(mul(pow(ec, 0.5)?, c(9)), low);
    let lg = log(add(mul(ec, c(8)), div(c(7), ec)))?;
    let high = mul(add(div(c(10), pow(ec, 0.2)?), lg), quotient(c(5), pow(ec, c(6))?)?);
    quotient(mul(high, low), add(high, low))
}

/// H, He and Li projectiles (`FUN_004ef7d0`, `004eff80`, `004f0760`) from 2 keV/amu.
fn light(k: &Coefficients, z1: usize, z2: usize, e: f64, gas: bool) -> Result<f64> {
    let limit = light_limit(z1);
    let upper = mul(limit, 1.2);
    if e > upper {
        return bethe(k, z1, z2, e, gas);
    }
    let s = light_fit(k, z1, z2, e.min(limit))?;
    if e <= limit {
        return Ok(s);
    }
    let end = bethe(k, z1, z2, upper, gas)?;
    Ok(add(div(mul(sub(e, limit), sub(end, s)), sub(upper, limit)), s))
}

/// Effective-charge factor above 30 MeV/amu.
fn charge_factor(k: &Coefficients, z1: usize, e: f64) -> Result<f64> {
    let c = |j: usize| k.k(z1, 88 + j);
    let lg = log10(e)?;
    let x = sub(lg, c(2));
    let width = if x >= 0.0 { c(4) } else { c(3) };
    let f = add(div(sub(1.0, c(1)), add(exponential(quotient(-x, width)?)?, 1.0)), c(1));
    Ok(add(mul(exponential(-sub(add(c(2), 1.3), lg).abs())?, c(5)), f))
}

/// Projectiles above Li (`FUN_004f1da0`) between 2 and 30000 keV/amu.
fn heavy(k: &Coefficients, z1: usize, z2: usize, ec: f64, gas: bool, powers: &Powers) -> Result<f64> {
    let zp = z1 as f64;
    let f1 = powers.poly(k, z1, 41, 13);
    let s = div(mul(mul(mul(f1, light(k, 2, z2, ec, gas)?), zp), zp), 4.0);
    Ok(mul(powers.poly(k, z2, 54, 13), s))
}

/// Factors of one projectile energy that do not depend on the target element.
struct Energy {
    e: f64,
    /// `(E / 2) ^ 0.5` where the velocity-proportional law applies.
    low: Option<f64>,
    /// Powers of `ln E` for the heavy-ion polynomials.
    powers: Option<Powers>,
}

impl Energy {
    fn new(z1: usize, e: f64) -> Result<Self> {
        // The light ions also take this branch at exactly 2 keV/amu.
        let low = if e < 2.0 || (e == 2.0 && z1 <= 3) { Some(pow(div(e, 2.0), 0.5)?) } else { None };
        let fitted = z1 > 3 && low.is_none() && e <= 30000.0;
        Ok(Energy { e, low, powers: if fitted { Some(Powers::new(log(e)?, 13)?) } else { None } })
    }
}

/// Stopping of one projectile-target pair, keeping the values at its fixed energies.
struct PairStopping<'a> {
    k: &'a Coefficients,
    z1: usize,
    z2: usize,
    gas: bool,
    at_2: Option<f64>,
    /// Numerator and denominator constants of the scaling above 30 MeV/amu.
    at_30000: Option<(f64, f64)>,
}

impl<'a> PairStopping<'a> {
    fn new(k: &'a Coefficients, z1: usize, z2: usize, gas: bool) -> Self {
        PairStopping { k, z1, z2, gas, at_2: None, at_30000: None }
    }

    fn at(&mut self, energy: &Energy) -> Result<f64> {
        let (k, z1, z2, gas, e) = (self.k, self.z1, self.z2, self.gas, energy.e);
        if e > 1e7 {
            return Ok(0.0);
        }
        if let Some(root) = energy.low {
            let s = match self.at_2 {
                Some(s) => s,
                None if z1 <= 3 => light_fit(k, z1, z2, 2.0)?,
                None => heavy(k, z1, z2, 2.0, gas, &Powers::new(log(2.0)?, 13)?)?,
            };
            self.at_2 = Some(s);
            return Ok(mul(root, s));
        }
        if z1 <= 3 {
            return light(k, z1, z2, e, gas);
        }
        if let Some(powers) = &energy.powers {
            return heavy(k, z1, z2, e, gas, powers);
        }
        let (s, denominator) = match self.at_30000 {
            Some(v) => v,
            None => {
                let end = 30000.0;
                let s = heavy(k, z1, z2, end, gas, &Powers::new(log(end)?, 13)?)?;
                (s, mul(bethe(k, 2, z2, end, gas)?, charge_factor(k, z1, end)?))
            }
        };
        self.at_30000 = Some((s, denominator));
        quotient(mul(mul(bethe(k, 2, z2, e, gas)?, charge_factor(k, z1, e)?), s), denominator)
    }
}

/// Stopping without phase and compound corrections; 0 above 1e7 keV/amu.
pub fn stop_core(k: &Coefficients, z1: usize, z2: usize, e: f64, gas: bool) -> Result<f64> {
    k.check_z(z1)?;
    k.check_z(z2)?;
    PairStopping::new(k, z1, z2, gas).at(&Energy::new(z1, e)?)
}

/// Phase and compound correction with its high-energy fade.
///
/// TRIM limits the exponent to 700 and the denominator to 1e6; SRModule does not.
pub fn phase_factor(z1: usize, z2: usize, e: f64, gas: bool, correction: f64) -> Result<f64> {
    fade(phase_scale(z2, gas), fade_denominator(z1, e)?, correction)
}

fn fade_denominator(z1: usize, e: f64) -> Result<f64> {
    let offset = if z1 == 1 { 7.0 } else { 4.0 };
    let argument = scaled_difference(sqrt(div(e, 25.0)), offset, 1.48)?.min(700.0);
    Ok(add(exponential(argument)?, 1.0).min(1e6))
}

fn fade(scale: f64, denominator: f64, correction: f64) -> Result<f64> {
    let g = mul(scale, if correction > 0.0 { correction } else { 1.0 });
    Ok(add(div(sub(g, 1.0), denominator), 1.0))
}

/// Electronic stopping cross section in eV·Å² at `e` keV/amu.
pub fn stopping_per_amu(k: &Coefficients, z1: usize, z2: usize, e: f64, gas: bool, correction: f64) -> Result<f64> {
    Ok(mul(mul(stop_core(k, z1, z2, e, gas)?, phase_factor(z1, z2, e, gas, correction)?), 10.0))
}

/// Electronic stopping cross section in eV·Å² at `energy` total keV.
pub fn stopping(
    k: &Coefficients,
    z1: usize,
    mass: f64,
    z2: usize,
    energy: f64,
    gas: bool,
    correction: f64,
) -> Result<f64> {
    stopping_per_amu(k, z1, z2, div(energy, mass), gas, correction)
}

/// The logarithmic grid in keV/amu from 1 eV total energy to `emax` keV.
pub fn energy_grid(mass: f64, emax: f64, points: usize) -> Result<Vec<f64>> {
    let ratio = exponential(log_quotient(add(1.0, mul(1000.0, emax)), 999.0)?)?;
    let mut e = div(0.001, mass);
    Ok((0..points)
        .map(|_| {
            let current = e;
            e = mul(ratio, e);
            current
        })
        .collect())
}

/// A projectile species: the ion or a recoiling target element.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Projectile {
    pub z: usize,
    /// amu; TRIM holds the ion mass as a Single.
    pub mass: f64,
}

/// A target element as the stopping tables see it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TargetElement {
    pub z: usize,
    /// TRIM keeps this flag per element, not per layer: it is set when any gas
    /// layer contains the element.
    pub gas: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LayerSpec {
    /// Atom fraction of every target element.
    pub fractions: Vec<f32>,
    /// atoms/Å³
    pub number_density: f64,
    /// Compound (Bragg) correction; values up to 0 mean 1.
    pub correction: f64,
}

/// Everything `STOPPING.sav` depends on.
#[derive(Debug, Clone, PartialEq)]
pub struct StoppingSetup {
    pub projectiles: Vec<Projectile>,
    pub elements: Vec<TargetElement>,
    pub layers: Vec<LayerSpec>,
    /// Ion energy, keV
    pub emax: f64,
}

impl StoppingSetup {
    /// The preparation of `TRIMSTART`: Single fractions, mean masses and densities.
    pub fn from_trim_input(input: &TrimInput) -> Result<Self> {
        let z = |v: i32| usize::try_from(v).map_err(|_| SrError::input("negative atomic number"));
        let ion = Projectile { z: z(input.ion_z)?, mass: single(input.ion_mass.as_f64())? };
        let mut projectiles = vec![ion];
        // Kinchin-Pease calculations (1, and 4 or 6 after TRIM's renumbering) table the ion only.
        let mode = match input.cascade {
            6 => 7,
            7 => 8,
            8 => 6,
            m if m < 1 => 2,
            m => m,
        };
        if !matches!(mode, 1 | 4 | 6) {
            for e in &input.elements {
                projectiles.push(Projectile { z: z(e.z)?, mass: e.mass.as_f64() });
            }
        }
        let elements = input
            .elements
            .iter()
            .enumerate()
            .map(|(j, e)| {
                let gas = input.layers.iter().any(|l| l.phase == 1 && l.stoich[j].as_f64() > 0.0);
                Ok(TargetElement { z: z(e.z)?, gas })
            })
            .collect::<Result<_>>()?;
        let masses: Vec<VbNum> = input.elements.iter().map(|e| e.mass).collect();
        let layers = input
            .layers
            .iter()
            .map(|l| {
                let stoich = l.stoich.iter().map(|s| single(s.as_f64())).collect::<Result<Vec<_>>>()?;
                let fractions = layer_fractions(&stoich)?;
                let (mean_mass, _) = mean_mass(&fractions, &masses)?;
                let density = single(l.density.as_f64())?;
                let number_density = div(mul(density, 0.6022), mean_mass);
                Ok(LayerSpec { fractions, number_density, correction: l.bragg.as_f64() })
            })
            .collect::<Result<_>>()?;
        Ok(StoppingSetup { projectiles, elements, layers, emax: input.energy.as_f64() })
    }
}

/// VB Single store.
pub(crate) fn single(v: f64) -> Result<f64> {
    let s = v as f32;
    if s.is_finite() {
        Ok(f64::from(s))
    } else {
        Err(SrError::OVERFLOW)
    }
}

/// Atom fractions of a layer: Single sum and Single quotients.
pub fn layer_fractions(stoich: &[f64]) -> Result<Vec<f32>> {
    let total = stoich.iter().try_fold(0.0, |t, &v| single(t + v))?;
    if total <= 0.0 {
        return Err(SrError::input("a target layer has no atoms"));
    }
    stoich.iter().map(|&v| Ok(single(v / total)? as f32)).collect()
}

/// Mean atomic mass of a layer, and whether TRIM holds it as a Single.
///
/// A Single fraction times an Integer mass stays a Single; one Long or Double
/// mass promotes the rest of the sum to Double.
pub fn mean_mass(fractions: &[f32], masses: &[VbNum]) -> Result<(f64, bool)> {
    let (mut sum, mut is_single) = (0.0, true);
    for (&c, m) in fractions.iter().zip(masses) {
        let (c, m, product_single) = (f64::from(c), m.as_f64(), matches!(m.vartype(), 2 | 4));
        let product = if product_single { single(c * m)? } else { mul(c, m) };
        is_single &= product_single;
        sum = if is_single { single(sum + product)? } else { add(sum, product) };
    }
    Ok((sum, is_single))
}

/// Electronic stopping in eV/Å for every tabled projectile and layer.
#[derive(Debug, Clone, PartialEq)]
pub struct StoppingTables {
    projectiles: usize,
    layers: usize,
    values: Vec<f64>,
    grid_end: f64,
}

impl StoppingTables {
    pub fn build(k: &Coefficients, setup: &StoppingSetup) -> Result<Self> {
        let layers = setup.layers.len();
        for z in setup.projectiles.iter().map(|p| p.z).chain(setup.elements.iter().map(|e| e.z)) {
            k.check_z(z)?;
        }
        if setup.layers.iter().any(|l| l.fractions.len() != setup.elements.len()) {
            return Err(SrError::input("every layer needs one fraction per target element"));
        }
        let mut values = vec![0.0; setup.projectiles.len() * layers * GRID_POINTS];
        let mut grid_end = 0.0;
        for (p, table) in setup.projectiles.iter().zip(values.chunks_mut((layers * GRID_POINTS).max(1))) {
            let grid = energy_grid(p.mass, setup.emax, GRID_POINTS)?;
            grid_end = grid[GRID_POINTS - 1];
            let energies = grid.iter().map(|&e| Energy::new(p.z, e)).collect::<Result<Vec<_>>>()?;
            let fades = grid.iter().map(|&e| fade_denominator(p.z, e)).collect::<Result<Vec<_>>>()?;
            for (j, element) in setup.elements.iter().enumerate() {
                if setup.layers.iter().all(|l| l.fractions[j] == 0.0) {
                    continue;
                }
                let scale = phase_scale(element.z, element.gas);
                let mut pair = PairStopping::new(k, p.z, element.z, element.gas);
                for (i, (energy, &denominator)) in energies.iter().zip(&fades).enumerate() {
                    // The core does not depend on the layer.
                    let core = pair.at(energy)?;
                    for (n, layer) in setup.layers.iter().enumerate() {
                        let fraction = f64::from(layer.fractions[j]);
                        if fraction != 0.0 {
                            let s = mul(mul(core, fade(scale, denominator, layer.correction)?), 10.0);
                            let cell = &mut table[n * GRID_POINTS + i];
                            *cell = add(*cell, mul(mul(s, fraction), layer.number_density));
                        }
                    }
                }
            }
        }
        if values.iter().any(|v| !v.is_finite()) {
            return Err(SrError::OVERFLOW);
        }
        Ok(StoppingTables { projectiles: setup.projectiles.len(), layers, values, grid_end })
    }

    /// The tables of a TRIM.IN calculation with the stock coefficients.
    pub fn from_trim_input(input: &TrimInput) -> Result<Self> {
        Self::from_trim_input_with(Coefficients::stock(), input)
    }

    /// The tables of a TRIM.IN calculation.
    pub fn from_trim_input_with(k: &Coefficients, input: &TrimInput) -> Result<Self> {
        Self::build(k, &StoppingSetup::from_trim_input(input)?)
    }

    /// Projectiles with tables: the ion, then the target elements in full-cascade modes.
    pub fn projectiles(&self) -> usize {
        self.projectiles
    }

    pub fn layers(&self) -> usize {
        self.layers
    }

    /// The 1000 values of one projectile in one layer, both counted from 0.
    #[inline]
    pub fn table(&self, projectile: usize, layer: usize) -> &[f64] {
        assert!(layer < self.layers, "layer {layer} of {}", self.layers);
        let start = (projectile * self.layers + layer) * GRID_POINTS;
        &self.values[start..start + GRID_POINTS]
    }

    /// Last grid energy (keV/amu) of the last projectile, which TRIM leaves in a global.
    pub fn grid_end(&self) -> f64 {
        self.grid_end
    }

    /// Cells for [`srim_io::checkpoint::RestoreArrays::stopping`].
    pub fn to_variants(&self) -> Vec<Variant> {
        self.values.iter().map(|&v| Variant::R8(v)).collect()
    }

    /// The bytes of `STOPPING.sav`.
    pub fn to_sav(&self) -> Vec<u8> {
        encode_variants(&self.to_variants())
    }
}
