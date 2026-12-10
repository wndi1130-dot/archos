//! 바닥 크레이트 둘의 동등성 묶음: 글 다루기(`pytext`)와 정확한 10진수(`pydecimal`).

use crate::compare::{Golden, Tally, read_case_values, read_outputs, write_lines};
use crate::rng::Rng;
use crate::{Options, Outcome, apply_decimal, apply_text, gen_small};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

/// 골든 파일에 싣는 무작위 건수 상한(저장소를 가볍게 두려고).
const GOLDEN_CASES: usize = 3000;

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// 줄 `[코드, …]`의 코드 포인트.
fn code_of(line: &str) -> Option<u32> {
    line.strip_prefix('[')?.split(',').next()?.parse().ok()
}

/// 글들을 파이썬 `eval`에 넣고 Rust 결과와 견준다. 골든 줄(`{"text","expect"}`)도 만든다.
fn text_batch(
    options: &Options,
    stem: &str,
    texts: &[String],
    golden_kind: Golden,
) -> Result<(Tally, String), String> {
    let inputs: Vec<String> = texts
        .iter()
        .map(|text| serde_json::to_string(text).map_err(|e| e.to_string()))
        .collect::<Result<_, _>>()?;
    let in_path = options.work.join(format!("{stem}_in.jsonl"));
    let out_path = options.work.join(format!("{stem}_python.jsonl"));
    write_lines(&in_path, inputs.iter().map(String::as_str))?;
    options.python.summary(
        &options.script("text_driver.py"),
        &[Path::new("eval"), in_path.as_path(), out_path.as_path()],
        &options.work.join(stem),
    )?;
    let python_text =
        std::fs::read_to_string(&out_path).map_err(|e| format!("{}: {e}", out_path.display()))?;
    let python: Vec<&str> = python_text.lines().collect();
    if python.len() != texts.len() {
        return Err(format!(
            "{stem}: 보낸 {}줄, 받은 {}줄",
            texts.len(),
            python.len()
        ));
    }
    let mut tally = Tally::default();
    let mut golden = String::new();
    for (index, (text, expected)) in texts.iter().zip(&python).enumerate() {
        tally.check(
            || format!("글 {index} {text:?}"),
            expected,
            &apply_text::eval_line(text),
        );
        golden_kind.push(&mut golden, index, expected, || {
            format!("{{\"text\":{},\"expect\":{expected}}}", inputs[index])
        });
    }
    Ok((tally, golden))
}

/// 글 다루기: 모든 코드 포인트를 훑고, 무작위 글과 손으로 더한 글로 정규화·대소문자·공백 처리를 견준다.
///
/// # Errors
/// 파이썬을 돌리지 못하거나 파일을 읽고 쓰지 못하면 까닭을 돌려준다.
pub fn text(options: &Options) -> Result<Outcome, String> {
    let mut outcome = Outcome::new("text");

    // 1. 모든 코드 포인트
    let sweep_path = options.work.join("text_sweep_python.jsonl");
    let summary = options.python.summary(
        &options.script("text_driver.py"),
        &[Path::new("sweep"), sweep_path.as_path()],
        &options.work.join("text_sweep"),
    )?;
    let python_text = std::fs::read_to_string(&sweep_path)
        .map_err(|e| format!("{}: {e}", sweep_path.display()))?;
    let python: BTreeMap<u32, &str> = python_text
        .lines()
        .filter_map(|line| Some((code_of(line)?, line)))
        .collect();
    let rust_lines: Vec<String> = apply_text::sweep().collect();
    let rust: BTreeMap<u32, &str> = rust_lines
        .iter()
        .filter_map(|line| Some((code_of(line)?, line.as_str())))
        .collect();
    let mut tally = Tally::default();
    let codes: BTreeSet<u32> = python.keys().chain(rust.keys()).copied().collect();
    for code in &codes {
        let python_line = python.get(code).copied().unwrap_or("(기본)");
        let rust_line = rust.get(code).copied().unwrap_or("(기본)");
        tally.check(|| format!("U+{code:04X}"), python_line, rust_line);
    }
    let unicode = summary["unicode"].as_str().unwrap_or("?");
    outcome.line(format!(
        "코드 포인트 훑기(유니코드 {unicode} / 파이썬 {}): 기본과 다른 글자 {}개 가운데 같음 {}, 다름 {}",
        summary["python"].as_str().unwrap_or("?"),
        tally.total,
        tally.same,
        tally.different()
    ));
    outcome.absorb(&tally);
    let digest = format!(
        "{} lines={} unicode={unicode}\n",
        hex(&Sha256::digest(python_text.as_bytes())),
        python.len()
    );
    outcome.golden(
        &options.golden("pytext", "sweep.sha256"),
        &digest,
        options.update_golden,
    )?;

    // 2. 무작위 글
    let mut rng = Rng::new(options.seed ^ 0x7465_7874);
    let texts: Vec<String> = (0..options.count)
        .map(|_| gen_small::text_case(&mut rng))
        .collect();
    let (tally, golden) = text_batch(
        options,
        "text_strings",
        &texts,
        Golden::WithInputs(GOLDEN_CASES),
    )?;
    outcome.line(format!(
        "무작위 글 {}건: 같음 {}, 다름 {}",
        tally.total,
        tally.same,
        tally.different()
    ));
    outcome.absorb(&tally);
    outcome.golden(
        &options.golden("pytext", "strings.jsonl"),
        &golden,
        options.update_golden,
    )?;

    // 3. 손으로 더한 글(줄마다 JSON 글 하나)
    let extra: Vec<String> = read_case_values(&options.cases("text"))?
        .iter()
        .filter_map(|value| value.as_str().map(str::to_owned))
        .collect();
    if extra.is_empty() {
        outcome.line("손으로 더한 글: 없음".to_owned());
    } else {
        let (tally, golden) = text_batch(options, "text_handwritten", &extra, Golden::ExpectOnly)?;
        outcome.line(format!(
            "손으로 더한 글 {}건: 같음 {}, 다름 {}",
            tally.total,
            tally.same,
            tally.different()
        ));
        outcome.absorb(&tally);
        outcome.golden(
            &options.golden("pytext", "handwritten.expect.jsonl"),
            &golden,
            options.update_golden,
        )?;
    }
    Ok(outcome)
}

