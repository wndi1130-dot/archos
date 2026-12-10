//! 해석 결과를 장부 줄로. 파이썬 `_parsed_shape`·`_row_shape`·`ledger_lines`.
//!
//! 해석 결과는 저장됐다가 다시 들어올 수 있으므로(사람이 고쳤거나 변조됐을 수 있다) JSON 값으로 받아
//! 계약의 모든 칸을 다시 검사한다. 검사 차례와 오류 글은 참조 코드와 같다.

use crate::analyze::is_rounding_candidate;
use crate::input::{column_number, given_header, given_mapping, int_between};
use crate::model::{
    Codes, Declared, FINDING_KINDS_BEFORE_FLAGS, Flag, LedgerLine, LineRatio, MAX_LINES, MAX_PATH,
    MAX_ROW, PriceBasis, Role, RowKind, SheetError, Source, UnitPrice, VERSION, require,
};
use crate::num::decimal_text;
use crate::scan::{
    Scan, column_letters, is_canonical_number, is_code, is_control, is_lower_hex,
    is_positive_integer, row_number,
};
use pydecimal::Decimal;
use serde_json::{Map, Value};
use std::collections::HashMap;

type Object = Map<String, Value>;

/// 파이썬 `_fields(value, keys)`: 키가 정확히 `keys`인 dict.
fn fields<'a>(value: &'a Value, keys: &[&str]) -> Result<&'a Object, SheetError> {
    value
        .as_object()
        .filter(|map| map.len() == keys.len() && keys.iter().all(|key| map.contains_key(*key)))
        .ok_or(SheetError::invalid("invalid record fields"))
}

/// 키가 있는 것이 확인된 dict에서 값을 꺼낸다(없으면 `null`로 본다).
fn at<'a>(map: &'a Object, key: &str) -> &'a Value {
    map.get(key).unwrap_or(&Value::Null)
}

/// 파이썬 `_integer(value, minimum, maximum)`.
fn integer(value: &Value, minimum: u32, maximum: u32) -> Result<u32, SheetError> {
    int_between(value, minimum, maximum).ok_or(SheetError::invalid("integer outside bounds"))
}

/// 파이썬 `_text_shape(value, minimum, maximum, multiline=...)`.
fn text_shape(
    value: &Value,
    minimum: usize,
    maximum: usize,
    multiline: bool,
) -> Result<&str, SheetError> {
    let text = value
        .as_str()
        .filter(|text| (minimum..=maximum).contains(&pytext::char_len(text)))
        .ok_or(SheetError::invalid("invalid text length"))?;
    let canonical = pytext::nfc(text) == text
        && !text.chars().any(is_control)
        && (multiline || !text.contains('\n'));
    require(canonical, "invalid canonical text")?;
    Ok(text)
}

/// 파이썬 `_number_shape(value, bounded=...)`: `null`이거나 정규 10진 글.
fn number_shape(value: &Value, bounded: bool) -> Result<Option<&str>, SheetError> {
    if value.is_null() {
        return Ok(None);
    }
    let text = value
        .as_str()
        .filter(|text| is_canonical_number(text))
        .ok_or(SheetError::invalid("invalid canonical number"))?;
    let number = Decimal::parse(text).map_err(|_| SheetError::invalid("invalid decimal text"))?;
    require(decimal_text(&number) == text, "noncanonical decimal text")?;
    if bounded {
        require(
            number.abs() < Decimal::power_of_ten(15) && number.exponent() >= -12,
            "decimal outside input bounds",
        )?;
    }
    Ok(Some(text))
}

/// 줄 키 꼴 `L[0-9a-f]{24}(?:\.[1-9][0-9]*)?`이고 64자 이하인가.
fn is_line_key(text: &str) -> bool {
    let Some(rest) = text.strip_prefix('L') else {
        return false;
    };
    let Some((hash, suffix)) = rest.split_at_checked(24) else {
        return false;
    };
    let suffix_ok = suffix.is_empty() || suffix.strip_prefix('.').is_some_and(is_positive_integer);
    is_lower_hex(hash, 24) && suffix_ok && text.len() <= 64
}

/// 찾은 점의 참조 꼴 `(?:[A-Z]{1,3}:[A-Z]{1,3}|[1-9][0-9]{0,6}:[1-9][0-9]{0,6})?`.
fn is_finding_ref(text: &str) -> bool {
    if text.is_empty() {
        return true;
    }
    let columns = {
        let mut scan = Scan::new(text);
        column_letters(&mut scan).is_some()
            && scan.eat(":")
            && column_letters(&mut scan).is_some()
            && scan.done()
    };
    let rows = {
        let mut scan = Scan::new(text);
        row_number(&mut scan).is_some()
            && scan.eat(":")
            && row_number(&mut scan).is_some()
            && scan.done()
    };
    columns || rows
}

