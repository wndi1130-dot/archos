//! 합성 입력 만들기: 내역서 읽기 보고(`parse_sheet` 인자)와 변조된 해석 결과(`ledger_lines` 인자).
//!
//! 값은 모두 지어낸 것이다. 실제 내역서를 닮게 만들되(두 줄 머리글, 제목·품목·소계·합계, 끝수 정책,
//! 관급 표시, 비율 줄 수식) 일부러 어긋난 것(틀린 합, 이상한 숫자 글, 깨진 수식, 틀린 형상)도 섞는다.
//! 옳은 답을 아는 것이 목적이 아니라, 두 구현이 같은 입력에 같은 답을 내는지 보는 것이 목적이다.

use crate::rng::Rng;
use pydecimal::{Context, Decimal, Rounding};
use serde_json::{Map, Value, json};

const LOOSE: Context = Context {
    precision: 60,
    emin: -999_999,
    emax: 999_999,
    rounding: Rounding::HalfEven,
    trap_inexact: false,
};

const SHEET: &str = "fake-내역서";

fn dec(text: &str) -> Decimal {
    Decimal::parse(text).unwrap_or_else(|_| Decimal::zero())
}

fn plain(value: &Decimal) -> String {
    if value.is_zero() {
        return "0".to_owned();
    }
    let text = value.format_f();
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        text
    }
}

fn add(a: &Decimal, b: &Decimal) -> Decimal {
    LOOSE.add(a, b).unwrap_or_else(|_| Decimal::zero())
}

fn times(a: &Decimal, b: &Decimal) -> Decimal {
    LOOSE.mul(a, b).unwrap_or_else(|_| Decimal::zero())
}

fn rounded(value: &Decimal, exponent: i64, rounding: Rounding) -> Decimal {
    LOOSE
        .quantize(value, exponent, rounding)
        .unwrap_or_else(|_| value.clone())
}

fn letters(mut number: u32) -> String {
    let mut out = Vec::new();
    while number > 0 {
        out.push(char::from(
            b'A' + u8::try_from((number - 1) % 26).unwrap_or(0),
        ));
        number = (number - 1) / 26;
    }
    out.iter().rev().collect()
}

fn cell(row: u32, column: u32, kind: &str, value: Value, formula: Value) -> Value {
    json!({"row": row, "column": column, "type": kind, "value": value, "formula": formula})
}

fn text(row: u32, column: u32, value: &str) -> Value {
    cell(row, column, "STRING", json!(value), Value::Null)
}

/// 끝수 정책: 방식과 단위의 지수. `None`이면 끝수를 정리하지 않는다.
type Policy = Option<(Rounding, i64)>;

/// 열 배치. 몫은 재료·노무·경비·합계 차례다.
struct Plan {
    number: Option<u32>,
    code: Option<u32>,
    name: u32,
    spec: Option<u32>,
    unit: u32,
    quantity: u32,
    price: [Option<u32>; 4],
    amount: [Option<u32>; 4],
    note: Option<u32>,
    rate: Option<u32>,
    mark: Option<u32>,
}

/// 만든 품목 줄 하나(뒤의 소계·앞 합계·비율 줄이 참조한다).
struct Item {
    row: u32,
    amounts: [Option<String>; 4],
    mark: String,
}

struct Builder<'a> {
    rng: &'a mut Rng,
    plan: Plan,
    policy: Policy,
    cells: Vec<Value>,
    merged: Vec<String>,
    items: Vec<Item>,
    recent: [Decimal; 4],
    all: [Decimal; 4],
    row: u32,
}

const NOUNS: [&str; 16] = [
    "레미콘",
    "철근 가공조립",
    "거푸집",
    "비계",
    "방수",
    "타일 붙임",
    "미장",
    "도장",
    "창호",
    "잡철물",
    "터파기",
    "되메우기",
    "잔토처리",
    "콘크리트 타설",
    "단열재",
    "석고보드",
];
const UNITS: [&str; 12] = [
    "m", "m2", "㎡", "m3", "EA", "개소", "ton", "식", "L.S", "%", "kg", "조",
];
const HEADINGS: [&str; 14] = [
    "1. 가설공사",
    "2. 토공사",
    "1.1 공통가설",
    "1.2 직접가설",
    "1-1 터파기",
    "가. 철근콘크리트공사",
    "나) 조적공사",
    "(1) 방수공사",
    "① 타일공사",
    "Ⅰ. 건축공사",
    "A. 기계설비",
    "제1장 총칙",
    "3 창호공사",
    "[부대공사]",
];

