//! TRIM.IN to the files of a finished calculation, and resumed calculations.

use crate::dat;
use crate::engine::{Engine, Fate, Start};
use crate::error::{Result, TrimError, INVALID_CALL, SUBSCRIPT};
use crate::num::Num;
use crate::output::{Output, Timestamp};
use crate::output3d;
use crate::rng::Rng;
use crate::setup::{DatSource, Setup, DEFAULT_RECOIL_LIMIT, STOP_ENERGY};
use crate::tally::Events;
use srim_io::checkpoint::{find_file, InputItem, RestoreArrays, Tally, Tdata, TdataElement, TdataLayer, TdataState, UiTail};
use srim_io::trim_output::{DistributionState, RunTotals};
use srim_io::trimin::{TrimInput, TrimSettings};
use srim_io::VbNum;
use srim_x87::raw::{add, div, mul, sub};
use std::path::Path;

/// Folder of the saved state inside the output directory.
pub const RESTORE_DIRECTORY: &str = "SRIM Restore";
/// Every text file a run can write, apart from the `*-3D.txt` files.
pub const OUTPUT_FILES: [&str; 15] = [
    "RANGE.txt", "RANGE_3D.txt", "VACANCY.txt", "NOVAC.txt", "IONIZ.txt", "PHONON.txt", "E2RECOIL.txt", "LATERAL.txt",
    "TDATA.txt", "BACKSCAT.txt", "TRANSMIT.txt", "TRIMOUT.txt", "SPUTTER.txt", "COLLISON.txt", "EXYZ.txt",
];
/// TRIM.DAT runs count towards this total until the file ends.
const DAT_TOTAL: i32 = 1_000_000;

/// Options of a calculation. The default is a strict run without questions.
#[derive(Debug, Clone)]
pub struct Options {
    /// Time printed in file headers.
    pub date: Timestamp,
    /// Answer to "Would you like a file of each Cascade?", which TRIM asks in
    /// calculation types 6 and 8. `None` follows TRIM.IN: yes if it asks for
    /// COLLISON.txt.
    pub cascade_file: Option<bool>,
    /// TRIM.cfg; the installed defaults otherwise.
    pub settings: Option<TrimSettings>,
    /// Also write the seven `*-3D.txt` files.
    pub write_3d: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options { date: Timestamp::now_utc(), cascade_file: None, settings: None, write_3d: false }
    }
}

/// Totals of a finished calculation. Lengths in Å.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Summary {
    pub ions: i32,
    pub backscattered: i32,
    pub transmitted: i32,
    pub sputtered: f64,
    pub vacancies_per_ion: f64,
    /// Full cascades only: displaced atoms and replacement collisions.
    pub displacements_per_ion: f64,
    pub replacements_per_ion: f64,
    /// Projected, lateral and radial range and their straggling.
    pub range: [f64; 3],
    pub straggling: [f64; 3],
    /// Random numbers drawn; numbers redrawn after a cascade count again.
    pub random_numbers: u64,
    /// Rows of TRIM.DAT that TRIM rejects with a message.
    pub omitted_rows: usize,
    pub stack_limit_reached: bool,
}

/// Rows the engine lists and whether COLLISON.txt is open, as 0, 1 or 2.
fn collision_levels(input: &TrimInput, answer: Option<bool>) -> Result<(i32, i32)> {
    let level = input.file_collisions;
    if !matches!(input.cascade, 6 | 8) {
        if answer.is_some() {
            return Err(TrimError::input("the cascade file question belongs to calculation types 6 and 8"));
        }
        return Ok((level, level));
    }
    Ok(if answer.unwrap_or(level > 0) {
        (level.max(1), level.max(1))
    } else {
        // Type 6 still lists cascades in a file that is not open: error 52.
        (if input.cascade == 6 && level == 2 { 2 } else { 0 }, 0)
    })
}

pub(crate) fn recoil_limit(settings: Option<&TrimSettings>) -> f64 {
    settings.map_or(DEFAULT_RECOIL_LIMIT, |s| s.recoil_limit.as_f64())
}

pub(crate) fn ion_count(v: VbNum) -> Result<i32> {
    let n = v.as_f64();
    if n >= 1.0 && n.fract() == 0.0 && n <= f64::from(i32::MAX) {
        Ok(n as i32)
    } else {
        Err(TrimError::input("the number of ions must be a positive whole number"))
    }
}

