//! 머리글 찾기와 열 짝 제안. 파이썬 `_key`·`_role`·`_header_columns`·`_span_name`·`_headers`.

use crate::input::{Grid, letters, letters_to_number, raw_of};
use crate::model::{Column, Finding, MAX_HEADER_ROW, Role, RoleMap};
use crate::scan::Scan;
use std::collections::{BTreeMap, BTreeSet};

/// 머리글 낱말(`HEADER_WORDS`). 역할 차례와 낱말은 참조 코드 그대로다.
pub(crate) const HEADER_WORDS: [(Role, &[&str]); 7] = [
    (Role::Number, &["번호", "순번", "연번", "no"]),
    (
        Role::Code,
        &[
            "코드",
            "공종코드",
            "품목코드",
            "내역코드",
            "표준코드",
            "세부공종코드",
            "자원코드",
            "code",
        ],
    ),
    (
        Role::Name,
        &[
            "품명",
            "품목",
            "품목명",
            "명칭",
            "공종",
            "공종명",
            "세부공종",
            "세부공종명",
            "항목",
            "공종및품명",
            "품명및공종",
        ],
    ),
    (Role::Spec, &["규격", "사양", "규격및사양"]),
    (Role::Unit, &["단위"]),
    (Role::Quantity, &["수량", "물량", "설계수량"]),
    (Role::Note, &["비고", "적요"]),
];

/// 금액 묶음(`GROUP_WORDS`의 키).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Group {
    Material,
    Labor,
    Expense,
    Total,
}

/// 묶음 낱말(`GROUP_WORDS`).
pub(crate) const GROUP_WORDS: [(Group, &[&str]); 4] = [
    (Group::Material, &["재료비", "재료", "자재비"]),
    (Group::Labor, &["노무비", "노무", "인건비"]),
    (Group::Expense, &["경비"]),
    (Group::Total, &["합계", "계", "총계"]),
];

/// 단가·금액(`SUB_WORDS`의 키).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sub {
    Price,
    Amount,
}

/// 단가·금액 낱말(`SUB_WORDS`).
pub(crate) const SUB_WORDS: [(Sub, &[&str]); 2] =
    [(Sub::Price, &["단가"]), (Sub::Amount, &["금액"])];

fn pair_role(group: Group, sub: Sub) -> Role {
    match (group, sub) {
        (Group::Material, Sub::Price) => Role::MaterialPrice,
        (Group::Material, Sub::Amount) => Role::MaterialAmount,
        (Group::Labor, Sub::Price) => Role::LaborPrice,
        (Group::Labor, Sub::Amount) => Role::LaborAmount,
        (Group::Expense, Sub::Price) => Role::ExpensePrice,
        (Group::Expense, Sub::Amount) => Role::ExpenseAmount,
        (Group::Total, Sub::Price) => Role::TotalPrice,
        (Group::Total, Sub::Amount) => Role::TotalAmount,
    }
}

/// 머리글 비교에서 지우는 글자(괄호·가운뎃점·마침표 따위).
const KEY_DROPPED: &str = "()[]{}<>「」『』【】〔〕·ㆍᆞ.:・‧";

/// 파이썬 `_key(value)`: NFKC, 공백 지움, 괄호·점 지움, 대소문자 접기.
pub(crate) fn key(value: &str) -> String {
    let joined = pytext::remove_spaces(&pytext::nfkc(value));
    let kept: String = joined
        .chars()
        .filter(|c| !KEY_DROPPED.contains(*c))
        .collect();
    pytext::casefold(&kept)
}

/// 파이썬 `_match_key(value)`: NFKC, 공백 지움, 대소문자 접기.
pub(crate) fn match_key(value: &str) -> String {
    pytext::casefold(&pytext::remove_spaces(&pytext::nfkc(value)))
}

/// 그 역할의 머리글 낱말인가(`key in HEADER_WORDS[role]`).
pub(crate) fn is_header_word(role: Role, key: &str) -> bool {
    HEADER_WORDS
        .iter()
        .any(|(owner, words)| *owner == role && words.contains(&key))
}

