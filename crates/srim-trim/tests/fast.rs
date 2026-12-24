//! The fast mode against the strict one: batches with different seeds, compared
//! by the standard error of their means.

use srim_io::trimin::TrimInput;
use srim_trim::{run, run_fast, Options, Summary};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

type Sample = BTreeMap<String, f64>;

const BATCHES: i32 = 24;

fn work(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("srim-fast-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn input(name: &str, ions: i32, seed: i32) -> TrimInput {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fast").join(name);
    let mut input = TrimInput::read(path).unwrap();
    input.number_ions = ions.into();
    input.autosave = ions;
    input.file_collisions = 0;
    input.file_exyz = 0.into();
    // The two generators multiply their seeds, so unrelated seeds are far apart.
    input.seed1 = 100_003 * seed + 17;
    input.seed2 = 77_777 * seed + 5;
    input
}

/// Sum of every column of a depth table in each quarter of the depth.
fn columns(directory: &Path, sample: &mut Sample) {
    for name in ["RANGE.txt", "IONIZ.txt", "PHONON.txt", "E2RECOIL.txt", "VACANCY.txt", "NOVAC.txt", "LATERAL.txt"] {
        let bytes = std::fs::read(directory.join(name)).unwrap();
        let text: String = bytes.iter().map(|b| char::from(*b)).collect();
        let rows: Vec<Vec<f64>> = text
            .lines()
            .filter_map(|l| l.split_whitespace().map(|v| v.parse().ok()).collect::<Option<Vec<f64>>>())
            .filter(|r| r.len() > 1)
            .collect();
        // NOVAC.txt has no table after a Kinchin-Pease run.
        assert!(rows.len() == 100 || (name == "NOVAC.txt" && rows.is_empty()), "{name}: {} rows", rows.len());
        for (k, row) in rows.iter().enumerate() {
            for (j, v) in row.iter().enumerate().skip(1) {
                *sample.entry(format!("{name} column {j}, quarter {}", k / 25 + 1)).or_default() += v;
            }
        }
    }
}

fn sample(s: &Summary, directory: &Path) -> Sample {
    let mut out = Sample::new();
    let ions = f64::from(s.ions);
    for (name, v) in [
        ("backscattered", f64::from(s.backscattered) / ions),
        ("transmitted", f64::from(s.transmitted) / ions),
        ("sputtered", s.sputtered / ions),
        ("vacancies", s.vacancies_per_ion),
        ("displacements", s.displacements_per_ion),
        ("replacements", s.replacements_per_ion),
        ("Rp", s.range[0]),
        ("dRp", s.straggling[0]),
        ("lateral range", s.range[1]),
        ("lateral straggling", s.straggling[1]),
        ("radial range", s.range[2]),
        ("radial straggling", s.straggling[2]),
    ] {
        out.insert(name.to_owned(), v);
    }
    columns(directory, &mut out);
    out
}

/// Mean and squared standard error of one quantity over the batches.
fn mean(samples: &[Sample], key: &str) -> (f64, f64) {
    let n = samples.len() as f64;
    let mean = samples.iter().map(|s| s[key]).sum::<f64>() / n;
    let variance = samples.iter().map(|s| (s[key] - mean).powi(2)).sum::<f64>() / (n - 1.0);
    (mean, variance / n)
}

/// Both modes get the same number of ions per batch: columns such as the mean
/// lateral range of a bin depend on how many bins stay empty.
fn compare(name: &str, ions: i32) {
    // SRIM_FAST_SCALE=16 looks four times closer; SRIM_FAST_CASE selects a case.
    let variable = |name: &str| std::env::var(name).unwrap_or_default();
    if !name.contains(&variable("SRIM_FAST_CASE")) {
        return;
    }
    let ions = ions * variable("SRIM_FAST_SCALE").parse().unwrap_or(1);
    let directory = work(name);
    let samples = Mutex::new([Vec::new(), Vec::new()]);
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..std::thread::available_parallelism().map_or(1, |n| n.get()) {
            scope.spawn(|| loop {
                let k = next.fetch_add(1, Ordering::Relaxed) as i32;
                if k >= 2 * BATCHES {
                    break;
                }
                let fast = k % 2 == 1;
                let work = directory.join(k.to_string());
                std::fs::create_dir_all(&work).unwrap();
                // Different seeds keep the two sets independent.
                input(name, ions, k + 1).write(work.join("TRIM.IN")).unwrap();
                let out = work.join("out");
                let options = Options::default();
                let s = if fast { run_fast(work.join("TRIM.IN"), &out, &options, 1) } else { run(work.join("TRIM.IN"), &out, &options) };
                let s = sample(&s.unwrap(), &out);
                samples.lock().unwrap()[usize::from(fast)].push(s);
                std::fs::remove_dir_all(&work).unwrap();
            });
        }
    });
    let _ = std::fs::remove_dir_all(&directory);
    let [strict, fast] = samples.into_inner().unwrap();
    let (mut worst, mut square, mut count) = ((0.0, String::new()), 0.0, 0);
    let mut lines = Vec::new();
    for key in strict[0].keys() {
        let ((a, va), (b, vb)) = (mean(&strict, key), mean(&fast, key));
        let error = (va + vb).sqrt();
        if error == 0.0 {
            assert_eq!(a, b, "{name}: {key}");
            continue;
        }
        let z = (b - a) / error;
        let line = format!("{key:<36} strict {a:>12.5e}  fast {b:>12.5e}  difference {:>8.3} %  {z:>6.2} sigma", 100.0 * (b - a) / a);
        if !key.contains("column") {
            println!("{name:<18} {line}");
        }
        // Rare events are not normally distributed; skip cells that few batches fill.
        let filled = |s: &[Sample]| s.iter().filter(|s| s[key] != 0.0).count() as i32 > BATCHES * 3 / 4;
        if !(filled(&strict) && filled(&fast)) {
            continue;
        }
        count += 1;
        square += z * z;
        if z.abs() > 3.5 {
            lines.push(line);
        }
        if z.abs() > f64::abs(worst.0) {
            worst = (z, key.clone());
        }
    }
    let rms = (square / f64::from(count)).sqrt();
    println!("{name:<18} {count} quantities, rms {rms:.2} sigma, largest {:.2} sigma ({})", worst.0, worst.1);
    assert!(worst.0.abs() < 5.0 && rms < 1.6, "{name}: rms {rms:.2}\n{}", lines.join("\n"));
}

