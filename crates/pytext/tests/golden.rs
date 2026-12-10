//! 파이썬 3.13(`str`·`unicodedata`, 유니코드 15.1.0)이 낸 결과를 파이썬 없이 다시 견준다.
//!
//! 골든 파일은 동등성 틀(`cargo run -p parity -- text --update-golden`)이 실제 파이썬 결과로 쓴다.

// 시험 도우미 함수는 실패를 panic으로 알린다(clippy의 시험 예외가 `#[test]` 함수 밖 도우미에는 닿지 않는다).
#![allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]

#[path = "../../parity/src/apply_text.rs"]
mod apply_text;

use serde::Deserialize;
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

fn golden(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("golden")
        .join(name)
}

fn read(name: &str) -> String {
    let path = golden(name);
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// 서러게이트를 뺀 모든 코드 포인트의 casefold·upper·isspace·10진 값·NFC·NFKC가 파이썬과 같다.
#[test]
fn every_code_point_matches_python() {
    let recorded = read("sweep.sha256");
    let expected = recorded
        .split_whitespace()
        .next()
        .expect("sweep.sha256 is empty");
    let mut hasher = Sha256::new();
    let mut lines = 0;
    for line in apply_text::sweep() {
        hasher.update(line.as_bytes());
        hasher.update(b"\n");
        lines += 1;
    }
    let mut digest = String::new();
    for byte in hasher.finalize() {
        write!(digest, "{byte:02x}").unwrap();
    }
    assert_eq!(
        digest, expected,
        "코드 포인트 훑기 결과가 파이썬과 다르다({lines}줄)"
    );
    assert!(
        recorded.contains(&format!("lines={lines} ")),
        "줄 수가 다르다: {recorded}"
    );
    assert!(recorded.contains(&format!("unicode={}", pytext::UNICODE_VERSION)));
}

#[derive(Deserialize)]
struct Line<'a> {
    text: String,
    #[serde(borrow)]
    expect: &'a RawValue,
}

/// 골든 파일의 글마다 NFC·NFKC·casefold·upper·strip·split 결과를 견주고 건수를 돌려준다.
fn replay(name: &str) -> usize {
    let recorded = read(name);
    let mut count = 0;
    for (number, line) in recorded.lines().enumerate() {
        let case: Line<'_> = serde_json::from_str(line)
            .unwrap_or_else(|error| panic!("{name} {}번째 줄: {error}", number + 1));
        assert_eq!(
            apply_text::eval_line(&case.text),
            case.expect.get(),
            "{name} {}번째 줄 {:?}",
            number + 1,
            case.text
        );
        count += 1;
    }
    count
}

/// 무작위 글의 결과가 파이썬과 같다.
#[test]
fn random_strings_match_python() {
    let count = replay("strings.jsonl");
    assert!(count >= 1000, "골든이 너무 적다: {count}건");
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

/// 손으로 더한 글(`rust/parity/cases/text/`)의 결과가 파이썬과 같다.
#[test]
fn handwritten_strings_match_python() {
    let count = replay_handwritten("text", |line| {
        let text: String = serde_json::from_str(line).unwrap();
        apply_text::eval_line(&text)
    });
    assert!(count >= 200, "손으로 더한 글이 너무 적다: {count}건");
}
