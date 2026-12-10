# ArchOS — 건축 실무를 위한 로컬 오픈소스 작업대

**ArchOS는 건축사사무소의 내역서(BOQ)와 계획안 변경을 내 컴퓨터 안에서 검산·비교하는 Rust 앱입니다.** 갑지와 을지 합계가 맞는지, 지난 판과 무엇이 달라졌는지, 공사원가계산서가 맞게 다시 계산됐는지를 사람이 손으로 대조하는 일을 줄이려고 만들고 있습니다.

> 초기 개발 중인 실험 프로젝트입니다. 정식 도면 반영이나 인허가 판단을 대신하지 않습니다.

**English:** ArchOS is a local-first Rust workbench for architecture offices. It checks bills of quantities (BOQ) with exact decimal arithmetic, rolls up multi-sheet cost workbooks, and shows what changed between plan revisions, all on your own machine. Early-stage and experimental.

## 무엇을 하나요

| 기능 | 설명 |
|---|---|
| 내역서 검산 | 엑셀 내역서의 합계를 부동소수점 없이 정확한 10진수로 다시 계산해 어긋난 칸을 찾습니다 |
| 갑지↔을지 롤업 | 여러 시트로 된 내역서를 공종별로 맞대 보고 공사원가계산서까지 이어 계산합니다 |
| 판 비교 | 두 판의 내역서를 비교해 바뀐 항목을 변경 내역서 엑셀로 내보냅니다 |
| 도면 읽기 | CAD에서 내보낸 SVG 평면도를 안전하게 정리하고 실 면적을 계산합니다 |
| 브라우저 실행 | 핵심 계산을 WebAssembly로도 빌드해, 브라우저에서 돌려도 네이티브와 같은 결과를 내도록 맞춥니다 |

## 개인정보와 보안

- 웹 화면은 `127.0.0.1`에서만 열립니다. 외부 CDN이나 글꼴을 불러오지 않습니다.
- 모든 크레이트에서 `unsafe` 코드를 금지합니다(`unsafe_code = "forbid"`).

## 실행

Rust 1.89 이상(edition 2024)이 필요합니다.

```
cargo run --release -p arch_web -- --port 8770
```

그다음 브라우저에서 `http://127.0.0.1:8770/`을 엽니다.

시험:

```
cargo test --workspace
```

WebAssembly 빌드와 네이티브·WASM 결과 대조(Windows PowerShell):

```
.\scripts\build_wasm.ps1
```

## 폴더

- `crates/arch_web` — 로컬 웹 서버와 화면
- `crates/arch_boq` — 내역서 검산·롤업·판 비교
- `crates/arch_reality` — SVG 도면 정리와 면적 계산
- `crates/arch_pdf_boq` — PDF 내역서 읽기
- `crates/arch_evidence` — 결과 묶음의 해시 증빙
- `crates/estimate_*`, `crates/xlsx_*` — 내역서 시트 해석과 XLSX 읽기
- `crates/pydecimal`, `crates/pytext` — 원래 파이썬 구현과 같은 결과를 내는 10진수·글 처리
- `crates/parity`, `parity/` — 원래 파이썬 참조 코드와 결과를 바이트 단위로 견주는 틀(파이썬 참조 코드는 이 저장소에 없습니다)
- `docs/spec` — 설계 문서

## 라이선스

`MIT OR Apache-2.0` 중 하나를 골라 쓸 수 있습니다. [`LICENSE-MIT`](LICENSE-MIT), [`LICENSE-APACHE`](LICENSE-APACHE)를 보세요.
