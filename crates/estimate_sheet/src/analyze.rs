//! 제목 층·줄 키·소계와 합계 대조·끝수 추정. 파이썬 `_heading`·`_price_basis`·`_front_totals`·
//! `_analyze`·`_rounding`·`_row_findings`.

use crate::header::{is_circled_korean, is_circled_number, is_korean_order, is_roman, match_key};
use crate::model::{
    Check, Component, Finding, Flag, FlagSet, MAX_PATH, ParsedSheet, PriceBasis, Role, RoleMap,
    RoundingPolicy, RoundingReport, Row, RowKind, Totals,
};
use crate::num::{Amounts, EXACT, LOOSE, dec, decimal_text};
use crate::ratio::factor;
use crate::scan::Scan;
use pydecimal::{Decimal, Rounding, Signal};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;

/// 제목 번호의 꼴. 첫 등장 순서로 층을 정하는 열쇠다.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Style {
    /// 번호가 없다.
    Plain,
    /// `1.2`·`1-2-3`처럼 숫자를 점·줄표로 이은 꼴과 그 숫자 덩이 수.
    Multi(usize),
    /// 한 덩이 번호 꼴 열한 가지 가운데 몇째인가.
    Single(usize),
}

/// `[0-9]+(?:[.-][0-9]+)+\.?(?=\s|$)`를 글 앞에서 맞춘다. 맞으면 (남은 글, 숫자 덩이 수).
///
/// 되돌아가며 더 짧게 맞출 수 있는 자리는 뒤에 숫자·점·줄표가 오는 자리뿐이라 공백 조건을
/// 채우지 못한다. 그래서 가장 길게 한 번 맞춘 결과만 보면 된다.
fn multi_number(text: &str) -> Option<(&str, usize)> {
    let mut scan = Scan::new(text);
    scan.digits()?;
    let mut groups = 1;
    loop {
        let mut next = scan;
        if next.eat_if(|c| c == '.' || c == '-').is_some() && next.digits().is_some() {
            scan = next;
            groups += 1;
        } else {
            break;
        }
    }
    if groups < 2 {
        return None;
    }
    scan.eat(".");
    scan.peek()
        .is_none_or(pytext::is_space)
        .then_some((scan.rest(), groups))
}

/// 한 덩이 번호 꼴 열한 가지를 차례로 맞춘다. 맞으면 (꼴 번호, 남은 글).
fn single_number(text: &str) -> Option<(usize, &str)> {
    let digits_then = |tail: char| {
        let mut scan = Scan::new(text);
        scan.digits()?;
        scan.eat_if(|c| c == tail)?;
        Some(scan)
    };
    let korean_then = |tail: char| {
        let mut scan = Scan::new(text);
        scan.eat_if(is_korean_order)?;
        scan.eat_if(|c| c == tail)?;
        Some(scan)
    };
    let wrapped = |inner: &dyn Fn(&mut Scan<'_>) -> bool| {
        let mut scan = Scan::new(text);
        (scan.eat("(") && inner(&mut scan) && scan.eat(")")).then_some(scan)
    };
    let one = |accept: fn(char) -> bool| {
        let mut scan = Scan::new(text);
        scan.eat_if(accept)?;
        Some(scan)
    };
    let not_followed =
        |scan: Scan<'_>, reject: fn(char) -> bool| scan.peek().is_none_or(|c| !reject(c));
    let candidates: [Option<Scan<'_>>; 11] = [
        // 0: [0-9]+\.(?![0-9])
        digits_then('.').filter(|scan| not_followed(*scan, |c| c.is_ascii_digit())),
        // 1: [0-9]+\)
        digits_then(')'),
        // 2: \([0-9]+\)
        wrapped(&|scan| scan.digits().is_some()),
        // 3: [가-하]\.   4: [가-하]\)
        korean_then('.'),
        korean_then(')'),
        // 5: \([가-하]\)
        wrapped(&|scan| scan.eat_if(is_korean_order).is_some()),
        // 6: [①-⑳]   7: [㉮-㉻]
        one(is_circled_number),
        one(is_circled_korean),
        // 8: [Ⅰ-Ⅻ]\.?
        one(is_roman).map(|mut scan| {
            scan.eat(".");
            scan
        }),
        // 9: [A-Z]\.(?![A-Za-z0-9])
        one(|c| c.is_ascii_uppercase())
            .and_then(|mut scan| scan.eat(".").then_some(scan))
            .filter(|scan| not_followed(*scan, |c| c.is_ascii_alphanumeric())),
        // 10: [0-9]+\s+
        {
            let mut scan = Scan::new(text);
            (scan.digits().is_some() && !scan.take(pytext::is_space, usize::MAX).is_empty())
                .then_some(scan)
        },
    ];
    candidates
        .iter()
        .enumerate()
        .find_map(|(index, scan)| scan.map(|scan| (index, scan.rest())))
}