/// The TRIM.IN text and everything a save needs beside the engine.
struct Saver<'a> {
    input: &'a TrimInput,
    trimin: &'a [u8],
    settings: Option<&'a TrimSettings>,
    collision_open: i32,
    /// Tail lines and saved direction of a resumed run.
    resumed: Option<Resumed>,
    saves: u32,
}

struct Resumed {
    tail: UiTail,
    lowest_energy: VbNum,
    ed_min: VbNum,
    direction: [Option<InputItem>; 4],
    ion: [Option<InputItem>; 8],
    previous_x: Option<VbNum>,
    last_energy: f64,
}

fn number(v: Num) -> Option<InputItem> {
    v.print().map(InputItem::Number)
}

impl Saver<'_> {
    /// `SRIM Restore` after ion `current`.
    fn save(&mut self, directory: &Path, engine: &Engine, current: i32, total: i32, dat_cursor: i32) -> Result<()> {
        let (setup, events, input) = (engine.setup, &engine.events, self.input);
        std::fs::create_dir_all(directory)?;
        let mut tail = match &self.resumed {
            Some(r) => r.tail.clone(),
            None => {
                // A collision plot on the screen has already set the later colors.
                let drawn = (0..=4).contains(&input.plot_type);
                let mut tail = if self.saves == 0 && !drawn { UiTail::first_save() } else { UiTail::later_save() };
                if let Some(s) = self.settings {
                    tail.apply_settings(s)?;
                }
                tail
            }
        };
        if self.resumed.is_some() {
            tail.apply_resume()?;
        }
        tail.apply_plot_type(input.plot_type, self.resumed.is_none())?;
        // The plot axis calls Log(span - 1) before the last line and the arrays.
        let bad_axis = (setup.xmax - setup.xmin).v() <= 1.0;
        if bad_axis {
            tail.truncate_for_axis_error();
        }

        let mut ions = Num::Int(current.into());
        let (ion, previous_x) = match (&engine.last, &self.resumed) {
            (Some(last), resumed) => {
                let mut ion = [last.e, last.at[0], last.at[1], last.at[2]].map(number).to_vec();
                let mut previous = last.previous_x;
                match resumed {
                    // Recoils never set the ion direction.
                    Some(r) if setup.mode.is_pka() => ion.extend(r.direction.clone()),
                    None if setup.mode.is_pka() => {
                        ion.extend([const { None }; 4]);
                        previous = None;
                    }
                    _ => ion.extend(last.direction.map(|v| number(Num::R8(v)))),
                }
                let plot = if resumed.is_some() { 0 } else { input.plot_type };
                if (0..=4).contains(&plot) && last.fate == Fate::Stopped {
                    previous = Some(plot_x(setup, plot, last.at[0].v(), last.at[2].v()));
                }
                (ion.try_into().unwrap_or_default(), previous.and_then(Num::print))
            }
            (None, Some(r)) => {
                // Without a new ion the statistics use the count less the energy left.
                ions = Num::R8(sub(current.into(), div(div(r.last_energy, 1000.0), input.energy.as_f64())));
                (r.ion.clone(), r.previous_x)
            }
            (None, None) => ([const { None }; 8], None),
        };
        let stats = events.statistics(ions)?;
        let print = |v: Num| v.print();
        let single = |v: Num| v.print().unwrap_or(VbNum::Int(0));
        let append = |v: i32| if self.resumed.is_some() && v == 1 { 2 } else { v };
        let collision_flag = match self.collision_open {
            0 => 0,
            _ if self.resumed.is_some() && !setup.mode.is_pka() => 2,
            _ => 1,
        };
        let mut ed_min = setup.ed[2];
        for ed in &setup.ed[3..] {
            if *ed < ed_min {
                ed_min = *ed;
            }
        }
        let state = TdataState {
            target_name: input.target_name.clone(),
            ion_z: input.ion_z,
            ion_mass: input.ion_mass,
            energy_kev: input.energy,
            angle: input.angle,
            current,
            total,
            autosave: input.autosave_interval(),
            transmitted: events.transmitted,
            backscattered: events.backscattered,
            ion,
            averages: [stats.mean[0], stats.spread[0], stats.vacancies].map(print),
            sums: [
                events.depth[0], events.depth[1], events.depth[2], events.depth[3], events.vacancies, events.replacements,
                events.interstitials, events.escaped,
            ]
            .map(print),
            lateral_sums: events.lateral.map(print),
            lateral: [print(stats.mean[2]), print(stats.spread[2]), print(stats.mean[1]), print(stats.spread[1]), previous_x],
            flags: [
                setup.mode.number(),
                append(input.file_sputtered),
                append(input.file_ranges),
                append(input.file_backscatt),
                append(input.file_transmit),
                collision_flag,
                setup.mode.damage_flag(),
                engine.rng.s1,
                engine.rng.s2,
            ],
            elements: (2..=setup.species)
                .map(|a| TdataElement {
                    z: input.elements[a - 2].z,
                    mass: input.elements[a - 2].mass,
                    ed: single(setup.ed[a]),
                    lattice: single(setup.lattice[a]),
                    surface: single(setup.surface[a]),
                })
                .collect(),
            layers: input
                .layers
                .iter()
                .enumerate()
                .map(|(j, l)| TdataLayer {
                    name: l.name.clone(),
                    width: l.width,
                    bottom: VbNum::Double(setup.bottom[j]),
                    density: l.density,
                    stoich: setup.fractions[j][2..].iter().map(|c| VbNum::Double(*c)).collect(),
                })
                .collect(),
            lowest_energy: self.resumed.as_ref().map_or(VbNum::Double(STOP_ENERGY), |r| r.lowest_energy),
            ed_min: self.resumed.as_ref().map_or_else(|| single(ed_min), |r| r.ed_min),
            sputter: (2..=setup.species).map(|a| (single(events.sputtered[a]), single(events.sputtered_energy[a]))).collect(),
            xmin: single(setup.xmin),
            xmax: single(setup.xmax),
            bin_width: single(setup.bin_width),
            dat_cursor: setup.mode.is_dat().then_some(dat_cursor),
            ui_tail: tail,
        };
        state.write(directory)?;
        std::fs::write(directory.join("TRIMIN.sav"), self.trimin)?;
        if bad_axis {
            return Err(INVALID_CALL);
        }
        self.saves += 1;
        events.arrays.write(directory)?;
        Ok(())
    }
}

