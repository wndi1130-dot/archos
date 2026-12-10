use crate::{
    Limits, Result, invalid, limit,
    xml::{MAIN, Node},
};
use serde_json::{Number, Value, json};

pub fn boolean(text: Option<&str>) -> Result<bool> {
    match text {
        None | Some("false" | "0") => Ok(false),
        Some("true" | "1") => Ok(true),
        _ => Err(invalid("참·거짓 속성이 올바르지 않습니다")),
    }
}
pub fn integer(text: Option<&str>) -> Result<Number> {
    let bad = || invalid("음 아닌 정수 속성이 올바르지 않습니다");
    let s = text.ok_or_else(bad)?;
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return Err(bad());
    }
    if s.len() > 4300 {
        return Err(crate::corrupt());
    }
    let digits = s.trim_start_matches('0');
    if digits.is_empty() {
        Ok(0u64.into())
    } else {
        digits.parse().map_err(|_| bad())
    }
}
pub fn uint(text: Option<&str>) -> Result<u64> {
    Ok(integer(text)?.as_u64().unwrap_or(u64::MAX))
}
pub fn decode(text: &str, limits: &Limits) -> Result<String> {
    let mut result = String::new();
    let mut rest = text;
    while let Some(i) = rest.find("_x") {
        result.push_str(&rest[..i]);
        rest = &rest[i..];
        let code = rest.as_bytes().get(2..6);
        if rest.as_bytes().get(6) == Some(&b'_')
            && code.is_some_and(|c| c.iter().all(u8::is_ascii_hexdigit))
        {
            let value = u32::from_str_radix(&rest[2..6], 16).map_err(|_| crate::corrupt())?;
            result.push(
                char::from_u32(value)
                    .ok_or_else(|| invalid("문자 이스케이프에 대리 문자가 있습니다"))?,
            );
            rest = &rest[7..];
        } else {
            result.push('_');
            rest = &rest[1..];
        }
    }
    result.push_str(rest);
    if result.chars().count() as u64 > limits.chars {
        return Err(limit("문자열 길이 상한을 넘었습니다"));
    }
    Ok(result)
}
pub fn rich(node: &Node, limits: &Limits) -> Result<String> {
    let mut result = String::new();
    for child in &node.children {
        if child.is(MAIN, "t") {
            result.push_str(&child.text);
        }
        if child.is(MAIN, "r") {
            for t in child.named(MAIN, "t") {
                result.push_str(&t.text);
            }
        }
    }
    decode(&result, limits)
}
fn numeric(text: &str) -> bool {
    let text = text.strip_prefix(['+', '-']).unwrap_or(text);
    let (mantissa, exponent) = text
        .split_once(['e', 'E'])
        .map_or((text, None), |(a, b)| (a, Some(b)));
    if let Some(e) = exponent {
        let digits = e.strip_prefix(['+', '-']).unwrap_or(e);
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
    }
    let (left, right) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    (!left.is_empty() || !right.is_empty())
        && left
            .bytes()
            .chain(right.bytes())
            .all(|b| b.is_ascii_digit())
}
pub fn cell(
    node: &Node,
    (row, col): (u32, u32),
    address: String,
    strings: &[String],
    format_count: usize,
    limits: &Limits,
    expanded_bytes: &mut u64,
) -> Result<Option<Value>> {
    let style = uint(Some(node.attr("s").unwrap_or("0")))?;
    if style >= format_count.max(1) as u64 {
        return Err(invalid("셀 서식 인덱스가 범위를 벗어납니다"));
    }
    let t = node.attr("t").unwrap_or("n");
    let name = match t {
        "n" => "NUMBER",
        "s" | "str" | "inlineStr" => "STRING",
        "b" => "BOOL",
        "e" => "ERROR",
        "d" => "DATE",
        _ => return Err(invalid("셀 형식이 올바르지 않습니다")),
    };
    let f = node.child("f");
    let formula = f.map(|n| &n.text);
    let mut si = None;
    let kind = match f.map(|n| n.attr("t").unwrap_or("normal")) {
        None => None,
        Some("normal") => Some("NORMAL"),
        Some("array") => Some("ARRAY"),
        Some("dataTable") => Some("DATA_TABLE"),
        Some("shared") => {
            si = Some(integer(f.and_then(|n| n.attr("si")))?);
            Some("SHARED")
        }
        _ => return Err(invalid("수식 종류가 올바르지 않습니다")),
    };
    let mut value = Value::Null;
    if t == "inlineStr" {
        if let Some(inline) = node.child("is") {
            value = Value::String(rich(inline, limits)?);
        }
    } else if let Some(text) = node
        .child("v")
        .map(|v| v.text.as_str())
        .filter(|v| !v.is_empty() || t == "str")
    {
        value = match t {
            "n" if !numeric(text) => return Err(invalid("숫자 셀의 원문이 올바르지 않습니다")),
            "s" => {
                let text = strings
                    .get(usize::try_from(uint(Some(text))?).unwrap_or(usize::MAX))
                    .ok_or_else(|| invalid("공유 문자열 인덱스가 범위를 벗어납니다"))?;
                *expanded_bytes = expanded_bytes.saturating_add(text.len() as u64);
                if *expanded_bytes > limits.total_bytes {
                    return Err(limit("공유 문자열 확장 바이트 수 상한을 넘었습니다"));
                }
                Value::String(text.clone())
            }
            "b" => Value::Bool(match text {
                "0" => false,
                "1" => true,
                _ => return Err(invalid("참·거짓 셀 값이 올바르지 않습니다")),
            }),
            "str" => Value::String(decode(text, limits)?),
            _ => Value::String(text.into()),
        };
    }
    if value.is_null() && formula.is_none() {
        return Ok(None);
    }
    Ok(Some(
        json!({"ref":address,"row":row,"column":col,"type":name,"value":value,"formula":formula,
        "formula_kind":kind,"shared_index":si,"cached":!value.is_null(),"style":style}),
    ))
}