impl Builder<'_> {
    fn put(&mut self, value: Value) {
        self.cells.push(value);
    }

    fn put_text(&mut self, column: Option<u32>, value: &str) {
        if let Some(column) = column {
            self.put(text(self.row, column, value));
        }
    }

    /// 숫자 칸을 쓴다. 대개 정규 글이지만 실수 잡음·지수 표기·글로 적힌 숫자·나쁜 값도 섞는다.
    fn put_number(&mut self, column: Option<u32>, canonical: &str) {
        let Some(column) = column else {
            return;
        };
        let row = self.row;
        let value = match self.rng.below(100) {
            0..=79 => cell(row, column, "NUMBER", json!(canonical), Value::Null),
            80..=82 => cell(
                row,
                column,
                "NUMBER",
                json!(format!("{canonical}.0")),
                Value::Null,
            ),
            83..=84 if !canonical.contains('.') => cell(
                row,
                column,
                "NUMBER",
                json!(format!("{canonical}.00000000000001")),
                Value::Null,
            ),
            85..=86 => cell(
                row,
                column,
                "NUMBER",
                json!(format!("{canonical}E+0")),
                Value::Null,
            ),
            87..=90 => {
                // 천 단위 쉼표를 넣은 글
                let (whole, rest) = canonical.split_once('.').unwrap_or((canonical, ""));
                let (sign, digits) = whole.strip_prefix('-').map_or(("", whole), |d| ("-", d));
                let mut grouped = String::new();
                for (index, digit) in digits.chars().enumerate() {
                    if index > 0 && (digits.len() - index) % 3 == 0 {
                        grouped.push(',');
                    }
                    grouped.push(digit);
                }
                let tail = if rest.is_empty() {
                    String::new()
                } else {
                    format!(".{rest}")
                };
                text(row, column, &format!("{sign}{grouped}{tail}"))
            }
            91 => text(row, column, &format!(" {canonical} ")),
            92 => text(
                row,
                column,
                self.rng
                    .word(&["-", "–", "", " ", "abc", "1,23", "１２３", "12원"]),
            ),
            93 => cell(row, column, "ERROR", json!("#REF!"), Value::Null),
            94 => cell(row, column, "BOOL", json!(self.rng.chance(50)), Value::Null),
            95 => cell(
                row,
                column,
                "DATE",
                json!("2026-10-15T00:00:00"),
                Value::Null,
            ),
            96 => cell(row, column, "NUMBER", Value::Null, json!("SUM(A1:A2)")),
            97 => {
                let odd = self.rng.word(&[
                    "1E15",
                    "999999999999999.9",
                    "NaN",
                    "0.30000000000000004",
                    "1E-13",
                    "-0",
                ]);
                cell(row, column, "NUMBER", json!(odd), Value::Null)
            }
            _ => cell(
                row,
                column,
                "NUMBER",
                json!(canonical),
                json!(format!("{}*2", letters(column))),
            ),
        };
        self.put(value);
    }

    fn quantity(&mut self) -> String {
        let whole = self.rng.between(1, 400);
        let text = match self.rng.below(10) {
            0..=5 => whole.to_string(),
            6..=7 => format!("{whole}.{}", self.rng.between(1, 9)),
            8 => format!("{whole}.{:03}", self.rng.between(1, 999)),
            _ => format!("0.{:02}", self.rng.between(1, 99)),
        };
        if self.rng.chance(4) {
            format!("-{text}")
        } else {
            plain(&dec(&text))
        }
    }

    fn unit_price(&mut self) -> String {
        let whole = self.rng.between(1, 90_000) * *self.rng.pick(&[1, 1, 10, 100]).unwrap_or(&1);
        if self.rng.chance(10) {
            format!("{whole}.{}", self.rng.between(1, 9))
        } else {
            whole.to_string()
        }
    }

    /// 수량×단가를 시트의 끝수 정책으로 정리한 금액. 가끔 일부러 1만큼 어긋나게 한다.
    fn priced(&mut self, factor: &Decimal, price: &str) -> String {
        let exact = times(factor, &dec(price));
        let mut value = match self.policy {
            Some((rounding, exponent)) => rounded(&exact, exponent, rounding),
            None => exact,
        };
        if self.rng.chance(4) {
            value = add(&value, &dec("1"));
        }
        plain(&value)
    }

    fn track(&mut self, amounts: &[Option<String>; 4]) {
        for (slot, amount) in amounts.iter().enumerate() {
            if let Some(amount) = amount {
                self.recent[slot] = add(&self.recent[slot], &dec(amount));
                self.all[slot] = add(&self.all[slot], &dec(amount));
            }
        }
    }

    fn zeros() -> [Decimal; 4] {
        std::array::from_fn(|_| Decimal::zero())
    }

    /// 품목 줄. `named`가 거짓이면 이름을 비워 앞 줄 이름을 이어받게 한다.
    fn item(&mut self, named: bool) {
        if named {
            let noun = self.rng.word(&NOUNS);
            let name = match self.rng.below(12) {
                0 => format!("{noun} (P.S)"),
                1 => format!("{noun}\n(2차)"),
                2 => format!("  {noun}\u{1f}"),
                3 => format!("{noun} {}", self.rng.between(1, 30)),
                _ => noun.to_owned(),
            };
            self.put_text(Some(self.plan.name), &name);
        }
        if self.rng.chance(40) {
            let label = match self.rng.below(4) {
                0 => format!("{}", self.rng.between(1, 40)),
                1 => format!("{}.{}", self.rng.between(1, 9), self.rng.between(1, 9)),
                2 => "가.".to_owned(),
                _ => format!("({})", self.rng.between(1, 9)),
            };
            self.put_text(self.plan.number, &label);
        }
        if self.rng.chance(35) {
            let code = self
                .rng
                .word(&["A-01", "B02.3", "C:4/5", "코드!", "x y", "Z_9"]);
            self.put_text(self.plan.code, code);
        }
        if self.rng.chance(60) {
            let spec = self.rng.word(&[
                "D10",
                "t=3mm",
                "25-24-150",
                "SD400",
                "1,200×600",
                "규격\t없음",
                "KS F 4009",
            ]);
            self.put_text(self.plan.spec, spec);
        }
        let unit = self.rng.word(&UNITS);
        self.put_text(Some(self.plan.unit), unit);
        let quantity = self.quantity();
        self.put_number(Some(self.plan.quantity), &quantity);
        let factor = if unit == "%" {
            times(&dec(&quantity), &dec("0.01"))
        } else {
            dec(&quantity)
        };

        let mut amounts: [Option<String>; 4] = [None, None, None, None];
        let mut price_sum = Decimal::zero();
        for (slot, written) in amounts.iter_mut().enumerate().take(3) {
            let (price_column, amount_column) = (self.plan.price[slot], self.plan.amount[slot]);
            if price_column.is_none() && amount_column.is_none() {
                continue;
            }
            match self.rng.below(100) {
                0..=74 => {
                    let price = self.unit_price();
                    let amount = self.priced(&factor, &price);
                    price_sum = add(&price_sum, &dec(&price));
                    self.put_number(price_column, &price);
                    self.put_number(amount_column, &amount);
                    *written = amount_column.map(|_| amount);
                }
                75..=82 => {}
                83..=87 => {
                    let marker = self.rng.word(&[
                        "관급",
                        "지급자재",
                        "(관 급)",
                        "관급2",
                        "별도",
                        "별도계상",
                        "사급",
                        "관급123",
                    ]);
                    self.put_text(price_column, marker);
                    if self.rng.chance(50) {
                        self.put_text(amount_column, marker);
                    }
                }
                88..=91 => {
                    let amount = self.unit_price();
                    self.put_number(amount_column, &amount);
                    *written = amount_column.map(|_| amount);
                }
                92..=95 => {
                    self.put_text(price_column, "-");
                    self.put_text(amount_column, "-");
                }
                _ => {
                    self.put_number(price_column, "0");
                    self.put_number(amount_column, "0");
                    *written = amount_column.map(|_| "0".to_owned());
                }
            }
        }
        if self.rng.chance(92) {
            let by_product = self.rng.chance(30);
            let total_price = if self.rng.chance(85) {
                plain(&price_sum)
            } else {
                self.unit_price()
            };
            let component_sum = amounts[..3]
                .iter()
                .flatten()
                .fold(Decimal::zero(), |sum, amount| add(&sum, &dec(amount)));
            let total = if by_product {
                self.priced(&factor, &total_price)
            } else {
                plain(&component_sum)
            };
            self.put_number(self.plan.price[3], &total_price);
            self.put_number(self.plan.amount[3], &total);
            amounts[3] = self.plan.amount[3].map(|_| total);
        }
        if self.rng.chance(20) {
            let note = self.rng.word(&[
                "PS",
                "P.S. 별도",
                "별도",
                "비고 없음",
                "(PS)",
                "잠정금액 반영",
                "PSC 빔",
            ]);
            self.put_text(self.plan.note, note);
        }
        let mark = self
            .rng
            .word(&["1", "1", "1", "2", "", "", " 1", "1.0", "01"])
            .to_owned();
        if let (Some(column), false) = (self.plan.mark, mark.is_empty()) {
            let value = if self.rng.chance(4) {
                cell(self.row, column, "NUMBER", json!(mark.trim()), Value::Null)
            } else {
                text(self.row, column, &mark)
            };
            self.put(value);
        }
        self.track(&amounts);
        self.items.push(Item {
            row: self.row,
            amounts,
            mark,
        });
        self.row += 1;
    }

    /// 금액만 적는 줄(소계·합계·앞 합계). 가끔 일부러 어긋나게 한다.
    fn summary(&mut self, name: &str, sums: &[Decimal; 4]) {
        self.put_text(Some(self.plan.name), name);
        for (slot, sum) in sums.iter().enumerate() {
            if self.rng.chance(8) {
                continue;
            }
            let off = if self.rng.chance(12) {
                dec("1")
            } else {
                Decimal::zero()
            };
            self.put_number(self.plan.amount[slot], &plain(&add(sum, &off)));
        }
        self.row += 1;
    }

    fn heading(&mut self) {
        let name = self.rng.word(&HEADINGS);
        // 가끔 번호 열에서 이름 열까지 가로로 병합하고 글을 왼쪽 위 칸에 둔다.
        match self
            .plan
            .number
            .filter(|number| *number < self.plan.name && self.rng.chance(25))
        {
            Some(number) => {
                self.put(text(self.row, number, name));
                self.merged.push(format!(
                    "{}{}:{}{}",
                    letters(number),
                    self.row,
                    letters(self.plan.name),
                    self.row
                ));
            }
            None => self.put_text(Some(self.plan.name), name),
        }
        self.row += 1;
    }

    fn front_total(&mut self) {
        let front_row = self.row;
        self.row += 1;
        let first = self.items.len();
        for _ in 0..self.rng.between(1, 3) {
            self.item(true);
        }
        let mut sums = Self::zeros();
        for item in &self.items[first..] {
            for (slot, amount) in item.amounts.iter().enumerate() {
                if let Some(amount) = amount {
                    sums[slot] = add(&sums[slot], &dec(amount));
                }
            }
        }
        let after = self.row;
        self.row = front_row;
        let name = self.rng.word(&["가설공사", "A동", "토목", "1. 건축"]);
        self.summary(name, &sums);
        self.row = after;
    }

    fn reference(&mut self, column: u32, row: u32) -> String {
        match self.rng.below(4) {
            0 => format!("${}${row}", letters(column)),
            1 => format!("{}${row}", letters(column)),
            _ => format!("{}{row}", letters(column)),
        }
    }

    /// 금액을 0 쪽으로 버린 값과 그 자릿수.
    fn truncated(&mut self, value: &Decimal) -> (String, i64) {
        let digits = *self.rng.pick(&[0, 0, 0, 0, -1, -3, 2]).unwrap_or(&0);
        let mut amount = rounded(value, -digits, Rounding::Down);
        if self.rng.chance(10) {
            amount = add(&amount, &dec("1"));
        }
        (plain(&amount), digits)
    }

    fn formula_cell(&mut self, column: u32, cached: &str, formula: &str) {
        let formula = match self.rng.below(20) {
            0 => formula.to_lowercase(),
            1 => formula.replace(',', " , "),
            2 => formula.replace("SUMIF", "SUMIFS").replace("TRUNC", "ROUND"),
            3 => format!("Sheet1!{formula}"),
            _ => formula.to_owned(),
        };
        let formula = if self.rng.chance(4) {
            Value::Null
        } else {
            json!(formula)
        };
        let value = if self.rng.chance(4) {
            Value::Null
        } else {
            json!(cached)
        };
        self.put(cell(self.row, column, "NUMBER", value, formula));
    }

    /// 비율 줄(A꼴 또는 B꼴). 필요한 열이 없으면 품목 줄로 대신한다.
    fn ratio(&mut self, percent: bool) {
        let slots: Vec<usize> = (0..3)
            .filter(|slot| self.plan.price[*slot].is_some() && self.plan.amount[*slot].is_some())
            .collect();
        let bases: Vec<usize> = (0..4)
            .filter(|slot| self.plan.amount[*slot].is_some())
            .collect();
        let (Some(&slot), Some(&base)) = (self.rng.pick(&slots), self.rng.pick(&bases)) else {
            return self.item(true);
        };
        let (Some(price_column), Some(amount_column), Some(base_column)) = (
            self.plan.price[slot],
            self.plan.amount[slot],
            self.plan.amount[base],
        ) else {
            return self.item(true);
        };
        // A꼴은 율을 적을 열(열 짝에 없는 열)이 따로 있어야 한다.
        if self.items.is_empty() || (!percent && self.plan.rate.is_none()) {
            return self.item(true);
        }
        let row = self.row;
        let function = self.rng.word(&["ROUNDDOWN", "TRUNC"]);
        let price_ref = format!("{}{row}", letters(price_column));
        let name = self.rng.word(&["잡재료비", "공구손료", "잡품"]);
        self.put_text(Some(self.plan.name), name);
        let mut amounts: [Option<String>; 4] = [None, None, None, None];
        if percent {
            let unit = if self.rng.chance(90) { "%" } else { "식" };
            self.put_text(Some(self.plan.unit), unit);
            let quantity = self.rng.word(&["3", "5", "1.5", "10", "100"]);
            self.put_number(Some(self.plan.quantity), quantity);
            let mut rows: Vec<u32> = Vec::new();
            for _ in 0..self.rng.between(1, 3) {
                if let Some(item) = self.rng.pick(&self.items) {
                    rows.push(item.row);
                }
            }
            if self.rng.chance(8) {
                rows.push(row);
            }
            let mut sum = Decimal::zero();
            for item in self.items.iter().filter(|item| rows.contains(&item.row)) {
                sum = add(&sum, &dec(item.amounts[base].as_deref().unwrap_or("0")));
            }
            let terms: Vec<String> = rows
                .iter()
                .map(|r| self.reference(base_column, *r))
                .collect();
            let (amount, digits) =
                self.truncated(&times(&times(&dec(quantity), &dec("0.01")), &sum));
            let quantity_ref = format!("{}{row}", letters(self.plan.quantity));
            self.formula_cell(price_column, &plain(&sum), &terms.join("+"));
            self.formula_cell(
                amount_column,
                &amount,
                &format!("{function}({quantity_ref}*1/100*{price_ref},{digits})"),
            );
            amounts[slot] = Some(amount);
        } else {
            let unit = if self.rng.chance(90) { "식" } else { "%" };
            self.put_text(Some(self.plan.unit), unit);
            let quantity = if self.rng.chance(90) { "1" } else { "2" };
            self.put_number(Some(self.plan.quantity), quantity);
            let first = self.items.first().map_or(row, |item| item.row);
            let last = match self.rng.below(10) {
                0 => row,
                1 => row + 3,
                _ => self.items.last().map_or(row, |item| item.row),
            };
            let mark_column = self.plan.mark.or(self.plan.note).unwrap_or(base_column);
            let criterion = self.rng.word(&["1", "1", "1", "1", "2", "01", "3"]);
            let mut sum = Decimal::zero();
            for item in self
                .items
                .iter()
                .filter(|item| item.row <= last && item.mark == criterion)
            {
                sum = add(&sum, &dec(item.amounts[base].as_deref().unwrap_or("0")));
            }
            let rate = self.rng.word(&[
                "0.05",
                "0.1",
                "0.03",
                "1",
                "0.025",
                "1.5",
                "0",
                "0.30000000000000004",
            ]);
            let rate_column = self.plan.rate.unwrap_or(self.plan.unit);
            self.put(cell(row, rate_column, "NUMBER", json!(rate), Value::Null));
            let (amount, digits) = self.truncated(&times(&sum, &dec(rate)));
            let marks = format!(
                "{}:{}",
                self.reference(mark_column, first),
                self.reference(mark_column, last)
            );
            let base_range = format!(
                "{}:{}",
                self.reference(base_column, first),
                self.reference(base_column, last)
            );
            let rate_ref = format!("{}{row}", letters(rate_column));
            let product = if self.rng.chance(50) {
                format!("({price_ref})*{rate_ref}")
            } else {
                format!("{price_ref}*{rate_ref}")
            };
            self.formula_cell(
                price_column,
                &plain(&sum),
                &format!("SUMIF({marks},\"{criterion}\",{base_range})"),
            );
            self.formula_cell(
                amount_column,
                &amount,
                &format!("{function}({product},{digits})"),
            );
            amounts[slot] = Some(amount);
        }
        if let (Some(amount), true) = (&amounts[slot], self.rng.chance(80)) {
            self.put_number(self.plan.amount[3], amount);
            amounts[3] = self.plan.amount[3].map(|_| amount.clone());
        }
        self.track(&amounts);
        self.items.push(Item {
            row,
            amounts,
            mark: String::new(),
        });
        self.row += 1;
    }

    fn body_row(&mut self) {
        match self.rng.below(100) {
            0..=51 => self.item(true),
            52..=61 => self.heading(),
            62..=68 => {
                let sums = std::mem::replace(&mut self.recent, Self::zeros());
                let name = self.rng.word(&[
                    "소계",
                    "계",
                    "[소 계]",
                    "토공사 소계",
                    "가설공사 계",
                    "소 계",
                ]);
                self.summary(name, &sums);
            }
            69..=71 => {
                let sums = self.all.clone();
                self.recent = Self::zeros();
                let name = self
                    .rng
                    .word(&["합계", "총계", "총 합 계", "공사비 합계", "(합 계)"]);
                self.summary(name, &sums);
            }
            72..=74 => {
                let note = self
                    .rng
                    .word(&["※ 본 내역은 지어낸 값이다", "* 주기", "＊ 참고"]);
                self.put_text(Some(self.plan.name), note);
                self.row += 1;
            }
            75..=77 => {
                if self.rng.chance(50) {
                    let label = format!("{}", self.rng.between(1, 9));
                    self.put_text(self.plan.number, &label);
                }
                self.row += 1;
            }
            78..=80 => self.front_total(),
            81..=84 => {
                match self.rng.below(3) {
                    0 => {
                        let noun = self.rng.word(&NOUNS);
                        self.put_text(Some(self.plan.name), noun);
                        self.put_text(Some(self.plan.unit), "m");
                    }
                    1 => {
                        let amount = self.unit_price();
                        self.put_number(self.plan.amount[3], &amount);
                    }
                    _ => {
                        let noun = self.rng.word(&NOUNS);
                        self.put_text(Some(self.plan.name), noun);
                        self.put_text(self.plan.amount[3], "협의");
                    }
                }
                self.row += 1;
            }
            85..=88 => {
                if self.items.is_empty() {
                    self.item(true);
                } else {
                    self.item(false);
                }
            }
            89..=94 => self.ratio(false),
            _ => self.ratio(true),
        }
    }
}

