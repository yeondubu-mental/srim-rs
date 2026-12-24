# 4. SR calculation flow

Previous: [3. TRIM flow](03-trim-flow.md) · [Index](../README.md) · [한국어](../ko/04-sr-flow.md) · Next: [5. Outputs and 3D](05-outputs-and-3d.md)

`SRModule` uses no random numbers. It calculates the stopping power along an energy grid and integrates range
moments from low to high energy.

## 4.1 `SR.IN`

| Line | Contents | Note |
|---:|---|---|
| 3 | output file name | |
| 5 | $Z_1$, $M_1$ | |
| 7 | phase (0 solid, 1 gas), density, compound correction $C$ | the phase applies to all elements; $C = 0$ means 1 |
| 9 | number of elements | |
| 11 … | $Z$, name, stoichiometry, mass | |
| next | output unit 1–8 | |
| next | E-Min, E-Max in keV | both 0: **list mode**, followed by energies and a final 0 |

## 4.2 Constants

$$N = \frac{0.6023\rho}{\langle M_2\rangle}\ \text{(nuclear term)}, \qquad N' = \frac{0.60223\rho}{\langle M_2\rangle}\ \text{(electronic term, units)}$$

The two constants differ by a factor 1.000116. For each element $j$ with mass ratio $q_j = M_j/M_1$:
$a_j = 0.4685/(Z_1^{0.23} + Z_j^{0.23})$ and $\gamma_j = 4q_j/(1 + q_j)^2$.

The type of each product matters in $\langle M_2\rangle$. In `sr099` (seed `20280103`), the Nb:Ac
counts 10:4 give Single fractions. The Nb mass `92.906` makes a Double product, but the Ac mass
`227` is an Integer. VB rounds the Ac product to Single **before** adding it to the Double sum.

`SRModule.exe` also divides the two masses as Variants before storing $q_j$ as a Double
(`0x425103`). With two Integers the quotient first rounds to Single. In `sr002 --whole`, writing
the Fr ion mass as `223` or `223E0` changes the printed nuclear stopping at 160 keV from
`4.341E+02` to `4.340E+02` MeV/mm. Both spellings have their own regression test.

## 4.3 Table mode

**Support grid.** Electronic stopping is calculated at 26 energies per decade and interpolated linearly:

```text
1.0 1.1 1.2 1.3 1.4 1.5 1.6 1.7 1.8 2.0 2.25 2.5 2.75 3.0 3.25 3.5 3.75 4.0 4.5 5.0 5.5 6.0 6.5 7.0 8.0 9.0   x 10^n
```

**Integration.** It starts at 1.1 eV. Every interval between two support energies is divided into 50 equal steps
$\Delta E$. After 50 steps a row is printed if $E \ge E_{\min} - 0.2$ eV.

**One step.** With the nuclear stopping $S_j$, its variance $V_j$ and the weights $w_j$:

$$D = \sum w_jS_j + S_e, \quad u = 2E\sum w_jq_jS_j, \quad v = \sum w_jq_jV_j, \quad d = \sum w_j(1 - q_j)^2V_j, \quad c = \frac{\Delta E}{E}$$

$$V_j = \frac{N\pi a_j^2\gamma_j^2(E/\varepsilon_j)^2}{4 + 0.197\varepsilon_j^{-1.6991} + 6.684\varepsilon_j^{-1.0494}}$$

$$R \leftarrow R + \frac{(4E^2 - (u + v)R)c}{4ED - 2v}, \qquad M \leftarrow M + \frac{2R\Delta E}{D}$$

$$A \leftarrow A + \frac{[(M - 2A)(2u - d) - 8vER/D]c}{4ED - 8v} \quad \text{if } 1 - \frac{2v}{ED} \ge 0.01, \qquad \text{else } A \leftarrow \frac{M}{2} - \frac{E^2R}{u - d/2}$$

| Moment | Meaning | Printed as |
|---|---|---|
| $R$ | $\langle x\rangle$ | projected range $R$ |
| $M$ | $\langle x^2 + y^2 + z^2\rangle$ | longitudinal straggling $\sqrt{M - A - R^2}$ |
| $A$ | $\langle y^2 + z^2\rangle$ | lateral straggling $\sqrt{A/2}$ |

The term $(u + v)R$ describes the loss of depth by nuclear scattering, which makes the projected range shorter
than the path length.

