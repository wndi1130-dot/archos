//! Offline WASM and native JSON/byte entrypoints for the ArchOS BOQ engines.
//!
//! Compiles to `wasm32-unknown-unknown` with `--features wasm` (zero-upload browser execution)
//! AND runs identical byte-for-byte tests natively (`cargo test -p arch_wasm_boq`).

use arch_boq::{
    AreaRoomInput, BoqError, audit_completion_settlement, audit_drawing_register,
    audit_workbook_rollup, calc_safety_management_fee, check_area_rounding_parity,
    classify_defect_liability_report, diff_xlsx_revisions, evaluate_contract_clock,
    export_change_xlsx, inspect_xlsx_health, level_quotes, reconcile_opening_schedule,
    scan_unfair_subcontract_clauses, seal_ccase_from_diff, xray_workbook,
};
use arch_redact::{RedactionPolicy, RedactionSession, anonymize_for_bug_report};
use arch_schema::{
    EvidenceVerifyOptions, check_no_duplicate_json_keys, verify_ccase_json, verify_evidence_bundle,
};
use serde_json::Value;
use std::collections::BTreeMap;

#[cfg(feature = "wasm")]
use wasm_bindgen::prelude::*;

/// Pre-allocation byte caps preventing hostile inputs from exhausting WASM linear memory
/// BEFORE JSON parsing, duplicate-key scanning, or Base64 buffer allocation (COS audit `2eb73ebf` P0-04).
pub const MAX_WASM_XLSX_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_WASM_JSON_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_WASM_CONTRACT_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_WASM_POLICY_BYTES: usize = 256 * 1024;
pub const MAX_WASM_VENDORS_JSON_BYTES: usize = 96 * 1024 * 1024;
pub const MAX_WASM_VENDOR_B64_BYTES: usize = (MAX_WASM_XLSX_BYTES / 3 + 1) * 4;
pub const MAX_WASM_TOTAL_DECODED_XLSX_BYTES: usize = 64 * 1024 * 1024;

fn err_json(code: &str, msg: &str) -> String {
    serde_json::json!({"ok": false, "error": code, "message": msg}).to_string()
}

fn check_len_cap(actual: usize, limit: usize, label: &str) -> Result<(), String> {
    if actual > limit {
        return Err(format!(
            "{label} size ({actual} bytes) exceeds WASM safety limit ({limit} bytes)"
        ));
    }
    Ok(())
}

/// Inspect one BOQ `.xlsx` byte slice and return typed JSON (`HealthCheckReport`).
#[cfg_attr(feature = "wasm", wasm_bindgen)]
#[must_use]
pub fn inspect_xlsx_health_json(bytes: &[u8], file_name: &str) -> String {
    if let Err(msg) = check_len_cap(bytes.len(), MAX_WASM_XLSX_BYTES, "xlsx") {
        return err_json("PAYLOAD_TOO_LARGE", &msg);
    }
    match inspect_xlsx_health(bytes, file_name, None) {
        Ok(rep) => {
            serde_json::to_string(&rep).unwrap_or_else(|e| err_json("SERIALIZE", &e.to_string()))
        }
        Err(e) => err_json(e.code(), &e.to_string()),
    }
}

/// Diff Before & After BOQ `.xlsx` byte slices and return typed JSON (`BoqDiffReport`).
#[cfg_attr(feature = "wasm", wasm_bindgen)]
#[must_use]
pub fn diff_xlsx_revisions_json(
    before_bytes: &[u8],
    before_name: &str,
    after_bytes: &[u8],
    after_name: &str,
    project: &str,
) -> String {
    if let Err(msg) = check_len_cap(before_bytes.len(), MAX_WASM_XLSX_BYTES, "before_xlsx")
        .and_then(|()| check_len_cap(after_bytes.len(), MAX_WASM_XLSX_BYTES, "after_xlsx"))
    {
        return err_json("PAYLOAD_TOO_LARGE", &msg);
    }
    match diff_xlsx_revisions(before_bytes, before_name, after_bytes, after_name, project) {
        Ok(diff) => {
            serde_json::to_string(&diff).unwrap_or_else(|e| err_json("SERIALIZE", &e.to_string()))
        }
        Err(e) => err_json(e.code(), &e.to_string()),
    }
}

