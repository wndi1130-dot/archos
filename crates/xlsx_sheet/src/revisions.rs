//! 견적서 두 판에서 원본의 행과 배분·증감 근거까지 계산하는 로컬 진입점.
use estimate_ledger::{Error as LedgerError, change, cost_pair, ledger};
use estimate_sheet::{SheetError, ledger_lines, parse_sheet};
use serde_json::{Value, json};
use std::fmt;
use xlsx_read::{XlsxError, read_xlsx};
#[derive(Debug)]
pub enum RevisionError {
    Workbook(XlsxError),
    Sheet(SheetError),
    Ledger(LedgerError),
    Serialization(serde_json::Error),
}
impl RevisionError {
    pub fn code(&self) -> &str {
        match self {
            Self::Workbook(e) => e.code,
            Self::Sheet(e) => e.code.as_str(),
            Self::Ledger(e) => e.code,
            Self::Serialization(_) => "INVALID",
        }
    }
}
impl fmt::Display for RevisionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Workbook(e) => e.fmt(f),
            Self::Sheet(e) => e.fmt(f),
            Self::Ledger(e) => e.fmt(f),
            Self::Serialization(e) => e.fmt(f),
        }
    }
}
impl std::error::Error for RevisionError {}
fn revision(
    bytes: &[u8],
    spec: &Value,
    options: &Value,
    parent: Option<&str>,
) -> Result<Value, RevisionError> {
    let report = read_xlsx(bytes, spec.get("limits").filter(|v| !v.is_null()))
        .map_err(RevisionError::Workbook)?;
    let parsed = parse_sheet(
        &report,
        &spec["sheet"],
        &spec["header_rows"],
        &spec["mapping"],
    )
    .map_err(RevisionError::Sheet)?;
    let import = ledger::make_import_source(&json!({
        "project": options["project"],
        "file_sha256": report["sha256"],
        "file_name": spec["file_name"],
        "source_format": "XLSX",
        "byte_size": report["byte_size"],
        "producer": report["producer"],
        "formula_cache": report["formula_cache"],
        "declared_total": parsed.totals.declared_total,
        "recomputed_total": parsed.totals.recomputed_total,
        "findings": report["findings"]
    }))
    .map_err(RevisionError::Ledger)?;
    let source = ledger::record_id(&import).map_err(RevisionError::Ledger)?;
    let parsed = serde_json::to_value(parsed).map_err(RevisionError::Serialization)?;
    let lines = ledger_lines(&parsed, &json!(source)).map_err(RevisionError::Sheet)?;
    let snapshot = ledger::make_snapshot(&json!({
        "project": options["project"],
        "kind": if parent.is_none(){"ORIGINAL"}else{"CHANGE"},
        "label": spec["label"],
        "parent": parent,
        "import_source": source,
        "policy": options["policy"],
        "lines": lines
    }))
    .map_err(RevisionError::Ledger)?;
    Ok(json!({"import":import,"parsed":parsed,"snapshot":snapshot}))
}
/// 두 파일의 같은 프로젝트 안에서 뒷판을 앞판의 자식으로 기록한다.
/// `options`에는 `project`, `label`, `policy`, `template`, `plan`, 선택적인 `pack`을 넣는다.
/// `before`와 `after`에는 각각 `file_name`, `sheet`, `label`, `frame`을 지정한다.
/// 판마다 `limits`, `header_rows`, `mapping`을 선택할 수 있다. 원본 SHA-256과 행 위치,
/// 해석 결과, 스냅숏, 줄별 변경표, 계산서 배분·비교 결과를 함께 반환한다.
pub fn compare_xlsx_revisions(
    before: &[u8],
    after: &[u8],
    options: &Value,
) -> Result<Value, RevisionError> {
    let first = revision(before, &options["before"], options, None)?;
    let parent = ledger::record_id(&first["snapshot"]).map_err(RevisionError::Ledger)?;
    let second = revision(after, &options["after"], options, Some(&parent))?;
    let changes = change::change_table(&first["snapshot"], &second["snapshot"], None, None)
        .map_err(RevisionError::Ledger)?;
    let cost = cost_pair::pair(&json!({
        "template": options["template"],
        "plan": options["plan"],
        "before_frame": options["before"]["frame"],
        "before_snapshot": first["snapshot"],
        "after_frame": options["after"]["frame"],
        "after_snapshot": second["snapshot"],
        "label": options["label"],
        "pack": options["pack"]
    }))
    .map_err(RevisionError::Ledger)?;
    Ok(json!({"before":first,"after":second,"changes":changes,"cost":cost}))
}
