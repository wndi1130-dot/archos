<p align="center">
  <img src="docs/showcase/archos.svg" width="100%" alt="ArchOS — 엑셀 내역서와 PDF 도면에서 발주처용 A4 한 장까지">
</p>

<h1 align="center">설계변경, 도면과 금액을 한 장에</h1>

<p align="center">
  당초·변경 내역서를 비교하고, 금액이 달라진 이유를 도면 위에 표시하세요.<br>
  <strong>ArchOS</strong>는 엑셀 공사내역서 비교, 공사비 검산, PDF 도면 검토를 지원하는 무료 건축 설계변경 도구입니다.
</p>

<p align="center">
  <a href="https://github.com/wndi1130-dot/archos/actions/workflows/ci.yml"><img src="https://github.com/wndi1130-dot/archos/actions/workflows/ci.yml/badge.svg?branch=main" alt="자동 검사 결과"></a>
  <a href="Cargo.toml"><img src="https://img.shields.io/badge/Rust-1.89%2B-bdaeff?style=flat" alt="Rust 1.89 이상"></a>
  <a href="#license"><img src="https://img.shields.io/badge/license-MIT%20or%20Apache--2.0-ffd494?style=flat" alt="MIT 또는 Apache 2.0"></a>
</p>

<p align="center">
  <strong><a href="https://wndi1130-dot.github.io/archos/">홈페이지</a></strong> · <a href="https://wndi1130-dot.github.io/archos/review.html?sample=1">웹 체험</a> · <a href="https://github.com/wndi1130-dot/archos/releases/tag/v0.1.0-preview.2">Windows 시험판</a> · <a href="https://x.com/rnlwpql1234/status/2131689656492405018">1분 시연</a> · <a href="docs/demo/ArchOS_Glessner.pdf">결과 PDF</a> · <a href="README.en.md">English</a>
</p>

[![ArchOS의 3층 회의실 샘플. 왼쪽에서 증감 항목을 선택하면 오른쪽 평면도에서 해당 위치를 확인할 수 있습니다.](docs/showcase/review.jpg)](docs/showcase/review.jpg)

<a id="start"></a>

## 내 PC에서 샘플 열기

