//! ArchOS Wave 1 Lane A — 한국 건설 공무·원가 롱테일 「혜자」 실무 규칙 엔진 5종.
//!
//! 순수 계산(Sans-IO)만 한다. 파일·네트워크·시계를 읽지 않고, 모든 금액·요율 계산은
//! `pydecimal` 60자리 정확 10진수로 한다(`f64` 금액 연산 없음). 잘못된 입력은 모두
//! `Err(BoqError::Invalid(..))`로 거절한다(Fail-Closed).
//!
//! | 엔진 | 함수 |
//! |---|---|
//! | S#1 관급자재 × 산업안전보건관리비 1.2배 비교·설계변경 비례 | [`calc_safety_management_fee`] |
//! | S#2 준공 사후정산 비목 한도·부가세 혼입 정리 | [`audit_completion_settlement`] |
//! | A#3 공종별 하자담보책임기간 분류 | [`classify_defect_liability`], [`classify_defect_liability_report`] |
//! | S#10 하도급 부당특약 로컬 스캐너 | [`scan_unfair_subcontract_clauses`] |
//! | S#11 ESC 90일·조정기한·계약심사·86% 심의 판독 | [`evaluate_contract_clock`] |
//!
//! # 1차 출처 (2026-12-02 확인)
//! - 고용노동부고시 제2025-11호 「건설업 산업안전보건관리비 계상 및 사용기준」 제2조·제4조·별표 1·별표 1의3
//!   (law.go.kr 고시 원문 PDF `flSeq=149050349`).
//! - 건설산업기본법 시행령 제26조의2 제3항(정산 대상: 국민연금·건강보험·노인장기요양보험료),
//!   같은 시행령 별표 4(2021. 8. 3. 개정, law.go.kr `flSeq=107764757`).
//! - 하도급법 제3조의4 제2항·제3항(2025. 10. 2. 시행, 제1~3호 그 부분 무효), 시행령 제6조의4
//!   (2026. 8. 11. 시행판), 공정위 부당특약 고시 제2025-5호, 법률 제21340호(2026. 8. 11. 시행:
//!   주요 에너지 연동·지급보증 면제를 1건 1천만 원 이하로 축소).
//! - 국가계약법 시행령 제64조(계약 체결일부터 90일 이상 경과)·제65조(86% 미만 낙찰 + 누적 증액
//!   10% 이상 심의), 지방계약법 시행령 제73조·제74조 제3항(2026. 11. 24. 시행판), 시·도 계약심사
//!   업무처리 규칙(계약금액 20억 원 이상 + 설계변경 누적 10% 이상, 시·군 자체심사 5억 원).
//!
//! # 발주문과 다르게 한 점 (근거: 위 1차 출처)
//! 1. 산안비 공사종류: 발주문의 5종(일반갑·일반을·중건설·철도궤도·특수)은 2024. 7. 1. 이전 표다.
//!    현행 고시 별표 1은 4종(건축·토목·중건설·특수건설)이고 요율도 바뀌었으므로 현행 4종으로 구현했다.
//!    별표 1의 「보건관리자 선임대상」 열(기초액 없음)도 넣었다.
//! 2. 1.2배 규정: 현행 고시 제4조제1항 단서는 「두 값 중 작은 값 **이상**의 금액으로 계상」이라
//!    법정 상한이 아니라 최소 계상 기준이다. 그래서 필드 이름을 `legal_basis_fee_krw`로 두고,
//!    신고액이 기준보다 적으면 `UNDER_LEGAL_MINIMUM`(오류), 많으면 발주문의
//!    `OVER_CAP_AUDIT_CLAWBACK_RISK`(경고, 미사용분 정산 감액 위험)를 낸다.
//! 3. 하자담보 기간: 별표 4 원문대로 미장·타일 1년, 판금 1년, 냉난방 2년, 철근콘크리트(구조부 외)
//!    3년이고 7년 구간이 있다. 그래서 `Years7`을 추가했다. 전기·정보통신·소방은 별표 4가 아니라
//!    각 공사업법 시행령 소관이라 임의 분류하지 않고 `NeedsHumanClassification`으로 격리한다.
//!    「포장」·「기계설비」처럼 기간이 갈리는 단어만 있는 품목도 사람 분류로 보낸다.
//! 4. 지방 86% 미만 낙찰 증액 승인(지방계약법 시행령 제74조 제3항)도 같은 판정으로 낸다.

use crate::BoqError;
use arch_schema::{
    BoqItemView, HealthCheckReport, Severity, decimal_ctx, decimal_to_canonical, parse_decimal,
    quantize_ctx,
};
use pydecimal::{Decimal, Rounding};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// 모든 보고서에 넣는 정직 고지.
pub const HYEJA_OFFICIAL_NOTICE: &str = "보조 검증·계산 결과이며 공식 법령 해석·법률 자문·발행 효력이 없습니다. 최종 제출 전 담당자 확인이 필요합니다.";
/// 규칙 묶음 판.
pub const RULE_PACK_VERSION: &str = "rule-pack-kr-construction-2026.11";

pub const SAFETY_FEE_FORMAT: &str = "archos-hyeja-safety-fee-1";
pub const SETTLEMENT_FORMAT: &str = "archos-hyeja-settlement-1";
pub const DEFECT_LIABILITY_FORMAT: &str = "archos-hyeja-defect-liability-1";
pub const UNFAIR_CLAUSE_FORMAT: &str = "archos-hyeja-unfair-clause-1";
pub const CONTRACT_CLOCK_FORMAT: &str = "archos-hyeja-contract-clock-1";

/// 부당특약 스캐너 입력 상한(2 MiB).
pub const MAX_CONTRACT_TEXT_BYTES: usize = 2 * 1024 * 1024;
/// 부당특약 발췌 최대 글자 수(코드 포인트).
pub const EXCERPT_MAX_CHARS: usize = 220;

/// 나눗셈 자리 이동 상한. 지수가 큰 입력(`1e-90000` 등)으로 메모리를 쓰지 않게 막는다.
const MAX_DIVISION_SHIFT: i64 = 120;

/// 보고서 공통 지적 사항.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HyejaFinding {
    pub severity: Severity,
    pub code: String,
    pub message: String,
    pub amount_krw: Option<String>,
    pub statutory_reference: Option<String>,
}

fn finding(
    severity: Severity,
    code: &str,
    message: impl Into<String>,
    amount: Option<&Decimal>,
    reference: Option<&str>,
) -> HyejaFinding {
    HyejaFinding {
        severity,
        code: code.to_owned(),
        message: message.into(),
        amount_krw: amount.map(won),
        statutory_reference: reference.map(ToOwned::to_owned),
    }
}

// ============================================================================
// 정확 10진 보조 함수
// ============================================================================

fn invalid(msg: impl Into<String>) -> BoqError {
    BoqError::invalid(msg)
}

fn parse_amount(text: &str, field: &str) -> Result<Decimal, BoqError> {
    let d = parse_decimal(text)
        .map_err(|e| invalid(format!("{field}: 숫자로 읽을 수 없습니다 ({e})")))?;
    Ok(if d.is_zero() { Decimal::zero() } else { d })
}

fn parse_non_negative(text: &str, field: &str) -> Result<Decimal, BoqError> {
    let d = parse_amount(text, field)?;
    if d.is_negative() {
        return Err(invalid(format!(
            "{field}: 음수는 받을 수 없습니다 ({text})"
        )));
    }
    Ok(d)
}

fn parse_positive(text: &str, field: &str) -> Result<Decimal, BoqError> {
    let d = parse_non_negative(text, field)?;
    if d.is_zero() {
        return Err(invalid(format!("{field}: 0보다 커야 합니다 ({text})")));
    }
    Ok(d)
}

fn lit(text: &str) -> Result<Decimal, BoqError> {
    parse_decimal(text).map_err(|e| invalid(format!("내장 상수 해석 실패 {text}: {e}")))
}

/// 내부에서 만든 10진 숫자열(부호·소수점 없음)을 정수로 읽는다.
fn int_from_digits(digits: &str) -> Result<Decimal, BoqError> {
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(invalid("나눗셈: 내부 숫자열이 올바르지 않습니다"));
    }
    Decimal::parse(digits).map_err(|e| invalid(format!("나눗셈: 내부 숫자열 해석 실패: {e}")))
}

fn d_add(a: &Decimal, b: &Decimal) -> Result<Decimal, BoqError> {
    decimal_ctx()
        .add(a, b)
        .map_err(|e| invalid(format!("정확 덧셈 실패: {e}")))
}

fn d_sub(a: &Decimal, b: &Decimal) -> Result<Decimal, BoqError> {
    decimal_ctx()
        .sub(a, b)
        .map_err(|e| invalid(format!("정확 뺄셈 실패: {e}")))
}

fn d_mul(a: &Decimal, b: &Decimal) -> Result<Decimal, BoqError> {
    decimal_ctx()
        .mul(a, b)
        .map_err(|e| invalid(format!("정확 곱셈 실패: {e}")))
}

fn d_scale(value: &Decimal, shift: i64) -> Result<Decimal, BoqError> {
    decimal_ctx()
        .scaleb(value, shift)
        .map_err(|e| invalid(format!("정확 자리 이동 실패: {e}")))
}

/// 원 미만 절사(음의 무한대 쪽).
fn floor_won(d: &Decimal) -> Result<Decimal, BoqError> {
    quantize_ctx()
        .quantize(d, 0, Rounding::Floor)
        .map_err(|e| invalid(format!("원 미만 절사 실패: {e}")))
}

fn won(d: &Decimal) -> String {
    decimal_to_canonical(d)
}

fn max_zero(d: Decimal) -> Decimal {
    if d.is_negative() { Decimal::zero() } else { d }
}

/// `floor(num / den × 10^scale) × 10^-scale` (num ≥ 0, den > 0)를 긴 나눗셈으로 정확히 구한다.
fn div_floor(num: &Decimal, den: &Decimal, scale: u32) -> Result<Decimal, BoqError> {
    if num.is_negative() && !num.is_zero() {
        return Err(invalid("나눗셈: 피제수가 음수입니다"));
    }
    if den.is_zero() || den.is_negative() {
        return Err(invalid("나눗셈: 제수는 0보다 커야 합니다"));
    }
    if num.is_zero() {
        return d_scale(&Decimal::zero(), -i64::from(scale));
    }
    let shift = num
        .exponent()
        .checked_sub(den.exponent())
        .and_then(|v| v.checked_add(i64::from(scale)))
        .ok_or_else(|| invalid("나눗셈: 지수 범위를 벗어났습니다"))?;
    if shift.abs() > MAX_DIVISION_SHIFT {
        return Err(invalid("나눗셈: 자리 차이가 지원 범위를 벗어났습니다"));
    }
    let zeros = usize::try_from(shift.unsigned_abs())
        .map_err(|_| invalid("나눗셈: 자리 차이 변환 실패"))?;
    let mut n_digits = num.digits();
    let mut d_digits = den.digits();
    if shift >= 0 {
        n_digits.push_str(&"0".repeat(zeros));
    } else {
        d_digits.push_str(&"0".repeat(zeros));
    }
    let divisor = int_from_digits(&d_digits)?;
    let ten = Decimal::from_u64(10);
    let mut rem = Decimal::zero();
    let mut quotient = String::with_capacity(n_digits.len());
    for ch in n_digits.chars() {
        let digit = ch
            .to_digit(10)
            .ok_or_else(|| invalid("나눗셈: 계수 숫자가 아닙니다"))?;
        rem = d_add(&d_mul(&rem, &ten)?, &Decimal::from_u64(u64::from(digit)))?;
        let mut q: u8 = 0;
        while rem >= divisor {
            rem = d_sub(&rem, &divisor)?;
            q = q.saturating_add(1);
        }
        quotient.push(char::from(b'0'.saturating_add(q)));
    }
    let trimmed = quotient.trim_start_matches('0');
    let q_int = if trimmed.is_empty() {
        Decimal::zero()
    } else {
        int_from_digits(trimmed)?
    };
    d_scale(&q_int, -i64::from(scale))
}

/// |part| / whole × 100 을 소수 2자리 반올림(HALF_UP)한 뒤 부호를 붙인 글. whole > 0.
fn share_pct_2(part: &Decimal, whole: &Decimal) -> Result<String, BoqError> {
    let scaled = d_mul(&part.abs(), &Decimal::from_u64(100))?;
    let q3 = div_floor(&scaled, whole, 3)?;
    let rounded = quantize_ctx()
        .quantize(&q3, -2, Rounding::HalfUp)
        .map_err(|e| invalid(format!("백분율 반올림 실패: {e}")))?;
    Ok(signed_fixed(
        &rounded,
        part.is_negative() && !part.is_zero(),
    ))
}

/// |part| / whole × 100 을 소수 2자리에서 0 쪽으로 버린 뒤 부호를 붙인 글. whole > 0.
fn rate_pct_trunc_2(part: &Decimal, whole: &Decimal) -> Result<String, BoqError> {
    let scaled = d_mul(&part.abs(), &Decimal::from_u64(100))?;
    let q2 = div_floor(&scaled, whole, 2)?;
    Ok(signed_fixed(&q2, part.is_negative() && !part.is_zero()))
}

fn signed_fixed(value: &Decimal, negative: bool) -> String {
    let text = value.format_f();
    if negative && !value.is_zero() {
        format!("-{text}")
    } else {
        text
    }
}

// ============================================================================
// S#1 산업안전보건관리비: 관급자재 1.2배 비교 + 설계변경 비례 재산정
// ============================================================================

const SAFETY_RATE_TABLE_BASIS: &str = "고용노동부고시 제2025-11호 「건설업 산업안전보건관리비 계상 및 사용기준」 제4조제1항·별표 1 (제2024-53호 부칙: 2025-01-01 이후 새로 체결하는 계약부터 적용)";
const SAFETY_CAP_RULE: &str = "고시 제4조제1항 단서: 발주자가 재료를 제공하는 경우 그 재료비를 대상액에 포함해 산출한 금액과 제외해 산출한 금액의 1.2배를 비교해 그 중 작은 값 이상으로 계상";
const SAFETY_CHANGE_ORDER_RULE: &str = "고시 제4조제5항·별표 1의3: 설계변경 후 산안비 = 설계변경 전 산안비 + 설계변경 전 산안비 × (변경 후 대상액 - 변경 전 대상액) / 변경 전 대상액 (도급계약서상 대상액 기준). 공사금액이 800억 원 이상으로 증액되면 별표 1의3이 아니라 재계상 대상";
const BAND_LOW_LIMIT_KRW: &str = "500000000";
const BAND_HIGH_LIMIT_KRW: &str = "5000000000";
const CAP_MULTIPLIER: &str = "1.2";

/// 고시 별표 5 공사종류(현행 4종).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SafetyWorkType {
    /// 건축공사
    Building,
    /// 토목공사
    Civil,
    /// 중건설공사
    Heavy,
    /// 특수건설공사(분리발주·독립 시행 조경·전기·정보통신·소방·국가유산수리 등)
    Special,
}

struct SafetyRateRow {
    under_500m_pct: &'static str,
    mid_pct: &'static str,
    mid_base_krw: &'static str,
    at_least_5b_pct: &'static str,
    health_manager_pct: &'static str,
}

