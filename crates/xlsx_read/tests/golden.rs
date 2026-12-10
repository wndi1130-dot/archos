#[path = "../../../parity/xlsx_case.rs"]
mod xlsx_case;
#[path = "../../../parity/xlsx_golden.rs"]
mod xlsx_golden;
#[path = "../../../parity/xlsx_reader_case.rs"]
mod xlsx_reader_case;
#[test]
fn reader_golden() -> Result<(), String> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/xlsx.jsonl");
    xlsx_golden::replay(&path, |data, limits, _| {
        Ok(xlsx_reader_case::reader(data, limits))
    })
}
