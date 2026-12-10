//! 줄 읽기: 칸 값 정리, 줄 종류 판정, 금액 칸 표시. 파이썬 `_value`·`_kind`·`_money_reading`·`_rows`.

use crate::header::{group_of, is_header_word, key, mapped_columns, role_of, sub_of};
use crate::input::{Cell, CellType, Grid, Ranges, raw_of};
use crate::model::{Flag, FlagSet, Role, RoleMap, Row, RowKind};
use crate::num::number;
use crate::scan::{Scan, is_code, is_control, is_number_text};
use pydecimal::Signal;
use std::collections::BTreeMap;

/// 파이썬 `_value(cell, role, flags)`: 칸 하나를 그 역할의 값으로 읽는다.
pub(crate) fn value(
    cell: Option<&Cell<'_>>,
    role: Role,
    flags: &mut FlagSet,
) -> Result<Option<String>, Signal> {
    let Some(cell) = cell.filter(|cell| cell.has_value()) else {
        if cell.is_some_and(|cell| cell.formula.is_some()) {
            flags.insert(Flag::NoCache);
        }
        return Ok(None);
    };
    if cell.kind == CellType::Error {
        flags.insert(Flag::ErrorCell);
        return Ok(None);
    }
    if let Some(limit) = role.text_limit() {
        let mut text = pytext::nfc(cell.raw())
            .replace("\r\n", "\n")
            .replace('\r', "\n");
        if !role.is_multiline() && text.contains('\n') {
            text = text.replace('\n', " ");
            flags.insert(Flag::TextCleaned);
        }
        let cleaned: String = text
            .chars()
            .map(|c| if is_control(c) { ' ' } else { c })
            .collect();
        if cleaned != text {
            flags.insert(Flag::TextCleaned);
        }
        let mut text = pytext::strip(&cleaned);
        if pytext::char_len(text) > limit {
            text = pytext::char_prefix(text, limit);
            flags.insert(Flag::TextTruncated);
        }
        let text = pytext::nfc(text);
        if role == Role::Code && !text.is_empty() && !is_code(&text) {
            flags.insert(Flag::BadCode);
        }
        return Ok(if text.is_empty() { None } else { Some(text) });
    }
    match cell.kind {
        CellType::Number => number(cell.raw(), flags),
        CellType::String => {
            let normalized = pytext::nfkc(cell.raw());
            let text = pytext::strip(&normalized);
            if text.is_empty() || ["-", "–", "—", "―", "−"].contains(&text) {
                return Ok(None);
            }
            if is_number_text(text) {
                flags.insert(Flag::NumberText);
                return number(&text.replace(',', ""), flags);
            }
            flags.insert(Flag::BadNumber);
            Ok(None)
        }
        _ => {
            flags.insert(Flag::BadNumber);
            Ok(None)
        }
    }
}

const SUMMARY_BRACKETS: &str = "()[]{}<>「」『』【】〔〕";

/// 파이썬 `_kind(values, number_flags)`: 줄 종류.
fn kind(values: &RoleMap<Option<String>>, number_flags: FlagSet) -> RowKind {
    let name = values[Role::Name].as_deref();
    let unit = values[Role::Unit].as_deref();
    let quantity = values[Role::Quantity].as_deref();
    if let Some(name) = name {
        let spaced: String = pytext::nfkc(name)
            .chars()
            .map(|c| if SUMMARY_BRACKETS.contains(c) { ' ' } else { c })
            .collect();
        let summary = pytext::collapse_spaces(&spaced);
        let joined = summary.replace(' ', "");
        if ["합계", "총계", "총합계"].contains(&joined.as_str()) {
            return RowKind::Total;
        }
        if ["소계", "계"].contains(&joined.as_str()) {
            return RowKind::Subtotal;
        }
        if quantity.is_none() && unit.is_none() {
            if joined.ends_with("합계") || joined.ends_with("총계") {
                return RowKind::Total;
            }
            if joined.ends_with("소계") || summary.ends_with(" 계") {
                return RowKind::Subtotal;
            }
        }
        if name.starts_with(['※', '*', '＊']) && quantity.is_none() {
            return RowKind::Note;
        }
        if quantity.is_some() {
            return RowKind::Item;
        }
        let no_numbers = Role::NUMBERS
            .iter()
            .all(|role| matches!(values[*role].as_deref(), None | Some("0")));
        if unit.is_none() && no_numbers && number_flags.is_empty() {
            return RowKind::Heading;
        }
    }
    RowKind::Unclear
}