impl SafetyWorkType {
    #[must_use]
    pub fn label_ko(self) -> &'static str {
        match self {
            Self::Building => "건축공사",
            Self::Civil => "토목공사",
            Self::Heavy => "중건설공사",
            Self::Special => "특수건설공사",
        }
    }

    fn rate_row(self) -> SafetyRateRow {
        match self {
            Self::Building => SafetyRateRow {
                under_500m_pct: "3.11",
                mid_pct: "2.28",
                mid_base_krw: "4325000",
                at_least_5b_pct: "2.37",
                health_manager_pct: "2.64",
            },
            Self::Civil => SafetyRateRow {
                under_500m_pct: "3.15",
                mid_pct: "2.53",
                mid_base_krw: "3300000",
                at_least_5b_pct: "2.60",
                health_manager_pct: "2.73",
            },
            Self::Heavy => SafetyRateRow {
                under_500m_pct: "3.64",
                mid_pct: "3.05",
                mid_base_krw: "2975000",
                at_least_5b_pct: "3.11",
                health_manager_pct: "3.39",
            },
            Self::Special => SafetyRateRow {
                under_500m_pct: "2.07",
                mid_pct: "1.59",
                mid_base_krw: "2450000",
                at_least_5b_pct: "1.64",
                health_manager_pct: "1.78",
            },
        }
    }
}

/// 대상액 구간.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SafetyBand {
    Under500M,
    From500MUnder5B,
    AtLeast5B,
    HealthManagerTarget,
}

