//! 파이썬 `Decimal(str)`의 글 읽기를 옮긴 것.
//!
//! CPython `_decimal.c`의 `numeric_as_ascii`(앞뒤 공백 지움, 밑줄 버림, 다른 문자 체계의 숫자를
//! ASCII로)와 libmpdec `io.c`의 `mpd_qset_string`·`scan_dpoint_exp`·`strtoexp`를 따른다.
//! 글 읽기는 문맥 정밀도와 상관없이 정확해야 하므로, 파이썬이 「정확히 담을 수 없다」고
//! 거절하는 지수 범위도 같은 자리에서 거절한다.

use crate::Decimal;
use num_bigint::BigUint;

/// 글을 유한한 10진수로 읽지 못한 까닭.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParseError {
    /// 수의 꼴이 아니다. 파이썬에서는 `InvalidOperation`(ConversionSyntax).
    Syntax,
    /// `NaN`·`sNaN`·`Infinity`. 파이썬에서는 값으로 읽히지만 유한하지 않다.
    NotFinite,
    /// 지수가 파이썬이 정확히 담는 범위 밖이다. 파이썬에서는 `InvalidOperation`.
    OutOfRange,
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            ParseError::Syntax => "not a decimal number",
            ParseError::NotFinite => "not a finite number",
            ParseError::OutOfRange => "exponent outside the supported range",
        })
    }
}

impl std::error::Error for ParseError {}

/// libmpdec 64비트의 `MPD_MAX_EMAX`. 글 읽기는 이 최대 문맥에서 정확해야 한다.
const MAX_EMAX: i128 = 999_999_999_999_999_999;
/// 최대 문맥의 `etiny = emin - (prec - 1)`.
const MIN_ETINY: i128 = -MAX_EMAX - (MAX_EMAX - 1);
/// libmpdec `MPD_EXP_INF`.
const EXP_INF: i128 = 2_000_000_000_000_000_001;

pub(crate) fn parse(text: &str) -> Result<Decimal, ParseError> {
    let ascii = to_ascii(text)?;
    set_string(&ascii)
}

/// `numeric_as_ascii(u, strip_ws=1, ignore_underscores=1)`.
fn to_ascii(text: &str) -> Result<Vec<u8>, ParseError> {
    let stripped = pytext::strip(text);
    let mut out = Vec::with_capacity(stripped.len());
    for c in stripped.chars() {
        if c == '_' {
            continue;
        }
        if c != '\0' && c.is_ascii() {
            // is_ascii()이면 u8로 잃는 것 없이 옮겨진다.
            out.push(u8::try_from(u32::from(c)).map_err(|_| ParseError::Syntax)?);
        } else if pytext::is_space(c) {
            out.push(b' ');
        } else {
            let digit = pytext::decimal_digit(c).ok_or(ParseError::Syntax)?;
            out.push(b'0' + digit);
        }
    }
    Ok(out)
}

fn starts_with_ignore_case(text: &[u8], lower: &[u8]) -> bool {
    text.len() >= lower.len() && text[..lower.len()].eq_ignore_ascii_case(lower)
}

struct Scan {
    coefficient: usize,
    point: Option<usize>,
    exponent: Option<usize>,
}

/// `scan_dpoint_exp`: 계수의 첫 숫자, 소수점, 지수 표시의 자리를 찾는다.
fn scan(text: &[u8]) -> Result<Scan, ParseError> {
    let digit_at = |index: usize| text.get(index).is_some_and(u8::is_ascii_digit);
    let mut coefficient = None;
    let mut point = None;
    let mut exponent = None;
    let mut index = 0;
    while index < text.len() {
        match text[index] {
            b'.' => {
                if point.is_some() || exponent.is_some() {
                    return Err(ParseError::Syntax);
                }
                point = Some(index);
            }
            b'E' | b'e' => {
                if exponent.is_some() {
                    return Err(ParseError::Syntax);
                }
                exponent = Some(index);
                if matches!(text.get(index + 1), Some(b'+' | b'-')) {
                    index += 1;
                }
            }
            byte => {
                if !byte.is_ascii_digit() {
                    return Err(ParseError::Syntax);
                }
                if coefficient.is_none() && exponent.is_none() {
                    // 앞쪽 0은 건너뛰되, 계수 전체가 0이면 마지막 0을 계수로 삼는다.
                    let skipped_zero = byte == b'0'
                        && (digit_at(index + 1)
                            || (text.get(index + 1) == Some(&b'.') && digit_at(index + 2)));
                    if !skipped_zero {
                        coefficient = Some(index);
                    }
                }
            }
        }
        index += 1;
    }
    let coefficient = coefficient.ok_or(ParseError::Syntax)?;
    Ok(Scan {
        coefficient,
        point,
        exponent,
    })
}

