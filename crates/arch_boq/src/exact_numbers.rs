//! Preserve bounded decimal text beyond the upstream spreadsheet reader's 15-digit policy.
//! The source JSON stays unchanged; only mapped numeric roles are interpreted here.
use crate::BoqError;
use arch_schema::{dec_add, dec_mul, dec_sub, decimal_to_canonical, parse_decimal, sha256_hex};
use estimate_sheet::{
    Check, Component, Finding, Flag, ParsedSheet, ROUNDING_CANDIDATES, Role, RoundingPolicy,
    RoundingReport, Row, RowKind,
};
use pydecimal::Decimal;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const SUMMARY_BRACKETS: &str = "[]()<>【】〔〕「」";

fn is_summary_or_note_name(name: &str) -> bool {
    let spaced: String = pytext::nfkc(name)
        .chars()
        .map(|c| if SUMMARY_BRACKETS.contains(c) { ' ' } else { c })
        .collect();
    let summary = pytext::collapse_spaces(&spaced);
    let joined = summary.replace(' ', "");
    if ["합계", "총계", "총합계", "소계", "계", "이월", "전계"].contains(&joined.as_str())
    {
        return true;
    }
    name.trim_start().starts_with(['※', '*', '＊'])
}

fn build_promoted_line_key(
    path: &[String],
    name: &str,
    spec: &str,
    unit: &str,
    duplicates: &mut BTreeMap<String, u32>,
) -> String {
    let base = format!(
        "{}\u{1e}{}\u{1e}{}\u{1e}{}",
        path.join("\u{1f}"),
        pytext::remove_spaces(&pytext::nfkc(name)),
        pytext::remove_spaces(&pytext::nfkc(spec)),
        pytext::remove_spaces(&pytext::nfkc(unit)),
    );
    let digest = sha256_hex(base.as_bytes());
    let short = &digest[..16];
    let count = duplicates.entry(base).or_insert(0);
    *count += 1;
    if *count == 1 {
        format!("exact:{short}")
    } else {
        format!("exact:{short}.{count}")
    }
}

pub(crate) fn column_number(letters: &str) -> u64 {
    letters
        .bytes()
        .fold(0, |acc, b| acc * 26 + u64::from(b - b'A' + 1))
}

/// Fast-path for short clean ASCII decimals already parsed losslessly by `estimate_sheet`.
fn is_fast_plain_ascii_number(raw: &str) -> bool {
    if raw.is_empty() || raw.len() > 14 {
        return false;
    }
    let body = raw.strip_prefix('-').unwrap_or(raw);
    if body.is_empty() {
        return false;
    }
    let mut dots = 0u8;
    let mut digits = 0u8;
    for b in body.bytes() {
        if b.is_ascii_digit() {
            digits += 1;
        } else if b == b'.' {
            dots += 1;
            if dots > 1 {
                return false;
            }
        } else {
            return false;
        }
    }
    digits > 0
}

/// Reject excessive expansion before formatting a Decimal, including hostile exponents.
pub(crate) fn exact_number(raw: &str) -> Result<Option<String>, BoqError> {
    if raw.len() > 1024 {
        return Err(BoqError::invalid(
            "DECIMAL_LIMIT: 숫자 문자열이 너무 깁니다",
        ));
    }
    let normalized = pytext::nfkc(raw);
    let raw = normalized.trim();
    if raw.is_empty() || ["-", "–", "—", "―", "−"].contains(&raw) {
        return Ok(None);
    }
    let (negative, body) =
        if let Some(body) = raw.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
            (true, body)
        } else if let Some(body) = raw.strip_prefix(['△', '▲', '−']) {
            (true, body)
        } else {
            (false, raw)
        };
    if negative && body.starts_with(['+', '-']) {
        return Ok(None);
    }
    if body.contains(',') {
        let integer = body
            .split('.')
            .next()
            .unwrap_or_default()
            .trim_start_matches(['+', '-']);
        let mut groups = integer.split(',');
        let first = groups.next().unwrap_or_default();
        if first.is_empty()
            || first.len() > 3
            || !first.bytes().all(|b| b.is_ascii_digit())
            || groups.any(|group| group.len() != 3 || !group.bytes().all(|b| b.is_ascii_digit()))
            || body
                .split_once('.')
                .is_some_and(|(_, frac)| frac.contains(','))
        {
            return Ok(None);
        }
    }
    let cleaned = body.replace(',', "");
    let signed = if negative {
        format!("-{cleaned}")
    } else {
        cleaned
    };
    let Ok(value) = Decimal::parse(&signed) else {
        return Ok(None);
    };
    if value.digits().trim_end_matches('0').len() > 60
        || value.adjusted() > 59
        || value.exponent() < -60
    {
        return Err(BoqError::invalid(
            "DECIMAL_LIMIT: 60자리 정확 소수 범위를 벗어났습니다",
        ));
    }
    Ok(Some(decimal_to_canonical(&value)))
}

