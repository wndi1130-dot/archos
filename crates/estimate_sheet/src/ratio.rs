//! 비율 줄 알아보기(59-9f2). 파이썬 `_ratio_*`·`_link_ratios`.
//!
//! 재료·노무·경비 가운데 단가 칸과 금액 칸의 수식이 닫힌 두 꼴(A: `SUMIF` 단가 × 율, B: 금액 합 × 수량 %)
//! 가운데 하나이고 저장된 값이 그 셈과 정확히 같을 때만 기준 줄에 잇는다.

use crate::header::mapped_columns;
use crate::input::{Cell, CellType, Grid};
use crate::model::{
    Component, Flag, FlagSet, MAX_COLUMN, MAX_ROW, Ratio, Role, RoleMap, Row, RowKind,
};
use crate::num::{EXACT, LOOSE, dec};
use crate::rows::value;
use crate::scan::{Scan, all_digits};
use pydecimal::{Decimal, Rounding, Signal};
use std::collections::{BTreeMap, BTreeSet};

/// 파이썬 `_percent_unit(unit)`: 단위 글이 NFKC와 앞뒤 공백 지움 뒤 정확히 `%`인가.
pub(crate) fn percent_unit(unit: Option<&str>) -> bool {
    unit.is_some_and(|unit| pytext::strip(&pytext::nfkc(unit)) == "%")
}

/// 파이썬 `_factor(values)`: 수량, `%` 단위면 수량÷100.
pub(crate) fn factor(values: &RoleMap<Option<String>>) -> Result<Decimal, Signal> {
    let quantity = dec(values[Role::Quantity].as_deref().unwrap_or(""))?;
    if percent_unit(values[Role::Unit].as_deref()) {
        EXACT.scaleb(&quantity, -2)
    } else {
        Ok(quantity)
    }
}

/// 파이썬 `_ratio_formula(cell)`: 따옴표 속이 숫자 1~8자뿐인 수식만 받아 공백을 모두 지운다.
fn ratio_formula(cell: Option<&Cell<'_>>) -> Option<String> {
    let formula = cell?.formula.filter(|formula| !formula.is_empty())?;
    let pieces: Vec<&str> = formula.split('"').collect();
    // 따옴표가 짝수 개면 조각은 홀수 개이고, 홀수 번째(0부터) 조각이 따옴표 속이다.
    if pieces.len().is_multiple_of(2)
        || !pieces
            .iter()
            .skip(1)
            .step_by(2)
            .all(|quoted| all_digits(quoted, 1, 8))
    {
        return None;
    }
    Some(pytext::remove_spaces(formula))
}

/// 주소 꼴 `\$?[A-Z]{1,3}\$?[0-9]+`을 먹고 그 글을 돌려준다.
fn reference<'a>(scan: &mut Scan<'a>) -> Option<&'a str> {
    let start = scan.rest();
    scan.eat("$");
    if scan.take(|c| c.is_ascii_uppercase(), 3).is_empty() {
        return None;
    }
    scan.eat("$");
    scan.digits()?;
    Some(&start[..start.len() - scan.rest().len()])
}

/// 파이썬 `_ratio_address(text)`: 같은 시트의 유효한 칸 주소면 `(행, 열)`.
fn address(text: &str) -> Option<(u32, u32)> {
    let mut scan = Scan::new(text);
    scan.eat("$");
    let letters = scan.take(|c| c.is_ascii_uppercase(), 3);
    scan.eat("$");
    let digits = scan.digits()?;
    if letters.is_empty() || !scan.done() {
        return None;
    }
    let digits = digits.trim_start_matches('0');
    if digits.is_empty() || digits.len() > 7 {
        return None;
    }
    let column = crate::input::letters_to_number(letters);
    let row: u32 = digits.parse().ok()?;
    ((1..=MAX_COLUMN).contains(&column) && (1..=MAX_ROW).contains(&row)).then_some((row, column))
}

/// 끝수 자리 `-?[0-9]`를 먹는다.
fn digit_count(scan: &mut Scan<'_>) -> Option<i64> {
    let negative = scan.eat("-");
    let digit = scan.eat_if(|c| c.is_ascii_digit())?.to_digit(10)?;
    let digit = i64::from(digit);
    Some(if negative { -digit } else { digit })
}

