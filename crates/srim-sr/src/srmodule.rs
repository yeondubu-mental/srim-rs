//! The `SRModule.exe` calculation: stopping, range moments, table and list modes.
//!
//! Values that the original keeps in registers stay [`F80`] here until the
//! operation that stores them; `raw` operations store after every step.

use crate::error::{Result, SrError};
use crate::stopping::{mean_mass, phase_scale, single, stop_core, Coefficients};
use srim_io::tables::{SnucRecord, SnucTable};
use srim_io::trimin::SrInput;
use srim_io::vbfmt::vb_format;
use srim_io::VbNum;
use srim_x87::client::{exponential, log, power, scaled_difference};
use srim_x87::raw::{add, div, mul, sqrt, sub};
use srim_x87::{finite, F80};
use std::sync::OnceLock;

/// First energy of the range integration, eV.
pub const ENTRY_ENERGY: f64 = 1.1;

/// Range-grid boundaries within one decade.
pub const GRID_MANTISSAS: [f64; 26] = [
    1.0, 1.1, 1.2, 1.3, 1.4, 1.5, 1.6, 1.7, 1.8, 2.0, 2.25, 2.5, 2.75, 3.0, 3.25, 3.5, 3.75, 4.0, 4.5, 5.0, 5.5, 6.0,
    6.5, 7.0, 8.0, 9.0,
];

/// Integration steps between two boundaries.
pub const STEPS_PER_INTERVAL: usize = 50;

const TWO: F80 = F80::from_parts(0x4000, 1 << 63);
const FOUR: F80 = F80::from_parts(0x4001, 1 << 63);
const HALF: F80 = F80::from_parts(0x3ffe, 1 << 63);

#[inline(always)]
fn x(v: f64) -> F80 {
    F80::from_f64(v)
}

/// R8 store; a non-finite value is VB's Overflow or an undefined operation.
#[inline(always)]
fn r8(v: F80) -> Result<f64> {
    Ok(finite(v.to_f64())?)
}

fn store(v: f64) -> Result<f64> {
    Ok(finite(v)?)
}

/// `sum value * weight`, each product and sum stored.
fn weighted_sum(values: impl IntoIterator<Item = f64>, weights: &[f64]) -> f64 {
    values.into_iter().zip(weights).fold(0.0, |total, (v, &w)| add(total, mul(v, w)))
}

// ------------------------------------------------------------------ stopping

/// keV/amu and `Sqr(E / M / 25)`. Two Integer operands divide to Singles.
fn energy_and_root(energy: VbNum, mass: VbNum) -> Result<(f64, f64)> {
    let (e, m) = (energy.as_f64(), mass.as_f64());
    let (per_mass, scaled) = if energy.vartype() == 2 && mass.vartype() == 2 {
        let v = single(e / m)?;
        (v, single(v / 25.0)?)
    } else {
        let v = store(div(e, m))?;
        (v, div(v, 25.0))
    };
    Ok((per_mass, sqrt(scaled)))
}

/// SRModule electronic stopping cross section in eV·Å² at total `energy` keV.
///
/// Unlike TRIM's, the fade has no upper limits, so `Exp` can overflow (error 6).
pub fn electronic_stopping(
    k: &Coefficients,
    z1: usize,
    mass: VbNum,
    z2: usize,
    energy: VbNum,
    gas: bool,
    correction: f64,
) -> Result<f64> {
    let (per_mass, root) = energy_and_root(energy, mass)?;
    let g = mul(if correction > 0.0 { correction } else { 1.0 }, phase_scale(z2, gas));
    let argument = scaled_difference(root, if z1 == 1 { 7.0 } else { 4.0 }, 1.48)?;
    let denominator = add(exponential(argument)?, 1.0);
    let phase = r8((x(g) - F80::ONE) / x(denominator) + F80::ONE)?;
    store(mul(mul(stop_core(k, z1, z2, per_mass, gas)?, phase), 10.0))
}

/// [`electronic_stopping`] of one target element at every energy. The original then
/// calculates `1 / 0` if one of the values is negative (0x405da5, 0x410568).
fn element_stopping(k: &Coefficients, table: &SrTable, mass: VbNum, z2: usize, energies: &[VbNum]) -> Result<Vec<f64>> {
    let (z1, gas, correction) = (table.ion_z(), table.is_gas(), table.input.correction.as_f64());
    let stopping = |&energy| electronic_stopping(k, z1, mass, z2, energy, gas, correction);
    let values = energies.iter().map(stopping).collect::<Result<Vec<_>>>()?;
    if values.iter().any(|s| *s < 0.0) {
        return Err(SrError::DIVISION_BY_ZERO);
    }
    Ok(values)
}

