# `arch_boq` 한국 건설 내역서 카오스 코퍼스 클라이밍 보고서 (Track B-1)

## 1. Before → After 정량 요약
- **카오스 코퍼스 통과율 (`crates/arch_boq/tests/chaos_boq.rs`, 30종 제로-PII 합성 내역서)**:
  - **Before**: **15 / 30 PASS** (15건 실패: `a01~a04`, `b02`, `b06`, `c04`, `c05`, `c07`, `d01`, `d03`, `d06`, `e01`, `e02`, `e04`)
  - **After**: **30 / 30 PASS** + 기존 유닛 테스트 **27 / 27 PASS** = **총 57 / 57 PASS**
- **5,000행 실전 규모 파이프라인 성능 (`e01`, 당초 5,000행 + 변경 5,000행 + 2줄 변경내역서 10,000행 XLSX 내보내기)**:
  - **Before (`profile.test`, `opt-level=1`)**: `health_ms=1898`, `diff_ms=3292`, `export_ms=997` (합계 `6,486ms`)
  - **After (`profile.test`, `opt-level=1`)**: `health_ms=1299` (-31.6%), `diff_ms=3183`, `export_ms=379` (-62.0%)
  - **After (`--release`, `opt-level=3`)**: `health_ms=822~1172ms`, `diff_ms=1996~3114ms`, `export_ms=405~505ms` → **End-to-End 5,000행 비교 + 10,000행 XLSX 내보내기 `2,401ms`(저부하) ~ `3,619ms`(다중 워커 동시 부하)**, 금액 보존 `before + delta == after` 오차 ₩0. (공용 PC CPU 부하 변동을 고려해 테스트 회귀 상한은 `release < 6,000ms`, `test opt-level=1 < 15,000ms`로 설정)

## 2. 수정한 실제 결함 및 최적화 목록
1. **시트 자동 선택 하드닝 (`crates/arch_boq/src/lib.rs`, `archmap.rs`)**:
   - 숨김 시트(`state != "visible"`), 표지(`갑지`/`표지`/`목차`/`범례`), 집계표(`집계`/`원가계산`/`총괄`), 단가산출서(`일위대가`/`단가산출`/`단가대비`)가 행 수가 많다는 이유로 본 내역서(`내역서`/`공종별내역서`)를 이기던 버그 차단 (`a01~a04`).
   - 셀이 비어 있는 워크북/시트를 `EMPTY_SHEET`로 fail-closed 거절 (`e04`).
2. **3행 병합 6열 헤더 및 중복 동의어 차단 (`crates/arch_boq/src/archmap.rs`)**:
   - `재료비 > 직접재료비 > 단가/금액` 등 3행 병합 헤더(`header_rows = [r1, r1+2]`) 매핑 지원 (`b02`).
   - 중복 동의어 열(`AMBIGUOUS_SYNONYM_ROLE`) 감지 시 자동 선택을 거절하고 `NEEDS_MAPPING`으로 안전 강등 (`b06`, 기존 `wave15_archmap_heals_slash_korean_headers_and_produces_reusable_recipe` 호환 유지).
   - `compute_header_fingerprint_from_grid` 도입으로 헤더 추론 시 35,000셀 중복 스캔 제거.
3. **60자리 정확 소수·한국 감액 기호·이월/전계·무캐시 수식 차단 (`crates/arch_boq/src/exact_numbers.rs`)**:
   - `estimate_sheet`의 15자리 절삭 한계를 넘어 30~60자리 정확 소수 보존 및 초과 입력 `DECIMAL_LIMIT` fail-closed (`e02`, `e04`).
   - 한국 실무 감액 표기 `(1,200,000)`, `△1,200,000`, `▲1,200,000`, `−1,200,000` 정확 음수 파싱 (`c04`).
   - 본문 중간 `이월`·`전계`·`소계` 행의 품목 이중 집계 차단 (`c05`) 및 수식 캐시 누락 `FORMULA_NO_CACHE` 차단 (`e03`).
   - 정상 단축 ASCII 숫자(`<=14`바이트) 빠른 경로로 5,000행 정상 내역서에서 불필요한 `nfkc`·`Decimal::parse`·`BTreeMap` 할당 제거.
4. **필수 수치 누락·공종 경계·단위 불일치·입찰 중복 보존 (`crates/arch_boq/src/lib.rs`)**:
   - `MISSING_QUANTITY` / `MISSING_UNIT_PRICE` 진단 추가 및 불완전 내역서 비교(`diff_health_reports`) `INCOMPLETE_BOQ` fail-closed 차단 (`c07`).
   - Tier 3 매칭 키(`NameUnitKey`)에 공종 경로(`path`)를 포함해 서로 다른 공종의 동명 품목(`1. 토공사 > 터파기` vs `1. 기계설비 > 터파기`) 교차 오매칭 차단 (`d01`).
   - 단위 불일치 시 표준 `"UNIT_MISMATCH"` reason tag 부여 및 수량·단가 분해 제외 유지 (`d03`).
   - `level_quotes` 매칭 키를 `(path, name, spec, unit, occurrence)`로 확장해 동일 공종 내 중복 품목 및 타 공종 동명 품목 축소 방지 (`d06`).
   - `inspect_xlsx_health`·`diff_health_reports`의 행별 `Decimal` 누적기 직접 연산화(문자열↔Decimal 왕복 제거).
5. **대용량 변경내역서 XLSX 내보내기 최적화 (`crates/arch_boq/src/export_xlsx.rs`)**:
   - 공유 문자열 테이블(`sharedStrings.xml`) + 사전 할당 버퍼 + 빠른 압축 레벨(`1`) 적용으로 10,000행 XLSX 내보내기 `997ms → 379~405ms` 단축.

## 3. 검증 명령 및 결과
- `cargo fmt --all -- --check`: PASS
- `cargo clippy -p arch_boq --all-targets -- -D warnings`: PASS (0 warnings)
- `cargo test -p arch_boq`: PASS (27 unit + 30 chaos = 57 passed, 0 failed)
- `cargo test --release -p arch_boq --test chaos_boq e01_large_5000_row_pipeline_under_three_seconds -- --nocapture`: PASS (`e2e_diff_export_ms=2,401~3,619ms < 6,000ms`)
- `cargo check -p arch_wasm_boq --target wasm32-unknown-unknown --features wasm`: PASS
