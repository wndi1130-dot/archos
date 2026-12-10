//! 읽기 보고와 인자의 형상 검사. 파이썬 `_sheet_input`·`_intervals`·`_given_mapping`·`_given_header`.
//!
//! 검사 차례와 오류 글은 참조 코드와 같다(여러 곳이 틀렸을 때 어느 오류가 먼저 나는지도 같다).

use crate::model::{MAX_COLUMN, MAX_ROW, READ_FORMAT, Role, RoleMap, SheetError, require};
use crate::scan::{Scan, column_letters, row_number};
use serde_json::Value;
use std::collections::BTreeMap;

/// 읽기 보고의 칸 종류.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CellType {
    String,
    Number,
    Bool,
    Error,
    Date,
}

/// 칸의 저장 값. 글·숫자·오류·날짜는 글로, 참거짓은 불 값으로 온다.
#[derive(Clone, Copy, Debug)]
pub(crate) enum CellValue<'a> {
    None,
    Text(&'a str),
    Bool(bool),
}

/// 읽기 보고의 칸 하나.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Cell<'a> {
    pub(crate) kind: CellType,
    pub(crate) value: CellValue<'a>,
    pub(crate) formula: Option<&'a str>,
}

impl<'a> Cell<'a> {
    /// 파이썬 `_raw(cell)`: 값 없음은 빈 글, 참거짓은 `TRUE`·`FALSE`.
    pub(crate) fn raw(&self) -> &'a str {
        match self.value {
            CellValue::None => "",
            CellValue::Text(text) => text,
            CellValue::Bool(true) => "TRUE",
            CellValue::Bool(false) => "FALSE",
        }
    }

    /// 값이 있는가(`cell['value'] is not None`).
    pub(crate) fn has_value(&self) -> bool {
        !matches!(self.value, CellValue::None)
    }
}

/// 파이썬 `_raw(cells.get(c))`: 칸이 없어도 빈 글.
pub(crate) fn raw_of<'a>(cell: Option<&Cell<'a>>) -> &'a str {
    cell.map_or("", Cell::raw)
}

/// 행 번호 → 열 번호 → 칸.
pub(crate) type Grid<'a> = BTreeMap<u32, BTreeMap<u32, Cell<'a>>>;

/// 병합·숨김 구간.
#[derive(Debug, Default)]
pub(crate) struct Ranges {
    /// 병합 구간 `(첫 행, 끝 행, 첫 열, 끝 열)`.
    pub(crate) merged: Vec<(u32, u32, u32, u32)>,
    /// 숨긴 행 구간.
    pub(crate) hidden_rows: Vec<(u32, u32)>,
    /// 숨긴 열 구간.
    pub(crate) hidden_columns: Vec<(u32, u32)>,
}

/// 파이썬 `type(v) is int`인 JSON 값. 불 값과 실수는 정수가 아니다.
/// (64비트를 넘는 정수와 `-0`은 JSON 읽기에서 실수가 되므로 여기서도 정수가 아니다.)
pub(crate) fn as_int(value: &Value) -> Option<i128> {
    let number = value.as_number()?;
    if let Some(v) = number.as_i64() {
        Some(i128::from(v))
    } else {
        number.as_u64().map(i128::from)
    }
}

/// `min <= value <= max`인 정수면 돌려준다.
pub(crate) fn int_between(value: &Value, min: u32, max: u32) -> Option<u32> {
    let number = as_int(value)?;
    u32::try_from(number)
        .ok()
        .filter(|v| (min..=max).contains(v))
}

/// 파이썬 `_column(raw)`: 열 글자를 번호로.
pub(crate) fn column_number(raw: &Value) -> Result<u32, SheetError> {
    let text = raw
        .as_str()
        .filter(|t| (1..=3).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_uppercase()));
    let text = text.ok_or(SheetError::invalid("invalid column"))?;
    let number = letters_to_number(text);
    require(number <= MAX_COLUMN, "column outside bounds")?;
    Ok(number)
}

/// 대문자 열 글자(검사된 것)를 번호로.
pub(crate) fn letters_to_number(text: &str) -> u32 {
    text.bytes()
        .fold(0u32, |number, b| number * 26 + u32::from(b - b'A') + 1)
}

