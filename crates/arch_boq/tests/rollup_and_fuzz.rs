//! 원본 파일을 열지 않는 합성 통합 시험. 금액 기대값은 워크북 작성 시 독립적으로 계산한다.
use arch_boq::export_xlsx::{CellVal, write_xlsx_sheets};
use arch_boq::{
    BoqError, WORKBOOK_ROLLUP_FORMAT, WorkbookRollupReport, audit_workbook_rollup,
    diff_xlsx_revisions, export_change_xlsx,
};
use arch_schema::{Severity, dec_add, sha256_hex, validate_boq_diff_report};
use std::error::Error;
use std::io::{Cursor, Read, Write};
use std::time::Instant;
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

type TestResult = Result<(), Box<dyn Error>>;
type Rows = Vec<Vec<CellVal>>;
type Sheets = Vec<(String, Rows)>;

fn text(values: &[&str]) -> Vec<CellVal> {
    values.iter().map(|v| CellVal::text(*v)).collect()
}

fn book(sheets: Sheets) -> Result<Vec<u8>, BoqError> {
    let (names, rows): (Vec<_>, Vec<_>) = sheets.into_iter().unzip();
    let entries: Vec<_> = names.iter().map(String::as_str).zip(rows).collect();
    write_xlsx_sheets(&entries)
}

fn pair_row(label: &str, value: &str) -> Vec<CellVal> {
    vec![CellVal::text(label), CellVal::number(value)]
}

fn summary(trades: &[(&str, &str)]) -> Rows {
    let mut rows = vec![text(&["공종명", "금액"])];
    rows.extend(trades.iter().map(|(n, v)| pair_row(n, v)));
    rows
}

fn detail(price: &str) -> Rows {
    vec![
        text(&["품명", "단위", "수량", "단가", "금액"]),
        text(&["합성품목", "식", "1", price, price]),
    ]
}

fn split_detail(scale: i64) -> Rows {
    let mut rows = vec![text(&[
        "품명",
        "단위",
        "수량",
        "재료비단가",
        "재료비금액",
        "노무비단가",
        "노무비금액",
        "경비단가",
        "경비금액",
        "합계금액",
    ])];
    rows.push(text(&[
        "합성품목",
        "식",
        "2",
        &(10 * scale).to_string(),
        &(20 * scale).to_string(),
        &(3 * scale).to_string(),
        &(6 * scale).to_string(),
        &scale.to_string(),
        &(2 * scale).to_string(),
        &(28 * scale).to_string(),
    ]));
    let mut total = text(&["합계"]);
    total.resize(9, CellVal::Empty);
    total.push(CellVal::number((28 * scale).to_string()));
    rows.push(total);
    rows
}

fn trade_book(names: &[&str]) -> Sheets {
    let mut trades = vec![text(&["비목", "재료비", "노무비", "경비", "합계"])];
    let mut details = Vec::new();
    for (i, name) in names.iter().enumerate() {
        let scale = (i + 1) as i64;
        trades.push(text(&[
            name,
            &(20 * scale).to_string(),
            &(6 * scale).to_string(),
            &(2 * scale).to_string(),
            &(28 * scale).to_string(),
        ]));
        details.push((format!("{name}공사"), split_detail(scale)));
    }
    let scale = (names.len() * (names.len() + 1) / 2) as i64;
    trades.push(text(&[
        "직접공사비",
        &(20 * scale).to_string(),
        &(6 * scale).to_string(),
        &(2 * scale).to_string(),
        &(28 * scale).to_string(),
    ]));
    details.insert(0, ("갑지".into(), trades));
    details
}

fn run(sheets: Sheets) -> Result<WorkbookRollupReport, BoqError> {
    audit_workbook_rollup(&book(sheets)?, "합성.xlsx")
}

fn has(r: &WorkbookRollupReport, code: &str) -> bool {
    r.findings.iter().any(|f| f.code == code)
}

fn verified(r: &WorkbookRollupReport) {
    assert_eq!(r.status, "ROLLUP_VERIFIED", "{:?}", r.findings);
    assert_eq!(r.summary.error_count, 0);
    assert_eq!(r.summary.direct_rollup_delta.as_deref(), Some("0"));
}

// 작성기가 지원하지 않는 표시 상태·수식·손상만 합성 ZIP 멤버에 주입한다.
fn rewrite(
    bytes: &[u8],
    part: &str,
    edit: impl FnOnce(String) -> String,
) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut input = ZipArchive::new(Cursor::new(bytes))?;
    let mut out = ZipWriter::new(Cursor::new(Vec::new()));
    let mut edit = Some(edit);
    for i in 0..input.len() {
        let mut member = input.by_index(i)?;
        let name = member.name()?.into_owned();
        if name == part {
            let mut xml = String::new();
            member.read_to_string(&mut xml)?;
            out.start_file(
                name,
                SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
            )?;
            let replacement = edit.take().ok_or("합성 ZIP 멤버 중복")?(xml);
            out.write_all(replacement.as_bytes())?;
        } else {
            out.raw_copy_file(member)?;
        }
    }
    assert!(edit.is_none(), "{part}");
    Ok(out.finish()?.into_inner())
}

#[test]
fn four_trades_recompute_direct_and_components() -> TestResult {
    let bytes = book(trade_book(&["건축", "토목", "기계설비", "전기"]))?;
    let r = audit_workbook_rollup(&bytes, "합성.xlsx")?;
    verified(&r);
    assert_eq!(r.format, WORKBOOK_ROLLUP_FORMAT);
    assert_eq!(r.file_sha256, sha256_hex(&bytes));
    assert_eq!(r.summary.matched_trade_count, 4);
    assert_eq!(r.summary.sum_of_detail_recomputed_total, "280");
    assert_eq!(r.summary_sheet.as_deref(), Some("갑지"));
    let d = &r.detail_sheets[3];
    assert_eq!(
        [
            d.recomputed_material.as_deref(),
            d.recomputed_labor.as_deref(),
            d.recomputed_expense.as_deref()
        ],
        [Some("80"), Some("24"), Some("8")]
    );
    assert_eq!(d.internal_mismatch_delta.as_deref(), Some("0"));
    Ok(())
}

