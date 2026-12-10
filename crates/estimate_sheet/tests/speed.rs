//! 큰 시트에서의 결과와 걸린 시간. 파이썬 시험 `Speed.test_three_thousand_items`(test_estimate_sheet.py)와
//! `Speed.test_three_thousand_false_candidates_and_six_thousand_items`(fix59_9f2)를 옮긴 것이다.
//!
//! 파이썬 시험은 엑셀 파일을 만들어 형제 부품(엑셀 칸 읽기)으로 읽지만, 그 부품은 아직 옮기지 않았다.
//! 여기서는 같은 꼴의 읽기 보고를 바로 만든다(A~M열 표준 서식, 3~4행 두 줄 머리글).
//! 시간 한도는 파이썬 시험과 같은 값(60초·20초)이다 — 느려졌는지가 아니라 멎지 않는지를 본다.

// 시험 도우미 함수는 실패를 panic으로 알린다(clippy의 시험 예외가 `#[test]` 함수 밖 도우미에는 닿지 않는다).
#![allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]

use serde_json::{Value, json};
use std::time::Instant;

const NAME: &str = "fake-내역서";
const SOURCE_ID: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn text(cells: &mut Vec<Value>, row: u32, column: u32, value: &str) {
    cells.push(
        json!({"row": row, "column": column, "type": "STRING", "value": value, "formula": null}),
    );
}

fn number(cells: &mut Vec<Value>, row: u32, column: u32, value: &str) {
    cells.push(
        json!({"row": row, "column": column, "type": "NUMBER", "value": value, "formula": null}),
    );
}

/// 파이썬 시험 도우미 `std_rows`의 앞 네 행: 제목, 공사명, 두 줄 머리글.
fn head(cells: &mut Vec<Value>) {
    text(cells, 1, 1, "fake-신축공사 공종별 내역서");
    text(cells, 2, 1, "공사명 : fake-신축공사");
    let upper = [
        "품   명",
        "규 격",
        "단 위",
        "수 량",
        "재 료 비",
        "",
        "노 무 비",
        "",
        "경　비",
        "",
        "합 계",
        "",
        "비 고",
    ];
    let lower = [
        "", "", "", "", "단 가", "금 액", "단 가", "금 액", "단 가", "금 액", "단 가", "금 액", "",
    ];
    for (row, labels) in [(3, upper), (4, lower)] {
        for (column, label) in (1u32..).zip(labels) {
            if !label.is_empty() {
                text(cells, row, column, label);
            }
        }
    }
}

fn report(cells: Vec<Value>) -> Value {
    let merged = [
        "A1:M1", "A3:A4", "B3:B4", "C3:C4", "D3:D4", "E3:F3", "G3:H3", "I3:J3", "K3:L3", "M3:M4",
    ];
    json!({"format": "parts-xlsx-read-1", "sheets": [{
        "name": NAME, "kind": "WORKSHEET", "cells": cells,
        "merged": merged, "hidden_rows": [], "hidden_columns": [],
    }]})
}

/// 파이썬 시험 도우미 `line`: 성분 금액은 수량×단가를 원 미만 버림, 합계는 세 성분의 합.
/// 수량은 반(0.5) 단위로 준다(`doubled` = 수량×2). 금액 넷(재료·노무·경비·합계)을 돌려준다.
fn line(
    cells: &mut Vec<Value>,
    row: u32,
    name: &str,
    spec: Option<&str>,
    unit: &str,
    doubled: u64,
    prices: [u64; 3],
) -> [u64; 4] {
    text(cells, row, 1, name);
    if let Some(spec) = spec {
        text(cells, row, 2, spec);
    }
    text(cells, row, 3, unit);
    let quantity = if doubled.is_multiple_of(2) {
        (doubled / 2).to_string()
    } else {
        format!("{}.5", doubled / 2)
    };
    number(cells, row, 4, &quantity);
    let amounts = prices.map(|price| doubled * price / 2);
    for (index, (price, amount)) in prices.iter().zip(amounts).enumerate() {
        let column = 5 + 2 * u32::try_from(index).expect("three components");
        number(cells, row, column, &price.to_string());
        number(cells, row, column + 1, &amount.to_string());
    }
    let total = amounts.iter().sum::<u64>();
    number(cells, row, 11, &prices.iter().sum::<u64>().to_string());
    number(cells, row, 12, &total.to_string());
    [amounts[0], amounts[1], amounts[2], total]
}

