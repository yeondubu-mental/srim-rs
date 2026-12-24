//! Tally routines of TRIM and the events they write.
//!
//! Atom 1 is the ion, atoms 2.. are the target elements, bins are 1..=100.
//! Statements keep the order and types of the original stores.

use crate::error::{Result, BAD_FILE, DIVISION_BY_ZERO};
use crate::num::{add_to, power, Num};
use crate::output::{CollisionRow, Damage, EventFile, Output, Particle};
use crate::setup::Setup;
use srim_io::checkpoint::{RestoreArrays, Tally};
use srim_x87::{client, raw};

/// A recoil stack entry; every field but the indices is a VB Single.
#[derive(Debug, Clone, Copy, Default)]
pub struct Slot {
    /// 2.. for target atoms
    pub species: u32,
    pub layer: u32,
    pub direction: [f32; 4],
    pub energy: f32,
    pub at: [f32; 3],
}

/// The ion, or the recoil read from TRIM.DAT, at its last collision.
#[derive(Debug, Clone, Copy)]
pub struct State {
    pub p: Particle,
    pub layer: usize,
}

/// `Int` limited to a bin number. The type of a limited value is Integer.
#[inline(always)]
fn limit(b: f64) -> Num {
    if b < 1.0 {
        Num::Int(1)
    } else if b > 100.0 {
        Num::Int(100)
    } else {
        Num::R8(b)
    }
}

pub struct Events {
    pub out: Output,
    pub arrays: RestoreArrays,
    xmin: Num,
    xmax: Num,
    width: Num,
    /// 1 / bin width
    pub inverse: Num,
    ed: Vec<Num>,
    lattice: Vec<Num>,
    surface: Vec<Num>,
    z: Vec<i32>,
    kp: Vec<(f64, f64)>,
    step: f64,
    ratio: f64,
    /// Stopping tables read from a Restore directory hold R8 Variants.
    pub loaded_stopping: bool,
    quick: bool,
    /// Rows written to COLLISON.txt: 0 none, 1 ion collisions, 2 with recoils.
    pub collisions: i32,

    /// Sputtered atoms and energy by species.
    pub sputtered: Vec<Num>,
    pub sputtered_energy: Vec<Num>,
    pub vacancies: Num,
    pub displacements: Num,
    pub escaped: Num,
    pub interstitials: Num,
    pub replacements: Num,
    /// Sums of x to x^4, |y|, y², r and r² over the stopped ions.
    pub depth: [Num; 4],
    pub lateral: [Num; 4],
    pub backscattered: i32,
    pub transmitted: i32,

    pub ion: i32,
    /// Row of TRIM.DAT the ion or recoil comes from.
    pub dat_row: i32,
    pub state: State,
    /// Lateral bin of the recoil's start, used for the whole cascade.
    cascade_bin: usize,
    /// The element hit last, by the ion or a recoil.
    pub atom: usize,
    /// The element the ion hit last (0x4fd624).
    pub struck: usize,
    pub transfer: Num,
    /// Next line number of a cascade list; 1 before its heading or after a lone
    /// row 0, 0 outside.
    cascade_line: i32,
    /// The next listed recoil replaced an atom (0x4fd56c).
    replaced: bool,
    snapshot: Damage,
    ion_snapshot: Damage,
    sputter_snapshot: Num,
    transmit_snapshot: i32,
}

type Path = (Num, Num, Num, Num, Num, i64);