#[test]
fn five_trade_one_won_drift() -> TestResult {
    let mut s = trade_book(&["건축", "토목", "기계", "전기", "조경"]);
    s[0].1[5][4] = CellVal::number("139");
    s[0].1[6][4] = CellVal::number("419");
    let r = run(s)?;
    assert_eq!(r.status, "ROLLUP_MISMATCH");
    assert_eq!(r.trade_reconciliations[4].delta_krw.as_deref(), Some("-1"));
    assert_eq!(r.summary.direct_rollup_delta.as_deref(), Some("-1"));
    Ok(())
}

#[test]
fn tampered_trade_is_localized_even_if_direct_total_agrees() -> TestResult {
    let mut s = trade_book(&["건축", "토목"]);
    s[0].1[1][4] = CellVal::number("45");
    let r = run(s)?;
    let f = r
        .findings
        .iter()
        .find(|f| f.code == "TRADE_ROLLUP_MISMATCH")
        .ok_or("공종 오류 누락")?;
    assert_eq!(
        (f.sheet_name.as_deref(), f.row, f.delta.as_deref()),
        (Some("갑지"), Some(2), Some("17"))
    );
    assert_eq!(r.summary.direct_rollup_delta.as_deref(), Some("0"));
    Ok(())
}

#[test]
fn orphan_visible_detail() -> TestResult {
    let mut s = trade_book(&["건축"]);
    s.push(("토목".into(), detail("37")));
    let r = run(s)?;
    assert!(has(&r, "ORPHAN_DETAIL_SHEET"));
    assert_eq!(r.summary.orphan_detail_sheet_count, 1);
    assert_eq!(r.summary.direct_rollup_delta.as_deref(), Some("-37"));
    Ok(())
}

#[test]
fn missing_listed_trade() -> TestResult {
    let mut s = trade_book(&["건축"]);
    s[0].1.push(text(&["전기", "", "", "", "8"]));
    let r = run(s)?;
    assert!(has(&r, "MISSING_DETAIL_SHEET"));
    assert_eq!(r.summary.missing_detail_sheet_count, 1);
    assert!(r.trade_reconciliations[1].delta_krw.is_none());
    Ok(())
}

#[test]
fn both_hidden_states_are_in_inventory() -> TestResult {
    let mut s = trade_book(&["건축"]);
    for n in ["건축공사_구버전", "토목공사_백업"] {
        s.push((n.into(), detail("12345")));
    }
    let bytes = rewrite(&book(s)?, "xl/workbook.xml", |xml| {
        xml.replace(
            "name=\"건축공사_구버전\"",
            "name=\"건축공사_구버전\" state=\"hidden\"",
        )
        .replace(
            "name=\"토목공사_백업\"",
            "name=\"토목공사_백업\" state=\"veryHidden\"",
        )
    })?;
    let r = audit_workbook_rollup(&bytes, "합성.xlsx")?;
    verified(&r);
    assert_eq!(r.summary.hidden_sheet_count, 2);
    assert_eq!(r.summary.sum_of_detail_recomputed_total, "28");
    assert_eq!(
        r.ignored_sheets
            .iter()
            .map(|s| s.state.as_str())
            .collect::<Vec<_>>(),
        ["hidden", "veryHidden"]
    );
    assert_eq!(
        r.findings
            .iter()
            .filter(|f| f.code == "HIDDEN_BOQ_SHEET" && f.severity == Severity::Warning)
            .count(),
        2
    );
    Ok(())
}

#[test]
fn cover_and_unit_price_sheets_are_listed() -> TestResult {
    let mut s = trade_book(&["건축"]);
    for n in ["표지", "일위대가", "단가산출서"] {
        s.push((n.into(), detail("9000")));
    }
    let r = run(s)?;
    verified(&r);
    assert_eq!(
        r.ignored_sheets
            .iter()
            .map(|s| s.sheet_name.as_str())
            .collect::<Vec<_>>(),
        ["표지", "일위대가", "단가산출서"]
    );
    assert_eq!(r.summary.orphan_detail_sheet_count, 0);
    Ok(())
}

#[test]
fn even_exact_spelling_cannot_resolve_colliding_sheets() -> TestResult {
    let r = run(vec![
        ("집계표".into(), summary(&[("건축공사", "28")])),
        ("건축공사".into(), detail("28")),
        ("건축내역".into(), detail("28")),
    ])?;
    assert!(has(&r, "AMBIGUOUS_TRADE_MATCH"));
    assert_eq!(r.status, "ROLLUP_NEEDS_REVIEW");
    assert_eq!(r.trade_reconciliations[0].match_status, "AMBIGUOUS_MATCH");
    assert!(r.trade_reconciliations[0].matched_detail_sheet.is_none());
    Ok(())
}

#[test]
fn two_summary_rows_cannot_claim_one_detail() -> TestResult {
    let r = run(vec![
        (
            "총괄표".into(),
            summary(&[("건축공사", "20"), ("건축", "8")]),
        ),
        ("건축공사".into(), detail("28")),
    ])?;
    assert_eq!(r.summary.matched_trade_count, 0);
    assert!(
        r.trade_reconciliations
            .iter()
            .all(|r| r.match_status == "AMBIGUOUS_MATCH")
    );
    assert!(has(&r, "AMBIGUOUS_TRADE_MATCH"));
    Ok(())
}

#[test]
fn bad_detail_arithmetic_blocks_verification() -> TestResult {
    let mut d = detail("100");
    d[1][4] = CellVal::number("101");
    let r = run(vec![
        ("갑지".into(), summary(&[("기계", "101")])),
        ("기계공사".into(), d),
    ])?;
    assert!(has(&r, "DETAIL_INTERNAL_HEALTH_ERROR"));
    assert!(has(&r, "AMOUNT_MISMATCH"));
    assert_ne!(r.status, "ROLLUP_VERIFIED");
    assert_eq!(r.detail_sheets[0].recomputed_total, "100");
    Ok(())
}

#[test]
fn unmapped_empty_or_duplicate_detail_blocks_verification() -> TestResult {
    for d in [
        vec![],
        vec![text(&["메모"])],
        vec![
            text(&["품명", "단위", "수량", "수량", "단가", "금액"]),
            text(&["품목", "식", "1", "2", "28", "28"]),
        ],
    ] {
        let r = run(vec![
            ("갑지".into(), summary(&[("전기", "0")])),
            ("전기".into(), d),
        ])?;
        assert_eq!(r.status, "ROLLUP_NEEDS_REVIEW");
        assert!(has(&r, "DETAIL_NEEDS_MAPPING"));
        assert_eq!(r.summary.needs_mapping_detail_count, 1);
        assert_eq!(
            r.trade_reconciliations[0].match_status,
            "DETAIL_NEEDS_MAPPING"
        );
    }
    Ok(())
}

