//! 독립적인 XLSX 판독기와 견적 해석기를 잇는 제품 진입점.
mod revisions;
use estimate_sheet::{ParsedSheet, SheetError, parse_sheet};
pub use revisions::{RevisionError, compare_xlsx_revisions};
use serde_json::Value;
use std::fmt;
use xlsx_read::{XlsxError, read_xlsx};

#[derive(Debug)]
pub enum XlsxSheetError {
    Read(XlsxError),
    Sheet(SheetError),
}
impl XlsxSheetError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Read(e) => e.code,
            Self::Sheet(e) => e.code.as_str(),
        }
    }
}
impl fmt::Display for XlsxSheetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read(e) => e.fmt(f),
            Self::Sheet(e) => e.fmt(f),
        }
    }
}
impl std::error::Error for XlsxSheetError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(match self {
            Self::Read(e) => e,
            Self::Sheet(e) => e,
        })
    }
}

/// 판독 한도와 해석 옵션을 각 부품에 그대로 전달한다.
pub fn parse_xlsx_sheet(
    data: &[u8],
    limits: Option<&Value>,
    sheet: &Value,
    header_rows: &Value,
    mapping: &Value,
) -> Result<ParsedSheet, XlsxSheetError> {
    let report = read_xlsx(data, limits).map_err(XlsxSheetError::Read)?;
    parse_sheet(&report, sheet, header_rows, mapping).map_err(XlsxSheetError::Sheet)
}
