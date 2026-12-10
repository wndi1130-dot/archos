use serde::Deserialize;
use serde_json::{Value, value::RawValue};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{BufRead, BufReader},
    path::Path,
};

/// 입력 바이트를 재판독하고 직렬화 순서까지 검증한다. 큰 보고는 전체 바이트의 SHA-256을 쓴다.
#[derive(Deserialize)]
struct Case<'a> {
    label: &'a str,
    data: &'a str,
    limits: Value,
    sheet: Value,
    #[serde(borrow)]
    expect: Option<&'a RawValue>,
    expect_sha256: Option<&'a str>,
}
pub fn replay(
    path: &Path,
    mut run: impl FnMut(&[u8], &Value, &Value) -> Result<String, String>,
) -> Result<(), String> {
    let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut count = 0;
    for line in BufReader::new(file).lines() {
        let line = line.map_err(|e| e.to_string())?;
        let case: Case<'_> = serde_json::from_str(&line).map_err(|e| e.to_string())?;
        let data = crate::xlsx_case::bytes(case.data)?;
        let actual = run(&data, &case.limits, &case.sheet)?;
        let matched = if let Some(expected) = case.expect {
            actual == expected.get()
        } else {
            let digest: String = Sha256::digest(actual.as_bytes())
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            case.expect_sha256 == Some(&digest)
        };
        if !matched {
            return Err(format!("{}줄 {} 결과 불일치", count + 1, case.label));
        }
        count += 1;
    }
    if count == 0 {
        return Err("빈 XLSX 골든".into());
    }
    Ok(())
}