fn rounding_function(scan: &mut Scan<'_>) -> bool {
    scan.eat("ROUNDDOWN(") || scan.eat("TRUNC(")
}

/// A꼴 단가 `SUMIF(As:Ae,"K",Bs:Be)`의 잡은 조각.
struct PriceA<'a> {
    first: &'a str,
    last: &'a str,
    criterion: &'a str,
    base_first: &'a str,
    base_last: &'a str,
}

fn price_a(formula: &str) -> Option<PriceA<'_>> {
    let mut scan = Scan::new(formula);
    if !scan.eat("SUMIF(") {
        return None;
    }
    let first = reference(&mut scan)?;
    if !scan.eat(":") {
        return None;
    }
    let last = reference(&mut scan)?;
    if !scan.eat(",\"") {
        return None;
    }
    let criterion = scan.take(|c| c.is_ascii_digit(), 8);
    if criterion.is_empty() || !scan.eat("\",") {
        return None;
    }
    let base_first = reference(&mut scan)?;
    if !scan.eat(":") {
        return None;
    }
    let base_last = reference(&mut scan)?;
    (scan.eat(")") && scan.done()).then_some(PriceA {
        first,
        last,
        criterion,
        base_first,
        base_last,
    })
}

/// A꼴 금액 `F(P*N,d)` 또는 `F((P)*N,d)`의 잡은 조각.
struct AmountA<'a> {
    price: &'a str,
    rate: &'a str,
    digits: i64,
}

fn amount_a(formula: &str) -> Option<AmountA<'_>> {
    let mut scan = Scan::new(formula);
    if !rounding_function(&mut scan) {
        return None;
    }
    let price = if scan.eat("(") {
        let price = reference(&mut scan)?;
        if !scan.eat(")") {
            return None;
        }
        price
    } else {
        reference(&mut scan)?
    };
    if !scan.eat("*") {
        return None;
    }
    let rate = reference(&mut scan)?;
    if !scan.eat(",") {
        return None;
    }
    let digits = digit_count(&mut scan)?;
    (scan.eat(")") && scan.done()).then_some(AmountA {
        price,
        rate,
        digits,
    })
}

/// B꼴 단가 `T1+…+Tn`의 항들.
fn price_b(formula: &str) -> Option<Vec<&str>> {
    let mut scan = Scan::new(formula);
    let mut terms = vec![reference(&mut scan)?];
    while scan.eat("+") {
        terms.push(reference(&mut scan)?);
    }
    scan.done().then_some(terms)
}

/// B꼴 금액 `F(Q*1/100*P,d)`의 잡은 조각.
struct AmountB<'a> {
    quantity: &'a str,
    price: &'a str,
    digits: i64,
}

fn amount_b(formula: &str) -> Option<AmountB<'_>> {
    let mut scan = Scan::new(formula);
    if !rounding_function(&mut scan) {
        return None;
    }
    let quantity = reference(&mut scan)?;
    if !scan.eat("*1/100*") {
        return None;
    }
    let price = reference(&mut scan)?;
    if !scan.eat(",") {
        return None;
    }
    let digits = digit_count(&mut scan)?;
    (scan.eat(")") && scan.done()).then_some(AmountB {
        quantity,
        price,
        digits,
    })
}

/// 두 수식이 A꼴인가, B꼴인가(글 꼴만 본다).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    A,
    B,
}

fn shape(price: &str, amount: &str) -> Option<Shape> {
    if price_a(price).is_some() && amount_a(amount).is_some() {
        Some(Shape::A)
    } else if price_b(price).is_some() && amount_b(amount).is_some() {
        Some(Shape::B)
    } else {
        None
    }
}

/// 파이썬 `_ratio_pair`: 그 몫의 단가·금액 칸 수식(둘 다 열 짝이 있을 때만).
fn ratio_pair(
    cells: Option<&BTreeMap<u32, Cell<'_>>>,
    mapped: &RoleMap<Option<u32>>,
    component: Component,
) -> (Option<String>, Option<String>) {
    let (Some(price), Some(amount)) = (
        mapped[component.price_role()],
        mapped[component.amount_role()],
    ) else {
        return (None, None);
    };
    let formula_at = |column: u32| ratio_formula(cells.and_then(|cells| cells.get(&column)));
    (formula_at(price), formula_at(amount))
}

