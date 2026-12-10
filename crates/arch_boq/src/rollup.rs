//! 공개 갑지와 을지를 같은 판독 결과에서 대조한다. 금액 차이의 부호는 기재액 − 재계산액이다.
use crate::{
    BoqError, SheetRole, archmap, component_product,
    exact_numbers::{column_number, exact_number, quantity_factor},
    health_for_sheet, parse_health_sheet, sum_optional_decimals,
};
use arch_schema::{
    OFFICIAL_NOTICE, Severity, dec_add, dec_mul, dec_sub, decimal_to_canonical, parse_decimal,
};
use estimate_sheet::{Component, ParsedSheet, Role, RowKind};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub const WORKBOOK_ROLLUP_FORMAT: &str = "archos-workbook-rollup-1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkbookRollupReport {
    pub format: String,
    pub official_notice: String,
    pub file_name: String,
    pub file_sha256: String,
    pub status: String,
    pub summary_sheet: Option<String>,
    pub detail_sheets: Vec<DetailSheetRollup>,
    pub ignored_sheets: Vec<IgnoredSheetInfo>,
    pub trade_reconciliations: Vec<TradeRollupRow>,
    pub waterfall: Option<CostWaterfallReport>,
    pub summary: RollupSummary,
    pub findings: Vec<RollupFinding>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IgnoredSheetInfo {
    pub sheet_name: String,
    pub state: String,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetailSheetRollup {
    pub sheet_name: String,
    pub normalized_trade_key: String,
    pub parse_status: String,
    pub item_count: usize,
    pub health_error_count: usize,
    /// 합계 단가만 있어 비목별 배분을 알 수 없으면 각 성분은 None이다.
    pub recomputed_material: Option<String>,
    pub recomputed_labor: Option<String>,
    pub recomputed_expense: Option<String>,
    pub recomputed_total: String,
    pub declared_total: Option<String>,
    pub internal_mismatch_delta: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TradeRollupRow {
    pub summary_row: Option<u32>,
    pub summary_label: String,
    pub matched_detail_sheet: Option<String>,
    pub match_status: String,
    pub summary_declared_amount: Option<String>,
    pub detail_recomputed_amount: Option<String>,
    pub delta_krw: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaterfallLine {
    pub row: u32,
    pub label: String,
    pub amount: Option<String>,
    pub is_subtotal: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CostWaterfallReport {
    pub direct_material: Option<String>,
    pub direct_labor: Option<String>,
    pub direct_expense: Option<String>,
    pub direct_cost_declared: Option<String>,
    pub direct_cost_recomputed_from_details: String,
    pub direct_cost_delta: Option<String>,
    pub indirect_lines: Vec<WaterfallLine>,
    pub general_admin_fee: Option<String>,
    pub profit: Option<String>,
    pub supply_total_declared: Option<String>,
    pub supply_total_recomputed: String,
    pub supply_total_delta: Option<String>,
    pub vat_declared: Option<String>,
    /// 원 단위 처리 전의 정확한 10%. vat_delta는 절사 허용 범위 안에서도 보존한다.
    pub vat_expected_10pct: String,
    pub vat_delta: Option<String>,
    pub grand_total_declared: Option<String>,
    pub grand_total_recomputed: Option<String>,
    pub grand_total_delta: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RollupSummary {
    pub visible_detail_sheet_count: usize,
    pub matched_trade_count: usize,
    pub mismatch_trade_count: usize,
    pub orphan_detail_sheet_count: usize,
    pub missing_detail_sheet_count: usize,
    pub needs_mapping_detail_count: usize,
    pub hidden_sheet_count: usize,
    pub sum_of_detail_recomputed_total: String,
    pub summary_declared_direct_total: Option<String>,
    pub direct_rollup_delta: Option<String>,
    pub error_count: usize,
    pub warning_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RollupFinding {
    pub severity: Severity,
    pub code: String,
    pub sheet_name: Option<String>,
    pub row: Option<u32>,
    pub declared: Option<String>,
    pub expected: Option<String>,
    pub delta: Option<String>,
    pub message: String,
}

#[derive(Default)]
struct Findings(Vec<RollupFinding>);

impl Findings {
    fn note(
        &mut self,
        severity: Severity,
        code: &str,
        sheet: Option<&str>,
        row: Option<u32>,
        message: &str,
    ) {
        self.0.push(RollupFinding {
            severity,
            code: code.into(),
            sheet_name: sheet.map(str::to_owned),
            row,
            declared: None,
            expected: None,
            delta: None,
            message: message.into(),
        });
    }

    fn compare(
        &mut self,
        code: &str,
        sheet: &str,
        row: Option<u32>,
        declared: Option<&str>,
        expected: Option<&str>,
    ) -> Result<Option<String>, BoqError> {
        let (Some(declared), Some(expected)) = (declared, expected) else {
            return Ok(None);
        };
        let delta = dec_sub(declared, expected)?;
        let exceeds = if code == "VAT_MISMATCH" {
            declared.contains('.') || parse_decimal(&delta)?.abs() >= parse_decimal("1")?
        } else {
            delta != "0"
        };
        if exceeds {
            self.0.push(RollupFinding {
                severity: Severity::Error,
                code: code.into(),
                sheet_name: Some(sheet.into()),
                row,
                declared: Some(declared.into()),
                expected: Some(expected.into()),
                delta: Some(delta.clone()),
                message: format!(
                    "기재액 {declared}원과 재계산액 {expected}원의 차이는 {delta}원입니다."
                ),
            });
        }
        Ok(Some(delta))
    }
}

fn compact(text: &str) -> String {
    pytext::nfkc(text)
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_lowercase()
}

fn trade_name(label: &str) -> String {
    let text = compact(label)
        .replace(['[', '【', '〔', '「'], "(")
        .replace([']', '】', '〕', '」'], ")");
    let mut s = text.as_str();
    loop {
        if let Some(inner) = s.strip_prefix('(').and_then(|t| t.strip_suffix(')')) {
            s = inner;
            continue;
        }
        if let Some(rest) = s.strip_prefix('제') {
            let digits = rest.trim_start_matches(|c: char| c.is_ascii_digit());
            if digits.len() != rest.len()
                && let Some(after) = digits.strip_prefix('장')
            {
                s = after.trim_start_matches(['.', ')', ':']);
                continue;
            }
        }
        let number = s.trim_start_matches('(');
        let rest = number.trim_start_matches(|c: char| c.is_ascii_digit());
        let rest = if number.len() == rest.len() {
            number.trim_start_matches(['i', 'v', 'x', 'l', 'c', 'd', 'm'])
        } else {
            rest
        };
        if rest.len() < number.len() && rest.starts_with(['.', ')']) {
            s = rest.trim_start_matches(['.', ')']);
            continue;
        }
        break;
    }
    s.chars()
        .filter(|c| !"[]()【】〔〕「」".contains(*c))
        .collect()
}

fn trade_key(name: &str) -> String {
    let mut key = name;
    while let Some(short) = [
        "세부내역서",
        "세부내역",
        "내역서",
        "내역",
        "공사",
        "공종",
        "집계",
    ]
    .iter()
    .find_map(|suffix| key.strip_suffix(suffix).filter(|s| !s.is_empty()))
    {
        key = short;
    }
    key.to_owned()
}

impl DetailSheetRollup {
    fn new(name: &str) -> Self {
        Self {
            sheet_name: name.into(),
            normalized_trade_key: trade_key(&trade_name(name)),
            parse_status: "NEEDS_MAPPING".into(),
            item_count: 0,
            health_error_count: 0,
            recomputed_material: None,
            recomputed_labor: None,
            recomputed_expense: None,
            recomputed_total: "0".into(),
            declared_total: None,
            internal_mismatch_delta: None,
        }
    }

    fn components(&self) -> [Option<&str>; 3] {
        [
            self.recomputed_material.as_deref(),
            self.recomputed_labor.as_deref(),
            self.recomputed_expense.as_deref(),
        ]
    }
}

const COMPONENT_ERRORS: [&str; 3] = ["MATERIAL_MISMATCH", "LABOR_MISMATCH", "EXPENSE_MISMATCH"];

fn detail_components(
    parsed: &ParsedSheet,
    findings: &mut Findings,
) -> Result<[Option<String>; 3], BoqError> {
    let mut sums = ["0".to_owned(), "0".to_owned(), "0".to_owned()];
    let mut complete = true;
    for row in parsed.rows.iter().filter(|r| r.kind == RowKind::Item) {
        if Component::PARTS
            .iter()
            .all(|c| row.values[c.price_role()].is_none() && row.values[c.amount_role()].is_none())
        {
            complete = false;
            continue;
        }
        let factor = parse_decimal(&quantity_factor(row)?)?;
        let mut row_sum = "0".to_owned();
        for (i, component) in Component::PARTS.into_iter().enumerate() {
            let declared = row.values[component.amount_role()].as_deref();
            let contribution =
                if let Some(amount) = component_product(parsed, row, component, &factor)? {
                    let value = decimal_to_canonical(&amount);
                    findings.compare(
                        COMPONENT_ERRORS[i],
                        &parsed.sheet,
                        Some(row.row),
                        declared,
                        Some(&value),
                    )?;
                    value
                } else {
                    declared.unwrap_or("0").into()
                };
            row_sum = dec_add(&row_sum, &contribution)?;
            sums[i] = dec_add(&sums[i], &contribution)?;
        }
        findings.compare(
            "DETAIL_COMPONENT_SUM_MISMATCH",
            &parsed.sheet,
            Some(row.row),
            row.values[Role::TotalAmount].as_deref(),
            Some(&row_sum),
        )?;
    }
    Ok(sums.map(|s| complete.then_some(s)))
}

fn read_detail(
    book: &Value,
    bytes: &[u8],
    file: &str,
    sheet: &Value,
    findings: &mut Findings,
) -> Result<DetailSheetRollup, BoqError> {
    let name = sheet["name"].as_str().unwrap_or_default();
    let mut detail = DetailSheetRollup::new(name);
    let parsed = if sheet["cells"].as_array().is_some_and(Vec::is_empty) {
        None
    } else {
        match parse_health_sheet(book, name) {
            Ok(p) => Some(p),
            Err(BoqError::Invalid(m)) if m.starts_with("FORMULA_NO_CACHE") => {
                findings.note(Severity::Error, "FORMULA_NO_CACHE", Some(name), None, &m);
                None
            }
            Err(e) => return Err(e),
        }
    };
    let Some(parsed) = parsed.filter(|p| p.status == "PARSED") else {
        findings.note(
            Severity::Error,
            "DETAIL_NEEDS_MAPPING",
            Some(name),
            None,
            "공개 을지에서 계산 가능한 품목과 열을 확인할 수 없습니다.",
        );
        return Ok(detail);
    };
    let start = findings.0.len();
    for row in parsed.rows.iter().filter(|r| r.kind == RowKind::Unclear) {
        let already_missing_qty = row.values[Role::Name].is_some()
            && row.values[Role::Unit].is_some()
            && row.values[Role::Quantity].is_none();
        if already_missing_qty {
            continue;
        }
        let monetary_value = [
            Role::TotalAmount,
            Role::MaterialAmount,
            Role::LaborAmount,
            Role::ExpenseAmount,
            Role::TotalPrice,
            Role::MaterialPrice,
            Role::LaborPrice,
            Role::ExpensePrice,
        ]
        .into_iter()
        .find_map(|role| {
            row.values[role]
                .as_deref()
                .filter(|v| !v.is_empty() && *v != "0")
        });
        if let Some(val) = monetary_value {
            findings.0.push(RollupFinding {
                severity: Severity::Error,
                code: "DETAIL_UNCLEAR_MONETARY_ROW".into(),
                sheet_name: Some(name.into()),
                row: Some(row.row),
                declared: Some(val.into()),
                expected: None,
                delta: None,
                message:
                    "을지의 미분류 행에 금액 또는 단가가 기재되어 있어 누락 여부를 검토해야 합니다."
                        .into(),
            });
        }
    }
    if parsed.rows.iter().any(|r| r.kind == RowKind::Item) {
        [
            detail.recomputed_material,
            detail.recomputed_labor,
            detail.recomputed_expense,
        ] = detail_components(&parsed, findings)?;
    }
    let health = health_for_sheet(book, bytes, file, name.into(), parsed)?;
    if let [Some(m), Some(l), Some(e)] = detail.components() {
        let comp_total = dec_add(&dec_add(m, l)?, e)?;
        findings.compare(
            "DETAIL_COMPONENT_SUM_MISMATCH",
            name,
            None,
            Some(&comp_total),
            Some(&health.summary.recomputed_total),
        )?;
    }
    for f in health
        .findings
        .iter()
        .filter(|f| f.severity == Severity::Error)
    {
        let delta = f
            .declared
            .as_deref()
            .zip(f.expected.as_deref())
            .map(|(a, b)| dec_sub(a, b))
            .transpose()?;
        let message = match (&f.declared, &f.expected, &delta) {
            (Some(d), Some(e), Some(diff)) => {
                let item = f
                    .item_name
                    .as_deref()
                    .map(|n| format!("'{n}' "))
                    .unwrap_or_default();
                format!("{item}기재액 {d}원과 재계산액 {e}원의 차이는 {diff}원입니다.")
            }
            _ => f.message.clone(),
        };
        findings.0.push(RollupFinding {
            severity: f.severity,
            code: f.code.clone(),
            sheet_name: Some(name.into()),
            row: f.row,
            declared: f.declared.clone(),
            expected: f.expected.clone(),
            delta,
            message,
        });
    }
    detail.health_error_count = findings.0.len() - start;
    if detail.health_error_count > 0 {
        findings.note(
            Severity::Error,
            "DETAIL_INTERNAL_HEALTH_ERROR",
            Some(name),
            None,
            "을지의 품목 산식 또는 합계 검사를 통과하지 못했습니다.",
        );
    }
    detail.item_count = health.summary.item_count;
    if detail.item_count == 0 {
        findings.note(
            Severity::Error,
            "DETAIL_NEEDS_MAPPING",
            Some(name),
            None,
            "을지의 품목을 계산할 수 없습니다.",
        );
    } else {
        detail.parse_status = health.status;
    }
    detail.declared_total = health.summary.declared_total;
    detail.recomputed_total = health.summary.recomputed_total;
    detail.internal_mismatch_delta = detail
        .declared_total
        .as_ref()
        .map(|d| dec_sub(d, &detail.recomputed_total))
        .transpose()?;
    Ok(detail)
}

// 이름·재료비·노무비·경비·기재합계 순서. 수량과 단위는 갑지의 필수 열이 아니다.
type SummaryColumns = [Option<u64>; 5];

fn header_role(text: &str) -> Option<usize> {
    let key = compact(text);
    let key = key.trim_end_matches("(원)");
    match key {
        "공종명" | "공종" | "품명" | "비목" | "비목명" | "항목" | "항목명" | "명칭" | "공사명"
        | "구분" | "공종및품명" => Some(0),
        "재료비" | "재료금액" | "재료비금액" | "직접재료비" => Some(1),
        "노무비" | "노무금액" | "노무비금액" | "직접노무비" => Some(2),
        "경비" | "경비금액" | "직접경비" => Some(3),
        "합계" | "합계금액" | "계" | "금액" | "총액" | "공사금액" => Some(4),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
enum Kind {
    Trade,
    Material,
    Labor,
    Expense,
    Direct,
    Indirect,
    NetSubtotal,
    Admin,
    Profit,
    Supply,
    Vat,
    Grand,
    Total,
    Subtotal,
}

fn line_kind(label: &str) -> Kind {
    let s = trade_name(label);
    match s.as_str() {
        "직접재료비" | "재료비" => Kind::Material,
        "직접노무비" | "노무비" => Kind::Labor,
        "직접경비" | "경비" => Kind::Expense,
        "직접공사비" | "직접비" | "직접공사비합계" | "직접공사비계" => {
            Kind::Direct
        }
        "순공사원가" | "순공사비" | "소계순공사원가" | "순공사원가소계" => {
            Kind::NetSubtotal
        }
        "간접노무비"
        | "산재보험료"
        | "고용보험료"
        | "국민건강보험료"
        | "건강보험료"
        | "국민연금보험료"
        | "노인장기요양보험료"
        | "퇴직공제부금"
        | "퇴직공제부금비"
        | "산업안전보건관리비"
        | "산안비"
        | "환경보전비"
        | "공사이행보증서발급수수료"
        | "건설하도급대금지급보증서발급수수료"
        | "기타경비" => Kind::Indirect,
        "일반관리비" => Kind::Admin,
        "이윤" => Kind::Profit,
        "공급가액" | "총원가" => Kind::Supply,
        "부가가치세" | "부가세" | "vat" | "vat10%" | "부가가치세10%" => Kind::Vat,
        "총공사비" | "도급공사비" | "도급금액" => Kind::Grand,
        "총계" | "총합계" | "합계" | "계" => Kind::Total,
        "소계" => Kind::Subtotal,
        _ => Kind::Trade,
    }
}

fn canonical_indirect_key(label: &str) -> String {
    let key = trade_name(label);
    match key.as_str() {
        "국민건강보험료" | "건강보험료" => "국민건강보험료".into(),
        "퇴직공제부금" | "퇴직공제부금비" => "퇴직공제부금".into(),
        "산업안전보건관리비" | "산안비" => "산업안전보건관리비".into(),
        _ => key,
    }
}

struct SummaryLine {
    row: u32,
    label: String,
    kind: Kind,
    amount: Option<String>,
    components: [Option<String>; 3],
    mapped_components: [bool; 3],
}

fn read_money(
    cell: &Value,
    sheet: &str,
    row: u32,
    findings: &mut Findings,
) -> Result<Option<String>, BoqError> {
    let raw = cell["value"].as_str().unwrap_or_default().trim();
    if !cell["formula"].is_null() && raw.is_empty() {
        if cell["type"] != "NUMBER" {
            findings.note(
                Severity::Error,
                "FORMULA_NO_CACHE",
                Some(sheet),
                Some(row),
                "금액 수식의 계산 결과가 저장되어 있지 않습니다.",
            );
        }
        return Ok(None);
    }
    if raw.is_empty() && matches!(cell["type"].as_str(), Some("NUMBER" | "STRING")) {
        return Ok(None);
    }
    if matches!(cell["type"].as_str(), Some("NUMBER" | "STRING")) {
        if let Some(n) = exact_number(raw)? {
            return Ok(Some(n));
        }
        if matches!(raw, "-" | "−" | "–" | "—" | "―") {
            return Ok(Some("0".into()));
        }
    }
    findings.note(
        Severity::Error,
        "INVALID_SUMMARY_AMOUNT",
        Some(sheet),
        Some(row),
        "금액 셀을 정확한 십진수로 해석할 수 없습니다.",
    );
    Ok(None)
}

fn summary_lines(
    sheet: &Value,
    name: &str,
    findings: &mut Findings,
) -> Result<Vec<SummaryLine>, BoqError> {
    // xlsx_read validates every A1 range. A merged 비목 header spans the hierarchy
    // below it (e.g. 경비 | 산재보험료); the most specific nonempty label is on the right.
    let label_spans: BTreeMap<_, _> = sheet["merged"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str()?.split_once(':'))
        .map(|(start, end)| {
            (
                start,
                column_number(end.trim_end_matches(|c: char| c.is_ascii_digit())),
            )
        })
        .collect();
    let mut rows = BTreeMap::<u32, Vec<&Value>>::new();
    for cell in sheet["cells"].as_array().into_iter().flatten() {
        if let Some(row) = cell["row"].as_u64().and_then(|r| u32::try_from(r).ok()) {
            if cell["type"] == "NUMBER"
                && !cell["formula"].is_null()
                && cell["value"].as_str().is_none_or(|v| v.trim().is_empty())
            {
                findings.note(
                    Severity::Error,
                    "FORMULA_NO_CACHE",
                    Some(name),
                    Some(row),
                    "숫자 수식의 계산 결과가 저장되어 있지 않습니다.",
                );
            }
            rows.entry(row).or_default().push(cell);
        }
    }
    let mut header: Option<SummaryColumns> = None;
    let mut label_end = 0;
    let mut result = Vec::new();
    for (row, cells) in rows {
        let mut candidate = [None; 5];
        let mut duplicate = false;
        for c in &cells {
            if let Some(role) = c["value"].as_str().and_then(header_role) {
                duplicate |= candidate[role].is_some();
                candidate[role] = c["column"].as_u64();
            }
        }
        if candidate[0].is_some() && candidate[1..].iter().any(Option::is_some) {
            if duplicate || header.is_some_and(|old| old != candidate) {
                findings.note(
                    Severity::Error,
                    "AMBIGUOUS_SUMMARY_HEADER",
                    Some(name),
                    Some(row),
                    "갑지의 금액 열이 중복되거나 반복 머리글과 다릅니다.",
                );
            }
            header = Some(candidate);
            let label_header = cells.iter().find(|c| c["column"].as_u64() == candidate[0]);
            label_end = label_header
                .and_then(|c| c["ref"].as_str())
                .and_then(|address| label_spans.get(address))
                .copied()
                .or(candidate[0])
                .unwrap_or(0);
            continue;
        }
        let Some(cols) = header else { continue };
        let cell_at =
            |col: Option<u64>| cells.iter().copied().find(|c| c["column"].as_u64() == col);
        let label = cells
            .iter()
            .filter_map(|c| Some((c["column"].as_u64()?, c["value"].as_str()?.trim())))
            .filter(|(col, label)| {
                (cols[0].unwrap_or(0)..=label_end).contains(col) && !label.is_empty()
            })
            .max_by_key(|(col, _)| *col)
            .map_or("", |(_, label)| label);
        let has_money = cols[1..].iter().any(|col| cell_at(*col).is_some());
        if label.is_empty() {
            if has_money {
                findings.note(
                    Severity::Error,
                    "UNLABELED_SUMMARY_AMOUNT",
                    Some(name),
                    Some(row),
                    "금액에 대응하는 공종명 또는 비목이 없습니다.",
                );
            }
            continue;
        }
        if label.starts_with(['※', '*', '＊']) {
            if has_money {
                let mut note_findings = Findings::default();
                let mut found_amount = false;
                for col in &cols[1..] {
                    if let Some(cell) = cell_at(*col) {
                        let raw = cell["value"].as_str().unwrap_or_default().trim();
                        let has_formula = !cell["formula"].is_null();
                        if !raw.is_empty() || has_formula {
                            let parsed = read_money(cell, name, row, &mut note_findings)?;
                            if parsed.is_some() || !note_findings.0.is_empty() {
                                found_amount = true;
                            }
                        }
                    }
                }
                if found_amount {
                    findings.0.extend(note_findings.0);
                    findings.note(
                        Severity::Error,
                        "NOTE_ROW_WITH_AMOUNT",
                        Some(name),
                        Some(row),
                        "주석 접두사(※·*)가 붙은 행에 금액이 기재되어 있어 검토가 필요합니다.",
                    );
                }
            }
            continue;
        }
        let kind = line_kind(label);
        let mut values: [Option<String>; 4] = Default::default();
        for (v, col) in values.iter_mut().zip(&cols[1..]) {
            if let Some(cell) = cell_at(*col) {
                *v = read_money(cell, name, row, findings)?;
            }
        }
        let [material, labor, expense, total] = values;
        let components = [material, labor, expense];
        let mapped_components = [cols[1].is_some(), cols[2].is_some(), cols[3].is_some()];
        let amount = if cols[4].is_some() {
            total.or_else(|| match kind {
                Kind::Material => components[0].clone(),
                Kind::Labor => components[1].clone(),
                Kind::Expense => components[2].clone(),
                _ => None,
            })
        } else {
            sum_optional_decimals(&components.each_ref().map(|v| v.as_deref()))?
        };
        if amount.is_none() {
            findings.note(
                Severity::Error,
                "SUMMARY_AMOUNT_MISSING",
                Some(name),
                Some(row),
                "갑지의 해당 행에 대조할 기재 금액이 없습니다.",
            );
        }
        result.push(SummaryLine {
            row,
            label: label.into(),
            kind,
            amount,
            components,
            mapped_components,
        });
    }
    if result.is_empty() {
        findings.note(
            Severity::Error,
            "SUMMARY_NEEDS_MAPPING",
            Some(name),
            None,
            "갑지에서 금액을 대조할 머리글과 행을 찾지 못했습니다.",
        );
    }
    Ok(result)
}

fn check_components(
    name: &str,
    line: &SummaryLine,
    basis: [Option<&str>; 3],
    findings: &mut Findings,
) -> Result<bool, BoqError> {
    let start = findings.0.len();
    for (i, (declared, expected)) in line.components.iter().zip(basis).enumerate() {
        if declared.is_some() && expected.is_none() {
            findings.note(
                Severity::Error,
                "COMPONENT_NEEDS_MAPPING",
                Some(name),
                Some(line.row),
                "을지의 품목 금액을 갑지의 재료비·노무비·경비로 나눌 근거가 없습니다.",
            );
        } else if line.mapped_components[i] && declared.is_none() {
            if let Some(expected_val) = expected.filter(|e| *e != "0") {
                let delta = dec_sub("0", expected_val)?;
                findings.0.push(RollupFinding {
                    severity: Severity::Error,
                    code: COMPONENT_ERRORS[i].into(),
                    sheet_name: Some(name.into()),
                    row: Some(line.row),
                    declared: None,
                    expected: Some(expected_val.into()),
                    delta: Some(delta.clone()),
                    message: format!(
                        "갑지 비목 금액이 비어 있으나 을지 재계산액은 {expected_val}원입니다(차이 {delta}원)."
                    ),
                });
            }
        } else {
            findings.compare(
                COMPONENT_ERRORS[i],
                name,
                Some(line.row),
                declared.as_deref(),
                expected,
            )?;
        }
    }
    Ok(start == findings.0.len())
}

fn detail_groups(
    details: &[DetailSheetRollup],
    findings: &mut Findings,
) -> BTreeMap<String, Vec<usize>> {
    let mut by_key = BTreeMap::<String, Vec<usize>>::new();
    for (i, d) in details.iter().enumerate() {
        by_key
            .entry(d.normalized_trade_key.clone())
            .or_default()
            .push(i);
    }
    for group in by_key.values().filter(|s| s.len() > 1) {
        for &i in group {
            findings.note(
                Severity::Error,
                "AMBIGUOUS_TRADE_MATCH",
                Some(&details[i].sheet_name),
                None,
                "여러 공개 을지가 같은 공종명으로 정규화됩니다.",
            );
        }
    }
    by_key
}

fn reconcile(
    name: &str,
    lines: &[SummaryLine],
    details: &[DetailSheetRollup],
    by_key: &BTreeMap<String, Vec<usize>>,
    aggregate_only: bool,
    findings: &mut Findings,
) -> Result<Vec<TradeRollupRow>, BoqError> {
    let exact: BTreeMap<_, _> = details
        .iter()
        .enumerate()
        .map(|(i, d)| (trade_name(&d.sheet_name), i))
        .collect();
    let mut used: BTreeSet<usize> = by_key
        .values()
        .filter(|v| v.len() > 1)
        .flatten()
        .copied()
        .collect();
    let trades: Vec<_> = lines
        .iter()
        .filter(|l| l.kind == Kind::Trade)
        .map(|l| {
            let full = trade_name(&l.label);
            let key = trade_key(&full);
            (l, full, key)
        })
        .collect();
    let mut uses = BTreeMap::new();
    for (_, _, key) in &trades {
        *uses.entry(key).or_insert(0usize) += 1;
    }
    let mut rows = Vec::new();
    for (line, full, key) in &trades {
        let mut row = TradeRollupRow {
            summary_row: Some(line.row),
            summary_label: line.label.clone(),
            summary_declared_amount: line.amount.clone(),
            matched_detail_sheet: None,
            detail_recomputed_amount: None,
            delta_krw: None,
            match_status: String::new(),
        };
        let group = by_key.get(key.as_str()).map_or(&[][..], Vec::as_slice);
        let status = if group.is_empty() {
            findings.note(
                Severity::Error,
                "MISSING_DETAIL_SHEET",
                Some(name),
                Some(line.row),
                "갑지 공종에 대응하는 공개 을지가 없습니다.",
            );
            "MISSING_DETAIL_SHEET"
        } else if group.len() > 1 || uses.get(key).copied().unwrap_or(0) > 1 {
            used.extend(group);
            findings.note(
                Severity::Error,
                "AMBIGUOUS_TRADE_MATCH",
                Some(name),
                Some(line.row),
                "갑지 공종과 을지가 일대일로 대응하지 않습니다.",
            );
            "AMBIGUOUS_MATCH"
        } else {
            let i = exact.get(full).copied().unwrap_or(group[0]);
            used.insert(i);
            let d = &details[i];
            row.matched_detail_sheet = Some(d.sheet_name.clone());
            if d.parse_status != "PARSED" {
                "DETAIL_NEEDS_MAPPING"
            } else {
                row.detail_recomputed_amount = Some(d.recomputed_total.clone());
                row.delta_krw = findings.compare(
                    "TRADE_ROLLUP_MISMATCH",
                    name,
                    Some(line.row),
                    line.amount.as_deref(),
                    Some(&d.recomputed_total),
                )?;
                let components_match = check_components(name, line, d.components(), findings)?;
                if row.delta_krw.as_deref() == Some("0") && components_match {
                    "EXACT_MATCH"
                } else {
                    "AMOUNT_MISMATCH"
                }
            }
        };
        row.match_status = status.into();
        rows.push(row);
    }
    if !aggregate_only {
        for (_, d) in details
            .iter()
            .enumerate()
            .filter(|(i, _)| !used.contains(i))
        {
            findings.note(
                Severity::Error,
                "ORPHAN_DETAIL_SHEET",
                Some(&d.sheet_name),
                None,
                "공개 을지의 공종이 갑지에서 누락되었습니다.",
            );
            rows.push(TradeRollupRow {
                summary_row: None,
                summary_label: String::new(),
                matched_detail_sheet: Some(d.sheet_name.clone()),
                match_status: "ORPHAN_DETAIL_SHEET".into(),
                summary_declared_amount: None,
                detail_recomputed_amount: (d.parse_status == "PARSED")
                    .then(|| d.recomputed_total.clone()),
                delta_krw: None,
            });
        }
    }
    Ok(rows)
}

fn component_basis(details: &[DetailSheetRollup]) -> Result<[Option<String>; 3], BoqError> {
    let mut basis: [Option<String>; 3] =
        std::array::from_fn(|_| (!details.is_empty()).then(|| "0".into()));
    for d in details {
        for (total, value) in basis.iter_mut().zip(d.components()) {
            *total = total
                .as_deref()
                .zip(value)
                .map(|(a, b)| dec_add(a, b))
                .transpose()?;
        }
    }
    Ok(basis)
}

fn sum_lines<'a>(lines: impl Iterator<Item = &'a SummaryLine>) -> Result<Option<String>, BoqError> {
    let mut sum = None;
    for line in lines {
        let Some(amount) = &line.amount else {
            return Ok(None);
        };
        sum = Some(dec_add(sum.as_deref().unwrap_or("0"), amount)?);
    }
    Ok(sum)
}

struct Statement<'a> {
    lines: BTreeMap<Kind, &'a SummaryLine>,
    indirect: Vec<&'a SummaryLine>,
    trade_subtotals: BTreeSet<u32>,
    has_waterfall: bool,
}

impl<'a> Statement<'a> {
    fn new(name: &str, rows: &'a [SummaryLine], findings: &mut Findings) -> Self {
        let has_waterfall = compact(name).contains("원가계산")
            || rows.iter().any(|l| {
                matches!(
                    l.kind,
                    Kind::Indirect
                        | Kind::NetSubtotal
                        | Kind::Admin
                        | Kind::Profit
                        | Kind::Supply
                        | Kind::Vat
                )
            });
        let trades_exist = rows.iter().any(|l| l.kind == Kind::Trade);
        let has_explicit_net = rows.iter().any(|l| l.kind == Kind::NetSubtotal);
        let mut lines = BTreeMap::new();
        let mut indirect = Vec::new();
        let mut trade_subtotals = BTreeSet::new();
        let mut fees = BTreeSet::new();
        let mut seen_indirect = false;
        let mut seen_post_net = false;
        let mut seen_trade_since_subtotal = false;
        for l in rows {
            if l.kind == Kind::Subtotal {
                if !has_waterfall && trades_exist {
                    trade_subtotals.insert(l.row);
                } else if has_waterfall
                    && trades_exist
                    && seen_trade_since_subtotal
                    && !seen_indirect
                    && !seen_post_net
                {
                    trade_subtotals.insert(l.row);
                    seen_trade_since_subtotal = false;
                } else if has_waterfall
                    && seen_indirect
                    && !seen_post_net
                    && !has_explicit_net
                    && !lines.contains_key(&Kind::NetSubtotal)
                {
                    lines.insert(Kind::NetSubtotal, l);
                } else {
                    findings.note(
                        Severity::Error,
                        "UNCLASSIFIED_WATERFALL_SUBTOTAL",
                        Some(name),
                        Some(l.row),
                        "원가계산서의 '소계' 행 위치를 명확히 대조할 수 없습니다.",
                    );
                }
                continue;
            }
            let kind = match l.kind {
                Kind::Total | Kind::Grand if !has_waterfall => Kind::Total,
                Kind::Total => Kind::Grand,
                other => other,
            };
            match kind {
                Kind::Trade => seen_trade_since_subtotal = true,
                Kind::Indirect => seen_indirect = true,
                Kind::Admin | Kind::Profit | Kind::Supply | Kind::Vat | Kind::Grand
                    if has_waterfall =>
                {
                    seen_post_net = true;
                }
                _ => {}
            }
            let duplicate = match kind {
                Kind::Indirect => {
                    indirect.push(l);
                    !fees.insert(canonical_indirect_key(&l.label))
                }
                Kind::Trade | Kind::Subtotal => false,
                _ => lines.insert(kind, l).is_some(),
            };
            if duplicate {
                findings.note(
                    Severity::Error,
                    "DUPLICATE_WATERFALL_LINE",
                    Some(name),
                    Some(l.row),
                    "같은 원가 항목이 두 번 기재되어 대조 기준이 모호합니다.",
                );
            }
        }
        Self {
            lines,
            indirect,
            trade_subtotals,
            has_waterfall,
        }
    }

    fn amount(&self, kind: Kind) -> Option<&str> {
        self.lines.get(&kind).and_then(|l| l.amount.as_deref())
    }

    fn row(&self, kind: Kind) -> Option<u32> {
        self.lines.get(&kind).map(|l| l.row)
    }

    fn waterfall(
        &self,
        name: &str,
        summary: &RollupSummary,
        basis: &[Option<String>; 3],
        findings: &mut Findings,
    ) -> Result<CostWaterfallReport, BoqError> {
        let direct = &summary.sum_of_detail_recomputed_total;
        let mut net = direct.clone();
        for l in &self.indirect {
            if let Some(fee) = &l.amount {
                net = dec_add(&net, fee)?;
            }
        }
        let mut indirect_lines: Vec<_> = self
            .indirect
            .iter()
            .map(|l| WaterfallLine {
                row: l.row,
                label: l.label.clone(),
                amount: l.amount.clone(),
                is_subtotal: false,
            })
            .collect();
        if let Some(l) = self.lines.get(&Kind::NetSubtotal) {
            findings.compare(
                "NET_COST_MISMATCH",
                name,
                Some(l.row),
                l.amount.as_deref(),
                Some(&net),
            )?;
            indirect_lines.push(WaterfallLine {
                row: l.row,
                label: l.label.clone(),
                amount: l.amount.clone(),
                is_subtotal: true,
            });
            indirect_lines.sort_by_key(|row| row.row);
        }
        for kind in [Kind::Supply, Kind::Vat, Kind::Grand] {
            if self.amount(kind).is_none() {
                findings.note(
                    Severity::Error,
                    "WATERFALL_INCOMPLETE",
                    Some(name),
                    self.row(kind),
                    "원가계산서의 공급가액·부가세·총공사비 중 대조할 금액이 빠졌습니다.",
                );
            }
        }
        let admin = self.amount(Kind::Admin);
        let profit = self.amount(Kind::Profit);
        let supply = dec_add(&dec_add(&net, admin.unwrap_or("0"))?, profit.unwrap_or("0"))?;
        let vat = dec_mul(&supply, "0.1")?;
        let grand = self
            .amount(Kind::Vat)
            .map(|v| dec_add(&supply, v))
            .transpose()?;
        let supply_delta = findings.compare(
            "SUPPLY_TOTAL_MISMATCH",
            name,
            self.row(Kind::Supply),
            self.amount(Kind::Supply),
            Some(&supply),
        )?;
        let vat_delta = findings.compare(
            "VAT_MISMATCH",
            name,
            self.row(Kind::Vat),
            self.amount(Kind::Vat),
            Some(&vat),
        )?;
        let grand_delta = findings.compare(
            "GRAND_TOTAL_MISMATCH",
            name,
            self.row(Kind::Grand),
            self.amount(Kind::Grand),
            grand.as_deref(),
        )?;
        let direct_component = |k, i: usize| {
            self.amount(k)
                .map(str::to_owned)
                .or_else(|| self.lines.get(&Kind::Direct)?.components[i].clone())
                .or_else(|| basis[i].clone())
        };
        Ok(CostWaterfallReport {
            direct_material: direct_component(Kind::Material, 0),
            direct_labor: direct_component(Kind::Labor, 1),
            direct_expense: direct_component(Kind::Expense, 2),
            direct_cost_declared: summary.summary_declared_direct_total.clone(),
            direct_cost_recomputed_from_details: direct.clone(),
            direct_cost_delta: summary.direct_rollup_delta.clone(),
            indirect_lines,
            general_admin_fee: admin.map(str::to_owned),
            profit: profit.map(str::to_owned),
            supply_total_declared: self.amount(Kind::Supply).map(str::to_owned),
            supply_total_recomputed: supply,
            supply_total_delta: supply_delta,
            vat_declared: self.amount(Kind::Vat).map(str::to_owned),
            vat_expected_10pct: vat,
            vat_delta,
            grand_total_declared: self.amount(Kind::Grand).map(str::to_owned),
            grand_total_recomputed: grand,
            grand_total_delta: grand_delta,
        })
    }
}

fn audit_summary(
    name: &str,
    lines: &[SummaryLine],
    groups: &BTreeMap<String, Vec<usize>>,
    report: &mut WorkbookRollupReport,
    findings: &mut Findings,
) -> Result<(), BoqError> {
    let statement = Statement::new(name, lines, findings);
    let basis = component_basis(&report.detail_sheets)?;
    let direct_parts = [Kind::Material, Kind::Labor, Kind::Expense].map(|k| statement.amount(k));
    let direct_line = statement
        .lines
        .get(&Kind::Direct)
        .or_else(|| statement.lines.get(&Kind::Total));
    let trades_exist = lines.iter().any(|l| l.kind == Kind::Trade);
    let has_direct_basis = direct_line.is_some() || direct_parts.iter().all(Option::is_some);
    let aggregate_only = !trades_exist
        && has_direct_basis
        && (statement.has_waterfall || compact(name).contains("원가계산"));
    if !trades_exist && !has_direct_basis {
        findings.note(
            Severity::Error,
            "DIRECT_BASE_MISSING",
            Some(name),
            None,
            "공종별 기재액 또는 직접공사비의 대조 기준이 없습니다.",
        );
    }
    if report.detail_sheets.is_empty() {
        findings.note(
            Severity::Error,
            "NO_VISIBLE_DETAIL_SHEETS",
            Some(name),
            None,
            "직접공사비를 독립적으로 재계산할 공개 을지가 없습니다.",
        );
    }
    if aggregate_only {
        findings.note(
            Severity::Info,
            "AGGREGATE_ONLY",
            Some(name),
            None,
            "공종별 행이 없어 공개 을지 전체와 갑지 직접비를 대조했습니다.",
        );
    }
    report.trade_reconciliations = reconcile(
        name,
        lines,
        &report.detail_sheets,
        groups,
        aggregate_only,
        findings,
    )?;
    let summary = &mut report.summary;
    let direct = summary.sum_of_detail_recomputed_total.as_str();
    let mut group_sum = "0".to_owned();
    for l in lines {
        match l.kind {
            Kind::Trade => {
                if let Some(value) = &l.amount {
                    group_sum = dec_add(&group_sum, value)?;
                }
            }
            Kind::Subtotal if statement.trade_subtotals.contains(&l.row) => {
                findings.compare(
                    "TRADE_SUBTOTAL_MISMATCH",
                    name,
                    Some(l.row),
                    l.amount.as_deref(),
                    Some(&group_sum),
                )?;
                group_sum = "0".into();
            }
            _ => {}
        }
    }
    summary.summary_declared_direct_total = if let Some(l) = direct_line {
        l.amount.clone()
    } else if trades_exist {
        sum_lines(lines.iter().filter(|l| l.kind == Kind::Trade))?
    } else {
        sum_optional_decimals(&direct_parts)?
    };
    summary.direct_rollup_delta = findings.compare(
        "DIRECT_ROLLUP_MISMATCH",
        name,
        direct_line.map(|l| l.row),
        summary.summary_declared_direct_total.as_deref(),
        Some(direct),
    )?;
    for l in [
        statement.lines.get(&Kind::Direct),
        statement.lines.get(&Kind::Total),
    ]
    .into_iter()
    .flatten()
    {
        check_components(name, l, basis.each_ref().map(|v| v.as_deref()), findings)?;
        if direct_line.is_some_and(|selected| selected.row != l.row) {
            findings.compare(
                "DIRECT_ROLLUP_MISMATCH",
                name,
                Some(l.row),
                l.amount.as_deref(),
                Some(direct),
            )?;
        }
    }
    for (i, kind) in [Kind::Material, Kind::Labor, Kind::Expense]
        .into_iter()
        .enumerate()
    {
        if direct_parts[i].is_some() && basis[i].is_none() {
            findings.note(
                Severity::Error,
                "COMPONENT_NEEDS_MAPPING",
                Some(name),
                statement.row(kind),
                "직접비 비목의 금액을 을지에서 검증할 수 없습니다.",
            );
        } else {
            findings.compare(
                COMPONENT_ERRORS[i],
                name,
                statement.row(kind),
                direct_parts[i],
                basis[i].as_deref(),
            )?;
        }
    }
    if statement.has_waterfall {
        report.waterfall = Some(statement.waterfall(name, summary, &basis, findings)?);
    }
    for r in &report.trade_reconciliations {
        match r.match_status.as_str() {
            "EXACT_MATCH" => summary.matched_trade_count += 1,
            "AMOUNT_MISMATCH" => summary.mismatch_trade_count += 1,
            "ORPHAN_DETAIL_SHEET" => summary.orphan_detail_sheet_count += 1,
            "MISSING_DETAIL_SHEET" => summary.missing_detail_sheet_count += 1,
            _ => {}
        }
    }
    Ok(())
}

fn rollup_role(name: &str) -> SheetRole {
    let n = trade_name(name);
    if ["표지", "목차", "범례"].iter().any(|k| n.contains(k)) {
        SheetRole::CoverIgnore
    } else if ["일위대가", "단가산출", "단가대비"]
        .iter()
        .any(|k| n.contains(k))
    {
        SheetRole::UnitPriceBreakdown
    } else if n.starts_with("갑지")
        || n.contains("원가계산")
        || n.contains("총괄")
        || n.contains("집계표")
        || matches!(n.as_str(), "집계" | "공종별집계" | "공사비집계")
    {
        SheetRole::CostSummary
    } else {
        match archmap::classify_sheet_role(name) {
            // '건축집계'도 '건축' 공종의 을지가 될 수 있다.
            SheetRole::CostSummary => SheetRole::BoqDetail,
            role => role,
        }
    }
}

fn ignored(name: &str, state: &str, reason: &str) -> IgnoredSheetInfo {
    IgnoredSheetInfo {
        sheet_name: name.into(),
        state: state.into(),
        reason: reason.into(),
    }
}

/// 판독기의 기본 상한(워크시트 256장)과 공유 문자열 확장 바이트 상한(64 MiB)을 적용하고 OOXML을 한 번만 해제한다.
pub fn audit_workbook_rollup(
    xlsx_bytes: &[u8],
    file_name: &str,
) -> Result<WorkbookRollupReport, BoqError> {
    let limits = serde_json::json!({ "max_total_bytes": 64_u64 << 20 });
    let book = xlsx_read::read_xlsx(xlsx_bytes, Some(&limits))?;
    let sheets = book["sheets"]
        .as_array()
        .ok_or_else(|| BoqError::invalid("워크시트 목록이 없습니다."))?;
    let mut report = WorkbookRollupReport {
        format: WORKBOOK_ROLLUP_FORMAT.into(),
        official_notice: OFFICIAL_NOTICE.into(),
        file_name: file_name.into(),
        file_sha256: book["sha256"]
            .as_str()
            .ok_or_else(|| BoqError::invalid("입력 해시가 없습니다."))?
            .into(),
        status: String::new(),
        summary_sheet: None,
        detail_sheets: Vec::new(),
        ignored_sheets: Vec::new(),
        trade_reconciliations: Vec::new(),
        waterfall: None,
        summary: RollupSummary {
            sum_of_detail_recomputed_total: "0".into(),
            ..Default::default()
        },
        findings: Vec::new(),
    };
    let mut findings = Findings::default();
    let mut candidates = Vec::new();
    for sheet in sheets {
        let name = sheet["name"]
            .as_str()
            .ok_or_else(|| BoqError::invalid("워크시트 이름이 없습니다."))?;
        let state = sheet["state"]
            .as_str()
            .ok_or_else(|| BoqError::invalid("워크시트 표시 상태가 없습니다."))?;
        let role = rollup_role(name);
        let reason = if state != "visible" {
            report.summary.hidden_sheet_count += 1;
            if matches!(role, SheetRole::BoqDetail | SheetRole::CostSummary) {
                findings.note(
                    Severity::Warning,
                    "HIDDEN_BOQ_SHEET",
                    Some(name),
                    None,
                    "숨김 상태의 공사 시트를 합산에서 제외했습니다.",
                );
            }
            "HIDDEN_SHEET"
        } else if sheet["kind"] != "WORKSHEET" {
            "NON_WORKSHEET"
        } else if role == SheetRole::UnitPriceBreakdown {
            "UNIT_PRICE_SHEET"
        } else if role == SheetRole::CostSummary {
            let mut notes = Findings::default();
            let lines = summary_lines(sheet, name, &mut notes)?;
            candidates.push((name, lines, notes));
            continue;
        } else if role == SheetRole::CoverIgnore {
            "COVER_SHEET"
        } else {
            let d = read_detail(&book, xlsx_bytes, file_name, sheet, &mut findings)?;
            report.summary.sum_of_detail_recomputed_total = dec_add(
                &report.summary.sum_of_detail_recomputed_total,
                &d.recomputed_total,
            )?;
            report.summary.needs_mapping_detail_count +=
                usize::from(d.parse_status == "NEEDS_MAPPING");
            report.detail_sheets.push(d);
            continue;
        };
        report.ignored_sheets.push(ignored(name, state, reason));
    }
    report.summary.visible_detail_sheet_count = report.detail_sheets.len();
    let groups = detail_groups(&report.detail_sheets, &mut findings);
    let missing_summary = candidates.is_empty();
    let usable = candidates
        .iter()
        .filter(|(_, lines, _)| !lines.is_empty())
        .count();
    let single = candidates.len() == 1;
    let has_broken_unselected = !single
        && candidates.iter().any(|(_, lines, notes)| {
            lines.is_empty() && notes.0.iter().any(|f| f.code != "SUMMARY_NEEDS_MAPPING")
        });
    if missing_summary {
        findings.note(
            Severity::Error,
            "SUMMARY_SHEET_NOT_FOUND",
            None,
            None,
            "대조할 공개 갑지·집계표·총괄표·원가계산서가 없습니다.",
        );
    } else if !single && (usable != 1 || has_broken_unselected) {
        findings.note(
            Severity::Error,
            "AMBIGUOUS_SUMMARY_SHEET",
            None,
            None,
            "공개 갑지를 한 장으로 특정할 수 없습니다.",
        );
    }
    for (name, lines, notes) in candidates {
        if single || (usable == 1 && !has_broken_unselected && !lines.is_empty()) {
            findings.0.extend(notes.0);
            report.summary_sheet = Some(name.into());
            audit_summary(name, &lines, &groups, &mut report, &mut findings)?;
        } else {
            findings.0.extend(
                notes
                    .0
                    .into_iter()
                    .filter(|f| f.code != "SUMMARY_NEEDS_MAPPING"),
            );
            report
                .ignored_sheets
                .push(ignored(name, "visible", "UNSELECTED_SUMMARY_SHEET"));
        }
    }
    report.summary.error_count = findings
        .0
        .iter()
        .filter(|f| f.severity == Severity::Error)
        .count();
    report.summary.warning_count = findings
        .0
        .iter()
        .filter(|f| f.severity == Severity::Warning)
        .count();
    report.status = if missing_summary {
        "SUMMARY_SHEET_NOT_FOUND"
    } else if report.summary.error_count == 0 {
        "ROLLUP_VERIFIED"
    } else if findings.0.iter().any(|f| {
        f.severity == Severity::Error
            && f.delta.is_none()
            && !matches!(
                f.code.as_str(),
                "ORPHAN_DETAIL_SHEET" | "MISSING_DETAIL_SHEET"
            )
    }) {
        "ROLLUP_NEEDS_REVIEW"
    } else {
        "ROLLUP_MISMATCH"
    }
    .into();
    report.findings = findings.0;
    Ok(report)
}