impl Events {
    pub fn new(setup: &Setup, out: Output, collisions: i32) -> Self {
        let elements = setup.species - 1;
        let tabled = setup.stopping.projectiles();
        let mut arrays = RestoreArrays::new(elements, setup.layers.len(), tabled);
        arrays.stopping = setup.stopping.to_variants();
        let inverse = match setup.bin_width {
            Num::F32(w) => Num::F32((1.0 / f64::from(w)) as f32),
            w => Num::R8(raw::div(1.0, w.v())),
        };
        let zero = Num::R8(0.0);
        let nowhere = Particle { e: zero, x: zero, y: zero, z: zero, cosines: [0.0; 3] };
        Events {
            out,
            arrays,
            xmin: setup.xmin,
            xmax: setup.xmax,
            width: setup.bin_width,
            inverse,
            ed: setup.ed.clone(),
            lattice: setup.lattice.clone(),
            surface: setup.surface.clone(),
            z: setup.z.clone(),
            kp: setup.layers.iter().map(|l| (l.kp_epsilon, l.kp_k)).collect(),
            step: setup.step,
            ratio: setup.ratio,
            loaded_stopping: false,
            quick: setup.mode.is_quick(),
            collisions,
            sputtered: vec![Num::Int(0); setup.species + 1],
            sputtered_energy: vec![Num::Int(0); setup.species + 1],
            vacancies: zero,
            displacements: zero,
            escaped: zero,
            interstitials: zero,
            replacements: zero,
            depth: [zero; 4],
            lateral: [zero; 4],
            backscattered: 0,
            transmitted: 0,
            ion: 0,
            dat_row: 0,
            state: State { p: nowhere, layer: 0 },
            cascade_bin: 1,
            atom: 1,
            struck: 1,
            transfer: Num::Null,
            cascade_line: 0,
            replaced: false,
            snapshot: [zero; 4],
            ion_snapshot: [zero; 4],
            sputter_snapshot: zero,
            transmit_snapshot: 0,
        }
    }

    /// Continue the damage counts of a saved run.
    pub fn restart_counts(&mut self) {
        self.snapshot = self.damage();
        self.ion_snapshot = self.snapshot;
    }

    #[inline(always)]
    fn bin(&self, x: Num) -> Num {
        limit(raw::floor(((x - self.xmin) / self.width).v()) + 1.0)
    }

    #[inline(always)]
    fn index(&self, x: Num) -> usize {
        self.bin(x).v() as usize
    }

    #[inline(always)]
    fn lateral_index(&self, y: Num) -> usize {
        if y.is_null() {
            return 1;
        }
        limit(raw::floor((y / self.width).v()) + 50.0).v() as usize
    }

    /// `tally(i, j) += v`
    #[inline(always)]
    fn add(&mut self, tally: Tally, i: usize, j: usize, v: Num) {
        let rows = match tally {
            Tally::Range | Tally::Vacancy | Tally::E2Recoil | Tally::Sputter => self.arrays.elements + 1,
            Tally::Ioniz | Tally::Phonon => 2,
            _ => 100,
        };
        add_to(&mut self.arrays.tallies[tally as usize][i - 1 + rows * (j - 1)], v);
    }

    /// `Xmin < x < Xmax`
    #[inline(always)]
    fn inside(&self, x: Num) -> bool {
        x > self.xmin && x < self.xmax
    }

    /// 0x45e0f0: bins of both ends of the path from `x1` to the ion, the
    /// fractions of the path in the first, last and every middle bin, and the
    /// direction. Moves the ion by 0.01 Å when the path has no length.
    fn fractions(&mut self, x1: Num, x1_text: bool) -> Path {
        let (xmin, xmax, width) = (self.xmin, self.xmax, self.width);
        let mut x2 = self.state.p.x;
        let (zero, one) = (Num::Int(0), Num::Int(1));
        let mut w = one;
        let (b1, b2) = (self.bin(x1), self.bin(x2));
        // A String compares above every number, but still subtracts as one.
        let below = !x1_text && x1 < xmin;
        let above = x1_text || x1 > xmax;
        let step = if !x1_text && x2 >= x1 { 1 } else { -1 };
        if (below && x2 < xmin) || (above && x2 > xmax) {
            return (b1, b2, zero, zero, zero, step);
        }
        if !x1_text && x1 > xmin && x1 < xmax && x2 > xmin && x2 < xmax && b1 == b2 {
            return (b1, b2, w, zero, zero, step);
        }
        if !x1_text && x1 == x2 {
            x2 = x1 + Num::R8(0.01);
            self.state.p.x = x2;
        }
        let length = (x2 - x1).abs();
        let (mut a, mut b) = (x1, x2);
        if below {
            w = w - (one * (xmin - x1)) / length;
            a = xmin;
        }
        if above {
            w = w - (one * (x1 - xmax)) / length;
            a = xmax;
        }
        if x2 < xmin {
            w = w - (one * (xmin - x2)) / length;
            b = xmin;
        }
        if x2 > xmax {
            w = w - (one * (x2 - xmax)) / length;
            b = xmax;
        }
        let mut length = (b - a).abs();
        if length.v() == 0.0 {
            length = one;
        }
        let (mut first, mut last) = if step == 1 {
            ((xmin + width * b1) - a, b - (xmin + width * (b2 - one)))
        } else {
            ((a - xmin) - width * (b1 - one), (xmin + width * b2) - b)
        };
        if b1 == b2 {
            last = (b - a).abs();
            first = zero;
        }
        let f1 = (w * first) / length;
        let f2 = (w * last) / length;
        let bins = (b1 - b2).abs();
        let middle = if bins.v() > 1.0 { ((w - f2) - f1) / (bins - one) } else { zero };
        (b1, b2, f1, f2, middle, step)
    }

