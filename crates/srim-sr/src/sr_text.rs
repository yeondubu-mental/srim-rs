//! The text SRModule and SR.exe write.

use crate::error::{Result, SrError};
use crate::srmodule::SrTable;
use crate::stopping::{single, Coefficients};
use srim_io::text::latin1_encode;
use srim_io::vbfmt::{right_field, rset, vb_cstr, vb_format, vb_str};
use srim_io::VbNum;
use srim_x87::raw::{add, div, mul, sub};

const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November",
    "December",
];
const UNITS: [&str; 8] = [
    " eV/Angstrom ", " keV/micron   ", " MeV/mm       ", " keV/(ug/cm2) ", " MeV/(mg/cm2) ", " keV/(mg/cm2) ",
    "  eV/(1E15 atoms/cm2)", " L.S.S. reduced units",
];
const GUI_UNITS: [&str; 8] = [
    "  eV / Angstrom ", " keV / micron   ", " MeV / mm       ", " keV / (ug/cm2) ", " MeV / (mg/cm2) ",
    " keV / (mg/cm2) ", "  eV / (1E15 atoms/cm2)", " L.S.S. reduced units",
];

/// The calculation date printed in the header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CalcDate {
    pub year: u16,
    /// 1..=12
    pub month: u8,
    pub day: u8,
}

impl CalcDate {
    pub fn new(year: u16, month: u8, day: u8) -> Self {
        CalcDate { year, month, day }
    }

    /// Today in UTC; the standard library has no local calendar.
    pub fn today_utc() -> Self {
        let seconds = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        // Civil date from days, counting years from March.
        let days = (seconds / 86400) as i64 + 719468;
        let (era, day) = (days / 146097, days % 146097);
        let year = (day - day / 1460 + day / 36524 - day / 146096) / 365;
        let day = day - (365 * year + year / 4 - year / 100);
        let m = (5 * day + 2) / 153;
        let month = if m < 10 { m + 3 } else { m - 9 };
        CalcDate {
            year: (era * 400 + year + i64::from(month <= 2)) as u16,
            month: month as u8,
            day: (day - (153 * m + 2) / 5 + 1) as u8,
        }
    }

    fn stamp(self) -> Result<String> {
        let month = (self.month as usize).checked_sub(1).and_then(|m| MONTHS.get(m));
        let month = month.ok_or_else(|| SrError::input("the month must be in 1..=12"))?;
        Ok(format!("{month} {:02}, {:04} ", self.day, self.year))
    }
}

fn fmt(v: impl Into<VbNum>, mask: &str) -> Result<String> {
    vb_format(v, mask).map_err(|_| SrError::OVERFLOW)
}

fn finish(lines: Vec<String>) -> Result<Vec<u8>> {
    let mut text = lines.join("\r\n");
    text.push_str("\r\n");
    latin1_encode(&text).map_err(|e| SrError::input(e.to_string()))
}

/// Energy column; the unit follows the value in eV.
fn energy(kev: f64) -> Result<String> {
    let ev = mul(kev, 1000.0);
    if ev < 1000.0 {
        return Ok(rset(&vb_cstr(ev), 7) + " eV  ");
    }
    let (divisor, unit) = match ev {
        v if v < 1e6 => (1000.0, " keV "),
        v if v < 1e9 => (1e6, " MeV "),
        _ => (1e9, " GeV "),
    };
    Ok(rset(&fmt(div(ev, divisor), "####.00")?, 7) + unit)
}

fn length(v: f64) -> Result<String> {
    if v < 10000.0 {
        return Ok(rset(&fmt(v, "#######")?, 7) + " A   ");
    }
    let (divisor, unit) = match v {
        v if v < 1e7 => (1e4, " um  "),
        v if v < 1e10 => (1e7, " mm  "),
        v if v < 1e13 => (1e10, " m   "),
        _ => (1e13, " km  "),
    };
    Ok(rset(&fmt(div(v, divisor), "####.00")?, 7) + unit)
}

