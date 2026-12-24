//! Choices the builders refuse, each with its exact error, next to the nearest
//! choice they accept.

use srim_builder::*;
use srim_io::trimin::TrimInput;

fn invalid(message: &str) -> BuildError {
    BuildError::Invalid(message.into())
}

fn unsupported(message: &str) -> BuildError {
    BuildError::Unsupported(message.into())
}

// ------------------------------------------------------ columns of TRIM.IN

type Edit = fn(&mut TrimChoice);

/// `TRIM.IN` for H into Si, changed by `edit`.
fn trim(edit: impl FnOnce(&mut TrimChoice)) -> Result<String> {
    let silicon = LayerChoice::elements(vec![ElementChoice::new(14, 1)], 1000.0);
    let mut choice = TrimChoice::new(Ion::new(1), "H in Si", vec![silicon]);
    edit(&mut choice);
    build_trim_in(&choice).map(|file| String::from_utf8(file).unwrap())
}

/// One target element of a given mass.
fn target(z: i32, mass: Mass) -> Vec<LayerChoice> {
    vec![LayerChoice::elements(vec![ElementChoice { mass, ..ElementChoice::new(z, 1) }], 1000.0)]
}

/// Si with some B.
fn doped(boron: f64) -> Vec<LayerChoice> {
    vec![LayerChoice::elements(vec![ElementChoice::new(14, 1), ElementChoice::new(5, boron)], 1000.0)]
}

/// SiO2 with a displacement energy for O.
fn silica(ed: f64) -> Vec<LayerChoice> {
    let oxygen = ElementChoice { ed: Some(ed), ..ElementChoice::new(8, 2) };
    vec![LayerChoice::elements(vec![ElementChoice::new(14, 1), oxygen], 1000.0)]
}

/// TIN.exe writes no separator between two fields: the exact mass of U-235
/// gives `92235.0439`, one number where TRIM expects two.
#[test]
fn numbers_that_would_touch() {
    let cases: [(Edit, &str, Edit, usize, &str); 6] = [
        (
            |c| c.ion = Ion { z: 92, mass: Mass::Value(235.0439) },
            "ion.mass: 235.0439",
            |c| c.ion = Ion { z: 92, mass: Mass::Value(235.044) },
            3,
            "    92 235.044         10       0   99999        1    10000",
        ),
        (
            |c| c.angle = 12.34567,
            "angle: 12.34567",
            |c| c.angle = 12.3456,
            3,
            "     1   1.008         10 12.3456   99999        1    10000",
        ),
        (
            |c| c.nions = 10_000_000,
            "nions: 10000000",
            |c| c.nions = 9_999_999,
            3,
            "     1   1.008         10       0 9999999        1    10000",
        ),
        (
            |c| c.seeds = [2147483647, 12345678],
            "seeds[1]: 12345678",
            |c| c.seeds = [2147483647, 1234567],
            5,
            "                      1                          2147483647 1234567",
        ),
        (
            |c| c.layers = target(92, Mass::Value(235.0439)),
            "element mass: 235.0439",
            |c| c.layers = target(92, Mass::Value(235.044)),
            13,
            "Atom 1 = U =        92 235.044",
        ),
        (
            |c| c.layers = silica(28.12345),
            "displacement energy: 28.12345",
            |c| c.layers = silica(28.1234),
            23,
            "      15 28.1234",
        ),
    ];
    for (touching, number, fitting, line, expected) in cases {
        let error = invalid(&format!("{number} would run into the number before it in TRIM.IN"));
        assert_eq!(trim(touching), Err(error));
        assert_eq!(trim(fitting).unwrap().lines().nth(line - 1), Some(expected));
    }
}

