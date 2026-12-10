use arch_schema::{
    DisputeKind, EvidenceHeader, EvidenceLeaf, EvidenceLeafKind, HealthCheckReport, SourceRole,
    seal_evidence_bundle, sha256_hex,
};
use serde_json::json;

pub struct EngineInputs {
    pub vendors: String,
    pub area: String,
    pub safety_fee: String,
    pub settlement: String,
    pub defect: String,
    pub contract_text: &'static str,
    pub contract_clock: String,
    pub drawing_register: String,
    pub opening_schedule: String,
    pub evidence_bundle_json: String,
    pub evidence_bundle_digest: String,
}

fn encode_base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut encoded = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for block in bytes.chunks(3) {
        let a = block[0];
        let b = block.get(1).copied().unwrap_or_default();
        let c = block.get(2).copied().unwrap_or_default();
        encoded.push(char::from(ALPHABET[usize::from(a >> 2)]));
        encoded.push(char::from(
            ALPHABET[usize::from(((a & 0x03) << 4) | (b >> 4))],
        ));
        if block.len() > 1 {
            encoded.push(char::from(
                ALPHABET[usize::from(((b & 0x0f) << 2) | (c >> 6))],
            ));
        } else {
            encoded.push('=');
        }
        if block.len() == 3 {
            encoded.push(char::from(ALPHABET[usize::from(c & 0x3f)]));
        } else {
            encoded.push('=');
        }
    }
    encoded
}

pub fn engine_inputs(
    before: (&[u8], &str),
    after: (&[u8], &str),
    health_json: &str,
) -> Result<EngineInputs, Box<dyn std::error::Error>> {
    let health: HealthCheckReport = serde_json::from_str(health_json)?;
    let mut door = health
        .items
        .first()
        .cloned()
        .ok_or_else(|| std::io::Error::other("Demo health report has no BOQ items"))?;
    door.name = "방화문 SD-01".to_owned();
    door.spec = "900 × 2100".to_owned();
    door.unit = "EA".to_owned();
    door.quantity = "2".to_owned();

    let ev_header = EvidenceHeader {
        format: String::new(),
        bundle_id: "EVB-PARITY-01".to_owned(),
        project: "PRJ-PARITY-01".to_owned(),
        title: "WASM 법적 증거 봉인 비트 동치 검증".to_owned(),
        dispute_kinds: vec![DisputeKind::DesignChange],
        created_at: "2026-11-30T06:00:00Z".to_owned(),
        actor: "parity-bot".to_owned(),
        official_notice: String::new(),
        parents: Vec::new(),
        rule_refs: Vec::new(),
        hash_alg: String::new(),
        leaf_count: 0,
        merkle_root: String::new(),
    };
    let ev_leaves = vec![
        EvidenceLeaf {
            leaf_id: "leaf-01-before".to_owned(),
            kind: EvidenceLeafKind::SourceFile,
            role: Some(SourceRole::BeforeBoq),
            file_name: before.1.to_owned(),
            media_type: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
                .to_owned(),
            sha256: sha256_hex(before.0),
            byte_size: before.0.len() as u64,
            producer: "arch_wasm_boq".to_owned(),
            derived_from: Vec::new(),
            inline_json: None,
        },
        EvidenceLeaf {
            leaf_id: "leaf-02-after".to_owned(),
            kind: EvidenceLeafKind::SourceFile,
            role: Some(SourceRole::AfterBoq),
            file_name: after.1.to_owned(),
            media_type: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
                .to_owned(),
            sha256: sha256_hex(after.0),
            byte_size: after.0.len() as u64,
            producer: "arch_wasm_boq".to_owned(),
            derived_from: Vec::new(),
            inline_json: None,
        },
    ];
    let ev_bundle = seal_evidence_bundle(ev_header, ev_leaves)?;
    let evidence_bundle_digest = ev_bundle.bundle_digest.clone();
    let evidence_bundle_json = serde_json::to_string(&ev_bundle)?;

    Ok(EngineInputs {
        vendors: json!([
            {"vendor_name": "가온건설", "file_name": before.1, "xlsx_b64": encode_base64(before.0)},
            {"vendor_name": "누리건설", "file_name": after.1, "xlsx_b64": encode_base64(after.0)}
        ])
        .to_string(),
        area: json!({
            "rooms": [
                {"floor": "3F", "room_name": "복도", "exact_area_m2": "10.005"},
                {"floor": "3F", "room_name": "회의실", "exact_area_m2": "7.005"}
            ],
            "decimal_places": 2,
            "mode": "HALF_UP"
        })
        .to_string(),
        safety_fee: json!({
            "work_type": "BUILDING",
            "material_cost_krw": "1800000000",
            "direct_labor_cost_krw": "1200000000",
            "owner_supplied_material_cost_krw": "900000000",
            "health_manager_target": false,
            "declared_safety_fee_krw": "95000000"
        })
        .to_string(),
        settlement: json!({
            "lines": [
                {
                    "item": "HEALTH_INSURANCE",
                    "contract_budget_krw": "2000000",
                    "receipt_amount_krw": "1650000",
                    "receipt_includes_vat": true
                },
                {
                    "item": "EMPLOYMENT_INSURANCE",
                    "contract_budget_krw": "500000",
                    "receipt_amount_krw": "400000",
                    "receipt_includes_vat": false
                }
            ],
            "unsettled_advance_deduction_krw": "100000"
        })
        .to_string(),
        defect: json!({
            "report": health,
            "context": {"structure_scale": "ORDINARY_BUILDING"}
        })
        .to_string(),
        contract_text: "제1조 설계변경으로 발생하는 모든 추가공사 비용은 수급사업자가 부담한다.\n\n제2조 모든 민원 처리 비용은 수급사업자가 부담한다.",
        contract_clock: json!({
            "jurisdiction": "NATIONAL",
            "initial_contract_amount_krw": "1500000000",
            "cumulative_increase_krw": "160000000",
            "bid_rate_pct": "84.50",
            "contract_date": "2026-01-15",
            "adjustment_request_date": "2026-04-16",
            "supplement_days": 5,
            "as_of_date": "2026-05-12"
        })
        .to_string(),
        drawing_register: json!({
            "register_rows": [
                {"sheet_no": "A-103", "title": "3층 평면도", "revision": "R02", "issue_date": "2026-05-01"}
            ],
            "files": [
                {"file_name": "A-103_R01_3층평면도.pdf", "parsed_sheet_no": "A103", "parsed_revision": "R01"}
            ],
            "title_blocks": [
                {"sheet_no": "A-103", "title": "3층 평면도", "revision": "R02", "issue_date": "2026-05-01"}
            ]
        })
        .to_string(),
        opening_schedule: json!({
            "drawing_opening_counts": {"SD-01": 3},
            "boq_items": [door]
        })
        .to_string(),
        evidence_bundle_json,
        evidence_bundle_digest,
    })
}