const NAME_LABELS: [&str; 6] = ["품명", "품 명", "공종", "명칭", "공종 및 품명", "품목명"];
const GROUP_LABELS: [[&str; 3]; 4] = [
    ["재료비", "재 료 비", "자재비"],
    ["노무비", "인건비", "노 무 비"],
    ["경비", "경 비", "(경비)"],
    ["합계", "계", "합 계"],
];

/// 머리글 칸을 `row`(두 줄이면 `row`와 `row + 1`)에 쓴다.
fn header(builder: &mut Builder<'_>, row: u32, two_rows: bool) {
    let plan_singles = [
        (builder.plan.number, ["번호", "순번", "No.", "연번"]),
        (builder.plan.code, ["코드", "품목코드", "CODE", "내역코드"]),
        (builder.plan.spec, ["규격", "규 격", "사양", "규격 및 사양"]),
        (Some(builder.plan.unit), ["단위", "단 위", "(단위)", "단위"]),
        (
            Some(builder.plan.quantity),
            ["수량", "물량", "설계수량", "수 량"],
        ),
        (builder.plan.note, ["비고", "적요", "비 고", "비고"]),
    ];
    let mut singles: Vec<(u32, String)> =
        vec![(builder.plan.name, builder.rng.word(&NAME_LABELS).to_owned())];
    for (column, labels) in plan_singles {
        if let Some(column) = column {
            singles.push((column, builder.rng.word(&labels).to_owned()));
        }
    }
    if let (Some(number), true) = (builder.plan.number, builder.rng.chance(10)) {
        // 「공종」과 「품명」이 나란한 서식
        singles.retain(|(column, _)| *column != number && *column != builder.plan.name);
        singles.push((number, "공종".to_owned()));
        singles.push((builder.plan.name, "품명".to_owned()));
    }
    for (column, label) in singles {
        let label = match builder.rng.below(20) {
            0 => pytext_like_wide(&label),
            1 => format!("{label}(원)"),
            2 => format!(" {label}\n"),
            _ => label,
        };
        builder.cells.push(text(row, column, &label));
        if two_rows && builder.rng.chance(80) {
            builder.merged.push(format!(
                "{}{row}:{}{}",
                letters(column),
                letters(column),
                row + 1
            ));
        }
    }
    for (slot, labels) in GROUP_LABELS.iter().enumerate() {
        let group = builder.rng.word(labels);
        let (price, amount) = (builder.plan.price[slot], builder.plan.amount[slot]);
        if two_rows {
            let first = price.or(amount);
            if let Some(first) = first {
                builder.cells.push(text(row, first, group));
            }
            if let (Some(price), Some(amount)) = (price, amount)
                && builder.rng.chance(75)
            {
                builder
                    .merged
                    .push(format!("{}{row}:{}{row}", letters(price), letters(amount)));
            }
            if let Some(price) = price {
                builder.cells.push(text(
                    row + 1,
                    price,
                    builder.rng.word(&["단가", "단 가", "단가"]),
                ));
            }
            if let Some(amount) = amount {
                builder.cells.push(text(
                    row + 1,
                    amount,
                    builder.rng.word(&["금액", "금 액", "금액"]),
                ));
            }
        } else {
            let prefix = if slot == 3 && builder.rng.chance(60) {
                ""
            } else {
                group
            };
            if let Some(price) = price {
                builder
                    .cells
                    .push(text(row, price, &format!("{prefix}단가")));
            }
            if let Some(amount) = amount {
                builder
                    .cells
                    .push(text(row, amount, &format!("{prefix} 금액")));
            }
        }
    }
}