/// `Right$` would cut off the first digits of these.
#[test]
fn numbers_longer_than_their_field() {
    let cases: [(Edit, &str); 8] = [
        (|c| c.ion.mass = Mass::Value(1.234567e-5), "ion.mass: 1.234567E-05"),
        (|c| c.angle = 1.234567e-5, "angle: 1.234567E-05"),
        (|c| c.nions = 100_000_000, "nions: 100000000"),
        (|c| c.bragg_ion = Some(1.234567e-5), "bragg_ion: 1.234567E-05"),
        (|c| c.autosave = 100_000_000, "autosave: 100000000"),
        (|c| c.seeds[1] = 123_456_789, "seeds[1]: 123456789"),
        (|c| c.files.exyz = 1.234567e-5, "EXYZ step: 1.234567E-05"),
        // Rounding to 6 decimals leaves this of a trace instead of 0.
        (|c| c.layers = doped(1e-9), "atom fraction: 2.06795153138257E-25"),
    ];
    for (edit, number) in cases {
        assert_eq!(trim(edit), Err(invalid(&format!("{number} does not fit its 8-character field"))));
    }
    // A blank precedes these two fields, so all 8 columns can be used.
    let full = trim(|c| (c.bragg_ion, c.autosave) = (Some(1.234567), 99_999_999)).unwrap();
    assert_eq!(full.lines().nth(2), Some("     1   1.008         10       0   99999 1.234567 99999999"));
    let trace = trim(|c| c.layers = doped(1e-8)).unwrap();
    assert_eq!(trace.lines().nth(16), Some(" 1      \"Layer 1\"           1000  2.32120002       1       0"));
}

/// `10` takes 11 columns and longer energies up to 12; depths have 16.
#[test]
fn columns_that_grow() {
    for (energy, column) in [(10.0, "         10"), (200.0, "         200"), (1234.567, "    1234.567"), (9999999.0, "     9999999")] {
        let expected = format!("     1   1.008{column}       0   99999        1    10000");
        assert_eq!(trim(|c| c.energy_kev = energy).unwrap().lines().nth(2), Some(expected.as_str()));
    }
    let error = invalid("energy_kev: 1.234567E-05 would run into the number before it in TRIM.IN");
    assert_eq!(trim(|c| c.energy_kev = 1.234567e-5), Err(error));

    let file = trim(|c| c.plot = Some((5, 250.0, 1_500_000.0))).unwrap();
    assert_eq!(file.lines().nth(10), Some("       5                         250         1500000"));
}

/// SRIM keeps 7 digits of these; a longer whole number would change silently.
#[test]
fn whole_numbers_beyond_seven_digits() {
    let cases: [(Edit, &str); 3] = [
        (|c| c.energy_kev = 16777217.0, "energy_kev: whole number 16777217"),
        (|c| c.plot = Some((0, 0.0, 12345678.0)), "plot Xmax: whole number 12345678"),
        (|c| c.files.exyz = 12345678.0, "EXYZ step: whole number 12345678"),
    ];
    for (edit, number) in cases {
        assert_eq!(trim(edit), Err(invalid(&format!("{number} needs more than the 7 digits SRIM writes"))));
    }
    // A Single cannot hold this one either, but its 6 digits are written.
    let file = trim(|c| c.energy_kev = 87_944_700.0).unwrap();
    assert_eq!(file.lines().nth(2), Some("     1   1.008 8.79447E+07       0   99999        1    10000"));
}

#[test]
fn every_stock_mass_fits() {
    for z in 1..=92 {
        let atom = element_defaults(z).unwrap();
        for (mass, value) in [(Mass::Mai, atom.mai_mass), (Mass::Natural, atom.mass)] {
            let file = trim(|c| (c.ion, c.layers) = (Ion { z, mass }, target(z, mass))).unwrap();
            let read = TrimInput::parse(file.as_bytes()).unwrap();
            let element = &read.elements[0];
            assert_eq!([read.ion_z, element.z], [z, z]);
            assert_eq!([read.ion_mass, element.mass].map(|m| m.as_f64() as f32), [value as f32; 2], "{}", atom.name);
        }
    }
}

// -------------------------------------------------------------------- JSON

