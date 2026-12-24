//! The fast mode: TRIM's model in ordinary binary64 on several threads.
//!
//! Formulas, cutoffs and tallies are those of [`crate::engine`], quirks
//! included; what differs is the rounding and the random numbers, so results
//! agree with a strict run statistically. Ions are calculated in blocks. Every
//! block has its own stretch of the random sequence and the blocks are summed
//! in order, so the result does not depend on the number of threads.

use crate::error::{Result, TrimError, SUBSCRIPT};
use crate::fastmath::{exp, ln, sin_cos_turn};
use crate::num::Num;
use crate::output::{Output, Particle};
use crate::output3d;
use crate::rng::Rng;
use crate::run::{distributions, ion_count, prepare_directory, read, summary, Options, Summary};
use crate::setup::{Mode, Setup, PI, STOP_ENERGY};
use crate::tally::Events;
use srim_io::checkpoint::{Tally, Variant};
use srim_io::trimin::TrimInput;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;

const BLOCKS: i32 = 256;
const MIN_BLOCK: i32 = 16;
/// Distance of the blocks in the random sequence, whose period is about 2^61.
const STRIDE: u64 = 1 << 44;
const BINS: usize = 100;

/// Stopping values per factor of two in energy: 2^7.
const STOPPING_BITS: u32 = 7;
const LOWEST: f64 = 0.001;

struct Pair {
    mu: f64,
    gamma: f64,
    epsilon: f64,
    inverse_screening: f64,
}

struct Element {
    z: i32,
    ed: f64,
    lattice: f64,
    surface: f64,
}

/// Constants of the run in plain numbers.
struct Model<'a> {
    setup: &'a Setup,
    mode: Mode,
    elements: Vec<Element>,
    pairs: Vec<Pair>,
    /// Electronic stopping on a grid read straight from the bits of the energy.
    stopping: Vec<f64>,
    grid: usize,
    grid_base: usize,
    root_spacing: Vec<f64>,
    xmin: f64,
    xmax: f64,
    width: f64,
    inverse: f64,
    beam: [f64; 4],
    listed: Listed,
}

/// Which single events the output files need.
#[derive(Clone, Copy)]
struct Listed {
    stopped: bool,
    back: bool,
    transmitted: bool,
    sputtered: bool,
}

enum Event {
    Stopped(i32, Particle),
    Exit(bool, i32, Particle),
    Sputtered(i32, i32, Particle),
}

/// Sums of one block; counts are whole numbers and energies are in eV. They
/// are divided by the bin width only after the reduction.
struct Totals {
    tallies: [Vec<f64>; 13],
    yz_range: Vec<f64>,
    yz_radial: Vec<f64>,
    depth: [f64; 4],
    lateral: [f64; 4],
    vacancies: f64,
    displacements: f64,
    interstitials: f64,
    replacements: f64,
    /// Atoms and their energy by species.
    sputtered: Vec<[f64; 2]>,
    backscattered: i32,
    transmitted: i32,
    random_numbers: u64,
    stack_limit_reached: bool,
    last_energy: f64,
    events: Vec<Event>,
}

impl Totals {
    fn new(species: usize) -> Self {
        Totals {
            tallies: Tally::ALL.map(|t| vec![0.0; t.cell_count(species - 1)]),
            yz_range: vec![0.0; 2 * BINS],
            yz_radial: vec![0.0; 2 * BINS],
            depth: [0.0; 4],
            lateral: [0.0; 4],
            vacancies: 0.0,
            displacements: 0.0,
            interstitials: 0.0,
            replacements: 0.0,
            sputtered: vec![[0.0; 2]; species + 1],
            backscattered: 0,
            transmitted: 0,
            random_numbers: 0,
            stack_limit_reached: false,
            last_energy: 0.0,
            events: Vec::new(),
        }
    }

    fn merge(&mut self, other: &Totals) {
        fn sum(a: &mut [f64], b: &[f64]) {
            a.iter_mut().zip(b).for_each(|(a, b)| *a += b);
        }
        for (a, b) in self.tallies.iter_mut().zip(&other.tallies) {
            sum(a, b);
        }
        sum(&mut self.yz_range, &other.yz_range);
        sum(&mut self.yz_radial, &other.yz_radial);
        sum(&mut self.depth, &other.depth);
        sum(&mut self.lateral, &other.lateral);
        for (a, b) in self.sputtered.iter_mut().zip(&other.sputtered) {
            sum(a, b);
        }
        self.vacancies += other.vacancies;
        self.displacements += other.displacements;
        self.interstitials += other.interstitials;
        self.replacements += other.replacements;
        self.backscattered += other.backscattered;
        self.transmitted += other.transmitted;
        self.random_numbers += other.random_numbers;
        self.stack_limit_reached |= other.stack_limit_reached;
        self.last_energy = other.last_energy;
    }