    /// 0x44d4e0: energy deposited along the ion's last flight, which began at `x1`.
    pub fn ion_path(&mut self, x1: Num, x1_text: bool, loss: f64, transfer: f64, species: usize) {
        let x = self.state.p.x;
        if (!x1_text && x1 < self.xmin && x < self.xmin) || ((x1_text || x1 > self.xmax) && x > self.xmax) {
            return;
        }
        let path = self.fractions(x1, x1_text);
        let v = Num::R8(loss) * self.inverse;
        self.spread(path, v, &[(Tally::Ioniz, 1)], Some(Tally::Ioniz3D));
        let w = Num::R8(transfer) * self.inverse;
        if Num::R8(transfer) >= self.ed[species] {
            let row = if self.quick { 2 } else { species };
            self.spread(path, w, &[(Tally::E2Recoil, 1), (Tally::E2Recoil, row)], None);
        } else {
            self.spread(path, w, &[(Tally::Phonon, 1)], Some(Tally::Phonon3D));
        }
    }

    /// Share `v` over the bins of a path in the given tally rows and lateral grid.
    fn spread(&mut self, (b1, b2, f1, f2, middle, step): Path, v: Num, rows: &[(Tally, usize)], grid: Option<Tally>) {
        let (b1, b2) = (b1.v() as i64, b2.v() as i64);
        let lateral = self.lateral_index(self.state.p.y);
        let mut put = |bin: i64, part: Num| {
            for (tally, row) in rows {
                self.add(*tally, *row, bin as usize, part);
            }
            if let Some(grid) = grid {
                self.add(grid, bin as usize, lateral, part);
            }
        };
        put(b1, v * f1);
        put(b2, v * f2);
        if (b1 - b2).abs() > 1 {
            let part = v * middle;
            // A `For` loop: no bin lies between when a negative bin width or a depth in
            // quotes turns the bins against the direction.
            let mut i = b1 + step;
            while (b2 - i) * step > 0 {
                put(i, part);
                i += step;
            }
        }
    }

    /// `v` into row `row` of a depth tally and into its lateral grid.
    #[inline(always)]
    fn deposit(&mut self, tally: Tally, row: usize, grid: Tally, bin: usize, lateral: usize, v: Num) {
        self.add(tally, row, bin, v);
        self.add(grid, bin, lateral, v);
    }

    /// 0x4575e0: energy below the cutoff goes to the lattice.
    pub fn phonon(&mut self, transfer: Num) {
        let (b, lat) = (self.index(self.state.p.x), self.lateral_index(self.state.p.y));
        self.deposit(Tally::Phonon, 2, Tally::Phonon3D, b, lat, transfer * self.inverse);
    }