/// 파이썬 `_heading(name)`: 번호 꼴과 번호를 뗀 제목.
pub(crate) fn heading(name: &str) -> (Style, String) {
    let text = name.replace('\n', " ");
    let (style, rest) = if let Some((rest, groups)) = multi_number(&text) {
        (Style::Multi(groups), rest)
    } else if let Some((index, rest)) = single_number(&text) {
        (Style::Single(index), rest)
    } else {
        (Style::Plain, text.as_str())
    };
    let mut title = pytext::strip(rest);
    for (left, right) in [
        ('[', ']'),
        ('【', '】'),
        ('〔', '〕'),
        ('<', '>'),
        ('(', ')'),
        ('「', '」'),
    ] {
        let inner = title
            .strip_prefix(left)
            .and_then(|inner| inner.strip_suffix(right))
            .map(pytext::strip);
        if let Some(inner) = inner.filter(|inner| !inner.is_empty()) {
            title = inner;
            break;
        }
    }
    (
        style,
        pytext::nfc(if title.is_empty() { &text } else { title }),
    )
}

/// 파이썬 `_price_basis(values)`: 잠정금액·일식·모름.
fn price_basis(values: &RoleMap<Option<String>>) -> PriceBasis {
    for role in [Role::Name, Role::Spec, Role::Note] {
        let text = pytext::remove_spaces(&pytext::upper(&pytext::nfkc(
            values[role].as_deref().unwrap_or(""),
        )));
        if ["(PS)", "[PS]", "(P.S)", "(P.S.)", "잠정금액"]
            .iter()
            .any(|marker| text.contains(marker))
        {
            return PriceBasis::ProvisionalSum;
        }
    }
    let note = pytext::upper(&pytext::nfkc(values[Role::Note].as_deref().unwrap_or("")));
    // P\.?S\.?(?![A-Z가-힣]): 끝의 점은 있어도 없어도 되므로, 「PS」 뒤가 점이면 늘 맞는다.
    let mut scan = Scan::new(&note);
    let letter = |c: char| c.is_ascii_uppercase() || ('가'..='힣').contains(&c);
    let marked = scan.eat("P") && {
        scan.eat(".");
        scan.eat("S") && scan.peek().is_none_or(|c| !letter(c))
    };
    if marked {
        return PriceBasis::ProvisionalSum;
    }
    let unit = match_key(values[Role::Unit].as_deref().unwrap_or("")).replace(['.', '/'], "");
    if unit == "식" || unit == "ls" {
        PriceBasis::LumpSum
    } else {
        PriceBasis::Unknown
    }
}

/// 끝수 후보(`ROUNDING_CANDIDATES`). 차례가 동점 처리(앞의 것이 이김)를 정한다.
pub const ROUNDING_CANDIDATES: [(&str, Option<&str>); 13] = [
    ("DOWN", Some("1")),
    ("HALF_UP", Some("1")),
    ("FLOOR", Some("1")),
    ("NONE", None),
    ("DOWN", Some("10")),
    ("HALF_UP", Some("10")),
    ("FLOOR", Some("10")),
    ("DOWN", Some("100")),
    ("HALF_UP", Some("100")),
    ("FLOOR", Some("100")),
    ("DOWN", Some("1000")),
    ("HALF_UP", Some("1000")),
    ("FLOOR", Some("1000")),
];