/// 파이썬 `_ratio_base_total`: 기준 줄 금액의 합. 하나라도 없으면 없음(없는 금액을 0으로 보지 않는다).
fn base_total(
    base_rows: &[u32],
    parsed: &BTreeMap<u32, &Row>,
    role: Role,
) -> Result<Option<Decimal>, Signal> {
    if base_rows.is_empty() {
        return Ok(None);
    }
    let mut total = Decimal::zero();
    for number in base_rows {
        let amount = parsed
            .get(number)
            .filter(|item| item.kind == RowKind::Item)
            .and_then(|item| item.values[role].as_deref());
        let Some(amount) = amount else {
            return Ok(None);
        };
        total = EXACT.add(&total, &dec(amount)?)?;
    }
    Ok(Some(total))
}

/// 파이썬 `_ratio_amount_ok`: 저장된 단가가 기준 합과 같고, 저장된 금액이 버림 셈과 같은가.
fn amount_ok(
    values: &RoleMap<Option<String>>,
    component: Component,
    price: &Decimal,
    factor: &Decimal,
    rate: &Decimal,
    digits: i64,
) -> Result<bool, Signal> {
    let cached_price = values[component.price_role()].as_deref();
    let cached_amount = values[component.amount_role()].as_deref();
    let (Some(cached_price), Some(cached_amount)) = (cached_price, cached_amount) else {
        return Ok(false);
    };
    if dec(cached_price)? != *price {
        return Ok(false);
    }
    let product = LOOSE.mul(&LOOSE.mul(factor, rate)?, price)?;
    let expected = LOOSE.quantize(&product, -digits, Rounding::Down)?;
    Ok(dec(cached_amount)? == expected)
}

fn base_component(
    mapped: &RoleMap<Option<u32>>,
    accept: impl Fn(u32) -> bool,
) -> Option<Component> {
    Component::ALL
        .into_iter()
        .find(|name| mapped[name.amount_role()].is_some_and(&accept))
}

/// 파이썬 `_ratio_candidate_a`.
fn candidate_a(
    row: &Row,
    price_formula: &str,
    amount_formula: &str,
    grid: &Grid<'_>,
    parsed: &BTreeMap<u32, &Row>,
    mapped: &RoleMap<Option<u32>>,
    component: Component,
) -> Result<Option<Ratio>, Signal> {
    let (Some(p), Some(a)) = (price_a(price_formula), amount_a(amount_formula)) else {
        return Ok(None);
    };
    let values = &row.values;
    let number = row.row;
    if values[Role::Quantity].as_deref() != Some("1") || percent_unit(values[Role::Unit].as_deref())
    {
        return Ok(None);
    }
    let addresses = (
        address(p.first),
        address(p.last),
        address(p.base_first),
        address(p.base_last),
        address(a.price),
        address(a.rate),
    );
    let (
        Some(first),
        Some(last),
        Some(base_first),
        Some(base_last),
        Some(price),
        Some(rate_address),
    ) = addresses
    else {
        return Ok(None);
    };
    let mapped_anywhere = |column: u32| Role::ALL.iter().any(|role| mapped[*role] == Some(column));
    let shape_ok = first.0 == base_first.0
        && last.0 == base_last.0
        && first.0 <= last.0
        && first.1 == last.1
        && base_first.1 == base_last.1
        && first.1 != base_first.1
        && Some(price) == mapped[component.price_role()].map(|column| (number, column))
        && rate_address.0 == number
        && !mapped_anywhere(rate_address.1);
    if !shape_ok {
        return Ok(None);
    }
    let Some(base) = base_component(mapped, |column| column == base_first.1) else {
        return Ok(None);
    };
    let rate_cell = grid
        .get(&number)
        .and_then(|cells| cells.get(&rate_address.1));
    let Some(rate_cell) =
        rate_cell.filter(|cell| cell.kind == CellType::Number && cell.has_value())
    else {
        return Ok(None);
    };
    let mut marks = FlagSet::default();
    let rate_text = value(Some(rate_cell), Role::Quantity, &mut marks)?;
    let Some(rate_text) = rate_text.filter(|_| marks.is_empty()) else {
        return Ok(None);
    };
    let rate = dec(&rate_text)?;
    if rate <= Decimal::zero() || rate > Decimal::from_u64(1) {
        return Ok(None);
    }
    let criterion_number = dec(p.criterion)?;
    let mut selected = Vec::new();
    for (&r, cells) in grid.range(first.0..=last.0) {
        let Some(cell) = cells
            .get(&first.1)
            .filter(|cell| cell.has_value() && !cell.raw().is_empty())
        else {
            continue;
        };
        if cell.kind != CellType::String {
            return Ok(None);
        }
        if cell.raw() == p.criterion {
            if r == number {
                return Ok(None);
            }
            selected.push(r);
        } else if Decimal::parse(pytext::strip(cell.raw()))
            .is_ok_and(|other| other == criterion_number)
        {
            // 글자는 다르지만 숫자로 같은 표시가 있으면 SUMIF가 그 줄도 더하므로 잇지 않는다.
            return Ok(None);
        }
    }
    let Some(base_sum) = base_total(&selected, parsed, base.amount_role())? else {
        return Ok(None);
    };
    if !amount_ok(
        values,
        component,
        &base_sum,
        &Decimal::from_u64(1),
        &rate,
        a.digits,
    )? {
        return Ok(None);
    }
    Ok(Some(Ratio {
        component,
        base_component: base,
        rate: rate_text,
        base_rows: selected,
    }))
}