/// 파이썬 시험 도우미 `summary`: 이름과 금액 넷.
fn summary(cells: &mut Vec<Value>, row: u32, name: &str, amounts: [i64; 4]) {
    text(cells, row, 1, name);
    for (column, amount) in [6, 8, 10, 12].into_iter().zip(amounts) {
        number(cells, row, column, &amount.to_string());
    }
}

#[test]
fn three_thousand_items() {
    let mut cells = Vec::new();
    head(&mut cells);
    let mut row = 5;
    for group in 0..30u64 {
        text(
            &mut cells,
            row,
            1,
            &format!("{}. fake-공종{group}", group + 1),
        );
        row += 1;
        let mut sums = [0u64; 4];
        for index in 0..100u64 {
            let name = format!("fake-품목{group}-{index}");
            let spec = format!("fake-규격{index}");
            let amounts = line(
                &mut cells,
                row,
                &name,
                Some(&spec),
                "m",
                2 * index + 3,
                [1000 + index, 7 * index, 13],
            );
            for (sum, amount) in sums.iter_mut().zip(amounts) {
                *sum += amount;
            }
            row += 1;
        }
        summary(
            &mut cells,
            row,
            "소 계",
            sums.map(|sum| i64::try_from(sum).expect("small sum")),
        );
        row += 1;
    }
    let report = report(cells);

    let started = Instant::now();
    let parsed = estimate_sheet::parse_sheet(&report, &json!(NAME), &Value::Null, &Value::Null)
        .expect("parse_sheet");
    let parsed_json = serde_json::to_value(&parsed).expect("serialize");
    let lines =
        estimate_sheet::ledger_lines(&parsed_json, &json!(SOURCE_ID)).expect("ledger_lines");
    let elapsed = started.elapsed();

    assert_eq!(parsed.status, "PARSED");
    assert_eq!(lines.len(), 3000);
    assert_eq!(parsed.checks.len(), 30 * 4);
    assert!(parsed.checks.iter().all(|check| check.difference == "0"));
    assert!(elapsed.as_secs() < 60, "{elapsed:?}");
}

#[test]
fn three_thousand_false_candidates_and_six_thousand_items() {
    let mut cells = Vec::new();
    head(&mut cells);
    let mut row = 5;
    for index in 0..3000u32 {
        // 앞 합계처럼 보이지만 금액이 맞지 않는 줄(재료비·합계 금액 -1) 뒤에 품목 둘
        summary(
            &mut cells,
            row,
            &format!("fake-wrong-{index}"),
            [-1, 0, 0, -1],
        );
        line(
            &mut cells,
            row + 1,
            &format!("fake-a-{index}"),
            None,
            "kg",
            2,
            [1, 0, 0],
        );
        line(
            &mut cells,
            row + 2,
            &format!("fake-b-{index}"),
            None,
            "kg",
            2,
            [2, 0, 0],
        );
        row += 3;
    }
    let report = report(cells);

    let started = Instant::now();
    let parsed = estimate_sheet::parse_sheet(&report, &json!(NAME), &Value::Null, &Value::Null)
        .expect("parse_sheet");
    let elapsed = started.elapsed();

    assert!(elapsed.as_secs() < 20, "{elapsed:?}");
    assert_eq!(parsed.status, "PARSED");
    assert_eq!(parsed.rows.len(), 9000);
    let count =
        |kind: estimate_sheet::RowKind| parsed.rows.iter().filter(|row| row.kind == kind).count();
    assert_eq!(count(estimate_sheet::RowKind::Item), 6000);
    assert_eq!(count(estimate_sheet::RowKind::Unclear), 3000);
    let unclear: Vec<_> = parsed
        .findings
        .iter()
        .filter(|finding| finding.kind == "UNCLEAR_ROW")
        .collect();
    assert_eq!(unclear.len(), 1);
    assert_eq!(
        (unclear[0].reference.as_str(), unclear[0].detail.as_str()),
        ("5:5", "3000")
    );
    assert!(parsed.checks.is_empty());
}
