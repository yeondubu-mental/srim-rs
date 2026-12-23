# srim-io

SRIM-2013 file input and output in Rust, without dependencies.

| Module | Contents |
|---|---|
| `vbfmt` | `vb_format` (`Format$`), `vb_cstr`, `vb_str`, `vb_print_num`, `print_zones`, `rset`, `right_field`, `lset` |
| `num`, `reader` | `VbNum` (Int/Single/Double), `parse_vb_number`, `VbReader` (`Line Input #`, `Input #`) |
| `trimin` | `TrimInput`, `SrInput`, `TrimSettings` + `build_trim_cfg`, `TrimDat` (row iterator) |
| `tables` | `StockTables`, `ScoefTable`, `SnucTable`, ATOMDATA and Compound.dat records |
| `checkpoint` | `Variant`, `RestoreArrays`, `Tdata` (read), `TdataState` + `UiTail` (write), `put` |
| `trim_output` | `DistributionState`, `DistributionFile`: RANGE, LATERAL, IONIZ, PHONON, E2RECOIL, VACANCY, NOVAC, TDATA.txt |
| `event_input` | `copy_event_input`, `convert_event_output`: BACKSCAT/TRANSMIT/SPUTTER.txt as TRIM.DAT |
| `text` | Latin-1/CP1252, `CrlfWriter` |

The default feature `embedded-data` compiles the stock files in `data/` into the library.
Without it, use the `load`/`parse` functions.

Use `parse_vb_number`, not `str::parse::<f64>`, for SCOEF03 and input files: native SRIM
accumulates decimal digits in binary64, and 667 of the 8556 SCOEF03 cells differ from the
correctly rounded value.

## Distribution files

    let totals = RunTotals { .. };                       // unrounded, from the engine
    DistributionState::new(&input, &arrays, totals, dat_title)?.write_all("SRIM Outputs")?;

The eight files contain no date. `DistributionState::from_restore` takes the totals from
TDATA.sav instead, which keeps six digits of the sums and of the last ion's energy: the last
printed digits can then differ from the original files, mostly in RANGE and LATERAL.txt and,
when the last ion had energy left, in the tables. A run that must be reproduced exactly needs
its unrounded `RunTotals`.

## Tests

`cargo test --release` compares with values written by the Python reference in
`tests/golden`. Restore directories and fixture inputs are read from `SRIM_PY_ROOT`
(default `$HOME/Documents/srim-py`); tests that need them are
skipped with a warning when they are missing, and the output says how many were not available.

Regenerate, or make a larger set and test against it:

    python -B tools/gen_golden.py SRIM_PY_ROOT
    python -B tools/gen_golden.py SRIM_PY_ROOT --out DIR --scale 10
    SRIM_IO_GOLDEN=DIR cargo test --release -- --nocapture

`tests/distributions.rs` compares with files native TRIM wrote. Its data come from

    python -B tools/gen_distributions.py SRIM_PY_ROOT
    python -B tools/gen_distributions.py SRIM_PY_ROOT --reference [CASE ...]

The second form also repeats runs of `SRIM_PY_ROOT/reference` with the Python engine (minutes
to hours) and stores their tallies in `tests/golden/runs`.

## Known differences between references

- `Format$(0, "######0E+00")`: `vbfmt.py` gives `0000000E+00`, `writer.c` `0E+00`. This crate follows `vbfmt.py`.
- `vbfmt.py` raises above 28 digits (`Format$(1E30, "0.00")`); this crate formats them as `writer.c` does.
- TRIM.cfg colors beyond a VB Long are rejected; Python keeps them.
- The SR table renderer (`sr_text.py`) needs x87 arithmetic and is not here.

`vbfmt`, `reader`, `trimin` derive from LunaSRIM (see `LICENSE-LUNASRIM`).
