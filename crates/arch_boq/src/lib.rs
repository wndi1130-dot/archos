//! ArchOS Wave 1 Typed BOQ Engine (`arch_boq`).
//!
//! Pure Sans-IO crate: zero network dependencies, `unsafe_code = "forbid"`, WASM-ready.
//! Hardened against cross-model audit findings (A-01..A-05):
//! - Collision-free tuple matching keys + strict bidirectional uniqueness on Tiers 1, 2, 3.
//! - Unit-mismatched rows excluded from qty/price factor decomposition (`unit_change_unclassified_total`).
//! - Preserves `before_name`/`before_spec`/`before_unit` for 2-row Korean Change BOQ export.
//! - Propagates source health error count, `NegativeQuantity`, and non-zero `Removed` review flags.

pub mod archmap;
mod exact_numbers;
pub mod export_xlsx;
pub mod hyeja_drawings;
pub mod hyeja_rules;
pub mod rollup;
pub mod samples;
pub mod wave15;

pub use archmap::{
    ARCHMAP_FORMAT, ArchMapRecipeV1, ArchMapRoundingPolicy, SheetRole, infer_archmap_recipe,
    parse_sheet_with_archmap, validate_archmap_recipe,
};
pub use export_xlsx::export_change_xlsx;
pub use hyeja_drawings::{
    DRAWING_REGISTER_FORMAT, DrawingAuditFinding, DrawingFileEntry, DrawingRegisterAuditInput,
    DrawingRegisterAuditReport, DrawingRegisterRow, MAX_DRAWING_ENTRIES, MAX_OPENING_ITEMS,
    OPENING_RECONCILE_FORMAT, OpeningReconciliationReport, OpeningReconciliationRow,
    OpeningScheduleInput, TitleBlockEntry, audit_drawing_register, canonicalize_opening_tag,
    extract_opening_tags, extract_sheet_and_rev_from_filename, normalize_revision,
    normalize_sheet_no, reconcile_opening_schedule,
};
pub use hyeja_rules::{
    CONTRACT_CLOCK_FORMAT, CivilDate, ClauseSeverity, CompletionSettlementInput,
    CompletionSettlementReport, ContractClockInput, ContractClockReport, DEFECT_LIABILITY_FORMAT,
    DefectClassificationContext, DefectItemClassification, DefectLiabilityReport, DefectTierTotal,
    DefectWarrantyTier, EXCERPT_MAX_CHARS, HYEJA_OFFICIAL_NOTICE, HyejaFinding, Jurisdiction,
    LowBidDeliberationVerdict, MAX_CONTRACT_TEXT_BYTES, PreContractReviewVerdict,
    RULE_PACK_VERSION, SAFETY_FEE_FORMAT, SETTLEMENT_FORMAT, SafetyBand, SafetyChangeOrderInput,
    SafetyChangeOrderResult, SafetyFeeComponent, SafetyFeeInput, SafetyFeeReport, SafetyWorkType,
    SettlementClass, SettlementItemKind, SettlementLineInput, SettlementLineResult, StructureScale,
    UNFAIR_CLAUSE_FORMAT, UnfairClauseCode, UnfairClauseFinding, UnfairClauseScanReport,
    audit_completion_settlement, calc_safety_management_fee, classify_defect_liability,
    classify_defect_liability_report, evaluate_contract_clock, scan_unfair_subcontract_clauses,
};
pub use rollup::{
    CostWaterfallReport, DetailSheetRollup, IgnoredSheetInfo, RollupFinding, RollupSummary,
    TradeRollupRow, WORKBOOK_ROLLUP_FORMAT, WaterfallLine, WorkbookRollupReport,
    audit_workbook_rollup,
};
pub use wave15::{
    AREA_PARITY_FORMAT, AreaParityReport, AreaRoomInput, AreaRoomParityRow, AreaRoundingMode,
    DOCX_EXTRACT_FORMAT, DocxTableExtractReport, ExtractedDocxTable, PHASED_CONSERVATION_FORMAT,
    PhaseRowStatus, PhasedConservationReport, PhasedConservationRow, WorkbookXrayReport,
    XRAY_FORMAT, XrayFinding, check_area_rounding_parity, extract_docx_tables,
    verify_phased_boq_conservation, verify_phased_xlsx_conservation, xray_workbook,
};

use arch_schema::{
    BoqDiffReport, BoqDiffSummary, BoqItemView, CCASE_FORMAT, CcaseBoqDiff, ChangeCaseBody,
    ChangeCaseV1, DIFF_FORMAT, DiffRow, DiffStatus, HEALTH_FORMAT, HealthCheckReport,
    HealthFinding, HealthSummary, MatchKind, OFFICIAL_NOTICE, QUOTE_LEVEL_FORMAT, QuoteLevelRow,
    QuoteLevelingReport, ReviewState, RuleRef, SchemaError, Severity, SourceRef, SourceRole,
    SpatialPinV1, VendorQuoteCell, VendorSummary, dec_add, dec_mul, dec_sub, decimal_ctx,
    decimal_to_canonical, norm_unit_compat, parse_decimal, quantize_ctx, sha256_hex,
    validate_boq_diff_report,
};
use estimate_sheet::{Component, Flag, ParsedSheet, Role, Row, RowKind, SheetError};
use pydecimal::{Decimal, Rounding};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use xlsx_read::{XlsxError, read_xlsx};

const XLSX_MIME: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";

#[derive(Debug)]
pub enum BoqError {
    Xlsx(XlsxError),
    Sheet(SheetError),
    Schema(SchemaError),
    Invalid(String),
    Export(String),
}

impl BoqError {
    pub fn invalid(msg: impl Into<String>) -> Self {
        Self::Invalid(msg.into())
    }
    pub fn export(msg: impl Into<String>) -> Self {
        Self::Export(msg.into())
    }
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::Xlsx(e) => e.code,
            Self::Sheet(e) => e.code.as_str(),
            Self::Schema(e) => e.code,
            Self::Invalid(_) => "INVALID",
            Self::Export(_) => "EXPORT_ERROR",
        }
    }
}

impl fmt::Display for BoqError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Xlsx(e) => write!(f, "{e}"),
            Self::Sheet(e) => write!(f, "{e}"),
            Self::Schema(e) => write!(f, "{e}"),
            Self::Invalid(m) => write!(f, "INVALID: {m}"),
            Self::Export(m) => write!(f, "EXPORT_ERROR: {m}"),
        }
    }
}

impl std::error::Error for BoqError {}

impl From<XlsxError> for BoqError {
    fn from(e: XlsxError) -> Self {
        Self::Xlsx(e)
    }
}

impl From<SheetError> for BoqError {
    fn from(e: SheetError) -> Self {
        Self::Sheet(e)
    }
}

impl From<SchemaError> for BoqError {
    fn from(e: SchemaError) -> Self {
        Self::Schema(e)
    }
}