/// 파이썬 `_letters(number)`: 열 번호를 글자로.
pub(crate) fn letters(mut number: u32) -> String {
    let mut out = Vec::new();
    while number > 0 {
        let rest = (number - 1) % 26;
        number = (number - 1) / 26;
        out.push(char::from(b'A' + u8::try_from(rest).unwrap_or(0)));
    }
    out.iter().rev().collect()
}

fn merged_range(text: &str) -> Result<(u32, u32, u32, u32), SheetError> {
    let invalid = || SheetError::invalid("invalid range");
    let mut scan = Scan::new(text);
    let left = column_letters(&mut scan).ok_or_else(invalid)?;
    let top = row_number(&mut scan).ok_or_else(invalid)?;
    require(scan.eat(":"), "invalid range")?;
    let right = column_letters(&mut scan).ok_or_else(invalid)?;
    let bottom = row_number(&mut scan).ok_or_else(invalid)?;
    require(scan.done(), "invalid range")?;
    let c1 = letters_to_number(left);
    require(c1 <= MAX_COLUMN, "column outside bounds")?;
    let c2 = letters_to_number(right);
    require(c2 <= MAX_COLUMN, "column outside bounds")?;
    require(
        c1 <= c2 && top <= bottom && bottom <= MAX_ROW,
        "range outside bounds",
    )?;
    Ok((top, bottom, c1, c2))
}

fn row_range(text: &str) -> Result<(u32, u32), SheetError> {
    let invalid = || SheetError::invalid("invalid range");
    let mut scan = Scan::new(text);
    let start = row_number(&mut scan).ok_or_else(invalid)?;
    require(scan.eat(":"), "invalid range")?;
    let end = row_number(&mut scan).ok_or_else(invalid)?;
    require(scan.done(), "invalid range")?;
    require(start <= end && end <= MAX_ROW, "range outside bounds")?;
    Ok((start, end))
}

fn column_range(text: &str) -> Result<(u32, u32), SheetError> {
    let invalid = || SheetError::invalid("invalid range");
    let mut scan = Scan::new(text);
    let left = column_letters(&mut scan).ok_or_else(invalid)?;
    require(scan.eat(":"), "invalid range")?;
    let right = column_letters(&mut scan).ok_or_else(invalid)?;
    require(scan.done(), "invalid range")?;
    let start = letters_to_number(left);
    require(start <= MAX_COLUMN, "column outside bounds")?;
    let end = letters_to_number(right);
    require(end <= MAX_COLUMN, "column outside bounds")?;
    require(start <= end, "range outside bounds")?;
    Ok((start, end))
}

/// 파이썬 `_intervals(raw, kind)`: 구간 글 목록을 읽는다.
fn intervals<T>(
    raw: Option<&Value>,
    parse: impl Fn(&str) -> Result<T, SheetError>,
) -> Result<Vec<T>, SheetError> {
    let list = raw
        .and_then(Value::as_array)
        .ok_or(SheetError::invalid("range list required"))?;
    let mut result = Vec::with_capacity(list.len());
    for value in list {
        let text = value
            .as_str()
            .ok_or(SheetError::invalid("range text required"))?;
        result.push(parse(text)?);
    }
    Ok(result)
}

fn cell_type(value: &Value) -> Option<CellType> {
    match value.as_str()? {
        "STRING" => Some(CellType::String),
        "NUMBER" => Some(CellType::Number),
        "BOOL" => Some(CellType::Bool),
        "ERROR" => Some(CellType::Error),
        "DATE" => Some(CellType::Date),
        _ => None,
    }
}