**Nuclear stopping** uses the low-energy formula of [2.4](02-physics.md#24-nuclear-stopping) also above
$\varepsilon = 30$. For 100 MeV H → Si this gives $2.241 \times 10^{-6}$ instead of $2.217 \times 10^{-6}$ MeV/(mg/cm²), +1.08 %.

## 4.4 Units

The cross section per atom in eV·Å² is multiplied by:

| Unit | Name | Factor |
|---:|---|---|
| 1 | eV/Å | $N_1 = 0.6022\rho/\langle M_2\rangle$ |
| 2 | keV/µm | $10N_1$ |
| 3 | MeV/mm | $10N_1$ |
| 4 | keV/(µg/cm²) | $0.060222/\langle M_2\rangle$ |
| 5 | MeV/(mg/cm²) | $0.060222/\langle M_2\rangle$ |
| 6 | keV/(mg/cm²) | $60.222/\langle M_2\rangle$ |
| 7 | eV/(10¹⁵ atoms/cm²) | 0.1 |
| 8 | L.S.S. reduced units | $0.1(M_1 + \langle M_2\rangle)(Z_1^{0.6667} + \langle Z_2\rangle^{0.6667})^{0.5}/(8.462Z_1\langle Z_2\rangle M_1)$ |

A table ends with the factors to the other units.

## 4.5 List mode

List mode prints electronic and nuclear stopping for each energy, without ranges.

- Nuclear stopping uses pair coefficients from `SNUC03.dat` and changes to $\ln\varepsilon/(2\varepsilon)$ above $\varepsilon = 30$.
- **Compound correction discrepancy.** If $C$ is neither 0 nor 1 and $E < 10000$ keV, the correction is applied
  a second time, with the H value $x_0 = 7$ for every ion. Table mode applies it once, with $x_0 = 7$ or 4.

Extra factor for H ions with $C = 0.9457121$:

| $E$ (keV) | Extra factor |
|---:|---:|
| 10 | 0.94572 |
| 1000 | 0.95992 |
| 5000 | 1.00000 |

The same input therefore gives different electronic stopping in the two modes.

## 4.6 Reversed energy steps (Session 09, U08)

The step width is taken from the exact grid, but the program compares the **accumulated** energy with E-Max.
Each of the 50 additions per interval is rounded. The sum can end slightly below E-Max:

| E-Max (eV) | Accumulated energy (eV) |
|---:|---|
| 7 | 6.999999999999894 |
| 10 | 9.999999999999831 |
| 25 | 24.99999999999969 |
| 100 | 99.99999999999977 |

The program then does not stop. It takes the next grid energies above E-Max and limits them to E-Max, so
each following step width is zero or negative and the energy runs **backwards**. End of the H → Si table with E-Max = 10 eV:

```text
8.99999 eV    2.333E+00  1.031E+00       6 A        11 A         8 A
9.99999 eV    2.460E+00  1.076E+00       6 A        12 A         8 A
9.99999 eV    2.460E+00  1.076E+00       6 A        12 A         8 A     width 0
8.99999 eV    2.333E+00  1.031E+00       6 A        11 A         8 A     width < 0
6.99999 eV    ...
```

The original never closes its file. `srim-rs` returns `NonTermination` and the complete 512-byte
blocks that reached disk. For K → Mg/I (`sr098`, seed `20261224`) that is 9,216 bytes, ending
partway through a row. The forward He → Tm regression ends normally at 31,473 keV.

- **Verified against the original:** H → Si with E-Max 7, 10 and 25 eV, and a compound with 100 eV.
- **Prediction of `srim-rs`, not compared with the original:** of the whole-number values from 1 to 1000 keV,
  those from 1 to 32 keV fall short and those from 33 keV do not.

## 4.7 Overflow at high energy

Session 10 ran H → Au in list mode at 1 GeV and 8 GeV (`HAu8G`). The original stops with **run-time error 6
(Overflow)** and leaves a file of 0 bytes.

Cause: the correction of [2.6](02-physics.md#26-phase-and-compound-correction) evaluates
$\exp(1.48(\sqrt{E/25} - x_0))$ even if $g = 1$. A Double overflows when the exponent exceeds 709.78. For 8 GeV H
(1.008 u) the exponent is 823.5.

| Ion | Limit |
|---|---|
| H, $x_0 = 7$ | 5.92 GeV/u; in `srim-rs` 5.96 GeV works and 5.97 GeV fails |
| others, $x_0 = 4$ | 5.85 GeV/u |

TRIM limits the exponent to 700 and is not affected.

## 4.8 Other run-time errors

| Error | Cause | Verified case |
|---|---|---|
| 5, Invalid procedure call | square root of a negative straggling variance | Au → H₂O, 0.001–5000 keV, $C = 0.92$ |
| 9, Subscript out of range | E-Max below the entry energy 1.1 eV | `entry_below` |

The timing of error 5 matters. If $A < 0$ while $M-A-R^2 \ge 0$ on a nonterminal row, `Sqr(A/2)`
fails. Before the first row this stops the calculation. The SRModule header enables `On Error Resume Next`
(`0x40ac70`), so later failures leave the preceding lateral straggling in the output column.
This is how `sr098` reaches the reversed steps. The GUI calculation has no such handler.
