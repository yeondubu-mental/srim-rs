//! `srim_rs`: TRIM and SR of SRIM-2013 for Python.
//!
//! Every calculation runs with the interpreter released, so other Python
//! threads continue.

use pyo3::exceptions::{PyException, PyFileNotFoundError, PyOSError, PyUserWarning, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyString};
use srim_io::trimin::{SrInput, TrimInput, TrimSettings};
use srim_sr::stopping::{energy_grid, StoppingSetup, GRID_POINTS};
use srim_sr::{CalcDate, RunError, SrFailure, StoppingTables};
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
    trim_error(py, e.into())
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
/// The default is the strict mode: output identical to SRIM-2013. `fast=True` uses
/// binary64 on `threads` threads (all by default) for calculation types 1 to 3; it
/// agrees statistically, and its result does not depend on `threads`.
///
/// `resume` is a `SRIM Restore` directory to continue, `previous` the output
/// directory whose event files are continued.
#[pyfunction]
#[pyo3(signature = (trim_in, out_dir, *, fast=false, threads=None, write_3d=false, cfg=None, cascade_file=None, date=None, resume=None, previous=None))]
#[allow(clippy::too_many_arguments)]
fn run_trim<'py>(
    py: Python<'py>,
    trim_in: PathBuf,
    out_dir: PathBuf,
    fast: bool,
    threads: Option<usize>,
    write_3d: bool,
    cfg: Option<PathBuf>,
    cascade_file: Option<bool>,
    date: Option<&Bound<'py, PyAny>>,
    resume: Option<PathBuf>,
    previous: Option<PathBuf>,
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
    let threads = if fast { thread_count(threads)? } else { 1 };
    for path in [Some(&trim_in), cfg.as_ref(), resume.as_ref(), previous.as_ref()].into_iter().flatten() {
        existing(path)?;
    }
    let settings = cfg.map(TrimSettings::read).transpose().map_err(|e| input_error(py, e))?;
    let options = Options { date: timestamp(date)?, cascade_file, settings, write_3d };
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
            srim_trim::resume(restore, &out_dir, &from, &options)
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
#[pyfunction]
#[pyo3(signature = (sr_in, out_dir, *, gui_report=false, date=None))]
fn run_sr<'py>(
    py: Python<'py>,
    sr_in: PathBuf,
    out_dir: PathBuf,
    gui_report: bool,
    date: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyDict>> {
    let date = calc_date(date)?;
    existing(&sr_in)?;
    let input = SrInput::read(&sr_in).map_err(|e| input_error(py, e))?;
    let start = Instant::now();
    let path = py.detach(|| srim_sr::run(&sr_in, &out_dir, date, gui_report.then_some(input.output_name.as_str())));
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
#[pyfunction]
#[pyo3(signature = (sr_in_path_or_text, *, gui_report=false, date=None))]
fn sr_report<'py>(
    py: Python<'py>,
    sr_in_path_or_text: &Bound<'py, PyAny>,
    gui_report: bool,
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
    let bytes = py.detach(|| srim_sr::report(&input, date, gui_report.then_some(input.output_name.as_str())));
    Ok(PyBytes::new(py, &bytes.map_err(|e| sr_failure(py, e))?))
}

/// TRIM's electronic stopping tables for a TRIM.IN file.
///
/// `projectiles` lists the ion and, for calculations with full cascades, the target
/// elements, each with its 1000 energies. `stopping_ev_per_ang[p][l][i]` belongs to
/// projectile `p` in layer `l` at `projectiles[p]["energy_kev"][i]`.
#[pyfunction]
fn stopping_table(py: Python<'_>, trim_in_path: PathBuf) -> PyResult<Bound<'_, PyDict>> {
    existing(&trim_in_path)?;
    let input = TrimInput::read(&trim_in_path).map_err(|e| input_error(py, e))?;
    let (setup, tables, grids) = py
        .detach(|| {
            let setup = StoppingSetup::from_trim_input(&input)?;
            let tables = StoppingTables::from_trim_input(&input)?;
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

/// Run every case directory of `reference_dir` and compare with the original's files.
///
/// `passed` tells whether all agree; only lines with the calculation date may differ.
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
    m.add_function(wrap_pyfunction!(verify_reference, m)?)
}
