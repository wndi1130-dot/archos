//! 파이썬 `decimal` 모듈 가운데 이 제품이 쓰는 부분을 같은 결과로 옮긴 정확한 10진수.
//!
//! 파이썬 참조 코드는 금액·수량을 `decimal.Decimal`로 다루고, 정밀도 60자리 문맥에서
//! 「정확하지 않은 셈(Inexact)」을 오류로 잡는다. 결과 글이 바이트까지 같아야 하므로
//! 일반 목적 10진수 크레이트를 쓰지 않고, CPython의 `_pydecimal.py`(덧셈·곱셈·자리 맞춤·
//! 문맥 마무리)와 libmpdec의 글 읽기(`mpd_qset_string`)를 줄 단위로 옮겼다.
//!
//! 지금 있는 것: 글 읽기, 덧셈·뺄셈·곱셈, `quantize`, `scaleb`, 값 비교, `format(d, 'f')`.
//! 없는 것(장부 이식 때 더한다): 나눗셈, 제곱근, NaN·무한대 값, 반올림 방식 UP·CEILING·HALF_DOWN·05UP.
//!
//! 실제 파이썬과 같은지는 동등성 틀(`parity decimal`)이 무작위 셈으로 확인한다.

use num_bigint::BigUint;
use std::cmp::Ordering;
use std::fmt;

mod parse;

pub use parse::ParseError;

/// 유한한 10진수: `(-1)^negative × coefficient × 10^exponent`.
///
/// 파이썬 `Decimal`처럼 표현을 정규화하지 않는다(`1.50`과 `1.5`는 값은 같고 표현은 다르다).
/// `==`와 대소 비교는 표현이 아니라 값으로 한다.
#[derive(Clone, Debug)]
pub struct Decimal {
    negative: bool,
    coefficient: BigUint,
    exponent: i64,
}

/// 끝수 정리 방식. 이름은 파이썬 `decimal.ROUND_*`와 같다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rounding {
    /// `ROUND_DOWN`: 0 쪽으로 버림.
    Down,
    /// `ROUND_HALF_UP`: 반은 0에서 먼 쪽으로.
    HalfUp,
    /// `ROUND_HALF_EVEN`: 반은 짝수 쪽으로.
    HalfEven,
    /// `ROUND_FLOOR`: 음의 무한대 쪽으로.
    Floor,
}

/// 문맥이 오류로 잡는 신호. 파이썬에서는 `decimal.DecimalException`의 하위형이다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    /// 결과를 정밀도 안에 정확히 담을 수 없다(문맥이 Inexact를 잡을 때만 난다).
    Inexact,
    /// 셈이 성립하지 않는다(예: `quantize` 결과가 정밀도를 넘음).
    InvalidOperation,
    /// 결과의 지수가 `emax`를 넘는다.
    Overflow,
}

impl fmt::Display for Signal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Signal::Inexact => "inexact result",
            Signal::InvalidOperation => "invalid operation",
            Signal::Overflow => "exponent overflow",
        })
    }
}

impl std::error::Error for Signal {}

/// 셈 문맥. 파이썬 `decimal.Context(prec, rounding, Emin, Emax, clamp=0)`에 해당한다.
///
/// InvalidOperation·Overflow는 늘 오류이고, Inexact는 `trap_inexact`일 때만 오류다.
/// Underflow·Subnormal·Rounded·Clamped는 잡지 않는다(참조 코드의 설정과 같다).
#[derive(Clone, Copy, Debug)]
pub struct Context {
    /// 유효 자릿수 상한(1 이상).
    pub precision: u32,
    /// 가장 작은 조정 지수.
    pub emin: i64,
    /// 가장 큰 조정 지수.
    pub emax: i64,
    /// 정밀도를 넘는 결과를 줄일 때의 끝수 정리.
    pub rounding: Rounding,
    /// 참이면 정확하지 않은 결과를 `Signal::Inexact`로 돌려준다.
    pub trap_inexact: bool,
}

fn pow10(count: u64) -> BigUint {
    // 호출자가 자릿수 차이(정밀도와 계수 길이 안)로 묶어 부른다.
    BigUint::from(10u32).pow(u32::try_from(count).unwrap_or(u32::MAX))
}

