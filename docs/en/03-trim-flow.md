# 3. TRIM calculation flow

Previous: [2. Physics](02-physics.md) · [Index](../README.md) · [한국어](../ko/03-trim-flow.md) · Next: [4. SR flow](04-sr-flow.md)

## 3.1 Function map

| Address | Function |
|---|---|
| `0x43ab70` | reads `TRIM.IN`, renumbers the mode |
| `0x44efc0` | minimum of $E_d$, $E_l$, $E_s$ (stop energy) |
| `0x44f8c0` | layer and pair constants |
| `0x4476e0` | electronic stopping tables; `0x4f2d50` loads `SCOEF03.DAT` |
| `0x433fd0` | main loop: ions, recoil stack |
| `0x449c10`, `0x449330` | `TRIM.DAT` row as ion, as PKA |
| `0x44ab60` | free flight; `0x44b330` shortens at a layer edge, `0x44b7a0` at surface and window |
| `0x45d4e0` | electronic loss with straggling |
| `0x45f7c0` | target element of a collision |
| `0x467600`, `0x45ce40` | MAGIC scattering, rotation of the direction |
| `0x44bae0` | Quick damage (NRT) |
| `0x441ff0` | recoil at the surface: sputtered or reflected |
| `0x457970`, `0x458b90`, `0x459140`, `0x459b70` | recoil stops, leaves its site, replaces an atom, stays at its site |
| `0x45f500` | depth bin |
| `0x469050` | random numbers |

## 3.2 The eight calculation modes

The first number of line 5 of `TRIM.IN`. The original renumbers 6, 7, 8 internally.

| Mode | Internal | Source | Damage | Ion flight | Stopping tables |
|---:|---:|---|---|---|---|
| 1 | 1 | beam | Quick | free flight | ion |
| 2 | 2 | beam | Full | free flight, always randomized | ion + target elements |
| 3 | 3 | beam | Full | $L_0$ (monolayer steps) | ion + target elements |
| 4 | 4 | `TRIM.DAT` ions | Quick | free flight | ion |
| 5 | 5 | `TRIM.DAT` ions | Full | free flight | ion + target elements |
| 6 | 7 | `TRIM.DAT` PKAs | Full | none | ion + target elements |
| 7 | 8 | `TRIM.DAT` ions | Full | $L_0$ | ion + target elements |
| 8 | 6 | `TRIM.DAT` PKAs | Quick | none | ion |

## 3.3 Setup

Every layer is treated as one mean atom for the ion's flight, straggling and Quick damage:

```text
c_j   = Stoich_j / sum                      <M2> = sum c_j M_j
<Z2>  = sum c_j Z_j, rounded to an integer after every element
N     = 0.6022 rho / <M2>                   L0 = N^(-1/3)        pmax0 = L0 / sqrt(pi)
a     = 0.8853 * 0.5292 / (Z1^0.23 + <Z2>^0.23)
eps/E = a <M2> / ((M1 + <M2>) Z1 <Z2> 14.4)
g     = 5 (1 + mu)^2 (eps/E) / (4 mu)       mu = M1/<M2>;  5 is T_min in eV
W_B   = 177 Z1 sqrt(N <Z2>)                 w_low = sqrt(38.4 N (Z1 + <Z2>)^(8/3) / (1000 M1))
```

Scattering uses constants of the actual element pair, with $e^2 = 14.41$ instead of 14.4.

**Stopping table.** 1000 energies from 1 eV to $E_0 + 1$ eV with constant logarithmic step, in eV/Å, for every
moving species and layer. Values between the points are interpolated linearly. An element that occurs in
any gas layer uses gas coefficients in all layers.

