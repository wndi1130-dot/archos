//! Wave 1.5 Self-Healing Korean BOQ Column Mapping & `.archmap.json` Recipe (`archmap.rs`).
//!
//! Hardened against COS 5e9a4ba5 (T1-01..T1-05):
//! - **T1-01/T1-02**: Full 64-hex SHA-256 `header_fingerprint` computed over structured
//!   `(row, col, normalized_header)` tuples (preserving empty-column gaps!) and strictly verified
//!   against the target sheet whenever an explicit `.archmap.json` recipe is applied.
//! - **T1-03**: Collects `role -> Vec<col>`; refuses automatic mapping (`AMBIGUOUS_SYNONYM_ROLE`)
//!   whenever multiple columns match the same role (never silently picks the first column!).
//! - **T1-04/T1-05**: Validator enforces `estimate_sheet`'s exact bounds (`1 <= r1 <= r2 <= r1+1`,
//!   `col <= XFD`, zero duplicate columns) and rejects unsupported `sheet_role`/`rounding_policy`
//!   combinations fail-closed instead of silently ignoring them.

use crate::BoqError;
use arch_schema::sha256_hex;
use estimate_sheet::{ParsedSheet, parse_sheet};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

pub const ARCHMAP_FORMAT: &str = "archos-archmap-1";
const MAX_EXCEL_COLUMN: u32 = 16_384; // XFD

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SheetRole {
    BoqDetail,
    CostSummary,
    UnitPriceBreakdown,
    CoverIgnore,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ArchMapRoundingPolicy {
    TruncWon,
    RoundHalfUpWon,
    DeclaredPreserve,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArchMapRecipeV1 {
    pub format: String,
    /// Full 64-hex SHA-256 over structured `[(row, col, norm_text)]` header cells.
    pub header_fingerprint: String,
    pub sheet_role: SheetRole,
    /// `[first_header_row, last_header_row]` (1-based Excel rows, max 2 rows: `last <= first + 1`).
    pub header_rows: [u32; 2],
    /// Role key (`NAME`, `SPEC`, `UNIT`, `QUANTITY`, `TOTAL_PRICE`, `TOTAL_AMOUNT`, ...) -> Excel col letters.
    pub column_map: BTreeMap<String, String>,
    pub rounding_policy: ArchMapRoundingPolicy,
    pub matched_synonyms: Vec<String>,
}

const VALID_ROLE_KEYS: [&str; 15] = [
    "NUMBER",
    "CODE",
    "NAME",
    "SPEC",
    "UNIT",
    "QUANTITY",
    "MATERIAL_PRICE",
    "MATERIAL_AMOUNT",
    "LABOR_PRICE",
    "LABOR_AMOUNT",
    "EXPENSE_PRICE",
    "EXPENSE_AMOUNT",
    "TOTAL_PRICE",
    "TOTAL_AMOUNT",
    "NOTE",
];

fn normalize_header_token(raw: &str) -> String {
    let nfkc = pytext::nfkc(raw);
    let compact = pytext::remove_spaces(&nfkc);
    let kept: String = compact
        .chars()
        .filter(|c| !"()[]{}<>「」『』【】〔〕·ㆍᆞ.:・‧/_-+|".contains(*c) && !c.is_control())
        .collect();
    pytext::casefold(&kept)
}

fn match_practical_synonym(norm: &str) -> Option<&'static str> {
    match norm {
        "번호" | "순번" | "연번" | "no" | "항번" | "일련번호" => Some("NUMBER"),
        "코드" | "공종코드" | "품목코드" | "내역코드" | "표준코드" | "세부공종코드"
        | "자원코드" | "일위대가코드" | "code" => Some("CODE"),
        "품명" | "품목" | "품목명" | "명칭" | "공종" | "공종명" | "세부공종" | "세부공종명"
        | "항목" | "공종및품명" | "품명및공종" | "공종품명" | "품명공종" | "내역명" | "공사명"
        | "작업명" | "항목명" | "세부내역" | "품명규격" => Some("NAME"),
        "규격" | "사양" | "규격및사양" | "규격사양" | "규격명" | "형식" | "치수" | "재질및규격"
        | "재질규격" => Some("SPEC"),
        "단위" | "unit" => Some("UNIT"),
        "수량" | "물량" | "설계수량" | "설계량" | "도급수량" | "변경수량" | "계약수량"
        | "산출수량" | "qty" => Some("QUANTITY"),
        "재료비단가" | "재료단가" | "자재비단가" | "자재단가" => {
            Some("MATERIAL_PRICE")
        }
        "재료비금액" | "재료금액" | "자재비금액" | "재료비" | "자재비" => {
            Some("MATERIAL_AMOUNT")
        }
        "노무비단가" | "노무단가" | "인건비단가" => Some("LABOR_PRICE"),
        "노무비금액" | "노무금액" | "인건비금액" | "노무비" => {
            Some("LABOR_AMOUNT")
        }
        "경비단가" => Some("EXPENSE_PRICE"),
        "경비금액" | "경비" => Some("EXPENSE_AMOUNT"),
        "단가" | "합계단가" | "계단가" | "도급단가" | "실행단가" | "계약단가" | "설계단가"
        | "단가원" => Some("TOTAL_PRICE"),
        "금액" | "합계금액" | "계금액" | "도급금액" | "실행금액" | "계약금액" | "설계금액"
        | "합계" | "총액" | "금액원" => Some("TOTAL_AMOUNT"),
        "비고" | "적요" | "비고적요" | "산출근거" | "비고란" | "메모" | "특기사항" => {
            Some("NOTE")
        }
        _ => None,
    }
}

fn paired_header_columns(
    top: &BTreeMap<u32, String>,
    bottom: &BTreeMap<u32, String>,
) -> Option<BTreeMap<u32, String>> {
    let columns: BTreeSet<u32> = top.keys().chain(bottom.keys()).copied().collect();
    let mut result = BTreeMap::new();
    let mut previous_parent = None;
    let mut paired = false;
    for col in columns {
        let upper = top.get(&col).map(|s| normalize_header_token(s));
        let lower = bottom.get(&col).map(|s| normalize_header_token(s));
        // A blank upper cell can inherit the parent only from the immediately
        // preceding component column (the merged group's top-left cell).
        let parent = match upper.as_deref() {
            Some(
                "재료비" | "재료" | "자재비" | "자재" | "노무비" | "노무" | "인건비" | "경비"
                | "합계" | "계",
            ) => upper.clone(),
            None => previous_parent
                .as_ref()
                .and_then(|(left, name): &(u32, String)| {
                    (left.checked_add(1) == Some(col)).then(|| name.clone())
                }),
            _ => None,
        };
        let joined = match (parent.as_deref(), lower.as_deref()) {
            (Some(group), Some("단가" | "금액")) => {
                let label = format!("{group}{}", lower.as_deref().unwrap_or_default());
                if match_practical_synonym(&label).is_some() {
                    paired = true;
                    Some(label)
                } else {
                    None
                }
            }
            _ => None,
        };
        if let Some(label) = joined {
            result.insert(col, label);
            previous_parent = if upper.is_some() {
                parent.map(|p| (col, p))
            } else {
                None
            };
        } else {
            previous_parent = None;
            match (upper, lower) {
                (Some(a), None) => {
                    result.insert(col, a);
                }
                (None, Some(b)) => {
                    result.insert(col, b);
                }
                (Some(a), Some(b)) if a == b => {
                    result.insert(col, a);
                }
                (Some(a), Some(b)) => {
                    result.insert(col, format!("{a}{b}"));
                }
                (None, None) => {}
            }
        }
    }
    paired.then_some(result)
}

fn col_number_to_letters(mut col: u32) -> String {
    let mut chars = Vec::new();
    while col > 0 {
        let rem = (col - 1) % 26;
        chars.push((b'A' + rem as u8) as char);
        col = (col - 1) / 26;
    }
    chars.into_iter().rev().collect()
}

fn letters_to_col_number(s: &str) -> Option<u32> {
    if s.is_empty() || s.len() > 3 || !s.bytes().all(|b| b.is_ascii_uppercase()) {
        return None;
    }
    let mut num = 0u32;
    for b in s.bytes() {
        num = num * 26 + u32::from(b - b'A') + 1;
    }
    (1..=MAX_EXCEL_COLUMN).contains(&num).then_some(num)
}

pub(crate) fn classify_sheet_role(sheet_name: &str) -> SheetRole {
    let norm = normalize_header_token(sheet_name);
    if norm.contains("원가계산") || norm.contains("총괄") || norm.contains("집계") {
        SheetRole::CostSummary
    } else if norm.contains("일위대가") || norm.contains("단가산출") || norm.contains("단가대비")
    {
        SheetRole::UnitPriceBreakdown
    } else if norm.contains("표지")
        || norm.contains("목차")
        || norm.contains("범례")
        || norm == "갑지"
    {
        SheetRole::CoverIgnore
    } else {
        SheetRole::BoqDetail
    }
}

fn extract_header_grid(
    report: &Value,
    sheet_name: &str,
    max_row: u32,
) -> Result<BTreeMap<u32, BTreeMap<u32, String>>, BoqError> {
    let sheets = report
        .get("sheets")
        .and_then(Value::as_array)
        .ok_or_else(|| BoqError::invalid("report missing sheets array"))?;
    let sheet = sheets
        .iter()
        .find(|s| s.get("name").and_then(Value::as_str) == Some(sheet_name))
        .ok_or_else(|| BoqError::invalid(format!("sheet not found: {sheet_name}")))?;

    let mut grid: BTreeMap<u32, BTreeMap<u32, String>> = BTreeMap::new();
    if let Some(cells) = sheet.get("cells").and_then(Value::as_array) {
        for cell in cells {
            let row = cell.get("row").and_then(Value::as_u64).unwrap_or(0) as u32;
            let col = cell.get("column").and_then(Value::as_u64).unwrap_or(0) as u32;
            if row == 0 || row > max_row || col == 0 || col > MAX_EXCEL_COLUMN {
                continue;
            }
            if let Some(txt) = cell.get("value").and_then(Value::as_str) {
                let t = txt.trim();
                if !t.is_empty() {
                    grid.entry(row).or_default().insert(col, t.to_owned());
                }
            }
        }
    }
    Ok(grid)
}

fn compute_header_fingerprint_from_grid(
    grid: &BTreeMap<u32, BTreeMap<u32, String>>,
    header_rows: [u32; 2],
) -> Result<String, BoqError> {
    let [r1, r2] = header_rows;
    let mut entries: Vec<(u32, u32, String)> = Vec::new();
    for r in r1..=r2 {
        if let Some(cols) = grid.get(&r) {
            for (&c, raw) in cols {
                let norm = normalize_header_token(raw);
                if !norm.is_empty() {
                    entries.push((r, c, norm));
                }
            }
        }
    }
    let canonical = serde_json::to_vec(&entries)
        .map_err(|e| BoqError::invalid(format!("fingerprint serialize error: {e}")))?;
    Ok(sha256_hex(&canonical))
}

/// Compute a collision-resistant full 64-hex SHA-256 fingerprint encoding exact `(row, col, norm)`
/// positions so shifting/inserting empty columns ALWAYS changes the fingerprint (COS T1-02).
pub fn compute_header_fingerprint(
    report: &Value,
    sheet_name: &str,
    header_rows: [u32; 2],
) -> Result<String, BoqError> {
    let [r1, r2] = header_rows;
    if r1 == 0 || r2 < r1 || r2 > r1.saturating_add(2) || r2 > 30 {
        return Err(BoqError::invalid(
            "header_rows must satisfy 1 <= first <= last <= first+2 and last <= 30",
        ));
    }
    let grid = extract_header_grid(report, sheet_name, r2)?;
    compute_header_fingerprint_from_grid(&grid, header_rows)
}

/// Validate an externally provided `.archmap.json` recipe fail-closed matching `estimate_sheet`
/// bounds (COS T1-04, T1-05).
pub fn validate_archmap_recipe(recipe: &ArchMapRecipeV1) -> Result<(), BoqError> {
    if recipe.format != ARCHMAP_FORMAT {
        return Err(BoqError::invalid(format!(
            "unsupported archmap format: expected {ARCHMAP_FORMAT}"
        )));
    }
    if recipe.header_fingerprint.len() != 64
        || !recipe
            .header_fingerprint
            .bytes()
            .all(|b| b.is_ascii_hexdigit())
    {
        return Err(BoqError::invalid(
            "header_fingerprint must be a 64-character hex SHA-256 digest",
        ));
    }
    if recipe.sheet_role == SheetRole::CoverIgnore {
        return Err(BoqError::invalid(
            "ARCHMAP_COVER_SHEET_IGNORED: CoverIgnore 시트는 내역서 파싱 대상이 아닙니다",
        ));
    }
    if recipe.rounding_policy != ArchMapRoundingPolicy::DeclaredPreserve {
        return Err(BoqError::invalid(
            "ARCHMAP_UNSUPPORTED_ROUNDING_OVERRIDE: 현재 파서는 DeclaredPreserve 정책만 지원합니다",
        ));
    }
    let [r1, r2] = recipe.header_rows;
    if r1 == 0 || r2 < r1 || r2 > r1.saturating_add(2) || r2 > 30 {
        return Err(BoqError::invalid(
            "header_rows must satisfy 1 <= first <= last <= first+2 and last <= 30",
        ));
    }
    let mut used_cols = BTreeSet::new();
    for (role, col) in &recipe.column_map {
        if !VALID_ROLE_KEYS.contains(&role.as_str()) {
            return Err(BoqError::invalid(format!("unknown column role: {role}")));
        }
        let Some(col_num) = letters_to_col_number(col) else {
            return Err(BoqError::invalid(format!(
                "invalid or out-of-range Excel column '{col}' (max XFD) for role '{role}'"
            )));
        };
        if !used_cols.insert(col_num) {
            return Err(BoqError::invalid(format!(
                "DUPLICATE_MAPPED_COLUMN: column '{col}' is mapped to multiple roles"
            )));
        }
    }
    if !recipe.column_map.contains_key("NAME")
        || !recipe.column_map.contains_key("UNIT")
        || !recipe.column_map.contains_key("QUANTITY")
    {
        return Err(BoqError::invalid(
            "archmap column_map requires 'NAME', 'UNIT', and 'QUANTITY'",
        ));
    }
    Ok(())
}

/// Inspect a `parts-xlsx-read-1` report and infer a practical Korean synonym `.archmap.json`
/// recipe. Fails closed if multiple columns collide on the same role (COS T1-03).
pub fn infer_archmap_recipe(report: &Value, sheet_name: &str) -> Result<ArchMapRecipeV1, BoqError> {
    let sheet_role = classify_sheet_role(sheet_name);
    if sheet_role == SheetRole::CoverIgnore {
        return Err(BoqError::invalid(
            "ARCHMAP_COVER_SHEET_IGNORED: 표지/목차 시트는 내역서 헤더 추론 대상이 아닙니다",
        ));
    }
    let grid = extract_header_grid(report, sheet_name, 25)?;

    type HeaderCandidate = ([u32; 2], BTreeMap<String, String>, Vec<String>);
    let mut best_row: Option<HeaderCandidate> = None;
    let mut first_ambiguous: Option<(u32, String)> = None;

    for (&row_idx, cols) in &grid {
        let triple = grid
            .get(&(row_idx + 1))
            .zip(grid.get(&(row_idx + 2)))
            .and_then(|(middle, bottom)| {
                let mut upper = cols.clone();
                for (&col, value) in middle {
                    upper.entry(col).or_insert_with(|| value.clone());
                }
                paired_header_columns(&upper, bottom)
            });
        let paired = grid
            .get(&(row_idx + 1))
            .and_then(|bottom| paired_header_columns(cols, bottom));
        let (bounds, cols) = match (triple.as_ref(), paired.as_ref()) {
            (Some(combined), _) => ([row_idx, row_idx + 2], combined),
            (None, Some(combined)) => ([row_idx, row_idx + 1], combined),
            (None, None) => ([row_idx, row_idx], cols),
        };
        let mut role_candidates: BTreeMap<&'static str, Vec<(String, String)>> = BTreeMap::new();
        for (&col_idx, raw_text) in cols {
            let norm = normalize_header_token(raw_text);
            if norm.is_empty() {
                continue;
            }
            if let Some(role) = match_practical_synonym(&norm) {
                role_candidates
                    .entry(role)
                    .or_default()
                    .push((col_number_to_letters(col_idx), raw_text.clone()));
            }
        }
        let has_req = role_candidates.contains_key("NAME")
            && role_candidates.contains_key("UNIT")
            && role_candidates.contains_key("QUANTITY");
        if !has_req {
            continue;
        }
        // COS T1-03 + COS P1-04: if ANY role matches multiple columns in the earliest valid header
        // row, record it and refuse to let a later repeated page header bypass the ambiguity!
        if let Some((amb_role, amb_cols)) = role_candidates.iter().find(|(_, list)| list.len() > 1)
        {
            let cols_desc: Vec<String> = amb_cols
                .iter()
                .map(|(l, t)| format!("{l}('{t}')"))
                .collect();
            if first_ambiguous.is_none() {
                first_ambiguous = Some((
                    row_idx,
                    format!(
                        "AMBIGUOUS_SYNONYM_ROLE at row {row_idx}: role {amb_role} matched multiple columns [{}]; explicit user mapping required",
                        cols_desc.join(", ")
                    ),
                ));
            }
            continue;
        }

        let mut map = BTreeMap::new();
        let mut matched = Vec::new();
        for (role, list) in role_candidates {
            if let Some((letters, raw_text)) = list.into_iter().next() {
                map.insert(role.to_owned(), letters.clone());
                matched.push(format!("{raw_text}→{role}({letters})"));
            }
        }
        let score = map.len();
        if score >= 3 {
            let replace = match &best_row {
                None => true,
                // Only refine within the SAME top header block; never jump to a later repeated header!
                Some((prev_bounds, prev_map, _)) => {
                    bounds[0] <= prev_bounds[1] && score > prev_map.len()
                }
            };
            if replace {
                best_row = Some((bounds, map, matched));
            }
        }
    }

    // COS P1-04: if an EARLIER header row was ambiguous, fail closed instead of silently skipping
    // items before a later repeated page header!
    if let Some((amb_row, msg)) = first_ambiguous
        && best_row
            .as_ref()
            .is_none_or(|(bounds, _, _)| amb_row < bounds[0])
    {
        return Err(BoqError::invalid(msg));
    }

    let Some((header_rows, column_map, matched_synonyms)) = best_row else {
        return Err(BoqError::invalid(
            "실무 한국어 헤더 동의어로 내역서 머리글 행을 식별하지 못했습니다",
        ));
    };

    let header_fingerprint = compute_header_fingerprint_from_grid(&grid, header_rows)?;
    Ok(ArchMapRecipeV1 {
        format: ARCHMAP_FORMAT.to_owned(),
        header_fingerprint,
        sheet_role,
        header_rows,
        column_map,
        rounding_policy: ArchMapRoundingPolicy::DeclaredPreserve,
        matched_synonyms,
    })
}

/// Parse a worksheet using `estimate_sheet::parse_sheet`, verifying `header_fingerprint` strictly
/// when an explicit `.archmap.json` recipe is supplied (COS T1-01) and falling back to unambiguous
/// practical Korean synonym expansion only when legacy parsing yields `NEEDS_MAPPING`.
pub fn parse_sheet_with_archmap(
    report: &Value,
    sheet_name: &str,
    explicit_recipe: Option<&ArchMapRecipeV1>,
) -> Result<(ParsedSheet, Option<ArchMapRecipeV1>), BoqError> {
    if let Some(recipe) = explicit_recipe {
        validate_archmap_recipe(recipe)?;
        // COS T1-01: verify header fingerprint against the actual target sheet!
        let actual_fp = compute_header_fingerprint(report, sheet_name, recipe.header_rows)?;
        if actual_fp != recipe.header_fingerprint {
            return Err(BoqError::invalid(format!(
                "ARCHMAP_FINGERPRINT_MISMATCH: recipe expects {}, sheet has {actual_fp}",
                recipe.header_fingerprint
            )));
        }
        let parsed = parse_mapped_sheet(report, sheet_name, recipe)?;
        return Ok((parsed, Some(recipe.clone())));
    }

    match infer_archmap_recipe(report, sheet_name) {
        Ok(recipe) => {
            let parsed = parse_mapped_sheet(report, sheet_name, &recipe)?;
            Ok((parsed, Some(recipe)))
        }
        Err(error) if error.to_string().contains("AMBIGUOUS_SYNONYM_ROLE") => {
            // COS T1-03: fail closed to NEEDS_MAPPING (never silently pick one duplicate column).
            let mut baseline = parse_sheet(
                report,
                &Value::String(sheet_name.to_owned()),
                &Value::Null,
                &Value::Null,
            )?;
            baseline.status = "NEEDS_MAPPING";
            Ok((baseline, None))
        }
        Err(_) => {
            let mut baseline = parse_sheet(
                report,
                &Value::String(sheet_name.to_owned()),
                &Value::Null,
                &Value::Null,
            )?;
            crate::exact_numbers::restore_exact_numbers(report, &mut baseline)?;
            Ok((baseline, None))
        }
    }
}

fn parse_mapped_sheet(
    report: &Value,
    sheet_name: &str,
    recipe: &ArchMapRecipeV1,
) -> Result<ParsedSheet, BoqError> {
    let [first, last] = recipe.header_rows;
    // The upstream parser accepts two header rows; explicit roles already encode all three.
    let hr = serde_json::json!([first.max(last.saturating_sub(1)), last]);
    let mapping: Map<String, Value> = recipe
        .column_map
        .iter()
        .map(|(role, col)| (role.clone(), Value::String(col.clone())))
        .collect();
    let mut parsed = parse_sheet(
        report,
        &Value::String(sheet_name.to_owned()),
        &hr,
        &Value::Object(mapping),
    )?;
    parsed.header_rows = Some(recipe.header_rows);
    crate::exact_numbers::restore_exact_numbers(report, &mut parsed)?;
    Ok(parsed)
}
