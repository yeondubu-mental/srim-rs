//! Stock data tables: SCOEF03.DAT, SNUC03.dat, ATOMDATA and Compound.dat.
//!
//! `load(dir)` reads a SRIM `Data` directory; with the `embedded-data` feature
//! `stock()` returns the SRIM-2013 files compiled into the library.

use crate::num::{number_prefix, parse_f64, parse_vb_number, VbNum};
use crate::text::{cp1252_decode, is_space, lstrip, rstrip, split, splitlines, strip};
use crate::{sha256_hex, Error, Result};
use std::path::Path;

pub const SCOEF03_SHA256: &str = "a328eaaa04e48efed1d15cfbcdf810849115ff352feaac1ee323c3bf4229ecea";
pub const SNUC03_SHA256: &str = "4c7ff553b7be34a1b28a31a6ac89055b800392cbbf0401784da6afc5a693a030";
pub const ATOMDATA_SHA256: &str = "44c8cfd5372b711ea3ca75493462c6339bfdaaa0b803c64de14ec4979369c91b";
pub const COMPOUND_SHA256: &str = "bd86d8fa91c547809bd1b7a22fe88ca27b7c621fa2a89ad2fe6d98135de263b0";

/// The stock files as bytes.
#[cfg(feature = "embedded-data")]
pub mod embedded {
    pub const SCOEF03: &[u8] = include_bytes!("../data/SCOEF03.DAT");
    pub const SNUC03: &[u8] = include_bytes!("../data/SNUC03.dat");
    pub const ATOMDATA: &[u8] = include_bytes!("../data/ATOMDATA");
    pub const COMPOUND: &[u8] = include_bytes!("../data/Compound.dat");
    pub const TRIM_CFG: &[u8] = include_bytes!("../data/TRIM.cfg");
}

/// All four tables.
#[derive(Debug, Clone, PartialEq)]
pub struct StockTables {
    pub scoef: ScoefTable,
    pub snuc: SnucTable,
    pub atoms: Vec<AtomDataRecord>,
    pub compounds: Vec<CompoundRecord>,
}

impl StockTables {
    /// Requires the exact SCOEF03.DAT; the other files only need a valid layout.
    pub fn load(data_dir: impl AsRef<Path>) -> Result<Self> {
        let read = |name: &str| std::fs::read(data_dir.as_ref().join(name));
        Self::parse(&read("SCOEF03.DAT")?, &read("SNUC03.dat")?, &read("ATOMDATA")?, &read("Compound.dat")?)
    }

    #[cfg(feature = "embedded-data")]
    pub fn stock() -> Result<Self> {
        Self::parse(embedded::SCOEF03, embedded::SNUC03, embedded::ATOMDATA, embedded::COMPOUND)
    }

    fn parse(scoef: &[u8], snuc: &[u8], atoms: &[u8], compounds: &[u8]) -> Result<Self> {
        Ok(StockTables {
            scoef: ScoefTable::parse_stock(scoef)?,
            snuc: SnucTable::parse(snuc)?,
            atoms: parse_atomdata(atoms)?,
            compounds: parse_compounds(compounds)?,
        })
    }
}

fn ascii(bytes: &[u8], file: &str) -> Result<String> {
    if !bytes.is_ascii() {
        return Err(Error::format(format!("{file} must be ASCII")));
    }
    Ok(bytes.iter().map(|b| *b as char).collect())
}

// ---------------------------------------------------------------- SCOEF03

pub const SCOEF_COLUMNS: usize = 93;

#[derive(Debug, Clone, PartialEq)]
pub struct ScoefRow {
    pub atomic_number: u8,
    pub symbol: String,
    /// Symbol and name with the padding of the file, as printed in SR output.
    pub symbol_padded: String,
    pub name: String,
    pub tokens: Vec<String>,
    /// Integer (I2) or Double, as native `Input #` stores each cell.
    pub coefficients: Vec<VbNum>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScoefTable {
    pub rows: Vec<ScoefRow>,
}

impl ScoefTable {
    /// The exact stock file. Its 8556 cells have been captured from native SRIM.
    pub fn parse_stock(bytes: &[u8]) -> Result<Self> {
        let actual = sha256_hex(bytes);
        if actual != SCOEF03_SHA256 {
            return Err(Error::SourceMismatch { expected: SCOEF03_SHA256, actual });
        }
        Self::parse_layout(bytes)
    }

