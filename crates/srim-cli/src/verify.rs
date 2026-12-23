//! Run every reference case and compare each file with the original's.

use srim_trim::{Options, RESTORE_DIRECTORY};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Lines that hold the calculation date.
const DATE_LINES: [&[u8]; 3] = [b"Calc. Date=", b"Calculation Date=", b"Calc. date "];

/// The result of one case.
#[derive(Debug, Clone, Default)]
pub struct Outcome {
    pub name: String,
    /// Files equal byte for byte, and files equal except for their date lines.
    pub raw: usize,
    pub dated: usize,
    pub different: Vec<String>,
    pub error: Option<String>,
    pub time: Duration,
}

impl Outcome {
    pub fn passed(&self) -> bool {
        self.different.is_empty() && self.error.is_none() && self.raw + self.dated > 0
    }

    fn compare(&mut self, name: &str, ours: &Path, reference: &Path) {
        match (std::fs::read(ours), std::fs::read(reference)) {
            (Ok(a), Ok(b)) if a == b => self.raw += 1,
            (Ok(a), Ok(b)) if !name.ends_with(".sav") && without_dates(&a) == without_dates(&b) => self.dated += 1,
            _ => self.different.push(name.to_owned()),
        }
    }
}

fn without_dates(bytes: &[u8]) -> Vec<&[u8]> {
    bytes.split_inclusive(|b| *b == b'\n').filter(|l| !DATE_LINES.iter().any(|d| l.trim_ascii_start().starts_with(d))).collect()
}

/// File names in `directory` with one of the extensions, sorted.
fn names(directory: &Path, extension: &str) -> std::io::Result<Vec<String>> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(directory)? {
        let name = entry?.file_name().to_string_lossy().into_owned();
        if name.ends_with(extension) {
            out.push(name);
        }
    }
    out.sort();
    Ok(out)
}

fn trim_case(case: &Path, out: &Path, outcome: &mut Outcome) -> Result<(), Box<dyn std::error::Error>> {
    let input = srim_io::trimin::TrimInput::read(case.join("TRIM.IN"))?;
    // TRIM asks in types 6 and 8 whether to write COLLISON.txt; the reference shows the answer.
    let cascade_file = matches!(input.cascade, 6 | 8).then(|| case.join("COLLISON.txt").exists());
    srim_trim::run(case.join("TRIM.IN"), out, &Options { cascade_file, ..Options::default() })?;
    for name in names(case, ".txt")? {
        outcome.compare(&name, &out.join(&name), &case.join(&name));
    }
    for name in names(case, ".sav")? {
        outcome.compare(&name, &out.join(RESTORE_DIRECTORY).join(&name), &case.join(&name));
    }
    Ok(())
}

fn sr_case(case: &Path, out: &Path, outcome: &mut Outcome) -> Result<(), Box<dyn std::error::Error>> {
    let path = srim_sr::run(case.join("SR.IN"), out, srim_sr::CalcDate::today_utc(), None)?;
    outcome.compare("out.txt", &path, &case.join("out.txt"));
    Ok(())
}

fn run_case(case: &Path, work: &Path) -> Outcome {
    let start = Instant::now();
    let name = case.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let mut outcome = Outcome { name, ..Outcome::default() };
    let run = if case.join("TRIM.IN").exists() { trim_case } else { sr_case };
    outcome.error = run(case, work, &mut outcome).err().map(|e| e.to_string());
    outcome.time = start.elapsed();
    // Left-over files only cost space in the temporary directory.
    let _ = std::fs::remove_dir_all(work);
    outcome
}

/// The results of all cases, sorted by name.
#[derive(Debug, Clone)]
pub struct Report {
    pub cases: Vec<Outcome>,
    pub wall: Duration,
    pub threads: usize,
}

impl Report {
    pub fn cases_passed(&self) -> usize {
        self.cases.iter().filter(|c| c.passed()).count()
    }

    pub fn passed(&self) -> bool {
        self.cases_passed() == self.cases.len()
    }

    /// Files equal byte for byte, equal except for dates, and different.
    pub fn files(&self) -> (usize, usize, usize) {
        self.cases.iter().fold((0, 0, 0), |t, c| (t.0 + c.raw, t.1 + c.dated, t.2 + c.different.len()))
    }
}

/// Run every case of `reference` and call `finished` after each.
pub fn verify(reference: &Path, threads: usize, finished: impl Fn(&Outcome) + Sync) -> std::io::Result<Report> {
    // Several calls can run in one process.
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    let mut cases: Vec<PathBuf> = Vec::new();
    for entry in std::fs::read_dir(reference)? {
        let path = entry?.path();
        if path.join("TRIM.IN").exists() || path.join("SR.IN").exists() {
            cases.push(path);
        }
    }
    cases.sort();
    if cases.is_empty() {
        return Err(std::io::Error::new(std::io::ErrorKind::NotFound, "no reference cases found"));
    }
    let call = CALLS.fetch_add(1, Ordering::Relaxed);
    let work = std::env::temp_dir().join(format!("srim-verify-{}-{call}", std::process::id()));
    std::fs::create_dir_all(&work)?;
    let threads = threads.clamp(1, cases.len());
    let start = Instant::now();
    let next = AtomicUsize::new(0);
    let outcomes = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                while let Some(case) = cases.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let o = run_case(case, &work.join(case.file_name().unwrap_or_default()));
                    let mut all = outcomes.lock().unwrap_or_else(|e| e.into_inner());
                    finished(&o);
                    all.push(o);
                }
            });
        }
    });
    let wall = start.elapsed();
    let _ = std::fs::remove_dir_all(&work);
    let mut cases = outcomes.into_inner().unwrap_or_else(|e| e.into_inner());
    cases.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(Report { cases, wall, threads })
}