fn digit_len(value: &BigUint) -> i64 {
    i64::try_from(value.to_str_radix(10).len()).unwrap_or(i64::MAX)
}

fn is_even(value: &BigUint) -> bool {
    !value.bit(0)
}

/// 파이썬 `_round_*` 함수들: 버리는 자리(`rem`, `drop`자리)를 보고 -1(버림, 정확하지 않음)·
/// 0(정확)·1(올림)을 돌려준다. `kept`는 남는 자리다.
fn round_direction(
    rounding: Rounding,
    negative: bool,
    kept: &BigUint,
    rem: &BigUint,
    drop: u64,
) -> i8 {
    let zero = BigUint::ZERO;
    let down = if *rem == zero { 0 } else { -1 };
    let half_up = || {
        let half = BigUint::from(5u32) * pow10(drop - 1);
        if *rem >= half { 1 } else { down }
    };
    match rounding {
        Rounding::Down => down,
        Rounding::HalfUp => half_up(),
        Rounding::HalfEven => {
            let half = BigUint::from(5u32) * pow10(drop - 1);
            if *rem == half && is_even(kept) {
                -1
            } else {
                half_up()
            }
        }
        Rounding::Floor => {
            if negative {
                -down
            } else {
                down
            }
        }
    }
}

impl Decimal {
    /// 0(지수 0, 양의 부호).
    #[must_use]
    pub fn zero() -> Self {
        Self {
            negative: false,
            coefficient: BigUint::ZERO,
            exponent: 0,
        }
    }

    /// 부호·계수·지수로 만든다. 파이썬 `Decimal((sign, digits, exponent))`에 해당한다.
    #[must_use]
    pub fn from_parts(negative: bool, coefficient: BigUint, exponent: i64) -> Self {
        Self {
            negative,
            coefficient,
            exponent,
        }
    }

    /// 음이 아닌 정수.
    #[must_use]
    pub fn from_u64(value: u64) -> Self {
        Self {
            negative: false,
            coefficient: BigUint::from(value),
            exponent: 0,
        }
    }

    /// `10^exponent`. 파이썬 `Decimal((0, (1,), exponent))`.
    #[must_use]
    pub fn power_of_ten(exponent: i64) -> Self {
        Self {
            negative: false,
            coefficient: BigUint::from(1u32),
            exponent,
        }
    }

    /// 파이썬 `Decimal(text)`와 같은 규칙으로 유한한 수를 읽는다.
    ///
    /// 앞뒤 공백과 밑줄을 버리고, 다른 문자 체계의 10진 숫자도 받는다. `NaN`·`Infinity`는
    /// 파이썬에서는 값이지만 여기서는 `ParseError::NotFinite`다.
    ///
    /// # Errors
    /// 글이 수가 아니거나, 유한하지 않거나, 지수가 파이썬이 받는 범위를 넘으면 `ParseError`.
    pub fn parse(text: &str) -> Result<Self, ParseError> {
        parse::parse(text)
    }

    /// 값이 0인가(부호와 지수는 보지 않는다).
    #[must_use]
    pub fn is_zero(&self) -> bool {
        self.coefficient == BigUint::ZERO
    }

    /// 부호 비트. `-0`도 참이다.
    #[must_use]
    pub fn is_negative(&self) -> bool {
        self.negative
    }

    /// 지수. 파이썬 `as_tuple().exponent`.
    #[must_use]
    pub fn exponent(&self) -> i64 {
        self.exponent
    }

    /// 계수의 10진 숫자 글(0은 `"0"`). 파이썬 `as_tuple().digits`를 이은 글과 같다.
    #[must_use]
    pub fn digits(&self) -> String {
        self.coefficient.to_str_radix(10)
    }

    /// 파이썬 `adjusted()`: 맨 앞 숫자의 지수.
    #[must_use]
    pub fn adjusted(&self) -> i64 {
        self.exponent
            .saturating_add(digit_len(&self.coefficient) - 1)
    }

    /// 파이썬 `copy_abs()`.
    #[must_use]
    pub fn abs(&self) -> Self {
        Self {
            negative: false,
            coefficient: self.coefficient.clone(),
            exponent: self.exponent,
        }
    }

