//! 숫자 다루기: 파이썬 `_context`·`_decimal_text`·`_number`와 금액 합.

use crate::model::{Flag, FlagSet, Role, RoleMap};
use pydecimal::{Context, Decimal, Rounding, Signal};

/// 파이썬 `_context(exact=True)`: 정밀도 60, 정확하지 않은 결과는 오류.
pub(crate) const EXACT: Context = Context {
    precision: 60,
    emin: -999_999,
    emax: 999_999,
    rounding: Rounding::HalfEven,
    trap_inexact: true,
};

/// 파이썬 `_context(exact=False)`: 의도한 끝수 정리를 하는 자리에서만 쓴다.
pub(crate) const LOOSE: Context = Context {
    precision: 60,
    emin: -999_999,
    emax: 999_999,
    rounding: Rounding::HalfEven,
    trap_inexact: false,
};

/// 정규 10진 글을 수로. 결과 줄의 숫자는 모두 `number`가 만든 정규 글이라 실패하지 않지만,
/// 실패하면 파이썬이 `DecimalException`을 내는 자리이므로 같은 신호로 올린다.
pub(crate) fn dec(text: &str) -> Result<Decimal, Signal> {
    Decimal::parse(text).map_err(|_| Signal::InvalidOperation)
}

/// 파이썬 `_decimal_text(value)`: 지수 표기 없는 정규 글(0은 `0`, 소수 끝의 0은 지움).
pub(crate) fn decimal_text(value: &Decimal) -> String {
    if value.is_zero() {
        return "0".to_owned();
    }
    let text = value.format_f();
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        text
    }
}

/// 파이썬 `_number(raw, flags)`: 숫자 글을 정규 10진 글로. 유효 숫자 15자리와 소수 12자리로 정리한다.
///
/// 읽을 수 없으면 `BAD_NUMBER`, 절댓값이 1E15 이상이면 `OUT_OF_RANGE`를 달고 `None`.
pub(crate) fn number(raw: &str, flags: &mut FlagSet) -> Result<Option<String>, Signal> {
    let Ok(mut value) = Decimal::parse(raw) else {
        flags.insert(Flag::BadNumber);
        return Ok(None);
    };
    if value.is_zero() {
        return Ok(Some("0".to_owned()));
    }
    let limit = Decimal::power_of_ten(15);
    if value.abs() >= limit {
        flags.insert(Flag::OutOfRange);
        return Ok(None);
    }
    let digits = value.digits();
    let significant = digits.trim_end_matches('0').len();
    let trailing = i64::try_from(digits.len() - significant).unwrap_or(i64::MAX);
    let significant = i64::try_from(significant).unwrap_or(i64::MAX);
    let exponent = value.exponent().saturating_add(trailing);
    if significant > 15 {
        // 실수 잡음: 유효 숫자 15자리로 줄인다. 아주 작은 값은 소수 12자리에서 어차피 0이 된다.
        value = if value.adjusted() < -13 {
            Decimal::zero()
        } else {
            LOOSE.quantize(&value, exponent + significant - 15, Rounding::HalfEven)?
        };
        flags.insert(Flag::FloatRounded);
    }
    if exponent < -12 {
        value = LOOSE.quantize(&value, -12, Rounding::HalfEven)?;
        flags.insert(Flag::FloatRounded);
    }
    if value.abs() >= limit {
        flags.insert(Flag::OutOfRange);
        return Ok(None);
    }
    Ok(Some(decimal_text(&value)))
}

/// 금액 역할 넷(재료·노무·경비·합계)의 합.
#[derive(Clone, Debug)]
pub(crate) struct Amounts(pub(crate) [Decimal; 4]);

impl Amounts {
    /// 파이썬 `_zero_amounts()`.
    pub(crate) fn zero() -> Self {
        Self(std::array::from_fn(|_| Decimal::zero()))
    }

    /// 파이썬 `_add_amounts(target, values)`: 값이 있는 금액만 더한다.
    pub(crate) fn add(&mut self, values: &RoleMap<Option<String>>) -> Result<(), Signal> {
        for (slot, role) in self.0.iter_mut().zip(Role::AMOUNTS) {
            if let Some(text) = &values[role] {
                *slot = EXACT.add(slot, &dec(text)?)?;
            }
        }
        Ok(())
    }

    /// 합계 금액의 합.
    pub(crate) fn total(&self) -> &Decimal {
        &self.0[3]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(raw: &str) -> (Option<String>, Vec<&'static str>) {
        let mut flags = FlagSet::default();
        let value = number(raw, &mut flags).unwrap();
        (value, flags.iter().map(Flag::as_str).collect())
    }

    #[test]
    fn canonical_text() {
        for (input, expected) in [
            ("1E+3", "1000"),
            ("1.50", "1.5"),
            ("-0.0", "0"),
            ("100.00", "100"),
            ("-2.5", "-2.5"),
        ] {
            assert_eq!(decimal_text(&dec(input).unwrap()), expected);
        }
    }

    #[test]
    fn plain_numbers_pass_through() {
        assert_eq!(read("1234.5"), (Some("1234.5".into()), vec![]));
        assert_eq!(read("-0"), (Some("0".into()), vec![]));
        assert_eq!(read("1E+2"), (Some("100".into()), vec![]));
        assert_eq!(
            read("0.000000000001"),
            (Some("0.000000000001".into()), vec![])
        );
        assert_eq!(
            read("999999999999999"),
            (Some("999999999999999".into()), vec![])
        );
        assert_eq!(read("1.5000000000000000000"), (Some("1.5".into()), vec![]));
    }

    #[test]
    fn float_noise_is_rounded_to_fifteen_digits_and_twelve_places() {
        assert_eq!(
            read("0.30000000000000004"),
            (Some("0.3".into()), vec!["FLOAT_ROUNDED"])
        );
        assert_eq!(
            read("1234.5678901234567"),
            (Some("1234.56789012346".into()), vec!["FLOAT_ROUNDED"])
        );
        assert_eq!(
            read("0.0000000000001"),
            (Some("0".into()), vec!["FLOAT_ROUNDED"])
        );
        assert_eq!(
            read("0.0000000000005"),
            (Some("0".into()), vec!["FLOAT_ROUNDED"])
        );
        assert_eq!(
            read("0.0000000000015"),
            (Some("0.000000000002".into()), vec!["FLOAT_ROUNDED"])
        );
        assert_eq!(
            read("1.2345678901234567E-20"),
            (Some("0".into()), vec!["FLOAT_ROUNDED"])
        );
        assert_eq!(
            read("1E-999999999"),
            (Some("0".into()), vec!["FLOAT_ROUNDED"])
        );
    }

    #[test]
    fn bad_and_out_of_range() {
        assert_eq!(read("abc"), (None, vec!["BAD_NUMBER"]));
        assert_eq!(read("NaN"), (None, vec!["BAD_NUMBER"]));
        assert_eq!(read("Infinity"), (None, vec!["BAD_NUMBER"]));
        assert_eq!(read("1E15"), (None, vec!["OUT_OF_RANGE"]));
        assert_eq!(read("-1000000000000000"), (None, vec!["OUT_OF_RANGE"]));
        // 15자리로 줄이다가 1E15가 되면 범위 밖이다.
        assert_eq!(
            read("999999999999999.99"),
            (None, vec!["FLOAT_ROUNDED", "OUT_OF_RANGE"])
        );
    }
}