/// 끝수 방식과 단위가 후보 목록에 있는가(장부 변환 입력 검사용).
pub(crate) fn is_rounding_candidate(rounding: &str, quantum: Option<&str>) -> bool {
    ROUNDING_CANDIDATES.contains(&(rounding, quantum))
}

/// 파이썬 `_apply_rounding(value, candidate)`.
fn apply_rounding(value: &Decimal, candidate: (&str, Option<&str>)) -> Result<Decimal, Signal> {
    let (mode, Some(quantum)) = candidate else {
        return Ok(value.clone());
    };
    let rounding = match mode {
        "DOWN" => Rounding::Down,
        "HALF_UP" => Rounding::HalfUp,
        _ => Rounding::Floor,
    };
    let exponent = i64::try_from(quantum.len()).unwrap_or(1) - 1;
    LOOSE.quantize(value, exponent, rounding)
}

/// 파이썬 `_rounding(rows)`: 성분 단가×수량과 적힌 금액을 견주어 끝수 정책을 추정한다.
fn rounding(rows: &mut [Row]) -> Result<RoundingReport, Signal> {
    let mut samples: Vec<(usize, [bool; 13])> = Vec::new();
    let mut counts = [0usize; 13];
    for (index, row) in rows.iter().enumerate() {
        if row.kind != RowKind::Item {
            continue;
        }
        let quantity = factor(&row.values)?;
        for component in Component::PARTS {
            let price = row.values[component.price_role()].as_deref();
            let amount = row.values[component.amount_role()].as_deref();
            let (Some(price), Some(amount)) = (price, amount) else {
                continue;
            };
            let mut exact = EXACT.mul(&quantity, &dec(price)?)?;
            if let Some(ratio) = row
                .ratio
                .as_ref()
                .filter(|ratio| ratio.component == component)
            {
                exact = EXACT.mul(&exact, &dec(&ratio.rate)?)?;
            }
            let declared = dec(amount)?;
            let mut hits = [false; 13];
            for (hit, candidate) in hits.iter_mut().zip(ROUNDING_CANDIDATES) {
                *hit = apply_rounding(&exact, candidate)? == declared;
            }
            if hits.iter().all(|hit| *hit) {
                continue;
            }
            for (count, hit) in counts.iter_mut().zip(hits) {
                *count += usize::from(hit);
            }
            samples.push((index, hits));
        }
    }
    let explained = counts.iter().copied().max().unwrap_or(0);
    if samples.is_empty() || explained == 0 {
        return Ok(RoundingReport {
            policy: None,
            samples: samples.len(),
            explained: 0,
        });
    }
    let best = counts
        .iter()
        .position(|count| *count == explained)
        .unwrap_or(0);
    let candidate = ROUNDING_CANDIDATES[best];
    for (index, hits) in &samples {
        if !hits[best] {
            rows[*index].flags.insert(Flag::RoundingOutlier);
        }
    }
    let (mut sum_votes, mut product_votes) = (0usize, 0usize);
    for row in rows.iter() {
        if row.kind != RowKind::Item
            || row.flags.contains(Flag::RoundingOutlier)
            || row.ratio.is_some()
        {
            continue;
        }
        let values = &row.values;
        let amounts: Option<Vec<&str>> = Role::AMOUNTS
            .iter()
            .map(|role| values[*role].as_deref())
            .collect();
        let Some(amounts) = amounts else {
            continue;
        };
        let declared = dec(amounts[3])?;
        let mut components = Decimal::zero();
        for amount in &amounts[..3] {
            components = EXACT.add(&components, &dec(amount)?)?;
        }
        let sum_match = apply_rounding(&components, candidate)? == declared;
        let product_match = match values[Role::TotalPrice].as_deref() {
            Some(price) => {
                apply_rounding(&EXACT.mul(&factor(values)?, &dec(price)?)?, candidate)? == declared
            }
            None => false,
        };
        sum_votes += usize::from(sum_match && !product_match);
        product_votes += usize::from(product_match && !sum_match);
    }
    let total_basis = if product_votes > sum_votes {
        "QUANTITY_TIMES_TOTAL_PRICE"
    } else {
        "SUM_OF_COMPONENTS"
    };
    Ok(RoundingReport {
        policy: Some(RoundingPolicy {
            rounding: candidate.0,
            quantum: candidate.1,
            total_basis,
        }),
        samples: samples.len(),
        explained,
    })
}

