//! 원가계산서의 틀과 입력 시트를 검증한다. 각 산식은 앞에서 계산한 행만 참조한다.
use crate::cost_common::*;
use crate::{
    Result, V, array, canonical_json, choice, defaults, hash, keys, label, money, require, string,
};
use serde_json::json;
use std::collections::{BTreeMap, HashSet};

pub const TEMPLATE_FORMAT: &str = "parts-cost-template-1";
pub const SHEET_FORMAT: &str = "parts-cost-sheet-1";
fn number(v: &V, strict: bool, sign: &str) -> Result<V> {
    let s = num(v, strict)?;
    require(
        match sign {
            "positive" => s != "0" && !s.starts_with('-'),
            "nonnegative" => !s.starts_with('-'),
            "nonzero" => s != "0",
            _ => true,
        },
        "invalid number sign",
    )?;
    Ok(s.into())
}
fn term(v: &V, strict: bool) -> Result<V> {
    keys(v, &["row", "num", "den"])?;
    Ok(json!({
        "row": code(&v["row"])?,
        "num": number(&v["num"],strict,"nonzero")?,
        "den": number(&v["den"],strict,"positive")?
    }))
}
pub fn make_term(a: &V) -> Result<V> {
    term(
        &defaults(a, &[("num", "1".into()), ("den", "1".into())])?,
        false,
    )
}
fn fields<'a>(v: &'a V, names: &[&str], strict: bool) -> Result<Vec<&'a V>> {
    if strict {
        keys(v, names)?;
        Ok(names.iter().map(|k| &v[k]).collect())
    } else {
        let a = array(v)?;
        require(a.len() == names.len(), "invalid number of fields")?;
        Ok(a.iter().collect())
    }
}
fn rounding(v: &V, strict: bool) -> Result<V> {
    let f = fields(v, &["mode", "quantum"], strict)?;
    let mode = choice(f[0], &money::ROUNDINGS)?;
    if mode == "NONE" {
        require(f[1].is_null(), "NONE rounding takes no quantum")?
    } else {
        choice(f[1], &money::QUANTA)?;
    }
    Ok(json!({"mode":mode,"quantum":f[1]}))
}
fn check(v: &V, strict: bool) -> Result<V> {
    let f = fields(v, &["kind", "amount_kind", "amount_row"], strict)?;
    require(f[1].is_null() == f[2].is_null(), "incomplete check")?;
    Ok(json!({
        "kind": code(f[0])?,
        "amount_kind": optional(f[1],|x|Ok(code(x)?.into()))?,
        "amount_row": optional(f[2],|x|Ok(code(x)?.into()))?
    }))
}
fn row(v: &V, strict: bool) -> Result<V> {
    keys(
        v,
        &["row_id", "label", "kind", "terms", "rounding", "check"],
    )?;
    let terms = seq(&v["terms"], 64, 0)?;
    let id = code(&v["row_id"])?;
    let name = label(&v["label"], 1, 100, strict, false)?;
    let kind = choice(&v["kind"], &["INPUT", "RATE", "SUM"])?;
    let (round, checked) = if kind == "INPUT" {
        require(
            terms.is_empty() && v["rounding"].is_null() && v["check"].is_null(),
            "invalid input formula",
        )?;
        (V::Null, V::Null)
    } else {
        require(!terms.is_empty(), "computed row needs terms")?;
        let round = rounding(&v["rounding"], strict)?;
        require(
            kind == "RATE" || v["check"].is_null(),
            "sum cannot have a check",
        )?;
        (round, optional(&v["check"], |x| check(x, strict))?)
    };
    let terms = terms
        .iter()
        .map(|x| term(x, true))
        .collect::<Result<Vec<_>>>()?;
    require(
        unique(terms.iter().map(|x| &x["row"])),
        "repeated formula reference",
    )?;
    Ok(json!({"row_id":id,"label":name,"kind":kind,"terms":terms,"rounding":round,"check":checked}))
}
pub fn make_row(a: &V) -> Result<V> {
    row(
        &defaults(
            a,
            &[
                ("terms", json!([])),
                ("rounding", V::Null),
                ("check", V::Null),
            ],
        )?,
        false,
    )
}
fn template(v: &V, strict: bool) -> Result<V> {
    keys(v, &["format", "label", "rows"])?;
    require(v["format"] == TEMPLATE_FORMAT, "invalid template format")?;
    let rows = seq(&v["rows"], 300, 1)?
        .iter()
        .map(|x| row(x, true))
        .collect::<Result<Vec<_>>>()?;
    let mut known = HashSet::new();
    for row in &rows {
        require(!known.contains(&row["row_id"]), "duplicate row ID")?;
        require(
            array(&row["terms"])?
                .iter()
                .all(|t| known.contains(&t["row"])),
            "forward formula reference",
        )?;
        known.insert(&row["row_id"]);
    }
    require(
        rows.iter().all(|r| {
            r["check"]["amount_row"].is_null() || known.contains(&r["check"]["amount_row"])
        }),
        "unknown check amount row",
    )?;
    Ok(json!({"format":TEMPLATE_FORMAT,"label":label(&v["label"],1,200,strict,false)?,"rows":rows}))
}
pub fn make_template(a: &V) -> Result<V> {
    template(&defaults(a, &[("format", TEMPLATE_FORMAT.into())])?, false)
}
pub fn validate_template(v: &V) -> Result<V> {
    template(v, true)
}
fn sorted(v: &V, max: usize, mut f: impl FnMut(&V) -> Result<V>) -> Result<V> {
    let mut m = BTreeMap::new();
    for (k, v) in map(v, max)? {
        code(&json!(k))?;
        m.insert(k, f(v)?);
    }
    Ok(json!(m))
}
fn section(v: &V, strict: bool) -> Result<V> {
    keys(v, &["section_id", "label", "amounts", "bases", "adjust"])?;
    for k in ["amounts", "bases", "adjust"] {
        map(&v[k], 300)?;
    }
    Ok(json!({
        "section_id": code(&v["section_id"])?,
        "label": label(&v["label"],1,100,strict,false)?,
        "amounts": sorted(&v["amounts"],300,|x|number(x,strict,"nonnegative"))?,
        "bases": sorted(&v["bases"],300,|x|number(x,strict,"nonnegative"))?,
        "adjust": sorted(&v["adjust"],300,|x|number(x,strict,"nonzero"))?
    }))
}
pub fn make_section(a: &V) -> Result<V> {
    let mut v = defaults(a, &[])?;
    for k in ["amounts", "bases", "adjust"] {
        if v[k].is_null() {
            v[k] = json!({});
        }
    }
    section(&v, false)
}
fn rates(v: &V, strict: bool) -> Result<V> {
    sorted(v, 300, |x| {
        let f = fields(x, &["num", "den"], strict)?;
        let n = number(f[0], strict, "nonnegative")?;
        let d = number(f[1], strict, "positive")?;
        require(decimal(&n)? <= decimal(&d)?, "rate exceeds one")?;
        Ok(json!({"num":n,"den":d}))
    })
}
fn context(v: &V, strict: bool) -> Result<V> {
    keys(
        v,
        if v.get("agency").is_some() {
            &["work_class", "grade", "dates", "agency"]
        } else {
            &["work_class", "grade", "dates"]
        },
    )?;
    let dates = sorted(&v["dates"], 16, |x| Ok(day(x)?.into()))?;
    let mut out = json!({
        "work_class": code(&v["work_class"])?,
        "grade": optional(&v["grade"],|x|Ok(code(x)?.into()))?,
        "dates": dates
    });
    if let Some(agency) = v.get("agency") {
        out["agency"] = label(agency, 1, 100, strict, false)?.into();
    }
    Ok(out)
}
fn sheet(v: &V, strict: bool) -> Result<V> {
    keys(v, &["format", "label", "sections", "rates", "context"])?;
    require(v["format"] == SHEET_FORMAT, "invalid sheet format")?;
    let sections = seq(&v["sections"], 20, 1)?;
    map(&v["rates"], 300)?;
    if let Some(d) = v["context"].get("dates") {
        map(d, 16)?;
    }
    let sections = sections
        .iter()
        .map(|x| section(x, true))
        .collect::<Result<Vec<_>>>()?;
    require(
        unique(sections.iter().map(|x| &x["section_id"])),
        "duplicate section ID",
    )?;
    Ok(json!({
        "format": SHEET_FORMAT,
        "label": label(&v["label"],1,200,strict,false)?,
        "sections": sections,
        "rates": rates(&v["rates"],strict)?,
        "context": optional(&v["context"],|x|context(x,strict))?
    }))
}
pub fn make_sheet(a: &V) -> Result<V> {
    let ctx = if a["work_class"].is_null() {
        require(
            ["grade", "dates", "agency"].iter().all(|k| a[k].is_null()),
            "context requires work class",
        )?;
        V::Null
    } else {
        let mut c = json!({
            "work_class": a["work_class"],
            "grade": a["grade"],
            "dates": if a["dates"].is_null(){json!({})}else{a["dates"].clone()}
        });
        if !a["agency"].is_null() {
            c["agency"] = a["agency"].clone();
        }
        c
    };
    sheet(
        &json!({
            "format": SHEET_FORMAT,
            "label": a["label"],
            "sections": a["sections"],
            "rates": a["rates"],
            "context": ctx
        }),
        false,
    )
}
pub fn validate_sheet(v: &V) -> Result<V> {
    sheet(v, true)
}
pub fn canonical(v: &V) -> Result<String> {
    canonical_json(match v["format"].as_str() {
        Some(TEMPLATE_FORMAT) => validate_template(v)?,
        Some(SHEET_FORMAT) => validate_sheet(v)?,
        _ => return Err(crate::Error::invalid("unknown cost record format")),
    })
}
pub fn record_id(v: &V) -> Result<String> {
    Ok(hash(&canonical(v)?))
}
pub(crate) fn ratio(v: &V) -> Result<Fraction> {
    Ok(fraction(&v["num"])? / fraction(&v["den"])?)
}
pub(crate) fn zero() -> Fraction {
    Fraction::from_integer(0.into())
}
pub(crate) fn given(v: &V) -> Result<Fraction> {
    if v.is_null() { Ok(zero()) } else { fraction(v) }
}
pub(crate) fn finding(kind: &str, row: &V, section: &V, detail: &V) -> V {
    json!({"kind":kind,"row_id":row,"section_id":section,"detail":detail})
}
pub(crate) fn fit(template: &V, sheet: &V) -> Result<()> {
    let kinds: BTreeMap<_, _> = array(&template["rows"])?
        .iter()
        .map(|r| (r["row_id"].as_str().unwrap_or_default(), &r["kind"]))
        .collect();
    let rates = map(&sheet["rates"], 300)?;
    require(
        kinds
            .iter()
            .all(|(k, v)| (*v == "RATE") == rates.contains_key(*k))
            && rates.keys().all(|k| kinds.contains_key(k.as_str())),
        "rate rows do not match the template",
    )?;
    for s in array(&sheet["sections"])? {
        for (field, choices) in [
            ("amounts", &["INPUT"][..]),
            ("bases", &["RATE"]),
            ("adjust", &["RATE", "SUM"]),
        ] {
            require(
                map(&s[field], 300)?.keys().all(|k| {
                    kinds
                        .get(k.as_str())
                        .and_then(|v| v.as_str())
                        .is_some_and(|s| choices.contains(&s))
                }),
                "sheet rows do not match the template",
            )?;
        }
    }
    Ok(())
}
fn rounded(v: &Fraction, spec: &V) -> Result<(Fraction, bool)> {
    let mode = string(&spec["mode"])?;
    if mode == "NONE" {
        let scale = num_bigint::BigInt::from(10).pow(12);
        let x = v * &scale;
        return Ok((
            Fraction::new(integral(&x, "HALF_UP"), scale),
            !x.is_integer(),
        ));
    }
    let q = fraction(&spec["quantum"])?;
    Ok((Fraction::from_integer(integral(&(v / &q), mode)) * q, false))
}
pub fn compute(template: &V, sheet: &V, pack: &V) -> Result<V> {
    let template = validate_template(template)?;
    let sheet = validate_sheet(sheet)?;
    let pack = optional(pack, crate::rule_pack::validate_pack)?;
    require(
        pack.is_null() || !sheet["context"].is_null(),
        "regulation checks require work context",
    )?;
    fit(&template, &sheet)?;
    let mut calculated: BTreeMap<&str, Vec<Fraction>> = BTreeMap::new();
    let mut totals = BTreeMap::new();
    let mut rows = Vec::new();
    let mut findings = Vec::new();
    for row in array(&template["rows"])? {
        let id = string(&row["row_id"])?;
        let kind = string(&row["kind"])?;
        let rate = &sheet["rates"][id];
        let terms = array(&row["terms"])?
            .iter()
            .map(|t| Ok((&calculated[string(&t["row"])?], ratio(t)?)))
            .collect::<Result<Vec<_>>>()?;
        let mul = if kind == "RATE" { ratio(rate)? } else { zero() };
        let mut amounts = Vec::new();
        let mut cells = Vec::new();
        for (i, s) in array(&sheet["sections"])?.iter().enumerate() {
            let sid = &s["section_id"];
            let mut cell = json!({
                "section_id": sid,
                "amount": null,
                "raw": null,
                "basis": null,
                "base": null,
                "adjust": null,
                "given": null
            });
            let result = if kind == "INPUT" {
                cell["given"] = json!(s["amounts"].get(id).is_some());
                given(&s["amounts"][id])?
            } else {
                let sum: Fraction = terms.iter().map(|(v, t)| &v[i] * t).sum();
                let adjust = given(&s["adjust"][id])?;
                cell["adjust"] = amount(&adjust)?.into();
                let raw = if kind == "RATE" {
                    let base = given(&s["bases"][id])?;
                    cell["basis"] = sum.to_string().into();
                    cell["base"] = amount(&base)?.into();
                    sum * &mul + base
                } else {
                    sum
                };
                cell["raw"] = raw.to_string().into();
                let (rounded, cut) = rounded(&raw, &row["rounding"])?;
                let result = rounded + adjust;
                if result < zero() {
                    findings.push(finding(
                        "NEGATIVE",
                        &row["row_id"],
                        sid,
                        &amount(&result)?.into(),
                    ));
                }
                if s["adjust"].get(id).is_some() {
                    findings.push(finding("ADJUSTED", &row["row_id"], sid, &cell["adjust"]));
                }
                if cut {
                    findings.push(finding("PRECISION_CUT", &row["row_id"], sid, &cell["raw"]));
                }
                result
            };
            cell["amount"] = amount(&result)?.into();
            amounts.push(result);
            cells.push(cell);
        }
        let total: Fraction = amounts.iter().sum();
        let text = amount(&total)?;
        totals.insert(id, total);
        calculated.insert(id, amounts);
        rows.push(json!({
            "row_id": id,
            "label": row["label"],
            "kind": kind,
            "terms": row["terms"],
            "rounding": row["rounding"],
            "check": row["check"],
            "rate": rate,
            "cells": cells,
            "total": text
        }));
    }
    let checks = if pack.is_null() {
        V::Null
    } else {
        regulations(&pack, &template, &sheet, &totals, &mut findings)?
    };
    Ok(json!({
        "format": "parts-cost-statement-1",
        "template_id": record_id(&template)?,
        "sheet_id": record_id(&sheet)?,
        "pack_id": optional(&pack,|x|Ok(crate::rule_pack::pack_id(x)?.into()))?,
        "label": sheet["label"],
        "sections": array(&sheet["sections"])?.iter().map(|s|json!({"section_id":s["section_id"],"label":s["label"]})).collect::<Vec<_>>(),
        "rows": rows,
        "checks": checks,
        "findings": findings
    }))
}
fn regulations(
    p: &V,
    t: &V,
    s: &V,
    totals: &BTreeMap<&str, Fraction>,
    findings: &mut Vec<V>,
) -> Result<V> {
    let ctx = &s["context"];
    let chosen = &ctx["agency"];
    let mut checks = Vec::new();
    if !chosen.is_null()
        && !array(&p["rates"])?
            .iter()
            .any(|r| r["layer"] == "AGENCY" && &r["agency"] == chosen)
    {
        findings.push(finding("AGENCY_UNKNOWN", &V::Null, &V::Null, chosen));
    }
    for row in array(&t["rows"])? {
        let check = &row["check"];
        if row["kind"] != "RATE" || check.is_null() {
            continue;
        }
        let id = &row["row_id"];
        let key = string(id)?;
        let mut amounts = V::Null;
        if let Some(k) = check["amount_row"].as_str() {
            if totals[k] < zero() {
                checks.push(json!({"row_id":id,"result":null}));
                findings.push(finding(
                    "CHECK_SKIPPED",
                    id,
                    &V::Null,
                    &json!("NEGATIVE_AMOUNT"),
                ));
                continue;
            }
            amounts = json!({(string(&check["amount_kind"])?):amount(&totals[k])?});
        }
        let rate = &s["rates"][key];
        let r = crate::rule_pack::classify(
            p,
            &json!({
                "kind": check["kind"],
                "value_num": rate["num"],
                "value_den": rate["den"],
                "work_class": ctx["work_class"],
                "grade": ctx["grade"],
                "dates": ctx["dates"],
                "amounts": amounts
            }),
        )?;
        let law = &r["law"];
        let mut add = |kind: &str, detail: &V| findings.push(finding(kind, id, &V::Null, detail));
        let rate_text = |v: &V| {
            json!(format!(
                "{}/{}",
                v["value_num"].as_str().unwrap_or_default(),
                v["value_den"].as_str().unwrap_or_default()
            ))
        };
        if law["status"] != "FOUND" {
            add("LAW_NOT_FOUND", &law["status"]);
        } else {
            match law["verdict"].as_str() {
                Some("OVER_CAP" | "UNDER_FLOOR") => add(string(&law["verdict"])?, &rate_text(law)),
                Some("DIFFERENT") => add("LAW_DIFFERENT", &rate_text(law)),
                Some("ITEMIZED") => add("LAW_ITEMIZED", &law["rate_id"]),
                _ => (),
            }
            if law["role"] == "RATE" {
                let mut sum = zero();
                for section in array(&s["sections"])? {
                    sum += given(&section["bases"][key])?;
                }
                if sum != given(&law["base_amount"])? {
                    add(
                        "LAW_BASE_DIFFERENT",
                        &json!(law["base_amount"].as_str().unwrap_or("0")),
                    );
                }
            }
        }
        if let Some(a) = array(&r["agencies"])?
            .iter()
            .find(|a| &a["agency"] == chosen)
        {
            if a["status"] != "FOUND" {
                add("AGENCY_NOT_FOUND", &a["status"])
            } else if a["equal"].is_null() {
                add("AGENCY_ITEMIZED", &a["rate_id"])
            } else if a["equal"] == false {
                add("AGENCY_DIFFERENT", &rate_text(a))
            }
        }
        checks.push(json!({"row_id":id,"result":r}));
    }
    Ok(V::Array(checks))
}