    /// A user-edited file: same 92 rows and identities, any supported coefficients.
    pub fn parse_edited(bytes: &[u8], stock: &ScoefTable) -> Result<Self> {
        let table = Self::parse_layout(bytes)?;
        for (row, original) in table.rows.iter().zip(&stock.rows) {
            let z = original.atomic_number;
            if (&row.symbol, &row.name, &row.tokens[0]) != (&original.symbol, &original.name, &original.tokens[0]) {
                return Err(Error::format(format!("edited SCOEF03 row {z} identity differs from the stock table")));
            }
            for (column, (token, stock)) in row.tokens.iter().zip(&original.tokens).enumerate() {
                let exponent = token.split_once(['e', 'E']).map_or("0", |(_, e)| e);
                if token != stock && (token.len() > 128 || !exponent.parse::<i64>().is_ok_and(|e| e.abs() <= 350)) {
                    return Err(Error::format(format!("unsupported edited SCOEF03 token at Z={z}, column={}: {token:?}", column + 1)));
                }
            }
        }
        Ok(table)
    }

    pub fn load(path: impl AsRef<Path>) -> Result<Self> {
        Self::parse_stock(&std::fs::read(path)?)
    }

    #[cfg(feature = "embedded-data")]
    pub fn stock() -> Result<Self> {
        Self::parse_stock(embedded::SCOEF03)
    }

    fn parse_layout(bytes: &[u8]) -> Result<Self> {
        let text = ascii(bytes, "SCOEF03")?;
        let lines = splitlines(&text);
        if lines.len() != 92 {
            return Err(Error::format(format!("SCOEF03 has {} rows, expected 92", lines.len())));
        }
        let mut rows = Vec::with_capacity(92);
        for (i, line) in lines.iter().enumerate() {
            let z = i + 1;
            let mut fields = quoted_fields(line)
                .ok_or_else(|| Error::format(format!("invalid quoted fields in SCOEF03 row {z}")))?;
            if fields.len() != SCOEF_COLUMNS + 2 {
                return Err(Error::format(format!("SCOEF03 row {z} has {} fields, expected 95", fields.len())));
            }
            let tokens = fields.split_off(2);
            if tokens[0] != z.to_string() {
                return Err(Error::format(format!("SCOEF03 first numeric token at row {z} is not Z={z}")));
            }
            let coefficients = tokens
                .iter()
                .enumerate()
                .map(|(c, t)| {
                    if t.len() != strip(t).len() {
                        return Err(Error::format("blank inside a numeric token"));
                    }
                    parse_vb_number(t).map_err(|e| Error::format(format!("SCOEF03 Z={z}, column={}: {e}", c + 1)))
                })
                .collect::<Result<_>>()?;
            let name = fields.pop().unwrap();
            let symbol_padded = fields.pop().unwrap();
            rows.push(ScoefRow {
                atomic_number: z as u8,
                symbol: strip(&symbol_padded).to_owned(),
                symbol_padded,
                name,
                tokens,
                coefficients,
            });
        }
        Ok(ScoefTable { rows })
    }

    /// Row of atomic number `z` (1..=92).
    pub fn row(&self, z: usize) -> Option<&ScoefRow> {
        self.rows.get(z.checked_sub(1)?)
    }

    /// Cell of 1-based column `column` as binary64.
    pub fn value(&self, z: usize, column: usize) -> Option<f64> {
        Some(self.row(z)?.coefficients.get(column.checked_sub(1)?)?.as_f64())
    }
}

/// Blank-separated fields; double quotes protect blanks.
fn quoted_fields(line: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let mut current: Option<String> = None;
    let mut quoted = false;
    for c in line.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                current.get_or_insert_with(String::new);
            }
            '\\' | '\'' => return None,
            ' ' | '\t' | '\r' | '\n' if !quoted => out.extend(current.take()),
            _ => current.get_or_insert_with(String::new).push(c),
        }
    }
    out.extend(current);
    (!quoted).then_some(out)
}

// ----------------------------------------------------------------- SNUC03

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SnucRecord {
    pub z1: u8,
    pub z2: u8,
    /// Four fit fields in file order.
    pub fields: [f64; 4],
}

/// The 4278 pairs `z1 <= z2 <= 92` in file order.
#[derive(Debug, Clone, PartialEq)]
pub struct SnucTable {
    pub records: Vec<SnucRecord>,
}

