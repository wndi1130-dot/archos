use crate::{
    money::{self, AMOUNTS, COMPONENTS},
    *,
};
use serde_json::json;
use std::collections::{HashMap, HashSet};
pub const KINDS: [&str; 2] = ["ORIGINAL", "CHANGE"];
pub const PRICE_BASES: [&str; 7] = [
    "UNIT_COST_ANALYSIS",
    "STANDARD_MARKET_PRICE",
    "QUOTE",
    "PRICE_JOURNAL",
    "LUMP_SUM",
    "PROVISIONAL_SUM",
    "UNKNOWN",
];
pub const SOURCE_FORMATS: [&str; 3] = ["XLSX", "CSV", "XML"];
pub const FORMULA_CACHE: [&str; 4] = [
    "NO_FORMULAS",
    "ALL_CACHED",
    "SOME_MISSING",
    "RECALC_ON_LOAD",
];
pub const FINDING_KINDS: [&str; 10] = [
    "MERGED_CELLS",
    "CROSS_SHEET_REF",
    "EXTERNAL_LINK",
    "FORMULA_WITHOUT_CACHE",
    "RECALC_ON_LOAD",
    "ERROR_VALUE",
    "HIDDEN_SHEET",
    "HIDDEN_ROWS",
    "HIDDEN_COLUMNS",
    "FLOAT_NOISE",
];
pub const FORMAT: &str = "parts-estimate-snapshot-1";
pub const IMPORT_FORMAT: &str = "parts-estimate-import-1";
pub const MAX_FINDINGS: usize = 10_000;
pub const ERROR_CODES: [&str; 8] = [
    "INVALID",
    "LIMIT",
    "NOT_FOUND",
    "CONFLICT",
    "LOCK_ORDER",
    "INTEGRITY",
    "EXISTS",
    "UNSUPPORTED",
];
pub const MAX_LINES: usize = 20000;
const LINE_FIELDS: [&str; 12] = [
    "line_key",
    "path",
    "name",
    "spec",
    "unit",
    "quantity",
    "unit_price",
    "price_basis",
    "note",
    "codes",
    "declared",
    "source",
];
fn amounts(v: &V, fields: &[&str], strict: bool) -> Result<V> {
    keys(v, fields)?;
    let mut out = json!({});
    for k in fields {
        out[k] = if v[k].is_null() {
            V::Null
        } else {
            money::number(&v[k], strict)?.into()
        };
    }
    Ok(out)
}
fn source(v: &V, strict: bool) -> Result<V> {
    if v.is_null() {
        return Ok(V::Null);
    }
    keys(v, &["import_source", "sheet", "row"])?;
    let id = digest_id(&v["import_source"])?;
    let sheet = label(&v["sheet"], 1, 100, strict, false)?;
    require(
        v["row"]
            .as_u64()
            .is_some_and(|n| (1..=1048576).contains(&n)),
        "integer outside bounds",
    )?;
    Ok(json!({"import_source":id,"sheet":sheet,"row":v["row"]}))
}
fn ratio(v: &V, line_key: &str, strict: bool) -> Result<V> {
    keys(v, &["component", "base_component", "rate", "base_keys"])?;
    let list = array(&v["base_keys"])?;
    ensure(list.len() <= MAX_LINES, "LIMIT", "too many ratio base keys")?;
    require(!list.is_empty(), "ratio requires base keys")?;
    let mut base = list
        .iter()
        .map(|x| identifier(x, 64))
        .collect::<Result<Vec<_>>>()?;
    let original = base.clone();
    base.sort_unstable();
    require(
        !base.contains(&line_key) && !base.windows(2).any(|w| w[0] == w[1]),
        "duplicate or self-referencing ratio base",
    )?;
    require(!strict || base == original, "ratio bases must be sorted")?;
    let rate = money::number(&v["rate"], strict)?;
    let d = money::parse(&rate)?;
    require(
        !d.is_negative() && !d.is_zero() && d <= pydecimal::Decimal::from_u64(1),
        "ratio rate outside bounds",
    )?;
    Ok(
        json!({"component":choice(&v["component"],&COMPONENTS)?,"base_component":choice(&v["base_component"],&AMOUNTS)?,"rate":rate,"base_keys":base}),
    )
}
fn line(v: &V, strict: bool) -> Result<V> {
    let mut fields = LINE_FIELDS.to_vec();
    if v.get("ratio").is_some() {
        fields.push("ratio");
    }
    keys(v, &fields)?;
    let path = array(&v["path"])?;
    require(path.len() <= 8, "invalid path list")?;
    let quantity = money::number(&v["quantity"], strict)?;
    let mut codes = v["codes"].clone();
    if !strict && codes.is_null() {
        codes = json!({});
    }
    let map = codes.as_object().ok_or(Error::invalid("invalid codes"))?;
    require(map.len() <= 8, "invalid codes")?;
    for (k, v) in map {
        require(
            (1..=32).contains(&k.len())
                && k.as_bytes()[0].is_ascii_lowercase()
                && k.bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-'),
            "invalid identifier",
        )?;
        let val = string(v)?;
        require(
            (1..=64).contains(&val.len())
                && val
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._:/-".contains(&c)),
            "invalid identifier",
        )?;
    }
    let key = identifier(&v["line_key"], 64)?;
    let path = path
        .iter()
        .map(|p| label(p, 1, 200, strict, false))
        .collect::<Result<Vec<_>>>()?;
    let mut result = json!({"line_key":key,"path":path,"name":label(&v["name"],1,200,strict,true)?,"spec":label(&v["spec"],0,200,strict,true)?,
    "unit":label(&v["unit"],0,20,strict,false)?,"quantity":quantity,"unit_price":amounts(&v["unit_price"],&COMPONENTS,strict)?,
    "price_basis":choice(&v["price_basis"],&PRICE_BASES)?,
    "note":label(&v["note"],0,1000,strict,true)?,"codes":codes,"declared":if v["declared"].is_null(){V::Null}else{amounts(&v["declared"],&AMOUNTS,strict)?},
    "source":source(&v["source"],strict)?});
    if let Some(r) = v.get("ratio") {
        let r = ratio(r, key, strict)?;
        require(
            result["unit_price"][string(&r["component"])?].is_null(),
            "ratio component must not have a saved unit price",
        )?;
        result["ratio"] = r;
    }
    Ok(result)
}
/// 생성 인자의 Decimal은 십진 문자열로 전달한다. 저장된 기록은 validate 함수로 검사한다.
pub fn make_line(v: &V) -> Result<V> {
    let mut v = defaults(
        v,
        &[
            ("note", "".into()),
            ("codes", V::Null),
            ("declared", V::Null),
            ("source", V::Null),
        ],
    )?;
    if v["ratio"].is_null()
        && let Some(o) = v.as_object_mut()
    {
        o.shift_remove("ratio");
    }
    line(&v, false)
}
pub fn validate_line(v: &V) -> Result<V> {
    line(v, true)
}
pub(crate) fn indexed<'a>(rows: &'a [V], field: &str) -> Result<HashMap<&'a str, &'a V>> {
    rows.iter().map(|v| Ok((string(&v[field])?, v))).collect()
}
fn snapshot(v: &V, strict: bool) -> Result<V> {
    keys(
        v,
        &[
            "format",
            "project",
            "kind",
            "label",
            "parent",
            "import_source",
            "policy",
            "lines",
        ],
    )?;
    require(v["format"] == FORMAT, "invalid snapshot format")?;
    choice(&v["kind"], &KINDS)?;
    if v["kind"] == "ORIGINAL" {
        require(v["parent"].is_null(), "original cannot have a parent")?;
    } else {
        digest_id(&v["parent"])?;
    }
    if !v["import_source"].is_null() {
        digest_id(&v["import_source"])?;
    }
    let project = identifier(&v["project"], 128)?;
    let name = label(&v["label"], 1, 200, strict, false)?;
    let policy = money::policy(&v["policy"])?;
    let raw = array(&v["lines"])?;
    ensure(raw.len() <= MAX_LINES, "LIMIT", "too many lines")?;
    require(!raw.is_empty(), "snapshot requires at least one line")?;
    let lines = raw.iter().map(validate_line).collect::<Result<Vec<_>>>()?;
    let map = indexed(&lines, "line_key")?;
    require(map.len() == lines.len(), "duplicate line key")?;
    for row in &lines {
        if let Some(r) = row.get("ratio") {
            for key in array(&r["base_keys"])? {
                require(
                    map.get(string(key)?)
                        .is_some_and(|v| v.get("ratio").is_none()),
                    "ratio must refer to ordinary lines in the same snapshot",
                )?;
            }
        }
    }
    Ok(
        json!({"format":FORMAT,"project":project,"kind":v["kind"],"label":name,"parent":v["parent"],"import_source":v["import_source"],"policy":policy,"lines":lines}),
    )
}
pub fn validate_snapshot(v: &V) -> Result<V> {
    snapshot(v, true)
}
pub fn make_snapshot(v: &V) -> Result<V> {
    snapshot(
        &defaults(
            v,
            &[
                ("format", FORMAT.into()),
                ("parent", V::Null),
                ("import_source", V::Null),
            ],
        )?,
        false,
    )
}
fn cell_ref(v: &V) -> Result<&str> {
    let s = string(v)?;
    if s.is_empty() {
        return Ok(s);
    }
    fn kind(s: &str) -> Option<u8> {
        let i = s.bytes().take_while(u8::is_ascii_uppercase).count();
        let (col, row) = s.split_at(i);
        let c = (1..=3).contains(&i)
            && col
                .bytes()
                .fold(0u32, |n, c| n * 26 + u32::from(c - b'A' + 1))
                <= 16384;
        let r = (1..=7).contains(&row.len())
            && !row.starts_with('0')
            && row.bytes().all(|c| c.is_ascii_digit())
            && row.parse::<u32>().is_ok_and(|n| n <= 1048576);
        match (c, r, col.is_empty(), row.is_empty()) {
            (true, true, _, _) => Some(0),
            (true, _, _, true) => Some(1),
            (_, true, true, _) => Some(2),
            _ => None,
        }
    }
    let parts = s.split(':').collect::<Vec<_>>();
    let ok = match parts.as_slice() {
        [a] => kind(a) == Some(0),
        [a, b] => kind(a).is_some() && kind(a) == kind(b),
        _ => false,
    };
    require(ok, "reference outside spreadsheet bounds")?;
    Ok(s)
}
fn import(v: &V, strict: bool) -> Result<V> {
    keys(
        v,
        &[
            "format",
            "project",
            "file_sha256",
            "file_name",
            "source_format",
            "byte_size",
            "producer",
            "formula_cache",
            "declared_total",
            "recomputed_total",
            "difference",
            "findings",
        ],
    )?;
    require(v["format"] == IMPORT_FORMAT, "invalid import format")?;
    let amount = |k: &str| -> Result<V> {
        if v[k].is_null() {
            Ok(V::Null)
        } else {
            Ok(money::number(&v[k], strict)?.into())
        }
    };
    let declared = amount("declared_total")?;
    let recomputed = amount("recomputed_total")?;
    let diff = money::difference(&declared, &recomputed)?;
    require(
        !strict || v["difference"] == diff,
        "incorrect import difference",
    )?;
    let name = label(&v["file_name"], 1, 255, strict, false)?;
    require(
        !name.contains(['/', '\\']),
        "file name cannot contain path separators",
    )?;
    let project = identifier(&v["project"], 128)?;
    let id = digest_id(&v["file_sha256"])?;
    let fmt = choice(&v["source_format"], &SOURCE_FORMATS)?;
    require(
        v["byte_size"].as_number().is_some_and(|n| {
            let s = n.to_string();
            s != "0" && s.bytes().all(|c| c.is_ascii_digit())
        }),
        "integer outside bounds",
    )?;
    let producer = label(&v["producer"], 0, 200, strict, false)?;
    let cache = choice(&v["formula_cache"], &FORMULA_CACHE)?;
    let raw = array(&v["findings"])?;
    ensure(raw.len() <= MAX_FINDINGS, "LIMIT", "too many findings")?;
    let mut findings = vec![];
    for f in raw {
        keys(f, &["kind", "sheet", "ref", "detail"])?;
        findings.push(json!({"kind":choice(&f["kind"],&FINDING_KINDS)?,
    "sheet":label(&f["sheet"],0,100,strict,false)?,"ref":cell_ref(&f["ref"])?,"detail":label(&f["detail"],0,500,strict,false)?}));
    }
    Ok(
        json!({"format":IMPORT_FORMAT,"project":project,"file_sha256":id,"file_name":name,"source_format":fmt,"byte_size":v["byte_size"],"producer":producer,"formula_cache":cache,
    "declared_total":declared,"recomputed_total":recomputed,"difference":diff,"findings":findings}),
    )
}
pub fn make_import_source(v: &V) -> Result<V> {
    import(
        &defaults(
            v,
            &[("format", IMPORT_FORMAT.into()), ("difference", V::Null)],
        )?,
        false,
    )
}
pub fn validate_import_source(v: &V) -> Result<V> {
    import(v, true)
}
pub fn canonical(v: &V) -> Result<String> {
    canonical_json(match v["format"].as_str() {
        Some(FORMAT) => validate_snapshot(v)?,
        Some(IMPORT_FORMAT) => validate_import_source(v)?,
        _ => return Err(Error::invalid("unknown record format")),
    })
}
pub fn record_id(v: &V) -> Result<String> {
    Ok(hash(&canonical(v)?))
}
pub fn derive(parent: &V, name: &V, set: &V, remove: &V) -> Result<V> {
    let mut parent = validate_snapshot(parent)?;
    let raw = array(set)?;
    let removed = array(remove)?;
    ensure(
        raw.len() <= MAX_LINES,
        "LIMIT",
        "too many replacement lines",
    )?;
    let updates = raw.iter().map(validate_line).collect::<Result<Vec<_>>>()?;
    let deletes = removed
        .iter()
        .map(|k| identifier(k, 64))
        .collect::<Result<HashSet<_>>>()?;
    let up = indexed(&updates, "line_key")?;
    require(
        !up.keys().any(|k| deletes.contains(k)),
        "cannot replace and remove the same line",
    )?;
    let rows = array(&parent["lines"])?;
    let old = indexed(rows, "line_key")?;
    ensure(
        deletes.iter().all(|k| old.contains_key(k)),
        "NOT_FOUND",
        "removed line not found",
    )?;
    require(
        up.len() == updates.len() && deletes.len() == removed.len(),
        "duplicate change key",
    )?;
    let mut lines = Vec::new();
    for row in rows {
        let key = string(&row["line_key"])?;
        if deletes.contains(key) {
            continue;
        }
        let mut item = up.get(key).copied().unwrap_or(row).clone();
        if !up.contains_key(key) && row.get("ratio").is_some() {
            for base in array(&row["ratio"]["base_keys"])? {
                let k = string(base)?;
                if deletes.contains(k) || up.get(k).is_some_and(|v| Some(v) != old.get(k)) {
                    item["declared"] = V::Null;
                    break;
                }
            }
        }
        lines.push(item);
    }
    for row in &updates {
        if !old.contains_key(string(&row["line_key"])?) {
            lines.push(row.clone());
        }
    }
    require(!lines.is_empty(), "cannot remove every line")?;
    ensure(
        lines.len() <= MAX_LINES,
        "LIMIT",
        "too many resulting lines",
    )?;
    let name = label(name, 1, 200, false, false)?;
    let id = hash(&canonical_json(parent.clone())?);
    parent["kind"] = "CHANGE".into();
    parent["label"] = name.into();
    parent["parent"] = id.into();
    parent["import_source"] = V::Null;
    parent["lines"] = lines.into();
    validate_snapshot(&parent)
}