/// Dimensionless nuclear stopping with the SNUC03 fit of one pair.
pub fn reduced_nuclear_stopping(epsilon: f64, record: &SnucRecord) -> Result<f64> {
    let [a, b, c, d] = record.fields;
    if epsilon > 30.0 {
        return Ok(div(log(epsilon)?, mul(epsilon, 2.0)));
    }
    let numerator = mul(log(add(mul(epsilon, a), 1.0))?, 0.5);
    let denominator = add(mul(power(epsilon, c)?, b), epsilon);
    let denominator = add(mul(power(epsilon, 0.5)?, d), denominator);
    store(div(numerator, denominator))
}

/// List-mode nuclear stopping cross section in eV·Å².
pub fn pair_nuclear_stopping(energy: f64, z1: usize, m1: f64, z2: usize, m2: f64, record: &SnucRecord) -> Result<f64> {
    let screening = mul(add(power(z1 as f64, 0.23)?, power(z2 as f64, 0.23)?), add(m1, m2));
    let zz = (z1 * z2) as f64;
    let epsilon = store(mul(div(mul(m2, 32.53), mul(screening, zz)), energy))?;
    if epsilon <= 0.0 {
        return Err(SrError::domain("the reduced energy underflows"));
    }
    let scaled = mul(mul(8.462, mul(m1, zz)), reduced_nuclear_stopping(epsilon, record)?);
    store(mul(div(scaled, screening), 10.0))
}

// ------------------------------------------------------------- pair kernels

/// One ion-target pair of the range integration.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransportPair {
    /// Screening length, Å.
    pub a: f64,
    /// Target mass over ion mass.
    pub q: f64,
    /// Maximum energy-transfer fraction.
    pub gamma: f64,
    /// Reduced energy per eV.
    pub epsilon_per_ev: f64,
    /// `N·π·a²·γ / (ε/E)`
    pub prefactor: f64,
}

impl TransportPair {
    /// `density` is the atom density in the original's `.6023 * rho / mass` form.
    pub fn new(z1: usize, m1: f64, z2: usize, m2: f64, density: f64) -> Result<Self> {
        Self::from_ratio(z1, z2, store(div(m2, m1))?, density)
    }

    fn from_ratio(z1: usize, z2: usize, q: f64, density: f64) -> Result<Self> {
        let a = div(0.4685, add(power(z1 as f64, 0.23)?, power(z2 as f64, 0.23)?));
        // 0x425446: the argument of __vbaPowerR8 is stored before the call.
        let gamma = div(mul(4.0, q), power(add(1.0, q), 2.0)?);
        let one_plus_q = r8((F80::ONE + x(q)) * x(z1 as f64))?;
        let epsilon_per_ev = store(div(mul(a, q), mul(mul(one_plus_q, z2 as f64), 14.4)))?;
        let prefactor = r8(x(3.1415926) * x(a) * x(a) * x(gamma) * x(density) / x(epsilon_per_ev))?;
        Ok(TransportPair { a, q, gamma, epsilon_per_ev, prefactor })
    }

    fn epsilon(&self, energy: f64) -> Result<f64> {
        let epsilon = store(mul(energy, self.epsilon_per_ev))?;
        if epsilon <= 0.0 {
            return Err(SrError::domain("the reduced energy underflows"));
        }
        Ok(epsilon)
    }

    /// Nuclear stopping in eV/Å. The entry state uses the coefficient 0.19593, every step 0.19594.
    pub fn nuclear_stopping(&self, energy: f64, coefficient: f64) -> Result<f64> {
        let epsilon = self.epsilon(energy)?;
        let e = x(epsilon);
        let root = x(sqrt(epsilon));
        let denominator = r8(x(power(epsilon, 0.21226)?) * x(0.01321) + e + x(coefficient) * root)?;
        let logarithm = log(r8(e * x(1.1383) + F80::ONE)?)?;
        let kernel = r8(HALF * x(logarithm) / x(denominator))?;
        store(mul(kernel, self.prefactor))
    }

    /// Variance of the nuclear energy loss, eV²/Å.
    pub fn straggling(&self, energy: f64) -> Result<f64> {
        let epsilon = self.epsilon(energy)?;
        let (p1, p2) = (power(epsilon, 1.6991)?, power(epsilon, 1.0494)?);
        if p1 == 0.0 || p2 == 0.0 {
            return Err(SrError::domain("the straggling powers underflow"));
        }
        let first = r8(x(0.197) / x(p1) + FOUR)?;
        let kernel = r8(F80::ONE / (x(6.684) / x(p2) + x(first)))?;
        r8(x(self.gamma) * x(kernel) * x(self.prefactor) / x(self.epsilon_per_ev))
    }
}

// ------------------------------------------------------------ range moments

/// Cumulative range moments: `<x>`, `<r²>` and `<y² + z²>`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RangeMoments {
    pub projected_range: f64,
    pub second: f64,
    pub lateral: f64,
}

