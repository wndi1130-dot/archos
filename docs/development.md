# 개발과 기여

[README로 돌아가기](../README.md)

[오류 제보와 기능 제안](https://github.com/wndi1130-dot/archos/issues)에는 재현 순서, 예상한 결과, 실제로 나온 결과를 적어 주면 됨. 실제 현장 도면이나 계약 단가는 올리지 말고 [글레스너 하우스 예제](demo/README.md)나 가상 자료로 보여 주면 좋겠음.

## 검사 명령

[자동 검사](../.github/workflows/ci.yml)는 Windows에서 아래 Rust 명령을 차례로 돌림. 통합 시험 몇 개가 실행 파일을 쓰기 때문에 빌드를 먼저 함.

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo build --workspace --bins
cargo test --workspace
```

검토 화면과 설명서가 제대로 움직이는지는 Node.js로 따로 확인할 수 있음.

```sh
node --test scripts/review.test.mjs scripts/report.test.mjs
```

## WebAssembly 빌드

브라우저용 계산 모듈을 만들고 네이티브 결과와 견줘 보려면 Node.js와 `Cargo.lock`에 맞는 `wasm-bindgen-cli`를 깔고 PowerShell에서 아래를 돌리면 됨. 기본 빌드 경로를 바꾸고 싶으면 `CARGO_TARGET_DIR`부터 정해 둘 것.

```powershell
rustup target add wasm32-unknown-unknown
.\scripts\build_wasm.ps1
```

웹 사이트 전체를 빌드하는 순서는 [웹 검토 도구 문서의 개발자용 빌드](web.md#개발자용-빌드)에 있음.

## 소스 코드 둘러보기

- [웹 작업대](../crates/arch_web) · [내역서 검산과 판 비교](../crates/arch_boq) · [도면과 면적](../crates/arch_reality)
- [PDF 내역서](../crates/arch_pdf_boq) · [결과 증빙](../crates/arch_evidence) · [브라우저용 계산](../crates/arch_wasm_boq)
- [시트 해석](../crates/estimate_sheet) · [XLSX 읽기](../crates/xlsx_read) · [10진수 계산](../crates/pydecimal) · [문자열 처리](../crates/pytext)
- [동등성 검사](../crates/parity) · [비교 자료](../parity) · [설계 문서](spec)

원래의 파이썬 참조 구현은 이 저장소에 없음. 워크스페이스의 Rust 코드는 `unsafe_code = "forbid"`로 묶어 뒀음.