/// 설계변경 비례식 입력(별표 1의3).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SafetyChangeOrderInput {
    /// 설계변경 전 도급계약서상 대상액(> 0).
    pub original_target_krw: String,
    /// 설계변경 전 산안비 계상액.
    pub original_fee_krw: String,
    /// 설계변경 후 도급계약서상 대상액.
    pub changed_target_krw: String,
    /// 설계변경 전 총공사금액(선택, 미입력 시 `original_target_krw`를 하한으로 사용).
    #[serde(default)]
    pub original_total_construction_cost_krw: Option<String>,
    /// 설계변경 후 총공사금액(선택, 미입력 시 `changed_target_krw`를 하한으로 사용; 800억 원 이상 증액 도달 시 고시 제4조제1항 재계상 판정).
    #[serde(default)]
    pub changed_total_construction_cost_krw: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SafetyFeeInput {
    pub work_type: SafetyWorkType,
    /// 재료비(직접재료비 + 간접재료비, 관급자재 제외).
    pub material_cost_krw: String,
    pub direct_labor_cost_krw: String,
    /// 발주자가 제공하는 재료비(관급자재, 도급자 설치분) 또는 완제품 가액.
    pub owner_supplied_material_cost_krw: String,
    /// 산업안전보건법 시행령 별표 5 보건관리자 선임대상 공사 여부(별표 1 마지막 열).
    pub health_manager_target: bool,
    pub declared_safety_fee_krw: Option<String>,
    pub change_order_input: Option<SafetyChangeOrderInput>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SafetyFeeComponent {
    pub target_amount_krw: String,
    pub band: SafetyBand,
    pub applied_rate_pct: String,
    pub base_amount_krw: String,
    /// 절사 전 정확 금액.
    pub exact_fee_krw: String,
    /// 원 미만 절사 금액.
    pub fee_krw: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SafetyChangeOrderResult {
    pub original_target_krw: String,
    pub original_fee_krw: String,
    pub changed_target_krw: String,
    /// 대상액 증감 비율(%), 소수 2자리 0 쪽 버림(표시용).
    pub target_change_ratio_pct: String,
    pub fee_delta_krw: String,
    pub recalculated_fee_krw: String,
    pub basis: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SafetyFeeReport {
    pub format: String,
    pub rule_pack_version: String,
    pub official_notice: String,
    pub rate_table_basis: String,
    pub work_type: SafetyWorkType,
    pub work_type_label: String,
    /// (재료비 + 직접노무비 + 관급자재비) 기준 산출액.
    pub with_owner_supplied: SafetyFeeComponent,
    /// (재료비 + 직접노무비) 기준 산출액.
    pub without_owner_supplied: SafetyFeeComponent,
    /// `without_owner_supplied`의 절사 전 금액 × 1.2, 원 미만 절사.
    pub without_owner_cap_1_2x_krw: String,
    /// 고시상 최소 계상 기준액 = min(관급 포함 산출액, 관급 제외 × 1.2).
    pub legal_basis_fee_krw: String,
    pub legal_basis_rule: String,
    /// 관급자재가 커서 1.2배 값이 더 작아진 경우 참.
    pub cap_1_2x_triggered: bool,
    pub declared_safety_fee_krw: Option<String>,
    /// 신고액 - 기준액(> 0일 때만).
    pub excess_krw: Option<String>,
    /// 기준액 - 신고액(> 0일 때만).
    pub shortfall_krw: Option<String>,
    pub change_order: Option<SafetyChangeOrderResult>,
    pub findings: Vec<HyejaFinding>,
}

fn safety_component(
    work_type: SafetyWorkType,
    target: &Decimal,
    health_manager_target: bool,
) -> Result<(SafetyFeeComponent, Decimal), BoqError> {
    let row = work_type.rate_row();
    let low = lit(BAND_LOW_LIMIT_KRW)?;
    let high = lit(BAND_HIGH_LIMIT_KRW)?;
    let (band, rate_pct, base) = if health_manager_target {
        (SafetyBand::HealthManagerTarget, row.health_manager_pct, "0")
    } else if *target < low {
        (SafetyBand::Under500M, row.under_500m_pct, "0")
    } else if *target < high {
        (SafetyBand::From500MUnder5B, row.mid_pct, row.mid_base_krw)
    } else {
        (SafetyBand::AtLeast5B, row.at_least_5b_pct, "0")
    };
    let rate = d_scale(&lit(rate_pct)?, -2)?;
    let exact = d_add(&d_mul(target, &rate)?, &lit(base)?)?;
    let fee = floor_won(&exact)?;
    Ok((
        SafetyFeeComponent {
            target_amount_krw: won(target),
            band,
            applied_rate_pct: rate_pct.to_owned(),
            base_amount_krw: base.to_owned(),
            exact_fee_krw: won(&exact),
            fee_krw: won(&fee),
        },
        exact,
    ))
}

const SAFETY_CHANGE_ORDER_80B_THRESHOLD_KRW: &str = "80000000000";
const SAFETY_CIVIL_HEALTH_MANAGER_THRESHOLD_KRW: &str = "100000000000";

fn safety_change_order(
    work_type: SafetyWorkType,
    health_manager_target: bool,
    input: &SafetyChangeOrderInput,
) -> Result<(SafetyChangeOrderResult, Option<HyejaFinding>, bool), BoqError> {
    let original_target = parse_positive(
        &input.original_target_krw,
        "change_order_input.original_target_krw",
    )?;
    let original_fee = parse_non_negative(
        &input.original_fee_krw,
        "change_order_input.original_fee_krw",
    )?;
    let changed_target = parse_non_negative(
        &input.changed_target_krw,
        "change_order_input.changed_target_krw",
    )?;
    let original_total = input
        .original_total_construction_cost_krw
        .as_deref()
        .map(|t| parse_non_negative(t, "change_order_input.original_total_construction_cost_krw"))
        .transpose()?;
    let changed_total = input
        .changed_total_construction_cost_krw
        .as_deref()
        .map(|t| parse_non_negative(t, "change_order_input.changed_total_construction_cost_krw"))
        .transpose()?;

    if let Some(ref orig_tot) = original_total
        && *orig_tot < original_target
    {
        return Err(invalid(
            "change_order_input.original_total_construction_cost_krw는 original_target_krw 이상이어야 합니다",
        ));
    }
    if let Some(ref chg_tot) = changed_total
        && *chg_tot < changed_target
    {
        return Err(invalid(
            "change_order_input.changed_total_construction_cost_krw는 changed_target_krw 이상이어야 합니다",
        ));
    }

    let original_total_eff = original_total.as_ref().unwrap_or(&original_target);
    let changed_total_eff = changed_total.as_ref().unwrap_or(&changed_target);
    let target_delta = d_sub(&changed_target, &original_target)?;
    let threshold_80b = lit(SAFETY_CHANGE_ORDER_80B_THRESHOLD_KRW)?;
    let threshold_100b = lit(SAFETY_CIVIL_HEALTH_MANAGER_THRESHOLD_KRW)?;

    // Fable P1-02 / COS Audit #5 P1-04: trigger Article 4(1) recalculation ONLY when an increase
    // crosses from < 80B KRW to >= 80B KRW (never on decreases that were already >= 80B, and never
    // bypassed by omitting changed_total when changed_target alone is >= 80B).
    if *original_total_eff < threshold_80b && *changed_total_eff >= threshold_80b {
        // Industrial Safety & Health Act Enforcement Decree Annex 5: Civil health manager threshold
        // is 100B KRW, while Building/Heavy/Special is 80B KRW.
        let use_health_manager_rate = health_manager_target
            || match work_type {
                SafetyWorkType::Civil => *changed_total_eff >= threshold_100b,
                SafetyWorkType::Building | SafetyWorkType::Heavy | SafetyWorkType::Special => {
                    *changed_total_eff >= threshold_80b
                }
            };
        let (comp, exact) = safety_component(work_type, &changed_target, use_health_manager_rate)?;
        let recalculated = floor_won(&exact)?;
        let delta = d_sub(&recalculated, &original_fee)?;
        let rate_label = match comp.band {
            SafetyBand::HealthManagerTarget => "보건관리자 선임대상 요율",
            SafetyBand::AtLeast5B => "50억 원 이상 일반 요율",
            SafetyBand::From500MUnder5B => "5억~50억 원 미만 구간 요율",
            SafetyBand::Under500M => "5억 원 미만 구간 요율",
        };
        let note = finding(
            Severity::Warning,
            "SAFETY_CHANGE_ORDER_80B_RECALC_APPLIED",
            format!(
                "설계변경 증액으로 총공사금액(하한 포함)이 {}원에서 {}원으로 800억 원 이상에 도달해 단순 비례식 대신 고시 제4조제1항({} {}%) 재계상을 적용했습니다.",
                won(original_total_eff),
                won(changed_total_eff),
                rate_label,
                comp.applied_rate_pct
            ),
            Some(&recalculated),
            Some(SAFETY_CHANGE_ORDER_RULE),
        );
        return Ok((
            SafetyChangeOrderResult {
                original_target_krw: won(&original_target),
                original_fee_krw: won(&original_fee),
                changed_target_krw: won(&changed_target),
                target_change_ratio_pct: rate_pct_trunc_2(&target_delta, &original_target)?,
                fee_delta_krw: won(&delta),
                recalculated_fee_krw: won(&recalculated),
                basis: format!(
                    "{SAFETY_CHANGE_ORDER_RULE} (800억 원 이상 증액 예외: 제4조제1항 {} {}% 재계상 적용)",
                    rate_label, comp.applied_rate_pct
                ),
            },
            Some(note),
            true,
        ));
    }

    let numerator = d_mul(&original_fee, &changed_target)?;
    let recalculated = div_floor(&numerator, &original_target, 0)?;
    let delta = d_sub(&recalculated, &original_fee)?;
    Ok((
        SafetyChangeOrderResult {
            original_target_krw: won(&original_target),
            original_fee_krw: won(&original_fee),
            changed_target_krw: won(&changed_target),
            target_change_ratio_pct: rate_pct_trunc_2(&target_delta, &original_target)?,
            fee_delta_krw: won(&delta),
            recalculated_fee_krw: won(&recalculated),
            basis: SAFETY_CHANGE_ORDER_RULE.to_owned(),
        },
        None,
        false,
    ))
}

/// 관급자재(도급자 설치분)가 있는 공사의 산업안전보건관리비 최소 계상 기준액과 1.2배 비교,
/// 설계변경 비례 재산정을 정확 10진수로 계산한다.
///
/// # Errors
/// 숫자가 아니거나 음수인 금액, 설계변경 전 대상액이 0 이하인 경우 `BoqError::Invalid`.
pub fn calc_safety_management_fee(input: &SafetyFeeInput) -> Result<SafetyFeeReport, BoqError> {
    let material = parse_non_negative(&input.material_cost_krw, "material_cost_krw")?;
    let labor = parse_non_negative(&input.direct_labor_cost_krw, "direct_labor_cost_krw")?;
    let owner = parse_non_negative(
        &input.owner_supplied_material_cost_krw,
        "owner_supplied_material_cost_krw",
    )?;
    let declared = input
        .declared_safety_fee_krw
        .as_deref()
        .map(|t| parse_non_negative(t, "declared_safety_fee_krw"))
        .transpose()?;
    let change_order_pair = input
        .change_order_input
        .as_ref()
        .map(|co| safety_change_order(input.work_type, input.health_manager_target, co))
        .transpose()?;
    let (change_order, change_order_finding, change_order_used_80b_recalc) = match change_order_pair
    {
        Some((res, f, used_80b)) => (Some(res), f, used_80b),
        None => (None, None, false),
    };

    let without_target = d_add(&material, &labor)?;
    let with_target = d_add(&without_target, &owner)?;
    if with_target.is_zero() {
        return Err(invalid("산업안전보건관리비 대상액은 0보다 커야 합니다"));
    }
    let (with_component, with_exact) =
        safety_component(input.work_type, &with_target, input.health_manager_target)?;
    let (without_component, without_exact) = safety_component(
        input.work_type,
        &without_target,
        input.health_manager_target,
    )?;
    let with_fee = floor_won(&with_exact)?;
    let cap = floor_won(&d_mul(&without_exact, &lit(CAP_MULTIPLIER)?)?)?;

    let owner_supplied = !owner.is_zero();
    let cap_triggered = owner_supplied && cap < with_fee;
    let basis = if cap_triggered {
        cap.clone()
    } else {
        with_fee.clone()
    };

    let mut findings = Vec::new();
    if let Some(co_finding) = change_order_finding {
        findings.push(co_finding);
    }
    if cap_triggered {
        let saved = d_sub(&with_fee, &cap)?;
        findings.push(finding(
            Severity::Info,
            "CAP_1_2X_APPLIED",
            format!(
                "관급자재 포함 산출액 {}원이 관급자재 제외 산출액의 1.2배 {}원보다 커서 1.2배 값이 최소 계상 기준이 됩니다.",
                won(&with_fee),
                won(&cap)
            ),
            Some(&saved),
            Some(SAFETY_CAP_RULE),
        ));
    }
    let mut excess = None;
    let mut shortfall = None;
    if let Some(declared) = &declared {
        if *declared < basis {
            let gap = d_sub(&basis, declared)?;
            findings.push(finding(
                Severity::Error,
                "UNDER_LEGAL_MINIMUM",
                format!(
                    "신고 산안비 {}원이 고시상 최소 계상 기준 {}원보다 {}원 적습니다(계상 부족).",
                    won(declared),
                    won(&basis),
                    won(&gap)
                ),
                Some(&gap),
                Some(SAFETY_CAP_RULE),
            ));
            shortfall = Some(won(&gap));
        } else if *declared > basis {
            let gap = d_sub(declared, &basis)?;
            findings.push(finding(
                Severity::Warning,
                "OVER_CAP_AUDIT_CLAWBACK_RISK",
                format!(
                    "신고 산안비 {}원이 기준액 {}원보다 {}원 많습니다. 고시는 「기준액 이상 계상」이라 초과 자체가 위법은 아니지만, 관급자재 1.2배 비교를 거치지 않은 과다 계상은 감사 지적과 미사용분 정산 감액(환수) 위험이 있습니다.",
                    won(declared),
                    won(&basis),
                    won(&gap)
                ),
                Some(&gap),
                Some(SAFETY_CAP_RULE),
            ));
            excess = Some(won(&gap));
        }
    }
    if let Some(co) = &change_order {
        let label = if change_order_used_80b_recalc {
            "설계변경 800억 원 이상 증액 제4조제1항 재계상"
        } else {
            "설계변경 비례식 재산정"
        };
        findings.push(finding(
            Severity::Info,
            "CHANGE_ORDER_RECALCULATED",
            format!(
                "{}: {}원 → {}원 (증감 {}원, 대상액 증감률 {}%).",
                label,
                co.original_fee_krw,
                co.recalculated_fee_krw,
                co.fee_delta_krw,
                co.target_change_ratio_pct
            ),
            None,
            Some(SAFETY_CHANGE_ORDER_RULE),
        ));
    }

    Ok(SafetyFeeReport {
        format: SAFETY_FEE_FORMAT.to_owned(),
        rule_pack_version: RULE_PACK_VERSION.to_owned(),
        official_notice: HYEJA_OFFICIAL_NOTICE.to_owned(),
        rate_table_basis: SAFETY_RATE_TABLE_BASIS.to_owned(),
        work_type: input.work_type,
        work_type_label: input.work_type.label_ko().to_owned(),
        with_owner_supplied: with_component,
        without_owner_supplied: without_component,
        without_owner_cap_1_2x_krw: won(&cap),
        legal_basis_fee_krw: won(&basis),
        legal_basis_rule: SAFETY_CAP_RULE.to_owned(),
        cap_1_2x_triggered: cap_triggered,
        declared_safety_fee_krw: declared.as_ref().map(won),
        excess_krw: excess,
        shortfall_krw: shortfall,
        change_order,
        findings,
    })
}

// ============================================================================
// S#2 준공 사후정산: 비목 한도 캡 + 부가세 혼입 정리 + 비정산 비목 방어
// ============================================================================

const NON_SETTLEMENT_REFERENCE: &str = "건설산업기본법 시행령 제26조의2 제3항(실제 지출액 초과분 정산 대상은 국민연금·건강보험·노인장기요양보험료로 한정 열거, 산재·고용보험료는 미포함)";
const SOCIAL_INSURANCE_REFERENCE: &str = "건설산업기본법 시행령 제26조의2 제3항, 정부 입찰·계약 집행기준 제93조·제94조(입찰공고에 고지된 금액 범위 안에서 납입확인서로 정산)";

/// 정산 비목.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SettlementItemKind {
    HealthInsurance,
    NationalPension,
    LongTermCare,
    SafetyManagement,
    EnvironmentConservation,
    RetirementMutualAid,
    IndustrialAccidentInsurance,
    EmploymentInsurance,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SettlementClass {
    SettlementEligible,
    NonSettlementFixed,
}

impl SettlementItemKind {
    #[must_use]
    pub fn class(self) -> SettlementClass {
        match self {
            Self::IndustrialAccidentInsurance | Self::EmploymentInsurance => {
                SettlementClass::NonSettlementFixed
            }
            _ => SettlementClass::SettlementEligible,
        }
    }

    #[must_use]
    pub fn label_ko(self) -> &'static str {
        match self {
            Self::HealthInsurance => "국민건강보험료",
            Self::NationalPension => "국민연금보험료",
            Self::LongTermCare => "노인장기요양보험료",
            Self::SafetyManagement => "산업안전보건관리비",
            Self::EnvironmentConservation => "환경보전비",
            Self::RetirementMutualAid => "건설근로자 퇴직공제부금비",
            Self::IndustrialAccidentInsurance => "산재보험료",
            Self::EmploymentInsurance => "고용보험료",
        }
    }

    fn reference(self) -> &'static str {
        match self {
            Self::HealthInsurance | Self::NationalPension | Self::LongTermCare => {
                SOCIAL_INSURANCE_REFERENCE
            }
            Self::SafetyManagement => {
                "산업안전보건법 제72조·고용노동부고시 제2025-11호(목적 외 사용 금지, 사용내역 확인 후 정산 — 세부 조항은 계약조건 확인)"
            }
            Self::EnvironmentConservation => {
                "환경보전비(환경관리비) — 계약조건·발주기관 기준에 따른 사용내역 정산(세부 조항은 담당자 확인)"
            }
            Self::RetirementMutualAid => {
                "건설근로자 퇴직공제부금비 — 계약조건·발주기관 기준에 따른 납부실적 정산(세부 조항은 담당자 확인)"
            }
            Self::IndustrialAccidentInsurance | Self::EmploymentInsurance => {
                NON_SETTLEMENT_REFERENCE
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettlementLineInput {
    pub item: SettlementItemKind,
    /// 도급 산출내역서 계상액.
    pub contract_budget_krw: String,
    /// 영수증·납입확인서 제출액.
    pub receipt_amount_krw: String,
    /// 제출액에 부가세 10%가 섞여 있는가.
    pub receipt_includes_vat: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompletionSettlementInput {
    pub lines: Vec<SettlementLineInput>,
    /// 이 비목들에 대한 선금 미정산 공제액.
    pub unsettled_advance_deduction_krw: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettlementLineResult {
    pub item: SettlementItemKind,
    pub item_label: String,
    pub settlement_class: SettlementClass,
    pub contract_budget_krw: String,
    pub receipt_amount_krw: String,
    pub receipt_includes_vat: bool,
    pub vat_stripped_krw: String,
    pub clean_supply_amount_krw: String,
    /// 정산 인정액.
    pub recognized_amount_krw: String,
    /// 발주자에게 돌려줄(감액될) 금액.
    pub refund_to_owner_krw: String,
    /// 도급 한도를 넘어 회수할 수 없는 지출.
    pub over_budget_unrecoverable_krw: String,
    /// 정산 비대상 비목에서 실비 감액을 막아야 할 금액.
    pub protected_amount_krw: String,
    pub flags: Vec<String>,
    pub statutory_reference: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompletionSettlementReport {
    pub format: String,
    pub rule_pack_version: String,
    pub official_notice: String,
    pub lines: Vec<SettlementLineResult>,
    pub total_contract_budget_krw: String,
    pub total_receipt_amount_krw: String,
    pub total_vat_stripped_krw: String,
    pub total_clean_supply_amount_krw: String,
    pub total_recognized_amount_krw: String,
    pub total_refund_to_owner_krw: String,
    pub total_over_budget_unrecoverable_krw: String,
    pub total_protected_amount_krw: String,
    pub unsettled_advance_deduction_krw: String,
    /// 인정액 합계 - 선금 미정산 공제액(음수면 반환 대상).
    pub net_settlement_payable_krw: String,
    pub findings: Vec<HyejaFinding>,
}

struct SettlementTotals {
    budget: Decimal,
    receipt: Decimal,
    vat: Decimal,
    clean: Decimal,
    recognized: Decimal,
    refund: Decimal,
    over: Decimal,
    protected: Decimal,
}

/// 준공 사후정산 비목별 인정액·감액·초과 지출·부가세 혼입을 정확 10진수로 정리한다.
///
/// # Errors
/// 비목이 없거나 같은 비목이 두 번 나오거나, 금액이 숫자가 아니거나 음수이면 `BoqError::Invalid`.
pub fn audit_completion_settlement(
    input: &CompletionSettlementInput,
) -> Result<CompletionSettlementReport, BoqError> {
    if input.lines.is_empty() {
        return Err(invalid("정산 비목이 하나도 없습니다"));
    }
    let mut seen = BTreeSet::new();
    for line in &input.lines {
        if !seen.insert(line.item) {
            return Err(invalid(format!(
                "같은 정산 비목이 두 번 들어왔습니다: {}",
                line.item.label_ko()
            )));
        }
    }
    let advance = input
        .unsettled_advance_deduction_krw
        .as_deref()
        .map(|t| parse_non_negative(t, "unsettled_advance_deduction_krw"))
        .transpose()?
        .unwrap_or_else(Decimal::zero);

    let ten = Decimal::from_u64(10);
    let eleven = Decimal::from_u64(11);
    let mut totals = SettlementTotals {
        budget: Decimal::zero(),
        receipt: Decimal::zero(),
        vat: Decimal::zero(),
        clean: Decimal::zero(),
        recognized: Decimal::zero(),
        refund: Decimal::zero(),
        over: Decimal::zero(),
        protected: Decimal::zero(),
    };
    let mut lines = Vec::with_capacity(input.lines.len());
    let mut findings = Vec::new();

    for line in &input.lines {
        let label = line.item.label_ko();
        let budget = parse_non_negative(
            &line.contract_budget_krw,
            &format!("{label}.contract_budget_krw"),
        )?;
        let receipt = parse_non_negative(
            &line.receipt_amount_krw,
            &format!("{label}.receipt_amount_krw"),
        )?;
        let mut flags = Vec::new();
        let (clean, vat) = if line.receipt_includes_vat {
            let supply = div_floor(&d_mul(&receipt, &ten)?, &eleven, 0)?;
            let vat = d_sub(&receipt, &supply)?;
            flags.push("VAT_MIXIN_CLEANED".to_owned());
            findings.push(finding(
                Severity::Info,
                "VAT_MIXIN_CLEANED",
                format!(
                    "{label}: 영수증 {}원에서 부가세 {}원을 분리해 공급가액 {}원으로 정산합니다(공급가액 = floor(영수증액 × 10/11)).",
                    won(&receipt),
                    won(&vat),
                    won(&supply)
                ),
                Some(&vat),
                None,
            ));
            (supply, vat)
        } else {
            (receipt.clone(), Decimal::zero())
        };

        let class = line.item.class();
        let (recognized, refund, over, protected) = match class {
            SettlementClass::SettlementEligible => {
                if clean <= budget {
                    (
                        clean.clone(),
                        d_sub(&budget, &clean)?,
                        Decimal::zero(),
                        Decimal::zero(),
                    )
                } else {
                    (
                        budget.clone(),
                        Decimal::zero(),
                        d_sub(&clean, &budget)?,
                        Decimal::zero(),
                    )
                }
            }
            SettlementClass::NonSettlementFixed => {
                flags.push("NON_SETTLEMENT_FIXED".to_owned());
                let over = max_zero(d_sub(&clean, &budget)?);
                let protected = max_zero(d_sub(&budget, &clean)?);
                (budget.clone(), Decimal::zero(), over, protected)
            }
        };
        if !over.is_zero() {
            flags.push("OVER_BUDGET_UNRECOVERABLE".to_owned());
            findings.push(finding(
                Severity::Warning,
                "OVER_BUDGET_UNRECOVERABLE",
                format!(
                    "{label}: 공급가액 {}원이 도급 계상액 {}원을 넘어 초과분 {}원은 정산으로 회수할 수 없습니다(도급 한도 캡).",
                    won(&clean),
                    won(&budget),
                    won(&over)
                ),
                Some(&over),
                Some(line.item.reference()),
            ));
        }
        if !refund.is_zero() {
            flags.push("REFUND_TO_OWNER".to_owned());
        }
        if !protected.is_zero() {
            flags.push("NON_SETTLEMENT_PROTECTED_ITEM".to_owned());
            findings.push(finding(
                Severity::Warning,
                "NON_SETTLEMENT_PROTECTED_ITEM",
                format!(
                    "{label}은(는) 사후정산 대상이 아닙니다. 실제 납부액 {}원이 계상액 {}원보다 적어도 차액 {}원을 실비 감액 정산하려 하면 근거 조항을 들어 이의를 제기하세요(계약서에 별도 정산 약정이 있으면 그 약정을 따로 검토).",
                    won(&clean),
                    won(&budget),
                    won(&protected)
                ),
                Some(&protected),
                Some(NON_SETTLEMENT_REFERENCE),
            ));
        }

        totals.budget = d_add(&totals.budget, &budget)?;
        totals.receipt = d_add(&totals.receipt, &receipt)?;
        totals.vat = d_add(&totals.vat, &vat)?;
        totals.clean = d_add(&totals.clean, &clean)?;
        totals.recognized = d_add(&totals.recognized, &recognized)?;
        totals.refund = d_add(&totals.refund, &refund)?;
        totals.over = d_add(&totals.over, &over)?;
        totals.protected = d_add(&totals.protected, &protected)?;

        lines.push(SettlementLineResult {
            item: line.item,
            item_label: label.to_owned(),
            settlement_class: class,
            contract_budget_krw: won(&budget),
            receipt_amount_krw: won(&receipt),
            receipt_includes_vat: line.receipt_includes_vat,
            vat_stripped_krw: won(&vat),
            clean_supply_amount_krw: won(&clean),
            recognized_amount_krw: won(&recognized),
            refund_to_owner_krw: won(&refund),
            over_budget_unrecoverable_krw: won(&over),
            protected_amount_krw: won(&protected),
            flags,
            statutory_reference: line.item.reference().to_owned(),
        });
    }

    let net = d_sub(&totals.recognized, &advance)?;
    if net.is_negative() && !net.is_zero() {
        findings.push(finding(
            Severity::Warning,
            "ADVANCE_EXCEEDS_RECOGNIZED",
            format!(
                "선금 미정산 공제액 {}원이 정산 인정액 합계 {}원보다 커서 {}원을 반환해야 할 수 있습니다.",
                won(&advance),
                won(&totals.recognized),
                won(&net.abs())
            ),
            Some(&net.abs()),
            None,
        ));
    }

    Ok(CompletionSettlementReport {
        format: SETTLEMENT_FORMAT.to_owned(),
        rule_pack_version: RULE_PACK_VERSION.to_owned(),
        official_notice: HYEJA_OFFICIAL_NOTICE.to_owned(),
        lines,
        total_contract_budget_krw: won(&totals.budget),
        total_receipt_amount_krw: won(&totals.receipt),
        total_vat_stripped_krw: won(&totals.vat),
        total_clean_supply_amount_krw: won(&totals.clean),
        total_recognized_amount_krw: won(&totals.recognized),
        total_refund_to_owner_krw: won(&totals.refund),
        total_over_budget_unrecoverable_krw: won(&totals.over),
        total_protected_amount_krw: won(&totals.protected),
        unsettled_advance_deduction_krw: won(&advance),
        net_settlement_payable_krw: won(&net),
        findings,
    })
}

// ============================================================================
// A#3 공종별 하자담보책임기간 분류 (건설산업기본법 시행령 별표 4)
// ============================================================================

const WARRANTY_TABLE_BASIS: &str = "건설산업기본법 제28조, 같은 법 시행령 제30조·별표 4(2021. 8. 3. 개정) 건설공사의 종류별 하자담보책임기간";

/// 하자담보책임기간 구간.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum DefectWarrantyTier {
    #[serde(rename = "YEARS_1")]
    Years1,
    #[serde(rename = "YEARS_2")]
    Years2,
    #[serde(rename = "YEARS_3")]
    Years3,
    #[serde(rename = "YEARS_5")]
    Years5,
    #[serde(rename = "YEARS_7")]
    Years7,
    #[serde(rename = "YEARS_10")]
    Years10,
    #[serde(rename = "NEEDS_HUMAN_CLASSIFICATION")]
    NeedsHumanClassification,
}

const ALL_TIERS: [DefectWarrantyTier; 7] = [
    DefectWarrantyTier::Years1,
    DefectWarrantyTier::Years2,
    DefectWarrantyTier::Years3,
    DefectWarrantyTier::Years5,
    DefectWarrantyTier::Years7,
    DefectWarrantyTier::Years10,
    DefectWarrantyTier::NeedsHumanClassification,
];

impl DefectWarrantyTier {
    #[must_use]
    pub fn years(self) -> Option<u8> {
        match self {
            Self::Years1 => Some(1),
            Self::Years2 => Some(2),
            Self::Years3 => Some(3),
            Self::Years5 => Some(5),
            Self::Years7 => Some(7),
            Self::Years10 => Some(10),
            Self::NeedsHumanClassification => None,
        }
    }
}

/// 건축물 구조부 판정에 필요한 맥락(별표 4 제14호).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum StructureScale {
    /// 대형공공성 건축물(공동주택·종합병원·관광숙박시설·문화 및 집회시설·대규모 점포·16층 이상).
    LargePublicBuilding,
    /// 그 밖의 건축물.
    OrdinaryBuilding,
    /// 모름(구조부 기간이 5년/10년으로 갈리면 사람 분류).
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DefectClassificationContext {
    pub structure_scale: StructureScale,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DefectItemClassification {
    pub row: u32,
    pub line_key: String,
    pub path: Vec<String>,
    pub name: String,
    pub spec: String,
    pub amount_krw: String,
    /// `RECOMPUTED_TOTAL` / `DECLARED_TOTAL` / `MISSING`.
    pub amount_source: String,
    pub tier: DefectWarrantyTier,
    pub warranty_years: Option<u8>,
    pub candidate_tiers: Vec<DefectWarrantyTier>,
    pub matched_rules: Vec<String>,
    pub reason_codes: Vec<String>,
    pub statutory_references: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DefectTierTotal {
    pub tier: DefectWarrantyTier,
    pub warranty_years: Option<u8>,
    pub item_count: usize,
    pub amount_krw: String,
    /// 전체 대비 구성비(%), 소수 2자리 HALF_UP. 전체가 0 이하이면 `None`.
    pub share_pct: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DefectLiabilityReport {
    pub format: String,
    pub rule_pack_version: String,
    pub official_notice: String,
    pub table_basis: String,
    pub structure_scale: StructureScale,
    pub total_item_count: usize,
    pub total_boq_amount_krw: String,
    pub tier_totals: Vec<DefectTierTotal>,
    /// sum(tier_totals.amount) == total_boq_amount 인가.
    pub conservation_ok: bool,
    pub needs_human_count: usize,
    pub needs_human_amount_krw: String,
    pub items_without_amount: usize,
    pub items: Vec<DefectItemClassification>,
    pub findings: Vec<HyejaFinding>,
}

struct WarrantyRule {
    id: &'static str,
    tier: DefectWarrantyTier,
    reference: &'static str,
    keywords: &'static [&'static str],
}

const WARRANTY_RULES: &[WarrantyRule] = &[
    WarrantyRule {
        id: "S15_01_INTERIOR",
        tier: DefectWarrantyTier::Years1,
        reference: "별표 4 제15호① 실내건축 1년",
        keywords: &[
            "실내건축",
            "실내의장",
            "수장",
            "도배",
            "벽지",
            "석고보드",
            "마루",
        ],
    },
    WarrantyRule {
        id: "S15_02_EARTHWORK",
        tier: DefectWarrantyTier::Years2,
        reference: "별표 4 제15호② 토공 2년",
        keywords: &["토공", "터파기", "되메우기", "성토", "절토", "잔토"],
    },
    WarrantyRule {
        id: "S15_03_PLASTER_TILE",
        tier: DefectWarrantyTier::Years1,
        reference: "별표 4 제15호③ 미장·타일 1년",
        keywords: &["미장", "타일"],
    },
    WarrantyRule {
        id: "S15_04_WATERPROOF",
        tier: DefectWarrantyTier::Years3,
        reference: "별표 4 제15호④ 방수 3년",
        keywords: &["방수"],
    },
    WarrantyRule {
        id: "S15_05_PAINT",
        tier: DefectWarrantyTier::Years1,
        reference: "별표 4 제15호⑤ 도장 1년",
        keywords: &["도장", "페인트"],
    },
    WarrantyRule {
        id: "S15_06_STONE_MASONRY",
        tier: DefectWarrantyTier::Years2,
        reference: "별표 4 제15호⑥ 석공사·조적 2년",
        keywords: &["석공", "석재", "화강석", "대리석", "조적", "벽돌", "블록"],
    },
    WarrantyRule {
        id: "S15_07_WINDOW",
        tier: DefectWarrantyTier::Years1,
        reference: "별표 4 제15호⑦ 창호설치 1년",
        keywords: &["창호", "유리", "샤시", "새시"],
    },
    WarrantyRule {
        id: "S15_08_ROOF",
        tier: DefectWarrantyTier::Years3,
        reference: "별표 4 제15호⑧ 지붕 3년",
        keywords: &["지붕", "기와"],
    },
    WarrantyRule {
        id: "S15_09_SHEET_METAL",
        tier: DefectWarrantyTier::Years1,
        reference: "별표 4 제15호⑨ 판금 1년",
        keywords: &["판금"],
    },
    WarrantyRule {
        id: "S15_10_HARDWARE",
        tier: DefectWarrantyTier::Years2,
        reference: "별표 4 제15호⑩ 철물(제1~14호 철골 제외) 2년",
        keywords: &["철물"],
    },
    WarrantyRule {
        id: "S15_11_CONCRETE_PAVING",
        tier: DefectWarrantyTier::Years3,
        reference: "별표 4 제15호⑪ 콘크리트 포장 3년",
        keywords: &["콘크리트포장"],
    },
    WarrantyRule {
        id: "S15_12_BUILDING_SERVICES",
        tier: DefectWarrantyTier::Years2,
        reference: "별표 4 제15호⑫ 급배수·공동구·지하저수조·냉난방·환기·공기조화·자동제어·가스·배연설비 2년",
        keywords: &[
            "급배수",
            "급수",
            "배수",
            "공동구",
            "저수조",
            "냉난방",
            "난방",
            "냉방",
            "환기",
            "공기조화",
            "공조",
            "덕트",
            "자동제어",
            "가스배관",
            "가스설비",
            "배연",
        ],
    },
    WarrantyRule {
        id: "S15_13_ELEVATOR",
        tier: DefectWarrantyTier::Years3,
        reference: "별표 4 제15호⑬ 승강기 및 인양기기 설비 3년",
        keywords: &["승강기", "엘리베이터", "에스컬레이터", "인양기"],
    },
    WarrantyRule {
        id: "S15_14_BOILER",
        tier: DefectWarrantyTier::Years1,
        reference: "별표 4 제15호⑭ 보일러 설치 1년",
        keywords: &["보일러"],
    },
    WarrantyRule {
        id: "S15_16_ASPHALT",
        tier: DefectWarrantyTier::Years2,
        reference: "별표 4 제15호16 아스팔트 포장 2년",
        keywords: &["아스팔트", "아스콘"],
    },
    WarrantyRule {
        id: "S15_17_BORING",
        tier: DefectWarrantyTier::Years1,
        reference: "별표 4 제15호17 보링 1년",
        keywords: &["보링"],
    },
    WarrantyRule {
        id: "S15_19_GREENHOUSE",
        tier: DefectWarrantyTier::Years2,
        reference: "별표 4 제15호19 온실설치 2년",
        keywords: &["온실"],
    },
    WarrantyRule {
        id: "S11_LANDSCAPE",
        tier: DefectWarrantyTier::Years2,
        reference: "별표 4 제11호 조경시설물 및 조경식재 2년",
        keywords: &["조경", "식재", "수목", "잔디"],
    },
];

/// 다른 뜻으로 잘못 걸리는 합성어를 먼저 가린다(`댐퍼`≠댐, `보도블록`≠조적, `배수로`≠건물 급배수).
const WARRANTY_MASK_TERMS: &[&str] = &["댐퍼", "보도블록", "보도블럭", "배수로"];
/// 별표 4가 아니라 전기공사업법·정보통신공사업법·소방시설공사업법 시행령 소관.
const OTHER_STATUTE_TERMS: &[&str] = &[
    "전기",
    "통신",
    "소방",
    "스프링클러",
    "소화",
    "조명",
    "배선",
    "케이블",
    "수배전",
];
const STRUCT_GENERIC: &[&str] = &["철근콘크리트", "철골", "골조", "레미콘", "거푸집", "철근"];
const STRUCT_NON_COLUMN: &[&str] = &["슬래브", "기초", "지정공사", "지정및기초", "파일"];
const STRUCT_COLUMN_WALL: &[&str] = &["기둥", "내력벽"];
const CIVIL_STRUCT_EXTRA: &[&str] = &["라이닝", "콘크리트"];
const DAM_BODY_TERMS: &[&str] = &["본체", "여수로", "댐체"];
const BRIDGE_OTHER_TERMS: &[&str] = &["교면포장", "신축이음", "이음장치", "난간"];

const REF_BUILDING_MAIN_5: &str = "별표 4 제14호② 대형공공성 건축물의 기둥·내력벽 외 구조상 주요부분 및 그 밖의 건축물의 구조상 주요부분 5년";
const REF_BUILDING_COLUMN_10: &str = "별표 4 제14호① 대형공공성 건축물의 기둥 및 내력벽 10년";

/// 공백·따옴표·가운뎃점을 지우고 NFKC·소문자로 맞춘다.
fn norm_match_text(text: &str) -> String {
    let filtered: String = text
        .chars()
        .filter(|c| {
            !matches!(
                c,
                '\u{00B7}'
                    | '\u{318D}'
                    | '\u{30FB}'
                    | '\u{2027}'
                    | '"'
                    | '\''
                    | '\u{201C}'
                    | '\u{201D}'
                    | '\u{2018}'
                    | '\u{2019}'
                    | '\u{300C}'
                    | '\u{300D}'
                    | '\u{300E}'
                    | '\u{300F}'
            )
        })
        .collect();
    pytext::casefold(&pytext::remove_spaces(&pytext::nfkc(&filtered)))
}

fn hits<'a>(text: &str, keywords: &'a [&'a str]) -> Vec<&'a str> {
    keywords
        .iter()
        .copied()
        .filter(|k| text.contains(k))
        .collect()
}

struct ItemVerdict {
    tier: DefectWarrantyTier,
    candidates: BTreeSet<DefectWarrantyTier>,
    matched: Vec<String>,
    reasons: Vec<String>,
    references: Vec<String>,
}

struct VerdictBuilder {
    candidates: BTreeSet<DefectWarrantyTier>,
    matched: Vec<String>,
    reasons: Vec<String>,
    references: BTreeSet<String>,
}

impl VerdictBuilder {
    fn add(&mut self, tier: DefectWarrantyTier, rule: &str, keys: &[&str], reference: &str) {
        self.candidates.insert(tier);
        self.matched.push(format!("{rule}:{}", keys.join("+")));
        self.references.insert(reference.to_owned());
    }

    fn reason(&mut self, code: &str) {
        if !self.reasons.iter().any(|r| r == code) {
            self.reasons.push(code.to_owned());
        }
    }
}

fn classify_text(raw: &str, scale: StructureScale) -> ItemVerdict {
    let mut text = norm_match_text(raw);
    for term in WARRANTY_MASK_TERMS {
        text = text.replace(term, "§");
    }
    let mut b = VerdictBuilder {
        candidates: BTreeSet::new(),
        matched: Vec::new(),
        reasons: Vec::new(),
        references: BTreeSet::new(),
    };

    for rule in WARRANTY_RULES {
        let found = hits(&text, rule.keywords);
        if !found.is_empty() {
            b.add(rule.tier, rule.id, &found, rule.reference);
        }
    }

    let tunnel = text.contains("터널");
    let dam = text.contains('댐');
    let bridge = text.contains("교량");
    let rail = text.contains("철도") || text.contains("궤도");
    let mut civil_struct = hits(&text, STRUCT_GENERIC);
    civil_struct.extend(hits(&text, CIVIL_STRUCT_EXTRA));

    if tunnel || dam || bridge || rail {
        if tunnel {
            if civil_struct.is_empty() {
                b.add(
                    DefectWarrantyTier::Years5,
                    "S02_TUNNEL_OTHER",
                    &["터널"],
                    "별표 4 제2호② 터널 중 철근콘크리트·철골구조부 외의 공종 5년",
                );
            } else {
                b.add(
                    DefectWarrantyTier::Years10,
                    "S02_TUNNEL_STRUCTURE",
                    &civil_struct,
                    "별표 4 제2호① 터널(지하철 포함)의 철근콘크리트 또는 철골구조부 10년",
                );
            }
        }
        if dam {
            let body = hits(&text, DAM_BODY_TERMS);
            if body.is_empty() {
                b.add(
                    DefectWarrantyTier::Years5,
                    "S07_DAM_OTHER",
                    &["댐"],
                    "별표 4 제7호② 댐 본체·여수로 외의 시설 5년",
                );
            } else {
                b.add(
                    DefectWarrantyTier::Years10,
                    "S07_DAM_BODY",
                    &body,
                    "별표 4 제7호① 댐 본체 및 여수로 10년",
                );
            }
        }
        if bridge {
            let other = hits(&text, BRIDGE_OTHER_TERMS);
            if !civil_struct.is_empty() {
                b.add(
                    DefectWarrantyTier::Years10,
                    "S01_BRIDGE_LONG_STRUCTURE",
                    &civil_struct,
                    "별표 4 제1호① 기둥 사이 50m 이상 또는 길이 500m 이상 교량의 철근콘크리트·철골구조부 10년",
                );
                b.add(
                    DefectWarrantyTier::Years7,
                    "S01_BRIDGE_SHORT_STRUCTURE",
                    &civil_struct,
                    "별표 4 제1호② 길이 500m 미만 교량의 철근콘크리트·철골구조부 7년",
                );
                b.reason("BRIDGE_SPAN_UNKNOWN");
            } else if !other.is_empty() {
                b.add(
                    DefectWarrantyTier::Years2,
                    "S01_BRIDGE_OTHER",
                    &other,
                    "별표 4 제1호③ 교량 중 구조부 외의 공종(교면포장·이음부·난간시설 등) 2년",
                );
            } else {
                b.reason("BRIDGE_PART_UNKNOWN");
            }
        }
        if rail && !tunnel && !bridge {
            if civil_struct.is_empty() {
                b.add(
                    DefectWarrantyTier::Years5,
                    "S03_RAIL_OTHER",
                    &["철도"],
                    "별표 4 제3호② 철도 중 철근콘크리트·철골구조 외의 시설 5년",
                );
            } else {
                b.add(
                    DefectWarrantyTier::Years7,
                    "S03_RAIL_STRUCTURE",
                    &civil_struct,
                    "별표 4 제3호① 교량·터널을 제외한 철도시설 중 철근콘크리트 또는 철골구조 7년",
                );
            }
        }
    } else {
        let generic = hits(&text, STRUCT_GENERIC);
        let non_column = hits(&text, STRUCT_NON_COLUMN);
        let column = hits(&text, STRUCT_COLUMN_WALL);
        let mut keys: Vec<&str> = Vec::new();
        keys.extend(column.iter().copied());
        keys.extend(generic.iter().copied());
        keys.extend(non_column.iter().copied());
        if !keys.is_empty() {
            match scale {
                StructureScale::OrdinaryBuilding => {
                    b.add(
                        DefectWarrantyTier::Years5,
                        "S14_MAIN_STRUCTURE",
                        &keys,
                        REF_BUILDING_MAIN_5,
                    );
                }
                StructureScale::LargePublicBuilding => {
                    if !column.is_empty() {
                        b.add(
                            DefectWarrantyTier::Years10,
                            "S14_COLUMN_WALL",
                            &keys,
                            REF_BUILDING_COLUMN_10,
                        );
                    } else if !generic.is_empty() {
                        b.add(
                            DefectWarrantyTier::Years10,
                            "S14_COLUMN_WALL",
                            &keys,
                            REF_BUILDING_COLUMN_10,
                        );
                        b.add(
                            DefectWarrantyTier::Years5,
                            "S14_MAIN_STRUCTURE",
                            &keys,
                            REF_BUILDING_MAIN_5,
                        );
                        b.reason("COLUMN_WALL_SPLIT_UNKNOWN");
                    } else {
                        b.add(
                            DefectWarrantyTier::Years5,
                            "S14_MAIN_STRUCTURE",
                            &keys,
                            REF_BUILDING_MAIN_5,
                        );
                    }
                }
                StructureScale::Unknown => {
                    if column.is_empty() && generic.is_empty() {
                        b.add(
                            DefectWarrantyTier::Years5,
                            "S14_MAIN_STRUCTURE",
                            &keys,
                            REF_BUILDING_MAIN_5,
                        );
                    } else {
                        b.add(
                            DefectWarrantyTier::Years10,
                            "S14_COLUMN_WALL",
                            &keys,
                            REF_BUILDING_COLUMN_10,
                        );
                        b.add(
                            DefectWarrantyTier::Years5,
                            "S14_MAIN_STRUCTURE",
                            &keys,
                            REF_BUILDING_MAIN_5,
                        );
                        b.reason("STRUCTURE_SCALE_UNKNOWN");
                    }
                }
            }
        }
    }

    let other_statute = hits(&text, OTHER_STATUTE_TERMS);
    if !other_statute.is_empty() {
        b.matched
            .push(format!("OTHER_STATUTE:{}", other_statute.join("+")));
        b.references.insert(
            "전기공사업법·정보통신공사업법·소방시설공사업법 시행령의 하자담보책임기간(별표 4 소관 아님)"
                .to_owned(),
        );
        b.reason("OTHER_STATUTE_TIER");
    }

    let tier = if !other_statute.is_empty() {
        DefectWarrantyTier::NeedsHumanClassification
    } else {
        match b.candidates.len() {
            0 => {
                if b.reasons.is_empty() {
                    b.reason("UNMAPPED_WORK_TYPE");
                }
                DefectWarrantyTier::NeedsHumanClassification
            }
            1 => b
                .candidates
                .iter()
                .next()
                .copied()
                .unwrap_or(DefectWarrantyTier::NeedsHumanClassification),
            _ => {
                b.reason("AMBIGUOUS_WARRANTY_TIER");
                DefectWarrantyTier::NeedsHumanClassification
            }
        }
    };
    ItemVerdict {
        tier,
        candidates: b.candidates,
        matched: b.matched,
        reasons: b.reasons,
        references: b.references.into_iter().collect(),
    }
}

fn item_amount(item: &BoqItemView) -> Result<(Option<Decimal>, &'static str), BoqError> {
    let (text, source) = match (&item.recomputed_total, &item.declared_total) {
        (Some(t), _) => (t, "RECOMPUTED_TOTAL"),
        (None, Some(t)) => (t, "DECLARED_TOTAL"),
        (None, None) => return Ok((None, "MISSING")),
    };
    let d = parse_amount(text, &format!("row {} amount", item.row))?;
    Ok((Some(d), source))
}

/// 내역 품목을 별표 4 키워드 사전으로 하자담보책임기간별로 나누고 금액·구성비를 집계한다.
/// 충돌하거나 사전에 없는 품목은 `NeedsHumanClassification`으로 격리한다.
///
/// # Errors
/// 품목이 없거나 금액 글이 숫자가 아니면 `BoqError::Invalid`.
pub fn classify_defect_liability(
    items: &[BoqItemView],
    ctx: &DefectClassificationContext,
) -> Result<DefectLiabilityReport, BoqError> {
    if items.is_empty() {
        return Err(invalid("분류할 내역 품목이 없습니다"));
    }
    let mut tier_amounts: BTreeMap<DefectWarrantyTier, (usize, Decimal)> = BTreeMap::new();
    let mut total = Decimal::zero();
    let mut results = Vec::with_capacity(items.len());
    let mut without_amount = 0usize;

    for item in items {
        let (amount, source) = item_amount(item)?;
        if amount.is_none() {
            without_amount = without_amount.saturating_add(1);
        }
        let amount = amount.unwrap_or_else(Decimal::zero);
        let raw = format!("{} {} {}", item.path.join(" "), item.name, item.spec);
        let verdict = classify_text(&raw, ctx.structure_scale);

        total = d_add(&total, &amount)?;
        let entry = tier_amounts
            .entry(verdict.tier)
            .or_insert_with(|| (0, Decimal::zero()));
        entry.0 = entry.0.saturating_add(1);
        entry.1 = d_add(&entry.1, &amount)?;

        results.push(DefectItemClassification {
            row: item.row,
            line_key: item.line_key.clone(),
            path: item.path.clone(),
            name: item.name.clone(),
            spec: item.spec.clone(),
            amount_krw: won(&amount),
            amount_source: source.to_owned(),
            tier: verdict.tier,
            warranty_years: verdict.tier.years(),
            candidate_tiers: verdict.candidates.into_iter().collect(),
            matched_rules: verdict.matched,
            reason_codes: verdict.reasons,
            statutory_references: verdict.references,
        });
    }

    let share_defined = !total.is_negative() && !total.is_zero();
    let mut tier_totals = Vec::with_capacity(ALL_TIERS.len());
    let mut tier_sum = Decimal::zero();
    for tier in ALL_TIERS {
        let (count, amount) = tier_amounts
            .get(&tier)
            .cloned()
            .unwrap_or_else(|| (0, Decimal::zero()));
        tier_sum = d_add(&tier_sum, &amount)?;
        let share = if share_defined {
            Some(share_pct_2(&amount, &total)?)
        } else {
            None
        };
        tier_totals.push(DefectTierTotal {
            tier,
            warranty_years: tier.years(),
            item_count: count,
            amount_krw: won(&amount),
            share_pct: share,
        });
    }
    let conservation_ok = tier_sum == total;
    let (needs_count, needs_amount) = tier_amounts
        .get(&DefectWarrantyTier::NeedsHumanClassification)
        .cloned()
        .unwrap_or_else(|| (0, Decimal::zero()));

    let mut findings = Vec::new();
    if !conservation_ok {
        findings.push(finding(
            Severity::Error,
            "TIER_TOTAL_CONSERVATION_BROKEN",
            format!(
                "구간 합계 {}원이 내역 총액 {}원과 다릅니다.",
                won(&tier_sum),
                won(&total)
            ),
            None,
            None,
        ));
    }
    if needs_count > 0 {
        findings.push(finding(
            Severity::Warning,
            "NEEDS_HUMAN_CLASSIFICATION",
            format!(
                "{needs_count}개 품목({}원)은 기간이 충돌하거나 사전에 없거나 별도 법령 소관이라 담당자가 직접 분류해야 합니다.",
                won(&needs_amount)
            ),
            Some(&needs_amount),
            Some(WARRANTY_TABLE_BASIS),
        ));
    }
    if without_amount > 0 {
        findings.push(finding(
            Severity::Warning,
            "AMOUNT_MISSING",
            format!("{without_amount}개 품목에 금액이 없어 0원으로 집계했습니다."),
            None,
            None,
        ));
    }
    if !share_defined {
        findings.push(finding(
            Severity::Warning,
            "SHARE_UNDEFINED",
            "내역 총액이 0 이하라 구성비를 계산하지 않았습니다.",
            Some(&total),
            None,
        ));
    }

    Ok(DefectLiabilityReport {
        format: DEFECT_LIABILITY_FORMAT.to_owned(),
        rule_pack_version: RULE_PACK_VERSION.to_owned(),
        official_notice: HYEJA_OFFICIAL_NOTICE.to_owned(),
        table_basis: WARRANTY_TABLE_BASIS.to_owned(),
        structure_scale: ctx.structure_scale,
        total_item_count: items.len(),
        total_boq_amount_krw: won(&total),
        tier_totals,
        conservation_ok,
        needs_human_count: needs_count,
        needs_human_amount_krw: won(&needs_amount),
        items_without_amount: without_amount,
        items: results,
        findings,
    })
}

/// [`classify_defect_liability`]를 건강검진 보고서의 품목에 적용한다.
///
/// # Errors
/// [`classify_defect_liability`]와 같다.
pub fn classify_defect_liability_report(
    report: &HealthCheckReport,
    ctx: &DefectClassificationContext,
) -> Result<DefectLiabilityReport, BoqError> {
    classify_defect_liability(&report.items, ctx)
}

// ============================================================================
// S#10 하도급 부당특약 로컬 스캐너 (하도급법 제3조의4)
// ============================================================================

/// 부당특약 패턴 코드.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UnfairClauseCode {
    BackToBackNoClaim,
    UnlistedWorkCostShift,
    CivilComplaintPermitShift,
    NoPriceEscalationWaiver,
    PaymentGuaranteeWaiver,
    SafetyAdminCostShift,
    ExcessiveWarrantyOrPenalty,
    UnilateralTerminationWaiver,
    IndirectCostWaiver,
}

/// `HIGH_VOID_RISK`: 법 제3조의4 제2항 제1~3호(그 부분 무효) 또는 강행 의무(제13조의2 지급보증)
/// 위반 소지. `MEDIUM_REVIEW`: 제2항 제4호(시행령 제6조의4·고시) — 현저히 불공정할 때 무효.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ClauseSeverity {
    HighVoidRisk,
    MediumReview,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnfairClauseFinding {
    pub clause_code: UnfairClauseCode,
    pub severity: ClauseSeverity,
    /// 0부터 세는 문단 번호.
    pub paragraph_index: usize,
    /// 문단이 시작하는 줄(1부터).
    pub line_start: usize,
    pub matched_triggers: Vec<String>,
    /// 최대 220자 발췌.
    pub excerpt: String,
    pub statutory_reference: String,
    pub action_guide: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnfairClauseScanReport {
    pub format: String,
    pub rule_pack_version: String,
    pub official_notice: String,
    pub input_bytes: usize,
    pub paragraph_count: usize,
    pub finding_count: usize,
    pub high_void_risk_count: usize,
    pub medium_review_count: usize,
    pub codes_detected: Vec<UnfairClauseCode>,
    pub findings: Vec<UnfairClauseFinding>,
    pub scan_limits_note: String,
}

const BURDEN: &[&str] = &[
    "수급사업자부담",
    "수급사업자의부담",
    "수급사업자가부담",
    "수급사업자의비용",
    "수급사업자의책임",
    "수급인부담",
    "수급인의부담",
    "수급인이부담",
    "하수급인의부담",
    "하수급인이부담",
    "을의부담",
    "을이부담",
    "을부담",
    "을의비용",
    "을의책임과비용",
    "을의책임으로",
    "을이책임",
    "을이전액",
    "을이모두",
    "자체비용",
    "무상으로",
    "무상시공",
    "비용으로처리",
    "비용으로우선처리",
];
const WAIVER: &[&str] = &[
    "청구할수없",
    "청구하지못",
    "청구하지않",
    "청구하지아니",
    "요구할수없",
    "요구하지못",
    "요구하지않",
    "요구하지아니",
    "이의를제기하지",
    "이의제기를하지",
    "이의를제기할수없",
    "포기한다",
    "포기하며",
    "포기하고",
    "포기하기로",
    "면제한다",
    "면제하며",
    "면제하기로",
];

struct ClausePattern {
    code: UnfairClauseCode,
    /// 모든 묶음에서 하나 이상 걸려야 한다. 묶음은 여러 키워드 목록의 합집합이다.
    groups: &'static [&'static [&'static [&'static str]]],
    default_severity: ClauseSeverity,
    /// 이 중 하나라도 걸리면 `HIGH_VOID_RISK`로 올린다.
    high_triggers: &'static [&'static str],
    statutory_reference: &'static str,
    action_guide: &'static str,
}

const CLAUSE_PATTERNS: &[ClausePattern] = &[
    ClausePattern {
        code: UnfairClauseCode::IndirectCostWaiver,
        groups: &[
            &[&["간접비", "간접공사비", "간접노무비", "공기연장비용"]],
            &[
                WAIVER,
                &["지급하지않", "지급하지아니", "반영하지않", "반영하지아니"],
            ],
        ],
        default_severity: ClauseSeverity::MediumReview,
        high_triggers: &[],
        statutory_reference: "하도급법 제3조의4 제2항 제4호·시행령 제6조의4 제1호 나목 및 제4호(설계·작업내용 변경 비용 전가 및 대금 조정 신청권 제한) — 실제 적용은 계약 내용 확인",
        action_guide: "간접비 청구권을 일괄 포기시키는 조항은 변경 사유와 비용 부담 주체를 확인하고 조정 신청권을 제한하지 않도록 수정 요구하세요.",
    },
    ClausePattern {
        code: UnfairClauseCode::BackToBackNoClaim,
        groups: &[
            &[&["발주처", "발주자", "발주기관"]],
            &[&["증액", "설계변경", "추가공사비", "계약금액조정", "공사비"]],
            &[&[
                "받지못",
                "받지않",
                "인정하지않",
                "인정하지아니",
                "인정되지않",
                "인정받지못",
                "승인되지않",
                "승인받지못",
                "미증액",
                "미인정",
                "미반영",
                "반영되지않",
            ]],
            &[WAIVER, &["지급하지않", "지급하지아니"]],
        ],
        default_severity: ClauseSeverity::MediumReview,
        high_triggers: &[],
        statutory_reference: "하도급법 제3조의4 제2항 제4호·시행령 제6조의4 제1호 나목(원사업자·발주자의 설계·작업내용 변경 비용 전가)·제4호(하도급대금 조정 신청권 제한), 하도급법 제16조(설계변경 등에 따른 하도급대금 조정)",
        action_guide: "원사업자 지시·현장 사정으로 생긴 추가공사는 발주처 증액 여부와 무관하게 하도급대금 조정을 요구할 수 있도록 조항 삭제·수정을 서면 요구하고, 작업지시서·물량 증빙을 남기세요.",
    },
    ClausePattern {
        code: UnfairClauseCode::UnlistedWorkCostShift,
        groups: &[
            &[&[
                "도면",
                "내역",
                "설계도서",
                "산출내역",
                "입찰내역",
                "현장설명서",
                "시방서",
                "계약서",
                "서면",
            ]],
            &[&[
                "미기재",
                "누락",
                "없더라도",
                "없는사항",
                "명기되지않",
                "기재되지않",
                "표기되지않",
                "포함되지않",
                "계약사항이외",
                "추가공사",
                "추가물량",
                "추가작업",
            ]],
            &[BURDEN, WAIVER],
        ],
        default_severity: ClauseSeverity::HighVoidRisk,
        high_triggers: &[],
        statutory_reference: "하도급법 제3조의4 제2항 제1호(서면 미기재 사항 요구 비용)·제3호(입찰내역에 없는 사항 요구 비용), 같은 조 제3항(그 부분에 한정하여 무효)",
        action_guide: "그 부분은 법률상 무효입니다. 누락·추가 물량은 설계변경·추가 정산 대상으로 서면 확인을 받고, 지시 일시·물량·단가 증빙을 보관하세요.",
    },
    ClausePattern {
        code: UnfairClauseCode::CivilComplaintPermitShift,
        groups: &[
            &[&["민원", "인허가", "허가", "지장물", "이설"]],
            &[BURDEN, WAIVER, &["책임지고처리", "책임하에처리"]],
        ],
        default_severity: ClauseSeverity::MediumReview,
        high_triggers: &["민원"],
        statutory_reference: "하도급법 제3조의4 제2항 제2호(원사업자 부담 민원처리 비용, 같은 조 제3항 그 부분 무효)·시행령 제6조의4 제1호 가목(원사업자 의무인 인·허가·환경관리 비용)",
        action_guide: "민원·인허가·지장물 이설은 원사업자(또는 발주자) 의무 범위를 확인해 비용 부담 주체를 서면으로 바로잡고, 지출한 비용 증빙을 모아 두세요.",
    },
    ClausePattern {
        code: UnfairClauseCode::NoPriceEscalationWaiver,
        groups: &[
            &[&[
                "물가변동",
                "물가",
                "자재가격",
                "자재비",
                "원자재",
                "에너지",
                "유가",
                "인건비",
                "노임",
                "단가",
                "가격상승",
                "가격변동",
                "연동",
            ]],
            &[
                WAIVER,
                &[
                    "반영하지않",
                    "반영하지아니",
                    "조정하지않",
                    "조정하지아니",
                    "조정을요구하지",
                    "증액을요구하지",
                    "증액을청구하지",
                    "미반영",
                    "불변",
                    "고정",
                ],
            ],
        ],
        default_severity: ClauseSeverity::MediumReview,
        high_triggers: &[],
        statutory_reference: "하도급법 제16조의2(하도급대금 조정 신청)·시행령 제6조의4 제4호(조정 신청권 제한 약정), 하도급법 제3조(하도급대금 연동 — 2026. 8. 11. 이후 체결·갱신 계약은 주요 에너지 포함, 미연동 합의 시 취지·사유 서면 기재, 연동 회피 금지)",
        action_guide: "물가·자재·에너지 가격 변동 시 조정 신청권을 포기시키는 조항은 삭제를 요구하고, 연동 대상이면 연동 산식·기준지표를 서면에 넣도록 요청하세요.",
    },
    ClausePattern {
        code: UnfairClauseCode::PaymentGuaranteeWaiver,
        groups: &[
            &[&[
                "지급보증",
                "대금지급보증",
                "공사대금지급보증",
                "하도급대금지급보증",
            ]],
            &[&[
                "면제",
                "생략",
                "포기",
                "하지않",
                "하지아니",
                "교부하지",
                "발급하지",
                "요구하지않",
                "요구할수없",
                "요구하지아니",
                "갈음",
                "불요",
                "필요없",
            ]],
        ],
        default_severity: ClauseSeverity::HighVoidRisk,
        high_triggers: &[],
        statutory_reference: "하도급법 제13조의2 제1항(건설위탁 공사대금 지급보증 의무 — 2026. 8. 11. 이후 체결·갱신 계약은 1건 공사금액 1천만 원 이하만 면제, 직불합의·대금지급시스템 면제 폐지), 부당특약 고시 Ⅱ.1.나",
        action_guide: "계약체결일부터 30일 안에 지급보증서 교부를 요구하세요. 보증을 받지 못하면 수급사업자는 계약이행보증을 하지 않을 수 있습니다(제13조의2 제9항).",
    },
    ClausePattern {
        code: UnfairClauseCode::SafetyAdminCostShift,
        groups: &[
            &[&[
                "산업안전보건관리비",
                "안전관리비",
                "산안비",
                "안전시설",
                "안전장비",
                "안전조치",
                "보건조치",
                "산업재해",
                "산재",
                "재해",
                "사고처리",
                "현장관리비",
                "폐기물",
            ]],
            &[BURDEN, WAIVER],
        ],
        default_severity: ClauseSeverity::MediumReview,
        high_triggers: &["산업재해", "산재", "재해", "사고처리"],
        statutory_reference: "하도급법 제3조의4 제2항 제2호(원사업자 부담 산업재해 관련 비용, 제3항 그 부분 무효), 부당특약 고시 Ⅱ.4.다(안전조치·보건조치 등 산업재해예방 비용 전가), 시행령 제6조의4 제1호 가목(환경관리 비용)",
        action_guide: "원사업자가 부담할 산업재해·안전조치·폐기물 처리 비용 전가 조항은 삭제를 요구하고, 도급금액에 계상된 산업안전보건관리비의 하도급 지급 여부를 확인하세요.",
    },
    ClausePattern {
        code: UnfairClauseCode::ExcessiveWarrantyOrPenalty,
        groups: &[
            &[&[
                "하자담보",
                "하자보수",
                "하자보증",
                "하자기간",
                "하자책임",
                "지체상금",
                "지연배상",
                "손해배상",
                "위약금",
                "위약벌",
            ]],
            &[&[
                "연장",
                "무제한",
                "일체의손해",
                "모든손해",
                "전액배상",
                "전액을배상",
                "무조건",
                "기산점",
                "원도급계약과동일",
                "원도급과동일",
                "발주처와동일",
                "위탁종료일",
                "간접손해",
                "배액",
                "2배",
                "3배",
                "제한없이",
                "기간에관계없이",
            ]],
        ],
        default_severity: ClauseSeverity::MediumReview,
        high_triggers: &[],
        statutory_reference: "하도급법 시행령 제6조의4 제1호 라목(원사업자 부담 하자담보·손해배상책임 전가), 부당특약 고시 Ⅱ.5.다(손해배상·하자담보책임 과도 가중), 건설산업기본법 시행령 제30조·별표 4(공종별 하자담보책임기간)",
        action_guide: "공종별 법정 하자담보책임기간(별표 4)과 표준하도급계약서 기준을 대조해, 넘는 기간·기산점·배상 범위는 사유와 추가 보증수수료를 계약서에 적도록 요구하세요.",
    },
    ClausePattern {
        code: UnfairClauseCode::UnilateralTerminationWaiver,
        groups: &[
            &[&[
                "이의",
                "해지",
                "해제",
                "기성",
                "준공금",
                "대금",
                "유보",
                "유예",
                "보류",
            ]],
            &[&[
                "이의를제기하지",
                "이의제기를하지",
                "이의를제기할수없",
                "이의없이",
                "일방적으로",
                "즉시해지",
                "즉시해제",
                "통보만으로",
                "임의로",
                "유보할수있",
                "유예할수있",
                "보류할수있",
                "지급하지않을수있",
                "지급을보류",
                "지급을유보",
                "지급을유예",
            ]],
        ],
        default_severity: ClauseSeverity::MediumReview,
        high_triggers: &[],
        statutory_reference: "부당특약 고시 Ⅱ.1.라(정당한 사유 없는 기성금·준공금 지급 유예 등 대금 수령권 제한)·Ⅱ.4.나(검사 결과 이의제기 제한)·Ⅱ.5.마(해제·해지 사유 과도), 하도급법 제3조의4 제2항 제4호",
        action_guide: "이의제기 포기·일방 해지·기성 유보 조항은 표준하도급계약서 기준으로 사유와 절차(최고 기간 등)를 한정하도록 수정을 요구하세요.",
    },
];

struct Paragraph {
    line_start: usize,
    text: String,
}

fn is_clause_start(line: &str) -> bool {
    let mut chars = line.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if ('\u{2460}'..='\u{2473}').contains(&first) {
        return true;
    }
    if first == '제' {
        let rest: String = chars.clone().collect();
        let digits = rest.chars().take_while(char::is_ascii_digit).count();
        return digits > 0 && rest.chars().nth(digits) == Some('조');
    }
    if first.is_ascii_digit() {
        let after = line.chars().find(|c| !c.is_ascii_digit());
        return matches!(after, Some('.' | ')'));
    }
    false
}

fn split_paragraphs(text: &str) -> Vec<Paragraph> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut start = 0usize;
    for (idx, line) in text.lines().enumerate() {
        let line_no = idx.saturating_add(1);
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if !current.is_empty() {
                out.push(Paragraph {
                    line_start: start,
                    text: std::mem::take(&mut current),
                });
            }
            continue;
        }
        if is_clause_start(trimmed) && !current.is_empty() {
            out.push(Paragraph {
                line_start: start,
                text: std::mem::take(&mut current),
            });
        }
        if current.is_empty() {
            start = line_no;
        } else {
            current.push('\n');
        }
        current.push_str(trimmed);
    }
    if !current.is_empty() {
        out.push(Paragraph {
            line_start: start,
            text: current,
        });
    }
    out
}

fn safe_excerpt(text: &str) -> String {
    let collapsed = pytext::collapse_spaces(text);
    if pytext::char_len(&collapsed) <= EXCERPT_MAX_CHARS {
        return collapsed;
    }
    let mut head = pytext::char_prefix(&collapsed, EXCERPT_MAX_CHARS.saturating_sub(1)).to_owned();
    head.push('…');
    head
}

/// 하도급 계약서·특수조건·현장설명서 글을 문단으로 나눠 8대 부당특약 패턴을 결정론적으로 찾는다.
///
/// # Errors
/// 입력이 2 MiB를 넘거나 비어 있으면 `BoqError::Invalid`.
pub fn scan_unfair_subcontract_clauses(text: &str) -> Result<UnfairClauseScanReport, BoqError> {
    if text.len() > MAX_CONTRACT_TEXT_BYTES {
        return Err(invalid(format!(
            "계약서 글이 {}바이트로 상한 {MAX_CONTRACT_TEXT_BYTES}바이트(2 MiB)를 넘습니다",
            text.len()
        )));
    }
    if text.trim().is_empty() {
        return Err(invalid(
            "계약서 글이 비어 있습니다(빈 입력은 「문제 없음」이 아닙니다)",
        ));
    }
    let paragraphs = split_paragraphs(text);
    let mut findings = Vec::new();
    for (index, para) in paragraphs.iter().enumerate() {
        let norm = norm_match_text(&para.text);
        for pattern in CLAUSE_PATTERNS {
            let mut triggers: Vec<String> = Vec::new();
            let mut all = true;
            for group in pattern.groups {
                let mut group_hit = false;
                for list in *group {
                    for kw in *list {
                        if norm.contains(kw) {
                            group_hit = true;
                            if !triggers.iter().any(|t| t.as_str() == *kw) {
                                triggers.push((*kw).to_owned());
                            }
                        }
                    }
                }
                if !group_hit {
                    all = false;
                    break;
                }
            }
            if !all {
                continue;
            }
            let severity = if pattern.default_severity == ClauseSeverity::HighVoidRisk
                || pattern.high_triggers.iter().any(|h| norm.contains(h))
            {
                ClauseSeverity::HighVoidRisk
            } else {
                ClauseSeverity::MediumReview
            };
            findings.push(UnfairClauseFinding {
                clause_code: pattern.code,
                severity,
                paragraph_index: index,
                line_start: para.line_start,
                matched_triggers: triggers,
                excerpt: safe_excerpt(&para.text),
                statutory_reference: pattern.statutory_reference.to_owned(),
                action_guide: pattern.action_guide.to_owned(),
            });
        }
    }
    let high = findings
        .iter()
        .filter(|f| f.severity == ClauseSeverity::HighVoidRisk)
        .count();
    let codes: BTreeSet<UnfairClauseCode> = findings.iter().map(|f| f.clause_code).collect();
    Ok(UnfairClauseScanReport {
        format: UNFAIR_CLAUSE_FORMAT.to_owned(),
        rule_pack_version: RULE_PACK_VERSION.to_owned(),
        official_notice: HYEJA_OFFICIAL_NOTICE.to_owned(),
        input_bytes: text.len(),
        paragraph_count: paragraphs.len(),
        finding_count: findings.len(),
        high_void_risk_count: high,
        medium_review_count: findings.len().saturating_sub(high),
        codes_detected: codes.into_iter().collect(),
        findings,
        scan_limits_note: "키워드 동시 출현 기반 결정론 탐지입니다. 탐지가 없다고 계약서가 적법하다는 뜻이 아니며, 문맥상 오탐·미탐이 있을 수 있어 원문 대조가 필요합니다.".to_owned(),
    })
}

// ============================================================================
// S#11 계약 법정 시계: ESC 90일·조정기한 30일·계약심사·86% 심의
// ============================================================================

/// 엄격한 그레고리력 날짜(1~9999년).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct CivilDate {
    year: i64,
    month: i64,
    day: i64,
}

fn is_leap_year(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

impl CivilDate {
    /// `YYYY-MM-DD`만 받는다(자리수·구분자·존재하지 않는 날 모두 거절).
    ///
    /// # Errors
    /// 형식이 다르거나 없는 날짜면 `BoqError::Invalid`.
    pub fn parse(text: &str, field: &str) -> Result<Self, BoqError> {
        let bytes = text.as_bytes();
        let shape_ok = bytes.len() == 10
            && bytes[4] == b'-'
            && bytes[7] == b'-'
            && bytes
                .iter()
                .enumerate()
                .all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit());
        if !shape_ok {
            return Err(invalid(format!(
                "{field}: YYYY-MM-DD 형식이 아닙니다 ({text})"
            )));
        }
        let num = |range: std::ops::Range<usize>| -> Result<i64, BoqError> {
            text.get(range)
                .and_then(|s| s.parse::<i64>().ok())
                .ok_or_else(|| invalid(format!("{field}: 날짜 숫자 해석 실패 ({text})")))
        };
        let year = num(0..4)?;
        let month = num(5..7)?;
        let day = num(8..10)?;
        if year < 1 || !(1..=12).contains(&month) || day < 1 || day > days_in_month(year, month) {
            return Err(invalid(format!(
                "{field}: 존재하지 않는 날짜입니다 ({text})"
            )));
        }
        Ok(Self { year, month, day })
    }

    fn to_days(self) -> i64 {
        let y = if self.month <= 2 {
            self.year - 1
        } else {
            self.year
        };
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let mp = (self.month + 9) % 12;
        let doy = (153 * mp + 2) / 5 + self.day - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }

    fn from_days(days: i64) -> Result<Self, BoqError> {
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = doy - (153 * mp + 2) / 5 + 1;
        let month = if mp < 10 { mp + 3 } else { mp - 9 };
        let year = yoe + era * 400 + i64::from(month <= 2);
        if !(1..=9999).contains(&year) {
            return Err(invalid("날짜 계산 결과가 1~9999년 범위를 벗어났습니다"));
        }
        Ok(Self { year, month, day })
    }

    /// 날짜에 일수를 더한다.
    ///
    /// # Errors
    /// 결과가 1~9999년 밖이면 `BoqError::Invalid`.
    pub fn add_days(self, days: i64) -> Result<Self, BoqError> {
        let total = self
            .to_days()
            .checked_add(days)
            .ok_or_else(|| invalid("날짜 일수 덧셈 넘침"))?;
        Self::from_days(total)
    }

    /// `other - self` 일수.
    #[must_use]
    pub fn days_until(self, other: Self) -> i64 {
        other.to_days() - self.to_days()
    }

    #[must_use]
    pub fn to_ymd(self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Jurisdiction {
    /// 국가계약
    National,
    /// 시·도
    MetroLocal,
    /// 시·군·구
    BasicLocal,
}

impl Jurisdiction {
    #[must_use]
    pub fn label_ko(self) -> &'static str {
        match self {
            Self::National => "국가계약",
            Self::MetroLocal => "지방계약(시·도)",
            Self::BasicLocal => "지방계약(시·군·구)",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContractClockInput {
    pub jurisdiction: Jurisdiction,
    pub initial_contract_amount_krw: String,
    /// 설계변경 누적 증감액(감액 포함 합산, 음수 가능).
    pub cumulative_increase_krw: String,
    /// 낙찰률(%), 예: `"84.50"`. 0 초과 100 이하.
    pub bid_rate_pct: String,
    pub contract_date: String,
    pub adjustment_request_date: Option<String>,
    /// 보완 요구~보완 완료 통지 기간(조정기한에서 제외).
    pub supplement_days: u32,
    /// 판독 기준일(선택).
    pub as_of_date: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreContractReviewVerdict {
    pub applicable: bool,
    pub required: bool,
    pub threshold_amount_krw: Option<String>,
    pub basis: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LowBidDeliberationVerdict {
    pub bid_rate_pct: String,
    pub below_86_pct: bool,
    pub increase_at_least_10_pct: bool,
    pub required: bool,
    pub approval_route: String,
    pub basis: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContractClockReport {
    pub format: String,
    pub rule_pack_version: String,
    pub official_notice: String,
    pub jurisdiction: Jurisdiction,
    pub jurisdiction_label: String,
    pub contract_date: String,
    /// 계약일 + 90일(초일 불산입으로 90일째, 계약일을 1일째로 세면 91일째).
    pub esc_90_days_elapsed_date: String,
    pub esc_basis: String,
    pub as_of_date: Option<String>,
    pub esc_window_open_as_of: Option<bool>,
    pub adjustment_request_date: Option<String>,
    pub supplement_days: u32,
    /// 청구일 + 30일 + 보완기간.
    pub adjustment_deadline_date: Option<String>,
    pub adjustment_deadline_basis: String,
    pub adjustment_days_remaining_as_of: Option<i64>,
    pub adjustment_deadline_passed_as_of: Option<bool>,
    pub initial_contract_amount_krw: String,
    pub cumulative_increase_krw: String,
    /// 누적 증감률(%), 소수 2자리 0 쪽 버림(표시용, 판정은 정확 비교).
    pub increase_rate_pct: String,
    pub pre_contract_review: PreContractReviewVerdict,
    pub low_bid_deliberation: LowBidDeliberationVerdict,
    pub findings: Vec<HyejaFinding>,
}

const ESC_BASIS: &str = "국가계약법 시행령 제64조 제1항·지방계약법 시행령 제73조 제1항: 계약을 체결한 날부터 90일 이상 경과(초일 불산입, 민법 제157조) — 계약일 + 90일";
const ADJUSTMENT_DEADLINE_BASIS: &str = "계약금액 조정 청구를 받은 날부터 30일 이내 조정(초일 불산입), 보완 요구 후 보완 완료 통지까지의 기간은 제외 — 국가·지방 계약법령 및 공사계약 일반조건(조항 번호는 담당자 확인)";
const METRO_REVIEW_THRESHOLD_KRW: &str = "2000000000";
const BASIC_REVIEW_THRESHOLD_KRW: &str = "500000000";
const LOW_BID_THRESHOLD_PCT: &str = "86";

/// 물가변동 90일, 계약금액 조정기한, 지방 설계변경 계약심사, 86% 미만 낙찰 증액 심의를 판독한다.
///
/// # Errors
/// 날짜 형식·존재 오류, 계약금액 0 이하, 낙찰률 범위(0 초과 100 이하) 밖, 청구일이 계약일보다
/// 앞서는 경우 `BoqError::Invalid`.
pub fn evaluate_contract_clock(
    input: &ContractClockInput,
) -> Result<ContractClockReport, BoqError> {
    let contract = CivilDate::parse(&input.contract_date, "contract_date")?;
    let request = input
        .adjustment_request_date
        .as_deref()
        .map(|t| CivilDate::parse(t, "adjustment_request_date"))
        .transpose()?;
    let as_of = input
        .as_of_date
        .as_deref()
        .map(|t| CivilDate::parse(t, "as_of_date"))
        .transpose()?;
    if let Some(req) = request.filter(|r| *r < contract) {
        return Err(invalid(format!(
            "adjustment_request_date({})가 contract_date({})보다 앞섭니다",
            req.to_ymd(),
            contract.to_ymd()
        )));
    }
    let initial = parse_positive(
        &input.initial_contract_amount_krw,
        "initial_contract_amount_krw",
    )?;
    let increase = parse_amount(&input.cumulative_increase_krw, "cumulative_increase_krw")?;
    let bid_rate = parse_positive(&input.bid_rate_pct, "bid_rate_pct")?;
    if bid_rate > Decimal::from_u64(100) {
        return Err(invalid(format!(
            "bid_rate_pct: 낙찰률은 100% 이하여야 합니다 ({})",
            input.bid_rate_pct
        )));
    }

    let esc_date = contract.add_days(90)?;
    let deadline = match request {
        Some(req) => Some(req.add_days(30i64.saturating_add(i64::from(input.supplement_days)))?),
        None => None,
    };
    let esc_open = as_of.map(|d| d >= esc_date);
    let request_in_future = matches!((request, as_of), (Some(req), Some(now)) if now < req);
    let remaining = match (deadline, as_of) {
        (Some(dl), Some(now)) if !request_in_future => Some(now.days_until(dl)),
        _ => None,
    };
    let passed = remaining.map(|r| r < 0);

    let increase_at_least_10 = d_mul(&increase, &Decimal::from_u64(10))? >= initial;
    let below_86 = bid_rate < lit(LOW_BID_THRESHOLD_PCT)?;

    let pre_review = match input.jurisdiction {
        Jurisdiction::National => PreContractReviewVerdict {
            applicable: false,
            required: false,
            threshold_amount_krw: None,
            basis: "국가계약에는 지방자치단체 계약심사(설계변경 심사) 제도가 적용되지 않습니다."
                .to_owned(),
        },
        Jurisdiction::MetroLocal | Jurisdiction::BasicLocal => {
            let threshold_text = if input.jurisdiction == Jurisdiction::MetroLocal {
                METRO_REVIEW_THRESHOLD_KRW
            } else {
                BASIC_REVIEW_THRESHOLD_KRW
            };
            let threshold = lit(threshold_text)?;
            PreContractReviewVerdict {
                applicable: true,
                required: initial >= threshold && increase_at_least_10,
                threshold_amount_krw: Some(threshold_text.to_owned()),
                basis: "지방자치단체 계약심사 업무처리 규칙(시·도: 계약금액 20억 원 이상 공사로 설계변경 금액(2회 이후 누적)이 계약금액의 10% 이상 증가, 시·군 자체심사: 5억 원 등) — 기준 금액은 해당 자치단체 규칙으로 확인".to_owned(),
            }
        }
    };
    let (approval_route, low_bid_basis) = match input.jurisdiction {
        Jurisdiction::National => (
            "계약심의위원회·예산집행심의회 또는 기술자문위원회 심의 후 소속 중앙관서의 장 승인",
            "국가계약법 시행령 제65조: 예정가격의 100분의 86 미만 낙찰 공사의 증액조정금액(이전 설계변경 감액·증액 합산)이 당초 계약금액의 100분의 10 이상",
        ),
        Jurisdiction::MetroLocal | Jurisdiction::BasicLocal => (
            "해당 지방자치단체의 장 승인",
            "지방계약법 시행령 제74조 제3항: 예정가격의 100분의 86 미만 낙찰 공사의 증액 조정금액(이전 설계변경 감액·증액 합산)이 원래 계약금액의 100분의 10 이상",
        ),
    };
    let low_bid = LowBidDeliberationVerdict {
        bid_rate_pct: input.bid_rate_pct.trim().to_owned(),
        below_86_pct: below_86,
        increase_at_least_10_pct: increase_at_least_10,
        required: below_86 && increase_at_least_10,
        approval_route: approval_route.to_owned(),
        basis: low_bid_basis.to_owned(),
    };

    let mut findings = Vec::new();
    match esc_open {
        Some(true) => findings.push(finding(
            Severity::Info,
            "ESC_90_DAY_ELAPSED",
            format!(
                "기준일 현재 계약일부터 90일이 지났습니다({} 이후). 품목·지수조정률 3% 요건을 함께 확인하세요.",
                esc_date.to_ymd()
            ),
            None,
            Some(ESC_BASIS),
        )),
        Some(false) => findings.push(finding(
            Severity::Info,
            "ESC_90_DAY_NOT_YET",
            format!(
                "기준일 현재 90일 경과 전입니다. {}부터 물가변동 조정 요건(90일)을 충족합니다.",
                esc_date.to_ymd()
            ),
            None,
            Some(ESC_BASIS),
        )),
        None => {}
    }
    if pre_review.required {
        findings.push(finding(
            Severity::Warning,
            "PRE_CONTRACT_REVIEW_REQUIRED",
            "설계변경 계약심사(사전 심사) 대상입니다. 계약변경 전에 심사를 요청해야 합니다.",
            Some(&increase),
            Some(pre_review.basis.as_str()),
        ));
    }
    if low_bid.required {
        findings.push(finding(
            Severity::Warning,
            "LOW_BID_DELIBERATION_REQUIRED",
            format!(
                "낙찰률 {}%(86% 미만)이고 누적 증액이 당초 계약금액의 10% 이상이라 {}이 필요합니다.",
                low_bid.bid_rate_pct, low_bid.approval_route
            ),
            Some(&increase),
            Some(low_bid.basis.as_str()),
        ));
    }
    if request_in_future {
        findings.push(finding(
            Severity::Info,
            "ADJUSTMENT_REQUEST_IN_FUTURE",
            format!(
                "조정 청구일({})이 판독 기준일({}) 이후이므로 기준일 시점 잔여 기한을 산정하지 않았습니다.",
                request.map(CivilDate::to_ymd).unwrap_or_default(),
                as_of.map(CivilDate::to_ymd).unwrap_or_default()
            ),
            None,
            Some(ADJUSTMENT_DEADLINE_BASIS),
        ));
    }
    if passed == Some(true) {
        findings.push(finding(
            Severity::Warning,
            "ADJUSTMENT_DEADLINE_PASSED",
            format!(
                "계약금액 조정기한({})이 기준일 현재 지났습니다.",
                deadline.map(CivilDate::to_ymd).unwrap_or_default()
            ),
            None,
            Some(ADJUSTMENT_DEADLINE_BASIS),
        ));
    }

    Ok(ContractClockReport {
        format: CONTRACT_CLOCK_FORMAT.to_owned(),
        rule_pack_version: RULE_PACK_VERSION.to_owned(),
        official_notice: HYEJA_OFFICIAL_NOTICE.to_owned(),
        jurisdiction: input.jurisdiction,
        jurisdiction_label: input.jurisdiction.label_ko().to_owned(),
        contract_date: contract.to_ymd(),
        esc_90_days_elapsed_date: esc_date.to_ymd(),
        esc_basis: ESC_BASIS.to_owned(),
        as_of_date: as_of.map(CivilDate::to_ymd),
        esc_window_open_as_of: esc_open,
        adjustment_request_date: request.map(CivilDate::to_ymd),
        supplement_days: input.supplement_days,
        adjustment_deadline_date: deadline.map(CivilDate::to_ymd),
        adjustment_deadline_basis: ADJUSTMENT_DEADLINE_BASIS.to_owned(),
        adjustment_days_remaining_as_of: remaining,
        adjustment_deadline_passed_as_of: passed,
        initial_contract_amount_krw: won(&initial),
        cumulative_increase_krw: won(&increase),
        increase_rate_pct: rate_pct_trunc_2(&increase, &initial)?,
        pre_contract_review: pre_review,
        low_bid_deliberation: low_bid,
        findings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn safety_input(work_type: SafetyWorkType) -> SafetyFeeInput {
        SafetyFeeInput {
            work_type,
            material_cost_krw: "60000000".into(),
            direct_labor_cost_krw: "40000000".into(),
            owner_supplied_material_cost_krw: "0".into(),
            health_manager_target: false,
            declared_safety_fee_krw: None,
            change_order_input: None,
        }
    }

    #[test]
    fn safety_four_work_types_and_band_boundaries() -> Result<(), BoqError> {
        for (kind, small, mid, large, manager) in [
            (
                SafetyWorkType::Building,
                "3110000",
                "15725000",
                "118500000",
                "132000000",
            ),
            (
                SafetyWorkType::Civil,
                "3150000",
                "15950000",
                "130000000",
                "136500000",
            ),
            (
                SafetyWorkType::Heavy,
                "3640000",
                "18225000",
                "155500000",
                "169500000",
            ),
            (
                SafetyWorkType::Special,
                "2070000",
                "10400000",
                "82000000",
                "89000000",
            ),
        ] {
            let mut input = safety_input(kind);
            let report = calc_safety_management_fee(&input)?;
            assert_eq!(report.legal_basis_fee_krw, small);
            assert_eq!(report.with_owner_supplied.band, SafetyBand::Under500M);
            input.material_cost_krw = "460000000".into();
            let report = calc_safety_management_fee(&input)?;
            assert_eq!(report.with_owner_supplied.band, SafetyBand::From500MUnder5B);
            assert_eq!(report.legal_basis_fee_krw, mid);
            input.material_cost_krw = "4960000000".into();
            let report = calc_safety_management_fee(&input)?;
            assert_eq!(report.with_owner_supplied.band, SafetyBand::AtLeast5B);
            assert_eq!(report.legal_basis_fee_krw, large);
            input.health_manager_target = true;
            let report = calc_safety_management_fee(&input)?;
            assert_eq!(
                report.with_owner_supplied.band,
                SafetyBand::HealthManagerTarget
            );
            assert_eq!(report.legal_basis_fee_krw, manager);
        }
        Ok(())
    }

    #[test]
    fn safety_owner_cap_and_change_order() -> Result<(), BoqError> {
        let mut input = safety_input(SafetyWorkType::Building);
        input.owner_supplied_material_cost_krw = "10000000".into();
        let uncapped = calc_safety_management_fee(&input)?;
        assert!(!uncapped.cap_1_2x_triggered);
        assert_eq!(uncapped.legal_basis_fee_krw, "3421000");
        input.owner_supplied_material_cost_krw = "100000000".into();
        input.declared_safety_fee_krw = Some("3731999".into());
        input.change_order_input = Some(SafetyChangeOrderInput {
            original_target_krw: "100000000".into(),
            original_fee_krw: "3110000".into(),
            changed_target_krw: "125000000".into(),
            original_total_construction_cost_krw: None,
            changed_total_construction_cost_krw: None,
        });
        let report = calc_safety_management_fee(&input)?;
        assert!(report.cap_1_2x_triggered);
        assert_eq!(report.with_owner_supplied.fee_krw, "6220000");
        assert_eq!(report.without_owner_cap_1_2x_krw, "3732000");
        assert_eq!(report.legal_basis_fee_krw, "3732000");
        assert_eq!(report.shortfall_krw.as_deref(), Some("1"));
        assert!(
            report
                .findings
                .iter()
                .any(|f| f.code == "UNDER_LEGAL_MINIMUM" && f.severity == Severity::Error)
        );
        let change = report
            .change_order
            .ok_or_else(|| invalid("missing change order"))?;
        assert_eq!(change.recalculated_fee_krw, "3887500");
        assert_eq!(change.fee_delta_krw, "777500");
        input.declared_safety_fee_krw = Some("3732001".into());
        let report = calc_safety_management_fee(&input)?;
        assert_eq!(report.excess_krw.as_deref(), Some("1"));
        assert!(
            report.findings.iter().any(
                |f| f.code == "OVER_CAP_AUDIT_CLAWBACK_RISK" && f.severity == Severity::Warning
            )
        );
        Ok(())
    }

    #[test]
    fn safety_rejects_negative_and_zero_target() {
        let mut input = safety_input(SafetyWorkType::Building);
        input.material_cost_krw = "-1".into();
        assert!(calc_safety_management_fee(&input).is_err());
        input.material_cost_krw = "0".into();
        input.direct_labor_cost_krw = "0".into();
        assert!(calc_safety_management_fee(&input).is_err());
        input = safety_input(SafetyWorkType::Building);
        input.change_order_input = Some(SafetyChangeOrderInput {
            original_target_krw: "0".into(),
            original_fee_krw: "1".into(),
            changed_target_krw: "1".into(),
            original_total_construction_cost_krw: None,
            changed_total_construction_cost_krw: None,
        });
        assert!(calc_safety_management_fee(&input).is_err());
    }

    #[test]
    fn settlement_vat_caps_and_fixed_insurance() -> Result<(), BoqError> {
        use SettlementItemKind::*;
        let input = CompletionSettlementInput {
            lines: [
                (NationalPension, "1101", true),
                (HealthInsurance, "800", false),
                (LongTermCare, "1210", true),
                (IndustrialAccidentInsurance, "500", false),
                (EmploymentInsurance, "1500", false),
            ]
            .into_iter()
            .map(|(item, receipt, vat)| SettlementLineInput {
                item,
                contract_budget_krw: "1000".into(),
                receipt_amount_krw: receipt.into(),
                receipt_includes_vat: vat,
            })
            .collect(),
            unsettled_advance_deduction_krw: Some("100".into()),
        };
        let report = audit_completion_settlement(&input)?;
        assert_eq!(report.lines[0].clean_supply_amount_krw, "1000");
        assert_eq!(report.lines[0].vat_stripped_krw, "101");
        assert_eq!(report.lines[1].refund_to_owner_krw, "200");
        assert_eq!(report.lines[2].recognized_amount_krw, "1000");
        assert_eq!(report.lines[2].over_budget_unrecoverable_krw, "100");
        assert_eq!(
            report.lines[3].settlement_class,
            SettlementClass::NonSettlementFixed
        );
        assert_eq!(report.lines[3].protected_amount_krw, "500");
        assert_eq!(report.lines[3].refund_to_owner_krw, "0");
        assert_eq!(report.lines[4].recognized_amount_krw, "1000");
        assert_eq!(report.total_recognized_amount_krw, "4800");
        assert_eq!(report.total_vat_stripped_krw, "211");
        assert_eq!(report.total_over_budget_unrecoverable_krw, "600");
        assert_eq!(report.net_settlement_payable_krw, "4700");
        assert!(
            report
                .findings
                .iter()
                .any(|f| f.code == "OVER_BUDGET_UNRECOVERABLE" && f.severity == Severity::Warning)
        );
        Ok(())
    }

    #[test]
    fn defect_all_tiers_and_ambiguous_items() -> Result<(), Box<dyn std::error::Error>> {
        use DefectWarrantyTier::*;
        let cases = [
            ("실내건축", Years1),
            ("미장", Years1),
            ("타일", Years1),
            ("터파기", Years2),
            ("방수", Years3),
            ("슬래브", Years5),
            ("철도 철근콘크리트", Years7),
            ("철근콘크리트 기둥", Years10),
            ("포장", NeedsHumanClassification),
            ("기계설비", NeedsHumanClassification),
            ("전기", NeedsHumanClassification),
            ("소방", NeedsHumanClassification),
        ];
        let headers = ["품명", "단위", "수량", "단가", "금액"];
        let mut rows = vec![
            headers
                .into_iter()
                .map(crate::export_xlsx::CellVal::text)
                .collect(),
        ];
        for (name, _) in cases {
            use crate::export_xlsx::CellVal;
            rows.push(vec![
                CellVal::text(name),
                CellVal::text("m2"),
                CellVal::number("1"),
                CellVal::number("100"),
                CellVal::number("100"),
            ]);
        }
        let bytes = crate::export_xlsx::write_xlsx_sheets(&[("내역", rows)])?;
        let health = crate::inspect_xlsx_health(&bytes, "defect.xlsx", None)?;
        let ctx = DefectClassificationContext {
            structure_scale: StructureScale::LargePublicBuilding,
        };
        let report = classify_defect_liability(&health.items, &ctx)?;
        assert_eq!(report, classify_defect_liability_report(&health, &ctx)?);
        assert_eq!(report.total_item_count, cases.len());
        for (name, tier) in cases {
            let item = report
                .items
                .iter()
                .find(|i| i.name == name)
                .ok_or("missing item")?;
            assert_eq!(item.tier, tier, "{name}: {item:?}");
            assert_eq!(item.warranty_years, tier.years());
        }
        assert_eq!(report.needs_human_count, 4);
        assert_eq!(report.needs_human_amount_krw, "400");
        assert_eq!(report.total_boq_amount_krw, "1200");
        assert!(report.conservation_ok);
        Ok(())
    }

    #[test]
    fn unfair_clause_patterns_and_clean_contract() -> Result<(), BoqError> {
        use UnfairClauseCode::*;
        let report = scan_unfair_subcontract_clauses(
            "제1조 민원 비용은 수급사업자가 부담한다.\n\n제2조 발주처 설계변경 증액이 미반영되면 추가공사비를 청구할 수 없다.\n\n제3조 물가변동에 따른 단가 조정을 요구하지 않는다.\n\n제4조 공사금액 2000만원의 지급보증을 면제한다.",
        )?;
        for code in [
            CivilComplaintPermitShift,
            BackToBackNoClaim,
            NoPriceEscalationWaiver,
            PaymentGuaranteeWaiver,
        ] {
            assert!(report.codes_detected.contains(&code), "{code:?}");
        }
        let indirect = scan_unfair_subcontract_clauses("공기 연장에 따른 간접비 청구를 포기한다.")?;
        assert!(indirect.codes_detected.contains(&IndirectCostWaiver));
        let standard = scan_unfair_subcontract_clauses(
            "제1조 계약금액은 산출내역서에 따른다.\n\n제2조 설계변경 및 물가변동에 따른 대금은 관계 법령에 따라 조정한다.\n\n제3조 원사업자는 지급보증서를 교부한다.\n\n제4조 민원 처리 비용은 원사업자가 부담한다.",
        )?;
        assert_eq!(standard.finding_count, 0, "{standard:?}");
        assert!(scan_unfair_subcontract_clauses(&"a".repeat(MAX_CONTRACT_TEXT_BYTES + 1)).is_err());
        assert!(scan_unfair_subcontract_clauses(" ").is_err());
        Ok(())
    }

    fn clock_input(jurisdiction: Jurisdiction) -> ContractClockInput {
        ContractClockInput {
            jurisdiction,
            initial_contract_amount_krw: "2000000000".into(),
            cumulative_increase_krw: "200000000".into(),
            bid_rate_pct: "85.99".into(),
            contract_date: "2024-01-01".into(),
            adjustment_request_date: Some("2024-03-31".into()),
            supplement_days: 5,
            as_of_date: Some("2024-03-30".into()),
        }
    }

    #[test]
    fn clock_leap_year_and_deadline_boundary() -> Result<(), BoqError> {
        let mut input = clock_input(Jurisdiction::National);
        let report = evaluate_contract_clock(&input)?;
        assert_eq!(report.esc_90_days_elapsed_date, "2024-03-31");
        assert_eq!(report.esc_window_open_as_of, Some(false));
        assert_eq!(
            report.adjustment_deadline_date.as_deref(),
            Some("2024-05-05")
        );
        input.as_of_date = Some("2024-03-31".into());
        assert_eq!(
            evaluate_contract_clock(&input)?.esc_window_open_as_of,
            Some(true)
        );
        input.as_of_date = Some("2024-05-05".into());
        let report = evaluate_contract_clock(&input)?;
        assert_eq!(report.adjustment_days_remaining_as_of, Some(0));
        assert_eq!(report.adjustment_deadline_passed_as_of, Some(false));
        input.as_of_date = Some("2024-05-06".into());
        let report = evaluate_contract_clock(&input)?;
        assert_eq!(report.adjustment_days_remaining_as_of, Some(-1));
        assert_eq!(report.adjustment_deadline_passed_as_of, Some(true));
        input.contract_date = "2023-02-29".into();
        assert!(evaluate_contract_clock(&input).is_err());
        Ok(())
    }

    #[test]
    fn clock_jurisdiction_and_exact_review_thresholds() -> Result<(), BoqError> {
        for (jurisdiction, amount, increase, applicable) in [
            (Jurisdiction::National, "2000000000", "200000000", false),
            (Jurisdiction::MetroLocal, "2000000000", "200000000", true),
            (Jurisdiction::BasicLocal, "500000000", "50000000", true),
        ] {
            let mut input = clock_input(jurisdiction);
            input.initial_contract_amount_krw = amount.into();
            input.cumulative_increase_krw = increase.into();
            let report = evaluate_contract_clock(&input)?;
            assert_eq!(report.pre_contract_review.applicable, applicable);
            assert_eq!(report.pre_contract_review.required, applicable);
            assert!(report.low_bid_deliberation.required);
            input.bid_rate_pct = "86.00".into();
            assert!(
                !evaluate_contract_clock(&input)?
                    .low_bid_deliberation
                    .required
            );
            input.bid_rate_pct = "85.99".into();
            input.cumulative_increase_krw = if jurisdiction == Jurisdiction::BasicLocal {
                "49999999"
            } else {
                "199999999"
            }
            .into();
            let report = evaluate_contract_clock(&input)?;
            assert!(!report.pre_contract_review.required);
            assert!(!report.low_bid_deliberation.required);
            input.initial_contract_amount_krw = if jurisdiction == Jurisdiction::BasicLocal {
                "499999999"
            } else {
                "1999999999"
            }
            .into();
            input.cumulative_increase_krw = increase.into();
            let report = evaluate_contract_clock(&input)?;
            assert!(!report.pre_contract_review.required);
            assert!(report.low_bid_deliberation.required);
        }

        // Audit #5 P2-08: future adjustment request (as_of < request_date) does not misreport remaining days.
        let mut future_req = clock_input(Jurisdiction::National);
        future_req.adjustment_request_date = Some("2024-06-01".into());
        future_req.as_of_date = Some("2024-04-01".into());
        let future_rep = evaluate_contract_clock(&future_req)?;
        assert_eq!(future_rep.adjustment_days_remaining_as_of, None);
        assert_eq!(future_rep.adjustment_deadline_passed_as_of, None);
        assert!(
            future_rep
                .findings
                .iter()
                .any(|f| f.code == "ADJUSTMENT_REQUEST_IN_FUTURE")
        );

        // Audit #5 P1-04: change order crossing 80B KRW triggers Article 4(1) recalc branch.
        let co_80b = calc_safety_management_fee(&SafetyFeeInput {
            work_type: SafetyWorkType::Building,
            material_cost_krw: "30000000000".into(),
            direct_labor_cost_krw: "20000000000".into(),
            owner_supplied_material_cost_krw: "0".into(),
            health_manager_target: false,
            declared_safety_fee_krw: None,
            change_order_input: Some(SafetyChangeOrderInput {
                original_target_krw: "50000000000".into(),
                original_fee_krw: "1000000000".into(),
                changed_target_krw: "90000000000".into(),
                original_total_construction_cost_krw: Some("70000000000".into()),
                changed_total_construction_cost_krw: Some("95000000000".into()),
            }),
        })?;
        assert!(
            co_80b
                .findings
                .iter()
                .any(|f| f.code == "SAFETY_CHANGE_ORDER_80B_RECALC_APPLIED")
        );
        assert!(
            co_80b
                .findings
                .iter()
                .any(|f| f.code == "CHANGE_ORDER_RECALCULATED" && f.message.contains("제4조제1항"))
        );

        // Fable P1-02 Counterexample 1: decrease from already >=80B stays proportional (NOT 80B recalc).
        let co_dec = calc_safety_management_fee(&SafetyFeeInput {
            work_type: SafetyWorkType::Building,
            material_cost_krw: "60000000000".into(),
            direct_labor_cost_krw: "40000000000".into(),
            owner_supplied_material_cost_krw: "0".into(),
            health_manager_target: true,
            declared_safety_fee_krw: None,
            change_order_input: Some(SafetyChangeOrderInput {
                original_target_krw: "100000000000".into(),
                original_fee_krw: "3000000000".into(),
                changed_target_krw: "90000000000".into(),
                original_total_construction_cost_krw: None,
                changed_total_construction_cost_krw: Some("120000000000".into()),
            }),
        })?;
        assert!(
            !co_dec
                .findings
                .iter()
                .any(|f| f.code == "SAFETY_CHANGE_ORDER_80B_RECALC_APPLIED")
        );
        assert_eq!(
            co_dec
                .change_order
                .as_ref()
                .map(|c| c.recalculated_fee_krw.as_str()),
            Some("2700000000")
        );

        // Fable P1-02 Counterexample 2: omitting changed_total still triggers 80B recalc when
        // changed_target >= 80B, and changed_total < changed_target is rejected.
        let co_omitted_total = calc_safety_management_fee(&SafetyFeeInput {
            work_type: SafetyWorkType::Building,
            material_cost_krw: "40000000000".into(),
            direct_labor_cost_krw: "30000000000".into(),
            owner_supplied_material_cost_krw: "0".into(),
            health_manager_target: false,
            declared_safety_fee_krw: None,
            change_order_input: Some(SafetyChangeOrderInput {
                original_target_krw: "70000000000".into(),
                original_fee_krw: "1700000000".into(),
                changed_target_krw: "85000000000".into(),
                original_total_construction_cost_krw: None,
                changed_total_construction_cost_krw: None,
            }),
        })?;
        assert!(
            co_omitted_total
                .findings
                .iter()
                .any(|f| f.code == "SAFETY_CHANGE_ORDER_80B_RECALC_APPLIED")
        );
        assert!(
            calc_safety_management_fee(&SafetyFeeInput {
                work_type: SafetyWorkType::Building,
                material_cost_krw: "40000000000".into(),
                direct_labor_cost_krw: "30000000000".into(),
                owner_supplied_material_cost_krw: "0".into(),
                health_manager_target: false,
                declared_safety_fee_krw: None,
                change_order_input: Some(SafetyChangeOrderInput {
                    original_target_krw: "70000000000".into(),
                    original_fee_krw: "1700000000".into(),
                    changed_target_krw: "85000000000".into(),
                    original_total_construction_cost_krw: None,
                    changed_total_construction_cost_krw: Some("70000000000".into()),
                }),
            })
            .is_err()
        );

        // Fable P1-02 Counterexample 3: Civil 85B total uses 2.60% (NOT 2.73% health manager rate,
        // which starts at 100B for Civil under Annex 5).
        let co_civil_85b = calc_safety_management_fee(&SafetyFeeInput {
            work_type: SafetyWorkType::Civil,
            material_cost_krw: "30000000000".into(),
            direct_labor_cost_krw: "20000000000".into(),
            owner_supplied_material_cost_krw: "0".into(),
            health_manager_target: false,
            declared_safety_fee_krw: None,
            change_order_input: Some(SafetyChangeOrderInput {
                original_target_krw: "50000000000".into(),
                original_fee_krw: "1300000000".into(),
                changed_target_krw: "60000000000".into(),
                original_total_construction_cost_krw: Some("70000000000".into()),
                changed_total_construction_cost_krw: Some("85000000000".into()),
            }),
        })?;
        assert_eq!(
            co_civil_85b
                .change_order
                .as_ref()
                .map(|c| c.recalculated_fee_krw.as_str()),
            Some("1560000000")
        );
        // Civil crossing 100B uses 2.73% health manager rate: 60B * 2.73% = 1,638,000,000.
        let co_civil_100b = calc_safety_management_fee(&SafetyFeeInput {
            work_type: SafetyWorkType::Civil,
            material_cost_krw: "30000000000".into(),
            direct_labor_cost_krw: "20000000000".into(),
            owner_supplied_material_cost_krw: "0".into(),
            health_manager_target: false,
            declared_safety_fee_krw: None,
            change_order_input: Some(SafetyChangeOrderInput {
                original_target_krw: "50000000000".into(),
                original_fee_krw: "1300000000".into(),
                changed_target_krw: "60000000000".into(),
                original_total_construction_cost_krw: Some("70000000000".into()),
                changed_total_construction_cost_krw: Some("100000000000".into()),
            }),
        })?;
        assert_eq!(
            co_civil_100b
                .change_order
                .as_ref()
                .map(|c| c.recalculated_fee_krw.as_str()),
            Some("1638000000")
        );

        // COS P2-01: Civil 85B total with 3B changed_target uses From500MUnder5B band label (NOT "50억 원 이상").
        let co_civil_mid = calc_safety_management_fee(&SafetyFeeInput {
            work_type: SafetyWorkType::Civil,
            material_cost_krw: "1500000000".into(),
            direct_labor_cost_krw: "1000000000".into(),
            owner_supplied_material_cost_krw: "0".into(),
            health_manager_target: false,
            declared_safety_fee_krw: None,
            change_order_input: Some(SafetyChangeOrderInput {
                original_target_krw: "2500000000".into(),
                original_fee_krw: "60000000".into(),
                changed_target_krw: "3000000000".into(),
                original_total_construction_cost_krw: Some("70000000000".into()),
                changed_total_construction_cost_krw: Some("85000000000".into()),
            }),
        })?;
        assert!(
            co_civil_mid
                .findings
                .iter()
                .any(|f| f.code == "SAFETY_CHANGE_ORDER_80B_RECALC_APPLIED"
                    && f.message.contains("5억~50억 원 미만 구간 요율"))
        );
        Ok(())
    }
}
