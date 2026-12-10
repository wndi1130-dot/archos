//! 공개 상수의 이름과 차례 시험. 파이썬 시험 가운데 해석기를 부르지 않는 것들을 옮겼다:
//! `Module.test_constants`·`test_vocabulary_fits_ledger`·`test_error_class`(test_estimate_sheet.py),
//! `Continuation.test_flags_and_finding_kinds_insert_inherited_name_in_place`(fix59_3c),
//! `Constants.test_new_flags_follow_rounding_outlier`(fix59_3f).
//!
//! 이 상수들은 다른 부품(장부)이 기대는 계약이라, 바뀌면 여기서 먼저 드러나야 한다.

use crate::header::{GROUP_WORDS, HEADER_WORDS, SUB_WORDS};
use crate::{
    ErrorCode, FINDING_KINDS_BEFORE_FLAGS, Flag, MAX_HEADER_ROW, MAX_LINES, MAX_PATH, PriceBasis,
    READ_FORMAT, ROUNDING_CANDIDATES, Role, RowKind, STATUSES, SheetError, VERSION,
};

const FLAG_NAMES: [&str; 21] = [
    "HIDDEN",
    "MERGED",
    "NUMBER_TEXT",
    "FLOAT_ROUNDED",
    "BAD_NUMBER",
    "ERROR_CELL",
    "NO_CACHE",
    "OUT_OF_RANGE",
    "NEGATIVE_QUANTITY",
    "NAME_INHERITED",
    "TEXT_CLEANED",
    "TEXT_TRUNCATED",
    "BAD_CODE",
    "DEEP_PATH",
    "DUPLICATE_LINE",
    "SUM_MISMATCH",
    "ROUNDING_OUTLIER",
    "OWNER_SUPPLY",
    "PRICED_ELSEWHERE",
    "BLANK_AS_ZERO",
    "RATIO_UNLINKED",
];

fn flag_names() -> Vec<&'static str> {
    Flag::ALL.iter().map(|flag| flag.as_str()).collect()
}

/// 파이썬 `FINDING_KINDS`: 다섯 종류 뒤에 `FLAGS`.
fn finding_kinds() -> Vec<&'static str> {
    FINDING_KINDS_BEFORE_FLAGS
        .into_iter()
        .chain(flag_names())
        .collect()
}

fn role_names(roles: &[Role]) -> Vec<&'static str> {
    roles.iter().map(|role| role.as_str()).collect()
}

#[test]
fn constants() {
    assert_eq!(VERSION, "parts-estimate-sheet-1");
    assert_eq!(READ_FORMAT, "parts-xlsx-read-1");
    assert_eq!(
        ErrorCode::ALL.map(ErrorCode::as_str),
        ["INVALID", "NOT_FOUND", "LIMIT"]
    );
    assert_eq!(
        role_names(&Role::ALL),
        [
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
            "NOTE"
        ]
    );
    assert_eq!(
        role_names(&Role::TEXT),
        ["NUMBER", "CODE", "NAME", "SPEC", "UNIT", "NOTE"]
    );
    assert_eq!(
        role_names(&Role::NUMBERS),
        [
            "QUANTITY",
            "MATERIAL_PRICE",
            "MATERIAL_AMOUNT",
            "LABOR_PRICE",
            "LABOR_AMOUNT",
            "EXPENSE_PRICE",
            "EXPENSE_AMOUNT",
            "TOTAL_PRICE",
            "TOTAL_AMOUNT"
        ]
    );
    assert_eq!(
        role_names(&Role::AMOUNTS),
        [
            "MATERIAL_AMOUNT",
            "LABOR_AMOUNT",
            "EXPENSE_AMOUNT",
            "TOTAL_AMOUNT"
        ]
    );
    assert_eq!(role_names(&Role::REQUIRED), ["NAME", "UNIT", "QUANTITY"]);
    assert_eq!(STATUSES, ["PARSED", "NEEDS_MAPPING"]);
    assert_eq!(
        RowKind::ALL.map(RowKind::as_str),
        [
            "HEADING",
            "ITEM",
            "SUBTOTAL",
            "TOTAL",
            "NOTE",
            "HEADER_REPEAT",
            "UNCLEAR"
        ]
    );
    assert_eq!(
        PriceBasis::ALL.map(PriceBasis::as_str),
        ["PROVISIONAL_SUM", "LUMP_SUM", "UNKNOWN"]
    );
    assert_eq!(flag_names(), FLAG_NAMES);
    assert_eq!(
        finding_kinds()[..5],
        [
            "AMBIGUOUS_ROLE",
            "HIDDEN_COLUMN",
            "MISSING_COMPONENT_PRICES",
            "HEADER_REPEAT",
            "UNCLEAR_ROW"
        ]
    );
    assert_eq!(finding_kinds()[5..], FLAG_NAMES);
    assert_eq!(
        ROUNDING_CANDIDATES,
        [
            ("DOWN", Some("1")),
            ("HALF_UP", Some("1")),
            ("FLOOR", Some("1")),
            ("NONE", None),
            ("DOWN", Some("10")),
            ("HALF_UP", Some("10")),
            ("FLOOR", Some("10")),
            ("DOWN", Some("100")),
            ("HALF_UP", Some("100")),
            ("FLOOR", Some("100")),
            ("DOWN", Some("1000")),
            ("HALF_UP", Some("1000")),
            ("FLOOR", Some("1000")),
        ]
    );
    let limits: Vec<(&str, Option<usize>)> = Role::ALL
        .iter()
        .map(|role| (role.as_str(), role.text_limit()))
        .collect();
    let text_limits: Vec<(&str, usize)> = limits
        .iter()
        .filter_map(|(name, limit)| Some((*name, (*limit)?)))
        .collect();
    assert_eq!(
        text_limits,
        [
            ("NUMBER", 200),
            ("CODE", 200),
            ("NAME", 200),
            ("SPEC", 200),
            ("UNIT", 20),
            ("NOTE", 1000)
        ]
    );
    let multiline: Vec<&str> = Role::ALL
        .iter()
        .filter(|role| role.is_multiline())
        .map(|role| role.as_str())
        .collect();
    assert_eq!(multiline, ["NAME", "SPEC", "NOTE"]);
    assert_eq!((MAX_HEADER_ROW, MAX_PATH, MAX_LINES), (50, 8, 20_000));
}