/// 셈들을 파이썬 `eval`에 넣고 Rust 결과와 견준다. 골든 줄(`{"case","expect"}`)도 만든다.
fn decimal_batch(
    options: &Options,
    stem: &str,
    cases: &[Value],
    golden_kind: Golden,
) -> Result<(Tally, BTreeMap<String, usize>, String), String> {
    let inputs: Vec<String> = cases.iter().map(Value::to_string).collect();
    let in_path = options.work.join(format!("{stem}_in.jsonl"));
    let out_path = options.work.join(format!("{stem}_python.jsonl"));
    write_lines(&in_path, inputs.iter().map(String::as_str))?;
    let package = options.package();
    options.python.summary(
        &options.script("decimal_driver.py"),
        &[
            Path::new("eval"),
            package.as_path(),
            in_path.as_path(),
            out_path.as_path(),
        ],
        &options.work.join(stem),
    )?;
    let python = read_outputs(&out_path)?;
    let mut tally = Tally::default();
    let mut golden = String::new();
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    for (index, case) in cases.iter().enumerate() {
        let expected = python
            .get(&(index as u64))
            .ok_or_else(|| format!("{stem} {index}번 결과가 없음"))?;
        let rust = apply_decimal::run(case)?;
        tally.check(|| format!("셈 {}", inputs[index]), expected, &rust);
        let marker =
            rust.starts_with("{\"signal\"") || rust == "\"invalid\"" || rust == "\"special\"";
        let kind = if marker {
            rust.clone()
        } else {
            "값".to_owned()
        };
        *kinds.entry(kind).or_default() += 1;
        golden_kind.push(&mut golden, index, expected, || {
            format!("{{\"case\":{},\"expect\":{expected}}}", inputs[index])
        });
    }
    Ok((tally, kinds, golden))
}

fn spread(kinds: &BTreeMap<String, usize>) -> String {
    let parts: Vec<String> = kinds
        .iter()
        .map(|(kind, count)| format!("{kind} {count}"))
        .collect();
    parts.join(", ")
}

/// 정확한 10진수: 무작위 셈과 손으로 더한 셈(읽기·견주기·더하기·곱하기·자리 맞춤·지수 옮기기·쓰기)을 견준다.
///
/// # Errors
/// 파이썬을 돌리지 못하거나 파일을 읽고 쓰지 못하면 까닭을 돌려준다.
pub fn decimal(options: &Options) -> Result<Outcome, String> {
    let mut outcome = Outcome::new("decimal");
    let mut rng = Rng::new(options.seed ^ 0x6465_6369);
    let cases: Vec<Value> = (0..options.count)
        .map(|index| gen_small::decimal_case(&mut rng, index as u64))
        .collect();
    let (tally, kinds, golden) =
        decimal_batch(options, "decimal", &cases, Golden::WithInputs(GOLDEN_CASES))?;
    outcome.line(format!(
        "무작위 셈 {}건: 같음 {}, 다름 {}",
        tally.total,
        tally.same,
        tally.different()
    ));
    outcome.line(format!("  결과 갈래(Rust 쪽): {}", spread(&kinds)));
    outcome.absorb(&tally);
    outcome.golden(
        &options.golden("pydecimal", "ops.jsonl"),
        &golden,
        options.update_golden,
    )?;

    // 손으로 더한 셈(줄마다 셈 하나, id는 여기서 차례대로 붙인다)
    let mut extra = read_case_values(&options.cases("decimal"))?;
    for (index, case) in extra.iter_mut().enumerate() {
        if let Some(map) = case.as_object_mut() {
            map.insert("id".to_owned(), Value::from(index as u64));
        }
    }
    if extra.is_empty() {
        outcome.line("손으로 더한 셈: 없음".to_owned());
    } else {
        let (tally, kinds, golden) =
            decimal_batch(options, "decimal_handwritten", &extra, Golden::ExpectOnly)?;
        outcome.line(format!(
            "손으로 더한 셈 {}건: 같음 {}, 다름 {}",
            tally.total,
            tally.same,
            tally.different()
        ));
        outcome.line(format!("  결과 갈래(Rust 쪽): {}", spread(&kinds)));
        outcome.absorb(&tally);
        outcome.golden(
            &options.golden("pydecimal", "handwritten.expect.jsonl"),
            &golden,
            options.update_golden,
        )?;
    }
    Ok(outcome)
}
