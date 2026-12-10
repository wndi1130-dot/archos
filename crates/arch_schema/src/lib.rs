//! ArchOS Typed Domain IR, Common Domain Validators, and `.ccase` v1 verifier.
//!
//! Pure Sans-IO crate: zero network dependencies, `unsafe_code = "forbid"`, WASM-ready.
//! All monetary and quantity arithmetic uses `pydecimal` with `trap_inexact = true` (60-digit
//! exact contract — silent rounding overflow is rejected as an error).

pub mod evidence;
pub use evidence::{
    DisputeKind, EVIDENCE_FORMAT, EVIDENCE_HASH_ALG, EvidenceAttachment, EvidenceBundleV1,
    EvidenceHeader, EvidenceLeaf, EvidenceLeafKind, EvidenceVerificationReport,
    EvidenceVerifyOptions, MAX_EVIDENCE_BUNDLE_BYTES, MAX_EVIDENCE_LEAVES, MerkleInclusionProof,
    RuleRef as EvidenceRuleRef, leaf_hash, merkle_inclusion_proof, merkle_root,
    seal_evidence_bundle, verify_evidence_bundle, verify_inclusion, verify_inclusion_for_leaf,
};

use pydecimal::{Context, Decimal, Rounding};
use serde::de::{self, Deserializer, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fmt;

pub const HEALTH_FORMAT: &str = "archos-boq-health-1";
pub const DIFF_FORMAT: &str = "archos-boq-diff-1";
pub const QUOTE_LEVEL_FORMAT: &str = "archos-quote-level-1";
pub const CCASE_FORMAT: &str = "archos-ccase-1";
pub const OFFICIAL_NOTICE: &str = "공식 인허가·계약 확정이 아닌 보조 검증 기록입니다. 도면·내역 원본을 자동 수정하거나 발행하지 않습니다.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SchemaError {
    pub code: &'static str,
    pub message: String,
}

impl SchemaError {
    pub fn invalid(msg: impl Into<String>) -> Self {
        Self {
            code: "INVALID",
            message: msg.into(),
        }
    }
}

impl fmt::Display for SchemaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for SchemaError {}

/// Exact decimal context (60-digit precision, `trap_inexact = true` so silent rounding fails closed).
#[must_use]
pub fn decimal_ctx() -> Context {
    Context {
        precision: 60,
        emin: -999_999,
        emax: 999_999,
        rounding: Rounding::HalfEven,
        trap_inexact: true,
    }
}

/// Rounding-capable context explicitly used ONLY where quantization is intentionally requested.
#[must_use]
pub fn quantize_ctx() -> Context {
    Context {
        precision: 60,
        emin: -999_999,
        emax: 999_999,
        rounding: Rounding::HalfEven,
        trap_inexact: false,
    }
}

/// Maximum allowed absolute exponent / adjusted exponent for `parse_decimal` (guards against
/// `1e999999999999` OOM panics on native and silent `usize::try_from` truncation on WASM32).
pub const MAX_DECIMAL_EXPONENT_ABS: i64 = 64;

/// Format a `Decimal` into canonical plain decimal string without trailing fractional zeros.
#[must_use]
pub fn decimal_to_canonical(d: &Decimal) -> String {
    if d.is_zero() {
        return "0".to_owned();
    }
    let s = d.format_f();
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        s
    }
}

/// Parse a finite plain/scientific decimal string strictly rejecting NaN/Infinity/whitespace bloat
/// and pathological exponents (`|exponent| > 64` or `|adjusted| > 64`).
pub fn parse_decimal(s: &str) -> Result<Decimal, SchemaError> {
    let trimmed = s.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return Err(SchemaError::invalid("decimal text length out of range"));
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+' | b'e' | b'E'))
    {
        return Err(SchemaError::invalid(format!(
            "forbidden decimal characters: {trimmed}"
        )));
    }
    let parsed = Decimal::parse(trimmed)
        .map_err(|_| SchemaError::invalid(format!("invalid decimal: {trimmed}")))?;
    if parsed.exponent().abs() > MAX_DECIMAL_EXPONENT_ABS
        || parsed.adjusted().abs() > MAX_DECIMAL_EXPONENT_ABS
    {
        return Err(SchemaError::invalid(format!(
            "decimal exponent out of safe range (+/-{MAX_DECIMAL_EXPONENT_ABS}): {trimmed}"
        )));
    }
    Ok(parsed)
}

/// Verify that `s` is already in strict canonical decimal form (`"0"`, `"-12.5"`, `"1000"`).
pub fn require_canonical_decimal(s: &str, field: &str) -> Result<Decimal, SchemaError> {
    if s != s.trim() || s.contains(['e', 'E', '+']) {
        return Err(SchemaError::invalid(format!(
            "{field}: non-canonical decimal syntax ({s})"
        )));
    }
    let d = parse_decimal(s)?;
    let canon = decimal_to_canonical(&d);
    if canon != s {
        return Err(SchemaError::invalid(format!(
            "{field}: non-canonical decimal ({s} != {canon})"
        )));
    }
    Ok(d)
}

/// Add two decimal strings with strict exactness (`trap_inexact = true`).
pub fn dec_add(a: &str, b: &str) -> Result<String, SchemaError> {
    let da = parse_decimal(a)?;
    let db = parse_decimal(b)?;
    let sum = decimal_ctx()
        .add(&da, &db)
        .map_err(|e| SchemaError::invalid(format!("exact decimal add failed: {e}")))?;
    Ok(decimal_to_canonical(&sum))
}

/// Subtract `a - b` with strict exactness (`trap_inexact = true`).
pub fn dec_sub(a: &str, b: &str) -> Result<String, SchemaError> {
    let da = parse_decimal(a)?;
    let db = parse_decimal(b)?;
    let diff = decimal_ctx()
        .sub(&da, &db)
        .map_err(|e| SchemaError::invalid(format!("exact decimal sub failed: {e}")))?;
    Ok(decimal_to_canonical(&diff))
}

/// Multiply `a * b` with strict exactness (`trap_inexact = true`).
pub fn dec_mul(a: &str, b: &str) -> Result<String, SchemaError> {
    let da = parse_decimal(a)?;
    let db = parse_decimal(b)?;
    let prod = decimal_ctx()
        .mul(&da, &db)
        .map_err(|e| SchemaError::invalid(format!("exact decimal mul failed: {e}")))?;
    Ok(decimal_to_canonical(&prod))
}

/// Lowercase hex SHA-256 of arbitrary bytes.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Constant-time string comparison for digest verification.
#[must_use]
pub fn constant_time_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Serialize any `Serialize` value into recursively key-sorted compact UTF-8 JSON bytes.
pub fn canonical_json_bytes<T: Serialize>(value: &T) -> Result<Vec<u8>, SchemaError> {
    let mut v = serde_json::to_value(value)
        .map_err(|e| SchemaError::invalid(format!("json encode failed: {e}")))?;
    v.sort_all_objects();
    serde_json::to_vec(&v).map_err(|e| SchemaError::invalid(format!("canonical json failed: {e}")))
}

/// Compute SHA-256 hex digest of any `Serialize` value's canonical JSON representation.
pub fn canonical_digest<T: Serialize>(value: &T) -> Result<String, SchemaError> {
    Ok(sha256_hex(&canonical_json_bytes(value)?))
}

/// Reject any JSON document containing duplicate keys in any object at any depth.
struct NoDupJson;

