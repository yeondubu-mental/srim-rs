//! The `srim` command.

mod bench;
mod build;

use srim_io::trimin::TrimSettings;
use srim_sr::Coefficients;
use srim_trim::{resume, run, run_fast, Options, Resume, Summary, Timestamp};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

type Failure = Box<dyn std::error::Error>;

const HELP: &str = "\
srim - SRIM-2013 in pure Rust

Usage:
  srim trim <TRIM.IN> <out_dir> [options]   ion transport (TRIM)
  srim sr <SR.IN> <out_dir> [options]       stopping and range tables (SRModule)
  srim build trim|sr|cfg <choices.json>     TRIM.IN, SR.IN or TRIM.cfg from choices in JSON
  srim build compounds|defaults             compounds and element data for these choices
  srim convert-events <report> <TRIM.DAT>   atoms of TRANSMIT.txt or SPUTTER.txt as input
  srim cfg <TRIM.cfg> [options]             settings with another recoil limit
  srim verify <reference_dir> [--threads N] compare with outputs of the original
  srim bench [--threads N]                  time Ar 100 keV into Si

`srim <command> --help` lists the options of a command.
";

const TRIM_HELP: &str = "\
Usage: srim trim <TRIM.IN> <out_dir> [options]

Calculates TRIM.IN and writes TRIM's files into <out_dir>, which must be empty
or new. Calculation types 4 to 8 read TRIM.DAT beside TRIM.IN. The number of ions
must be a positive whole number. The original calculates 2 ions for 2.5, stops with
error 380 for 0 and does not end for a negative number; all of these are refused here.

Options:
  --strict               SRIM-2013 arithmetic and file formats [default]
  --fast                 binary64 on several threads, for calculation types 1 to 3.
                         Agrees with the strict mode statistically, not byte for
                         byte; no COLLISON.txt, EXYZ.txt and SRIM Restore
  --threads N            threads of --fast [default: all]; does not change results
  --write-3d             also write the seven *-3D.txt files
  --cfg <TRIM.cfg>       settings, including the limit of the recoil stack
  --scoef03 <file>       edited SCOEF03.DAT [default: the file in SRIM_SCOEF03, or else
                         the installed table]; --resume keeps the saved stopping powers
  --cascade-file yes|no  TRIM's question \"Would you like a file of each Cascade?\"
                         in types 6 and 8 [default: yes if TRIM.IN asks for collisions]
  --date <str>           date in file headers, YYYY-MM-DD[Thh:mm:ss] [default: now, UTC]
  --resume <dir>         continue from a SRIM Restore directory. The ion total is
                         the one in its TDATA.sav; keeps previous distributions
  --write-distributions  with --resume: take the automatic finish branch and
                         write the eight distribution files
  --previous <dir>       with --resume: output files to append to, up to the last ion
                         that the SRIM Restore directory holds

Without --fast the output is byte for byte that of SRIM-2013.
";

const SR_HELP: &str = "\
Usage: srim sr <SR.IN> <out_dir> [options]

Writes the table named in SR.IN into <out_dir>; an existing file is not replaced.

Options:
  --gui-report      layout of the SR.exe window instead of SRModule
  --scoef03 <file>  edited SCOEF03.DAT [default: the file in SRIM_SCOEF03, or else the
                    installed table]
  --date <str>      calculation date, YYYY-MM-DD [default: today, UTC]
";

const CONVERT_HELP: &str = "\
Usage: srim convert-events <report> <TRIM.DAT>

Writes the atoms of TRANSMIT.txt, SPUTTER.txt, BACKSCAT.txt or TRIMOUT.txt as the
TRIM.DAT of a calculation of type 4 to 8; an existing file is not replaced. Only the
header changes. An atom keeps its depth: a transmitted ion starts as deep in the new
target as it left the old one, and TRIM omits it if the new target is not that thick.
TRIM stops with error 62 at the first backscattered ion, because its report writes the
sign of a negative depth apart from the digits.
";