/// Export deterministic Korean 2-row Change BOQ `.xlsx` directly from two `.xlsx` byte slices.
#[cfg_attr(feature = "wasm", wasm_bindgen)]
pub fn export_change_xlsx_bytes(
    before_bytes: &[u8],
    before_name: &str,
    after_bytes: &[u8],
    after_name: &str,
    project: &str,
) -> Result<Vec<u8>, String> {
    check_len_cap(before_bytes.len(), MAX_WASM_XLSX_BYTES, "before_xlsx")?;
    check_len_cap(after_bytes.len(), MAX_WASM_XLSX_BYTES, "after_xlsx")?;
    let diff = diff_xlsx_revisions(before_bytes, before_name, after_bytes, after_name, project)
        .map_err(|e| e.to_string())?;
    export_change_xlsx(&diff).map_err(|e| e.to_string())
}

/// Seal a `.ccase` v1 JSON proof directly from two `.xlsx` revisions.
#[cfg_attr(feature = "wasm", wasm_bindgen)]
#[allow(clippy::too_many_arguments)]
#[must_use]
pub fn seal_ccase_v1_json(
    before_bytes: &[u8],
    before_name: &str,
    after_bytes: &[u8],
    after_name: &str,
    project: &str,
    case_id: &str,
    title: &str,
    actor: &str,
    created_at: &str,
) -> String {
    if let Err(msg) = check_len_cap(before_bytes.len(), MAX_WASM_XLSX_BYTES, "before_xlsx")
        .and_then(|()| check_len_cap(after_bytes.len(), MAX_WASM_XLSX_BYTES, "after_xlsx"))
    {
        return err_json("PAYLOAD_TOO_LARGE", &msg);
    }
    match diff_xlsx_revisions(before_bytes, before_name, after_bytes, after_name, project).and_then(
        |d| seal_ccase_from_diff(&d, case_id, title, actor, created_at, None, vec![], vec![]),
    ) {
        Ok(ccase) => serde_json::to_string_pretty(&ccase)
            .unwrap_or_else(|e| err_json("SERIALIZE", &e.to_string())),
        Err(e) => err_json(e.code(), &e.to_string()),
    }
}

/// Independently verify any `.ccase` v1 JSON string offline.
#[cfg_attr(feature = "wasm", wasm_bindgen)]
#[must_use]
pub fn verify_ccase_v1_json(ccase_json: &str) -> String {
    if let Err(msg) = check_len_cap(ccase_json.len(), MAX_WASM_JSON_BYTES, "ccase_json") {
        return err_json("PAYLOAD_TOO_LARGE", &msg);
    }
    let rep = verify_ccase_json(ccase_json.as_bytes());
    serde_json::to_string(&rep).unwrap_or_else(|e| err_json("SERIALIZE", &e.to_string()))
}

/// Independently verify an RFC 6962 Merkle Legal Evidence Bundle JSON (`archos-evidence-bundle-1`)
/// offline with optional external anchor `expected_digest` (pass empty string for `SELF_HASH_ONLY`).
#[cfg_attr(feature = "wasm", wasm_bindgen)]
#[must_use]
pub fn verify_evidence_bundle_json(bundle_json: &str, expected_digest: &str) -> String {
    if let Err(msg) = check_len_cap(bundle_json.len(), MAX_WASM_JSON_BYTES, "bundle_json") {
        return err_json("PAYLOAD_TOO_LARGE", &msg);
    }
    let expected = if expected_digest.trim().is_empty() {
        None
    } else {
        Some(expected_digest.trim())
    };
    let opts = EvidenceVerifyOptions {
        expected_bundle_digest: expected,
        known_parent_digests: &[],
    };
    let rep = verify_evidence_bundle(bundle_json.as_bytes(), &[], &opts);
    serde_json::to_string(&rep).unwrap_or_else(|e| err_json("SERIALIZE", &e.to_string()))
}