/// The range table.
///
/// `gui_filename` selects the SR.exe report layout, which prints that name.
/// `complete = false` stops after the last row, as an aborted calculation does.
pub fn render_table(
    table: &SrTable,
    k: &Coefficients,
    date: CalcDate,
    gui_filename: Option<&str>,
    complete: bool,
) -> Result<Vec<u8>> {
    let si = &table.input;
    let gui = gui_filename.is_some();
    let units = if gui { &GUI_UNITS } else { &UNITS };
    let unit = table.units() - 1;
    let rule = format!(" {}", "=".repeat(66));
    let ion_name = k.name(table.ion_z());
    let ion_name = if gui { ion_name.trim() } else { ion_name };
    let ion_mass = vb_cstr(VbNum::Single(single(si.ion_mass.as_f64())? as f32));
    let ion = format!(" Ion = {ion_name} [{}] , Mass = {ion_mass} amu", table.ion_z());

    let mut o = vec![rule.clone()];
    if !gui {
        o.push("              Calculation using SRIM-2006 ".into());
    }
    o.push(format!("              SRIM version ---> {}", if gui { "SRIM-2013.00" } else { "SRIM-2012.01" }));
    o.push(format!("              Calc. date   ---> {}", date.stamp()?));
    o.extend([rule.clone(), String::new()]);
    o.push(format!(" Disk File Name = {}", gui_filename.unwrap_or(&si.output_name)));
    o.extend([String::new(), ion.clone(), String::new()]);
    o.push(format!(
        "{}{} g/cm3{} atoms/cm3",
        if gui { " Target Density = " } else { " Density = " },
        fmt(si.density, " 0.0000E+00")?,
        fmt(table.atom_density, " = 0.0000E+00")?
    ));
    if table.is_gas() {
        o.push(" Target is a GAS ".into());
    }
    o.extend(
        [
            " ======= Target  Composition ========",
            "    Atom   Atom   Atomic    Mass     ",
            "    Name   Numb   Percent   Percent  ",
            "    ----   ----   -------   -------  ",
        ]
        .map(String::from),
    );
    let mass_sum = table.targets.iter().zip(&table.fractions).fold(0.0, |m, (t, &f)| add(m, mul(k.mass(t.z), f)));
    for (t, &f) in table.targets.iter().zip(&table.fractions) {
        // Integer times Single stays a Single.
        let percent = if table.single_fractions { single(f * 100.0)? } else { mul(f, 100.0) };
        // The masses come from SCOEF03.DAT. After `0 / 0` the original resumes with the next
        // statement and prints the atomic percentage again.
        let mass_percent = if mass_sum == 0.0 { percent } else { div(mul(k.mass(t.z), percent), mass_sum) };
        let symbol: String = k.symbol(t.z).chars().chain("  ".chars()).take(2).collect();
        o.push(format!(
            "     {symbol}{}{}{}   ",
            right_field(&t.z.to_string(), 7),
            right_field(&fmt(percent, "000.00")?, 10),
            right_field(&fmt(mass_percent, "000.00")?, 10)
        ));
    }
    o.push(format!(" {}", "=".repeat(36)));
    // SRModule replaces a correction of 0 by 1.
    let correction = if si.correction.as_f64() == 0.0 { VbNum::Int(1) } else { si.correction };
    let bragg = match correction {
        VbNum::Int(c) if correction.vartype() == 2 => VbNum::Int(c - 1),
        c => VbNum::Double(sub(c.as_f64(), 1.0)),
    };
    o.push(format!(" Bragg Correction = {}", fmt(bragg, "0.00%")?));
    o.push(format!(" Stopping Units = {}", units[unit]));
    o.extend([" See bottom of Table for other Stopping units ".into(), String::new()]);
    if gui {
        o.extend(
            [
                "        Ion        dE/dx      dE/dx     Projected  Longitudinal   Lateral",
                "       Energy      Elec.      Nuclear     Range     Straggling   Straggling",
                "  --------------  ---------- ---------- ----------  ----------  ----------",
            ]
            .map(String::from),
        );
    } else {
        o.extend([ion, String::new()]);
        o.extend(
            [
                "   Ion        dE/dx      dE/dx     Projected  Longitudinal   Lateral",
                "  Energy      Elec.      Nuclear     Range     Straggling   Straggling",
                "-----------  ---------- ---------- ----------  ----------  ----------",
            ]
            .map(String::from),
        );
    }
    let factor = div(table.unit_factors[unit], table.conversion);
    for row in &table.rows {
        let mut line = energy(row.energy.as_f64())?;
        line += &fmt(mul(factor, row.electronic), "  0.000E+00")?;
        line += &fmt(mul(factor, row.nuclear), "  0.000E+00 ")?;
        for v in row.lengths {
            line += &length(v)?;
        }
        o.push(line);
    }
    if !complete {
        return finish(o);
    }
    o.push("-".repeat(59));
    o.push(" Multiply Stopping by        for Stopping Units".into());
    o.push(" -------------------        ------------------".into());
    for (f, name) in table.unit_factors.iter().zip(units) {
        o.push(fmt(div(*f, table.unit_factors[unit]), "  0.0000E+00               ")? + name);
    }
    o.push(rule);
    let year = if gui { 2008 } else { 2006 };
    o.push(format!(" (C) 1984,1989,1992,1998,{year} by J.P. Biersack and J.F. Ziegler"));
    finish(o)
}

/// The stopping list of `E-Min = E-Max = 0`; it has no date.
pub fn render_list(table: &SrTable, k: &Coefficients) -> Result<Vec<u8>> {
    let si = &table.input;
    let factor = table.unit_factors[table.units() - 1];
    let names: Vec<&str> = table.targets.iter().map(|t| k.symbol(t.z)).collect();
    let phase = if table.is_gas() { " (Gas)" } else { " (Solid)" };
    let mut o = vec![
        format!("Ion = {}, Mass ={}", k.name(table.ion_z()), vb_str(si.ion_mass)),
        format!("Tgt = {}{phase}, Density ={} g/cm3", names.join(" + "), vb_str(si.density)),
        format!("Stopping Units ={}", UNITS[table.units() - 1]),
        "Energy(keV)  S(Elec)    S(Nuc)".into(),
    ];
    for row in &table.rows {
        o.push(
            fmt(row.energy, "0.000E+00")?
                + &fmt(mul(factor, row.electronic), "   0.000E+00")?
                + &fmt(mul(factor, row.nuclear), "  0.000E+00 ")?,
        );
    }
    finish(o)
}