/// 파이썬 `_ratio_candidate_b`.
fn candidate_b(
    row: &Row,
    price_formula: &str,
    amount_formula: &str,
    parsed: &BTreeMap<u32, &Row>,
    mapped: &RoleMap<Option<u32>>,
    component: Component,
) -> Result<Option<Ratio>, Signal> {
    let (Some(a), Some(terms)) = (amount_b(amount_formula), price_b(price_formula)) else {
        return Ok(None);
    };
    if !percent_unit(row.values[Role::Unit].as_deref()) {
        return Ok(None);
    }
    let number = row.row;
    let here = |role: Role| mapped[role].map(|column| (number, column));
    if address(a.quantity) != here(Role::Quantity)
        || address(a.price) != here(component.price_role())
    {
        return Ok(None);
    }
    let Some(addresses) = terms
        .iter()
        .map(|term| address(term))
        .collect::<Option<Vec<_>>>()
    else {
        return Ok(None);
    };
    let columns: BTreeSet<u32> = addresses.iter().map(|(_, column)| *column).collect();
    let mut base_rows: Vec<u32> = addresses.iter().map(|(r, _)| *r).collect();
    base_rows.sort_unstable();
    let distinct = base_rows.windows(2).all(|pair| pair[0] != pair[1]);
    if columns.len() != 1 || base_rows.contains(&number) || !distinct {
        return Ok(None);
    }
    let Some(base) = base_component(mapped, |column| columns.contains(&column)) else {
        return Ok(None);
    };
    let Some(base_sum) = base_total(&base_rows, parsed, base.amount_role())? else {
        return Ok(None);
    };
    let factor = factor(&row.values)?;
    if !amount_ok(
        &row.values,
        component,
        &base_sum,
        &factor,
        &Decimal::from_u64(1),
        a.digits,
    )? {
        return Ok(None);
    }
    Ok(Some(Ratio {
        component,
        base_component: base,
        rate: "1".to_owned(),
        base_rows,
    }))
}

