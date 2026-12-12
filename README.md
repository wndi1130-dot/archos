# ArchOS — 건축 실무를 위한 로컬 오픈소스 작업대

**ArchOS는 건축사사무소에서 쓰는 두 엑셀 내역서를 비교하고, 달라진 금액과 PDF 도면 근거를 A4 한 장으로 정리하는 로컬 Rust 앱입니다.**

[1분 시연 영상](https://raw.githubusercontent.com/wndi1130-dot/archos/main/docs/demo/ArchOS-60s.mp4) · [발주처용 설명서 PDF](docs/demo/ArchOS_Glessner.pdf) · [시연 파일과 따라 하기](docs/demo/README.md)

[![공개 실측도로 따라가는 설계변경 검토](docs/demo/cover.jpg)](https://raw.githubusercontent.com/wndi1130-dot/archos/main/docs/demo/ArchOS-60s.mp4)

공개 실측도에 가상 공사 내역을 연결한 예시입니다. 총증액 312만 원 중 칸막이와 도장 102만 원을 확인하고, 검토 중인 210만 원은 따로 표시했습니다.

> 초기 개발 중인 실험 프로젝트입니다. 정식 도면 반영이나 인허가 판단을 대신하지 않습니다.

**English:** ArchOS is a local-first Rust workbench for architecture offices. It checks bills of quantities (BOQ) with exact decimal arithmetic, rolls up multi-sheet cost workbooks, and shows what changed between plan revisions, all on your own machine. Early-stage and experimental.

## 무엇을 하나요

| 기능 | 설명 |
|---|---|
| 내역서 검산 | 엑셀 내역서의 합계를 부동소수점 없이 정확한 10진수로 다시 계산해 어긋난 칸을 찾습니다 |
| 갑지↔을지 롤업 | 여러 시트로 된 내역서를 공종별로 맞대 보고 공사원가계산서까지 이어 계산합니다 |
| 판 비교 | 두 판의 내역서를 비교해 바뀐 항목을 변경 내역서 엑셀로 내보냅니다 |
| 설계변경 검토 | PDF에서 선택한 영역과 공종을 변경 사유별로 묶고, 핵심 1~3건과 나머지 금액을 한 장에 표시합니다 |
| 도면 읽기 | CAD에서 내보낸 SVG 평면도를 안전하게 정리하고 실 면적을 계산합니다 |
| 브라우저 실행 | 핵심 계산을 WebAssembly로도 빌드해, 브라우저에서 돌려도 네이티브와 같은 결과를 내도록 맞춥니다 |

## 개인정보와 보안

- 웹 화면은 `127.0.0.1`에서만 열립니다. 외부 CDN이나 글꼴을 불러오지 않습니다.
- 검토 기록과 도면은 현재 브라우저에 저장합니다. AI 없이도 작성할 수 있습니다. 설계변경 검토의 AI 제안은 기본으로 로컬 Ollama를 사용하며, 외부 모델은 가린 질문을 확인한 뒤 한 번씩 전송합니다.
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

포함된 [PDF.js](crates/arch_web/assets/pdfjs/LICENSE), [문자 맵](crates/arch_web/assets/pdfjs/cmaps/LICENSE), [표준 글꼴](crates/arch_web/assets/pdfjs/standard_fonts), [Pretendard](crates/arch_web/assets/report-fonts/Pretendard-LICENSE.txt)에는 각 배포 조건이 적용됩니다. [시연 도면의 원출처와 가공 내역](docs/demo/README.md)도 확인할 수 있습니다.
