//! Complete output files of the original SRModule.exe, SR.exe and TRIM.exe.

use srim_io::sha256_hex;
use srim_io::tables::ScoefTable;
use srim_io::trimin::{SrInput, TrimInput};
use srim_sr::{report, report_with, CalcDate, Coefficients, SrError, SrFailure, StoppingTables};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn data() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data")
}

struct Case {
    name: String,
    date: CalcDate,
    gui: Option<String>,
    outcome: String,
}

impl Case {
    fn all() -> Vec<Case> {
        let text = std::fs::read_to_string(data().join("cases.tsv")).unwrap();
        text.lines()
            .map(|line| {
                let f: Vec<&str> = line.split('\t').collect();
                let d: Vec<u16> = f[1].split('-').map(|v| v.parse().unwrap()).collect();
                Case {
                    name: f[0].into(),
                    date: CalcDate::new(d[0], d[1] as u8, d[2] as u8),
                    gui: (f[2] != "-").then(|| f[2].into()),
                    outcome: f[3].into(),
                }
            })
            .collect()
    }

    fn group(&self) -> &str {
        self.name.split('/').next().unwrap()
    }

    fn input(&self) -> SrInput {
        SrInput::read(data().join(&self.name).join("SR.IN")).unwrap()
    }

    fn expected(&self) -> Vec<u8> {
        std::fs::read(data().join(&self.name).join("expected.txt")).unwrap()
    }

    /// The date the original printed, so that the whole file can be compared.
    fn original_date(&self) -> CalcDate {
        const MONTHS: [&str; 12] = [
            "January", "February", "March", "April", "May", "June", "July", "August", "September", "October",
            "November", "December",
        ];
        let text = String::from_utf8(self.expected()).unwrap();
        let Some((_, rest)) = text.split_once("Calc. date   ---> ") else {
            return self.date;
        };
        let f: Vec<&str> = rest.split_ascii_whitespace().take(3).collect();
        let month = MONTHS.iter().position(|m| *m == f[0]).expect("English month") as u8 + 1;
        CalcDate::new(f[2].parse().unwrap(), month, f[1].trim_end_matches(',').parse().unwrap())
    }
}

/// `ok`, `loop`, the number of the run-time error or another message; and the file.
fn outcome(result: Result<Vec<u8>, SrFailure>) -> (String, Vec<u8>) {
    match result {
        Ok(bytes) => ("ok".into(), bytes),
        Err(SrFailure { error: SrError::NonTermination, partial }) => ("loop".into(), partial),
        Err(f) => (f.error.code().map_or(f.error.to_string(), |c| c.to_string()), f.partial),
    }
}

#[test]
fn every_original_sr_file() {
    let mut passed: BTreeMap<String, usize> = BTreeMap::new();
    let mut bad = Vec::new();
    for case in Case::all() {
        let (outcome, bytes) = outcome(report(&case.input(), case.original_date(), case.gui.as_deref()));
        let want = case.expected();
        if outcome == case.outcome && bytes == want {
            *passed.entry(case.group().into()).or_default() += 1;
        } else {
            let (g, w) = (bytes, want);
            let line = |v: &[u8], n: usize| {
                String::from_utf8_lossy(v).split("\r\n").nth(n).unwrap_or("<end>").to_string()
            };
            let n = (0..).find(|&n| line(&g, n) != line(&w, n) || line(&g, n) == "<end>").unwrap();
            bad.push(format!("{}: {outcome} (want {})\n  got  {}\n  want {}", case.name, case.outcome, line(&g, n), line(&w, n)));
        }
    }
    println!("identical SR files: {passed:?}, total {}", passed.values().sum::<usize>());
    assert!(bad.is_empty(), "{} differ:\n{}", bad.len(), bad[..bad.len().min(12)].join("\n"));
    assert_eq!(passed["reference"], 33);
}

