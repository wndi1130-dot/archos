//! 견적 해석기(`estimate_sheet`)의 동등성 묶음.
//!
//! 1. 기존 파이썬 unittest 묶음을 그대로 돌려 통과를 확인하고, 시험들이 한 호출을 받아 적는다.
//! 2. 받아 적은 호출마다 Rust 결과를 파이썬 결과와 바이트로 견준다.
//! 3. 합성 입력(읽기 보고·변조된 해석 결과)과 손으로 더한 입력을 두 쪽에 넣어 견준다.

use crate::compare::{Golden, Tally, read_case_values, read_outputs, write_lines};
use crate::python::Finished;
use crate::rng::Rng;
use crate::{Options, Outcome, apply_sheet, gen_sheet};
use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// 골든 파일에 싣는 한 건의 크기 상한. 이보다 큰 건(줄 수 상한 시험 따위)은 살아 있는 견주기에서만 본다.
const GOLDEN_LINE_LIMIT: usize = 256 * 1024;
/// 골든 파일에 싣는 합성 입력 수.
const GOLDEN_SYNTHETIC: usize = 60;

#[derive(Deserialize)]
struct Recorded<'a> {
    id: u64,
    test: Option<String>,
    #[serde(rename = "fn")]
    function: String,
    args: Option<Value>,
    #[serde(borrow)]
    expect: Option<&'a RawValue>,
    skip: Option<String>,
}

/// 결과 글의 갈래(통계용): 성공 상태, 오류 글, 참조 코드의 계약 밖 예외.
fn kind_of(function: &str, output: &str) -> String {
    if let Some(rest) = output.strip_prefix("{\"error\":{\"code\":") {
        let message = rest
            .split("\"message\":\"")
            .nth(1)
            .and_then(|m| m.split('"').next())
            .unwrap_or("?");
        return format!("오류 {message}");
    }
    if output.starts_with("{\"crash\":") {
        return format!("파이썬 예외 {output}");
    }
    if function == "ledger_lines" {
        return "장부 줄 성공".to_owned();
    }
    if output.contains("\"status\":\"PARSED\"") {
        "PARSED".to_owned()
    } else {
        "NEEDS_MAPPING".to_owned()
    }
}

fn spread(kinds: &BTreeMap<String, usize>) -> String {
    let mut pairs: Vec<(&String, &usize)> = kinds
        .iter()
        .filter(|(kind, _)| !kind.starts_with("표지:"))
        .collect();
    pairs.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    let shown: Vec<String> = pairs
        .iter()
        .take(14)
        .map(|(kind, count)| format!("{kind} {count}"))
        .collect();
    let more = pairs.len().saturating_sub(14);
    if more > 0 {
        format!("{} 외 {more}갈래", shown.join(", "))
    } else {
        shown.join(", ")
    }
}

/// 합성 입력이 실제로 밟은 갈래를 세는 표지들(파이썬 결과 글에 이 글이 들어 있는 건수).
const FEATURES: [(&str, &str); 16] = [
    ("비율 줄 이음", "\"ratio\":{\"component\""),
    ("비율 줄 못 이음", "RATIO_UNLINKED"),
    ("관급", "OWNER_SUPPLY"),
    ("별도계상", "PRICED_ELSEWHERE"),
    ("빈 몫 0", "BLANK_AS_ZERO"),
    ("이름 이어받기", "NAME_INHERITED"),
    ("합 불일치", "SUM_MISMATCH"),
    ("끝수 이상치", "ROUNDING_OUTLIER"),
    ("끝수 정책 추정", "\"policy\":{"),
    ("머리글 반복", "\"kind\":\"HEADER_REPEAT\""),
    ("제목 2층 이상", "\"kind\":\"HEADING\",\"level\":2"),
    ("중복 줄", "DUPLICATE_LINE"),
    ("실수 정리", "FLOAT_ROUNDED"),
    ("글로 적힌 숫자", "NUMBER_TEXT"),
    ("병합", "\"MERGED\""),
    ("정밀도 초과", "LIMIT: exact"),
];