    /// Store the sums where the output files read them.
    fn store(&self, events: &mut Events, inverse: f64) {
        for tally in Tally::ALL {
            // SPUTTER.sav counts atoms; every other tally is per Angstrom.
            let scale = if tally == Tally::Sputter { 1.0 } else { inverse };
            for (cell, v) in events.arrays.tally_mut(tally).iter_mut().zip(&self.tallies[tally as usize]) {
                *cell = if *v == 0.0 { Variant::Empty } else { Variant::R8(v * scale) };
            }
        }
        events.arrays.yz_range.copy_from_slice(&self.yz_range);
        events.arrays.yz_radial.copy_from_slice(&self.yz_radial);
        events.depth = self.depth.map(Num::R8);
        events.lateral = self.lateral.map(Num::R8);
        events.vacancies = Num::R8(self.vacancies * inverse);
        events.displacements = Num::R8(self.displacements * inverse);
        events.interstitials = Num::R8(self.interstitials * inverse);
        events.replacements = Num::R8(self.replacements * inverse);
        events.escaped = Num::R8(self.sputtered.iter().map(|s| s[0]).sum());
        for (k, [atoms, energy]) in self.sputtered.iter().enumerate() {
            events.sputtered[k] = Num::R8(*atoms);
            events.sputtered_energy[k] = Num::R8(*energy);
        }
        events.backscattered = self.backscattered;
        events.transmitted = self.transmitted;
    }
}

/// Bits of an energy above the interpolation fraction.
#[inline(always)]
fn grid_index(e: f64) -> usize {
    (e.to_bits() >> (52 - STOPPING_BITS)) as usize
}

impl<'a> Model<'a> {
    fn new(setup: &'a Setup, listed: Listed) -> Result<Self> {
        let n = setup.species;
        let pairs = (0..(n + 1) * (n + 1)).map(|k| {
            let p = &setup.pairs[k / (n + 1)][k % (n + 1)];
            Pair { mu: p.mu, gamma: p.gamma, epsilon: p.epsilon, inverse_screening: 1.0 / p.screening }
        });
        let grid_base = grid_index(LOWEST);
        // An ion that starts below the cutoff energy is raised to it after its first flight.
        let grid = grid_index(setup.e0.max(STOP_ENERGY)) + 2 - grid_base;
        let mut stopping = Vec::with_capacity(setup.stopping.projectiles() * setup.layers.len() * grid);
        for projectile in 0..setup.stopping.projectiles() {
            for layer in 0..setup.layers.len() {
                let table = setup.stopping.table(projectile, layer);
                stopping.extend((0..grid).map(|k| {
                    let e = f64::from_bits(((k + grid_base) as u64) << (52 - STOPPING_BITS));
                    // TRIM's table starts at 1 eV and extends linearly on both ends.
                    let i = ((ln(e) / setup.step).floor() + 1.0).clamp(1.0, 999.0) as usize;
                    let (low, high) = setup.edges[i - 1];
                    table[i - 1] + (table[i] - table[i - 1]) * (e - low) / (high - low)
                }));
            }
        }
        let width = setup.bin_width.v();
        Ok(Model {
            setup,
            mode: setup.mode,
            elements: (0..=n)
                .map(|k| Element { z: setup.z[k], ed: setup.ed[k].v(), lattice: setup.lattice[k].v(), surface: setup.surface[k].v() })
                .collect(),
            pairs: pairs.collect(),
            stopping,
            grid,
            grid_base,
            root_spacing: setup.layers.iter().map(|l| l.spacing.sqrt()).collect(),
            xmin: setup.xmin.v(),
            xmax: setup.xmax.v(),
            width,
            inverse: 1.0 / width,
            beam: setup.beam()?,
            listed,
        })
    }
}

/// sin and cos of the deflection of projectile and target atom, and the
/// energy transfer.
struct Hit {
    transfer: f64,
    sin: f64,
    cos: f64,
    recoil_sin: f64,
    recoil_cos: f64,
}

