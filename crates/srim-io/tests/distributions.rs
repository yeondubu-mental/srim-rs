//! The TRIM distribution files compared with native SRIM-2013 output, and the
//! event converter compared with Python (tools/gen_distributions.py).
//!
//! `SRIM_IO_GOLDEN` and `SRIM_PY_ROOT` work as in `differential.rs`. None of
//! the eight files contains a date, so every byte is compared.

use srim_io::checkpoint::{find_file, RestoreArrays, Tdata, Variant};
use srim_io::event_input::{convert_event_bytes, convert_event_output, copy_event_input, inspect_event_input};
use srim_io::trim_output::{DistributionFile, DistributionState, RunTotals};
use srim_io::trimin::{TrimDat, TrimInput};
use srim_io::{sha256_hex, VbNum};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn golden(name: &str) -> PathBuf {
    std::env::var_os("SRIM_IO_GOLDEN")
        .map_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden"), PathBuf::from)
        .join(name)
}

fn rows(name: &str) -> Vec<Vec<String>> {
    let text = std::fs::read_to_string(golden(name)).unwrap();
    text.lines().map(|l| l.split('\t').map(str::to_owned).collect()).collect()
}

fn reference_root() -> PathBuf {
    std::env::var_os("SRIM_PY_ROOT").map_or_else(
        || PathBuf::from(std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).unwrap_or_default()).join("Documents/srim-py"),
        PathBuf::from,
    )
}

fn variant(s: &str) -> Variant {
    let double = |s: &str| f64::from_bits(u64::from_str_radix(s, 16).unwrap());
    match s.as_bytes()[0] {
        b'e' => Variant::Empty,
        b'i' => VbNum::Int(s[1..].parse().unwrap()).into(),
        b'd' => Variant::R8(double(&s[1..])),
        b's' => Variant::R4(double(&s[2..]) as f32),
        _ => panic!("{s}"),
    }
}

fn totals(s: &str) -> RunTotals {
    let v: Vec<Variant> = s.split(' ').map(variant).collect();
    let count = |i: usize| v[i].as_f64() as i32;
    RunTotals {
        completed: count(0),
        last_energy: v[1],
        backscattered: count(2),
        transmitted: count(3),
        vacancies: v[4],
        replacements: v[5],
        vacancies_per_ion: v[6],
        mean: [v[7], v[8], v[9]],
        spread: [v[10], v[11], v[12]],
        moments: [13, 14, 15, 16].map(|i| v[i].as_f64()),
    }
}

/// One saved run and the files native TRIM wrote for it.
struct Bundle {
    name: String,
    reference: bool,
    native: PathBuf,
    restore: PathBuf,
    dat: Option<PathBuf>,
    input: TrimInput,
    arrays: RestoreArrays,
    totals: Option<RunTotals>,
}

/// The available runs, and the number of those missing on this machine.
fn bundles() -> (Vec<Bundle>, usize) {
    let (root, mut found, mut missing) = (reference_root(), Vec::new(), 0);
    for r in rows("distributions.tsv") {
        let reference = r[0] == "reference";
        let restore = if reference { golden(&r[2]) } else { root.join(&r[2]) };
        let native = root.join(&r[1]);
        if !native.is_dir() || !restore.is_dir() {
            missing += 1;
            continue;
        }
        let dims: Vec<usize> = r[3].split(' ').map(|v| v.parse().unwrap()).collect();
        found.push(Bundle {
            name: r[1].clone(),
            reference,
            input: TrimInput::read(find_file(&restore, "TRIMIN.sav").unwrap()).unwrap(),
            arrays: RestoreArrays::read(&restore, dims[0], dims[1], dims[2]).unwrap(),
            dat: (r[4] != "-").then(|| root.join(&r[4])),
            totals: (r[5] != "-").then(|| totals(&r[5])),
            native,
            restore,
        });
    }
    (found, missing)
}

impl Bundle {
    fn title(&self) -> Option<String> {
        (self.input.cascade >= 4)
            .then(|| TrimDat::open(self.dat.as_ref().unwrap(), 0, true).unwrap().title().to_owned())
    }

    fn state(&self, totals: RunTotals) -> DistributionState<'_> {
        DistributionState::new(&self.input, &self.arrays, totals, self.title().as_deref())
            .unwrap_or_else(|e| panic!("{}: {e:?}", self.name))
    }
}

fn first_difference(actual: &[u8], expected: &[u8]) -> String {
    let lines = |b: &[u8]| b.split(|c| *c == b'\n').map(|l| String::from_utf8_lossy(l).into_owned()).collect::<Vec<_>>();
    let (a, e) = (lines(actual), lines(expected));
    let i = (0..a.len().max(e.len())).find(|i| a.get(*i) != e.get(*i)).unwrap_or(0);
    format!("line {}\n    actual   {:?}\n    expected {:?}", i + 1, a.get(i), e.get(i))
}