pub fn diff_keys(old: &V, new: &V) -> Result<V> {
    let old = validate_snapshot(old)?;
    let new = validate_snapshot(new)?;
    let before = array(&old["lines"])?;
    let after = array(&new["lines"])?;
    let a = indexed(before, "line_key")?;
    let b = indexed(after, "line_key")?;
    let mut removed = vec![];
    let mut added = vec![];
    let mut changed = vec![];
    let mut same = vec![];
    for line in before {
        let key = string(&line["line_key"])?;
        match b.get(key) {
            None => removed.push(key),
            Some(v) if *v == line => same.push(key),
            _ => changed.push(key),
        }
    }
    for line in after {
        let key = string(&line["line_key"])?;
        if !a.contains_key(key) {
            added.push(key);
        }
    }
    Ok(json!({"removed":removed,"added":added,"changed":changed,"same":same}))
}
fn percent(v: &V) -> Result<bool> {
    Ok(pytext::strip(&pytext::nfkc(string(v)?)) == "%")
}
fn computed(line: &V, p: &V) -> Result<V> {
    money::line_amounts(
        &money::dec(&line["quantity"])?,
        &line["unit_price"],
        p,
        percent(&line["unit"])?,
    )
}
pub fn line_amounts(v: &V, p: &V) -> Result<V> {
    let line = validate_line(v)?;
    let p = money::policy(p)?;
    ensure(
        line.get("ratio").is_none(),
        "UNSUPPORTED",
        "ratio amount requires its snapshot",
    )?;
    computed(&line, &p)
}
pub(crate) fn snapshot_values(s: &V, include_ratio: bool) -> Result<(V, V)> {
    let p = &s["policy"];
    let ctx = money::context(true);
    let rows = array(&s["lines"])?;
    let mut amounts = json!({});
    let mut bases = json!({});
    for row in rows {
        let key = string(&row["line_key"])?;
        amounts[key] = if row.get("ratio").is_none() {
            computed(row, p)?
        } else {
            V::Null
        };
    }
    let limit = || {
        Error::new(
            "LIMIT",
            "ratio calculation exceeds supported precision or amount range",
        )
    };
    for row in rows {
        let Some(r) = row.get("ratio") else { continue };
        let key = string(&row["line_key"])?;
        let bc = string(&r["base_component"])?;
        let base = money::sum(
            array(&r["base_keys"])?
                .iter()
                .map(|k| Ok(amounts[string(k)?][bc].clone())),
        )?;
        bases[key] = base.clone();
        if !include_ratio {
            continue;
        }
        let mut factor = money::dec(&row["quantity"])?;
        if percent(&row["unit"])? {
            factor = ctx.scaleb(&factor, -2).map_err(|_| limit())?;
        }
        let mut result = json!({});
        for k in COMPONENTS {
            let (price, multiplier) = if r["component"] == k {
                (
                    &base,
                    ctx.mul(&factor, &money::dec(&r["rate"])?)
                        .map_err(|_| limit())?,
                )
            } else {
                (&row["unit_price"][k], factor.clone())
            };
            result[k] = if price.is_null() {
                V::Null
            } else {
                let product = ctx
                    .mul(&multiplier, &money::dec(price)?)
                    .map_err(|_| limit())?;
                let d = money::round_amount(&product, p).map_err(|_| limit())?;
                if r["component"] == k {
                    money::check(&d).map_err(|_| limit())?;
                }
                money::text(&d).into()
            };
        }
        let total = money::sum(COMPONENTS.iter().map(|k| Ok(result[k].clone())))?;
        result["total"] = if total.is_null() {
            V::Null
        } else {
            money::text(&money::round_amount(&money::dec(&total)?, p).map_err(|_| limit())?).into()
        };
        amounts[key] = result;
    }
    Ok((amounts, bases))
}
pub fn ratio_bases(s: &V) -> Result<V> {
    Ok(snapshot_values(&validate_snapshot(s)?, false)?.1)
}
pub fn snapshot_amounts(s: &V) -> Result<V> {
    Ok(snapshot_values(&validate_snapshot(s)?, true)?.0)
}
pub fn totals(s: &V) -> Result<V> {
    let a = snapshot_amounts(s)?;
    let a = a.as_object().ok_or(Error::invalid("invalid amounts"))?;
    let mut out = json!({});
    for k in AMOUNTS {
        out[k] = money::sum(a.values().map(|row| Ok(row[k].clone())))?;
    }
    out["unknown_lines"] = json!(
        a.iter()
            .filter(|(_, v)| v["total"].is_null())
            .map(|(k, _)| k)
            .collect::<Vec<_>>()
    );
    Ok(out)
}
pub fn declared_mismatches(s: &V) -> Result<V> {
    let s = validate_snapshot(s)?;
    let (a, _) = snapshot_values(&s, true)?;
    let mut out = vec![];
    for row in array(&s["lines"])? {
        let key = string(&row["line_key"])?;
        for k in AMOUNTS {
            let v = &row["declared"][k];
            if !v.is_null() && v != &a[key][k] {
                out.push(json!({"line_key":key,"component":k,"declared":v,"computed":a[key][k]}));
            }
        }
    }
    Ok(out.into())
}