/// Ziegler, Biersack and Littmark's MAGIC formula for the scattering angle:
/// sin²(theta/2) in the centre of mass.
#[inline(always)]
fn magic(eps: f64, b: f64) -> f64 {
    if eps > 10.0 {
        let s = 2.0 * eps * b;
        return 1.0 / (1.0 + (1.0 + b * (1.0 + b)) * s * s);
    }
    const A: [f64; 4] = [0.18175, 0.50986, 0.28022, 0.02817];
    const B: [f64; 4] = [3.1998, 0.94229, 0.4029, 0.20162];
    let mut x = b;
    let start = |x: f64| -2.7 * ln((eps * x).abs() + 1e-8);
    let t = start(b);
    if t > b {
        let t = start(t);
        if t > b {
            x = t;
        }
    }
    let b2 = b * b;
    let inverse_eps = 1.0 / eps;
    let (mut v, mut slope) = (0.0, 0.0);
    for i in 1..=14 {
        if x > 200.0 {
            x = 200.0;
        }
        let mut e = [0.0; 4];
        for k in 0..4 {
            e[k] = A[k] * exp(-B[k] * x);
        }
        let inverse = 1.0 / x;
        v = (e[0] + e[1] + e[2] + e[3]) * inverse;
        slope = -(v + B[0] * e[0] + B[1] * e[1] + B[2] * e[2] + B[3] * e[3]) * inverse;
        let q = b2 * inverse;
        let f = q + v * x * inverse_eps - x;
        let df = -q * inverse + (v + slope * x) * inverse_eps - 1.0;
        let d = f / df;
        x -= d;
        if i == 14 || d.abs() < 3e-4 * x.abs() {
            break;
        }
    }
    let rho = -2.0 * (eps - v) / slope;
    let root = eps.sqrt();
    let beta = (0.011615 + root) / (0.0071222 + root);
    let power = if b > 0.0 { exp(beta * ln(b)) } else { 0.0 };
    let a = 2.0 * eps * (1.0 + 0.99229 / root) * power;
    let g = ((a * a + 1.0).sqrt() - a) * (9.3066 + eps) / (14.813 + eps);
    let delta = (x - b) * a * g / (g + 1.0);
    let c = (b + delta + rho) / (x + rho);
    1.0 - c * c
}

/// Direction after a deflection; `d` holds the cosines and sin x.
#[inline(always)]
fn turn(d: [f64; 4], (sin_phi, cos_phi): (f64, f64), sin: f64, cos: f64) -> [f64; 4] {
    let [cx, cy, cz, sine] = d;
    let (x, y, z) = if sine == 0.0 {
        (cx * cos, -sin * cos_phi, -sin * sin_phi)
    } else {
        let r = sin / sine;
        (
            cx * cos + cos_phi * sin * sine,
            cy * cos - r * (cx * cy * cos_phi - cz * sin_phi),
            cz * cos - r * (cx * cz * cos_phi + cy * sin_phi),
        )
    };
    let n = 1.0 / (x * x + y * y + z * z).sqrt();
    let x = x * n;
    [x, y * n, z * n, (1.0 - x * x).abs().sqrt()]
}

#[derive(Clone, Copy, Default)]
struct Slot {
    species: usize,
    layer: usize,
    energy: f64,
    at: [f64; 3],
    direction: [f64; 4],
}

struct Worker<'a> {
    m: &'a Model<'a>,
    rng: Rng,
    t: Totals,
    stack: Vec<Slot>,
    edge: i32,
    ion: i32,
}