/// Operands of one integration step.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MomentStep {
    /// Energy after the step and its width, eV.
    pub energy: f64,
    pub interval: f64,
    pub u: f64,
    pub v: f64,
    /// Total stopping, eV/Å.
    pub stopping: f64,
    pub d: f64,
}

impl RangeMoments {
    /// The state at 1.1 eV.
    pub fn entry(energy: f64, q: f64, gamma: f64, electronic: f64, nuclear: f64, variance: f64) -> Result<Self> {
        if electronic == 0.0 {
            // 0x4083db: the original also calculates the range `E / (0.5 * Se)`.
            return Err(SrError::DIVISION_BY_ZERO);
        }
        if [q, gamma, electronic, nuclear, variance].iter().any(|v| *v <= 0.0) {
            return Err(SrError::domain("the entry state needs positive stopping and pair parameters"));
        }
        let (e, q, sn) = (x(energy), x(q), x(nuclear));
        let c3 = x(r8(q / (x(electronic) / sn + F80::ONE))?);
        let s = x(r8(F80::ONE / (F80::ONE - x(variance) / (x(gamma) * e * sn)))?);
        let projected_range = r8(TWO * e / ((F80::ONE / c3 + F80::ONE) * (q * sn)))?;
        let r = x(projected_range);
        let second = r8((c3 + F80::ONE) * r * r)?;
        let lateral = r8(x(second) / (s / c3 + TWO))?;
        Ok(RangeMoments { projected_range, second, lateral })
    }

    /// Advance over one energy interval, which may be negative.
    pub fn step(self, s: &MomentStep) -> Result<Self> {
        if s.stopping == 0.0 {
            return Err(SrError::domain("the total stopping is zero"));
        }
        let (e, u, v, total, d) = (x(s.energy), x(s.u), x(s.v), x(s.stopping), x(s.d));
        let previous = x(self.projected_range);
        let ratio = x(store(div(s.interval, s.energy))?);
        let p = x(r8(e * FOUR * total)?);
        let q = x(r8(v * TWO)?);

        let denominator = p - q;
        if denominator.is_zero() {
            return Err(SrError::domain("the projected-range denominator is zero"));
        }
        let increment = (FOUR * e * e - (u + v) * previous) * ratio / denominator;
        let projected_range = r8(previous + increment)?;
        let range = x(projected_range);

        let product = r8(x(s.interval) * x(r8(range * TWO)?))?;
        let second = r8(x(r8(x(product) / total)?) + x(self.second))?;

        let q4 = x(r8(q * FOUR)?);
        let control = r8(F80::ONE - q4 / p)?;
        let lateral = if control >= 0.01 {
            let slope = x(r8(u * TWO - d)?);
            let drift = x(r8(e * q4 * range / total)?);
            let divisor = x(r8(p - q4)?);
            if divisor.is_zero() {
                return Err(SrError::domain("the lateral denominator is zero"));
            }
            let a = x(self.lateral);
            r8(a + ((x(second) - TWO * a) * slope - drift) * ratio / divisor)?
        } else {
            let square = power(s.energy, 2.0)?;
            let divisor = u - HALF * d;
            if divisor.is_zero() {
                return Err(SrError::domain("the lateral denominator is zero"));
            }
            r8(x(r8(x(second) * HALF)?) - x(square) * range / divisor)?
        };
        Ok(RangeMoments { projected_range, second, lateral })
    }

    /// Longitudinal variance before it is limited to zero.
    fn variance(&self) -> Result<f64> {
        let r = x(self.projected_range);
        r8(x(self.second) - x(self.lateral) - r * r)
    }

    /// Projected range, longitudinal and lateral straggling.
    ///
    /// A loop row limits a negative lateral moment only together with a negative
    /// longitudinal one; otherwise `Sqr` raises error 5. The last row limits both.
    pub fn lengths(&self, terminal: bool) -> Result<[f64; 3]> {
        self.row_lengths(terminal, None)
    }

    /// SRModule prints the header with its first row and executes `On Error Resume
    /// Next` there (0x40ac70). In later rows the failed `Sqr` therefore leaves the
    /// lateral straggling of the `previous` row in place.
    fn row_lengths(&self, terminal: bool, previous: Option<f64>) -> Result<[f64; 3]> {
        let variance = self.variance()?;
        let lateral = if self.lateral < 0.0 && variance >= 0.0 && !terminal {
            previous.ok_or(SrError::InvalidProcedureCall(5))?
        } else {
            sqrt(self.lateral.max(0.0) / 2.0)
        };
        Ok([self.projected_range, sqrt(variance.max(0.0)), lateral])
    }
}

// ---------------------------------------------------------------- the table

/// One target element with the masses and types of the input.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SrTarget {
    pub z: usize,
    pub mass: f64,
    pub stoich: VbNum,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SrRow {
    /// keV, with the type it was read as in list mode.
    pub energy: VbNum,
    /// Table mode: eV/Å. List mode: eV·Å².
    pub electronic: f64,
    pub nuclear: f64,
    /// Projected range, longitudinal and lateral straggling in Å; zero in list mode.
    pub lengths: [f64; 3],
}

