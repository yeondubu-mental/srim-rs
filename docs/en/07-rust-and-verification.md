# 7. The Rust implementation and its verification

Previous: [6. Errors and quirks](06-errors-and-quirks.md) · [Index](../README.md) · [한국어](../ko/07-rust-and-verification.md)

`srim-rs` in strict mode gives the same bytes as SRIM-2013 on every input compared so far. Inputs outside the
[verification table](#75-verification) have not been compared.

## 7.1 Why equal formulas are not enough

The original keeps intermediate results in x87 registers with a 64-bit significand and rounds when it stores a
Double or Single. A last-bit difference can move an event to another bin or change a comparison; from then
on the random numbers belong to other events. The following must therefore be equal:

- rounding of every operation and every store;
- order of the operations and the type of every variable;
- conversion of text to numbers and of numbers to text;
- order and number of random numbers.

## 7.2 `srim-x87`: the FPU in software

| Property | Implementation |
|---|---|
| number format | `F80`: 80-bit register value, 64-bit significand |
| rounding | to nearest even, as with control word `0x137f` |
| arithmetic | `u64`/`u128` integers; binary64 `+ - * / sqrt` only where IEEE 754 makes the result exact and the second rounding is safe |
| functions | `ln`, `exp`, `pow`, `sin`, `cos`, `atan2` in the same register arithmetic |
| system math library | not used in strict mode |
| `unsafe` | none in the workspace; `srim-x87` also has `#![forbid(unsafe_code)]` |
| external crates | none in the workspace; only the separate Python module needs PyO3 |

The result does not depend on operating system, processor or compiler flags.

## 7.3 `srim-io`: numbers as VB5 reads them

VB5 collects the decimal digits in binary64 and then scales by powers of ten, at most $10^{10}$ per step. Each step
rounds. Rust's `str::parse::<f64>` returns the correctly rounded value, which is a different number for
**667 of the 8556 cells** (92 × 93) of `SCOEF03.DAT`. `parse_vb_number` follows VB5.

It also keeps the type: whole decimal text in the Long range becomes an integer, text with an exponent always a
Double. Output uses equivalents of `Format$`, `Str$` and `Print #`.

## 7.4 Strict and fast mode

| | strict | `--fast` |
|---|---|---|
| arithmetic | software x87 | binary64 |
| calculation modes | 1–8 | 1–3 |
| threads | 1 | any number |
| agreement with the original | byte for byte | statistical |
| `COLLISON.txt`, `EXYZ.txt`, `SRIM Restore`, resume | yes | no |

Fast mode divides the ions into up to 256 blocks of at least 16 ions. Every block starts $2^{44}$ numbers after the
previous one in the same random sequence, and the blocks are added in fixed order. The same seed therefore gives
**the same files for every number of threads**. Seven test cases compare ranges, damage, sputtering and depth
profiles with strict mode; all quantities agree within 5 standard errors.

### Python

`crates/srim-py` builds the module `srim_rs` with PyO3 (`abi3-py39`): one wheel per platform serves Python 3.9 and later.

```python
import srim_rs
s = srim_rs.run_trim("TRIM.IN", "out", fast=True, threads=8)
print(s["rp_ang"], s["straggle_ang"], s["vacancies_per_ion"])
```

A calculation that stops with a VB run-time error raises `SrimError`; `code` holds the number, for example 6 for Overflow.

## 7.5 Verification

All rows were verified on 24 December 2026 (macOS ARM64, post-fuzz closure including `srim-builder`, edited `SCOEF03`, and resume boundaries).

| Compared with | Result |
|---|---|
| reference cases of SRIM-2013 | 115/115 cases, 600/600 files: 543 byte for byte, 57 except for the date line |
| recorded native TRIM runs (Sessions 05–10 + fuzz, resume, window, edited `SCOEF03`) | 414/414 runs, 0 mismatches |
| recorded native SR outputs (stock + fuzz + edited `SCOEF03`) | 289/289 (250 stock + 5 fuzz + 34 edited `SCOEF03`) + 24 extreme-cell checks |
| unseen `seed 90210` across all 10 oracle suites (`sr`, `list`, `trim`, `dat`, `resume` × regular / `--whole`) | 100/100 (94 matched + 6 identically stopped, 0 mismatches) |
| unseen `seed 90211` (`resume` & `resume --whole`) + zero-new-ion resume boundaries | 20/20 + 68/68 runs, 0 mismatches |
| `srim-builder` (`TIN.exe` / `SR.exe` input files & Core-Bond chemistry) | 42/42 native files, 92/92 elements, 357/357 compounds, 30,000/30,000 random choices |
| x87 requests against the native helper | 5,042,024 requests, 8,681,344 result words, 0 bits different |

| Reference cases | Number |
|---|---:|
| TRIM output sets | 50 |
| TRIM stopping tables (`STOPPING.sav`) | 32 |
| SR tables | 33 |

| Session | TRIM runs | Subject |
|---|---:|---|
| 05 | 6 | cutoff and depth limits |
| 06 | 42 | autosave, resume in modes 1–8, run-time errors |
| 07 | 36 | input flows and boundaries |
| 09 | 61 | `TRIM.DAT` syntax, `TRIM.cfg`, resume |
| 10 | 217 | PKA rows, Null, plot windows, 3D files |

Session 08 dealt with platforms and has no TRIM runs in this list. The x87 helper is itself software on ARM64. The
direct evidence against the original are the output files, plus 12,893 recorded rotations and 1,000 recorded powers.

### Platforms

The first CI run (GitHub Actions run 51388750959, commit `aa836fe`) as of 24 December 2026:

| Target | Rust job | Wheel job |
|---|---|---|
| Windows x86-64 | passed | passed |
| Windows ARM64 | passed | passed |
| Linux x86-64 | passed | passed |
| Linux ARM64 | passed | passed |
| macOS x86-64 | passed | passed |
| macOS ARM64 | waiting for a runner; checked locally, see above | waiting for a runner |

The Rust job runs the 362 TRIM runs, the 250 SR outputs, a recorded x87 corpus and 2 of the 115 reference cases. The full set
of 115 cases and the 5 million x87 requests have been run only on macOS ARM64.

### Repeat it

```sh
cargo test --workspace --release
srim verify REFERENCE_DIR
SRIM_X87_CASES=200000 cargo test --release -p srim-x87 --test differential -- --nocapture
```

The last two need the reference files and the helper of `srim-py`.

## 7.6 Speed

Ar 100 keV → Si, mode 1, all output files written, Apple M5 with 10 cores, best of three:

| Program | Ions | Threads | Time | Relative to Wine |
|---|---:|---:|---:|---:|
| `srim-py` (Python) | 2,000 | 1 | 133.1 s | 0.66 |
| SRIM-2013 under Wine | 2,000 | 1 | 88.5 s | 1 |
| `srim` strict | 2,000 | 1 | 1.03 s | 86 |
| `srim --fast` | 2,000 | 1 | 0.050 s | 1,770 |
| `srim --fast` | 2,000 | 10 | 0.014 s | 6,300 |
| `srim --fast` | 100,000 | 1 | 2.35 s | – |
| `srim --fast` | 100,000 | 10 | 0.39 s | – |

The times are those of the project README. A repetition for this manual gave 1.06 s for strict mode and 0.40 s for the last
row. The first two rows are earlier measurements and were not repeated. SRIM under Wine is not SRIM on Windows, whose
speed was not measured.