/// 닫힌 표시 목록: `(?:관급|지급)(?:자재)?[0-9]{0,2}` → 관급, `별도(?:계상)?` → 별도계상.
fn marker_flag(key: &str) -> Option<Flag> {
    let mut scan = Scan::new(key);
    if scan.eat("관급") || scan.eat("지급") {
        scan.eat("자재");
        scan.take(|c| c.is_ascii_digit(), 2);
        return scan.done().then_some(Flag::OwnerSupply);
    }
    if scan.eat("별도") {
        scan.eat("계상");
        return scan.done().then_some(Flag::PricedElsewhere);
    }
    None
}

/// 파이썬 `_marker(cell)`: 금액 칸 글이 닫힌 표시 목록에 들면 (정규화한 글, 표시).
fn marker(cell: Option<&Cell<'_>>) -> Option<(String, Flag)> {
    let cell = cell.filter(|cell| cell.kind == CellType::String && cell.has_value())?;
    let key = key(cell.raw());
    let flag = marker_flag(&key)?;
    Some((key, flag))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MoneyState {
    Mark,
    Bad,
    Empty,
    Zero,
    Number,
}

/// 금액 칸 역할 여덟(`_MONEY_ROLES`): 수량을 뺀 숫자 역할.
const MONEY_ROLES: [Role; 8] = [
    Role::MaterialPrice,
    Role::MaterialAmount,
    Role::LaborPrice,
    Role::LaborAmount,
    Role::ExpensePrice,
    Role::ExpenseAmount,
    Role::TotalPrice,
    Role::TotalAmount,
];

/// 파이썬 `_money_reading`: ITEM 줄 금액 칸의 관급·별도계상 표시와 빈 몫의 0을 읽는다.
fn money_reading<'line, 'grid: 'line>(
    cell_at: impl Fn(u32) -> Option<&'line Cell<'grid>>,
    mapped: &RoleMap<Option<u32>>,
    values: &mut RoleMap<Option<String>>,
    marks: &RoleMap<FlagSet>,
    flags: &mut FlagSet,
) {
    let mut states: RoleMap<Option<MoneyState>> = RoleMap::default();
    let mut markers: Vec<(String, Flag)> = Vec::new();
    for role in MONEY_ROLES {
        let Some(column) = mapped[role] else {
            continue;
        };
        let found = if marks[role] == FlagSet::only(Flag::BadNumber) {
            marker(cell_at(column))
        } else {
            None
        };
        states[role] = Some(match (found, values[role].as_deref()) {
            (Some(found), _) => {
                if !markers.contains(&found) {
                    markers.push(found);
                }
                MoneyState::Mark
            }
            (None, None) if marks[role].intersects(FlagSet::BAD_MARKS) => MoneyState::Bad,
            (None, None) => MoneyState::Empty,
            (None, Some("0")) => MoneyState::Zero,
            (None, Some(_)) => MoneyState::Number,
        });
    }
    let state = |role: Role| states[role];
    if !markers.is_empty() {
        let quiet = MONEY_ROLES
            .iter()
            .filter_map(|role| state(*role))
            .all(|s| matches!(s, MoneyState::Mark | MoneyState::Empty | MoneyState::Zero));
        if let ([(_, flag)], true) = (&markers[..], quiet) {
            for role in MONEY_ROLES {
                if state(role).is_some() {
                    values[role] = Some("0".to_owned());
                }
            }
            flags.remove(Flag::BadNumber);
            flags.insert(*flag);
        }
        return;
    }
    let any_bad = MONEY_ROLES
        .iter()
        .any(|role| state(*role) == Some(MoneyState::Bad));
    let component_number = MONEY_ROLES[..6]
        .iter()
        .any(|role| state(*role) == Some(MoneyState::Number));
    if any_bad || !component_number {
        return;
    }
    for pair in MONEY_ROLES[..6].chunks(2) {
        let (price, amount) = (pair[0], pair[1]);
        let own: Vec<Role> = [price, amount]
            .into_iter()
            .filter(|role| state(*role).is_some())
            .collect();
        let has = |wanted: MoneyState| own.iter().any(|role| state(*role) == Some(wanted));
        if state(price).is_none() || has(MoneyState::Number) || !has(MoneyState::Empty) {
            continue;
        }
        for role in own {
            if state(role) == Some(MoneyState::Empty) {
                values[role] = Some("0".to_owned());
            }
        }
        flags.insert(Flag::BlankAsZero);
    }
}