/// Results plus everything the text writer needs.
#[derive(Debug, Clone, PartialEq)]
pub struct SrTable {
    /// The input; masses, density and correction are Singles in GUI mode.
    pub input: SrInput,
    pub targets: Vec<SrTarget>,
    pub fractions: Vec<f64>,
    /// The fractions are Singles.
    pub single_fractions: bool,
    pub mean_mass: f64,
    /// atoms/cm³
    pub atom_density: f64,
    /// Multipliers of units 1..=8, at index 0..=7.
    pub unit_factors: [f64; 8],
    /// eV·Å² to eV/Å
    pub conversion: f64,
    pub list_mode: bool,
    pub rows: Vec<SrRow>,
}

impl SrTable {
    pub fn units(&self) -> usize {
        self.input.units.as_f64() as usize
    }

    pub fn is_gas(&self) -> bool {
        self.input.phase.as_f64() == 1.0
    }

    pub fn ion_z(&self) -> usize {
        self.input.ion_z.as_f64() as usize
    }
}

/// A failed calculation. `partial` holds the rows computed before the failure
/// when the original had already started its file.
pub type Failure = (SrError, Option<Box<SrTable>>);

fn atomic_number(v: VbNum) -> Result<usize> {
    match v {
        VbNum::Int(z @ 1..=92) => Ok(z as usize),
        _ => Err(SrError::input("atomic numbers must be integers in 1..=92")),
    }
}

/// E-Min and E-Max equal to zero select list mode.
pub fn is_list(si: &SrInput) -> bool {
    si.emin.as_f64() == 0.0 && si.emax.as_f64() == 0.0
}

fn validate(si: &SrInput) -> Result<()> {
    if si.elements.is_empty() {
        return Err(SrError::input("at least one target element is required"));
    }
    atomic_number(si.ion_z)?;
    for e in &si.elements {
        atomic_number(e.z)?;
    }
    let units = si.units.as_f64();
    if ![0.0, 1.0].contains(&si.phase.as_f64()) || !(1.0..=8.0).contains(&units) || units.fract() != 0.0 {
        return Err(SrError::input("phase must be 0 or 1 and units 1..=8"));
    }
    let limits = [si.emin, si.emax];
    let energies = if is_list(si) { &si.energies[..] } else { &limits[..] };
    if energies.is_empty() {
        return Err(SrError::input("list mode needs at least one energy"));
    }
    let positive = |v: &VbNum| v.as_f64().is_finite() && v.as_f64() > 0.0;
    if !positive(&si.ion_mass)
        || !positive(&si.density)
        || !energies.iter().all(positive)
        || !si.elements.iter().all(|e| positive(&e.mass) && positive(&e.stoich))
    {
        return Err(SrError::input("masses, density, energies and stoichiometry must be positive and finite"));
    }
    if !si.correction.as_f64().is_finite() {
        return Err(SrError::input("the compound correction must be finite"));
    }
    if !is_list(si) && si.emin.as_f64().max(si.emax.as_f64()) < 0.0011 {
        return Err(SrError::SubscriptOutOfRange(9));
    }
    Ok(())
}

/// The integer counts, when every count is one.
fn integer_counts(targets: &[SrTarget]) -> Option<Vec<i64>> {
    targets.iter().map(|t| if let VbNum::Int(n) = t.stoich { Some(n.into()) } else { None }).collect()
}

/// Atom fractions as SR.exe rounds them: percentages with two decimals, then Singles.
fn gui_fractions(targets: &[SrTarget]) -> Result<Vec<f64>> {
    let percent: Vec<f64> = match integer_counts(targets) {
        Some(counts) => {
            let total: i64 = counts.iter().sum();
            counts.iter().map(|&c| (100 * c) as f64 / total as f64).collect()
        }
        None => {
            let total: f64 = targets.iter().map(|t| t.stoich.as_f64()).sum();
            targets.iter().map(|t| 100.0 * t.stoich.as_f64() / total).collect()
        }
    };
    let shown = percent
        .iter()
        .map(|&p| {
            let text = vb_format(p, "0.00").map_err(|_| SrError::OVERFLOW)?;
            single(text.parse().map_err(|_| SrError::OVERFLOW)?)
        })
        .collect::<Result<Vec<_>>>()?;
    let total = shown.iter().try_fold(0.0, |t, &p| single(t + p))?;
    if total == 0.0 {
        return Err(SrError::input("the stoichiometry rounds to zero"));
    }
    let scale = single(100.0 / total)?;
    shown.iter().map(|&p| single(single(p * scale)? / 100.0)).collect()
}

