# 6. Errors and quirks of SRIM-2013

Previous: [5. Outputs and 3D](05-outputs-and-3d.md) · [Index](../README.md) · [한국어](../ko/06-errors-and-quirks.md) · Next: [7. Rust and verification](07-rust-and-verification.md)

How to read this chapter:

- **Behavior** is verified: strict `srim-rs` contains it and agrees with the original files.
- **Judgment** ("error", "typo") is an interpretation. Its basis is one of: contradiction inside the program (C), theory (T),
  SRIM's own text (D), or a wrong result (R).
- **Effect** is the change when only this behavior is altered in the Python port, with the same seeds (mean ± standard
  error). It is not a deviation from experiment, and the altered version is not proven to be closer to reality.

`srim-rs` keeps all of these behaviors in both modes.

## 6.1 Code that contradicts its purpose

| No. | Behavior | Basis | Effect |
|---|---|---|---|
| E1 | **Stop energy is always 1 eV** (`0x44f61b`). The minimum of $E_d$, $E_l$, $E_s$ starts from an empty value, so it is 0 and only the lower limit of 1 eV remains. Replacements (`0x459140`) are therefore decided at 1 eV | C | with the real minimum, replacements: Ar 100 keV → Si +34.58 ± 0.13 %, He 140 keV → Ni +87.95 ± 0.59 %; vacancies −2.93 ± 0.04 %, −5.15 ± 0.30 % |
| E2 | **First recoil direction** (`0x43503d`): $\psi_r$ is applied to the ion direction after the collision; it is defined relative to the direction before | T | with the direction before, sputtering: Ar 100 keV → Si −11.93 ± 2.37 %, Si 1 keV → Si −37.90 ± 1.21 % |
| E3 | **Recoil–recoil rotation** (`0x4377d5`): the sine argument is 0, so the special formula for motion along $x$ is used | T | with the correct sine, sputtering: Si 10 keV → Si −6.34 ± 1.34 %, Si 1 keV → Si −8.57 ± 0.98 % |
| E4 | **Relativistic straggling** (`0x45def7`): a factor for the variance multiplies the width | T | with the square root, range straggling of 1 GeV H → Si −15.70 ± 0.58 % |
| E5 | **Left-over cascade energy**: for $T \le E_d$ in Full mode slot 1 keeps the energy of an earlier cascade | R | with 0, ionization + phonons of recoils: Si 1 keV → Si −5.876 ± 0.076 %, Ar 100 keV → Si −0.692 ± 0.027 % |
| E6 | **Double counting in Quick mode**: transfers $T < E_d$ go to "PHONON by ION" and again to the Quick damage | R | Ar 100 keV → Si: energy sum 100.41 % of $E_0$ |
| E7 | **Interstitial counter** (`0x457970`) includes atoms that filled a site by replacement | D | the header formula of `COLLISON.txt` is off by the replacements (Si 1 keV → Si, 100 ions: 2866 vacancies, 3026 interstitials, 217 replacements, 57 sputtered) |
| E8 | **Gas flag per element** (`0x447952`): an element in any gas layer uses gas stopping in solid layers too | R | stopping +8.7 % at low velocity for that element |
| E9 | **Recoil straggling** uses $Z_1$ and $M_1$ of the ion | T | vacancies +0.159 ± 0.091 %, Ar 100 keV → Si; not significant |
| E10 | **Flight shortening**: `0x44b7a0` is called from two places and can run twice (`0x44b10c`, `0x44b156`); after a layer edge (`0x44b5d7`) the window test uses the path component instead of the depth | C | changes the random sequence; size not measured |

## 6.2 Findings of Sessions 09 and 10

