//! 글 다루기 한 건 실행. 결과 글의 꼴은 파이썬 쪽 `text_driver.py`와 같다.
//! 이 파일은 동등성 틀과 `pytext`의 골든 시험이 같이 쓴다(`#[path]`로 불러 쓴다).

use serde_json::json;

/// 글자 하나의 줄 `[코드, casefold, upper, isspace, 10진 값 또는 null, NFC, NFKC]`.
/// 모든 칸이 기본(제 글자 그대로, 공백 아님, 숫자 아님)이면 줄이 없다.
#[must_use]
pub fn sweep_line(c: char) -> Option<String> {
    let own = c.to_string();
    let casefold = pytext::casefold(&own);
    let upper = pytext::upper(&own);
    let space = pytext::is_space(c);
    let decimal = pytext::decimal_digit(c);
    let nfc = pytext::nfc(&own);
    let nfkc = pytext::nfkc(&own);
    let plain =
        casefold == own && upper == own && !space && decimal.is_none() && nfc == own && nfkc == own;
    (!plain).then(|| json!([u32::from(c), casefold, upper, space, decimal, nfc, nfkc]).to_string())
}

/// 서러게이트를 뺀 모든 코드 포인트의 줄(기본이 아닌 것만).
pub fn sweep() -> impl Iterator<Item = String> {
    (0..=0x10_FFFFu32)
        .filter_map(char::from_u32)
        .filter_map(sweep_line)
}

/// 글 하나의 줄 `[NFC, NFKC, casefold, upper, strip, ' '.join(split), ''.join(split)]`.
#[must_use]
pub fn eval_line(text: &str) -> String {
    json!([
        pytext::nfc(text),
        pytext::nfkc(text),
        pytext::casefold(text),
        pytext::upper(text),
        pytext::strip(text),
        pytext::collapse_spaces(text),
        pytext::remove_spaces(text),
    ])
    .to_string()
}
