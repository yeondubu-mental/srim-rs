# 5. 출력 파일과 3D 격자

이전: [4. SR 흐름](04-sr-flow.md) · [목차](../README.md) · [English](../en/05-outputs-and-3d.md) · 다음: [6. 오류와 특이 동작](06-errors-and-quirks.md)

## 5.1 분포 파일

깊이 표는 모두 `Xmin`과 `Xmax` 사이를 나눈 100행이다.

- 첫 열은 칸의 **깊은 쪽 경계**에 0.01 Å을 더한 값이다. 칸 폭이 30 Å이면 첫 행은 30.01 Å(`300100.E-04`)다.
- 사건이 생기면 칸에 $1/\text{binw}$를 더한다. 출력할 때 합을 유효 이온 수로 나눈다.

$$N_{\text{eff}} = N_{\text{ion}} - \frac{E_{\text{last}}}{E_0}$$

$E_{\text{last}}$는 마지막 이온이 끝났을 때의 에너지다. 멈춘 이온이면 차이는 1 eV/$E_0$ 이하다. 표적을 벗어난 이온이면 차이가 보인다.
`C_Ne5keV_Si_thin`은 이온 2000개에 1999.16을 출력한다.

- `RANGE.txt`는 $10^8$을 곱하며 단위는 (atoms/cm³)/(atoms/cm²)다.

| 파일 | 내용 |
|---|---|
| `RANGE.txt` | 멈춘 이온. Full이면 원소별로 멈춘 recoil도. 평균 range, straggling, skewness, kurtosis |
| `LATERAL.txt` | 깊이 칸마다 옆 방향·반지름 방향의 평균과 퍼짐 |
| `IONIZ.txt` | 이온과 recoil의 전자 손실 |
| `PHONON.txt` | by ION: $T < E_d$인 전달과 남은 에너지. by RECOILS: 격자에 남긴 에너지 |
| `E2RECOIL.txt` | $T \ge E_d$로 전달한 에너지에서 displaced PKA마다 $E_l$을 뺀 값, 원소별 흡수 에너지 |
| `VACANCY.txt` | Quick: by IONS, by RECOILS. Full: knock-on과 원소별 vacancy, displacement와 replacement 총수 |
| `NOVAC.txt` | Full: replacement 충돌. Quick: 안내문만 |
| `TDATA.txt` | 계산 요약 |

## 5.2 사건 파일

| 파일 | 한 줄이 나타내는 것 |
|---|---|
| `RANGE_3D.txt` | 멈춘 이온: 번호, $x$, $y$, $z$ |
| `BACKSCAT.txt` | 후방 산란 이온, `TRIM.DAT` 형식 |
| `TRANSMIT.txt` | 투과 이온, `TRIM.DAT` 형식 |
| `SPUTTER.txt` | sputtering된 원자. 에너지에서 $E_s$를 빼지 않는다 |
| `TRIMOUT.txt` | 위 세 파일 가운데 켜 둔 파일의 모든 줄 |
| `COLLISON.txt` | 원자를 displacement시킨 이온 충돌. 옵션 2이면 cascade까지 |
| `EXYZ.txt` | 이온 에너지가 간격의 배수를 지난 순간 |

`RANGE_3D.txt`는 이온 목록이다. 5.4절의 격자 파일 `Range-3D.txt`와 다르다.

## 5.3 SRIM Restore

| 묶음 | 파일 |
|---|---|
| 깊이 표 (7) | `XRANGE.sav`, `VACANCY.sav`, `E2RECOIL.sav`, `IONIZ.SAV`, `PHONON.sav`, `NOVAC.sav`, `SPUTTER.sav` |
| 3D 격자 (6) | `Range3D.sav`, `Recoil3D.sav`, `Ioniz3D.sav`, `Phonon3D.sav`, `NoVac3D.sav`, `Vac3D.sav` |
| 옆 방향 (2) | `YZRANGE#.sav`, `YZRADIAL#.sav` |
| 저지능 (1) | `STOPPING.sav` |
| 상태, 입력 (2) | `TDATA.sav`, `TRIMIN.sav` |

처음 13개와 `STOPPING.sav`에는 VB Variant(형 표시와 값)가 들어 있다. 옆 방향 파일 두 개는 Double만 이어져 있다.
`TDATA.sav`와 `TRIMIN.sav`는 텍스트다.

## 5.4 `*-3D.txt` 파일 일곱 개 (Session 10, U27)

원본은 3D 그림 창이 자료를 요청할 때만 이 파일들을 쓴다. 분배 함수 `0x46a190`이 다섯 함수를 부른다.