/// `strtoexp`: `[+-]?숫자+` 전체를 읽되 64비트 범위를 넘으면 끝값으로 묶는다.
fn exponent_value(text: &[u8]) -> Result<i128, ParseError> {
    let (negative, digits) = match text.first() {
        Some(b'-') => (true, &text[1..]),
        Some(b'+') => (false, &text[1..]),
        _ => (false, text),
    };
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return Err(ParseError::Syntax);
    }
    let limit = i128::from(i64::MAX) + 1;
    let mut value: i128 = 0;
    for byte in digits {
        value = (value * 10 + i128::from(byte - b'0')).min(limit);
    }
    let value = if negative { -value } else { value };
    Ok(value.clamp(i128::from(i64::MIN), i128::from(i64::MAX)))
}

/// `mpd_qset_string`을 최대 문맥으로 부른 뒤 정확하지 않으면 거절하는 것까지.
fn set_string(text: &[u8]) -> Result<Decimal, ParseError> {
    let (negative, rest) = match text.first() {
        Some(b'+') => (false, &text[1..]),
        Some(b'-') => (true, &text[1..]),
        _ => (false, text),
    };
    for prefix in [&b"nan"[..], &b"snan"[..]] {
        if starts_with_ignore_case(rest, prefix) {
            // 뒤따르는 것이 숫자뿐이면 꼬리표 달린 NaN이다.
            let payload = &rest[prefix.len()..];
            return Err(if payload.iter().all(u8::is_ascii_digit) {
                ParseError::NotFinite
            } else {
                ParseError::Syntax
            });
        }
    }
    if starts_with_ignore_case(rest, b"inf") {
        let tail = &rest[3..];
        return Err(if tail.is_empty() || tail.eq_ignore_ascii_case(b"inity") {
            ParseError::NotFinite
        } else {
            ParseError::Syntax
        });
    }

    let found = scan(rest)?;
    let mut end = rest.len();
    let mut exponent: i128 = 0;
    if let Some(index) = found.exponent {
        end = index;
        exponent = exponent_value(&rest[index + 1..])?;
    }
    if let Some(point) = found.point {
        let fraction = i128::try_from(end - point - 1).map_err(|_| ParseError::Syntax)?;
        exponent = (exponent - fraction).max(i128::from(i64::MIN));
    }
    exponent = exponent.min(EXP_INF);
    if exponent == i128::from(i64::MIN) {
        exponent += 1;
    }

    let digits: Vec<u8> = rest[found.coefficient..end]
        .iter()
        .copied()
        .filter(|byte| *byte != b'.')
        .collect();
    let coefficient = BigUint::parse_bytes(&digits, 10).ok_or(ParseError::Syntax)?;
    let length = i128::try_from(digits.len()).map_err(|_| ParseError::Syntax)?;

    // 최대 문맥의 마무리(`mpd_qfinalize`)가 Inexact·Rounded·Clamped를 세우면 파이썬은 거절한다.
    let adjusted = exponent + length - 1;
    if adjusted > MAX_EMAX || (adjusted < -MAX_EMAX && exponent < MIN_ETINY) {
        return Err(ParseError::OutOfRange);
    }
    let exponent = i64::try_from(exponent).map_err(|_| ParseError::OutOfRange)?;
    Ok(Decimal::from_parts(negative, coefficient, exponent))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(text: &str) -> (bool, String, i64) {
        let value = parse(text).unwrap();
        (value.is_negative(), value.digits(), value.exponent())
    }

    #[test]
    fn plain_numbers_keep_their_representation() {
        assert_eq!(parts("0"), (false, "0".into(), 0));
        assert_eq!(parts("-0"), (true, "0".into(), 0));
        assert_eq!(parts("0012.50"), (false, "1250".into(), -2));
        assert_eq!(parts("0.05"), (false, "5".into(), -2));
        assert_eq!(parts(".5"), (false, "5".into(), -1));
        assert_eq!(parts("5."), (false, "5".into(), 0));
        assert_eq!(parts("0."), (false, "0".into(), 0));
        assert_eq!(parts("0.000"), (false, "0".into(), -3));
        assert_eq!(parts("00.0e5"), (false, "0".into(), 4));
        assert_eq!(parts("1E+3"), (false, "1".into(), 3));
        assert_eq!(parts("-1.5e-3"), (true, "15".into(), -4));
        assert_eq!(parts("+7"), (false, "7".into(), 0));
        assert_eq!(parts("100"), (false, "100".into(), 0));
    }

    #[test]
    fn python_extras_are_accepted() {
        assert_eq!(parts("  12 \n"), (false, "12".into(), 0));
        assert_eq!(parts("\u{1f}3\u{3000}"), (false, "3".into(), 0));
        assert_eq!(parts("1_000.5_0"), (false, "100050".into(), -2));
        assert_eq!(parts("_1_"), (false, "1".into(), 0));
        assert_eq!(parts("１２.５"), (false, "125".into(), -1)); // 전각 숫자와 ASCII 점
        assert_eq!(parts("\u{0663}e\u{0662}"), (false, "3".into(), 2)); // 아랍-인도 숫자
    }

    #[test]
    fn syntax_errors() {
        for text in [
            "",
            " ",
            ".",
            "e5",
            ".e5",
            "1e",
            "1e+",
            "1e+-5",
            "1.2.3",
            "1e5.0",
            "1e5e6",
            "--1",
            "+-1",
            "1 2",
            "1\u{a0}2",
            "abc",
            "0x10",
            "1,000",
            "１２．５",
            "1\0",
            "\u{00b2}",
            "in",
            "infinit",
            "infinityy",
            "nanx",
            "snan1x",
            "１e",
        ] {
            assert_eq!(parse(text).err(), Some(ParseError::Syntax), "{text:?}");
        }
    }

    #[test]
    fn specials_are_not_finite() {
        for text in [
            "nan",
            "NaN",
            "-nan",
            "nan123",
            "sNaN",
            "snan007",
            "inf",
            "-Inf",
            "INFINITY",
            "+infinity",
            " inf ",
        ] {
            assert_eq!(parse(text).err(), Some(ParseError::NotFinite), "{text:?}");
        }
    }

    #[test]
    fn exponent_range_follows_the_maximum_context() {
        assert_eq!(
            parts("1E+999999999999999999"),
            (false, "1".into(), 999_999_999_999_999_999)
        );
        assert_eq!(
            parse("1E+1000000000000000000").err(),
            Some(ParseError::OutOfRange)
        );
        assert_eq!(
            parse("10E+999999999999999999").err(),
            Some(ParseError::OutOfRange)
        );
        assert_eq!(
            parse("1E+99999999999999999999999999").err(),
            Some(ParseError::OutOfRange)
        );
        assert_eq!(
            parts("0E+999999999999999999"),
            (false, "0".into(), 999_999_999_999_999_999)
        );
        assert_eq!(
            parse("0E+1000000000000000000").err(),
            Some(ParseError::OutOfRange)
        );
        assert_eq!(
            parts("1E-1999999999999999997"),
            (false, "1".into(), -1_999_999_999_999_999_997)
        );
        assert_eq!(
            parse("1E-1999999999999999998").err(),
            Some(ParseError::OutOfRange)
        );
        assert_eq!(
            parse("0E-1999999999999999998").err(),
            Some(ParseError::OutOfRange)
        );
        assert_eq!(
            parse("1E-99999999999999999999999999").err(),
            Some(ParseError::OutOfRange)
        );
        assert_eq!(
            parts("0.1E-1999999999999999996"),
            (false, "1".into(), -1_999_999_999_999_999_997)
        );
    }
}