const FEES: [&str; 12] = [
    "간접노무비",
    "산재보험료",
    "고용보험료",
    "국민건강보험료",
    "국민연금보험료",
    "노인장기요양보험료",
    "퇴직공제부금",
    "산업안전보건관리비",
    "환경보전비",
    "공사이행보증서발급수수료",
    "건설하도급대금지급보증서발급수수료",
    "기타경비",
];

fn cost_book(change: Option<(&str, &str)>) -> Sheets {
    let mut rows = vec![text(&["비목", "금액"])];
    let mut add = |key: &str, value: &str| {
        let actual = change
            .filter(|(name, _)| *name == key)
            .map_or(value, |(_, v)| v);
        rows.push(pair_row(key, actual));
    };
    for (k, v) in [
        ("직접재료비", "200"),
        ("직접노무비", "60"),
        ("직접경비", "20"),
        ("직접공사비", "280"),
    ] {
        add(k, v);
    }
    for (i, label) in FEES.iter().enumerate() {
        add(label, &(i + 1).to_string());
    }
    for (k, v) in [
        ("소계(순공사원가)", "358"),
        ("일반관리비", "21"),
        ("이윤", "26"),
        ("공급가액", "405"),
        ("부가가치세", "40"),
        ("총공사비", "445"),
    ] {
        add(k, v);
    }
    vec![
        ("공사원가계산서".into(), rows),
        ("건축공사".into(), split_detail(7)),
        ("토목공사".into(), split_detail(3)),
    ]
}

#[test]
fn full_cost_statement_verifies_without_double_counting_subtotal() -> TestResult {
    let r = run(cost_book(None))?;
    verified(&r);
    let w = r.waterfall.ok_or("원가계산서 누락")?;
    assert_eq!(w.direct_material.as_deref(), Some("200"));
    assert_eq!(w.indirect_lines.len(), 13);
    assert!(w.indirect_lines[12].is_subtotal);
    assert_eq!(w.supply_total_recomputed, "405");
    assert_eq!(w.supply_total_delta.as_deref(), Some("0"));
    assert_eq!(w.vat_expected_10pct, "40.5");
    assert_eq!(w.vat_delta.as_deref(), Some("-0.5"));
    assert_eq!(w.grand_total_delta.as_deref(), Some("0"));
    Ok(())
}

#[test]
fn cost_statement_localizes_tampering_and_vat_threshold() -> TestResult {
    for (label, value, code, delta) in [
        ("총공사비", "447", "GRAND_TOTAL_MISMATCH", "2"),
        ("부가가치세", "43", "VAT_MISMATCH", "2.5"),
        ("일반관리비", "32", "SUPPLY_TOTAL_MISMATCH", "-11"),
        ("소계(순공사원가)", "350", "NET_COST_MISMATCH", "-8"),
    ] {
        let r = run(cost_book(Some((label, value))))?;
        assert_eq!(r.status, "ROLLUP_MISMATCH");
        assert!(
            r.findings
                .iter()
                .any(|f| f.code == code && f.delta.as_deref() == Some(delta)),
            "{:?}",
            r.findings
        );
    }
    Ok(())
}

#[test]
fn negative_trade_conserves_all_korean_spellings() -> TestResult {
    for (left, right) in [
        ("△1,250", "(1,250)"),
        ("▲1,250", "-1250"),
        ("(1,250)", "△1,250"),
    ] {
        let r = run(vec![
            ("갑지".into(), summary(&[("감액공제", left)])),
            ("감액공제".into(), detail(right)),
        ])?;
        verified(&r);
        assert_eq!(r.summary.sum_of_detail_recomputed_total, "-1250");
    }
    Ok(())
}

#[test]
fn summary_needs_neither_quantity_nor_unit_and_normalizes_ordinals() -> TestResult {
    let mut s = trade_book(&["건축", "토목", "전기", "기계", "조경"]);
    for (i, label) in [
        "１．【건축】",
        "2) 토목내역",
        "(3)전기 세부내역",
        "제4장 기계",
        "Ⅰ. 조경",
    ]
    .iter()
    .enumerate()
    {
        s[0].1[i + 1][0] = CellVal::text(*label);
    }
    let r = run(s)?;
    verified(&r);
    assert_eq!(r.summary.matched_trade_count, 5);
    Ok(())
}

#[test]
fn cached_and_uncached_numeric_summary_formulas() -> TestResult {
    let bytes = book(vec![
        ("갑지".into(), summary(&[("건축", "42")])),
        ("건축공사".into(), detail("42")),
    ])?;
    for cached in [true, false] {
        let altered = rewrite(&bytes, "xl/worksheets/sheet1.xml", |xml| {
            let v = if cached { "<v>42</v>" } else { "" };
            xml.replace("<v>42</v>", &format!("<f>6*7</f>{v}"))
        })?;
        let r = audit_workbook_rollup(&altered, "합성.xlsx")?;
        if cached {
            verified(&r);
        } else {
            assert_eq!(r.status, "ROLLUP_NEEDS_REVIEW");
            assert!(
                r.findings
                    .iter()
                    .any(|f| f.code == "FORMULA_NO_CACHE" && f.row == Some(2))
            );
        }
    }
    Ok(())
}

#[test]
fn swapped_components_fail_even_at_zero_total_delta() -> TestResult {
    let mut s = trade_book(&["건축"]);
    s[0].1[1].swap(1, 2);
    let r = run(s)?;
    assert_eq!(r.status, "ROLLUP_MISMATCH");
    assert_eq!(r.trade_reconciliations[0].delta_krw.as_deref(), Some("0"));
    assert!(has(&r, "MATERIAL_MISMATCH") && has(&r, "LABOR_MISMATCH"));
    assert_eq!(r.summary.mismatch_trade_count, 1);
    Ok(())
}

