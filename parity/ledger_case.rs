//! 파이썬 타입 표식을 Rust 호출 인자로 변환하고 반환 순서·십진 계수까지 비교한다.
use estimate_ledger::{Error, Result, change, ledger, money, takeoff};
use pydecimal::Decimal;
use serde_json::{Value as V, json};
fn invalid() -> Error {
    Error {
        code: "INVALID",
        message: "invalid argument type",
    }
}
fn s(v: &V) -> Result<&str> {
    v.as_str().ok_or_else(invalid)
}
fn decimal(v: &V) -> Result<Decimal> {
    Decimal::parse(s(&v["$decimal"])?).map_err(|_| invalid())
}
fn repr(v: &Decimal) -> V {
    json!({"sign":u8::from(v.is_negative()),"digits":v.digits(),"exponent":v.exponent()})
}
fn decimal_arg(v: &mut V) {
    if !v.is_null() {
        *v = v.get("$decimal").cloned().unwrap_or(V::Null);
    }
}
fn price_args(v: &mut V) {
    if let Some(map) = v.as_object_mut() {
        for x in map.values_mut() {
            if !x.is_null() {
                *x = x
                    .get("$decimal")
                    .cloned()
                    .unwrap_or_else(|| json!({"wrong_type":true}));
            }
        }
    }
}
fn sequence(v: &mut V) {
    if let Some(a) = v.get("$tuple") {
        *v = a.clone();
    }
}
fn items(v: &mut V, f: impl Fn(&mut V)) {
    if let Some(a) = v.as_array_mut() {
        for x in a {
            f(x);
        }
    }
}
fn set_if_object(v: &mut V, k: &str, f: impl Fn(&mut V)) {
    if let Some(x) = v.get_mut(k) {
        f(x)
    }
}
fn maker(op: &str, args: &V) -> Result<V> {
    let mut v = args.clone();
    match op {
        "ledger.make_line" => {
            decimal_arg(&mut v["quantity"]);
            price_args(&mut v["unit_price"]);
            price_args(&mut v["declared"]);
            set_if_object(&mut v["ratio"], "rate", decimal_arg);
            set_if_object(&mut v["ratio"], "base_keys", sequence);
            ledger::make_line(&v)
        }
        "ledger.make_snapshot" => {
            sequence(&mut v["lines"]);
            ledger::make_snapshot(&v)
        }
        "ledger.make_import_source" => {
            for k in ["declared_total", "recomputed_total"] {
                if !v[k].is_null() {
                    v[k] = v[k]
                        .get("$decimal")
                        .cloned()
                        .unwrap_or_else(|| json!({"wrong_type":true}));
                }
            }
            sequence(&mut v["findings"]);
            ledger::make_import_source(&v)
        }
        "takeoff.make_item" => {
            sequence(&mut v["refs"]);
            takeoff::make_item(&v)
        }
        "takeoff.make_link" => {
            sequence(&mut v["terms"]);
            items(&mut v["terms"], |t| set_if_object(t, "factor", decimal_arg));
            set_if_object(&mut v["override"], "quantity", decimal_arg);
            takeoff::make_link(&v)
        }
        "takeoff.make_takeoff" => {
            for k in ["items", "links"] {
                sequence(&mut v[k]);
            }
            price_args(&mut v["constants"]);
            takeoff::make_takeoff(&v)
        }
        _ => Err(invalid()),
    }
}
fn call(op: &str, a: &V) -> Result<V> {
    let snap = &a["snapshot"];
    let rec = &a["record"];
    let t = &a["takeoff"];
    match op {
        "money.parse" => Ok(repr(&money::parse(s(&a["raw"])?)?)),
        "money.check" => Ok(repr(&money::check(&decimal(&a["value"])?)?)),
        "money.text" => Ok(money::text(&decimal(&a["value"])?).into()),
        "money.make_policy" => money::make_policy(&a["rounding"], &a["quantum"], &a["total_basis"]),
        "money.round_amount" => Ok(repr(&money::round_amount(
            &decimal(&a["value"])?,
            &a["policy"],
        )?)),
        "money.line_amounts" => {
            let mut prices = a["unit_price"].clone();
            price_args(&mut prices);
            let amounts = money::line_decimals(
                &decimal(&a["quantity"])?,
                &prices,
                &a["policy"],
                a["percent"].as_bool().ok_or_else(invalid)?,
            )?;
            let mut out = json!({});
            for (k, v) in money::AMOUNTS.into_iter().zip(amounts) {
                out[k] = json!(v.as_ref().map(repr));
            }
            Ok(out)
        }
        "ledger.make_line"
        | "ledger.make_snapshot"
        | "ledger.make_import_source"
        | "takeoff.make_item"
        | "takeoff.make_link"
        | "takeoff.make_takeoff" => maker(op, a),
        "ledger.validate_line" => ledger::validate_line(rec),
        "ledger.validate_snapshot" => ledger::validate_snapshot(rec),
        "ledger.validate_import_source" => ledger::validate_import_source(rec),
        "ledger.canonical" => Ok(ledger::canonical(rec)?.into()),
        "ledger.record_id" => Ok(ledger::record_id(rec)?.into()),
        "ledger.derive" => {
            let mut set = a["set_lines"].clone();
            sequence(&mut set);
            let mut remove = a["remove_keys"].clone();
            sequence(&mut remove);
            ledger::derive(&a["parent"], &a["label"], &set, &remove)
        }
        "ledger.diff_keys" => ledger::diff_keys(&a["old"], &a["new"]),
        "ledger.line_amounts" => ledger::line_amounts(&a["line"], &a["policy"]),
        "ledger.snapshot_amounts" => ledger::snapshot_amounts(snap),
        "ledger.ratio_bases" => ledger::ratio_bases(snap),
        "ledger.totals" => ledger::totals(snap),
        "ledger.declared_mismatches" => ledger::declared_mismatches(snap),
        "takeoff.validate_takeoff" => takeoff::validate_takeoff(rec),
        "takeoff.canonical" => Ok(takeoff::canonical(rec)?.into()),
        "takeoff.takeoff_id" => Ok(takeoff::takeoff_id(rec)?.into()),
        "takeoff.evaluate" => {
            Ok(
                takeoff::evaluate(&a["formula"], &a["constants"], &a["digits"], &a["rounding"])?
                    .into(),
            )
        }
        "takeoff.formula_names" => Ok(takeoff::formula_names(&a["formula"])?.into()),
        "takeoff.unit_key" => Ok(takeoff::unit_key(&a["unit"])?.into()),
        "takeoff.item_values" => takeoff::item_values(t),
        "takeoff.line_quantities" => takeoff::line_quantities(t),
        "takeoff.line_basis" => takeoff::line_basis(t),
        "takeoff.check" => takeoff::check(snap, t),
        "takeoff.apply" => takeoff::apply(snap, t, &a["label"]),
        "change.change_table" => change::change_table(
            &a["old"],
            &a["new"],
            a.get("old_takeoff").filter(|v| !v.is_null()),
            a.get("new_takeoff").filter(|v| !v.is_null()),
        ),
        _ => Err(Error {
            code: "UNKNOWN",
            message: "unknown operation",
        }),
    }
}
pub fn apply(op: &str, args: &V) -> V {
    match call(op, args) {
        Ok(v) => json!({"ok":v}),
        Err(e) => json!({"error":if op.starts_with("money."){"ValueError"}else{e.code}}),
    }
}
