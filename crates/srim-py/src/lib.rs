//! `srim_rs`: TRIM and SR of SRIM-2013 for Python.
//!
//! Every calculation runs with the interpreter released, so other Python
//! threads continue.

use pyo3::exceptions::{PyException, PyFileNotFoundError, PyOSError, PyUserWarning, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyString};
use srim_builder::{Branch, BuildError, CompoundRef, Correction, Phase};
use srim_io::trimin::{SrInput, TrimInput, TrimSettings};
use srim_sr::stopping::{energy_grid, StoppingSetup, GRID_POINTS};
use srim_sr::{CalcDate, Coefficients, RunError, SrFailure, StoppingTables};
use srim_trim::{Options, Resume, Timestamp, TrimError};
use std::path::{Path, PathBuf};
use std::time::Instant;

pyo3::create_exception!(
    srim_rs,
    SrimError,
    PyException,
    "A calculation failed. `code` is the number of the VB run-time error with which\n\
     SRIM-2013 stops (6 is Overflow), or None if the input was refused for another reason."
);

fn srim_error(py: Python<'_>, message: String, code: Option<u16>) -> PyErr {
    let error = SrimError::new_err(message);
    match error.value(py).setattr("code", code) {
        Ok(()) => error,
        Err(e) => e,
    }
}

fn input_error(py: Python<'_>, e: srim_io::Error) -> PyErr {
    match e {
        srim_io::Error::Io(kind, text) => std::io::Error::new(kind, text).into(),
        e => trim_error(py, e.into()),
    }
}

fn trim_error(py: Python<'_>, e: TrimError) -> PyErr {
    match e {
        TrimError::Io(text) => PyOSError::new_err(text),
        e => srim_error(py, e.to_string(), e.code()),
    }
}

fn sr_failure(py: Python<'_>, e: SrFailure) -> PyErr {
    srim_error(py, e.to_string(), e.error.code())
}

fn sr_error(py: Python<'_>, e: RunError) -> PyErr {
    match e {
        RunError::Input(e) => input_error(py, e),
        RunError::Calculation(e) => sr_failure(py, e),
        RunError::Io(e) => e.into(),
    }
}

fn existing(path: &Path) -> PyResult<()> {
    if path.exists() {
        Ok(())
    } else {
        Err(PyFileNotFoundError::new_err(format!("no such file or directory: {}", path.display())))
    }
}

/// A `str` like 2026-01-31 or 2026-01-31T12:00:00, a `date`, a `datetime`, or today in UTC.
fn timestamp(date: Option<&Bound<'_, PyAny>>) -> PyResult<Timestamp> {
    let Some(date) = date else { return Ok(Timestamp::now_utc()) };
    let text: String = if date.is_instance_of::<PyString>() {
        date.extract()?
    } else {
        date.call_method1("strftime", ("%Y-%m-%dT%H:%M:%S",))?.extract()?
    };
    Timestamp::parse(&text)
        .ok_or_else(|| PyValueError::new_err(format!("date must look like 2026-01-31 or 2026-01-31T12:00:00, not {text:?}")))
}

fn calc_date(date: Option<&Bound<'_, PyAny>>) -> PyResult<CalcDate> {
    let t = timestamp(date)?;
    Ok(CalcDate::new(t.year, t.month, t.day))
}

/// The SCOEF03.DAT at `path`, or else in SRIM_SCOEF03; `None` is the installed one.
fn coefficients(py: Python<'_>, path: Option<&Path>) -> PyResult<Option<Coefficients>> {
    Coefficients::selected(path).map_err(|e| input_error(py, e))
}

fn thread_count(threads: Option<usize>) -> PyResult<usize> {
    match threads {
        None => Ok(std::thread::available_parallelism().map_or(1, |n| n.get())),
        Some(0) => Err(PyValueError::new_err("threads must be positive")),
        Some(n) => Ok(n),
    }
}

/// Files below `directory`, relative, with `/` as separator.
fn files(directory: &Path, prefix: &str, out: &mut Vec<String>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(directory)? {
        let entry = entry?;
        let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
        if entry.file_type()?.is_dir() {
            files(&entry.path(), &format!("{name}/"), out)?;
        } else {
            out.push(name);
        }
    }
    Ok(())
}