impl Worker<'_> {
    #[inline(always)]
    fn bin(&self, x: f64) -> usize {
        let b = (x - self.m.xmin) * self.m.inverse;
        if b >= 0.0 { (b as usize).min(BINS - 1) } else { 0 }
    }

    /// The beam enters at the start of bin 50, counted from 1.
    #[inline(always)]
    fn lateral(&self, y: f64) -> usize {
        let b = (y * self.m.inverse).floor() + 49.0;
        if b >= 0.0 { (b as usize).min(BINS - 1) } else { 0 }
    }

    #[inline(always)]
    fn add(&mut self, tally: Tally, row: usize, rows: usize, bin: usize, v: f64) {
        self.t.tallies[tally as usize][row + rows * bin] += v;
    }

    /// Row 0 is the ion or row 1 the recoils of a depth tally with its grid.
    #[inline(always)]
    fn deposit(&mut self, tally: Tally, grid: Tally, row: usize, bin: usize, lateral: usize, v: f64) {
        self.add(tally, row, 2, bin, v);
        self.add(grid, bin, BINS, lateral, v);
    }

    #[inline(always)]
    fn inside(&self, x: f64) -> bool {
        x > self.m.xmin && x < self.m.xmax
    }

    /// Electronic loss over `length`, whose root is given too.
    #[inline(always)]
    fn loss(&mut self, species: usize, layer: usize, length: f64, root: f64, e: f64) -> f64 {
        let m = self.m;
        let e = if e < LOWEST { LOWEST } else { e };
        let i = grid_index(e) - m.grid_base + ((species - 1) * m.setup.layers.len() + layer) * m.grid;
        const BELOW: u64 = (1 << (52 - STOPPING_BITS)) - 1;
        let f = (e.to_bits() & BELOW) as f64 * (1.0 / (BELOW + 1) as f64);
        let (s0, s1) = (m.stopping[i], m.stopping[i + 1]);
        let mean = length * (s0 + f * (s1 - s0));
        let l = &m.setup.layers[layer];
        let mut w = l.slope * e;
        if w > l.limit {
            let base = 1.0 + e / (m.setup.mass[species] * 1000.0 * 931494.0);
            let inverse = 1.0 / (1.0 - 1.0 / (base * base));
            w = l.limit * (inverse - 0.5) / (inverse - 1.0);
        }
        let deviation = ((self.rng.draw_fast() - 0.5) * w * root).clamp(-mean.abs(), mean.abs());
        let total = mean + deviation;
        if total > e { e } else { total }
    }

    #[inline(always)]
    fn pick(&mut self, layer: usize) -> usize {
        let mut r = self.rng.draw_fast();
        let c = &self.m.setup.fractions[layer];
        for (j, c) in c.iter().enumerate().skip(2) {
            r -= c;
            if r < 0.0 {
                return j;
            }
        }
        self.m.setup.species
    }

    #[inline(always)]
    fn collide(&self, a: usize, b: usize, e: f64, impact: f64) -> Hit {
        let p = &self.m.pairs[a * (self.m.setup.species + 1) + b];
        let s2 = magic(p.epsilon * e, impact * p.inverse_screening).clamp(0.0, 1.0);
        let cos_cm = 1.0 - 2.0 * s2;
        let sin_cm = 2.0 * (s2 * (1.0 - s2)).sqrt();
        let along = cos_cm + p.mu;
        let length = (sin_cm * sin_cm + along * along).sqrt();
        let (sin, cos) = if length > 0.0 { (sin_cm / length, along / length) } else { (1.0, 0.0) };
        // The struck atom leaves at (pi - theta) / 2.
        Hit { transfer: p.gamma * s2 * e, sin, cos, recoil_sin: (1.0 - s2).sqrt(), recoil_cos: s2.sqrt() }
    }

    /// Share the energy of the last flight and collision over the depth bins.
    fn ion_path(&mut self, from: f64, at: [f64; 3], loss: f64, transfer: f64, species: usize) {
        let m = self.m;
        let to = at[0];
        let (low, high) = if from <= to { (from, to) } else { (to, from) };
        if high < m.xmin || low > m.xmax {
            return;
        }
        let lateral = self.lateral(at[1]);
        let struck = transfer >= m.elements[species].ed;
        let (rows, row) = (m.setup.species, if m.mode.is_quick() { 1 } else { species - 1 });
        let put = |w: &mut Self, bin: usize, part: f64| {
            w.deposit(Tally::Ioniz, Tally::Ioniz3D, 0, bin, lateral, loss * part);
            if struck {
                w.add(Tally::E2Recoil, 0, rows, bin, transfer * part);
                w.add(Tally::E2Recoil, row, rows, bin, transfer * part);
            } else {
                w.deposit(Tally::Phonon, Tally::Phonon3D, 0, bin, lateral, transfer * part);
            }
        };
        let (first, last) = (self.bin(low), self.bin(high));
        if first == last && low > m.xmin && high < m.xmax {
            return put(self, first, 1.0);
        }
        let inverse = 1.0 / (high - low).max(1e-9);
        let (low, high) = (low.max(m.xmin), high.min(m.xmax));
        for bin in first..=last {
            let start = if bin == first { low } else { m.xmin + bin as f64 * m.width };
            let end = if bin == last { high } else { m.xmin + (bin + 1) as f64 * m.width };
            put(self, bin, (end - start).max(0.0) * inverse);
        }
    }

    fn kinchin_pease(&mut self, species: usize, layer: usize, at: [f64; 3], t: f64) {
        let m = self.m;
        let (b, lateral) = (self.bin(at[0]), self.lateral(at[1]));
        let l = &m.setup.layers[layer];
        let eps = l.kp_epsilon * t;
        let log = ln(eps);
        let nu = t / (1.0 + l.kp_k * (eps + 0.4 * exp(0.75 * log) + 3.4 * exp(log * (1.0 / 6.0))));
        self.deposit(Tally::Ioniz, Tally::Ioniz3D, 1, b, lateral, t - nu);
        let (ed, lattice, rows) = (m.elements[species].ed, m.elements[species].lattice, m.setup.species);
        if nu < ed {
            return self.deposit(Tally::Phonon, Tally::Phonon3D, 1, b, lateral, nu);
        }
        let vacancies = if nu < 2.5 * ed { 1.0 } else { 0.8 * nu / (2.0 * ed) };
        self.t.vacancies += vacancies;
        self.add(Tally::Vacancy, 0, rows, b, 1.0);
        self.add(Tally::Vac3D, b, BINS, lateral, 1.0);
        self.add(Tally::E2Recoil, 0, rows, b, -lattice);
        if vacancies != 1.0 {
            self.add(Tally::Vacancy, 1, rows, b, vacancies - 1.0);
        }
        self.deposit(Tally::Phonon, Tally::Phonon3D, 1, b, lateral, nu - vacancies * lattice);
    }

    /// The first recoil hands its stop to nothing but the phonons when the
    /// transfer was below Ed, and so does an atom popped below Ed.
    fn stop(&mut self, position: usize, lateral: usize, counted: &mut bool, popped: &mut bool) {
        let m = self.m;
        let slot = self.stack[position];
        let (b, inside, rows, row) = (self.bin(slot.at[0]), self.inside(slot.at[0]), m.setup.species, slot.species - 1);
        if inside {
            self.deposit(Tally::Phonon, Tally::Phonon3D, 1, b, lateral, slot.energy);
        }
        if !*counted {
            *counted = true;
            return;
        }
        if *popped {
            *popped = false;
            return;
        }
        if position != 1 {
            let below = &self.stack[position - 1];
            if below.species == slot.species && below.energy > m.elements[slot.species].ed {
                self.t.vacancies -= 1.0;
                self.t.replacements += 1.0;
                if inside {
                    self.add(Tally::Vacancy, row, rows, b, -1.0);
                    self.add(Tally::Vac3D, b, BINS, lateral, -1.0);
                    self.add(Tally::NoVac, b, BINS, 0, 1.0);
                    self.add(Tally::NoVac3D, b, BINS, lateral, 1.0);
                    self.deposit(Tally::Phonon, Tally::Phonon3D, 1, b, lateral, m.elements[slot.species].lattice);
                }
            }
        }
        self.t.interstitials += 1.0;
        if inside {
            self.add(Tally::Range, row, rows, b, 1.0);
        }
        if inside || position != 1 {
            self.add(Tally::Recoil3D, b, BINS, lateral, 1.0);
        }
    }

    /// Returns whether the atom left the target.
    fn surface(&mut self, position: usize, popped: bool) -> bool {
        let m = self.m;
        let slot = self.stack[position];
        let element = &m.elements[slot.species];
        let normal = slot.direction[0] * slot.direction[0] * slot.energy;
        let b = (normal * 10.0).clamp(1.0, 200.0).round_ties_even() as usize;
        self.add(Tally::Sputter, slot.species - 1, m.setup.species, b - 1, 1.0);
        if normal < element.surface {
            let slot = &mut self.stack[position];
            slot.direction[0] = -slot.direction[0];
            slot.at[0] = 1e-4;
            return false;
        }
        let part = f64::from(i32::from(popped));
        self.t.vacancies += part;
        self.t.displacements += part;
        self.t.sputtered[slot.species][0] += 1.0;
        self.t.sputtered[slot.species][1] += slot.energy - element.surface;
        if m.listed.sputtered {
            let p = particle(slot.energy, slot.at, slot.direction);
            self.t.events.push(Event::Sputtered(self.ion, element.z, p));
        }
        self.stack[position].energy = 0.0;
        true
    }

    fn cascade(&mut self, t: f64, species: usize, layer: usize, at: [f64; 3], direction: [f64; 4]) -> Result<()> {
        let m = self.m;
        let (rows, l1, total) = (m.setup.species, m.setup.layers[0].spacing, m.setup.total);
        let limit = m.setup.recoil_limit;
        let lateral = self.lateral(at[1]);
        let (mut counted, mut popped) = (false, false);
        let first = &mut self.stack[1];
        // As in TRIM a transfer below Ed keeps the energy left in the entry.
        *first = Slot { species, layer, energy: first.energy, at, direction };
        if t > m.elements[species].ed {
            counted = true;
            first.energy = (t - m.elements[species].lattice).max(0.0);
            self.t.vacancies += 1.0;
            self.t.displacements += 1.0;
            if self.inside(at[0]) {
                let b = self.bin(at[0]);
                self.add(Tally::Vacancy, 0, rows, b, 1.0);
                self.add(Tally::Vacancy, species - 1, rows, b, 1.0);
                self.add(Tally::Vac3D, b, BINS, lateral, 1.0);
                self.add(Tally::E2Recoil, 0, rows, b, -m.elements[species].lattice);
            }
        }
        let mut position = 1usize;
        'recoil: loop {
            let slot = &mut self.stack[position];
            let step = m.setup.layers[slot.layer].spacing;
            let root = m.root_spacing[slot.layer];
            for k in 0..3 {
                slot.at[k] += step * slot.direction[k];
            }
            let x = slot.at[0];
            if !(x > total || (x < 0.0 && self.surface(position, popped))) {
                let slot = self.stack[position];
                let depth = slot.at[0];
                let layer = m.setup.layer_of(depth);
                let e = slot.energy.max(LOWEST);
                let de = self.loss(slot.species, layer, step, root, e);
                let b = self.bin(depth);
                self.deposit(Tally::Ioniz, Tally::Ioniz3D, 1, b, lateral, de);
                if e < STOP_ENERGY {
                    self.stack[position].energy = e;
                    self.stop(position, lateral, &mut counted, &mut popped);
                } else {
                    let target = self.pick(layer);
                    let p_max = m.setup.layers[layer].p_max;
                    let mut p = self.rng.draw_fast().sqrt() * p_max;
                    let z = m.elements[slot.species].z;
                    if z < 21 && depth < 2.0 * l1 {
                        if z < 14 {
                            p *= self.rng.draw_fast();
                        } else {
                            let b = self.rng.draw_fast().sqrt() * p_max;
                            let a = b * self.rng.draw_fast().sqrt();
                            p = a + (b - a) * f64::from(z - 13) / 7.0;
                        }
                    }
                    let hit = self.collide(slot.species, target, e, p);
                    let (sin, cos) = sin_cos_turn(self.rng.draw_fast());
                    let recoil = turn([slot.direction[0], 0.0, 0.0, 0.0], (-sin, -cos), hit.recoil_sin, hit.recoil_cos);
                    self.stack[position] = Slot { species: target, layer, energy: hit.transfer, at: slot.at, direction: recoil };
                    position += 1;
                    if position as f64 > limit {
                        return Err(SUBSCRIPT);
                    }
                    if position >= self.stack.len() {
                        self.stack.resize(2 * position, Slot::default());
                    }
                    self.stack[position] = Slot {
                        species: slot.species,
                        layer,
                        energy: (e - hit.transfer - de).max(0.0),
                        at: slot.at,
                        direction: turn(slot.direction, (sin, cos), hit.sin, hit.cos),
                    };
                    if position as f64 > limit - 1.0 {
                        position -= 1;
                        self.t.stack_limit_reached = true;
                    }
                    if self.stack[position].energy >= STOP_ENERGY {
                        continue;
                    }
                    self.stop(position, lateral, &mut counted, &mut popped);
                }
            }
            loop {
                position -= 1;
                if position == 0 {
                    return Ok(());
                }
                popped = false;
                let slot = self.stack[position];
                let (e, depth, element) = (slot.energy, slot.at[0], &m.elements[slot.species]);
                let r = self.rng.draw_fast();
                if e < element.ed && depth > 9.0 * r * l1 {
                    if e > 0.0 && depth >= m.xmin && depth <= m.xmax {
                        let b = self.bin(depth);
                        self.deposit(Tally::Phonon, Tally::Phonon3D, 1, b, lateral, e);
                    }
                    continue;
                }
                if e >= element.ed {
                    self.t.vacancies += 1.0;
                    self.t.displacements += 1.0;
                    if self.inside(depth) {
                        let b = self.bin(depth);
                        self.add(Tally::Vacancy, slot.species - 1, rows, b, 1.0);
                        self.add(Tally::Vac3D, b, BINS, lateral, 1.0);
                    }
                    if depth > 2.0 * l1 {
                        self.stack[position].energy -= element.lattice;
                    }
                } else {
                    popped = true;
                }
                if self.stack[position].energy > STOP_ENERGY {
                    continue 'recoil;
                }
                self.stop(position, lateral, &mut counted, &mut popped);
            }
        }
    }

    /// Free flight path of the ion; see [`crate::engine`] for the edge rules.
    fn flight(&mut self, e: f64, x: f64, cx: f64, ly: usize) -> f64 {
        let (m, s) = (self.m, self.m.setup);
        let l = &s.layers[ly];
        if e == s.e0 && x < s.layers[0].spacing {
            self.edge = 2;
            return s.layers[0].spacing;
        }
        if m.mode == Mode::Monolayer {
            return l.spacing;
        }
        let root = (e * l.epsilon * l.gamma).sqrt();
        let p_max = l.screening / (root + root.sqrt() + 0.125 * exp(0.1 * ln(root)));
        let mut length = 1.0 / (PI * p_max * p_max * l.density);
        let mut end = x + length * cx;
        let slant = cx.abs();
        if s.layer_of(end) != ly {
            let distance = if cx >= 0.0 {
                s.bottom[ly] - x
            } else if ly == 0 {
                x
            } else {
                x - s.bottom[ly - 1]
            };
            let distance = distance.max(l.spacing);
            while length * slant > distance {
                length *= self.rng.draw_fast();
                let depth = length * slant;
                end = depth;
                if m.width > 3.0 * l.spacing {
                    if depth < m.width && x > 10.0 * l.spacing {
                        length = m.width.min(distance / slant.max(0.01));
                        break;
                    }
                } else if depth < l.spacing {
                    length = l.spacing;
                    break;
                }
            }
            self.edge = 2;
        }
        for near in [end < m.xmin || end > m.xmax, x < p_max && cx < 0.0] {
            if !near {
                continue;
            }
            let distance = if cx < 0.0 {
                x - m.xmin
            } else if m.xmax >= x {
                m.xmax - x
            } else {
                s.bottom[ly] - x
            };
            while length * slant > distance {
                length *= self.rng.draw_fast();
                if m.mode == Mode::Quick {
                    if length * slant < m.width {
                        length = m.width / slant;
                        break;
                    }
                } else if length * slant < l.spacing {
                    length = l.spacing;
                    break;
                }
            }
            if cx > 0.0 && length * cx > distance {
                length = (distance + l.density) / cx;
            }
            self.edge = 2;
        }
        if m.mode == Mode::Full {
            length = (self.rng.draw_fast() * length).max(l.spacing);
        } else if self.edge > 0 {
            length = (self.rng.draw_fast() * length).max(l.spacing);
            self.edge -= 1;
        }
        length
    }

    fn run_ion(&mut self, ion: i32) -> Result<()> {
        let (m, s) = (self.m, self.m.setup);
        self.ion = ion;
        self.edge = 0;
        let spacing = s.layers[0].spacing;
        let mut dir = m.beam;
        let mut at = [0.0, self.rng.draw_fast() * dir[1] * spacing, self.rng.draw_fast() * dir[2] * spacing];
        let mut e = s.e0;
        loop {
            let ly = s.layer_of(at[0]);
            let length = self.flight(e, at[0], dir[0], ly);
            let loss = self.loss(1, ly, length, length.sqrt(), e);
            // As in TRIM the cutoff comes last, so it also wins over a lower E0.
            e = (e - loss).min(s.e0).max(STOP_ENERGY);
            let from = at[0];
            for k in 0..3 {
                at[k] += length * dir[k];
            }
            if at[0] < 0.0 || at[0] > s.total {
                let transmitted = at[0] > 0.0;
                *(if transmitted { &mut self.t.transmitted } else { &mut self.t.backscattered }) += 1;
                if if transmitted { m.listed.transmitted } else { m.listed.back } {
                    self.t.events.push(Event::Exit(transmitted, ion, particle(e, at, dir)));
                }
                self.t.last_energy = e;
                return Ok(());
            }
            let ly = s.layer_of(at[0]);
            let species = self.pick(ly);
            let p = (self.rng.draw_fast() / (PI * length * s.layers[ly].density)).sqrt();
            let hit = self.collide(1, species, e, p);
            let (sin, cos) = sin_cos_turn(self.rng.draw_fast());
            dir = turn(dir, (sin, cos), hit.sin, hit.cos);
            let t = hit.transfer;
            e -= t;
            self.ion_path(from, at, loss, t, species);
            if m.xmin <= at[0] && at[0] <= m.xmax {
                if t < STOP_ENERGY {
                    let (b, lateral) = (self.bin(at[0]), self.lateral(at[1]));
                    self.deposit(Tally::Phonon, Tally::Phonon3D, 1, b, lateral, t);
                } else if m.mode == Mode::Quick {
                    self.kinchin_pease(species, ly, at, t);
                } else {
                    let recoil = turn(dir, (-sin, -cos), hit.recoil_sin, hit.recoil_cos);
                    // TRIM rewinds the generator after a cascade. That matters: a cascade
                    // started below Ed takes over the energy the last one left behind,
                    // which the shared numbers correlate with the transfer itself.
                    let start = self.rng;
                    self.cascade(t, species, ly, at, recoil)?;
                    self.rng = Rng { calls: self.rng.calls, ..start };
                }
            }
            if e <= STOP_ENERGY {
                break;
            }
        }
        self.t.last_energy = e;
        self.ion_stop(e, at, dir);
        Ok(())
    }

    fn ion_stop(&mut self, e: f64, at: [f64; 3], dir: [f64; 4]) {
        let m = self.m;
        let [x, y, z] = at;
        if m.listed.stopped {
            self.t.events.push(Event::Stopped(self.ion, particle(e, at, dir)));
        }
        let x2 = x * x;
        let (side, r2) = (y.abs(), y * y + z * z);
        let r = r2.sqrt();
        for (sum, v) in self.t.depth.iter_mut().zip([x, x2, x2 * x, x2 * x2]) {
            *sum += v;
        }
        for (sum, v) in self.t.lateral.iter_mut().zip([side, side * side, r, r2]) {
            *sum += v;
        }
        if self.inside(x) {
            let (b, lateral) = (self.bin(x), self.lateral(y));
            self.deposit(Tally::Phonon, Tally::Phonon3D, 0, b, lateral, e);
            self.add(Tally::Range, 0, m.setup.species, b, 1.0);
            self.add(Tally::Range3D, b, BINS, lateral, 1.0);
            for (sums, v) in [(&mut self.t.yz_range, [side, side * side]), (&mut self.t.yz_radial, [r, r2])] {
                sums[2 * b] += v[0];
                sums[2 * b + 1] += v[1];
            }
        }
    }
}

