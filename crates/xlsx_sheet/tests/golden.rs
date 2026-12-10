#[path = "../../../parity/xlsx_case.rs"]
mod xlsx_case;
#[path = "../../../parity/xlsx_golden.rs"]
mod xlsx_golden;
#[path = "../../../parity/xlsx_sheet_case.rs"]
mod xlsx_sheet_case;
#[test]
fn sheet_golden() -> Result<(), String> {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/xlsx-sheet.jsonl");
    xlsx_golden::replay(&path, xlsx_sheet_case::interpret)
}

use serde_json::Value;
use xlsx_sheet::compare_xlsx_revisions;
#[test]
fn two_workbooks_preserve_rows_hashes_and_cost_evidence() {
    let c: Value = serde_json::from_str(include_str!("golden/quote-xlsx.json")).unwrap();
    let (before, after) = (
        xlsx_case::bytes(c["before"].as_str().unwrap()).unwrap(),
        xlsx_case::bytes(c["after"].as_str().unwrap()).unwrap(),
    );
    let actual = compare_xlsx_revisions(&before, &after, &c["options"]).unwrap();
    assert_eq!(actual["cost"]["comparison"]["rows"][0]["total_delta"], "51");
    assert_eq!(actual.to_string(), c["ok"].to_string());
    let error = compare_xlsx_revisions(&before, b"broken", &c["options"]).unwrap_err();
    assert!(matches!(error, xlsx_sheet::RevisionError::Workbook(_)));
}