    /// 0x44bae0: Kinchin-Pease estimate of the damage of a recoil.
    pub fn kinchin_pease(&mut self, species: usize, transfer: Num) -> Result<()> {
        let inv = self.inverse;
        let (b, lat) = (self.index(self.state.p.x), self.lateral_index(self.state.p.y));
        if transfer.is_null() {
            // Every later test of the damage energy is Null, which VB takes as False.
            self.deposit(Tally::Ioniz, 2, Tally::Ioniz3D, b, lat, Num::Null);
            return Ok(());
        }
        const SIXTH: f64 = (1.0f64 / 6.0) as f32 as f64;
        let (epsilon, k) = self.kp[self.state.layer];
        let eps = Num::R8(epsilon) * transfer;
        let g = (eps + Num::R8(0.4) * power(eps, 0.75)?) + Num::R8(3.4) * power(eps, SIXTH)?;
        let nu = transfer / (Num::Int(1) + Num::R8(k) * g);
        self.deposit(Tally::Ioniz, 2, Tally::Ioniz3D, b, lat, (transfer - nu) * inv);
        let (ed, lattice) = (self.ed[species], self.lattice[species]);
        if nu < ed {
            self.deposit(Tally::Phonon, 2, Tally::Phonon3D, b, lat, nu * inv);
        } else if nu < Num::R8(2.5) * ed {
            self.vacancies = self.vacancies + inv;
            self.deposit(Tally::Vacancy, 1, Tally::Vac3D, b, lat, inv);
            self.add(Tally::E2Recoil, 1, b, -(lattice * inv));
            self.deposit(Tally::Phonon, 2, Tally::Phonon3D, b, lat, (nu - lattice) * inv);
        } else if nu.v() > 0.0 {
            // A recoil of the ion's own element from TRIM.DAT finds the ion's entry, whose Ed is 0.
            if ed.v() == 0.0 {
                return Err(DIVISION_BY_ZERO);
            }
            let nv = (Num::R8(0.8) * nu) / (Num::Int(2) * ed);
            self.vacancies = self.vacancies + inv * nv;
            self.deposit(Tally::Vacancy, 1, Tally::Vac3D, b, lat, inv);
            self.add(Tally::E2Recoil, 1, b, -(lattice * inv));
            self.add(Tally::Vacancy, 2, b, (nv - Num::Int(1)) * inv);
            self.deposit(Tally::Phonon, 2, Tally::Phonon3D, b, lat, (nu - nv * lattice) * inv);
        }
        Ok(())
    }

    /// STARTRECOIL: the ion displaced a target atom, now at depth `x`.
    pub fn first_vacancy(&mut self, species: usize, x: f32, ion_x_text: bool) {
        let inv = self.inverse;
        self.vacancies = self.vacancies + inv;
        self.displacements = self.displacements + inv;
        if !ion_x_text && self.inside(self.state.p.x) {
            let b = self.index(Num::F32(x));
            self.add(Tally::Vacancy, 1, b, inv);
            self.add(Tally::Vacancy, species, b, inv);
            self.add(Tally::Vac3D, b, self.cascade_bin, inv);
            self.add(Tally::E2Recoil, 1, b, -(self.lattice[species] * inv));
        }
    }

    /// The lateral bin of the ion holds for its whole cascade.
    pub fn set_cascade_line(&mut self) {
        self.cascade_bin = self.lateral_index(self.state.p.y);
    }

    /// 0x441ff0: normal energy of a recoil at the surface. `popped` is TRIM's
    /// flag for an atom taken from the stack below its displacement energy.
    pub fn surface_recoil(&mut self, slot: &Slot, normal: f64, popped: bool) -> Result<()> {
        let s = slot.species as usize;
        let b = raw::mul(normal, 10.0);
        let b = if b < 1.0 { 1 } else if b > 200.0 { 200 } else { b.round_ties_even() as usize };
        self.add(Tally::Sputter, s, b, Num::Int(1));
        if normal < self.surface[s].v() {
            return Ok(());
        }
        let part = Num::Int(popped.into()) * self.inverse;
        self.vacancies = self.vacancies + part;
        self.displacements = self.displacements + part;
        self.escaped = self.escaped + Num::Int(1);
        self.sputtered[s] = self.sputtered[s] + Num::Int(1);
        self.sputtered_energy[s] = (self.sputtered_energy[s] + Num::F32(slot.energy)) - self.surface[s];
        let p = Particle {
            e: Num::F32(slot.energy),
            x: Num::F32(slot.at[0]),
            y: Num::F32(slot.at[1]),
            z: Num::F32(slot.at[2]),
            cosines: [slot.direction[0], slot.direction[1], slot.direction[2]].map(f64::from),
        };
        self.out.sputtered(self.ion, self.z[s], &p)
    }

