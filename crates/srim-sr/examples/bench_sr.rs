//! Time of the 33 SR reference tables and the 32 `STOPPING.sav` tables.
//!
//! `cargo run -p srim-sr --release --example bench_sr`

use srim_io::trimin::{SrInput, TrimInput};
use srim_sr::{report, CalcDate, StoppingTables};
use std::hint::black_box;
use std::path::Path;
use std::time::Instant;

/// Fastest and median time of nine passes, ms.
fn time(mut pass: impl FnMut()) -> (f64, f64) {
    let mut t: Vec<f64> = (0..9)
        .map(|_| {
            let start = Instant::now();
            pass();
            start.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    t.sort_by(f64::total_cmp);
    (t[0], t[4])
}

fn main() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data");
    let entries = |dir: &str| {
        let mut v: Vec<_> = std::fs::read_dir(data.join(dir)).unwrap().map(|e| e.unwrap().path()).collect();
        v.sort();
        v
    };
    let sr: Vec<SrInput> = entries("reference").iter().map(|p| SrInput::read(p.join("SR.IN")).unwrap()).collect();
    let trim: Vec<TrimInput> = entries("stopping").iter().map(|p| TrimInput::read(p).unwrap()).collect();
    let date = CalcDate::new(2026, 1, 1);
    let start = Instant::now();
    black_box(report(&sr[0], date, None).unwrap());
    println!("first table with coefficient parsing: {:.2} ms", start.elapsed().as_secs_f64() * 1e3);
    let tables = time(|| sr.iter().for_each(|s| drop(black_box(report(s, date, None).unwrap()))));
    let savs = time(|| trim.iter().for_each(|t| drop(black_box(StoppingTables::from_trim_input(t).unwrap().to_sav()))));
    for (name, n, (fastest, median)) in [("SR tables", sr.len(), tables), ("STOPPING.sav", trim.len(), savs)] {
        println!("{name:<13} {n} cases: fastest {fastest:.1} ms, median {median:.1} ms ({:.2} ms each)", median / n as f64);
    }
    println!("total median: {:.1} ms", tables.1 + savs.1);
}
