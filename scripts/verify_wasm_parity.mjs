import fs from "node:fs";
import path from "node:path";
import crypto from "node:crypto";
import { createRequire } from "node:module";

const target = process.env.CARGO_TARGET_DIR || path.join(import.meta.dirname, "..", "target");
const dir = path.resolve(process.argv[2] || path.join(target, "wasm_parity_node"));
const require = createRequire(import.meta.url);
const wasm = require(path.join(dir, "archos_boq_node.js"));

const golden = JSON.parse(fs.readFileSync(path.join(dir, "native_golden.json"), "utf8"));
const before = new Uint8Array(fs.readFileSync(path.join(dir, "before.xlsx")));
const after = new Uint8Array(fs.readFileSync(path.join(dir, "after.xlsx")));
const rollup = new Uint8Array(fs.readFileSync(path.join(dir, "rollup.xlsx")));

const sha256 = (data) =>
  crypto
    .createHash("sha256")
    .update(typeof data === "string" ? Buffer.from(data, "utf8") : Buffer.from(data))
    .digest("hex");

const health = wasm.inspect_xlsx_health_json(before, golden.before_name);
const diff = wasm.diff_xlsx_revisions_json(
  before,
  golden.before_name,
  after,
  golden.after_name,
  "PRJ-PARITY-01"
);
const xlsx = wasm.export_change_xlsx_bytes(
  before,
  golden.before_name,
  after,
  golden.after_name,
  "PRJ-PARITY-01"
);
const ccase = wasm.seal_ccase_v1_json(
  before,
  golden.before_name,
  after,
  golden.after_name,
  "PRJ-PARITY-01",
  "CC-PARITY-01",
  "WASM 비트 일치 검증",
  "parity-bot",
  "2026-11-30T06:00:00Z"
);
const verify = wasm.verify_ccase_v1_json(ccase);
const redactStrict = wasm.redact_boq_for_ai_json(before, golden.before_name, golden.strict_policy);
const redactScaled = wasm.redact_boq_for_ai_json(before, golden.before_name, golden.scaled_policy);
const anon = wasm.anonymize_bug_report_json(before, golden.before_name);
const verifyEvidence = wasm.verify_evidence_bundle_json(
  golden.evidence_bundle_json,
  golden.evidence_bundle_digest
);
const quoteLevel = wasm.level_quotes_json(golden.vendors_json);
const xray = wasm.xray_workbook_json(before, golden.before_name);
const areaParity = wasm.check_area_rounding_parity_json(golden.area_json);
const safetyFee = wasm.calc_safety_management_fee_json(golden.safety_fee_json);
const settlement = wasm.audit_completion_settlement_json(golden.settlement_json);
const defect = wasm.classify_defect_liability_json(golden.defect_json);
const unfair = wasm.scan_unfair_subcontract_clauses_json(golden.contract_text);
const contractClock = wasm.evaluate_contract_clock_json(golden.contract_clock_json);
const drawingRegister = wasm.audit_drawing_register_json(golden.drawing_register_json);
const openingReconcile = wasm.reconcile_opening_schedule_json(golden.opening_schedule_json);
const workbookRollup = wasm.audit_workbook_rollup_json(rollup, golden.rollup_name);

const actual = {
  inspect_xlsx_health_json: sha256(health),
  diff_xlsx_revisions_json: sha256(diff),
  export_change_xlsx_bytes: sha256(xlsx),
  seal_ccase_v1_json: sha256(ccase),
  verify_ccase_v1_json: sha256(verify),
  redact_strict: sha256(redactStrict),
  redact_scaled: sha256(redactScaled),
  anonymize_bug_report_json: sha256(anon),
  verify_evidence_bundle_json: sha256(verifyEvidence),
  level_quotes_json: sha256(quoteLevel),
  xray_workbook_json: sha256(xray),
  check_area_rounding_parity_json: sha256(areaParity),
  calc_safety_management_fee_json: sha256(safetyFee),
  audit_completion_settlement_json: sha256(settlement),
  classify_defect_liability_json: sha256(defect),
  scan_unfair_subcontract_clauses_json: sha256(unfair),
  evaluate_contract_clock_json: sha256(contractClock),
  audit_drawing_register_json: sha256(drawingRegister),
  reconcile_opening_schedule_json: sha256(openingReconcile),
  audit_workbook_rollup_json: sha256(workbookRollup),
};

