//! `sr SR.IN OUTPUT_DIR YYYY-MM-DD [--gui-report FILENAME]`

use srim_sr::{run, CalcDate, RunError};
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (gui, date) = match &args[..] {
        [_, _, date] => (None, date),
        [_, _, date, flag, name] if flag == "--gui-report" => (Some(name.as_str()), date),
        _ => {
            eprintln!("usage: sr SR.IN OUTPUT_DIR YYYY-MM-DD [--gui-report FILENAME]");
            return ExitCode::from(2);
        }
    };
    let parts: Vec<u16> = date.split('-').filter_map(|v| v.parse().ok()).collect();
    let [year, month, day] = parts[..] else {
        eprintln!("the date must be YYYY-MM-DD");
        return ExitCode::from(2);
    };
    match run(&args[0], &args[1], CalcDate::new(year, month as u8, day as u8), gui) {
        Ok(path) => {
            println!("{}", path.display());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            // The VB run-time error number, or 1.
            let code = if let RunError::Calculation(f) = &e { f.error.code() } else { None };
            ExitCode::from(code.unwrap_or(1) as u8)
        }
    }
}
