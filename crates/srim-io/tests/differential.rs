//! Comparison with values written by the Python reference (tools/gen_golden.py).
//!
//! `SRIM_IO_GOLDEN` selects another golden directory. Tests that need files
//! too large to copy read them from `SRIM_PY_ROOT` (default
//! `$HOME/Documents/srim-py`) and report how many were not available.

use srim_io::checkpoint::*;
use srim_io::num::parse_vb_number;
use srim_io::tables::*;
use srim_io::text::{latin1_encode, CrlfWriter};
use srim_io::trimin::*;
use srim_io::vbfmt::*;
use srim_io::{sha256_hex, Error, Result, VbNum};
use std::path::PathBuf;

fn golden(name: &str) -> PathBuf {
    std::env::var_os("SRIM_IO_GOLDEN")
        .map_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden"), PathBuf::from)
        .join(name)
}

fn rows(name: &str) -> Vec<Vec<String>> {
    let text = std::fs::read_to_string(golden(name)).unwrap();
    text.strip_suffix('\n').unwrap().split('\n').map(|l| l.split('\t').map(str::to_owned).collect()).collect()
}

fn reference_root() -> PathBuf {
    std::env::var_os("SRIM_PY_ROOT").map_or_else(
        || PathBuf::from(std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).unwrap_or_default()).join("Documents/srim-py"),
        PathBuf::from,
    )
}

fn unhex(s: &str) -> Vec<u8> {
    s.as_bytes().chunks(2).map(|c| u8::from_str_radix(std::str::from_utf8(c).unwrap(), 16).unwrap()).collect()
}