/// 앞 합계 구간: 시작 줄 번호(0부터) → (끝 줄 번호, 감싸는 구간 수).
type Fronts = HashMap<usize, (usize, usize)>;

/// 파이썬 `_front_totals(rows)`: 이름과 금액만 있는 줄 가운데 뒤따르는 ITEM 합과 맞는 것을
/// 앞 합계(구간을 여는 제목)로 바꾼다.
fn front_totals(rows: &mut [Row]) -> Result<Fronts, Signal> {
    let count = rows.len();
    let mut prefix: Vec<Amounts> = Vec::with_capacity(count + 1);
    let mut sums = Amounts::zero();
    for row in rows.iter() {
        prefix.push(sums.clone());
        if row.kind == RowKind::Item {
            sums.add(&row.values)?;
        }
    }
    prefix.push(sums);

    // 후보 줄 → 그 줄에 값이 있는 금액 역할(0~3)의 목록
    let mut starts: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (index, row) in rows.iter().enumerate() {
        let values = &row.values;
        let has_amount = Role::AMOUNTS
            .iter()
            .any(|role| !matches!(values[*role].as_deref(), None | Some("0")));
        if row.kind == RowKind::Unclear
            && values[Role::Name].is_some()
            && values[Role::Quantity].is_none()
            && values[Role::Unit].is_none()
            && !row.flags.intersects(FlagSet::BAD_MARKS)
            && has_amount
        {
            let present = (0..4)
                .filter(|slot| values[Role::AMOUNTS[*slot]].is_some())
                .collect();
            starts.insert(index, present);
        }
    }

    let key = |amounts: &Amounts, roles: &[usize]| -> Vec<String> {
        roles
            .iter()
            .map(|slot| decimal_text(&amounts.0[*slot]))
            .collect()
    };
    let mut spans: BTreeMap<usize, usize> = BTreeMap::new();
    let role_sets: BTreeSet<&Vec<usize>> = starts.values().collect();
    for roles in role_sets {
        // 누적 합이 같은 가장 가까운 뒤쪽 줄(또는 시트 끝)을 찾는다. 합계 줄을 넘지 않는다.
        let mut nearest: HashMap<Vec<String>, usize> = HashMap::new();
        nearest.insert(key(&prefix[count], roles), count);
        let mut stop = count;
        for index in (0..count).rev() {
            let row = &rows[index];
            if row.kind == RowKind::Item {
                continue;
            }
            if starts.get(&index) == Some(roles) {
                let mut target = Vec::with_capacity(roles.len());
                for slot in roles {
                    let own = dec(row.values[Role::AMOUNTS[*slot]].as_deref().unwrap_or(""))?;
                    target.push(decimal_text(&EXACT.add(&prefix[index].0[*slot], &own)?));
                }
                if let Some(end) = nearest.get(&target).copied().filter(|end| *end <= stop) {
                    spans.insert(index, end);
                }
            }
            nearest.insert(key(&prefix[index], roles), index);
            if row.kind == RowKind::Total {
                stop = index;
            }
        }
    }

    let mut fronts = Fronts::new();
    let mut open_ends: Vec<usize> = Vec::new();
    for (&start, &end) in &spans {
        while open_ends.last().is_some_and(|last| *last <= start) {
            open_ends.pop();
        }
        // 열린 구간과 엇갈리는 후보는 버린다.
        if open_ends.last().is_some_and(|last| end > *last) {
            continue;
        }
        fronts.insert(start, (end, open_ends.len()));
        open_ends.push(end);
        rows[start].kind = RowKind::Heading;
    }
    Ok(fronts)
}

/// 열려 있는 제목 하나.
struct OpenHeading {
    row: u32,
    level: u32,
    title: String,
    sums: Amounts,
    end: Option<usize>,
}