/// ASCII 글자를 전각으로 바꾼다(머리글 정규화 시험용).
fn pytext_like_wide(label: &str) -> String {
    label
        .chars()
        .map(|c| {
            if c.is_ascii_graphic() {
                char::from_u32(u32::from(c) + 0xFEE0).unwrap_or(c)
            } else {
                c
            }
        })
        .collect()
}

fn plan(rng: &mut Rng) -> Plan {
    let mut next = 1 + u32::try_from(rng.below(3)).unwrap_or(0);
    let mut take = |present: bool| {
        present.then(|| {
            let column = next;
            next += 1;
            column
        })
    };
    let number = take(rng.chance(60));
    let code = take(rng.chance(30));
    let name = take(true).unwrap_or(1);
    let spec = take(rng.chance(70));
    let unit = take(true).unwrap_or(2);
    let quantity = take(true).unwrap_or(3);
    let mut price = [None; 4];
    let mut amount = [None; 4];
    for slot in 0..4 {
        let shape = rng.below(100);
        let present = slot == 3 || shape < 80;
        price[slot] = take(present && shape < 92);
        amount[slot] = take(present && !(92..96).contains(&shape));
    }
    let note = take(rng.chance(60));
    let rate = take(rng.chance(60));
    let mark = take(rng.chance(50));
    Plan {
        number,
        code,
        name,
        spec,
        unit,
        quantity,
        price,
        amount,
        note,
        rate,
        mark,
    }
}