let failures = 0;
const EXPECTED_COUNT = 20;
const expectedKeys = Object.keys(actual).sort();
const goldenDigests =
  golden && typeof golden.digests === "object" && golden.digests !== null ? golden.digests : {};
const goldenKeys = Object.keys(goldenDigests).sort();

// COS audit 2eb73ebf P2-02: strictly enforce exact 20-key set equality BEFORE digest comparison
// so a truncated or empty `golden.digests` can NEVER silently pass!
if (expectedKeys.length !== EXPECTED_COUNT) {
  console.error(
    `FAIL  parity_key_count_mismatch: actual has ${expectedKeys.length} keys (expected ${EXPECTED_COUNT})`
  );
  failures += 1;
}
const missingInGolden = expectedKeys.filter((k) => !Object.prototype.hasOwnProperty.call(goldenDigests, k));
const extraInGolden = goldenKeys.filter((k) => !Object.prototype.hasOwnProperty.call(actual, k));
if (
  goldenKeys.length !== EXPECTED_COUNT ||
  missingInGolden.length > 0 ||
  extraInGolden.length > 0
) {
  console.error(
    `FAIL  golden_key_set_mismatch: golden has ${goldenKeys.length} keys (expected ${EXPECTED_COUNT}); missing=[${missingInGolden.join(", ")}] extra=[${extraInGolden.join(", ")}]`
  );
  failures += 1;
} else {
  console.log(`PASS  parity_key_set_exact  (${EXPECTED_COUNT}/${EXPECTED_COUNT} required keys verified)`);
}

for (const key of expectedKeys) {
  const expectedHash = goldenDigests[key];
  const got = actual[key];
  const ok = typeof expectedHash === "string" && expectedHash.length === 64 && got === expectedHash;
  console.log(`${ok ? "PASS" : "FAIL"}  ${key}  ${got}`);
  if (!ok) {
    console.error(`   expected: ${expectedHash}`);
    failures += 1;
  }
}

// Extra WASM canary #1: alpha == 1.00 MUST be rejected inside WASM too!
const badAlpha = wasm.redact_boq_for_ai_json(
  before,
  golden.before_name,
  JSON.stringify({
    price_mode: { mode: "SCALED_RATIO", alpha_decimal: "1.00" },
    quarantine_free_text: true,
    custom_entities: [],
  })
);
if (!badAlpha.includes('"ok":false')) {
  console.error("FAIL  wasm_rejects_alpha_one", badAlpha);
  failures += 1;
} else {
  console.log("PASS  wasm_rejects_alpha_one  rejected");
}

// Extra WASM canary #2: malformed JSON / duplicate key / bad base64 fail closed cleanly!
const failClosedGuards = [
  ["wasm_level_quotes_bad_b64", wasm.level_quotes_json('[{"vendor_name":"A","file_name":"a.xlsx","xlsx_b64":"!!!"},{"vendor_name":"B","file_name":"b.xlsx","xlsx_b64":"AAAA"}]')],
  ["wasm_area_dup_key", wasm.check_area_rounding_parity_json('{"rooms":[],"decimal_places":2,"mode":"HALF_UP","mode":"TRUNCATE_DOWN"}')],
  ["wasm_safety_bad_json", wasm.calc_safety_management_fee_json("{}")],
  ["wasm_rollup_bad_xlsx", wasm.audit_workbook_rollup_json(new Uint8Array([1, 2, 3]), "bad.xlsx")],
];
for (const [label, out] of failClosedGuards) {
  if (!out.includes('"ok":false')) {
    console.error(`FAIL  ${label}`, out);
    failures += 1;
  } else {
    console.log(`PASS  ${label}  rejected`);
  }
}

if (failures > 0) {
  process.exit(1);
}
console.log(
  `\nNATIVE_VS_WASM_BIT_PARITY_PASS (${expectedKeys.length}/${EXPECTED_COUNT} SHA-256 + exact key-set + alpha=1 & fail-closed guards)`
);