#[test]
fn header_vocabulary() {
    let words: Vec<(&str, &[&str])> = HEADER_WORDS
        .iter()
        .map(|(role, words)| (role.as_str(), *words))
        .collect();
    let expected: [(&str, &[&str]); 7] = [
        ("NUMBER", &["번호", "순번", "연번", "no"]),
        (
            "CODE",
            &[
                "코드",
                "공종코드",
                "품목코드",
                "내역코드",
                "표준코드",
                "세부공종코드",
                "자원코드",
                "code",
            ],
        ),
        (
            "NAME",
            &[
                "품명",
                "품목",
                "품목명",
                "명칭",
                "공종",
                "공종명",
                "세부공종",
                "세부공종명",
                "항목",
                "공종및품명",
                "품명및공종",
            ],
        ),
        ("SPEC", &["규격", "사양", "규격및사양"]),
        ("UNIT", &["단위"]),
        ("QUANTITY", &["수량", "물량", "설계수량"]),
        ("NOTE", &["비고", "적요"]),
    ];
    assert_eq!(words, expected);
    let groups: Vec<&[&str]> = GROUP_WORDS.iter().map(|(_, words)| *words).collect();
    let expected: [&[&str]; 4] = [
        &["재료비", "재료", "자재비"],
        &["노무비", "노무", "인건비"],
        &["경비"],
        &["합계", "계", "총계"],
    ];
    assert_eq!(groups, expected);
    let subs: Vec<&[&str]> = SUB_WORDS.iter().map(|(_, words)| *words).collect();
    let expected: [&[&str]; 2] = [&["단가"], &["금액"]];
    assert_eq!(subs, expected);
}

/// `test_vocabulary_fits_ledger` 가운데 이 부품만으로 볼 수 있는 부분. 장부의 `PRICE_BASES`·`MAX_LINES`와
/// 견주는 두 줄은 장부(`parts_estimate_20261015`)를 옮길 때 그쪽 시험으로 옮긴다.
#[test]
fn vocabulary_limits() {
    assert_eq!(Role::Unit.text_limit(), Some(20));
    assert_eq!(MAX_LINES, 20_000);
}

#[test]
fn error_class() {
    let error = SheetError {
        code: ErrorCode::Limit,
        message: "fake",
    };
    assert_eq!(error.code.as_str(), "LIMIT");
    assert_eq!(error.to_string(), "LIMIT: fake");
    // 파이썬은 모르는 오류 종류를 실행 중에 ValueError로 거절한다. 여기서는 열거형이라 만들 수 없다.
    let as_error: &dyn std::error::Error = &error;
    assert_eq!(as_error.to_string(), "LIMIT: fake");
}

#[test]
fn inherited_name_flag_sits_after_negative_quantity() {
    assert_eq!(flag_names(), FLAG_NAMES);
    let kinds = finding_kinds();
    assert_eq!(kinds.len(), 26);
    assert_eq!(kinds[13..15], ["NEGATIVE_QUANTITY", "NAME_INHERITED"]);
}

#[test]
fn new_flags_follow_rounding_outlier() {
    let flags = flag_names();
    assert_eq!(
        flags[flags.len() - 5..flags.len() - 1],
        [
            "ROUNDING_OUTLIER",
            "OWNER_SUPPLY",
            "PRICED_ELSEWHERE",
            "BLANK_AS_ZERO"
        ]
    );
    assert_eq!(flags.len(), 21);
    let kinds = finding_kinds();
    assert_eq!(
        kinds[kinds.len() - 4..kinds.len() - 1],
        ["OWNER_SUPPLY", "PRICED_ELSEWHERE", "BLANK_AS_ZERO"]
    );
    assert_eq!(VERSION, "parts-estimate-sheet-1");
}