fn header_role(key: &str) -> Option<Role> {
    HEADER_WORDS
        .iter()
        .find(|(_, words)| words.contains(&key))
        .map(|(role, _)| *role)
}

/// 묶음 낱말이면 그 묶음(`_vocabulary(GROUP_WORDS).get(key)`).
pub(crate) fn group_of(key: &str) -> Option<Group> {
    GROUP_WORDS
        .iter()
        .find(|(_, words)| words.contains(&key))
        .map(|(group, _)| *group)
}

/// 단가·금액 낱말이면 그것(`_vocabulary(SUB_WORDS).get(key)`).
pub(crate) fn sub_of(key: &str) -> Option<Sub> {
    SUB_WORDS
        .iter()
        .find(|(_, words)| words.contains(&key))
        .map(|(sub, _)| *sub)
}

/// 파이썬 `_role(key)`: 한 줄 머리글의 역할.
pub(crate) fn role_of(key: &str) -> Option<Role> {
    if let Some(role) = header_role(key) {
        return Some(role);
    }
    for (sub, words) in SUB_WORDS {
        if words.contains(&key) {
            return Some(pair_role(Group::Total, sub));
        }
        for (group, parents) in GROUP_WORDS {
            let joined = parents.iter().any(|parent| {
                words
                    .iter()
                    .any(|word| key.strip_prefix(parent).is_some_and(|rest| rest == *word))
            });
            if joined {
                return Some(pair_role(group, sub));
            }
        }
    }
    None
}

/// 머리글 줄에서 읽은 열 하나: 머리글 글과 추정 역할.
type HeaderCell = (String, Option<Role>);

/// 파이썬 `_header_columns(rows, bounds, merges)`: 열별 머리글과 추정 역할, 두 줄 짝이 있었는지.
fn header_columns<'a>(
    grid: &Grid<'a>,
    bounds: Option<[u32; 2]>,
    merges: &[(u32, u32, u32, u32)],
) -> (BTreeMap<u32, HeaderCell>, bool) {
    let mut result = BTreeMap::new();
    let Some([first, last]) = bounds else {
        return (result, false);
    };
    let own = |row: u32, column: u32| -> &'a str {
        // 병합의 왼쪽 위가 아닌 칸은 제 글이 없다.
        let covered = merges.iter().any(|&(r1, r2, c1, c2)| {
            r1 <= row && row <= r2 && c1 <= column && column <= c2 && (row, column) != (r1, c1)
        });
        if covered {
            ""
        } else {
            raw_of(grid.get(&row).and_then(|line| line.get(&column)))
        }
    };
    let columns: BTreeSet<u32> = [first, last]
        .iter()
        .filter_map(|row| grid.get(row))
        .flat_map(|line| line.keys().copied())
        .collect();
    let mut fixed: BTreeMap<u32, &'a str> = BTreeMap::new();
    let mut paired = false;
    for column in columns {
        let mut top = own(first, column);
        let bottom = if first == last { "" } else { own(last, column) };
        let mut a = key(top);
        let b = key(bottom);
        if first != last && a.is_empty() && sub_of(&b).is_some() {
            // 병합하지 않은 두 줄 머리글: 윗칸이 비면 왼쪽 묶음 낱말을 이어받는다.
            let previous = column
                .checked_sub(1)
                .and_then(|left| fixed.get(&left))
                .copied()
                .unwrap_or("");
            let previous_key = key(previous);
            if group_of(&previous_key).is_some() {
                top = previous;
                a = previous_key;
            }
        }
        fixed.insert(column, top);
        if a.is_empty() && b.is_empty() {
            continue;
        }
        let guess = match (first != last, group_of(&a), sub_of(&b)) {
            (true, Some(group), Some(sub)) => {
                paired = true;
                Some(pair_role(group, sub))
            }
            _ => role_of(&format!("{a}{b}")),
        };
        let label = match (a.is_empty(), b.is_empty()) {
            (false, false) => format!("{top}/{bottom}"),
            (false, true) => top.to_owned(),
            (true, _) => bottom.to_owned(),
        };
        result.insert(
            column,
            (pytext::collapse_spaces(&pytext::nfc(&label)), guess),
        );
    }
    (result, paired)
}

