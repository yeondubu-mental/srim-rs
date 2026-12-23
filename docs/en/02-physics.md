# 2. Physics: potential, scattering, stopping

Previous: [1. Overview](01-overview.md) · [Index](../README.md) · [한국어](../ko/02-physics.md) · Next: [3. TRIM flow](03-trim-flow.md)

## 2.1 Binary collision approximation

TRIM follows one moving atom at a time. It collides with one target atom at a time and flies straight in
between, losing energy only to electrons. The target is amorphous: the position of the next partner is
random, and no crystal structure exists.

| Symbol | Meaning |
|---|---|
| $S = -dE/dx$ | stopping power, eV/Å |
| $S/N$ | stopping cross section per atom; 1 eV/(10¹⁵ atoms/cm²) = 10 eV·Å² |
| $T = \gamma E \sin^2(\Theta/2)$ | energy given to the target atom |
| $\gamma = 4M_1M_2/(M_1+M_2)^2$ | largest transferable fraction |
| $\Theta$ | scattering angle in the center-of-mass system |

Damage terms are used as SRIM defines them: **displacement = vacancy + replacement**.

## 2.2 ZBL universal potential

$$V(r) = \frac{Z_1 Z_2 e^2}{r} \Phi\left(\frac{r}{a}\right), \qquad a = \frac{0.8853 a_0}{Z_1^{0.23} + Z_2^{0.23}}, \qquad a_0 = 0.5292\ \text{Å}$$

$$\Phi(x) = 0.18175 e^{-3.1998x} + 0.50986 e^{-0.94229x} + 0.28022 e^{-0.4029x} + 0.02817 e^{-0.20162x}$$

![Screening functions](../figures/screening_functions.png)

![He–Si potential](../figures/potential_He_Si.png)

- He–Si: $a = 0.1558$ Å. $\Phi$ is 0.8928 at $0.1a$, 0.4164 at $a$ and 0.03002 at 1 Å.
- Compared with 3299 pair potentials calculated individually, the largest error of a pair (where $\Phi > 0.05$)
  has a median of 4.7 %; 90 % of the pairs stay within 10.3 %.
- The package contains pair coefficients (`POTCOEF03.DAT`), but no calculation uses them.

The reduced variables make all pairs one problem:

$$\varepsilon = \frac{a M_2 E}{Z_1 Z_2 e^2 (M_1 + M_2)}, \qquad B = \frac{p}{a}, \qquad x = \frac{r}{a}$$

Whether a collision is Rutherford-like depends on $B$, not on $\varepsilon$ alone. For 2 MeV He → Si
($\varepsilon = 676$) the transferred energy relative to Rutherford is 0.997 at $B = 0.01$, 0.78 at $B = 0.3$ and
0.37 at $B = 1$.

## 2.3 MAGIC scattering, `0x467600`

The exact angle needs the distance of closest approach $x_0$ and a singular integral:

$$\Theta = \pi - 2B \int_{x_0}^{\infty} \frac{dx}{x^2 \sqrt{1 - \Phi(x)/(x\varepsilon) - B^2/x^2}}$$

MAGIC replaces the path near the apex by its circle of curvature with radius $\rho$ and a fitted correction $\Delta$:

![MAGIC geometry](../figures/orbit_magic_geometry.png)