/// Calculate a TRIM.IN file and write TRIM's files into `out_dir` (new or empty).
///
/// The number of ions must be a positive whole number. SRIM itself calculates 2 ions for
/// 2.5, stops with error 380 for 0 and does not end for a negative number.
///
/// The default is the strict mode: output identical to SRIM-2013. `fast=True` uses
/// binary64 on `threads` threads (all by default) for calculation types 1 to 3; it
/// agrees statistically, and its result does not depend on `threads`.
///
/// `resume` is a `SRIM Restore` directory to continue, `previous` the output directory
/// whose event files are continued, up to the last ion that `resume` holds. With
/// `write_distributions=False` a resumed run leaves the eight distribution files alone.
///
/// `scoef03` is an edited SCOEF03.DAT. The default is the file that the environment
/// variable SRIM_SCOEF03 names, or else the installed table. A resumed run keeps the
/// stopping powers in its `SRIM Restore`.
#[pyfunction]
#[pyo3(signature = (trim_in, out_dir, *, fast=false, threads=None, write_3d=false, cfg=None, scoef03=None, cascade_file=None, date=None, resume=None, previous=None, write_distributions=true))]
#[allow(clippy::too_many_arguments)]
fn run_trim<'py>(
    py: Python<'py>,
    trim_in: PathBuf,
    out_dir: PathBuf,
    fast: bool,
    threads: Option<usize>,
    write_3d: bool,
    cfg: Option<PathBuf>,
    scoef03: Option<PathBuf>,
    cascade_file: Option<bool>,
    date: Option<&Bound<'py, PyAny>>,
    resume: Option<PathBuf>,
    previous: Option<PathBuf>,
    write_distributions: bool,
) -> PyResult<Bound<'py, PyDict>> {
    if threads.is_some() && !fast {
        return Err(PyValueError::new_err("threads belongs to fast=True; strict runs use one thread"));
    }
    if fast && resume.is_some() {
        return Err(PyValueError::new_err("resume continues strict runs only"));
    }
    if previous.is_some() && resume.is_none() {
        return Err(PyValueError::new_err("previous belongs to resume"));
    }
    if !write_distributions && resume.is_none() {
        return Err(PyValueError::new_err("write_distributions=False belongs to resume; other runs always write them"));
    }
    let threads = if fast { thread_count(threads)? } else { 1 };
    for path in [Some(&trim_in), cfg.as_ref(), resume.as_ref(), previous.as_ref()].into_iter().flatten() {
        existing(path)?;
    }
    let settings = cfg.map(TrimSettings::read).transpose().map_err(|e| input_error(py, e))?;
    let coefficients = coefficients(py, scoef03.as_deref())?;
    let options = Options { date: timestamp(date)?, cascade_file, settings, coefficients, write_3d };
    if fast {
        let input = TrimInput::read(&trim_in).map_err(|e| input_error(py, e))?;
        if input.file_collisions > 0 || input.file_exyz.as_f64() > 0.0 {
            PyErr::warn(py, &py.get_type::<PyUserWarning>(), c"fast=True does not write COLLISON.txt and EXYZ.txt", 1)?;
        }
    }
    let start = Instant::now();
    let summary = py.detach(|| match &resume {
        Some(restore) => {
            let dat = trim_in.with_file_name("TRIM.DAT");
            let from = Resume {
                trim_in: Some(&trim_in),
                trim_dat: dat.exists().then_some(&dat),
                previous_outputs: previous.as_deref(),
            };
            if write_distributions {
                srim_trim::resume_with_distributions(restore, &out_dir, &from, &options)
            } else {
                srim_trim::resume(restore, &out_dir, &from, &options)
            }
        }
        None if fast => srim_trim::run_fast(&trim_in, &out_dir, &options, threads),
        None => srim_trim::run(&trim_in, &out_dir, &options),
    });
    let elapsed = start.elapsed().as_secs_f64();
    let s = summary.map_err(|e| trim_error(py, e))?;
    let mut names = Vec::new();
    files(&out_dir, "", &mut names)?;
    names.sort();

    let d = PyDict::new(py);
    let stopped = s.ions - s.backscattered - s.transmitted;
    // Without a stopped ion there is no range.
    let range = |v: f64| (stopped > 0).then_some(v);
    d.set_item("mode", if fast { "fast" } else { "strict" })?;
    d.set_item("threads", threads)?;
    d.set_item("ions", s.ions)?;
    d.set_item("stopped", stopped)?;
    d.set_item("backscattered", s.backscattered)?;
    d.set_item("transmitted", s.transmitted)?;
    d.set_item("rp_ang", range(s.range[0]))?;
    d.set_item("straggle_ang", range(s.straggling[0]))?;
    d.set_item("lateral_range_ang", range(s.range[1]))?;
    d.set_item("lateral_straggle_ang", range(s.straggling[1]))?;
    d.set_item("radial_range_ang", range(s.range[2]))?;
    d.set_item("radial_straggle_ang", range(s.straggling[2]))?;
    d.set_item("vacancies_per_ion", s.vacancies_per_ion)?;
    d.set_item("displacements_per_ion", s.displacements_per_ion)?;
    d.set_item("replacements_per_ion", s.replacements_per_ion)?;
    d.set_item("sputtered_atoms", s.sputtered)?;
    d.set_item("sputter_yield", s.sputtered / f64::from(s.ions))?;
    d.set_item("random_numbers", s.random_numbers)?;
    d.set_item("omitted_dat_rows", s.omitted_rows)?;
    d.set_item("stack_limit_reached", s.stack_limit_reached)?;
    d.set_item("elapsed_s", elapsed)?;
    d.set_item("out_dir", out_dir)?;
    d.set_item("files", names)?;
    Ok(d)
}

