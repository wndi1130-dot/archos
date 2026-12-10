use crate::{Options, Outcome, compare::Tally, ledger_case};
use estimate_ledger::{Error, Result as Contract, ledger};
use estimate_store::Ledger;
use serde_json::{Value as V, json};
use std::{
    fs,
    io::{BufRead, BufReader},
    path::Path,
};

fn invalid() -> Error {
    Error {
        code: "INVALID",
        message: "invalid argument type",
    }
}
fn string(v: &V) -> Contract<&str> {
    v.as_str().ok_or_else(invalid)
}
fn invoke(db: &Ledger, op: &str, a: &V) -> Contract<V> {
    match op {
        "store.add_snapshot" => Ok(db
            .add_snapshot(&a["record"], string(&a["created_at"])?)?
            .into()),
        "store.add_import_source" => Ok(db
            .add_import_source(&a["record"], string(&a["created_at"])?)?
            .into()),
        "store.get_snapshot" => db.get_snapshot(string(&a["identifier"])?),
        "store.get_import_source" => db.get_import_source(string(&a["identifier"])?),
        "store.snapshot_ids" => Ok(db.snapshot_ids(string(&a["project"])?)?.into()),
        "store.lock" => db.lock(
            string(&a["project"])?,
            a["ordinal"].as_i64().ok_or_else(invalid)?,
            string(&a["snapshot_id"])?,
            string(&a["reason"])?,
            string(&a["locked_at"])?,
        ),
        "store.locked_chain" => Ok(db.locked_chain(string(&a["project"])?)?.into()),
        _ => Err(Error {
            code: "UNKNOWN",
            message: "unknown store operation",
        }),
    }
}
fn replay_store(work: &Path, index: usize, op: &str, a: &V, state: &V) -> Result<V, String> {
    let dir = work.join(format!("ledger-call-{index}"));
    let p = match state["path"].as_str() {
        Some("db.sqlite") => dir.join("db.sqlite"),
        Some("OneDrive/fake.sqlite") => dir.join("OneDrive").join("fake.sqlite"),
        Some("absent/db.sqlite") => dir.join("absent").join("db.sqlite"),
        _ => return Ok(json!({"error":"INVALID"})),
    };
    fs::create_dir(&dir).map_err(|e| e.to_string())?;
    if let Some(name) = state["image"].as_str() {
        if !name
            .strip_suffix(".db")
            .is_some_and(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
        {
            return Err("잘못된 DB 표본 이름".into());
        }
        fs::copy(work.join("ledger-images").join(name), &p).map_err(|e| e.to_string())?;
    }
    let value = (|| {
        if op == "store.__init__" {
            Ledger::open(&p, a["create"].as_bool().ok_or_else(invalid)?)?;
            Ok(V::Null)
        } else {
            invoke(&Ledger::open(&p, false)?, op, a)
        }
    })();
    Ok(match value {
        Ok(v) => json!({"ok":v}),
        Err(e) => json!({"error":e.code}),
    })
}
fn readback(db: &Ledger, v: &V) -> Contract<V> {
    let ids = db.snapshot_ids("P")?;
    let iid = ledger::record_id(&v["import"])?;
    if ids.len() != 2 {
        return Err(Error {
            code: "INTEGRITY",
            message: "two snapshots required",
        });
    }
    Ok(
        json!({"import":db.get_import_source(&iid)?,"snapshot":db.get_snapshot(&ids[0])?,
    "child":db.get_snapshot(&ids[1])?,"ids":ids,"chain":db.locked_chain("P")?}),
    )
}
fn interop(o: &Options) -> Result<bool, String> {
    let script = o.script("ledger_driver.py");
    let python = |mode: &str| {
        o.python.summary(
            &script,
            &[&o.repo, Path::new(mode), &o.work],
            &o.work.join(mode),
        )
    };
    let expected = python("interop-create")?;
    let inbound = (|| -> Contract<V> {
        let inbound = readback(
            &Ledger::open(o.work.join("python.sqlite"), false)?,
            &expected,
        )?;
        let outbound = Ledger::open(o.work.join("rust.sqlite"), true)?;
        let when = "2026-11-22T00:00:00+09:00";
        outbound.add_import_source(&expected["import"], when)?;
        for (i, field) in ["snapshot", "child"].iter().enumerate() {
            let id = outbound.add_snapshot(&expected[field], when)?;
            outbound.lock("P", i as i64, &id, "합성 검사", when)?;
        }
        Ok(inbound)
    })()
    .map_err(|e| e.to_string())?;
    let bytes = |v: &V| serde_json::to_vec(v).map_err(|e| e.to_string());
    let reference = bytes(&expected)?;
    Ok(bytes(&inbound)? == reference && bytes(&python("interop-read")?)? == reference)
}
pub fn run(o: &Options) -> Result<Outcome, String> {
    let mut outcome = Outcome::new("ledger");
    match interop(o) {
        Ok(true) => {
            outcome.line("SQLite 양방향 파일 열기, 원본·변경·가져오기·잠금 사슬 일치".into())
        }
        Ok(false) => outcome.fail("SQLite 양방향 내용 차이".into()),
        Err(e) => outcome.fail(e),
    }
    let summary = o.python.summary(
        &o.script("ledger_driver.py"),
        &[
            &o.repo,
            Path::new("record"),
            &o.work,
            Path::new(&o.seed.to_string()),
            Path::new(&o.count.to_string()),
        ],
        &o.work.join("ledger-reference"),
    )?;
    outcome.line(format!(
        "기준 시험 {}개, 실패 {}, 오류 {}, 읽을 수 없는 DB 표본 {}",
        summary["tests"], summary["failures"], summary["errors"], summary["unavailable"]
    ));
    if summary["observed_failures"] != 0 {
        outcome.line(format!(
            "기록 중 실패 {}건, 기록 없이 다시 통과한 시간 시험 {}",
            summary["observed_failures"], summary["wall_recovered"]
        ));
    }
    if summary["tests"] != 247
        || summary["failures"] != 0
        || summary["errors"] != 0
        || summary["unavailable"] != 0
    {
        outcome.fail("파이썬 기준 시험 또는 호출 기록 미완료".into());
    }
    let mut tallies: [Tally; 4] = Default::default();
    let mut golden = String::new();
    #[derive(serde::Deserialize)]
    struct Call<'a> {
        group: &'a str,
        op: &'a str,
        args: V,
        #[serde(default)]
        state: V,
        #[serde(borrow)]
        expect: &'a serde_json::value::RawValue,
    }
    let file = fs::File::open(o.work.join("ledger.jsonl")).map_err(|e| e.to_string())?;
    for (i, line) in BufReader::new(file).lines().enumerate() {
        let line = line.map_err(|e| e.to_string())?;
        let r: Call<'_> = serde_json::from_str(&line).map_err(|e| format!("호출 {i}: {e}"))?;
        let group = match r.group {
            "recorded" => 0,
            "fixed" => 1,
            "synthetic" => 2,
            "sqlite" => 3,
            _ => return Err("잘못된 호출 종류".into()),
        };
        let op = r.op;
        let store = op.starts_with("store.");
        let actual = if store {
            replay_store(&o.work, i, op, &r.args, &r.state)?
        } else {
            ledger_case::apply(op, &r.args)
        };
        tallies[group].check(|| format!("{i} {op}"), r.expect.get(), &actual.to_string());
        if group == 1 {
            golden.push_str(&line);
            golden.push('\n');
        }
    }
    for (k, t) in ["recorded", "fixed", "synthetic", "sqlite"]
        .into_iter()
        .zip(&tallies)
    {
        if summary[k].as_u64() != Some(t.total as u64) || t.total == 0 {
            outcome.fail(format!("{k} 기록 수 불일치"));
        }
        outcome.line(format!(
            "{k} {}건 중 바이트 일치 {}, 차이 {}",
            t.total,
            t.same,
            t.different()
        ));
        outcome.absorb(t);
    }
    if summary["synthetic"].as_u64() != Some(o.count as u64) {
        outcome.fail("씨앗 합성 입력 수 불일치".into());
    }
    outcome.golden(
        &o.golden("estimate_ledger", "ledger.jsonl"),
        &golden,
        o.update_golden && outcome.ok,
    )?;
    Ok(outcome)
}