/// 파이썬 `_sheet_input(report, sheet)`: 이름이 같은 첫 워크시트의 칸과 구간을 읽는다.
pub(crate) fn sheet_input<'a>(
    report: &'a Value,
    sheet: &Value,
) -> Result<(Grid<'a>, Ranges), SheetError> {
    let sheets = report
        .as_object()
        .filter(|map| map.get("format").and_then(Value::as_str) == Some(READ_FORMAT))
        .and_then(|map| map.get("sheets"))
        .and_then(Value::as_array)
        .filter(|_| sheet.is_string())
        .ok_or(SheetError::invalid("invalid read report"))?;
    let mut chosen = None;
    for entry in sheets {
        let entry = entry
            .as_object()
            .ok_or(SheetError::invalid("invalid sheet entry"))?;
        if chosen.is_none() && entry.get("name") == Some(sheet) {
            chosen = Some(entry);
        }
    }
    let chosen = chosen
        .filter(|entry| entry.get("kind").and_then(Value::as_str) == Some("WORKSHEET"))
        .ok_or(SheetError::not_found("worksheet not found"))?;
    let cells = chosen
        .get("cells")
        .and_then(Value::as_array)
        .ok_or(SheetError::invalid("cell list required"))?;

    let mut grid: Grid<'a> = BTreeMap::new();
    for cell in cells {
        let fields = cell
            .as_object()
            .ok_or(SheetError::invalid("invalid cell fields"))?;
        let field = |key: &str| {
            fields
                .get(key)
                .ok_or(SheetError::invalid("invalid cell fields"))
        };
        let (row, column, kind, value, formula) = (
            field("row")?,
            field("column")?,
            field("type")?,
            field("value")?,
            field("formula")?,
        );
        let position = int_between(row, 1, MAX_ROW).zip(int_between(column, 1, MAX_COLUMN));
        let (row, column) = position.ok_or(SheetError::invalid("invalid cell position"))?;
        let kind = cell_type(kind).ok_or(SheetError::invalid("invalid cell type"))?;
        let value = match (value, kind) {
            (Value::Null, _) => CellValue::None,
            (Value::Bool(flag), CellType::Bool) => CellValue::Bool(*flag),
            (Value::String(text), kind) if kind != CellType::Bool => CellValue::Text(text),
            _ => return Err(SheetError::invalid("invalid cell value")),
        };
        let formula = match formula {
            Value::Null => None,
            Value::String(text) => Some(text.as_str()),
            _ => return Err(SheetError::invalid("invalid cell formula")),
        };
        let line = grid.entry(row).or_default();
        require(!line.contains_key(&column), "duplicate cell")?;
        line.insert(
            column,
            Cell {
                kind,
                value,
                formula,
            },
        );
    }
    let ranges = Ranges {
        merged: intervals(chosen.get("merged"), merged_range)?,
        hidden_rows: intervals(chosen.get("hidden_rows"), row_range)?,
        hidden_columns: intervals(chosen.get("hidden_columns"), column_range)?,
    };
    Ok((grid, ranges))
}

/// 파이썬 `_given_mapping(mapping)`: 사람이 준 열 짝을 검사한다. 없으면(`null`) `None`.
pub(crate) fn given_mapping(
    mapping: &Value,
) -> Result<Option<RoleMap<Option<String>>>, SheetError> {
    if mapping.is_null() {
        return Ok(None);
    }
    let map = mapping
        .as_object()
        .filter(|map| map.keys().all(|key| Role::from_name(key).is_some()))
        .ok_or(SheetError::invalid("invalid mapping roles"))?;
    let mut result: RoleMap<Option<String>> = RoleMap::default();
    let mut used: Vec<&str> = Vec::new();
    for role in Role::ALL {
        let value = map.get(role.as_str()).filter(|value| !value.is_null());
        if let Some(value) = value {
            column_number(value)?;
            // column_number가 글임을 확인했다.
            let text = value.as_str().unwrap_or_default();
            require(!used.contains(&text), "duplicate mapped column")?;
            used.push(text);
            result[role] = Some(text.to_owned());
        }
    }
    require(
        Role::REQUIRED.iter().all(|role| result[*role].is_some()),
        "missing required mapping",
    )?;
    Ok(Some(result))
}

