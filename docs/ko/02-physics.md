# 2. 물리: 퍼텐셜, 산란, 저지능

이전: [1. 개요](01-overview.md) · [목차](../README.md) · [English](../en/02-physics.md) · 다음: [3. TRIM 흐름](03-trim-flow.md)

## 2.1 이체 충돌 근사 (BCA)

TRIM은 움직이는 원자를 한 번에 하나씩 따라간다. 충돌 상대도 한 번에 하나이고, 충돌 사이에는 직선으로 날며 전자에만 에너지를 잃는다.
표적은 비정질로 본다. 다음 충돌 상대의 위치를 난수로 정하며 결정 구조는 없다.

| 기호 | 뜻 |
|---|---|
| $S = -dE/dx$ | stopping power, eV/Å |
| $S/N$ | 원자당 저지 단면적. 1 eV/(10¹⁵ atoms/cm²) = 10 eV·Å² |
| $T = \gamma E \sin^2(\Theta/2)$ | 표적 원자에 준 에너지 |
| $\gamma = 4M_1M_2/(M_1+M_2)^2$ | 전달할 수 있는 최대 비율 |
| $\Theta$ | 질량 중심계 산란각 |

손상 용어는 SRIM의 정의를 따른다. **displacement = vacancy + replacement**다.

## 2.2 ZBL 범용 퍼텐셜

$$V(r) = \frac{Z_1 Z_2 e^2}{r} \Phi\left(\frac{r}{a}\right), \qquad a = \frac{0.8853 a_0}{Z_1^{0.23} + Z_2^{0.23}}, \qquad a_0 = 0.5292\ \text{Å}$$

$$\Phi(x) = 0.18175 e^{-3.1998x} + 0.50986 e^{-0.94229x} + 0.28022 e^{-0.4029x} + 0.02817 e^{-0.20162x}$$

![차폐 함수](../figures/screening_functions.png)

![He–Si 퍼텐셜](../figures/potential_He_Si.png)

- He–Si는 $a = 0.1558$ Å다. $\Phi$ 값은 $0.1a$에서 0.8928, $a$에서 0.4164, 1 Å에서 0.03002다.
- 원소 쌍 3299개를 따로 계산한 퍼텐셜과 비교하면, 쌍마다 최대 오차($\Phi > 0.05$ 구간)의 중앙값은 4.7%이고 90%의 쌍이 10.3% 이내다.
- 패키지에는 원소 쌍별 계수(`POTCOEF03.DAT`)도 있지만 어떤 계산에도 쓰이지 않는다.

환산 변수를 쓰면 모든 원소 쌍이 한 문제가 된다.

$$\varepsilon = \frac{a M_2 E}{Z_1 Z_2 e^2 (M_1 + M_2)}, \qquad B = \frac{p}{a}, \qquad x = \frac{r}{a}$$

러더퍼드 산란에 가까운지는 $\varepsilon$만으로 정해지지 않고 $B$에 달려 있다. 2 MeV He → Si($\varepsilon = 676$)에서 전달 에너지는
러더퍼드 값의 0.997배($B = 0.01$), 0.78배($B = 0.3$), 0.37배($B = 1$)다.

## 2.3 MAGIC 산란, `0x467600`

정확한 각을 구하려면 최근접 거리 $x_0$을 찾고 특이점이 있는 적분을 해야 한다.

$$\Theta = \pi - 2B \int_{x_0}^{\infty} \frac{dx}{x^2 \sqrt{1 - \Phi(x)/(x\varepsilon) - B^2/x^2}}$$

MAGIC은 꼭짓점 근처의 궤도를 반지름 $\rho$인 곡률원으로 바꾸고, 맞춤 보정 $\Delta$를 더한다.

![MAGIC 기하](../figures/orbit_magic_geometry.png)

