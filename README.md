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
srim trim TRIM.IN out                          # strict
srim trim TRIM.IN out --fast --threads 8       # binary64, several threads
srim trim TRIM.IN out --write-3d               # also the seven *-3D.txt files
srim trim TRIM.IN more --resume "out/SRIM Restore" --previous out
srim sr SR.IN out [--gui-report]
srim verify REFERENCE_DIR                      # compare with outputs of the original
srim bench
```

`srim <command> --help` lists all options. Output directories of `trim` must be new or empty.
The date in file headers defaults to today in UTC; `--date` sets it.

## Python

One wheel serves Python 3.9 and later (abi3). It needs a Rust toolchain (1.85 or later) to build.

```sh
pip install .                                  # from this directory
maturin build --release                        # or: write the wheel to crates/srim-py/target/wheels
python crates/srim-py/tests/test_python_api.py
```

```python
import srim_rs

s = srim_rs.run_trim("TRIM.IN", "out", fast=True, threads=8)
print(s["rp_ang"], s["straggle_ang"], s["vacancies_per_ion"], s["sputter_yield"], s["files"])

srim_rs.run_sr("SR.IN", "tables", date="2026-01-31")        # {"path": ..., "bytes": ...}
table = srim_rs.sr_report("SR.IN")                          # bytes; also takes the text of SR.IN

t = srim_rs.stopping_table("TRIM.IN")
energy = t["projectiles"][0]["energy_kev"]                  # the ion
stopping = t["stopping_ev_per_ang"][0][0]                   # projectile 0, layer 0

srim_rs.verify_reference("reference")["passed"]
```

A failed calculation raises `srim_rs.SrimError`. Its `code` is the number of the VB run-time error
with which SRIM-2013 stops (6 is Overflow), or `None`. The interpreter is released during
calculations; Ctrl-C takes effect only when a calculation has finished.

## Verification

Measured on macOS ARM64, December 2026:

| Compared with | Result |
|---|---|
| 115 reference cases of SRIM-2013 | 115/115; 600/600 files, of which 543 byte for byte and 57 except for the date line |
| Outputs of the original TRIM.exe: branches, errors, event files, resume, 3D files | 362/362 runs, 7,307 files |
| Outputs of the original SR programs | 250/250 |
| x87 operations against a native helper and exact rational arithmetic | more than 5 million, no difference |

The 362 TRIM runs, the 250 SR files and a recorded x87 corpus (6,000 helper replies, 116,347 exact
results) are part of the repository, so `cargo test --workspace --release` checks them on any
machine. The 115 cases, some Restore directories and the native x87 helper belong to the Python
port `srim-py`; tests that need them print a warning and pass when they are missing.

Inputs beyond these have not been compared with the original.

| Platform | State |
|---|---|
| macOS ARM64 | full local suite above (115 ref + 362 native + 250 SR + 5M+ x87 + abi3 wheels) |
| macOS x86-64 | GitHub Actions CI passed (workspace tests + wheel) & local Rosetta 2 |
| Linux x86-64 & ARM64 | GitHub Actions CI passed (workspace tests + wheel) |
| Windows x86-64 & ARM64 | GitHub Actions CI passed (workspace tests + wheel) |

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