impl<'de> Deserialize<'de> for NoDupJson {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct NoDupVisitor;
        impl<'de> Visitor<'de> for NoDupVisitor {
            type Value = NoDupJson;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("any valid JSON value without duplicate object keys")
            }
            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                Ok(NoDupJson)
            }
            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                Ok(NoDupJson)
            }
            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                Ok(NoDupJson)
            }
            fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                Ok(NoDupJson)
            }
            fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
                Ok(NoDupJson)
            }
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(NoDupJson)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<NoDupJson>()?.is_some() {}
                Ok(NoDupJson)
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut seen = BTreeSet::new();
                while let Some(k) = map.next_key::<String>()? {
                    if !seen.insert(k.clone()) {
                        return Err(de::Error::custom(format!("DUPLICATE_JSON_KEY: {k}")));
                    }
                    let _: NoDupJson = map.next_value()?;
                }
                Ok(NoDupJson)
            }
        }
        deserializer.deserialize_any(NoDupVisitor)
    }
}

pub fn check_no_duplicate_json_keys(json_bytes: &[u8]) -> Result<(), SchemaError> {
    let _: NoDupJson = serde_json::from_slice(json_bytes)
        .map_err(|e| SchemaError::invalid(format!("json strict parse error: {e}")))?;
    Ok(())
}

#[must_use]
pub fn is_lower_hex_64(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[must_use]
pub fn is_lower_hex_128(s: &str) -> bool {
    s.len() == 128
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Canonical unit compatibility normalizer shared across `arch_boq` and `arch_schema`.
#[must_use]
pub fn norm_unit_compat(u: &str) -> String {
    let trimmed = u.trim().to_lowercase();
    match trimmed.as_str() {
        "㎡" | "m²" | "m2" => "m2".to_owned(),
        "㎥" | "m³" | "m3" => "m3".to_owned(),
        _ => trimmed.split_whitespace().collect::<Vec<_>>().join(" "),
    }
}

fn days_in_month(year: u32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            let leap =
                (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400);
            if leap { 29 } else { 28 }
        }
        _ => 0,
    }
}

/// Strict RFC-3339 UTC/offset timestamp validation (`YYYY-MM-DDTHH:MM:SSZ` or `±HH:MM`)
/// with real Gregorian calendar day-per-month (including leap years) and offset bounds (`±23:59`).
#[must_use]
pub fn is_valid_rfc3339(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() < 20 {
        return false;
    }
    let digits = |idxs: &[usize]| {
        idxs.iter()
            .all(|&i| b.get(i).is_some_and(u8::is_ascii_digit))
    };
    if !digits(&[0, 1, 2, 3, 5, 6, 8, 9, 11, 12, 14, 15, 17, 18]) {
        return false;
    }
    if b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' || b[16] != b':' {
        return false;
    }
    let year: u32 = s[0..4].parse().unwrap_or(0);
    let month: u32 = s[5..7].parse().unwrap_or(0);
    let day: u32 = s[8..10].parse().unwrap_or(0);
    let hour: u32 = s[11..13].parse().unwrap_or(99);
    let min: u32 = s[14..16].parse().unwrap_or(99);
    let sec: u32 = s[17..19].parse().unwrap_or(99);
    let max_day = days_in_month(year, month);
    if max_day == 0 || day == 0 || day > max_day || hour > 23 || min > 59 || sec > 59 {
        return false;
    }
    let mut rest = &s[19..];
    if let Some(after_dot) = rest.strip_prefix('.') {
        let frac_len = after_dot.bytes().take_while(u8::is_ascii_digit).count();
        if frac_len == 0 || frac_len > 9 {
            return false;
        }
        rest = &after_dot[frac_len..];
    }
    if rest == "Z" {
        return true;
    }
    let rb = rest.as_bytes();
    if rb.len() != 6
        || !matches!(rb[0], b'+' | b'-')
        || !rb[1].is_ascii_digit()
        || !rb[2].is_ascii_digit()
        || rb[3] != b':'
        || !rb[4].is_ascii_digit()
        || !rb[5].is_ascii_digit()
    {
        return false;
    }
    let off_h: u32 = rest[1..3].parse().unwrap_or(99);
    let off_m: u32 = rest[4..6].parse().unwrap_or(99);
    off_h <= 23 && off_m <= 59
}

/// Standard Korean architectural opening prefixes shared across SVG blueprint ingestion
/// (`arch_reality`) and BOQ opening schedule reconciliation (`arch_boq`).
pub const OPENING_TAG_PREFIXES: [&str; 13] = [
    "WD", "AD", "SD", "FD", "PD", "AW", "SW", "PW", "WW", "GW", "MW", "DW", "SH",
];