$$\cos\frac{\Theta}{2} = \frac{B + \rho + \Delta}{x_0 + \rho}, \qquad \rho = \frac{2(\varepsilon - V(x_0))}{-V'(x_0)}, \qquad V(x) = \frac{\Phi(x)}{x}$$

$$\Delta = (x_0 - B)\frac{A G}{G + 1}, \quad A = 2\varepsilon\left(1 + \frac{C_1}{\sqrt{\varepsilon}}\right)B^{\beta}, \quad \beta = \frac{C_2 + \sqrt{\varepsilon}}{C_3 + \sqrt{\varepsilon}}, \quad G = \frac{(\sqrt{1 + A^2} - A)(C_4 + \varepsilon)}{C_5 + \varepsilon}$$

| $C_1$ | $C_2$ | $C_3$ | $C_4$ | $C_5$ |
|---:|---:|---:|---:|---:|
| 0.99229 | 0.011615 | 0.0071222 | 9.3066 | 14.813 |

Procedure for $\varepsilon \le 10$:

1. Start at $x = B$, or at $-2.7\ln(\varepsilon B)$ if that is larger (applied twice).
2. Newton iteration until the relative change is below $3 \times 10^{-4}$, at most 14 times.
3. Curvature from $V$ and $V'$ at the $x$ **before** the last Newton update.
4. $\cos(\Theta/2)$, then $T = \gamma E \sin^2(\Theta/2)$.

Example $\varepsilon = 1$, $B = 1$ (2.96 keV He → Si): $x_0 = 1.19831$, $\rho = 3.058$, $\Delta = 0.0589$,
$\Theta = 29.41°$. The exact integral gives 28.96°.

**Closed form for $\varepsilon > 10$.** No iteration is done:

$$\sin^2\frac{\Theta}{2} = \frac{1}{1 + (1 + B + B^2)(2\varepsilon B)^2}$$

With the bracket equal to 1 this is Rutherford scattering. The literature source of the bracket is not known.

### Accuracy

![Angle against impact parameter](../figures/theta_vs_B.png)

![Error map](../figures/magic_error_map.png)

Grid: $\varepsilon = 10^{-3}$–$10^4$, $B = 10^{-3}$–$10$, points with exact $\sin^2(\Theta/2) \le 10^{-6}$ omitted.

| Relative error of $\sin^2(\Theta/2)$ | Value |
|---|---|
| median | 0.29 % |
| 95 % of the points within | 7.61 % |
| maximum | 84.9 % at $\varepsilon = 15.85$, $B = 3.888$ |
| region above 10 % | only $\varepsilon = 10$–$398$, $B = 0.744$–$4.92$, where $\sin^2(\Theta/2) \le 1.59 \times 10^{-5}$ |
| mean transferred energy per collision in TRIM's sampled range | −3.4 to +1.7 % |

The large relative errors therefore belong to collisions that transfer almost no energy.

### Laboratory angles

With $\mu = M_1/M_2$: ion $\tan\psi = \sin\Theta/(\cos\Theta + \mu)$, recoil $\psi_r = (\pi - \Theta)/2$, azimuth
$\phi = 2\pi R$ for the ion and $\phi - \pi$ for the recoil.

## 2.4 Nuclear stopping

$$\frac{S_n}{N} = \frac{\pi a^2 \gamma E}{\varepsilon} s_n(\varepsilon)$$

$$s_n = \frac{\ln(1 + 1.1383\varepsilon)}{2(\varepsilon + 0.01321\varepsilon^{0.21226} + 0.19593\varepsilon^{0.5})} \quad (\varepsilon \le 30), \qquad s_n = \frac{\ln\varepsilon}{2\varepsilon} \quad (\varepsilon > 30)$$

| Place | What it does |
|---|---|
| TRIM | does not use $s_n$; nuclear loss is the sum of the simulated collisions |
| SR table mode | uses the first formula at **all** $\varepsilon$, with 0.19594 |
| SR list mode | pair coefficients from `SNUC03.dat` (4278 pairs), and $\ln\varepsilon/(2\varepsilon)$ above 30 |
| `SRIM Tools/STOP.BAS` | both formulas, 0.19593 |

## 2.5 Electronic stopping and `SCOEF03.DAT`

The file has 92 rows (row = $Z$), each with a symbol, a name and 93 numbers. Column $k$ is the $k$-th number.

| Column | Contents | Used for |
|---|---|---|
| 1 | $Z$ | – |
| 2, 3 | mass number and mass of the most abundant isotope | – |
| 4 | natural atomic weight | mass percent in the SR output |
| 5, 6 | solid density in g/cm³ and atoms/cm³ | – (GUI default) |
| 7 | Fermi velocity | – (display) |
| 8 | heat of sublimation, eV | – (GUI default of $E_s$) |
| 9, 10 | gas density, gas atom density | – |
| 11–20 | H-ion coefficients $C_1$–$C_{10}$, element as **target** | H ions |
| 21–30 | He-ion coefficients, target | He ions and all heavy ions |
| 31–40 | Li-ion coefficients, target | Li ions |
| 41–53 | $F_1$, 13 terms, element as **ion** | heavy ions |
| 54–66 | $F_2$, 13 terms, target | heavy ions |
| 67 | mean excitation energy $I$, solid | Bethe |
| 68, 69 | $I$, gas: for H ions, for other ions | Bethe |
| 70–80 | shell correction, polynomial of degree 10 in $\ln E$ | Bethe |
| 81–88 | solid-state correction $X$, degree 7 (0 for gas) | Bethe |
| 89–93 | extension above 30 MeV/u, element as ion | heavy ions |

Below, $E$ is in keV/u. `0x4ee710` selects the function by $Z_1$: H `0x4ef7d0`, He `0x4eff80`, Li `0x4f0760`,
heavier `0x4f1da0`, Bethe–Bloch `0x4f0f20`.

**H, He, Li**

$$S_L = C_1E^{C_2} + C_3E^{C_4} + C_9E^{0.5}, \qquad S_H = \frac{C_5}{E^{C_6}}\left[\ln\left(\frac{C_7}{E} + C_8E\right) + \frac{C_{10}}{E^{0.2}}\right], \qquad S = \frac{S_LS_H}{S_L + S_H}$$

- $E < 2$: scaled with $\sqrt{E/2}$.
- $E > 1.2E_{\lim}$: Bethe–Bloch; linear interpolation between $E_{\lim}$ and $1.2E_{\lim}$. $E_{\lim}$ is 1000 for H, 2000 for He and Li.

**Bethe–Bloch**

$$\frac{S}{N} = \frac{4\pi r_e^2 m_ec^2 Z_1^2 Z_2}{\beta^2}\left[\ln\frac{2m_ec^2\beta^2}{(1 - \beta^2)I} - \beta^2 - C_{\text{shell}} - X + L_1 + L_2\right]$$

$L_1$ is the Barkas term (different for gas and solid) and $L_2$ the Bloch term. The prefactor in the code is 1/1961.16.

**Heavy ions, $Z_1 > 3$** scale the He value at the same velocity:

$$\frac{S}{N} = \frac{S_{He}(E)}{N} \cdot \frac{Z_1^2}{4} \cdot F_1(\ln E; Z_1) \cdot F_2(\ln E; Z_2)$$

Above 30 MeV/u the value continues with the Bethe ratio and columns 89–93. Above $10^7$ keV/u the stopping is 0.

## 2.6 Phase and compound correction

An element used in a phase other than its natural one gets a factor $s$: 0.92 for a natural gas taken as solid,
1/0.92 for a natural solid taken as gas, 1 for noble gases. With the compound correction $C$ of the input,
$g = sC$ and

$$S \leftarrow S\left[1 + \frac{g - 1}{1 + \exp(1.48(\sqrt{E/25} - x_0))}\right], \qquad x_0 = 7\ \text{(H)},\ 4\ \text{(others)}$$

Half of the correction remains at 1225 keV/u for H and 400 keV/u for other ions.

- A compound is the atom-fraction sum of its elements (**Bragg's rule**); $C$ corrects for bonding, up to
  about 20 % in light compounds.
- TRIM limits the exponent to 700 and the denominator to $10^6$. `SRModule` does not, which causes the
  [Overflow at high energy](04-sr-flow.md#47-overflow-at-high-energy).
- SR list mode applies $C$ [a second time](04-sr-flow.md#45-list-mode).
