# 5. Output files and 3D grids

Previous: [4. SR flow](04-sr-flow.md) · [Index](../README.md) · [한국어](../ko/05-outputs-and-3d.md) · Next: [6. Errors and quirks](06-errors-and-quirks.md)

## 5.1 Distribution files

All depth tables have 100 rows between `Xmin` and `Xmax`.

- The first column is the **deep edge** of the bin plus 0.01 Å. With 30 Å bins the first row is 30.01 Å (`300100.E-04`).
- An event adds $1/\text{binw}$ to its bin. On output the sum is divided by the effective ion count

$$N_{\text{eff}} = N_{\text{ion}} - \frac{E_{\text{last}}}{E_0}$$

where $E_{\text{last}}$ is the energy of the last ion when it ended. If that ion stopped, the difference is at most
1 eV/$E_0$. If it left the target, it can be seen: `C_Ne5keV_Si_thin` prints 1999.16 for 2000 ions.

- `RANGE.txt` is multiplied by $10^8$ and has the unit (atoms/cm³)/(atoms/cm²).

| File | Contents |
|---|---|
| `RANGE.txt` | stopped ions; in Full mode also stopped recoils per element; mean range, straggling, skewness, kurtosis |
| `LATERAL.txt` | lateral and radial means and spreads per depth bin |
| `IONIZ.txt` | electronic loss of the ions and of the recoils |
| `PHONON.txt` | by ion: transfers $T < E_d$ and remaining energy; by recoils: energy left to the lattice |
| `E2RECOIL.txt` | energy transferred with $T \ge E_d$, less $E_l$ per displaced PKA; energy absorbed per element |
| `VACANCY.txt` | Quick: by ions, by recoils; Full: knock-ons and vacancies per element, totals of displacements and replacements |
| `NOVAC.txt` | Full: replacement collisions; Quick: only a note |
| `TDATA.txt` | summary of the run |

## 5.2 Event files

| File | One line per |
|---|---|
| `RANGE_3D.txt` | stopped ion: number, $x$, $y$, $z$ |
| `BACKSCAT.txt` | backscattered ion, `TRIM.DAT` format |
| `TRANSMIT.txt` | transmitted ion, `TRIM.DAT` format |
| `SPUTTER.txt` | sputtered atom; its energy is not reduced by $E_s$ |
| `TRIMOUT.txt` | every line of the three files above that are switched on |
| `COLLISON.txt` | ion collision that displaced an atom; with option 2 also the cascade |
| `EXYZ.txt` | passage of the ion through a multiple of the energy interval |

`RANGE_3D.txt` is a list of ions. It is not the grid file `Range-3D.txt` of section 5.4.

## 5.3 SRIM Restore

| Group | Files |
|---|---|
| depth tables (7) | `XRANGE.sav`, `VACANCY.sav`, `E2RECOIL.sav`, `IONIZ.SAV`, `PHONON.sav`, `NOVAC.sav`, `SPUTTER.sav` |
| 3D grids (6) | `Range3D.sav`, `Recoil3D.sav`, `Ioniz3D.sav`, `Phonon3D.sav`, `NoVac3D.sav`, `Vac3D.sav` |
| lateral (2) | `YZRANGE#.sav`, `YZRADIAL#.sav` |
| stopping (1) | `STOPPING.sav` |
| state, input (2) | `TDATA.sav`, `TRIMIN.sav` |

The first 13 files and `STOPPING.sav` contain VB Variants (type tag and value). The two lateral files contain plain
Doubles. `TDATA.sav` and `TRIMIN.sav` are text.

## 5.4 The seven `*-3D.txt` files (Session 10, U27)

The original writes them only when a 3D plot window asks for its data. Dispatcher `0x46a190` calls five functions:

| Selector | Function | File | Cell value |
|---:|---|---|---|
| 6 | `0x477080` | `Range-3D.txt` | `0x4fd974` × $10^8$ / $N_{\text{eff}}$ |
| 7 | `0x478090` | `Recoil-3D.txt` | `0x4fd978` × $10^8$, **not divided** |
| 8 | `0x479070` | `Ioniz-3D.txt` | `0x4fd97c` / $N_{\text{eff}}$ |
| 9 | `0x47a050` | `Phonon-3D.txt` | `0x4fd980` / $N_{\text{eff}}$ |
| 10 | `0x47b030` | `Displace-3D.txt` | (`0x4fd988` + `0x4fd984`) / $N_{\text{eff}}$ |
| 10 | `0x47b030` | `Vacancy-3D.txt` | `0x4fd988` / $N_{\text{eff}}$ |
| 10 | `0x47b030` | `Replace-3D.txt` | `0x4fd984` / $N_{\text{eff}}$ |

With `srim trim … --write-3d` the files are written without a plot window.

### Layout

- 100 rows (depth) × 100 columns (lateral). The beam enters at column 50 of the top row.
- Depth format `00000E+00`, cell format `0000.00E+00`, line end CRLF.
- Ion and recoil contributions are added, except in `Range-3D.txt` and `Recoil-3D.txt`.
- For fewer than 20 effective ions the ionization, phonon and damage files print a note on poor statistics.

Common header, after the title block:

```text
 This is a special 3-D array of 100x100 values.
 These values can be used as input to other graphics software.
 ...
 Total Ions calculated =000040.00
 <unit line>
             Below is an array of 10,000 values of final RECOIL POSITIONS.
             The values form a 100x100 spatial array.
  TARGET     The depth values are in the first column, on the left.
  DEPTH      The grid of values are spaced at intervals of >>  0 nm <<
  (Ang)      The Beam enters the target at column #50 of the top row.
```

### Grid step

The spacing in the header is `Int((depth2 + 0.1 - depth1)/10)` in nm, from the first two depths in Å. `Int` drops the fraction:

| Bin width | Printed |
|---:|---:|
| 30 Å | 3 nm |
| 7.5 Å | 0 nm |

The depth column, not this line, gives the correct positions.

### `Recoil-3D.txt` is not normalized

Its unit line claims "(Atoms/cm3)/(Atoms/cm2)", but the function multiplies by $10^8$ (`0x478db7`) and never divides by
$N_{\text{eff}}$. The values grow with the number of ions. Measured with 60 keV He at 60° into SiO₂/Si/Al, window
500–1250 Å, sum over all cells:

| Ions | `Recoil-3D.txt` | `Range-3D.txt` | `Vacancy-3D.txt` |
|---:|---:|---:|---:|
| 20 | 1.341 × 10¹⁰ | 2.00 × 10⁶ | 6.41 |
| 40 | 2.340 × 10¹⁰ | 1.33 × 10⁶ | 5.63 |
| 80 | 4.560 × 10¹⁰ | 2.00 × 10⁶ | 5.31 |

**Correction by the user:** divide every cell by the "Total Ions calculated" of the header.

## 5.5 Recoils outside the window

The test at `0x458667` protects only the array of `RANGE.txt`. For the 3D recoil grid `0x4fd978`:

| Atom | Stops inside | Stops outside the window |
|---|---|---|
| PKA itself (first stack position) | counted | not counted |
| later recoils of the cascade | counted | **added to the edge bin**, row 1 or row 100 |

`Recoil3D.sav` and `Recoil-3D.txt` share this array, so both contain the extra atoms, also after a resume. Atom counts
in the example above:

| Ions | 3D grid | `RANGE.txt` | Row 1: 3D / `RANGE` | Row 100: 3D / `RANGE` |
|---:|---:|---:|---:|---:|
| 20 | 1006 | 998 | 21 / 18 | 10 / 5 |
| 40 | 1755 | 1747 | 22 / 19 | 11 / 6 |
| 80 | 3420 | 3294 | 27 / 22 | 167 / 46 |

A peak in the first or last row of `Recoil-3D.txt` can therefore be an artifact of a narrow window. If the window covers the
whole target, no recoil can stop outside it.

The tables of 5.4 and 5.5 were calculated with `srim-rs`. For the 40-ion case all seven files are identical with
those of the original.
