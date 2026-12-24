# 1. Overview: SRIM-2013 end to end

[Index](../README.md) · [한국어](../ko/01-overview.md) · Next: [2. Physics](02-physics.md)

SRIM-2013 contains two calculation engines, both Windows programs compiled from Visual Basic 5:

| Engine | Program | Method | Result |
|---|---|---|---|
| TRIM | `TRIM.exe` | Monte Carlo transport of single ions and recoils | depth distributions, damage, sputtering, event lists |
| SR | `SRModule.exe` | deterministic recurrence, no random numbers | stopping power and range tables |

Hexadecimal addresses in this manual are virtual addresses in the `TRIM.exe` with SHA-256
`8b8b910615426b38d6c9898f1c45ac0f376192283970d006dd3c170ce81affe2`.

## 1.1 The five stages

```text
 1 INPUT           2 TABLES              3 TRANSPORT            4 TALLIES           5 FILES
 TRIM.IN ────────▶ layer and pair   ───▶ ion loop          ───▶ depth bins     ───▶ SRIM Outputs/
 TRIM.DAT ──┐      constants             0x433fd0               100 x 1             8 distributions
 (modes 4-8)│      0x44f8c0              flight → loss →        100 x 100           7 event files
            │      Se(E) tables          move → MAGIC →         sums, moments       7 *-3D.txt (on request)
 SCOEF03 ───┼────▶ 0x4476e0              damage                                ───▶ SRIM Restore/
            └──────────────────────────▶ start state                                18 .sav files

 SR.IN ──────────▶ Se support grid  ───▶ energy recurrence ───▶ R, M, A        ───▶ one table file
 SCOEF03, SNUC03   26 points/decade      50 steps/interval      range moments
```

| Stage | What happens | Chapter |
|---|---|---|
| 1. Input | `TRIM.IN` gives ion, mode, seeds, layers, elements, `Ed`/`El`/`Es` and the plot window. `TRIM.DAT` lists single ions or PKAs. `SCOEF03.DAT` holds 93 numbers for each of 92 elements | [2](02-physics.md), [3](03-trim-flow.md) |
| 2. Tables | constants of every layer and element pair; electronic stopping on 1000 logarithmic energies | [3](03-trim-flow.md) |
| 3. Transport | free flight, electronic loss, impact parameter, MAGIC scattering, Quick or Full damage | [3](03-trim-flow.md) |
| 4. Tallies | 100 depth bins, and 100 × 100 depth-lateral bins | [5](05-outputs-and-3d.md) |
| 5. Files | normalization by the effective ion count, VB number formatting, checkpoint | [5](05-outputs-and-3d.md) |

## 1.2 Worked example: Ar 100 keV into 3000 Å Si

Input: `Ar100keV_Si/TRIM.IN`, mode 1 (Quick), 2000 ions, seed 12345, normal incidence,
$\rho = 2.3212$ g/cm³, $E_d = 15$ eV, $E_l = 2$ eV, $E_s = 4.7$ eV.

**Layer constants** (formulas in [3.3](03-trim-flow.md#33-setup))

| Quantity | Value |
|---|---|
| atom density $N$ | 0.04977 atoms/Å³ |
| atomic spacing $L_0 = N^{-1/3}$ | 2.719 Å |
| screening length $a$ | 0.1240 Å |
| energy-transfer factor $\gamma$ | 0.9696 |
| bin width $(3000 - 0)/100$ | 30 Å |

**One flight at the initial energy**

| Step | Value |
|---|---|
| reduced energy $\varepsilon$ | 1.410, therefore MAGIC and not the closed form |
| $p_{\max}$ for $T_{\min} = 5$ eV | 0.6534 Å |
| free flight $L = 1/(\pi p_{\max}^2 N)$ | 14.98 Å |
| electronic stopping (SR table, 1.623 MeV/(mg/cm²)) | 37.7 eV/Å |
| mean electronic loss over $L$ | 564 eV |
| straggling $(R - 1/2)W_B\sqrt{L}$ | up to ±5146 eV, cut to ±564 eV by the rule that the fluctuation may not exceed the mean |

The first flight of every ion is an exception: it has the length $L_0$.

**Result of the original program**

| Output | Value |
|---|---|
| average range | 1096.2 Å |
| straggling | 387.35 Å |
| vacancies per ion | 1296 |
| backscattered, transmitted | 0, 0 |
| SR table for the same case: projected range, longitudinal straggling | 1066 Å, 351 Å |

`srim-rs` in strict mode writes the same files byte for byte except for the calculation date.

**Energy balance** from the output tables, in percent of $E_0$:

| IONIZ ions | IONIZ recoils | PHONON ions | PHONON recoils | 1296 × 2 eV | Sum |
|---:|---:|---:|---:|---:|---:|
| 31.45 | 19.87 | 0.41 | 46.10 | 2.59 | 100.41 |

The excess of 0.41 % equals the "PHONON by ION" share. The original counts it twice in Quick mode;
see [E6](06-errors-and-quirks.md#61-code-that-contradicts-its-purpose).

## 1.3 From reverse engineering to Rust

1. **Disassembly.** The functions of `TRIM.exe` were identified and the VB5 runtime calls decoded. Two
   facts decide many results: VB `And`/`Or` evaluate both sides, so a random number is drawn even when
   the first test fails; and each variable has its own type (Single, Double or Variant).
2. **Oracle.** The unmodified original runs under Wine. Its files are the reference for every claim of
   identity.
3. **`srim-py`.** A Python port with a small native helper for x87 arithmetic. It reproduces 115 reference
   cases with 600 files.
4. **Sessions 05–10.** 362 further TRIM runs of the original: branches, run-time errors, resume, `TRIM.DAT`
   rows, plot windows and 3D files.
5. **`srim-rs`.** The same engines in Rust. The x87 arithmetic is done in software on integers, so no
   helper program, compiler flag or system math library can change a bit.
6. **Randomized comparisons.** `tools/fuzz_oracle.py` generates new SR tables and energy lists, TRIM
   runs in modes 1–8 and checkpoint continuations. It compares the outcome, file names, text and
   binary saves with SRIM-2013 under Wine. [Chapter 7](07-rust-and-verification.md#75-verification)
   separates these runs from the cases kept as regression tests.

| Crate | Task |
|---|---|
| `srim-x87` | 80-bit arithmetic and elementary functions |
| `srim-io` | parsers, stock tables, VB formatting, distribution and Restore files |
| `srim-sr` | electronic stopping, SR tables |
| `srim-trim` | strict engine, fast engine, `TRIM.DAT`, resume, 3D files |
| `srim-cli` | command `srim` |
| `srim-py` | optional Python module `srim_rs` |

Identity with the original has been confirmed for the inputs that were compared ([chapter 7](07-rust-and-verification.md)).