    /// 파이썬 `copy_negate()`.
    #[must_use]
    pub fn negated(&self) -> Self {
        Self {
            negative: !self.negative,
            coefficient: self.coefficient.clone(),
            exponent: self.exponent,
        }
    }

    /// 파이썬 `format(d, 'f')`: 지수 표기 없이 쓴다. 자릿수는 줄이지 않는다.
    ///
    /// 지수가 크면 그만큼 긴 글이 나오므로, 크기가 묶인 값에만 쓴다.
    #[must_use]
    pub fn format_f(&self) -> String {
        let sign = if self.negative { "-" } else { "" };
        if self.is_zero() && self.exponent > 0 {
            return format!("{sign}0");
        }
        let digits = self.digits();
        let length = i64::try_from(digits.len()).unwrap_or(i64::MAX);
        let dotplace = self.exponent.saturating_add(length);
        if dotplace <= 0 {
            let zeros = "0".repeat(usize::try_from(-dotplace).unwrap_or(0));
            format!("{sign}0.{zeros}{digits}")
        } else if dotplace >= length {
            let zeros = "0".repeat(usize::try_from(dotplace - length).unwrap_or(0));
            format!("{sign}{digits}{zeros}")
        } else {
            let split = usize::try_from(dotplace).unwrap_or(0);
            format!("{sign}{}.{}", &digits[..split], &digits[split..])
        }
    }

    /// 파이썬 `_rescale(exp, rounding)`: 지수를 `exponent`로 맞춘다. 0이 아닌 값이
    /// 더 작은 지수로 갈 때 붙는 0의 수는 호출자가 묶는다.
    fn rescale(&self, exponent: i64, rounding: Rounding) -> Self {
        if self.is_zero() {
            return Self {
                negative: self.negative,
                coefficient: BigUint::ZERO,
                exponent,
            };
        }
        if self.exponent >= exponent {
            let pad = u64::try_from(self.exponent - exponent).unwrap_or(0);
            return Self {
                negative: self.negative,
                coefficient: &self.coefficient * pow10(pad),
                exponent,
            };
        }
        let length = digit_len(&self.coefficient);
        let keep = i128::from(length) + i128::from(self.exponent) - i128::from(exponent);
        let (kept, direction) = if keep < 0 {
            // 값이 10^(exponent-1)보다 작으면 그 자리의 1로 바꿔 놓고 정리한다(파이썬과 같은 꼴).
            let one = BigUint::from(1u32);
            (
                BigUint::ZERO,
                round_direction(rounding, self.negative, &BigUint::ZERO, &one, 1),
            )
        } else {
            let drop = u64::try_from(i128::from(length) - keep).unwrap_or(0);
            let scale = pow10(drop);
            let kept = &self.coefficient / &scale;
            let rem = &self.coefficient % &scale;
            let direction = round_direction(rounding, self.negative, &kept, &rem, drop);
            (kept, direction)
        };
        let coefficient = if direction == 1 {
            kept + BigUint::from(1u32)
        } else {
            kept
        };
        Self {
            negative: self.negative,
            coefficient,
            exponent,
        }
    }
}

impl PartialEq for Decimal {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Decimal {}

impl PartialOrd for Decimal {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Decimal {
    /// 파이썬 `Decimal._cmp`: 값으로 견준다(`-0 == 0`, `1.0 == 1`).
    fn cmp(&self, other: &Self) -> Ordering {
        let by_sign = |negative: bool| {
            if negative {
                Ordering::Less
            } else {
                Ordering::Greater
            }
        };
        match (self.is_zero(), other.is_zero()) {
            (true, true) => return Ordering::Equal,
            (true, false) => return by_sign(other.negative).reverse(),
            (false, true) => return by_sign(self.negative),
            (false, false) => {}
        }
        if self.negative != other.negative {
            return by_sign(self.negative);
        }
        let magnitude = match self.adjusted().cmp(&other.adjusted()) {
            Ordering::Equal => {
                // 조정 지수가 같으면 지수 차이는 계수 길이 차이와 같아 작다.
                let (left, right) = if self.exponent >= other.exponent {
                    let pad = u64::try_from(self.exponent - other.exponent).unwrap_or(0);
                    (&self.coefficient * pow10(pad), other.coefficient.clone())
                } else {
                    let pad = u64::try_from(other.exponent - self.exponent).unwrap_or(0);
                    (self.coefficient.clone(), &other.coefficient * pow10(pad))
                };
                left.cmp(&right)
            }
            unequal => unequal,
        };
        if self.negative {
            magnitude.reverse()
        } else {
            magnitude
        }
    }
}

impl Context {
    fn precision_i128(&self) -> i128 {
        i128::from(self.precision)
    }

