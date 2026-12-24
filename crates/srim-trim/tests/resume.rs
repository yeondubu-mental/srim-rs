//! A calculation that was killed goes on from its last `SRIM Restore`: every ion is in
//! the event files once.

use srim_io::trimin::TrimInput;
use srim_trim::{resume, run, Options, Resume, Timestamp, RESTORE_DIRECTORY};
use std::path::{Path, PathBuf};

/// Last saved ion, last ion in the event files, and ions in all.
const SAVED: i32 = 20;
const KILLED: i32 = 27;
const TOTAL: i32 = 30;

struct Work(PathBuf);

impl Work {
    fn new(name: &str) -> Work {
        let path = std::env::temp_dir().join(format!("srim-resume-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Work(path)
    }

    /// The outputs of a calculation of the first `ions` ions with every event file.
    fn first(&self, cascade: i32, ions: i32) -> PathBuf {
        let mut input = TrimInput::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fast/thin_ne_si.in")).unwrap();
        (input.cascade, input.number_ions, input.autosave) = (cascade, ions.into(), SAVED);
        (input.file_ranges, input.file_backscatt, input.file_transmit, input.file_sputtered) = (1, 1, 1, 1);
        (input.file_collisions, input.file_exyz) = (2, 500.into());
        input.write(self.0.join("TRIM.IN")).unwrap();
        let out = self.0.join(format!("first{ions}"));
        run(self.0.join("TRIM.IN"), &out, &options()).unwrap();
        out
    }

    /// Calculate the ions after `SAVED` and append them to the files in `previous`.
    fn resume(&self, previous: &Path, name: &str) -> PathBuf {
        let restore = self.0.join("restore");
        if !restore.exists() {
            std::fs::rename(self.0.join(format!("first{SAVED}")).join(RESTORE_DIRECTORY), &restore).unwrap();
            // An automatic save holds the number of ions of the whole calculation.
            let tdata = std::fs::read(restore.join("TDATA.sav")).unwrap();
            let mut lines: Vec<&[u8]> = tdata.split(|b| *b == b'\n').collect();
            let counts = String::from_utf8(lines[9].to_vec()).unwrap().replacen(&format!(" {SAVED} "), "  #  ", 1);
            let counts = counts.replacen(&format!(" {SAVED} "), &format!(" {TOTAL} "), 1).replace('#', &SAVED.to_string());
            lines[9] = counts.as_bytes();
            std::fs::write(restore.join("TDATA.sav"), lines.join(&b'\n')).unwrap();
        }
        let out = self.0.join(name);
        let from = Resume { previous_outputs: Some(previous), ..Resume::default() };
        let summary = resume(&restore, &out, &from, &options()).unwrap();
        assert_eq!(summary.ions, TOTAL);
        out
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn options() -> Options {
    Options { date: Timestamp::parse("2026-01-02").unwrap(), ..Options::default() }
}

const EVENTS: [&str; 7] =
    ["RANGE_3D.txt", "BACKSCAT.txt", "TRANSMIT.txt", "SPUTTER.txt", "TRIMOUT.txt", "COLLISON.txt", "EXYZ.txt"];

/// The ions that stopped, came back or went through, in order.
fn ions(directory: &Path) -> Vec<i32> {
    let mut out = Vec::new();
    for (name, tag, digits) in [("RANGE_3D.txt", "", 7), ("BACKSCAT.txt", "B", 5), ("TRANSMIT.txt", "T", 5)] {
        let bytes = std::fs::read(directory.join(name)).unwrap();
        let rows = bytes.split(|b| *b == b'\n').filter_map(|line| line.strip_prefix(tag.as_bytes())?.get(..digits));
        out.extend(rows.filter_map(|number| std::str::from_utf8(number).ok()?.trim_start().parse::<i32>().ok()));
    }
    out.sort();
    out
}

#[test]
fn every_ion_is_filed_once() {
    for cascade in 1..=3 {
        let work = Work::new(&format!("once{cascade}"));
        // The native cases compare a calculation that goes on after its last ion.
        let [clean, killed] = [SAVED, KILLED].map(|ions| work.first(cascade, ions));
        let expected = work.resume(&clean, "expected");
        assert_eq!(ions(&expected), (1..=TOTAL).collect::<Vec<_>>(), "type {cascade}");
        let complete = EVENTS.map(|name| std::fs::read(killed.join(name)).unwrap());
        // The last line can end anywhere, but a save writes the ions before it.
        for lost in [0, 1, 2, 17, 90, usize::MAX] {
            for (name, bytes) in EVENTS.iter().zip(&complete) {
                let saved = std::fs::metadata(clean.join(name)).unwrap().len() as usize;
                std::fs::write(killed.join(name), &bytes[..bytes.len().saturating_sub(lost).max(saved)]).unwrap();
            }
            let resumed = work.resume(&killed, &format!("resumed{lost}"));
            for name in EVENTS {
                let [a, b] = [&resumed, &expected].map(|d| std::fs::read(d.join(name)).unwrap());
                assert!(a == b, "type {cascade}: {name} after a loss of {lost} bytes");
            }
        }
    }
}