    /// 0x456370: electronic loss of a recoil; a capped loss is a Single.
    #[inline(always)]
    pub fn recoil_loss(&mut self, x: f32, loss: Num) {
        let b = self.index(Num::F32(x));
        self.deposit(Tally::Ioniz, 2, Tally::Ioniz3D, b, self.cascade_bin, loss * self.inverse);
    }

    /// 0x457970: a recoil stopped. `previous` is the entry below it on the stack.
    pub fn recoil_stop(&mut self, stack: &[Slot], s: usize, previous: Option<usize>, counted: bool) -> Result<()> {
        let (inv, slot) = (self.inverse, &stack[s]);
        let x = Num::F32(slot.at[0]);
        let b = self.index(x);
        let inside = self.inside(x);
        if inside {
            self.deposit(Tally::Phonon, 2, Tally::Phonon3D, b, self.cascade_bin, Num::F32(slot.energy) * inv);
        }
        if !counted {
            return Ok(());
        }
        if let Some(p) = previous.map(|p| &stack[p]) {
            if p.species == slot.species && Num::F32(p.energy) > self.ed[p.species as usize] {
                self.replacement(stack, s, b, inside)?;
            }
        }
        self.interstitials = self.interstitials + inv;
        if inside {
            self.add(Tally::Range, slot.species as usize, b, inv);
        }
        // The plot window is tested for this grid only at the first stack position.
        if inside || previous.is_some() {
            self.add(Tally::Recoil3D, b, self.cascade_bin, inv);
        }
        Ok(())
    }

    /// 0x459140
    fn replacement(&mut self, stack: &[Slot], at: usize, b: usize, inside: bool) -> Result<()> {
        let (inv, lat, s) = (self.inverse, self.cascade_bin, stack[at].species as usize);
        self.vacancies = self.vacancies - inv;
        self.replacements = self.replacements + inv;
        if inside {
            self.add(Tally::Vacancy, s, b, -inv);
            self.add(Tally::Vac3D, b, lat, -inv);
            self.add(Tally::NoVac, b, 1, inv);
            self.add(Tally::NoVac3D, b, lat, inv);
            self.deposit(Tally::Phonon, 2, Tally::Phonon3D, b, lat, self.lattice[s] * inv);
        }
        if self.collisions == 2 {
            self.replaced = true;
            return self.cascade_row(stack, at);
        }
        Ok(())
    }

    /// 0x459b70: an atom that stays at its site leaves its energy there.
    pub fn recoil_stays(&mut self, slot: &Slot) {
        let x = Num::F32(slot.at[0]);
        if slot.energy <= 0.0 || x < self.xmin || x > self.xmax {
            return;
        }
        let b = self.index(x);
        self.deposit(Tally::Phonon, 2, Tally::Phonon3D, b, self.cascade_bin, Num::F32(slot.energy) * self.inverse);
    }

    /// 0x458b90: an atom leaves its site.
    pub fn vacancy(&mut self, stack: &[Slot], s: usize) -> Result<()> {
        let (inv, slot) = (self.inverse, &stack[s]);
        self.vacancies = self.vacancies + inv;
        self.displacements = self.displacements + inv;
        let x = Num::F32(slot.at[0]);
        if self.inside(x) {
            let b = self.index(x);
            self.deposit(Tally::Vacancy, slot.species as usize, Tally::Vac3D, b, self.cascade_bin, inv);
        }
        if self.collisions == 2 { self.cascade_row(stack, s) } else { Ok(()) }
    }

