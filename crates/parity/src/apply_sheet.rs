//! 견적 해석기 한 건 실행: (함수 이름, 인자 JSON) → 결과 글.
//!
//! 결과 글의 꼴은 파이썬 쪽 `estimate_sheet_driver.py`와 같다: 성공이면 결과의 JSON,
//! 계약 오류면 `{"error":{"code":…,"message":"CODE: 설명"}}`.
//! 이 파일은 동등성 틀과 `estimate_sheet`의 골든 시험이 같이 쓴다(`#[path]`로 불러 쓴다).

use serde_json::{Value, json};

/// 한 건을 돌려 결과 글을 낸다.
///
/// # Errors
/// 함수 이름을 모르거나 결과를 글로 만들지 못하면 까닭을 돌려준다(견줄 수 없는 건이다).
pub fn run(function: &str, args: &Value) -> Result<String, String> {
    let null = Value::Null;
    let arg = |key: &str| args.get(key).unwrap_or(&null);
    let outcome = match function {
        "parse_sheet" => estimate_sheet::parse_sheet(
            arg("report"),
            arg("sheet"),
            arg("header_rows"),
            arg("mapping"),
        )
        .map(|parsed| serde_json::to_string(&parsed)),
        "ledger_lines" => estimate_sheet::ledger_lines(arg("parsed"), arg("import_source"))
            .map(|lines| serde_json::to_string(&lines)),
        other => return Err(format!("모르는 함수 {other}")),
    };
    match outcome {
        Ok(text) => text.map_err(|error| format!("결과를 JSON으로 쓰지 못함: {error}")),
        Err(error) => Ok(
            json!({"error": {"code": error.code.as_str(), "message": error.to_string()}})
                .to_string(),
        ),
    }
}