| 선택값 | 함수 | 파일 | 칸의 값 |
|---:|---|---|---|
| 6 | `0x477080` | `Range-3D.txt` | `0x4fd974` × $10^8$ / $N_{\text{eff}}$ |
| 7 | `0x478090` | `Recoil-3D.txt` | `0x4fd978` × $10^8$, **나누지 않음** |
| 8 | `0x479070` | `Ioniz-3D.txt` | `0x4fd97c` / $N_{\text{eff}}$ |
| 9 | `0x47a050` | `Phonon-3D.txt` | `0x4fd980` / $N_{\text{eff}}$ |
| 10 | `0x47b030` | `Displace-3D.txt` | (`0x4fd988` + `0x4fd984`) / $N_{\text{eff}}$ |
| 10 | `0x47b030` | `Vacancy-3D.txt` | `0x4fd988` / $N_{\text{eff}}$ |
| 10 | `0x47b030` | `Replace-3D.txt` | `0x4fd984` / $N_{\text{eff}}$ |

`srim trim … --write-3d`를 쓰면 그림 창 없이 파일을 만든다.

### 구성

- 100행(깊이) × 100열(옆 방향)이다. 빔은 첫 행의 50번째 열로 들어온다.
- 깊이 서식은 `00000E+00`, 칸 서식은 `0000.00E+00`, 줄 끝은 CRLF다.
- `Range-3D.txt`와 `Recoil-3D.txt`를 빼면 이온과 recoil의 몫을 더한 값이다.
- 유효 이온 수가 20보다 작으면 이온화, phonon, 손상 파일에 통계가 부족하다는 안내가 붙는다.

제목 뒤에 오는 공통 머리말:

```text
 This is a special 3-D array of 100x100 values.
 These values can be used as input to other graphics software.
 ...
 Total Ions calculated =000040.00
 <단위 줄>
             Below is an array of 10,000 values of final RECOIL POSITIONS.
             The values form a 100x100 spatial array.
  TARGET     The depth values are in the first column, on the left.
  DEPTH      The grid of values are spaced at intervals of >>  0 nm <<
  (Ang)      The Beam enters the target at column #50 of the top row.
```

### 격자 간격

머리말의 간격은 처음 두 깊이(Å)로 `Int((depth2 + 0.1 - depth1)/10)`을 계산한 nm 값이다. `Int`가 소수를 버린다.

| 칸 폭 | 출력 |
|---:|---:|
| 30 Å | 3 nm |
| 7.5 Å | 0 nm |

정확한 위치는 이 줄이 아니라 깊이 열에서 읽어야 한다.

### `Recoil-3D.txt`는 정규화되지 않는다

단위 줄에는 "(Atoms/cm3)/(Atoms/cm2)"라고 적혀 있지만, 함수는 $10^8$을 곱할 뿐(`0x478db7`) $N_{\text{eff}}$로 나누지 않는다.
그래서 값이 이온 수에 비례해 커진다. 60 keV He를 60°로 SiO₂/Si/Al에 쏘고 창을 500–1250 Å으로 둔 계산에서 모든 칸을 더한 값이다.

| 이온 수 | `Recoil-3D.txt` | `Range-3D.txt` | `Vacancy-3D.txt` |
|---:|---:|---:|---:|
| 20 | 1.341 × 10¹⁰ | 2.00 × 10⁶ | 6.41 |
| 40 | 2.340 × 10¹⁰ | 1.33 × 10⁶ | 5.63 |
| 80 | 4.560 × 10¹⁰ | 2.00 × 10⁶ | 5.31 |

**쓰는 사람이 고치는 법:** 모든 칸을 머리말의 "Total Ions calculated"로 나눈다.

## 5.5 창 밖에서 멈춘 recoil

`0x458667`의 검사는 `RANGE.txt`용 배열에만 적용된다. 3D recoil 격자 `0x4fd978`에서는 다음과 같다.

| 원자 | 창 안에서 멈춤 | 창 밖에서 멈춤 |
|---|---|---|
| PKA 자신(스택의 첫 자리) | 센다 | 세지 않는다 |
| cascade의 후속 recoil | 센다 | **가장자리 칸에 더한다** (1행 또는 100행) |

`Recoil3D.sav`와 `Recoil-3D.txt`는 같은 배열을 쓰므로 둘 다 이 원자를 포함한다. 이어 계산한 뒤에도 같다. 위 예의 원자 수:

| 이온 수 | 3D 격자 | `RANGE.txt` | 1행: 3D / `RANGE` | 100행: 3D / `RANGE` |
|---:|---:|---:|---:|---:|
| 20 | 1006 | 998 | 21 / 18 | 10 / 5 |
| 40 | 1755 | 1747 | 22 / 19 | 11 / 6 |
| 80 | 3420 | 3294 | 27 / 22 | 167 / 46 |

따라서 `Recoil-3D.txt`의 첫 행이나 마지막 행에 보이는 봉우리는 좁은 창 때문에 생긴 허상일 수 있다. 창이 표적 전체를 덮으면
창 밖에서 멈추는 recoil이 없다.

5.4절과 5.5절의 표는 `srim-rs`로 계산했다. 이온 40개 사례는 파일 일곱 개가 모두 원본과 같다.