/// 파이썬 `_link_ratios`: 후보를 먼저 모두 모으고, 다른 후보를 기준으로 삼는 후보만 한 번 거절한다.
pub(crate) fn link_ratios(
    grid: &Grid<'_>,
    rows: &mut [Row],
    mapping: &RoleMap<Option<String>>,
) -> Result<(), Signal> {
    let mapped = mapped_columns(mapping);
    let mut candidates: BTreeMap<u32, Ratio> = BTreeMap::new();
    {
        let parsed: BTreeMap<u32, &Row> = rows.iter().map(|row| (row.row, row)).collect();
        for row in rows.iter().filter(|row| row.kind == RowKind::Item) {
            let mut possibilities = Vec::new();
            for component in Component::PARTS {
                let (Some(price), Some(amount)) =
                    ratio_pair(grid.get(&row.row), &mapped, component)
                else {
                    continue;
                };
                let matched = match shape(&price, &amount) {
                    Some(Shape::A) => {
                        candidate_a(row, &price, &amount, grid, &parsed, &mapped, component)?
                    }
                    Some(Shape::B) => {
                        candidate_b(row, &price, &amount, &parsed, &mapped, component)?
                    }
                    None => None,
                };
                possibilities.extend(matched);
            }
            if let [only] = &possibilities[..] {
                candidates.insert(row.row, only.clone());
            }
        }
    }
    let accepted: BTreeMap<u32, Ratio> = candidates
        .iter()
        .filter(|(_, ratio)| {
            !ratio
                .base_rows
                .iter()
                .any(|base| candidates.contains_key(base))
        })
        .map(|(number, ratio)| (*number, ratio.clone()))
        .collect();
    for row in rows.iter_mut() {
        // 같은 행 번호의 줄은 하나뿐이다(행마다 줄 하나를 만든다).
        if let Some(ratio) = accepted.get(&row.row) {
            row.ratio = Some(ratio.clone());
        }
    }
    // 수식 글 꼴은 맞는데 잇지 못한 줄은 사람이 보도록 표시만 한다(값·단위·주소 한계는 보지 않는다).
    for row in rows
        .iter_mut()
        .filter(|row| row.kind == RowKind::Item && row.ratio.is_none())
    {
        let unlinked = Component::PARTS.into_iter().any(|component| {
            matches!(ratio_pair(grid.get(&row.row), &mapped, component), (Some(price), Some(amount)) if shape(&price, &amount).is_some())
        });
        if unlinked {
            row.flags.insert(Flag::RatioUnlinked);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        assert_eq!(address("A1"), Some((1, 1)));
        assert_eq!(address("$XFD$1048576"), Some((1_048_576, 16_384)));
        assert_eq!(address("B007"), Some((7, 2)));
        assert_eq!(address("XFE1"), None);
        assert_eq!(address("A0"), None);
        assert_eq!(address("A1048577"), None);
        assert_eq!(address("A12345678"), None);
        assert_eq!(address("A00000000012"), Some((12, 1)));
        assert_eq!(address("ABCD1"), None);
        assert_eq!(address("a1"), None);
        assert_eq!(address("A1 "), None);
        assert_eq!(address("A$"), None);
    }

    #[test]
    fn formula_shapes() {
        let p = price_a("SUMIF($A$2:$A$9,\"12\",H2:H9)").unwrap();
        assert_eq!(
            (p.first, p.last, p.criterion, p.base_first, p.base_last),
            ("$A$2", "$A$9", "12", "H2", "H9")
        );
        assert!(price_a("SUMIF(A2:A9,\"\",H2:H9)").is_none());
        assert!(price_a("SUMIF(A2:A9,\"123456789\",H2:H9)").is_none());
        assert!(price_a("SUMIFS(A2:A9,\"1\",H2:H9)").is_none());
        assert!(price_a("sumif(A2:A9,\"1\",H2:H9)").is_none());
        assert!(price_a("SUMIF(A2:A9,\"1\",H2:H9) ").is_none());
        let a = amount_a("ROUNDDOWN((G5)*K5,-1)").unwrap();
        assert_eq!((a.price, a.rate, a.digits), ("G5", "K5", -1));
        let a = amount_a("TRUNC(G5*$K$5,0)").unwrap();
        assert_eq!((a.price, a.rate, a.digits), ("G5", "$K$5", 0));
        assert!(amount_a("ROUND(G5*K5,0)").is_none());
        assert!(amount_a("TRUNC(G5*K5,10)").is_none());
        assert!(amount_a("TRUNC((G5*K5,0)").is_none());
        assert_eq!(price_b("H2+H3+$H$7").unwrap(), ["H2", "H3", "$H$7"]);
        assert_eq!(price_b("H2").unwrap(), ["H2"]);
        assert!(price_b("H2+").is_none());
        assert!(price_b("H2-H3").is_none());
        let b = amount_b("TRUNC(F9*1/100*G9,-3)").unwrap();
        assert_eq!((b.quantity, b.price, b.digits), ("F9", "G9", -3));
        assert!(amount_b("TRUNC(F9*1/1000*G9,0)").is_none());
        assert!(shape("H2", "TRUNC(F9*1/100*G9,0)") == Some(Shape::B));
        assert!(shape("H2", "TRUNC(F9*K9,0)").is_none());
    }

    #[test]
    fn percent_units() {
        assert!(percent_unit(Some("%")));
        assert!(percent_unit(Some(" ％ ")));
        assert!(!percent_unit(Some("%%")));
        assert!(!percent_unit(Some("퍼센트")));
        assert!(!percent_unit(None));
    }
}