/// Calculate an SR.IN file and write the table named in it into `out_dir`.
///
/// An existing file is not replaced. `gui_report=True` uses the layout of the SR.exe window.
/// `scoef03` is an edited SCOEF03.DAT, as in `run_trim`.
#[pyfunction]
#[pyo3(signature = (sr_in, out_dir, *, gui_report=false, scoef03=None, date=None))]
fn run_sr<'py>(
    py: Python<'py>,
    sr_in: PathBuf,
    out_dir: PathBuf,
    gui_report: bool,
    scoef03: Option<PathBuf>,
    date: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyDict>> {
    let date = calc_date(date)?;
    existing(&sr_in)?;
    let input = SrInput::read(&sr_in).map_err(|e| input_error(py, e))?;
    let edited = coefficients(py, scoef03.as_deref())?;
    let k = edited.as_ref().unwrap_or_else(|| Coefficients::stock());
    let start = Instant::now();
    let path = py.detach(|| srim_sr::run_with(k, &sr_in, &out_dir, date, gui_report.then_some(input.output_name.as_str())));
    let elapsed = start.elapsed().as_secs_f64();
    let path = path.map_err(|e| sr_error(py, e))?;
    let d = PyDict::new(py);
    d.set_item("bytes", std::fs::metadata(&path)?.len())?;
    d.set_item("output_name", path.file_name().map(|n| n.to_string_lossy().into_owned()))?;
    d.set_item("path", path)?;
    d.set_item("elapsed_s", elapsed)?;
    Ok(d)
}

/// The table of an SR.IN calculation as bytes; nothing is written.
///
/// The input is a path, or the text of an SR.IN file: `bytes`, or a `str` with a line break.
/// `scoef03` is an edited SCOEF03.DAT, as in `run_trim`.
#[pyfunction]
#[pyo3(signature = (sr_in_path_or_text, *, gui_report=false, scoef03=None, date=None))]
fn sr_report<'py>(
    py: Python<'py>,
    sr_in_path_or_text: &Bound<'py, PyAny>,
    gui_report: bool,
    scoef03: Option<PathBuf>,
    date: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyBytes>> {
    let date = calc_date(date)?;
    let text: Option<Vec<u8>> = if let Ok(b) = sr_in_path_or_text.cast::<PyBytes>() {
        Some(b.as_bytes().to_vec())
    } else if sr_in_path_or_text.is_instance_of::<PyString>() {
        let s: String = sr_in_path_or_text.extract()?;
        // SRIM's files are CP1252.
        let encode = || sr_in_path_or_text.call_method1("encode", ("cp1252",))?.extract::<Vec<u8>>();
        s.contains('\n').then(encode).transpose()?
    } else {
        None
    };
    let input = match text {
        Some(bytes) => SrInput::parse(&bytes),
        None => {
            let path: PathBuf = sr_in_path_or_text.extract()?;
            existing(&path)?;
            SrInput::read(path)
        }
    }
    .map_err(|e| input_error(py, e))?;
    let edited = coefficients(py, scoef03.as_deref())?;
    let k = edited.as_ref().unwrap_or_else(|| Coefficients::stock());
    let bytes = py.detach(|| srim_sr::report_with(k, &input, date, gui_report.then_some(input.output_name.as_str())));
    Ok(PyBytes::new(py, &bytes.map_err(|e| sr_failure(py, e))?))
}