fn empty_row(row: u32, kind: RowKind, values: RoleMap<Option<String>>, flags: FlagSet) -> Row {
    Row {
        row,
        kind,
        level: None,
        title: None,
        path: Vec::new(),
        values,
        price_basis: None,
        line_key: None,
        flags,
        ratio: None,
    }
}

/// 파이썬 `_rows(rows, bounds, mapping, ranges)`: 머리글 아래 줄들을 읽는다.
pub(crate) fn rows(
    grid: &Grid<'_>,
    bounds: [u32; 2],
    mapping: &RoleMap<Option<String>>,
    ranges: &Ranges,
) -> Result<Vec<Row>, Signal> {
    let mut result: Vec<Row> = Vec::new();
    let mapped = mapped_columns(mapping);
    let mapped_list: Vec<u32> = Role::ALL.iter().filter_map(|role| mapped[*role]).collect();
    // 상태가 PARSED이면 NAME 열은 늘 있다. 없으면 읽을 줄이 없다.
    let Some(name_column) = mapped[Role::Name] else {
        return Ok(result);
    };
    // 한 행 가로 병합이 NAME 칸을 덮으면 병합의 왼쪽 위 칸을 이름으로 읽는다(행마다 첫 병합).
    let mut spans: BTreeMap<u32, u32> = BTreeMap::new();
    for &(top, bottom, left, right) in &ranges.merged {
        if top == bottom && left < name_column && name_column <= right {
            spans.entry(top).or_insert(left);
        }
    }
    let mut previous_first: Option<u32> = None;
    for (&r, line) in grid {
        let span = spans.get(&r).copied();
        let cell_at = |column: u32| match span {
            Some(left) if column == name_column => line.get(&left),
            _ => line.get(&column),
        };
        let present = |column: &u32| line.contains_key(column) || cell_at(*column).is_some();
        if r <= bounds[1] || !mapped_list.iter().any(present) {
            continue;
        }
        let mut flags = FlagSet::default();
        if ranges.hidden_rows.iter().any(|&(a, b)| a <= r && r <= b) {
            flags.insert(Flag::Hidden);
        }
        let in_tall_merge = ranges.merged.iter().any(|&(top, bottom, left, right)| {
            top <= r
                && r <= bottom
                && top < bottom
                && mapped_list.iter().any(|col| left <= *col && *col <= right)
        });
        if in_tall_merge {
            flags.insert(Flag::Merged);
        }
        let key_at = |column: u32| key(raw_of(cell_at(column)));
        let first_repeat = Role::REQUIRED
            .iter()
            .all(|role| mapped[*role].is_some_and(|column| is_header_word(*role, &key_at(column))));
        let keys: Vec<String> = mapped_list
            .iter()
            .map(|column| key_at(*column))
            .filter(|k| !k.is_empty())
            .collect();
        let second_repeat = bounds[0] != bounds[1]
            && r.checked_sub(1)
                .is_some_and(|above| previous_first == Some(above))
            && !keys.is_empty()
            && keys
                .iter()
                .all(|k| role_of(k).is_some() || group_of(k).is_some() || sub_of(k).is_some());
        previous_first = first_repeat.then_some(r);
        if first_repeat || second_repeat {
            result.push(empty_row(
                r,
                RowKind::HeaderRepeat,
                RoleMap::default(),
                flags,
            ));
            continue;
        }
        let mut values: RoleMap<Option<String>> = RoleMap::default();
        let mut cell_flags = FlagSet::default();
        let mut number_flags = FlagSet::default();
        let mut role_marks: RoleMap<FlagSet> = RoleMap::default();
        for role in Role::ALL {
            let mut marks = FlagSet::default();
            values[role] = value(mapped[role].and_then(cell_at), role, &mut marks)?;
            role_marks[role] = marks;
            cell_flags.extend(marks);
            if !role.is_text() {
                number_flags.extend(marks);
            }
        }
        let has_text = Role::TEXT
            .iter()
            .any(|role| *role != Role::Number && values[*role].is_some());
        let no_numbers = Role::NUMBERS
            .iter()
            .all(|role| matches!(values[*role].as_deref(), None | Some("0")));
        if !has_text && cell_flags.is_empty() && no_numbers {
            continue;
        }
        flags.extend(cell_flags);
        if values[Role::Name].is_none()
            && values[Role::Unit].is_some()
            && values[Role::Quantity].is_some()
            && let Some(last) = result.last().filter(|last| last.kind == RowKind::Item)
        {
            values[Role::Name].clone_from(&last.values[Role::Name]);
            flags.insert(Flag::NameInherited);
        }
        let kind = kind(&values, number_flags);
        if kind == RowKind::Item {
            money_reading(cell_at, &mapped, &mut values, &role_marks, &mut flags);
        }
        let negative = values[Role::Quantity]
            .as_deref()
            .is_some_and(|q| q.starts_with('-'));
        if negative && matches!(kind, RowKind::Item | RowKind::Unclear) {
            flags.insert(Flag::NegativeQuantity);
        }
        result.push(empty_row(r, kind, values, flags));
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(
        name: Option<&str>,
        unit: Option<&str>,
        quantity: Option<&str>,
    ) -> RoleMap<Option<String>> {
        let mut values: RoleMap<Option<String>> = RoleMap::default();
        values[Role::Name] = name.map(str::to_owned);
        values[Role::Unit] = unit.map(str::to_owned);
        values[Role::Quantity] = quantity.map(str::to_owned);
        values
    }

    #[test]
    fn kinds_from_names() {
        let none = FlagSet::default();
        assert_eq!(
            kind(&values(Some("합 계"), None, None), none),
            RowKind::Total
        );
        assert_eq!(
            kind(&values(Some("[총계]"), Some("식"), Some("1")), none),
            RowKind::Total
        );
        assert_eq!(
            kind(&values(Some("소계"), None, None), none),
            RowKind::Subtotal
        );
        assert_eq!(
            kind(&values(Some("토공사 소계"), None, None), none),
            RowKind::Subtotal
        );
        assert_eq!(
            kind(&values(Some("토공사 계"), None, None), none),
            RowKind::Subtotal
        );
        assert_eq!(
            kind(&values(Some("토공사계"), None, None), none),
            RowKind::Heading
        );
        assert_eq!(
            kind(&values(Some("공종별 합계"), None, None), none),
            RowKind::Total
        );
        assert_eq!(
            kind(&values(Some("공종별 합계"), Some("식"), Some("1")), none),
            RowKind::Item
        );
        assert_eq!(
            kind(&values(Some("※ 주기"), None, None), none),
            RowKind::Note
        );
        assert_eq!(
            kind(&values(Some("* 주기"), Some("m"), None), none),
            RowKind::Note
        );
        assert_eq!(
            kind(&values(Some("레미콘"), Some("m3"), Some("12")), none),
            RowKind::Item
        );
        assert_eq!(
            kind(&values(Some("1. 토공사"), None, None), none),
            RowKind::Heading
        );
        assert_eq!(
            kind(&values(Some("1. 토공사"), Some("식"), None), none),
            RowKind::Unclear
        );
        assert_eq!(
            kind(
                &values(Some("1. 토공사"), None, None),
                FlagSet::only(Flag::BadNumber)
            ),
            RowKind::Unclear
        );
        assert_eq!(
            kind(&values(None, Some("m"), Some("3")), none),
            RowKind::Unclear
        );
    }

    #[test]
    fn marker_list_is_closed() {
        for text in [
            "관급",
            "지급",
            "관급자재",
            "지급자재",
            "관급2",
            "관급자재12",
        ] {
            assert_eq!(marker_flag(text), Some(Flag::OwnerSupply), "{text}");
        }
        for text in ["별도", "별도계상"] {
            assert_eq!(marker_flag(text), Some(Flag::PricedElsewhere), "{text}");
        }
        for text in [
            "",
            "관급123",
            "관급자",
            "관급품",
            "별도계",
            "별도계상분",
            "사급",
            "관 급",
        ] {
            assert_eq!(marker_flag(text), None, "{text}");
        }
    }
}