    /// 0x456790: an ion came to rest.
    pub fn ion_stop(&mut self, x_text: bool) -> Result<()> {
        let p = self.state.p;
        self.out.range(self.ion, &p)?;
        let (x, side) = (p.x, p.y.abs());
        for (k, sum) in self.depth.iter_mut().enumerate() {
            *sum = *sum + if k == 0 { x } else { power(x, k as f64 + 1.0)? };
        }
        let side2 = power(side, 2.0)?;
        let r = Num::R8(client::sqrt(raw::sum_squares(p.y.v(), p.z.v()))?);
        let r2 = power(r, 2.0)?;
        for (sum, v) in self.lateral.iter_mut().zip([side, side2, r, r2]) {
            *sum = *sum + v;
        }
        if !x_text && self.inside(x) {
            let inv = self.inverse;
            let (b, lat) = (self.index(x), self.lateral_index(p.y));
            self.deposit(Tally::Phonon, 1, Tally::Phonon3D, b, lat, p.e * inv);
            self.add(Tally::Range, 1, b, inv);
            // Typed Double arrays (1..=2, 1..=100).
            let at = 2 * (b - 1);
            for (k, v) in [side, side2].into_iter().enumerate() {
                self.arrays.yz_range[at + k] = raw::add(self.arrays.yz_range[at + k], v.v());
            }
            for (k, v) in [r, r2].into_iter().enumerate() {
                self.arrays.yz_radial[at + k] = raw::add(self.arrays.yz_radial[at + k], v.v());
            }
            self.add(Tally::Range3D, b, lat, inv);
        }
        Ok(())
    }

    pub fn ion_exit(&mut self, transmitted: bool) -> Result<()> {
        *(if transmitted { &mut self.transmitted } else { &mut self.backscattered }) += 1;
        self.out.exit(transmitted, self.ion, &self.state.p)
    }

    // -------------------------------------------------------- COLLISON.txt

    fn damage(&self) -> Damage {
        [self.displacements, self.vacancies, self.interstitials, self.replacements]
    }

    /// Electronic stopping (eV/Å) of the ion as COLLISON.txt shows it.
    fn stopping_at(&self, e: Num) -> Result<Num> {
        let k = raw::floor((Num::R8(client::log(e.v())?) / Num::R8(self.step)).v()) + 1.0;
        let k = k.clamp(1.0, 999.0) as usize;
        let a = power(Num::R8(self.ratio), (k - 1) as f64)?;
        let b = Num::R8(self.ratio) * a;
        let cell = |i: usize| {
            let v = self.arrays.stopping[self.state.layer * 1000 + i];
            if self.loaded_stopping { Num::from_variant(v) } else { Num::R8(v.as_f64()) }
        };
        let (s0, s1) = (cell(k - 1), cell(k));
        Ok(s0 + ((s1 - s0) * (e - a)) / (b - a))
    }

    fn collision_fields(&self, species: usize, transfer: Num) -> Result<CollisionRow> {
        let e = transfer + self.state.p.e;
        Ok(CollisionRow {
            ion: self.ion,
            kev: e / Num::Int(1000),
            at: self.state.p,
            stopping: self.stopping_at(e)?,
            z: self.z[species],
            transfer,
        })
    }

    fn require_collision_file(&self) -> Result<()> {
        // A recoil run answered "No" leaves COLLISON.txt closed while full lists still write to it.
        if self.out.is_open(EventFile::Collison) { Ok(()) } else { Err(BAD_FILE) }
    }

    /// 0x446260: heading of a cascade. `first` is the stack entry of the first recoil.
    pub fn cascade_start(&mut self, species: usize, transfer: Num, first: &Slot) -> Result<()> {
        self.require_collision_file()?;
        self.cascade_line = 1;
        let row = self.collision_fields(species, transfer)?;
        self.out.cascade_start(&row, self.dat_row, self.z[first.species as usize], first.at.map(Num::F32))?;
        self.cascade_line = 2;
        Ok(())
    }

