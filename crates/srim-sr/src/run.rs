//! SR.IN to output bytes and files.

use crate::error::SrError;
use crate::sr_text::{render_list, render_table, CalcDate};
use crate::srmodule::{calculate_table, calculate_with, is_list, SrTable};
use crate::stopping::Coefficients;
use srim_io::trimin::SrInput;
use std::fmt;
use std::io::Write;
use std::path::{Path, PathBuf};

/// VB flushes its file buffer in blocks of this size. A run that stops on an
/// error box or never ends leaves only the full blocks on disk.
pub const FLUSH_BYTES: usize = 512;

/// A failed calculation and the bytes the original leaves in its output file.
#[derive(Debug, Clone, PartialEq)]
pub struct SrFailure {
    pub error: SrError,
    pub partial: Vec<u8>,
}

impl fmt::Display for SrFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.error.fmt(f)
    }
}

impl std::error::Error for SrFailure {}

impl From<SrError> for SrFailure {
    fn from(error: SrError) -> Self {
        SrFailure { error, partial: Vec::new() }
    }
}

/// Calculate and render with the stock data.
///
/// `gui_filename` selects the SR.exe report (`--gui-report`), range tables only.
pub fn report(si: &SrInput, date: CalcDate, gui_filename: Option<&str>) -> Result<Vec<u8>, SrFailure> {
    report_with(Coefficients::stock(), si, date, gui_filename)
}

/// [`report`] with another SCOEF03 table.
pub fn report_with(k: &Coefficients, si: &SrInput, date: CalcDate, gui_filename: Option<&str>) -> Result<Vec<u8>, SrFailure> {
    if gui_filename.is_some() && is_list(si) {
        return Err(SrError::Unsupported("the SR.exe report covers range tables only".into()).into());
    }
    let result = if gui_filename.is_some() { calculate_table(k, si, true) } else { calculate_with(k, si) };
    match result {
        Ok(table) if table.list_mode => Ok(render_list(&table, k)?),
        Ok(table) => Ok(render_table(&table, k, date, gui_filename, true)?),
        Err((error, partial)) => Err(failure(k, error, partial, date, gui_filename.is_some())),
    }
}

fn failure(k: &Coefficients, error: SrError, partial: Option<Box<SrTable>>, date: CalcDate, gui: bool) -> SrFailure {
    let mut bytes = match partial {
        Some(table) if !gui => render_table(&table, k, date, None, false).unwrap_or_default(),
        _ => Vec::new(),
    };
    bytes.truncate(bytes.len() / FLUSH_BYTES * FLUSH_BYTES);
    SrFailure { error, partial: bytes }
}

#[derive(Debug)]
pub enum RunError {
    Input(srim_io::Error),
    /// The calculation failed; the output file holds what the original leaves.
    Calculation(SrFailure),
    Io(std::io::Error),
}

impl fmt::Display for RunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RunError::Input(e) => write!(f, "SR.IN: {e}"),
            RunError::Calculation(e) => e.fmt(f),
            RunError::Io(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for RunError {}

/// Read `sr_in`, calculate, and write a new file into `output_dir`.
///
/// Existing files are never replaced. After a run-time error or the endless
/// loop the new file holds the flushed prefix, as with the original.
pub fn run(
    sr_in: impl AsRef<Path>,
    output_dir: impl AsRef<Path>,
    date: CalcDate,
    gui_filename: Option<&str>,
) -> Result<PathBuf, RunError> {
    run_with(Coefficients::stock(), sr_in, output_dir, date, gui_filename)
}

/// [`run`] with another SCOEF03 table.
pub fn run_with(
    k: &Coefficients,
    sr_in: impl AsRef<Path>,
    output_dir: impl AsRef<Path>,
    date: CalcDate,
    gui_filename: Option<&str>,
) -> Result<PathBuf, RunError> {
    let si = SrInput::read(sr_in).map_err(RunError::Input)?;
    let name = gui_filename.unwrap_or(&si.output_name);
    if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\']) {
        return Err(RunError::Calculation(SrError::input("the output name must be a plain file name").into()));
    }
    let path = output_dir.as_ref().join(name);
    let write = |bytes: &[u8]| -> std::io::Result<()> {
        std::fs::create_dir_all(output_dir.as_ref())?;
        std::fs::OpenOptions::new().write(true).create_new(true).open(&path)?.write_all(bytes)
    };
    if path.exists() {
        return Err(RunError::Io(std::io::Error::new(std::io::ErrorKind::AlreadyExists, name.to_owned())));
    }
    match report_with(k, &si, date, gui_filename) {
        Ok(bytes) => {
            write(&bytes).map_err(RunError::Io)?;
            Ok(path)
        }
        Err(f) => {
            let native = f.error.code().is_some() || f.error == SrError::NonTermination;
            if native && gui_filename.is_none() {
                write(&f.partial).map_err(RunError::Io)?;
            }
            Err(RunError::Calculation(f))
        }
    }
}