const CFG_HELP: &str = "\
Usage: srim cfg <TRIM.cfg> [options]

Writes a settings file for `srim trim --cfg` or for the original; an existing file is
not replaced.

Options:
  --recoil-limit N   largest number of recoils on the stack of a cascade [default: 200000]
  --base <TRIM.cfg>  file whose other settings are kept [default: the installed one]
";

const VERIFY_HELP: &str = "\
Usage: srim verify <reference_dir> [--threads N]

Runs every case directory (TRIM.IN or SR.IN with the files of the original) and
compares byte for byte. Only the lines with the calculation date may differ. A case
can hold a part of the files; one that TRIM.IN does not ask for is an error.

Options:
  --threads N    cases calculated at the same time [default: all]
";

const BENCH_HELP: &str = "\
Usage: srim bench [--threads N]

Times Ar 100 keV into Si: 2,000 ions strict and fast, then 100,000 ions fast.

Options:
  --threads N    threads of the fast mode [default: all]
";

/// Positional arguments and options of a command.
struct Arguments {
    positional: Vec<PathBuf>,
    options: Vec<(String, String)>,
}

impl Arguments {
    fn parse(args: Vec<std::ffi::OsString>, count: usize, flags: &[&str], valued: &[&str]) -> Result<Self, Failure> {
        let (mut positional, mut options) = (Vec::new(), Vec::new());
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            let name = arg.to_string_lossy().into_owned();
            if !name.starts_with("--") {
                positional.push(PathBuf::from(arg));
                continue;
            }
            let (name, value) = match name.split_once('=') {
                Some((n, v)) => (n.to_owned(), Some(v.to_owned())),
                None => (name, None),
            };
            if options.iter().any(|(n, _)| *n == name) {
                return Err(format!("{name} is given twice").into());
            }
            let value = if valued.contains(&name.as_str()) {
                let next = || args.next().and_then(|v| v.into_string().ok());
                value.or_else(next).ok_or_else(|| format!("{name} needs a value"))?
            } else if flags.contains(&name.as_str()) && value.is_none() {
                String::new()
            } else {
                return Err(format!("unknown option {name}").into());
            };
            options.push((name, value));
        }
        if positional.len() != count {
            return Err(format!("expected {count} path arguments, got {}", positional.len()).into());
        }
        Ok(Arguments { positional, options })
    }

    fn get(&self, name: &str) -> Option<&str> {
        self.options.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }

    fn threads(&self) -> Result<usize, Failure> {
        match self.get("--threads") {
            None => Ok(std::thread::available_parallelism().map_or(1, |n| n.get())),
            Some(v) => v.parse().ok().filter(|n| *n > 0).ok_or_else(|| "--threads needs a positive number".into()),
        }
    }

    fn coefficients(&self) -> Result<Option<Coefficients>, Failure> {
        Ok(Coefficients::selected(self.get("--scoef03").map(Path::new))?)
    }

    fn date(&self) -> Result<Timestamp, Failure> {
        match self.get("--date") {
            None => Ok(Timestamp::now_utc()),
            Some(v) => Timestamp::parse(v).ok_or_else(|| "--date must look like 2026-01-31 or 2026-01-31T12:00:00".into()),
        }
    }
}

/// Write a file that must not exist yet.
fn create(path: &Path, bytes: &[u8]) -> Result<(), Failure> {
    let file = std::fs::OpenOptions::new().write(true).create_new(true).open(path);
    file.and_then(|mut f| f.write_all(bytes)).map_err(|e| format!("{}: {e}", path.display()).into())
}

fn report(s: &Summary) {
    let stopped = s.ions - s.backscattered - s.transmitted;
    println!("{} ions: {stopped} stopped, {} backscattered, {} transmitted", s.ions, s.backscattered, s.transmitted);
    if stopped > 0 {
        for (name, k) in [("projected", 0), ("lateral", 1), ("radial", 2)] {
            println!("  {name:<9} range {:>12.1} A, straggling {:>12.1} A", s.range[k], s.straggling[k]);
        }
    }
    println!("  {:.2} vacancies/ion, {} sputtered atoms", s.vacancies_per_ion, s.sputtered);
    if s.omitted_rows > 0 {
        println!("  {} rows of TRIM.DAT were rejected, as TRIM does", s.omitted_rows);
    }
    if s.stack_limit_reached {
        println!("  the recoil stack was full; TRIM drops the excess recoils (limit in TRIM.cfg)");
    }
}