/// Atom fractions and whether they are Singles.
fn fractions(targets: &[SrTarget]) -> Result<(Vec<f64>, bool)> {
    if let Some(counts) = integer_counts(targets) {
        let total: i64 = counts.iter().sum();
        if total > 1 << 31 {
            return Err(SrError::Unsupported("the integer stoichiometry total exceeds 2^31".into()));
        }
        if total <= 32767 {
            let scale = single(100.0 / total as f64)?;
            let w = counts.iter().map(|&c| single(single(c as f64 * scale)? / 100.0)).collect::<Result<_>>()?;
            return Ok((w, true));
        }
    }
    let total = targets.iter().fold(0.0, |t, e| add(e.stoich.as_f64(), t));
    let scale = div(100.0, store(total)?);
    Ok((targets.iter().map(|t| div(mul(t.stoich.as_f64(), scale), 100.0)).collect(), false))
}

/// Everything before the energy loop.
fn setup(si: &SrInput, gui: bool) -> Result<SrTable> {
    let mut input = si.clone();
    if gui {
        let to_single = |v: VbNum| Ok::<_, SrError>(VbNum::Double(single(v.as_f64())?));
        input.ion_mass = to_single(si.ion_mass)?;
        input.density = to_single(si.density)?;
        input.correction = to_single(si.correction)?;
        for e in &mut input.elements {
            e.mass = to_single(e.mass)?;
        }
    }
    let targets = input
        .elements
        .iter()
        .map(|e| Ok(SrTarget { z: atomic_number(e.z)?, mass: e.mass.as_f64(), stoich: e.stoich }))
        .collect::<Result<Vec<_>>>()?;
    let (weights, singles) = if gui { (gui_fractions(&targets)?, true) } else { fractions(&targets)? };
    let (mean_mass, single_mass) = if gui {
        (targets.iter().zip(&weights).try_fold(0.0, |m, (t, w)| single(m + single(t.mass * w)?))?, true)
    } else if singles {
        // Integer masses times Single fractions add up to a Single.
        let masses: Vec<VbNum> = input.elements.iter().map(|e| e.mass).collect();
        mean_mass(&weights.iter().map(|&w| w as f32).collect::<Vec<_>>(), &masses)?
    } else {
        (weighted_sum(targets.iter().map(|t| t.mass), &weights), false)
    };
    let mean_z = targets.iter().zip(&weights).try_fold(0.0, |sum, (t, &w)| {
        let z = t.z as f64;
        if singles { single(sum + single(z * w)?) } else { Ok(add(mul(z, w), sum)) }
    })?;
    let density = input.density.as_f64();
    let conversion = div(mul(0.60223, density), mean_mass);
    let atom_density = div(mul(6.022e23, density), mean_mass);
    let mass_scale = div(0.060222, mean_mass);

    // L.S.S. reduced units. Integer mass times a Single stays a Single.
    let (z1, m1) = (atomic_number(input.ion_z)? as f64, input.ion_mass.as_f64());
    let root = power(add(power(z1, 0.6667)?, power(mean_z, 0.6667)?), 0.5)?;
    let integer_ion = matches!(input.ion_mass.vartype(), 2);
    let mass_sum = if single_mass && integer_ion { single(m1 + mean_mass)? } else { add(m1, mean_mass) };
    let numerator = mul(mul(root, mass_sum), 0.1);
    let charge_mass = if gui {
        single(single(m1 * z1)? * mean_z)?
    } else {
        let zz = if singles { single(mean_z * z1)? } else { mul(mean_z, z1) };
        if singles && integer_ion { single(m1 * zz)? } else { mul(m1, zz) }
    };
    let per_micron = mul(1e-23, atom_density);
    let unit_factors = [
        mul(1e-24, atom_density),
        per_micron,
        per_micron,
        mass_scale,
        mass_scale,
        mul(1000.0, mass_scale),
        f64::from(0.1f32),
        div(numerator, mul(8.462, charge_mass)),
    ];
    if !unit_factors.iter().chain([&conversion, &atom_density]).all(|v| v.is_finite()) {
        return Err(SrError::OVERFLOW);
    }
    Ok(SrTable {
        input,
        targets,
        fractions: weights,
        single_fractions: singles,
        mean_mass,
        atom_density,
        unit_factors,
        conversion,
        list_mode: is_list(si),
        rows: Vec::new(),
    })
}

/// Electronic stopping on the decade grid, in keV and eV/Å.
struct Support {
    energy: Vec<f64>,
    /// `x87` product with the density, used by mixtures and printed rows.
    value: Vec<f64>,
    /// Plain binary64 product, used by the single-element integration.
    single_target: Vec<f64>,
}