/// The largest difference between two texts in units of a number's last printed
/// digit, as (tables and averages, skewness and kurtosis). `None` if they differ
/// in anything but digits.
fn last_digits(actual: &[u8], expected: &[u8]) -> Option<(i64, i64)> {
    let (a, e) = (String::from_utf8_lossy(actual), String::from_utf8_lossy(expected));
    let (a, e): (Vec<_>, Vec<_>) = (a.split('\n').collect(), e.split('\n').collect());
    let mut largest = (0, 0);
    if a.len() != e.len() {
        return None;
    }
    for (a, e) in a.iter().zip(&e).filter(|(a, e)| a != e) {
        let (x, y): (Vec<_>, Vec<_>) = (a.split_whitespace().collect(), e.split_whitespace().collect());
        if x.len() != y.len() {
            return None;
        }
        let shape = a.contains("Skewne-") || a.contains("Kurtosis");
        for (x, y) in x.iter().zip(&y).filter(|(x, y)| x != y) {
            let (x, y) = (x.split_once('E').unwrap_or((x, "")), y.split_once('E').unwrap_or((y, "")));
            let digits = |s: &str| s.replace('.', "").parse::<i64>().ok();
            if x.1 != y.1 || x.0.find('.') != y.0.find('.') {
                return None;
            }
            let units = (digits(x.0)? - digits(y.0)?).abs();
            let slot = if shape { &mut largest.1 } else { &mut largest.0 };
            *slot = units.max(*slot);
        }
    }
    Some(largest)
}

#[derive(Default)]
struct Tally {
    runs: usize,
    files: usize,
    bytes: usize,
    failures: Vec<(DistributionFile, String)>,
    /// Largest differences found by `last_digits`.
    units: (i64, i64),
    unexplained: Vec<String>,
}

impl Tally {
    fn compare(&mut self, name: &str, state: &DistributionState, native: &Path) {
        self.runs += 1;
        for file in DistributionFile::ALL {
            let Ok(path) = find_file(native, file.file_name()) else { continue };
            let expected = std::fs::read(path).unwrap();
            let actual = state.render(file).unwrap_or_else(|e| panic!("{name} {}: {e:?}", file.file_name()));
            self.files += 1;
            self.bytes += expected.len();
            if actual != expected {
                match last_digits(&actual, &expected) {
                    Some((a, b)) => self.units = (self.units.0.max(a), self.units.1.max(b)),
                    None => self.unexplained.push(format!("{name} {}", file.file_name())),
                }
                self.failures.push((file, format!("{name} {}: {}", file.file_name(), first_difference(&actual, &expected))));
            }
        }
    }
    fn report(&self, name: &str) {
        println!("{name}: {} runs, {} files, {} bytes, {} files differ", self.runs, self.files, self.bytes, self.failures.len());
    }
}

/// Saved tallies with the unrounded statistics of the run.
#[test]
fn native_files_from_exact_statistics() {
    let (bundles, missing) = bundles();
    if bundles.is_empty() {
        eprintln!("WARNING: no native runs in {}, nothing tested", reference_root().display());
        return;
    }
    let (mut saved, mut reference) = (Tally::default(), Tally::default());
    for b in &bundles {
        let Some(totals) = &b.totals else { continue };
        let tally = if b.reference { &mut reference } else { &mut saved };
        tally.compare(&b.name, &b.state(totals.clone()), &b.native);
    }
    saved.report("native Restore directories");
    reference.report("reference runs");
    println!("{missing} runs not available");
    let failures: Vec<_> = saved.failures.iter().chain(&reference.failures).map(|f| f.1.as_str()).collect();
    assert!(failures.is_empty(), "{}", failures[..failures.len().min(12)].join("\n"));
    assert!(saved.files > 0);
}

/// Restore directories alone. TDATA.sav rounds the depth sums.
#[test]
fn native_files_from_restore_directories() {
    let (bundles, _) = bundles();
    if bundles.is_empty() {
        eprintln!("WARNING: no native runs in {}, nothing tested", reference_root().display());
        return;
    }
    let mut tally = Tally::default();
    for b in bundles.iter().filter(|b| !b.reference) {
        let tdata = Tdata::read(&b.restore).unwrap();
        let state = DistributionState::from_restore(&b.input, &b.arrays, &tdata, b.title().as_deref()).unwrap();
        tally.compare(&b.name, &state, &b.native);
    }
    tally.report("Restore directories without other data");
    for f in &tally.failures {
        println!("  {}", f.1);
    }
    assert!(tally.files > 0);
    println!("  largest last-digit differences: {} units, skewness/kurtosis {} units", tally.units.0, tally.units.1);
    assert!(tally.unexplained.is_empty(), "{}", tally.unexplained.join("\n"));
    assert!(tally.units.0 <= 9 && tally.units.1 <= 9, "{:?}", tally.units);
}

