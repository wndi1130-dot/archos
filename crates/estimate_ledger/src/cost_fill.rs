//! 배분 규칙의 순서를 유지하며 적산 장부를 계산서 입력 칸에 합산한다.
use crate::{
    Error, Result, V, array, canonical_json, choice, defaults, ensure, hash, identifier, keys,
    label, ledger, money, require, string,
};
use crate::{cost_common::*, cost_statement as statement};
use num_bigint::BigInt;
use serde_json::json;
use std::collections::{BTreeMap, HashMap, HashSet};
const PLAN: &str = "parts-cost-fill-plan-1";
fn prefix(v: &V, strict: bool) -> Result<Vec<String>> {
    let p = array(v)?;
    require(p.len() <= 8, "invalid path prefix")?;
    p.iter().map(|x| label(x, 1, 200, strict, false)).collect()
}
fn multiplier(s: &str) -> Result<&str> {
    require(
        !s.is_empty()
            && s.len() <= 4
            && !s.starts_with('0')
            && s.bytes().all(|c| c.is_ascii_digit()),
        "invalid multiplier",
    )?;
    Ok(s)
}
fn rule(v: &V) -> Result<V> {
    let extra = v.get("multiplier").is_some();
    keys(
        v,
        if extra {
            &[
                "rule_id",
                "match",
                "section_id",
                "routes",
                "negate",
                "multiplier",
            ]
        } else {
            &["rule_id", "match", "section_id", "routes", "negate"]
        },
    )?;
    let m = &v["match"];
    keys(m, &["path_prefix", "codes", "line_keys"])?;
    if let Some(a) = m["line_keys"].as_array() {
        ensure(a.len() <= 20000, "LIMIT", "too many line keys")?;
    }
    let id = code(&v["rule_id"])?;
    let prefix = prefix(&m["path_prefix"], true)?;
    let codes = m["codes"]
        .as_object()
        .ok_or(Error::invalid("invalid match codes"))?;
    require(codes.len() <= 8, "invalid match codes")?;
    let mut sorted = BTreeMap::new();
    for (k, v) in codes {
        let s = string(v)?;
        require(
            !k.is_empty()
                && k.len() <= 32
                && k.as_bytes()[0].is_ascii_lowercase()
                && k.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                && !s.is_empty()
                && s.len() <= 64
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._:/-".contains(&b)),
            "invalid code matcher",
        )?;
        sorted.insert(k, v);
    }
    if !m["line_keys"].is_null() {
        let a = seq(&m["line_keys"], 20000, 1)?;
        for k in a {
            identifier(k, 64)?;
        }
        require(unique(a.iter()), "duplicate line key in rule")?;
    }
    let sid = optional(&v["section_id"], |x| Ok(code(x)?.into()))?;
    keys(&v["routes"], &money::COMPONENTS)?;
    let mut routes = json!({});
    for k in money::COMPONENTS {
        routes[k] = optional(&v["routes"][k], |x| Ok(code(x)?.into()))?;
    }
    let negate = v["negate"]
        .as_bool()
        .ok_or(Error::invalid("negate must be Boolean"))?;
    if extra {
        require(
            multiplier(string(&v["multiplier"])?)? != "1",
            "multiplier 1 must be omitted",
        )?;
    }
    let active = money::COMPONENTS.iter().any(|k| !routes[k].is_null());
    require(
        if sid.is_null() {
            !active && !negate && !extra
        } else {
            active
        },
        "invalid rule routes",
    )?;
    let mut out = json!({
        "rule_id": id,
        "match": {"path_prefix":prefix,"codes":sorted,"line_keys":m["line_keys"]},
        "section_id": sid,
        "routes": routes,
        "negate": negate
    });
    if extra {
        out["multiplier"] = v["multiplier"].clone();
    }
    Ok(out)
}
pub fn make_rule(a: &V) -> Result<V> {
    let routes = map(&a["routes"], usize::MAX)?;
    require(
        routes
            .keys()
            .all(|k| money::COMPONENTS.contains(&k.as_str())),
        "invalid routes",
    )?;
    let n = match a.get("multiplier") {
        None => "1".into(),
        Some(x) if x.is_u64() => x.to_string(),
        Some(x) => string(x)?.to_owned(),
    };
    multiplier(&n)?;
    let empty = json!({});
    let m = if a["match"].is_null() {
        &empty
    } else {
        &a["match"]
    };
    require(
        map(m, usize::MAX)?
            .keys()
            .all(|k| ["path_prefix", "codes", "line_keys"].contains(&k.as_str())),
        "invalid match",
    )?;
    let prefix = prefix(m.get("path_prefix").unwrap_or(&json!([])), false)?;
    let codes = if m["codes"].is_null() {
        &empty
    } else {
        &m["codes"]
    };
    map(codes, usize::MAX)?;
    if !m["line_keys"].is_null() {
        seq(&m["line_keys"], 20000, 1)?;
    }
    let mut r = json!({
        "rule_id": a["rule_id"],
        "match": {"path_prefix":prefix,"codes":codes,"line_keys":m["line_keys"]},
        "section_id": a["section_id"],
        "routes": {"material":a["routes"]["material"],"labor":a["routes"]["labor"],"expense":a["routes"]["expense"]},
        "negate": a.get("negate").cloned().unwrap_or(false.into())
    });
    if n != "1" {
        r["multiplier"] = n.into();
    }
    rule(&r)
}
pub fn validate_plan(v: &V) -> Result<V> {
    keys(
        v,
        &["format", "label", "amount_source", "unmatched", "rules"],
    )?;
    require(v["format"] == PLAN, "invalid plan format")?;
    let rules = seq(&v["rules"], 200, 1)?;
    let name = label(&v["label"], 1, 200, true, false)?;
    let source = choice(&v["amount_source"], &["COMPUTED", "DECLARED"])?;
    let unmatched = choice(&v["unmatched"], &["BLOCK", "SKIP"])?;
    let rules = rules.iter().map(rule).collect::<Result<Vec<_>>>()?;
    require(
        unique(rules.iter().map(|r| &r["rule_id"])),
        "duplicate rule ID",
    )?;
    Ok(
        json!({"format":PLAN,"label":name,"amount_source":source,"unmatched":unmatched,"rules":rules}),
    )
}
pub fn make_plan(a: &V) -> Result<V> {
    seq(&a["rules"], 200, 1)?;
    let mut p = defaults(
        a,
        &[
            ("format", PLAN.into()),
            ("amount_source", "COMPUTED".into()),
            ("unmatched", "BLOCK".into()),
        ],
    )?;
    p["label"] = label(&p["label"], 1, 200, false, false)?.into();
    validate_plan(&p)
}
pub fn canonical_plan(v: &V) -> Result<String> {
    canonical_json(validate_plan(v)?)
}
pub fn plan_id(v: &V) -> Result<String> {
    Ok(hash(&canonical_plan(v)?))
}
fn finding(kind: &str, rule: &V, line: &V, section: &V, row: &V, component: &V, detail: &V) -> V {
    json!({
        "kind": kind,
        "rule_id": rule,
        "line_key": line,
        "section_id": section,
        "row_id": row,
        "component": component,
        "detail": detail
    })
}
fn add(sum: &mut Option<Fraction>, v: Option<&Fraction>) {
    if let Some(s) = sum {
        if let Some(x) = v {
            *s += x;
        } else {
            *sum = None;
        }
    }
}
fn text(v: &Fraction) -> Result<String> {
    let mut d = v.denom().clone();
    let mut powers = [0, 0];
    for (i, p) in [2, 5].into_iter().enumerate() {
        while &d % p == BigInt::ZERO {
            d /= p;
            powers[i] += 1;
        }
    }
    ensure(d == 1.into(), "LIMIT", "nonterminating decimal result")?;
    let places = powers[0].max(powers[1]);
    Ok(scaled(
        v.numer()
            * BigInt::from(2).pow(places - powers[0])
            * BigInt::from(5).pow(places - powers[1]),
        places,
    ))
}
struct Matcher<'a> {
    rule: &'a V,
    prefix: &'a [V],
    codes: &'a serde_json::Map<String, V>,
    keys: Option<HashSet<&'a V>>,
}
impl Matcher<'_> {
    fn matches(&self, line: &V, path: &[V]) -> bool {
        path.starts_with(self.prefix)
            && self
                .keys
                .as_ref()
                .is_none_or(|keys| keys.contains(&line["line_key"]))
            && self
                .codes
                .iter()
                .all(|(k, v)| line["codes"].get(k) == Some(v))
    }
}
pub fn fill(template: &V, frame: &V, snapshot: &V, plan: &V) -> Result<V> {
    let template = statement::validate_template(template)?;
    let mut frame = statement::validate_sheet(frame)?;
    let snap = ledger::validate_snapshot(snapshot)?;
    let plan = validate_plan(plan)?;
    statement::fit(&template, &frame)?;
    let rows = array(&template["rows"])?;
    let sections = array(&frame["sections"])?;
    let rules = array(&plan["rules"])?;
    let mut sums = HashMap::new();
    let mut matchers = Vec::new();
    for r in rules {
        let sid = &r["section_id"];
        require(
            sid.is_null() || sections.iter().any(|s| &s["section_id"] == sid),
            "rule section missing from frame",
        )?;
        for k in money::COMPONENTS {
            if let Some(row) = r["routes"][k].as_str() {
                require(
                    rows.iter()
                        .any(|x| x["row_id"] == row && x["kind"] == "INPUT"),
                    "invalid route",
                )?;
                sums.insert((string(sid)?, row), (0usize, Some(statement::zero())));
            }
        }
        let m = &r["match"];
        matchers.push(Matcher {
            rule: r,
            prefix: array(&m["path_prefix"])?,
            codes: map(&m["codes"], 8)?,
            keys: m["line_keys"].as_array().map(|a| a.iter().collect()),
        });
    }
    let frame_id = statement::record_id(&frame)?;
    let computed = ledger::snapshot_amounts(&snap)?;
    let mut buckets: [[Option<Fraction>; 4]; 3] =
        std::array::from_fn(|_| std::array::from_fn(|_| Some(statement::zero())));
    let mut total = Some(statement::zero());
    let mut used = vec![false; rules.len()];
    let mut available = HashSet::new();
    let mut records = Vec::new();
    let mut line_findings = Vec::new();
    let mut blocked = false;
    let null = &V::Null;
    for line in array(&snap["lines"])? {
        let key = &line["line_key"];
        available.insert(key);
        let comp = &computed[string(key)?];
        let dec = &line["declared"];
        let selected = if plan["amount_source"] == "COMPUTED" {
            comp
        } else {
            dec
        };
        let path = array(&line["path"])?;
        let r = if let Some((i, m)) = matchers
            .iter()
            .enumerate()
            .find(|(_, m)| m.matches(line, path))
        {
            used[i] = true;
            m.rule
        } else {
            line_findings.push(finding(
                "UNMATCHED",
                null,
                key,
                null,
                null,
                null,
                &plan["unmatched"],
            ));
            blocked |= plan["unmatched"] == "BLOCK";
            null
        };
        let sid = &r["section_id"];
        let rid = &r["rule_id"];
        let mult = if r.is_null() {
            V::Null
        } else {
            r.get("multiplier").cloned().unwrap_or("1".into())
        };
        let mut amounts = json!({});
        let mut routes = json!({});
        let mut different = Vec::new();
        let mut counted = HashSet::new();
        for (i, k) in money::COMPONENTS.into_iter().enumerate() {
            let raw = &selected[k];
            amounts[k] = raw.clone();
            let row = &r["routes"][k];
            routes[k] = row.clone();
            if !dec[k].is_null() && !comp[k].is_null() && dec[k] != comp[k] {
                different.push(k);
            }
            let value = if raw.is_null() {
                None
            } else {
                Some(fraction(raw)?)
            };
            let cat = if r.is_null() {
                3
            } else if sid.is_null() || row.is_null() {
                2
            } else {
                1
            };
            add(&mut buckets[i][0], value.as_ref());
            add(&mut buckets[i][cat], value.as_ref());
            if cat != 1 {
                continue;
            }
            let cell = (string(sid)?, string(row)?);
            let (count, sum) = sums.get_mut(&cell).ok_or(Error::invalid("invalid route"))?;
            if counted.insert(cell) {
                *count += 1;
            }
            if let Some(value) = value {
                if let Some(sum) = sum {
                    let n = string(&mult)?
                        .parse::<i32>()
                        .map_err(|_| Error::invalid("invalid multiplier"))?;
                    *sum += value * BigInt::from(if r["negate"] == true { -n } else { n });
                }
            } else {
                *sum = None;
                blocked = true;
                line_findings.push(finding(
                    "UNKNOWN_AMOUNT",
                    rid,
                    key,
                    sid,
                    row,
                    &k.into(),
                    null,
                ));
            }
        }
        add(
            &mut total,
            if selected["total"].is_null() {
                None
            } else {
                Some(fraction(&selected["total"])?)
            }
            .as_ref(),
        );
        records.push(json!({
            "line_key": key,
            "rule_id": rid,
            "section_id": sid,
            "routes": routes,
            "multiplier": mult,
            "amounts": amounts,
            "different": different
        }));
    }
    let mut findings = Vec::new();
    for (i, r) in rules.iter().enumerate() {
        let id = &r["rule_id"];
        if !used[i] {
            findings.push(finding("RULE_UNUSED", id, null, null, null, null, null));
        }
        if let Some(keys) = r["match"]["line_keys"].as_array() {
            for key in keys {
                if !available.contains(key) {
                    findings.push(finding("LINE_KEY_UNUSED", id, key, null, null, null, null));
                }
            }
        }
    }
    findings.extend(line_findings);
    let mut cells = Vec::new();
    for s in sections {
        let sid = &s["section_id"];
        for r in rows {
            let row = &r["row_id"];
            let k = string(row)?;
            let Some((count, sum)) = sums.get(&(string(sid)?, k)) else {
                continue;
            };
            let amt = if *count == 0 {
                None
            } else {
                sum.as_ref().map(amount).transpose()?
            };
            let original = &s["amounts"][k];
            cells.push(
                json!({"section_id":sid,"row_id":row,"lines":count,"amount":amt,"frame":original}),
            );
            if amt.as_ref().is_some_and(|s| s.starts_with('-')) {
                blocked = true;
                findings.push(finding(
                    "NEGATIVE_INPUT",
                    null,
                    null,
                    sid,
                    row,
                    null,
                    &json!(amt),
                ));
            }
            let cmp = if *count == 0 {
                Some("0")
            } else {
                amt.as_deref()
            };
            if let (Some(a), Some(b)) = (original.as_str(), cmp)
                && a != b
            {
                findings.push(finding(
                    "FRAME_DIFFERENT",
                    null,
                    null,
                    sid,
                    row,
                    null,
                    &json!(format!("{a}->{b}")),
                ));
            }
        }
    }
    let mut totals = json!({});
    for (i, k) in money::COMPONENTS.into_iter().enumerate() {
        for (j, cat) in ["all", "filled", "excluded", "skipped"]
            .into_iter()
            .enumerate()
        {
            totals[k][cat] = json!(buckets[i][j].as_ref().map(text).transpose()?);
        }
    }
    totals["total"] = json!({"all":total.as_ref().map(text).transpose()?});
    if let (Some(t), Some(sum)) = (
        &total,
        buckets
            .iter()
            .map(|b| b[0].as_ref())
            .sum::<Option<Fraction>>(),
    ) && t != &sum
    {
        findings.push(finding(
            "TOTAL_DIFFERENT",
            null,
            null,
            null,
            null,
            null,
            &json!(format!("{}->{}", text(t)?, text(&sum)?)),
        ));
    }
    let sheet = if blocked {
        V::Null
    } else {
        for s in frame["sections"]
            .as_array_mut()
            .ok_or(Error::invalid("invalid sections"))?
        {
            for c in &cells {
                if c["section_id"] == s["section_id"] {
                    let k = string(&c["row_id"])?;
                    let m = s["amounts"]
                        .as_object_mut()
                        .ok_or(Error::invalid("invalid amounts"))?;
                    if c["amount"].is_null() {
                        m.shift_remove(k);
                    } else {
                        m.insert(k.into(), c["amount"].clone());
                    }
                }
            }
        }
        statement::validate_sheet(&frame)?
    };
    Ok(json!({
        "format": "parts-cost-fill-1",
        "label": plan["label"],
        "template_id": statement::record_id(&template)?,
        "frame_id": frame_id,
        "snapshot_id": ledger::record_id(&snap)?,
        "plan_id": plan_id(&plan)?,
        "amount_source": plan["amount_source"],
        "lines": records,
        "cells": cells,
        "totals": totals,
        "findings": findings,
        "blocked": blocked,
        "sheet": sheet
    }))
}
