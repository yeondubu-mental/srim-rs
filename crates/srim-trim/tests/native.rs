//! Runs whose complete output the Python port's tests check against the original
//! TRIM.exe: errors, random-number counts and the SHA-256 of every file.
//!
//! `tests/native` holds the cases, and every input as a blob named by its hash. The
//! `fuzz.*` cases come from `tools/fuzz_oracle.py`. Their 3D files were not made
//! (`no_3d`), and all date lines are set to one time. Those with `scoef03` were
//! calculated with the edited table of the srim-sr tests.

use srim_io::sha256_hex;
use srim_io::tables::ScoefTable;
use srim_io::trim_output::DistributionFile;
use srim_io::trimin::{TrimInput, TrimSettings};
use srim_sr::Coefficients;
use srim_trim::{resume, resume_with_distributions, run, Options, Resume, Timestamp, TrimError, FILES_3D, RESTORE_DIRECTORY};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

type Rows<'a> = Vec<Vec<&'a str>>;

/// The input `@name`.
fn blob(source: &str) -> Vec<u8> {
    let name = source.strip_prefix('@').unwrap();
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/native/blobs").join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn hashes(directory: &Path, base: &Path, out: &mut BTreeMap<String, String>) {
    let Ok(entries) = std::fs::read_dir(directory) else { return };
    for entry in entries {
        let path = entry.unwrap().path();
        if path.is_dir() {
            hashes(&path, base, out);
        } else {
            let name = path.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/").to_lowercase();
            out.insert(name, sha256_hex(&std::fs::read(&path).unwrap()));
        }
    }
}

/// Recreate the checkpoint instead of storing the tallies. Only event files
/// survive the first run in the oracle's automatic-resume tests.
fn checkpoint(work: &Path, total: &str, options: &Options) {
    let previous = work.join("previous");
    run(work.join("in/TRIM.IN"), &previous, options).expect("first run");
    let restore = work.join("restore");
    std::fs::rename(previous.join(RESTORE_DIRECTORY), &restore).unwrap();
    for file in DistributionFile::ALL {
        std::fs::remove_file(previous.join(file.file_name())).unwrap();
    }
    // Mirror edited(..., 10, ...) in fuzz_oracle.py, preserving all Latin-1 bytes.
    let path = restore.join("TDATA.sav");
    let mut data = std::fs::read(&path).unwrap();
    let start = data.iter().enumerate().filter(|(_, c)| **c == b'\n').nth(8).unwrap().0 + 1;
    let end = start + data[start..].iter().position(|&c| c == b'\r').unwrap();
    let mut fields: Vec<_> = std::str::from_utf8(&data[start..end]).unwrap().split_ascii_whitespace().collect();
    fields[1] = total;
    let line = format!(" {}", fields.join("  "));
    data.splice(start..end, line.bytes());
    std::fs::write(path, data).unwrap();
}

