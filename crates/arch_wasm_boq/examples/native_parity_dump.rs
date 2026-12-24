//! Emit golden SHA-256 digests + sample inputs from Native Rust `arch_wasm_boq`
//! for bit-for-bit verification against the compiled `wasm32-unknown-unknown` binary (20/20 parity).

#[path = "../fixtures/parity_inputs.rs"]
mod parity_inputs;

use arch_boq::samples::{build_demo_pack, build_demo_rollup_workbook};
use arch_schema::sha256_hex;
use arch_wasm_boq::{
    anonymize_bug_report_json, audit_completion_settlement_json, audit_drawing_register_json,
    audit_workbook_rollup_json, calc_safety_management_fee_json, check_area_rounding_parity_json,
    classify_defect_liability_json, diff_xlsx_revisions_json, evaluate_contract_clock_json,
    export_change_xlsx_bytes, inspect_xlsx_health_json, level_quotes_json,
    reconcile_opening_schedule_json, redact_boq_for_ai_json, scan_unfair_subcontract_clauses_json,
    seal_ccase_v1_json, verify_ccase_v1_json, verify_evidence_bundle_json, xray_workbook_json,
};
use std::fs;
use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let out_dir = std::env::args().nth(1).map_or_else(
        || {
            std::env::var_os("CARGO_TARGET_DIR")
                .map_or_else(
                    || PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../target")),
                    PathBuf::from,
                )
                .join("wasm_parity_node")
        },
        PathBuf::from,
    );
    fs::create_dir_all(&out_dir)?;

    let pack = build_demo_pack()?;
    let (rollup_name, rollup_xlsx) = build_demo_rollup_workbook()?;
    fs::write(out_dir.join("before.xlsx"), &pack.before_xlsx)?;
    fs::write(out_dir.join("after.xlsx"), &pack.after_xlsx)?;
    fs::write(out_dir.join("rollup.xlsx"), &rollup_xlsx)?;

    let health = inspect_xlsx_health_json(&pack.before_xlsx, pack.before_name);
    let diff = diff_xlsx_revisions_json(
        &pack.before_xlsx,
        pack.before_name,
        &pack.after_xlsx,
        pack.after_name,
        "PRJ-PARITY-01",
    );
    let xlsx = export_change_xlsx_bytes(
        &pack.before_xlsx,
        pack.before_name,
        &pack.after_xlsx,
        pack.after_name,
        "PRJ-PARITY-01",
    )?;
    let ccase = seal_ccase_v1_json(
        &pack.before_xlsx,
        pack.before_name,
        &pack.after_xlsx,
        pack.after_name,
        "PRJ-PARITY-01",
        "CC-PARITY-01",
        "WASM 비트 일치 검증",
        "parity-bot",
        "2026-11-30T06:00:00Z",
    );
    let verify = verify_ccase_v1_json(&ccase);
    let strict_policy = serde_json::json!({
        "price_mode": { "mode": "STRICT_QUANTITY_ONLY" },
        "quarantine_free_text": true,
        "custom_entities": [{ "kind": "FIRM", "value": "한빛건설" }]
    })
    .to_string();
    let scaled_policy = serde_json::json!({
        "price_mode": { "mode": "SCALED_RATIO", "alpha_decimal": "1.73" },
        "quarantine_free_text": true,
        "custom_entities": [{ "kind": "FIRM", "value": "한빛건설" }]
    })
    .to_string();
    let redact_strict = redact_boq_for_ai_json(&pack.before_xlsx, pack.before_name, &strict_policy);
    let redact_scaled = redact_boq_for_ai_json(&pack.before_xlsx, pack.before_name, &scaled_policy);
    let anon = anonymize_bug_report_json(&pack.before_xlsx, pack.before_name);

    let inputs = parity_inputs::engine_inputs(
        (&pack.before_xlsx, pack.before_name),
        (&pack.after_xlsx, pack.after_name),
        &health,
    )?;

    let verify_evidence =
        verify_evidence_bundle_json(&inputs.evidence_bundle_json, &inputs.evidence_bundle_digest);
    let quote_level = level_quotes_json(&inputs.vendors);
    let xray = xray_workbook_json(&pack.before_xlsx, pack.before_name);
    let area_parity = check_area_rounding_parity_json(&inputs.area);
    let safety_fee = calc_safety_management_fee_json(&inputs.safety_fee);
    let settlement = audit_completion_settlement_json(&inputs.settlement);
    let defect = classify_defect_liability_json(&inputs.defect);
    let unfair = scan_unfair_subcontract_clauses_json(inputs.contract_text);
    let contract_clock = evaluate_contract_clock_json(&inputs.contract_clock);
    let drawing_register = audit_drawing_register_json(&inputs.drawing_register);
    let opening_reconcile = reconcile_opening_schedule_json(&inputs.opening_schedule);
    let workbook_rollup = audit_workbook_rollup_json(&rollup_xlsx, rollup_name);

    let golden = serde_json::json!({
        "before_name": pack.before_name,
        "after_name": pack.after_name,
        "rollup_name": rollup_name,
        "strict_policy": strict_policy,
        "scaled_policy": scaled_policy,
        "evidence_bundle_json": inputs.evidence_bundle_json,
        "evidence_bundle_digest": inputs.evidence_bundle_digest,
        "vendors_json": inputs.vendors,
        "area_json": inputs.area,
        "safety_fee_json": inputs.safety_fee,
        "settlement_json": inputs.settlement,
        "defect_json": inputs.defect,
        "contract_text": inputs.contract_text,
        "contract_clock_json": inputs.contract_clock,
        "drawing_register_json": inputs.drawing_register,
        "opening_schedule_json": inputs.opening_schedule,
        "digests": {
            "inspect_xlsx_health_json": sha256_hex(health.as_bytes()),
            "diff_xlsx_revisions_json": sha256_hex(diff.as_bytes()),
            "export_change_xlsx_bytes": sha256_hex(&xlsx),
            "seal_ccase_v1_json": sha256_hex(ccase.as_bytes()),
            "verify_ccase_v1_json": sha256_hex(verify.as_bytes()),
            "redact_strict": sha256_hex(redact_strict.as_bytes()),
            "redact_scaled": sha256_hex(redact_scaled.as_bytes()),
            "anonymize_bug_report_json": sha256_hex(anon.as_bytes()),
            "verify_evidence_bundle_json": sha256_hex(verify_evidence.as_bytes()),
            "level_quotes_json": sha256_hex(quote_level.as_bytes()),
            "xray_workbook_json": sha256_hex(xray.as_bytes()),
            "check_area_rounding_parity_json": sha256_hex(area_parity.as_bytes()),
            "calc_safety_management_fee_json": sha256_hex(safety_fee.as_bytes()),
            "audit_completion_settlement_json": sha256_hex(settlement.as_bytes()),
            "classify_defect_liability_json": sha256_hex(defect.as_bytes()),
            "scan_unfair_subcontract_clauses_json": sha256_hex(unfair.as_bytes()),
            "evaluate_contract_clock_json": sha256_hex(contract_clock.as_bytes()),
            "audit_drawing_register_json": sha256_hex(drawing_register.as_bytes()),
            "reconcile_opening_schedule_json": sha256_hex(opening_reconcile.as_bytes()),
            "audit_workbook_rollup_json": sha256_hex(workbook_rollup.as_bytes())
        }
    });
    fs::write(
        out_dir.join("native_golden.json"),
        serde_json::to_string_pretty(&golden)?,
    )?;
    println!("Wrote 20-case native_golden.json to {}", out_dir.display());
    Ok(())
}