impl Support {
    fn new(k: &Coefficients, table: &SrTable, emax: f64) -> Result<Self> {
        let mut energy = Vec::new();
        let mut scale = 0.001;
        'grid: loop {
            for mantissa in GRID_MANTISSAS {
                energy.push(scale * mantissa);
                if scale * mantissa > emax {
                    break 'grid;
                }
            }
            scale *= 10.0;
        }
        // A full table converts the mass to Double before it divides.
        let mass = VbNum::Double(table.input.ion_mass.as_f64());
        let energies: Vec<VbNum> = energy.iter().map(|&e| e.into()).collect();
        // The range loop forms this factor without the double rounding of `conversion`.
        let factor = 0.60223 * table.input.density.as_f64() / table.mean_mass;
        let (mut sums, mut single_target) = (vec![0.0; energy.len()], Vec::new());
        for (t, &w) in table.targets.iter().zip(&table.fractions) {
            let values = element_stopping(k, table, mass, t.z, &energies)?;
            for (sum, s) in sums.iter_mut().zip(&values) {
                *sum = add(*sum, mul(*s, w));
            }
            single_target = values.iter().map(|s| s * factor).collect();
        }
        let value = sums.iter().map(|&sum| store(mul(sum, factor))).collect::<Result<_>>()?;
        Ok(Support { energy, value, single_target })
    }

    /// Interval whose upper end is the first support energy not below `kev`.
    fn upper(&self, kev: f64, cursor: usize) -> usize {
        let mut i = cursor;
        while i < self.energy.len() && self.energy[i] < kev {
            i += 1;
        }
        i
    }

    fn interpolate(&self, values: &[f64], energy: f64, upper: usize) -> Result<f64> {
        if upper == 0 || upper >= self.energy.len() {
            return Err(SrError::domain("the energy is outside the stopping support table"));
        }
        let (x0, x1) = (self.energy[upper - 1], self.energy[upper]);
        let (y0, y1) = (values[upper - 1], values[upper]);
        let fraction = div(sub(div(energy, 1000.0), x0), sub(x1, x0));
        Ok(add(y0, mul(fraction, sub(y1, y0))))
    }
}

/// One target element's constants in the range integration.
struct Component {
    pair: TransportPair,
    weight: f64,
    q_weight: f64,
    /// `(1 - q)² * weight`
    lateral_weight: f64,
}

/// The range integration, one step at a time.
struct Integrator {
    components: Vec<Component>,
    energy: f64,
    moments: RangeMoments,
}

impl Integrator {
    /// The state at 1.1 eV before the first step, with `Se` and `Sn` there.
    fn new(table: &SrTable, electronic: f64) -> Result<(Self, f64)> {
        // 0x424f1f: fmul, R8 store, then VarDiv.
        let density = div(mul(0.6023, table.input.density.as_f64()), table.mean_mass);
        let (z1, m1) = (table.ion_z(), table.input.ion_mass);
        let components = table
            .targets
            .iter()
            .zip(&table.fractions)
            .zip(&table.input.elements)
            .map(|((t, &weight), input)| {
                // 0x425103: VarDiv precedes R8Var. Two VB Integers produce
                // a Single ratio, even when the fractions are Doubles.
                let q = if m1.vartype() == 2 && input.mass.vartype() == 2 {
                    single(t.mass / m1.as_f64())?
                } else {
                    store(div(t.mass, m1.as_f64()))?
                };
                let pair = TransportPair::from_ratio(z1, t.z, q, density)?;
                let lateral_weight = mul(power(sub(1.0, pair.q), 2.0)?, weight);
                Ok(Component { pair, weight, q_weight: mul(pair.q, weight), lateral_weight })
            })
            .collect::<Result<Vec<_>>>()?;
        let e = ENTRY_ENERGY;
        let sum = |f: &dyn Fn(&TransportPair) -> Result<f64>| -> Result<f64> {
            components.iter().try_fold(0.0, |t, c| Ok(add(t, mul(f(&c.pair)?, c.weight))))
        };
        let nuclear = sum(&|p| p.nuclear_stopping(e, 0.19593))?;
        let q = sum(&|p| Ok(p.q))?;
        let gamma = sum(&|p| Ok(p.gamma))?;
        let variance = sum(&|p| p.straggling(e))?;
        let moments = RangeMoments::entry(e, q, gamma, electronic, nuclear, variance)?;
        Ok((Integrator { components, energy: e, moments }, nuclear))
    }

    /// Step to `energy + interval` with the electronic stopping there; returns `Sn`.
    fn step(&mut self, interval: f64, electronic: f64) -> Result<f64> {
        let e = self.energy;
        let (mut nuclear, mut u, mut v, mut d) = (0.0, 0.0, 0.0, 0.0);
        for c in &self.components {
            let sn = c.pair.nuclear_stopping(e, 0.19594)?;
            let variance = c.pair.straggling(e)?;
            nuclear = add(mul(sn, c.weight), nuclear);
            u = add(mul(sn, c.q_weight), u);
            v = add(mul(variance, c.q_weight), v);
            d = add(mul(variance, c.lateral_weight), d);
        }
        let step = MomentStep {
            energy: e,
            interval,
            u: r8(x(u) * TWO * x(e))?,
            v: store(v)?,
            stopping: store(add(nuclear, electronic))?,
            d: store(d)?,
        };
        self.moments = self.moments.step(&step)?;
        Ok(nuclear)
    }
}

