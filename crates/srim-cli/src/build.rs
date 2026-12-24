//! `srim build`: input files from choices in JSON, and the tables SRIM fills them from.

use crate::{create, Arguments, Failure};
use srim_builder::{element_defaults, list_compounds, CompoundRecord};
use std::ffi::OsString;
use std::io::{ErrorKind, Write};
use std::path::Path;

pub const HELP: &str = r#"Usage: srim build trim <choices.json> [TRIM.IN]
       srim build sr <choices.json> [SR.IN]
       srim build cfg <choices.json> [TRIM.cfg]
       srim build compounds [--search <text>]
       srim build defaults <Z>

trim, sr and cfg make the file that the windows of SRIM-2013 write for the same choices.
Without a path, or with -, it goes to the standard output; an existing file is not replaced.
compounds lists the compound dictionary, and defaults what SRIM fills in for element Z.

Choices for trim, here He into water on silicon (keV, A, g/cm3, eV):
  {
    "ion": {"z": 2}, "energy_kev": 100, "nions": 1000, "mode": 1, "title": "He in water",
    "layers": [
      {"compound": "Water Liquid (ICRU-276)", "width": 5000},
      {"elements": [{"z": 14, "count": 1}], "width": 10000, "name": "Silicon"}
    ]
  }
  Only ion, title and layers are required. Further members:
    file     angle, autosave, bragg_ion, seeds [n, 0], plot [type, xmin, xmax], stopping_version,
             flags [ranges, backscattered, transmitted, sputtered, collisions, EXYZ step]
    ion      mass: a number, "mai" (most abundant isotope) or "natural"
    layer    name, density, phase, correction_choice "keep" or "unity", correction;
             compound_source_line, counts for a compound; basis "atom" or "mass" for elements
    element  mass, ed, el, es (displacement, lattice and surface energy)

Choices for sr, here H in silicon:
  {
    "ion": {"z": 1}, "compound": [{"z": 14, "stoich": 1}], "density": 2.3212, "phase": 0,
    "correction_choice": "unity", "units": 5, "emin": 10, "emax": 1000, "output_name": "H in Si"
  }
  compound can also be a name from the dictionary; "energies": [10, 100] replaces emin and
  emax by single energies.

Choices for cfg: {"recoil_limit": 200000}

Options of compounds:
  --search <text>  only compounds with this text in their name or description

A name that the dictionary holds twice needs the number in the first column of the list as
"compound_source_line". A compound whose name begins with % has mass fractions.
"#;

/// Print, also into a pipe that its reader closes early.
fn print(bytes: &[u8]) -> Result<bool, Failure> {
    match std::io::stdout().write_all(bytes) {
        Err(e) if e.kind() != ErrorKind::BrokenPipe => Err(e.into()),
        _ => Ok(true),
    }
}

fn compounds(search: Option<&str>) -> Result<bool, Failure> {
    let wanted = search.unwrap_or_default().to_lowercase();
    let found = |c: &&CompoundRecord| [&c.name, &c.display_description].iter().any(|s| s.to_lowercase().contains(&wanted));
    let mut text = format!("{:>5} {:>10}  {:<53}  atoms\n", "line", "g/cm3", "name");
    let head = text.len();
    for c in list_compounds().iter().filter(found) {
        let atoms = c.components.iter().map(|a| Ok(format!("{} {}", element_defaults(a.atomic_number)?.symbol, a.percentage)));
        let atoms = atoms.collect::<srim_builder::Result<Vec<_>>>()?.join(", ");
        text += &format!("{:>5} {:>10}  {:<53}  {atoms}\n", c.source_data_line, c.density_g_cm3, c.name);
    }
    if text.len() == head {
        return Err(format!("no compound contains {:?}", search.unwrap_or_default()).into());
    }
    print(text.as_bytes())
}

fn defaults(z: &str) -> Result<bool, Failure> {
    let e = element_defaults(z.parse().map_err(|_| format!("{z} is not an atomic number"))?)?;
    // The table repeats the solid density for an element that is no gas.
    let gas = Some(e.gas_density).filter(|d| *d > 0.0 && *d != e.density);
    let gas = gas.map_or(String::new(), |d| format!(", as a gas {d}"));
    let text = format!(
        "\
{} {}, Z = {}
  mass     {} u in a target (natural), {} u as an ion (most abundant isotope)
  ed       {} eV, displacement energy
  el       {} eV, lattice binding energy
  es       {} eV, surface binding energy
  density  {} g/cm3{gas}
",
        e.symbol, e.name, e.z, e.mass, e.mai_mass, e.ed, e.el, e.es, e.density
    );
    print(text.as_bytes())
}

pub fn build(mut args: Vec<OsString>) -> Result<bool, Failure> {
    let what = if args.is_empty() { String::new() } else { args.remove(0).to_string_lossy().into_owned() };
    let make: fn(&str) -> srim_builder::Result<Vec<u8>> = match what.as_str() {
        "trim" => srim_builder::build_trim_in_from_json,
        "sr" => srim_builder::build_sr_in_from_json,
        "cfg" => srim_builder::build_trim_cfg_from_json,
        "compounds" => return compounds(Arguments::parse(args, 0, &[], &["--search"])?.get("--search")),
        "defaults" => {
            let [z] = &args[..] else { return Err("srim build defaults needs one atomic number".into()) };
            return defaults(&z.to_string_lossy());
        }
        _ => return Err("srim build needs trim, sr, cfg, compounds or defaults; see srim build --help".into()),
    };
    if args.is_empty() {
        return Err(format!("srim build {what} needs a file with choices; see srim build --help").into());
    }
    if args.len() == 1 {
        args.push("-".into());
    }
    let a = Arguments::parse(args, 2, &[], &[])?;
    let (choices, out) = (&a.positional[0], &a.positional[1]);
    let named = |e: &dyn std::fmt::Display| format!("{}: {e}", choices.display());
    let file = make(&std::fs::read_to_string(choices).map_err(|e| named(&e))?).map_err(|e| named(&e))?;
    if out == Path::new("-") {
        return print(&file);
    }
    create(out, &file)?;
    println!("{}", out.display());
    Ok(true)
}