/// Horizontal position of the last ion in TRIM's collision plot, 200 units wide:
/// the depth in the plots 0 to 2, z in the plot 3, which the plot 4 draws last.
fn plot_x(setup: &Setup, plot: i32, x: f64, z: f64) -> Num {
    let (xmin, xmax) = (setup.xmin.v(), setup.xmax.v());
    let depth = sub(xmax, xmin);
    let scale = if matches!(setup.bin_width, Num::F32(_)) { f64::from((200.0 / depth) as f32) } else { div(200.0, depth) };
    Num::R8(if plot < 3 { add(0.0, mul(scale, sub(x, xmin))) } else { add(100.0, mul(scale, z)) })
}

pub(crate) fn summary(e: &Events, ions: i32, random_numbers: u64, omitted_rows: usize, stack_limit_reached: bool) -> Result<Summary> {
    let s = e.statistics(Num::Int(ions.into()))?;
    let per_ion = |v: Num| (v / e.inverse).v() / f64::from(ions);
    Ok(Summary {
        ions,
        backscattered: e.backscattered,
        transmitted: e.transmitted,
        sputtered: e.escaped.v(),
        vacancies_per_ion: s.vacancies.v(),
        displacements_per_ion: per_ion(e.displacements),
        replacements_per_ion: per_ion(e.replacements),
        range: s.mean.map(Num::v),
        straggling: s.spread.map(Num::v),
        random_numbers,
        omitted_rows,
        stack_limit_reached,
    })
}

fn strict_summary(engine: &Engine, ions: i32) -> Result<Summary> {
    let omitted = engine.setup.dat.as_ref().map_or(0, |d| d.omitted.len());
    summary(&engine.events, ions, engine.rng.calls, omitted, engine.stack_limit_reached)
}

/// The state behind the distribution files.
pub(crate) fn distributions<'e>(
    input: &TrimInput,
    events: &'e Events,
    ions: i32,
    last_energy: Num,
    dat_title: Option<&str>,
) -> Result<DistributionState<'e>> {
    let stats = events.statistics(Num::Int(ions.into()))?;
    let totals = RunTotals {
        completed: ions,
        last_energy: last_energy.to_variant(),
        backscattered: events.backscattered,
        transmitted: events.transmitted,
        vacancies: events.vacancies.to_variant(),
        replacements: events.replacements.to_variant(),
        vacancies_per_ion: stats.vacancies.to_variant(),
        mean: stats.mean.map(Num::to_variant),
        spread: stats.spread.map(Num::to_variant),
        moments: events.depth.map(Num::v),
    };
    Ok(DistributionState::new(input, &events.arrays, totals, dat_title)?)
}

