use crate::{formula::Program, ledger::indexed, *};
use pydecimal::Decimal;
use serde_json::json;
use std::collections::{HashMap, HashSet};
pub const ROUNDINGS: [&str; 2] = ["HALF_UP", "DOWN"];
pub const ITEM_KINDS: [&str; 6] = ["AREA", "LENGTH", "VOLUME", "COUNT", "WEIGHT", "OTHER"];
pub const SOURCES: [&str; 2] = ["MANUAL", "AUTO"];
pub const FORMAT: &str = "parts-estimate-takeoff-1";
pub const MAX_ITEMS: usize = 20_000;
pub const MAX_LINKS: usize = 20_000;
pub const MAX_CONSTANTS: usize = 64;
pub const MAX_TERMS: usize = 64;
pub const MAX_REFS: usize = 16;
pub const MAX_DEPTH: usize = 20;
pub const MAX_DIGITS: u32 = 6;
pub const FINDING_KINDS: [&str; 6] = [
    "MISSING_LINE",
    "UNIT_MISMATCH",
    "QUANTITY_MISMATCH",
    "OVERRIDE",
    "NEGATIVE",
    "UNUSED_ITEM",
];
fn sequence(v: &V, min: usize, max: usize) -> Result<&[V]> {
    let a = array(v)?;
    ensure(a.len() <= max, "LIMIT", "too many entries")?;
    require(a.len() >= min, "empty list")?;
    Ok(a)
}
fn places(d: &V, r: &V) -> Result<(u32, bool)> {
    let n = d
        .as_u64()
        .filter(|n| *n <= u64::from(MAX_DIGITS))
        .ok_or(Error::invalid("invalid digits"))?;
    Ok((n as u32, choice(r, &ROUNDINGS)? == "HALF_UP"))
}
fn small(v: &V, strict: bool, factor: bool) -> Result<String> {
    let s = money::number(v, strict)?;
    let d = money::parse(&s)?;
    require(
        d.adjusted() < 12 && d.exponent() >= -i64::from(MAX_DIGITS),
        "constant or factor outside bounds",
    )?;
    require(!factor || !d.is_zero(), "zero factor")?;
    Ok(s)
}
fn constants(v: &V, strict: bool) -> Result<V> {
    let map = v
        .as_object()
        .ok_or(Error::invalid("constants must be a dict"))?;
    ensure(map.len() <= MAX_CONSTANTS, "LIMIT", "too many constants")?;
    let mut out = json!({});
    for (k, v) in map {
        require(
            (1..=16).contains(&k.len())
                && k.as_bytes()[0].is_ascii_alphabetic()
                && k.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'),
            "invalid constant name",
        )?;
        out[k] = small(v, strict, false)?.into();
    }
    Ok(out)
}
fn bindings(v: &V) -> Result<HashMap<String, String>> {
    v.as_object()
        .ok_or(Error::invalid("constants must be a dict"))?
        .iter()
        .map(|(k, v)| Ok((k.clone(), string(v)?.into())))
        .collect()
}
pub fn evaluate(f: &V, c: &V, d: &V, r: &V) -> Result<String> {
    let p = Program::parse(string(f)?)?;
    let b = bindings(&constants(c, true)?)?;
    let (n, h) = places(d, r)?;
    p.evaluate(&b, n, h)
}
pub fn formula_names(v: &V) -> Result<Vec<String>> {
    Ok(Program::parse(string(v)?)?.names)
}
pub fn unit_key(v: &V) -> Result<String> {
    Ok(pytext::remove_spaces(&pytext::casefold(&pytext::nfkc(
        string(v)?,
    ))))
}
fn item(v: &V, strict: bool, programs: &mut HashMap<String, Program>) -> Result<V> {
    keys(
        v,
        &[
            "item_id", "location", "kind", "unit", "formula", "digits", "rounding", "source",
            "refs", "note",
        ],
    )?;
    let f = label(&v["formula"], 1, 400, strict, false)?;
    if !programs.contains_key(&f) {
        programs.insert(f.clone(), Program::parse(&f)?);
    }
    places(&v["digits"], &v["rounding"])?;
    let mut refs = vec![];
    for r in sequence(&v["refs"], 0, MAX_REFS)? {
        keys(r, &["drawing", "ref"])?;
        refs.push(json!({"drawing":label(&r["drawing"],1,200,strict,false)?,"ref":label(&r["ref"],0,200,strict,false)?}));
    }
    Ok(
        json!({"item_id":identifier(&v["item_id"],64)?,"location":label(&v["location"],1,200,strict,false)?,
    "kind":choice(&v["kind"],&ITEM_KINDS)?,"unit":label(&v["unit"],0,20,strict,false)?,"formula":f,"digits":v["digits"],"rounding":v["rounding"],
    "source":choice(&v["source"],&SOURCES)?,"refs":refs,"note":label(&v["note"],0,1000,strict,true)?}),
    )
}
pub fn make_item(v: &V) -> Result<V> {
    item(
        &defaults(
            v,
            &[
                ("source", "MANUAL".into()),
                ("refs", json!([])),
                ("note", "".into()),
            ],
        )?,
        false,
        &mut HashMap::new(),
    )
}
fn link(v: &V, strict: bool) -> Result<V> {
    keys(v, &["line_key", "terms", "override"])?;
    let mut terms = vec![];
    let mut seen = HashSet::new();
    for t in sequence(&v["terms"], 1, MAX_TERMS)? {
        keys(t, &["item_id", "factor"])?;
        let id = identifier(&t["item_id"], 64)?;
        require(seen.insert(id), "duplicate term item")?;
        terms.push(json!({"item_id":id,"factor":small(&t["factor"],strict,true)?}));
    }
    let o = &v["override"];
    let over = if o.is_null() {
        V::Null
    } else {
        keys(o, &["quantity", "reason"])?;
        json!({"quantity":money::number(&o["quantity"],strict)?,"reason":label(&o["reason"],1,200,strict,false)?})
    };
    Ok(json!({"line_key":identifier(&v["line_key"],64)?,"terms":terms,"override":over}))
}
pub fn make_link(v: &V) -> Result<V> {
    link(&defaults(v, &[("override", V::Null)])?, false)
}
struct Prepared {
    record: V,
    values: V,
    quantities: Vec<V>,
    programs: HashMap<String, Program>,
}
fn prepare(v: &V, making: bool) -> Result<Prepared> {
    keys(
        v,
        &["format", "project", "label", "constants", "items", "links"],
    )?;
    require(v["format"] == FORMAT, "invalid takeoff format")?;
    let raw_items = sequence(&v["items"], 0, MAX_ITEMS)?;
    let raw_links = sequence(&v["links"], 0, MAX_LINKS)?;
    let c = constants(&v["constants"], !making)?;
    let b = bindings(&c)?;
    let project = identifier(&v["project"], 128)?;
    let name = label(&v["label"], 1, 200, !making, false)?;
    let mut programs = HashMap::new();
    let items = raw_items
        .iter()
        .map(|v| item(v, true, &mut programs))
        .collect::<Result<Vec<_>>>()?;
    let links = raw_links
        .iter()
        .map(|v| link(v, true))
        .collect::<Result<Vec<_>>>()?;
    let mut values = json!({});
    let mut evaluated = HashMap::new();
    for item in &items {
        let key = string(&item["item_id"])?;
        require(values.get(key).is_none(), "duplicate item identifier")?;
        let f = string(&item["formula"])?;
        let (n, h) = places(&item["digits"], &item["rounding"])?;
        let val = match evaluated.entry((f, n, h)) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => e.insert(
                programs
                    .get(f)
                    .ok_or(Error::invalid("invalid formula"))?
                    .evaluate(&b, n, h)?,
            ),
        };
        values[key] = val.clone().into();
    }
    let mut quantities = vec![];
    let mut seen = HashSet::new();
    let ctx = money::context(true);
    for link in &links {
        let key = string(&link["line_key"])?;
        require(seen.insert(key), "duplicate linked line")?;
        let mut sum = Decimal::zero();
        for term in array(&link["terms"])? {
            let value = values
                .get(string(&term["item_id"])?)
                .ok_or(Error::invalid("term item not found"))?;
            let amount = ctx
                .mul(&money::dec(value)?, &money::dec(&term["factor"])?)
                .map_err(|_| Error::invalid("linked quantity outside bounds"))?;
            sum = ctx
                .add(&sum, &amount)
                .map_err(|_| Error::invalid("linked quantity outside bounds"))?;
        }
        let linked = money::text(&money::check(&sum)?);
        let applied = link["override"]
            .get("quantity")
            .cloned()
            .unwrap_or_else(|| linked.clone().into());
        quantities.push(json!({"line_key":key,"linked":linked,"applied":applied}));
    }
    let record = json!({"format":FORMAT,"project":project,"label":name,"constants":c,"items":items,"links":links});
    Ok(Prepared {
        record,
        values,
        quantities,
        programs,
    })
}
pub fn make_takeoff(v: &V) -> Result<V> {
    let mut raw = defaults(
        v,
        &[
            ("format", FORMAT.into()),
            ("constants", json!({})),
            ("items", json!([])),
            ("links", json!([])),
        ],
    )?;
    if raw["constants"].is_null() {
        raw["constants"] = json!({});
    }
    Ok(prepare(&raw, true)?.record)
}
pub fn validate_takeoff(v: &V) -> Result<V> {
    Ok(prepare(v, false)?.record)
}
pub fn canonical(v: &V) -> Result<String> {
    canonical_json(validate_takeoff(v)?)
}
pub fn takeoff_id(v: &V) -> Result<String> {
    Ok(hash(&canonical(v)?))
}
pub fn item_values(v: &V) -> Result<V> {
    Ok(prepare(v, false)?.values)
}
pub fn line_quantities(v: &V) -> Result<V> {
    Ok(prepare(v, false)?.quantities.into())
}
impl Prepared {
    fn basis(&self) -> Result<Vec<V>> {
        let items = indexed(array(&self.record["items"])?, "item_id")?;
        let mut out = vec![];
        for (link, q) in array(&self.record["links"])?.iter().zip(&self.quantities) {
            let mut terms = vec![];
            for t in array(&link["terms"])? {
                let k = string(&t["item_id"])?;
                let mut entry = items
                    .get(k)
                    .ok_or(Error::invalid("term item not found"))?
                    .to_owned()
                    .clone();
                let p = self
                    .programs
                    .get(string(&entry["formula"])?)
                    .ok_or(Error::invalid("invalid formula"))?;
                let mut c = json!({});
                for n in &p.names {
                    c[n] = self.record["constants"][n].clone();
                }
                entry["constants"] = c;
                entry["value"] = self.values[k].clone();
                entry["factor"] = t["factor"].clone();
                terms.push(entry);
            }
            out.push(json!({"line_key":link["line_key"],"terms":terms,"linked":q["linked"],"override":link["override"],"applied":q["applied"]}));
        }
        Ok(out)
    }
}
pub fn line_basis(v: &V) -> Result<V> {
    Ok(prepare(v, false)?.basis()?.into())
}
pub fn check(s: &V, t: &V) -> Result<V> {
    let s = ledger::validate_snapshot(s)?;
    let t = prepare(t, false)?;
    require(s["project"] == t.record["project"], "project mismatch")?;
    let lines = indexed(array(&s["lines"])?, "line_key")?;
    let items = indexed(array(&t.record["items"])?, "item_id")?;
    let mut used = HashSet::new();
    let mut found: [Vec<V>; 6] = Default::default();
    let mut add = |i: usize, k: &V, id: &V| {
        found[i].push(json!({"kind":FINDING_KINDS[i],"line_key":k,"item_id":id}))
    };
    for (l, q) in array(&t.record["links"])?.iter().zip(&t.quantities) {
        let k = &l["line_key"];
        let line = lines.get(string(k)?);
        if line.is_none() {
            add(0, k, &V::Null)
        }
        for term in array(&l["terms"])? {
            let id = &term["item_id"];
            let key = string(id)?;
            used.insert(key);
            if let Some(line) = line
                && unit_key(
                    &items
                        .get(key)
                        .ok_or(Error::invalid("term item not found"))?["unit"],
                )? != unit_key(&line["unit"])?
            {
                add(1, k, id)
            }
        }
        if line.is_some_and(|v| v["quantity"] != q["applied"]) {
            add(2, k, &V::Null)
        }
        if !l["override"].is_null() && q["applied"] != q["linked"] {
            add(3, k, &V::Null)
        }
        if string(&q["applied"])?.starts_with('-') {
            add(4, k, &V::Null)
        }
    }
    for item in array(&t.record["items"])? {
        let id = &item["item_id"];
        if !used.contains(string(id)?) {
            add(5, &V::Null, id);
        }
    }
    Ok(found.into_iter().flatten().collect::<Vec<_>>().into())
}
pub fn apply(s: &V, t: &V, label: &V) -> Result<V> {
    let s = ledger::validate_snapshot(s)?;
    let t = prepare(t, false)?;
    require(s["project"] == t.record["project"], "project mismatch")?;
    let lines = indexed(array(&s["lines"])?, "line_key")?;
    let mut updates = vec![];
    for q in t.quantities {
        let line = lines
            .get(string(&q["line_key"])?)
            .ok_or(Error::new("NOT_FOUND", "linked line not found"))?;
        if line["quantity"] != q["applied"] {
            let mut v = (*line).clone();
            v["quantity"] = q["applied"].clone();
            v["declared"] = V::Null;
            updates.push(v);
        }
    }
    ledger::derive(&s, label, &updates.into(), &json!([]))
}