#[test]
fn agrees_with_the_strict_mode() {
    compare("quick_ar_si.in", 1500);
    compare("quick_he_tilt.in", 1500);
    compare("quick_h_100mev.in", 300);
    compare("full_b_layers.in", 150);
    compare("full_window.in", 200);
    compare("mono_ar_cu.in", 500);
    compare("thin_ne_si.in", 300);
}

/// Below 1 eV an ion makes one flight, is raised to the cutoff energy and stops at its
/// first collision, so every ion of both modes ends one atomic distance deep.
#[test]
fn starts_below_the_cutoff_energy() {
    let directory = work("low");
    for name in ["quick_ar_si.in", "full_b_layers.in", "mono_ar_cu.in"] {
        // keV; the lowest lies below the 0.001 eV at which the stopping grid begins.
        for energy in [1e-3, 9.9e-4, 5e-4, 1e-5, 1e-6, 2e-7] {
            let mut input = input(name, 40, 1);
            input.energy = srim_io::VbNum::Double(energy);
            input.angle = 0.into();
            input.write(directory.join("TRIM.IN")).unwrap();
            let [strict, fast] = [false, true].map(|fast| {
                let out = directory.join("out");
                let trim_in = directory.join("TRIM.IN");
                let options = Options::default();
                let summary = if fast { run_fast(&trim_in, &out, &options, 2) } else { run(&trim_in, &out, &options) };
                std::fs::remove_dir_all(&out).unwrap();
                summary.unwrap_or_else(|e| panic!("{name} at {energy} keV: {e}"))
            });
            assert_eq!((fast.ions, fast.backscattered, fast.transmitted), (40, 0, 0), "{name} at {energy} keV");
            assert_eq!((strict.backscattered, strict.transmitted), (0, 0), "{name} at {energy} keV");
            assert!((fast.range[0] / strict.range[0] - 1.0).abs() < 1e-9, "{name} at {energy} keV: {:?} {:?}", fast.range, strict.range);
        }
    }
    std::fs::remove_dir_all(&directory).unwrap();
}

fn files(directory: &Path) -> BTreeMap<String, Vec<u8>> {
    std::fs::read_dir(directory)
        .unwrap()
        .map(|e| e.unwrap().path())
        .map(|p| (p.file_name().unwrap().to_string_lossy().into_owned(), std::fs::read(p).unwrap()))
        .collect()
}

#[test]
fn repeats_for_every_number_of_threads() {
    let directory = work("repeat");
    let options = Options { date: srim_trim::Timestamp::parse("2026-01-02").unwrap(), write_3d: true, ..Options::default() };
    for name in ["quick_ar_si.in", "full_b_layers.in", "mono_ar_cu.in"] {
        let trim_in = directory.join("TRIM.IN");
        let mut first = None;
        let mut input = input(name, 300, 1);
        [input.file_ranges, input.file_backscatt, input.file_transmit, input.file_sputtered] = [1; 4];
        input.write(&trim_in).unwrap();
        for (k, threads) in [1, 1, 2, 3, 8, 64].into_iter().enumerate() {
            let out = directory.join(format!("{name}-{k}"));
            let summary = run_fast(&trim_in, &out, &options, threads).unwrap();
            let result = (summary, files(&out));
            assert_eq!(result.1.len(), 8 + 7 + 5, "{name}");
            let first = first.get_or_insert_with(|| result.clone());
            assert!(*first == result, "{name}: {threads} threads differ");
        }
        input.seed1 += 1;
        input.write(&trim_in).unwrap();
        let out = directory.join(format!("{name}-seed"));
        assert_ne!(run_fast(&trim_in, &out, &options, 2).unwrap(), first.unwrap().0);
    }
    std::fs::remove_dir_all(&directory).unwrap();
}

#[test]
fn refuses_trim_dat_modes() {
    let directory = work("modes");
    for cascade in 4..=8 {
        let mut input = input("quick_ar_si.in", 10, 1);
        input.cascade = cascade;
        input.write(directory.join("TRIM.IN")).unwrap();
        assert!(run_fast(directory.join("TRIM.IN"), directory.join("out"), &Options::default(), 1).is_err());
        assert!(!directory.join("out").exists());
    }
    std::fs::remove_dir_all(&directory).unwrap();
}
