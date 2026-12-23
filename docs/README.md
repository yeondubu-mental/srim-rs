# SRIM-2013 dissection and Rust architecture · SRIM-2013 해부와 Rust 구조

How SRIM-2013 calculates, where it deviates from its own intention, and how `srim-rs` reproduces it byte for byte.

SRIM-2013이 실제로 어떻게 계산하는지, 어디서 의도와 어긋나는지, `srim-rs`가 이를 어떻게 바이트 단위로 재현하는지 설명한다.

| | English | 한국어 |
|---:|---|---|
| 1 | [Overview: SRIM-2013 end to end](en/01-overview.md) | [개요: SRIM-2013의 전체 흐름](ko/01-overview.md) |
| 2 | [Physics: potential, scattering, stopping](en/02-physics.md) | [물리: 퍼텐셜, 산란, 저지능](ko/02-physics.md) |
| 3 | [TRIM calculation flow](en/03-trim-flow.md) | [TRIM 계산 흐름](ko/03-trim-flow.md) |
| 4 | [SR calculation flow](en/04-sr-flow.md) | [SR 계산 흐름](ko/04-sr-flow.md) |
| 5 | [Output files and 3D grids](en/05-outputs-and-3d.md) | [출력 파일과 3D 격자](ko/05-outputs-and-3d.md) |
| 6 | [Errors and quirks](en/06-errors-and-quirks.md) | [오류와 특이 동작](ko/06-errors-and-quirks.md) |
| 7 | [Rust implementation and verification](en/07-rust-and-verification.md) | [Rust 구현과 검증](ko/07-rust-and-verification.md) |

## Interactive edition · 대화형 자료

- [Interactive site · 대화형 사이트](../site/index.html)
- [Presentation · 발표 자료](../site/presentation.html)

GitHub shows HTML files as source text; open them in a browser from a local copy.

GitHub에서는 HTML이 소스로 보이므로, 저장소를 내려받아 브라우저로 연다.

## Where to start · 찾아보기

| Question · 질문 | English | 한국어 |
|---|---|---|
| Which SRIM results need care? · 어떤 결과를 조심해야 하나 | [6.1](en/06-errors-and-quirks.md#61-code-that-contradicts-its-purpose) | [6.1](ko/06-errors-and-quirks.md#61-의도와-다르게-동작하는-코드) |
| Why is `Recoil-3D.txt` so large? · `Recoil-3D.txt` 값이 왜 이렇게 큰가 | [5.4](en/05-outputs-and-3d.md#recoil-3dtxt-is-not-normalized) | [5.4](ko/05-outputs-and-3d.md#recoil-3dtxt는-정규화되지-않는다) |
| Why does `TRIM.DAT` end in an error? · `TRIM.DAT`가 왜 오류로 끝나나 | [3.7](en/03-trim-flow.md#37-trimdat) | [3.7](ko/03-trim-flow.md#37-trimdat) |
| What has been compared with the original? · 무엇을 원본과 대조했나 | [7.5](en/07-rust-and-verification.md#75-verification) | [7.5](ko/07-rust-and-verification.md#75-검증) |

SRIM and TRIM are programs by J. F. Ziegler, J. P. Biersack and M. D. Ziegler. This project is independent and
non-commercial; see the [legal notice](../THIRD_PARTY_SRIM_LEGAL.txt).