/// Changed statistics with real tallies, compared with the Python writers.
#[test]
fn varied_statistics() {
    let (bundles, _) = bundles();
    let bundles: BTreeMap<_, _> = bundles.iter().map(|b| (b.name.as_str(), b)).collect();
    let (mut files, mut failures) = (0, Vec::new());
    for r in rows("distributions_varied.tsv") {
        let Some(b) = bundles.get(r[0].as_str()) else { continue };
        let state = b.state(totals(&r[1]));
        for (file, digest) in DistributionFile::ALL.into_iter().zip(r[2].split(' ')) {
            files += 1;
            if sha256_hex(&state.render(file).unwrap()) != digest {
                failures.push(format!("{} {} {}", r[0], file.file_name(), r[1]));
            }
        }
    }
    println!("varied statistics: {files} files, {} differ", failures.len());
    assert!(failures.is_empty(), "{}", failures[..failures.len().min(12)].join("\n"));
}

/// Same text as `event_dump` in tools/gen_distributions.py.
fn event_dump(data: &[u8]) -> String {
    let Ok(info) = inspect_event_input(data) else { return "ERR\tERR".into() };
    let real = |v: f64| format!("d{:016x}", v.to_bits());
    let rows: Vec<String> = info
        .rows
        .iter()
        .map(|r| format!("{} {}", r.label, r.values.map(real).join(" ")))
        .collect();
    let hex: String = info.title.bytes().map(|b| format!("{b:02x}")).collect();
    let numbers: Vec<String> = info.atomic_numbers.iter().map(i64::to_string).collect();
    format!(
        "{hex}|{}|{}|{}|{}|{}|{}\t{}",
        info.header_lines,
        info.rows.len(),
        numbers.join(","),
        real(info.max_energy_ev),
        real(info.max_depth_ang),
        sha256_hex(rows.join("\n").as_bytes()),
        convert_event_bytes(data).map_or("ERR".into(), |b| sha256_hex(&b))
    )
}

#[test]
fn event_files_match_python() {
    let (mut files, mut bytes, mut missing, mut converted, mut failures) = (0, 0, 0, 0, Vec::new());
    for r in rows("event_files.tsv") {
        let Ok(data) = std::fs::read(reference_root().join(&r[0])) else {
            missing += 1;
            continue;
        };
        files += 1;
        bytes += data.len();
        converted += usize::from(r[2] != "ERR");
        if event_dump(&data) != r[1..].join("\t") {
            failures.push(r[0].clone());
        }
    }
    let changed = rows("event_mutated.tsv");
    let refused = changed.iter().filter(|r| r[1] == "ERR").count();
    for r in &changed {
        let data: Vec<u8> = (0..r[0].len()).step_by(2).map(|i| u8::from_str_radix(&r[0][i..i + 2], 16).unwrap()).collect();
        let actual = event_dump(&data);
        if actual != r[1..].join("\t") {
            failures.push(format!("{:?}\n  {actual}\n  {}", String::from_utf8_lossy(&data), r[1..].join("\t")));
        }
    }
    println!(
        "events: {files} files ({bytes} bytes, {converted} converted, {missing} not available), {} changed files ({refused} refused), {} mismatches",
        changed.len(),
        failures.len()
    );
    assert!(failures.is_empty(), "{}", failures[..failures.len().min(5)].join("\n"));
}

/// Conversions that native TRIM accepted or rejected as TRIM.DAT, and the file rules.
#[test]
fn event_conversion_writes_new_files() {
    let followup = reference_root().join("tools/fixtures/session07_flows/followup");
    if !followup.is_dir() {
        println!("event fixtures not available");
        return;
    }
    let scratch = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("events");
    let _ = std::fs::remove_dir_all(&scratch);
    for (name, header) in [("backscat", 12), ("sputter", 34)] {
        let raw = followup.join(format!("raw_{name}_events/TRIM.DAT"));
        let native = followup.join(format!("converted_{name}_events/TRIM.DAT"));
        let (copied, converted) = (scratch.join(name).join("raw.DAT"), scratch.join(name).join("TRIM.DAT"));
        assert_eq!(copy_event_input(&raw, &copied).unwrap().header_lines, header);
        let info = convert_event_output(&raw, &converted).unwrap();
        assert_eq!((info.header_lines, info.rows.len()), (header, 2));
        assert_eq!(std::fs::read(&copied).unwrap(), std::fs::read(&raw).unwrap());
        assert_eq!(std::fs::read(&converted).unwrap(), std::fs::read(&native).unwrap());
        assert_eq!(inspect_event_input(&std::fs::read(&converted).unwrap()).unwrap().rows, info.rows);
        // Neither an existing file nor an already converted one is accepted.
        assert!(convert_event_output(&raw, &converted).is_err());
        assert!(convert_event_output(&converted, scratch.join("again.DAT")).is_err());
        assert!(!scratch.join("again.DAT").exists());
    }
}