#[test]
fn malformed_json() {
    for (text, line, column, message) in [
        ("", 1, 1, "expected a value"),
        ("  \n ", 2, 2, "expected a value"),
        ("{", 1, 2, "expected a member name in double quotes"),
        ("{'ion': 1}", 1, 2, "expected a member name in double quotes"),
        (r#"{"a": 1,}"#, 1, 9, "expected a member name in double quotes"),
        (r#"{"a" 1}"#, 1, 6, "expected ':'"),
        (r#"{"a": 1 "b": 2}"#, 1, 9, "expected ',' or '}'"),
        ("[1 2]", 1, 4, "expected ',' or ']'"),
        ("[1,]", 1, 4, "expected a value"),
        ("{\"a\": 1} x", 1, 10, "unexpected text after the value"),
        ("{\n  \"ion\": {\"z\": 1},\r\n  \"title\": H\n}", 3, 12, "expected a value"),
        // Columns count characters, not bytes.
        (r#"{"µ": True}"#, 1, 7, "expected a value"),
        ("NaN", 1, 1, "expected a value"),
        ("-Infinity", 1, 2, "expected a digit"),
        ("01", 1, 2, "unexpected text after the value"),
        (".5", 1, 1, "expected a value"),
        ("[1.]", 1, 4, "expected a digit"),
        ("1e+", 1, 4, "expected a digit"),
        ("\"abc", 1, 5, "unterminated string"),
        ("\"a\tb\"", 1, 3, "control character in a string"),
        (r#""\x""#, 1, 3, "unknown escape"),
        (r#""\u12g4""#, 1, 4, "expected four hexadecimal digits"),
        (r#""\ud800""#, 1, 8, "unpaired surrogate escape"),
        (&"[".repeat(100_000), 1, 34, "nested too deeply"),
    ] {
        let error = BuildError::Json { line, column, message: message.into() };
        assert_eq!(build_trim_in_from_json(text), Err(error.clone()));
        assert_eq!(build_sr_in_from_json(text), Err(error.clone()));
        assert_eq!(build_trim_cfg_from_json(text), Err(error));
    }
}

#[test]
fn error_texts() {
    let shown = |json: &str| build_trim_in_from_json(json).unwrap_err().to_string();
    assert_eq!(shown("{\n  \"ion\": }"), "JSON line 2, column 10: expected a value");
    assert_eq!(shown("{}"), "missing required field: layers");
    let error = build_sr_in_from_json(&object(SR, r#""correction_choice": "keep""#)).unwrap_err();
    assert_eq!(error.to_string(), "unsupported: correction_choice keep needs a dictionary compound with bond data");
}

#[test]
fn json_values() {
    let json = Json::parse("\u{feff}{\"a\": [1, -0.5e+3, true, null], \"b\": \"\\u00b5\\n\\ud83d\\ude00\", \"a\": 2.0}\r\n").unwrap();
    assert_eq!(json.get("b"), Some(&Json::String("µ\n😀".into())));
    // The last of two equal names counts, and numbers keep their spelling.
    assert_eq!(json.get("a"), Some(&Json::Number("2.0".into())));
    let Json::Object(members) = &json else { panic!() };
    let list = vec![Json::Number("1".into()), Json::Number("-0.5e+3".into()), Json::Bool(true), Json::Null];
    assert_eq!(members[0], ("a".into(), Json::Array(list)));
}

// ----------------------------------------------------------- wrong choices

type Members = [(&'static str, &'static str)];
type Build = fn(&str) -> Result<Vec<u8>>;

const TRIM: &Members =
    &[("layers", r#"[{"elements": [{"z": 14}], "width": 1000}]"#), ("ion", r#"{"z": 1}"#), ("title", r#""H in Si""#)];

const SR: &Members = &[
    ("ion", r#"{"z": 1}"#),
    ("compound", r#"[{"z": 1, "stoich": 2}, {"z": 8, "stoich": 1}]"#),
    ("emin", "10"),
    ("emax", "10000"),
    ("density", "1"),
    ("phase", "0"),
    ("correction_choice", r#""unity""#),
    ("units", "5"),
    ("output_name", r#""H in water""#),
];

/// A choice with one more member, which replaces an earlier one of its name.
fn object(members: &Members, more: &str) -> String {
    let own: String = members.iter().map(|(name, value)| format!("\"{name}\": {value}, ")).collect();
    format!("{{{own}{more}}}")
}

#[test]
fn missing_members() {
    let builders: [(&Members, Build); 2] = [(TRIM, build_trim_in_from_json), (SR, build_sr_in_from_json)];
    for (members, build) in builders {
        assert!(build(&object(members, r#""ion": {"z": 1}"#)).is_ok());
        for i in 0..members.len() {
            // The members before the missing one are all it takes to notice.
            let error = invalid(&format!("missing required field: {}", members[i].0));
            let rest = [&members[..i], &members[i + 1..]].concat();
            let (last, rest) = rest.split_last().unwrap();
            assert_eq!(build(&object(rest, &format!("\"{}\": {}", last.0, last.1))), Err(error));
        }
    }
    assert_eq!(build_trim_cfg_from_json("{}"), Err(invalid("missing required field: recoil_limit")));
}

#[test]
fn wrong_trim_choices() {
    assert_eq!(build_trim_in_from_json("[]"), Err(invalid("TRIM input must be an object")));
    for (member, message) in [
        (r#""ion": 1"#, "ion must be an object"),
        (r#""ion": {}"#, "missing required field: z"),
        (r#""ion": {"z": true}"#, "ion.z must be an integer in range"),
        (r#""ion": {"z": 93}"#, "atomic number 93 must be in 1..92"),
        (r#""ion": {"z": 1, "mass": "heavy"}"#, "mass must be a JSON number"),
        (r#""ion": {"z": 1, "mass": 1e400}"#, "mass must be finite"),
        (r#""ion": {"z": 1, "mass": 0}"#, "ion.mass must be positive and finite"),
        (r#""ion": {"z": 1, "mass": 1e300}"#, "ion.mass is outside finite R4 range"),
        (r#""ion": {"z": 1, "mass": 1e-80}"#, "ion.mass is outside finite R4 range"),
        (r#""ion": {"z": 92, "mass": 235.0439}"#, "ion.mass: 235.0439 would run into the number before it in TRIM.IN"),
        (r#""title": 5"#, "title must be a string"),
        (r#""title": "a \"b\"""#, "title cannot contain quotes or line breaks"),
        (r#""layers": {}"#, "layers must be an array"),
        (r#""layers": []"#, "a target needs layers and 1..8 atom slots"),
        (r#""layers": [7]"#, "layer must be an object"),
        (r#""energy_kev": "10""#, "energy_kev must be a JSON number"),
        (r#""energy_kev": 0"#, "energy_kev must be positive and finite"),
        (r#""angle": 90"#, "angle must be at least 0 and below 90 degrees"),
        (r#""nions": 1.5"#, "nions must be an integer in range"),
        (r#""nions": -1"#, "nions must be an integer in range"),
        (r#""nions": 0"#, "nions must be positive"),
        (r#""autosave": 0.5"#, "autosave must be an integer in range"),
        (r#""bragg_ion": null"#, "bragg_ion must be a JSON number"),
        (r#""mode": true"#, "mode must be an integer in range"),
        (r#""mode": 9"#, "mode must be in 1..8"),
        (r#""seeds": [3.5, 0]"#, "seeds must be an integer in range"),
        (r#""seeds": [1]"#, "seeds must be two integers"),
        (r#""flags": [0]"#, "flags must be six file flags"),
        (r#""flags": [0, 0, true, 0, 0, 0]"#, "the first four flags must be 0 or 1"),
        (r#""flags": [0, 0, 0, 0, 3, 0]"#, "collision flag must be 0, 1 or 2"),
        (r#""flags": [0, 0, 0, 0, 1, -1]"#, "EXYZ step must not be negative"),
        (r#""plot": [0, 1000]"#, "plot must be the plot type, Xmin and Xmax"),
        (r#""plot": [6, 0, 1000]"#, "plot type must be in 0..5"),
        (r#""stopping_version": 0.5"#, "stopping_version must be an integer in range"),
    ] {
        assert_eq!(build_trim_in_from_json(&object(TRIM, member)), Err(invalid(message)), "{member}");
    }
}

#[test]
fn wrong_layers() {
    let build = |layer: &str| build_trim_in_from_json(&object(TRIM, &format!("\"layers\": [{layer}]")));
    for (layer, message) in [
        (r#"{"elements": [{"z": 14}]}"#, "missing required field: width"),
        (r#"{"width": 9}"#, "missing required field: elements"),
        (r#"{"width": 0, "elements": [{"z": 14}]}"#, "width must be positive and finite"),
        (r#"{"width": 9, "elements": []}"#, "custom layer needs at least one element"),
        (r#"{"width": 9, "elements": [14]}"#, "element must be an object"),
        (r#"{"width": 9, "elements": [{"z": true}]}"#, "element z must be an integer in range"),
        (r#"{"width": 9, "elements": [{"z": 0}]}"#, "atomic number 0 must be in 1..92"),
        (r#"{"width": 9, "elements": [{"z": 14, "count": 0}]}"#, "count must be positive and finite"),
        (r#"{"width": 9, "elements": [{"z": 14, "mass": 1e-80}]}"#, "target mass is outside finite R4 range"),
        (r#"{"width": 9, "elements": [{"z": 14, "ed": "15"}]}"#, "ed must be a JSON number"),
        (r#"{"width": 9, "elements": [{"z": 14}], "basis": "weight"}"#, "basis must be atom or mass"),
        (r#"{"width": 9, "elements": [{"z": 14}], "counts": [1]}"#, "counts override requires a stock compound selection"),
        (r#"{"width": 9, "elements": [{"z": 14}], "name": "a\nb"}"#, "layer name cannot contain quotes or line breaks"),
        (r#"{"width": 9, "elements": [{"z": 14}], "phase": true}"#, r#"phase must be 0, 1, "solid" or "gas""#),
        (r#"{"width": 9, "elements": [{"z": 14}], "density": 0}"#, "density must be positive and finite"),
        (r#"{"width": 9, "elements": [{"z": 14}], "density": 4e-9}"#, "density rounds to 0 in the 8 decimals of TRIM.IN"),
        (r#"{"width": 9, "elements": [{"z": 14}], "correction": 0}"#, "correction must be positive and finite"),
        (r#"{"width": 9, "elements": [{"z": 14}], "correction_choice": "yes"}"#, "correction_choice must be keep or unity"),
        (r#"{"width": 9, "compound": 5}"#, "compound must be a string"),
        (r#"{"width": 9, "compound": "Unobtainium"}"#, "unknown exact compound name: Unobtainium"),
        (
            r#"{"width": 9, "compound": "Water_Liquid (ICRU-276)"}"#,
            "ambiguous compound name, specify compound_source_line: Water_Liquid (ICRU-276)",
        ),
        (
            r#"{"width": 9, "compound": "Water_Liquid (ICRU-276)", "compound_source_line": 1}"#,
            "compound_source_line does not identify a record named Water_Liquid (ICRU-276)",
        ),
        (
            r#"{"width": 9, "compound": "Water Liquid (ICRU-276)", "compound_source_line": 0}"#,
            "compound_source_line must be a positive integer",
        ),
        (
            r#"{"width": 9, "compound": "Water Liquid (ICRU-276)", "counts": [2]}"#,
            "counts must have one entry per stock compound component",
        ),
        (
            r#"{"width": 9, "compound": "Water Liquid (ICRU-276)", "counts": [0.5, 1]}"#,
            "positive stock counts must be at least 1",
        ),
        (
            r#"{"width": 9, "compound": "Water Liquid (ICRU-276)", "counts": [16777218, 1]}"#,
            "counts must be in the supported range -32768..16777217",
        ),
    ] {
        assert_eq!(build(layer), Err(invalid(message)), "{layer}");
    }
    let too_many = "counts above a signed I4 total are not reproduced";
    for (layer, message) in [
        (r#"{"width": 9, "elements": [{"z": 1, "count": 2147483648}]}"#, too_many),
        (r#"{"width": 9, "elements": [{"z": 1, "count": 2147483647}, {"z": 8, "count": 1}]}"#, too_many),
        (
            r#"{"width": 9, "compound": "Water Liquid (ICRU-276)", "counts": [16777217, 2]}"#,
            "stock count total exceeds the largest captured input",
        ),
        (
            r#"{"width": 9, "compound": "Water Liquid (ICRU-276)", "counts": [-1.5, 3]}"#,
            "nonpositive stock counts require integral counts",
        ),
    ] {
        assert_eq!(build(layer), Err(unsupported(message)), "{layer}");
    }
}

#[test]
fn wrong_sr_choices() {
    let build = |member: &str| build_sr_in_from_json(&object(SR, member));
    assert_eq!(build_sr_in_from_json("[]"), Err(invalid("SR input must be an object")));
    for (member, message) in [
        (r#""target_isotope_mass": 13"#, "unsupported SR input field: target_isotope_mass"),
        (r#""ion": {"z": 1, "isotope": 2}"#, "unsupported ion field: isotope"),
        (r#""ion": {"z": true}"#, "ion.z must be an integer in range"),
        (r#""compound": [{"z": 6, "stoich": 1, "mass": 13}]"#, "unsupported compound element field: mass"),
        (r#""compound": []"#, "SR takes one to eight target elements"),
        (r#""compound": [{"z": 1, "stoich": 0}]"#, "compound[0].stoich must be positive and finite"),
        (
            r#""compound": [{"z": 1, "stoich": 1}, {"z": 1, "stoich": 2}]"#,
            "manual element selections cannot repeat an atomic number",
        ),
        (
            r#""compound": [{"z": 1, "stoich": 1234567.123456}]"#,
            "stoich 1234567.123456 of Hydrogen would run into the next SR.IN column",
        ),
        (r#""compound": "Unobtainium""#, "unknown exact compound name: Unobtainium"),
        (r#""compound_source_line": 916"#, "compound_source_line requires a named stock compound"),
        (r#""density": 0"#, "density must be positive and finite"),
        (r#""phase": "liquid""#, r#"phase must be 0, 1, "solid" or "gas""#),
        (r#""units": 9"#, "units must be in 1..8"),
        (r#""output_name": """#, "output_name must have 1 to 120 characters"),
        (r#""output_name": "../bad""#, "output_name cannot contain controls, quotes or path separators"),
        (r#""output_name": "물""#, "output_name must be representable in Windows-1252"),
        (r#""emin": 0"#, "emin must be positive and finite"),
        // List mode: SR.IN has 0 for both limits, and a 0 ends the list.
        (r#""energies": [2, 10, 100]"#, "emin must be 0 or absent when energies is given"),
        (r#""emin": 0, "energies": [2, 10, 100]"#, "emax must be 0 or absent when energies is given"),
        (r#""emin": 0, "emax": 0, "energies": []"#, "energies must have at least one value"),
        (r#""emin": 0, "emax": 0, "energies": [10, 0]"#, "energies must be positive and finite"),
        (r#""emin": 0, "emax": 0, "energies": 10"#, "energies must be an array"),
        (r#""emin": 0, "emax": 0, "energies": ["10"]"#, "energies must be a JSON number"),
    ] {
        assert_eq!(build(member), Err(invalid(message)), "{member}");
    }
    for (member, message) in [
        (r#""correction_choice": "keep""#, "correction_choice keep needs a dictionary compound with bond data"),
        (r#""compound": [{"z": 1, "stoich": 2147483648}]"#, "integer stoichiometry exceeds the verified I4-to-R8 boundary"),
        (
            r#""ion": {"z": 2}, "compound": "P-10 Gas", "correction_choice": "keep""#,
            "non-H unsupported core fallback is not reconstructed",
        ),
    ] {
        assert_eq!(build(member), Err(unsupported(message)), "{member}");
    }

    // The nearest neighbours of three of these: 13 characters, I4 and a list.
    for (member, line, expected) in [
        (r#""compound": [{"z": 1, "stoich": 123456.123456}]"#, 11, r#"1   "Hydrogen"               123456.123456 1.008"#),
        (r#""compound": [{"z": 1, "stoich": 2147483647}]"#, 11, r#"1   "Hydrogen"               2.147484E+09  1.008"#),
        (r#""emin": 0, "emax": 0, "energies": [2, 10.5]"#, 18, "10.5"),
    ] {
        let file = String::from_utf8(build(member).unwrap()).unwrap();
        assert_eq!(file.lines().nth(line - 1), Some(expected), "{member}");
    }
}