const ROW_KEYS: [&str; 9] = [
    "row",
    "kind",
    "level",
    "title",
    "path",
    "values",
    "price_basis",
    "line_key",
    "flags",
];

/// 검사를 마친 줄에서 장부 줄을 만드는 데 필요한 것.
struct CheckedRow<'a> {
    row: u32,
    kind: RowKind,
    fields: &'a Object,
    values: &'a Object,
    flags: Vec<Flag>,
    ratio: Option<CheckedRatio<'a>>,
}

struct CheckedRatio<'a> {
    component: &'a str,
    base_component: &'a str,
    rate: &'a str,
    base_rows: Vec<u32>,
}

/// 파이썬 `_row_shape(row)`.
fn row_shape(row: &Value) -> Result<CheckedRow<'_>, SheetError> {
    let map = row
        .as_object()
        .filter(|map| {
            let extra = usize::from(map.contains_key("ratio"));
            map.len() == ROW_KEYS.len() + extra && ROW_KEYS.iter().all(|key| map.contains_key(*key))
        })
        .ok_or(SheetError::invalid("invalid row fields"))?;
    let number = integer(at(map, "row"), 1, MAX_ROW)?;
    let kind = at(map, "kind")
        .as_str()
        .and_then(RowKind::from_name)
        .ok_or(SheetError::invalid("invalid row kind"))?;
    let path = at(map, "path")
        .as_array()
        .filter(|path| path.len() <= MAX_PATH)
        .ok_or(SheetError::invalid("invalid row path"))?;
    for title in path {
        text_shape(title, 1, 200, false)?;
    }
    let role_names: Vec<&str> = Role::ALL.iter().map(|role| role.as_str()).collect();
    let values = fields(at(map, "values"), &role_names)?;
    // 받은 차례대로 검사한다(두 칸이 틀렸을 때 어느 오류가 나는지가 차례에 달렸다).
    for (name, value) in values {
        match Role::from_name(name).and_then(Role::text_limit) {
            None => {
                number_shape(value, true)?;
            }
            Some(limit) if !value.is_null() => {
                let multiline = Role::from_name(name).is_some_and(Role::is_multiline);
                text_shape(value, 1, limit, multiline)?;
            }
            Some(_) => {}
        }
    }
    let flags: Option<Vec<Flag>> = at(map, "flags").as_array().and_then(|list| {
        list.iter()
            .map(|flag| flag.as_str().and_then(Flag::from_name))
            .collect()
    });
    let flags = flags.filter(|flags| flags.windows(2).all(|pair| pair[0] < pair[1]));
    let flags = flags.ok_or(SheetError::invalid("invalid row flags"))?;
    if kind == RowKind::Heading {
        integer(at(map, "level"), 1, MAX_ROW)?;
        text_shape(at(map, "title"), 1, 200, false)?;
    } else {
        require(
            at(map, "level").is_null() && at(map, "title").is_null(),
            "unexpected heading metadata",
        )?;
    }
    if kind == RowKind::Item {
        require(
            at(map, "line_key").as_str().is_some_and(is_line_key),
            "invalid line key",
        )?;
        let basis = at(map, "price_basis")
            .as_str()
            .and_then(PriceBasis::from_name);
        require(basis.is_some(), "invalid price basis")?;
        require(
            !at(values, "NAME").is_null() && !at(values, "QUANTITY").is_null(),
            "invalid item values",
        )?;
    } else {
        require(
            at(map, "line_key").is_null() && at(map, "price_basis").is_null(),
            "unexpected item metadata",
        )?;
    }
    let mut ratio = None;
    if let Some(value) = map.get("ratio") {
        require(kind == RowKind::Item, "ratio requires an item row")?;
        let fields = fields(value, &["component", "base_component", "rate", "base_rows"])?;
        let component = at(fields, "component")
            .as_str()
            .filter(|c| ["material", "labor", "expense"].contains(c));
        let base_component = at(fields, "base_component")
            .as_str()
            .filter(|c| ["material", "labor", "expense", "total"].contains(c));
        let (Some(component), Some(base_component)) = (component, base_component) else {
            return Err(SheetError::invalid("invalid ratio components"));
        };
        require(at(fields, "rate").is_string(), "invalid ratio rate")?;
        let rate = number_shape(at(fields, "rate"), true)?.unwrap_or_default();
        let value =
            Decimal::parse(rate).map_err(|_| SheetError::invalid("invalid decimal text"))?;
        require(
            value > Decimal::zero() && value <= Decimal::from_u64(1),
            "ratio rate outside bounds",
        )?;
        let bases = at(fields, "base_rows")
            .as_array()
            .filter(|bases| (1..=MAX_LINES).contains(&bases.len()))
            .ok_or(SheetError::invalid("invalid ratio base rows"))?;
        let mut base_rows = Vec::with_capacity(bases.len());
        let mut previous = 0;
        for base in bases {
            let base = integer(base, 1, MAX_ROW)?;
            require(
                previous < base && base != number,
                "invalid ratio base ordering",
            )?;
            previous = base;
            base_rows.push(base);
        }
        ratio = Some(CheckedRatio {
            component,
            base_component,
            rate,
            base_rows,
        });
    }
    Ok(CheckedRow {
        row: number,
        kind,
        fields: map,
        values,
        flags,
        ratio,
    })
}

