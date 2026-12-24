//! Run every reference case and compare each file with the original's.

use srim_io::trim_output::DistributionFile;
use srim_io::trimin::TrimInput;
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
    /// Files that TRIM.IN does not ask for and the reference does not hold.
    pub unexpected: Vec<String>,
    /// Number of the other files that the reference does not hold.
    pub absent: usize,
    pub error: Option<String>,
    pub time: Duration,
}

impl Outcome {
    pub fn passed(&self) -> bool {
        self.different.is_empty() && self.unexpected.is_empty() && self.error.is_none() && self.raw + self.dated > 0
    }

    fn compare(&mut self, name: &str, ours: &Path, reference: &Path) {
        match (std::fs::read(ours), std::fs::read(reference)) {
            (Ok(a), Ok(b)) if a == b => self.raw += 1,
            (Ok(a), Ok(b)) if name.ends_with(".txt") && without_dates(&a) == without_dates(&b) => self.dated += 1,
            _ => self.different.push(name.to_owned()),
        }
    }
}

fn without_dates(bytes: &[u8]) -> Vec<&[u8]> {
    bytes.split_inclusive(|b| *b == b'\n').filter(|l| !DATE_LINES.iter().any(|d| l.trim_ascii_start().starts_with(d))).collect()
}

/// File names in `directory` with the extension, which TRIM also writes as `.SAV`, sorted.
fn names(directory: &Path, extension: &str) -> std::io::Result<Vec<String>> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(directory)? {
        let name = entry?.file_name().to_string_lossy().into_owned();
        if name.to_ascii_lowercase().ends_with(extension) {
            out.push(name);
        }
    }
    out.sort();
    Ok(out)
}

/// Whether TRIM writes the text file `name` for this input.
fn requested(input: &TrimInput, cascade_file: Option<bool>, name: &str) -> bool {
    let [back, transmitted, sputtered] = [input.file_backscatt, input.file_transmit, input.file_sputtered].map(|f| f == 1);
    match name {
        "BACKSCAT.txt" => back,
        "TRANSMIT.txt" => transmitted,
        "SPUTTER.txt" => sputtered,
        "TRIMOUT.txt" => back || transmitted || sputtered,
        "RANGE_3D.txt" => input.file_ranges == 1,
        "COLLISON.txt" => cascade_file.unwrap_or(input.file_collisions > 0),
        "EXYZ.txt" => input.file_exyz.as_f64() > 0.0,
        _ => DistributionFile::ALL.iter().any(|f| f.file_name() == name),
    }
}

/// Compare every file in `case` with the one in `out`, and list those only `out` has.
fn compare_files(case: &Path, out: &Path, requested: impl Fn(&str) -> bool, outcome: &mut Outcome) -> std::io::Result<()> {
    for (extension, ours) in [(".txt", out.to_owned()), (".sav", out.join(RESTORE_DIRECTORY))] {
        let frozen = names(case, extension)?;
        for name in &frozen {
            outcome.compare(name, &ours.join(name), &case.join(name));
        }
        for name in names(&ours, extension)?.into_iter().filter(|n| !frozen.contains(n)) {
            if extension == ".sav" || requested(&name) {
                outcome.absent += 1;
            } else {
                outcome.unexpected.push(name);
            }
        }
    }
    Ok(())
}

fn trim_case(case: &Path, out: &Path, outcome: &mut Outcome) -> Result<(), Box<dyn std::error::Error>> {
    let input = TrimInput::read(case.join("TRIM.IN"))?;
    // TRIM asks in types 6 and 8 whether to write COLLISON.txt; the reference shows the answer.
    let cascade_file = matches!(input.cascade, 6 | 8).then(|| case.join("COLLISON.txt").exists());
    srim_trim::run(case.join("TRIM.IN"), out, &Options { cascade_file, ..Options::default() })?;
    Ok(compare_files(case, out, |name| requested(&input, cascade_file, name), outcome)?)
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