/// 표지별 건수를 한 줄로.
fn census(kinds: &BTreeMap<String, usize>) -> String {
    let found: Vec<String> = FEATURES
        .iter()
        .map(|(name, _)| {
            format!(
                "{name} {}",
                kinds.get(&format!("표지:{name}")).copied().unwrap_or(0)
            )
        })
        .collect();
    found.join(", ")
}

/// 입력 건들을 파이썬 `eval`에 넣고 Rust 결과와 견준다. 골든 줄(`{"id","fn","args","expect"}`)도 만든다.
fn compare_live(
    options: &Options,
    stem: &str,
    cases: &[(String, Value)],
    golden_kind: Golden,
) -> Result<(Tally, BTreeMap<String, usize>, String), String> {
    let inputs: Vec<String> = cases
        .iter()
        .enumerate()
        .map(|(id, (function, args))| json!({"id": id, "fn": function, "args": args}).to_string())
        .collect();
    let in_path = options.work.join(format!("{stem}_in.jsonl"));
    let out_path = options.work.join(format!("{stem}_python.jsonl"));
    write_lines(&in_path, inputs.iter().map(String::as_str))?;
    let package = options.package();
    options.python.summary(
        &options.script("estimate_sheet_driver.py"),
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
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    let mut golden = String::new();
    for (id, (function, args)) in cases.iter().enumerate() {
        let expected = python
            .get(&(id as u64))
            .ok_or_else(|| format!("{stem} {id}번 결과가 없음"))?;
        let rust = apply_sheet::run(function, args)?;
        tally.check(|| format!("{stem} {id}번 {function}"), expected, &rust);
        *kinds.entry(kind_of(function, expected)).or_default() += 1;
        for (name, marker) in FEATURES {
            if expected.contains(marker) {
                *kinds.entry(format!("표지:{name}")).or_default() += 1;
            }
        }
        golden_kind.push(&mut golden, id, expected, || {
            format!("{{\"id\":{id},\"fn\":\"{function}\",\"args\":{args},\"expect\":{expected}}}")
        });
    }
    Ok((tally, kinds, golden))
}

/// 손으로 더한 입력 파일(`rust/parity/cases/estimate_sheet/*.jsonl`)을 읽는다. 줄마다 `{"fn","args"}`.
fn handwritten(options: &Options) -> Result<Vec<(String, Value)>, String> {
    let folder = options.cases("estimate_sheet");
    let mut cases = Vec::new();
    for (index, value) in read_case_values(&folder)?.into_iter().enumerate() {
        let function = value.get("fn").and_then(Value::as_str);
        let (Some(function), Some(args)) = (function, value.get("args")) else {
            return Err(format!(
                "{}의 {}번째 건에 fn·args가 없음",
                folder.display(),
                index + 1
            ));
        };
        cases.push((function.to_owned(), args.clone()));
    }
    Ok(cases)
}

/// 장부 줄 수 상한(20,000) 둘레의 큰 건. 한 건이 수 MB라 파일로 두지 않고 돌 때마다 만든다.
/// 상한 오류(LIMIT)와 형상 오류(INVALID) 가운데 줄 차례로 먼저 걸리는 쪽이 나야 한다.
fn big_cases() -> Vec<(String, Value)> {
    let roles = [
        "NUMBER",
        "CODE",
        "NAME",
        "SPEC",
        "UNIT",
        "QUANTITY",
        "MATERIAL_PRICE",
        "MATERIAL_AMOUNT",
        "LABOR_PRICE",
        "LABOR_AMOUNT",
        "EXPENSE_PRICE",
        "EXPENSE_AMOUNT",
        "TOTAL_PRICE",
        "TOTAL_AMOUNT",
        "NOTE",
    ];
    let by_role = |filled: &[(&str, Value)]| -> Value {
        let mut map = serde_json::Map::new();
        for role in roles {
            let value = filled.iter().find(|(name, _)| *name == role);
            map.insert(
                role.to_owned(),
                value.map_or(Value::Null, |(_, value)| value.clone()),
            );
        }
        Value::Object(map)
    };
    let item = |row: u32| {
        json!({
            "row": row, "kind": "ITEM", "level": null, "title": null, "path": [],
            "values": by_role(&[
                ("NAME", json!(format!("fake-품목{row}"))),
                ("UNIT", json!("m")),
                ("QUANTITY", json!("1")),
            ]),
            "price_basis": "UNKNOWN", "line_key": format!("L{row:024x}"), "flags": [],
        })
    };
    let items = |count: u32| -> Vec<Value> { (2..2 + count).map(item).collect() };
    let parsed = |rows: Vec<Value>| {
        json!({
            "format": "parts-estimate-sheet-1", "status": "PARSED", "sheet": "fake-내역서",
            "header_rows": [1, 1], "header_source": "GIVEN",
            "mapping": by_role(&[("NAME", json!("A")), ("UNIT", json!("B")), ("QUANTITY", json!("C"))]),
            "mapping_source": "GIVEN", "columns": [], "rows": rows, "checks": [],
            "rounding": {"policy": null, "samples": 0, "explained": 0},
            "totals": {"declared_total": null, "recomputed_total": null, "difference": null},
            "findings": [],
        })
    };
    let bad_row = json!({"row": 1});
    let with_bad_at = |count: u32, at: usize| {
        let mut rows = items(count);
        rows.insert(at.min(rows.len()), bad_row.clone());
        rows
    };
    let source = json!("a".repeat(64));
    [
        items(20_000),                   // 상한 딱: 20,000줄 성공
        items(20_001),                   // 상한 넘음: LIMIT
        with_bad_at(20_001, usize::MAX), // 20,001번째 품목 뒤의 틀린 줄보다 LIMIT가 먼저
        with_bad_at(20_001, 10),         // 앞쪽의 틀린 줄이 LIMIT보다 먼저
        with_bad_at(20_000, usize::MAX), // 상한 안이면 틀린 줄의 INVALID
    ]
    .into_iter()
    .map(|rows| {
        (
            "ledger_lines".to_owned(),
            json!({"parsed": parsed(rows), "import_source": source}),
        )
    })
    .collect()
}

/// 합성 입력: 읽기 보고로 `parse_sheet`를, 그 Rust 결과(그대로·변조)로 `ledger_lines`를 시험한다.
fn synthetic(options: &Options) -> Vec<(String, Value)> {
    let mut rng = Rng::new(options.seed ^ 0x7368_6565);
    let mut cases = Vec::with_capacity(options.count * 2);
    for _ in 0..options.count {
        let args = gen_sheet::parse_case(&mut rng);
        let null = Value::Null;
        let part = |key: &str| args.get(key).unwrap_or(&null);
        let parsed = estimate_sheet::parse_sheet(
            part("report"),
            part("sheet"),
            part("header_rows"),
            part("mapping"),
        );
        cases.push(("parse_sheet".to_owned(), args.clone()));
        // 해석이 된 시트만 장부 변환에 넣는다. 결과가 파이썬과 다르면 앞의 parse_sheet 건에서 드러난다.
        let usable = parsed
            .ok()
            .filter(|parsed| parsed.status == "PARSED" || rng.chance(10));
        let Some(parsed) = usable.and_then(|parsed| serde_json::to_value(parsed).ok()) else {
            continue;
        };
        let parsed = if rng.chance(60) {
            gen_sheet::tamper(&mut rng, parsed)
        } else {
            parsed
        };
        let import_source = match rng.below(20) {
            0 => json!("A".repeat(64)),
            1 => json!("abc"),
            2 => Value::Null,
            _ => json!("a".repeat(64)),
        };
        cases.push((
            "ledger_lines".to_owned(),
            json!({"parsed": parsed, "import_source": import_source}),
        ));
    }
    cases
}

/// 묶음을 돌린다.
///
/// # Errors
/// 파이썬을 돌리지 못하거나 파일을 읽고 쓰지 못하면 까닭을 돌려준다.
fn only_recorded_wall_failure(code: i32, summary: &Value) -> bool {
    code == 1
        && summary["tests"] == 241
        && summary["failures"] == 1
        && summary["errors"] == 0
        && summary["wall_failure_ns"].as_u64().is_some()
}

pub fn run(options: &Options) -> Result<Outcome, String> {
    let mut outcome = Outcome::new("estimate-sheet");
    let script = options.script("estimate_sheet_driver.py");
    let package = options.package();

    // 1. 기존 시험 묶음을 돌리며 받아 적기
    let recorded_path = options.work.join("estimate_sheet_recorded.jsonl");
    let finished = options.python.run(
        &script,
        &[
            Path::new("record"),
            package.as_path(),
            recorded_path.as_path(),
        ],
        &options.work.join("estimate_sheet_record"),
    );
    let (code, stdout) = match finished {
        Ok(Finished::Exited {
            code: Some(code @ (0 | 1)),
            stdout,
        }) => (code, stdout),
        Ok(_) => {
            outcome.fail("파이썬 기록 프로세스의 정상 종료·시험 실패 요약을 얻지 못함".into());
            return Ok(outcome);
        }
        Err(message) => {
            outcome.fail(format!("파이썬 기존 시험 묶음이 통과하지 못함 — {message}"));
            return Ok(outcome);
        }
    };
    let Some(summary) = stdout
        .lines()
        .last()
        .and_then(|last| serde_json::from_str::<Value>(last).ok())
        .filter(|v| {
            ["tests", "failures", "errors", "calls", "recorded"]
                .iter()
                .all(|k| v[k].as_u64().is_some())
        })
    else {
        outcome.fail("파이썬 기준 시험의 완료 요약이 없거나 손상됨".into());
        return Ok(outcome);
    };
    let reference_ok =
        code == 0 && summary["tests"] == 241 && summary["failures"] == 0 && summary["errors"] == 0;
    if only_recorded_wall_failure(code, &summary) {
        outcome.line(format!("기록 중 시간 단언 실패 {} ns. 같은 시험 전체를 호출 기록 없이 새 파이썬에서 재측정한다.",summary["wall_failure_ns"]));
        match options.python.summary(
            &script,
            &[Path::new("native-wall"), package.as_path()],
            &options.work.join("estimate_sheet_native_wall"),
        ) {
            Ok(native)
                if native["tests"] == 1
                    && native["failures"] == 0
                    && native["errors"] == 0
                    && native["parse_ns"].as_u64().is_some() =>
            {
                outcome.line(format!(
                    "원본 단독 시간·후속 기능 단언 통과 {} ns",
                    native["parse_ns"]
                ));
            }
            Ok(native) => outcome.fail(format!("원본 시간 시험 완료 근거 부족 {native}")),
            Err(error) => outcome.fail(format!("원본 시간 시험 미통과 — {error}")),
        }
    } else if !reference_ok {
        outcome.fail(format!("파이썬 기준 시험 종료 {code}, 실패 {}, 오류 {} ({}). 작성이 끝난 호출 기록과 독립 입력을 계속 비교한다.",
            summary["failures"],summary["errors"],options.work.join("estimate_sheet_record.err").display()));
    }
    let update_golden = options.update_golden && reference_ok;
    outcome.line(format!(
        "파이썬 기존 시험 {}개 실행(실패 {}, 오류 {}), 시험이 한 호출 {}건 가운데 JSON으로 옮길 수 있는 것 {}건",
        summary["tests"], summary["failures"], summary["errors"], summary["calls"], summary["recorded"]
    ));

    // 2. 받아 적은 호출을 Rust에 다시 넣기
    let text = std::fs::read_to_string(&recorded_path)
        .map_err(|e| format!("{}: {e}", recorded_path.display()))?;
    let mut tally = Tally::default();
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    let mut skipped: BTreeMap<String, usize> = BTreeMap::new();
    let mut tests: BTreeSet<String> = BTreeSet::new();
    let mut golden = String::new();
    let mut too_big = 0;
    for (number, line) in text.lines().enumerate() {
        let case: Recorded<'_> = serde_json::from_str(line)
            .map_err(|e| format!("{} {}번째 줄: {e}", recorded_path.display(), number + 1))?;
        match (&case.args, case.expect, &case.skip) {
            (Some(args), Some(expect), _) => {
                let rust = apply_sheet::run(&case.function, args)?;
                let test = case.test.clone().unwrap_or_default();
                tally.check(
                    || format!("받아 적은 {}번 {} ({test})", case.id, case.function),
                    expect.get(),
                    &rust,
                );
                *kinds
                    .entry(kind_of(&case.function, expect.get()))
                    .or_default() += 1;
                tests.insert(test);
                if line.len() < GOLDEN_LINE_LIMIT {
                    golden.push_str(line);
                    golden.push('\n');
                } else {
                    too_big += 1;
                }
            }
            (_, _, Some(reason)) => *skipped.entry(reason.clone()).or_default() += 1,
            _ => {
                return Err(format!(
                    "{} {}번째 줄에 args도 skip도 없음",
                    recorded_path.display(),
                    number + 1
                ));
            }
        }
    }
    if summary["recorded"].as_u64() != Some(tally.total as u64)
        || summary["calls"].as_u64() != Some((tally.total + skipped.values().sum::<usize>()) as u64)
    {
        return Err("견적 해석기 호출 기록과 완료 요약의 건수가 다름".into());
    }
    outcome.line(format!(
        "받아 적은 호출 {}건(시험 {}개에서): 같음 {}, 다름 {}",
        tally.total,
        tests.len(),
        tally.same,
        tally.different()
    ));
    outcome.line(format!("  결과 갈래: {}", spread(&kinds)));
    if !skipped.is_empty() {
        let reasons: Vec<String> = skipped
            .iter()
            .map(|(reason, count)| format!("{reason} {count}"))
            .collect();
        outcome.line(format!(
            "  JSON으로 옮길 수 없어 견주지 않은 호출: {}",
            reasons.join(", ")
        ));
    }
    outcome.absorb(&tally);
    outcome.golden(
        &options.golden("estimate_sheet", "recorded.jsonl"),
        &golden,
        update_golden,
    )?;
    if too_big > 0 {
        outcome.line(format!(
            "  (한 건이 {}KiB를 넘는 {too_big}건은 골든에 싣지 않고 여기서만 견줌)",
            GOLDEN_LINE_LIMIT / 1024
        ));
    }

    // 3. 합성 입력
    let cases = synthetic(options);
    let (tally, kinds, golden) = compare_live(
        options,
        "estimate_sheet_synthetic",
        &cases,
        Golden::WithInputs(GOLDEN_SYNTHETIC),
    )?;
    outcome.line(format!(
        "합성 입력 {}건(씨앗 {}): 같음 {}, 다름 {}",
        tally.total,
        options.seed,
        tally.same,
        tally.different()
    ));
    outcome.line(format!("  결과 갈래: {}", spread(&kinds)));
    outcome.line(format!("  밟은 갈래(건수): {}", census(&kinds)));
    outcome.absorb(&tally);
    outcome.golden(
        &options.golden("estimate_sheet", "synthetic.jsonl"),
        &golden,
        update_golden,
    )?;

    // 4. 손으로 더한 입력
    let cases = handwritten(options)?;
    if cases.is_empty() {
        outcome.line("손으로 더한 입력: 없음".to_owned());
    } else {
        let (tally, kinds, golden) = compare_live(
            options,
            "estimate_sheet_handwritten",
            &cases,
            Golden::ExpectOnly,
        )?;
        outcome.line(format!(
            "손으로 더한 입력 {}건: 같음 {}, 다름 {}",
            tally.total,
            tally.same,
            tally.different()
        ));
        outcome.line(format!("  결과 갈래: {}", spread(&kinds)));
        outcome.absorb(&tally);
        outcome.golden(
            &options.golden("estimate_sheet", "handwritten.expect.jsonl"),
            &golden,
            update_golden,
        )?;
    }

    // 5. 줄 수 상한 둘레의 큰 건(골든에 싣지 않는다)
    let cases = big_cases();
    let (tally, kinds, _) =
        compare_live(options, "estimate_sheet_big", &cases, Golden::WithInputs(0))?;
    outcome.line(format!(
        "줄 수 상한 둘레의 큰 건 {}건: 같음 {}, 다름 {}",
        tally.total,
        tally.same,
        tally.different()
    ));
    outcome.line(format!("  결과 갈래: {}", spread(&kinds)));
    outcome.absorb(&tally);
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_remeasurement_requires_a_single_identified_timing_assertion() {
        let event =
            json!({"tests":241,"failures":1,"errors":0,"wall_failure_ns":31_138_064_600u64});
        assert!(only_recorded_wall_failure(1, &event));
        assert!(!only_recorded_wall_failure(0, &event));
        for (key, value) in [
            ("tests", json!(240)),
            ("failures", json!(2)),
            ("errors", json!(1)),
            ("wall_failure_ns", Value::Null),
        ] {
            let mut other = event.clone();
            other[key] = value;
            assert!(!only_recorded_wall_failure(1, &other));
        }
    }

    #[test]
    fn handwritten_sheet_case_requires_function_and_arguments() {
        let mut options = crate::parse_args(std::iter::empty()).unwrap();
        options.repo = crate::create_run_dir(&options.work).unwrap();
        let cases = options.cases("estimate_sheet");
        std::fs::create_dir_all(&cases).unwrap();
        for line in [r#"{"args":[]}"#, r#"{"fn":"parse_sheet"}"#] {
            std::fs::write(cases.join("bad.jsonl"), line).unwrap();
            assert!(handwritten(&options).unwrap_err().contains("fn·args"));
        }
    }

    #[test]
    fn output_kinds() {
        let error = r#"{"error":{"code":"INVALID","message":"INVALID: invalid range"}}"#;
        assert_eq!(kind_of("parse_sheet", error), "오류 INVALID: invalid range");
        assert_eq!(
            kind_of("parse_sheet", r#"{"format":"x","status":"PARSED"}"#),
            "PARSED"
        );
        assert_eq!(
            kind_of("parse_sheet", r#"{"format":"x","status":"NEEDS_MAPPING"}"#),
            "NEEDS_MAPPING"
        );
        assert_eq!(kind_of("ledger_lines", "[]"), "장부 줄 성공");
        assert!(kind_of("ledger_lines", r#"{"crash":"TypeError"}"#).starts_with("파이썬 예외"));
    }

    #[test]
    fn big_cases_straddle_the_line_limit() {
        let cases = big_cases();
        let outcome = |index: usize| {
            let (function, args) = &cases[index];
            crate::apply_sheet::run(function, args).unwrap()
        };
        let limit = r#"{"error":{"code":"LIMIT","message":"LIMIT: too many ledger lines"}}"#;
        let invalid = r#"{"error":{"code":"INVALID","message":"INVALID: invalid row fields"}}"#;
        assert_eq!(outcome(0).matches("\"line_key\"").count(), 20_000);
        assert_eq!(outcome(1), limit);
        assert_eq!(outcome(2), limit);
        assert_eq!(outcome(3), invalid);
        assert_eq!(outcome(4), invalid);
    }
}
