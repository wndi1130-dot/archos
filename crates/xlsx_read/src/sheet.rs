use crate::{
    Limits, Result,
    cells::{boolean, cell, uint},
    invalid, limit,
    xml::{self, MAIN, Node, Visit},
};
use serde_json::Value;
const MAX_ROW: u32 = 1_048_576;
const MAX_COL: u32 = 16_384;

fn row_number(s: &str) -> Option<u32> {
    (!s.starts_with('0') && s.len() <= 7 && s.bytes().all(|b| b.is_ascii_digit()))
        .then(|| s.parse().ok())
        .flatten()
}
fn position(s: &str) -> Result<(u32, u32)> {
    let n = s.bytes().take_while(u8::is_ascii_uppercase).count();
    let bad = || invalid("셀 주소가 올바르지 않습니다");
    if !(1..=3).contains(&n) {
        return Err(bad());
    }
    let column = s[..n]
        .bytes()
        .fold(0, |v, c| v * 26 + u32::from(c - b'A' + 1));
    let row = row_number(&s[n..]).ok_or_else(bad)?;
    if column > MAX_COL || row > MAX_ROW {
        return Err(invalid("셀 주소가 시트 범위를 넘었습니다"));
    }
    Ok((row, column))
}
fn letters(mut col: u32) -> String {
    let mut chars = Vec::new();
    while col > 0 {
        col -= 1;
        chars.push(char::from(b'A' + (col % 26) as u8));
        col /= 26;
    }
    chars.into_iter().rev().collect()
}
fn intervals(mut pairs: Vec<(u32, u32)>, label: impl Fn(u32) -> String) -> (Vec<String>, u32) {
    pairs.sort_unstable();
    let mut runs: Vec<(u32, u32)> = Vec::new();
    for (a, b) in pairs {
        if let Some((_, end)) = runs.last_mut()
            && a <= *end + 1
        {
            *end = (*end).max(b);
        } else {
            runs.push((a, b));
        }
    }
    (
        runs.iter()
            .map(|&(a, b)| format!("{}:{}", label(a), label(b)))
            .collect(),
        runs.iter().map(|(a, b)| b - a + 1).sum(),
    )
}
#[derive(Default)]
pub struct Grid {
    pub cells: Vec<Value>,
    pub merged: Vec<String>,
    pub rows: Vec<String>,
    pub cols: Vec<String>,
    pub row_count: u32,
    pub col_count: u32,
}
fn path(stack: &[Node], names: &[&str]) -> bool {
    stack.len() == names.len() + 1 && stack[1..].iter().zip(names).all(|(n, k)| n.is(MAIN, k))
}
pub fn read(
    raw: &[u8],
    strings: &[String],
    formats: usize,
    limits: &Limits,
    used: &mut u64,
    expanded_bytes: &mut u64,
) -> Result<Grid> {
    let mut grid = Grid::default();
    let mut row = 0;
    let mut previous_col = 0;
    let mut rows = Vec::new();
    let mut cols = Vec::new();
    xml::walk(raw, Some((MAIN, "worksheet")), |event| {
        match event {
            Visit::Start(stack, n) if path(stack, &["sheetData"]) && n.is(MAIN, "row") => {
                let r = match n.attr("r") {
                    None => row + 1,
                    Some(s) => {
                        row_number(s).ok_or_else(|| invalid("행 번호가 올바르지 않습니다"))?
                    }
                };
                if r <= row || r > MAX_ROW {
                    return Err(invalid("행 번호의 차례 또는 범위가 올바르지 않습니다"));
                }
                row = r;
                previous_col = 0;
                if boolean(n.attr("hidden"))? {
                    rows.push((r, r));
                }
            }
            Visit::Start(stack, n) if path(stack, &["sheetData", "row"]) && n.is(MAIN, "c") => {
                *used += 1;
                if *used > limits.cells {
                    return Err(limit("통합문서 셀 수 상한을 넘었습니다"));
                }
                return Ok(3);
            }
            Visit::End(stack, n) if path(stack, &["sheetData", "row"]) && n.is(MAIN, "c") => {
                let (col, address) = match n.attr("r") {
                    None => {
                        let c = previous_col + 1;
                        if c > MAX_COL {
                            return Err(invalid("셀 열 번호가 시트 범위를 넘었습니다"));
                        }
                        (c, format!("{}{row}", letters(c)))
                    }
                    Some(s) => {
                        let (r, c) = position(s)?;
                        if r != row {
                            return Err(invalid("셀 주소와 행 번호가 다릅니다"));
                        }
                        (c, s.into())
                    }
                };
                if col <= previous_col {
                    return Err(invalid("셀 열 번호가 엄격히 늘어나지 않습니다"));
                }
                previous_col = col;
                if let Some(c) = cell(
                    n,
                    (row, col),
                    address,
                    strings,
                    formats,
                    limits,
                    expanded_bytes,
                )? {
                    grid.cells.push(c);
                }
            }
            Visit::End(stack, n) if path(stack, &["cols"]) && n.is(MAIN, "col") => {
                let a = uint(n.attr("min"))?;
                let b = uint(n.attr("max"))?;
                if a == 0 || a > b || b > u64::from(MAX_COL) {
                    return Err(invalid("열 구간이 올바르지 않습니다"));
                }
                if boolean(n.attr("hidden"))? {
                    cols.push((a as u32, b as u32));
                }
            }
            Visit::End(stack, n) if path(stack, &["mergeCells"]) && n.is(MAIN, "mergeCell") => {
                let r = n.attr("ref").unwrap_or_default();
                let (a, b) = r
                    .split_once(':')
                    .filter(|(_, b)| !b.contains(':'))
                    .ok_or_else(|| invalid("병합 주소가 올바르지 않습니다"))?;
                let (r1, c1) = position(a)?;
                let (r2, c2) = position(b)?;
                if r1 > r2 || c1 > c2 {
                    return Err(invalid("병합 구간의 차례가 올바르지 않습니다"));
                }
                grid.merged.push(r.into());
            }
            _ => {}
        }
        Ok(0)
    })?;
    (grid.rows, grid.row_count) = intervals(rows, |x| x.to_string());
    (grid.cols, grid.col_count) = intervals(cols, letters);
    Ok(grid)
}