pub(crate) fn restore_exact_numbers(
    report: &Value,
    parsed: &mut ParsedSheet,
) -> Result<(), BoqError> {
    let Some([_, last_header]) = parsed.header_rows else {
        return Ok(());
    };
    let columns: BTreeMap<_, _> = Role::NUMBERS
        .iter()
        .filter_map(|role| {
            parsed.mapping[*role]
                .as_deref()
                .map(|col| (column_number(col), *role))
        })
        .collect();
    let cells = report["sheets"]
        .as_array()
        .and_then(|sheets| {
            sheets
                .iter()
                .find(|s| s["name"].as_str() == Some(&parsed.sheet))
        })
        .and_then(|sheet| sheet["cells"].as_array());
    let Some(cells) = cells else {
        return Ok(());
    };
    let mut flagged_rows: BTreeSet<u32> = BTreeSet::new();
    for row in &parsed.rows {
        if row.flags.contains(Flag::BadNumber)
            || row.flags.contains(Flag::OutOfRange)
            || row.flags.contains(Flag::FloatRounded)
        {
            flagged_rows.insert(row.row);
        }
    }
    let mut values: BTreeMap<u32, Vec<(Role, Option<String>)>> = BTreeMap::new();
    let mut invalid: BTreeMap<u32, bool> = BTreeMap::new();
    for cell in cells {
        let Some(row) = cell["row"]
            .as_u64()
            .and_then(|r| u32::try_from(r).ok())
            .filter(|r| *r > last_header)
        else {
            continue;
        };
        let Some(role) = cell["column"].as_u64().and_then(|col| columns.get(&col)) else {
            continue;
        };
        if !cell["formula"].is_null()
            && (cell["value"].is_null() || cell["value"].as_str() == Some(""))
        {
            return Err(BoqError::invalid(format!(
                "FORMULA_NO_CACHE: {row}행 수식의 계산값이 없습니다"
            )));
        }
        let Some(raw) = cell["value"].as_str() else {
            continue;
        };
        if is_fast_plain_ascii_number(raw) && !flagged_rows.contains(&row) {
            continue;
        }
        let number = exact_number(raw)?;
        if number.is_none()
            && !raw.trim().is_empty()
            && ![
                "-",
                "–",
                "—",
                "―",
                "−",
                "관급",
                "관급자재",
                "별도",
                "별도계상",
            ]
            .contains(&raw.trim())
        {
            invalid.insert(row, true);
        }
        values.entry(row).or_default().push((*role, number));
    }
    let mut changed = false;
    let mut restored_numbers = false;
    let mut promoted_dups: BTreeMap<String, u32> = BTreeMap::new();
    for row in &mut parsed.rows {
        if let Some(name) = row.values[Role::Name].as_deref()
            && name.len() <= 16
        {
            let compact = pytext::remove_spaces(&pytext::nfkc(name));
            if ["이월", "전계"].contains(&compact.as_str()) {
                row.kind = RowKind::Note;
                row.line_key = None;
                changed = true;
            }
        }
        if !values.is_empty()
            && let Some(entries) = values.get(&row.row)
        {
            let mut restored_any = false;
            for (role, number) in entries {
                if let Some(number) = number
                    && row.values[*role].as_ref() != Some(number)
                {
                    row.values[*role] = Some(number.clone());
                    changed = true;
                    restored_any = true;
                    restored_numbers = true;
                }
            }
            if !invalid.contains_key(&row.row) {
                for flag in [Flag::BadNumber, Flag::OutOfRange, Flag::FloatRounded] {
                    row.flags.remove(flag);
                }
                // COS audit 2eb73ebf P1-03: if upstream `estimate_sheet` classified a row as
                // `Unclear` solely because a >=15-digit exact quantity exceeded its range policy,
                // promote it back to `RowKind::Item` with a deterministic content-addressed key!
                if restored_any
                    && row.kind == RowKind::Unclear
                    && let Some(name) = row.values[Role::Name].as_deref()
                    && !is_summary_or_note_name(name)
                    && let Some(qty) = row.values[Role::Quantity].as_deref()
                {
                    row.kind = RowKind::Item;
                    if qty.starts_with('-') {
                        row.flags.insert(Flag::NegativeQuantity);
                    }
                    if row.line_key.is_none() {
                        let spec = row.values[Role::Spec].as_deref().unwrap_or("");
                        let unit = row.values[Role::Unit].as_deref().unwrap_or("");
                        row.line_key = Some(build_promoted_line_key(
                            &row.path,
                            name,
                            spec,
                            unit,
                            &mut promoted_dups,
                        ));
                    }
                    changed = true;
                }
            }
        }
    }
    if restored_numbers {
        refresh_rounding(parsed)?;
    }
    if changed {
        rebuild_amount_checks(parsed)?;
    }
    Ok(())
}