fn trim(a: Arguments) -> Result<bool, Failure> {
    let (trim_in, out) = (&a.positional[0], &a.positional[1]);
    let options = Options {
        date: a.date()?,
        cascade_file: match a.get("--cascade-file") {
            None => None,
            Some("yes") => Some(true),
            Some("no") => Some(false),
            Some(_) => return Err("--cascade-file takes yes or no".into()),
        },
        settings: a.get("--cfg").map(TrimSettings::read).transpose()?,
        coefficients: a.coefficients()?,
        write_3d: a.get("--write-3d").is_some(),
    };
    let fast = a.get("--fast").is_some();
    if fast && a.get("--strict").is_some() {
        return Err("choose either --strict or --fast".into());
    }
    let distributions = a.get("--write-distributions").is_some();
    if distributions && a.get("--resume").is_none() {
        return Err("--write-distributions belongs to --resume".into());
    }
    if a.get("--threads").is_some() && !fast {
        return Err("--threads belongs to --fast; strict runs use one thread".into());
    }
    if a.get("--previous").is_some() && a.get("--resume").is_none() {
        return Err("--previous belongs to --resume".into());
    }
    let summary = match a.get("--resume") {
        Some(_) if fast => return Err("--resume continues strict runs only".into()),
        Some(restore) => {
            let dat = trim_in.with_file_name("TRIM.DAT");
            let from = Resume {
                trim_in: Some(trim_in),
                trim_dat: dat.exists().then_some(&dat),
                previous_outputs: a.get("--previous").map(Path::new),
            };
            if distributions {
                srim_trim::resume_with_distributions(restore, out, &from, &options)?
            } else {
                resume(restore, out, &from, &options)?
            }
        }
        None if fast => {
            let input = srim_io::trimin::TrimInput::read(trim_in)?;
            if input.file_collisions > 0 || input.file_exyz.as_f64() > 0.0 {
                eprintln!("note: --fast does not write COLLISON.txt and EXYZ.txt");
            }
            run_fast(trim_in, out, &options, a.threads()?)?
        }
        None => run(trim_in, out, &options)?,
    };
    report(&summary);
    Ok(true)
}

fn sr(a: Arguments) -> Result<bool, Failure> {
    let t = a.date()?;
    // The window saves its report under the name in SR.IN too.
    let input = srim_io::trimin::SrInput::read(&a.positional[0])?;
    let name = a.get("--gui-report").map(|_| input.output_name.as_str());
    let date = srim_sr::CalcDate::new(t.year, t.month, t.day);
    let edited = a.coefficients()?;
    let k = edited.as_ref().unwrap_or_else(|| Coefficients::stock());
    let path = srim_sr::run_with(k, &a.positional[0], &a.positional[1], date, name)?;
    println!("{}", path.display());
    Ok(true)
}

fn convert_events(a: Arguments) -> Result<bool, Failure> {
    let (report, dat) = (&a.positional[0], &a.positional[1]);
    let info = srim_io::event_input::convert_event_output(report, dat).map_err(|e| match e {
        srim_io::Error::Io(_, text) => text,
        e => format!("{}: {e}", report.display()),
    })?;
    let z: Vec<String> = info.atomic_numbers.iter().map(i64::to_string).collect();
    println!(
        "{}: {} atoms with Z = {}, up to {} eV and {} A deep",
        dat.display(),
        info.rows.len(),
        z.join(", "),
        info.max_energy_ev,
        info.max_depth_ang
    );
    Ok(true)
}