/// Redact a BOQ `.xlsx` using `arch_redact` (`RedactionPolicy` JSON) before external AI calls.
#[cfg_attr(feature = "wasm", wasm_bindgen)]
#[must_use]
pub fn redact_boq_for_ai_json(bytes: &[u8], file_name: &str, policy_json: &str) -> String {
    if let Err(msg) = check_len_cap(bytes.len(), MAX_WASM_XLSX_BYTES, "xlsx")
        .and_then(|()| check_len_cap(policy_json.len(), MAX_WASM_POLICY_BYTES, "policy_json"))
    {
        return err_json("PAYLOAD_TOO_LARGE", &msg);
    }
    let policy: RedactionPolicy = match serde_json::from_str(policy_json) {
        Ok(p) => p,
        Err(e) => return err_json("INVALID_POLICY", &e.to_string()),
    };
    let rep = match inspect_xlsx_health(bytes, file_name, None) {
        Ok(r) => r,
        Err(e) => return err_json(e.code(), &e.to_string()),
    };
    let mut sess = match RedactionSession::new(policy) {
        Ok(s) => s,
        Err(e) => return err_json(e.code, &e.message),
    };
    match sess.redact_health_report(&rep) {
        Ok(pkt) => {
            serde_json::to_string(&pkt).unwrap_or_else(|e| err_json("SERIALIZE", &e.to_string()))
        }
        Err(e) => err_json(e.code, &e.message),
    }
}

/// Generate a local zero-PII anonymized bug report JSON for user inspection.
#[cfg_attr(feature = "wasm", wasm_bindgen)]
#[must_use]
pub fn anonymize_bug_report_json(bytes: &[u8], file_name: &str) -> String {
    if let Err(msg) = check_len_cap(bytes.len(), MAX_WASM_XLSX_BYTES, "xlsx") {
        return err_json("PAYLOAD_TOO_LARGE", &msg);
    }
    match inspect_xlsx_health(bytes, file_name, None) {
        Ok(rep) => {
            let anon = anonymize_for_bug_report(&rep);
            serde_json::to_string_pretty(&anon)
                .unwrap_or_else(|e| err_json("SERIALIZE", &e.to_string()))
        }
        Err(e) => err_json(e.code(), &e.to_string()),
    }
}

fn report_json<T>(
    report: Result<T, BoqError>,
    serialize: fn(&T) -> serde_json::Result<String>,
) -> String {
    match report {
        Ok(report) => serialize(&report).unwrap_or_else(|e| err_json("SERIALIZE", &e.to_string())),
        Err(e) => err_json(e.code(), &e.to_string()),
    }
}

fn run_json_engine_bounded<'a, I, T>(
    input_json: &'a str,
    max_bytes: usize,
    parse: fn(&'a str) -> serde_json::Result<I>,
    run: impl FnOnce(I) -> Result<T, BoqError>,
    serialize: fn(&T) -> serde_json::Result<String>,
) -> String {
    if let Err(msg) = check_len_cap(input_json.len(), max_bytes, "input_json") {
        return err_json("PAYLOAD_TOO_LARGE", &msg);
    }
    if let Err(e) = check_no_duplicate_json_keys(input_json.as_bytes()) {
        return err_json("INVALID_JSON", &e.to_string());
    }
    match parse(input_json) {
        Ok(input) => report_json(run(input), serialize),
        Err(e) => err_json("INVALID_JSON", &e.to_string()),
    }
}

fn run_json_engine<'a, I, T>(
    input_json: &'a str,
    parse: fn(&'a str) -> serde_json::Result<I>,
    run: impl FnOnce(I) -> Result<T, BoqError>,
    serialize: fn(&T) -> serde_json::Result<String>,
) -> String {
    run_json_engine_bounded(input_json, MAX_WASM_JSON_BYTES, parse, run, serialize)
}

fn take_field<T>(fields: &mut BTreeMap<String, T>, key: &str) -> Result<T, BoqError> {
    fields
        .remove(key)
        .ok_or_else(|| BoqError::invalid(format!("Missing required field '{key}'")))
}

fn decode_field<T>(
    fields: &mut BTreeMap<String, Value>,
    key: &str,
    decode: fn(Value) -> serde_json::Result<T>,
) -> Result<T, BoqError> {
    decode(take_field(fields, key)?).map_err(|e| BoqError::invalid(format!("Field '{key}': {e}")))
}