#[test]
fn twenty_trades_have_reproducible_json_hash() -> TestResult {
    let names: Vec<_> = (1..=20).map(|i| format!("공종{i:02}")).collect();
    let bytes = book(trade_book(
        &names.iter().map(String::as_str).collect::<Vec<_>>(),
    ))?;
    let start = Instant::now();
    let audit = || audit_workbook_rollup(&bytes, "합성20.xlsx");
    let r = audit()?;
    verified(&r);
    assert_eq!(r.summary.matched_trade_count, 20);
    assert_eq!(r.summary.sum_of_detail_recomputed_total, "5880");
    let digest = sha256_hex(&serde_json::to_vec(&r)?);
    assert_eq!(digest, sha256_hex(&serde_json::to_vec(&audit()?)?));
    println!(
        "ROLLUP_20 two_audits_ms={} json_sha256={digest}",
        start.elapsed().as_millis()
    );
    Ok(())
}

#[test]
fn workbook_sheet_limit_and_absent_summary() -> TestResult {
    let r = run(vec![("건축".into(), detail("100"))])?;
    assert_eq!(r.status, "SUMMARY_SHEET_NOT_FOUND");
    assert_eq!(r.detail_sheets.len(), 1);
    let too_many = (0..257).map(|n| (format!("공종{n}"), vec![])).collect();
    let err = run(too_many).err().ok_or("시트 상한 미적용")?;
    assert!(matches!(err, BoqError::Xlsx(_)));
    assert_eq!(err.code(), "LIMIT");
    Ok(())
}

#[test]
fn preserves_sixty_digits_and_one_won_at_the_boundary() -> TestResult {
    let n = format!("1{}7", "0".repeat(58));
    let m = format!("1{}8", "0".repeat(58));
    let r = run(vec![
        ("집계표".into(), summary(&[("전기", &m)])),
        ("전기".into(), detail(&n)),
    ])?;
    assert_eq!(r.detail_sheets[0].recomputed_total, n);
    assert_eq!(r.trade_reconciliations[0].delta_krw.as_deref(), Some("1"));
    Ok(())
}

#[test]
fn restoring_long_decimals_also_restores_rounding_evidence() -> TestResult {
    let price = "1234567890123456.73";
    let value = "2469135780246913.46";
    let d = vec![
        text(&[
            "품명",
            "단위",
            "수량",
            "재료비단가",
            "재료비금액",
            "합계금액",
        ]),
        text(&["정밀 품목", "m", "2", price, value, value]),
    ];
    let r = run(vec![
        ("갑지".into(), summary(&[("정밀", value)])),
        ("정밀공사".into(), d),
    ])?;
    verified(&r);
    assert_eq!(
        r.detail_sheets[0].recomputed_material.as_deref(),
        Some(value)
    );
    Ok(())
}

#[test]
fn missing_quantity_records_underlying_health_error() -> TestResult {
    let mut d = detail("100");
    d.push(text(&["합성 미정", "식", "", "10", "10"]));
    let r = run(vec![
        ("갑지".into(), summary(&[("기계", "100")])),
        ("기계".into(), d),
    ])?;
    assert!(has(&r, "MISSING_QUANTITY") && has(&r, "DETAIL_INTERNAL_HEALTH_ERROR"));
    assert_eq!(r.status, "ROLLUP_NEEDS_REVIEW");
    Ok(())
}

#[test]
fn total_only_trade_summary_cannot_hide_all_orphans() -> TestResult {
    let r = run(vec![
        ("갑지".into(), summary(&[("합계", "40")])),
        ("전기".into(), detail("40")),
    ])?;
    assert_eq!(r.summary.direct_rollup_delta.as_deref(), Some("0"));
    assert_eq!(r.summary.orphan_detail_sheet_count, 1);
    assert_ne!(r.status, "ROLLUP_VERIFIED");
    Ok(())
}

#[test]
fn two_readable_summary_sheets_require_selection() -> TestResult {
    let mut s = trade_book(&["건축"]);
    s.push(("집계표".into(), summary(&[("건축", "28")])));
    let r = run(s)?;
    assert!(has(&r, "AMBIGUOUS_SUMMARY_SHEET"));
    assert!(r.summary_sheet.is_none());
    assert_eq!(r.ignored_sheets.len(), 2);
    assert_eq!(r.status, "ROLLUP_NEEDS_REVIEW");
    Ok(())
}

#[test]
fn merged_cost_header_uses_specific_fee_label() -> TestResult {
    let mut s = cost_book(None);
    for (i, line) in s[0].1.iter_mut().enumerate() {
        if (5..17).contains(&i) {
            line.insert(0, CellVal::text("경비"));
        } else {
            line.insert(1, CellVal::Empty);
        }
    }
    let bytes = rewrite(&book(s)?, "xl/worksheets/sheet1.xml", |s| {
        s.replace(
            "</worksheet>",
            "<mergeCells><mergeCell ref=\"A1:B1\"/></mergeCells></worksheet>",
        )
    })?;
    let r = audit_workbook_rollup(&bytes, "합성.xlsx")?;
    verified(&r);
    let w = r.waterfall.ok_or("원가계산서 누락")?;
    assert_eq!(w.indirect_lines[1].label, "산재보험료");
    Ok(())
}

#[test]
fn incomplete_waterfall_and_invalid_number_never_verify() -> TestResult {
    let mut s = cost_book(None);
    s[0].1.pop();
    let r = run(s)?;
    assert!(has(&r, "WATERFALL_INCOMPLETE"));
    assert_eq!(r.status, "ROLLUP_NEEDS_REVIEW");
    let r = run(vec![
        ("총괄표".into(), summary(&[("토목", "1,25")])),
        ("토목".into(), detail("125")),
    ])?;
    assert!(has(&r, "INVALID_SUMMARY_AMOUNT"));
    assert_eq!(r.status, "ROLLUP_NEEDS_REVIEW");
    Ok(())
}

const SEED: u64 = 0xA57A_2026_1202_0001;

#[test]
fn amount_only_components_must_add_to_the_item_total() -> TestResult {
    let d = vec![
        text(&[
            "품명",
            "단위",
            "수량",
            "단가",
            "재료비",
            "노무비",
            "경비",
            "합계",
        ]),
        text(&["합성 배관", "식", "1", "50", "10", "20", "10", "50"]),
    ];
    let r = run(vec![
        ("갑지".into(), summary(&[("배관", "50")])),
        ("배관".into(), d),
    ])?;
    assert!(has(&r, "DETAIL_COMPONENT_SUM_MISMATCH"));
    assert!(has(&r, "DETAIL_INTERNAL_HEALTH_ERROR"));
    Ok(())
}