fn cfg(a: Arguments) -> Result<bool, Failure> {
    let limit = match a.get("--recoil-limit") {
        None => srim_trim::setup::DEFAULT_RECOIL_LIMIT as i32,
        Some(v) => v.parse().map_err(|_| "--recoil-limit needs a whole number")?,
    };
    let base = a.get("--base").map(|path| std::fs::read(path).map_err(|e| format!("{path}: {e}"))).transpose()?;
    let base = base.as_deref().unwrap_or(srim_io::tables::embedded::TRIM_CFG);
    create(&a.positional[0], &srim_io::trimin::build_trim_cfg(limit, base)?)?;
    println!("{}", a.positional[0].display());
    Ok(true)
}

fn verify(reference: &Path, threads: usize) -> Result<bool, Failure> {
    let report = srim_cli::verify(reference, threads, |o| {
        let status = match &o.error {
            Some(e) => format!("ERROR {e}"),
            None if o.passed() && o.absent == 0 => "OK".to_owned(),
            None if o.passed() => format!("OK, {} files not in the reference", o.absent),
            None => {
                let extra = o.unexpected.iter().map(|name| format!("{name} (not in the reference)"));
                format!("DIFF {}", o.different.iter().cloned().chain(extra).collect::<Vec<_>>().join(" "))
            }
        };
        println!("{:<28} {:>3} files {:>9.3} s  {status}", o.name, o.raw + o.dated, o.time.as_secs_f64());
    })?;
    let (raw, dated, different) = report.files();
    let same = raw + dated;
    println!("{}/{} cases identical to SRIM-2013", report.cases_passed(), report.cases.len());
    println!("{same}/{} files identical: {raw} byte for byte, {dated} except for the calculation date", same + different);
    let busy: std::time::Duration = report.cases.iter().map(|c| c.time).sum();
    println!(
        "wall time {:.3} s on {} threads, {:.3} s summed over the cases",
        report.wall.as_secs_f64(),
        report.threads,
        busy.as_secs_f64()
    );
    Ok(report.passed())
}

fn command(mut args: Vec<std::ffi::OsString>) -> Result<bool, Failure> {
    let name = if args.is_empty() { "--help".into() } else { args.remove(0) };
    let name = name.to_string_lossy();
    let help = args.iter().any(|a| a == "--help" || a == "-h");
    let text = match &*name {
        "trim" => TRIM_HELP,
        "sr" => SR_HELP,
        "build" => build::HELP,
        "convert-events" => CONVERT_HELP,
        "cfg" => CFG_HELP,
        "verify" => VERIFY_HELP,
        "bench" => BENCH_HELP,
        "--help" | "-h" | "help" => HELP,
        "--version" | "-V" => concat!("srim ", env!("CARGO_PKG_VERSION"), "\n"),
        _ => return Err(format!("unknown command {name}; see srim --help").into()),
    };
    if help || text == HELP || name == "--version" || name == "-V" {
        print!("{text}");
        return Ok(true);
    }
    match &*name {
        "trim" => {
            let valued = ["--threads", "--cfg", "--scoef03", "--cascade-file", "--date", "--resume", "--previous"];
            trim(Arguments::parse(args, 2, &["--strict", "--fast", "--write-3d", "--write-distributions"], &valued)?)
        }
        "sr" => sr(Arguments::parse(args, 2, &["--gui-report"], &["--scoef03", "--date"])?),
        "build" => build::build(args),
        "convert-events" => convert_events(Arguments::parse(args, 2, &[], &[])?),
        "cfg" => cfg(Arguments::parse(args, 1, &[], &["--recoil-limit", "--base"])?),
        "verify" => {
            let a = Arguments::parse(args, 1, &[], &["--threads"])?;
            verify(&a.positional[0], a.threads()?)
        }
        _ => {
            let a = Arguments::parse(args, 0, &[], &["--threads"])?;
            bench::bench(a.threads()?).map(|()| true)
        }
    }
}

fn main() -> ExitCode {
    match command(std::env::args_os().skip(1).collect()) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::from(2)
        }
    }
}