fn extract_sheet_names(report: &Value) -> Vec<String> {
    report
        .get("sheets")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|s| s.get("name").and_then(Value::as_str).map(ToOwned::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

fn parse_health_sheet(report: &Value, name: &str) -> Result<ParsedSheet, BoqError> {
    if report["sheets"]
        .as_array()
        .and_then(|sheets| sheets.iter().find(|s| s["name"].as_str() == Some(name)))
        .and_then(|sheet| sheet["cells"].as_array())
        .is_some_and(Vec::is_empty)
    {
        return Err(BoqError::invalid("EMPTY_SHEET: 시트에 셀이 없습니다"));
    }
    let (parsed, _) = parse_sheet_with_archmap(report, name, None)?;
    Ok(parsed)
}

fn pick_best_sheet(
    report: &Value,
    sheet_names: &[String],
    override_name: Option<&str>,
) -> Result<(String, ParsedSheet), BoqError> {
    if let Some(name) = override_name {
        let parsed = parse_health_sheet(report, name)?;
        return Ok((name.to_owned(), parsed));
    }
    if sheet_names.is_empty() {
        return Err(BoqError::invalid("워크북에 워크시트가 없습니다"));
    }

    let mut best: Option<(String, ParsedSheet, usize)> = None;
    let mut parse_error = None;
    let sheets = report["sheets"]
        .as_array()
        .ok_or_else(|| BoqError::invalid("워크시트 목록이 없습니다"))?;
    for name in sheet_names {
        let visible = sheets
            .iter()
            .find(|s| s["name"].as_str() == Some(name))
            .is_some_and(|s| s["state"].as_str().is_none_or(|state| state == "visible"));
        if !visible || archmap::classify_sheet_role(name) != SheetRole::BoqDetail {
            continue;
        }
        match parse_health_sheet(report, name) {
            Ok(parsed) => {
                if parsed.rows.is_empty() && parsed.status == "PARSED" {
                    continue;
                }
                let item_count = parsed
                    .rows
                    .iter()
                    .filter(|r| r.kind == RowKind::Item)
                    .count();
                let score = if parsed.status == "PARSED" {
                    item_count.saturating_add(1)
                } else {
                    0
                };
                let replace = match &best {
                    None => true,
                    Some((_, _, prev_score)) => score > *prev_score,
                };
                if replace {
                    best = Some((name.clone(), parsed, score));
                }
            }
            Err(error) => {
                parse_error = Some(error);
            }
        }
    }
    match best {
        Some((name, parsed, _)) => Ok((name, parsed)),
        None => Err(parse_error.unwrap_or_else(|| {
            BoqError::invalid("자동 선택할 수 있는 비어 있지 않은 공개 내역 시트가 없습니다")
        })),
    }
}

fn apply_inferred_rounding(d: &Decimal, parsed: &ParsedSheet) -> Result<Decimal, BoqError> {
    let Some(ref pol) = parsed.rounding.policy else {
        return Ok(d.clone());
    };
    round_at(d, pol.rounding, pol.quantum)
}

fn round_at(d: &Decimal, rounding: &str, quantum: Option<&str>) -> Result<Decimal, BoqError> {
    let mode = match rounding {
        "DOWN" => Rounding::Down,
        "FLOOR" => Rounding::Floor,
        "HALF_UP" => Rounding::HalfUp,
        _ => return Ok(d.clone()),
    };
    let quantum_exp = quantum.map_or(0i64, |q| {
        i64::try_from(q.len().saturating_sub(1)).unwrap_or(0)
    });
    quantize_ctx()
        .quantize(d, quantum_exp, mode)
        .map_err(|s| BoqError::invalid(format!("DECIMAL_ERROR: {s:?}")))
}

fn sum_optional_decimals(parts: &[Option<&str>]) -> Result<Option<String>, SchemaError> {
    let mut any = false;
    let mut acc = "0".to_owned();
    for s in parts.iter().flatten() {
        acc = dec_add(&acc, s)?;
        any = true;
    }
    Ok(if any { Some(acc) } else { None })
}

fn component_product(
    parsed: &ParsedSheet,
    row: &Row,
    component: Component,
    factor: &Decimal,
) -> Result<Option<Decimal>, BoqError> {
    let Some(price) = &row.values[component.price_role()] else {
        return Ok(None);
    };
    let ctx = decimal_ctx();
    let mut value = ctx
        .mul(factor, &parse_decimal(price)?)
        .map_err(|s| BoqError::invalid(format!("DECIMAL_ERROR: {s:?}")))?;
    if let Some(ratio) = row.ratio.as_ref().filter(|r| r.component == component) {
        value = ctx
            .mul(&value, &parse_decimal(&ratio.rate)?)
            .map_err(|s| BoqError::invalid(format!("DECIMAL_ERROR: {s:?}")))?;
    }
    Ok(Some(apply_inferred_rounding(&value, parsed)?))
}

fn flag_korean_message(flag: Flag) -> (Severity, &'static str) {
    match flag {
        Flag::BadNumber => (Severity::Error, "숫자로 해석할 수 없는 잘못된 값입니다."),
        Flag::ErrorCell => (
            Severity::Error,
            "엑셀 수식 오류 셀(#REF!/#VALUE!/#DIV/0! 등)입니다.",
        ),
        Flag::NoCache => (
            Severity::Error,
            "수식 캐시 값이 비어 있어 재계산 없이는 원본 금액을 신뢰할 수 없습니다.",
        ),
        Flag::OutOfRange => (Severity::Error, "지원 범위를 벗어난 극단 수치입니다."),
        Flag::SumMismatch => (
            Severity::Error,
            "재료·노무·경비 합계와 행 합계 금액이 일치하지 않습니다.",
        ),
        Flag::NegativeQuantity => (
            Severity::Warning,
            "음수 수량이 입력되어 있습니다(감액 항목인지 확인 필요).",
        ),
        Flag::Hidden => (Severity::Warning, "숨겨진 행에 품목이 들어 있습니다."),
        Flag::Merged => (
            Severity::Warning,
            "병합 셀이 포함된 행입니다(복사·합산 누락 주의).",
        ),
        Flag::DuplicateLine => (Severity::Warning, "동일 키를 가진 중복 품목 행입니다."),
        Flag::RoundingOutlier => (
            Severity::Warning,
            "시트 끝수(절사·반올림) 정책에서 벗어난 금액입니다.",
        ),
        Flag::RatioUnlinked => (
            Severity::Warning,
            "비율(%) 줄의 기준 행을 자동으로 연결하지 못했습니다.",
        ),
        Flag::NumberText => (Severity::Info, "숫자가 문자열 형식으로 저장되어 있습니다."),
        Flag::FloatRounded => (Severity::Info, "부동소수점 잔여 자릿수가 정규화되었습니다."),
        Flag::BlankAsZero => (Severity::Info, "빈 단가/수량 칸이 0으로 처리되었습니다."),
        Flag::OwnerSupply => (Severity::Info, "관급자재 항목으로 표시되었습니다."),
        Flag::PricedElsewhere => (Severity::Info, "별도계상 항목으로 표시되었습니다."),
        Flag::NameInherited => (Severity::Info, "상위 행에서 품명이 이어졌습니다."),
        Flag::TextCleaned => (Severity::Info, "제어문자/공백이 정리되었습니다."),
        Flag::TextTruncated => (
            Severity::Warning,
            "길이가 긴 문자열이 제한 길이로 잘렸습니다.",
        ),
        Flag::BadCode => (Severity::Warning, "품목 코드 형식이 비표준입니다."),
        Flag::DeepPath => (Severity::Info, "공종 계층 깊이가 8단계를 초과했습니다."),
    }
}

/// Inspect a single Korean construction BOQ `.xlsx` file and produce a strongly-typed
/// Health Check report with exact `Decimal` recomputation & cell-level findings.
pub fn inspect_xlsx_health(
    bytes: &[u8],
    file_name: &str,
    sheet_override: Option<&str>,
) -> Result<HealthCheckReport, BoqError> {
    let report = read_xlsx(bytes, None)?;
    let sheet_names = extract_sheet_names(&report);
    let (selected_sheet, parsed) = pick_best_sheet(&report, &sheet_names, sheet_override)?;
    health_for_sheet(&report, bytes, file_name, selected_sheet, parsed)
}

fn health_for_sheet(
    report: &Value,
    bytes: &[u8],
    file_name: &str,
    selected_sheet: String,
    parsed: ParsedSheet,
) -> Result<HealthCheckReport, BoqError> {
    let file_sha256 = report
        .get("sha256")
        .and_then(Value::as_str)
        .map_or_else(|| sha256_hex(bytes), ToOwned::to_owned);
    let byte_size = report
        .get("byte_size")
        .and_then(Value::as_u64)
        .unwrap_or(bytes.len() as u64);
    let producer = report
        .get("producer")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    let formula_cache = report
        .get("formula_cache")
        .and_then(Value::as_str)
        .unwrap_or("UNKNOWN")
        .to_owned();
    let sheet_names = extract_sheet_names(report);

    let mut findings = Vec::new();
    let mut items = Vec::with_capacity(parsed.rows.len());
    let ctx = decimal_ctx();
    let mut recomputed_sum_dec = Decimal::zero();

    if let Some(wb_findings) = report.get("findings").and_then(Value::as_array) {
        for f in wb_findings {
            let kind = f
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or("WORKBOOK_NOTE");
            let r = f.get("ref").and_then(Value::as_str).unwrap_or("");
            let detail = f.get("detail").and_then(Value::as_str).unwrap_or("");
            findings.push(HealthFinding {
                severity: Severity::Warning,
                code: kind.to_owned(),
                cell_ref: r.to_owned(),
                row: None,
                item_name: None,
                declared: None,
                expected: None,
                delta: None,
                message: format!("워크북 구조 경고 ({kind}): {detail}"),
            });
        }
    }

    for f in &parsed.findings {
        let sev = match f.kind {
            "AMBIGUOUS_ROLE" | "UNCLEAR_ROW" | "HIDDEN_COLUMN" => Severity::Warning,
            "MISSING_COMPONENT_PRICES" | "HEADER_REPEAT" => Severity::Info,
            _ => Severity::Info,
        };
        if matches!(
            f.kind,
            "AMBIGUOUS_ROLE"
                | "HIDDEN_COLUMN"
                | "MISSING_COMPONENT_PRICES"
                | "HEADER_REPEAT"
                | "UNCLEAR_ROW"
        ) {
            findings.push(HealthFinding {
                severity: sev,
                code: f.kind.to_owned(),
                cell_ref: f.reference.clone(),
                row: None,
                item_name: None,
                declared: None,
                expected: None,
                delta: None,
                message: format!("시트 구조 진단 ({}): {}건", f.kind, f.detail),
            });
        }
    }

    let amount_col = parsed.mapping[Role::TotalAmount]
        .as_deref()
        .unwrap_or("금액");
    for row in &parsed.rows {
        if row.kind == RowKind::Unclear
            && row.values[Role::Name].is_some()
            && row.values[Role::Unit].is_some()
            && row.values[Role::Quantity].is_none()
        {
            findings.push(HealthFinding {
                severity: Severity::Error,
                code: "MISSING_QUANTITY".to_owned(),
                cell_ref: format!(
                    "{}{}",
                    parsed.mapping[Role::Quantity].as_deref().unwrap_or("수량"),
                    row.row
                ),
                row: Some(row.row),
                item_name: row.values[Role::Name].clone(),
                declared: None,
                expected: None,
                delta: None,
                message: "품목의 수량이 없거나 유효하지 않습니다.".to_owned(),
            });
        }
        if row.kind != RowKind::Item {
            continue;
        }
        let name = row.values[Role::Name].clone().unwrap_or_default();
        let spec = row.values[Role::Spec].clone().unwrap_or_default();
        let unit = row.values[Role::Unit].clone().unwrap_or_default();
        let quantity = row.values[Role::Quantity]
            .clone()
            .unwrap_or_else(|| "0".to_owned());
        let mat_p = row.values[Role::MaterialPrice].clone();
        let lab_p = row.values[Role::LaborPrice].clone();
        let exp_p = row.values[Role::ExpensePrice].clone();

        let comp_unit_sum =
            sum_optional_decimals(&[mat_p.as_deref(), lab_p.as_deref(), exp_p.as_deref()])?;
        let total_unit_price = row.values[Role::TotalPrice]
            .clone()
            .or_else(|| comp_unit_sum.clone());
        if total_unit_price.is_none()
            && row.ratio.is_none()
            && !row
                .flags
                .iter()
                .any(|flag| matches!(flag, Flag::OwnerSupply | Flag::PricedElsewhere))
        {
            findings.push(HealthFinding {
                severity: Severity::Error,
                code: "MISSING_UNIT_PRICE".to_owned(),
                cell_ref: format!(
                    "{}{}",
                    parsed.mapping[Role::TotalPrice]
                        .as_deref()
                        .unwrap_or("단가"),
                    row.row
                ),
                row: Some(row.row),
                item_name: Some(name.clone()),
                declared: None,
                expected: None,
                delta: None,
                message: "품목의 단가가 없거나 유효하지 않습니다.".to_owned(),
            });
        }

        if let (Some(comp_u), Some(decl_u)) = (&comp_unit_sum, &row.values[Role::TotalPrice])
            && parse_decimal(comp_u)? != parse_decimal(decl_u)?
        {
            let delta = dec_sub(comp_u, decl_u)?;
            findings.push(HealthFinding {
                severity: Severity::Error,
                code: "UNIT_PRICE_SUM_MISMATCH".to_owned(),
                cell_ref: format!("행 {}", row.row),
                row: Some(row.row),
                item_name: Some(name.clone()),
                declared: Some(decl_u.clone()),
                expected: Some(comp_u.clone()),
                delta: Some(delta),
                message: format!(
                    "'{name}' 재료+노무+경비 단가 합({comp_u})과 합계단가({decl_u})가 다릅니다."
                ),
            });
        }

        let declared_total = match &row.values[Role::TotalAmount] {
            Some(value) => Some(value.clone()),
            None => sum_optional_decimals(&[
                row.values[Role::MaterialAmount].as_deref(),
                row.values[Role::LaborAmount].as_deref(),
                row.values[Role::ExpenseAmount].as_deref(),
            ])?,
        };

        let component_basis = comp_unit_sum.is_some()
            && (row.ratio.is_some()
                || parsed
                    .rounding
                    .policy
                    .as_ref()
                    .is_some_and(|p| p.total_basis == "SUM_OF_COMPONENTS"));
        let factor = parse_decimal(&exact_numbers::quantity_factor(row)?)?;
        let recomputed_dec = if component_basis {
            let mut sum_dec = Decimal::zero();
            for component in Component::PARTS {
                if let Some(value) = component_product(&parsed, row, component, &factor)? {
                    sum_dec = ctx
                        .add(&sum_dec, &value)
                        .map_err(|s| BoqError::invalid(format!("DECIMAL_ERROR: {s:?}")))?;
                }
            }
            Some(sum_dec)
        } else {
            match &total_unit_price {
                Some(up) => {
                    let up_dec = parse_decimal(up)?;
                    let raw_prod = ctx
                        .mul(&factor, &up_dec)
                        .map_err(|s| BoqError::invalid(format!("DECIMAL_ERROR: {s:?}")))?;
                    Some(apply_inferred_rounding(&raw_prod, &parsed)?)
                }
                None => match declared_total.as_deref() {
                    Some(dt) => Some(parse_decimal(dt)?),
                    None => None,
                },
            }
        };

        let recomputed_total = recomputed_dec.as_ref().map(decimal_to_canonical);
        if let Some(ref rd) = recomputed_dec {
            recomputed_sum_dec = ctx
                .add(&recomputed_sum_dec, rd)
                .map_err(|s| BoqError::invalid(format!("DECIMAL_ERROR: {s:?}")))?;
        }

        let mut mismatch_delta = None;
        if let (Some(decl), Some(rec_d), Some(rec)) =
            (&declared_total, &recomputed_dec, &recomputed_total)
        {
            let decl_d = parse_decimal(decl)?;
            if decl_d != *rec_d {
                let delta_d = ctx
                    .sub(rec_d, &decl_d)
                    .map_err(|s| BoqError::invalid(format!("DECIMAL_ERROR: {s:?}")))?;
                let delta = decimal_to_canonical(&delta_d);
                mismatch_delta = Some(delta.clone());
                findings.push(HealthFinding {
                    severity: Severity::Error,
                    code: "AMOUNT_MISMATCH".to_owned(),
                    cell_ref: format!("{amount_col}{}", row.row),
                    row: Some(row.row),
                    item_name: Some(name.clone()),
                    declared: Some(decl.clone()),
                    expected: Some(rec.clone()),
                    delta: Some(delta.clone()),
                    message: if component_basis {
                        format!("'{name}' 성분별 재계산 합계 {rec}원과 원본 기재액 {decl}원이 다릅니다(차이 {delta}원).")
                    } else {
                        format!(
                            "'{name}' 수량({quantity}) × 단가({}) = {rec}원이나 원본 기재액은 {decl}원입니다(차이 {delta}원).",
                            total_unit_price.as_deref().unwrap_or("?"),
                        )
                    },
                });
            }
        }

        let mut flag_names = Vec::new();
        for flag in row.flags.iter() {
            flag_names.push(flag.as_str().to_owned());
            let (sev, msg) = flag_korean_message(flag);
            if matches!(sev, Severity::Error | Severity::Warning) {
                findings.push(HealthFinding {
                    severity: sev,
                    code: flag.as_str().to_owned(),
                    cell_ref: format!("행 {}", row.row),
                    row: Some(row.row),
                    item_name: Some(name.clone()),
                    declared: declared_total.clone(),
                    expected: recomputed_total.clone(),
                    delta: None,
                    message: format!("'{name}': {msg}"),
                });
            }
        }

        items.push(BoqItemView {
            row: row.row,
            line_key: row
                .line_key
                .clone()
                .unwrap_or_else(|| format!("ROW-{}", row.row)),
            path: row.path.clone(),
            name,
            spec,
            unit,
            quantity,
            material_price: mat_p,
            labor_price: lab_p,
            expense_price: exp_p,
            total_unit_price,
            declared_total,
            recomputed_total,
            mismatch_delta,
            price_basis: row
                .price_basis
                .map_or_else(|| "UNKNOWN".to_owned(), |b| b.as_str().to_owned()),
            flags: flag_names,
            note: row.values[Role::Note].clone().unwrap_or_default(),
        });
    }

    for chk in &parsed.checks {
        if chk.difference != "0" {
            let code = if chk.kind == RowKind::Total {
                "TOTAL_MISMATCH"
            } else {
                "SUBTOTAL_MISMATCH"
            };
            findings.push(HealthFinding {
                severity: Severity::Error,
                code: code.to_owned(),
                cell_ref: format!("{amount_col}{}", chk.row),
                row: Some(chk.row),
                item_name: Some(if chk.kind == RowKind::Total {
                    "총계".to_owned()
                } else {
                    "소계".to_owned()
                }),
                declared: Some(chk.declared.clone()),
                expected: Some(chk.expected.clone()),
                delta: Some(chk.difference.clone()),
                message: format!(
                    "{} 행({}) 합계 불일치: 기재액 {}원 vs 재합산 {}원 (차이 {}원 — 누락 행/범위 확인 필요).",
                    if chk.kind == RowKind::Total { "총계" } else { "소계" },
                    chk.row,
                    chk.declared,
                    chk.expected,
                    chk.difference
                ),
            });
        }
    }

    let recomputed_sum = decimal_to_canonical(&recomputed_sum_dec);
    let declared_total = parsed.totals.declared_total.clone();
    let total_mismatch_delta = match &declared_total {
        Some(decl) => {
            let decl_d = parse_decimal(decl)?;
            if decl_d != recomputed_sum_dec {
                let d_dec = ctx
                    .sub(&recomputed_sum_dec, &decl_d)
                    .map_err(|s| BoqError::invalid(format!("DECIMAL_ERROR: {s:?}")))?;
                let d = decimal_to_canonical(&d_dec);
                let already = findings
                    .iter()
                    .any(|f| f.code == "TOTAL_MISMATCH" && f.delta.as_deref() == Some(d.as_str()));
                if !already {
                    findings.push(HealthFinding {
                        severity: Severity::Error,
                        code: "GRAND_TOTAL_MISMATCH".to_owned(),
                        cell_ref: "총계".to_owned(),
                        row: None,
                        item_name: Some("전체 합계".to_owned()),
                        declared: Some(decl.clone()),
                        expected: Some(recomputed_sum.clone()),
                        delta: Some(d.clone()),
                        message: format!(
                            "시트 기재 총계({decl}원)와 개별 품목 재계산 합({recomputed_sum}원)이 {d}원 차이납니다."
                        ),
                    });
                }
                Some(d)
            } else {
                Some("0".to_owned())
            }
        }
        None => None,
    };

    let error_count = findings
        .iter()
        .filter(|f| f.severity == Severity::Error)
        .count();
    let warning_count = findings
        .iter()
        .filter(|f| f.severity == Severity::Warning)
        .count();
    let info_count = findings
        .iter()
        .filter(|f| f.severity == Severity::Info)
        .count();

    let inferred_rounding = parsed.rounding.policy.as_ref().map(|p| {
        format!(
            "{}/{} ({})",
            p.rounding,
            p.quantum.unwrap_or("none"),
            p.total_basis
        )
    });

    Ok(HealthCheckReport {
        format: HEALTH_FORMAT.to_owned(),
        official_notice: OFFICIAL_NOTICE.to_owned(),
        file_name: file_name.to_owned(),
        file_sha256,
        byte_size,
        producer,
        formula_cache,
        sheet_names,
        selected_sheet,
        status: parsed.status.to_owned(),
        header_rows: parsed.header_rows,
        summary: HealthSummary {
            total_rows: parsed.rows.len(),
            item_count: items.len(),
            error_count,
            warning_count,
            info_count,
            declared_total,
            recomputed_total: recomputed_sum,
            total_mismatch_delta,
            inferred_rounding,
        },
        findings,
        items,
    })
}

fn norm_key(s: &str) -> String {
    pytext::nfkc(s)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn item_effective_amount(it: &BoqItemView) -> String {
    it.recomputed_total
        .clone()
        .or_else(|| it.declared_total.clone())
        .unwrap_or_else(|| "0".to_owned())
}

/// Collision-free tuple key for Tier 2 matching (immune to `|` or `/` inside item text).
type NameSpecKey = (Vec<String>, String, String, String);
/// Collision-free tuple key for Tier 3 matching.
type NameUnitKey = (Vec<String>, String, String);
/// Collision-free tuple key for Tier 4 unit-change matching (same path + name + spec, different unit).
type PathNameSpecKey = (Vec<String>, String, String);

/// Strip upstream `estimate_sheet` duplicate-occurrence suffix (`.2`, `.3`, ...) so swapped
/// duplicate rows are recognized as a single duplicate group and NEVER falsely auto-matched (A-01 fix).
fn base_line_key(k: &str) -> &str {
    if let Some((prefix, suffix)) = k.rsplit_once('.')
        && !prefix.is_empty()
        && !suffix.is_empty()
        && suffix.bytes().all(|b| b.is_ascii_digit())
    {
        return prefix;
    }
    k
}

fn name_spec_tuple(it: &BoqItemView) -> NameSpecKey {
    (
        it.path.iter().map(|s| norm_key(s)).collect(),
        norm_key(&it.name),
        norm_key(&it.spec),
        norm_unit_compat(&it.unit),
    )
}

fn name_unit_tuple(it: &BoqItemView) -> NameUnitKey {
    (
        it.path.iter().map(|s| norm_key(s)).collect(),
        norm_key(&it.name),
        norm_unit_compat(&it.unit),
    )
}

fn path_name_spec_tuple(it: &BoqItemView) -> PathNameSpecKey {
    (
        it.path.iter().map(|s| norm_key(s)).collect(),
        norm_key(&it.name),
        norm_key(&it.spec),
    )
}

/// Compare Before (당초) and After (변경) Korean BOQ `.xlsx` files with strict bidirectional
/// 3-tier uniqueness matching, unit-mismatch factor isolation, and algebraic conservation.
pub fn diff_xlsx_revisions(
    before_bytes: &[u8],
    before_name: &str,
    after_bytes: &[u8],
    after_name: &str,
    project: &str,
) -> Result<BoqDiffReport, BoqError> {
    let before = inspect_xlsx_health(before_bytes, before_name, None)?;
    let after = inspect_xlsx_health(after_bytes, after_name, None)?;
    diff_health_reports(before, after, project)
}

/// Pure typed diff engine operating directly on two `HealthCheckReport`s (testable with synthetic
/// unit-mismatch & duplicate-row counterexamples).
pub fn diff_health_reports(
    before: HealthCheckReport,
    after: HealthCheckReport,
    project: &str,
) -> Result<BoqDiffReport, BoqError> {
    for source in [&before, &after] {
        if source.status != "PARSED"
            || source.items.is_empty()
            || source.findings.iter().any(|f| {
                matches!(
                    f.code.as_str(),
                    "MISSING_QUANTITY"
                        | "MISSING_UNIT_PRICE"
                        | "BAD_NUMBER"
                        | "ERROR_CELL"
                        | "NO_CACHE"
                        | "OUT_OF_RANGE"
                )
            })
        {
            return Err(BoqError::invalid(
                "INCOMPLETE_BOQ: 매핑 또는 필수 수치가 확인되지 않은 내역은 비교할 수 없습니다",
            ));
        }
    }
    let mut matched_after = vec![false; after.items.len()];
    let mut matched_before = vec![false; before.items.len()];
    let mut pairs: Vec<(usize, usize, MatchKind)> = Vec::new();

    // Tier 1: Strict bidirectional unique BASE `line_key` (strips `.2`/`.3` occurrence suffixes
    // emitted by `estimate_sheet::analyze` so swapped duplicate rows are NEVER auto-matched — A-01 fix!)
    let mut b_key_counts: BTreeMap<&str, usize> = BTreeMap::new();
    let mut a_key_counts: BTreeMap<&str, usize> = BTreeMap::new();
    for it in &before.items {
        *b_key_counts.entry(base_line_key(&it.line_key)).or_insert(0) += 1;
    }
    for it in &after.items {
        *a_key_counts.entry(base_line_key(&it.line_key)).or_insert(0) += 1;
    }
    let mut a_by_key: BTreeMap<&str, usize> = BTreeMap::new();
    for (ai, it) in after.items.iter().enumerate() {
        let bk = base_line_key(&it.line_key);
        if a_key_counts.get(bk).copied() == Some(1) {
            a_by_key.insert(bk, ai);
        }
    }
    for (bi, bit) in before.items.iter().enumerate() {
        let bk = base_line_key(&bit.line_key);
        if b_key_counts.get(bk).copied() == Some(1)
            && let Some(&ai) = a_by_key.get(bk)
            && !matched_after[ai]
        {
            matched_before[bi] = true;
            matched_after[ai] = true;
            pairs.push((bi, ai, MatchKind::ExactKey));
        }
    }

    // Tier 2: Strict bidirectional unique `(path, name, spec, unit)` tuple (A-01 fix!)
    let mut b_ns_counts: BTreeMap<NameSpecKey, usize> = BTreeMap::new();
    let mut a_ns_map: BTreeMap<NameSpecKey, Vec<usize>> = BTreeMap::new();
    for (bi, bit) in before.items.iter().enumerate() {
        if !matched_before[bi] {
            *b_ns_counts.entry(name_spec_tuple(bit)).or_insert(0) += 1;
        }
    }
    for (ai, ait) in after.items.iter().enumerate() {
        if !matched_after[ai] {
            a_ns_map.entry(name_spec_tuple(ait)).or_default().push(ai);
        }
    }
    for (bi, bit) in before.items.iter().enumerate() {
        if matched_before[bi] {
            continue;
        }
        let k = name_spec_tuple(bit);
        if b_ns_counts.get(&k).copied() == Some(1)
            && let Some(list) = a_ns_map.get(&k)
            && list.len() == 1
            && !matched_after[list[0]]
        {
            let ai = list[0];
            matched_before[bi] = true;
            matched_after[ai] = true;
            pairs.push((bi, ai, MatchKind::ExactNameSpec));
        }
    }

    // Tier 3: Strict bidirectional unique `(name, unit)` tuple (flagged `needs_human = true`, A-01 fix!)
    let mut b_nu_counts: BTreeMap<NameUnitKey, usize> = BTreeMap::new();
    let mut a_nu_map: BTreeMap<NameUnitKey, Vec<usize>> = BTreeMap::new();
    for (bi, bit) in before.items.iter().enumerate() {
        if !matched_before[bi] {
            *b_nu_counts.entry(name_unit_tuple(bit)).or_insert(0) += 1;
        }
    }
    for (ai, ait) in after.items.iter().enumerate() {
        if !matched_after[ai] {
            a_nu_map.entry(name_unit_tuple(ait)).or_default().push(ai);
        }
    }
    for (bi, bit) in before.items.iter().enumerate() {
        if matched_before[bi] {
            continue;
        }
        let k = name_unit_tuple(bit);
        if b_nu_counts.get(&k).copied() == Some(1)
            && let Some(list) = a_nu_map.get(&k)
            && list.len() == 1
            && !matched_after[list[0]]
        {
            let ai = list[0];
            matched_before[bi] = true;
            matched_after[ai] = true;
            pairs.push((bi, ai, MatchKind::FuzzyName));
        }
    }

    // Tier 4: Strict bidirectional unique `(path, name, spec)` across DIFFERENT units (A-02 fix).
    // Routes real XLSX unit changes (e.g., `1 m @ 100` -> `100 cm @ 1`) into unit-change isolation
    // (`delta_qty = None`, `unit_change_unclassified_total`, `needs_human = true`) instead of
    // dropping into unrelated Removed + Added rows.
    let mut b_pns_counts: BTreeMap<PathNameSpecKey, usize> = BTreeMap::new();
    let mut a_pns_map: BTreeMap<PathNameSpecKey, Vec<usize>> = BTreeMap::new();
    for (bi, bit) in before.items.iter().enumerate() {
        if !matched_before[bi] {
            *b_pns_counts.entry(path_name_spec_tuple(bit)).or_insert(0) += 1;
        }
    }
    for (ai, ait) in after.items.iter().enumerate() {
        if !matched_after[ai] {
            a_pns_map
                .entry(path_name_spec_tuple(ait))
                .or_default()
                .push(ai);
        }
    }
    for (bi, bit) in before.items.iter().enumerate() {
        if matched_before[bi] {
            continue;
        }
        let k = path_name_spec_tuple(bit);
        if b_pns_counts.get(&k).copied() == Some(1)
            && let Some(list) = a_pns_map.get(&k)
            && list.len() == 1
            && !matched_after[list[0]]
        {
            let ai = list[0];
            if norm_unit_compat(&bit.unit) != norm_unit_compat(&after.items[ai].unit) {
                matched_before[bi] = true;
                matched_after[ai] = true;
                pairs.push((bi, ai, MatchKind::FuzzyName));
            }
        }
    }

    // Detect ambiguous duplicate groups left unmatched for clear diagnostic tagging
    let ambiguous_ns: BTreeSet<NameSpecKey> = b_ns_counts
        .iter()
        .filter(|(k, c)| **c > 1 || a_ns_map.get(*k).is_some_and(|v| v.len() > 1))
        .map(|(k, _)| k.clone())
        .collect();

    pairs.sort_by_key(|&(_, ai, _)| ai);

    let ctx = decimal_ctx();
    let mut rows = Vec::with_capacity(pairs.len());
    let mut before_total = Decimal::zero();
    let mut after_total = Decimal::zero();
    let mut delta_total = Decimal::zero();
    let mut qty_effect_total = Decimal::zero();
    let mut price_effect_total = Decimal::zero();
    let mut unit_change_unclassified_total = Decimal::zero();
    let mut added_total = Decimal::zero();
    let mut removed_total = Decimal::zero();
    let mut added_count = 0usize;
    let mut removed_count = 0usize;
    let mut changed_count = 0usize;
    let mut unchanged_count = 0usize;
    let mut needs_human_count = 0usize;

    for (bi, ai, mk) in pairs {
        let b = &before.items[bi];
        let a = &after.items[ai];
        let b_amt = item_effective_amount(b);
        let a_amt = item_effective_amount(a);
        let b_amt_d = parse_decimal(&b_amt)?;
        let a_amt_d = parse_decimal(&a_amt)?;
        let d_amt_d = ctx
            .sub(&a_amt_d, &b_amt_d)
            .map_err(|s| BoqError::invalid(format!("DECIMAL_ERROR: {s:?}")))?;
        let d_amt = decimal_to_canonical(&d_amt_d);
        let unit_changed = norm_unit_compat(&b.unit) != norm_unit_compat(&a.unit);

        before_total = ctx
            .add(&before_total, &b_amt_d)
            .map_err(|s| BoqError::invalid(format!("DECIMAL_ERROR: {s:?}")))?;
        after_total = ctx
            .add(&after_total, &a_amt_d)
            .map_err(|s| BoqError::invalid(format!("DECIMAL_ERROR: {s:?}")))?;
        delta_total = ctx
            .add(&delta_total, &d_amt_d)
            .map_err(|s| BoqError::invalid(format!("DECIMAL_ERROR: {s:?}")))?;

        let mut tags = Vec::new();
        let mut needs_human = false;

        if mk == MatchKind::FuzzyName {
            tags.push("규격/경로 변경 추정(사람확인)".to_owned());
            needs_human = true;
        }
        if unit_changed {
            tags.push("UNIT_MISMATCH".to_owned());
            tags.push(format!(
                "단위 변경 ({} → {}) — 수량·단가 자동 분해 제외(사람확인)",
                b.unit, a.unit
            ));
            needs_human = true;
        }
        let (d_qty, d_qty_d) = if unit_changed {
            (None, None)
        } else {
            let a_q = parse_decimal(&a.quantity)?;
            let b_q = parse_decimal(&b.quantity)?;
            let dq_d = ctx
                .sub(&a_q, &b_q)
                .map_err(|s| BoqError::invalid(format!("DECIMAL_ERROR: {s:?}")))?;
            if !dq_d.is_zero() {
                tags.push(format!("수량 변동 ({} → {})", b.quantity, a.quantity));
            }
            (Some(decimal_to_canonical(&dq_d)), Some(dq_d))
        };
        if !unit_changed && b.total_unit_price != a.total_unit_price {
            tags.push(format!(
                "단가 변동 ({} → {})",
                b.total_unit_price.as_deref().unwrap_or("-"),
                a.total_unit_price.as_deref().unwrap_or("-")
            ));
        }
        if b.mismatch_delta.is_some() || a.mismatch_delta.is_some() {
            tags.push("원본 산식 불일치 이력".to_owned());
            needs_human = true;
        }
        if b.flags.iter().any(|f| f == "NEGATIVE_QUANTITY")
            || a.flags.iter().any(|f| f == "NEGATIVE_QUANTITY")
        {
            tags.push("음수 수량 포함(감액 확인)".to_owned());
            needs_human = true;
        }

        // A-02 FIX: When unit changed, NEVER subtract quantities across incompatible units!
        if unit_changed {
            unit_change_unclassified_total = ctx
                .add(&unit_change_unclassified_total, &d_amt_d)
                .map_err(|s| BoqError::invalid(format!("DECIMAL_ERROR: {s:?}")))?;
        } else {
            let qty_eff_d = match (&d_qty_d, &b.total_unit_price) {
                (Some(dq_d), Some(bp)) if !dq_d.is_zero() => {
                    let bp_d = parse_decimal(bp)?;
                    ctx.mul(dq_d, &bp_d)
                        .map_err(|s| BoqError::invalid(format!("DECIMAL_ERROR: {s:?}")))?
                }
                _ => Decimal::zero(),
            };
            let price_eff_d = ctx
                .sub(&d_amt_d, &qty_eff_d)
                .map_err(|s| BoqError::invalid(format!("DECIMAL_ERROR: {s:?}")))?;
            qty_effect_total = ctx
                .add(&qty_effect_total, &qty_eff_d)
                .map_err(|s| BoqError::invalid(format!("DECIMAL_ERROR: {s:?}")))?;
            price_effect_total = ctx
                .add(&price_effect_total, &price_eff_d)
                .map_err(|s| BoqError::invalid(format!("DECIMAL_ERROR: {s:?}")))?;
        }

        let is_changed = !d_amt_d.is_zero() || !tags.is_empty();
        let status = if needs_human {
            needs_human_count += 1;
            if is_changed {
                changed_count += 1;
            } else {
                unchanged_count += 1;
            }
            DiffStatus::NeedsReview
        } else if is_changed {
            changed_count += 1;
            DiffStatus::Changed
        } else {
            unchanged_count += 1;
            DiffStatus::Same
        };

        rows.push(DiffRow {
            status,
            match_kind: mk,
            line_key: a.line_key.clone(),
            path: a.path.clone(),
            name: a.name.clone(),
            spec: a.spec.clone(),
            unit: a.unit.clone(),
            before_name: Some(b.name.clone()),
            before_spec: Some(b.spec.clone()),
            before_unit: Some(b.unit.clone()),
            before_row: Some(b.row),
            after_row: Some(a.row),
            before_qty: Some(b.quantity.clone()),
            after_qty: Some(a.quantity.clone()),
            delta_qty: d_qty,
            before_unit_price: b.total_unit_price.clone(),
            after_unit_price: a.total_unit_price.clone(),
            before_amount: b_amt,
            after_amount: a_amt,
            delta_amount: d_amt,
            reason_tags: tags,
            needs_human,
        });
    }

    // Removed items (present only in before)
    for (bi, b) in before.items.iter().enumerate() {
        if matched_before[bi] {
            continue;
        }
        let b_amt = item_effective_amount(b);
        let b_amt_d = parse_decimal(&b_amt)?;
        let d_amt_d = ctx
            .sub(&Decimal::zero(), &b_amt_d)
            .map_err(|s| BoqError::invalid(format!("DECIMAL_ERROR: {s:?}")))?;
        let d_amt = decimal_to_canonical(&d_amt_d);
        let d_qty = dec_sub("0", &b.quantity)?;
        before_total = ctx
            .add(&before_total, &b_amt_d)
            .map_err(|s| BoqError::invalid(format!("DECIMAL_ERROR: {s:?}")))?;
        delta_total = ctx
            .add(&delta_total, &d_amt_d)
            .map_err(|s| BoqError::invalid(format!("DECIMAL_ERROR: {s:?}")))?;
        removed_total = ctx
            .add(&removed_total, &d_amt_d)
            .map_err(|s| BoqError::invalid(format!("DECIMAL_ERROR: {s:?}")))?;
        removed_count += 1;

        let is_ambiguous = ambiguous_ns.contains(&name_spec_tuple(b));
        let non_zero = !b_amt_d.is_zero();
        let needs_human = is_ambiguous || non_zero;
        if needs_human {
            needs_human_count += 1;
        }
        let mut reason_tags = vec![if is_ambiguous {
            "중복 품목 미매칭(수동 확인 필요)".to_owned()
        } else {
            "품목 삭제(감액 확인 필요)".to_owned()
        }];
        if b.flags.iter().any(|f| f == "NEGATIVE_QUANTITY") {
            reason_tags.push("음수 수량 포함".to_owned());
        }

        rows.push(DiffRow {
            status: DiffStatus::Removed,
            match_kind: MatchKind::Unmatched,
            line_key: b.line_key.clone(),
            path: b.path.clone(),
            name: b.name.clone(),
            spec: b.spec.clone(),
            unit: b.unit.clone(),
            before_name: Some(b.name.clone()),
            before_spec: Some(b.spec.clone()),
            before_unit: Some(b.unit.clone()),
            before_row: Some(b.row),
            after_row: None,
            before_qty: Some(b.quantity.clone()),
            after_qty: None,
            delta_qty: Some(d_qty),
            before_unit_price: b.total_unit_price.clone(),
            after_unit_price: None,
            before_amount: b_amt,
            after_amount: "0".to_owned(),
            delta_amount: d_amt,
            reason_tags,
            needs_human,
        });
    }

    // Added items (present only in after)
    for (ai, a) in after.items.iter().enumerate() {
        if matched_after[ai] {
            continue;
        }
        let a_amt = item_effective_amount(a);
        let a_amt_d = parse_decimal(&a_amt)?;
        after_total = ctx
            .add(&after_total, &a_amt_d)
            .map_err(|s| BoqError::invalid(format!("DECIMAL_ERROR: {s:?}")))?;
        delta_total = ctx
            .add(&delta_total, &a_amt_d)
            .map_err(|s| BoqError::invalid(format!("DECIMAL_ERROR: {s:?}")))?;
        added_total = ctx
            .add(&added_total, &a_amt_d)
            .map_err(|s| BoqError::invalid(format!("DECIMAL_ERROR: {s:?}")))?;
        added_count += 1;
        needs_human_count += 1;

        let is_ambiguous = ambiguous_ns.contains(&name_spec_tuple(a));
        let reason_tags = vec![if is_ambiguous {
            "중복 품목 미매칭(수동 확인 필요)".to_owned()
        } else {
            "신규 품목 추가(신규비목 여부 확인)".to_owned()
        }];

        rows.push(DiffRow {
            status: DiffStatus::Added,
            match_kind: MatchKind::Unmatched,
            line_key: a.line_key.clone(),
            path: a.path.clone(),
            name: a.name.clone(),
            spec: a.spec.clone(),
            unit: a.unit.clone(),
            before_name: None,
            before_spec: None,
            before_unit: None,
            before_row: None,
            after_row: Some(a.row),
            before_qty: None,
            after_qty: Some(a.quantity.clone()),
            delta_qty: Some(a.quantity.clone()),
            before_unit_price: None,
            after_unit_price: a.total_unit_price.clone(),
            before_amount: "0".to_owned(),
            after_amount: a_amt.clone(),
            delta_amount: a_amt,
            reason_tags,
            needs_human: true,
        });
    }

    let report = BoqDiffReport {
        format: DIFF_FORMAT.to_owned(),
        official_notice: OFFICIAL_NOTICE.to_owned(),
        project: project.to_owned(),
        before_source: SourceRef {
            role: SourceRole::BeforeBoq,
            file_name: before.file_name,
            sha256: before.file_sha256,
            byte_size: before.byte_size,
            media_type: XLSX_MIME.to_owned(),
        },
        after_source: SourceRef {
            role: SourceRole::AfterBoq,
            file_name: after.file_name,
            sha256: after.file_sha256,
            byte_size: after.byte_size,
            media_type: XLSX_MIME.to_owned(),
        },
        before_sheet: before.selected_sheet,
        after_sheet: after.selected_sheet,
        summary: BoqDiffSummary {
            before_total: decimal_to_canonical(&before_total),
            after_total: decimal_to_canonical(&after_total),
            delta_total: decimal_to_canonical(&delta_total),
            quantity_effect_total: decimal_to_canonical(&qty_effect_total),
            price_effect_total: decimal_to_canonical(&price_effect_total),
            unit_change_unclassified_total: decimal_to_canonical(&unit_change_unclassified_total),
            added_total: decimal_to_canonical(&added_total),
            removed_total: decimal_to_canonical(&removed_total),
            added_count,
            removed_count,
            changed_count,
            unchanged_count,
            needs_human_count,
            source_health_error_count: before.summary.error_count + after.summary.error_count,
        },
        rows,
    };

    // Self-check every generated diff through the common domain validator!
    validate_boq_diff_report(&report)?;
    Ok(report)
}

/// Normalize & level 2..10 subcontractor `.xlsx` quotes across common items, flagging
/// missing scopes (`PATH_GAP`) and unit-price spreads > 30%.
pub fn level_quotes(inputs: &[(String, String, &[u8])]) -> Result<QuoteLevelingReport, BoqError> {
    if inputs.len() < 2 {
        return Err(BoqError::invalid(
            "견적 비교에는 최소 2개 업체 파일이 필요합니다",
        ));
    }
    if inputs.len() > 10 {
        return Err(BoqError::invalid(
            "최대 10개 업체까지 동시 비교할 수 있습니다",
        ));
    }

    let mut parsed_vendors = Vec::with_capacity(inputs.len());
    for (vname, fname, bytes) in inputs {
        let rep = inspect_xlsx_health(bytes, fname, None)?;
        parsed_vendors.push((vname.clone(), rep));
    }

    type QuoteKey = (Vec<String>, String, String, String, usize);
    let mut key_order: Vec<QuoteKey> = Vec::new();
    let mut seen: BTreeSet<QuoteKey> = BTreeSet::new();
    let mut meta: BTreeMap<QuoteKey, (Vec<String>, String, String, String)> = BTreeMap::new();
    let mut vendor_maps: Vec<BTreeMap<QuoteKey, &BoqItemView>> = Vec::new();

    for (_, rep) in &parsed_vendors {
        let mut map = BTreeMap::new();
        let mut occurrences = BTreeMap::new();
        for it in &rep.items {
            let base = name_spec_tuple(it);
            let occurrence = occurrences.entry(base.clone()).or_insert(0usize);
            *occurrence += 1;
            let k = (base.0, base.1, base.2, base.3, *occurrence);
            if seen.insert(k.clone()) {
                key_order.push(k.clone());
                meta.insert(
                    k.clone(),
                    (
                        it.path.clone(),
                        it.name.clone(),
                        it.spec.clone(),
                        it.unit.clone(),
                    ),
                );
            }
            map.entry(k).or_insert(it);
        }
        vendor_maps.push(map);
    }

    let mut missing_counts = vec![0usize; parsed_vendors.len()];
    let mut outlier_counts = vec![0usize; parsed_vendors.len()];
    let mut rows = Vec::with_capacity(key_order.len());
    let mut findings = Vec::new();

    for k in key_order {
        let (path, name, spec, unit) = meta.get(&k).cloned().unwrap_or_default();
        let mut prices: Vec<(usize, Decimal, String)> = Vec::new();
        let mut cells = Vec::with_capacity(parsed_vendors.len());
        let mut row_flags = Vec::new();
        if k.4 > 1
            || vendor_maps.iter().any(|map| {
                map.contains_key(&(k.0.clone(), k.1.clone(), k.2.clone(), k.3.clone(), 2))
            })
        {
            row_flags.push("AMBIGUOUS_DUPLICATE".to_owned());
        }

        for (vi, (vname, _)) in parsed_vendors.iter().enumerate() {
            if let Some(it) = vendor_maps[vi].get(&k) {
                if let Some(ref up) = it.total_unit_price
                    && let Ok(d) = parse_decimal(up)
                {
                    if d > Decimal::zero() {
                        prices.push((vi, d, up.clone()));
                    } else if !row_flags.iter().any(|f| f == "ZERO_PRICE_TRAP") {
                        row_flags.push("ZERO_PRICE_TRAP".to_owned());
                    }
                }
                cells.push(VendorQuoteCell {
                    vendor_name: vname.clone(),
                    present: true,
                    row: Some(it.row),
                    quantity: Some(it.quantity.clone()),
                    unit_price: it.total_unit_price.clone(),
                    amount: Some(item_effective_amount(it)),
                    is_outlier: false,
                });
            } else {
                missing_counts[vi] += 1;
                if !row_flags.iter().any(|f| f == "MISSING_ITEM") {
                    row_flags.push("MISSING_ITEM".to_owned());
                }
                cells.push(VendorQuoteCell {
                    vendor_name: vname.clone(),
                    present: false,
                    row: None,
                    quantity: None,
                    unit_price: None,
                    amount: None,
                    is_outlier: false,
                });
            }
        }

        let (min_p, max_p, spread_pct) = if let (Some(min_entry), Some(max_entry)) = (
            prices.iter().min_by(|a, b| a.1.cmp(&b.1)),
            prices.iter().max_by(|a, b| a.1.cmp(&b.1)),
        ) {
            let threshold = dec_mul(&min_entry.2, "1.30")?;
            let high_spread = parse_decimal(&max_entry.2)? > parse_decimal(&threshold)?;
            if high_spread {
                row_flags.push("HIGH_SPREAD_OVER_30PCT".to_owned());
                cells[max_entry.0].is_outlier = true;
                outlier_counts[max_entry.0] += 1;
            }
            let diff = dec_sub(&max_entry.2, &min_entry.2)?;
            let pct_label = if parse_decimal(&diff)? == Decimal::zero() {
                "0%".to_owned()
            } else if high_spread {
                ">30%".to_owned()
            } else {
                "<=30%".to_owned()
            };
            (
                Some(min_entry.2.clone()),
                Some(max_entry.2.clone()),
                Some(pct_label),
            )
        } else {
            (None, None, None)
        };

        rows.push(QuoteLevelRow {
            match_key: serde_json::to_string(&k).map_err(|e| BoqError::invalid(e.to_string()))?,
            path,
            name,
            spec,
            unit,
            min_unit_price: min_p,
            max_unit_price: max_p,
            spread_pct,
            flags: row_flags,
            quotes: cells,
        });
    }

    let mut vendors = Vec::with_capacity(parsed_vendors.len());
    for (vi, (vname, rep)) in parsed_vendors.into_iter().enumerate() {
        if missing_counts[vi] > 0 {
            findings.push(format!(
                "{vname}: 전체 비교 항목 중 {}건 누락(PATH_GAP) — 최저가 착시 여부 확인 필요.",
                missing_counts[vi]
            ));
        }
        if outlier_counts[vi] > 0 {
            findings.push(format!(
                "{vname}: 최저 단가 대비 30% 이상 높은 품목 {}건 발견.",
                outlier_counts[vi]
            ));
        }
        vendors.push(VendorSummary {
            vendor_name: vname,
            file_name: rep.file_name,
            file_sha256: rep.file_sha256,
            selected_sheet: rep.selected_sheet,
            item_count: rep.items.len(),
            recomputed_total: rep.summary.recomputed_total,
            missing_item_count: missing_counts[vi],
            outlier_count: outlier_counts[vi],
        });
    }

    Ok(QuoteLevelingReport {
        format: QUOTE_LEVEL_FORMAT.to_owned(),
        official_notice: OFFICIAL_NOTICE.to_owned(),
        vendors,
        rows,
        findings,
    })
}

/// Seal a validated `BoqDiffReport` directly into an open `.ccase` v1 tamper-evident record.
#[allow(clippy::too_many_arguments)]
pub fn seal_ccase_from_diff(
    diff: &BoqDiffReport,
    case_id: &str,
    title: &str,
    actor: &str,
    created_at: &str,
    previous_hash: Option<String>,
    pins: Vec<SpatialPinV1>,
    rule_refs: Vec<RuleRef>,
) -> Result<ChangeCaseV1, BoqError> {
    validate_boq_diff_report(diff)?;
    let body = ChangeCaseBody {
        format: CCASE_FORMAT.to_owned(),
        case_id: case_id.to_owned(),
        project: diff.project.clone(),
        title: title.to_owned(),
        created_at: created_at.to_owned(),
        actor: actor.to_owned(),
        official_notice: OFFICIAL_NOTICE.to_owned(),
        previous_hash,
        sources: vec![diff.before_source.clone(), diff.after_source.clone()],
        boq_diff: Some(CcaseBoqDiff {
            before_total: diff.summary.before_total.clone(),
            after_total: diff.summary.after_total.clone(),
            delta_total: diff.summary.delta_total.clone(),
            added_count: diff.summary.added_count,
            removed_count: diff.summary.removed_count,
            changed_count: diff.summary.changed_count,
            unchanged_count: diff.summary.unchanged_count,
            needs_human_count: diff.summary.needs_human_count,
            rows: diff.rows.clone(),
        }),
        rule_refs,
        pins,
        review_state: ReviewState::Open,
        decision: None,
    };
    Ok(ChangeCaseV1::seal(body)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export_xlsx::{CellVal, is_plain_number, write_xlsx_sheets};
    use arch_schema::verify_ccase_json;

    fn mock_health(items: Vec<BoqItemView>) -> HealthCheckReport {
        let mut total = "0".to_owned();
        for it in &items {
            if let Some(ref rt) = it.recomputed_total {
                total = dec_add(&total, rt).unwrap_or(total);
            }
        }
        HealthCheckReport {
            format: HEALTH_FORMAT.to_owned(),
            official_notice: OFFICIAL_NOTICE.to_owned(),
            file_name: "mock.xlsx".to_owned(),
            file_sha256: "a".repeat(64),
            byte_size: 100,
            producer: Some("Excel".to_owned()),
            formula_cache: "PRESENT".to_owned(),
            sheet_names: vec!["내역".to_owned()],
            selected_sheet: "내역".to_owned(),
            status: "PARSED".to_owned(),
            header_rows: Some([1, 1]),
            summary: HealthSummary {
                total_rows: items.len(),
                item_count: items.len(),
                error_count: 0,
                warning_count: 0,
                info_count: 0,
                declared_total: Some(total.clone()),
                recomputed_total: total,
                total_mismatch_delta: Some("0".to_owned()),
                inferred_rounding: None,
            },
            findings: vec![],
            items,
        }
    }

    fn mock_item(
        row: u32,
        key: &str,
        name: &str,
        unit: &str,
        qty: &str,
        up: &str,
        amt: &str,
    ) -> BoqItemView {
        BoqItemView {
            row,
            line_key: key.to_owned(),
            path: vec!["건축".to_owned()],
            name: name.to_owned(),
            spec: "S".to_owned(),
            unit: unit.to_owned(),
            quantity: qty.to_owned(),
            material_price: None,
            labor_price: None,
            expense_price: None,
            total_unit_price: Some(up.to_owned()),
            declared_total: Some(amt.to_owned()),
            recomputed_total: Some(amt.to_owned()),
            mismatch_delta: None,
            price_basis: "UNKNOWN".to_owned(),
            flags: vec![],
            note: String::new(),
        }
    }

    #[test]
    fn health_checker_catches_item_and_total_mismatches() -> Result<(), Box<dyn std::error::Error>>
    {
        let pack = samples::build_demo_pack()?;
        let rep = inspect_xlsx_health(&pack.before_xlsx, pack.before_name, None)?;
        assert_eq!(rep.status, "PARSED");
        assert_eq!(rep.summary.item_count, 5);
        assert_eq!(rep.summary.recomputed_total, "25820000");
        assert_eq!(rep.summary.declared_total.as_deref(), Some("23620000"));
        assert!(rep.findings.iter().any(|f| f.code == "AMOUNT_MISMATCH"));
        assert!(
            rep.findings
                .iter()
                .any(|f| f.code == "TOTAL_MISMATCH" || f.code == "GRAND_TOTAL_MISMATCH")
        );
        Ok(())
    }

    #[test]
    fn health_respects_component_rounding_basis() -> Result<(), Box<dyn std::error::Error>> {
        let headers = [
            "품명",
            "단위",
            "수량",
            "재료비단가",
            "재료비금액",
            "노무비단가",
            "노무비금액",
            "경비단가",
            "경비금액",
            "합계단가",
            "합계금액",
        ];
        for (declared, basis) in [
            ("22524", "SUM_OF_COMPONENTS"),
            ("22525", "QUANTITY_TIMES_TOTAL_PRICE"),
        ] {
            let xlsx = write_xlsx_sheets(&[(
                "내역",
                vec![
                    headers.into_iter().map(CellVal::text).collect(),
                    vec![
                        CellVal::text("품목"),
                        CellVal::text("m2"),
                        CellVal::number("12.5"),
                        CellVal::number("1235"),
                        CellVal::number("15437"),
                        CellVal::number("567"),
                        CellVal::number("7087"),
                        CellVal::number("0"),
                        CellVal::number("0"),
                        CellVal::number("1802"),
                        CellVal::number(declared),
                    ],
                ],
            )])?;
            let rep = inspect_xlsx_health(&xlsx, "rounding.xlsx", None)?;
            assert!(
                rep.summary
                    .inferred_rounding
                    .as_deref()
                    .is_some_and(|s| s.contains(basis)),
                "{rep:?}"
            );
            assert_eq!(rep.summary.recomputed_total, declared);
            // The parser may independently flag a component sum discrepancy for product-basis rows.
            if declared == "22524" {
                assert_eq!(rep.summary.error_count, 0, "{rep:?}");
            }
        }
        Ok(())
    }

    #[test]
    fn health_uses_two_row_archmap_fallback() -> Result<(), Box<dyn std::error::Error>> {
        use std::io::{Cursor, Read, Write};
        let xlsx = write_xlsx_sheets(&[(
            "내역",
            vec![
                vec![
                    CellVal::text("공종/품명"),
                    CellVal::text("단위"),
                    CellVal::text("설계량"),
                    CellVal::text("재료비"),
                    CellVal::Empty,
                    CellVal::text("노무비"),
                    CellVal::Empty,
                    CellVal::text("경비"),
                    CellVal::Empty,
                    CellVal::text("합계"),
                    CellVal::Empty,
                ],
                vec![
                    CellVal::Empty,
                    CellVal::Empty,
                    CellVal::Empty,
                    CellVal::text("단가"),
                    CellVal::text("금액"),
                    CellVal::text("단가"),
                    CellVal::text("금액"),
                    CellVal::text("단가"),
                    CellVal::text("금액"),
                    CellVal::text("단가"),
                    CellVal::text("금액"),
                ],
                vec![
                    CellVal::text("품목"),
                    CellVal::text("m2"),
                    CellVal::number("2"),
                    CellVal::number("3"),
                    CellVal::number("6"),
                    CellVal::number("5"),
                    CellVal::number("10"),
                    CellVal::number("7"),
                    CellVal::number("14"),
                    CellVal::number("15"),
                    CellVal::number("30"),
                ],
            ],
        )])?;
        // Exercise actual Excel horizontal and vertical merges, not just blank cells.
        let mut archive = zip::ZipArchive::new(Cursor::new(&xlsx))?;
        let mut merged = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i)?;
            if entry.name()? == "xl/worksheets/sheet1.xml" {
                let mut xml = String::new();
                entry.read_to_string(&mut xml)?;
                let xml = xml.replace(
                    "</sheetData></worksheet>",
                    r#"</sheetData><mergeCells count="7"><mergeCell ref="A1:A2"/><mergeCell ref="B1:B2"/><mergeCell ref="C1:C2"/><mergeCell ref="D1:E1"/><mergeCell ref="F1:G1"/><mergeCell ref="H1:I1"/><mergeCell ref="J1:K1"/></mergeCells></worksheet>"#,
                );
                merged.start_file(entry.name()?, zip::write::SimpleFileOptions::default())?;
                merged.write_all(xml.as_bytes())?;
            } else {
                merged.raw_copy_file(entry)?;
            }
        }
        let merged_xlsx = merged.finish()?.into_inner();
        let raw = read_xlsx(&merged_xlsx, None)?;
        assert_eq!(raw["sheets"][0]["merged"].as_array().map(Vec::len), Some(7));
        let baseline = estimate_sheet::parse_sheet(
            &raw,
            &Value::String("내역".into()),
            &Value::Null,
            &Value::Null,
        )?;
        assert_eq!(baseline.status, "NEEDS_MAPPING");
        let recipe = infer_archmap_recipe(&raw, "내역")?;
        assert_eq!(recipe.header_rows, [1, 2]);
        for (role, col) in [
            ("MATERIAL_PRICE", "D"),
            ("MATERIAL_AMOUNT", "E"),
            ("LABOR_PRICE", "F"),
            ("LABOR_AMOUNT", "G"),
            ("EXPENSE_PRICE", "H"),
            ("EXPENSE_AMOUNT", "I"),
            ("TOTAL_PRICE", "J"),
            ("TOTAL_AMOUNT", "K"),
        ] {
            assert_eq!(recipe.column_map.get(role).map(String::as_str), Some(col));
        }
        for bytes in [&xlsx, &merged_xlsx] {
            for override_name in [None, Some("내역")] {
                let rep = inspect_xlsx_health(bytes, "two-row.xlsx", override_name)?;
                assert_eq!(rep.status, "PARSED");
                assert_eq!(rep.summary.item_count, 1);
                assert_eq!(rep.summary.recomputed_total, "30");
                assert_eq!(rep.summary.error_count, 0, "{rep:?}");
            }
        }
        Ok(())
    }

    #[test]
    fn phased_quantity_conserved_despite_amount_drift() -> Result<(), BoqError> {
        let total = mock_health(vec![mock_item(1, "A", "레미콘", "m3", "100", "10", "1000")]);
        for (qty, amount, expected) in [
            ("100", "1100", PhaseRowStatus::ExactConserved),
            ("90", "1100", PhaseRowStatus::RemainingBalance),
            ("100", "999", PhaseRowStatus::ExactConserved),
            ("101", "999", PhaseRowStatus::OverAllocated),
        ] {
            let mut phase = mock_health(vec![mock_item(1, "A", "레미콘", "m3", qty, "11", amount)]);
            phase.file_sha256 = "b".repeat(64);
            let rep = verify_phased_boq_conservation(&total, &[("1차".to_owned(), phase)])?;
            assert_eq!(rep.rows[0].status, expected);
            assert_eq!(rep.conserved_ok, expected != PhaseRowStatus::OverAllocated);
            assert_eq!(
                rep.rows[0].amount_drift_info.as_deref(),
                (expected != PhaseRowStatus::OverAllocated).then_some("AMOUNT_DRIFT_INFO")
            );
        }
        Ok(())
    }

    #[test]
    fn diff_survives_row_reordering_and_conserves_exact_totals()
    -> Result<(), Box<dyn std::error::Error>> {
        let pack = samples::build_demo_pack()?;
        let diff = diff_xlsx_revisions(
            &pack.before_xlsx,
            pack.before_name,
            &pack.after_xlsx,
            pack.after_name,
            "DEMO-PRJ-01",
        )?;
        assert_eq!(diff.summary.before_total, "25820000");
        assert_eq!(diff.summary.after_total, "28940000");
        assert_eq!(diff.summary.delta_total, "3120000");
        assert_eq!(diff.summary.added_count, 1);
        assert_eq!(diff.summary.removed_count, 0);
        assert!(diff.summary.source_health_error_count >= 2);

        let x1 = export_change_xlsx(&diff)?;
        let x2 = export_change_xlsx(&diff)?;
        assert_eq!(x1, x2, "exported XLSX bytes must be 100% deterministic");
        let parsed_back = read_xlsx(&x1, None)?;
        assert_eq!(
            parsed_back
                .get("sheets")
                .and_then(Value::as_array)
                .map(Vec::len),
            Some(3)
        );

        let ccase = seal_ccase_from_diff(
            &diff,
            "CC-DEMO-001",
            "3층 회의실 벽체·방화문·천장 변경",
            "pm-kim",
            "2026-11-29T09:00:00Z",
            None,
            vec![],
            vec![],
        )?;
        let bytes = serde_json::to_vec(&ccase)?;
        let ver = verify_ccase_json(&bytes);
        assert!(ver.valid, "ccase verification errors: {:?}", ver.errors);
        Ok(())
    }

    #[test]
    fn a01_swapped_duplicate_items_never_fabricate_phantom_qty_or_price_effects()
    -> Result<(), Box<dyn std::error::Error>> {
        let before = mock_health(vec![
            mock_item(2, "DUP", "콘크리트", "㎥", "10", "100", "1000"),
            mock_item(3, "DUP", "콘크리트", "㎥", "20", "200", "4000"),
        ]);
        let after = mock_health(vec![
            mock_item(2, "DUP", "콘크리트", "㎥", "20", "200", "4000"),
            mock_item(3, "DUP", "콘크리트", "㎥", "10", "100", "1000"),
        ]);
        let diff = diff_health_reports(before, after, "PRJ-A01")?;
        assert_eq!(diff.summary.quantity_effect_total, "0");
        assert_eq!(diff.summary.price_effect_total, "0");
        assert_eq!(diff.summary.delta_total, "0");
        assert!(diff.summary.needs_human_count >= 4);
        Ok(())
    }

    #[test]
    fn a02_unit_mismatch_isolated_from_qty_and_price_effects()
    -> Result<(), Box<dyn std::error::Error>> {
        let before = mock_health(vec![mock_item(
            2,
            "K1",
            "방수재",
            "㎥",
            "1",
            "100000",
            "100000",
        )]);
        let after = mock_health(vec![mock_item(
            2,
            "K1",
            "방수재",
            "L",
            "1000",
            "100",
            "100000",
        )]);
        let diff = diff_health_reports(before, after, "PRJ-A02")?;
        assert_eq!(diff.summary.quantity_effect_total, "0");
        assert_eq!(diff.summary.price_effect_total, "0");
        assert_eq!(diff.summary.unit_change_unclassified_total, "0");
        assert_eq!(diff.rows[0].delta_qty, None);
        assert_eq!(diff.rows[0].before_unit.as_deref(), Some("㎥"));
        assert_eq!(diff.rows[0].unit, "L");
        assert!(diff.rows[0].needs_human);
        Ok(())
    }

    #[test]
    fn a05_xlsx_hardening_rejects_bad_numbers_and_sheet_names() {
        assert!(!is_plain_number("."));
        assert!(!is_plain_number("-."));
        assert!(is_plain_number("-123.45"));
        // A-05: Excel 15-significant-digit precision preservation guard
        assert!(export_xlsx::excel_preserves_exact_number("123456789012345"));
        assert!(!export_xlsx::excel_preserves_exact_number(
            "12345678901234567"
        ));
        assert!(matches!(
            CellVal::number("12345678901234567"),
            CellVal::Str(_)
        ));

        assert!(write_xlsx_sheets(&[("A/B", vec![vec![CellVal::text("x")]])]).is_err());
        assert!(write_xlsx_sheets(&[("A\tB", vec![vec![CellVal::text("x")]])]).is_err());
        assert!(write_xlsx_sheets(&[("A\nB", vec![vec![CellVal::text("x")]])]).is_err());
        assert!(write_xlsx_sheets(&[(" Sheet", vec![vec![CellVal::text("x")]])]).is_err());
        assert!(
            write_xlsx_sheets(&[(
                "12345678901234567890123456789012",
                vec![vec![CellVal::text("x")]]
            )])
            .is_err()
        );
        assert!(
            write_xlsx_sheets(&[
                ("Sheet", vec![vec![CellVal::text("a")]]),
                ("sheet", vec![vec![CellVal::text("b")]]),
            ])
            .is_err()
        );
    }

    #[test]
    fn a01_and_a02_real_xlsx_duplicate_suffix_and_unit_change()
    -> Result<(), Box<dyn std::error::Error>> {
        // Real XLSX A-01: two identical items whose row order is swapped (estimate_sheet adds `.2`)
        let dup_before = write_xlsx_sheets(&[(
            "공사내역서",
            vec![
                vec![
                    CellVal::text("품명"),
                    CellVal::text("규격"),
                    CellVal::text("단위"),
                    CellVal::text("수량"),
                    CellVal::text("단가"),
                    CellVal::text("금액"),
                ],
                vec![
                    CellVal::text("철근 가공"),
                    CellVal::text("D13"),
                    CellVal::text("TON"),
                    CellVal::number("1"),
                    CellVal::number("100"),
                    CellVal::number("100"),
                ],
                vec![
                    CellVal::text("철근 가공"),
                    CellVal::text("D13"),
                    CellVal::text("TON"),
                    CellVal::number("1"),
                    CellVal::number("300"),
                    CellVal::number("300"),
                ],
            ],
        )])?;
        let dup_after = write_xlsx_sheets(&[(
            "공사내역서",
            vec![
                vec![
                    CellVal::text("품명"),
                    CellVal::text("규격"),
                    CellVal::text("단위"),
                    CellVal::text("수량"),
                    CellVal::text("단가"),
                    CellVal::text("금액"),
                ],
                vec![
                    CellVal::text("철근 가공"),
                    CellVal::text("D13"),
                    CellVal::text("TON"),
                    CellVal::number("1"),
                    CellVal::number("300"),
                    CellVal::number("300"),
                ],
                vec![
                    CellVal::text("철근 가공"),
                    CellVal::text("D13"),
                    CellVal::text("TON"),
                    CellVal::number("1"),
                    CellVal::number("100"),
                    CellVal::number("100"),
                ],
            ],
        )])?;
        let dup_diff = diff_xlsx_revisions(&dup_before, "b.xlsx", &dup_after, "a.xlsx", "PRJ-DUP")?;
        assert_eq!(dup_diff.summary.delta_total, "0");
        assert_eq!(dup_diff.summary.quantity_effect_total, "0");
        assert_eq!(dup_diff.summary.price_effect_total, "0");
        assert_eq!(dup_diff.summary.changed_count, 0);

        // Real XLSX A-02: `1 m @ 100` -> `100 cm @ 1` routed through Tier 4 into unit_change isolation
        let unit_before = write_xlsx_sheets(&[(
            "공사내역서",
            vec![
                vec![
                    CellVal::text("품명"),
                    CellVal::text("규격"),
                    CellVal::text("단위"),
                    CellVal::text("수량"),
                    CellVal::text("단가"),
                    CellVal::text("금액"),
                ],
                vec![
                    CellVal::text("배관 보온"),
                    CellVal::text("25A"),
                    CellVal::text("m"),
                    CellVal::number("1"),
                    CellVal::number("100"),
                    CellVal::number("100"),
                ],
            ],
        )])?;
        let unit_after = write_xlsx_sheets(&[(
            "공사내역서",
            vec![
                vec![
                    CellVal::text("품명"),
                    CellVal::text("규격"),
                    CellVal::text("단위"),
                    CellVal::text("수량"),
                    CellVal::text("단가"),
                    CellVal::text("금액"),
                ],
                vec![
                    CellVal::text("배관 보온"),
                    CellVal::text("25A"),
                    CellVal::text("cm"),
                    CellVal::number("100"),
                    CellVal::number("1"),
                    CellVal::number("100"),
                ],
            ],
        )])?;
        let unit_diff =
            diff_xlsx_revisions(&unit_before, "b.xlsx", &unit_after, "a.xlsx", "PRJ-UNIT")?;
        assert_eq!(unit_diff.rows.len(), 1);
        assert_eq!(unit_diff.rows[0].delta_qty, None);
        assert_eq!(unit_diff.rows[0].before_unit.as_deref(), Some("m"));
        assert_eq!(unit_diff.rows[0].unit, "cm");
        assert_eq!(unit_diff.summary.quantity_effect_total, "0");
        assert_eq!(unit_diff.summary.price_effect_total, "0");
        assert!(unit_diff.rows[0].needs_human);
        Ok(())
    }

    #[test]
    fn quote_leveling_catches_missing_scope_and_spread() -> Result<(), Box<dyn std::error::Error>> {
        let pack = samples::build_demo_pack()?;
        let level = level_quotes(&[
            (
                "A건설".to_owned(),
                pack.vendor_a_name.to_owned(),
                pack.vendor_a_xlsx.as_slice(),
            ),
            (
                "B건설".to_owned(),
                pack.vendor_b_name.to_owned(),
                pack.vendor_b_xlsx.as_slice(),
            ),
            (
                "C건설".to_owned(),
                pack.vendor_c_name.to_owned(),
                pack.vendor_c_xlsx.as_slice(),
            ),
        ])?;
        assert_eq!(level.vendors.len(), 3);
        assert_eq!(level.vendors[2].missing_item_count, 1);
        assert_eq!(level.vendors[1].outlier_count, 1);
        assert!(
            level
                .findings
                .iter()
                .any(|f| f.contains("C건설") && f.contains("누락"))
        );
        Ok(())
    }

    #[test]
    fn wave15_archmap_heals_slash_korean_headers_and_produces_reusable_recipe()
    -> Result<(), Box<dyn std::error::Error>> {
        use crate::export_xlsx::{CellVal, write_xlsx_sheets};
        // Non-standard Korean field headers that legacy estimate_sheet marks NEEDS_MAPPING
        let xlsx = write_xlsx_sheets(&[(
            "건축내역",
            vec![
                vec![
                    CellVal::text("공종/품명"),
                    CellVal::text("규격/사양"),
                    CellVal::text("단위"),
                    CellVal::text("설계량"),
                    CellVal::text("도급단가"),
                    CellVal::text("도급금액"),
                    CellVal::text("비고/적요"),
                ],
                vec![
                    CellVal::text("레미콘 타설"),
                    CellVal::text("25-24-15"),
                    CellVal::text("㎥"),
                    CellVal::number("100"),
                    CellVal::number("95000"),
                    CellVal::number("9500000"),
                    CellVal::text("지하1층"),
                ],
            ],
        )])?;
        let raw = read_xlsx(&xlsx, None)?;
        let (parsed, recipe_opt) = parse_sheet_with_archmap(&raw, "건축내역", None)?;
        let health = inspect_xlsx_health(&xlsx, "slash.xlsx", None)?;
        assert_eq!(health.status, "PARSED");
        assert_eq!(health.summary.recomputed_total, "9500000");
        assert_eq!(parsed.status, "PARSED");
        let recipe = recipe_opt.ok_or("expected inferred archmap recipe")?;
        assert_eq!(recipe.format, ARCHMAP_FORMAT);
        assert_eq!(recipe.header_fingerprint.len(), 64);
        assert_eq!(recipe.column_map.get("NAME").map(String::as_str), Some("A"));
        assert_eq!(
            recipe.column_map.get("QUANTITY").map(String::as_str),
            Some("D")
        );
        // Re-applying explicit validated recipe succeeds deterministically
        let (reparsed, _) = parse_sheet_with_archmap(&raw, "건축내역", Some(&recipe))?;
        assert_eq!(reparsed.status, "PARSED");

        // COS T1-01: applying original recipe to a sheet with swapped columns MUST fail closed!
        let swapped_xlsx = write_xlsx_sheets(&[(
            "건축내역",
            vec![
                vec![
                    CellVal::text("공종/품명"),
                    CellVal::text("규격/사양"),
                    CellVal::text("단위"),
                    CellVal::text("도급단가"),
                    CellVal::text("설계량"),
                    CellVal::text("도급금액"),
                    CellVal::text("비고/적요"),
                ],
                vec![
                    CellVal::text("레미콘 타설"),
                    CellVal::text("25-24-15"),
                    CellVal::text("㎥"),
                    CellVal::number("95000"),
                    CellVal::number("100"),
                    CellVal::number("9500000"),
                    CellVal::text("지하1층"),
                ],
            ],
        )])?;
        let swapped_raw = read_xlsx(&swapped_xlsx, None)?;
        assert!(parse_sheet_with_archmap(&swapped_raw, "건축내역", Some(&recipe)).is_err());

        // COS T1-03: ambiguous synonym columns (`설계수량` + `변경수량`) MUST fail closed!
        let ambig_xlsx = write_xlsx_sheets(&[(
            "변경내역",
            vec![
                vec![
                    CellVal::text("공종/품명"),
                    CellVal::text("규격/사양"),
                    CellVal::text("단위"),
                    CellVal::text("설계수량"),
                    CellVal::text("변경수량"),
                    CellVal::text("도급단가"),
                    CellVal::text("도급금액"),
                ],
                vec![
                    CellVal::text("레미콘"),
                    CellVal::text("25-24-15"),
                    CellVal::text("㎥"),
                    CellVal::number("100"),
                    CellVal::number("120"),
                    CellVal::number("95000"),
                    CellVal::number("11400000"),
                ],
            ],
        )])?;
        let ambig_raw = read_xlsx(&ambig_xlsx, None)?;
        let infer_err = infer_archmap_recipe(&ambig_raw, "변경내역")
            .err()
            .ok_or("expected ambiguous synonym error")?;
        assert!(infer_err.to_string().contains("AMBIGUOUS_SYNONYM_ROLE"));
        let (ambig_parsed, ambig_recipe) = parse_sheet_with_archmap(&ambig_raw, "변경내역", None)?;
        assert_ne!(ambig_parsed.status, "PARSED");
        assert!(ambig_recipe.is_none());
        Ok(())
    }

    #[test]
    fn wave15_seumter_area_parity_pinpoints_0_01_m2_drift_and_adjustments()
    -> Result<(), Box<dyn std::error::Error>> {
        // 3 rooms each 10.004 -> exact sum = 30.012 -> rounded total = 30.01
        // Individual rounded rooms = 10.00 + 10.00 + 10.00 = 30.00 -> gap = -0.01㎡!
        let rooms = vec![
            AreaRoomInput {
                floor: "3F".to_owned(),
                room_name: "사무실A".to_owned(),
                exact_area_m2: "10.0044".to_owned(),
            },
            AreaRoomInput {
                floor: "3F".to_owned(),
                room_name: "사무실B".to_owned(),
                exact_area_m2: "10.0041".to_owned(),
            },
            AreaRoomInput {
                floor: "3F".to_owned(),
                room_name: "회의실".to_owned(),
                exact_area_m2: "10.0035".to_owned(),
            },
        ];
        let rep = check_area_rounding_parity(&rooms, 2, AreaRoundingMode::HalfUp)?;
        assert!(!rep.is_exact_parity);
        assert_eq!(rep.exact_sum_m2, "30.012");
        assert_eq!(rep.target_rounded_total_m2, "30.01");
        assert_eq!(rep.sum_of_rounded_rooms_m2, "30");
        assert_eq!(rep.parity_gap_m2, "-0.01");
        // Largest downward residue is 사무실A (-0.0044) -> suggested +0.01
        assert_eq!(
            rep.rows[0].suggested_adjustment_m2.as_deref(),
            Some("+0.01")
        );
        assert_eq!(rep.rows[1].suggested_adjustment_m2, None);

        // COS T1-11: opposite-sign per-floor drifts (+0.01 on 1F, -0.01 on 2F) MUST NOT cancel out!
        let cross_floor = vec![
            AreaRoomInput {
                floor: "1F".to_owned(),
                room_name: "1A".to_owned(),
                exact_area_m2: "0.006".to_owned(),
            },
            AreaRoomInput {
                floor: "1F".to_owned(),
                room_name: "1B".to_owned(),
                exact_area_m2: "0.006".to_owned(),
            },
            AreaRoomInput {
                floor: "2F".to_owned(),
                room_name: "2A".to_owned(),
                exact_area_m2: "0.004".to_owned(),
            },
            AreaRoomInput {
                floor: "2F".to_owned(),
                room_name: "2B".to_owned(),
                exact_area_m2: "0.004".to_owned(),
            },
        ];
        let cf_rep = check_area_rounding_parity(&cross_floor, 2, AreaRoundingMode::HalfUp)?;
        assert_eq!(cf_rep.parity_gap_m2, "0");
        assert!(!cf_rep.is_exact_parity);
        assert_eq!(cf_rep.floor_mismatch_count, 2);
        Ok(())
    }

    #[test]
    fn wave15_xray_catches_hidden_sheet_hidden_row_external_link_and_docx_tables()
    -> Result<(), Box<dyn std::error::Error>> {
        use std::io::Write as _;
        use zip::write::SimpleFileOptions;
        // Build synthetic hostile XLSX with hidden sheet, hidden row, external formula, #REF!, text-number
        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut cursor);
            let opts = SimpleFileOptions::default();
            z.start_file("xl/workbook.xml", opts)?;
            z.write_all(
                r#"<workbook><sheets><sheet name="내역서" sheetId="1"/><sheet name="비밀원가" sheetId="2" state="veryHidden"/></sheets></workbook>"#
                    .as_bytes(),
            )?;
            z.start_file("xl/externalLinks/externalLink1.xml", opts)?;
            z.write_all(br#"<externalLink/>"#)?;
            z.start_file("xl/worksheets/sheet1.xml", opts)?;
            z.write_all(br#"<worksheet><sheetData><row r="1" hidden="1"><c r="A1" t="inlineStr"><is><t>55,000</t></is></c><c r="B1"><f>[C:\secret.xlsx]Sheet1!A1</f></c><c r="C1" t="e"><v>#REF!</v></c></row></sheetData></worksheet>"#)?;
            z.finish()?;
        }
        let xray = xray_workbook(cursor.get_ref(), "hostile_boq.xlsx")?;
        assert_eq!(xray.hidden_sheet_count, 1);
        assert_eq!(xray.hidden_row_count, 1);
        assert!(xray.external_link_count >= 2);
        assert_eq!(xray.formula_error_count, 1);
        assert_eq!(xray.formula_no_cache_count, 1);
        assert_eq!(xray.text_number_cell_count, 1);
        assert_eq!(xray.risk_level, "HIGH_RISK_AUDIT_ALERT");

        // Build minimal synthetic .docx with a Korean BOQ table
        let mut docx_cur = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut docx_cur);
            let opts = SimpleFileOptions::default();
            z.start_file("word/document.xml", opts)?;
            z.write_all(
                r#"<w:document><w:body><w:tbl><w:tr><w:tc><w:p><w:r><w:t>품명</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>금액</w:t></w:r></w:p></w:tc></w:tr><w:tr><w:tc><w:p><w:r><w:t>방화문 &amp; 부속</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>1,200,000</w:t></w:r></w:p></w:tc></w:tr></w:tbl></w:body></w:document>"#
                    .as_bytes(),
            )?;
            z.finish()?;
        }
        let docx = extract_docx_tables(docx_cur.get_ref(), "공내역.docx")?;
        assert_eq!(docx.table_count, 1);
        assert_eq!(docx.total_rows, 2);
        assert_eq!(docx.tables[0].rows[1][0], "방화문 & 부속");
        assert_eq!(docx.tables[0].rows[1][1], "1,200,000");
        Ok(())
    }

    #[test]
    fn wave15_phased_boq_conservation_catches_over_allocation_and_orphan_items()
    -> Result<(), Box<dyn std::error::Error>> {
        use crate::export_xlsx::{CellVal, write_xlsx_sheets};
        let hdr = vec![
            CellVal::text("품명"),
            CellVal::text("규격"),
            CellVal::text("단위"),
            CellVal::text("수량"),
            CellVal::text("단가"),
            CellVal::text("금액"),
        ];
        let total = write_xlsx_sheets(&[(
            "총차",
            vec![
                hdr.clone(),
                vec![
                    CellVal::text("레미콘"),
                    CellVal::text("25-24-15"),
                    CellVal::text("㎥"),
                    CellVal::number("100"),
                    CellVal::number("100000"),
                    CellVal::number("10000000"),
                ],
                vec![
                    CellVal::text("철근"),
                    CellVal::text("SD400"),
                    CellVal::text("ton"),
                    CellVal::number("50"),
                    CellVal::number("1000000"),
                    CellVal::number("50000000"),
                ],
            ],
        )])?;
        let p1 = write_xlsx_sheets(&[(
            "1차",
            vec![
                hdr.clone(),
                vec![
                    CellVal::text("레미콘"),
                    CellVal::text("25-24-15"),
                    CellVal::text("㎥"),
                    CellVal::number("60"),
                    CellVal::number("100000"),
                    CellVal::number("6000000"),
                ],
                vec![
                    CellVal::text("철근"),
                    CellVal::text("SD400"),
                    CellVal::text("ton"),
                    CellVal::number("30"),
                    CellVal::number("1000000"),
                    CellVal::number("30000000"),
                ],
            ],
        )])?;
        let p2 = write_xlsx_sheets(&[(
            "2차",
            vec![
                hdr,
                // 60 + 50 = 110 > 100 -> OVER_ALLOCATED!
                vec![
                    CellVal::text("레미콘"),
                    CellVal::text("25-24-15"),
                    CellVal::text("㎥"),
                    CellVal::number("50"),
                    CellVal::number("100000"),
                    CellVal::number("5000000"),
                ],
                // 30 + 20 = 50 == 50 -> EXACT_CONSERVED!
                vec![
                    CellVal::text("철근"),
                    CellVal::text("SD400"),
                    CellVal::text("ton"),
                    CellVal::number("20"),
                    CellVal::number("1000000"),
                    CellVal::number("20000000"),
                ],
                // Item not in total contract -> ORPHAN_PHASE_ITEM!
                vec![
                    CellVal::text("미등재 가설재"),
                    CellVal::text("임시"),
                    CellVal::text("식"),
                    CellVal::number("1"),
                    CellVal::number("500000"),
                    CellVal::number("500000"),
                ],
            ],
        )])?;
        let rep = verify_phased_xlsx_conservation(
            (&total, "총차.xlsx"),
            &[("1차", &p1, "1차.xlsx"), ("2차", &p2, "2차.xlsx")],
        )?;
        assert!(!rep.conserved_ok);
        assert_eq!(rep.over_allocated_count, 1);
        assert_eq!(rep.orphan_item_count, 1);
        assert_eq!(rep.total_contract_amount, "60000000");
        assert_eq!(rep.sum_phases_amount, "61500000");
        assert_eq!(rep.remaining_amount, "-1500000");

        // COS T1-15: negative phase quantity attempting to hide over-allocation MUST fail closed!
        let neg_p2 = write_xlsx_sheets(&[(
            "2차",
            vec![
                vec![
                    CellVal::text("품명"),
                    CellVal::text("규격"),
                    CellVal::text("단위"),
                    CellVal::text("수량"),
                    CellVal::text("단가"),
                    CellVal::text("금액"),
                ],
                vec![
                    CellVal::text("레미콘"),
                    CellVal::text("25-24-15"),
                    CellVal::text("㎥"),
                    CellVal::number("-10"),
                    CellVal::number("100000"),
                    CellVal::number("-1000000"),
                ],
            ],
        )])?;
        assert!(
            verify_phased_xlsx_conservation(
                (&total, "총차.xlsx"),
                &[("1차", &p1, "1차.xlsx"), ("2차", &neg_p2, "2차_neg.xlsx")],
            )
            .is_err()
        );
        Ok(())
    }
}