fn reject_extra_fields<T>(fields: &BTreeMap<String, T>) -> Result<(), BoqError> {
    match fields.keys().next() {
        Some(key) => Err(BoqError::invalid(format!("Unexpected field '{key}'"))),
        None => Ok(()),
    }
}

fn base64_sextet(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

// RFC 4648 standard alphabet, required padding, zero unused bits, and pre-allocation decoded cap.
fn decode_base64_bounded(encoded: &str, max_decoded_bytes: usize) -> Option<Vec<u8>> {
    let (blocks, tail) = encoded.as_bytes().as_chunks::<4>();
    if !tail.is_empty() {
        return None;
    }
    let max_out = blocks.len().checked_mul(3)?;
    let exact_out = if let Some(&[_, _, c, d]) = blocks.last() {
        if c == b'=' && d == b'=' {
            max_out - 2
        } else if d == b'=' {
            max_out - 1
        } else {
            max_out
        }
    } else {
        0
    };
    if exact_out > max_decoded_bytes {
        return None;
    }

    let mut decoded = Vec::with_capacity(exact_out);
    for (index, &[a, b, c, d]) in blocks.iter().enumerate() {
        let a = base64_sextet(a)?;
        let b = base64_sextet(b)?;
        decoded.push((a << 2) | (b >> 4));
        let last = index + 1 == blocks.len();
        match (c, d) {
            (b'=', b'=') if last && b & 0x0f == 0 => {}
            (_, b'=') if last => {
                let c = base64_sextet(c)?;
                if c & 0x03 != 0 {
                    return None;
                }
                decoded.push((b << 4) | (c >> 2));
            }
            _ => {
                let c = base64_sextet(c)?;
                let d = base64_sextet(d)?;
                decoded.extend_from_slice(&[(b << 4) | (c >> 2), (c << 6) | d]);
            }
        }
    }
    Some(decoded)
}

/// Compare quotes from an array of `{vendor_name, file_name, xlsx_b64}` objects.
/// `xlsx_b64` uses the standard padded RFC 4648 alphabet.
#[cfg_attr(feature = "wasm", wasm_bindgen)]
#[must_use]
pub fn level_quotes_json(vendors_json: &str) -> String {
    run_json_engine_bounded(
        vendors_json,
        MAX_WASM_VENDORS_JSON_BYTES,
        serde_json::from_str::<Vec<BTreeMap<String, String>>>,
        |vendors| {
            if !(2..=10).contains(&vendors.len()) {
                return Err(BoqError::invalid(
                    "견적 비교에는 업체 파일 2~10개가 필요합니다",
                ));
            }
            let mut names = Vec::with_capacity(vendors.len());
            let mut workbooks = Vec::with_capacity(vendors.len());
            let mut total_decoded_bytes = 0usize;
            for (index, mut vendor) in vendors.into_iter().enumerate() {
                let vendor_name = take_field(&mut vendor, "vendor_name")?;
                let file_name = take_field(&mut vendor, "file_name")?;
                let xlsx_b64 = take_field(&mut vendor, "xlsx_b64")?;
                reject_extra_fields(&vendor)?;
                if xlsx_b64.len() > MAX_WASM_VENDOR_B64_BYTES {
                    return Err(BoqError::invalid(format!(
                        "PAYLOAD_TOO_LARGE: Vendor {} xlsx_b64 exceeds 16 MiB decoded cap",
                        index + 1
                    )));
                }
                let remaining_total =
                    MAX_WASM_TOTAL_DECODED_XLSX_BYTES.saturating_sub(total_decoded_bytes);
                let per_vendor_cap = MAX_WASM_XLSX_BYTES.min(remaining_total);
                let bytes = decode_base64_bounded(&xlsx_b64, per_vendor_cap).ok_or_else(|| {
                    BoqError::invalid(format!(
                        "Vendor {} has invalid or oversized xlsx_b64",
                        index + 1
                    ))
                })?;
                total_decoded_bytes = total_decoded_bytes.saturating_add(bytes.len());
                names.push((vendor_name, file_name));
                workbooks.push(bytes);
            }
            let inputs: Vec<_> = names
                .into_iter()
                .zip(&workbooks)
                .map(|((vendor, file), bytes)| (vendor, file, bytes.as_slice()))
                .collect();
            level_quotes(&inputs)
        },
        serde_json::to_string,
    )
}

/// Inspect XLSX container and worksheet metadata and return a `WorkbookXrayReport`.
#[cfg_attr(feature = "wasm", wasm_bindgen)]
#[must_use]
pub fn xray_workbook_json(bytes: &[u8], file_name: &str) -> String {
    if let Err(msg) = check_len_cap(bytes.len(), MAX_WASM_XLSX_BYTES, "xlsx") {
        return err_json("PAYLOAD_TOO_LARGE", &msg);
    }
    report_json(xray_workbook(bytes, file_name), serde_json::to_string)
}

/// Check the rounding of `{rooms, decimal_places, mode}` (`HALF_UP` or `TRUNCATE_DOWN`).
#[cfg_attr(feature = "wasm", wasm_bindgen)]
#[must_use]
pub fn check_area_rounding_parity_json(input_json: &str) -> String {
    run_json_engine(
        input_json,
        serde_json::from_str::<BTreeMap<String, Value>>,
        |mut fields| {
            let rooms: Vec<AreaRoomInput> =
                decode_field(&mut fields, "rooms", serde_json::from_value)?;
            let decimal_places =
                decode_field(&mut fields, "decimal_places", serde_json::from_value)?;
            let mode = decode_field(&mut fields, "mode", serde_json::from_value)?;
            reject_extra_fields(&fields)?;
            check_area_rounding_parity(&rooms, decimal_places, mode)
        },
        serde_json::to_string,
    )
}

/// Calculate the safety management fee from a `SafetyFeeInput`.
#[cfg_attr(feature = "wasm", wasm_bindgen)]
#[must_use]
pub fn calc_safety_management_fee_json(input_json: &str) -> String {
    run_json_engine(
        input_json,
        serde_json::from_str,
        |input| calc_safety_management_fee(&input),
        serde_json::to_string,
    )
}

/// Audit a `CompletionSettlementInput`.
#[cfg_attr(feature = "wasm", wasm_bindgen)]
#[must_use]
pub fn audit_completion_settlement_json(input_json: &str) -> String {
    run_json_engine(
        input_json,
        serde_json::from_str,
        |input| audit_completion_settlement(&input),
        serde_json::to_string,
    )
}

/// Classify warranty periods from `{report: HealthCheckReport, context: DefectClassificationContext}`.
#[cfg_attr(feature = "wasm", wasm_bindgen)]
#[must_use]
pub fn classify_defect_liability_json(input_json: &str) -> String {
    run_json_engine(
        input_json,
        serde_json::from_str::<BTreeMap<String, Value>>,
        |mut fields| {
            let report = decode_field(&mut fields, "report", serde_json::from_value)?;
            let context = decode_field(&mut fields, "context", serde_json::from_value)?;
            reject_extra_fields(&fields)?;
            classify_defect_liability_report(&report, &context)
        },
        serde_json::to_string,
    )
}

/// Scan plain contract text and return an `UnfairClauseScanReport`.
#[cfg_attr(feature = "wasm", wasm_bindgen)]
#[must_use]
pub fn scan_unfair_subcontract_clauses_json(contract_text: &str) -> String {
    if let Err(msg) = check_len_cap(
        contract_text.len(),
        MAX_WASM_CONTRACT_BYTES,
        "contract_text",
    ) {
        return err_json("PAYLOAD_TOO_LARGE", &msg);
    }
    report_json(
        scan_unfair_subcontract_clauses(contract_text),
        serde_json::to_string,
    )
}

/// Evaluate the contract deadlines and thresholds from a `ContractClockInput`.
#[cfg_attr(feature = "wasm", wasm_bindgen)]
#[must_use]
pub fn evaluate_contract_clock_json(input_json: &str) -> String {
    run_json_engine(
        input_json,
        serde_json::from_str,
        |input| evaluate_contract_clock(&input),
        serde_json::to_string,
    )
}

/// Audit a `DrawingRegisterAuditInput`.
#[cfg_attr(feature = "wasm", wasm_bindgen)]
#[must_use]
pub fn audit_drawing_register_json(input_json: &str) -> String {
    run_json_engine(
        input_json,
        serde_json::from_str,
        |input| audit_drawing_register(&input),
        serde_json::to_string,
    )
}

/// Reconcile drawing and BOQ opening counts from an `OpeningScheduleInput`.
#[cfg_attr(feature = "wasm", wasm_bindgen)]
#[must_use]
pub fn reconcile_opening_schedule_json(input_json: &str) -> String {
    run_json_engine(
        input_json,
        serde_json::from_str,
        |input| reconcile_opening_schedule(&input),
        serde_json::to_string,
    )
}

/// Audit multi-sheet `갑지↔을지` trade rollup & `공사원가계산서` waterfall (`WorkbookRollupReport`).
#[cfg_attr(feature = "wasm", wasm_bindgen)]
#[must_use]
pub fn audit_workbook_rollup_json(bytes: &[u8], file_name: &str) -> String {
    if let Err(msg) = check_len_cap(bytes.len(), MAX_WASM_XLSX_BYTES, "xlsx") {
        return err_json("PAYLOAD_TOO_LARGE", &msg);
    }
    report_json(
        audit_workbook_rollup(bytes, file_name),
        serde_json::to_string,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use arch_boq::samples::build_demo_pack;
    use arch_schema::sha256_hex;

    #[test]
    fn wasm_entrypoints_produce_deterministic_json_and_xlsx()
    -> Result<(), Box<dyn std::error::Error>> {
        let pack = build_demo_pack()?;
        let h1 = inspect_xlsx_health_json(&pack.before_xlsx, pack.before_name);
        let h2 = inspect_xlsx_health_json(&pack.before_xlsx, pack.before_name);
        assert_eq!(sha256_hex(h1.as_bytes()), sha256_hex(h2.as_bytes()));
        assert!(h1.contains("AMOUNT_MISMATCH"));

        let ccase = seal_ccase_v1_json(
            &pack.before_xlsx,
            pack.before_name,
            &pack.after_xlsx,
            pack.after_name,
            "PRJ-WASM-01",
            "CC-WASM-01",
            "WASM 비트 일치 검증",
            "tester",
            "2026-11-29T09:00:00Z",
        );
        let verify = verify_ccase_v1_json(&ccase);
        assert!(verify.contains("\"valid\":true"));

        let x = export_change_xlsx_bytes(
            &pack.before_xlsx,
            pack.before_name,
            &pack.after_xlsx,
            pack.after_name,
            "PRJ-WASM-01",
        )?;
        assert!(x.starts_with(b"PK"));
        Ok(())
    }

    #[test]
    fn wasm_e2e_redaction_canaries_leak_zero_prices_alpha_or_pii()
    -> Result<(), Box<dyn std::error::Error>> {
        let pack = build_demo_pack()?;

        // 1. StrictQuantityOnly on real demo BOQ (with quarantine_free_text = false AND true)
        for quarantine in [true, false] {
            let policy_json = serde_json::json!({
                "price_mode": { "mode": "STRICT_QUANTITY_ONLY" },
                "quarantine_free_text": quarantine,
                "custom_entities": [{ "kind": "FIRM", "value": "한빛건설" }]
            })
            .to_string();
            let wire = redact_boq_for_ai_json(&pack.before_xlsx, pack.before_name, &policy_json);
            assert!(
                wire.contains("STRICT_QUANTITY_ONLY"),
                "unexpected wire output: {wire}"
            );
            for forbidden in [
                "55000",
                "4400000",
                "4600000",
                "25820000",
                "23620000",
                "한빛건설",
                "서울 강남구 테헤란로 123",
                "010-9876-5432",
            ] {
                assert!(
                    !wire.contains(forbidden),
                    "StrictQuantityOnly(quarantine={quarantine}) leaked forbidden string `{forbidden}`"
                );
            }
            assert!(wire.contains("[FIRM_01]"));
            assert!(wire.contains("[SITE_ADDR_01]"));
        }

        // 2. ScaledRatio on real demo BOQ: alpha and raw prices must NEVER appear in wire JSON
        let scaled_policy = serde_json::json!({
            "price_mode": { "mode": "SCALED_RATIO", "alpha_decimal": "1.73" },
            "quarantine_free_text": true,
            "custom_entities": [{ "kind": "FIRM", "value": "한빛건설" }]
        })
        .to_string();
        let scaled_wire =
            redact_boq_for_ai_json(&pack.before_xlsx, pack.before_name, &scaled_policy);
        assert!(scaled_wire.contains("\"price_blind_mode\":\"SCALED_RATIO\""));
        assert!(scaled_wire.contains("price_blind_disclaimer"));
        for forbidden in [
            "1.73",
            "55000",
            "4400000",
            "4600000",
            "25820000",
            "23620000",
            "한빛건설",
            "서울 강남구 테헤란로 123",
        ] {
            assert!(
                !scaled_wire.contains(forbidden),
                "ScaledRatio leaked forbidden string `{forbidden}`"
            );
        }
        Ok(())
    }

    #[path = "../../fixtures/parity_inputs.rs"]
    mod parity_inputs;

    #[test]
    fn wasm_expanded_engines_return_deterministic_reports_and_fail_closed()
    -> Result<(), Box<dyn std::error::Error>> {
        let pack = build_demo_pack()?;
        let (rollup_name, rollup_xlsx) = arch_boq::samples::build_demo_rollup_workbook()?;
        let health = inspect_xlsx_health_json(&pack.before_xlsx, pack.before_name);
        let inputs = parity_inputs::engine_inputs(
            (&pack.before_xlsx, pack.before_name),
            (&pack.after_xlsx, pack.after_name),
            &health,
        )?;

        // 1. Valid deterministic checks for all 11 expanded engines + evidence verification (SSOT format constants)
        let cases: [(&str, String, String, &str); 12] = [
            (
                "level_quotes_json",
                level_quotes_json(&inputs.vendors),
                level_quotes_json(&inputs.vendors),
                arch_schema::QUOTE_LEVEL_FORMAT,
            ),
            (
                "xray_workbook_json",
                xray_workbook_json(&pack.before_xlsx, pack.before_name),
                xray_workbook_json(&pack.before_xlsx, pack.before_name),
                arch_boq::XRAY_FORMAT,
            ),
            (
                "check_area_rounding_parity_json",
                check_area_rounding_parity_json(&inputs.area),
                check_area_rounding_parity_json(&inputs.area),
                arch_boq::AREA_PARITY_FORMAT,
            ),
            (
                "calc_safety_management_fee_json",
                calc_safety_management_fee_json(&inputs.safety_fee),
                calc_safety_management_fee_json(&inputs.safety_fee),
                arch_boq::SAFETY_FEE_FORMAT,
            ),
            (
                "audit_completion_settlement_json",
                audit_completion_settlement_json(&inputs.settlement),
                audit_completion_settlement_json(&inputs.settlement),
                arch_boq::SETTLEMENT_FORMAT,
            ),
            (
                "classify_defect_liability_json",
                classify_defect_liability_json(&inputs.defect),
                classify_defect_liability_json(&inputs.defect),
                arch_boq::DEFECT_LIABILITY_FORMAT,
            ),
            (
                "scan_unfair_subcontract_clauses_json",
                scan_unfair_subcontract_clauses_json(inputs.contract_text),
                scan_unfair_subcontract_clauses_json(inputs.contract_text),
                arch_boq::UNFAIR_CLAUSE_FORMAT,
            ),
            (
                "evaluate_contract_clock_json",
                evaluate_contract_clock_json(&inputs.contract_clock),
                evaluate_contract_clock_json(&inputs.contract_clock),
                arch_boq::CONTRACT_CLOCK_FORMAT,
            ),
            (
                "audit_drawing_register_json",
                audit_drawing_register_json(&inputs.drawing_register),
                audit_drawing_register_json(&inputs.drawing_register),
                arch_boq::DRAWING_REGISTER_FORMAT,
            ),
            (
                "reconcile_opening_schedule_json",
                reconcile_opening_schedule_json(&inputs.opening_schedule),
                reconcile_opening_schedule_json(&inputs.opening_schedule),
                arch_boq::OPENING_RECONCILE_FORMAT,
            ),
            (
                "verify_evidence_bundle_json",
                verify_evidence_bundle_json(
                    &inputs.evidence_bundle_json,
                    &inputs.evidence_bundle_digest,
                ),
                verify_evidence_bundle_json(
                    &inputs.evidence_bundle_json,
                    &inputs.evidence_bundle_digest,
                ),
                "\"valid\":true",
            ),
            (
                "audit_workbook_rollup_json",
                audit_workbook_rollup_json(&rollup_xlsx, rollup_name),
                audit_workbook_rollup_json(&rollup_xlsx, rollup_name),
                arch_boq::WORKBOOK_ROLLUP_FORMAT,
            ),
        ];
        for (name, first, second, needle) in &cases {
            assert_eq!(
                sha256_hex(first.as_bytes()),
                sha256_hex(second.as_bytes()),
                "{name} was not deterministic"
            );
            assert!(
                !first.contains("\"ok\":false"),
                "{name} unexpectedly failed: {first}"
            );
            assert!(
                first.contains(needle),
                "{name} missing expected marker `{needle}` in: {first}"
            );
        }

        // 2. Fail-closed checks: bad JSON, duplicate JSON keys, bad base64, invalid XLSX, extra field
        assert!(level_quotes_json("not-json").contains("\"ok\":false"));
        assert!(
            level_quotes_json(r#"[{"vendor_name":"A","file_name":"a.xlsx","xlsx_b64":"!!!"},{"vendor_name":"B","file_name":"b.xlsx","xlsx_b64":"AAAA"}]"#)
                .contains("\"ok\":false")
        );
        assert!(xray_workbook_json(b"not-a-zip", "bad.xlsx").contains("\"ok\":false"));
        assert!(audit_workbook_rollup_json(b"not-a-zip", "bad.xlsx").contains("\"ok\":false"));
        assert!(
            check_area_rounding_parity_json(
                r#"{"rooms":[],"decimal_places":2,"mode":"HALF_UP","mode":"TRUNCATE_DOWN"}"#
            )
            .contains("\"ok\":false")
        );
        assert!(
            check_area_rounding_parity_json(
                r#"{"rooms":[],"decimal_places":2,"mode":"HALF_UP","extra":1}"#
            )
            .contains("\"ok\":false")
        );
        assert!(calc_safety_management_fee_json("{}").contains("\"ok\":false"));
        assert!(audit_completion_settlement_json("{}").contains("\"ok\":false"));
        assert!(classify_defect_liability_json("{}").contains("\"ok\":false"));
        assert!(scan_unfair_subcontract_clauses_json("").contains("\"ok\":false"));
        assert!(evaluate_contract_clock_json("{}").contains("\"ok\":false"));
        assert!(audit_drawing_register_json("{}").contains("\"ok\":false"));
        assert!(reconcile_opening_schedule_json("{}").contains("\"ok\":false"));

        // Strict base64 decoder rejects non-zero padding bits, non-multiple-of-4 length, & cap overflow
        assert!(decode_base64_bounded("AB=", 16).is_none());
        assert!(decode_base64_bounded("AB==", 16).is_none()); // b=1 has non-zero low nibble
        assert_eq!(decode_base64_bounded("QQ==", 1), Some(b"A".to_vec()));
        assert!(decode_base64_bounded("QUI=", 1).is_none()); // 2 bytes > cap 1
        assert_eq!(decode_base64_bounded("QUI=", 2), Some(b"AB".to_vec()));
        assert_eq!(decode_base64_bounded("QUJD", 3), Some(b"ABC".to_vec()));

        // COS P0-04: pre-allocation payload size caps fail closed with PAYLOAD_TOO_LARGE
        let big_contract = "가".repeat(MAX_WASM_CONTRACT_BYTES / 3 + 64);
        assert!(scan_unfair_subcontract_clauses_json(&big_contract).contains("PAYLOAD_TOO_LARGE"));
        let big_policy = " ".repeat(MAX_WASM_POLICY_BYTES + 1);
        assert!(
            redact_boq_for_ai_json(&pack.before_xlsx, pack.before_name, &big_policy)
                .contains("PAYLOAD_TOO_LARGE")
        );

        Ok(())
    }
}