설치 없이 [웹 샘플](https://wndi1130-dot.github.io/archos/review.html?sample=1)을 열거나 [Windows 64비트 시험판](https://github.com/wndi1130-dot/archos/releases/tag/v0.1.0-preview.2)을 사용할 수 있습니다. 시험판은 코드 서명이 없습니다. 아래는 소스에서 직접 실행하는 방법입니다.

[Git](https://git-scm.com/downloads)과 [Rust](https://rustup.rs/) 1.89 이상이 있으면 아래 세 줄로 시작할 수 있습니다.

```sh
git clone https://github.com/wndi1130-dot/archos.git
cd archos
cargo run --release -p arch_web -- --port 8770
```

[로컬 작업대 열기](http://127.0.0.1:8770/) → **설계변경 검토** → **샘플로 검토해 보기**를 누르세요. 위 화면의 **3층 회의실** 예제가 열립니다. 별도 파일이나 AI 계정은 필요 없습니다.

## 공사비가 312만 원 늘었다면, 어디까지 확인됐을까요?

영상에서는 시카고 글레스너 하우스의 공개 실측도에 가상의 공사 내역을 연결했습니다. 직접공사비가 2,582만 원에서 2,894만 원으로 늘어난 사례입니다.

[![글레스너 하우스 설계변경 검토 60초 시연 영상 열기](docs/demo/cover.jpg)](https://raw.githubusercontent.com/wndi1130-dot/archos/main/docs/demo/ArchOS-60s.mp4)

| 변경 사유 | 증감액 | 도면과 대조한 결과 |
| :--- | ---: | :--- |
| 1층 공간 분할 | +102만 원 | **확인** · 길이 4m, 높이 3m인 칸막이 12㎡와 양면 도장 24㎡ |
| 갑종 방화문 | +30만 원 | **확인 중** · 수량은 6개로 같고 단가가 달라짐 |
| 흡음 천장재 설치 | +180만 원 | **확인 중** · 설명서의 ‘그 외 변경’에 포함 |
| **전체** | **+312만 원** | **확인 102만 원 · 확인 중 210만 원** |

발주처에 건넬 **협의용 설명서**에는 확인한 변경 사유와 도면을 싣고, 확인 중인 금액은 따로 표시합니다. 같은 변경에서 나온 칸막이와 도장 비용은 한 건으로 묶어 보여 줍니다.

**[도면 예제 따라 하기](docs/demo/README.md)** · [당초 엑셀](docs/demo/before.xlsx) · [변경 엑셀](docs/demo/after.xlsx) · [1층 평면도](docs/demo/A-101_Glessner.pdf) · [완성된 한 장](docs/demo/ArchOS_Glessner.pdf) · [영상 내려받기](https://raw.githubusercontent.com/wndi1130-dot/archos/main/docs/demo/ArchOS-60s.mp4)

[3층 회의실 웹 샘플 사용법](https://blog.naver.com/anso0928/224513780926)에서 실제 화면을 보며 한 단계씩 따라 할 수 있습니다.

## 작업별 사용 가이드

| 확인하고 싶은 내용 | 관련 안내 |
| --- | --- |
| 당초·변경 내역서에서 수량과 단가가 어떻게 달라졌나요? | [공사비 증감 대비표](https://wndi1130-dot.github.io/archos/guide/boq-comparison/) · [견적서 검산](https://wndi1130-dot.github.io/archos/guide/cost-audit/) |
| 도면과 모델에서 변경 근거를 어떻게 찾나요? | [신구 PDF 도면 비교](https://wndi1130-dot.github.io/archos/guide/pdf-overlay/) · [IFC 물량 확인](https://wndi1130-dot.github.io/archos/guide/ifc-quantities/) |
| 발주처와 담당자에게 각각 어떤 자료를 보내나요? | [A4 설명서와 한글 HWPX](https://wndi1130-dot.github.io/archos/guide/change-report/) · [판 관리와 CSV 인계](https://wndi1130-dot.github.io/archos/guide/revision-history/) |

[전체 가이드](https://wndi1130-dot.github.io/archos/guide/) · [English guide](https://wndi1130-dot.github.io/archos/en/) · [AI용 문서 목록](https://wndi1130-dot.github.io/archos/llms.txt) · [한·영 통합 텍스트](https://wndi1130-dot.github.io/archos/llms-full.txt)

## 실무에서 쓰는 도구

| 작업 | ArchOS에서 할 수 있는 일 |
| --- | --- |
| 내역서 검산 | 고정밀 10진수로 합계를 다시 계산해 원본과 다른 칸을 찾습니다. |
| 갑지와 을지 대조 | 여러 시트의 공종별 합계가 공사원가계산서까지 맞게 이어지는지 확인합니다. |
| 변경 내역서 작성 | 두 판의 차이를 찾아 엑셀로 내보냅니다. |
| 도면 근거 정리 | PDF에서 영역을 지정하고 공종을 사유별로 묶습니다. 핵심 1~3건을 고르면 나머지 건수와 금액도 한 장에 남습니다. |
| 평면도 읽기 | CAD에서 출력한 SVG를 정리하고 실 면적을 계산합니다. |

### 도면과 단가는 어디에 저장되나요?

웹 버전은 Rust 계산 모듈을 WebAssembly로 실행합니다. 엑셀과 PDF를 서버에 올리지 않습니다. 저장을 선택하면 GitHub Pages의 같은 출처를 쓰는 사이트와 브라우저 저장 공간을 공유할 수 있습니다. 기밀 자료에는 로컬 실행을 권장합니다. 웹 작업대의 **검토 도구**에서 저장 기록을 지울 수 있습니다.

웹 검토 도구에는 편집용 HWPX 요약, 내부 인계표, 회의·판 검색 및 사무소별 PDF 색상 설정이 있습니다. [웹 기능과 제한 사항](docs/web.md)을 확인하세요.

로컬 서버는 `127.0.0.1`에서만 열립니다. 도면과 검토 기록은 현재 브라우저에 저장되며, 앱은 외부 CDN이나 웹 글꼴을 불러오지 않습니다.

변경 사유를 직접 쓰거나 로컬 Ollama에서 초안을 받을 수 있습니다. 외부 모델을 선택하면 민감한 정보를 가린 질문을 미리 보고 건별로 전송을 허용합니다.

> **개발 초기 단계입니다.** 발주처에 전달하기 전에 설계자가 원본 내역, 도면 범위와 설명 문구를 확인하세요. 정식 도면 반영 및 인허가 판단은 별도로 진행해야 합니다.

## 개발과 기여

[오류 제보와 기능 제안](https://github.com/wndi1130-dot/archos/issues)에는 재현 순서, 예상 결과, 실제 결과를 적어 주세요. 실제 현장 도면이나 계약 단가 대신 위 예제나 가상 자료를 사용해 주세요.

<details>
<summary><strong>검사 명령과 WebAssembly 빌드</strong></summary>

[자동 검사](.github/workflows/ci.yml)는 Windows에서 아래 Rust 명령을 순서대로 실행합니다. 일부 통합 시험이 실행 파일을 사용하므로 먼저 빌드합니다.

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo build --workspace --bins
cargo test --workspace
```

검토 화면과 설명서의 동작은 Node.js로 별도 확인할 수 있습니다.

```sh
node --test scripts/review.test.mjs scripts/report.test.mjs
```

브라우저용 계산 모듈을 만들고 네이티브 결과와 비교하려면 Node.js와 `Cargo.lock`에 맞는 `wasm-bindgen-cli`를 설치한 뒤 PowerShell에서 실행하세요. 기본 빌드 경로를 바꾸려면 먼저 `CARGO_TARGET_DIR`를 지정하세요.

```powershell
rustup target add wasm32-unknown-unknown
.\scripts\build_wasm.ps1
```

</details>

<details>
<summary><strong>소스 코드 둘러보기</strong></summary>

- [웹 작업대](crates/arch_web) · [내역서 검산과 판 비교](crates/arch_boq) · [도면과 면적](crates/arch_reality)
- [PDF 내역서](crates/arch_pdf_boq) · [결과 증빙](crates/arch_evidence) · [브라우저용 계산](crates/arch_wasm_boq)
- [시트 해석](crates/estimate_sheet) · [XLSX 읽기](crates/xlsx_read) · [10진수 계산](crates/pydecimal) · [문자열 처리](crates/pytext)
- [동등성 검사](crates/parity) · [비교 자료](parity) · [설계 문서](docs/spec)

원본 파이썬 참조 구현은 이 저장소에 포함되지 않습니다. 워크스페이스의 Rust 코드는 `unsafe_code = "forbid"` 설정을 사용합니다.

</details>

<a id="license"></a>

## 라이선스

ArchOS는 [MIT](LICENSE-MIT) 또는 [Apache 2.0](LICENSE-APACHE) 중 하나를 선택해 사용할 수 있습니다.

포함된 [PDF.js](crates/arch_web/assets/pdfjs/LICENSE), [문자 맵](crates/arch_web/assets/pdfjs/cmaps/LICENSE), [표준 글꼴](crates/arch_web/assets/pdfjs/standard_fonts), [Pretendard](crates/arch_web/assets/report-fonts/Pretendard-LICENSE.txt)에는 각 배포 조건이 적용됩니다. [시연 도면과 음원의 출처](docs/demo/README.md) 및 [로고 안내](docs/demo/brand/brand-board.png)도 확인할 수 있습니다.
