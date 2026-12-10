//! 시행 기간, 금액 구간, 기관별 요율을 검증하고 근거 조항을 찾는다.
use crate::cost_common::*;
use crate::{
    Result, V, canonical_json, choice, defaults, hash, identifier, keys, label, require, string,
};
use serde_json::json;
use std::collections::{HashMap, HashSet};

pub const FORMAT: &str = "parts-rule-pack-1";
const STATUSES: &[&str] = &["VERIFIED", "PARTIAL", "UNVERIFIED"];
fn period(v: &V) -> Result<()> {
    let start = day(&v["effective_from"])?;
    if !v["effective_to"].is_null() {
        require(day(&v["effective_to"])? > start, "invalid half-open period")?;
    }
    Ok(())
}
fn url(v: &V, strict: bool) -> Result<String> {
    let s = label(v, 0, 500, strict, false)?;
    require(
        s.is_empty()
            || s.strip_prefix("http://")
                .or_else(|| s.strip_prefix("https://"))
                .is_some_and(|tail| !tail.is_empty() && !s.chars().any(pytext::is_space)),
        "invalid URL",
    )?;
    Ok(s)
}
fn article(v: &V, strict: bool) -> Result<V> {
    keys(
        v,
        &[
            "article_id",
            "clause",
            "law",
            "ref",
            "title",
            "effective_from",
            "effective_to",
            "source",
            "url",
            "status",
            "note",
        ],
    )?;
    period(v)?;
    Ok(json!({
        "article_id": identifier(&v["article_id"],64)?,
        "clause": named(&v["clause"],true)?,
        "law": label(&v["law"],1,200,strict,false)?,
        "ref": label(&v["ref"],0,100,strict,false)?,
        "title": label(&v["title"],0,200,strict,false)?,
        "effective_from": v["effective_from"],
        "effective_to": v["effective_to"],
        "source": label(&v["source"],1,200,strict,false)?,
        "url": url(&v["url"],strict)?,
        "status": choice(&v["status"],STATUSES)?,
        "note": label(&v["note"],0,1000,strict,true)?
    }))
}
pub fn make_article(a: &V) -> Result<V> {
    article(
        &defaults(
            a,
            &[
                ("ref", "".into()),
                ("title", "".into()),
                ("url", "".into()),
                ("note", "".into()),
                ("effective_to", V::Null),
            ],
        )?,
        false,
    )
}
fn wildcard(v: &V) -> Result<&str> {
    if v == "*" { Ok("*") } else { code(v) }
}
fn nonnegative(v: &V, strict: bool) -> Result<V> {
    let n = num(v, strict)?;
    require(!n.starts_with('-'), "invalid decimal number")?;
    Ok(n.into())
}
fn ratio(n: &V, d: &V, strict: bool) -> Result<(V, V)> {
    let n = nonnegative(n, strict)?;
    let d: V = num(d, strict)?.into();
    require(d != "0" && decimal(&n)? <= decimal(&d)?, "invalid rate")?;
    Ok((n, d))
}
fn band(v: &V, strict: bool) -> Result<V> {
    keys(
        v,
        &[
            "work_class",
            "grade",
            "amount_kind",
            "lower",
            "upper",
            "value_num",
            "value_den",
            "base_amount",
        ],
    )?;
    let kind = wildcard(&v["amount_kind"])?;
    let lower = &v["lower"];
    let upper = &v["upper"];
    require(
        if kind == "*" {
            lower.is_null() && upper.is_null()
        } else {
            !lower.is_null()
        },
        "invalid amount bounds",
    )?;
    let lower = optional(lower, |x| nonnegative(x, strict))?;
    let upper = optional(upper, |x| nonnegative(x, strict))?;
    require(
        upper.is_null() || decimal(&lower)? < decimal(&upper)?,
        "invalid amount interval",
    )?;
    let (n, d) = ratio(&v["value_num"], &v["value_den"], strict)?;
    Ok(json!({
        "work_class": wildcard(&v["work_class"])?,
        "grade": wildcard(&v["grade"])?,
        "amount_kind": kind,
        "lower": lower,
        "upper": upper,
        "value_num": n,
        "value_den": d,
        "base_amount": optional(&v["base_amount"],|x|nonnegative(x,strict))?
    }))
}
pub fn make_band(a: &V) -> Result<V> {
    band(
        &defaults(
            a,
            &[
                ("value_den", "1".into()),
                ("work_class", "*".into()),
                ("grade", "*".into()),
                ("amount_kind", "*".into()),
                ("lower", V::Null),
                ("upper", V::Null),
                ("base_amount", V::Null),
            ],
        )?,
        false,
    )
}
fn codes(v: &V, max: usize, min: usize, clause: bool) -> Result<&V> {
    let items = seq(v, max, min)?;
    for x in items {
        named(x, clause)?;
    }
    require(unique(items.iter()), "duplicate codes")?;
    Ok(v)
}
fn overlaps(a: &V, b: &V) -> Result<bool> {
    if ["work_class", "grade"]
        .iter()
        .any(|k| a[k] != "*" && b[k] != "*" && a[k] != b[k])
    {
        return Ok(false);
    }
    require(
        a["amount_kind"] == b["amount_kind"],
        "matching bands require one amount kind",
    )?;
    Ok(a["amount_kind"] == "*"
        || ((a["upper"].is_null() || decimal(&a["upper"])? > decimal(&b["lower"])?)
            && (b["upper"].is_null() || decimal(&b["upper"])? > decimal(&a["lower"])?)))
}
fn rate(v: &V, strict: bool) -> Result<V> {
    keys(
        v,
        &[
            "rate_id",
            "kind",
            "layer",
            "agency",
            "role",
            "basis",
            "bands",
            "date_kinds",
            "effective_from",
            "effective_to",
            "articles",
            "settlement",
            "source",
            "url",
            "status",
            "note",
        ],
    )?;
    for (k, n) in [
        ("basis", 8),
        ("date_kinds", 4),
        ("articles", 16),
        ("bands", 32),
    ] {
        seq(&v[k], n, 0)?;
    }
    let role = choice(&v["role"], &["RATE", "CAP", "FLOOR", "ITEMIZED"])?;
    let layer = choice(&v["layer"], &["LAW", "AGENCY"])?;
    let agency = agency(&v["agency"], layer, strict)?;
    period(v)?;
    let basis = codes(&v["basis"], 8, 0, false)?;
    let dates = codes(&v["date_kinds"], 4, 1, false)?;
    let articles = codes(&v["articles"], 16, 0, true)?;
    let bands = seq(&v["bands"], 32, 0)?
        .iter()
        .map(|x| band(x, true))
        .collect::<Result<Vec<_>>>()?;
    let empty = basis
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .is_empty();
    require(
        if role == "ITEMIZED" {
            empty && bands.is_empty()
        } else {
            !empty && !bands.is_empty()
        },
        "invalid rate basis or bands",
    )?;
    require(
        role == "RATE" || bands.iter().all(|b| b["base_amount"].is_null()),
        "base amount permitted for RATE only",
    )?;
    for (i, a) in bands.iter().enumerate() {
        for b in &bands[i + 1..] {
            require(!overlaps(a, b)?, "bands overlap")?;
        }
    }
    let settle = optional(&v["settlement"], |x| Ok(named(x, true)?.into()))?;
    Ok(json!({
        "rate_id": identifier(&v["rate_id"],64)?,
        "kind": code(&v["kind"])?,
        "layer": layer,
        "agency": agency,
        "role": role,
        "basis": basis,
        "bands": bands,
        "date_kinds": dates,
        "effective_from": v["effective_from"],
        "effective_to": v["effective_to"],
        "articles": articles,
        "settlement": settle,
        "source": label(&v["source"],1,200,strict,false)?,
        "url": url(&v["url"],strict)?,
        "status": choice(&v["status"],STATUSES)?,
        "note": label(&v["note"],0,1000,strict,true)?
    }))
}
fn agency(v: &V, layer: &str, strict: bool) -> Result<String> {
    let (min, max) = if layer == "LAW" { (0, 0) } else { (1, 100) };
    label(v, min, max, strict, false)
}
pub fn make_rate(a: &V) -> Result<V> {
    rate(
        &defaults(
            a,
            &[
                ("agency", "".into()),
                ("bands", json!([])),
                ("effective_to", V::Null),
                ("articles", json!([])),
                ("settlement", V::Null),
                ("url", "".into()),
                ("note", "".into()),
            ],
        )?,
        false,
    )
}
type RateKey<'a> = (&'a str, &'a str, &'a str);
struct Index<'a> {
    articles: HashMap<&'a str, Vec<&'a V>>,
    rates: HashMap<RateKey<'a>, Vec<&'a V>>,
}
impl<'a> Index<'a> {
    fn new(articles: &'a [V], rates: &'a [V]) -> Self {
        let mut i = Self {
            articles: HashMap::new(),
            rates: HashMap::new(),
        };
        for r in articles {
            i.articles
                .entry(r["clause"].as_str().unwrap_or_default())
                .or_default()
                .push(r);
        }
        for r in rates {
            i.rates.entry(rate_key(r)).or_default().push(r);
        }
        for rows in i.articles.values_mut().chain(i.rates.values_mut()) {
            rows.sort_by_key(|r| r["effective_from"].as_str());
        }
        i
    }
    fn of(v: &'a V) -> Self {
        Self::new(
            v["articles"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default(),
            v["rates"].as_array().map(Vec::as_slice).unwrap_or_default(),
        )
    }
    fn article(&self, c: &V, date: &str) -> V {
        self.articles
            .get(c.as_str().unwrap_or_default())
            .and_then(|rows| active(rows, date))
            .cloned()
            .unwrap_or(V::Null)
    }
}
fn rate_key(r: &V) -> RateKey<'_> {
    (
        r["layer"].as_str().unwrap_or_default(),
        r["agency"].as_str().unwrap_or_default(),
        r["kind"].as_str().unwrap_or_default(),
    )
}
fn active<'a>(rows: &[&'a V], date: &str) -> Option<&'a V> {
    let n = rows.partition_point(|r| r["effective_from"].as_str().unwrap_or_default() <= date);
    let row = *rows.get(n.checked_sub(1)?)?;
    row["effective_to"]
        .as_str()
        .is_none_or(|end| date < end)
        .then_some(row)
}
fn pack(v: &V, strict: bool) -> Result<V> {
    keys(v, &["format", "label", "issued", "articles", "rates"])?;
    require(v["format"] == FORMAT, "invalid pack format")?;
    let a = seq(&v["articles"], 2000, 0)?;
    let r = seq(&v["rates"], 5000, 0)?;
    let a = a
        .iter()
        .map(|x| article(x, true))
        .collect::<Result<Vec<_>>>()?;
    let r = r
        .iter()
        .map(|x| rate(x, true))
        .collect::<Result<Vec<_>>>()?;
    require(
        unique(a.iter().map(|x| &x["article_id"])) && unique(r.iter().map(|x| &x["rate_id"])),
        "duplicate ID",
    )?;
    let index = Index::new(&a, &r);
    for versions in index.articles.values().chain(index.rates.values()) {
        for pair in versions.windows(2) {
            require(
                pair[0]["date_kinds"] == pair[1]["date_kinds"],
                "date kinds differ for versions of a row",
            )?;
            require(
                pair[0]["effective_to"].as_str().is_some_and(|end| {
                    end <= pair[1]["effective_from"].as_str().unwrap_or_default()
                }),
                "effective periods overlap",
            )?;
        }
    }
    for row in &r {
        for c in row["articles"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .chain(row["settlement"].as_str().map(|_| &row["settlement"]))
        {
            require(
                index.articles.contains_key(c.as_str().unwrap_or_default()),
                "unknown clause",
            )?;
        }
    }
    Ok(json!({
        "format": FORMAT,
        "label": label(&v["label"],1,200,strict,false)?,
        "issued": day(&v["issued"])?,
        "articles": a,
        "rates": r
    }))
}
pub fn validate_pack(v: &V) -> Result<V> {
    pack(v, true)
}
pub fn make_pack(a: &V) -> Result<V> {
    pack(
        &defaults(
            a,
            &[
                ("format", FORMAT.into()),
                ("articles", json!([])),
                ("rates", json!([])),
            ],
        )?,
        false,
    )
}
pub fn canonical(v: &V) -> Result<String> {
    canonical_json(validate_pack(v)?)
}
pub fn pack_id(v: &V) -> Result<String> {
    Ok(hash(&canonical(v)?))
}
pub fn article_at(pack: &V, clause: &V, date: &V) -> Result<V> {
    let p = validate_pack(pack)?;
    named(clause, true)?;
    Ok(Index::of(&p).article(clause, day(date)?))
}
fn query(v: &V) -> Result<V> {
    let mut q = defaults(
        v,
        &[
            ("agency", "".into()),
            ("grade", V::Null),
            ("amounts", V::Null),
        ],
    )?;
    code(&q["kind"])?;
    let layer = choice(&q["layer"], &["LAW", "AGENCY"])?;
    agency(&q["agency"], layer, true)?;
    code(&q["work_class"])?;
    if !q["grade"].is_null() {
        code(&q["grade"])?;
    }
    let dates = map(&q["dates"], 16)?;
    if !q["amounts"].is_null() {
        map(&q["amounts"], 16)?;
    }
    for (k, d) in dates {
        code(&json!(k))?;
        day(d)?;
    }
    if q["amounts"].is_null() {
        q["amounts"] = json!({});
    }
    for (k, a) in map(&q["amounts"], 16)? {
        code(&json!(k))?;
        nonnegative(a, true)?;
    }
    Ok(q)
}
fn prepared(p: &V, index: &Index<'_>, q: &V) -> Result<V> {
    let mut out = json!({
        "status": "NO_ROW",
        "kind": q["kind"],
        "layer": q["layer"],
        "agency": q["agency"],
        "date_kind": null,
        "date": null,
        "stale": null,
        "rate_id": null,
        "role": null,
        "basis": null,
        "band": null,
        "value_num": null,
        "value_den": null,
        "base_amount": null,
        "articles": null,
        "settlement": null,
        "source": null,
        "url": null,
        "verification": null
    });
    let Some(rows) = index.rates.get(&rate_key(q)) else {
        return Ok(out);
    };
    let Some(dk) = rows[0]["date_kinds"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .find_map(|x| x.as_str().filter(|k| q["dates"].get(k).is_some()))
    else {
        out["status"] = "NO_DATE".into();
        return Ok(out);
    };
    let date = string(&q["dates"][dk])?;
    out["date_kind"] = dk.into();
    out["date"] = date.into();
    out["stale"] = json!(date > string(&p["issued"])?);
    let Some(row) = active(rows, date) else {
        out["status"] = "NOT_IN_FORCE".into();
        return Ok(out);
    };
    for k in ["rate_id", "role", "basis", "source", "url"] {
        out[k] = row[k].clone();
    }
    out["verification"] = row["status"].clone();
    let cite = |c: &V| json!({"clause":c,"article":index.article(c,date)});
    out["articles"] = json!(
        row["articles"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .map(cite)
            .collect::<Vec<_>>()
    );
    if !row["settlement"].is_null() {
        out["settlement"] = cite(&row["settlement"]);
    }
    if row["role"] == "ITEMIZED" {
        out["status"] = "FOUND".into();
        return Ok(out);
    }
    let mut bands: Vec<_> = row["bands"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .enumerate()
        .filter(|(_, b)| b["work_class"] == "*" || b["work_class"] == q["work_class"])
        .collect();
    if q["grade"].is_null() && bands.iter().any(|(_, b)| b["grade"] != "*") {
        out["status"] = "NO_GRADE".into();
        return Ok(out);
    }
    bands.retain(|(_, b)| b["grade"] == "*" || b["grade"] == q["grade"]);
    out["status"] = "NO_BAND".into();
    for (i, b) in bands {
        let kind = string(&b["amount_kind"])?;
        if kind != "*" {
            let Some(a) = q["amounts"].get(kind) else {
                out["status"] = "NO_AMOUNT".into();
                return Ok(out);
            };
            let a = decimal(a)?;
            if a < decimal(&b["lower"])? || !b["upper"].is_null() && a >= decimal(&b["upper"])? {
                continue;
            }
        }
        out["status"] = "FOUND".into();
        out["band"] = json!(i);
        for k in ["value_num", "value_den", "base_amount"] {
            out[k] = b[k].clone();
        }
        break;
    }
    Ok(out)
}
pub fn lookup(pack: &V, args: &V) -> Result<V> {
    let p = validate_pack(pack)?;
    prepared(&p, &Index::of(&p), &query(args)?)
}
pub fn lookup_many(pack: &V, queries: &V) -> Result<V> {
    let qs = seq(queries, 20000, 0)?;
    let p = validate_pack(pack)?;
    let index = Index::of(&p);
    qs.iter()
        .map(|q| {
            keys(
                q,
                &[
                    "kind",
                    "layer",
                    "agency",
                    "work_class",
                    "grade",
                    "amounts",
                    "dates",
                ],
            )?;
            prepared(&p, &index, &query(q)?)
        })
        .collect::<Result<Vec<_>>>()
        .map(V::Array)
}
pub fn classify(pack: &V, args: &V) -> Result<V> {
    let p = validate_pack(pack)?;
    let (n, d) = ratio(&args["value_num"], &args["value_den"], true)?;
    let index = Index::of(&p);
    let mut a = args.clone();
    a["layer"] = "LAW".into();
    a["agency"] = "".into();
    let mut q = query(&a)?;
    let rate = fraction(&n)? / fraction(&d)?;
    let cmp = |r: &V| -> Result<_> {
        Ok(rate.cmp(&(fraction(&r["value_num"])? / fraction(&r["value_den"])?)))
    };
    let mut law = prepared(&p, &index, &q)?;
    law["verdict"] = if law["status"] != "FOUND" {
        V::Null
    } else {
        match string(&law["role"])? {
            "ITEMIZED" => "ITEMIZED",
            "RATE" => {
                if cmp(&law)?.is_eq() {
                    "EQUAL"
                } else {
                    "DIFFERENT"
                }
            }
            "CAP" => {
                if cmp(&law)?.is_gt() {
                    "OVER_CAP"
                } else {
                    "WITHIN"
                }
            }
            _ => {
                if cmp(&law)?.is_lt() {
                    "UNDER_FLOOR"
                } else {
                    "WITHIN"
                }
            }
        }
        .into()
    };
    let mut agencies = Vec::new();
    let mut seen = HashSet::new();
    q["layer"] = "AGENCY".into();
    for row in p["rates"].as_array().map(Vec::as_slice).unwrap_or_default() {
        if row["layer"] != "AGENCY" || row["kind"] != q["kind"] || !seen.insert(&row["agency"]) {
            continue;
        }
        q["agency"] = row["agency"].clone();
        let r = prepared(&p, &index, &q)?;
        let equal = if r["status"] == "FOUND" && r["role"] != "ITEMIZED" {
            json!(cmp(&r)?.is_eq())
        } else {
            V::Null
        };
        agencies.push(json!({
            "agency": row["agency"],
            "status": r["status"],
            "rate_id": r["rate_id"],
            "value_num": r["value_num"],
            "value_den": r["value_den"],
            "base_amount": r["base_amount"],
            "equal": equal
        }));
    }
    Ok(json!({"kind":q["kind"],"value_num":n,"value_den":d,"law":law,"agencies":agencies}))
}