#[test]
fn fuzz_tables_and_flushed_loop_prefix() {
    // sr098 reaches a failed lateral Sqr after the header. The forward
    // table terminates normally; sr099 has a mix of Integer and Double masses.
    let dir = data().join("fuzz");
    let cases = std::fs::read_to_string(dir.join("cases.tsv")).unwrap();
    // The last two inputs differ only in the spelling of 223 (Integer vs 223E0).
    assert_eq!(cases.lines().count(), 5);
    for line in cases.lines() {
        let mut fields = line.split('\t');
        let name = fields.next().unwrap();
        let input = SrInput::read(dir.join(format!("{name}.IN"))).unwrap();
        let (outcome, bytes) = outcome(report(&input, CalcDate::new(2026, 12, 24), None));
        assert_eq!((outcome.as_str(), sha256_hex(&bytes).as_str()), (fields.next().unwrap(), fields.next().unwrap()), "{name}");
    }
}

/// Tables and lists of the original with an edited SCOEF03.DAT, made by
/// `fuzz_oracle.py sr|list --scoef03 --seed 8`.
#[test]
fn edited_stopping_coefficients() {
    let dir = data().join("scoef03");
    let k = Coefficients::read(dir.join("SCOEF03.DAT")).unwrap();
    let date = CalcDate::new(2026, 12, 24);
    let cases = std::fs::read_to_string(dir.join("cases.tsv")).unwrap();
    assert_eq!(cases.lines().count(), 24 + 10);
    for line in cases.lines() {
        let [name, want, hash] = line.split('\t').collect::<Vec<_>>()[..] else { panic!("{line}") };
        let input = SrInput::read(dir.join(format!("{name}.IN"))).unwrap();
        let (got, bytes) = outcome(report_with(&k, &input, date, None));
        assert_eq!((got.as_str(), sha256_hex(&bytes).as_str()), (want, hash), "{name}");
        if name == "sr020" {
            // The stopping of phosphorus is negative for Cl of 140 to 180 keV, but that of
            // the whole target never is. The original stops before it writes anything.
            assert_eq!((want, bytes.len()), ("11", 0));
            assert!(report(&input, date, None).is_ok());
        }
    }
}

/// What single cells of SCOEF03.DAT do to the original, as (element, column, value).
#[test]
fn degenerate_stopping_coefficients() {
    let input = SrInput::read(data().join("reference/B_SR_H_Si/SR.IN")).unwrap();
    let calculate = |ion: (i32, f64), emax: i32, cells: &[(usize, usize, i32)]| {
        let mut table = ScoefTable::stock().unwrap();
        for &(z, column, value) in cells {
            table.rows[z - 1].coefficients[column - 1] = value.into();
        }
        let mut input = input.clone();
        (input.ion_z, input.ion_mass) = (ion.0.into(), srim_io::VbNum::Double(ion.1));
        (input.emin, input.emax) = (1.into(), emax.into());
        if emax == 0 {
            (input.emin, input.energies) = (0.into(), vec![20.into(), 3000.into()]);
        }
        outcome(report_with(&Coefficients::new(&table), &input, CalcDate::new(2026, 12, 24), None))
    };
    let (he, be, cl) = ((2, 4.003), (4, 9.012), (17, 34.969));
    let ion: Vec<_> = (41..=53).map(|column| (17, column, 0)).collect();
    let fit: Vec<_> = (21..=30).map(|column| (14, column, i32::from(column == 28))).collect();
    for (what, (outcome, bytes), want) in [
        ("Log(0)", calculate(cl, 1000, &[(14, 27, 0), (14, 28, 0)]), "5"),
        ("Log(-E)", calculate(cl, 1000, &[(14, 28, -1)]), "5"),
        ("Log(ionization potential 0)", calculate(he, 20000, &[(14, 67, 0)]), "5"),
        ("0 / 0", calculate(cl, 1000, &fit), "6"),
        ("E ^ 400", calculate(cl, 1000, &[(14, 22, 400)]), "6"),
        ("negative stopping", calculate(he, 1000, &[(14, 30, -9)]), "11"),
        ("E / 0 for no stopping", calculate(cl, 1000, &ion), "11"),
        ("x / 0 in the effective charge", calculate(be, 400000, &[(4, 91, 0), (4, 92, 0)]), "11"),
    ] {
        assert_eq!((outcome.as_str(), bytes.len()), (want, 0), "{what}");
    }
    // A list needs no range and prints a stopping of 0.
    assert_eq!(calculate(cl, 0, &ion).0, "ok");
    // Without any mass in column 4 the mass percentages are the atomic ones.
    assert_eq!(calculate(cl, 1000, &[(14, 4, 0)]), calculate(cl, 1000, &[]));
}