/// The differences of one case, empty if it agrees.
fn check(rows: &Rows, work: &Path, resume_3d: bool) -> Vec<String> {
    let _ = std::fs::remove_dir_all(work);
    std::fs::create_dir_all(work).unwrap();
    let one = |key: &str| rows.iter().find(|r| r[0] == key).map(|r| r[1]);
    let put = |path: PathBuf, source: &str| {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, blob(source)).unwrap();
    };
    for row in rows {
        match row[0] {
            "run" | "trim_in" => put(work.join("in/TRIM.IN"), row[1]),
            "dat" => put(work.join("in/TRIM.DAT"), row[1]),
            "restore" | "previous" => put(work.join(row[0]).join(row[1]), row[2]),
            _ => {}
        }
    }
    let fresh = one("run").is_some();
    let out = work.join("out");
    // A TRIM.cfg can already stop the original while it loads.
    let settings = one("cfg").map(|c| TrimSettings::parse(&blob(c))).transpose();
    let options = settings.map_err(TrimError::from).map(|settings| Options {
        date: Timestamp::parse(one("date").unwrap()).unwrap(),
        cascade_file: one("cascade_file").map(|v| v == "yes"),
        settings,
        coefficients: one("scoef03").map(|_| {
            let table = concat!(env!("CARGO_MANIFEST_DIR"), "/../srim-sr/tests/data/scoef03/SCOEF03.DAT");
            Coefficients::read(table).unwrap()
        }),
        write_3d: (fresh && one("no_3d").is_none()) || resume_3d,
    });
    let result = options.and_then(|options| {
        if fresh {
            return run(work.join("in/TRIM.IN"), &out, &options);
        }
        let total = one("resume_total");
        if let Some(n) = total {
            checkpoint(work, n, &options);
        }
        let (trim_in, trim_dat, previous) = (work.join("in/TRIM.IN"), work.join("in/TRIM.DAT"), work.join("previous"));
        let from = Resume {
            trim_in: trim_in.exists().then_some(&trim_in),
            trim_dat: trim_dat.exists().then_some(&trim_dat),
            previous_outputs: previous.exists().then_some(&previous),
        };
        if total.is_some() {
            resume_with_distributions(work.join("restore"), &out, &from, &options)
        } else {
            resume(work.join("restore"), &out, &from, &options)
        }
    });

    let mut bad = Vec::new();
    let error = match &result {
        Ok(_) => "-".to_owned(),
        Err(e) => e.code().map_or_else(|| e.to_string(), |c| c.to_string()),
    };
    if Some(error.as_str()) != one("error") {
        bad.push(format!("error {error}, expected {:?}", one("error")));
    }
    if let (Ok(s), Some(rng)) = (&result, one("rng")) {
        if s.random_numbers.to_string() != rng {
            bad.push(format!("{} random numbers, expected {rng}", s.random_numbers));
        }
    }
    let mut expected = BTreeMap::new();
    for row in rows.iter().filter(|r| r[0] == "out" || r[0] == "3d") {
        expected.insert(row[1].to_lowercase(), row[2].to_owned());
    }
    let mut actual = BTreeMap::new();
    hashes(&out, &out, &mut actual);
    for (name, hash) in &expected {
        match actual.get(name) {
            None => bad.push(format!("missing {name}")),
            Some(h) if h != hash => bad.push(format!("differs {name}")),
            _ => {}
        }
    }
    bad.extend(actual.keys().filter(|n| !expected.contains_key(*n)).map(|n| format!("extra {n}")));
    bad
}

fn cases(text: &str) -> Vec<(&str, Rows<'_>)> {
    let mut cases: Vec<(&str, Rows)> = Vec::new();
    for line in text.lines() {
        let row: Vec<&str> = line.split('\t').collect();
        if row[0] == "case" {
            cases.push((row[1], Vec::new()));
        } else {
            cases.last_mut().unwrap().1.push(row);
        }
    }
    cases
}

const CASES: &str = include_str!("native/cases.tsv");

/// A run stopped after 20 ions and resumed to 40 gives the Recoil-3D.txt of the
/// original's uninterrupted run.
#[test]
fn resumed_run_writes_the_3d_files() {
    let cases = cases(CASES);
    let of_test = |(name, _): &&(&str, Rows)| name.contains("out_of_window_recoils");
    let (_, rows) = cases.iter().filter(of_test).find(|(_, r)| r[0][0] == "resume").unwrap();
    let source = rows.iter().find(|r| r[0] == "trim_in").unwrap()[1];
    let (_, fresh) = cases.iter().find(|(_, r)| r[0] == ["run", source]).unwrap();
    let want = fresh.iter().find(|r| r[0] == "3d" && r[1] == "Recoil-3D.txt").unwrap()[2];
    let work = std::env::temp_dir().join(format!("srim-native-3d-{}", std::process::id()));
    let bad = check(rows, &work, true);
    let extra: Vec<String> = FILES_3D.iter().map(|n| format!("extra {}", n.to_lowercase())).collect();
    assert!(bad.len() == 7 && extra.iter().all(|e| bad.contains(e)), "{bad:?}");
    assert_eq!(sha256_hex(&std::fs::read(work.join("out/Recoil-3D.txt")).unwrap()), want);
    std::fs::remove_dir_all(&work).unwrap();
}

