use crate::{Options, Outcome, compare::Tally, xlsx_case, xlsx_reader_case, xlsx_sheet_case};
use serde::Deserialize;
use serde_json::{Value, value::RawValue};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{BufRead, BufReader},
    path::Path,
};

#[derive(Deserialize)]
struct Recorded<'a> {
    group: &'a str,
    label: &'a str,
    data: &'a str,
    limits: Value,
    sheet: Value,
    #[serde(borrow)]
    expect: &'a RawValue,
}
pub fn run(options: &Options, sheet: bool) -> Result<Outcome, String> {
    let name = if sheet { "xlsx-sheet" } else { "xlsx" };
    let output = options.work.join(format!("{name}.jsonl"));
    let seed = options.seed.to_string();
    let count = options.count.to_string();
    let summary = options.python.summary(
        &options.script("xlsx_driver.py"),
        &[
            &options.repo,
            Path::new(name),
            Path::new(&seed),
            Path::new(&count),
            &output,
        ],
        &options.work.join(name),
    )?;
    let mut outcome = Outcome::new(name);
    outcome.line(format!("기준 시험 {}개, 실패 {}, 오류 {}, 실제 호출 {}건, Rust 바이트 인자로 표현할 수 없는 호출 {}건",
        summary["tests"],summary["failures"],summary["errors"],summary["calls"],summary["nonbytes"]));
    if summary["tests"] != 78 || summary["errors"] != 0 || summary["failures"] != 0 {
        outcome.fail("파이썬 기준 시험 결과를 확인할 것".into());
    }
    let mut recorded = Tally::default();
    let mut fixed = Tally::default();
    let mut generated = Tally::default();
    let mut golden = String::new();
    let mut live_only = 0;
    for line in BufReader::new(File::open(&output).map_err(|e| e.to_string())?).lines() {
        let line = line.map_err(|e| e.to_string())?;
        let r: Recorded<'_> = serde_json::from_str(&line).map_err(|e| e.to_string())?;
        let tally = match r.group {
            "recorded" => &mut recorded,
            "fixed" => &mut fixed,
            "synthetic" => &mut generated,
            other => return Err(format!("잘못된 XLSX 입력 묶음 {other}")),
        };
        let data = xlsx_case::bytes(r.data)?;
        let actual = if sheet {
            xlsx_sheet_case::interpret(&data, &r.limits, &r.sheet)?
        } else {
            xlsx_reader_case::reader(&data, &r.limits)
        };
        tally.check(|| r.label.to_string(), r.expect.get(), &actual);
        if r.group == "synthetic" {
            continue;
        }
        if r.data.len() > 512 * 1024 {
            live_only += 1;
            continue;
        }
        if r.expect.get().len() > 64 * 1024 {
            let digest: String = Sha256::digest(r.expect.get().as_bytes())
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            let mut v: Value = serde_json::from_str(&line).map_err(|e| e.to_string())?;
            v.as_object_mut().ok_or("잘못된 기록")?.remove("expect");
            v["expect_sha256"] = digest.into();
            golden.push_str(&v.to_string());
        } else {
            golden.push_str(&line);
        }
        golden.push('\n');
    }
    let total = recorded.total + fixed.total + generated.total;
    let byte_calls = summary["calls"]
        .as_u64()
        .and_then(|n| n.checked_sub(summary["nonbytes"].as_u64()?))
        .ok_or("판독기 호출 수 누락")?;
    if summary["rows"].as_u64() != Some(total as u64)
        || byte_calls == 0
        || (!sheet && recorded.total as u64 != byte_calls)
        || (recorded.total as u64) < byte_calls
        || fixed.total != 20
        || generated.total != options.count
    {
        return Err("XLSX 입력 기록 수와 재실행 수가 다름".into());
    }
    for (kind, tally) in [
        ("기존 호출", &recorded),
        ("고정 합성", &fixed),
        ("씨앗 합성", &generated),
    ] {
        outcome.line(format!(
            "{kind} {}건 중 바이트 일치 {}, 차이 {}",
            tally.total,
            tally.same,
            tally.different()
        ));
        outcome.absorb(tally);
    }
    outcome.line(format!(
        "입력이 256 KiB를 넘어 실시간에만 견준 기존 호출 {live_only}건"
    ));
    let krate = if sheet { "xlsx_sheet" } else { "xlsx_read" };
    if outcome.ok {
        outcome.golden(
            &options.golden(krate, &format!("{name}.jsonl")),
            &golden,
            options.update_golden,
        )?;
    }
    Ok(outcome)
}