pub(crate) fn quantity_factor(row: &Row) -> Result<String, BoqError> {
    let qty = row.values[Role::Quantity].as_deref().unwrap_or("0");
    if row.values[Role::Unit]
        .as_deref()
        .is_some_and(|u| pytext::nfkc(u).trim() == "%")
    {
        Ok(dec_mul(qty, "0.01")?)
    } else {
        Ok(qty.into())
    }
}

/// The 15-digit reader can vote for whole-won truncation before the original cents
/// have been restored. Use the reader's candidate order and basis votes on the exact cells.
fn refresh_rounding(parsed: &mut ParsedSheet) -> Result<(), BoqError> {
    let mut votes = [0usize; ROUNDING_CANDIDATES.len()];
    let mut samples = Vec::new();
    for (index, row) in parsed.rows.iter_mut().enumerate() {
        row.flags.remove(Flag::RoundingOutlier);
        if row.kind != RowKind::Item {
            continue;
        }
        let qty = quantity_factor(row)?;
        for component in Component::PARTS {
            let (Some(price), Some(amount)) = (
                &row.values[component.price_role()],
                &row.values[component.amount_role()],
            ) else {
                continue;
            };
            let mut product = dec_mul(&qty, price)?;
            if let Some(ratio) = row.ratio.as_ref().filter(|r| r.component == component) {
                product = dec_mul(&product, &ratio.rate)?;
            }
            let raw = parse_decimal(&product)?;
            let declared = parse_decimal(amount)?;
            let mut hits = [false; ROUNDING_CANDIDATES.len()];
            for (hit, (mode, quantum)) in hits.iter_mut().zip(ROUNDING_CANDIDATES) {
                *hit = crate::round_at(&raw, mode, quantum)? == declared;
            }
            if hits.iter().all(|h| *h) {
                continue;
            }
            for (count, hit) in votes.iter_mut().zip(hits) {
                *count += usize::from(hit);
            }
            samples.push((index, hits));
        }
    }
    let explained = votes.iter().copied().max().unwrap_or(0);
    parsed.rounding = RoundingReport {
        policy: None,
        samples: samples.len(),
        explained,
    };
    let Some(best) = votes.iter().position(|&v| v > 0 && v == explained) else {
        return Ok(());
    };
    let (mode, quantum) = ROUNDING_CANDIDATES[best];
    for (index, hits) in samples {
        if !hits[best] {
            parsed.rows[index].flags.insert(Flag::RoundingOutlier);
        }
    }
    let mut basis_votes = 0i64;
    for row in parsed.rows.iter().filter(|r| {
        r.kind == RowKind::Item && r.ratio.is_none() && !r.flags.contains(Flag::RoundingOutlier)
    }) {
        let [Some(m), Some(l), Some(e), Some(total)] =
            Role::AMOUNTS.map(|r| row.values[r].as_deref())
        else {
            continue;
        };
        let declared = parse_decimal(total)?;
        let sum = parse_decimal(&dec_add(&dec_add(m, l)?, e)?)?;
        let sum_matches = crate::round_at(&sum, mode, quantum)? == declared;
        let product_matches = if let Some(price) = &row.values[Role::TotalPrice] {
            let raw = parse_decimal(&dec_mul(&quantity_factor(row)?, price)?)?;
            crate::round_at(&raw, mode, quantum)? == declared
        } else {
            false
        };
        basis_votes += i64::from(product_matches) - i64::from(sum_matches);
    }
    parsed.rounding.policy = Some(RoundingPolicy {
        rounding: mode,
        quantum,
        total_basis: if basis_votes > 0 {
            "QUANTITY_TIMES_TOTAL_PRICE"
        } else {
            "SUM_OF_COMPONENTS"
        },
    });
    Ok(())
}