/// Unlike SRModule, TRIM calculates on with an electronic stopping of 0 or less. Only a
/// failing `Log` or division in the stopping powers ends it, before it opens a file.
#[test]
fn degenerate_stopping_coefficients() {
    let work = std::env::temp_dir().join(format!("srim-native-scoef03-{}", std::process::id()));
    let input = TrimInput::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fast/thin_ne_si.in")).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    let run = |ion: (i32, i32), energy: i32, cells: &[(usize, usize, i32)]| {
        let mut table = ScoefTable::stock().unwrap();
        for &(z, column, value) in cells {
            table.rows[z - 1].coefficients[column - 1] = value.into();
        }
        let mut input = input.clone();
        (input.ion_z, input.ion_mass, input.energy, input.number_ions) = (ion.0, ion.1.into(), energy.into(), 5.into());
        input.write(work.join("TRIM.IN")).unwrap();
        let options = Options { coefficients: Some(Coefficients::new(&table)), ..Options::default() };
        let result = run(work.join("TRIM.IN"), work.join("out"), &options);
        let files = std::fs::read_dir(work.join("out")).map_or(0, |files| files.count());
        let _ = std::fs::remove_dir_all(work.join("out"));
        (result.map_or_else(|e| e.code().unwrap_or_else(|| panic!("{e}")), |_| 0), files > 0)
    };
    let fit: Vec<_> = (21..=30).map(|column| (14, column, i32::from(column == 28))).collect();
    let (he, be, cl) = ((2, 4), (4, 9), (17, 35));
    assert_eq!(run(cl, 100, &[(14, 28, -1)]), (5, false), "Log(-E)");
    assert_eq!(run(cl, 100, &fit), (6, false), "0 / 0");
    assert_eq!(run(be, 400000, &[(4, 91, 0), (4, 92, 0)]), (11, false), "x / 0 in the effective charge");
    assert_eq!(run(he, 100, &[(14, 30, -9)]), (0, true), "negative stopping");
    assert_eq!(run(cl, 100, &[(14, 25, 0)]), (0, true), "no stopping");
    std::fs::remove_dir_all(&work).unwrap();
}

#[test]
fn native_sessions() {
    let cases = cases(CASES);
    assert_eq!(cases.len(), 362 + 21 + 5 + 5 + 17 + 4);
    let filter = &std::env::var("SRIM_NATIVE_CASE").unwrap_or_default();
    let work = std::env::temp_dir().join(format!("srim-native-{}", std::process::id()));
    let (next, files) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let failures = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for t in 0..std::thread::available_parallelism().map_or(1, |n| n.get()) {
            let (work, cases, next, files, failures) = (work.join(t.to_string()), &cases, &next, &files, &failures);
            scope.spawn(move || {
                while let Some((name, rows)) = cases.get(next.fetch_add(1, Ordering::Relaxed)) {
                    if !name.contains(filter.as_str()) {
                        continue;
                    }
                    let bad = check(rows, &work, false);
                    files.fetch_add(rows.iter().filter(|r| r[0] == "out" || r[0] == "3d").count(), Ordering::Relaxed);
                    if !bad.is_empty() {
                        failures.lock().unwrap().push(format!("{name}: {}", bad.join("; ")));
                    }
                }
            });
        }
    });
    if std::env::var_os("SRIM_NATIVE_KEEP").is_none() {
        let _ = std::fs::remove_dir_all(&work);
    }
    let mut failures = failures.into_inner().unwrap();
    failures.sort();
    println!("{} of {} native cases agree, {} files", cases.len() - failures.len(), cases.len(), files.into_inner());
    assert!(failures.is_empty(), "{} cases differ:\n{}", failures.len(), failures.join("\n"));
}