const KOREAN_ORDER: &str = "가나다라마바사아자차카타파하";

pub(crate) fn is_korean_order(c: char) -> bool {
    KOREAN_ORDER.contains(c)
}

pub(crate) fn is_circled_number(c: char) -> bool {
    ('①'..='⑳').contains(&c)
}

pub(crate) fn is_circled_korean(c: char) -> bool {
    ('㉮'..='㉻').contains(&c)
}

pub(crate) fn is_roman(c: char) -> bool {
    ('Ⅰ'..='Ⅻ').contains(&c)
}

/// 번호 꼴 정규식 `_NUMBER_LABEL`의 전체 일치.
fn matches_number_label(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    let digits_then = |tail: &[char]| -> bool {
        // [0-9]+ 뒤에 tail이 딱 맞게 오는가
        let count = chars.iter().take_while(|c| c.is_ascii_digit()).count();
        count >= 1 && chars[count..] == *tail
    };
    // [0-9]+(?:[.-][0-9]+)*\.?
    let dotted = {
        let mut scan = Scan::new(text);
        scan.digits().is_some() && {
            loop {
                let mut next = scan;
                if next.eat_if(|c| c == '.' || c == '-').is_some() && next.digits().is_some() {
                    scan = next;
                } else {
                    break;
                }
            }
            scan.eat(".");
            scan.done()
        }
    };
    dotted
        || digits_then(&[')'])
        || (chars.first() == Some(&'(') && chars.last() == Some(&')') && chars.len() >= 3 && {
            chars[1..chars.len() - 1].iter().all(char::is_ascii_digit)
        })
        || matches!(chars[..], [c, '.' | ')'] if is_korean_order(c))
        || matches!(chars[..], ['(', c, ')'] if is_korean_order(c))
        || matches!(chars[..], [c] if is_circled_number(c) || is_circled_korean(c) || is_roman(c))
        || matches!(chars[..], [c, '.'] if is_roman(c) || c.is_ascii_uppercase())
}

/// 파이썬 `_number_label(text)`: 글 그대로 또는 NFKC 뒤에 번호 꼴인가.
fn number_label(text: &str) -> bool {
    matches_number_label(text) || matches_number_label(&pytext::nfkc(text))
}

/// 파이썬 `_best_column`: 머리글 아래에서 번호 꼴(또는 번호 꼴이 아닌) 글이 가장 많은 열과 그 수.
fn best_column(
    grid: &Grid<'_>,
    header_end: u32,
    candidates: &[u32],
    numbered: bool,
) -> (u32, usize) {
    let mut counts: BTreeMap<u32, usize> = candidates.iter().map(|column| (*column, 0)).collect();
    for (_, cells) in grid.range(header_end.saturating_add(1)..) {
        for column in candidates {
            let normalized = pytext::nfc(raw_of(cells.get(column)));
            let text = pytext::strip(&normalized);
            if !text.is_empty() && number_label(text) == numbered {
                *counts.entry(*column).or_default() += 1;
            }
        }
    }
    // max(candidates, key=(count, -column)): 수가 같으면 왼쪽 열.
    let mut best = (candidates.first().copied().unwrap_or(0), 0usize);
    for column in candidates {
        let count = counts.get(column).copied().unwrap_or(0);
        if count > best.1 || (count == best.1 && *column < best.0) {
            best = (*column, count);
        }
    }
    best
}