pub(crate) fn read(path: &Path) -> Result<Vec<u8>> {
    std::fs::read(path).map_err(|e| TrimError::Io(format!("{}: {e}", path.display())))
}

/// Create the output directory; an existing one must be empty.
pub(crate) fn prepare_directory(path: &Path) -> Result<()> {
    if path.exists() && std::fs::read_dir(path)?.next().is_some() {
        return Err(TrimError::Io(format!("{}: the output directory is not empty", path.display())));
    }
    Ok(std::fs::create_dir_all(path)?)
}

/// Calculate `trim_in` strictly and write TRIM's files into `output_dir`.
///
/// Calculation types 4 to 8 read TRIM.DAT beside `trim_in`. After a VB
/// run-time error the directory holds what TRIM leaves.
pub fn run(trim_in: impl AsRef<Path>, output_dir: impl AsRef<Path>, options: &Options) -> Result<Summary> {
    let (trim_in, output_dir) = (trim_in.as_ref(), output_dir.as_ref());
    let trimin = read(trim_in)?;
    let input = TrimInput::parse(&trimin)?;
    let (rows, opened) = collision_levels(&input, options.cascade_file)?;
    let requested = ion_count(input.number_ions)?;
    let dat = if input.cascade >= 4 { Some(read(&trim_in.with_file_name("TRIM.DAT"))?) } else { None };
    let source = dat.as_deref().map(|bytes| DatSource { bytes, skip: 0 });
    let mut setup = Setup::new(&input, source, recoil_limit(options.settings.as_ref()))?;
    let first_eof = setup.first_eof();
    let title = dat.as_deref().map(dat::title);

    let mut writer_input = input.clone();
    writer_input.file_collisions = opened;
    prepare_directory(output_dir)?;
    let out = Output::new(output_dir, &writer_input, &setup, options.date, title.as_deref(), false)?;
    let events = Events::new(&setup, out, rows);
    let mut engine = Engine::new(&setup, Rng::new(input.seed1, input.seed2), events, input.file_exyz.as_f64())?;
    let mut saver = Saver {
        input: &input,
        trimin: &trimin,
        settings: options.settings.as_ref(),
        collision_open: opened,
        resumed: None,
        saves: 0,
    };
    let result = (|| {
        engine.events.out.start(&writer_input, &setup)?;
        let restore = output_dir.join(RESTORE_DIRECTORY);
        let ions = setup.dat.as_ref().map_or(requested, |d| d.rows.len() as i32);
        for ion in 1..=ions {
            let k = ion as usize - 1;
            let rejected = ion == ions && setup.dat.as_ref().is_some_and(|d| d.rejected_last);
            engine.ion(ion, setup.dat.as_ref().map(|d| &d.rows[k]), Start { first_eof, replay_sine: None, rejected })?;
            if ion % input.autosave_interval() == 0 {
                let (total, cursor) = setup.dat.as_ref().map_or((ions, 0), |d| (DAT_TOTAL, d.sources[k]));
                saver.save(&restore, &engine, ion, total, cursor)?;
            }
        }
        if let Some(e) = setup.dat.as_ref().and_then(|d| d.error.clone()) {
            return Err(e);
        }
        saver.save(&restore, &engine, ions, ions, setup.dat_rows)?;
        let last_energy = engine.last.map_or(Num::R8(0.0), |l| l.e);
        let state = distributions(&writer_input, &engine.events, ions, last_energy, title.as_deref())?;
        state.write_all(output_dir)?;
        if options.write_3d {
            output3d::write(&state, output_dir)?;
        }
        strict_summary(&engine, ions)
    })();
    engine.events.out.finish()?;
    result
}

/// What a resumed run needs beside its saved state.
#[derive(Debug, Clone, Default)]
pub struct Resume<'a> {
    /// TRIM.IN to use instead of the saved copy.
    pub trim_in: Option<&'a Path>,
    /// The TRIM.DAT file of the original run.
    pub trim_dat: Option<&'a Path>,
    /// Directory whose output files the run continues.
    pub previous_outputs: Option<&'a Path>,
}

