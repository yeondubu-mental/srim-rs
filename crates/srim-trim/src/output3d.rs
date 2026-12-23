//! The seven 100 x 100 files of TRIM's 3D plot windows (`*-3D.txt`).
//!
//! TRIM writes them only when such a window asks for its data. `RANGE_3D.txt`,
//! the list of single ions, is another file.

use crate::error::Result;
use crate::num::{add_to, Num};
use srim_io::checkpoint::{Tally, Variant};
use srim_io::text::latin1_encode;
use srim_io::trim_output::DistributionState;
use srim_io::vbfmt::{vb_format, vb_str};
use srim_x87::raw;
use std::path::Path;

struct Table {
    name: &'static str,
    title: &'static str,
    units: &'static str,
    about: &'static [&'static str],
    tallies: &'static [Tally],
    /// Atoms: scaled by 10^8, without the note on few ions.
    density: bool,
    per_ion: bool,
}

// The texts are the original ones, "VACANCIES =  Replacements" included.
const TABLES: [Table; 7] = [
    Table {
        name: "Range-3D.txt",
        title: "        Final ION DISTRIBUTION        ",
        units: "       ION DISTRIBUTION Units are  >>>>  (Atoms/cm3)/(Atoms/cm2)  <<<<  ",
        about: &["             Below is an array of 10,000 values of final ION POSITIONS."],
        tallies: &[Tally::Range3D],
        density: true,
        per_ion: true,
    },
    Table {
        name: "Recoil-3D.txt",
        title: "        Final RECOIL DISTRIBUTION        ",
        units: "      RECOIL DISTRIBUTION Units are  >>>>  (Atoms/cm3)/(Atoms/cm2)  <<<<  ",
        about: &["             Below is an array of 10,000 values of final RECOIL POSITIONS."],
        tallies: &[Tally::Recoil3D],
        density: true,
        // Despite its unit line TRIM never divides this table by the ion count.
        per_ion: false,
    },
    Table {
        name: "Ioniz-3D.txt",
        title: "        Ion and Recoil IONIZATION     ",
        units: "       Ionization Energy Units are  >>>>  eV /(Angstrom-Ion)  <<<<  ",
        about: &[
            "             Below is an array of 10,000 values of target Ionization.",
            "             It includes ionization by both the ion and all recoils.",
        ],
        tallies: &[Tally::Ioniz3D],
        density: false,
        per_ion: true,
    },
    Table {
        name: "Phonon-3D.txt",
        title: "        Ion and Recoil PHONONS     ",
        units: "       Phonon Energy Units are  >>>>  eV /(Angstrom-Ion)  <<<<  ",
        about: &[
            "             Below is an array of 10,000 values of target Phonons.",
            "             It includes phonons by both the ion and all recoils.",
        ],
        tallies: &[Tally::Phonon3D],
        density: false,
        per_ion: true,
    },
    Table {
        name: "Displace-3D.txt",
        title: "        Target Atom DISPLACEMENTS     ",
        units: "      Target Atom DISPLACEMENTS >>>>  Displacements/(Angstrom-Ion)  <<<<  ",
        about: &[
            "             Below is an array of 10,000 values of target DISPLACEMENTS.",
            "             It includes displacements by both the ion and all recoils.",
        ],
        tallies: &[Tally::NoVac3D, Tally::Vac3D],
        density: false,
        per_ion: true,
    },
    Table {
        name: "Vacancy-3D.txt",
        title: "        Target Atom VACANCIES                   ",
        units: "      Target Atom VACANCIES =  Vacancies/(Angstrom-Ion) <<<<  ",
        about: &[
            "             Below is an array of 10,000 values of target VACANCIES.",
            "             It includes vacancies produced by both the ion and all recoils.",
        ],
        tallies: &[Tally::Vac3D],
        density: false,
        per_ion: true,
    },
    Table {
        name: "Replace-3D.txt",
        title: "        Target Atom REPLACEMENT COLLISIONS",
        units: "      Target Atom VACANCIES =  Replacements/(Angstrom-Ion) <<<<  ",
        about: &[
            "             Below is an array of 10,000 values of target REPLACEMENT COLLISIONS.",
            "             It includes replacements by both the ion and all recoils.",
        ],
        tallies: &[Tally::NoVac3D],
        density: false,
        per_ion: true,
    },
];

/// Names of the files in writing order.
pub const FILES_3D: [&str; 7] = [
    TABLES[0].name, TABLES[1].name, TABLES[2].name, TABLES[3].name, TABLES[4].name, TABLES[5].name, TABLES[6].name,
];

fn render(state: &DistributionState, table: &Table) -> Result<String> {
    let num = Num::from_variant;
    let ions = num(state.ion_count()?);
    let (rule, wide, dash) = ("=".repeat(40), "=".repeat(77), "-".repeat(63));
    let mut out = state.grid_header(&[
        &rule,
        table.title,
        " This is a special 3-D array of 100x100 values.  ",
        " These values can be used as input to other graphics software.",
        &rule,
    ])?;
    let mut line = |text: &str| {
        out.push_str(text);
        out.push_str("\r\n");
    };
    line(&wide);
    line(table.units);
    line(&wide);
    if !table.density && ions.v() < 20.0 {
        line(&dash);
        line("-  NOTE: Because of the application of straggling to the ion  -");
        line("-  energy, Ionization is not accurate for less than 20 ions!  -");
        line(&dash);
    }
    table.about.iter().for_each(|text| line(text));
    line("             The values form a 100x100 spatial array.");
    line("  TARGET     The depth values are in the first column, on the left.");
    let depth = |bin: i64| (num(state.xmin) + num(state.bin_width) * Num::Int(bin)) + Num::F64(0.01);
    // Int: bins narrower than 10 Å print 0.
    let step = raw::floor((((depth(2) + Num::F64(0.1)) - depth(1)) / Num::Int(10)).v());
    line(&format!("  DEPTH      The grid of values are spaced at intervals of >> {} nm <<", vb_str(step)));
    line("  (Ang)      The Beam enters the target at column #50 of the top row.");
    line(&format!("{} {}", "-".repeat(11), "-".repeat(67)));
    // Most cells are empty and print the same text.
    let cell = |v: Variant| -> Result<String> {
        let mut v = num(v);
        if table.density {
            v = v * Num::F64(1e8);
        }
        if table.per_ion {
            v = v / ions;
        }
        Ok(match v.print() {
            Some(v) => vb_format(v, "  0000.00E+00")?,
            None => String::new(),
        })
    };
    let empty = cell(Variant::Empty)?;
    for i in 0..100 {
        let mut row = depth(i as i64 + 1).print().map_or(Ok(String::new()), |v| vb_format(v, "  00000E+00"))? + " ";
        for j in 0..100 {
            let at = |t: &Tally| state.arrays.tally(*t)[i + 100 * j];
            let mut v = at(&table.tallies[0]);
            for t in &table.tallies[1..] {
                add_to(&mut v, num(at(t)));
            }
            row.push(' ');
            if num(v).v() == 0.0 { row.push_str(&empty) } else { row.push_str(&cell(v)?) }
        }
        line(&(row + " "));
    }
    Ok(out)
}

/// Write the seven files into `directory`.
pub fn write(state: &DistributionState, directory: &Path) -> Result<()> {
    for table in &TABLES {
        std::fs::write(directory.join(table.name), latin1_encode(&render(state, table)?)?)?;
    }
    Ok(())
}