impl SnucTable {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let text = crate::text::universal_newlines(&ascii(bytes, "SNUC03")?);
        let mut lines = text.strip_suffix('\n').unwrap_or(&text).split('\n').enumerate();
        let mut records = Vec::with_capacity(4278);
        for z1 in 1..=92u8 {
            for z2 in z1..=92 {
                let (i, line) = lines.next().ok_or_else(|| Error::format("SNUC03 is truncated"))?;
                let bad = |what: &str| Error::format(format!("SNUC03 line {}: {what}", i + 1));
                let parts = split(line);
                if parts.len() != 6 {
                    return Err(bad("expected 6 fields"));
                }
                if parts[0].parse() != Ok(z1) || parts[1].parse() != Ok(z2) {
                    return Err(bad(&format!("expected pair ({z1}, {z2})")));
                }
                let mut fields = [0.0; 4];
                for (field, token) in fields.iter_mut().zip(&parts[2..]) {
                    *field = parse_f64(token).filter(|v| v.is_finite()).ok_or_else(|| bad("invalid coefficient"))?;
                }
                records.push(SnucRecord { z1, z2, fields });
            }
        }
        if lines.next().is_some() {
            return Err(Error::format("SNUC03 has an unexpected extra record"));
        }
        Ok(SnucTable { records })
    }

    pub fn load(path: impl AsRef<Path>) -> Result<Self> {
        Self::parse(&std::fs::read(path)?)
    }

    #[cfg(feature = "embedded-data")]
    pub fn stock() -> Result<Self> {
        Self::parse(embedded::SNUC03)
    }

    /// The record stored for exactly `(z1, z2)`; reversed pairs give `None`.
    pub fn pair(&self, z1: usize, z2: usize) -> Option<&SnucRecord> {
        if !(1 <= z1 && z1 <= z2 && z2 <= 92) {
            return None;
        }
        let before = (z1 - 1) * 92 - (z1 - 1) * z1.saturating_sub(2) / 2;
        self.records.get(before + z2 - z1)
    }
}

// ------------------------------------------------- ATOMDATA, Compound.dat

fn number(token: &str, at: &str, field: &str) -> Result<f64> {
    let token = strip(token);
    let b = token.as_bytes();
    if b.is_empty() || number_prefix(b, b"eEdD") != b.len() {
        return Err(Error::format(format!("{at}: {field} is not numeric: {token:?}")));
    }
    parse_f64(&token.replace(['D', 'd'], "e"))
        .filter(|v| v.is_finite())
        .ok_or_else(|| Error::format(format!("{at}: {field} is not finite")))
}

fn integer(token: &str, at: &str, field: &str) -> Result<i32> {
    strip(token).parse().map_err(|_| Error::format(format!("{at}: {field} is not an integer: {token:?}")))
}

#[derive(Debug, Clone, PartialEq)]
pub struct AtomDataRecord {
    pub z: i32,
    pub symbol: String,
    pub name: String,
    /// Most abundant isotope.
    pub mai_mass_number: i32,
    pub mai_weight: f64,
    pub natural_weight: f64,
    pub density_g_cm3: f64,
    pub atomic_density_cm3: f64,
    pub fermi_velocity: f64,
    pub heat_sublimation: f64,
    pub gas_density_g_cm3: f64,
    pub gas_atomic_density_cm3: f64,
    /// 1-based line in the file.
    pub source_line: usize,
    pub raw_line: String,
}

pub fn parse_atomdata(bytes: &[u8]) -> Result<Vec<AtomDataRecord>> {
    const COLUMNS: [(usize, usize); 12] = [
        (0, 3), (3, 6), (6, 20), (20, 24), (24, 32), (32, 40), (40, 48), (48, 57), (57, 63), (63, 68), (68, 78), (78, 86),
    ];
    let text = cp1252_decode(bytes)?;
    let lines = splitlines(&text);
    if lines.len() != 95 || !lines[0].starts_with("At") || !lines[1].starts_with("Nb")
        || !lines[94].starts_with("(c) 1999,2000 J.F. Ziegler")
    {
        return Err(Error::format("ATOMDATA: unrecognized installed 95-line table"));
    }
    let mut records = Vec::with_capacity(92);
    for (i, raw) in lines[2..94].iter().enumerate() {
        let at = format!("ATOMDATA:{}", i + 3);
        let chars: Vec<char> = raw.chars().collect();
        if chars.len() != 86 {
            return Err(Error::format(format!("{at}: expected 86-character record")));
        }
        let fields = COLUMNS.map(|(a, b)| strip(&chars[a..b].iter().collect::<String>()).to_owned());
        let z = integer(&fields[0], &at, "Z")?;
        if z != i as i32 + 1 || fields[1].is_empty() || fields[2].is_empty() {
            return Err(Error::format(format!("{at}: unexpected element identity")));
        }
        records.push(AtomDataRecord {
            z,
            symbol: fields[1].clone(),
            name: fields[2].clone(),
            mai_mass_number: integer(&fields[3], &at, "MAI mass number")?,
            mai_weight: number(&fields[4], &at, "MAI weight")?,
            natural_weight: number(&fields[5], &at, "natural weight")?,
            density_g_cm3: number(&fields[6], &at, "density")?,
            atomic_density_cm3: number(&fields[7], &at, "atomic density")?,
            fermi_velocity: number(&fields[8], &at, "Fermi velocity")?,
            heat_sublimation: number(&fields[9], &at, "heat of sublimation")?,
            gas_density_g_cm3: number(&fields[10], &at, "gas density")?,
            gas_atomic_density_cm3: number(&fields[11], &at, "gas atomic density")?,
            source_line: i + 3,
            raw_line: raw.to_string(),
        });
    }
    Ok(records)
}