fn particle(e: f64, at: [f64; 3], dir: [f64; 4]) -> Particle {
    let [x, y, z] = at.map(Num::R8);
    Particle { e: Num::R8(e), x, y, z, cosines: [dir[0], dir[1], dir[2]] }
}

/// Ions `first..=last` of block `k`.
fn block(m: &Model, seed: Rng, k: usize, first: i32, last: i32) -> Result<Totals> {
    let mut w = Worker {
        m,
        rng: seed.skip(k as u64 * STRIDE),
        t: Totals::new(m.setup.species),
        stack: vec![Slot::default(); 1024],
        edge: 0,
        ion: 0,
    };
    for ion in first..=last {
        w.run_ion(ion)?;
    }
    w.t.random_numbers = w.rng.calls;
    Ok(w.t)
}

/// Run all blocks on `threads` threads and hand them to `each` in order.
fn blocks(m: &Model, seed: Rng, ions: i32, threads: usize, mut each: impl FnMut(Totals) -> Result<()>) -> Result<()> {
    let size = ((ions - 1) / BLOCKS + 1).max(MIN_BLOCK);
    let count = ((ions - 1) / size + 1) as usize;
    let (next, stop) = (AtomicUsize::new(0), AtomicBool::new(false));
    let (send, receive) = mpsc::channel();
    std::thread::scope(|scope| {
        for _ in 0..threads.clamp(1, count) {
            let (send, next, stop) = (send.clone(), &next, &stop);
            scope.spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    let k = next.fetch_add(1, Ordering::Relaxed);
                    if k >= count {
                        break;
                    }
                    let first = k as i32 * size + 1;
                    let last = (i64::from(first) + i64::from(size) - 1).min(ions.into()) as i32;
                    if send.send((k, block(m, seed, k, first, last))).is_err() {
                        break;
                    }
                }
            });
        }
        drop(send);
        let mut waiting = BTreeMap::new();
        let mut due = 0;
        let mut take = || -> Result<()> {
            for (k, totals) in &receive {
                waiting.insert(k, totals);
                while let Some(totals) = waiting.remove(&due) {
                    each(totals?)?;
                    due += 1;
                }
            }
            Ok(())
        };
        let result = take();
        stop.store(true, Ordering::Relaxed);
        result
    })
}