    fn etiny(&self) -> i128 {
        i128::from(self.emin) - (self.precision_i128() - 1)
    }

    fn etop(&self) -> i128 {
        i128::from(self.emax) - (self.precision_i128() - 1)
    }

    /// 파이썬 `Decimal._fix(context)`: 결과를 정밀도와 지수 범위에 맞춘다.
    fn fix(&self, value: Decimal) -> Result<Decimal, Signal> {
        let etiny = self.etiny();
        let etop = self.etop();
        let exponent = i128::from(value.exponent);
        if value.is_zero() {
            let clamped = exponent.max(etiny).min(i128::from(self.emax));
            let exponent = i64::try_from(clamped).map_err(|_| Signal::InvalidOperation)?;
            return Ok(Decimal {
                negative: value.negative,
                coefficient: BigUint::ZERO,
                exponent,
            });
        }
        let length = i128::from(digit_len(&value.coefficient));
        let mut exp_min = length + exponent - self.precision_i128();
        if exp_min > etop {
            return Err(Signal::Overflow);
        }
        if exp_min < etiny {
            exp_min = etiny;
        }
        if exponent >= exp_min {
            return Ok(value);
        }
        let keep = length + exponent - exp_min;
        let (mut kept, direction) = if keep < 0 {
            let one = BigUint::from(1u32);
            (
                BigUint::ZERO,
                round_direction(self.rounding, value.negative, &BigUint::ZERO, &one, 1),
            )
        } else {
            let drop = u64::try_from(length - keep).unwrap_or(0);
            let scale = pow10(drop);
            let kept = &value.coefficient / &scale;
            let rem = &value.coefficient % &scale;
            let direction = round_direction(self.rounding, value.negative, &kept, &rem, drop);
            (kept, direction)
        };
        if direction == 1 {
            kept += BigUint::from(1u32);
            if i128::from(digit_len(&kept)) > self.precision_i128() {
                kept /= BigUint::from(10u32);
                exp_min += 1;
            }
        }
        if exp_min > etop {
            return Err(Signal::Overflow);
        }
        if direction != 0 && self.trap_inexact {
            return Err(Signal::Inexact);
        }
        let exponent = i64::try_from(exp_min).map_err(|_| Signal::InvalidOperation)?;
        Ok(Decimal {
            negative: value.negative,
            coefficient: kept,
            exponent,
        })
    }

