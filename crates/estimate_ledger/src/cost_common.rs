use crate::{Error, Result, array, ensure, money, require, string};
use num_bigint::{BigInt, Sign};
use num_rational::Ratio;
use pydecimal::Decimal;
use serde_json::{Map, Value as V};
use std::collections::HashSet;

pub(crate) type Fraction = Ratio<BigInt>;
pub(crate) fn seq(v: &V, max: usize, min: usize) -> Result<&[V]> {
    let items = array(v)?;
    ensure(items.len() <= max, "LIMIT", "too many sequence items")?;
    require(items.len() >= min, "too few sequence items")?;
    Ok(items)
}
pub(crate) fn map(v: &V, max: usize) -> Result<&Map<String, V>> {
    let obj = v
        .as_object()
        .ok_or(Error::invalid("expected a dictionary"))?;
    ensure(obj.len() <= max, "LIMIT", "too many dictionary entries")?;
    Ok(obj)
}
pub(crate) fn code(v: &V) -> Result<&str> {
    named(v, false)
}
pub(crate) fn named(v: &V, clause: bool) -> Result<&str> {
    let s = string(v)?;
    require(
        !s.is_empty()
            && s.len() <= if clause { 64 } else { 40 }
            && s.as_bytes()[0].is_ascii_uppercase()
            && s.bytes().all(|c| {
                c.is_ascii_uppercase()
                    || c.is_ascii_digit()
                    || c == b'_'
                    || clause && b".-".contains(&c)
            }),
        "invalid code",
    )?;
    Ok(s)
}
pub(crate) fn day(v: &V) -> Result<&str> {
    let s = string(v)?;
    require(
        s.len() == 10
            && s.bytes().enumerate().all(|(i, c)| {
                if i == 4 || i == 7 {
                    c == b'-'
                } else {
                    c.is_ascii_digit()
                }
            }),
        "invalid date format",
    )?;
    let y = s[..4].parse::<u16>().unwrap_or(0);
    let m = &s[5..7];
    let d = s[8..].parse::<u8>().unwrap_or(0);
    require((1900..=2199).contains(&y), "date year outside range")?;
    let last = match m {
        "02" => 28 + u8::from(y % 4 == 0 && (y % 100 != 0 || y % 400 == 0)),
        "04" | "06" | "09" | "11" => 30,
        "01" | "03" | "05" | "07" | "08" | "10" | "12" => 31,
        _ => 0,
    };
    require((1..=last).contains(&d), "invalid calendar date")?;
    Ok(s)
}
pub(crate) fn unique<'a>(mut values: impl Iterator<Item = &'a V>) -> bool {
    let mut seen = HashSet::new();
    values.all(|v| seen.insert(v))
}
pub(crate) fn decimal(v: &V) -> Result<Decimal> {
    Decimal::parse(string(v)?).map_err(|_| Error::invalid("invalid decimal"))
}
pub(crate) fn num(v: &V, strict: bool) -> Result<String> {
    let d = if strict {
        money::parse(string(v)?)
    } else {
        money::check(&decimal(v)?)
    }
    .map_err(|_| Error::invalid("invalid decimal"))?;
    let s = money::text(&d);
    require(!strict || v == &s, "noncanonical decimal")?;
    Ok(s)
}
pub(crate) fn optional(v: &V, f: impl FnOnce(&V) -> Result<V>) -> Result<V> {
    if v.is_null() { Ok(V::Null) } else { f(v) }
}
pub(crate) fn fraction(v: &V) -> Result<Fraction> {
    let d = decimal(v)?;
    let n = BigInt::parse_bytes(d.digits().as_bytes(), 10)
        .ok_or(Error::invalid("invalid coefficient"))?;
    let n = if d.is_negative() { -n } else { n };
    let power = BigInt::from(10).pow(d.exponent().unsigned_abs() as u32);
    Ok(if d.exponent() >= 0 {
        Fraction::from_integer(n * power)
    } else {
        Fraction::new(n, power)
    })
}
pub(crate) fn integral(v: &Fraction, mode: &str) -> BigInt {
    let n = v.numer();
    let d = v.denom();
    let q = n / d;
    let r = n % d;
    if mode == "FLOOR" && r.sign() == Sign::Minus {
        q - 1
    } else if mode == "HALF_UP" && BigInt::from(r.magnitude().clone()) * 2 >= *d {
        if n.sign() == Sign::Minus {
            q - 1
        } else {
            q + 1
        }
    } else {
        q
    }
}
pub(crate) fn scaled(n: BigInt, places: u32) -> String {
    money::text(&Decimal::from_parts(
        n.sign() == Sign::Minus,
        n.magnitude().clone(),
        -i64::from(places),
    ))
}
pub(crate) fn amount(v: &Fraction) -> Result<String> {
    ensure(
        v.numer().magnitude() < (v.denom() * 1_000_000_000_000_000_i64).magnitude(),
        "LIMIT",
        "cost result exceeds amount limit",
    )?;
    let n = v * BigInt::from(10).pow(12);
    ensure(
        n.is_integer(),
        "LIMIT",
        "cost result cannot be shown exactly",
    )?;
    Ok(scaled(n.to_integer(), 12))
}
