# `arch_pdf_boq` 한국 건설 PDF 카오스 코퍼스 클라이밍 보고서 (Track B-2)

## 1. Before → After 정량 요약
- **카오스 코퍼스 통과율 (`crates/arch_pdf_boq/tests/chaos_pdf.rs`, 20종 제로-PII 합성 건설 PDF)**:
  - **Before**: **12 / 20 PASS** (8건 실패: `a01`, `a02`, `a03`, `a04`, `b02`, `b03`, `c04`, `e02`)
  - **After**: **20 / 20 PASS** + 기존 유닛 테스트 **14 / 14 PASS** = **총 34 / 34 PASS**
- **120품목 4페이지 왕복 벤치마크 (`e01`, `export_boq_xlsx_to_pdf` → `extract_pdf_to_boq_xlsx`)**:
  - `export_pdf_ms=354ms`, `extract_xlsx_ms=566ms` (총 0.92초), 품목 수 `120/120` 일치, 60자리 정확 소수 합계 오차 ₩0, `CONVERTED_BOQ_VERIFIED`.

## 2. 실측으로 밝혀내고 수정한 근본 결함 (`crates/arch_pdf_boq/src/lib.rs`)
1. **`pdf_oxide::extract_spans` 인접 열 무공백 병합 결함 해결 (`a04`, `b02`, `c04`)**:
   - `extract_chars` 글리프 좌표 실측 결과 `"1,250,000"`(끝 `289.3pt`)과 `"12,500,000"`(시작 `318.0pt`) 사이에 실제 `28.7pt` 공백이 있음에도 `extract_spans`가 `"1,250,00012,500,000"`, `"단위수량"`, `"D250×125×6×9 SS275 열연형강TON"`으로 붙여 버리던 원인을 확정.
   - `cluster_chars_to_rows_with_bands` 도입: 자원 상한(`MAX_CHARS_PER_PAGE=250,000`, `MAX_TOTAL_CHARS=1,000,000`) 선검사 후 `extract_chars`의 실제 PDF 글리프 `bbox` 좌표로 직접 셀/열을 복원하고, 헤더 앵커(`header_anchors`) 보호로 긴 규격 셀이 인접 열 밴드를 잇지 못하게 차단.
   - `boq_header_quality_score` 비교를 도입해 `extract_tables`가 열을 합쳐 점수가 떨어질 때 좌표 클러스터 결과를 덮어쓰지 못하게 차단.
   - 홀/짝 페이지 제본 여백 이동(`10..=80pt`)에 대한 참조 밴드 자동 평행이동(`shifted_bands`) 추가 (`b04`).
2. **2줄 래핑 품명/규격 복원 (`a01`, `a02`, `a03`)**:
   - `stitch_wrapped_boq_rows` 추가로 품명/규격이 2줄로 줄바꿈된 경우(숫자가 윗줄에 있는 경우·아랫줄에 있는 경우·규격만 다음 줄로 넘어간 경우 모두) 공종 제목(`1. 토공사`, `Ⅰ.`, `[토공사]` 등)은 건드리지 않으면서 원 품목에 정확히 이어 붙임.
3. **페이지 꼬리말 및 이월 행 필터링 (`b03`)**:
   - `is_bare_page_footer_row`를 확장해 `Page 2 / 2`, `- 1 -`, `P.2`, `2/3페이지` 등 실무 꼬리말을 제거하고 `is_page_carryover_row`로 `전페이지 이월`·`다음페이지 이월` 중복 집계를 차단.
4. **Windows 경로 탐색(`..`) 파일명 방어 (`e02`)**:
   - `sanitize_doc_name`이 마지막 경로 세그먼트(`rsplit(['/', '\\'])`)만 취하고 잔여 `..` 시퀀스를 치환해 `..\..\Windows\System32\..\공사_내역서(최종):2026?.pdf`에서 한글 파일명만 안전하게 보존.

## 3. 검증 명령 및 결과
- `cargo fmt --all -- --check`: PASS
- `cargo clippy -p arch_pdf_boq --all-targets -- -D warnings`: PASS (0 warnings)
- `cargo test -p arch_pdf_boq -- --nocapture`: PASS (14 unit + 20 chaos = 34 passed, 0 failed)
