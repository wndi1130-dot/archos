//! XLSX 바이트를 재계산 없이 판독한다.
mod cells;
mod findings;
mod package;
mod sheet;
mod workbook;
mod xml;
use serde_json::Value;
use std::fmt;

#[derive(Debug, PartialEq, Eq)]
pub struct XlsxError {
    pub code: &'static str,
    message: &'static str,
}
impl fmt::Display for XlsxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}
impl std::error::Error for XlsxError {}

type Result<T> = std::result::Result<T, XlsxError>;
fn invalid(message: &'static str) -> XlsxError {
    XlsxError {
        code: "INVALID",
        message,
    }
}
fn corrupt() -> XlsxError {
    invalid("압축 또는 XML 자료가 올바르지 않습니다")
}

fn unsupported(message: &'static str) -> XlsxError {
    XlsxError {
        code: "UNSUPPORTED",
        message,
    }
}
fn limit(message: &'static str) -> XlsxError {
    XlsxError {
        code: "LIMIT",
        message,
    }
}

struct Limits {
    bytes: u64,
    members: u64,
    member_bytes: u64,
    total_bytes: u64,
    ratio: u64,
    sheets: u64,
    cells: u64,
    strings: u64,
    chars: u64,
    links: u64,
}
impl Limits {
    fn parse(value: Option<&Value>) -> Result<Self> {
        let mut result = Self {
            bytes: 64 << 20,
            members: 4096,
            member_bytes: 64 << 20,
            total_bytes: 256 << 20,
            ratio: 200,
            sheets: 256,
            cells: 2_000_000,
            strings: 1_000_000,
            chars: 32767,
            links: 1000,
        };
        let Some(v) = value.filter(|v| !v.is_null()) else {
            return Ok(result);
        };
        let bad = || invalid("상한의 키 또는 값이 올바르지 않습니다");
        for (k, v) in v
            .as_object()
            .ok_or_else(|| invalid("상한은 dict여야 합니다"))?
        {
            let slot = match k.as_str() {
                "max_bytes" => &mut result.bytes,
                "max_members" => &mut result.members,
                "max_member_bytes" => &mut result.member_bytes,
                "max_total_bytes" => &mut result.total_bytes,
                "max_ratio" => &mut result.ratio,
                "max_sheets" => &mut result.sheets,
                "max_cells" => &mut result.cells,
                "max_shared_strings" => &mut result.strings,
                "max_string_chars" => &mut result.chars,
                "max_external_links" => &mut result.links,
                _ => return Err(bad()),
            };
            let n = v.as_number().ok_or_else(bad)?;
            if !n.as_str().bytes().all(|b| b.is_ascii_digit()) || n.as_str() == "0" {
                return Err(bad());
            }
            *slot = n.as_u64().unwrap_or(u64::MAX);
        }
        Ok(result)
    }
}
/// Read the exact input bytes. Limits use the keys from parts-xlsx-read-1.
pub fn read_xlsx(data: &[u8], limits: Option<&Value>) -> Result<Value> {
    let limits = Limits::parse(limits)?;
    if data.len() as u64 > limits.bytes {
        return Err(limit("입력 바이트 수 상한을 넘었습니다"));
    }
    if data.starts_with(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]) {
        return Err(unsupported("OLE 통합문서는 지원하지 않습니다"));
    }
    workbook::report(data, &limits)
}
