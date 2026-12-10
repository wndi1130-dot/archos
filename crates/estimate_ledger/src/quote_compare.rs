//! 협력업체의 요청·견적을 검증하고 공통 범위의 합계로 순위를 계산한다.
use crate::cost_common::*;
use crate::{
    Error, Result, V, array, canonical_json, choice, defaults, digest_id, ensure, hash, identifier,
    keys, label, ledger, money, require, string,
};
use num_bigint::BigInt;
use pydecimal::Decimal;
use serde_json::json;
use std::collections::{HashMap, HashSet};
pub const REQUEST_FORMAT: &str = "parts-quote-request-1";
pub const QUOTE_FORMAT: &str = "parts-quote-1";
fn ids(v: &V, max: usize) -> Result<Vec<&str>> {
    let items = seq(v, max, 1)?;
    let list = items
        .iter()
        .map(|x| identifier(x, 64))
        .collect::<Result<Vec<_>>>()?;
    require(unique(items.iter()), "duplicate identifier")?;
    Ok(list)
}
fn notes(v: &V, max: usize, strict: bool) -> Result<Vec<String>> {
    seq(v, 100, 0)?
        .iter()
        .map(|x| label(x, 1, max, strict, false))
        .collect()
}
fn date(v: &V) -> Result<V> {
    optional(v, |x| Ok(day(x)?.into()))
}
fn request_line(v: &V) -> Result<V> {
    keys(v, &["line_key", "path", "name", "spec", "unit", "quantity"])?;
    let id = identifier(&v["line_key"], 64)?;
    let path = array(&v["path"])?;
    require(path.len() <= 8, "invalid path list")?;
    Ok(json!({
        "line_key": id,
        "path": path.iter().map(|x|label(x,1,200,true,false)).collect::<Result<Vec<_>>>()?,
        "name": label(&v["name"],1,200,true,true)?,
        "spec": label(&v["spec"],0,200,true,true)?,
        "unit": label(&v["unit"],0,20,true,false)?,
        "quantity": num(&v["quantity"],true)?
    }))
}
pub fn validate_request(v: &V) -> Result<V> {
    keys(
        v,
        &[
            "format",
            "project",
            "snapshot_id",
            "label",
            "policy",
            "due_on",
            "bidders",
            "checklist",
            "lines",
        ],
    )?;
    require(v["format"] == REQUEST_FORMAT, "invalid request format")?;
    let project = identifier(&v["project"], 128)?;
    let sid = digest_id(&v["snapshot_id"])?;
    let name = label(&v["label"], 1, 200, true, false)?;
    let policy =
        money::policy(&v["policy"]).map_err(|_| Error::invalid("invalid monetary policy"))?;
    let due = date(&v["due_on"])?;
    let bidders = ids(&v["bidders"], 50)?;
    require(bidders.is_sorted(), "bidders must be sorted")?;
    let checklist = notes(&v["checklist"], 200, true)?;
    let lines = seq(&v["lines"], ledger::MAX_LINES, 1)?
        .iter()
        .map(request_line)
        .collect::<Result<Vec<_>>>()?;
    require(
        unique(lines.iter().map(|r| &r["line_key"])),
        "duplicate line key",
    )?;
    Ok(json!({
        "format": REQUEST_FORMAT,
        "project": project,
        "snapshot_id": sid,
        "label": name,
        "policy": policy,
        "due_on": due,
        "bidders": bidders,
        "checklist": checklist,
        "lines": lines
    }))
}
pub fn make_request(a: &V) -> Result<V> {
    let snap = ledger::validate_snapshot(&a["snapshot"])?;
    let name = label(&a["label"], 1, 200, false, false)?;
    let selected = ids(&a["line_keys"], ledger::MAX_LINES)?;
    let all = array(&snap["lines"])?;
    let indexed = ledger::indexed(all, "line_key")?;
    for k in &selected {
        let line = indexed
            .get(k)
            .ok_or(Error::new("NOT_FOUND", "request line not found"))?;
        require(
            line.get("ratio").is_none(),
            "ratio line cannot be requested",
        )?;
    }
    let mut bidders = ids(&a["bidders"], 50)?;
    bidders.sort_unstable();
    let checklist = notes(a.get("checklist").unwrap_or(&json!([])), 200, false)?;
    let due = date(&a["due_on"])?;
    let chosen: HashSet<_> = selected.into_iter().collect();
    let lines = all
        .iter()
        .filter(|x| chosen.contains(x["line_key"].as_str().unwrap_or_default()))
        .map(|x| {
            json!({
                "line_key": x["line_key"],
                "path": x["path"],
                "name": x["name"],
                "spec": x["spec"],
                "unit": x["unit"],
                "quantity": x["quantity"]
            })
        })
        .collect::<Vec<_>>();
    validate_request(&json!({
        "format": REQUEST_FORMAT,
        "project": snap["project"],
        "snapshot_id": ledger::record_id(&snap)?,
        "label": name,
        "policy": snap["policy"],
        "due_on": due,
        "bidders": bidders,
        "checklist": checklist,
        "lines": lines
    }))
}
fn price(v: &V, strict: bool) -> Result<V> {
    keys(v, &money::AMOUNTS)?;
    let mut out = json!({});
    for k in money::AMOUNTS {
        out[k] = optional(&v[k], |x| Ok(num(x, strict)?.into()))?;
    }
    require(
        money::COMPONENTS
            .iter()
            .all(|k| v[k].is_null() != v["total"].is_null()),
        "invalid unit price shape",
    )?;
    Ok(out)
}
fn extras(v: &V, strict: bool) -> Result<Vec<V>> {
    seq(v, 500, 0)?
        .iter()
        .map(|x| {
            keys(
                x,
                &["name", "spec", "unit", "quantity", "unit_price", "note"],
            )?;
            Ok(json!({
                "name": label(&x["name"],1,200,strict,true)?,
                "spec": label(&x["spec"],0,200,strict,true)?,
                "unit": label(&x["unit"],0,20,strict,false)?,
                "quantity": optional(&x["quantity"],|v|Ok(num(v,strict)?.into()))?,
                "unit_price": price(&x["unit_price"],strict)?,
                "note": label(&x["note"],0,1000,strict,true)?
            }))
        })
        .collect()
}
fn quote_header(v: &V, strict: bool, request_id: &str) -> Result<V> {
    let bidder = identifier(&v["bidder"], 64)?;
    let received = day(&v["received_on"])?;
    let until = date(&v["valid_until"])?;
    require(
        until.as_str().is_none_or(|s| s >= received),
        "valid-until precedes receipt",
    )?;
    let overhead = choice(&v["overhead_profit"], &["INCLUDED", "EXCLUDED", "UNKNOWN"])?;
    Ok(json!({
        "format": QUOTE_FORMAT,
        "request_id": request_id,
        "bidder": bidder,
        "received_on": received,
        "valid_until": until,
        "overhead_profit": overhead,
        "inclusions": notes(&v["inclusions"],500,strict)?,
        "exclusions": notes(&v["exclusions"],500,strict)?,
        "assumptions": notes(&v["assumptions"],500,strict)?
    }))
}
pub fn validate_quote(v: &V) -> Result<V> {
    keys(
        v,
        &[
            "format",
            "request_id",
            "bidder",
            "received_on",
            "valid_until",
            "overhead_profit",
            "inclusions",
            "exclusions",
            "assumptions",
            "prices",
            "extras",
        ],
    )?;
    require(v["format"] == QUOTE_FORMAT, "invalid quote format")?;
    let mut out = quote_header(v, true, digest_id(&v["request_id"])?)?;
    let mut prices = Vec::new();
    for x in seq(&v["prices"], ledger::MAX_LINES, 1)? {
        keys(x, &["line_key", "status", "unit_price"])?;
        let key = identifier(&x["line_key"], 64)?;
        let status = choice(&x["status"], &["PRICED", "EXCLUDED", "NO_BID"])?;
        let p = if status == "PRICED" {
            price(&x["unit_price"], true)?
        } else {
            require(
                x["unit_price"].is_null(),
                "only a priced line carries a unit price",
            )?;
            V::Null
        };
        prices.push(json!({"line_key":key,"status":status,"unit_price":p}));
    }
    require(
        unique(prices.iter().map(|x| &x["line_key"])),
        "duplicate price line",
    )?;
    out["prices"] = V::Array(prices);
    out["extras"] = V::Array(extras(&v["extras"], true)?);
    Ok(out)
}
pub fn make_quote(a: &V) -> Result<V> {
    let req = validate_request(&a["request"])?;
    let v = defaults(
        a,
        &[
            ("overhead_profit", "UNKNOWN".into()),
            ("inclusions", json!([])),
            ("exclusions", json!([])),
            ("assumptions", json!([])),
            ("extras", json!([])),
        ],
    )?;
    let mut out = quote_header(&v, false, &record_id(&req)?)?;
    let rows = array(&req["lines"])?;
    let prices = map(&v["prices"], rows.len())?;
    for k in prices.keys() {
        identifier(&json!(k), 64)?;
    }
    let known = ledger::indexed(rows, "line_key")?;
    ensure(
        prices.keys().all(|k| known.contains_key(k.as_str())),
        "NOT_FOUND",
        "price line not found",
    )?;
    let mut items = Vec::new();
    for x in rows {
        let key = string(&x["line_key"])?;
        let (status, p) = match prices.get(key) {
            None => ("NO_BID", V::Null),
            Some(v) if v.is_string() => (choice(v, &["EXCLUDED", "NO_BID"])?, V::Null),
            Some(v) => ("PRICED", price(v, false)?),
        };
        items.push(json!({"line_key":key,"status":status,"unit_price":p}));
    }
    out["prices"] = V::Array(items);
    out["extras"] = V::Array(extras(&v["extras"], false)?);
    validate_quote(&out)
}
pub fn canonical(v: &V) -> Result<String> {
    canonical_json(match v["format"].as_str() {
        Some(REQUEST_FORMAT) => validate_request(v)?,
        Some(QUOTE_FORMAT) => validate_quote(v)?,
        _ => return Err(Error::invalid("unknown record format")),
    })
}
pub fn record_id(v: &V) -> Result<String> {
    Ok(hash(&canonical(v)?))
}
fn computed(q: &V, p: &V, policy: &V, unit: &V) -> Result<Decimal> {
    let parts = if p["total"].is_null() {
        json!({"material":p["material"],"labor":p["labor"],"expense":p["expense"]})
    } else {
        json!({"material":p["total"],"labor":"0","expense":"0"})
    };
    let percent = pytext::strip(&pytext::nfkc(string(unit)?)) == "%";
    money::line_decimals(&decimal(q)?, &parts, policy, percent)
        .map_err(|_| Error::new("LIMIT", "line amount exceeds supported precision"))?[3]
        .clone()
        .ok_or(Error::invalid("line amount is unknown"))
}
fn sum<'a>(mut values: impl Iterator<Item = &'a Decimal>) -> Result<Decimal> {
    values.try_fold(Decimal::zero(), |s, x| {
        money::context(true)
            .add(&s, x)
            .map_err(|_| Error::new("LIMIT", "amounts exceed supported precision"))
    })
}
fn percentage(over: &Decimal, lowest: &Decimal) -> Result<V> {
    if lowest <= &Decimal::zero() {
        return Ok(V::Null);
    }
    let f = fraction(&money::text(over).into())? * BigInt::from(100)
        / fraction(&money::text(lowest).into())?;
    if f.numer() == &BigInt::ZERO {
        return Ok("0".into());
    }
    // 파이썬 나눗셈 문맥의 유효 숫자 60자리에서 HALF_EVEN, 백분율 둘째 자리에서 HALF_UP.
    let mut e = f.numer().to_string().len() as i32 - f.denom().to_string().len() as i32;
    let ten = BigInt::from(10);
    let power = |e: i32| {
        if e >= 0 {
            Fraction::from_integer(ten.pow(e as u32))
        } else {
            Fraction::new(1.into(), ten.pow((-e) as u32))
        }
    };
    if f < power(e) {
        e -= 1;
    }
    let step = power(e - 59);
    let n = f / &step;
    let mut rounded = n.to_integer();
    let rem = n.numer() % n.denom() * 2;
    if rem > *n.denom() || rem == *n.denom() && &rounded % 2 != BigInt::ZERO {
        rounded += 1;
    }
    let cents = integral(&(step * rounded * BigInt::from(100)), "HALF_UP");
    ensure(
        cents.to_string().len() <= 60,
        "LIMIT",
        "percentage exceeds supported precision",
    )?;
    Ok(scaled(cents, 2).into())
}
fn finding(kind: &str, bidder: &V, target: &V) -> V {
    json!({"kind":kind,"bidder":bidder,"target":target})
}
fn path_gaps(rows: &[V], quotes: &[V], amounts: &[Vec<Option<Decimal>>]) -> Result<Vec<V>> {
    let mut seen = HashMap::new();
    let mut groups: Vec<(&[V], usize, u64)> = Vec::new();
    for (i, r) in rows.iter().enumerate() {
        let mask = amounts
            .iter()
            .enumerate()
            .fold(0, |m, (j, a)| m | ((a[i].is_some() as u64) << j));
        let path = array(&r["path"])?;
        for d in 1..=path.len() {
            let p = &path[..d];
            let pos = *seen.entry(p).or_insert_with(|| {
                groups.push((p, 0, 0));
                groups.len() - 1
            });
            groups[pos].1 += 1;
            groups[pos].2 |= mask;
        }
    }
    let mut out = Vec::new();
    for (j, q) in quotes.iter().enumerate() {
        let mut gaps = HashSet::new();
        for &(p, count, mask) in &groups {
            if count >= 2
                && mask != 0
                && mask & (1 << j) == 0
                && !(1..p.len()).any(|n| gaps.contains(&p[..n]))
            {
                out.push(finding("PATH_GAP", &q["bidder"], &json!(p)));
                gaps.insert(p);
            }
        }
    }
    Ok(out)
}
pub fn compare(a: &V) -> Result<V> {
    let req = validate_request(&a["request"])?;
    let input = seq(&a["quotes"], 50, 0)?;
    let rid = record_id(&req)?;
    let rows = array(&req["lines"])?;
    let mut quotes = Vec::new();
    for q in input {
        let q = validate_quote(q)?;
        require(q["request_id"] == rid, "quote request mismatch")?;
        require(
            array(&q["prices"])?
                .iter()
                .map(|r| &r["line_key"])
                .eq(rows.iter().map(|r| &r["line_key"])),
            "quote line order mismatch",
        )?;
        quotes.push(q);
    }
    require(
        unique(quotes.iter().map(|q| &q["bidder"])),
        "duplicate quote bidder",
    )?;
    let as_of = day(&a["as_of"])?;
    let min = a
        .get("min_quotes")
        .unwrap_or(&json!(3))
        .as_u64()
        .filter(|n| (1..=50).contains(n))
        .ok_or(Error::invalid("invalid minimum quote count"))?;
    let spread_text = num(a.get("spread_ratio").unwrap_or(&json!("2")), true)?;
    let spread = decimal(&json!(spread_text))?;
    require(
        spread > Decimal::from_u64(1) && spread <= Decimal::from_u64(100),
        "invalid spread ratio",
    )?;
    quotes.sort_by(|a, b| a["bidder"].as_str().cmp(&b["bidder"].as_str()));
    let policy = &req["policy"];
    let mut amounts = Vec::new();
    for q in &quotes {
        let mut vals = Vec::new();
        for (r, p) in rows.iter().zip(array(&q["prices"])?) {
            vals.push(if p["status"] == "PRICED" {
                Some(computed(
                    &r["quantity"],
                    &p["unit_price"],
                    policy,
                    &r["unit"],
                )?)
            } else {
                None
            });
        }
        amounts.push(vals);
    }
    let mut lines = Vec::new();
    for (i, r) in rows.iter().enumerate() {
        let values = amounts
            .iter()
            .filter_map(|a| a[i].as_ref())
            .collect::<Vec<_>>();
        let state = match values.len() {
            0 => "NONE",
            n if n == quotes.len() => "ALL",
            1 => "ONE",
            _ => "SOME",
        };
        let cells = quotes
            .iter()
            .enumerate()
            .map(|(j, q)| {
                json!({
                    "bidder": q["bidder"],
                    "status": q["prices"][i]["status"],
                    "amount": amounts[j][i].as_ref().map(money::text)
                })
            })
            .collect::<Vec<_>>();
        lines.push(json!({
            "line_key": r["line_key"],
            "state": state,
            "cells": cells,
            "low": values.iter().min().map(|d|money::text(d)),
            "high": values.iter().max().map(|d|money::text(d))
        }));
    }
    let mut summaries = Vec::new();
    let mut common = Vec::new();
    let bidders = array(&req["bidders"])?;
    for (j, q) in quotes.iter().enumerate() {
        let all = sum(amounts[j].iter().flatten())?;
        let total = sum(amounts[j]
            .iter()
            .enumerate()
            .filter(|(i, _)| lines[*i]["state"] == "ALL")
            .filter_map(|(_, v)| v.as_ref()))?;
        let mut extra = Vec::new();
        for x in array(&q["extras"])? {
            if !x["quantity"].is_null() {
                extra.push(computed(
                    &x["quantity"],
                    &x["unit_price"],
                    policy,
                    &x["unit"],
                )?);
            }
        }
        let prices = array(&q["prices"])?;
        let count = |state: &str| prices.iter().filter(|p| p["status"] == state).count();
        let extras = array(&q["extras"])?.len();
        summaries.push(json!({
            "bidder": q["bidder"],
            "requested": bidders.contains(&q["bidder"]),
            "quote_id": record_id(q)?,
            "received_on": q["received_on"],
            "valid_until": q["valid_until"],
            "overhead_profit": q["overhead_profit"],
            "priced": count("PRICED"),
            "excluded": count("EXCLUDED"),
            "no_bid": count("NO_BID"),
            "priced_total": money::text(&all),
            "common_total": money::text(&total),
            "rank": 0,
            "over_low": "0",
            "over_low_pct": null,
            "extras": extras,
            "extras_total": money::text(&sum(extra.iter())?),
            "rate_only": extras-extra.len()
        }));
        common.push(total);
    }
    if let Some(low) = common.iter().min() {
        for (s, t) in summaries.iter_mut().zip(&common) {
            let over = money::context(true).sub(t, low).map_err(|_| {
                Error::new("LIMIT", "amount difference exceeds supported precision")
            })?;
            s["rank"] = json!(1 + common.iter().filter(|x| *x < t).count());
            s["over_low"] = money::text(&over).into();
            s["over_low_pct"] = percentage(&over, low)?;
        }
    }
    let mut findings = Vec::new();
    for b in bidders {
        if !quotes.iter().any(|q| &q["bidder"] == b) {
            findings.push(finding("NOT_RECEIVED", b, &V::Null));
        }
    }
    if quotes.len() < (min as usize) {
        findings.push(finding(
            "FEW_QUOTES",
            &V::Null,
            &quotes.len().to_string().into(),
        ));
    }
    for q in &quotes {
        if q["valid_until"].as_str().is_some_and(|s| s < as_of) {
            findings.push(finding("EXPIRED", &q["bidder"], &q["valid_until"]));
        }
    }
    if quotes
        .iter()
        .map(|q| &q["overhead_profit"])
        .collect::<HashSet<_>>()
        .len()
        >= 2
    {
        findings.push(finding("OVERHEAD_MIXED", &V::Null, &V::Null));
    }
    if !quotes.is_empty() {
        for l in &lines {
            if l["state"] == "NONE" {
                findings.push(finding("NO_PRICE", &V::Null, &l["line_key"]));
            }
        }
        for l in &lines {
            if l["state"] == "ONE"
                && let Some(c) = array(&l["cells"])?.iter().find(|c| c["status"] == "PRICED")
            {
                findings.push(finding("ONE_PRICE", &c["bidder"], &l["line_key"]));
            }
        }
    }
    for l in &lines {
        if !l["low"].is_null() {
            let low = decimal(&l["low"])?;
            if low > Decimal::zero()
                && decimal(&l["high"])?
                    >= money::context(true).mul(&low, &spread).map_err(|_| {
                        Error::new("LIMIT", "spread comparison exceeds supported precision")
                    })?
            {
                findings.push(finding("WIDE_SPREAD", &V::Null, &l["line_key"]));
            }
        }
    }
    findings.extend(path_gaps(rows, &quotes, &amounts)?);
    Ok(json!({
        "format": "parts-quote-compare-1",
        "project": req["project"],
        "request_id": rid,
        "as_of": as_of,
        "min_quotes": min,
        "spread_ratio": spread_text,
        "quotes": summaries,
        "lines": lines,
        "findings": findings
    }))
}
