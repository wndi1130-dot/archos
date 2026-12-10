use super::{Error, Result, V, choice, keys, require, string};
use pydecimal::{Context, Decimal, Rounding};
use serde_json::json;

pub const ROUNDINGS: [&str; 4] = ["DOWN", "FLOOR", "HALF_UP", "NONE"];
pub const QUANTA: [&str; 4] = ["1", "10", "100", "1000"];
pub const TOTAL_BASES: [&str; 2] = ["SUM_OF_COMPONENTS", "QUANTITY_TIMES_TOTAL_PRICE"];
pub const MAX_SCALE: i64 = 12;
pub const MAX_TEXT: usize = 64;
const LIMIT_EXPONENT: i64 = 15;
pub static LIMIT: std::sync::LazyLock<Decimal> =
    std::sync::LazyLock::new(|| Decimal::power_of_ten(LIMIT_EXPONENT));
pub const VERSION: &str = "parts-estimate-money-1";
pub const PRECISION: u32 = 60;
pub const COMPONENTS: [&str; 3] = ["material", "labor", "expense"];
pub const AMOUNTS: [&str; 4] = ["material", "labor", "expense", "total"];
pub(crate) fn context(exact: bool) -> Context {
    Context {
        precision: PRECISION,
        emin: -999999,
        emax: 999999,
        rounding: Rounding::HalfEven,
        trap_inexact: exact,
    }
}
pub(crate) fn dec(v: &V) -> Result<Decimal> {
    Decimal::parse(string(v)?).map_err(|_| Error::invalid("invalid decimal amount"))
}
pub fn check(d: &Decimal) -> Result<Decimal> {
    if d.is_zero() {
        return Ok(Decimal::zero());
    }
    let digits = d.digits();
    let significant = digits.trim_end_matches('0');
    let exponent = d
        .exponent()
        .saturating_add((digits.len() - significant.len()) as i64);
    require(
        exponent >= -MAX_SCALE && d.adjusted() < LIMIT_EXPONENT,
        "amount outside supported range or scale",
    )?;
    let coefficient = significant
        .parse()
        .map_err(|_| Error::invalid("invalid decimal amount"))?;
    Ok(Decimal::from_parts(d.is_negative(), coefficient, exponent))
}
pub fn parse(s: &str) -> Result<Decimal> {
    require(
        s.len() <= MAX_TEXT
            && s.bytes()
                .all(|c| c.is_ascii_digit() || b".eE+-".contains(&c)),
        "invalid decimal text",
    )?;
    check(&Decimal::parse(s).map_err(|_| Error::invalid("invalid decimal text"))?)
}
pub fn text(d: &Decimal) -> String {
    if d.is_zero() {
        return "0".into();
    }
    let s = d.format_f();
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').into()
    } else {
        s
    }
}
pub(crate) fn number(v: &V, strict: bool) -> Result<String> {
    let s = string(v)?;
    let d = if strict { parse(s)? } else { check(&dec(v)?)? };
    let result = text(&d);
    require(!strict || result == s, "noncanonical number")?;
    Ok(result)
}
pub fn make_policy(rounding: &V, quantum: &V, basis: &V) -> Result<V> {
    let rounding = choice(rounding, &ROUNDINGS)?;
    let basis = choice(basis, &TOTAL_BASES)?;
    if rounding == "NONE" {
        require(quantum.is_null(), "NONE requires no quantum")?
    } else {
        choice(quantum, &QUANTA)?;
    }
    Ok(json!({"rounding":rounding,"quantum":quantum,"total_basis":basis}))
}
pub fn policy(v: &V) -> Result<V> {
    keys(v, &["rounding", "quantum", "total_basis"])?;
    make_policy(&v["rounding"], &v["quantum"], &v["total_basis"])
}
pub fn round_amount(d: &Decimal, p: &V) -> Result<Decimal> {
    let p = policy(p)?;
    let mode = match string(&p["rounding"])? {
        "DOWN" => Rounding::Down,
        "FLOOR" => Rounding::Floor,
        "HALF_UP" => Rounding::HalfUp,
        _ => return Ok(d.clone()),
    };
    context(false)
        .quantize(d, string(&p["quantum"])?.len() as i64 - 1, mode)
        .map_err(|_| Error::invalid("amount cannot be rounded at supported precision"))
}
pub fn line_decimals(
    quantity: &Decimal,
    prices: &V,
    p: &V,
    percent: bool,
) -> Result<[Option<Decimal>; 4]> {
    let quantity = check(quantity)?;
    keys(prices, &COMPONENTS)?;
    let mut inputs = Vec::new();
    for k in COMPONENTS {
        inputs.push(if prices[k].is_null() {
            None
        } else {
            Some(check(&dec(&prices[k])?)?)
        });
    }
    let p = policy(p)?;
    let ctx = context(false);
    let err = |_| Error::invalid("line calculation exceeds supported precision");
    let factor = if percent {
        ctx.scaleb(&quantity, -2).map_err(err)?
    } else {
        quantity
    };
    let mut result: [Option<Decimal>; 4] = Default::default();
    let mut sum = Decimal::zero();
    let mut total_prices = Decimal::zero();
    for (i, price) in inputs.iter().enumerate() {
        if let Some(price) = price {
            let amount = round_amount(&ctx.mul(&factor, price).map_err(err)?, &p)?;
            sum = ctx.add(&sum, &amount).map_err(err)?;
            total_prices = ctx.add(&total_prices, price).map_err(err)?;
            result[i] = Some(amount);
        }
    }
    result[3] = if inputs.contains(&None) {
        None
    } else {
        if p["total_basis"] == "QUANTITY_TIMES_TOTAL_PRICE" {
            sum = ctx.mul(&factor, &total_prices).map_err(err)?;
        }
        Some(round_amount(&sum, &p)?)
    };
    Ok(result)
}
pub fn line_amounts(quantity: &Decimal, prices: &V, p: &V, percent: bool) -> Result<V> {
    let mut result = json!({});
    for (k, v) in AMOUNTS
        .into_iter()
        .zip(line_decimals(quantity, prices, p, percent)?)
    {
        result[k] = json!(v.as_ref().map(text));
    }
    Ok(result)
}
pub(crate) fn difference(old: &V, new: &V) -> Result<V> {
    if old.is_null() || new.is_null() {
        return Ok(V::Null);
    }
    let d = context(true)
        .sub(&dec(new)?, &dec(old)?)
        .map_err(|_| Error::new("LIMIT", "difference exceeds exact precision"))?;
    Ok(text(&d).into())
}
pub(crate) fn sum(values: impl IntoIterator<Item = Result<V>>) -> Result<V> {
    let mut total = Decimal::zero();
    for v in values {
        let v = v?;
        if v.is_null() {
            return Ok(V::Null);
        }
        total = context(true)
            .add(&total, &dec(&v)?)
            .map_err(|_| Error::new("LIMIT", "sum exceeds exact precision"))?;
    }
    Ok(text(&total).into())
}
