//! Live comparisons and both crate golden tests share only decoding and error serialization.
use serde_json::json;

pub fn bytes(hex: &str) -> Result<Vec<u8>, String> {
    fn digit(b: u8) -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            _ => None,
        }
    }
    let (pairs, rest) = hex.as_bytes().as_chunks::<2>();
    if !rest.is_empty() {
        return Err("홀수 길이 XLSX 바이트 표기".into());
    }
    pairs
        .iter()
        .map(|p| match (digit(p[0]), digit(p[1])) {
            (Some(a), Some(b)) => Ok(16 * a + b),
            _ => Err("잘못된 XLSX 바이트 표기".into()),
        })
        .collect()
}
pub fn error(code: &str, message: String) -> String {
    json!({"error":{"code":code,"message":message}}).to_string()
}