fn line_key(base: &str) -> String {
    let digest = Sha256::digest(base.as_bytes());
    let mut key = String::with_capacity(25);
    key.push('L');
    for byte in digest.iter().take(12) {
        // String에 쓰는 write!는 실패하지 않는다.
        let _ = write!(key, "{byte:02x}");
    }
    key
}

/// 파이썬 `_analyze(result)`: 제목 층과 경로, 줄 키, 소계·합계 대조, 시트 합계, 끝수 추정.
pub(crate) fn analyze(result: &mut ParsedSheet) -> Result<(), Signal> {
    let fronts = front_totals(&mut result.rows)?;
    let mut stack: Vec<OpenHeading> = Vec::new();
    let mut styles: HashMap<Style, u32> = HashMap::new();
    let mut duplicates: HashMap<String, u32> = HashMap::new();
    let (mut total, mut recent, mut section) = (Amounts::zero(), Amounts::zero(), Amounts::zero());
    let mut any_total = false;
    let mut declared_total: Option<String> = None;
    let mut section_start: Option<u32> = None;
    let has_money = |row: &Row| Role::AMOUNTS.iter().any(|role| row.values[*role].is_some());
    let money_totals = result
        .rows
        .iter()
        .filter(|row| row.kind == RowKind::Total && has_money(row))
        .count();

    for index in 0..result.rows.len() {
        let row = &mut result.rows[index];
        let kind = row.kind;
        let mut closing = false;
        while stack
            .iter()
            .any(|heading| heading.end.is_some_and(|end| end <= index))
        {
            stack.pop();
            closing = true;
        }
        if section_start.is_none() && !matches!(kind, RowKind::Total | RowKind::HeaderRepeat) {
            section_start = Some(row.row);
        }
        let name = row.values[Role::Name].as_deref().unwrap_or("");
        let mut opened: Option<(u32, String)> = None;
        if let Some((_, depth)) = fronts.get(&index) {
            let level = u32::try_from(*depth).unwrap_or(u32::MAX).saturating_add(1);
            opened = Some((level, heading(name).1));
        } else if kind == RowKind::Heading {
            let (style, title) = heading(name);
            let next = u32::try_from(styles.len())
                .unwrap_or(u32::MAX)
                .saturating_add(1);
            let level = *styles.entry(style).or_insert(next);
            while stack
                .last()
                .is_some_and(|top| top.end.is_none() && top.level >= level)
            {
                stack.pop();
            }
            opened = Some((level, title));
        }
        if let Some((level, title)) = &opened {
            row.level = Some(*level);
            row.title = Some(title.clone());
        }
        row.path = stack
            .iter()
            .take(MAX_PATH)
            .map(|heading| heading.title.clone())
            .collect();
        if stack.len() > MAX_PATH && kind != RowKind::HeaderRepeat {
            row.flags.insert(Flag::DeepPath);
        }
        match kind {
            RowKind::Heading => {
                if let Some((level, title)) = opened {
                    let end = fronts.get(&index).map(|front| front.0);
                    stack.push(OpenHeading {
                        row: row.row,
                        level,
                        title,
                        sums: Amounts::zero(),
                        end,
                    });
                }
            }
            RowKind::Item => {
                row.price_basis = Some(price_basis(&row.values));
                let path_key = row
                    .path
                    .iter()
                    .map(|title| match_key(title))
                    .collect::<Vec<_>>()
                    .join("\u{1f}");
                let mut parts = vec![path_key];
                for role in [Role::Name, Role::Spec, Role::Unit] {
                    parts.push(match_key(row.values[role].as_deref().unwrap_or("")));
                }
                let base = parts.join("\u{1e}");
                let mut key = line_key(&base);
                let occurrence = duplicates.entry(base).or_insert(0);
                *occurrence += 1;
                if *occurrence > 1 {
                    let _ = write!(key, ".{occurrence}");
                    row.flags.insert(Flag::DuplicateLine);
                }
                row.line_key = Some(key);
                total.add(&row.values)?;
                recent.add(&row.values)?;
                section.add(&row.values)?;
                for heading in &mut stack {
                    heading.sums.add(&row.values)?;
                }
                any_total = any_total || row.values[Role::TotalAmount].is_some();
            }
            RowKind::Subtotal | RowKind::Total => {
                let mut scope = None;
                let mut expected = if kind == RowKind::Total {
                    total.clone()
                } else {
                    recent.clone()
                };
                if kind == RowKind::Subtotal
                    && !closing
                    && stack.last().is_some_and(|top| top.end.is_none())
                    && let Some(heading) = stack.pop()
                {
                    scope = Some(heading.row);
                    expected = heading.sums;
                }
                if kind == RowKind::Total {
                    stack.clear();
                    let mut differs_from_section = false;
                    let mut equals_whole = true;
                    for (slot, role) in Role::AMOUNTS.iter().enumerate() {
                        if let Some(text) = row.values[*role].as_deref() {
                            let written = dec(text)?;
                            differs_from_section |= section.0[slot] != written;
                            equals_whole &= total.0[slot] == written;
                        }
                    }
                    let whole = money_totals == 1 || (differs_from_section && equals_whole);
                    if !whole {
                        scope = section_start;
                        expected = section.clone();
                    } else if let Some(text) = &row.values[Role::TotalAmount] {
                        declared_total = Some(text.clone());
                    }
                }
                for (slot, role) in Role::AMOUNTS.iter().enumerate() {
                    let Some(declared) = row.values[*role].clone() else {
                        continue;
                    };
                    let difference = EXACT.sub(&expected.0[slot], &dec(&declared)?)?;
                    if !difference.is_zero() {
                        row.flags.insert(Flag::SumMismatch);
                    }
                    result.checks.push(Check {
                        row: row.row,
                        kind,
                        scope,
                        role: *role,
                        declared,
                        expected: decimal_text(&expected.0[slot]),
                        difference: decimal_text(&difference),
                    });
                }
                recent = Amounts::zero();
                if kind == RowKind::Total {
                    section = Amounts::zero();
                    section_start = None;
                }
            }
            RowKind::Note | RowKind::HeaderRepeat | RowKind::Unclear => {}
        }
    }
    let recomputed_total = any_total.then(|| decimal_text(total.total()));
    let difference = match (&declared_total, any_total) {
        (Some(declared), true) => Some(decimal_text(&EXACT.sub(total.total(), &dec(declared)?)?)),
        _ => None,
    };
    result.totals = Totals {
        declared_total,
        recomputed_total,
        difference,
    };
    result.rounding = rounding(&mut result.rows)?;
    Ok(())
}

