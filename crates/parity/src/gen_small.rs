//! 합성 입력 만들기: 10진수 셈과 글 다루기.

use crate::rng::Rng;
use serde_json::{Value, json};

fn digits(rng: &mut Rng, count: i64) -> String {
    (0..count)
        .map(|_| char::from(b'0' + u8::try_from(rng.below(10)).unwrap_or(0)))
        .collect()
}

/// 크기가 묶인 수 글(자릿수 60 안팎까지, 지수 ±40 안).
fn bounded_number(rng: &mut Rng) -> String {
    let sign = *rng.pick(&["", "", "", "-", "+"]).unwrap_or(&"");
    let whole_len = *rng
        .pick(&[1, 1, 2, 3, 6, 15, 16, 28, 40, 59, 60, 61])
        .unwrap_or(&1);
    let whole = digits(rng, whole_len);
    match rng.below(10) {
        0..=3 => format!("{sign}{whole}"),
        4..=6 => {
            let fraction_len = *rng.pick(&[1, 2, 3, 12, 13, 20, 30, 59, 60]).unwrap_or(&1);
            let fraction = digits(rng, fraction_len);
            format!("{sign}{whole}.{fraction}")
        }
        7 => format!(
            "{sign}0.{}{}",
            "0".repeat(usize::try_from(rng.below(20)).unwrap_or(0)),
            digits(rng, 3)
        ),
        _ => {
            let e = rng.between(-40, 40);
            let fraction_len = rng.between(0, 20);
            let fraction = digits(rng, fraction_len);
            let mark = if rng.chance(50) { "E" } else { "e" };
            let plus = if e >= 0 && rng.chance(50) { "+" } else { "" };
            format!("{sign}{whole}.{fraction}{mark}{plus}{e}")
        }
    }
}

const EXTREME_EXPONENTS: [&str; 16] = [
    "999999",
    "1000000",
    "-999999",
    "-1000000",
    "-1000058",
    "-1000059",
    "999940",
    "999941",
    "999999999999999999",
    "1000000000000000000",
    "-999999999999999999",
    "-1999999999999999997",
    "-1999999999999999998",
    "99999999999999999999999",
    "-99999999999999999999999",
    "600000",
];

/// 지수가 한계 근처인 수 글.
fn extreme_number(rng: &mut Rng) -> String {
    let coefficient = rng.word(&[
        "1",
        "0",
        "9.99",
        "10",
        "0.1",
        "123456789",
        "-5",
        "-0",
        "99999",
    ]);
    format!("{coefficient}E{}", rng.word(&EXTREME_EXPONENTS))
}

const ODD_NUMBERS: [&str; 44] = [
    "",
    " ",
    "0",
    "-0",
    "0.00",
    "0E+5",
    "0E-20",
    "00.0e5",
    "NaN",
    "nan",
    "sNaN",
    "-nan123",
    "nanx",
    "Infinity",
    "-Inf",
    "+infinity",
    "infinit",
    "abc",
    "1,000",
    "1 2",
    "--1",
    "+-1",
    ".",
    "1e",
    "1e+",
    "e5",
    ".5",
    "5.",
    "0x10",
    "１２３",
    "１２．５",
    " 12 ",
    "\u{1f}7\u{3000}",
    "1_000",
    "_1_",
    "1__0.0_1",
    "\u{0663}\u{0664}",
    "1\u{a0}2",
    "\u{00b2}",
    "1.2.3",
    "1e5.0",
    "1e5e6",
    "0.5E-0",
    "1E+0007",
];

/// 수 글 하나: 보통 수, 한계 지수, 이상한 꼴이 섞인다.
pub fn number(rng: &mut Rng) -> String {
    match rng.below(20) {
        0..=14 => bounded_number(rng),
        15..=16 => extreme_number(rng),
        _ => rng.word(&ODD_NUMBERS).to_owned(),
    }
}