/// 파이썬 `_span_name`: NAME 머리글이 가로 병합이면 병합 안에서 이름 열과 번호 열을 다시 고른다.
fn span_name(
    grid: &Grid<'_>,
    merges: &[(u32, u32, u32, u32)],
    bounds: [u32; 2],
    headers: &BTreeMap<u32, HeaderCell>,
    mapping: &mut RoleMap<Option<String>>,
) {
    let names: Vec<u32> = headers
        .iter()
        .filter(|(_, cell)| cell.1 == Some(Role::Name))
        .map(|(c, _)| *c)
        .collect();
    let [start] = names[..] else {
        return;
    };
    let widest = merges
        .iter()
        .filter(|&&(r1, r2, c1, c2)| {
            c1 == start && start < c2 && bounds[0] <= r1 && r1 <= r2 && r2 <= bounds[1]
        })
        .map(|&(_, _, _, c2)| c2)
        .max();
    let Some(widest) = widest else {
        return;
    };
    let free: Vec<u32> = (start + 1..=widest)
        .filter(|column| headers.get(column).is_none_or(|cell| cell.1.is_none()))
        .collect();
    let mut candidates = vec![start];
    candidates.extend(&free);
    let (name, _) = best_column(grid, bounds[1], &candidates, false);
    if name == start {
        return;
    }
    mapping[Role::Name] = Some(letters(name));
    if headers.values().any(|cell| cell.1 == Some(Role::Number)) {
        return;
    }
    let mut candidates = vec![start];
    candidates.extend(free.iter().filter(|column| **column < name));
    let (number, count) = best_column(grid, bounds[1], &candidates, true);
    if count > 0 {
        mapping[Role::Number] = Some(letters(number));
    }
}

/// 파이썬 `_name_pair`: 이름 후보가 「공종」과 그 오른쪽 품명 계열 둘뿐이면 그 두 열.
fn name_pair(headers: &BTreeMap<u32, HeaderCell>) -> Option<(u32, u32)> {
    let names: Vec<u32> = headers
        .iter()
        .filter(|(_, cell)| cell.1 == Some(Role::Name))
        .map(|(c, _)| *c)
        .collect();
    let [left, right] = names[..] else {
        return None;
    };
    let label = |column: u32| {
        headers
            .get(&column)
            .map(|cell| key(&cell.0))
            .unwrap_or_default()
    };
    let pair = label(left) == "공종"
        && ["품명", "품목", "품목명", "명칭"].contains(&label(right).as_str());
    pair.then_some((left, right))
}

/// `_headers`의 결과.
pub(crate) struct Headers {
    pub(crate) bounds: Option<[u32; 2]>,
    pub(crate) mapping: RoleMap<Option<String>>,
    pub(crate) columns: Vec<Column>,
    pub(crate) findings: Vec<Finding>,
}