#[test]
fn named_run_time_errors() {
    let fail = |name: &str| {
        let si = SrInput::read(data().join("native").join(name).join("SR.IN")).unwrap();
        report(&si, CalcDate::new(2026, 1, 1), None).unwrap_err()
    };
    let overflow = fail("bnd_HAu8G");
    assert_eq!(overflow.error, SrError::Overflow(6));
    assert!(overflow.partial.is_empty());
    let sqr = fail("bnd_AuH2O");
    assert_eq!(sqr.error, SrError::InvalidProcedureCall(5));
    assert!(sqr.partial.is_empty());
}

#[test]
fn every_original_stopping_sav() {
    let reference = std::env::var_os("SRIM_REFERENCE").map(PathBuf::from).or_else(|| {
        Some(PathBuf::from(std::env::var_os("HOME")?).join("Documents/srim-py/reference"))
    });
    let (mut hashes, mut raw, mut bytes) = (0, 0, 0);
    for line in std::fs::read_to_string(data().join("stopping.tsv")).unwrap().lines() {
        let f: Vec<&str> = line.split('\t').collect();
        let input = TrimInput::read(data().join("stopping").join(format!("{}.IN", f[0]))).unwrap();
        let sav = StoppingTables::from_trim_input(&input).unwrap().to_sav();
        // The original file, where it is available, locates a difference.
        if let Some(want) = reference.as_ref().and_then(|r| std::fs::read(r.join(f[0]).join("STOPPING.sav")).ok()) {
            assert_eq!(sav.len(), want.len(), "{}", f[0]);
            if let Some(i) = (0..sav.len()).find(|&i| sav[i] != want[i]) {
                panic!("{}: byte {i} (cell {}) differs", f[0], i / 10);
            }
            raw += 1;
        }
        assert_eq!((sav.len().to_string(), sha256_hex(&sav)), (f[1].into(), f[2].into()), "{}", f[0]);
        hashes += 1;
        bytes += sav.len();
    }
    println!("identical STOPPING.sav: {hashes} by SHA-256, {raw} byte by byte, {bytes} bytes");
    assert_eq!(hashes, 32);
}

#[test]
fn run_writes_files_and_never_replaces_them() {
    let dir = std::env::temp_dir().join(format!("srim-sr-{}", std::process::id()));
    let case = Case::all().into_iter().find(|c| c.name == "reference/B_SR_H_Si").unwrap();
    let date = case.original_date();
    let sr_in = data().join("reference/B_SR_H_Si/SR.IN");
    let path = srim_sr::run(&sr_in, &dir, date, None).unwrap();
    assert_eq!(path.file_name().unwrap(), "B_SR_H_Si");
    assert_eq!(std::fs::read(&path).unwrap(), case.expected());
    assert!(matches!(srim_sr::run(&sr_in, &dir, date, None), Err(srim_sr::RunError::Io(_))));
    let failed = srim_sr::run(data().join("native/bnd_HAu8G/SR.IN"), &dir, date, None);
    assert!(matches!(failed, Err(srim_sr::RunError::Calculation(f)) if f.error == SrError::Overflow(6)));
    assert_eq!(std::fs::metadata(dir.join("HAu8G.txt")).unwrap().len(), 0);
    std::fs::remove_dir_all(&dir).unwrap();
}