const PARSED_KEYS: [&str; 13] = [
    "format",
    "status",
    "sheet",
    "header_rows",
    "header_source",
    "mapping",
    "mapping_source",
    "columns",
    "rows",
    "checks",
    "rounding",
    "totals",
    "findings",
];

/// 파이썬 `_parsed_shape(parsed)`: 해석 결과 전체의 형상을 검사하고 줄들을 돌려준다.
fn parsed_shape(parsed: &Value) -> Result<(&str, Vec<CheckedRow<'_>>), SheetError> {
    let map = fields(parsed, &PARSED_KEYS)?;
    let is = |key: &str, wanted: &[&str]| {
        at(map, key)
            .as_str()
            .is_some_and(|text| wanted.contains(&text))
    };
    require(
        is("format", &[VERSION]) && is("status", &["PARSED"]),
        "parsed sheet required",
    )?;
    let sheet = text_shape(at(map, "sheet"), 1, 100, false)?;
    let header_rows = at(map, "header_rows");
    // 목록이 아니면 머리글이 없는 것이다. 목록이면 인자와 같은 검사를 거친다(그 오류가 먼저 난다).
    let header_ok = header_rows.is_array() && given_header(header_rows)?.is_some();
    require(header_ok, "parsed header required")?;
    require(
        is("header_source", &["GIVEN", "FOUND"]) && is("mapping_source", &["GIVEN", "PROPOSED"]),
        "invalid mapping source",
    )?;
    let role_names: Vec<&str> = Role::ALL.iter().map(|role| role.as_str()).collect();
    fields(at(map, "mapping"), &role_names)?;
    given_mapping(at(map, "mapping"))?;
    let lists = (
        at(map, "columns").as_array(),
        at(map, "rows").as_array(),
        at(map, "checks").as_array(),
        at(map, "findings").as_array(),
    );
    let (Some(columns), Some(rows), Some(checks), Some(findings)) = lists else {
        return Err(SheetError::invalid("invalid result lists"));
    };
    for column in columns {
        let column = fields(column, &["column", "header", "guess", "role"])?;
        column_number(at(column, "column"))?;
        let role_or_null = |key: &str| {
            at(column, key).is_null()
                || at(column, key).as_str().and_then(Role::from_name).is_some()
        };
        require(
            at(column, "header").is_string() && role_or_null("guess") && role_or_null("role"),
            "invalid column metadata",
        )?;
    }
    let mut checked = Vec::with_capacity(rows.len());
    let mut count = 0usize;
    for row in rows {
        let row = row_shape(row)?;
        if row.kind == RowKind::Item {
            count += 1;
            if count > MAX_LINES {
                return Err(SheetError::limit("too many ledger lines"));
            }
        }
        checked.push(row);
    }
    // 같은 행 번호가 두 번 나오면 뒤의 줄이 남는다(파이썬 dict 덮어쓰기).
    let indexed: HashMap<u32, &CheckedRow<'_>> = checked.iter().map(|row| (row.row, row)).collect();
    for row in &checked {
        if let Some(ratio) = &row.ratio {
            let ordinary = |number: &u32| {
                indexed
                    .get(number)
                    .is_some_and(|base| base.kind == RowKind::Item && base.ratio.is_none())
            };
            require(
                ratio.base_rows.iter().all(ordinary),
                "ratio bases must be ordinary item rows",
            )?;
        }
    }
    for check in checks {
        let check = fields(
            check,
            &[
                "row",
                "kind",
                "scope",
                "role",
                "declared",
                "expected",
                "difference",
            ],
        )?;
        integer(at(check, "row"), 1, MAX_ROW)?;
        if !at(check, "scope").is_null() {
            integer(at(check, "scope"), 1, MAX_ROW)?;
        }
        let kind_ok = at(check, "kind")
            .as_str()
            .is_some_and(|kind| kind == "SUBTOTAL" || kind == "TOTAL");
        let role_ok = at(check, "role")
            .as_str()
            .and_then(Role::from_name)
            .is_some_and(|role| Role::AMOUNTS.contains(&role));
        require(kind_ok && role_ok, "invalid check metadata")?;
        for key in ["declared", "expected", "difference"] {
            require(!at(check, key).is_null(), "check number required")?;
            number_shape(at(check, key), false)?;
        }
    }
    let rounding = fields(at(map, "rounding"), &["policy", "samples", "explained"])?;
    let samples = integer(at(rounding, "samples"), 0, 3_145_728)?;
    integer(at(rounding, "explained"), 0, samples)?;
    if !at(rounding, "policy").is_null() {
        let policy = fields(
            at(rounding, "policy"),
            &["rounding", "quantum", "total_basis"],
        )?;
        let quantum = at(policy, "quantum");
        let candidate = at(policy, "rounding")
            .as_str()
            .filter(|_| quantum.is_null() || quantum.is_string())
            .is_some_and(|rounding| is_rounding_candidate(rounding, quantum.as_str()));
        let basis = at(policy, "total_basis").as_str().is_some_and(|basis| {
            basis == "SUM_OF_COMPONENTS" || basis == "QUANTITY_TIMES_TOTAL_PRICE"
        });
        require(candidate && basis, "invalid rounding policy")?;
    }
    let totals = fields(
        at(map, "totals"),
        &["declared_total", "recomputed_total", "difference"],
    )?;
    for (_, number) in totals {
        number_shape(number, false)?;
    }
    for finding in findings {
        let finding = fields(finding, &["kind", "ref", "detail"])?;
        let kind_ok = at(finding, "kind").as_str().is_some_and(|kind| {
            FINDING_KINDS_BEFORE_FLAGS.contains(&kind) || Flag::from_name(kind).is_some()
        });
        let ref_ok = at(finding, "ref").as_str().is_some_and(is_finding_ref);
        let detail_ok = at(finding, "detail")
            .as_str()
            .is_some_and(is_positive_integer);
        require(kind_ok && ref_ok && detail_ok, "invalid finding")?;
    }
    Ok((sheet, checked))
}

