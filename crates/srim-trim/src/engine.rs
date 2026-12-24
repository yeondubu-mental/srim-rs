//! The strict Monte Carlo loop of TRIM: one ion after another, with every
//! number rounded and stored as the original does.

use crate::dat::{Field, Row};
use crate::error::{Result, TrimError, INVALID_NULL, SUBSCRIPT, TYPE_MISMATCH};
use crate::num::{to_single, Num};
use crate::output::Particle;
use crate::rng::Rng;
use crate::setup::{Mode, Setup, PI, STOP_ENERGY};
use crate::tally::{Events, Slot, State};
use srim_x87::client::new_direction;
use srim_x87::helper::{self, LossInput};
use srim_x87::raw::{add, div, mul, sqrt, sub};

/// How the last ion ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fate {
    Stopped,
    Backscattered,
    Transmitted,
}

/// The ion as TDATA.sav records it: energy, x, y, z, direction cosines and
/// the depth before the last flight.
#[derive(Debug, Clone, Copy)]
pub struct Final {
    pub e: Num,
    pub at: [Num; 3],
    pub direction: [f64; 4],
    pub previous_x: Option<Num>,
    pub fate: Fate,
}

pub struct Engine<'a> {
    pub setup: &'a Setup,
    pub rng: Rng,
    pub events: Events,
    /// Stopping tables by projectile, layer and energy.
    tables: Vec<f64>,
    beam: [f64; 4],
    /// Recoil stack from position 1.
    stack: Vec<Slot>,
    stack_bound: f64,
    /// The recoil stack was full at least once; TRIM drops the excess.
    pub stack_limit_reached: bool,
    /// Pending random flight paths after a surface or layer edge.
    edge: i32,
    recoil_energy: Option<Num>,
    exyz_interval: f64,
    previous_x: Option<Num>,
    /// Layer in which the last ion ended.
    last_layer: Option<usize>,
    pub last: Option<Final>,
}

/// Special starts of ions from TRIM.DAT.
#[derive(Debug, Clone, Copy, Default)]
pub struct Start {
    /// The only "ion" of an empty TRIM.DAT.
    pub first_eof: bool,
    /// sin x of the saved ion that a resumed run repeats at the end of the file.
    pub replay_sine: Option<f64>,
    /// A rejected last row ([`crate::dat::Selection::rejected_last`]).
    pub rejected: bool,
    /// Number of the row in TRIM.DAT, rejected ones included.
    pub dat_row: i32,
}

/// Position and direction of the running ion.
struct Ion {
    e: f64,
    at: [f64; 3],
    dir: [f64; 4],
    null: [bool; 3],
    layer: usize,
    /// Start depth with its type, until the first flight.
    start_x: Option<(Num, bool)>,
}

impl<'a> Engine<'a> {
    pub fn new(setup: &'a Setup, rng: Rng, events: Events, exyz_interval: f64) -> Result<Self> {
        let tables = events.arrays.stopping.iter().map(|v| v.as_f64()).collect();
        Ok(Engine {
            setup,
            rng,
            events,
            tables,
            beam: setup.beam()?,
            stack: vec![Slot::default(); 1024],
            stack_bound: setup.recoil_limit.round_ties_even(),
            stack_limit_reached: false,
            edge: 0,
            recoil_energy: None,
            exyz_interval,
            previous_x: None,
            last_layer: None,
            last: None,
        })
    }

    /// 0x45d4e0. `species` from 1; returns the loss, the straggling part and
    /// whether the loss was cut to the energy.
    #[inline(always)]
    fn loss(&mut self, species: usize, layer: usize, length: f64, energy: f64) -> Result<helper::Loss> {
        let s = self.setup;
        let index = helper::bin(energy, s.step)? as usize;
        let at = ((species - 1) * s.layers.len() + layer) * 1000 + index;
        let (xl, xl1) = s.edges[index - 1];
        let l = &s.layers[layer];
        Ok(helper::loss(&LossInput {
            energy,
            length,
            mass: s.mass[species],
            step: s.step,
            index: index as i32,
            s0: self.tables[at - 1],
            s1: self.tables[at],
            xl,
            xl1,
            p754: l.slope,
            p758: l.limit,
            random: self.rng.draw(),
            mass_is_single: species == 1,
            energy_is_single: species > 1,
            relativistic_no_sqrt: true,
        })?)
    }