| No. | Behavior | Basis | Details |
|---|---|---|---|
| S1 | **`Recoil-3D.txt` is not divided by the ion count** (`0x478090`) | D | [5.4](05-outputs-and-3d.md#54-the-seven--3dtxt-files-session-10-u27) |
| S2 | **Recoils outside the window** are added to the edge bins of the 3D recoil grid (`0x458667`) | C | [5.5](05-outputs-and-3d.md#55-recoils-outside-the-window) |
| S3 | **PKA rows at the end of `TRIM.DAT`** (`0x449330`): error 52 after a skipped row, or an illegal last row is calculated | R | [3.7](03-trim-flow.md#37-trimdat) |
| S4 | **SR energy steps reverse** when rounding leaves the sum below E-Max; the program does not end | R | [4.6](04-sr-flow.md#46-reversed-energy-steps-session-09-u08) |
| S5 | **SR stops with error 6** above about 5.9 GeV/u; TRIM has a limit that SR lacks | C | [4.7](04-sr-flow.md#47-overflow-at-high-energy) |
| S6 | **Grid step in the 3D headers** is cut to whole nm; bins below 10 Å print 0 | R | [5.4](05-outputs-and-3d.md#grid-step) |

## 6.3 Constants and labels that look like typos

| Item | In SRIM | Elsewhere | Effect |
|---|---|---|---|
| $e^2$ for element pairs | 14.41 | 14.4 for layers and SR | $\varepsilon$ lower by a factor 1.000694; no significant change |
| SR atom density | 0.6023 in the nuclear term | 0.60223 in the electronic term | nuclear stopping × 1.000116 |
| SR coefficient | 0.19594 | 0.19593 at the start value and in `STOP.BAS` | at most $3.13 \times 10^{-5}$ of $s_n$ |
| $\pi$ | 3.1415926 | 3.14159265… | relative error $1.71 \times 10^{-8}$ |
| "Kinchin-Pease" | printed name | the formula is NRT | name only |
| `VACANCY.txt`, mode 3 | "by IONS / by RECOILS" | contents are knock-ons and vacancies of the first element | reading of the file |
| `Replace-3D.txt` | "VACANCIES = Replacements/(Angstrom-Ion)" | contents are replacements | reading of the file |

## 6.4 Model choices

These are deliberate or plausible approximations, not programming errors.

| Item | SRIM | Theory or alternative | Effect |
|---|---|---|---|
| Quick reduced energy | coefficient 0.01 | 0.0115 from Lindhard's definition | $T_d$ in Si +1.2 % at 10 keV, +3.8 % at 100 keV |
| Quick $Z$ and $M$ | layer means | values of the PKA | none for one element; compounds not measured |
| $\varepsilon > 10$ | closed form | exact integral | up to 84.9 % for tiny transfers; with MAGIC instead, vacancies of H 100 keV → Si +0.96 ± 0.14 % |
| impact parameter near the surface (`0x4368e6`–`0x436a95`) | reduced for recoils $Z < 21$ within $2L_0$ | uniform over the disk | without it sputtering −46.82 ± 2.30 % (Ar 100 keV → Si) |
| SR table, $\varepsilon > 30$ | low-energy formula | $\ln\varepsilon/(2\varepsilon)$ | 100 MeV H → Si +1.08 % |
| SR list mode, compound correction | applied twice | once in table mode | [4.5](04-sr-flow.md#45-list-mode) |
| plot window | limits the damage calculation | the input is called "Plot Depths" | [3.8](03-trim-flow.md#38-narrow-plot-depths) |
| nuclear reactions | absent | matter above the Coulomb barrier (p + ²⁸Si: 4.31 MeV) | not measured |

## 6.5 Rules that look odd but are not errors

| Rule | Reason |
|---|---|
| random numbers are rewound after a cascade (modes 1–3) | ion paths do not depend on the cascade |
| tables are divided by $N_{\text{ion}} - E_{\text{last}}/E_0$ | the same divisor also serves unfinished ions |
| Single, Double and Variant are mixed | the type decides the last bits, and sometimes the bin |
| sputtered energy includes $E_s$ | the file lists the energy inside the surface |

The reasons in the right-hand column are interpretations.

### Input and restart behavior observed in TRIM.exe

- The reader skips exactly 15 characters before the atomic number on each `Atom` line (`0x43af37`).
  In `Atom 1 = Si = 14 28.086` it consumes the `1` and reads $Z=4$.
- AutoSave is a VB Long. Halfway values round to even; `0.4` becomes 0 and `1.5` becomes 2.
  Zero and values above 32,000 give an interval of 32,000 ions. A Long overflow raises error 6 first.
- When a Single recoil coordinate or energy is compared with a Double, VB rounds the Double to
  Single for the comparison. This can change the layer, the loss cap and subsequent random draws.
- In ion modes 4, 5 and 7, a rejected final `TRIM.DAT` row remains in memory at EOF. TRIM can still
  run it. The first `EXYZ.txt` line uses the previous layer. An energy below 1 eV prints as zero
  and clears the stored recoil energy; exactly 1 eV is retained.
- On resume, TRIM reads the saved layer bottoms, cutoff and minimum $E_d$ separately. Rounding the
  individual element energies would turn 8.382 eV into 8.38 eV in `resume001`.
  Each true test adds one to the saved ion number: $E\le E_\text{cut}$, $x<x_\min$, $x\ge x_\text{bottom}$.
  Two tests hold in `resume015` (7 → 9). None holds in `resume005`: the saved depth is
  1,070,160 Å and the bottom is 1,070,200 Å, so TRIM finishes ion 11 using its saved direction.

## 6.6 Data files

**`F12new.bin`, `F21new.BIN`, `F24new.BIN` are fonts for the plots.** They have no effect on the calculation:

| File | Size | Loaded by `0x439dc0` into | Read by |
|---|---:|---|---|
| `F12new.bin` | 2562 bytes | `0x4fd6c8` | `0x4abc90` only |
| `F21new.BIN` | 4862 bytes | `0x4fd6e0` | no function |
| `F24new.BIN` | 6914 bytes | `0x4fd6f8` | `0x4ae440` only |

The last column covers every relocated reference to the three arrays in `TRIM.exe`. Both readers take a text, go
through its characters and draw. They are called only from functions at `0x484480` and above, not from the transport
code. The files begin with a rising list of 16-bit offsets, as expected for one stroke list per character.

Other files:

- `POTCOEF03.DAT` (pair potentials) is not used by any calculation.
- The Fermi velocities in `SCOEF03.DAT` and `ATOMDATA` differ for seven elements (Li, Co, Rb, Nb, Te, Cs, Pa). They are only displayed.
- Replacing `SCOEF03.dat` by the extended `_SCOEF03.dat` (105 columns), as the help text suggests, ends in error 6.