/// Lateral straggling of the last row.
fn last_lateral(table: &SrTable) -> Option<f64> {
    table.rows.last().map(|row| row.lengths[2])
}

/// Table mode: stopping, ranges and straggling between E-Min and E-Max.
///
/// `gui` selects the Single arithmetic of SR.exe's own report.
pub fn calculate_table(k: &Coefficients, si: &SrInput, gui: bool) -> std::result::Result<SrTable, Failure> {
    let start = || -> Result<_> {
        validate(si)?;
        if is_list(si) {
            return Err(SrError::input("list-mode input; use calculate_list"));
        }
        let mut table = setup(si, gui)?;
        let (a, b) = (si.emin.as_f64(), si.emax.as_f64());
        let (emin, emax) = (a.min(b), a.max(b));
        let support = Support::new(k, &table, emax)?;
        let missed = integrate(&mut table, &support, emin, emax, gui)?;
        Ok((table, support, missed, emin, emax))
    };
    let (mut table, support, missed, emin, emax) = start().map_err(|e| (e, None))?;
    if let Some(state) = missed {
        let error = continue_backwards(&mut table, &support, state, emin, emax);
        // Only VB run-time errors and the endless loop leave a started file behind.
        let keep = error.code().is_some() || error == SrError::NonTermination;
        return Err((error, keep.then(|| Box::new(table))));
    }
    Ok(table)
}

/// Fill the rows. Returns the integrator when rounding left the last energy
/// below E-Max, where the original does not stop.
fn integrate(table: &mut SrTable, support: &Support, emin: f64, emax: f64, gui: bool) -> Result<Option<Integrator>> {
    let first_printed = sub(mul(emin, 1000.0), 0.2);
    let maximum = mul(emax, 1000.0);
    let entry_kev = div(ENTRY_ENERGY, 1000.0);
    let entry = support.energy.partition_point(|&e| e <= entry_kev);
    let lone = !gui && table.targets.len() == 1 && table.targets[0].stoich.as_f64() == 1.0;
    let steps: &[f64] = if lone { &support.single_target } else { &support.value };
    let outside = || SrError::domain("no support energy follows the entry energy");
    if ENTRY_ENERGY >= first_printed {
        let electronic = *support.value.get(entry).ok_or_else(outside)?;
        let (state, nuclear) = Integrator::new(table, electronic)?;
        let lengths = state.moments.lengths(false)?;
        table.rows.push(SrRow { energy: 0.0011.into(), electronic, nuclear, lengths });
    }
    if emax == 0.0011 {
        return Ok(None);
    }
    if maximum <= ENTRY_ENERGY {
        return Err(SrError::input("E-Max must exceed the 1.1 eV entry energy"));
    }
    let (mut state, _) = Integrator::new(table, *steps.get(entry).ok_or_else(outside)?)?;
    // The clamp of a printed row stays in the running lateral moment.
    let clamp = |m: &mut RangeMoments, energy: f64, terminal: bool| -> Result<()> {
        if !terminal && energy >= first_printed && m.lateral < 0.0 && m.variance()? < 0.0 {
            m.lateral = 0.0;
        }
        Ok(())
    };
    clamp(&mut state.moments, ENTRY_ENERGY, false)?;

    let mut failure = None;
    let mut previous = ENTRY_ENERGY;
    let mut cursor = 0;
    let mut scale = 1.0;
    loop {
        for mantissa in GRID_MANTISSAS {
            let candidate = scale * mantissa;
            if candidate <= previous {
                continue;
            }
            let boundary = candidate.min(maximum);
            // The width comes from the exact boundaries, not from the accumulated energy.
            let interval = div(sub(boundary, previous), STEPS_PER_INTERVAL as f64);
            let mut nuclear = 0.0;
            for _ in 0..STEPS_PER_INTERVAL {
                // 0x4279be: each of the 50 additions ends in an R8 store.
                state.energy = add(state.energy, interval);
                cursor = support.upper(div(state.energy, 1000.0), cursor);
                let electronic = support.interpolate(steps, state.energy, cursor)?;
                nuclear = state.step(interval, electronic)?;
            }
            let last = boundary >= maximum;
            let terminal = last && state.energy >= maximum;
            clamp(&mut state.moments, state.energy, terminal)?;
            if state.energy >= first_printed && failure.is_none() {
                let electronic = support.interpolate(&support.value, state.energy, cursor)?;
                // SR.exe has no error handler in its calculation.
                let previous = last_lateral(table).filter(|_| !gui);
                match state.moments.row_lengths(terminal, previous) {
                    Ok(lengths) => table.rows.push(SrRow {
                        energy: div(state.energy, 1000.0).into(),
                        electronic,
                        nuclear,
                        lengths,
                    }),
                    Err(e) => failure = Some(e),
                }
            }
            previous = boundary;
            if last {
                return match failure {
                    Some(e) => Err(e),
                    None => Ok((state.energy < maximum).then_some(state)),
                };
            }
        }
        scale *= 10.0;
    }
}