fn unhex_text(s: &str) -> String {
    String::from_utf8(unhex(s)).unwrap()
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn bits(v: f64) -> String {
    format!("{:016x}", v.to_bits())
}

fn n(v: impl Into<VbNum>) -> String {
    match v.into() {
        VbNum::Int(v) => format!("i{v}"),
        v => format!("d{}", bits(v.as_f64())),
    }
}

fn ns<T: Into<VbNum> + Copy>(v: &[T]) -> String {
    v.iter().map(|v| n(*v)).collect::<Vec<_>>().join(",")
}

fn number(s: &str) -> VbNum {
    let double = |s: &str| f64::from_bits(u64::from_str_radix(s, 16).unwrap());
    match s.as_bytes()[0] {
        b'i' => VbNum::Int(s[1..].parse().unwrap()),
        b'd' => VbNum::Double(double(&s[1..])),
        b's' => VbNum::Single(double(&s[2..]) as f32),
        _ => panic!("{s}"),
    }
}

#[derive(Default)]
struct Count {
    checked: usize,
    failures: Vec<String>,
}

impl Count {
    fn check(&mut self, what: impl Fn() -> String, actual: &str, expected: &str) {
        self.checked += 1;
        if actual != expected {
            self.failures.push(format!("{}\n  actual   {actual:?}\n  expected {expected:?}", what()));
        }
    }
    fn finish(self, name: &str) {
        println!("{name}: {} compared, {} mismatches", self.checked, self.failures.len());
        assert!(self.checked > 0);
        assert!(self.failures.is_empty(), "{}", self.failures[..self.failures.len().min(8)].join("\n"));
    }
}

// ------------------------------------------------------------------ vbfmt

#[test]
fn format_matches_python() {
    let (mut format, mut plain) = (Count::default(), Count::default());
    for r in rows("vbfmt.tsv") {
        let x = number(&r[0]);
        if r[2] != "PY-LIMIT" {
            format.check(|| format!("Format$({}, {:?})", r[0], r[1]), &vb_format(x, &r[1]).unwrap(), &r[2]);
        }
        plain.check(|| format!("CStr {}", r[0]), &vb_cstr(x), &r[3]);
        plain.check(|| format!("Str$ {}", r[0]), &vb_str(x), &r[4]);
        plain.check(|| format!("Print {}", r[0]), &vb_print_num(x), &r[5]);
    }
    format.finish("Format$ vs Python");
    plain.finish("CStr/Str$/Print vs Python");
}

#[test]
fn format_matches_c_writer() {
    let mut t = Count::default();
    for r in rows("writer_c.tsv") {
        let v = f64::from_bits(u64::from_str_radix(&r[0], 16).unwrap());
        let x = if r[1] == "1" { VbNum::Single(v as f32) } else { VbNum::Double(v) };
        t.check(|| format!("Format$({v:e}, {:?})", r[2]), &vb_format(x, &r[2]).unwrap(), &r[3]);
        t.check(|| format!("CStr {v:e}"), &vb_cstr(x), &r[4]);
        t.check(|| format!("Str$ {v:e}"), &vb_str(x), &r[5]);
    }
    t.finish("Format$/CStr/Str$ vs writer.c");
}

#[test]
fn field_helpers() {
    assert_eq!((rset("ab", 4), rset("abcde", 3)), ("  ab".into(), "abc".into()));
    assert_eq!((right_field("ab", 4), right_field("abcde", 3)), ("  ab".into(), "cde".into()));
    assert_eq!((lset("ab", 4), lset("abcde", 3)), ("ab  ".into(), "abc".into()));
    let mut w = CrlfWriter::new();
    w.print(" a").line("\u{db}").rule(3, '=');
    assert_eq!(w.into_latin1().unwrap(), b" a\xdb\r\n===\r\n");
    assert!(vb_format(f64::NAN, "0.0").is_err());
    assert!(vb_format(1, "\"0").is_err());
}

// ----------------------------------------------------------------- parsers

#[test]
fn numeric_tokens() {
    let mut t = Count::default();
    for r in rows("tokens.tsv") {
        t.check(|| format!("token {:?}", r[0]), &parse_vb_number(&r[0]).map_or("ERR".into(), n), &r[1]);
    }
    t.finish("numeric tokens");
}

#[test]
fn shortest_text() {
    let mut t = Count::default();
    for r in rows("shortest.tsv") {
        t.check(|| r[0].clone(), &number(&r[0]).to_string(), &r[1]);
    }
    t.finish("shortest number text");
}

fn dump_trim(t: &TrimInput) -> Result<String> {
    let mut o = vec![
        format!("title={}", t.title),
        format!("ion={}", ns(&[t.ion_z.into(), t.ion_mass, t.energy, t.angle, t.number_ions, t.bragg_ion, t.autosave.into()])),
        format!("run={}", ns(&[t.cascade, t.seed1, t.seed2])),
        format!("files={},{}", ns(&[t.file_ranges, t.file_backscatt, t.file_transmit, t.file_sputtered, t.file_collisions]), n(t.file_exyz)),
        format!("target={}", t.target_name),
        format!("plot={}", ns(&[t.plot_type.into(), t.xmin, t.xmax])),
    ];
    o.extend(t.elements.iter().map(|e| format!("element={}|{}", e.symbol, ns(&[e.z.into(), e.mass]))));
    o.extend(t.layers.iter().map(|l| {
        format!("layer={}|{}|{}", l.name, ns(&[l.width, l.density, l.phase.into(), l.bragg]), ns(&l.stoich))
    }));
    o.push(format!("ed={}", ns(&t.ed)));
    o.push(format!("lattice={}", ns(&t.lattice)));
    o.push(format!("surface={}", ns(&t.surface)));
    o.push(format!("stopping={}", n(t.stopping_version)));
    Ok(o.join("\n") + "\n" + &t.to_text()?)
}

fn dump_sr(s: &SrInput) -> Result<String> {
    let mut o = vec![
        format!("output={}", s.output_name),
        format!("ion={}", ns(&[s.ion_z, s.ion_mass])),
        format!("target={}", ns(&[s.phase, s.density, s.correction])),
    ];
    o.extend(s.elements.iter().map(|e| format!("element={}|{}", e.name, ns(&[e.z, e.stoich, e.mass]))));
    o.push(format!("units={}", n(s.units)));
    o.push(format!("range={}", ns(&[s.emin, s.emax])));
    o.push(format!("energies={}", ns(&s.energies)));
    Ok(o.join("\n") + "\n" + &s.to_text()?)
}

fn dump_input(name: &str, raw: &[u8]) -> String {
    let dump = if name.to_ascii_uppercase().ends_with("SR.IN") {
        SrInput::parse(raw).and_then(|s| dump_sr(&s))
    } else {
        TrimInput::parse(raw).and_then(|t| dump_trim(&t))
    };
    dump.unwrap_or_else(|_| "ERR".into())
}

fn dump_dat(raw: &[u8], cursor: usize, ignore: bool) -> String {
    let code = |e: Error| match e {
        Error::Runtime(code, _) => format!("E{code}"),
        e => panic!("{e}"),
    };
    let dat = match TrimDat::parse(raw, cursor, ignore) {
        Ok(dat) => dat,
        Err(e) => return code(e),
    };
    dat.map(|row| match row {
        Ok(row) => row
            .map(|v| (if v.quoted { "q" } else { "" }).to_owned() + &v.value.map_or("null".into(), bits))
            .join(","),
        Err(e) => code(e),
    })
    .collect::<Vec<_>>()
    .join("\n")
}

#[test]
fn reference_inputs() {
    let (mut inputs, mut dats, mut fixtures) = (Count::default(), Count::default(), Count::default());
    let mut missing = 0;
    for r in rows("inputs.tsv") {
        let reference = r[1].starts_with("reference/");
        let path = if reference { golden(&r[1]) } else { reference_root().join(&r[1]) };
        let Ok(raw) = std::fs::read(&path) else {
            assert!(!reference, "{}", path.display());
            missing += 1;
            continue;
        };
        if let (true, Ok(live)) = (reference, std::fs::read(reference_root().join(&r[1]))) {
            assert!(live == raw, "copied reference input differs: {}", r[1]);
        }
        let is_input = r[0] == "in";
        let mut actual = if is_input { dump_input(&r[1], &raw) } else { dump_dat(&raw, 0, r[0] == "dat1") };
        let expected = if r[2].starts_with("sha256:") {
            actual = format!("sha256:{}", sha256_hex(actual.as_bytes()));
            r[2].clone()
        } else {
            unhex_text(&r[2])
        };
        if reference {
            assert_ne!(expected, "ERR");
        }
        let t = if !reference { &mut fixtures } else if is_input { &mut inputs } else { &mut dats };
        t.check(|| r[1].clone(), &actual, &expected);
    }
    assert_eq!(inputs.checked, 115);
    inputs.finish("reference TRIM.IN/SR.IN");
    dats.finish("reference TRIM.DAT (two column modes)");
    println!("fixture inputs not available: {missing}");
    if fixtures.checked > 0 {
        fixtures.finish("fixture TRIM.IN/SR.IN/TRIMIN.sav/TRIM.DAT");
    }
}

#[test]
fn single_fields_are_singles() {
    let raw = std::fs::read(golden("reference/A_Ar10keV_thin3/TRIM.IN")).unwrap();
    let t = TrimInput::parse(&raw).unwrap();
    assert_eq!(t.ion_mass, VbNum::Single(39.948));
    assert_eq!(t.layers[1].density, VbNum::Single(2.32));
    assert_eq!(t.layers[1].stoich[1], VbNum::Single(0.333333));
    assert_eq!((t.energy, t.layers[0].width), (VbNum::Int(10), VbNum::Int(100)));
    assert_eq!(t.elements[0].mass, VbNum::Double(26.982));
}

/// The expected values come from the Python port, except in seven files with a damaged
/// `Atom` line. There they follow the fixed 15 characters TRIM.exe skips; the original
/// itself was run on these files.
#[test]
fn mutated_inputs() {
    let mut t = Count::default();
    let mut accepted = 0;
    for r in rows("mutated_inputs.tsv") {
        let expected = unhex_text(&r[2]);
        accepted += usize::from(expected != "ERR");
        let raw = unhex(&r[1]);
        t.check(|| format!("{}: {}", r[0], String::from_utf8_lossy(&raw)), &dump_input(&r[0], &raw), &expected);
    }
    println!("{accepted} of {} mutated inputs are accepted by the reference", t.checked);
    t.finish("mutated TRIM.IN/SR.IN");
}

#[test]
fn dat_cases() {
    let mut t = Count::default();
    for r in rows("dat_cases.tsv") {
        let raw = unhex(&r[0]);
        let actual = dump_dat(&raw, r[1].parse().unwrap(), r[2] == "1");
        t.check(|| String::from_utf8_lossy(&raw).into_owned(), &actual, &unhex_text(&r[3]));
    }
    t.finish("TRIM.DAT cases");
}

#[test]
fn cfg_cases() {
    let mut t = Count::default();
    for r in rows("cfg.tsv") {
        let raw = unhex(&r[0]);
        let read = match TrimSettings::parse(&raw) {
            Ok(s) => {
                let mut o = vec![ns(&s.ion_colors)];
                o.extend(s.recoil_colors.iter().map(|c| ns(c)));
                o.extend([ns(&s.label), ns(&s.distributions), ns(&s.background), n(s.recoil_limit)]);
                o.extend([0, 16777215].map(|b| hex(&s.render_gui_exit(b, embedded::TRIM_CFG).unwrap())));
                o.join("\n")
            }
            Err(Error::Runtime(code, _)) => format!("E{code}"),
            // A color beyond a VB Long; the reference may report another bad row first.
            Err(Error::Overflow(_)) if r[1] == hex(b"LONG") || r[1] == hex(b"ERR") => unhex_text(&r[1]),
            Err(_) => "ERR".into(),
        };
        let what = || String::from_utf8_lossy(&raw).into_owned();
        t.check(what, &read, &unhex_text(&r[1]));
        t.check(what, &build_trim_cfg(12345, &raw).map_or("ERR".into(), |b| hex(&b)), &r[2]);
    }
    t.finish("TRIM.cfg read/rewrite");
}

// ------------------------------------------------------------------ tables

fn dump_compound(c: &CompoundRecord) -> String {
    let flag = |b: bool| if b { "1" } else { "0" };
    let mut o = vec![
        "P".to_owned(),
        c.name.clone(),
        bits(c.density_g_cm3),
        c.components.iter().map(|x| format!("{}:{}", x.atomic_number, bits(x.percentage))).collect::<Vec<_>>().join(","),
        c.bond_structure.map(bits).join(","),
        c.section.as_ref().map_or("None".into(), |s| format!("Some {s}")),
        c.display_description.clone(),
        c.comments.len().to_string(),
    ];
    o.extend(c.comments.iter().cloned());
    o.push([c.is_mass_percent, c.repaired_missing_name_separator, c.repaired_quote_whitespace_before_comma, c.repaired_trailing_empty_delimiter].map(flag).concat());
    o.push(c.source_data_line.to_string());
    o.push(c.raw_data_line.clone());
    o.join("\x01").replace('\t', "\x01")
}

#[test]
fn stock_tables() {
    let s = StockTables::stock().unwrap();
    let (mut scoef, mut snuc, mut atoms, mut compounds) = <(Count, Count, Count, Count)>::default();
    let mut integers = 0;
    let mut compound = s.compounds.iter();
    for r in rows("tables.tsv") {
        let at = |i: usize| r[i].parse::<usize>().unwrap();
        match &r[0][..1] {
            "S" => {
                let row = s.scoef.row(at(1)).unwrap();
                assert_eq!((&row.symbol, &row.name), (&r[2], &r[3]));
            }
            "C" => {
                let row = s.scoef.row(at(1)).unwrap();
                let v = row.coefficients[at(2) - 1];
                assert_eq!(s.scoef.value(at(1), at(2)), Some(v.as_f64()));
                integers += usize::from(v.vartype() == 2);
                let actual = format!("{}|{}|{}", row.tokens[at(2) - 1], v.vartype(), bits(v.as_f64()));
                scoef.check(|| format!("SCOEF03 {} {}", r[1], r[2]), &actual, &r[3..].join("|"));
            }
            "N" => {
                let p = s.snuc.pair(at(1), at(2)).unwrap();
                assert_eq!((usize::from(p.z1), usize::from(p.z2)), (at(1), at(2)));
                for (v, e) in p.fields.iter().zip(&r[3..]) {
                    snuc.check(|| format!("SNUC03 {} {}", r[1], r[2]), &bits(*v), e);
                }
            }
            "A" => {
                let a = &s.atoms[at(1) - 1];
                let mut o = vec!["A".to_owned(), a.z.to_string(), a.symbol.clone(), a.name.clone(), a.mai_mass_number.to_string()];
                o.extend([a.mai_weight, a.natural_weight, a.density_g_cm3, a.atomic_density_cm3, a.fermi_velocity, a.heat_sublimation,
                    a.gas_density_g_cm3, a.gas_atomic_density_cm3].map(bits));
                o.extend([a.source_line.to_string(), a.raw_line.clone()]);
                assert_eq!(o.len(), r.len());
                for (v, e) in o.iter().zip(&r) {
                    atoms.check(|| format!("ATOMDATA {}", r[1]), v, e);
                }
            }
            _ => compounds.check(|| r[0].clone(), &dump_compound(compound.next().unwrap()), &r[0]),
        }
    }
    assert!(compound.next().is_none());
    assert_eq!((scoef.checked, integers), (92 * 93, 777));
    assert_eq!((snuc.checked, atoms.checked, compounds.checked), (4278 * 4, 92 * 15, 357));
    assert!(s.snuc.pair(2, 1).is_none() && s.snuc.pair(0, 1).is_none() && s.snuc.pair(92, 93).is_none());
    scoef.finish("SCOEF03 cells (token, type, bits)");
    snuc.finish("SNUC03 coefficients");
    atoms.finish("ATOMDATA fields");
    compounds.finish("Compound.dat records");

    assert_eq!(sha256_hex(embedded::SNUC03), SNUC03_SHA256);
    assert_eq!(sha256_hex(embedded::ATOMDATA), ATOMDATA_SHA256);
    assert_eq!(sha256_hex(embedded::COMPOUND), COMPOUND_SHA256);
    let data = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data");
    assert!(StockTables::load(data).unwrap() == s);
}

#[test]
fn edited_scoef() {
    let stock = ScoefTable::stock().unwrap();
    let mut t = Count::default();
    for r in rows("edited_scoef.tsv") {
        let (z, column): (usize, usize) = (r[0].parse().unwrap(), r[1].parse().unwrap());
        let mut lines: Vec<String> = std::str::from_utf8(embedded::SCOEF03).unwrap().lines().map(str::to_owned).collect();
        let row = &stock.rows[z - 1];
        let mut tokens = row.tokens.clone();
        tokens[column - 1] = r[2].clone();
        lines[z - 1] = format!("\"{}\" \"{}\" {}", row.symbol, row.name, tokens.join(" "));
        let edited = lines.join("\r\n") + "\r\n";
        assert!(ScoefTable::parse_stock(edited.as_bytes()).is_err());
        let actual = ScoefTable::parse_edited(edited.as_bytes(), &stock).map_or("ERR".into(), |t| bits(t.value(z, column).unwrap()));
        t.check(|| format!("{r:?}"), &actual, &r[3]);
    }
    t.finish("edited SCOEF03");
}

#[test]
fn mutated_compounds() {
    let mut t = Count::default();
    for r in rows("mutated_compounds.tsv") {
        let raw = unhex(&r[0]);
        let actual = parse_compounds(&raw).map_or("ERR".into(), |c| c.iter().map(dump_compound).collect::<Vec<_>>().join("\n"));
        t.check(|| String::from_utf8_lossy(&raw).into_owned(), &actual, &unhex_text(&r[1]));
    }
    t.finish("mutated Compound.dat rows");
}

// ----------------------------------------------------------------- Restore

#[test]
fn restore_directories() {
    let (mut arrays, mut texts) = (Count::default(), Count::default());
    let (mut missing, mut rewritten, mut cells) = (0, 0, 0);
    let scratch = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("restore");
    for r in rows("restore.tsv") {
        let dir = reference_root().join(&r[0]);
        if !dir.is_dir() {
            missing += 1;
            continue;
        }
        let dims: Vec<usize> = r[1].split(' ').map(|v| v.parse().unwrap()).collect();
        let a = RestoreArrays::read(&dir, dims[0], dims[1], dims[2]).unwrap();
        let _ = std::fs::remove_dir_all(&scratch);
        a.write(&scratch).unwrap();
        for item in r[2].split(' ') {
            let name = item.split(':').next().unwrap();
            let bytes = std::fs::read(scratch.join(name)).unwrap();
            let count = if let Some(t) = Tally::ALL.iter().find(|t| t.file_name() == name) {
                a.tally(*t).len()
            } else if name == "STOPPING.sav" {
                a.stopping.len()
            } else {
                a.yz_range.len()
            };
            cells += count;
            arrays.check(|| format!("{} {name}", r[0]), &format!("{name}:{count}:{}", sha256_hex(&bytes)), item);
            // Files without an old tail must also reproduce the native bytes.
            let native = std::fs::read(find_file(&dir, name).unwrap()).unwrap();
            if native.len() <= bytes.len() {
                assert!(bytes[..native.len()] == native, "{} {name}", r[0]);
                rewritten += usize::from(native.len() == bytes.len());
            }
        }
        assert!(RestoreArrays::read(&scratch, dims[0], dims[1], dims[2]).unwrap() == a);

        let tdata = Tdata::read(&dir).map_or("ERR".into(), |t| {
            let item = |i: &InputItem| match i {
                InputItem::Number(v) => n(*v),
                InputItem::Text(s) => format!("t{s}"),
            };
            let mut input = TrimInput::read(find_file(&dir, "TRIMIN.sav").unwrap()).unwrap();
            [
                ns(&[t.current, t.total, t.autosave, t.transmitted, t.backscattered]),
                t.ion.iter().map(item).collect::<Vec<_>>().join("|"),
                ns(&t.sums),
                ns(&t.lateral),
                t.previous_x.map_or("null".into(), n),
                ns(&[t.seeds.0, t.seeds.1]),
                ns(&t.file_flags),
                ns(&t.sputter),
                t.dat_cursor.map_or("null".into(), n),
                t.ui_tail.0.join("\n"),
                t.apply_to(&mut input).and_then(|()| dump_trim(&input)).unwrap_or_else(|_| "ERR".into()),
            ]
            .join("\n")
        });
        texts.check(|| r[0].clone(), &tdata, &unhex_text(&r[3]));
    }
    println!("restore directories not available: {missing}");
    println!("{cells} cells; {rewritten} files identical to the native file");
    if arrays.checked > 0 {
        arrays.finish("Restore binary files");
        texts.finish("TDATA.sav read + resume input");
    }
}

#[test]
fn stopping_files() {
    let mut files = 0;
    let Ok(cases) = std::fs::read_dir(reference_root().join("reference")) else {
        return println!("reference tree not available");
    };
    for case in cases {
        let path = case.unwrap().path().join("STOPPING.sav");
        if let Ok(raw) = std::fs::read(path) {
            let s = parse_variants(&raw, false, None).unwrap();
            assert!(s.suffix.is_empty() && s.cells.len().is_multiple_of(1000) && s.to_bytes() == raw);
            files += 1;
        }
    }
    println!("reference STOPPING.sav: {files} files round-trip");
}

#[test]
fn tdata_text() {
    let mut t = Count::default();
    let settings = TrimSettings::parse(embedded::TRIM_CFG).unwrap();
    for r in rows("tdata.tsv") {
        let opts = |s: &str| s.split(' ').map(|v| (v != "-").then(|| number(v))).collect::<Vec<_>>();
        let nums = |s: &str| s.split(' ').map(number).collect::<Vec<_>>();
        let ints = |s: &str| s.split(' ').map(|v| v.parse().unwrap()).collect::<Vec<i32>>();
        let (i, v, stats) = (ints(&r[1]), nums(&r[2]), opts(&r[4]));
        let ui = ints(&r[8]);
        let mut tail = if ui[0] == 0 { UiTail::first_save() } else { UiTail::later_save() };
        if ui[1] == 1 {
            tail.apply_settings(&settings).unwrap();
        }
        if ui[2] == 1 {
            tail.apply_resume().unwrap();
        }
        tail.apply_plot_type(ui[3], true).unwrap();
        if ui[4] == 1 {
            tail.truncate_for_axis_error();
        }
        let (elements, sputter) = r[5]
            .split('|')
            .flat_map(|all| {
                // z followed by six values per element
                all.split(' ').collect::<Vec<_>>().chunks(7).map(|c| {
                    let x = nums(&c[1..].join(" "));
                    (TdataElement { z: c[0].parse().unwrap(), mass: x[0], ed: x[1], lattice: x[2], surface: x[3] }, (x[4], x[5]))
                }).collect::<Vec<_>>()
            })
            .unzip();
        let layers = r[6]
            .split('|')
            .map(|l| {
                let (name, x) = l.split_once('\x01').unwrap();
                let x = nums(x);
                TdataLayer { name: name.into(), width: x[0], bottom: x[1], density: x[2], stoich: x[3..].to_vec() }
            })
            .collect();
        let state = TdataState {
            target_name: r[0].clone(),
            ion_z: i[0], current: i[1], total: i[2], autosave: i[3], transmitted: i[4], backscattered: i[5],
            flags: i[6..].try_into().unwrap(),
            ion_mass: v[0], energy_kev: v[1], angle: v[2], lowest_energy: v[3], ed_min: v[4], xmin: v[5], xmax: v[6], bin_width: v[7],
            ion: opts(&r[3]).into_iter().map(|v| v.map(InputItem::Number)).collect::<Vec<_>>().try_into().unwrap(),
            averages: stats[..3].try_into().unwrap(),
            sums: stats[3..11].try_into().unwrap(),
            lateral_sums: stats[11..15].try_into().unwrap(),
            lateral: stats[15..].try_into().unwrap(),
            elements, sputter, layers,
            dat_cursor: r[7].parse().ok(),
            ui_tail: tail,
        };
        let text = latin1_encode(&state.to_text().unwrap()).unwrap();
        t.check(|| r[8].clone(), &String::from_utf8_lossy(&text), &String::from_utf8_lossy(&unhex(&r[9])));
    }
    t.finish("TDATA.sav text");
}

#[test]
fn variant_records() {
    let cells = [Variant::Empty, Variant::I2(-5), Variant::I4(40000), Variant::R4(0.1), Variant::R8(-0.0)];
    let mut raw = encode_variants(&cells);
    assert_eq!(hex(&raw), "0000".to_owned() + "0200fbff" + "0300409c0000" + "0400cdcccc3d" + "05000000000000000080");
    assert_eq!(parse_variants(&raw, false, None).unwrap().cells, cells);
    raw.extend([9, 9, 1]);
    assert!(parse_variants(&raw, false, None).is_err());
    let s = parse_variants(&raw, true, None).unwrap();
    assert_eq!((s.cells.len(), &s.suffix[..], s.to_bytes()), (5, &[9u8, 9, 1][..], raw));
    // A short payload is an error for the parser and zero-filled by Get.
    assert!(parse_variants(&[5, 0, 1], true, None).is_err());
    assert_eq!(get_variants(&[2, 0, 1], 3).unwrap(), [Variant::I2(1), Variant::Empty, Variant::Empty]);

    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("put.sav");
    let _ = std::fs::remove_file(&path);
    put(&path, b"abcdef").unwrap();
    put(&path, b"XY").unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"XYcdef");
}
