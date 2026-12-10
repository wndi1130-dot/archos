//! 파이썬 3.13의 `decimal`이 낸 결과를 파이썬 없이 다시 견준다.
//!
//! 골든 파일은 동등성 틀(`cargo run -p parity -- decimal --update-golden`)이 실제 파이썬 결과로 쓴다.
//! 한 줄은 `{"case": 셈, "expect": 파이썬 결과}`이고, 문맥은 참조 코드의 `_context`(정밀도 60)다.

// 시험 도우미 함수는 실패를 panic으로 알린다(clippy의 시험 예외가 `#[test]` 함수 밖 도우미에는 닿지 않는다).
#![allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]

#[path = "../../parity/src/apply_decimal.rs"]
mod apply_decimal;

use serde::Deserialize;
use serde_json::Value;
use serde_json::value::RawValue;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Deserialize)]
struct Line<'a> {
    case: Value,
    #[serde(borrow)]
    expect: &'a RawValue,
}

fn golden(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("golden")
        .join(name)
}

/// 골든 파일의 셈마다 결과를 견주고 (셈 이름별 건수, 신호가 난 건수)를 돌려준다.
fn replay(name: &str) -> (BTreeMap<String, usize>, usize) {
    let path = golden(name);
    let recorded = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let mut per_op: BTreeMap<String, usize> = BTreeMap::new();
    let mut signals = 0;
    for (number, line) in recorded.lines().enumerate() {
        let parsed: Line<'_> = serde_json::from_str(line)
            .unwrap_or_else(|error| panic!("{name} {}번째 줄: {error}", number + 1));
        let result = apply_decimal::run(&parsed.case)
            .unwrap_or_else(|error| panic!("{name} {}번째 줄: {error}", number + 1));
        assert_eq!(
            result,
            parsed.expect.get(),
            "{name} {}번째 줄 {}",
            number + 1,
            parsed.case
        );
        *per_op
            .entry(parsed.case["op"].as_str().unwrap_or("?").to_owned())
            .or_default() += 1;
        signals += usize::from(result.starts_with("{\"signal\""));
    }
    (per_op, signals)
}

/// 무작위 셈(읽기·쓰기·견주기·더하기·빼기·곱하기·자리 맞춤·지수 옮기기)의 결과와 신호가 파이썬과 같다.
#[test]
fn random_operations_match_python() {
    let (per_op, signals) = replay("ops.jsonl");
    // 골든이 모든 셈과 신호 갈래를 실제로 담고 있는지 본다.
    for op in [
        "parse", "format", "cmp", "add", "sub", "mul", "quantize", "scaleb",
    ] {
        assert!(
            per_op.get(op).copied().unwrap_or(0) >= 50,
            "{op} 건이 너무 적다: {per_op:?}"
        );
    }
    assert!(signals >= 100, "신호 건이 너무 적다: {signals}");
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

/// 손으로 더한 셈(`rust/parity/cases/decimal/`)의 결과가 파이썬과 같다.
#[test]
fn handwritten_operations_match_python() {
    let count = replay_handwritten("decimal", |line| {
        let case: Value = serde_json::from_str(line).unwrap();
        apply_decimal::run(&case).unwrap()
    });
    assert!(count >= 1000, "손으로 더한 셈이 너무 적다: {count}건");
}