fn rebuild_amount_checks(parsed: &mut ParsedSheet) -> Result<(), BoqError> {
    let original_scopes: BTreeMap<_, _> = parsed
        .checks
        .iter()
        .map(|c| ((c.row, c.role.as_str()), c.scope))
        .collect();
    let mut sums: BTreeMap<&str, String> = Role::AMOUNTS
        .iter()
        .map(|r| (r.as_str(), "0".to_owned()))
        .collect();
    let mut prefixes = BTreeMap::new();
    let mut recent_start = 0;
    let mut checks = Vec::new();
    let mut declared_total = None;
    for row in &mut parsed.rows {
        prefixes.insert(row.row, sums.clone());
        row.flags.remove(Flag::SumMismatch);
        if row.kind == RowKind::Item {
            for role in Role::AMOUNTS {
                if let Some(value) = &row.values[role] {
                    let sum = sums.entry(role.as_str()).or_default();
                    *sum = dec_add(sum, value)?;
                }
            }
        } else if matches!(row.kind, RowKind::Subtotal | RowKind::Total) {
            for role in Role::AMOUNTS {
                let Some(declared) = &row.values[role] else {
                    continue;
                };
                let scope = original_scopes
                    .get(&(row.row, role.as_str()))
                    .copied()
                    .flatten();
                let start = scope.unwrap_or(if row.kind == RowKind::Subtotal {
                    recent_start
                } else {
                    0
                });
                let sum = sums.get(role.as_str()).map_or("0", String::as_str);
                let prior = prefixes
                    .range(..=start)
                    .next_back()
                    .and_then(|(_, p)| p.get(role.as_str()))
                    .map_or("0", String::as_str);
                let expected = dec_sub(sum, prior)?;
                let difference = dec_sub(&expected, declared)?;
                if difference != "0" {
                    row.flags.insert(Flag::SumMismatch);
                }
                checks.push(Check {
                    row: row.row,
                    kind: row.kind,
                    scope,
                    role,
                    declared: declared.clone(),
                    expected,
                    difference,
                });
            }
            recent_start = row.row.saturating_add(1);
            if row.kind == RowKind::Total {
                declared_total = row.values[Role::TotalAmount].clone();
            }
        }
    }
    parsed.totals.recomputed_total = sums.get(Role::TotalAmount.as_str()).cloned();
    parsed.totals.declared_total = declared_total;
    parsed.totals.difference = match (
        &parsed.totals.recomputed_total,
        &parsed.totals.declared_total,
    ) {
        (Some(sum), Some(total)) => Some(dec_sub(sum, total)?),
        _ => None,
    };
    parsed.checks = checks;
    rebuild_row_findings(parsed);
    Ok(())
}

fn rebuild_row_findings(parsed: &mut ParsedSheet) {
    parsed.findings.retain(|f| {
        f.kind != "MISSING_COMPONENT_PRICES"
            && f.kind != "HEADER_REPEAT"
            && f.kind != "UNCLEAR_ROW"
            && !Flag::ALL.iter().any(|flag| flag.as_str() == f.kind)
    });
    let items = parsed
        .rows
        .iter()
        .filter(|row| row.kind == RowKind::Item)
        .count();
    let missing = Component::PARTS
        .iter()
        .any(|component| parsed.mapping[component.price_role()].is_none());
    if items > 0 && missing {
        parsed.findings.push(Finding {
            kind: "MISSING_COMPONENT_PRICES",
            reference: String::new(),
            detail: items.to_string(),
        });
    }
    let mut add = |kind: &'static str, matched: Vec<u32>| {
        if let Some(first) = matched.first() {
            parsed.findings.push(Finding {
                kind,
                reference: format!("{first}:{first}"),
                detail: matched.len().to_string(),
            });
        }
    };
    let of_kind = |kind: RowKind| {
        parsed
            .rows
            .iter()
            .filter(|row| row.kind == kind)
            .map(|row| row.row)
            .collect()
    };
    add("HEADER_REPEAT", of_kind(RowKind::HeaderRepeat));
    add("UNCLEAR_ROW", of_kind(RowKind::Unclear));
    for flag in Flag::ALL {
        add(
            flag.as_str(),
            parsed
                .rows
                .iter()
                .filter(|row| row.flags.contains(flag))
                .map(|row| row.row)
                .collect(),
        );
    }
}
