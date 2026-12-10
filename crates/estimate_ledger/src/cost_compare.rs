//! 두 계산서의 금액 차이를 기초 수량, 요율, 기초액, 반올림, 조정액으로 나눈다.
use crate::{Error, Result, V, array, label, rule_pack, string};
use crate::{cost_common::*, cost_statement as s};
use serde_json::json;
use std::collections::HashMap;
fn raw(v: &V) -> Result<Fraction> {
    let text = string(v)?;
    if text.contains('/') {
        text.parse()
            .map_err(|_| Error::invalid("invalid rational amount"))
    } else {
        fraction(v)
    }
}
fn parts(kind: &V, b: &V, a: &V, old_rate: &V, new_rate: &V) -> Result<V> {
    if kind == "INPUT" || a.is_null() || b.is_null() {
        return Ok(V::Null);
    }
    let old_adj = fraction(&b["adjust"])?;
    let new_adj = fraction(&a["adjust"])?;
    let old_raw = raw(&b["raw"])?;
    let new_raw = raw(&a["raw"])?;
    let rounding = (fraction(&a["amount"])? - &new_adj - &new_raw)
        - (fraction(&b["amount"])? - &old_adj - &old_raw);
    let (basis, rate, base) = if kind == "RATE" {
        let x = raw(&b["basis"])?;
        let y = raw(&a["basis"])?;
        let ro = s::ratio(old_rate)?;
        let rn = s::ratio(new_rate)?;
        (
            (&y - x) * &ro,
            json!((y * (rn - ro)).to_string()),
            json!((fraction(&a["base"])? - fraction(&b["base"])?).to_string()),
        )
    } else {
        (new_raw - old_raw, V::Null, V::Null)
    };
    Ok(json!({
        "basis": basis.to_string(),
        "rate": rate,
        "base": base,
        "rounding": rounding.to_string(),
        "adjust": (new_adj-old_adj).to_string()
    }))
}
fn index(v: &V) -> Result<HashMap<&str, &V>> {
    crate::ledger::indexed(array(v)?, "section_id")
}
pub fn compare(template: &V, before: &V, after: &V, name: &V, pack: &V) -> Result<V> {
    let name = label(name, 1, 200, true, false)?;
    let t = s::validate_template(template)?;
    let b = s::validate_sheet(before)?;
    let a = s::validate_sheet(after)?;
    let p = optional(pack, rule_pack::validate_pack)?;
    let old = s::compute(&t, &b, &p)?;
    let new = s::compute(&t, &a, &p)?;
    let bi = index(&b["sections"])?;
    let ai = index(&a["sections"])?;
    let mut sections = Vec::new();
    let mut findings = Vec::new();
    for section in array(&b["sections"])?.iter().chain(
        array(&a["sections"])?
            .iter()
            .filter(|x| !bi.contains_key(x["section_id"].as_str().unwrap_or_default())),
    ) {
        let id = &section["section_id"];
        let key = string(id)?;
        let prior = bi.get(key).copied().unwrap_or(&V::Null);
        let current = ai.get(key).copied().unwrap_or(&V::Null);
        let status = if prior.is_null() {
            "ADDED"
        } else if current.is_null() {
            "REMOVED"
        } else {
            "SAME"
        };
        sections.push(json!({
            "section_id": id,
            "status": status,
            "label_before": prior["label"],
            "label_after": current["label"]
        }));
        if status != "SAME" {
            findings.push(s::finding(
                if status == "ADDED" {
                    "SECTION_ADDED"
                } else {
                    "SECTION_REMOVED"
                },
                &V::Null,
                id,
                &section["label"],
            ));
        }
    }
    let (bc, ac) = (&b["context"], &a["context"]);
    if bc.is_null() != ac.is_null() {
        findings.push(s::finding(
            "CONTEXT_CHANGED",
            &V::Null,
            &V::Null,
            &json!("PRESENCE"),
        ));
    } else {
        for (k, detail) in [
            ("work_class", "WORK_CLASS"),
            ("grade", "GRADE"),
            ("dates", "DATES"),
            ("agency", "AGENCY"),
        ] {
            if bc[k] != ac[k] {
                findings.push(s::finding(
                    "CONTEXT_CHANGED",
                    &V::Null,
                    &V::Null,
                    &json!(detail),
                ));
            }
        }
    }
    let mut rows = Vec::new();
    for (x, y) in array(&old["rows"])?.iter().zip(array(&new["rows"])?) {
        let id = &x["row_id"];
        let kind = &x["kind"];
        if kind == "RATE" {
            let o = s::ratio(&x["rate"])?;
            let n = s::ratio(&y["rate"])?;
            if o != n {
                findings.push(s::finding(
                    "RATE_CHANGED",
                    id,
                    &V::Null,
                    &json!(format!("{o}->{n}")),
                ));
            }
        }
        let xc = index(&x["cells"])?;
        let yc = index(&y["cells"])?;
        let mut cells = Vec::new();
        for sec in &sections {
            let sid = &sec["section_id"];
            let k = string(sid)?;
            let prev = xc.get(k).copied().unwrap_or(&V::Null);
            let next = yc.get(k).copied().unwrap_or(&V::Null);
            if !prev.is_null() && !next.is_null() {
                for (field, why, applies) in [
                    ("base", "BASE_CHANGED", kind == "RATE"),
                    ("adjust", "ADJUST_CHANGED", kind != "INPUT"),
                ] {
                    if applies && prev[field] != next[field] {
                        findings.push(s::finding(
                            why,
                            id,
                            sid,
                            &json!(format!(
                                "{}->{}",
                                string(&prev[field])?,
                                string(&next[field])?
                            )),
                        ));
                    }
                }
            }
            cells.push(json!({
                "section_id": sid,
                "before": prev["amount"],
                "after": next["amount"],
                "delta": amount(&(s::given(&next["amount"])?-s::given(&prev["amount"])?))?,
                "parts": parts(kind,prev,next,&x["rate"],&y["rate"])?
            }));
        }
        rows.push(json!({
            "row_id": id,
            "label": x["label"],
            "kind": kind,
            "rate_before": x["rate"],
            "rate_after": y["rate"],
            "cells": cells,
            "total_before": x["total"],
            "total_after": y["total"],
            "total_delta": amount(&(fraction(&y["total"])?-fraction(&x["total"])?))?
        }));
    }
    Ok(json!({
        "format": "parts-cost-compare-1",
        "label": name,
        "template_id": s::record_id(&t)?,
        "before": old,
        "after": new,
        "sections": sections,
        "rows": rows,
        "findings": findings
    }))
}
