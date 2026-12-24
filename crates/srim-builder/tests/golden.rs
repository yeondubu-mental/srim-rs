//! The builders against files and numbers of the original programs and of
//! `srim-py`. `tools/gen_golden.py` writes `tests/golden`.
//!
//! `SRIM_BUILDER_GOLDEN` selects another golden directory, for example one
//! made with more random choices.

use srim_builder::*;
use srim_io::sha256_hex;
use srim_io::tables::embedded;
use srim_io::text::latin1_encode;
use srim_io::trimin::{SrInput, TrimInput};
use srim_sr::{report, CalcDate};

fn golden(name: &str) -> String {
    let dir = std::env::var("SRIM_BUILDER_GOLDEN");
    let dir = dir.unwrap_or_else(|_| concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden").into());
    std::fs::read_to_string(format!("{dir}/{name}")).unwrap()
}

fn rows(text: &str) -> impl Iterator<Item = Vec<&str>> {
    text.lines().map(|l| l.split('\t').collect())
}

fn digest(bytes: &[u8]) -> String {
    sha256_hex(bytes)[..16].into()
}

fn build(kind: &str, json: &str) -> Result<Vec<u8>> {
    match kind {
        "trim" => build_trim_in_from_json(json),
        "sr" => build_sr_in_from_json(json),
        _ => panic!("{kind}"),
    }
}

#[test]
fn files_of_the_original_programs() {
    let text = golden("native.txt");
    let mut count = [0, 0];
    for block in text.strip_prefix('#').unwrap().trim_end_matches('\n').split("\n#") {
        let (head, body) = block.split_once('\n').unwrap();
        let head: Vec<&str> = head.split('\t').collect();
        let [kind, name, json] = head[..] else { panic!("{head:?}") };
        let mut built = build(kind, json).unwrap_or_else(|e| panic!("{name}: {e}"));
        if name == "srim-2012.01-example" {
            // SRIM-2013 ships this file with the version of its predecessor.
            let text = String::from_utf8(built).unwrap();
            built = text.replacen("SRIM-2013.00", "SRIM-2012.01", 1).into();
        }
        let expected = latin1_encode(&(body.replace('\n', "\r\n") + "\r\n")).unwrap();
        for (b, e) in built.split(|b| *b == b'\n').zip(expected.split(|b| *b == b'\n')) {
            assert_eq!(String::from_utf8_lossy(b), String::from_utf8_lossy(e), "{name}");
        }
        assert_eq!(built, expected, "{name}");
        if name == "srim-2013-example" {
            assert_eq!(built.len(), 586);
        }
        count[usize::from(kind == "sr")] += 1;
    }
    assert_eq!(count, [24, 18]);
}

#[test]
fn defaults_of_all_elements() {
    let text = golden("elements.tsv");
    for (i, row) in rows(&text).enumerate() {
        let e = element_defaults(i as i32 + 1).unwrap();
        assert_eq!([e.z.to_string().as_str(), e.symbol, e.name], row[..3]);
        let numbers: Vec<f64> = row[3..].iter().map(|v| v.parse().unwrap()).collect();
        assert_eq!([e.mass, e.mai_mass, e.density, e.gas_density, e.ed, e.el, e.es], numbers[..], "{}", e.name);
        assert_eq!(e.phase, Phase::Solid);
    }
    assert_eq!(text.lines().count(), 92);
    assert!(element_defaults(0).is_err() && element_defaults(93).is_err());
}

#[test]
fn every_stock_compound() {
    let text = golden("compounds.tsv");
    let mut mass_percent = 0;
    let mut unsupported = 0;
    for (record, row) in list_compounds().iter().zip(rows(&text)) {
        let name = &record.name;
        assert_eq!(record.source_data_line.to_string(), row[0]);
        assert_eq!(record.is_mass_percent, row[1] == "M", "{name}");
        mass_percent += usize::from(record.is_mass_percent);
        let compound = CompoundRef { name: name.clone(), source_line: Some(record.source_data_line) };

        for (z, cells) in (1..).zip(row[2..8].chunks(2)) {
            let tin = tin_compound_correction(compound.clone(), z).unwrap();
            let branch = match tin.branch {
                Branch::NoBonds => 'u',
                Branch::Water => 'w',
                Branch::CoreAndBond => 'g',
            };
            assert_eq!(format!("{branch}{:016x}", tin.scalar.to_bits()), cells[0], "{name} z={z}");
            match sr_compound_correction(compound.clone(), z) {
                Ok(sr) => assert_eq!((sr, "="), (tin, cells[1]), "{name} z={z}"),
                Err(e) => {
                    assert!(matches!(e, BuildError::Unsupported(_)) && cells[1] == "-", "{name} z={z}: {e}");
                    unsupported += 1;
                }
            }
        }
        // Every heavier ion shares the Li reference.
        let li = tin_compound_correction(compound.clone(), 3).unwrap();
        for z in 4..=92 {
            assert_eq!(tin_compound_correction(compound.clone(), z).unwrap(), li, "{name} z={z}");
        }

        let mut trim = TrimChoice::new(Ion::new(1), "H", vec![LayerChoice::compound(compound.clone(), 10_000.0)]);
        trim.bragg_ion = Some(1.0);
        assert_eq!(digest(&build_trim_in(&trim).unwrap()), row[8], "TRIM.IN of {name}");
        let sr = SrChoice {
            ion: Ion::new(1),
            target: SrTarget::Compound(compound),
            density: record.density_g_cm3,
            phase: Phase::Solid,
            correction_choice: CorrectionChoice::Keep,
            units: 5,
            energies: SrEnergies::Range { emin: 10.0, emax: 10_000.0 },
            output_name: "H".into(),
        };
        assert_eq!(digest(&build_sr_in(&sr).unwrap()), row[9], "SR.IN of {name}");
    }
    assert_eq!((list_compounds().len(), text.lines().count(), mass_percent), (357, 357, 70));
    // 6 compounds for He and the same 6 for Li.
    assert_eq!(unsupported, 12);
}

#[test]
fn random_choices() {
    let text = golden("choices.tsv");
    let (mut files, mut errors) = (0, 0);
    for row in rows(&text) {
        let [kind, json, expected] = row[..] else { panic!("{row:?}") };
        let built = build(kind, json);
        let found = match &built {
            Ok(bytes) => digest(bytes),
            Err(BuildError::Invalid(_)) => "invalid".into(),
            Err(BuildError::Unsupported(_)) => "unsupported".into(),
            Err(e) => panic!("{e}: {json}"),
        };
        let shown = built.as_ref().map(|b| String::from_utf8_lossy(b).into_owned());
        assert_eq!(found, expected, "{json}\n{shown:?}");
        let Ok(bytes) = built else {
            errors += 1;
            continue;
        };
        files += 1;

        // SRIM's readers have to find the chosen numbers in the file.
        let choice = Json::parse(json).unwrap();
        let ion_z: i32 = number(choice.get("ion").unwrap().get("z").unwrap()) as i32;
        if kind == "sr" {
            let file = SrInput::parse(&bytes).unwrap();
            assert_eq!(file.ion_z.as_f64(), f64::from(ion_z), "{json}");
            assert!(close(file.density, number(choice.get("density").unwrap())), "{json}");
            if let Some(Json::Array(list)) = choice.get("energies") {
                assert_eq!(file.energies.len(), list.len(), "{json}");
                assert!(file.energies.iter().zip(list).all(|(read, e)| close(*read, number(e))), "{json}");
            }
        } else {
            let typed = TrimChoice::from_json(&choice).unwrap();
            let file = TrimInput::parse(&bytes).unwrap();
            assert_eq!((file.ion_z, file.layers.len()), (ion_z, typed.layers.len()), "{json}");
            assert!(close(file.energy, typed.energy_kev), "{json}");
            assert!(close(file.angle, typed.angle), "{json}");
            assert_eq!(file.number_ions.as_f64(), f64::from(typed.nions), "{json}");
            assert_eq!(file.autosave, typed.autosave as i32, "{json}");
            assert_eq!([file.seed1, file.seed2], typed.seeds, "{json}");
            for (read, layer) in file.layers.iter().zip(&typed.layers) {
                assert!(close(read.width, layer.width), "{json}");
                let total: f64 = read.stoich.iter().map(|s| s.as_f64()).sum();
                assert!((total - 1.0).abs() < 5e-6, "{total}: {json}");
            }
        }
    }
    assert_eq!(files + errors, text.lines().count());
    assert!(files > 200 && errors > 100, "{files} files, {errors} errors");
}

/// Equal in the 7 digits SRIM writes for a Single.
fn close(read: VbNum, chosen: f64) -> bool {
    (read.as_f64() - chosen).abs() <= 6e-7 * chosen
}

fn number(json: &Json) -> f64 {
    match json {
        Json::Number(text) => text.parse().unwrap(),
        other => panic!("{other:?}"),
    }
}

/// Choice, `SR.IN`, table: the table is the one the original calculated.
#[test]
fn tables_of_the_original_programs() {
    let text = golden("tables.tsv");
    for row in rows(&text) {
        let [name, json, date, gui, expected] = row[..] else { panic!("{row:?}") };
        let date: Vec<u16> = date.split('-').map(|v| v.parse().unwrap()).collect();
        let date = CalcDate::new(date[0], date[1] as u8, date[2] as u8);
        let input = SrInput::parse(&build_sr_in_from_json(json).unwrap()).unwrap();
        let table = report(&input, date, Some(gui).filter(|g| *g != "-")).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(digest(&table), expected, "{name}");
    }
    assert_eq!(text.lines().count(), 7);
}

/// Blank lines after a dictionary row shift the bonds SRIM reads. The numbers
/// are those of the original for H in Glycerol with 0, 1 and 2 blank lines.
#[test]
fn blank_lines_in_the_compound_file() {
    let line = 2085;
    let glycerol = CompoundRef { name: "Glycerol (ICRU-469)".into(), source_line: Some(line) };
    let stock: Vec<&[u8]> = embedded::COMPOUND.split_inclusive(|b| *b == b'\n').collect();
    let blank = stock[line];
    assert_eq!(blank, b"\r\n");
    let with_blanks = |n: usize| [stock[..line].concat(), blank.repeat(n), stock[line + 1..].concat()].concat();
    let scalar = |bytes: &[u8]| {
        let catalog = Catalog::parse(embedded::ATOMDATA, bytes).unwrap();
        catalog.sr_correction(&glycerol, 1).map(|c| format!("{:016x}", c.scalar.to_bits()))
    };
    for (n, file, expected) in [
        (0, "a6326566f8e8bb72", "3fedc9161e39509f"),
        (1, "bd86d8fa91c54780", "3ff1b6fc83cc3db1"),
        (2, "8dea3cb9a2e6c633", "3ff4abb535d9eb60"),
    ] {
        let bytes = with_blanks(n);
        assert_eq!(digest(&bytes), file, "not the file the original was given");
        assert_eq!(scalar(&bytes).unwrap(), expected, "{n} blank lines");
    }
    assert!(matches!(scalar(&with_blanks(3)), Err(BuildError::Unsupported(_))));
}

#[test]
fn trim_cfg() {
    let stock = embedded::TRIM_CFG;
    assert_eq!(build_trim_cfg(200_000).unwrap(), stock);
    // Files the original read (limit 17) or wrote when its window closed.
    assert_eq!(digest(&build_trim_cfg(17).unwrap()), "bc30cfcd4b10f8bd");
    assert_eq!(build_trim_cfg_from_json(r#"{"recoil_limit": 17}"#), build_trim_cfg(17));
    let white = render_gui_exit_cfg(stock, true).unwrap();
    assert_eq!(digest(&white), "5084ed6092b9a918");
    assert_eq!(render_gui_exit_cfg(&white, true).unwrap(), white);
    assert_eq!(render_gui_exit_cfg(stock, false).unwrap(), stock);

    assert!(matches!(build_trim_cfg(1), Err(BuildError::Unsupported(_))));
    for json in ["{}", r#"{"recoil_limit": 17.0}"#, r#"{"recoil_limit": "17"}"#] {
        assert!(matches!(build_trim_cfg_from_json(json), Err(BuildError::Invalid(_))), "{json}");
    }
    assert!(render_gui_exit_cfg(b"short", false).is_err());
}