/// 파이썬 `_row_findings(result)`: 줄에서 나온 찾은 점을 종류별로 하나씩 더한다.
pub(crate) fn row_findings(result: &mut ParsedSheet) {
    let rows = &result.rows;
    let items = rows.iter().filter(|row| row.kind == RowKind::Item).count();
    let missing = Component::PARTS
        .iter()
        .any(|component| result.mapping[component.price_role()].is_none());
    if items > 0 && missing {
        result.findings.push(Finding {
            kind: "MISSING_COMPONENT_PRICES",
            reference: String::new(),
            detail: items.to_string(),
        });
    }
    let mut add = |kind: &'static str, matched: Vec<u32>| {
        if let Some(first) = matched.first() {
            result.findings.push(Finding {
                kind,
                reference: format!("{first}:{first}"),
                detail: matched.len().to_string(),
            });
        }
    };
    let of_kind = |kind: RowKind| {
        rows.iter()
            .filter(|row| row.kind == kind)
            .map(|row| row.row)
            .collect()
    };
    add("HEADER_REPEAT", of_kind(RowKind::HeaderRepeat));
    add("UNCLEAR_ROW", of_kind(RowKind::Unclear));
    for flag in Flag::ALL {
        add(
            flag.as_str(),
            rows.iter()
                .filter(|row| row.flags.contains(flag))
                .map(|row| row.row)
                .collect(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heading_styles_and_titles() {
        let cases: [(&str, Style, &str); 22] = [
            ("토공사", Style::Plain, "토공사"),
            ("1. 토공사", Style::Single(0), "토공사"),
            ("1.토공사", Style::Single(0), "토공사"),
            ("12.5 토공사", Style::Multi(2), "토공사"),
            ("1.2.3. 거푸집", Style::Multi(3), "거푸집"),
            ("1-2 철근", Style::Multi(2), "철근"),
            ("1.2x", Style::Plain, "1.2x"),
            ("1.2", Style::Multi(2), "1.2"),
            ("3) 방수", Style::Single(1), "방수"),
            ("(3) 방수", Style::Single(2), "방수"),
            ("가. 미장", Style::Single(3), "미장"),
            ("나) 미장", Style::Single(4), "미장"),
            ("(다) 미장", Style::Single(5), "미장"),
            ("① 타일", Style::Single(6), "타일"),
            ("㉮ 타일", Style::Single(7), "타일"),
            ("Ⅱ. 건축", Style::Single(8), "건축"),
            ("Ⅱ건축", Style::Single(8), "건축"),
            ("A. 공통", Style::Single(9), "공통"),
            ("A.B 공통", Style::Plain, "A.B 공통"),
            ("3 창호", Style::Single(10), "창호"),
            ("3\u{a0}[창호]", Style::Single(10), "창호"),
            ("【 가설 】", Style::Plain, "가설"),
        ];
        for (name, style, title) in cases {
            assert_eq!(heading(name), (style, title.to_owned()), "{name}");
        }
        // 괄호 안이 비면 벗기지 않고, 제목이 비면 글 전체를 쓴다.
        assert_eq!(heading("()").1, "()");
        assert_eq!(heading("1.").1, "1.");
        assert_eq!(heading("2. (가설)\n공사").1, "(가설) 공사");
        assert_eq!(heading("<(가설)>").1, "(가설)");
    }

    fn basis(name: &str, unit: Option<&str>, note: Option<&str>) -> PriceBasis {
        let mut values: RoleMap<Option<String>> = RoleMap::default();
        values[Role::Name] = Some(name.to_owned());
        values[Role::Unit] = unit.map(str::to_owned);
        values[Role::Note] = note.map(str::to_owned);
        price_basis(&values)
    }

    #[test]
    fn price_basis_markers() {
        assert_eq!(
            basis("전기공사 (P.S)", Some("식"), None),
            PriceBasis::ProvisionalSum
        );
        assert_eq!(
            basis("전기공사 [ps]", None, None),
            PriceBasis::ProvisionalSum
        );
        assert_eq!(basis("잠정 금액", None, None), PriceBasis::ProvisionalSum);
        assert_eq!(
            basis("전기공사", Some("m"), Some("PS")),
            PriceBasis::ProvisionalSum
        );
        assert_eq!(
            basis("전기공사", Some("m"), Some("p.s. 별도")),
            PriceBasis::ProvisionalSum
        );
        assert_eq!(
            basis("전기공사", Some("m"), Some("PS.A")),
            PriceBasis::ProvisionalSum
        );
        assert_eq!(
            basis("전기공사", Some("m"), Some("PSA")),
            PriceBasis::Unknown
        );
        assert_eq!(
            basis("전기공사", Some("m"), Some("PS가")),
            PriceBasis::Unknown
        );
        assert_eq!(
            basis("전기공사", Some("m"), Some("비고 PS")),
            PriceBasis::Unknown
        );
        assert_eq!(basis("전기공사", Some("L.S"), None), PriceBasis::LumpSum);
        assert_eq!(basis("전기공사", Some(" 식 "), None), PriceBasis::LumpSum);
        assert_eq!(basis("전기공사", Some("L/S"), None), PriceBasis::LumpSum);
        assert_eq!(basis("전기공사", Some("m2"), None), PriceBasis::Unknown);
    }

    #[test]
    fn line_key_is_a_sha256_prefix() {
        // hashlib.sha256(b'').hexdigest()[:24]
        assert_eq!(line_key(""), "Le3b0c44298fc1c149afbf4c8");
    }
}
