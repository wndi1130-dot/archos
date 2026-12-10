use crate::{
    ledger::indexed,
    money::{AMOUNTS, difference},
    takeoff::unit_key,
    *,
};
use serde_json::json;
use std::collections::HashMap;
pub const FORMAT: &str = "parts-estimate-change-table-1";
pub const STATUSES: [&str; 4] = ["SAME", "CHANGED", "ADDED", "REMOVED"];
pub use crate::money::AMOUNTS as AMOUNT_KEYS;
pub const CHANGE_FIELDS: [&str; 10] = [
    "QUANTITY",
    "UNIT_PRICE",
    "NAME",
    "SPEC",
    "UNIT",
    "PATH",
    "PRICE_BASIS",
    "NOTE",
    "CODES",
    "RATIO",
];
pub const FINDING_KINDS: [&str; 9] = [
    "NOT_DIRECT_CHILD",
    "POLICY_CHANGED",
    "UNIT_CHANGED",
    "PRICE_CHANGED",
    "BASIS_MISMATCH",
    "NEGATIVE_QUANTITY",
    "UNKNOWN_AMOUNT",
    "RATIO_BASE_CHANGED",
    "RATIO_UNLINKED",
];
fn zeros() -> V {
    json!({"material":"0","labor":"0","expense":"0","total":"0"})
}
fn delta(a: &V, b: &V) -> Result<V> {
    let mut out = json!({});
    for k in AMOUNTS {
        out[k] = difference(&a[k], &b[k])?;
    }
    Ok(out)
}
struct Summary {
    old: V,
    new: V,
    unknown: Vec<V>,
}
impl Summary {
    fn new() -> Self {
        Self {
            old: zeros(),
            new: zeros(),
            unknown: vec![],
        }
    }
    fn add(&mut self, row: &V) -> Result<()> {
        let mut unknown = false;
        for (side, sum) in [("old", &mut self.old), ("new", &mut self.new)] {
            if row[side].is_null() {
                continue;
            }
            let amounts = &row[side]["amounts"];
            unknown |= amounts["total"].is_null();
            for k in AMOUNTS {
                sum[k] = money::sum([Ok(sum[k].clone()), Ok(amounts[k].clone())])?;
            }
        }
        if unknown {
            self.unknown.push(row["line_key"].clone());
        }
        Ok(())
    }
    fn finish(self) -> Result<V> {
        let d = delta(&self.old, &self.new)?;
        Ok(json!({"old":self.old,"new":self.new,"delta":d,"unknown_lines":self.unknown}))
    }
}
fn side(line: Option<&V>, key: &str, amounts: &V, bases: &V) -> Result<V> {
    let Some(line) = line else { return Ok(V::Null) };
    let mut prices = line["unit_price"].clone();
    if let Some(r) = line.get("ratio") {
        prices[string(&r["component"])?] = bases[key].clone();
    }
    Ok(json!({"quantity":line["quantity"],"unit_price":prices,"amounts":amounts[key]}))
}
fn bases(s: &V, t: Option<&V>) -> Result<V> {
    let mut values = json!({});
    if let Some(t) = t {
        let basis = takeoff::line_basis(t)?;
        require(s["project"] == t["project"], "takeoff project mismatch")?;
        for row in array(&basis)? {
            values[string(&row["line_key"])?] = row.clone();
        }
    }
    Ok(values)
}
pub fn change_table(
    old: &V,
    new: &V,
    old_takeoff: Option<&V>,
    new_takeoff: Option<&V>,
) -> Result<V> {
    let old = ledger::validate_snapshot(old)?;
    let new = ledger::validate_snapshot(new)?;
    require(
        old["project"] == new["project"],
        "snapshot project mismatch",
    )?;
    let ob = bases(&old, old_takeoff)?;
    let nb = bases(&new, new_takeoff)?;
    let (oa, orb) = ledger::snapshot_values(&old, true)?;
    let (na, nrb) = ledger::snapshot_values(&new, true)?;
    let before = array(&old["lines"])?;
    let after = array(&new["lines"])?;
    let a = indexed(before, "line_key")?;
    let b = indexed(after, "line_key")?;
    let oid = ledger::record_id(&old)?;
    let nid = ledger::record_id(&new)?;
    let mut findings: [Vec<V>; 9] = Default::default();
    let mut add = |i: usize, key: Option<&str>| {
        findings[i].push(json!({"kind":FINDING_KINDS[i],"line_key":key}))
    };
    if new["parent"] != oid {
        add(0, None)
    }
    if old["policy"] != new["policy"] {
        add(1, None)
    }
    let mut deleted = HashMap::<Option<&str>, Vec<&str>>::new();
    let mut anchor = None;
    for row in before {
        let k = string(&row["line_key"])?;
        if b.contains_key(k) {
            anchor = Some(k)
        } else {
            deleted.entry(anchor).or_default().push(k);
        }
    }
    let mut order = deleted.remove(&None).unwrap_or_default();
    for row in after {
        let k = string(&row["line_key"])?;
        order.push(k);
        if let Some(ds) = deleted.remove(&Some(k)) {
            order.extend(ds);
        }
    }
    let mut rows = vec![];
    let mut total = Summary::new();
    let mut groups: Vec<(Vec<String>, Summary)> = vec![];
    let mut indices = HashMap::new();
    let zero_amount = zeros();
    let zero_quantity = V::from("0");
    for key in order {
        let previous = a.get(key).copied();
        let current = b.get(key).copied();
        let displayed = current.or(previous).ok_or(Error::invalid("missing line"))?;
        let os = side(previous, key, &oa, &orb)?;
        let ns = side(current, key, &na, &nrb)?;
        let mut changes = vec![];
        let mut same_unit = true;
        let status = match (previous, current) {
            (Some(p), Some(c)) => {
                for f in CHANGE_FIELDS {
                    let field = f.to_ascii_lowercase();
                    if p.get(&field) != c.get(&field) {
                        changes.push(f);
                    }
                }
                same_unit = unit_key(&p["unit"])? == unit_key(&c["unit"])?;
                if !same_unit {
                    add(2, Some(key))
                }
                if p["unit_price"] != c["unit_price"] {
                    add(3, Some(key))
                }
                if p.get("ratio").is_some() && c.get("ratio").is_some() && orb[key] != nrb[key] {
                    add(7, Some(key))
                }
                if changes.is_empty() {
                    "SAME"
                } else {
                    "CHANGED"
                }
            }
            (None, _) => "ADDED",
            _ => "REMOVED",
        };
        let oq = os.get("quantity").unwrap_or(&zero_quantity);
        let nq = ns.get("quantity").unwrap_or(&zero_quantity);
        let old_amounts = os.get("amounts").unwrap_or(&zero_amount);
        let new_amounts = ns.get("amounts").unwrap_or(&zero_amount);
        let basis = if old_takeoff.is_some() || new_takeoff.is_some() {
            let l = previous.and_then(|_| ob.get(key));
            let r = current.and_then(|_| nb.get(key));
            if l.is_some_and(|v| v["applied"] != *oq) || r.is_some_and(|v| v["applied"] != *nq) {
                add(4, Some(key))
            }
            json!({"old":l,"new":r})
        } else {
            V::Null
        };
        if string(oq)?.starts_with('-') || string(nq)?.starts_with('-') {
            add(5, Some(key))
        }
        if old_amounts["total"].is_null() || new_amounts["total"].is_null() {
            add(6, Some(key))
        }
        if [previous, current]
            .into_iter()
            .flatten()
            .any(|v| v.get("ratio").is_none() && v["codes"]["ratio"] == "unlinked")
        {
            add(8, Some(key))
        }
        let d = json!({"quantity":if same_unit{difference(oq,nq)?}else{V::Null},"amounts":delta(old_amounts,new_amounts)?});
        let row = json!({"line_key":key,"status":status,"changes":changes,"path":displayed["path"],"name":displayed["name"],"spec":displayed["spec"],"unit":displayed["unit"],"old":os,"new":ns,"delta":d,"basis":basis});
        total.add(&row)?;
        let mut prefix = vec![];
        for part in array(&row["path"])? {
            prefix.push(string(part)?.to_owned());
            let i = *indices.entry(prefix.clone()).or_insert_with(|| {
                let i = groups.len();
                groups.push((prefix.clone(), Summary::new()));
                i
            });
            groups[i].1.add(&row)?;
        }
        rows.push(row);
    }
    let mut subtotals = vec![];
    for (path, s) in groups {
        let s = s.finish()?;
        subtotals.push(json!({"path":path,"old":s["old"],"new":s["new"],"delta":s["delta"],"unknown_lines":s["unknown_lines"]}));
    }
    Ok(
        json!({"format":FORMAT,"project":old["project"],"old_id":oid,"new_id":nid,"lines":rows,"subtotals":subtotals,"totals":total.finish()?,"findings":findings.into_iter().flatten().collect::<Vec<_>>()}),
    )
}