/// The original compares the accumulated energy with E-Max. After a miss it keeps
/// taking boundaries above E-Max, so every width is zero or negative.
fn continue_backwards(table: &mut SrTable, support: &Support, mut state: Integrator, emin: f64, emax: f64) -> SrError {
    let maximum = mul(emax, 1000.0);
    let first_printed = sub(mul(emin, 1000.0), 0.2);
    // The support cursor only moves upwards.
    let upper = support.upper(div(state.energy, 1000.0), 0).clamp(1, support.energy.len() - 1);
    let mut scale = 1.0;
    let mut run = || -> Result<()> {
        loop {
            for mantissa in GRID_MANTISSAS {
                let boundary = mantissa * scale;
                if boundary < maximum {
                    continue;
                }
                let interval = div(sub(maximum, boundary), STEPS_PER_INTERVAL as f64);
                let (mut electronic, mut nuclear) = (0.0, 0.0);
                for _ in 0..STEPS_PER_INTERVAL {
                    state.energy = add(state.energy, interval);
                    if state.energy <= 0.0 {
                        return Err(SrError::NonTermination);
                    }
                    electronic = support.interpolate(&support.value, state.energy, upper)?;
                    nuclear = state.step(interval, electronic)?;
                }
                if state.energy >= first_printed {
                    let lengths = state.moments.row_lengths(false, last_lateral(table))?;
                    table.rows.push(SrRow {
                        energy: div(state.energy, 1000.0).into(),
                        electronic,
                        nuclear,
                        lengths,
                    });
                }
            }
            scale *= 10.0;
        }
    };
    run().err().unwrap_or(SrError::NonTermination)
}

/// The stock SNUC03 table, parsed once.
pub fn stock_snuc() -> &'static SnucTable {
    static STOCK: OnceLock<SnucTable> = OnceLock::new();
    STOCK.get_or_init(|| SnucTable::stock().expect("embedded SNUC03.dat is valid"))
}

/// List mode: cross sections at the listed energies, without ranges.
pub fn calculate_list(k: &Coefficients, snuc: &SnucTable, si: &SrInput) -> Result<SrTable> {
    validate(si)?;
    if !is_list(si) {
        return Err(SrError::input("list mode needs E-Min = E-Max = 0"));
    }
    let mut table = setup(si, false)?;
    let (z1, m1, correction) = (table.ion_z(), si.ion_mass, si.correction.as_f64());
    let pairs = table
        .targets
        .iter()
        .map(|t| snuc.pair(z1.min(t.z), z1.max(t.z)).ok_or_else(|| SrError::input("no SNUC03 pair")))
        .collect::<Result<Vec<_>>>()?;
    let mut sums = vec![(0.0, 0.0); si.energies.len()];
    for ((t, &w), pair) in table.targets.iter().zip(&table.fractions).zip(&pairs) {
        for (sum, se) in sums.iter_mut().zip(element_stopping(k, &table, m1, t.z, &si.energies)?) {
            sum.0 = add(sum.0, mul(se, w));
        }
        for (sum, energy) in sums.iter_mut().zip(&si.energies) {
            let sn = pair_nuclear_stopping(energy.as_f64(), z1, m1.as_f64(), t.z, t.mass, pair)?;
            sum.1 = add(sum.1, mul(sn, w));
        }
    }
    for (&energy, (mut electronic, nuclear)) in si.energies.iter().zip(sums) {
        let e = energy.as_f64();
        if correction != 0.0 && correction != 1.0 && e < 10000.0 {
            // A second, H-shaped fade for every ion; here each step is stored.
            let (_, root) = energy_and_root(energy, m1)?;
            let denominator = add(exponential(scaled_difference(root, 7.0, 1.48)?)?, 1.0);
            electronic = mul(electronic, add(div(sub(correction, 1.0), denominator), 1.0));
        }
        table.rows.push(SrRow {
            energy,
            electronic: store(electronic)?,
            nuclear: store(nuclear)?,
            lengths: [0.0; 3],
        });
    }
    Ok(table)
}

/// Table or list mode, as the input selects, with the stock data.
pub fn calculate(si: &SrInput) -> std::result::Result<SrTable, Failure> {
    calculate_with(Coefficients::stock(), si)
}

/// [`calculate`] with other coefficients of the electronic stopping.
pub fn calculate_with(k: &Coefficients, si: &SrInput) -> std::result::Result<SrTable, Failure> {
    if is_list(si) {
        calculate_list(k, stock_snuc(), si).map_err(|e| (e, None))
    } else {
        calculate_table(k, si, false)
    }
}
