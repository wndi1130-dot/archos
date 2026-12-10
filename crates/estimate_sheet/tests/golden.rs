//! 파이썬 참조(`parts_estimate_sheet_20261015/estimate_sheet.py`)가 낸 결과를 파이썬 없이 다시 견준다.
//!
//! 골든 파일은 동등성 틀(`cargo run -p parity -- estimate-sheet --update-golden`)이 실제 파이썬 결과로 쓴다.
//!
//! * `recorded.jsonl`: 파이썬 기존 시험 묶음(241개)을 돌리며 받아 적은 `parse_sheet`·`ledger_lines` 호출.
//!   파이썬 시험의 단언이 보는 값은 모두 이 결과 안에 있으므로, 결과가 바이트까지 같으면 그 단언도 성립한다.
//! * `synthetic.jsonl`: 씨앗이 정해진 합성 입력의 앞부분.
//! * `handwritten.expect.jsonl`: 손으로 더한 입력(`rust/parity/cases/estimate_sheet/*.jsonl`)의 파이썬 결과.

// 시험 도우미 함수는 실패를 panic으로 알린다(clippy의 시험 예외가 `#[test]` 함수 밖 도우미에는 닿지 않는다).
#![allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]

#[path = "../../parity/src/apply_sheet.rs"]
mod apply_sheet;

use serde::Deserialize;
use serde_json::Value;
use serde_json::value::RawValue;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

#[derive(Deserialize)]
struct Line<'a> {
    test: Option<String>,
    #[serde(rename = "fn")]
    function: String,
    args: Value,
    /// 파이썬 결과. 다시 직렬화하지 않고 쓴 그대로의 글로 견준다.
    #[serde(borrow)]
    expect: &'a RawValue,
}

fn golden(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("golden")
        .join(name)
}

/// 골든 파일의 모든 건을 돌려 견주고 (건수, 파이썬 시험 이름들)을 돌려준다.
fn replay(name: &str) -> (usize, BTreeSet<String>) {
    let path = golden(name);
    let recorded = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let mut tests = BTreeSet::new();
    let mut count = 0;
    for (number, line) in recorded.lines().enumerate() {
        let at = number + 1;
        let case: Line<'_> = serde_json::from_str(line)
            .unwrap_or_else(|error| panic!("{name} {at}번째 줄: {error}"));
        let rust = apply_sheet::run(&case.function, &case.args)
            .unwrap_or_else(|error| panic!("{name} {at}번째 줄: {error}"));
        assert_eq!(
            rust,
            case.expect.get(),
            "{name} {at}번째 줄 ({}, {:?})",
            case.function,
            case.test
        );
        tests.extend(case.test);
        count += 1;
    }
    (count, tests)
}

/// 파이썬 기존 시험이 한 호출의 결과가 모두 같다.
#[test]
fn recorded_python_test_calls_match() {
    let (count, tests) = replay("recorded.jsonl");
    // 받아 적은 642건 가운데 256KiB를 넘는 5건은 골든에 없다(동등성 틀이 살아 있는 파이썬과 견준다).
    assert_eq!(count, 637, "받아 적은 호출 수가 바뀌었다");
    // 파이썬 시험 241개 가운데 234개가 호출을 남기고, 그중 2개(줄 수 상한·3천 줄 속도)는 큰 건뿐이라 골든에 없다.
    assert_eq!(tests.len(), 232, "호출을 남긴 파이썬 시험 수가 바뀌었다");
}

/// 합성 입력의 결과가 모두 같다.
#[test]
fn synthetic_inputs_match() {
    let (count, _) = replay("synthetic.jsonl");
    assert_eq!(count, 60);
}

#[derive(Deserialize)]
struct Expect<'a> {
    #[serde(borrow)]
    expect: &'a RawValue,
}

/// 손으로 더한 입력 파일들(`rust/parity/cases/<묶음>/*.jsonl`, 이름 차례)의 빈 줄 아닌 줄.
/// 동등성 틀이 읽는 차례와 같아야 `handwritten.expect.jsonl`의 줄과 짝이 맞는다.
fn handwritten_lines(suite: &str) -> Vec<String> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("parity")
        .join("cases")
        .join(suite);
    let Ok(entries) = std::fs::read_dir(&folder) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries.map(|entry| entry.unwrap().path()).collect();
    paths.retain(|path| path.extension().is_some_and(|ext| ext == "jsonl"));
    paths.sort();
    let mut lines = Vec::new();
    for path in paths {
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        lines.extend(
            text.lines()
                .filter(|line| !line.trim().is_empty())
                .map(str::to_owned),
        );
    }
    lines
}

/// 손으로 더한 입력마다 `run`의 결과를 골든의 파이썬 결과와 견주고 건수를 돌려준다.
fn replay_handwritten(suite: &str, run: impl Fn(&str) -> String) -> usize {
    let lines = handwritten_lines(suite);
    let path = golden("handwritten.expect.jsonl");
    if lines.is_empty() && !path.exists() {
        return 0;
    }
    let recorded = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let expects: Vec<&str> = recorded.lines().collect();
    assert_eq!(
        lines.len(),
        expects.len(),
        "손으로 더한 입력과 골든의 건수가 다르다 — 동등성 틀을 --update-golden으로 다시 돌린다"
    );
    for (number, (line, expect)) in lines.iter().zip(expects).enumerate() {
        let expect: Expect<'_> = serde_json::from_str(expect)
            .unwrap_or_else(|error| panic!("골든 {}번째 줄: {error}", number + 1));
        assert_eq!(
            run(line),
            expect.expect.get(),
            "손으로 더한 {}번째 건 {}",
            number + 1,
            line.chars().take(300).collect::<String>()
        );
    }
    lines.len()
}

/// 손으로 더한 입력(`rust/parity/cases/estimate_sheet/`, 새 눈 검증자들이 지은 경계 입력)의 결과가 모두 같다.
#[test]
fn handwritten_inputs_match() {
    let count = replay_handwritten("estimate_sheet", |line| {
        let case: Value = serde_json::from_str(line).unwrap();
        let function = case["fn"].as_str().unwrap();
        apply_sheet::run(function, &case["args"]).unwrap()
    });
    assert!(count >= 700, "손으로 더한 입력이 너무 적다: {count}건");
}
