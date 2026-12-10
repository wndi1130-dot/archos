//! 읽기 보고 한 시트를 장부 입력 후보로 해석하는 독립 부품.
//!
//! 파이썬 참조 `parts_estimate_sheet_20261015/estimate_sheet.py`(형식 `parts-estimate-sheet-1`)를
//! 옮긴 것이다. 같은 입력이면 결과 JSON이 참조와 바이트까지 같고, 오류의 종류와 글도 같다.
//! 계약 설명은 참조 폴더의 `README.md`가 정본이다.
//!
//! 공개 함수는 둘이다.
//!
//! * [`parse_sheet`]: 읽기 보고(`parts-xlsx-read-1`)에서 이름이 같은 워크시트 하나를 해석한다.
//! * [`ledger_lines`]: `PARSED` 결과의 `ITEM`만 장부 줄로 만든다.
//!
//! 파일·화면·서버·시계·난수를 쓰지 않는 순수 함수다. 입력은 파이썬의 dict에 해당하는 JSON 값으로
//! 받는다(형상 검사가 계약의 일부라서다). JSON으로 적을 수 없는 파이썬 값(튜플, 짝 없는 서러게이트,
//! 64비트를 넘는 정수)은 이 경계에 들어올 수 없다 — 차이는 `rust/PLAN.md`의 「경계 차이」에 적었다.

mod analyze;
#[cfg(test)]
mod contract_tests;
mod header;
mod input;
mod ledger;
mod model;
mod num;
mod ratio;
mod rows;
mod scan;

pub use analyze::ROUNDING_CANDIDATES;
pub use ledger::ledger_lines;
pub use model::{
    Check, Codes, Column, Component, Declared, ErrorCode, FINDING_KINDS_BEFORE_FLAGS, Finding,
    Flag, FlagSet, LedgerLine, LineRatio, MAX_HEADER_ROW, MAX_LINES, MAX_PATH, ParsedSheet,
    PriceBasis, READ_FORMAT, Ratio, Role, RoleMap, RoundingPolicy, RoundingReport, Row, RowKind,
    STATUSES, SheetError, Source, Totals, UnitPrice, VERSION,
};

use input::letters;
use model::Finding as FindingRow;
use serde_json::Value;

/// 한 시트의 해석 결과와 사람이 확인할 제안을 돌려준다. 파이썬 `parse_sheet(report, sheet, *,
/// header_rows=None, mapping=None)`.
///
/// `header_rows`와 `mapping`은 없으면 JSON `null`을 준다. `header_rows`는 `[첫 행, 끝 행]`,
/// `mapping`은 역할 이름에서 열 글자(또는 `null`)로의 맵이다.
///
/// # Errors
/// 보고·칸·구간·인자의 형상이 계약에 맞지 않으면 `INVALID`, 이름이 같은 워크시트가 없으면
/// `NOT_FOUND`, 정확한 셈이 정밀도 60자리를 넘으면 `LIMIT`.
pub fn parse_sheet(
    report: &Value,
    sheet: &Value,
    header_rows: &Value,
    mapping: &Value,
) -> Result<ParsedSheet, SheetError> {
    let (grid, ranges) = input::sheet_input(report, sheet)?;
    let given_mapping = input::given_mapping(mapping)?;
    let given_bounds = input::given_header(header_rows)?;
    let mapping_source = if given_mapping.is_some() {
        "GIVEN"
    } else {
        "PROPOSED"
    };
    let header_source = if given_bounds.is_some() {
        "GIVEN"
    } else {
        "FOUND"
    };
    let found = header::headers(&grid, &ranges.merged, given_bounds, given_mapping);
    let mut findings = found.findings;

    let mapped = header::mapped_columns(&found.mapping);
    let mut hidden: Vec<u32> = Role::ALL
        .iter()
        .filter_map(|role| mapped[*role])
        .filter(|column| {
            ranges
                .hidden_columns
                .iter()
                .any(|&(a, b)| a <= *column && *column <= b)
        })
        .collect();
    hidden.sort_unstable();
    if let Some(first) = hidden.first() {
        let column = letters(*first);
        findings.push(FindingRow {
            kind: "HIDDEN_COLUMN",
            reference: format!("{column}:{column}"),
            detail: hidden.len().to_string(),
        });
    }

    let required = Role::REQUIRED
        .iter()
        .all(|role| found.mapping[*role].is_some());
    let parsed_bounds = found.bounds.filter(|_| required);
    let mut result = ParsedSheet {
        format: VERSION,
        status: if parsed_bounds.is_some() {
            STATUSES[0]
        } else {
            STATUSES[1]
        },
        // sheet_input이 글임을 확인했다.
        sheet: sheet.as_str().unwrap_or_default().to_owned(),
        header_rows: found.bounds,
        header_source: found.bounds.map(|_| header_source),
        mapping: found.mapping,
        mapping_source,
        columns: found.columns,
        rows: Vec::new(),
        checks: Vec::new(),
        rounding: RoundingReport::default(),
        totals: Totals::default(),
        findings,
    };
    if let Some(bounds) = parsed_bounds {
        // 파이썬에서는 줄 읽기가 정밀도 오류를 낼 수 없다. 여기서도 낼 수 없지만, 난다면 같은 LIMIT로 알린다.
        result.rows = rows::rows(&grid, bounds, &result.mapping, &ranges)
            .map_err(|_| SheetError::precision())?;
        ratio::link_ratios(&grid, &mut result.rows, &result.mapping)
            .map_err(|_| SheetError::precision())?;
        analyze::analyze(&mut result).map_err(|_| SheetError::precision())?;
        analyze::row_findings(&mut result);
    }
    Ok(result)
}