$$\cos\frac{\Theta}{2} = \frac{B + \rho + \Delta}{x_0 + \rho}, \qquad \rho = \frac{2(\varepsilon - V(x_0))}{-V'(x_0)}, \qquad V(x) = \frac{\Phi(x)}{x}$$

$$\Delta = (x_0 - B)\frac{A G}{G + 1}, \quad A = 2\varepsilon\left(1 + \frac{C_1}{\sqrt{\varepsilon}}\right)B^{\beta}, \quad \beta = \frac{C_2 + \sqrt{\varepsilon}}{C_3 + \sqrt{\varepsilon}}, \quad G = \frac{(\sqrt{1 + A^2} - A)(C_4 + \varepsilon)}{C_5 + \varepsilon}$$

| $C_1$ | $C_2$ | $C_3$ | $C_4$ | $C_5$ |
|---:|---:|---:|---:|---:|
| 0.99229 | 0.011615 | 0.0071222 | 9.3066 | 14.813 |

$\varepsilon \le 10$일 때의 계산 순서:

1. $x = B$에서 시작한다. $-2.7\ln(\varepsilon B)$가 더 크면 그 값을 쓴다(두 번 적용).
2. 상대 변화가 $3 \times 10^{-4}$보다 작아질 때까지 뉴턴법을 최대 14번 반복한다.
3. 마지막 뉴턴 갱신 **직전**의 $x$에서 구한 $V$와 $V'$으로 곡률을 구한다.
4. $\cos(\Theta/2)$를 구하고 $T = \gamma E \sin^2(\Theta/2)$를 계산한다.

예: $\varepsilon = 1$, $B = 1$(2.96 keV He → Si)이면 $x_0 = 1.19831$, $\rho = 3.058$, $\Delta = 0.0589$,
$\Theta = 29.41°$다. 정확한 적분은 28.96°다.

**$\varepsilon > 10$의 닫힌 식.** 반복 계산을 하지 않는다.

$$\sin^2\frac{\Theta}{2} = \frac{1}{1 + (1 + B + B^2)(2\varepsilon B)^2}$$

괄호를 1로 두면 러더퍼드 산란이다. 이 괄호 항의 문헌 출처는 찾지 못했다.

### 정확도

![충격 매개변수에 따른 산란각](../figures/theta_vs_B.png)

![오차 지도](../figures/magic_error_map.png)

격자는 $\varepsilon = 10^{-3}$–$10^4$, $B = 10^{-3}$–$10$이고, 정확한 $\sin^2(\Theta/2) \le 10^{-6}$인 점은 뺐다.

| $\sin^2(\Theta/2)$의 상대 오차 | 값 |
|---|---|
| 중앙값 | 0.29% |
| 95%의 점이 드는 범위 | 7.61% |
| 최댓값 | $\varepsilon = 15.85$, $B = 3.888$에서 84.9% |
| 10%를 넘는 영역 | $\varepsilon = 10$–$398$, $B = 0.744$–$4.92$뿐이고, 여기서 $\sin^2(\Theta/2) \le 1.59 \times 10^{-5}$ |
| TRIM이 뽑는 범위에서 충돌당 평균 전달 에너지 | −3.4 ~ +1.7% |

상대 오차가 큰 곳은 에너지를 거의 전달하지 않는 충돌이다.

### 실험실계 각

$\mu = M_1/M_2$일 때 이온은 $\tan\psi = \sin\Theta/(\cos\Theta + \mu)$, recoil은 $\psi_r = (\pi - \Theta)/2$다. 방위각은 이온이
$\phi = 2\pi R$, recoil이 $\phi - \pi$다.

## 2.4 핵 저지

$$\frac{S_n}{N} = \frac{\pi a^2 \gamma E}{\varepsilon} s_n(\varepsilon)$$

$$s_n = \frac{\ln(1 + 1.1383\varepsilon)}{2(\varepsilon + 0.01321\varepsilon^{0.21226} + 0.19593\varepsilon^{0.5})} \quad (\varepsilon \le 30), \qquad s_n = \frac{\ln\varepsilon}{2\varepsilon} \quad (\varepsilon > 30)$$

| 쓰는 곳 | 실제 계산 |
|---|---|
| TRIM | $s_n$을 쓰지 않는다. 계산한 충돌을 모두 더한 값이 곧 핵 손실이다 |
| SR 표 모드 | **모든** $\varepsilon$에 첫 번째 식을 쓰고 계수는 0.19594다 |
| SR 목록 모드 | `SNUC03.dat`의 원소 쌍별 계수(4278쌍)를 쓰고, 30보다 크면 $\ln\varepsilon/(2\varepsilon)$를 쓴다 |
| `SRIM Tools/STOP.BAS` | 두 식을 모두 쓰고 계수는 0.19593이다 |

## 2.5 전자 저지와 `SCOEF03.DAT`

파일은 92행이고 행 번호가 $Z$다. 한 행에 기호, 이름, 숫자 93개가 있다. 열 $k$는 $k$번째 숫자다.

| 열 | 내용 | 쓰는 곳 |
|---|---|---|
| 1 | $Z$ | – |
| 2, 3 | 가장 흔한 동위원소의 질량수와 질량 | – |
| 4 | 자연 원자량 | SR 출력의 질량 % |
| 5, 6 | 고체 밀도, g/cm³와 atoms/cm³ | – (화면 기본값) |
| 7 | Fermi 속도 | – (화면 표시) |
| 8 | 승화열, eV | – ($E_s$의 화면 기본값) |
| 9, 10 | 기체 밀도, 기체 원자 밀도 | – |
| 11–20 | H 이온 계수 $C_1$–$C_{10}$, 이 원소가 **표적**일 때 | H 이온 |
| 21–30 | He 이온 계수, 표적 | He 이온과 모든 무거운 이온 |
| 31–40 | Li 이온 계수, 표적 | Li 이온 |
| 41–53 | $F_1$ 13항, 이 원소가 **이온**일 때 | 무거운 이온 |
| 54–66 | $F_2$ 13항, 표적 | 무거운 이온 |
| 67 | 평균 들뜸 에너지 $I$, 고체 | Bethe |
| 68, 69 | 기체의 $I$: H 이온용, 그 밖의 이온용 | Bethe |
| 70–80 | shell 보정, $\ln E$의 10차 다항식 | Bethe |
| 81–88 | 고체 보정 $X$, 7차 (기체는 0) | Bethe |
| 89–93 | 30 MeV/u 초과 연장 계수, 이온 | 무거운 이온 |

아래에서 $E$의 단위는 keV/u다. `0x4ee710`이 $Z_1$에 따라 함수를 고른다. H `0x4ef7d0`, He `0x4eff80`, Li `0x4f0760`,
더 무거운 이온 `0x4f1da0`, Bethe–Bloch `0x4f0f20`이다.

**H, He, Li**

$$S_L = C_1E^{C_2} + C_3E^{C_4} + C_9E^{0.5}, \qquad S_H = \frac{C_5}{E^{C_6}}\left[\ln\left(\frac{C_7}{E} + C_8E\right) + \frac{C_{10}}{E^{0.2}}\right], \qquad S = \frac{S_LS_H}{S_L + S_H}$$

- $E < 2$이면 $\sqrt{E/2}$를 곱한다.
- $E > 1.2E_{\lim}$이면 Bethe–Bloch를 쓰고, $E_{\lim}$과 $1.2E_{\lim}$ 사이는 직선으로 보간한다. $E_{\lim}$은 H 1000, He와 Li 2000이다.

**Bethe–Bloch**

$$\frac{S}{N} = \frac{4\pi r_e^2 m_ec^2 Z_1^2 Z_2}{\beta^2}\left[\ln\frac{2m_ec^2\beta^2}{(1 - \beta^2)I} - \beta^2 - C_{\text{shell}} - X + L_1 + L_2\right]$$

$L_1$은 Barkas 항(기체와 고체의 식이 다르다), $L_2$는 Bloch 항이다. 코드의 앞 상수는 1/1961.16이다.

**무거운 이온($Z_1 > 3$)** 은 같은 속도의 He 값을 늘려 쓴다.

$$\frac{S}{N} = \frac{S_{He}(E)}{N} \cdot \frac{Z_1^2}{4} \cdot F_1(\ln E; Z_1) \cdot F_2(\ln E; Z_2)$$

30 MeV/u보다 크면 Bethe 비율과 89–93열로 잇는다. $10^7$ keV/u보다 크면 stopping은 0이다.

## 2.6 상 보정과 화합물 보정

원소를 자연 상태와 다른 상으로 쓰면 계수 $s$를 곱한다. 자연 상태가 기체인 원소를 고체로 쓰면 0.92, 고체인 원소를 기체로 쓰면
1/0.92, 희유기체는 1이다. 입력의 화합물 보정 $C$와 합쳐 $g = sC$로 두면 다음과 같다.

$$S \leftarrow S\left[1 + \frac{g - 1}{1 + \exp(1.48(\sqrt{E/25} - x_0))}\right], \qquad x_0 = 7\ \text{(H)},\ 4\ \text{(그 외)}$$

보정이 절반으로 줄어드는 에너지는 H가 1225 keV/u, 그 외가 400 keV/u다.

- 화합물은 구성 원소 값을 원자 비율로 더한다(**Bragg 규칙**). $C$는 화학 결합의 영향을 고치며, 가벼운 화합물에서 최대 약 20%다.
- TRIM은 지수를 700, 분모를 $10^6$으로 제한한다. `SRModule`에는 이 제한이 없어
  [고에너지에서 Overflow](04-sr-flow.md#47-고에너지-overflow)가 난다.
- SR 목록 모드는 $C$를 [한 번 더](04-sr-flow.md#45-목록-모드) 곱한다.