fn mapping_of(plan: &Plan) -> Map<String, Value> {
    let mut map = Map::new();
    let mut set = |role: &str, column: Option<u32>| {
        map.insert(
            role.to_owned(),
            column.map_or(Value::Null, |column| json!(letters(column))),
        );
    };
    set("NUMBER", plan.number);
    set("CODE", plan.code);
    set("NAME", Some(plan.name));
    set("SPEC", plan.spec);
    set("UNIT", Some(plan.unit));
    set("QUANTITY", Some(plan.quantity));
    for (slot, group) in ["MATERIAL", "LABOR", "EXPENSE", "TOTAL"].iter().enumerate() {
        set(&format!("{group}_PRICE"), plan.price[slot]);
        set(&format!("{group}_AMOUNT"), plan.amount[slot]);
    }
    set("NOTE", plan.note);
    map
}

/// `parse_sheet` 인자 한 벌(`report`·`sheet`·`header_rows`·`mapping`).
pub fn parse_case(rng: &mut Rng) -> Value {
    let plan = plan(rng);
    let policy = match rng.below(10) {
        0..=3 => Some((Rounding::Down, 0)),
        4..=5 => Some((Rounding::HalfUp, 0)),
        6 => Some((Rounding::Floor, 0)),
        7 => Some((Rounding::Down, 1)),
        8 => Some((Rounding::HalfUp, 3)),
        _ => None,
    };
    let header_row = match rng.below(20) {
        0 => 50,
        1 => 51,
        other => 1 + u32::try_from(other % 4).unwrap_or(0),
    };
    let style = rng.below(100);
    let two_rows = style < 45;
    let has_header = style < 88;
    let mapping = mapping_of(&plan);
    let mut builder = Builder {
        rng,
        plan,
        policy,
        cells: Vec::new(),
        merged: Vec::new(),
        items: Vec::new(),
        recent: Builder::zeros(),
        all: Builder::zeros(),
        row: header_row,
    };
    if has_header {
        header(&mut builder, header_row, two_rows);
        builder.row = header_row + if two_rows { 2 } else { 1 };
    }
    let body_rows = builder.rng.between(3, 28);
    for index in 0..body_rows {
        builder.body_row();
        if has_header && index == body_rows / 2 && builder.rng.chance(12) {
            // 쪽이 바뀌며 머리글이 되풀이되는 서식
            let row = builder.row;
            header(&mut builder, row, two_rows);
            builder.row = row + if two_rows { 2 } else { 1 };
        }
    }
    let last_row = builder.row;
    let Builder {
        rng,
        plan,
        mut cells,
        mut merged,
        ..
    } = builder;

    if rng.chance(8) {
        let row =
            u32::try_from(rng.between(i64::from(header_row), i64::from(last_row))).unwrap_or(1);
        merged.push(format!(
            "{}{row}:{}{}",
            letters(plan.name),
            letters(plan.name),
            row + 1
        ));
    }
    let mut hidden_rows = Vec::new();
    if rng.chance(15) {
        let row = rng.between(i64::from(header_row), i64::from(last_row));
        hidden_rows.push(format!("{row}:{}", row + rng.between(0, 2)));
    }
    let mut hidden_columns = Vec::new();
    if rng.chance(10) {
        let column = letters(u32::try_from(rng.between(1, 12)).unwrap_or(1));
        hidden_columns.push(format!("{column}:{column}"));
    }
    if rng.chance(10) {
        // 칸 차례는 결과에 영향이 없어야 한다.
        cells.reverse();
    }
    let mut sheets = vec![json!({
        "name": SHEET, "kind": "WORKSHEET", "cells": cells,
        "merged": merged, "hidden_rows": hidden_rows, "hidden_columns": hidden_columns,
    })];
    if rng.chance(10) {
        let decoy_kind = rng.word(&["CHARTSHEET", "WORKSHEET"]);
        let decoy_name = rng.word(&["fake-표지", SHEET]);
        let decoy = json!({"name": decoy_name, "kind": decoy_kind, "cells": [],
            "merged": [], "hidden_rows": [], "hidden_columns": []});
        let at = usize::try_from(rng.below(2)).unwrap_or(0);
        sheets.insert(at.min(sheets.len()), decoy);
    }
    let header_rows = match rng.below(100) {
        0..=79 => Value::Null,
        80..=87 if has_header => json!([header_row, header_row + u32::from(two_rows)]),
        88..=91 => json!([header_row, header_row]),
        92..=95 => json!([rng.between(0, 6), rng.between(0, 7)]),
        96 => json!([header_row]),
        97 => json!("1:2"),
        98 => json!([1.0, 2]),
        _ => json!([header_row, header_row + 1, header_row + 2]),
    };
    let mapping = match rng.below(100) {
        0..=74 => Value::Null,
        75..=89 => Value::Object(mapping),
        90..=93 => {
            let mut map = mapping;
            let role = rng.word(&["NAME", "UNIT", "QUANTITY", "NOTE", "SPEC"]);
            map.insert(role.to_owned(), Value::Null);
            Value::Object(map)
        }
        94..=96 => {
            let mut map = mapping;
            let column = rng.word(&["A", "B", "a", "AAAA", "XFE", "C"]);
            map.insert(
                rng.word(&["NAME", "NOTE", "TOTAL_PRICE"]).to_owned(),
                json!(column),
            );
            Value::Object(map)
        }
        97 => json!({"NAME": "A", "UNIT": "B", "QUANTITY": "C", "PRICE": "D"}),
        98 => json!(["A", "B", "C"]),
        _ => json!({"NAME": "A", "UNIT": "B", "QUANTITY": "C"}),
    };
    let sheet = if rng.chance(96) {
        json!(SHEET)
    } else {
        json!(rng.word(&["없는 시트", "fake-표지", ""]))
    };
    let mut case = json!({
        "report": {"format": "parts-xlsx-read-1", "sheets": sheets},
        "sheet": sheet, "header_rows": header_rows, "mapping": mapping,
    });
    if rng.chance(15) {
        // 인자 넷의 안쪽만 바꾼다(인자 묶음 자체는 틀의 것이라 건드리지 않는다).
        for _ in 0..rng.between(1, 2) {
            let key = rng.word(&[
                "report",
                "report",
                "report",
                "report",
                "sheet",
                "header_rows",
                "mapping",
            ]);
            if let Some(part) = case.get_mut(key) {
                mutate(rng, part);
            }
        }
    }
    case
}

