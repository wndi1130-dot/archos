//! 기준 호출의 Python Decimal·tuple을 해당 생성자의 Rust 인자 계약으로 옮긴다.
use estimate_ledger::{
    Error, Result, cost_compare, cost_fill, cost_pair, cost_statement as s, quote_compare as q,
    rule_pack as r,
};
use serde_json::{Value as V, json};
use std::{
    fs::File,
    io::{BufRead, BufReader},
    path::Path,
};
fn tuple(v: &mut V) {
    if let Some(items) = v.get("$tuple") {
        *v = items.clone();
    }
}
fn decimal(v: &mut V) {
    *v = v.get("$decimal").cloned().unwrap_or(V::Null);
}
fn optional_decimal(v: &mut V) {
    if !v.is_null() {
        if let Some(n) = v.get("$decimal") {
            *v = n.clone();
        } else {
            *v = json!({"invalid_decimal_type":true});
        }
    }
}
fn price(v: &mut V) {
    if let Some(m) = v.as_object_mut() {
        for n in m.values_mut() {
            optional_decimal(n);
        }
    }
}
fn constructor(op: &str, a: &V) -> Result<V> {
    let mut v = a.clone();
    match op {
        "rule_pack.make_article" => r::make_article(&v),
        "rule_pack.make_band" => {
            for k in ["value_num", "value_den"] {
                decimal(&mut v[k]);
            }
            for k in ["lower", "upper", "base_amount"] {
                optional_decimal(&mut v[k]);
            }
            r::make_band(&v)
        }
        "rule_pack.make_rate" => {
            for k in ["basis", "bands", "date_kinds", "articles"] {
                tuple(&mut v[k]);
            }
            r::make_rate(&v)
        }
        "rule_pack.make_pack" => {
            for k in ["articles", "rates"] {
                tuple(&mut v[k]);
            }
            r::make_pack(&v)
        }
        "quote_compare.make_request" => {
            for k in ["line_keys", "bidders", "checklist"] {
                tuple(&mut v[k]);
            }
            q::make_request(&v)
        }
        "quote_compare.make_quote" => {
            for k in ["inclusions", "exclusions", "assumptions", "extras"] {
                tuple(&mut v[k]);
            }
            if let Some(map) = v["prices"].as_object_mut() {
                for p in map.values_mut() {
                    price(p);
                }
            }
            if let Some(items) = v["extras"].as_array_mut() {
                for item in items {
                    if let Some(fields) = item.as_object_mut() {
                        if let Some(n) = fields.get_mut("quantity") {
                            optional_decimal(n);
                        }
                        if let Some(p) = fields.get_mut("unit_price") {
                            price(p);
                        }
                    }
                }
            }
            q::make_quote(&v)
        }
        "cost_statement.make_term" => {
            decimal(&mut v["num"]);
            decimal(&mut v["den"]);
            s::make_term(&v)
        }
        "cost_statement.make_row" => {
            for k in ["terms", "rounding", "check"] {
                tuple(&mut v[k]);
            }
            s::make_row(&v)
        }
        "cost_statement.make_template" => {
            tuple(&mut v["rows"]);
            s::make_template(&v)
        }
        "cost_statement.make_section" => {
            for k in ["amounts", "bases", "adjust"] {
                if let Some(m) = v[k].as_object_mut() {
                    for n in m.values_mut() {
                        decimal(n);
                    }
                }
            }
            s::make_section(&v)
        }
        "cost_statement.make_sheet" => {
            tuple(&mut v["sections"]);
            if let Some(m) = v["rates"].as_object_mut() {
                for n in m.values_mut() {
                    tuple(n);
                    if let Some(pair) = n.as_array_mut() {
                        for x in pair {
                            decimal(x);
                        }
                    }
                }
            }
            s::make_sheet(&v)
        }
        "cost_fill.make_rule" => {
            if let Some(m) = v["match"].as_object_mut() {
                for k in ["path_prefix", "line_keys"] {
                    if let Some(x) = m.get_mut(k) {
                        tuple(x);
                    }
                }
            }
            cost_fill::make_rule(&v)
        }
        "cost_fill.make_plan" => {
            tuple(&mut v["rules"]);
            cost_fill::make_plan(&v)
        }
        _ => Err(bad()),
    }
}
fn bad() -> Error {
    Error {
        code: "INVALID",
        message: "unknown quote operation",
    }
}
fn call(op: &str, a: &V) -> Result<V> {
    let rec = &a["record"];
    let p = &a["pack"];
    let t = &a["template"];
    match op {
        "rule_pack.validate_pack" => r::validate_pack(rec),
        "rule_pack.canonical" => r::canonical(rec).map(V::String),
        "rule_pack.pack_id" => r::pack_id(rec).map(V::String),
        "rule_pack.article_at" => r::article_at(p, &a["clause"], &a["date"]),
        "rule_pack.lookup" => r::lookup(p, a),
        "rule_pack.lookup_many" => {
            let mut qs = a["queries"].clone();
            tuple(&mut qs);
            r::lookup_many(p, &qs)
        }
        "rule_pack.classify" => r::classify(p, a),
        "quote_compare.validate_request" => q::validate_request(rec),
        "quote_compare.validate_quote" => q::validate_quote(rec),
        "quote_compare.canonical" => q::canonical(rec).map(V::String),
        "quote_compare.record_id" => q::record_id(rec).map(V::String),
        "quote_compare.compare" => {
            let mut v = a.clone();
            tuple(&mut v["quotes"]);
            q::compare(&v)
        }
        "cost_statement.validate_template" => s::validate_template(rec),
        "cost_statement.validate_sheet" => s::validate_sheet(rec),
        "cost_statement.canonical" => s::canonical(rec).map(V::String),
        "cost_statement.record_id" => s::record_id(rec).map(V::String),
        "cost_statement.compute" => s::compute(t, &a["sheet"], p),
        "cost_fill.validate_plan" => cost_fill::validate_plan(rec),
        "cost_fill.canonical_plan" => cost_fill::canonical_plan(rec).map(V::String),
        "cost_fill.plan_id" => cost_fill::plan_id(rec).map(V::String),
        "cost_fill.fill" => cost_fill::fill(t, &a["frame"], &a["snapshot"], &a["plan"]),
        "cost_compare.compare" => {
            cost_compare::compare(t, &a["before"], &a["after"], &a["label"], p)
        }
        "cost_pair.pair" => cost_pair::pair(a),
        _ => constructor(op, a),
    }
}
pub fn replay(path: &Path) -> std::result::Result<(usize, usize, Vec<String>), String> {
    #[derive(serde::Deserialize)]
    struct Call<'a> {
        op: &'a str,
        args: V,
        #[serde(default, borrow)]
        ok: Option<&'a serde_json::value::RawValue>,
        error: Option<&'a str>,
    }
    let reader = BufReader::new(File::open(path).map_err(|e| e.to_string())?);
    let (mut count, mut different) = (0, 0);
    let mut examples = Vec::new();
    for line in reader.lines() {
        let line = line.map_err(|e| e.to_string())?;
        let case: Call<'_> = serde_json::from_str(&line).map_err(|e| e.to_string())?;
        let op = case.op;
        let result = call(op, &case.args);
        count += 1;
        let ok = match &result {
            Ok(v) => {
                case.error.is_none()
                    && v.to_string().as_bytes()
                        == case.ok.map_or("null", |raw| raw.get()).as_bytes()
            }
            Err(e) => case.error == Some(e.code),
        };
        if !ok {
            different += 1;
            if examples.len() < 25 {
                let observed = result.as_ref().err().map_or("반환값", |e| e.code);
                examples.push(format!(
                    "{count} {op} 기대 {} 실제 {observed}",
                    case.error.unwrap_or("반환값")
                ));
            }
        }
    }
    Ok((count, different, examples))
}