/// 파이썬 `_given_header(header_rows)`: 사람이 준 머리글 행을 검사한다. 없으면(`null`) `None`.
pub(crate) fn given_header(header_rows: &Value) -> Result<Option<[u32; 2]>, SheetError> {
    if header_rows.is_null() {
        return Ok(None);
    }
    let pair = header_rows
        .as_array()
        .filter(|list| list.len() == 2)
        .and_then(|list| as_int(&list[0]).zip(as_int(&list[1])))
        .ok_or(SheetError::invalid("invalid header rows"))?;
    let (first, last) = pair;
    require(
        1 <= first && first <= last && last <= first + 1 && last <= i128::from(MAX_ROW),
        "invalid header bounds",
    )?;
    let narrow = |value: i128| {
        u32::try_from(value).map_err(|_| SheetError::invalid("invalid header bounds"))
    };
    Ok(Some([narrow(first)?, narrow(last)?]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn letters_round_trip() {
        for (number, text) in [
            (1, "A"),
            (26, "Z"),
            (27, "AA"),
            (702, "ZZ"),
            (703, "AAA"),
            (16_384, "XFD"),
        ] {
            assert_eq!(letters(number), text);
            assert_eq!(column_number(&json!(text)).unwrap(), number);
        }
        assert_eq!(
            column_number(&json!("XFE")).unwrap_err().message,
            "column outside bounds"
        );
        for bad in [
            json!("a"),
            json!(""),
            json!("ABCD"),
            json!(1),
            json!(null),
            json!("A1"),
        ] {
            assert_eq!(column_number(&bad).unwrap_err().message, "invalid column");
        }
    }

    #[test]
    fn range_shapes_and_bounds() {
        assert_eq!(merged_range("B2:D3").unwrap(), (2, 3, 2, 4));
        assert_eq!(merged_range("B2:D03").unwrap_err().message, "invalid range");
        assert_eq!(merged_range("B2").unwrap_err().message, "invalid range");
        assert_eq!(
            merged_range("XFE1:XFE2").unwrap_err().message,
            "column outside bounds"
        );
        assert_eq!(
            merged_range("D2:B3").unwrap_err().message,
            "range outside bounds"
        );
        assert_eq!(
            merged_range("A1:A1048577").unwrap_err().message,
            "range outside bounds"
        );
        assert_eq!(
            merged_range("A12345678:A2").unwrap_err().message,
            "invalid range"
        );
        assert_eq!(row_range("3:5").unwrap(), (3, 5));
        assert_eq!(
            row_range("5:3").unwrap_err().message,
            "range outside bounds"
        );
        assert_eq!(row_range("0:3").unwrap_err().message, "invalid range");
        assert_eq!(column_range("B:D").unwrap(), (2, 4));
        assert_eq!(
            column_range("D:B").unwrap_err().message,
            "range outside bounds"
        );
        assert_eq!(
            column_range("B:XFE").unwrap_err().message,
            "column outside bounds"
        );
    }

    #[test]
    fn header_rows_argument() {
        assert_eq!(given_header(&json!(null)).unwrap(), None);
        assert_eq!(given_header(&json!([3, 4])).unwrap(), Some([3, 4]));
        assert_eq!(given_header(&json!([3, 3])).unwrap(), Some([3, 3]));
        for bad in [
            json!([3]),
            json!([3, 4, 5]),
            json!("34"),
            json!([3.0, 4]),
            json!([true, 1]),
            json!({"a": 1}),
        ] {
            assert_eq!(
                given_header(&bad).unwrap_err().message,
                "invalid header rows"
            );
        }
        for bad in [
            json!([0, 1]),
            json!([4, 3]),
            json!([3, 5]),
            json!([1_048_576, 1_048_577]),
            json!([-1, 0]),
        ] {
            assert_eq!(
                given_header(&bad).unwrap_err().message,
                "invalid header bounds"
            );
        }
    }

    #[test]
    fn mapping_argument() {
        assert_eq!(given_mapping(&json!(null)).unwrap(), None);
        let given =
            given_mapping(&json!({"NAME": "A", "UNIT": "C", "QUANTITY": "D", "NOTE": null}))
                .unwrap()
                .unwrap();
        assert_eq!(given[Role::Name].as_deref(), Some("A"));
        assert_eq!(given[Role::Note], None);
        let message = |value: Value| given_mapping(&value).unwrap_err().message;
        assert_eq!(message(json!(["A"])), "invalid mapping roles");
        assert_eq!(message(json!({"NAMES": "A"})), "invalid mapping roles");
        assert_eq!(
            message(json!({"NAME": "a", "UNIT": "C", "QUANTITY": "D"})),
            "invalid column"
        );
        assert_eq!(
            message(json!({"NAME": 1, "UNIT": "C", "QUANTITY": "D"})),
            "invalid column"
        );
        assert_eq!(
            message(json!({"NAME": "A", "UNIT": "A", "QUANTITY": "D"})),
            "duplicate mapped column"
        );
        assert_eq!(
            message(json!({"NAME": "A", "UNIT": "C"})),
            "missing required mapping"
        );
        assert_eq!(
            message(json!({"NAME": "XFE", "UNIT": "C", "QUANTITY": "D"})),
            "column outside bounds"
        );
    }
}
