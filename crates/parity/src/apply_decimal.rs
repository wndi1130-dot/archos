//! 10진수 셈 한 건 실행: `{"op", "exact", "a", "b"?, "n"?, "mode"?}` → 결과 글.
//!
//! 결과 글의 꼴은 파이썬 쪽 `decimal_driver.py`와 같다: 수는 `[부호,"숫자들",지수]`,
//! 신호는 `{"signal":"이름"}`, 읽기 실패는 `"invalid"`, NaN·무한대는 `"special"`.
//! 이 파일은 동등성 틀과 `pydecimal`의 골든 시험이 같이 쓴다(`#[path]`로 불러 쓴다).

use pydecimal::{Context, Decimal, ParseError, Rounding, Signal};
use serde_json::Value;
use std::cmp::Ordering;

fn triple(value: &Decimal) -> String {
    format!(
        "[{},\"{}\",{}]",
        u8::from(value.is_negative()),
        value.digits(),
        value.exponent()
    )
}

fn read(text: &str) -> Result<Decimal, String> {
    Decimal::parse(text).map_err(|error| match error {
        ParseError::NotFinite => "\"special\"".to_owned(),
        ParseError::Syntax | ParseError::OutOfRange => "\"invalid\"".to_owned(),
    })
}

/// 한 건을 돌려 결과 글을 낸다.
///
/// # Errors
/// 건의 꼴이 틀리면(빠진 칸, 모르는 셈·방식) 까닭을 돌려준다.
pub fn run(case: &Value) -> Result<String, String> {
    let text = |key: &str| {
        case.get(key)
            .and_then(Value::as_str)
            .ok_or_else(|| format!("{key} 칸이 없음"))
    };
    let op = text("op")?;
    let a = match read(text("a")?) {
        Ok(a) => a,
        Err(marker) => return Ok(marker),
    };
    if op == "parse" {
        return Ok(triple(&a));
    }
    if op == "format" {
        // 지수만큼 0을 늘어놓는 셈이라, 두 쪽 다 터무니없이 큰 글을 만들지 않게 건의 범위를 묶는다.
        if a.exponent().unsigned_abs() > 100_000 {
            return Err(format!(
                "format 건의 지수 {}가 너무 큼(±100000 안에서만 견준다)",
                a.exponent()
            ));
        }
        return serde_json::to_string(&a.format_f()).map_err(|error| error.to_string());
    }
    let b = match case.get("b").and_then(Value::as_str).map(read) {
        Some(Err(marker)) => return Ok(marker),
        Some(Ok(b)) => Some(b),
        None => None,
    };
    let second = || b.as_ref().ok_or_else(|| "b 칸이 없음".to_owned());
    if op == "cmp" {
        return Ok(match a.cmp(second()?) {
            Ordering::Less => "-1",
            Ordering::Equal => "0",
            Ordering::Greater => "1",
        }
        .to_owned());
    }
    let exact = case
        .get("exact")
        .and_then(Value::as_bool)
        .ok_or("exact 칸이 없음")?;
    let context = Context {
        precision: 60,
        emin: -999_999,
        emax: 999_999,
        rounding: Rounding::HalfEven,
        trap_inexact: exact,
    };
    let number = || {
        case.get("n")
            .and_then(Value::as_i64)
            .ok_or_else(|| "n 칸이 없음".to_owned())
    };
    let result = match op {
        "add" => context.add(&a, second()?),
        "sub" => context.sub(&a, second()?),
        "mul" => context.mul(&a, second()?),
        "scaleb" => context.scaleb(&a, number()?),
        "quantize" => {
            let rounding = match text("mode")? {
                "DOWN" => Rounding::Down,
                "HALF_UP" => Rounding::HalfUp,
                "HALF_EVEN" => Rounding::HalfEven,
                "FLOOR" => Rounding::Floor,
                other => return Err(format!("모르는 끝수 방식 {other}")),
            };
            context.quantize(&a, number()?, rounding)
        }
        other => return Err(format!("모르는 셈 {other}")),
    };
    Ok(match result {
        Ok(value) => triple(&value),
        Err(Signal::Inexact) => "{\"signal\":\"Inexact\"}".to_owned(),
        Err(Signal::InvalidOperation) => "{\"signal\":\"InvalidOperation\"}".to_owned(),
        Err(Signal::Overflow) => "{\"signal\":\"Overflow\"}".to_owned(),
    })
}
