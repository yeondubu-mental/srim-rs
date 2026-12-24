//! Event files of an interrupted run, cut back to its checkpoint.
//!
//! A run that is killed has filed ions after its last `SRIM Restore`. The original
//! appends to these files all the same, so the ions it calculates again are in them twice.

use crate::output::COLLISION_HEAD;
use srim_io::checkpoint::Tdata;
use std::io::{BufRead, BufReader};
use std::path::Path;

/// The atom files print the last five digits of the ion number.
const DIGITS: i64 = 100_000;

#[derive(Clone, Copy, PartialEq)]
enum Table {
    /// RANGE_3D and EXYZ: `0000215   1.0128E+03 ...`
    Ions,
    /// BACKSCAT, TRANSMIT, SPUTTER and TRIMOUT: `T  215  2 .2099550E+06 ...`
    Atoms,
    /// COLLISON: a bar and `00215`, or `- For Ion 0000215:`
    Collisions,
}

/// The ions that a checkpoint holds.
struct Saved {
    last: i64,
    /// Fewer ions than this follow the last save.
    interval: i64,
    /// Rows `B`, `T` and `S` that are still to come.
    atoms: [i64; 3],
}

impl Saved {
    /// Whether a line is a row of a later ion; `None` if it is not a row.
    fn is_later(&mut self, table: Table, line: &[u8]) -> Option<bool> {
        // At least `least` digits before the byte `end`.
        let number = |text: &[u8], least: usize, end: u8| -> Option<i64> {
            let n = text.iter().take_while(|b| b.is_ascii_digit()).count();
            let found = n >= least && text.get(n) == Some(&end);
            std::str::from_utf8(&text[..n]).ok().filter(|_| found)?.parse().ok()
        };
        let ion = match (table, line) {
            (Table::Atoms, [tag, _, _, _, _, _, b' ', _, _, b' ', b'.', ..]) => {
                let left = &mut self.atoms[b"BTS".iter().position(|t| t == tag)?];
                let ion = number(line[1..].trim_ascii_start(), 1, b' ')?;
                *left -= 1;
                // The digits tell the ions apart where the original has filed some twice.
                return Some(*left < 0 && (ion - self.last - 1).rem_euclid(DIGITS) < self.interval);
            }
            (Table::Atoms, _) => return None,
            (Table::Ions, _) => number(line, 7, b' '),
            (Table::Collisions, [0xb3, rest @ ..]) => number(rest, 5, 0xb3),
            (Table::Collisions, _) => number(line.strip_prefix(b"- For Ion ")?, 7, b':'),
        };
        ion.map(|ion| ion > self.last)
    }

    /// Length of a file up to the first row of the later ions at its end. A last line
    /// without an end does not count.
    fn length(mut self, table: Table, mut file: impl BufRead) -> std::io::Result<u64> {
        let (mut line, mut at, mut keep) = (Vec::new(), 0, 0);
        // The lines of an ion in COLLISON.txt can begin without its number.
        let (mut later, mut known) = (false, true);
        loop {
            line.clear();
            at += file.read_until(b'\n', &mut line)? as u64;
            if line.last() != Some(&b'\n') {
                return Ok(keep);
            }
            if let Some(is_later) = self.is_later(table, &line) {
                (later, known) = (is_later, true);
            }
            // Every ion in COLLISON.txt ends with the column heads.
            let end = table == Table::Collisions && line.strip_suffix(b"\r\n") == Some(COLLISION_HEAD[3].as_bytes());
            if !later && (known || end) {
                keep = at;
            }
            known &= !end;
        }
    }
}

/// Cut the event file `name` at `path` behind the last ion of the checkpoint `tdata`.
/// Files other than the event files are not changed.
pub(crate) fn cut_to_checkpoint(path: &Path, name: &str, tdata: &Tdata) -> std::io::Result<()> {
    let table = match name {
        "RANGE_3D.txt" | "EXYZ.txt" => Table::Ions,
        "BACKSCAT.txt" | "TRANSMIT.txt" | "SPUTTER.txt" | "TRIMOUT.txt" => Table::Atoms,
        "COLLISON.txt" => Table::Collisions,
        _ => return Ok(()),
    };
    let sputtered = tdata.sums.get(7).map_or(0, |v| v.as_f64() as i64);
    let saved = Saved {
        last: tdata.current.into(),
        interval: i64::from(tdata.autosave).abs(),
        atoms: [tdata.backscattered.into(), tdata.transmitted.into(), sputtered],
    };
    let file = std::fs::OpenOptions::new().read(true).write(true).open(path)?;
    let length = saved.length(table, BufReader::with_capacity(1 << 16, &file))?;
    if length < file.metadata()?.len() {
        file.set_len(length)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(atoms: &[(char, i64)]) -> String {
        let row = |(tag, ion): &(char, i64)| {
            let number = format!("     {ion}");
            format!("{tag}{} 10 .1000000E+05   0000000E+00\r\n", &number[number.len() - 5..])
        };
        atoms.iter().map(row).collect()
    }

    fn check(saved: Saved, kept: &str, later: &str) {
        let file = format!("{kept}{later}T  1");
        assert_eq!(saved.length(Table::Atoms, file.as_bytes()).unwrap(), kept.len() as u64);
    }

    #[test]
    fn rare_atoms_of_long_runs() {
        // By its digits the ion 300040 could be 400040, which is later.
        let kept = rows(&[('B', 7), ('T', 99_999), ('T', 100_000), ('S', 250_000), ('S', 250_000), ('B', 300_040)]);
        let later = rows(&[('T', 400_031), ('S', 400_040), ('B', 400_129)]);
        check(Saved { last: 400_030, interval: 100, atoms: [2, 2, 2] }, &format!(" Ion  Atom\r\n{kept}"), &later);
        check(Saved { last: 400_030, interval: 100, atoms: [2, 2, 2] }, &kept, "");
    }

    #[test]
    fn ions_that_the_original_has_filed_twice() {
        let ions = |range: std::ops::RangeInclusive<i64>| rows(&range.map(|ion| ('T', ion)).collect::<Vec<_>>());
        let mark = " \r\n=====================   Resuming TRIM Calculation ========================\r\n";
        // Saved after 99980, killed at 100007, continued, saved at 100020 and killed again.
        let kept = ions(99_961..=100_007) + mark + &ions(99_981..=100_020);
        check(Saved { last: 100_020, interval: 40, atoms: [0, 60, 0] }, &kept, &ions(100_021..=100_055));
    }
}
