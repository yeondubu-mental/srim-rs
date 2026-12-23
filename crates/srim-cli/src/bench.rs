//! `srim bench`: the reference case Ar 100 keV into Si, calculation type 1.

use srim_io::trimin::TrimInput;
use srim_trim::{run, run_fast, Options, Summary, TrimError};
use std::path::Path;
use std::time::{Duration, Instant};

const INPUT: &[u8] = include_bytes!("Ar100keV_Si.TRIM.IN");
const REPEATS: usize = 3;
/// Wall times of the same 2,000 ions with the original program and the Python port.
const EARLIER: [(&str, f64); 2] = [("SRIM-2013 (Wine)", 88.5), ("srim-py", 133.1)];

fn measure(
    label: &str,
    ions: i32,
    work: &Path,
    calculate: impl Fn(&Path, &Path) -> Result<Summary, TrimError>,
) -> Result<Duration, Box<dyn std::error::Error>> {
    let mut input = TrimInput::parse(INPUT)?;
    input.number_ions = ions.into();
    std::fs::create_dir_all(work)?;
    let trim_in = work.join("TRIM.IN");
    if ions == 2000 {
        std::fs::write(&trim_in, INPUT)?;
    } else {
        input.write(&trim_in)?;
    }
    let mut times = Vec::new();
    let mut last = None;
    for _ in 0..REPEATS {
        let out = work.join("out");
        let start = Instant::now();
        let summary = calculate(&trim_in, &out)?;
        times.push(start.elapsed());
        std::fs::remove_dir_all(&out)?;
        last = Some(summary);
    }
    times.sort();
    let best = times[0];
    if let Some(s) = last {
        println!(
            "{label:<28} {ions:>7} ions {:>9.3} s (slowest {:.3}) {:>10.0} ions/s   Rp {:.1} A, dRp {:.1} A, {:.1} vac/ion",
            best.as_secs_f64(),
            times[REPEATS - 1].as_secs_f64(),
            f64::from(ions) / best.as_secs_f64(),
            s.range[0],
            s.straggling[0],
            s.vacancies_per_ion
        );
    }
    Ok(best)
}

pub fn bench(threads: usize) -> Result<(), Box<dyn std::error::Error>> {
    let work = std::env::temp_dir().join(format!("srim-bench-{}", std::process::id()));
    let options = Options::default();
    println!("Ar 100 keV into Si (Ar100keV_Si), all output files written, best of {REPEATS} runs");
    let fast = |n: usize| move |i: &Path, o: &Path| run_fast(i, o, &Options::default(), n);
    let result = (|| {
        let strict = measure("strict, 1 thread", 2000, &work, |i, o| run(i, o, &options))?;
        for (name, seconds) in EARLIER {
            println!("  {:.0}x faster than {name} ({seconds} s, measured earlier)", seconds / strict.as_secs_f64());
        }
        measure("fast, 1 thread", 2000, &work, fast(1))?;
        measure(&format!("fast, {threads} threads"), 2000, &work, fast(threads))?;
        measure("fast, 1 thread", 100_000, &work, fast(1))?;
        measure(&format!("fast, {threads} threads"), 100_000, &work, fast(threads))?;
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&work);
    result
}