fn copy_directory(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_directory(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// Continue a calculation from `restore_dir` (TRIMAUTO = 2).
///
/// Like TRIM this appends to the event files and updates a copy of the
/// Restore directory. Existing distribution files are left unchanged.
pub fn resume(
    restore_dir: impl AsRef<Path>,
    output_dir: impl AsRef<Path>,
    from: &Resume,
    options: &Options,
) -> Result<Summary> {
    resume_inner(restore_dir.as_ref(), output_dir.as_ref(), from, options, false)
}

/// Resume and take the automatic save-and-exit branch at the last ion
/// (TRIMAUTO = 1 at 0x455b2d), rewriting the eight distributions.
pub fn resume_with_distributions(
    restore_dir: impl AsRef<Path>,
    output_dir: impl AsRef<Path>,
    from: &Resume,
    options: &Options,
) -> Result<Summary> {
    resume_inner(restore_dir.as_ref(), output_dir.as_ref(), from, options, true)
}

fn resume_inner(
    restore_dir: &Path,
    output_dir: &Path,
    from: &Resume,
    options: &Options,
    write_distributions: bool,
) -> Result<Summary> {
    let trimin = match from.trim_in {
        Some(path) => read(path)?,
        None => read(&find_file(restore_dir, "TRIMIN.sav")?)?,
    };
    let mut input = TrimInput::parse(&trimin)?;
    let tdata = Tdata::read(restore_dir)?;
    tdata.apply_to(&mut input)?;
    let (rows, opened) = collision_levels(&input, options.cascade_file)?;
    input.file_collisions = opened;
    let dat = match (input.cascade >= 4, from.trim_dat) {
        (true, Some(path)) => Some(read(path)?),
        (true, None) => return Err(TrimError::input("resuming a TRIM.DAT calculation needs the original TRIM.DAT")),
        _ => None,
    };
    let source = dat.as_deref().map(|bytes| DatSource { bytes, skip: tdata.dat_cursor.unwrap_or(0) });
    let mut setup = Setup::new(&input, source, recoil_limit(options.settings.as_ref()))?;
    let title = dat.as_deref().map(dat::title);

    let mut ion: [Option<InputItem>; 8] = Default::default();
    for (slot, item) in ion.iter_mut().zip(&tdata.ion) {
        *slot = Some(item.clone());
    }
    let value = |k: usize| match &ion[k] {
        Some(InputItem::Number(v)) => Some(*v),
        _ => None,
    };
    let last_energy = value(0).map_or(0.0, VbNum::as_f64);
    // 0x454e8b..0x454fe5: three independent increments. A transmitted
    // ion can be back inside the target after TDATA rounds x and the
    // layer bottom to different precisions. TRIM then finishes that ion.
    let x = value(1).map_or(Num::Int(0), Num::from);
    let advance = i32::from(last_energy <= tdata.lowest_energy.as_f64())
        + i32::from(x < setup.xmin)
        + i32::from(x >= Num::R8(setup.total));
    let overflow = TrimError::Runtime(6, "Overflow");
    let start_ion = tdata.current.checked_add(advance).ok_or(overflow.clone())?;
    let mut ions = tdata.total;
    let mut start = Start::default();
    let saved_row = || -> Result<dat::Row> {
        let mut row = [dat::Field::Num(Num::Int(input.ion_z.into())); 8];
        for (k, cell) in row[1..].iter_mut().enumerate() {
            let v = value(k).ok_or_else(|| TrimError::input("TDATA.sav: the saved ion is incomplete"))?;
            *cell = dat::Field::Num(v.into());
        }
        Ok(row)
    };
    let mut continued = None;
    if let Some(d) = &mut setup.dat {
        ions = (start_ion - 1).checked_add(d.rows.len() as i32).ok_or(overflow.clone())?;
        if d.rows.is_empty() && d.error.is_none() && !setup.mode.is_pka() {
            // At the end of the file TRIM repeats an ion from the rounded saved state.
            d.rows.push(saved_row()?);
            d.sources.push(tdata.dat_cursor.unwrap_or(0));
            start.replay_sine = Some(value(7).map_or(0.0, VbNum::as_f64));
            ions = ions.checked_add(1).ok_or(overflow)?;
        }
    } else if advance == 0 {
        continued = Some(saved_row()?);
        start.replay_sine = Some(value(7).map_or(0.0, VbNum::as_f64));
    }

    prepare_directory(output_dir)?;
    if let Some(previous) = from.previous_outputs {
        for name in OUTPUT_FILES {
            let file = previous.join(name);
            if file.is_file() {
                std::fs::copy(file, output_dir.join(name))?;
            }
        }
    }
    let saved = output_dir.join(RESTORE_DIRECTORY);
    copy_directory(restore_dir, &saved)?;
    // Opening a missing file for binary access creates it.
    let names = Tally::ALL.iter().map(|t| t.file_name()).chain(["YZRANGE#.sav", "YZRADIAL#.sav", "STOPPING.sav"]);
    for name in names {
        if find_file(&saved, name).is_err() {
            std::fs::File::create(saved.join(name))?;
        }
    }

    let out = Output::new(output_dir, &input, &setup, options.date, title.as_deref(), true)?;
    let mut events = Events::new(&setup, out, rows);
    load(&mut events, &tdata, &saved, &setup)?;
    let mut engine = Engine::new(&setup, Rng::new(tdata.seeds.0, tdata.seeds.1), events, 0.0)?;
    let mut tail = tdata.ui_tail.clone();
    tail.apply_plot_type(0, false)?;
    let mut saver = Saver {
        input: &input,
        trimin: &trimin,
        settings: options.settings.as_ref(),
        collision_open: opened,
        resumed: Some(Resumed {
            tail,
            lowest_energy: tdata.lowest_energy,
            ed_min: tdata.ed_min,
            direction: [ion[4].clone(), ion[5].clone(), ion[6].clone(), ion[7].clone()],
            previous_x: tdata.previous_x,
            last_energy,
            ion,
        }),
        saves: 0,
    };
    let result = (|| {
        engine.events.out.start(&input, &setup)?;
        if setup.mode.is_pka() && start_ion > ions && setup.dat.as_ref().is_some_and(|d| d.error.is_none()) {
            return Err(SUBSCRIPT);
        }
        for ion in start_ion..=ions {
            let k = (ion - start_ion) as usize;
            start.rejected = ion == ions && setup.dat.as_ref().is_some_and(|d| d.rejected_last);
            engine.ion(ion, setup.dat.as_ref().map(|d| &d.rows[k]).or(continued.as_ref()), start)?;
            continued = None;
            start.replay_sine = None;
            if ion % input.autosave_interval() == 0 {
                let (total, cursor) = setup.dat.as_ref().map_or((ions, 0), |d| (DAT_TOTAL, d.sources[k]));
                saver.save(&saved, &engine, ion, total, cursor)?;
            }
        }
        if let Some(e) = setup.dat.as_ref().and_then(|d| d.error.clone()) {
            return Err(e);
        }
        saver.save(&saved, &engine, ions, ions, setup.dat_rows)?;
        if write_distributions || options.write_3d {
            let last_energy = engine.last.map_or(Num::R8(last_energy), |l| l.e);
            // Only a new COLLISON.txt sets the title; one that is continued does not.
            let mut writer_input = input.clone();
            writer_input.file_collisions *= i32::from(setup.mode.is_pka());
            let state = distributions(&writer_input, &engine.events, ions, last_energy, title.as_deref())?;
            if write_distributions {
                state.write_all(output_dir)?;
            }
            if options.write_3d {
                output3d::write(&state, output_dir)?;
            }
        }
        strict_summary(&engine, ions)
    })();
    engine.events.out.finish()?;
    result
}

/// Fill the tallies and sums from a Restore directory.
fn load(events: &mut Events, tdata: &Tdata, directory: &Path, setup: &Setup) -> Result<()> {
    let elements = setup.species - 1;
    events.arrays = RestoreArrays::read(directory, elements, setup.layers.len(), setup.stopping.projectiles())?;
    events.loaded_stopping = true;
    let short = || TrimError::input("TDATA.sav: sums are incomplete");
    let real = |v: &VbNum| Num::R8(v.as_f64());
    let sums: [Num; 8] = tdata.sums.iter().map(real).collect::<Vec<_>>().try_into().map_err(|_| short())?;
    let [x1, x2, x3, x4, vacancies, replacements, interstitials, escaped] = sums;
    events.depth = [x1, x2, x3, x4];
    (events.vacancies, events.replacements) = (vacancies, replacements);
    (events.interstitials, events.escaped) = (interstitials, escaped);
    events.lateral = tdata.lateral.iter().map(real).collect::<Vec<_>>().try_into().map_err(|_| short())?;
    (events.transmitted, events.backscattered) = (tdata.transmitted, tdata.backscattered);
    if tdata.sputter.len() < 2 * elements {
        return Err(short());
    }
    for (k, pair) in tdata.sputter.chunks(2).take(elements).enumerate() {
        events.sputtered[k + 2] = real(&pair[0]);
        events.sputtered_energy[k + 2] = real(&pair[1]);
    }
    events.restart_counts();
    Ok(())
}