    /// 파이썬 `a + b`(이 문맥에서).
    ///
    /// # Errors
    /// 결과가 지수 범위를 넘으면 `Overflow`, 정확하지 않고 문맥이 잡으면 `Inexact`.
    pub fn add(&self, a: &Decimal, b: &Decimal) -> Result<Decimal, Signal> {
        let exponent = a.exponent.min(b.exponent);
        let negative_zero = self.rounding == Rounding::Floor && a.negative != b.negative;
        if a.is_zero() && b.is_zero() {
            let negative = (a.negative && b.negative) || negative_zero;
            return self.fix(Decimal {
                negative,
                coefficient: BigUint::ZERO,
                exponent,
            });
        }
        let floor = |other: &Decimal| {
            let lowest = i128::from(other.exponent) - self.precision_i128() - 1;
            i64::try_from(i128::from(exponent).max(lowest)).unwrap_or(exponent)
        };
        if a.is_zero() {
            return self.fix(b.rescale(floor(b), self.rounding));
        }
        if b.is_zero() {
            return self.fix(a.rescale(floor(a), self.rounding));
        }

        // 파이썬 `_normalize`: 지수가 큰 쪽(tmp)을 작은 쪽(other)의 지수로 맞추되, other가 결과의
        // 끝수 정리에 「있다/없다」로만 영향을 줄 만큼 작으면 그 경계의 1로 바꿔 자릿수를 묶는다.
        let (tmp, other) = if a.exponent < b.exponent {
            (b, a)
        } else {
            (a, b)
        };
        let tmp_len = i128::from(digit_len(&tmp.coefficient));
        let other_len = i128::from(digit_len(&other.coefficient));
        let limit = i128::from(tmp.exponent) + (-1).min(tmp_len - self.precision_i128() - 2);
        let (other_int, common) = if other_len + i128::from(other.exponent) - 1 < limit {
            (BigUint::from(1u32), limit)
        } else {
            (other.coefficient.clone(), i128::from(other.exponent))
        };
        let pad = u64::try_from(i128::from(tmp.exponent) - common)
            .map_err(|_| Signal::InvalidOperation)?;
        let tmp_int = &tmp.coefficient * pow10(pad);
        let common = i64::try_from(common).map_err(|_| Signal::InvalidOperation)?;

        let (negative, coefficient) = if tmp.negative == other.negative {
            (tmp.negative, tmp_int + other_int)
        } else {
            match tmp_int.cmp(&other_int) {
                Ordering::Equal => {
                    return self.fix(Decimal {
                        negative: negative_zero,
                        coefficient: BigUint::ZERO,
                        exponent,
                    });
                }
                Ordering::Greater => (tmp.negative, tmp_int - other_int),
                Ordering::Less => (other.negative, other_int - tmp_int),
            }
        };
        self.fix(Decimal {
            negative,
            coefficient,
            exponent: common,
        })
    }

    /// 파이썬 `a - b`(이 문맥에서).
    ///
    /// # Errors
    /// [`Context::add`]와 같다.
    pub fn sub(&self, a: &Decimal, b: &Decimal) -> Result<Decimal, Signal> {
        self.add(a, &b.negated())
    }

    /// 파이썬 `a * b`(이 문맥에서).
    ///
    /// # Errors
    /// 결과가 지수 범위를 넘으면 `Overflow`, 정확하지 않고 문맥이 잡으면 `Inexact`.
    pub fn mul(&self, a: &Decimal, b: &Decimal) -> Result<Decimal, Signal> {
        let negative = a.negative != b.negative;
        let exponent = a
            .exponent
            .checked_add(b.exponent)
            .ok_or(Signal::InvalidOperation)?;
        self.fix(Decimal {
            negative,
            coefficient: &a.coefficient * &b.coefficient,
            exponent,
        })
    }

    /// 파이썬 `value.scaleb(shift)`: 지수에 `shift`를 더한다.
    ///
    /// # Errors
    /// `shift`가 파이썬이 받는 범위 밖이면 `InvalidOperation`, 그 밖은 [`Context::add`]와 같다.
    pub fn scaleb(&self, value: &Decimal, shift: i64) -> Result<Decimal, Signal> {
        let limit = 2 * (i128::from(self.emax) + self.precision_i128());
        if i128::from(shift) < -limit || i128::from(shift) > limit {
            return Err(Signal::InvalidOperation);
        }
        let exponent = value
            .exponent
            .checked_add(shift)
            .ok_or(Signal::InvalidOperation)?;
        self.fix(Decimal {
            negative: value.negative,
            coefficient: value.coefficient.clone(),
            exponent,
        })
    }