fn text_of(values: &Object, role: Role) -> Option<String> {
    at(values, role.as_str()).as_str().map(str::to_owned)
}

/// 파이썬 `ledger_lines(parsed, import_source=...)`: 해석된 ITEM을 파일의 선언 금액을 보존하는 장부 줄로 만든다.
///
/// # Errors
/// `import_source`가 소문자 16진 64자리가 아니거나 `parsed`가 계약의 꼴이 아니면 `INVALID`,
/// ITEM이 20,000줄을 넘으면 `LIMIT`.
pub fn ledger_lines(parsed: &Value, import_source: &Value) -> Result<Vec<LedgerLine>, SheetError> {
    let import_source = import_source
        .as_str()
        .filter(|text| is_lower_hex(text, 64))
        .ok_or(SheetError::invalid("invalid import source ID"))?;
    let (sheet, rows) = parsed_shape(parsed)?;
    let indexed: HashMap<u32, &CheckedRow<'_>> = rows.iter().map(|row| (row.row, row)).collect();
    let line_key_of = |row: &CheckedRow<'_>| {
        at(row.fields, "line_key")
            .as_str()
            .unwrap_or_default()
            .to_owned()
    };
    let mut result = Vec::new();
    for row in rows.iter().filter(|row| row.kind == RowKind::Item) {
        let values = row.values;
        let ratio_component = row.ratio.as_ref().map(|ratio| ratio.component);
        let price = |component: &str, role: Role| {
            if ratio_component == Some(component) {
                None
            } else {
                text_of(values, role)
            }
        };
        let amounts = [
            Role::MaterialAmount,
            Role::LaborAmount,
            Role::ExpenseAmount,
            Role::TotalAmount,
        ];
        let declared = amounts
            .iter()
            .any(|role| !at(values, role.as_str()).is_null())
            .then(|| Declared {
                material: text_of(values, Role::MaterialAmount),
                labor: text_of(values, Role::LaborAmount),
                expense: text_of(values, Role::ExpenseAmount),
                total: text_of(values, Role::TotalAmount),
            });
        let path = at(row.fields, "path").as_array().map(|path| {
            path.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        });
        let ratio = row.ratio.as_ref().map(|ratio| {
            let mut base_keys: Vec<String> = ratio
                .base_rows
                .iter()
                .filter_map(|number| indexed.get(number))
                .map(|base| line_key_of(base))
                .collect();
            base_keys.sort();
            LineRatio {
                component: ratio.component.to_owned(),
                base_component: ratio.base_component.to_owned(),
                rate: ratio.rate.to_owned(),
                base_keys,
            }
        });
        result.push(LedgerLine {
            line_key: line_key_of(row),
            path: path.unwrap_or_default(),
            name: text_of(values, Role::Name).unwrap_or_default(),
            spec: text_of(values, Role::Spec).unwrap_or_default(),
            unit: text_of(values, Role::Unit).unwrap_or_default(),
            quantity: text_of(values, Role::Quantity).unwrap_or_default(),
            unit_price: UnitPrice {
                material: price("material", Role::MaterialPrice),
                labor: price("labor", Role::LaborPrice),
                expense: price("expense", Role::ExpensePrice),
            },
            price_basis: at(row.fields, "price_basis")
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            note: text_of(values, Role::Note).unwrap_or_default(),
            codes: Codes {
                code: text_of(values, Role::Code).filter(|code| is_code(code)),
                supply: row.flags.contains(&Flag::OwnerSupply).then_some("owner"),
                priced: row
                    .flags
                    .contains(&Flag::PricedElsewhere)
                    .then_some("elsewhere"),
                ratio: row
                    .flags
                    .contains(&Flag::RatioUnlinked)
                    .then_some("unlinked"),
            },
            declared,
            source: Source {
                import_source: import_source.to_owned(),
                sheet: sheet.to_owned(),
                row: row.row,
            },
            ratio,
        });
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn line_key_shape() {
        let hash = "0123456789abcdef01234567";
        assert!(is_line_key(&format!("L{hash}")));
        assert!(is_line_key(&format!("L{hash}.2")));
        assert!(is_line_key(&format!("L{hash}.{}", "9".repeat(38))));
        assert!(!is_line_key(&format!("L{hash}.{}", "9".repeat(39))));
        assert!(!is_line_key(&format!("L{hash}.")));
        assert!(!is_line_key(&format!("L{hash}.02")));
        assert!(!is_line_key(&format!("L{}", &hash[1..])));
        assert!(!is_line_key(&format!("l{hash}")));
        assert!(!is_line_key(&format!("L{}", hash.to_uppercase())));
        assert!(!is_line_key("L가나다라마바사아"));
    }

    #[test]
    fn finding_ref_shape() {
        for text in ["", "A:A", "AB:XFD", "1:1", "12:1048576"] {
            assert!(is_finding_ref(text), "{text}");
        }
        for text in [
            "A",
            "A:1",
            "1:A",
            "a:a",
            "0:1",
            "A:A ",
            "ABCD:A",
            "12345678:1",
        ] {
            assert!(!is_finding_ref(text), "{text}");
        }
    }

    #[test]
    fn number_shapes() {
        let message =
            |value: Value, bounded: bool| number_shape(&value, bounded).unwrap_err().message;
        assert_eq!(number_shape(&json!(null), true).unwrap(), None);
        assert_eq!(number_shape(&json!("-12.5"), true).unwrap(), Some("-12.5"));
        assert_eq!(message(json!(12), true), "invalid canonical number");
        assert_eq!(message(json!("1.50"), true), "invalid canonical number");
        assert_eq!(message(json!("-0"), true), "noncanonical decimal text");
        assert_eq!(
            message(json!("1000000000000000"), true),
            "decimal outside input bounds"
        );
        assert_eq!(
            message(json!("0.0000000000001"), true),
            "decimal outside input bounds"
        );
        assert_eq!(
            number_shape(&json!("1000000000000000"), false).unwrap(),
            Some("1000000000000000")
        );
    }

    #[test]
    fn import_source_is_checked_first() {
        let error = ledger_lines(&json!({}), &json!("xyz")).unwrap_err();
        assert_eq!(error.to_string(), "INVALID: invalid import source ID");
        let error = ledger_lines(&json!({}), &json!("a".repeat(64))).unwrap_err();
        assert_eq!(error.to_string(), "INVALID: invalid record fields");
    }
}