pub fn load_atomdata(path: impl AsRef<Path>) -> Result<Vec<AtomDataRecord>> {
    parse_atomdata(&std::fs::read(path)?)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CompoundComponent {
    pub atomic_number: i32,
    /// Atom count, or mass percent when `is_mass_percent`.
    pub percentage: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CompoundRecord {
    pub name: String,
    pub density_g_cm3: f64,
    pub components: Vec<CompoundComponent>,
    pub bond_structure: [f64; 18],
    pub section: Option<String>,
    pub display_description: String,
    pub comments: Vec<String>,
    /// The name starts with `%`.
    pub is_mass_percent: bool,
    pub repaired_missing_name_separator: bool,
    pub repaired_quote_whitespace_before_comma: bool,
    pub repaired_trailing_empty_delimiter: bool,
    /// 1-based line in the file.
    pub source_data_line: usize,
    pub raw_data_line: String,
}

// Three stock rows are malformed; each repair applies to that row only.
const SEPARATOR_FIX: &str = "%Perinatal Rhesus Monkey (W&W)";
const QUOTE_SPACE_FIX: &str = "%A-150 Tissue-Eqiv. Plastic (ICRU-099)";
const TRAILING_FIX: &str = "%Muscle, Skeletal(ICRP ICRU-201)";

/// Strict CSV: a quoted field must be followed by a comma or the line end.
fn csv(line: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let mut chars = line.chars().peekable();
    chars.peek()?;
    loop {
        while chars.next_if_eq(&' ').is_some() {}
        let mut field = String::new();
        if chars.next_if_eq(&'"').is_some() {
            loop {
                match chars.next()? {
                    '"' if chars.next_if_eq(&'"').is_some() => field.push('"'),
                    '"' => break,
                    c => field.push(c),
                }
            }
            if chars.peek().is_some_and(|c| *c != ',') {
                return None;
            }
        } else {
            while let Some(c) = chars.next_if(|c| *c != ',') {
                field.push(c);
            }
        }
        out.push(field);
        if chars.next().is_none() {
            return Some(out);
        }
    }
}

/// A leading quoted string: its unescaped text and the rest of the line.
fn leading_name(line: &str) -> Option<(String, &str)> {
    let body = line.strip_prefix('"')?;
    let mut end = 0;
    loop {
        end += body[end..].find('"')?;
        if !body[end + 1..].starts_with('"') {
            return Some((body[..end].replace("\"\"", "\""), &body[end + 1..]));
        }
        end += 2;
    }
}

struct CompoundFields {
    fields: Vec<String>,
    separator: bool,
    quote_space: bool,
    trailing: bool,
}

fn compound_fields(raw: &str, at: &str) -> Result<CompoundFields> {
    let named = leading_name(strip(raw));
    let mut candidate = raw.to_owned();
    let mut quote_space = false;
    let mut separator = false;
    if let Some((name, rest)) = &named {
        if name == QUOTE_SPACE_FIX && rest.starts_with(is_space) && lstrip(rest).starts_with(',') {
            let gap = rest.len() - lstrip(rest).len();
            let start = raw.len() - lstrip(raw).len() + strip(raw).len() - rest.len();
            candidate.replace_range(start..start + gap, "");
            quote_space = true;
        }
    }
    let mut fields = csv(&candidate).unwrap_or_default();
    if let Some((name, rest)) = &named {
        let value = lstrip(rest);
        let n = number_prefix(value.as_bytes(), b"eEdD");
        if fields.first().is_none_or(|f| !f.ends_with('"')) && name == SEPARATOR_FIX
            && value.len() < rest.len() && n > 0 && lstrip(&value[n..]).starts_with(',')
        {
            fields = csv(value).ok_or_else(|| Error::format(format!("{at}: malformed CSV row")))?;
            fields.insert(0, name.clone());
            separator = true;
        }
    }
    let mut trailing = false;
    match fields.last() {
        None => return Err(Error::format(format!("{at}: malformed CSV row"))),
        Some(last) if last.is_empty() => {
            if fields[0] != TRAILING_FIX || !rstrip(raw).ends_with(',') {
                return Err(Error::format(format!("{at}: unexpected empty final CSV field")));
            }
            fields.pop();
            trailing = true;
        }
        _ => {}
    }
    if fields.len() < 3 {
        return Err(Error::format(format!("{at}: expected name, density and component count")));
    }
    let fields = fields.iter().map(|f| strip(f).to_owned()).collect();
    Ok(CompoundFields { fields, separator, quote_space, trailing })
}

pub fn parse_compounds(bytes: &[u8]) -> Result<Vec<CompoundRecord>> {
    let text = cp1252_decode(bytes)?;
    let lines = splitlines(&text);
    if !lines.first().is_some_and(|l| l.starts_with("# TABLE OF COMPOUNDS AND DATA.")) {
        return Err(Error::format("Compound.dat: missing installed schema heading"));
    }
    let skip = |mut i: usize| {
        while lines.get(i).is_some_and(|l| strip(l).is_empty() || lstrip(l).starts_with('#')) {
            i += 1;
        }
        i
    };
    let mut records = Vec::new();
    let mut section = None;
    let mut i = 0;
    loop {
        i = skip(i);
        let Some(line) = lines.get(i) else { return Ok(records) };
        let line = lstrip(line);
        if let Some(heading) = line.strip_prefix('!') {
            if heading.contains('ß') {
                section = Some(strip(heading).to_owned());
            }
            i += 1;
            continue;
        }
        let at = |i: usize| format!("Compound.dat:{}", i + 1);
        let display = line.strip_prefix('*').ok_or_else(|| Error::format(format!("{}: unexpected line outside record", at(i))))?;
        let data = skip(i + 1);
        let raw = lines
            .get(data)
            .filter(|l| lstrip(l).starts_with('"'))
            .ok_or_else(|| Error::format(format!("{}: missing quoted data row", at(i))))?;
        let here = at(data);
        let row = compound_fields(raw, &here)?;
        let f = &row.fields;
        let density = number(&f[1], &here, "density")?;
        let count = integer(&f[2], &here, "component count")?;
        if f[0].is_empty() || !(1..=8).contains(&count) || f.len() != 3 + 2 * count as usize {
            return Err(Error::format(format!("{here}: invalid name/count/field count")));
        }
        let components = f[3..]
            .chunks(2)
            .map(|c| {
                let atomic_number = integer(&c[0], &here, "component Z")?;
                if !(1..=92).contains(&atomic_number) {
                    return Err(Error::format(format!("{here}: component Z outside 1..92")));
                }
                Ok(CompoundComponent { atomic_number, percentage: number(&c[1], &here, "component percentage")? })
            })
            .collect::<Result<Vec<_>>>()?;
        let bond = skip(data + 1);
        let bond_line = lines.get(bond).ok_or_else(|| Error::format(format!("{here}: missing bond row")))?;
        let bond_structure = split(bond_line)
            .into_iter()
            .map(|t| number(t, &at(bond), "bond"))
            .collect::<Result<Vec<_>>>()?
            .try_into()
            .map_err(|_| Error::format(format!("{}: expected 18 bond values", at(bond))))?;
        let comments: Vec<String> = lines[bond + 1..]
            .iter()
            .map_while(|l| lstrip(l).strip_prefix('$'))
            .map(|c| rstrip(c).to_owned())
            .collect();
        if comments.len() > 8 {
            return Err(Error::format(format!("{}: more than 8 comments", at(bond))));
        }
        i = bond + 1 + comments.len();
        records.push(CompoundRecord {
            name: f[0].clone(),
            density_g_cm3: density,
            components,
            bond_structure,
            section: section.clone(),
            display_description: rstrip(display).to_owned(),
            is_mass_percent: f[0].starts_with('%'),
            repaired_missing_name_separator: row.separator,
            repaired_quote_whitespace_before_comma: row.quote_space,
            repaired_trailing_empty_delimiter: row.trailing,
            source_data_line: data + 1,
            raw_data_line: raw.to_string(),
            comments,
        });
    }
}

pub fn load_compounds(path: impl AsRef<Path>) -> Result<Vec<CompoundRecord>> {
    parse_compounds(&std::fs::read(path)?)
}
