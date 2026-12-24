//! Use native `TRANSMIT.txt`, `BACKSCAT.txt` and `SPUTTER.txt` as `TRIM.DAT`.
//!
//! These reports carry a preamble before the ten header lines of a TRIM.DAT.

use crate::num::parse_f64;
use crate::text::{byte_lines, latin1_decode, split, splitlines, strip};
use crate::trimin::native_event_header_lines;
use crate::{Error, Result};
use std::collections::BTreeSet;
use std::io::Write;
use std::path::Path;

/// One event: the six-character label and Z, energy (eV), x, y, z
/// (Angstrom), cos x, cos y, cos z.
#[derive(Debug, Clone, PartialEq)]
pub struct EventRow {
    pub label: String,
    pub values: [f64; 8],
}

#[derive(Debug, Clone, PartialEq)]
pub struct EventInfo {
    pub title: String,
    /// 10 for a TRIM.DAT, more for a native report.
    pub header_lines: usize,
    pub rows: Vec<EventRow>,
    pub atomic_numbers: BTreeSet<i64>,
    pub max_energy_ev: f64,
    pub max_depth_ang: f64,
}

/// Validate every event row of a TRIM.DAT or a native event report.
pub fn inspect_event_input(data: &[u8]) -> Result<EventInfo> {
    let text = latin1_decode(data);
    let lines = splitlines(&text);
    if lines.len() < 10 {
        return Err(Error::format("TRIM.DAT requires its ten header lines"));
    }
    let header_lines = native_event_header_lines(&lines).unwrap_or(10);
    let mut rows = Vec::new();
    for line in &lines[header_lines..] {
        if strip(line).is_empty() {
            continue;
        }
        let bad = || Error::format("event rows require a six-byte name and eight finite numbers");
        let label: String = line.chars().take(6).collect();
        let fields: String = line.chars().skip(6).map(|c| if c == ',' { ' ' } else { c }).collect();
        let mut tokens: Vec<String> = split(&fields).into_iter().map(str::to_owned).collect();
        if line.starts_with("B ") && tokens.len() == 9 && tokens[2] == "-" {
            // BACKSCAT separates the minus sign of the depth from its digits.
            tokens.remove(2);
            tokens[2].insert(0, '-');
        }
        let values = tokens
            .iter()
            .map(|t| parse_f64(t).filter(|v| v.is_finite()))
            .collect::<Option<Vec<_>>>()
            .and_then(|v| v.try_into().ok())
            .filter(|_| label.chars().count() == 6)
            .ok_or_else(bad)?;
        rows.push(EventRow { label, values });
    }
    let largest = |k: usize| rows.iter().map(|r| r.values[k]).reduce(|a, b| if b > a { b } else { a }).unwrap_or(0.0);
    Ok(EventInfo {
        title: lines[header_lines - 3].to_owned(),
        header_lines,
        atomic_numbers: rows.iter().map(|r| r.values[0] as i64).collect(),
        max_energy_ev: largest(1),
        max_depth_ang: largest(2),
        rows,
    })
}

/// A native report reduced to its last ten header lines and all event bytes.
///
/// The event tokens are not changed, so TRIM can still reject them, for
/// example the separated depth sign of BACKSCAT.
pub fn convert_event_bytes(data: &[u8]) -> Result<Vec<u8>> {
    let info = inspect_event_input(data)?;
    if info.header_lines <= 10 {
        return Err(Error::format("expected a native event-output header"));
    }
    Ok(byte_lines(data).get(info.header_lines - 10..).unwrap_or_default().concat())
}

fn named(path: &Path) -> impl Fn(std::io::Error) -> Error + '_ {
    move |e| Error::Io(e.kind(), format!("{}: {e}", path.display()))
}

/// Create `destination`, which must not exist yet.
fn write_new(destination: &Path, data: &[u8]) -> Result<()> {
    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent).map_err(named(parent))?;
    }
    let file = std::fs::OpenOptions::new().write(true).create_new(true).open(destination);
    file.and_then(|mut f| f.write_all(data)).map_err(named(destination))
}

/// Validate `source`, then copy its bytes unchanged to a new file.
pub fn copy_event_input(source: impl AsRef<Path>, destination: impl AsRef<Path>) -> Result<EventInfo> {
    let data = std::fs::read(&source).map_err(named(source.as_ref()))?;
    let info = inspect_event_input(&data)?;
    write_new(destination.as_ref(), &data)?;
    Ok(info)
}

/// Write [`convert_event_bytes`] of `source` to a new file. The returned
/// header length is that of the source.
pub fn convert_event_output(source: impl AsRef<Path>, destination: impl AsRef<Path>) -> Result<EventInfo> {
    let data = std::fs::read(&source).map_err(named(source.as_ref()))?;
    let info = inspect_event_input(&data)?;
    write_new(destination.as_ref(), &convert_event_bytes(&data)?)?;
    Ok(info)
}