/// 10진수 셈 한 건.
pub fn decimal_case(rng: &mut Rng, id: u64) -> Value {
    let exact = rng.chance(50);
    let mode = rng.word(&["DOWN", "HALF_UP", "HALF_EVEN", "FLOOR"]);
    match rng.below(20) {
        0..=3 => json!({"id": id, "op": "parse", "exact": exact, "a": number(rng)}),
        4..=5 => json!({"id": id, "op": "format", "exact": exact, "a": bounded_number(rng)}),
        6..=7 => json!({"id": id, "op": "cmp", "exact": exact, "a": number(rng), "b": number(rng)}),
        8..=10 => {
            let op = rng.word(&["add", "sub"]);
            json!({"id": id, "op": op, "exact": exact, "a": number(rng), "b": number(rng)})
        }
        11..=13 => {
            json!({"id": id, "op": "mul", "exact": exact, "a": number(rng), "b": number(rng)})
        }
        14..=17 => {
            let n = if rng.chance(85) {
                rng.between(-30, 8)
            } else {
                *rng.pick(&[-1_000_058, -1_000_059, 999_999, 1_000_000, -200, 61, 100])
                    .unwrap_or(&0)
            };
            json!({"id": id, "op": "quantize", "exact": exact, "a": number(rng), "n": n, "mode": mode})
        }
        _ => {
            let n = if rng.chance(85) {
                rng.between(-15, 15)
            } else {
                *rng.pick(&[
                    2_000_118, 2_000_119, -2_000_118, -2_000_119, 999_999, -999_999,
                ])
                .unwrap_or(&0)
            };
            json!({"id": id, "op": "scaleb", "exact": exact, "a": number(rng), "n": n})
        }
    }
}

/// 글 다루기에서 결과가 갈리기 쉬운 글자들.
const TRICKY: [&str; 60] = [
    " ",
    "\t",
    "\n",
    "\r",
    "\u{0b}",
    "\u{0c}",
    "\u{1c}",
    "\u{1d}",
    "\u{1e}",
    "\u{1f}",
    "\u{85}",
    "\u{a0}",
    "\u{1680}",
    "\u{2003}",
    "\u{2028}",
    "\u{2029}",
    "\u{202f}",
    "\u{205f}",
    "\u{3000}",
    "\u{200b}",
    "\u{feff}",
    "ß",
    "ẞ",
    "İ",
    "ı",
    "ŉ",
    "ǰ",
    "ΐ",
    "ſ",
    "Σ",
    "ς",
    "σ",
    "ﬁ",
    "ﬆ",
    "Ǆ",
    "ǅ",
    "\u{13a0}",
    "\u{ab70}",
    "\u{19b}",
    "\u{a7dc}",
    "\u{1c89}",
    "\u{10d50}",
    "①",
    "㉮",
    "Ⅻ",
    "ⅻ",
    "㎡",
    "％",
    "（",
    "１",
    "Ａ",
    "ａ",
    "ｶﾞ",
    "\u{0301}",
    "\u{0327}",
    "\u{0323}",
    "\u{1100}",
    "\u{1161}",
    "\u{11a8}",
    "\u{3099}",
];

const PLAIN: [&str; 24] = [
    "a", "B", "z", "0", "9", ".", "-", "(", ")", "[", "가", "각", "힣", "공", "종", "ㄱ", "ㅏ",
    "é", "É", "ñ", "Ω", "я", "中", "\u{f900}",
];

/// 정규화·대소문자·공백 처리를 시험할 무작위 글.
pub fn text_case(rng: &mut Rng) -> String {
    let length = rng.below(10);
    let mut out = String::new();
    for _ in 0..length {
        match rng.below(10) {
            0..=3 => out.push_str(rng.word(&TRICKY)),
            4..=7 => out.push_str(rng.word(&PLAIN)),
            8 => {
                // 기본 다국어 평면의 아무 글자(서러게이트는 건너뛴다)
                if let Some(c) = char::from_u32(u32::try_from(rng.below(0x1_0000)).unwrap_or(0x20))
                {
                    out.push(c);
                }
            }
            _ => {
                if let Some(c) =
                    char::from_u32(u32::try_from(0x1_0000 + rng.below(0x2_0000)).unwrap_or(0x20))
                {
                    out.push(c);
                }
            }
        }
    }
    out
}