/// TRIM's electronic stopping tables for a TRIM.IN file.
///
/// `projectiles` lists the ion and, for calculations with full cascades, the target
/// elements, each with its 1000 energies. `stopping_ev_per_ang[p][l][i]` belongs to
/// projectile `p` in layer `l` at `projectiles[p]["energy_kev"][i]`. `scoef03` is an
/// edited SCOEF03.DAT, as in `run_trim`.
#[pyfunction]
#[pyo3(signature = (trim_in_path, *, scoef03=None))]
fn stopping_table(py: Python<'_>, trim_in_path: PathBuf, scoef03: Option<PathBuf>) -> PyResult<Bound<'_, PyDict>> {
    existing(&trim_in_path)?;
    let input = TrimInput::read(&trim_in_path).map_err(|e| input_error(py, e))?;
    let edited = coefficients(py, scoef03.as_deref())?;
    let k = edited.as_ref().unwrap_or_else(|| Coefficients::stock());
    let (setup, tables, grids) = py
        .detach(|| {
            let setup = StoppingSetup::from_trim_input(&input)?;
            let tables = StoppingTables::from_trim_input_with(k, &input)?;
            let grid = |mass| energy_grid(mass, setup.emax, GRID_POINTS);
            let grids = setup.projectiles.iter().map(|p| grid(p.mass)).collect::<srim_sr::Result<Vec<_>>>()?;
            Ok((setup, tables, grids))
        })
        .map_err(|e: srim_sr::SrError| srim_error(py, e.to_string(), e.code()))?;
    let mut projectiles = Vec::new();
    for (p, grid) in setup.projectiles.iter().zip(grids) {
        let d = PyDict::new(py);
        d.set_item("z", p.z)?;
        d.set_item("mass_amu", p.mass)?;
        d.set_item("energy_kev", grid.iter().map(|e| e * p.mass).collect::<Vec<f64>>())?;
        d.set_item("energy_kev_per_amu", grid)?;
        projectiles.push(d);
    }
    let mut layers = Vec::new();
    for (l, spec) in input.layers.iter().zip(&setup.layers) {
        let d = PyDict::new(py);
        d.set_item("name", &l.name)?;
        d.set_item("width_ang", l.width.as_f64())?;
        d.set_item("density_g_cm3", l.density.as_f64())?;
        d.set_item("atom_fractions", &spec.fractions)?;
        layers.push(d);
    }
    let values: Vec<Vec<&[f64]>> =
        (0..tables.projectiles()).map(|p| (0..tables.layers()).map(|l| tables.table(p, l)).collect()).collect();
    let d = PyDict::new(py);
    d.set_item("projectiles", projectiles)?;
    d.set_item("layers", layers)?;
    d.set_item("stopping_ev_per_ang", values)?;
    Ok(d)
}

/// Write the atoms of TRANSMIT.txt, SPUTTER.txt, BACKSCAT.txt or TRIMOUT.txt as the
/// TRIM.DAT of a calculation of type 4 to 8.
///
/// Only the header changes; an existing file is not replaced. An atom keeps its depth: a
/// transmitted ion starts as deep in the new target as it left the old one, and TRIM omits
/// it (`omitted_dat_rows` of `run_trim`) if the new target is not that thick. TRIM stops
/// with error 62 at the first row of BACKSCAT.txt, which writes the sign of a negative
/// depth apart from the digits.
#[pyfunction]
fn convert_events(py: Python<'_>, report: PathBuf, trim_dat: PathBuf) -> PyResult<Bound<'_, PyDict>> {
    let info = py.detach(|| srim_io::event_input::convert_event_output(&report, &trim_dat)).map_err(|e| input_error(py, e))?;
    let d = PyDict::new(py);
    d.set_item("path", trim_dat)?;
    d.set_item("title", info.title)?;
    d.set_item("atoms", info.rows.len())?;
    d.set_item("atomic_numbers", info.atomic_numbers.into_iter().collect::<Vec<_>>())?;
    d.set_item("max_energy_ev", info.max_energy_ev)?;
    d.set_item("max_depth_ang", info.max_depth_ang)?;
    Ok(d)
}

fn build_error(e: BuildError) -> PyErr {
    PyValueError::new_err(e.to_string())
}

/// JSON text: a `str` as it is, any other object through `json.dumps`.
fn json_text(choices: &Bound<'_, PyAny>) -> PyResult<String> {
    if choices.is_instance_of::<PyString>() {
        return choices.extract();
    }
    choices.py().import("json")?.call_method1("dumps", (choices,))?.extract()
}

/// The bytes of the TRIM.IN file that the window of SRIM writes for the same choices.
///
/// `choices_json` is JSON text or a `dict` like it. `ion`, `title` and `layers` are required:
///
///     {"ion": {"z": 2}, "energy_kev": 100, "nions": 1000, "title": "He in water",
///      "layers": [{"compound": "Water Liquid (ICRU-276)", "width": 5000},
///                 {"elements": [{"z": 14, "count": 1}], "width": 10000, "name": "Silicon"}]}
///
/// Further members, with lengths in Å, densities in g/cm3 and energies in eV:
///
/// - file: `energy_kev` (10), `angle` (0), `nions` (99999), `autosave` (10000), `mode` (1 to 8,
///   default 1), `seeds` `[n, 0]`, `flags` `[ranges, backscattered, transmitted, sputtered,
///   collisions, EXYZ step]`, `plot` `[type, xmin, xmax]`, `bragg_ion`, `stopping_version`
/// - ion: `mass`, a number, `"mai"` (most abundant isotope, the default) or `"natural"`
/// - layer: `name`, `density`, `phase`, `correction_choice` `"keep"` or `"unity"`, `correction`;
///   for a compound `compound_source_line` and `counts`, for elements `basis` `"atom"` or `"mass"`
/// - element: `mass`, and `ed`, `el`, `es` for the displacement, lattice and surface energy
///
/// What is left out is filled in as SRIM does it, see `list_compounds` and `element_defaults`.
/// Choices that SRIM would not take, or whose file it would misread, raise a ValueError.
#[pyfunction]
fn build_trim_in<'py>(py: Python<'py>, choices_json: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyBytes>> {
    let file = srim_builder::build_trim_in_from_json(&json_text(choices_json)?).map_err(build_error)?;
    Ok(PyBytes::new(py, &file))
}

/// The bytes of the SR.IN file that the window of SR writes for the same choices.
///
/// `choices_json` is JSON text or a `dict` like it, with all of these members:
///
///     {"ion": {"z": 1}, "compound": [{"z": 14, "stoich": 1}], "density": 2.3212, "phase": 0,
///      "correction_choice": "unity", "units": 5, "emin": 10, "emax": 1000, "output_name": "H in Si"}
///
/// `compound` can also be a name of `list_compounds`, with its `compound_source_line` if the
/// name occurs twice. `"energies": [10, 100]` replaces `emin` and `emax` by single energies.
/// `phase` is 0 for a solid and 1 for a gas, `units` 1 to 8, and energies are in keV. The ion
/// can have a `mass` as in `build_trim_in`.
#[pyfunction]
fn build_sr_in<'py>(py: Python<'py>, choices_json: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyBytes>> {
    let file = srim_builder::build_sr_in_from_json(&json_text(choices_json)?).map_err(build_error)?;
    Ok(PyBytes::new(py, &file))
}

fn correction(py: Python<'_>, c: Correction) -> PyResult<Bound<'_, PyDict>> {
    let d = PyDict::new(py);
    let branch = match c.branch {
        Branch::NoBonds => "no_bonds",
        Branch::Water => "water",
        Branch::CoreAndBond => "core_and_bond",
    };
    d.set_item("branch", branch)?;
    d.set_item("scalar", c.scalar)?;
    d.set_item("text", c.text)?;
    d.set_item("stored", c.stored)?;
    Ok(d)
}

/// The compound correction (Core & Bond) that SRIM calculates for TRIM.IN.
///
/// `compound` is a name of `list_compounds`, `ion_z` the atomic number of the ion. The dict has
/// the unrounded factor `scalar`, the `text` SRIM shows, the value `stored` after it is read back,
/// and the `branch` it comes from: `core_and_bond`, `water` (fixed values) or `no_bonds` (1).
#[pyfunction]
#[pyo3(signature = (compound, ion_z, *, compound_source_line=None))]
fn tin_compound_correction(py: Python<'_>, compound: String, ion_z: i32, compound_source_line: Option<usize>) -> PyResult<Bound<'_, PyDict>> {
    let compound = CompoundRef { name: compound, source_line: compound_source_line };
    correction(py, srim_builder::tin_compound_correction(compound, ion_z).map_err(build_error)?)
}

/// The compound correction that SR calculates for SR.IN; see `tin_compound_correction`.
///
/// For ions other than H it needs core data of every bonded atom, where TRIM.IN has a fallback.
#[pyfunction]
#[pyo3(signature = (compound, ion_z, *, compound_source_line=None))]
fn sr_compound_correction(py: Python<'_>, compound: String, ion_z: i32, compound_source_line: Option<usize>) -> PyResult<Bound<'_, PyDict>> {
    let compound = CompoundRef { name: compound, source_line: compound_source_line };
    correction(py, srim_builder::sr_compound_correction(compound, ion_z).map_err(build_error)?)
}

/// What SRIM fills in for the element with atomic number `z`.
///
/// `mass` is the natural atomic weight, the default in a target, and `mai_mass` that of the most
/// abundant isotope, the default for an ion, in u. `ed`, `el` and `es` are the displacement,
/// lattice and surface energy in eV. `density` and `gas_density` are in g/cm3; for an element
/// that is no gas the table holds the same value twice.
#[pyfunction]
fn element_defaults(py: Python<'_>, z: i32) -> PyResult<Bound<'_, PyDict>> {
    let e = srim_builder::element_defaults(z).map_err(build_error)?;
    let d = PyDict::new(py);
    d.set_item("z", e.z)?;
    d.set_item("symbol", e.symbol)?;
    d.set_item("name", e.name)?;
    d.set_item("mass", e.mass)?;
    d.set_item("mai_mass", e.mai_mass)?;
    d.set_item("ed", e.ed)?;
    d.set_item("el", e.el)?;
    d.set_item("es", e.es)?;
    d.set_item("density", e.density)?;
    d.set_item("gas_density", e.gas_density)?;
    d.set_item("phase", if e.phase == Phase::Gas { "gas" } else { "solid" })?;
    Ok(d)
}

/// The compound dictionary of SRIM, in the order of the file.
///
/// `name`, `compound_source_line`, `density` (g/cm3) and `elements` (`z` and `count`) can be used
/// in the choices of `build_trim_in`. With `is_mass_percent`, for a name that begins with `%`,
/// the counts are mass fractions. `bonds` are the 18 numbers of bonds of the compound correction.
#[pyfunction]
fn list_compounds(py: Python<'_>) -> PyResult<Vec<Bound<'_, PyDict>>> {
    let compound = |c: &srim_builder::CompoundRecord| {
        let mut elements = Vec::new();
        for a in &c.components {
            let d = PyDict::new(py);
            d.set_item("z", a.atomic_number)?;
            d.set_item("count", a.percentage)?;
            elements.push(d);
        }
        let d = PyDict::new(py);
        d.set_item("name", &c.name)?;
        d.set_item("compound_source_line", c.source_data_line)?;
        d.set_item("density", c.density_g_cm3)?;
        d.set_item("elements", elements)?;
        d.set_item("is_mass_percent", c.is_mass_percent)?;
        d.set_item("bonds", c.bond_structure)?;
        d.set_item("section", &c.section)?;
        d.set_item("description", &c.display_description)?;
        d.set_item("comments", &c.comments)?;
        Ok(d)
    };
    srim_builder::list_compounds().iter().map(compound).collect()
}

/// The bytes of a TRIM.cfg with another limit of the recoil stack.
///
/// The limit is `recoil_limit`, or in `choices_json` like `{"recoil_limit": 200000}`, as JSON
/// text or a `dict`; 200000 by default. `base` is the file whose other settings are kept: a
/// path, or its content as `bytes`; the installed one by default.
#[pyfunction]
#[pyo3(signature = (choices_json=None, *, recoil_limit=None, base=None))]
fn build_trim_cfg<'py>(
    py: Python<'py>,
    choices_json: Option<&Bound<'py, PyAny>>,
    recoil_limit: Option<i32>,
    base: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyBytes>> {
    let recoil_limit = match (choices_json, recoil_limit) {
        (Some(_), Some(_)) => return Err(PyValueError::new_err("give either choices_json or recoil_limit")),
        (Some(choices), None) => {
            let cfg = srim_builder::build_trim_cfg_from_json(&json_text(choices)?).map_err(build_error)?;
            TrimSettings::parse(&cfg).map_err(|e| input_error(py, e))?.recoil_limit.as_f64() as i32
        }
        (None, limit) => limit.unwrap_or(200_000),
    };
    let base = match base {
        None => srim_io::tables::embedded::TRIM_CFG.to_vec(),
        Some(b) => match b.cast::<PyBytes>() {
            Ok(b) => b.as_bytes().to_vec(),
            Err(_) => {
                let path: PathBuf = b.extract()?;
                existing(&path)?;
                std::fs::read(path)?
            }
        },
    };
    let bytes = srim_io::trimin::build_trim_cfg(recoil_limit, &base).map_err(|e| PyValueError::new_err(e.to_string()))?;
    Ok(PyBytes::new(py, &bytes))
}

/// Run every case directory of `reference_dir` and compare with the original's files.
///
/// `passed` tells whether all agree; only lines with the calculation date may differ.
/// `not_in_reference` counts files that a case directory does not hold; one that
/// TRIM.IN does not ask for is in `unexpected`, and the case fails.
#[pyfunction]
#[pyo3(signature = (reference_dir, *, threads=None))]
fn verify_reference(py: Python<'_>, reference_dir: PathBuf, threads: Option<usize>) -> PyResult<Bound<'_, PyDict>> {
    let threads = thread_count(threads)?;
    existing(&reference_dir)?;
    let report = py.detach(|| srim_cli::verify(&reference_dir, threads, |_| ()))?;
    let mut cases = Vec::new();
    for c in &report.cases {
        let d = PyDict::new(py);
        d.set_item("name", &c.name)?;
        d.set_item("passed", c.passed())?;
        d.set_item("files_identical", c.raw)?;
        d.set_item("files_date_only", c.dated)?;
        d.set_item("different", &c.different)?;
        d.set_item("unexpected", &c.unexpected)?;
        d.set_item("not_in_reference", c.absent)?;
        d.set_item("error", &c.error)?;
        d.set_item("elapsed_s", c.time.as_secs_f64())?;
        cases.push(d);
    }
    let (raw, dated, different) = report.files();
    let d = PyDict::new(py);
    d.set_item("passed", report.passed())?;
    d.set_item("cases_passed", report.cases_passed())?;
    d.set_item("cases_total", report.cases.len())?;
    d.set_item("files_identical", raw)?;
    d.set_item("files_date_only", dated)?;
    d.set_item("files_different", different)?;
    d.set_item("threads", report.threads)?;
    d.set_item("elapsed_s", report.wall.as_secs_f64())?;
    d.set_item("cases", cases)?;
    Ok(d)
}

/// TRIM and SR of SRIM-2013, reimplemented in Rust.
#[pymodule]
fn srim_rs(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    m.add("SrimError", m.py().get_type::<SrimError>())?;
    m.add_function(wrap_pyfunction!(run_trim, m)?)?;
    m.add_function(wrap_pyfunction!(run_sr, m)?)?;
    m.add_function(wrap_pyfunction!(sr_report, m)?)?;
    m.add_function(wrap_pyfunction!(stopping_table, m)?)?;
    m.add_function(wrap_pyfunction!(convert_events, m)?)?;
    m.add_function(wrap_pyfunction!(build_trim_in, m)?)?;
    m.add_function(wrap_pyfunction!(build_sr_in, m)?)?;
    m.add_function(wrap_pyfunction!(build_trim_cfg, m)?)?;
    m.add_function(wrap_pyfunction!(tin_compound_correction, m)?)?;
    m.add_function(wrap_pyfunction!(sr_compound_correction, m)?)?;
    m.add_function(wrap_pyfunction!(element_defaults, m)?)?;
    m.add_function(wrap_pyfunction!(list_compounds, m)?)?;
    m.add_function(wrap_pyfunction!(verify_reference, m)?)
}