/// 파이썬 `_headers(rows, merges, bounds, mapping)`: 머리글 행을 찾고 열 짝을 제안한다.
pub(crate) fn headers(
    grid: &Grid<'_>,
    merges: &[(u32, u32, u32, u32)],
    mut bounds: Option<[u32; 2]>,
    given: Option<RoleMap<Option<String>>>,
) -> Headers {
    if bounds.is_none() {
        for &row in grid.range(..=MAX_HEADER_ROW).map(|(row, _)| row) {
            let (single, _) = header_columns(grid, Some([row, row]), merges);
            let guessed = |role: Role| single.values().any(|cell| cell.1 == Some(role));
            if Role::REQUIRED.into_iter().all(guessed) {
                let (_, paired) = header_columns(grid, Some([row, row + 1]), merges);
                bounds = Some([row, if paired { row + 1 } else { row }]);
                break;
            }
        }
    }
    let (found, _) = header_columns(grid, bounds, merges);
    let mut findings = Vec::new();
    let mapping = match given {
        Some(mapping) => mapping,
        None => {
            let mut mapping: RoleMap<Option<String>> = RoleMap::default();
            let mut ambiguous: Vec<u32> = Vec::new();
            let pair = name_pair(&found);
            for role in Role::ALL {
                let mut candidates: Vec<u32> = found
                    .iter()
                    .filter(|(_, cell)| cell.1 == Some(role))
                    .map(|(c, _)| *c)
                    .collect();
                match pair {
                    Some((_, right)) if role == Role::Name => candidates = vec![right],
                    Some((left, _)) if role == Role::Number && candidates.is_empty() => {
                        candidates = vec![left]
                    }
                    _ => {}
                }
                if let [only] = candidates[..] {
                    mapping[role] = Some(letters(only));
                }
                if candidates.len() > 1 {
                    // 후보는 열 차례로 모였으므로 첫 것이 가장 왼쪽이다.
                    ambiguous.extend(candidates.first());
                }
            }
            if let Some(leftmost) = ambiguous.iter().min() {
                let column = letters(*leftmost);
                findings.push(Finding {
                    kind: "AMBIGUOUS_ROLE",
                    reference: format!("{column}:{column}"),
                    detail: ambiguous.len().to_string(),
                });
            }
            if let Some(bounds) = bounds {
                span_name(grid, merges, bounds, &found, &mut mapping);
            }
            mapping
        }
    };
    // 열 번호 → 역할. 같은 열을 두 역할이 가리키면 뒤 역할이 남는다(파이썬 dict 덮어쓰기).
    let mut reverse: BTreeMap<u32, Role> = BTreeMap::new();
    for role in Role::ALL {
        if let Some(column) = &mapping[role] {
            reverse.insert(letters_to_number(column), role);
        }
    }
    let all: BTreeSet<u32> = found.keys().chain(reverse.keys()).copied().collect();
    let columns = all
        .into_iter()
        .map(|column| {
            let (header, guess) = found.get(&column).cloned().unwrap_or_default();
            Column {
                column: letters(column),
                header,
                guess,
                role: reverse.get(&column).copied(),
            }
        })
        .collect();
    Headers {
        bounds,
        mapping,
        columns,
        findings,
    }
}

/// 열 짝에서 열 번호를 뽑는다(`{role: _column(c) ...}`).
pub(crate) fn mapped_columns(mapping: &RoleMap<Option<String>>) -> RoleMap<Option<u32>> {
    let mut mapped: RoleMap<Option<u32>> = RoleMap::default();
    for role in Role::ALL {
        mapped[role] = mapping[role].as_deref().map(letters_to_number);
    }
    mapped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_drop_spacing_brackets_and_case() {
        assert_eq!(key(" 재 료 비 "), "재료비");
        assert_eq!(key("(단 위)"), "단위");
        assert_eq!(key("No."), "no");
        assert_eq!(key("ＣＯＤＥ"), "code");
        assert_eq!(key("규격·사양"), "규격사양");
        assert_eq!(match_key(" L.S "), "l.s");
    }

    #[test]
    fn roles_from_single_labels() {
        assert_eq!(role_of("품명"), Some(Role::Name));
        assert_eq!(role_of("단가"), Some(Role::TotalPrice));
        assert_eq!(role_of("금액"), Some(Role::TotalAmount));
        assert_eq!(role_of("재료비단가"), Some(Role::MaterialPrice));
        assert_eq!(role_of("인건비금액"), Some(Role::LaborAmount));
        assert_eq!(role_of("계금액"), Some(Role::TotalAmount));
        assert_eq!(role_of("재료비"), None);
        assert_eq!(role_of("재료비단가원"), None);
        assert_eq!(role_of(""), None);
    }

    #[test]
    fn number_labels() {
        for text in [
            "1", "1.", "1.2", "1-2-3.", "3)", "(12)", "가.", "나)", "(다)", "①", "㉮", "Ⅲ", "Ⅲ.",
            "A.", "１．",
        ] {
            assert!(number_label(text), "{text}");
        }
        for text in [
            "", "1.a", "1..2", "(1", "1))", "갸.", "A", "a.", "AB.", "제1장", "1 .", "()", "(가나)",
        ] {
            assert!(!number_label(text), "{text}");
        }
    }
}
