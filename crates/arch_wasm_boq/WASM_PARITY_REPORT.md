# `arch_wasm_boq` Zero-Install WASM Core Expansion & 20/20 SHA-256 Parity Report

## 1. Summary
Expanded `crates/arch_wasm_boq` (`wasm32-unknown-unknown`, zero-network, `unsafe_code = "forbid"`, zero `unwrap`/`expect`/`panic`) from **8/8 → 19/19 → 20/20 Native↔WASM SHA-256 bit-for-bit parity** while keeping all existing exported functions 100% backward-compatible.

## 2. Zero-Install WASM Entrypoints Added After Wave 1 (`crates/arch_wasm_boq/src/lib.rs`)
1. `level_quotes_json(vendors_json: &str) -> String` (includes pure-Rust strict RFC 4648 base64 decoder rejecting non-zero padding bits + `check_no_duplicate_json_keys` + extra-field rejection)
2. `xray_workbook_json(bytes: &[u8], file_name: &str) -> String`
3. `check_area_rounding_parity_json(input_json: &str) -> String`
4. `calc_safety_management_fee_json(input_json: &str) -> String`
5. `audit_completion_settlement_json(input_json: &str) -> String`
6. `classify_defect_liability_json(input_json: &str) -> String`
7. `scan_unfair_subcontract_clauses_json(contract_text: &str) -> String`
8. `evaluate_contract_clock_json(input_json: &str) -> String`
9. `audit_drawing_register_json(input_json: &str) -> String`
10. `reconcile_opening_schedule_json(input_json: &str) -> String`
11. `audit_workbook_rollup_json(bytes: &[u8], file_name: &str) -> String` (multi-sheet `갑지↔을지` & `공사원가계산서` waterfall auditor with 16 MiB pre-allocation cap + `xlsx_read` 64 MiB shared-string expansion cap)
(Plus parity coverage added for existing `verify_evidence_bundle_json`.)

## 3. Verified 20/20 Native vs WASM SHA-256 Digests (`.\scripts\build_wasm.ps1`)
| # | Entrypoint / Case | Native == WASM SHA-256 | Result |
|---:|---|---|---|
| 1 | `inspect_xlsx_health_json` | `b18ca5fd76c1caedc89f42546c7fcd2035d76988f463a335685b58c8962b7d6f` | PASS |
| 2 | `diff_xlsx_revisions_json` | `262078e339702961c5dd4a0266cfea72fab19aca53a2dc2a9848355d31d0d1ac` | PASS |
| 3 | `export_change_xlsx_bytes` | `645f135f1490a4dc3a8bdf306220b6ab55b74cdc47a25933d0e11548d587277f` | PASS |
| 4 | `seal_ccase_v1_json` | `fc0b3ef1d64778550293eea88d278d384ed2c29e44cb4ace8716d1fdd610939e` | PASS |
| 5 | `verify_ccase_v1_json` | `617362a1de21ab981fec38705823994a530a3dd5dc7cb27c3dac20c97f0677a6` | PASS |
| 6 | `redact_strict` | `836370745c172e14e85debcf06e85a02f2fa016ad11616de959f9a7a18bc2acb` | PASS |
| 7 | `redact_scaled` | `cf1ef1f491c99cd8c791efbec445c1f13ef9fd49d987a0450b1a3f230cc531c8` | PASS |
| 8 | `anonymize_bug_report_json` | `3686800d30f98aa7e3c034a6c9399e673a70b3720f7db859114875226735c753` | PASS |
| 9 | `verify_evidence_bundle_json` | `e6e95e180db9d92292b32293b234d2238a2a3082d48ef0334a46e214eeb1f66c` | PASS |
| 10 | `level_quotes_json` | `c72a0ce8defcf7650276f0c52b51bd9ced3ed6c2701fa8620d0489b066f380ff` | PASS |
| 11 | `xray_workbook_json` | `f84a3b99bd54aac0d1f74530054ed879106d8ec92ed623dd9a0de59e4b47edae` | PASS |
| 12 | `check_area_rounding_parity_json` | `cc1fcfc6e08378e1725a5c07c7e366a86a87d7decdc56f8e683ee6630081b40e` | PASS |
| 13 | `calc_safety_management_fee_json` | `db4b1214f59afc5c7c4d38149154647fa9c47141eff4c77f407a005366eadd39` | PASS |
| 14 | `audit_completion_settlement_json` | `462766e986189c92e403cac05db0b97cfa9956394fbf863e814839dac10f5951` | PASS |
| 15 | `classify_defect_liability_json` | `0500b07859ffc22cdd97c098275475ca9262ed073f678397c12994859ecfe573` | PASS |
| 16 | `scan_unfair_subcontract_clauses_json` | `cdb0e3a26ae6e581d6c4d77ec4027fc4990d559408604350019676402471a7f7` | PASS |
| 17 | `evaluate_contract_clock_json` | `df1297c0cb4099153cec65d684d0de5b25a59e08ea556c2787d05403b734897f` | PASS |
| 18 | `audit_drawing_register_json` | `fc1c82b0db66a2337f86c801ae12c825c0675b0330ca743f834512c38fda1cbd` | PASS |
| 19 | `reconcile_opening_schedule_json` | `d300e378ee9d7b52d137f64a3753fd22b6a5a04ef502812bc4d0eb631ce8b9af` | PASS |
| 20 | `audit_workbook_rollup_json` | `828f689b3fabf18a1a7dde4d4d9c9e37c32a9bec7683cf9f87e9d5bcec92e886` | PASS |

Additional WASM fail-closed guards verified: `wasm_rejects_alpha_one`, `wasm_level_quotes_bad_b64`, `wasm_area_dup_key`, `wasm_safety_bad_json`, `wasm_rollup_bad_xlsx` (5/5 PASS).

## 4. Verification Commands
- `cargo fmt --all -- --check`: PASS
- `cargo clippy -p arch_wasm_boq --all-targets -- -D warnings`: PASS (0 warnings)
- `cargo test -p arch_wasm_boq`: PASS (3/3 tests covering all 20 entrypoints + fail-closed guards + strict RFC 4648 base64)
- `.\scripts\build_wasm.ps1`: PASS (`NATIVE_VS_WASM_BIT_PARITY_PASS (20/20 SHA-256 + exact key-set + alpha=1 & fail-closed guards)`) and regenerated `dist/wasm/`