    /// 파이썬 `value.quantize(Decimal((0, (1,), exponent)), rounding=rounding)`.
    ///
    /// # Errors
    /// 목표 지수가 범위 밖이거나 결과 자릿수가 정밀도를 넘으면 `InvalidOperation`,
    /// 값이 바뀌었고 문맥이 Inexact를 잡으면 `Inexact`.
    pub fn quantize(
        &self,
        value: &Decimal,
        exponent: i64,
        rounding: Rounding,
    ) -> Result<Decimal, Signal> {
        let target = i128::from(exponent);
        if target < self.etiny() || target > i128::from(self.emax) {
            return Err(Signal::InvalidOperation);
        }
        if value.is_zero() {
            return self.fix(Decimal {
                negative: value.negative,
                coefficient: BigUint::ZERO,
                exponent,
            });
        }
        let adjusted = i128::from(value.adjusted());
        if adjusted > i128::from(self.emax) || adjusted - target + 1 > self.precision_i128() {
            return Err(Signal::InvalidOperation);
        }
        let answer = value.rescale(exponent, rounding);
        if i128::from(answer.adjusted()) > i128::from(self.emax)
            || i128::from(digit_len(&answer.coefficient)) > self.precision_i128()
        {
            return Err(Signal::InvalidOperation);
        }
        if self.trap_inexact && answer.exponent > value.exponent && answer != *value {
            return Err(Signal::Inexact);
        }
        self.fix(answer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(text: &str) -> Decimal {
        Decimal::parse(text).unwrap()
    }

    fn ctx(exact: bool) -> Context {
        Context {
            precision: 60,
            emin: -999_999,
            emax: 999_999,
            rounding: Rounding::HalfEven,
            trap_inexact: exact,
        }
    }

    #[test]
    fn format_f_matches_python() {
        for (input, expected) in [
            ("1E+3", "1000"),
            ("1.50", "1.50"),
            ("1E-7", "0.0000001"),
            ("-12.340", "-12.340"),
            ("0E+3", "0"),
            ("0E-3", "0.000"),
            ("-0", "-0"),
            ("123", "123"),
            ("0.5", "0.5"),
            ("12345E-5", "0.12345"),
            ("12345E-2", "123.45"),
        ] {
            assert_eq!(d(input).format_f(), expected, "{input}");
        }
    }

    #[test]
    fn comparison_is_by_value() {
        assert_eq!(d("1.0"), d("1"));
        assert_eq!(d("-0"), d("0E+5"));
        assert!(d("-1") < d("0"));
        assert!(d("0") < d("1E-400000"));
        assert!(d("1E+400000") > d("999999999"));
        assert!(d("-1E+3") < d("-999.9"));
        assert!(d("1E15") >= d("1000000000000000"));
        assert!(d("999999999999999.9") < d("1E15"));
    }

    #[test]
    fn exact_context_rejects_inexact_results() {
        let exact = ctx(true);
        // 유효 숫자 60자리(끝자리 1)
        let long = d(&format!("0.{}1", "1234567890".repeat(6).split_at(59).0));
        assert_eq!(long.digits().len(), 60);
        let shifted = exact.mul(&long, &d("10")).unwrap();
        assert_eq!(shifted, exact.scaleb(&long, 1).unwrap());
        assert_eq!(shifted.digits().len(), 60);
        // 11을 곱하면 61자리가 되어 정확히 담을 수 없다.
        assert_eq!(exact.mul(&long, &d("1.1")), Err(Signal::Inexact));
        assert_eq!(exact.add(&d("1E+60"), &d("1")), Err(Signal::Inexact));
        assert_eq!(
            exact.add(&d("1E+59"), &d("1")).unwrap().format_f(),
            format!("1{}1", "0".repeat(58))
        );
        // 버리는 자리가 0뿐이면 정확한 결과다(Rounded만 서고 Inexact는 서지 않는다).
        let padded = exact.add(&d("0E-100"), &d("5")).unwrap();
        assert_eq!(padded, d("5"));
        assert_eq!(padded.exponent(), -59);
    }

    #[test]
    fn rounding_context_rounds_half_even_to_precision() {
        let loose = ctx(false);
        let thirds = d(&format!("0.{}", "3".repeat(60)));
        let product = loose.mul(&thirds, &d("0.5")).unwrap();
        // 61자리 결과 1666…65 → 60자리 1666…6 (버리는 자리가 딱 반, 앞자리 6이 짝수라 버림)
        assert_eq!(product.format_f(), format!("0.1{}", "6".repeat(59)));
        let sevens = d(&format!("0.{}", "7".repeat(60)));
        // 3888…85 → 앞자리 8이 짝수라 버림, 0.5 대신 1.5를 곱한 1166…65도 같은 꼴
        assert_eq!(
            loose.mul(&sevens, &d("0.5")).unwrap().format_f(),
            format!("0.3{}", "8".repeat(59))
        );
        let nines = d(&format!("0.{}", "9".repeat(60)));
        // 4999…95 → 앞자리 9가 홀수라 올림 → 0.5
        assert_eq!(loose.mul(&nines, &d("0.5")).unwrap(), d("0.5"));
        assert_eq!(loose.add(&d("1E+60"), &d("1")).unwrap(), d("1E+60"));
        // 9가 70개인 정확한 결과는 60자리로 줄이면 1E+70이 된다.
        assert_eq!(loose.add(&d("1E+70"), &d("-1")).unwrap(), d("1E+70"));
    }

    #[test]
    fn quantize_rounding_modes() {
        let loose = ctx(false);
        let cases = [
            ("2.5", 0, Rounding::HalfEven, "2"),
            ("3.5", 0, Rounding::HalfEven, "4"),
            ("2.5", 0, Rounding::HalfUp, "3"),
            ("-2.5", 0, Rounding::HalfUp, "-3"),
            ("2.9", 0, Rounding::Down, "2"),
            ("-2.9", 0, Rounding::Down, "-2"),
            ("-2.1", 0, Rounding::Floor, "-3"),
            ("2.9", 0, Rounding::Floor, "2"),
            ("1234", 2, Rounding::Down, "1200"),
            ("1250", 2, Rounding::HalfUp, "1300"),
            ("1250", 2, Rounding::HalfEven, "1200"),
            ("0.004", 0, Rounding::HalfUp, "0"),
            ("-0.004", 0, Rounding::Floor, "-1"),
            ("0.0000001", -3, Rounding::Down, "0.000"),
            ("7", -2, Rounding::Down, "7.00"),
            ("1E-999999", -12, Rounding::HalfEven, "0.000000000000"),
        ];
        for (input, exponent, rounding, expected) in cases {
            assert_eq!(
                loose
                    .quantize(&d(input), exponent, rounding)
                    .unwrap()
                    .format_f(),
                expected,
                "{input}"
            );
        }
    }

    #[test]
    fn quantize_reports_invalid_and_inexact() {
        let loose = ctx(false);
        assert_eq!(
            loose.quantize(&d("1E+60"), 0, Rounding::Down),
            Err(Signal::InvalidOperation)
        );
        assert_eq!(
            loose.quantize(&d("1"), -1_000_059, Rounding::Down),
            Err(Signal::InvalidOperation)
        );
        assert_eq!(
            loose.quantize(&d("1"), 1_000_000, Rounding::Down),
            Err(Signal::InvalidOperation)
        );
        let exact = ctx(true);
        assert_eq!(
            exact.quantize(&d("1.5"), 0, Rounding::Down),
            Err(Signal::Inexact)
        );
        assert_eq!(
            exact
                .quantize(&d("1.0"), 0, Rounding::Down)
                .unwrap()
                .format_f(),
            "1"
        );
    }

    #[test]
    fn subtraction_and_signs() {
        let exact = ctx(true);
        assert_eq!(exact.sub(&d("1.5"), &d("2")).unwrap().format_f(), "-0.5");
        assert_eq!(exact.sub(&d("2"), &d("2.00")).unwrap().format_f(), "0.00");
        assert!(!exact.sub(&d("2"), &d("2")).unwrap().is_negative());
        assert_eq!(exact.add(&d("-3"), &d("1.25")).unwrap().format_f(), "-1.75");
        let floor = Context {
            rounding: Rounding::Floor,
            ..ctx(true)
        };
        assert!(floor.sub(&d("2"), &d("2")).unwrap().is_negative());
    }

    #[test]
    fn scaleb_shifts_the_exponent() {
        let exact = ctx(true);
        assert_eq!(exact.scaleb(&d("12.5"), -2).unwrap().format_f(), "0.125");
        assert_eq!(
            exact.scaleb(&d("1"), 5_000_000),
            Err(Signal::InvalidOperation)
        );
        assert_eq!(exact.scaleb(&d("1"), 1_000_000), Err(Signal::Overflow));
    }

    #[test]
    fn overflow_is_an_error() {
        let exact = ctx(true);
        assert_eq!(
            exact.mul(&d("1E+600000"), &d("1E+600000")),
            Err(Signal::Overflow)
        );
        // 0은 넘쳐도 지수만 잘린다.
        assert_eq!(
            exact
                .mul(&d("0E+600000"), &d("1E+600000"))
                .unwrap()
                .exponent(),
            999_999
        );
    }
}