**Stop energy.** The code intends the minimum of $E_d$, $E_l$ and $E_s$, but the result is always 1 eV
(`0x44f61b`, [E1](06-errors-and-quirks.md#61-code-that-contradicts-its-purpose)).

## 3.4 One ion step

**(1) Free flight, `0x44ab60`.** Only collisions that can transfer at least $T_{\min} = 5$ eV are simulated:

$$x_e = \sqrt{\varepsilon g}, \qquad p_{\max} = \frac{a}{x_e + \sqrt{x_e} + 0.125 x_e^{0.1}}, \qquad L = \frac{1}{\pi p_{\max}^2 N}$$

For 2 MeV He → Si this gives $p_{\max} = 0.05156$ Å and $L = 2406$ Å. Exceptions:

- the first flight, taken while $E = E_0$ and $x < L_0$, has the length $L_0$; the next two are randomized;
- modes 3 and 7 always use $L_0$;
- a flight across a layer edge, out of the plot window or close to the surface is multiplied by random
  numbers until it fits;
- mode 2 always uses $\max(RL, L_0)$; the other modes only for the two flights after a shortening.

**(2) Electronic loss, `0x45d4e0`.**

$$\Delta E = L S_e(E) + \left(R - \tfrac{1}{2}\right) W \sqrt{L}$$

$W = w_{\text{low}}E$ up to $W_B$, and $W_Bf_{\text{rel}}$ above, with $f_{\text{rel}} = (1 - \beta^2/2)/(1 - \beta^2)$. Three
cutoffs apply:

| Cutoff | Rule |
|---|---|
| fluctuation | its magnitude may not exceed the mean loss |
| loss | may not exceed the present energy |
| remaining energy | at least 1 eV |

The uniform distribution has the variance 1/12, so $\sqrt{12 \cdot 4\pi}e^2 = 176.83$ reproduces Bohr straggling. SRIM uses 177.

**(3) Move.** $x < 0$: backscattered. $x$ beyond the target: transmitted.

**(4)–(6) Collision.** Element from the composition; $p = \sqrt{R/(\pi LN)}$; MAGIC gives $T$ and the angles.

**(7)–(9) Update.** New direction, $E \leftarrow E - T$, tallies along the path, then damage if the collision
lies inside the plot window.

An ion ends when it leaves the target or when $E \le 1$ eV.

**Order of random numbers** per collision: EXYZ record (1, if due), shortening (several, if needed),
randomized flight (1, if due), straggling (1), element (1), impact parameter (1), azimuth (1). The generator
`0x469050` is L'Ecuyer's combined generator of 1988 (multipliers 40014 and 40692). Seeds of 0 become 16381 and 12345.

## 3.5 Quick damage, `0x44bae0`

No recoil moves. For each PKA with $T \ge 1$ eV the damage energy and the expected number of displacements are calculated:

$$\varepsilon_d = 0.01\langle Z_2\rangle^{-7/3}T, \quad k = \frac{0.1334\langle Z_2\rangle^{2/3}}{\sqrt{\langle M_2\rangle}}, \quad T_d = \frac{T}{1 + k(\varepsilon_d + 0.4\varepsilon_d^{3/4} + 3.4\varepsilon_d^{1/6})}$$

| Condition | Displacements $\nu$ |
|---|---|
| $T_d < E_d$ | 0 |
| $E_d \le T_d < 2.5E_d$ | 1 |
| $T_d \ge 2.5E_d$ | $0.8T_d/(2E_d)$ |

- SRIM prints "Kinchin-Pease"; the formula with the efficiency 0.8 is NRT.
- Example: 10 keV PKA in Si gives $T_d = 6978$ eV and $\nu = 186.1$.
- $\nu$ is printed as "vacancies", because replacements are unknown in this mode.
- All of $\nu$ goes into the depth bin of the PKA. "By IONS" gets 1 and "by RECOILS" gets $\nu - 1$.

## 3.6 Full cascades

The stack loop is part of the main function `0x433fd0`: the PKA direction is set at `0x43503d` and later
recoils are rotated at `0x4377d5`. Stopping and replacement are the functions `0x457970` and `0x459140`.

```text
cascade(T, j)
  save the random-number state                              (modes 1-3)
  slot 1 = PKA; if T > Ed: displacement +1, vacancy +1, energy T - El
  RECOILLOOP: move L0; leave / reflect / sputter; electronic loss; collide
              slot s+1 = the moving atom, slot s = the atom that was hit, s = s + 1
              repeat while E >= 1 eV
  NEXTRECOIL: s = s - 1; stop at s = 0
              E < Ed and x > 9 R L0  ->  stays, energy to phonons
              E >= Ed                ->  displacement +1, vacancy +1, E - El if x > 2 L0
  restore the random-number state                           (modes 1-3)
```

| Event | Rule |
|---|---|
| displacement | PKA $T > E_d$; later recoils $E \ge E_d$ |
| replacement | the moving atom falls below 1 eV after giving an atom of the same element more than $E_d$ |
| vacancy | displacement − replacement |
| sputtering | $E\cos^2\alpha \ge E_s$ at the surface; the listed energy is not reduced by $E_s$ |
| surface reflection | $E\cos^2\alpha < E_s$; the atom restarts at $x = 10^{-4}$ Å |

**Random-number rewind.** In modes 1–3 the generator returns to its state before the cascade, so the ion's next
flight reuses the numbers of the cascade. Ion paths are therefore independent of how many numbers a cascade used.
Modes 4–8 do not rewind.

**Single-precision stack.** The recoil stack holds Singles. In `C_Ne5keV_Si_thin` this moves 10.7 eV between two
bins: an atom at $x = 53.400001525878906$ Å belongs to bin 90 in Single and to bin 89 in Double arithmetic.

## 3.7 `TRIM.DAT`

Ten header lines, then one row per particle: a six-character label and eight fields
($Z$, $E$ in eV, $x$, $y$, $z$ in Å, $\cos X$, $\cos Y$, $\cos Z$).

### Ion rows, `0x449c10` (modes 4, 5, 7)

- $Z$ is ignored; the ion is the one in `TRIM.IN`.
- $y = 0$ or $z = 0$ is replaced by $R\cos Y L_0$ or $R\cos Z L_0$.
- A row with $E > E_0$ or $x$ beyond the target is skipped with a message box.
- The number of ions is the number of accepted rows, not the number in `TRIM.IN`.

### PKA rows, `0x449330` (modes 6, 8)

$T$ is the energy of the row and the direction is used without rotation. $T < 1$ eV goes to phonons. The plot window is not tested.

**Five skip conditions.** An illegal row is reported and the reader calls itself for the next row:

| # | Condition |
|---:|---|
| 1 | $Z$ is not a target element |
| 2 | $E < 0$ |
| 3 | $E > E_0$ |
| 4 | $x < 0$ |
| 5 | $x$ deeper than the target |

**End of file inside the recursion.** The inner call that reaches the end closes the file; the `EOF` test of an
outer call then fails. The result depends on where the illegal rows are (native runs, same in modes 6 and 8):

| Rows | Result |
|---|---|
| illegal rows followed by at least two legal ones | skipped, run completes |
| illegal row followed by exactly one legal, last row | error 52 (Bad file name or number) |
| two illegal rows at the end | error 52 |
| one illegal last row, conditions 2–5 | **not skipped**: the row is calculated, no error |
| one illegal last row, condition 1 | error 9 (Subscript out of range) |

**`#NULL#` in each of the eight fields** (comma-separated row in the middle of the file):

| Field | Mode 8 (Quick) | Mode 6 (Full) |
|---|---|---|
| $Z$ | treated as unknown element, skipped¹ | same¹ |
| $E$ | no error | no error |
| $x$, $y$, $z$, $\cos X$ | error 94 (Invalid use of Null) | error 94 |
| $\cos Y$, $\cos Z$ | no error, not needed by Quick damage | error 94 |

¹ The tested file had one row after it and therefore ended with error 52. As last row it gives error 9.

In a blank-separated row `#NULL#` is not recognized as Null: the token runs to the end of the line and usually
ends in error 13 (Type mismatch). These rules come from 206 native runs of Session 10, 103 for each PKA mode.

## 3.8 Narrow plot depths

`Xmin` and `Xmax` look like display settings, but they enter the calculation:

| Effect | Rule |
|---|---|
| bin width | $(X_{\max} - X_{\min})/100$ for all depth tables |
| damage | Quick and Full damage of an ion collision only if $X_{\min} \le x \le X_{\max}$ |
| tallies | energy deposited outside the window is dropped; paths contribute their inside part |
| flight | flights that would leave the window are shortened with random numbers, which changes the ion paths |
| exception | later recoils of a cascade that stop outside are still added to the [3D recoil grid](05-outputs-and-3d.md#55-recoils-outside-the-window) |

Consequence: vacancies per ion and sputtering refer to cascades started inside the window. A window that
does not include the surface suppresses the sputtering caused by collisions near the surface.

Session 10 compared six windows with the original (modes 1, 2 and 3; for example 500–2500 Å and
700–900 Å across a SiO₂/Si interface); all files agree.

## 3.9 Checkpoint and resume

`SRIM Restore/` holds 18 files ([list](05-outputs-and-3d.md#53-srim-restore)). They are written at the end and at each
autosave; the interval is limited to 32000 ions.

- A resumed run can differ from an uninterrupted one: `TDATA.sav` stores rounded sums, and VB reads them back with other types.
- `TRIM.DAT` is not stored and must be supplied again. After the last row an ion run calculates one more ion
  from the saved state; a PKA run ends with error 9 and leaves partial files.
- The `EXYZ` setting is not stored. The detail level of `COLLISON.txt` returns to 1.
- Event files are continued by appending.