    /// 0x45f7c0: target element of a collision.
    #[inline(always)]
    fn pick(&mut self, layer: usize) -> usize {
        let mut r = self.rng.draw();
        let c = &self.setup.fractions[layer];
        for (j, c) in c.iter().enumerate().skip(2) {
            r = sub(r, *c);
            if r < 0.0 {
                return j;
            }
        }
        self.setup.species
    }

    #[inline(always)]
    fn collide(&mut self, a: usize, b: usize, energy: f64, impact: f64) -> Result<helper::Collision> {
        let p = &self.setup.pairs[a][b];
        Ok(helper::magic(energy, impact, p.epsilon, p.screening, p.mu, p.gamma, self.rng.draw())?)
    }

    fn slot(&mut self, position: f64) -> Result<usize> {
        // VB rounds the position to a Long at every array access.
        let slot = position.round_ties_even();
        if !(1.0..=self.stack_bound).contains(&slot) {
            return Err(SUBSCRIPT);
        }
        let slot = slot as usize;
        if slot >= self.stack.len() {
            self.stack.resize(2 * slot, Slot::default());
        }
        Ok(slot)
    }

    /// 0x457970 with TRIM's two flags: `counted` starts false after a transfer
    /// below Ed, `popped` marks an atom taken from the stack below Ed.
    fn stop(&mut self, position: f64, s: usize, counted: &mut bool, popped: &mut bool) -> Result<()> {
        let full = *counted && !*popped;
        if *counted {
            *popped = false;
        }
        *counted = true;
        let previous = if full && (position != s as f64 || s != 1) { Some(self.slot(position - 1.0)?) } else { None };
        self.events.recoil_stop(&self.stack, s, previous, full)
    }