/// 형상 검사를 시험하려고 아무 자리에 끼워 넣는 값들.
fn replacement(rng: &mut Rng) -> Value {
    match rng.below(34) {
        0 => Value::Null,
        1 => json!(true),
        2 => json!(false),
        3 => json!(0),
        4 => json!(1),
        5 => json!(-1),
        6 => json!(2),
        7 => json!(1_048_577),
        8 => json!(1.5),
        9 => json!(""),
        10 => json!("A"),
        11 => json!("1"),
        12 => json!("0"),
        13 => json!("-0"),
        14 => json!("1.50"),
        15 => json!("ITEM"),
        16 => json!("HEADING"),
        17 => json!("TOTAL"),
        18 => json!("DOWN"),
        19 => json!("NONE"),
        20 => json!("PARSED"),
        21 => json!("material"),
        22 => json!("total"),
        23 => json!("L0123456789abcdef01234567"),
        24 => json!("HIDDEN"),
        25 => json!([]),
        26 => json!([1]),
        27 => json!({}),
        28 => json!("가\n나"),
        29 => json!("1E+2"),
        30 => json!("1000000000000000"),
        31 => json!("0.0000000000001"),
        32 => json!("e\u{301}"),
        _ => json!(16_385),
    }
}

/// JSON 값의 아무 자리 하나를 바꾼다: 값 바꾸기, 지우기, 더하기, 차례 바꾸기, 글·수 고치기.
pub fn mutate(rng: &mut Rng, value: &mut Value) {
    let children = match value {
        Value::Object(map) => map.len(),
        Value::Array(list) => list.len(),
        _ => 0,
    };
    if children > 0 && !rng.chance(12) {
        let index = usize::try_from(rng.below(children as u64)).unwrap_or(0);
        let child = match value {
            Value::Object(map) => map.values_mut().nth(index),
            Value::Array(list) => list.get_mut(index),
            _ => None,
        };
        if let Some(child) = child {
            return mutate(rng, child);
        }
    }
    match (rng.below(10), &mut *value) {
        (6, Value::Object(map)) if !map.is_empty() => {
            let index = usize::try_from(rng.below(map.len() as u64)).unwrap_or(0);
            if let Some(key) = map.keys().nth(index).cloned() {
                map.shift_remove(&key);
            }
        }
        (6, Value::Array(list)) if !list.is_empty() => {
            let index = usize::try_from(rng.below(list.len() as u64)).unwrap_or(0);
            list.remove(index);
        }
        (7, Value::Object(map)) => {
            map.insert("extra".to_owned(), json!(1));
        }
        (7, Value::Array(list)) if !list.is_empty() => {
            let index = usize::try_from(rng.below(list.len() as u64)).unwrap_or(0);
            let copy = list[index].clone();
            list.push(copy);
        }
        (8, Value::Array(list)) if list.len() >= 2 => {
            let last = list.len() - 1;
            list.swap(0, last);
        }
        (8, Value::Object(map)) if map.len() >= 2 => {
            // 키 차례만 바꾼다: 첫 키를 맨 뒤로.
            if let Some(key) = map.keys().next().cloned()
                && let Some(moved) = map.shift_remove(&key)
            {
                map.insert(key, moved);
            }
        }
        (9, Value::String(text)) => match rng.below(5) {
            0 => text.push(' '),
            1 => text.insert(0, '-'),
            2 => *text = text.to_uppercase(),
            3 => text.push('0'),
            _ => text.push_str(".5"),
        },
        (9, Value::Number(number)) => {
            if let Some(integer) = number.as_i64() {
                *value = json!(integer + rng.between(-2, 2));
            }
        }
        _ => *value = replacement(rng),
    }
}