/// Calculate `trim_in` with the fast mode and write TRIM's files.
///
/// Calculation types 1 to 3 are supported. The lists of single collisions
/// (COLLISON.txt, EXYZ.txt) and `SRIM Restore` belong to strict runs and are
/// not written.
pub fn run_fast(trim_in: impl AsRef<Path>, output_dir: impl AsRef<Path>, options: &Options, threads: usize) -> Result<Summary> {
    let output_dir = output_dir.as_ref();
    let mut input = TrimInput::parse(&read(trim_in.as_ref())?)?;
    if !matches!(input.cascade, 1..=3) {
        return Err(TrimError::input("the fast mode covers calculation types 1, 2 and 3"));
    }
    if options.cascade_file.is_some() {
        return Err(TrimError::input("the cascade file question belongs to calculation types 6 and 8"));
    }
    input.file_collisions = 0;
    input.file_exyz = 0.into();
    let ions = ion_count(input.number_ions)?;
    let setup = options.setup(&input, None)?;
    if setup.bin_width.v().is_nan() || setup.bin_width.v() <= 0.0 {
        return Err(TrimError::input("the plot window must have a positive width"));
    }
    let listed = Listed {
        stopped: input.file_ranges == 1,
        back: input.file_backscatt == 1,
        transmitted: input.file_transmit == 1,
        sputtered: input.file_sputtered == 1,
    };
    let model = Model::new(&setup, listed)?;
    prepare_directory(output_dir)?;
    let out = Output::new(output_dir, &input, &setup, options.date, None, false)?;
    let mut events = Events::new(&setup, out, 0);
    let mut totals = Totals::new(setup.species);
    let mut result = events.out.start(&input, &setup);
    if result.is_ok() {
        result = blocks(&model, Rng::new(input.seed1, input.seed2), ions, threads, |block| {
            totals.merge(&block);
            for event in block.events {
                match event {
                    Event::Stopped(ion, p) => events.out.range(ion, &p)?,
                    Event::Exit(transmitted, ion, p) => events.out.exit(transmitted, ion, &p)?,
                    Event::Sputtered(ion, z, p) => events.out.sputtered(ion, z, &p)?,
                }
            }
            Ok(())
        });
    }
    events.out.finish()?;
    result?;
    totals.store(&mut events, model.inverse);
    let averages = events.statistics(Num::Int(ions.into()))?;
    let state = distributions(&input, &events, &averages, ions, Num::R8(totals.last_energy), None)?;
    state.write_all(output_dir)?;
    if options.write_3d {
        output3d::write(&state, output_dir)?;
    }
    Ok(summary(&events, &averages, ions, totals.random_numbers, 0, totals.stack_limit_reached))
}
