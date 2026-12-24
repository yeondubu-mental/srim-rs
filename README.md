# srim-rs

The two calculation engines of SRIM-2013 in pure Rust:

- **TRIM**: Monte Carlo transport of ions and recoils
- **SR**: stopping power and range tables

The same `TRIM.IN` or `SR.IN` gives the same output files as SRIM-2013, byte for byte, on the
inputs listed under [Verification](#verification). A second mode, `--fast`, gives up the exact
bytes for speed and agrees statistically.

## Documentation & Interactive Dissection (EN / 한국어)

- **Technical Manual (7 chapters)**: [English (`docs/en/`)](docs/en/01-overview.md) · [한국어 (`docs/ko/`)](docs/ko/01-overview.md) · [Index](docs/README.md)
- **Interactive Flowchart Explorer (KO / EN)**: [`site/index.html`](site/index.html) (9 clickable flowcharts, 115 nodes, Ion 1 172-step trace, live MAGIC calculator, benchmark chart)
- **Presentation Slide Deck (30 slides, KO / EN)**: [`site/presentation.html`](site/presentation.html) (keyboard navigation, dark/light theme, 16:9 PDF print)

## Layout

| Crate | Contents |
|---|---|
| `crates/srim-x87` | x87 arithmetic (80-bit registers, control word `137f`) in software, on `u128` integers |
| `crates/srim-io` | input parsers, stock data tables, VB number formatting, distribution and Restore files |
| `crates/srim-builder` | pure-Rust `TRIM.IN`, `SR.IN`, `TRIM.cfg` builders and Core & Bond Bragg chemistry (`TIN.exe` / `SR.exe` input role) |
| `crates/srim-sr` | electronic stopping and the SR tables |
| `crates/srim-trim` | TRIM: strict engine, fast engine, event files, resume |
| `crates/srim-cli` | the `srim` command |
| `crates/srim-py` | optional Python module `srim_rs` (PyO3) |

The workspace has no external crates and builds offline. `crates/srim-py` needs PyO3 and is
therefore excluded from the workspace, with its own `Cargo.lock`.

## Command line

```sh
cargo build --release          # target/release/srim
```

```sh
srim build trim choices.json TRIM.IN           # generate TRIM.IN from JSON (no Wine / TIN.exe needed)
srim build sr choices.json SR.IN               # generate SR.IN from JSON
srim build cfg choices.json TRIM.cfg           # generate TRIM.cfg
srim build compounds --search water            # list stock compounds in Compound.dat
srim build defaults 14                         # stock element defaults (Z=14, Si)

srim trim TRIM.IN out                          # strict (byte-exact with SRIM-2013)
srim trim TRIM.IN out --fast --threads 8       # binary64, several threads
srim trim TRIM.IN out --write-3d               # also the seven *-3D.txt files
srim trim TRIM.IN out --scoef03 custom.dat     # edited SCOEF03.DAT (or SRIM_SCOEF03 env)
srim trim TRIM.IN more --resume "out/SRIM Restore" --previous out
srim sr SR.IN out [--gui-report] [--scoef03 custom.dat]
srim convert-events out/TRANSMIT.txt TRIM.DAT  # chain TRANSMIT/SPUTTER/BACKSCAT into TRIM.DAT
srim cfg TRIM.cfg --recoil-limit 500000        # write custom recoil-stack limit cfg
srim verify REFERENCE_DIR                      # compare with outputs of the original
srim bench
```

`srim <command> --help` lists all options. Output directories of `trim` must be new or empty.
The date in file headers defaults to today in UTC; `--date` sets it.

### Known intentional differences from SRIM-2013
- **Ion count validation:** `srim trim` requires a positive integer ion count. Native `TRIM.exe` truncates fractional counts (e.g. `2.5` → 2 ions), errors `380` on `0`, and loops forever on negative counts; `srim-rs` rejects all three cleanly.
- **Wine vs. Windows `OleAut32.dll` small-number formatting:** All native oracle captures were generated under Wine, whose `CStr` prints e.g. `3.1E-05` where Microsoft's `OleAut32.dll` prints `.000031`. `srim-io` matches the Wine oracle formatting (affecting the text representation of 8 of 357 compounds in `TRIM.IN`, with identical parsed numeric values).

## Python

One wheel serves Python 3.9 and later (abi3). It needs a Rust toolchain (1.85 or later) to build.

```sh
pip install .                                  # from this directory
maturin build --release                        # or: write the wheel to crates/srim-py/target/wheels
python crates/srim-py/tests/test_python_api.py
```

```python
import srim_rs

# Build TRIM.IN / SR.IN / TRIM.cfg directly in pure Rust (no Wine needed)
trim_in = srim_rs.build_trim_in({
    "ion": {"z": 18}, "energy_kev": 100, "nions": 1000, "mode": 1, "title": "Ar in Si",
    "layers": [{"elements": [{"z": 14, "count": 1}], "width": 5000, "name": "Silicon"}],
})
defaults = srim_rs.element_defaults(14)                     # mass, mai_mass, ed, el, es, density
corr = srim_rs.tin_compound_correction("Water Liquid (ICRU-276)", 2)

s = srim_rs.run_trim("TRIM.IN", "out", fast=True, threads=8)
print(s["rp_ang"], s["straggle_ang"], s["vacancies_per_ion"], s["sputter_yield"], s["files"])

srim_rs.run_sr("SR.IN", "tables", date="2026-01-31")        # {"path": ..., "bytes": ...}
table = srim_rs.sr_report("SR.IN")                          # bytes; also takes the text of SR.IN

t = srim_rs.stopping_table("TRIM.IN")
energy = t["projectiles"][0]["energy_kev"]                  # the ion
stopping = t["stopping_ev_per_ang"][0][0]                   # projectile 0, layer 0

srim_rs.convert_events("out/TRANSMIT.txt", "next/TRIM.DAT")
srim_rs.verify_reference("reference")["passed"]
```

A failed calculation raises `srim_rs.SrimError`. Its `code` is the number of the VB run-time error
with which SRIM-2013 stops (6 is Overflow), or `None`. The interpreter is released during
calculations; Ctrl-C takes effect only when a calculation has finished.

## Verification

Measured on macOS ARM64, December 2026:

| Compared with | Result |
|---|---|
| 115 reference cases of SRIM-2013 | 115/115; 600/600 files (543 byte for byte, 57 except for the date line) |
| Recorded native TRIM.exe runs (Sessions 05–10 + fuzz, resume, window, edited SCOEF03 regressions) | 414/414 runs, 0 mismatches |
| Recorded native SR outputs (stock + fuzz + edited SCOEF03) | 289/289 (250 stock + 5 fuzz + 34 edited SCOEF03) + 24 extreme-cell checks |
| Out-of-sample unseen `seed 90210` across all 10 oracle suites (`sr`, `list`, `trim`, `dat`, `resume` × regular / `--whole`) | 100/100 (94 matched + 6 identically stopped, 0 mismatches) |
| Out-of-sample unseen `seed 90211` (`resume` & `resume --whole`) + zero-new-ion resume boundaries | 20/20 + 68/68 boundary runs, 0 mismatches |
| `srim-builder` (`TIN.exe` / `SR.exe` input files & Core-Bond chemistry) | 42/42 native files, 92/92 elements, 357/357 compounds, 30,000/30,000 random choices |
| x87 operations against a native helper and exact rational arithmetic | more than 5 million, no difference |

The 414 TRIM runs, 289 SR files, 42 builder native files and a recorded x87 corpus (6,000 helper
replies, 116,347 exact results) are part of the repository, so `cargo test --workspace --release`
checks them offline on any machine without `srim-py` or Wine. The 115 cases, some Restore
directories and the native x87 helper belong to the Python port `srim-py`; tests that need them
print a warning and pass when they are missing.

Inputs beyond these have not been compared with the original.

| Platform | State |
|---|---|
| macOS ARM64 | full local suite above (115 ref + 414 native TRIM + 289 SR + 42 builder + 5M+ x87 + abi3 wheels) |
| macOS x86-64 | GitHub Actions CI (workspace tests + wheel) & local Rosetta 2 |
| Linux x86-64 & ARM64 | GitHub Actions CI (workspace tests + wheel) |
| Windows x86-64 & ARM64 | GitHub Actions CI (workspace tests + wheel) |

Larger checks:

```sh
SRIM_X87_CASES=200000 cargo test --release -p srim-x87 --test differential -- --nocapture   # macOS ARM64 with the helper
SRIM_FAST_SCALE=16 cargo test --release -p srim-trim --test fast -- --nocapture             # four times closer
SRIM_REFERENCE=REFERENCE_DIR python crates/srim-py/tests/test_python_api.py                 # all 115 cases
```

`SRIM_X87_HELPER` and `SRIM_PY_ROOT` name the helper and the `srim-py` checkout if they are not in
`~/Documents/srim-py`. The scripts in `tools/` and `crates/*/tools/` regenerate the test data.

## Speed

Ar 100 keV into Si, calculation type 1, all output files written, best of three (`srim bench`),
on an Apple M5 with 10 cores:

| Program | Ions | Threads | Time |
|---|---:|---:|---:|
| srim-py (Python) | 2,000 | 1 | 133.1 s |
| SRIM-2013 under Wine | 2,000 | 1 | 88.5 s |
| `srim` strict | 2,000 | 1 | 1.03 s |
| `srim --fast` | 2,000 | 1 | 0.050 s |
| `srim --fast` | 2,000 | 10 | 0.014 s |
| `srim --fast` | 100,000 | 1 | 2.35 s |
| `srim --fast` | 100,000 | 10 | 0.39 s |

The first two rows are earlier measurements. The 115 reference cases take 22 s on 10 threads.

## The fast mode

- Calculation types 1 to 3 (quick, full cascades, monolayer steps). Types 4 to 8, which read
  `TRIM.DAT`, need the strict mode.
- It writes neither `COLLISON.txt`, `EXYZ.txt` nor `SRIM Restore`, and cannot be resumed.
- Random numbers are divided among blocks of ions, not threads: the same seed gives the same files
  for every number of threads.
- `crates/srim-trim/tests/fast.rs` compares ranges, straggling, damage, sputtering and depth
  profiles with the strict mode in seven cases; all agree within 5 standard errors.

## Rights and Non-Commercial Notice

SRIM and TRIM are programs by J. F. Ziegler, J. P. Biersack and M. D. Ziegler
([www.srim.org](http://www.srim.org)). The coefficient and data tables in `crates/srim-io/data`
come from the SRIM-2013 package; all title, ownership and rights to those files and to SRIM remain
with SRIM.com / the original authors.

This repository is an independent, non-commercial research and educational reimplementation and is
not affiliated with or endorsed by the authors of SRIM. Use of this software and its bundled SRIM
data tables is strictly limited to personal, academic and non-commercial experimental/research use;
no commercial use, sale or commercial exploitation is permitted without a written license from
SRIM.org. See [THIRD_PARTY_SRIM_LEGAL.txt](THIRD_PARTY_SRIM_LEGAL.txt) for the full verbatim
SRIM.com copyright notice, Experimental Software Disclaimer and User Agreement.

Parts of `srim-io` derive from LunaSRIM under the MIT license; see
`crates/srim-io/LICENSE-LUNASRIM`.