#[test]
fn percent_unit_without_component_columns_uses_a_hundredth() -> TestResult {
    let d = vec![
        text(&["품명", "단위", "수량", "단가", "금액"]),
        text(&["합성 할증", "％", "10", "250", "25"]),
    ];
    let r = run(vec![
        ("갑지".into(), summary(&[("할증", "25")])),
        ("할증".into(), d),
    ])?;
    verified(&r);
    assert_eq!(r.detail_sheets[0].recomputed_total, "25");
    Ok(())
}

struct SplitMix64(u64);

impl SplitMix64 {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn below(&mut self, end: usize) -> usize {
        (self.next() % end as u64) as usize
    }
    fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            items.swap(i, self.below(i + 1));
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum MoneyMode {
    Integer,
    Hundredths,
    Truncate,
    HalfUp,
    Tens,
}

impl MoneyMode {
    // 독립 기준값은 i128 고정소수점으로 계산한다. 수량의 분모는 2, 긴 소수의 분모는 100이다.
    fn amount(self, item: &Item) -> i128 {
        let product = i128::from(item.twice_quantity) * item.price;
        match self {
            Self::HalfUp => product.signum() * ((product.abs() + 1) / 2),
            Self::Tens => (product / 20) * 10,
            _ => product / 2,
        }
    }
    fn display(self, value: i128) -> String {
        if self != Self::Hundredths {
            return value.to_string();
        }
        let n = value.abs();
        let sign = if value < 0 { "-" } else { "" };
        let raw = format!("{sign}{}.{:02}", n / 100, n % 100);
        raw.trim_end_matches('0').trim_end_matches('.').into()
    }
}

#[derive(Clone)]
struct Item {
    id: usize,
    group: usize,
    twice_quantity: i32,
    price: i128,
    unit: &'static str,
}

fn signed(raw: String, style: usize) -> String {
    let Some(n) = raw.strip_prefix('-') else {
        return raw;
    };
    match style % 4 {
        0 => format!("({n})"),
        1 => format!("△{n}"),
        2 => format!("▲{n}"),
        _ => raw,
    }
}

fn revision_headers(layout: usize) -> Rows {
    match layout {
        0 | 1 => {
            let mut rows = vec![text(&["품명", "단위", "수량", "재료비", "", "합계", ""])];
            if layout == 1 {
                rows.push(text(&["", "", "", "직접재료비", "", "", ""]));
            }
            rows.push(text(&["", "", "", "단가", "금액", "단가", "금액"]));
            rows
        }
        2 => vec![text(&[
            "품 명\n(공종)",
            "단 위",
            "수 량",
            "재료비／단가",
            "재료비／금액",
            "합계／단가",
            "합계／금액",
        ])],
        _ => vec![text(&[
            "품명",
            "단위",
            "수량",
            "재료비단가",
            "재료비금액",
            "합계단가",
            "합계금액",
        ])],
    }
}

fn revision(
    items: &[Item],
    groups: usize,
    mode: MoneyMode,
    layout: usize,
    preamble: usize,
    style: usize,
) -> Result<(Vec<u8>, String), BoqError> {
    let mut rows: Rows = (0..preamble)
        .map(|i| text(&[&format!("합성 변경내역 안내 {i}")]))
        .collect();
    rows.extend(revision_headers(layout));
    let mut total = 0i128;
    for group in 0..groups {
        rows.push(text(&[&format!("{}. 합성공종 {group}", group + 1)]));
        let mut subtotal = 0i128;
        for item in items.iter().filter(|i| i.group == group) {
            let q = item.twice_quantity;
            let qty = if q % 2 == 0 {
                (q / 2).to_string()
            } else {
                format!("{}.5", q / 2)
            };
            let amount = mode.amount(item);
            let p = signed(mode.display(item.price), style + item.id);
            let a = signed(mode.display(amount), style + item.id + 1);
            rows.push(text(&[
                &format!("합성 자재 {}", item.id),
                item.unit,
                &qty,
                &p,
                &a,
                &p,
                &a,
            ]));
            subtotal += amount;
        }
        total += subtotal;
        let sub = mode.display(subtotal);
        rows.push(text(&["소계", "", "", "", &sub, "", &sub]));
        if (style + group).is_multiple_of(3) {
            rows.push(text(&["이월", "", "", "", "", "", "0"]));
        }
    }
    let bytes = write_xlsx_sheets(&[("공종별내역서", rows)])?;
    Ok((bytes, mode.display(total)))
}

fn fuzz_pair(case: usize, rng: &mut SplitMix64) -> Result<(String, bool), Box<dyn Error>> {
    let mode = match case % 8 {
        0 | 1 => MoneyMode::Hundredths,
        2 => MoneyMode::Truncate,
        3 => MoneyMode::HalfUp,
        4 => MoneyMode::Tens,
        _ => MoneyMode::Integer,
    };
    let count = if case.is_multiple_of(23) {
        35
    } else {
        1 + rng.below(if case.is_multiple_of(5) { 35 } else { 11 })
    };
    let groups = 1 + rng.below(count.min(4));
    let mut before = Vec::new();
    for i in 0..count {
        let mut price = 1 + i128::from(rng.next() % 8000);
        if mode == MoneyMode::Hundredths {
            let digits = 16 + rng.below(13);
            price += 10_i128.pow(digits as u32 - 1);
        } else if !matches!(mode, MoneyMode::Integer) {
            price = 2 * price + 1;
        }
        if (case + i).is_multiple_of(4) {
            price = -price;
        }
        let fractional_qty = !matches!(mode, MoneyMode::Integer | MoneyMode::Hundredths);
        before.push(Item {
            id: i,
            group: i % groups,
            twice_quantity: 2 * (1 + rng.below(7) as i32) + i32::from(fractional_qty),
            price,
            unit: "m",
        });
    }
    let mut after = before.clone();
    let change = rng.below(count);
    after[change].twice_quantity += 2;
    let repriced = rng.below(count);
    after[repriced].price += 2 * (1 + rng.below(50) as i128);
    if case.is_multiple_of(3) {
        after[change].unit = "cm";
    }
    if count > 1 && case.is_multiple_of(4) {
        after.remove(rng.below(count));
    }
    if after.len() < 35 && case.is_multiple_of(5) {
        let mut added = before[rng.below(count)].clone();
        added.id = count;
        after.push(added);
    }
    rng.shuffle(&mut before);
    rng.shuffle(&mut after);
    let (before_bytes, before_total) =
        revision(&before, groups, mode, case % 4, rng.below(9), case)?;
    let (after_bytes, after_total) =
        revision(&after, groups, mode, (case + 1) % 4, rng.below(9), case + 1)?;
    let compare = || {
        diff_xlsx_revisions(
            &before_bytes,
            "당초.xlsx",
            &after_bytes,
            "변경.xlsx",
            "합성공사",
        )
    };
    let diff = compare().map_err(|e| format!("유효 비교 {case}: {e}"))?;
    let s = &diff.summary;
    assert_eq!(
        diff.rows.iter().filter(|r| r.before_row.is_some()).count(),
        before.len()
    );
    assert_eq!(
        diff.rows.iter().filter(|r| r.after_row.is_some()).count(),
        after.len()
    );
    let before_map: std::collections::BTreeMap<String, String> = before
        .iter()
        .map(|i| (format!("합성 자재 {}", i.id), mode.display(mode.amount(i))))
        .collect();
    let after_map: std::collections::BTreeMap<String, String> = after
        .iter()
        .map(|i| (format!("합성 자재 {}", i.id), mode.display(mode.amount(i))))
        .collect();
    for row in &diff.rows {
        let name = row.name.trim();
        let expected_before = before_map.get(name).map_or("0", String::as_str);
        let expected_after = after_map.get(name).map_or("0", String::as_str);
        assert_eq!(
            row.before_amount, expected_before,
            "품목 대응 당초 {case} {name}"
        );
        assert_eq!(
            row.after_amount, expected_after,
            "품목 대응 변경 {case} {name}"
        );
    }
    assert_eq!(
        (&s.before_total, &s.after_total),
        (&before_total, &after_total),
        "독립 원장 {case}"
    );
    assert_eq!(
        dec_add(&s.before_total, &s.delta_total)?,
        s.after_total,
        "총액 보존 {case}"
    );
    let factors = [
        &s.quantity_effect_total,
        &s.price_effect_total,
        &s.unit_change_unclassified_total,
        &s.added_total,
        &s.removed_total,
    ];
    let factor_sum = factors
        .into_iter()
        .try_fold("0".to_owned(), |n, v| dec_add(&n, v))?;
    assert_eq!(factor_sum, s.delta_total, "요인 보존 {case}");
    validate_boq_diff_report(&diff)?;
    let roundtrip = case.is_multiple_of(25);
    if roundtrip {
        let raw = xlsx_read::read_xlsx(&export_change_xlsx(&diff)?, None)?;
        let sheets = raw["sheets"].as_array().ok_or("내보낸 시트 누락")?;
        assert_eq!(sheets.len(), 3);
        assert_eq!(sheets[1]["name"], "증감요인_요약");
        let cells = sheets[1]["cells"].as_array().ok_or("변경 요약 누락")?;
        for (label, amount) in [
            ("당초 합계", &s.before_total),
            ("변경 합계", &s.after_total),
            ("총 증감액", &s.delta_total),
        ] {
            let row = cells
                .iter()
                .find(|c| c["column"] == 1 && c["value"] == label)
                .ok_or("요약 행 누락")?;
            assert!(cells.iter().any(|c| c["row"] == row["row"]
                && c["column"] == 2
                && c["value"].as_str() == Some(amount.as_str())));
        }
    }
    let digest = sha256_hex(&serde_json::to_vec(&diff)?);
    assert_eq!(
        digest,
        sha256_hex(&serde_json::to_vec(&compare()?)?),
        "비교 해시 {case}"
    );
    Ok((digest, roundtrip))
}

fn fuzz_rollup(case: usize, rng: &mut SplitMix64) -> Result<(String, bool), Box<dyn Error>> {
    let n = 2 + rng.below(4);
    let names: Vec<_> = (0..n).map(|i| format!("합성공종{case}-{i}")).collect();
    let mut sheets = trade_book(&names.iter().map(String::as_str).collect::<Vec<_>>());
    let pos = 1 + rng.below(n);
    let expected = match case % 10 {
        0 | 5 => None,
        1 => {
            let origin = 28 * pos as i64;
            let drift = 1 + rng.below(99) as i64;
            sheets[0].1[pos][4] = CellVal::number((origin - drift).to_string());
            Some(("TRADE_ROLLUP_MISMATCH", Some((-drift).to_string())))
        }
        2 => {
            sheets[0].1[pos].swap(1, 2);
            Some(("MATERIAL_MISMATCH", Some((-14 * (pos as i64)).to_string())))
        }
        3 => {
            sheets.remove(pos);
            Some(("MISSING_DETAIL_SHEET", None))
        }
        4 => {
            sheets[0].1.remove(pos);
            Some(("ORPHAN_DETAIL_SHEET", None))
        }
        6 => {
            sheets[0].1[pos][1] = CellVal::Empty;
            Some(("MATERIAL_MISMATCH", Some((-20 * (pos as i64)).to_string())))
        }
        7 => {
            sheets[0].1.push(text(&["※추가공종", "", "", "", "50"]));
            Some(("NOTE_ROW_WITH_AMOUNT", None))
        }
        8 => {
            sheets[pos]
                .1
                .push(text(&["미분류품목", "", "", "", "", "", "", "", "", "50"]));
            Some(("DETAIL_UNCLEAR_MONETARY_ROW", None))
        }
        _ => {
            sheets = cost_book(Some(("부가가치세", "42")));
            Some(("VAT_MISMATCH", Some("1.5".to_string())))
        }
    };
    let bytes = book(sheets)?;
    let audit = || audit_workbook_rollup(&bytes, "합성공종.xlsx");
    let report = audit()?;
    if let Some((code, delta)) = expected {
        assert_ne!(report.status, "ROLLUP_VERIFIED", "변조 누락 {case}");
        assert!(
            report
                .findings
                .iter()
                .any(|f| f.code == code && f.delta == delta),
            "공종 변조 {case}: {:?}",
            report.findings
        );
    } else {
        verified(&report);
    }
    let digest = sha256_hex(&serde_json::to_vec(&report)?);
    assert_eq!(
        digest,
        sha256_hex(&serde_json::to_vec(&audit()?)?),
        "집계 해시 {case}"
    );
    Ok((digest, report.status != "ROLLUP_VERIFIED"))
}

fn fuzz_hostile(case: usize, rng: &mut SplitMix64) -> Result<String, Box<dyn Error>> {
    let amount = (1 + rng.below(100_000)).to_string();
    let extreme = if case % 8 == 3 {
        "9".repeat(61 + rng.below(90))
    } else {
        format!("1e{}", 100 + rng.below(9000))
    };
    let v = if case % 4 == 3 { &extreme } else { &amount };
    let mut bytes = book(vec![
        ("갑지".into(), summary(&[("건축", v)])),
        ("건축공사".into(), detail(&amount)),
    ])?;
    match case % 4 {
        0 => {
            bytes.truncate(8 + rng.below(16));
            bytes[0] = 0xff;
        }
        1 => bytes.truncate(32 + rng.below(bytes.len() / 2)),
        2 => {
            bytes = rewrite(&bytes, "xl/worksheets/sheet1.xml", |s| {
                s.replace("</sheetData>", "</invalid>")
            })?;
        }
        _ => {}
    }
    let reject = || -> Result<Vec<u8>, Box<dyn Error>> {
        let err = audit_workbook_rollup(&bytes, "손상합성.xlsx")
            .err()
            .ok_or("손상 입력을 승인함")?;
        if case % 4 == 3 {
            assert!(
                matches!(&err, BoqError::Invalid(m) if m.starts_with("DECIMAL_LIMIT")),
                "{err}"
            );
        } else {
            assert!(matches!(&err, BoqError::Xlsx(_)), "{err}");
        }
        Ok(serde_json::to_vec(&(err.code(), err.to_string()))?)
    };
    let digest = sha256_hex(&reject()?);
    assert_eq!(digest, sha256_hex(&reject()?), "거부 결과 해시 {case}");
    Ok(digest)
}

#[test]
fn fuzz_1000_seeded_boq_and_diff_invariants() -> TestResult {
    let start = Instant::now();
    let mut rng = SplitMix64(SEED);
    let mut hashes = Vec::with_capacity(1000);
    let mut exports = 0;
    for case in 0..800 {
        let (hash, roundtrip) = fuzz_pair(case, &mut rng)?;
        hashes.push(hash);
        exports += usize::from(roundtrip);
    }
    let pairs = hashes.len();
    let mut detected = 0;
    for case in 0..100 {
        let (hash, dirty) = fuzz_rollup(case, &mut rng)?;
        hashes.push(hash);
        detected += usize::from(dirty);
    }
    let rollups = hashes.len() - pairs;
    for case in 0..100 {
        hashes.push(fuzz_hostile(case, &mut rng)?);
    }
    let replays = hashes.len();
    let hostile = replays - pairs - rollups;
    let clean = rollups - detected;
    assert_eq!(
        (pairs, clean, detected, hostile, exports, replays),
        (800, 20, 80, 100, 32, 1000)
    );
    let elapsed = start.elapsed();
    println!(
        "FUZZ_1000 seed={SEED:#018x} pairs={pairs} rollups={rollups} clean={clean} detected={detected} hostile_rejected={hostile} exports={exports} sha_replays={replays} panics=0 conservation_drifts=0 elapsed_ms={} sha256={}",
        elapsed.as_millis(),
        sha256_hex(hashes.concat().as_bytes())
    );
    assert!(elapsed.as_secs() < 30, "1,000건 실행 시간 {elapsed:?}");
    Ok(())
}

#[test]
fn r01_vat_rejects_one_won_drift_and_fractional_vat() -> TestResult {
    let mut rows = vec![text(&["비목", "금액"])];
    for (k, v) in [
        ("직접공사비", "280"),
        ("공급가액", "280"),
        ("부가가치세", "29"),
        ("총공사비", "309"),
    ] {
        rows.push(pair_row(k, v));
    }
    let r = run(vec![
        ("공사원가계산서".into(), rows),
        ("건축공사".into(), split_detail(10)),
    ])?;
    assert_eq!(r.status, "ROLLUP_MISMATCH");
    assert!(
        r.findings
            .iter()
            .any(|f| f.code == "VAT_MISMATCH" && f.delta.as_deref() == Some("1"))
    );

    let mut frac = cost_book(Some(("부가가치세", "40.5")));
    frac[0].1.last_mut().ok_or("행 누락")?[1] = CellVal::number("445.5");
    let r = run(frac)?;
    assert_eq!(r.status, "ROLLUP_MISMATCH");
    assert!(has(&r, "VAT_MISMATCH"));

    let mut round_up = cost_book(Some(("부가가치세", "41")));
    round_up[0].1.last_mut().ok_or("행 누락")?[1] = CellVal::number("446");
    verified(&run(round_up)?);
    Ok(())
}

#[test]
fn r02_blank_mapped_component_on_summary_fails() -> TestResult {
    let mut s = trade_book(&["건축"]);
    s[0].1[1][1] = CellVal::Empty;
    let r = run(s)?;
    assert_eq!(r.status, "ROLLUP_MISMATCH");
    assert!(
        r.findings
            .iter()
            .any(|f| f.code == "MATERIAL_MISMATCH" && f.delta.as_deref() == Some("-20"))
    );
    Ok(())
}

#[test]
fn r03_mixed_price_and_amount_only_components_conserve_total() -> TestResult {
    let d = vec![
        text(&[
            "품명",
            "단위",
            "수량",
            "재료비단가",
            "재료비금액",
            "노무비금액",
            "합계금액",
        ]),
        text(&["합성혼합", "식", "1", "100", "100", "50", "100"]),
    ];
    let r = run(vec![
        ("갑지".into(), summary(&[("건축", "100")])),
        ("건축공사".into(), d),
    ])?;
    assert!(has(&r, "DETAIL_COMPONENT_SUM_MISMATCH"));
    assert!(has(&r, "DETAIL_INTERNAL_HEALTH_ERROR"));
    assert_ne!(r.status, "ROLLUP_VERIFIED");
    Ok(())
}

#[test]
fn r04_unclear_monetary_detail_row_blocks_verification() -> TestResult {
    let mut d = detail("100");
    d.push(text(&["추가누락", "", "", "50", "50"]));
    let r = run(vec![
        ("갑지".into(), summary(&[("건축", "100")])),
        ("건축공사".into(), d),
    ])?;
    assert!(has(&r, "DETAIL_UNCLEAR_MONETARY_ROW"));
    assert!(has(&r, "DETAIL_INTERNAL_HEALTH_ERROR"));
    assert_eq!(r.status, "ROLLUP_NEEDS_REVIEW");
    Ok(())
}

#[test]
fn r05_plain_subtotal_in_waterfall_checked_and_extra_rejected() -> TestResult {
    let mut tampered = cost_book(None);
    for row in &mut tampered[0].1 {
        if matches!(&row[0], CellVal::Str(t) if t == "소계(순공사원가)") {
            row[0] = CellVal::text("소계");
            row[1] = CellVal::number("999");
        }
    }
    let r = run(tampered)?;
    assert_eq!(r.status, "ROLLUP_MISMATCH");
    assert!(
        r.findings
            .iter()
            .any(|f| f.code == "NET_COST_MISMATCH" && f.delta.as_deref() == Some("641"))
    );

    let mut clean_plain = cost_book(None);
    for row in &mut clean_plain[0].1 {
        if matches!(&row[0], CellVal::Str(t) if t == "소계(순공사원가)") {
            row[0] = CellVal::text("소계");
        }
    }
    verified(&run(clean_plain)?);

    let mut extra = cost_book(None);
    extra[0].1.push(pair_row("소계", "445"));
    let r = run(extra)?;
    assert!(has(&r, "UNCLASSIFIED_WATERFALL_SUBTOTAL"));
    assert_eq!(r.status, "ROLLUP_NEEDS_REVIEW");
    Ok(())
}

#[test]
fn r06_indirect_fee_synonyms_reject_duplicates() -> TestResult {
    let mut s = cost_book(None);
    let pos = s[0]
        .1
        .iter()
        .position(|r| matches!(&r[0], CellVal::Str(t) if t == "국민건강보험료"))
        .ok_or("건강보험료 누락")?;
    s[0].1.insert(pos + 1, pair_row("건강보험료", "10"));
    let r = run(s)?;
    assert!(has(&r, "DUPLICATE_WATERFALL_LINE"));
    assert_eq!(r.status, "ROLLUP_NEEDS_REVIEW");
    Ok(())
}

#[test]
fn r07_cost_statement_with_only_direct_cost_is_incomplete() -> TestResult {
    let r = run(vec![
        ("공사원가계산서".into(), summary(&[("직접공사비", "100")])),
        ("건축공사".into(), detail("100")),
    ])?;
    assert!(has(&r, "WATERFALL_INCOMPLETE"));
    assert_eq!(r.status, "ROLLUP_NEEDS_REVIEW");
    Ok(())
}

#[test]
fn r08_broken_second_summary_sheet_errors_preserved() -> TestResult {
    let mut s = trade_book(&["건축"]);
    s.push(("집계표".into(), vec![vec![CellVal::number("42")]]));
    let bytes = rewrite(&book(s)?, "xl/worksheets/sheet3.xml", |xml| {
        xml.replace("<v>42</v>", "<f>6*7</f>")
    })?;
    let r = audit_workbook_rollup(&bytes, "합성.xlsx")?;
    assert!(has(&r, "AMBIGUOUS_SUMMARY_SHEET"));
    assert!(has(&r, "FORMULA_NO_CACHE"));
    assert_eq!(r.status, "ROLLUP_NEEDS_REVIEW");
    Ok(())
}

#[test]
fn r09_note_row_with_amount_triggers_review_while_text_footnote_passes() -> TestResult {
    let mut with_text_note = trade_book(&["건축"]);
    with_text_note[0]
        .1
        .push(text(&["※ 부가세 별도", "", "", "", ""]));
    verified(&run(with_text_note)?);

    let mut with_money_note = trade_book(&["건축"]);
    with_money_note[0]
        .1
        .push(text(&["※추가공종", "", "", "", "50"]));
    let r = run(with_money_note)?;
    assert!(has(&r, "NOTE_ROW_WITH_AMOUNT"));
    assert_eq!(r.status, "ROLLUP_NEEDS_REVIEW");
    Ok(())
}

#[test]
fn r10_shared_string_amplification_bomb_rejected_before_oom() -> TestResult {
    let big = "A".repeat(10_000);
    let mut out = ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let write_entry = |z: &mut ZipWriter<Cursor<Vec<u8>>>, name: &str, body: &str| -> TestResult {
        z.start_file(name, opts)?;
        z.write_all(body.as_bytes())?;
        Ok(())
    };
    write_entry(
        &mut out,
        "[Content_Types].xml",
        r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/></Types>"#,
    )?;
    write_entry(
        &mut out,
        "_rels/.rels",
        r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#,
    )?;
    write_entry(
        &mut out,
        "xl/workbook.xml",
        r#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="갑지" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
    )?;
    write_entry(
        &mut out,
        "xl/_rels/workbook.xml.rels",
        r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings" Target="sharedStrings.xml"/></Relationships>"#,
    )?;
    write_entry(
        &mut out,
        "xl/sharedStrings.xml",
        &format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" count="1" uniqueCount="1"><si><t>{big}</t></si></sst>"#
        ),
    )?;
    let mut sheet_xml = String::from(
        r#"<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>"#,
    );
    for r in 1..=7_000 {
        sheet_xml.push_str(&format!(
            r#"<row r="{r}"><c r="A{r}" t="s"><v>0</v></c></row>"#
        ));
    }
    sheet_xml.push_str("</sheetData></worksheet>");
    write_entry(&mut out, "xl/worksheets/sheet1.xml", &sheet_xml)?;
    let bomb = out.finish()?.into_inner();
    let err = audit_workbook_rollup(&bomb, "폭탄.xlsx")
        .err()
        .ok_or("공유 문자열 증폭 폭탄 미차단")?;
    assert!(matches!(err, BoqError::Xlsx(_)), "{err}");
    assert_eq!(err.code(), "LIMIT");
    Ok(())
}

#[test]
fn r11_mirrored_detail_health_message_matches_rollup_delta_sign() -> TestResult {
    let mut d = detail("100");
    d[1][4] = CellVal::number("101");
    let r = run(vec![
        ("갑지".into(), summary(&[("기계", "101")])),
        ("기계공사".into(), d),
    ])?;
    let f = r
        .findings
        .iter()
        .find(|f| f.code == "AMOUNT_MISMATCH")
        .ok_or("AMOUNT_MISMATCH 누락")?;
    assert_eq!(f.delta.as_deref(), Some("1"));
    assert!(
        f.message.contains("차이는 1원"),
        "부호 불일치 메시지: {}",
        f.message
    );
    Ok(())
}
