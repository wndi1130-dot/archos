use crate::sheet::Grid;
use serde_json::{Value, json};

pub fn finding(kind: &str, sheet: &str, address: &str, detail: &str) -> Value {
    json!({"kind":kind,"sheet":sheet,"ref":address,"detail":detail})
}
fn external(qualifier: &str) -> bool {
    qualifier
        .strip_prefix('[')
        .and_then(|q| q.split_once(']'))
        .is_some_and(|(idx, _)| !idx.is_empty() && idx.bytes().all(|c| c.is_ascii_digit()))
}
fn references(formula: &str) -> (bool, bool) {
    let bytes = formula.as_bytes();
    let (mut cross, mut outside) = (false, false);
    let (mut i, mut start) = (0, 0);
    while i < bytes.len() {
        let mut qualifier = "";
        match bytes[i] {
            quote @ (b'"' | b'\'') => {
                i += 1;
                let begin = i;
                while i < bytes.len() {
                    if bytes[i] == quote {
                        if bytes.get(i + 1) == Some(&quote) {
                            i += 2;
                            continue;
                        }
                        let end = i;
                        i += 1;
                        if quote == b'\'' && bytes.get(i) == Some(&b'!') {
                            qualifier = &formula[begin..end];
                            i += 1;
                        }
                        break;
                    }
                    i += 1;
                }
                start = i;
            }
            b'!' => {
                qualifier = &formula[start..i];
                i += 1;
                start = i;
            }
            c if b" \t\n\r+-*/^&=<>%(),;{}".contains(&c) => {
                i += 1;
                start = i;
            }
            _ => i += 1,
        }
        if !qualifier.is_empty() {
            if external(qualifier) {
                outside = true
            } else {
                cross = true
            }
        }
    }
    (cross, outside)
}
fn float_noise(number: &str) -> bool {
    let mantissa = number
        .split(['e', 'E'])
        .next()
        .unwrap_or_default()
        .trim_start_matches(['+', '-']);
    let digits = mantissa.replace('.', "");
    digits.trim_matches('0').len() > 15
}
pub fn summarize(name: &str, state: &str, grid: &Grid, out: &mut Vec<Value>) -> (usize, usize) {
    if state != "visible" {
        out.push(finding("HIDDEN_SHEET", name, "", state));
    }
    for (kind, refs, count) in [
        ("MERGED_CELLS", &grid.merged, grid.merged.len()),
        ("HIDDEN_ROWS", &grid.rows, grid.row_count as usize),
        ("HIDDEN_COLUMNS", &grid.cols, grid.col_count as usize),
    ] {
        if let Some(address) = refs.first() {
            out.push(finding(kind, name, address, &count.to_string()));
        }
    }
    let mut counts = [0; 5];
    let mut refs = [""; 5];
    let mut formulas = 0;
    for c in &grid.cells {
        let formula = c["formula"].as_str();
        formulas += usize::from(formula.is_some());
        let (cross, ext) = formula
            .filter(|s| s.contains('!'))
            .map(references)
            .unwrap_or_default();
        let matches = [
            formula.is_some() && c["value"].is_null(),
            cross,
            ext,
            c["type"] == "ERROR" && !c["value"].is_null(),
            c["type"] == "NUMBER" && c["value"].as_str().is_some_and(float_noise),
        ];
        for (i, matched) in matches.into_iter().enumerate().filter(|(_, b)| *b) {
            if matched && counts[i] == 0 {
                refs[i] = c["ref"].as_str().unwrap_or_default();
            }
            counts[i] += 1;
        }
    }
    for (i, kind) in [
        "FORMULA_WITHOUT_CACHE",
        "CROSS_SHEET_REF",
        "EXTERNAL_LINK",
        "ERROR_VALUE",
        "FLOAT_NOISE",
    ]
    .iter()
    .enumerate()
    {
        if counts[i] > 0 {
            out.push(finding(kind, name, refs[i], &counts[i].to_string()));
        }
    }
    (formulas, counts[0])
}
