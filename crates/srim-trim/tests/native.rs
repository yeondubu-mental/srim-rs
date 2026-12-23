//! Runs whose complete output the Python port's tests check against the original
//! TRIM.exe: errors, random-number counts and the SHA-256 of every file.
//!
//! `tools/export_native.py` writes `tests/native`: the cases, and every input as a
//! blob named by its hash.

use srim_io::sha256_hex;
use srim_io::trimin::TrimSettings;
use srim_trim::{resume, run, Options, Resume, Timestamp, TrimError, FILES_3D};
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
        write_3d: fresh || resume_3d,
    });
    let result = options.and_then(|options| {
        if fresh {
            return run(work.join("in/TRIM.IN"), &out, &options);
        }
        let (trim_in, trim_dat, previous) = (work.join("in/TRIM.IN"), work.join("in/TRIM.DAT"), work.join("previous"));
        let from = Resume {
            trim_in: trim_in.exists().then_some(&trim_in),
            trim_dat: trim_dat.exists().then_some(&trim_dat),
            previous_outputs: previous.exists().then_some(&previous),
        };
        resume(work.join("restore"), &out, &from, &options)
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

#[test]
fn native_sessions() {
    let cases = cases(CASES);
    assert_eq!(cases.len(), 362);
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