    fn cascade_row(&mut self, stack: &[Slot], s: usize) -> Result<()> {
        self.require_collision_file()?;
        if self.cascade_line == 1 {
            // A cascade that began below Ed reaches the heading on its second
            // listed recoil and prints the heading instead of this row. The jump
            // to 0x44760c leaves `replaced` set for the next row.
            return self.cascade_start(self.struck, self.transfer, &stack[1]);
        }
        let slot = &stack[s];
        self.out.cascade_row(
            self.cascade_line,
            self.z[slot.species as usize],
            Num::F32(slot.energy),
            slot.at.map(Num::F32),
            !std::mem::take(&mut self.replaced),
        )?;
        self.cascade_line += 1;
        Ok(())
    }

    /// 0x4452d0: line of an ion collision that displaced its target atom.
    pub fn collision(&mut self, species: usize, transfer: Num) -> Result<()> {
        self.require_collision_file()?;
        let now = self.damage();
        // No line if the collision added no vacancy or displacement.
        let added = |k: usize| (now[k] - self.snapshot[k]).v() > 0.0;
        if if self.quick { !added(1) } else { now[0].v() > 0.0 && !added(0) } {
            return Ok(());
        }
        let mut new = now;
        for (v, old) in new.iter_mut().zip(self.snapshot) {
            *v = (*v - old) / self.inverse;
        }
        let row = self.collision_fields(species, transfer)?;
        if self.quick {
            self.out.collision_quick(&row, new[1])?;
        } else if self.collisions == 1 {
            self.out.collision_counts(&row, &new)?;
        } else {
            // 0x4454e7: the rule closes a list only from its second line on.
            if self.cascade_line > 1 {
                self.out.cascade_end()?;
            }
            self.out.cascade_summary(transfer, &new)?;
        }
        if self.collisions == 2 {
            self.cascade_line = 0;
        }
        self.snapshot = now;
        Ok(())
    }

    /// 0x444a10: damage of the ion and the averages so far.
    pub fn ion_summary(&mut self) -> Result<()> {
        let n = Num::Int(self.ion.into());
        let mut this = self.snapshot;
        for (v, old) in this.iter_mut().zip(self.ion_snapshot) {
            *v = (*v - old) / self.inverse;
        }
        let average = self.snapshot.map(|c| (c / n) / self.inverse);
        let trans = |v: i32| Num::Int(v.into());
        self.out.ion_summary(
            self.ion,
            &this,
            &average,
            [self.escaped - self.sputter_snapshot, self.escaped / n],
            [trans(self.transmitted - self.transmit_snapshot), trans(self.transmitted) / n],
        )?;
        self.ion_snapshot = self.snapshot;
        self.sputter_snapshot = self.escaped;
        self.transmit_snapshot = self.transmitted;
        Ok(())
    }

    /// 0x45a200: running averages after `ions` ions.
    pub fn statistics(&self, ions: Num) -> Result<Statistics> {
        let mut out = Statistics { vacancies: Num::Int(0), mean: [Num::Int(0); 3], spread: [Num::Int(0); 3] };
        if ions.v() > 0.0 {
            out.vacancies = (self.vacancies * self.width) / ions;
        }
        let n = (ions - Num::Int(self.backscattered.into())) - Num::Int(self.transmitted.into());
        if n.v() > 0.0 {
            out.mean = [self.depth[0] / n, self.lateral[0] / n, self.lateral[2] / n];
        }
        if n.v() > 1.0 {
            let root = |v: Num| -> Result<Num> { Ok(Num::R8(client::sqrt(v.abs().v())?)) };
            out.spread = [
                root(self.depth[1] / n - power(out.mean[0], 2.0)?)?,
                root(self.lateral[1] / n)?,
                root(self.lateral[3] / n - power(out.mean[2], 2.0)?)?,
            ];
        }
        Ok(out)
    }
}

/// Vacancies per ion; projected, lateral and radial range and their straggling (Å).
#[derive(Debug, Clone, Copy)]
pub struct Statistics {
    pub vacancies: Num,
    pub mean: [Num; 3],
    pub spread: [Num; 3],
}