    /// STARTRECOIL to CASCADE_END. `direction` is that of the first recoil.
    fn cascade(&mut self, transfer: Num, species: usize, layer: usize, at: [f64; 3], x_text: bool, direction: [f64; 4]) -> Result<()> {
        let setup = self.setup;
        let start = self.rng;
        let t = transfer.v();
        let first = &mut self.stack[1];
        first.species = species as u32;
        first.layer = layer as u32;
        first.direction = direction.map(|v| v as f32);
        first.at = at.map(|v| v as f32);
        let (mut counted, mut popped) = (false, false);
        self.events.set_cascade_line();
        // A Null energy keeps the energy a former cascade left in the entry.
        if transfer > setup.ed[species] {
            counted = true;
            let e = sub(t, setup.lattice[species].v());
            first.energy = if e > 0.0 { e as f32 } else { 0.0 };
            self.events.first_vacancy(species, first.at[0], x_text);
            if self.events.collisions == 2 {
                self.events.cascade_start(species, transfer, &self.stack[1])?;
            }
        }
        let l1 = setup.layers[0].spacing;
        let ceiling = setup.recoil_limit - 1.0;
        let (mut position, mut s) = (1.0f64, 1usize);
        'recoil: loop {
            let slot = &mut self.stack[s];
            let sp = slot.species as usize;
            let step = setup.layers[slot.layer as usize].spacing;
            for k in 0..3 {
                // 0x435dce: VarMul and VarAdd each store before the R4 conversion.
                slot.at[k] = add(f64::from(slot.at[k]), mul(step, f64::from(slot.direction[k]))) as f32;
            }
            let x = f64::from(slot.at[0]);
            let layer = setup.recoil_layer(slot.at[0]);
            let mut left = layer.is_none();
            if x < 0.0 {
                let c = f64::from(slot.direction[0]);
                let normal = mul(c * c, f64::from(slot.energy));
                self.events.surface_recoil(slot, normal, popped)?;
                if normal < setup.surface[sp].v() {
                    slot.direction[0] = -slot.direction[0];
                    slot.at[0] = 1e-4;
                } else {
                    slot.energy = 0.0;
                    left = true;
                }
            }
            if let (Some(layer), false) = (layer, left) {
                let slot = self.stack[s];
                let depth = f64::from(slot.at[0]);
                // The 0.001 eV floor is written back into the Single energy.
                let energy = if slot.energy < 0.001 { 0.001f32 } else { slot.energy };
                self.stack[s].energy = energy;
                let e = f64::from(energy);
                let loss = self.loss(sp, layer, step, e)?;
                let de = loss.energy_loss;
                self.events.recoil_loss(slot.at[0], if loss.capped { Num::F32(de as f32) } else { Num::R8(de) });
                if e < STOP_ENERGY {
                    self.stop(position, s, &mut counted, &mut popped)?;
                } else {
                    let target = self.pick(layer);
                    self.events.atom = target;
                    let p_max = setup.layers[layer].p_max;
                    let mut p = mul(sqrt(self.rng.draw()), p_max);
                    let z = setup.z[sp];
                    if z < 21 && depth < to_single(2.0 * l1) {
                        // Light recoils near the surface get smaller impact parameters.
                        if z < 14 {
                            p = mul(p, self.rng.draw());
                        } else {
                            let b = mul(sqrt(self.rng.draw()), p_max);
                            let a = mul(b, sqrt(self.rng.draw()));
                            p = add(a, div(mul(sub(b, a), f64::from(z - 13)), 7.0));
                        }
                    }
                    let hit = self.collide(sp, target, e, p)?;
                    position += 1.0;
                    let j = self.slot(position)?;
                    let old = slot.direction.map(f64::from);
                    let rest = sub(f64::from(sub(e, hit.transfer) as f32), de) as f32;
                    let direction = new_direction([old[0], old[1], old[2], old[3], hit.phi, hit.psi], true)?;
                    self.stack[j] = Slot {
                        species: slot.species,
                        layer: layer as u32,
                        direction: direction.map(|v| v as f32),
                        energy: if rest < 0.0 { 0.0 } else { rest },
                        at: slot.at,
                    };
                    let direction = new_direction([old[0], old[1], old[2], 0.0, hit.phi_recoil, hit.psi_recoil], false)?;
                    self.stack[s] = Slot {
                        species: target as u32,
                        layer: layer as u32,
                        direction: direction.map(|v| v as f32),
                        energy: hit.transfer as f32,
                        at: slot.at,
                    };
                    s = j;
                    if position > ceiling {
                        position = ceiling;
                        self.stack_limit_reached = true;
                        s = self.slot(position)?;
                    }
                    if f64::from(self.stack[s].energy) >= STOP_ENERGY {
                        continue;
                    }
                    self.stop(position, s, &mut counted, &mut popped)?;
                }
            }
            // NEXTRECOIL
            loop {
                position -= 1.0;
                if position <= 0.0 {
                    if setup.mode.number() < 4 {
                        self.rng = Rng { calls: self.rng.calls, ..start };
                    }
                    return Ok(());
                }
                popped = false;
                s = self.slot(position)?;
                let slot = self.stack[s];
                let sp = slot.species as usize;
                let (e, depth) = (f64::from(slot.energy), f64::from(slot.at[0]));
                let ed = to_single(setup.ed[sp].v());
                let r = self.rng.draw();
                if e < ed && depth > to_single(mul(9.0, mul(r, l1))) {
                    self.events.recoil_stays(&slot);
                    continue;
                }
                if e >= ed {
                    self.events.vacancy(&self.stack, s)?;
                    if depth > to_single(2.0 * l1) {
                        self.stack[s].energy = sub(e, setup.lattice[sp].v()) as f32;
                    }
                } else {
                    popped = true;
                }
                if f64::from(self.stack[s].energy) > STOP_ENERGY {
                    continue 'recoil;
                }
                self.stop(position, s, &mut counted, &mut popped)?;
            }
        }
    }

    /// 0x44ab60: free flight path of the ion.
    fn flight(&mut self, ion: &Ion) -> Result<f64> {
        let s = self.setup;
        let (x, cx, ly) = (ion.at[0], ion.dir[0], ion.layer);
        let l = &s.layers[ly];
        if !ion.null[0] && ion.e == s.e0 && x < s.layers[0].spacing {
            self.edge = 2;
            return Ok(s.layers[0].spacing);
        }
        if s.mode.is_monolayer() {
            return Ok(l.spacing);
        }
        // 0x44b618 and 0x44b963 compare Variants: an Integer plot span
        // makes the width a Single, even though the flight is a Double.
        let width = s.bin_width;
        let (xmin, xmax) = (s.xmin.v(), s.xmax.v());
        let spacing = l.spacing;
        let [_, _, p_max, mut length] = helper::flight([ion.e, l.epsilon, l.gamma, l.screening, l.density, PI])?;
        let mut end = add(x, mul(length, cx));
        if s.layer_of(end) != ly {
            // 0x44b330: shorten the path at a layer edge.
            let mut distance = if cx >= 0.0 {
                sub(s.bottom[ly], x)
            } else if ly == 0 {
                x
            } else {
                sub(x, s.bottom[ly - 1])
            };
            if distance < spacing {
                distance = spacing;
            }
            while mul(length, cx).abs() > distance {
                length = mul(length, self.rng.draw());
                let depth = mul(length, cx).abs();
                // The end depth becomes the depth tested last (0x4fde74); a break
                // below changes only the length.
                end = depth;
                if width > Num::R8(mul(3.0, spacing)) {
                    if Num::R8(depth) < width && x > mul(10.0, spacing) {
                        let c = if cx.abs() < 0.01 { 0.01 } else { cx.abs() };
                        let to_edge = div(distance, c);
                        length = if Num::R8(to_edge) < width { to_edge } else { width.v() };
                        break;
                    }
                } else if depth < spacing {
                    length = spacing;
                    break;
                }
            }
            self.edge = 2;
        }
        // 0x44b7a0 is called from two places, so both tests can shorten the path.
        for near in [end < xmin || end > xmax, x < p_max && cx < 0.0] {
            if !near {
                continue;
            }
            let distance = if cx >= 0.0 {
                let d = sub(xmax, x);
                if d < 0.0 { sub(s.bottom[ly], x) } else { d }
            } else {
                sub(x, xmin)
            };
            // Xmin above Xmax: every path is longer than a negative distance and none is
            // shorter than a negative bin, the only way out of a quick run's loop.
            if distance < 0.0 && s.mode.is_quick() && width.v() <= 0.0 {
                return Err(TrimError::NonTermination);
            }
            while mul(length, cx).abs() > distance {
                length = mul(length, self.rng.draw());
                let depth = mul(length, cx).abs();
                if !s.mode.is_quick() {
                    if depth < spacing {
                        length = spacing;
                        break;
                    }
                } else if Num::R8(depth) < width {
                    length = div(width.v(), cx).abs();
                    break;
                }
            }
            if cx > 0.0 && mul(length, cx) > distance {
                length = div(add(distance, l.density), cx);
            }
            self.edge = 2;
        }
        if s.mode == Mode::Full || self.edge > 0 {
            let random = mul(self.rng.draw(), length);
            length = if spacing > random { spacing } else { random };
            if s.mode != Mode::Full {
                self.edge -= 1;
            }
        }
        Ok(length)
    }

    fn state(ion: &Ion) -> State {
        let at = |k: usize| if ion.null[k] { Num::Null } else { Num::R8(ion.at[k]) };
        let [cx, cy, cz, _] = ion.dir;
        State { p: Particle { e: Num::R8(ion.e), x: at(0), y: at(1), z: at(2), cosines: [cx, cy, cz] }, layer: ion.layer }
    }

    /// An ion entering at the surface.
    fn beam_ion(&mut self) -> Ion {
        let spacing = self.setup.layers[0].spacing;
        let [_, cy, cz, _] = self.beam;
        let y = mul(self.rng.draw(), mul(cy, spacing));
        let z = mul(self.rng.draw(), mul(cz, spacing));
        self.edge = 0;
        Ion {
            e: self.setup.e0,
            at: [0.0, y, z],
            dir: self.beam,
            null: [false; 3],
            layer: 0,
            start_x: Some((Num::R8(0.0), false)),
        }
    }

    /// Checked cos x of a row and the sine that belongs to it.
    fn row_axis(row: &Row, start: Start) -> Result<(f64, f64)> {
        let cx = match row[5] {
            Field::Null => return Err(INVALID_NULL),
            Field::Text => return Err(TYPE_MISMATCH),
            f => f.num().map_or(0.0, Num::v),
        };
        let sine = match start {
            Start { first_eof: true, .. } => 0.0,
            Start { replay_sine: Some(s), .. } => s,
            _ => sqrt(sub(1.0, mul(cx, cx)).abs()),
        };
        Ok((cx, sine))
    }

    /// 0x449c10: an ion from TRIM.DAT.
    fn dat_ion(&mut self, row: &Row, start: Start) -> Result<Ion> {
        let (cx, sine) = Self::row_axis(row, start)?;
        let number = |k: usize| row[k].num().map(Num::v);
        let (x, cy, cz) = (number(2), number(6), number(7));
        let mut side = [number(3), number(4)];
        // Without an accepted row TRIM skips the steps from 0x44a2ab on.
        if !(start.first_eof || start.replay_sine.is_some() || start.rejected) {
            if x == Some(0.0) {
                self.edge = 0;
            }
            for (v, c) in side.iter_mut().zip([cy, cz]) {
                if *v == Some(0.0) {
                    let random = self.rng.draw();
                    *v = c.map(|c| mul(mul(self.setup.layers[0].spacing, c), random));
                }
            }
        }
        let e = number(1);
        let at = [x, side[0], side[1]].map(|v| v.unwrap_or(0.0));
        let layer = match (x, start.rejected) {
            // A rejected row keeps the layer of the ion before it until the first flight. Only
            // the first line in EXYZ.txt uses it; without an ion before, the index is 0.
            (_, true) if self.exyz_interval > 0.0 => self.last_layer.ok_or(SUBSCRIPT)?,
            (None, _) => self.setup.layers.len() - 1,
            _ => self.setup.layer_of(at[0]),
        };
        let ion = Ion {
            e: e.unwrap_or(0.0),
            at,
            dir: [cx, cy.unwrap_or(0.0), cz.unwrap_or(0.0), sine],
            null: [x.is_none(), side[0].is_none() || cy.is_none(), side[1].is_none() || cz.is_none()],
            layer,
            start_x: row[2].num().map(|v| (v, row[2].is_quoted())),
        };
        if e.is_none() { Err(INVALID_NULL) } else { Ok(ion) }
    }

    /// Follow an ion until it stops or leaves the target.
    fn transport(&mut self, ion: &mut Ion, start: Start) -> Result<Fate> {
        let s = self.setup;
        let interval = self.exyz_interval;
        // 0x449dc7: a row sets the bin above its energy, so the first test always writes
        // a line. At the end of the file no row is read and the bin is still 0.
        let no_row = start.first_eof || start.replay_sine.is_some();
        let mut bin = if no_row || interval <= 0.0 { 0.0 } else { div(ion.e, interval).floor() + 1.0 };
        let mut first_eof = start.first_eof;
        loop {
            if interval > 0.0 {
                let now = div(ion.e, interval).floor();
                if ion.e == s.e0 || now < bin {
                    // The probe spends a random number although only the mean is printed.
                    let probe = self.loss(1, ion.layer, 1.0, ion.e)?;
                    self.exyz(ion, sub(probe.energy_loss, probe.deviation))?;
                    bin = if ion.e == s.e0 { now - 1.0 } else { now };
                }
            }
            let place = |ion: &Ion| if ion.null[0] { s.layers.len() - 1 } else { s.layer_of(ion.at[0]) };
            ion.layer = place(ion);
            let length = self.flight(ion)?;
            let loss = self.loss(1, ion.layer, length, ion.e)?.energy_loss;
            ion.e = sub(ion.e, loss);
            if ion.e > s.e0 {
                ion.e = s.e0;
            }
            if ion.e < STOP_ENERGY {
                ion.e = STOP_ENERGY;
            }
            let (from, from_text) = ion.start_x.take().unwrap_or((Num::R8(ion.at[0]), false));
            self.previous_x = if first_eof { None } else { Some(from) };
            first_eof = false;
            let [cx, cy, cz, sine] = ion.dir;
            ion.at = helper::position(ion.at, length, [cx, cy, cz])?;
            ion.layer = place(ion);
            if !ion.null[0] {
                if ion.at[0] < 0.0 {
                    return Ok(Fate::Backscattered);
                }
                if ion.at[0] > s.total {
                    return Ok(Fate::Transmitted);
                }
            }
            let species = self.pick(ion.layer);
            self.events.atom = species;
            self.events.struck = species;
            let p = helper::impact(self.rng.draw(), PI, length, s.layers[ion.layer].density)?;
            let hit = self.collide(1, species, ion.e, p)?;
            let t = hit.transfer;
            self.recoil_energy = Some(Num::R8(t));
            ion.dir = new_direction([cx, cy, cz, sine, hit.phi, hit.psi], false)?;
            ion.e = sub(ion.e, t);
            if ion.null[0] {
                return Err(INVALID_NULL);
            }
            self.events.state = Self::state(ion);
            self.events.ion_path(from, from_text, loss, t, species);
            ion.at[0] = self.events.state.p.x.v();
            let transfer = Num::R8(t);
            self.events.transfer = transfer;
            if s.xmin.v() <= ion.at[0] && ion.at[0] <= s.xmax.v() {
                if t < STOP_ENERGY {
                    self.events.phonon(transfer);
                } else if s.mode.is_quick() {
                    self.events.kinchin_pease(species, transfer)?;
                } else {
                    // The recoil turns from the ion's new direction; type 7 starts it along that direction.
                    let [cx, cy, cz, sine] = ion.dir;
                    let direction = if s.mode == Mode::DatMonolayer {
                        ion.dir
                    } else {
                        new_direction([cx, cy, cz, sine, hit.phi_recoil, hit.psi_recoil], false)?
                    };
                    self.cascade(transfer, species, ion.layer, ion.at, false, direction)?;
                }
            }
            self.list_collision(species, transfer)?;
            if ion.e <= STOP_ENERGY {
                return Ok(Fate::Stopped);
            }
        }
    }

    fn list_collision(&mut self, species: usize, transfer: Num) -> Result<()> {
        // A cascade leaves the element it hit last in the variable tested here.
        if self.events.collisions != 0 && transfer > self.setup.ed[self.events.atom] {
            self.events.collision(species, transfer)?;
        }
        Ok(())
    }

    /// 0x4444f0: an ion below the cutoff is listed with energy 0, which also clears
    /// the recoil energy; one with exactly the cutoff energy keeps its 1 eV.
    fn exyz(&mut self, ion: &Ion, stopping: f64) -> Result<()> {
        let below = ion.e < STOP_ENERGY;
        let kev = if below { 0.0 } else { div(ion.e, 1000.0) };
        self.events.out.exyz(self.events.ion, kev, ion.at.map(Num::R8), stopping, self.recoil_energy)?;
        if below {
            self.recoil_energy = Some(Num::Int(0));
        }
        Ok(())
    }

    /// Ion number `number`; `row` comes from TRIM.DAT.
    pub fn ion(&mut self, number: i32, row: Option<&Row>, start: Start) -> Result<()> {
        self.events.ion = number;
        self.events.dat_row = start.dat_row;
        if let Some(row) = row.filter(|_| self.setup.mode.is_pka()) {
            return self.recoil(row, start);
        }
        let mut ion = match row {
            None => {
                self.recoil_energy = Some(Num::R8(0.0));
                self.beam_ion()
            }
            Some(row) => self.dat_ion(row, start)?,
        };
        let fate = self.transport(&mut ion, start)?;
        self.last_layer = Some(ion.layer);
        self.events.state = Self::state(&ion);
        if fate == Fate::Stopped {
            if ion.null[1] || ion.null[2] {
                self.events.out.range(number, &self.events.state.p)?;
                return Err(INVALID_NULL);
            }
            self.events.ion_stop(false)?;
        } else {
            self.events.ion_exit(fate == Fate::Transmitted)?;
        }
        if self.events.collisions != 0 {
            self.events.ion_summary()?;
        }
        if self.exyz_interval > 0.0 {
            self.exyz(&ion, 0.0)?;
        }
        self.last = Some(Final {
            e: Num::R8(ion.e),
            at: ion.at.map(Num::R8),
            direction: ion.dir,
            previous_x: self.previous_x,
            fate,
        });
        Ok(())
    }

    /// 0x449330: a recoil from TRIM.DAT, which stands in for the ion.
    fn recoil(&mut self, row: &Row, start: Start) -> Result<()> {
        let s = self.setup;
        let (cx, sine) = Self::row_axis(row, start)?;
        let quick = s.mode.is_quick();
        let transfer = row[1].num().unwrap_or(Num::Null);
        if !quick && (row[6] == Field::Text || row[7] == Field::Text) {
            return Err(TYPE_MISMATCH);
        }
        let missing = [3, 4, 6, 7].iter().any(|k| row[*k] == Field::Null);
        let below = transfer.v() < STOP_ENERGY;
        let Some(x) = row[2].num().filter(|_| quick || below || !missing) else { return Err(INVALID_NULL) };
        let z = row[0].num().ok_or(SUBSCRIPT)?.v();
        let species = (1..=s.species).find(|j| f64::from(s.z[*j]) == z).ok_or(SUBSCRIPT)?;
        let null = [row[3], row[4]].map(|f| f == Field::Null);
        let number = |k: usize| row[k].num().unwrap_or(Num::R8(0.0));
        let (y, zz) = (number(3), number(4));
        let direction = [cx, number(6).v(), number(7).v(), sine];
        self.recoil_energy = Some(transfer);
        let layer = s.layer_of(x.v());
        let or_null = |null: bool, v: Num| if null { Num::Null } else { v };
        // The ion energy is the Integer 0.
        let p = Particle {
            e: Num::Int(0),
            x,
            y: or_null(null[0], y),
            z: or_null(null[1], zz),
            cosines: [direction[0], direction[1], direction[2]],
        };
        self.events.state = State { p, layer };
        self.events.atom = species;
        self.events.struck = species;
        self.events.transfer = transfer;
        let x_text = row[2].is_quoted();
        if below {
            self.events.phonon(transfer);
        } else if quick {
            self.events.kinchin_pease(species, transfer)?;
        } else {
            self.cascade(transfer, species, layer, [x.v(), y.v(), zz.v()], x_text, direction)?;
        }
        self.list_collision(species, transfer)?;
        if null[0] || null[1] {
            self.events.out.range(self.events.ion, &p)?;
            return Err(INVALID_NULL);
        }
        self.events.ion_stop(x_text)?;
        if self.events.collisions != 0 {
            self.events.ion_summary()?;
        }
        if self.exyz_interval > 0.0 {
            self.events.out.exyz(self.events.ion, 0.0, [x, y, zz], 0.0, self.recoil_energy)?;
        }
        self.last = Some(Final { e: Num::Int(0), at: [x, y, zz], direction, previous_x: None, fate: Fate::Stopped });
        Ok(())
    }
}