/// Canonicalize a Korean architectural opening tag (e.g. `"wd-01"`, `"WD1"` -> `"WD-1"`,
/// `"AW101"` -> `"AW-101"`).
///
/// Returns `None` for non-opening tokens such as rebar steel grades (`SD300`/`SD400`/`SD500`/`SD600`),
/// sheet numbers (`A-101`), or rebar diameters (`D13`).
#[must_use]
pub fn canonicalize_opening_tag(raw: &str) -> Option<String> {
    let trimmed = raw.trim().to_ascii_uppercase();
    if trimmed.len() < 3 || trimmed.len() > 10 {
        return None;
    }
    for prefix in OPENING_TAG_PREFIXES {
        let Some(rest) = trimmed.strip_prefix(prefix) else {
            continue;
        };
        let (has_hyphen, body) = if let Some(b) = rest.strip_prefix('-') {
            (true, b)
        } else {
            (false, rest)
        };
        if body.is_empty() {
            return None;
        }
        let mut digit_end = 0usize;
        for b in body.bytes() {
            if b.is_ascii_digit() {
                digit_end += 1;
            } else {
                break;
            }
        }
        if digit_end == 0 {
            return None;
        }
        let digits = &body[..digit_end];
        let suffix = &body[digit_end..];
        if suffix.len() > 1
            || (!suffix.is_empty() && !suffix.bytes().all(|b| b.is_ascii_alphabetic()))
        {
            return None;
        }
        // Guard against Korean rebar steel grades (SD300/SD400/SD500/SD600) while preserving
        // legitimate 3-digit non-hyphenated opening codes like AW101 / WD101 (Fable P2-10).
        if prefix == "SD" && !has_hyphen && digits.len() >= 3 {
            return None;
        }
        if digits.len() > 3 {
            return None;
        }
        let num_norm = digits.trim_start_matches('0');
        let num_str = if num_norm.is_empty() { "0" } else { num_norm };
        return Some(format!("{prefix}-{num_str}{suffix}"));
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SourceRole {
    BeforeBoq,
    AfterBoq,
    Quote,
    BeforePlan,
    AfterPlan,
    FieldPhoto,
    Attachment,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceRef {
    pub role: SourceRole,
    pub file_name: String,
    pub sha256: String,
    pub byte_size: u64,
    pub media_type: String,
}

// ============================================================================
// 1. Construction BOQ Health Checker IR
// ============================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Severity {
    Error,
    Warning,
    Info,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HealthFinding {
    pub severity: Severity,
    pub code: String,
    pub cell_ref: String,
    pub row: Option<u32>,
    pub item_name: Option<String>,
    pub declared: Option<String>,
    pub expected: Option<String>,
    pub delta: Option<String>,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoqItemView {
    pub row: u32,
    pub line_key: String,
    pub path: Vec<String>,
    pub name: String,
    pub spec: String,
    pub unit: String,
    pub quantity: String,
    pub material_price: Option<String>,
    pub labor_price: Option<String>,
    pub expense_price: Option<String>,
    pub total_unit_price: Option<String>,
    pub declared_total: Option<String>,
    pub recomputed_total: Option<String>,
    pub mismatch_delta: Option<String>,
    pub price_basis: String,
    pub flags: Vec<String>,
    pub note: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HealthSummary {
    pub total_rows: usize,
    pub item_count: usize,
    pub error_count: usize,
    pub warning_count: usize,
    pub info_count: usize,
    pub declared_total: Option<String>,
    pub recomputed_total: String,
    pub total_mismatch_delta: Option<String>,
    pub inferred_rounding: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HealthCheckReport {
    pub format: String,
    pub official_notice: String,
    pub file_name: String,
    pub file_sha256: String,
    pub byte_size: u64,
    pub producer: Option<String>,
    pub formula_cache: String,
    pub sheet_names: Vec<String>,
    pub selected_sheet: String,
    pub status: String,
    pub header_rows: Option<[u32; 2]>,
    pub summary: HealthSummary,
    pub findings: Vec<HealthFinding>,
    pub items: Vec<BoqItemView>,
}

// ============================================================================
// 2. BOQ Revision Git Diff IR
// ============================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DiffStatus {
    Same,
    Changed,
    Added,
    Removed,
    NeedsReview,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MatchKind {
    ExactKey,
    ExactNameSpec,
    FuzzyName,
    Unmatched,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiffRow {
    pub status: DiffStatus,
    pub match_kind: MatchKind,
    pub line_key: String,
    pub path: Vec<String>,
    pub name: String,
    pub spec: String,
    pub unit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_spec: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_unit: Option<String>,
    pub before_row: Option<u32>,
    pub after_row: Option<u32>,
    pub before_qty: Option<String>,
    pub after_qty: Option<String>,
    pub delta_qty: Option<String>,
    pub before_unit_price: Option<String>,
    pub after_unit_price: Option<String>,
    pub before_amount: String,
    pub after_amount: String,
    pub delta_amount: String,
    pub reason_tags: Vec<String>,
    pub needs_human: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoqDiffSummary {
    pub before_total: String,
    pub after_total: String,
    pub delta_total: String,
    pub quantity_effect_total: String,
    pub price_effect_total: String,
    pub unit_change_unclassified_total: String,
    pub added_total: String,
    pub removed_total: String,
    pub added_count: usize,
    pub removed_count: usize,
    pub changed_count: usize,
    pub unchanged_count: usize,
    pub needs_human_count: usize,
    pub source_health_error_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoqDiffReport {
    pub format: String,
    pub official_notice: String,
    pub project: String,
    pub before_source: SourceRef,
    pub after_source: SourceRef,
    pub before_sheet: String,
    pub after_sheet: String,
    pub summary: BoqDiffSummary,
    pub rows: Vec<DiffRow>,
}

struct ComputedDiffFactors {
    quantity_effect_total: String,
    price_effect_total: String,
    unit_change_unclassified_total: String,
    added_total: String,
    removed_total: String,
}

/// Common Domain Validator for `BoqDiffReport` (used by Export, Seal, and HTTP API boundaries).
/// Recomputes per-row `delta_qty`, row totals, summary counts, and EVERY individual algebraic
/// factor (`quantity_effect_total`, `price_effect_total`, `unit_change_unclassified_total`,
/// `added_total`, `removed_total`) directly from `diff.rows` (C-02 full fix).
pub fn validate_boq_diff_report(diff: &BoqDiffReport) -> Result<(), SchemaError> {
    if diff.format != DIFF_FORMAT {
        return Err(SchemaError::invalid(format!(
            "unexpected diff format: {}",
            diff.format
        )));
    }
    if diff.official_notice != OFFICIAL_NOTICE {
        return Err(SchemaError::invalid("official_notice mismatch"));
    }
    if diff.project.trim().is_empty() || diff.project.len() > 128 {
        return Err(SchemaError::invalid("invalid project identifier"));
    }
    if !is_lower_hex_64(&diff.before_source.sha256) || !is_lower_hex_64(&diff.after_source.sha256) {
        return Err(SchemaError::invalid("invalid source sha256"));
    }
    let computed = validate_diff_rows_and_totals(
        &diff.rows,
        &diff.summary.before_total,
        &diff.summary.after_total,
        &diff.summary.delta_total,
        diff.summary.added_count,
        diff.summary.removed_count,
        diff.summary.changed_count,
        diff.summary.unchanged_count,
        diff.summary.needs_human_count,
    )?;

    let _ =
        require_canonical_decimal(&diff.summary.quantity_effect_total, "quantity_effect_total")?;
    let _ = require_canonical_decimal(&diff.summary.price_effect_total, "price_effect_total")?;
    let _ = require_canonical_decimal(
        &diff.summary.unit_change_unclassified_total,
        "unit_change_unclassified_total",
    )?;
    let _ = require_canonical_decimal(&diff.summary.added_total, "added_total")?;
    let _ = require_canonical_decimal(&diff.summary.removed_total, "removed_total")?;

    if computed.quantity_effect_total != diff.summary.quantity_effect_total {
        return Err(SchemaError::invalid(format!(
            "quantity_effect_total mismatch: computed={} vs recorded={}",
            computed.quantity_effect_total, diff.summary.quantity_effect_total
        )));
    }
    if computed.price_effect_total != diff.summary.price_effect_total {
        return Err(SchemaError::invalid(format!(
            "price_effect_total mismatch: computed={} vs recorded={}",
            computed.price_effect_total, diff.summary.price_effect_total
        )));
    }
    if computed.unit_change_unclassified_total != diff.summary.unit_change_unclassified_total {
        return Err(SchemaError::invalid(format!(
            "unit_change_unclassified_total mismatch: computed={} vs recorded={}",
            computed.unit_change_unclassified_total, diff.summary.unit_change_unclassified_total
        )));
    }
    if computed.added_total != diff.summary.added_total {
        return Err(SchemaError::invalid(format!(
            "added_total mismatch: computed={} vs recorded={}",
            computed.added_total, diff.summary.added_total
        )));
    }
    if computed.removed_total != diff.summary.removed_total {
        return Err(SchemaError::invalid(format!(
            "removed_total mismatch: computed={} vs recorded={}",
            computed.removed_total, diff.summary.removed_total
        )));
    }

    let mut factor_sum = dec_add(
        &diff.summary.quantity_effect_total,
        &diff.summary.price_effect_total,
    )?;
    factor_sum = dec_add(&factor_sum, &diff.summary.unit_change_unclassified_total)?;
    factor_sum = dec_add(&factor_sum, &diff.summary.added_total)?;
    factor_sum = dec_add(&factor_sum, &diff.summary.removed_total)?;
    if factor_sum != diff.summary.delta_total {
        return Err(SchemaError::invalid(format!(
            "factor sum ({factor_sum}) != delta_total ({})",
            diff.summary.delta_total
        )));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn validate_diff_rows_and_totals(
    rows: &[DiffRow],
    before_total: &str,
    after_total: &str,
    delta_total: &str,
    added_count: usize,
    removed_count: usize,
    changed_count: usize,
    unchanged_count: usize,
    needs_human_count: usize,
) -> Result<ComputedDiffFactors, SchemaError> {
    let _ = require_canonical_decimal(before_total, "before_total")?;
    let _ = require_canonical_decimal(after_total, "after_total")?;
    let _ = require_canonical_decimal(delta_total, "delta_total")?;

    let expected_after = dec_add(before_total, delta_total)?;
    if expected_after != after_total {
        return Err(SchemaError::invalid(format!(
            "summary conservation failed: before({before_total}) + delta({delta_total}) = {expected_after} != after({after_total})"
        )));
    }

    let mut sum_before = "0".to_owned();
    let mut sum_after = "0".to_owned();
    let mut sum_delta = "0".to_owned();
    let mut qty_effect_total = "0".to_owned();
    let mut price_effect_total = "0".to_owned();
    let mut unit_change_unclassified_total = "0".to_owned();
    let mut added_total = "0".to_owned();
    let mut removed_total = "0".to_owned();
    let mut c_added = 0usize;
    let mut c_removed = 0usize;
    let mut c_changed = 0usize;
    let mut c_unchanged = 0usize;
    let mut c_needs_human = 0usize;

    for (idx, row) in rows.iter().enumerate() {
        let _ =
            require_canonical_decimal(&row.before_amount, &format!("rows[{idx}].before_amount"))?;
        let _ = require_canonical_decimal(&row.after_amount, &format!("rows[{idx}].after_amount"))?;
        let _ = require_canonical_decimal(&row.delta_amount, &format!("rows[{idx}].delta_amount"))?;
        if let Some(ref q) = row.before_qty {
            let _ = parse_decimal(q)?;
        }
        if let Some(ref q) = row.after_qty {
            let _ = parse_decimal(q)?;
        }
        if let Some(ref q) = row.delta_qty {
            let _ = parse_decimal(q)?;
        }
        if let Some(ref p) = row.before_unit_price {
            let _ = parse_decimal(p)?;
        }
        if let Some(ref p) = row.after_unit_price {
            let _ = parse_decimal(p)?;
        }

        let row_expected_after = dec_add(&row.before_amount, &row.delta_amount)?;
        if row_expected_after != row.after_amount {
            return Err(SchemaError::invalid(format!(
                "rows[{idx}] conservation failed: {} + {} != {}",
                row.before_amount, row.delta_amount, row.after_amount
            )));
        }

        match row.status {
            DiffStatus::Added => {
                if row.before_amount != "0" || row.before_row.is_some() || row.before_qty.is_some()
                {
                    return Err(SchemaError::invalid(format!(
                        "rows[{idx}] ADDED row must have before_amount=0, before_row=None, before_qty=None"
                    )));
                }
                let Some(ref aq) = row.after_qty else {
                    return Err(SchemaError::invalid(format!(
                        "rows[{idx}] ADDED row requires after_qty"
                    )));
                };
                let exp_dq = dec_sub(aq, "0")?;
                let got_dq = row
                    .delta_qty
                    .as_deref()
                    .map(|s| parse_decimal(s).map(|d| decimal_to_canonical(&d)))
                    .transpose()?;
                if got_dq.as_deref() != Some(exp_dq.as_str()) {
                    return Err(SchemaError::invalid(format!(
                        "rows[{idx}] ADDED delta_qty mismatch: expected {exp_dq}"
                    )));
                }
                added_total = dec_add(&added_total, &row.delta_amount)?;
                c_added += 1;
            }
            DiffStatus::Removed => {
                if row.after_amount != "0" || row.after_row.is_some() || row.after_qty.is_some() {
                    return Err(SchemaError::invalid(format!(
                        "rows[{idx}] REMOVED row must have after_amount=0, after_row=None, after_qty=None"
                    )));
                }
                let Some(ref bq) = row.before_qty else {
                    return Err(SchemaError::invalid(format!(
                        "rows[{idx}] REMOVED row requires before_qty"
                    )));
                };
                let exp_dq = dec_sub("0", bq)?;
                let got_dq = row
                    .delta_qty
                    .as_deref()
                    .map(|s| parse_decimal(s).map(|d| decimal_to_canonical(&d)))
                    .transpose()?;
                if got_dq.as_deref() != Some(exp_dq.as_str()) {
                    return Err(SchemaError::invalid(format!(
                        "rows[{idx}] REMOVED delta_qty mismatch: expected {exp_dq}"
                    )));
                }
                removed_total = dec_add(&removed_total, &row.delta_amount)?;
                c_removed += 1;
            }
            DiffStatus::Same | DiffStatus::Changed | DiffStatus::NeedsReview => {
                if row.status == DiffStatus::Same && row.delta_amount != "0" {
                    return Err(SchemaError::invalid(format!(
                        "rows[{idx}] SAME row must have delta_amount=0"
                    )));
                }
                if row.status == DiffStatus::NeedsReview && !row.needs_human {
                    return Err(SchemaError::invalid(format!(
                        "rows[{idx}] NEEDS_REVIEW row must set needs_human=true"
                    )));
                }
                let unit_changed = row
                    .before_unit
                    .as_deref()
                    .is_some_and(|bu| norm_unit_compat(bu) != norm_unit_compat(&row.unit));
                if unit_changed {
                    if row.delta_qty.is_some() {
                        return Err(SchemaError::invalid(format!(
                            "rows[{idx}] unit-changed row must have delta_qty=None"
                        )));
                    }
                    unit_change_unclassified_total =
                        dec_add(&unit_change_unclassified_total, &row.delta_amount)?;
                } else {
                    let (Some(bq), Some(aq)) =
                        (row.before_qty.as_deref(), row.after_qty.as_deref())
                    else {
                        return Err(SchemaError::invalid(format!(
                            "rows[{idx}] matched row requires both before_qty and after_qty"
                        )));
                    };
                    let exp_dq = dec_sub(aq, bq)?;
                    let got_dq = row
                        .delta_qty
                        .as_deref()
                        .map(|s| parse_decimal(s).map(|d| decimal_to_canonical(&d)))
                        .transpose()?;
                    if got_dq.as_deref() != Some(exp_dq.as_str()) {
                        return Err(SchemaError::invalid(format!(
                            "rows[{idx}] delta_qty mismatch: expected {exp_dq}, got {:?}",
                            row.delta_qty
                        )));
                    }
                    let qty_eff = match row.before_unit_price.as_deref() {
                        Some(bp) => dec_mul(&exp_dq, bp)?,
                        None => "0".to_owned(),
                    };
                    let price_eff = dec_sub(&row.delta_amount, &qty_eff)?;
                    qty_effect_total = dec_add(&qty_effect_total, &qty_eff)?;
                    price_effect_total = dec_add(&price_effect_total, &price_eff)?;
                }
                match row.status {
                    DiffStatus::Same => c_unchanged += 1,
                    DiffStatus::Changed => c_changed += 1,
                    DiffStatus::NeedsReview => {
                        if row.delta_amount != "0" || !row.reason_tags.is_empty() {
                            c_changed += 1;
                        } else {
                            c_unchanged += 1;
                        }
                    }
                    _ => {}
                }
            }
        }
        if row.needs_human {
            c_needs_human += 1;
        }

        sum_before = dec_add(&sum_before, &row.before_amount)?;
        sum_after = dec_add(&sum_after, &row.after_amount)?;
        sum_delta = dec_add(&sum_delta, &row.delta_amount)?;
    }

    if sum_before != before_total || sum_after != after_total || sum_delta != delta_total {
        return Err(SchemaError::invalid(format!(
            "row sum mismatch: rows=({sum_before},{sum_after},{sum_delta}) vs summary=({before_total},{after_total},{delta_total})"
        )));
    }
    if c_added != added_count
        || c_removed != removed_count
        || c_changed != changed_count
        || c_unchanged != unchanged_count
        || c_needs_human != needs_human_count
    {
        return Err(SchemaError::invalid(format!(
            "summary count mismatch: computed=(add:{c_added},rem:{c_removed},chg:{c_changed},same:{c_unchanged},nh:{c_needs_human}) vs recorded=(add:{added_count},rem:{removed_count},chg:{changed_count},same:{unchanged_count},nh:{needs_human_count})"
        )));
    }
    Ok(ComputedDiffFactors {
        quantity_effect_total: qty_effect_total,
        price_effect_total,
        unit_change_unclassified_total,
        added_total,
        removed_total,
    })
}

// ============================================================================
// 3. Subcontractor Quote Leveling (Bid Leveling) IR
// ============================================================================

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VendorSummary {
    pub vendor_name: String,
    pub file_name: String,
    pub file_sha256: String,
    pub selected_sheet: String,
    pub item_count: usize,
    pub recomputed_total: String,
    pub missing_item_count: usize,
    pub outlier_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VendorQuoteCell {
    pub vendor_name: String,
    pub present: bool,
    pub row: Option<u32>,
    pub quantity: Option<String>,
    pub unit_price: Option<String>,
    pub amount: Option<String>,
    pub is_outlier: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuoteLevelRow {
    pub match_key: String,
    pub path: Vec<String>,
    pub name: String,
    pub spec: String,
    pub unit: String,
    pub min_unit_price: Option<String>,
    pub max_unit_price: Option<String>,
    pub spread_pct: Option<String>,
    pub flags: Vec<String>,
    pub quotes: Vec<VendorQuoteCell>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuoteLevelingReport {
    pub format: String,
    pub official_notice: String,
    pub vendors: Vec<VendorSummary>,
    pub rows: Vec<QuoteLevelRow>,
    pub findings: Vec<String>,
}

// ============================================================================
// 4. `.ccase` v1 — Open Construction Change Protocol (CCP)
// ============================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RuleVerdict {
    Pass,
    Warn,
    Block,
    NeedsHuman,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuleRef {
    pub pack_id: String,
    pub effective_date: String,
    pub clause_code: String,
    pub verdict: RuleVerdict,
    pub note: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PinRemapState {
    AnchoredExact,
    RemappedAuto,
    OrphanedNeedsReanchor,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SemanticAnchor {
    pub room_id: Option<String>,
    pub room_rel_uv: Option<[f64; 2]>,
    pub nearest_entity_handle: Option<String>,
    pub grid_ref: Option<String>,
    pub ifc_guid: Option<String>,
    pub bcf_viewpoint_guid: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PhotoEvidence {
    pub name: String,
    pub media_type: String,
    pub byte_size: u64,
    pub sha256: String,
    pub exif_stripped: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpatialPinV1 {
    pub pin_id: String,
    pub sheet_id: String,
    pub source_sha256: String,
    pub rev_id: String,
    pub norm_xy: [f64; 2],
    pub world_mm: Option<[f64; 2]>,
    pub semantic_anchor: Option<SemanticAnchor>,
    pub remap_state: PinRemapState,
    pub memo: String,
    pub photos: Vec<PhotoEvidence>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ReviewState {
    Open,
    Selected,
    Rejected,
    Withdrawn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DecisionAction {
    Select,
    Reject,
    Withdraw,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionRecord {
    pub action: DecisionAction,
    pub actor: String,
    pub decided_at: String,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignatureEntry {
    pub key_id: String,
    pub algorithm: String,
    pub signer: String,
    pub signed_at: String,
    pub signature_hex: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CcaseBoqDiff {
    pub before_total: String,
    pub after_total: String,
    pub delta_total: String,
    pub added_count: usize,
    pub removed_count: usize,
    pub changed_count: usize,
    pub unchanged_count: usize,
    pub needs_human_count: usize,
    pub rows: Vec<DiffRow>,
}

/// Unsigned payload hashed into `ChangeCaseV1::case_digest`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChangeCaseBody {
    pub format: String,
    pub case_id: String,
    pub project: String,
    pub title: String,
    pub created_at: String,
    pub actor: String,
    pub official_notice: String,
    pub previous_hash: Option<String>,
    pub sources: Vec<SourceRef>,
    pub boq_diff: Option<CcaseBoqDiff>,
    pub rule_refs: Vec<RuleRef>,
    pub pins: Vec<SpatialPinV1>,
    pub review_state: ReviewState,
    pub decision: Option<DecisionRecord>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChangeCaseV1 {
    pub format: String,
    pub case_id: String,
    pub project: String,
    pub title: String,
    pub created_at: String,
    pub actor: String,
    pub official_notice: String,
    pub previous_hash: Option<String>,
    pub sources: Vec<SourceRef>,
    pub boq_diff: Option<CcaseBoqDiff>,
    pub rule_refs: Vec<RuleRef>,
    pub pins: Vec<SpatialPinV1>,
    pub review_state: ReviewState,
    pub decision: Option<DecisionRecord>,
    pub case_digest: String,
    pub signatures: Vec<SignatureEntry>,
}

fn validate_ccase_body(body: &ChangeCaseBody) -> Result<(), SchemaError> {
    if body.format != CCASE_FORMAT {
        return Err(SchemaError::invalid("unexpected ccase format identifier"));
    }
    if body.case_id.is_empty()
        || body.case_id.len() > 64
        || !body
            .case_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b))
    {
        return Err(SchemaError::invalid("invalid case_id"));
    }
    if body.official_notice != OFFICIAL_NOTICE {
        return Err(SchemaError::invalid("official_notice mismatch"));
    }
    if !is_valid_rfc3339(&body.created_at) {
        return Err(SchemaError::invalid(format!(
            "invalid created_at RFC-3339 timestamp: {}",
            body.created_at
        )));
    }
    if let Some(ref prev) = body.previous_hash
        && !is_lower_hex_64(prev)
    {
        return Err(SchemaError::invalid("previous_hash must be 64 lower hex"));
    }
    for src in &body.sources {
        if !is_lower_hex_64(&src.sha256) {
            return Err(SchemaError::invalid(format!(
                "invalid source sha256: {}",
                src.file_name
            )));
        }
    }
    for pin in &body.pins {
        if !is_lower_hex_64(&pin.source_sha256) {
            return Err(SchemaError::invalid(format!(
                "invalid pin source_sha256: {}",
                pin.pin_id
            )));
        }
        for coord in pin.norm_xy {
            if !coord.is_finite() || !(0.0..=1.0).contains(&coord) {
                return Err(SchemaError::invalid(format!(
                    "pin norm_xy out of [0,1]: {}",
                    pin.pin_id
                )));
            }
        }
        if let Some(w) = pin.world_mm
            && (!w[0].is_finite() || !w[1].is_finite())
        {
            return Err(SchemaError::invalid(format!(
                "pin world_mm not finite: {}",
                pin.pin_id
            )));
        }
        if let Some(ref sa) = pin.semantic_anchor
            && let Some(uv) = sa.room_rel_uv
        {
            for coord in uv {
                if !coord.is_finite() || !(0.0..=1.0).contains(&coord) {
                    return Err(SchemaError::invalid(format!(
                        "pin semantic_anchor.room_rel_uv out of [0,1]: {}",
                        pin.pin_id
                    )));
                }
            }
        }
        for photo in &pin.photos {
            if !photo.exif_stripped {
                return Err(SchemaError::invalid(format!(
                    "unstripped EXIF photo forbidden: {}",
                    photo.name
                )));
            }
            if !is_lower_hex_64(&photo.sha256) {
                return Err(SchemaError::invalid(format!(
                    "invalid photo sha256: {}",
                    photo.name
                )));
            }
        }
    }

    // State <-> Decision invariant
    match (body.review_state, &body.decision) {
        (ReviewState::Open, None) => {}
        (ReviewState::Selected, Some(d)) if d.action == DecisionAction::Select => {
            if !is_valid_rfc3339(&d.decided_at) {
                return Err(SchemaError::invalid("invalid decision.decided_at"));
            }
        }
        (ReviewState::Rejected, Some(d)) if d.action == DecisionAction::Reject => {
            if !is_valid_rfc3339(&d.decided_at) {
                return Err(SchemaError::invalid("invalid decision.decided_at"));
            }
        }
        (ReviewState::Withdrawn, Some(d)) if d.action == DecisionAction::Withdraw => {
            if !is_valid_rfc3339(&d.decided_at) {
                return Err(SchemaError::invalid("invalid decision.decided_at"));
            }
        }
        _ => {
            return Err(SchemaError::invalid(
                "review_state and decision action are inconsistent",
            ));
        }
    }

    if let Some(ref diff) = body.boq_diff {
        let _ = validate_diff_rows_and_totals(
            &diff.rows,
            &diff.before_total,
            &diff.after_total,
            &diff.delta_total,
            diff.added_count,
            diff.removed_count,
            diff.changed_count,
            diff.unchanged_count,
            diff.needs_human_count,
        )?;
    }
    Ok(())
}

impl ChangeCaseV1 {
    /// Seal a validated `ChangeCaseBody` into a tamper-evident `ChangeCaseV1`.
    pub fn seal(body: ChangeCaseBody) -> Result<Self, SchemaError> {
        validate_ccase_body(&body)?;
        let case_digest = canonical_digest(&body)?;
        Ok(Self {
            format: body.format,
            case_id: body.case_id,
            project: body.project,
            title: body.title,
            created_at: body.created_at,
            actor: body.actor,
            official_notice: body.official_notice,
            previous_hash: body.previous_hash,
            sources: body.sources,
            boq_diff: body.boq_diff,
            rule_refs: body.rule_refs,
            pins: body.pins,
            review_state: body.review_state,
            decision: body.decision,
            case_digest,
            signatures: Vec::new(),
        })
    }

    #[must_use]
    pub fn body(&self) -> ChangeCaseBody {
        ChangeCaseBody {
            format: self.format.clone(),
            case_id: self.case_id.clone(),
            project: self.project.clone(),
            title: self.title.clone(),
            created_at: self.created_at.clone(),
            actor: self.actor.clone(),
            official_notice: self.official_notice.clone(),
            previous_hash: self.previous_hash.clone(),
            sources: self.sources.clone(),
            boq_diff: self.boq_diff.clone(),
            rule_refs: self.rule_refs.clone(),
            pins: self.pins.clone(),
            review_state: self.review_state,
            decision: self.decision.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerificationReport {
    pub valid: bool,
    pub internal_digest_valid: bool,
    pub signatures_verified: bool,
    /// Honest assurance tier: `SELF_HASH_ONLY` | `UNVERIFIED_SIGNATURE` | `INVALID`
    pub authenticity_level: String,
    pub case_id: Option<String>,
    pub recorded_digest: Option<String>,
    pub recomputed_digest: Option<String>,
    pub arithmetic_conserved: bool,
    pub signature_count: usize,
    pub checks: Vec<String>,
    pub errors: Vec<String>,
}

fn invalid_report(errors: Vec<String>) -> VerificationReport {
    VerificationReport {
        valid: false,
        internal_digest_valid: false,
        signatures_verified: false,
        authenticity_level: "INVALID".to_owned(),
        case_id: None,
        recorded_digest: None,
        recomputed_digest: None,
        arithmetic_conserved: false,
        signature_count: 0,
        checks: Vec::new(),
        errors,
    }
}

/// Offline independent verifier for `.ccase` v1 UTF-8 JSON bytes.
/// Enforces: no duplicate JSON keys, no unknown fields, exact row+summary arithmetic conservation,
/// state/decision consistency, pin bounds, internal SHA-256 match, and fail-closed signature check.
#[must_use]
pub fn verify_ccase_json(json_bytes: &[u8]) -> VerificationReport {
    // 1. Strict duplicate-key scan BEFORE deserializing into Value/struct
    if let Err(e) = check_no_duplicate_json_keys(json_bytes) {
        return invalid_report(vec![format!("STRICT_JSON_ERROR: {e}")]);
    }

    let raw: Value = match serde_json::from_slice(json_bytes) {
        Ok(v) => v,
        Err(e) => return invalid_report(vec![format!("JSON_PARSE_ERROR: {e}")]),
    };
    if !raw.is_object() {
        return invalid_report(vec![
            "INVALID_ROOT: top-level JSON must be an object".to_owned(),
        ]);
    }

    let ccase: ChangeCaseV1 = match serde_json::from_value(raw) {
        Ok(c) => c,
        Err(e) => return invalid_report(vec![format!("SCHEMA_ERROR: {e}")]),
    };

    let mut checks = Vec::new();
    let mut errors = Vec::new();
    let body = ccase.body();

    let arithmetic_conserved = match validate_ccase_body(&body) {
        Ok(()) => {
            checks.push(
                "SCHEMA_AND_ROW_CONSERVATION_OK (행별 보존식·요약 합계·개수·상태 일치)".to_owned(),
            );
            true
        }
        Err(e) => {
            errors.push(format!("DOMAIN_VALIDATION_FAILED: {e}"));
            false
        }
    };

    if !is_lower_hex_64(&ccase.case_digest) {
        errors.push("INVALID_DIGEST_FORMAT: case_digest must be 64 lowercase hex chars".to_owned());
    }

    let recomputed = match canonical_digest(&body) {
        Ok(d) => Some(d),
        Err(e) => {
            errors.push(format!("CANONICAL_HASH_ERROR: {e}"));
            None
        }
    };

    let internal_digest_valid = match &recomputed {
        Some(rec) if constant_time_eq(rec, &ccase.case_digest) => {
            checks.push(
                "INTERNAL_DIGEST_MATCH (본문↔기록 SHA-256 내부 일치; 외부 기준 해시 대조 또는 서명 검증이 별도로 필요함)"
                    .to_owned(),
            );
            true
        }
        Some(rec) => {
            errors.push(format!(
                "DIGEST_MISMATCH: recorded={} recomputed={}",
                ccase.case_digest, rec
            ));
            false
        }
        None => false,
    };

    // Fail-closed signature check: never mark arbitrary unverified signatures as valid!
    let mut signatures_verified = false;
    if !ccase.signatures.is_empty() {
        for (i, sig) in ccase.signatures.iter().enumerate() {
            if !is_lower_hex_64(&sig.key_id) {
                errors.push(format!("SIGNATURE[{i}]: invalid key_id"));
            }
            if sig.algorithm != "Ed25519" {
                errors.push(format!(
                    "SIGNATURE[{i}]: unsupported algorithm {}",
                    sig.algorithm
                ));
            }
            if !is_lower_hex_128(&sig.signature_hex) {
                errors.push(format!(
                    "SIGNATURE[{i}]: invalid signature_hex length/charset"
                ));
            }
            if !is_valid_rfc3339(&sig.signed_at) {
                errors.push(format!("SIGNATURE[{i}]: invalid signed_at"));
            }
        }
        errors.push(
            "UNVERIFIED_SIGNATURE_PRESENT: 신뢰 공개키 레지스트리 없는 Wave 1 오프라인 검증기는 서명 진위를 자동 통과시키지 않습니다"
                .to_owned(),
        );
    } else {
        signatures_verified = false;
        checks.push("UNSIGNED_SELF_HASH_ONLY (서명 없음 — 내부 해시 일치만 확인)".to_owned());
    }

    let valid = errors.is_empty() && internal_digest_valid && arithmetic_conserved;
    let authenticity_level = if !valid {
        if !ccase.signatures.is_empty() && internal_digest_valid && arithmetic_conserved {
            "UNVERIFIED_SIGNATURE"
        } else {
            "INVALID"
        }
    } else {
        "SELF_HASH_ONLY"
    }
    .to_owned();

    VerificationReport {
        valid,
        internal_digest_valid,
        signatures_verified,
        authenticity_level,
        case_id: Some(ccase.case_id),
        recorded_digest: Some(ccase.case_digest),
        recomputed_digest: recomputed,
        arithmetic_conserved,
        signature_count: ccase.signatures.len(),
        checks,
        errors,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_body() -> ChangeCaseBody {
        let rows = vec![
            DiffRow {
                status: DiffStatus::Changed,
                match_kind: MatchKind::ExactNameSpec,
                line_key: "L-1".to_owned(),
                path: vec!["건축공사".to_owned()],
                name: "경량벽체".to_owned(),
                spec: "65형".to_owned(),
                unit: "㎡".to_owned(),
                before_name: Some("경량벽체".to_owned()),
                before_spec: Some("65형".to_owned()),
                before_unit: Some("㎡".to_owned()),
                before_row: Some(3),
                after_row: Some(3),
                before_qty: Some("100".to_owned()),
                after_qty: Some("110".to_owned()),
                delta_qty: Some("10".to_owned()),
                before_unit_price: Some("100000".to_owned()),
                after_unit_price: Some("100000".to_owned()),
                before_amount: "10000000".to_owned(),
                after_amount: "11000000".to_owned(),
                delta_amount: "1000000".to_owned(),
                reason_tags: vec!["수량 변동".to_owned()],
                needs_human: false,
            },
            DiffRow {
                status: DiffStatus::Added,
                match_kind: MatchKind::Unmatched,
                line_key: "L-2".to_owned(),
                path: vec!["건축공사".to_owned()],
                name: "흡음천장".to_owned(),
                spec: "T15".to_owned(),
                unit: "㎡".to_owned(),
                before_name: None,
                before_spec: None,
                before_unit: None,
                before_row: None,
                after_row: Some(4),
                before_qty: None,
                after_qty: Some("10".to_owned()),
                delta_qty: Some("10".to_owned()),
                before_unit_price: None,
                after_unit_price: Some("42800".to_owned()),
                before_amount: "0".to_owned(),
                after_amount: "428000".to_owned(),
                delta_amount: "428000".to_owned(),
                reason_tags: vec!["신규 품목".to_owned()],
                needs_human: true,
            },
        ];
        ChangeCaseBody {
            format: CCASE_FORMAT.to_owned(),
            case_id: "CC-20261129-001".to_owned(),
            project: "PRJ-SEOUL-01".to_owned(),
            title: "3층 회의실 경량벽체 위치 조정".to_owned(),
            created_at: "2026-11-29T08:00:00Z".to_owned(),
            actor: "pm-kim".to_owned(),
            official_notice: OFFICIAL_NOTICE.to_owned(),
            previous_hash: None,
            sources: vec![SourceRef {
                role: SourceRole::BeforeBoq,
                file_name: "before.xlsx".to_owned(),
                sha256: sha256_hex(b"synthetic-before"),
                byte_size: 16,
                media_type: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
                    .to_owned(),
            }],
            boq_diff: Some(CcaseBoqDiff {
                before_total: "10000000".to_owned(),
                after_total: "11428000".to_owned(),
                delta_total: "1428000".to_owned(),
                added_count: 1,
                removed_count: 0,
                changed_count: 1,
                unchanged_count: 0,
                needs_human_count: 1,
                rows,
            }),
            rule_refs: vec![RuleRef {
                pack_id: "kr-public-2026".to_owned(),
                effective_date: "2026-06-03".to_owned(),
                clause_code: "KR-NAT-65-3-1".to_owned(),
                verdict: RuleVerdict::Pass,
                note: "증가물량 계약단가 적용 확인".to_owned(),
            }],
            pins: vec![],
            review_state: ReviewState::Open,
            decision: None,
        }
    }

    #[test]
    fn seal_and_verify_roundtrip() -> Result<(), Box<dyn std::error::Error>> {
        let sealed = ChangeCaseV1::seal(sample_body())?;
        let bytes = serde_json::to_vec_pretty(&sealed)?;
        let report = verify_ccase_json(&bytes);
        assert!(report.valid, "errors: {:?}", report.errors);
        assert_eq!(report.authenticity_level, "SELF_HASH_ONLY");
        assert!(report.arithmetic_conserved);
        Ok(())
    }

    #[test]
    fn rejects_empty_rows_with_fake_totals_d01() {
        let mut body = sample_body();
        if let Some(ref mut d) = body.boq_diff {
            d.rows.clear();
        }
        assert!(ChangeCaseV1::seal(body).is_err());
    }

    #[test]
    fn rejects_forged_unverified_signature_d02() -> Result<(), Box<dyn std::error::Error>> {
        let mut sealed = ChangeCaseV1::seal(sample_body())?;
        sealed.signatures.push(SignatureEntry {
            key_id: "a".repeat(64),
            algorithm: "Ed25519".to_owned(),
            signer: "forged-admin".to_owned(),
            signed_at: "2026-11-29T09:00:00Z".to_owned(),
            signature_hex: "b".repeat(128),
        });
        let bytes = serde_json::to_vec(&sealed)?;
        let rep = verify_ccase_json(&bytes);
        assert!(!rep.valid);
        assert_eq!(rep.authenticity_level, "UNVERIFIED_SIGNATURE");
        assert!(
            rep.errors
                .iter()
                .any(|e| e.contains("UNVERIFIED_SIGNATURE"))
        );
        Ok(())
    }

    #[test]
    fn rejects_duplicate_json_keys_and_unknown_fields_d04() -> Result<(), Box<dyn std::error::Error>>
    {
        let dup = br#"{"a":1,"a":2}"#;
        let rep = verify_ccase_json(dup);
        assert!(!rep.valid);
        assert!(rep.errors.iter().any(|e| e.contains("DUPLICATE_JSON_KEY")));

        let sealed = ChangeCaseV1::seal(sample_body())?;
        let mut v = serde_json::to_value(&sealed)?;
        if let Some(obj) = v.as_object_mut() {
            obj.insert(
                "injected_extra".to_owned(),
                Value::String("evil".to_owned()),
            );
        }
        let rep2 = verify_ccase_json(&serde_json::to_vec(&v)?);
        assert!(!rep2.valid);
        Ok(())
    }

    #[test]
    fn rejects_inexact_60_digit_decimal_overflow_a04() {
        let huge = format!("1{}", "0".repeat(60));
        assert!(dec_add(&huge, "1").is_err());
    }

    #[test]
    fn rejects_inconsistent_review_state_and_bad_pin_bounds_d05() {
        let mut b1 = sample_body();
        b1.review_state = ReviewState::Selected;
        b1.decision = None;
        assert!(ChangeCaseV1::seal(b1).is_err());

        let mut b2 = sample_body();
        b2.pins.push(SpatialPinV1 {
            pin_id: "P-1".to_owned(),
            sheet_id: "A-101".to_owned(),
            source_sha256: "a".repeat(64),
            rev_id: "R1".to_owned(),
            norm_xy: [1.5, 0.5],
            world_mm: None,
            semantic_anchor: None,
            remap_state: PinRemapState::AnchoredExact,
            memo: "bad coord".to_owned(),
            photos: vec![],
        });
        assert!(ChangeCaseV1::seal(b2).is_err());

        // D-05 counterexamples: invalid calendar date, invalid offset, invalid room_rel_uv
        assert!(!is_valid_rfc3339("2026-02-31T12:00:00Z"));
        assert!(!is_valid_rfc3339("2025-02-29T12:00:00Z"));
        assert!(is_valid_rfc3339("2024-02-29T12:00:00Z"));
        assert!(!is_valid_rfc3339("2026-11-29T12:00:00+99:99"));
        assert!(is_valid_rfc3339("2026-11-29T12:00:00+09:00"));

        let mut b3 = sample_body();
        b3.pins.push(SpatialPinV1 {
            pin_id: "P-2".to_owned(),
            sheet_id: "A-101".to_owned(),
            source_sha256: "a".repeat(64),
            rev_id: "R1".to_owned(),
            norm_xy: [0.5, 0.5],
            world_mm: None,
            semantic_anchor: Some(SemanticAnchor {
                room_id: Some("R-101".to_owned()),
                room_rel_uv: Some([2.0, -1.0]),
                nearest_entity_handle: None,
                grid_ref: None,
                ifc_guid: None,
                bcf_viewpoint_guid: None,
            }),
            remap_state: PinRemapState::AnchoredExact,
            memo: "bad uv".to_owned(),
            photos: vec![],
        });
        assert!(ChangeCaseV1::seal(b3).is_err());
    }

    #[test]
    fn rejects_forged_factor_split_and_delta_qty_c02() {
        let mut diff = BoqDiffReport {
            format: DIFF_FORMAT.to_owned(),
            official_notice: OFFICIAL_NOTICE.to_owned(),
            project: "PRJ-C02".to_owned(),
            before_source: SourceRef {
                role: SourceRole::BeforeBoq,
                file_name: "b.xlsx".to_owned(),
                sha256: "a".repeat(64),
                byte_size: 10,
                media_type: "application/xlsx".to_owned(),
            },
            after_source: SourceRef {
                role: SourceRole::AfterBoq,
                file_name: "a.xlsx".to_owned(),
                sha256: "b".repeat(64),
                byte_size: 10,
                media_type: "application/xlsx".to_owned(),
            },
            before_sheet: "S1".to_owned(),
            after_sheet: "S1".to_owned(),
            summary: BoqDiffSummary {
                before_total: "100".to_owned(),
                after_total: "200".to_owned(),
                delta_total: "100".to_owned(),
                quantity_effect_total: "100".to_owned(),
                price_effect_total: "0".to_owned(),
                unit_change_unclassified_total: "0".to_owned(),
                added_total: "0".to_owned(),
                removed_total: "0".to_owned(),
                added_count: 0,
                removed_count: 0,
                changed_count: 1,
                unchanged_count: 0,
                needs_human_count: 0,
                source_health_error_count: 0,
            },
            rows: vec![DiffRow {
                status: DiffStatus::Changed,
                match_kind: MatchKind::ExactKey,
                line_key: "L1".to_owned(),
                path: vec![],
                name: "철근".to_owned(),
                spec: "D13".to_owned(),
                unit: "EA".to_owned(),
                before_name: Some("철근".to_owned()),
                before_spec: Some("D13".to_owned()),
                before_unit: Some("EA".to_owned()),
                before_row: Some(2),
                after_row: Some(2),
                before_qty: Some("1".to_owned()),
                after_qty: Some("2".to_owned()),
                delta_qty: Some("1".to_owned()),
                before_unit_price: Some("100".to_owned()),
                after_unit_price: Some("100".to_owned()),
                before_amount: "100".to_owned(),
                after_amount: "200".to_owned(),
                delta_amount: "100".to_owned(),
                reason_tags: vec![],
                needs_human: false,
            }],
        };
        assert!(validate_boq_diff_report(&diff).is_ok());

        // Forged factor split with matching sum (+1000 + -900 == 100) MUST be rejected!
        let mut forged_factors = diff.clone();
        forged_factors.summary.quantity_effect_total = "1000".to_owned();
        forged_factors.summary.price_effect_total = "-900".to_owned();
        assert!(validate_boq_diff_report(&forged_factors).is_err());

        // Missing after_qty with caller-fabricated delta_qty MUST be rejected!
        let mut missing_qty_forged = diff.clone();
        missing_qty_forged.rows[0].after_qty = None;
        missing_qty_forged.rows[0].delta_qty = Some("10".to_owned());
        missing_qty_forged.summary.quantity_effect_total = "1000".to_owned();
        missing_qty_forged.summary.price_effect_total = "-900".to_owned();
        assert!(validate_boq_diff_report(&missing_qty_forged).is_err());

        // Forged delta_qty MUST be rejected!
        diff.rows[0].delta_qty = Some("999".to_owned());
        assert!(validate_boq_diff_report(&diff).is_err());
    }

    #[test]
    fn p0_decimal_huge_exponent_rejected_without_oom_and_f64_roundtrips() {
        for pathological in [
            "1e999999999999",
            "-1e999999999999",
            "1e-999999999999",
            "0e-999999999999",
            "1e65",
            "1e-65",
        ] {
            assert!(
                parse_decimal(pathological).is_err(),
                "pathological exponent should fail closed: {pathological}"
            );
        }
        // Normal precision values remain accepted.
        assert!(parse_decimal("1e12").is_ok());
        assert!(parse_decimal("1e-12").is_ok());
        assert!(parse_decimal("1234567890123456.123456").is_ok());

        // float_roundtrip guarantees exact bit-for-bit f64 JSON roundtrip on tricky 17-digit floats.
        for v in [
            0.900_719_925_474_099_3_f64,
            0.1_f64 + 0.2_f64,
            1.0_f64 / 3.0_f64,
            12_345.678_901_234_567_f64,
            18_000.0_f64 * 0.912_345_678_901_234_5_f64,
        ] {
            let encoded = serde_json::to_string(&v);
            assert!(encoded.is_ok());
            if let Ok(s) = encoded {
                let decoded: Result<f64, _> = serde_json::from_str(&s);
                assert!(decoded.is_ok());
                if let Ok(d) = decoded {
                    assert_eq!(d.to_bits(), v.to_bits());
                }
            }
        }
    }
}