/// 해석 결과를 변조한다(`ledger_lines`의 형상 검사 시험용).
pub fn tamper(rng: &mut Rng, mut parsed: Value) -> Value {
    for _ in 0..rng.between(1, 3) {
        mutate(rng, &mut parsed);
    }
    parsed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cases_are_reproducible_and_well_formed() {
        let first: Vec<String> = {
            let mut rng = Rng::new(11);
            (0..20).map(|_| parse_case(&mut rng).to_string()).collect()
        };
        let second: Vec<String> = {
            let mut rng = Rng::new(11);
            (0..20).map(|_| parse_case(&mut rng).to_string()).collect()
        };
        assert_eq!(first, second);
        for case in &first {
            let value: Value = serde_json::from_str(case).unwrap();
            for key in ["report", "sheet", "header_rows", "mapping"] {
                assert!(value.get(key).is_some(), "{key}");
            }
        }
    }

    #[test]
    fn column_letters() {
        assert_eq!(letters(1), "A");
        assert_eq!(letters(27), "AA");
        assert_eq!(pytext_like_wide("No.1"), "Ｎｏ．１");
    }

    #[test]
    fn mutation_changes_something_eventually() {
        let mut rng = Rng::new(3);
        let original = json!({"a": [1, 2, {"b": "x"}], "c": null});
        let changed = (0..50).any(|_| {
            let mut copy = original.clone();
            mutate(&mut rng, &mut copy);
            copy != original
        });
        assert!(changed);
    }
}
