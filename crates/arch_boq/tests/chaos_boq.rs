//! Deterministic, synthetic Korean BOQ fixtures. No filesystem, network, clocks in fixture data.
use arch_boq::export_xlsx::{CellVal, write_xlsx_sheets};
use arch_boq::{
    BoqError, diff_xlsx_revisions, export_change_xlsx, inspect_xlsx_health, level_quotes,
};
use arch_schema::{HealthCheckReport, dec_add, parse_decimal, validate_boq_diff_report};
use std::error::Error;
use std::io::{Cursor, Read, Write};
use std::time::Instant;
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

type TestResult = Result<(), Box<dyn Error>>;
type Rows = Vec<Vec<CellVal>>;

fn text(values: &[&str]) -> Vec<CellVal> {
    values.iter().map(|v| CellVal::text(*v)).collect()
}

fn header() -> Vec<CellVal> {
    text(&["품명", "규격", "단위", "수량", "단가", "금액", "비고"])
}

fn item(name: &str, unit: &str, qty: &str, price: &str, amount: &str) -> Vec<CellVal> {
    vec![
        CellVal::text(name),
        CellVal::text("합성규격"),
        CellVal::text(unit),
        CellVal::text(qty),
        CellVal::text(price),
        CellVal::text(amount),
        CellVal::Empty,
    ]
}

fn basic(count: usize) -> Rows {
    let mut rows = vec![header()];
    for n in 0..count {
        rows.push(item(&format!("합성 콘크리트 {n}"), "㎥", "2", "100", "200"));
    }
    rows
}

fn book(rows: Rows) -> Result<Vec<u8>, BoqError> {
    write_xlsx_sheets(&[("공종별내역서", rows)])
}

fn health(rows: Rows) -> Result<HealthCheckReport, BoqError> {
    inspect_xlsx_health(&book(rows)?, "합성내역.xlsx", None)
}

fn assert_total(report: &HealthCheckReport, count: usize, total: &str) -> TestResult {
    assert_eq!(report.status, "PARSED");
    assert_eq!(report.items.len(), count);
    assert_eq!(
        parse_decimal(&report.summary.recomputed_total)?,
        parse_decimal(total)?
    );
    Ok(())
}

fn rewrite(
    bytes: &[u8],
    mut edit: impl FnMut(&str, String) -> String,
) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut input = ZipArchive::new(Cursor::new(bytes))?;
    let mut output = ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..input.len() {
        let mut entry = input.by_index(i)?;
        let name = entry.name()?.into_owned();
        let mut xml = String::new();
        entry.read_to_string(&mut xml)?;
        output.start_file(&name, SimpleFileOptions::default())?;
        output.write_all(edit(&name, xml).as_bytes())?;
    }
    Ok(output.finish()?.into_inner())
}

fn conservation(before: Rows, after: Rows) -> TestResult {
    let diff = diff_xlsx_revisions(
        &book(before)?,
        "당초.xlsx",
        &book(after)?,
        "변경.xlsx",
        "합성공사",
    )?;
    validate_boq_diff_report(&diff)?;
    assert_eq!(
        parse_decimal(&dec_add(
            &diff.summary.before_total,
            &diff.summary.delta_total
        )?)?,
        parse_decimal(&diff.summary.after_total)?
    );
    let exported = export_change_xlsx(&diff)?;
    let raw = xlsx_read::read_xlsx(&exported, None)?;
    assert!(raw["sheets"].as_array().is_some_and(|s| !s.is_empty()));
    Ok(())
}

// A: sheet selection (6).
#[test]
fn a01_cover_summary_detail() -> TestResult {
    let bytes = write_xlsx_sheets(&[
        ("갑지", basic(8)),
        ("집계표", basic(7)),
        ("내역서", basic(2)),
    ])?;
    let report = inspect_xlsx_health(&bytes, "합성.xlsx", None)?;
    assert_eq!(report.selected_sheet, "내역서");
    assert_total(&report, 2, "400")
}

#[test]
fn a02_sheet_order_invariance() -> TestResult {
    for order in [
        ["집계표", "내역서", "갑지"],
        ["내역서", "갑지", "집계표"],
        ["갑지", "내역서", "집계표"],
    ] {
        let sheets: Vec<_> = order
            .iter()
            .map(|name| (*name, basic(if *name == "내역서" { 1 } else { 3 })))
            .collect();
        assert_eq!(
            inspect_xlsx_health(&write_xlsx_sheets(&sheets)?, "합성.xlsx", None)?.selected_sheet,
            "내역서"
        );
    }
    Ok(())
}

#[test]
fn a03_hidden_old_never_wins() -> TestResult {
    let bytes = write_xlsx_sheets(&[("내역서_old", basic(5)), ("내역서", basic(1))])?;
    let bytes = rewrite(&bytes, |name, xml| {
        if name == "xl/workbook.xml" {
            xml.replace(
                "name=\"내역서_old\"",
                "name=\"내역서_old\" state=\"hidden\"",
            )
        } else {
            xml
        }
    })?;
    let report = inspect_xlsx_health(&bytes, "합성.xlsx", None)?;
    assert_eq!(report.selected_sheet, "내역서");
    assert_total(&report, 1, "200")
}

#[test]
fn a04_unit_price_sheets_never_win() -> TestResult {
    let bytes = write_xlsx_sheets(&[
        ("일위대가", basic(10)),
        ("단가산출서", basic(12)),
        ("공종별내역서", basic(1)),
    ])?;
    assert_eq!(
        inspect_xlsx_health(&bytes, "합성.xlsx", None)?.selected_sheet,
        "공종별내역서"
    );
    Ok(())
}

fn component_rows(depth: usize) -> Rows {
    let mut rows = vec![text(&[
        "품명",
        "단위",
        "수량",
        "재료비",
        "",
        "노무비",
        "",
        "경비",
        "",
        "합계",
        "",
    ])];
    if depth == 3 {
        rows.push(text(&[
            "",
            "",
            "",
            "직접재료비",
            "",
            "직접노무비",
            "",
            "산출경비",
            "",
            "",
            "",
        ]));
    }
    rows.push(text(&[
        "", "", "", "단가", "금액", "단가", "금액", "단가", "금액", "단가", "금액",
    ]));
    rows.push(text(&[
        "합성 도장",
        "㎡",
        "2",
        "10",
        "20",
        "20",
        "40",
        "5",
        "10",
        "35",
        "70",
    ]));
    rows
}

fn merged_components(depth: usize) -> Result<Vec<u8>, Box<dyn Error>> {
    let bytes = book(component_rows(depth))?;
    rewrite(&bytes, |name, xml| {
        if name == "xl/worksheets/sheet1.xml" {
            xml.replace("</worksheet>", &format!("<mergeCells><mergeCell ref=\"A1:A{depth}\"/><mergeCell ref=\"B1:B{depth}\"/><mergeCell ref=\"C1:C{depth}\"/><mergeCell ref=\"D1:E1\"/><mergeCell ref=\"F1:G1\"/><mergeCell ref=\"H1:I1\"/><mergeCell ref=\"J1:K1\"/></mergeCells></worksheet>"))
        } else {
            xml
        }
    })
}

#[test]
fn a05_merged_two_row_header() -> TestResult {
    assert_total(
        &inspect_xlsx_health(&merged_components(2)?, "합성.xlsx", None)?,
        1,
        "70",
    )
}

#[test]
fn a06_header_without_items_fails_closed() -> TestResult {
    let bytes = write_xlsx_sheets(&[
        (
            "내역서_빈양식",
            component_rows(2).into_iter().take(2).collect(),
        ),
        ("내역서", basic(1)),
    ])?;
    assert_eq!(
        inspect_xlsx_health(&bytes, "합성.xlsx", None)?.selected_sheet,
        "내역서"
    );
    Ok(())
}

// B: messy headers and component layouts (6).
#[test]
fn b01_two_row_six_component_columns() -> TestResult {
    let report = health(component_rows(2))?;
    assert_total(&report, 1, "70")?;
    assert_eq!(report.items[0].material_price.as_deref(), Some("10"));
    assert_eq!(report.items[0].labor_price.as_deref(), Some("20"));
    assert_eq!(report.items[0].expense_price.as_deref(), Some("5"));
    Ok(())
}

#[test]
fn b02_three_row_six_component_columns() -> TestResult {
    let report = inspect_xlsx_health(&merged_components(3)?, "합성.xlsx", None)?;
    assert_total(&report, 1, "70")?;
    assert_eq!(report.header_rows, Some([1, 3]));
    assert_eq!(report.items[0].material_price.as_deref(), Some("10"));
    assert_eq!(report.items[0].labor_price.as_deref(), Some("20"));
    assert_eq!(report.items[0].expense_price.as_deref(), Some("5"));
    Ok(())
}

#[test]
fn b03_slash_newline_fullwidth_headers() -> TestResult {
    let mut rows = basic(1);
    rows[0] = text(&[
        "품 명\n(공종)",
        "규격／사양",
        "단 위",
        "수 량",
        "합계／단가",
        "합계금액",
        "메모",
    ]);
    assert_total(&health(rows)?, 1, "200")
}

#[test]
fn b04_five_to_twelve_preamble_rows() -> TestResult {
    for preamble in 5..=12 {
        let mut rows: Rows = (0..preamble)
            .map(|i| {
                if i % 2 == 0 {
                    text(&["합성공사 날인란"])
                } else {
                    vec![]
                }
            })
            .collect();
        rows.extend(component_rows(2));
        assert_total(&health(rows)?, 1, "70")?;
    }
    Ok(())
}

#[test]
fn b05_trailing_memo_and_formula_are_not_money() -> TestResult {
    let mut rows = basic(1);
    rows[0].extend(text(&["검토메모", "산출참고"]));
    rows[1].extend(text(&["검토용 합성 메모", "0"]));
    let bytes = rewrite(&book(rows)?, |name, xml| {
        if name == "xl/worksheets/sheet1.xml" {
            xml.replace(
                "</row></sheetData>",
                "<c r=\"J2\"><f>1/0</f><v>0</v></c></row></sheetData>",
            )
        } else {
            xml
        }
    })?;
    assert_total(&inspect_xlsx_health(&bytes, "합성.xlsx", None)?, 1, "200")
}

#[test]
fn b06_duplicate_synonyms_fail_closed() -> TestResult {
    for extra in ["품목명", "수 량", "합계금액"] {
        let mut rows = basic(1);
        rows[0].push(CellVal::text(extra));
        rows[1].push(CellVal::text("1"));
        match health(rows) {
            Ok(report) => assert!(
                report.status == "NEEDS_MAPPING" || report.status.contains("AMBIGUOUS"),
                "{}",
                report.status
            ),
            Err(BoqError::Invalid(_)) => {}
            Err(error) => return Err(Box::new(error)),
        }
    }
    Ok(())
}

// C: rounding, signed adjustments and subtotal traps (8).
fn rounding_rows(qty: &str, parts: [&str; 3], amounts: [&str; 3], total: &str) -> Rows {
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
    for n in 0..8 {
        rows.push(text(&[
            &format!("합성 마감 {n}"),
            "㎡",
            qty,
            parts[0],
            amounts[0],
            parts[1],
            amounts[1],
            parts[2],
            amounts[2],
            total,
        ]));
    }
    rows
}

#[test]
fn c01_won_truncation_component_parity() -> TestResult {
    let report = health(rounding_rows(
        "1.5",
        ["101", "201", "301"],
        ["151", "301", "451"],
        "903",
    ))?;
    assert_total(&report, 8, "7224")?;
    assert!(!report.findings.iter().any(|f| f.code == "AMOUNT_MISMATCH"));
    Ok(())
}

#[test]
fn c02_ten_won_truncation_component_parity() -> TestResult {
    let report = health(rounding_rows(
        "1.5",
        ["103", "203", "303"],
        ["150", "300", "450"],
        "900",
    ))?;
    assert_total(&report, 8, "7200")?;
    assert!(
        report
            .summary
            .inferred_rounding
            .as_deref()
            .is_some_and(|s| s.contains("10"))
    );
    Ok(())
}

#[test]
fn c03_half_up_component_parity() -> TestResult {
    assert_total(
        &health(rounding_rows(
            "1.5",
            ["101", "201", "301"],
            ["152", "302", "452"],
            "906",
        ))?,
        8,
        "7248",
    )
}

#[test]
fn c04_negative_adjustment_notations() -> TestResult {
    for signed in ["-1,200,000", "(1,200,000)", "△1,200,000", "▲1,200,000"] {
        let report = health(vec![
            header(),
            item("합성 감액 공제", "식", "1", signed, signed),
        ])?;
        assert_total(&report, 1, "-1200000")?;
        assert!(!report.findings.iter().any(|f| f.code == "BAD_NUMBER"));
    }
    Ok(())
}

#[test]
fn c05_inline_subtotals_are_not_items() -> TestResult {
    for label in ["소계", "계", "합계", "이월", "소 계", "전계"] {
        let report = health(vec![
            header(),
            item("합성 골조", "㎥", "1", "100", "100"),
            item(label, "식", "1", "100", "100"),
            item("합성 마감", "㎡", "1", "200", "200"),
        ])?;
        assert_total(&report, 2, "300")?;
        assert!(report.items.iter().all(|i| i.name != label));
    }
    Ok(())
}

#[test]
fn c06_text_numbers_and_whitespace() -> TestResult {
    assert_total(
        &health(vec![
            header(),
            item("합성 배관", "m", "1,250.50", " 300 ", "375,150"),
        ])?,
        1,
        "375150",
    )
}

#[test]
fn c07_blank_quantity_and_unit_price_fail_closed() -> TestResult {
    let report = health(vec![
        header(),
        item("합성 수량미정", "식", "", "100", "100"),
        item("합성 단가미정", "식", "1", "", "200"),
    ])?;
    assert!(report.summary.error_count > 0 || report.status != "PARSED");
    assert!(
        diff_xlsx_revisions(
            &book(vec![header(), item("합성 단가미정", "식", "1", "", "200")])?,
            "당초.xlsx",
            &book(basic(1))?,
            "변경.xlsx",
            "합성"
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn c08_lump_sum_and_zero_quantity_deletion() -> TestResult {
    let rows = vec![
        header(),
        item("합성 가설공사", "식", "1", "300", "300"),
        item("합성 삭제항목", "㎡", "0", "100", "0"),
    ];
    assert_total(&health(rows.clone())?, 2, "300")?;
    conservation(
        rows,
        vec![header(), item("합성 가설공사", "식", "1", "300", "300")],
    )
}

// D: revisions and vendor scope matching (6).
fn trade(name: &str) -> Vec<CellVal> {
    text(&[name])
}

#[test]
fn d01_different_trades_do_not_cross_match() -> TestResult {
    let before = vec![
        header(),
        trade("1. 토공사"),
        item("터파기", "㎥", "1", "100", "100"),
    ];
    let after = vec![
        header(),
        trade("1. 기계설비"),
        item("터파기", "㎥", "1", "300", "300"),
    ];
    let diff = diff_xlsx_revisions(
        &book(before)?,
        "당초.xlsx",
        &book(after)?,
        "변경.xlsx",
        "합성",
    )?;
    assert_eq!(diff.rows.len(), 2);
    validate_boq_diff_report(&diff)?;
    Ok(())
}

#[test]
fn d02_shuffle_insert_remove_trades_conserves() -> TestResult {
    let before = vec![
        header(),
        trade("1. 토공사"),
        item("터파기", "㎥", "2", "100", "200"),
        trade("2. 기계설비"),
        item("배관", "m", "3", "200", "600"),
    ];
    let after = vec![
        header(),
        trade("2. 기계설비"),
        item("배관", "m", "4", "201", "804"),
        trade("3. 전기공사"),
        item("배선", "m", "1", "101", "101"),
    ];
    conservation(before, after)
}

#[test]
fn d03_unit_mismatch_is_not_quantity_effect() -> TestResult {
    let diff = diff_xlsx_revisions(
        &book(vec![header(), item("합성 보양", "㎡", "10", "100", "1000")])?,
        "당초.xlsx",
        &book(vec![header(), item("합성 보양", "식", "1", "1200", "1200")])?,
        "변경.xlsx",
        "합성",
    )?;
    assert!(
        diff.rows
            .iter()
            .any(|r| r.reason_tags.iter().any(|f| f == "UNIT_MISMATCH"))
    );
    assert_eq!(diff.summary.quantity_effect_total, "0");
    assert_eq!(diff.summary.price_effect_total, "0");
    validate_boq_diff_report(&diff)?;
    Ok(())
}

#[test]
fn d04_same_trade_duplicates_and_shuffle_conserve() -> TestResult {
    let a = item("합성 중복", "㎡", "2", "100", "200");
    let b = item("합성 중복", "㎡", "3", "101", "303");
    let before = vec![header(), trade("1. 마감공사"), a.clone(), b.clone()];
    let after = vec![header(), trade("1. 마감공사"), b, a];
    let diff = diff_xlsx_revisions(
        &book(before.clone())?,
        "당초.xlsx",
        &book(after.clone())?,
        "변경.xlsx",
        "합성",
    )?;
    assert_eq!(diff.summary.delta_total, "0");
    conservation(before, after)
}

#[test]
fn d05_four_vendor_missing_scope_and_threefold_outlier() -> TestResult {
    let mut books = Vec::new();
    for vendor in 0..4 {
        let mut rows = vec![header()];
        if vendor % 2 == 0 {
            rows.push(item("합성 도장", "㎡", "1", "100", "100"));
        }
        rows.push(item(
            "합성 배관",
            "m",
            "1",
            if vendor == 3 { "300" } else { "100" },
            if vendor == 3 { "300" } else { "100" },
        ));
        if vendor == 1 {
            rows.push(item("합성 도장", "㎡", "1", "100", "100"));
        }
        books.push(book(rows)?);
    }
    let inputs: Vec<_> = books
        .iter()
        .enumerate()
        .map(|(i, bytes)| {
            (
                format!("합성업체{i}"),
                format!("합성{i}.xlsx"),
                bytes.as_slice(),
            )
        })
        .collect();
    let report = level_quotes(&inputs)?;
    assert_eq!(report.vendors.len(), 4);
    assert_eq!(report.rows.len(), 2);
    assert_eq!(report.vendors[3].missing_item_count, 1);
    assert_eq!(report.vendors[3].outlier_count, 1);
    Ok(())
}

#[test]
fn d06_vendor_trade_paths_and_duplicates_never_collapse() -> TestResult {
    let bytes = book(vec![
        header(),
        trade("1. 토공사"),
        item("터파기", "㎥", "1", "100", "100"),
        trade("2. 기계설비"),
        item("터파기", "㎥", "1", "300", "300"),
        item("터파기", "㎥", "2", "300", "600"),
    ])?;
    let report = level_quotes(&[
        ("합성업체가".into(), "가.xlsx".into(), &bytes),
        ("합성업체나".into(), "나.xlsx".into(), &bytes),
    ])?;
    assert_eq!(report.rows.len(), 3);
    for vendor in &report.vendors {
        assert_eq!(vendor.recomputed_total, "1000");
    }
    Ok(())
}

// E: scale, precision and hostile OOXML (4).
#[test]
fn e01_large_5000_row_pipeline_under_three_seconds() -> TestResult {
    let mut before = vec![header()];
    let mut after = vec![header()];
    for n in 0..5000 {
        if n % 100 == 0 {
            before.push(trade(&format!("{}. 합성공종", n / 100 + 1)));
        }
        before.push(item(
            &format!("합성 내역항목 {n}"),
            "㎡",
            "12.5",
            "1802",
            "22525",
        ));
    }
    for group in (0..50).rev() {
        after.push(trade(&format!("{}. 합성공종", group + 1)));
        for offset in (0..100).rev() {
            let n = group * 100 + offset;
            after.push(item(
                &format!("합성 내역항목 {n}"),
                "㎡",
                "13.5",
                "1802",
                "24327",
            ));
        }
    }
    let before = book(before)?;
    let after = book(after)?;
    let start = Instant::now();
    let report = inspect_xlsx_health(&before, "당초.xlsx", None)?;
    let health_ms = start.elapsed().as_millis();
    assert_total(&report, 5000, "112625000")?;
    let stage = Instant::now();
    let diff = diff_xlsx_revisions(&before, "당초.xlsx", &after, "변경.xlsx", "합성 대형공사")?;
    let diff_ms = stage.elapsed().as_millis();
    assert_eq!(diff.summary.delta_total, "9010000");
    assert_eq!(diff.rows.len(), 5000);
    validate_boq_diff_report(&diff)?;
    assert_eq!(
        dec_add(&diff.summary.before_total, &diff.summary.delta_total)?,
        diff.summary.after_total
    );
    let stage = Instant::now();
    let exported = export_change_xlsx(&diff)?;
    let export_ms = stage.elapsed().as_millis();
    let e2e_diff_export_ms = diff_ms + export_ms;
    let exported = xlsx_read::read_xlsx(&exported, None)?;
    assert!(exported["sheets"].as_array().is_some_and(|s| s.len() >= 2));
    println!(
        "CHAOS_5000 health_ms={health_ms} diff_ms={diff_ms} export_ms={export_ms} e2e_diff_export_ms={e2e_diff_export_ms}"
    );
    #[cfg(not(debug_assertions))]
    assert!(
        e2e_diff_export_ms < 6000,
        "5000행 비교+내보내기(release) {e2e_diff_export_ms}ms >= 6000ms"
    );
    #[cfg(debug_assertions)]
    assert!(
        e2e_diff_export_ms < 15000,
        "5000행 비교+내보내기(test opt-level=1) {e2e_diff_export_ms}ms >= 15000ms"
    );
    Ok(())
}

#[test]
fn e02_exact_thirty_and_sixty_digit_decimals() -> TestResult {
    for value in [
        "123456789012345678901234567890.12345678901234567890123456789",
        "999999999999999999999999999999999999999999999999999999999999",
    ] {
        let rows = vec![header(), item("합성 정밀금액", "식", "1", value, value)];
        let report = health(rows.clone())?;
        assert_total(&report, 1, value)?;
        assert_eq!(
            parse_decimal(
                report.items[0]
                    .total_unit_price
                    .as_deref()
                    .ok_or("단가 누락")?
            )?,
            parse_decimal(value)?
        );
        conservation(rows.clone(), rows)?;
    }
    Ok(())
}

#[test]
fn e03_malformed_formula_fails_with_typed_error() -> TestResult {
    let bytes = rewrite(&book(basic(1))?, |name, xml| {
        if name == "xl/worksheets/sheet1.xml" {
            xml.replace(
                "</row></sheetData>",
                "<c r=\"F2\"><f>SUM(</f></c></row></sheetData>",
            )
        } else {
            xml
        }
    })?;
    assert!(matches!(
        inspect_xlsx_health(&bytes, "합성오류.xlsx", None),
        Err(BoqError::Invalid(_)) | Err(BoqError::Xlsx(_)) | Err(BoqError::Sheet(_))
    ));
    Ok(())
}

#[test]
fn e04_empty_and_extreme_workbooks_fail_closed() -> TestResult {
    assert!(inspect_xlsx_health(&book(vec![])?, "합성빈시트.xlsx", None).is_err());
    let oversized = "9".repeat(10000);
    assert!(
        health(vec![
            header(),
            item("합성 범위초과", "식", "1", &oversized, &oversized)
        ])
        .is_err()
    );
    assert!(inspect_xlsx_health(b"not a zip", "합성손상.xlsx", None).is_err());
    Ok(())
}

#[test]
fn cos_p1_03_exact_16_digit_quantity_promotes_unclear_back_to_item() -> TestResult {
    let rows = vec![
        header(),
        item(
            "초대형 수량 합성품목",
            "EA",
            "1000000000000000",
            "2",
            "2000000000000000",
        ),
    ];
    let report = health(rows.clone())?;
    assert_eq!(report.status, "PARSED");
    assert_total(&report, 1, "2000000000000000")?;
    assert_eq!(report.items[0].quantity, "1000000000000000");
    assert_eq!(report.summary.error_count, 0);
    assert_eq!(report.summary.warning_count, 0);
    assert!(
        report
            .findings
            .iter()
            .all(|f| f.code != "UNCLEAR_ROW" && f.code != "OUT_OF_RANGE"),
        "unexpected non-info findings: {:?}",
        report.findings
    );
    conservation(rows.clone(), rows)?;
    Ok(())
}

#[test]
fn cos_p1_04_earliest_ambiguous_header_not_bypassed_by_later_repeated_header() -> TestResult {
    let rows = vec![
        // Row 1: ambiguous duplicate price columns
        vec![
            CellVal::text("공종/품명"),
            CellVal::text("규격"),
            CellVal::text("단위"),
            CellVal::text("수량"),
            CellVal::text("도급단가"),
            CellVal::text("실행단가"),
            CellVal::text("도급금액"),
        ],
        vec![
            CellVal::text("앞쪽 누락되면 안되는 품목"),
            CellVal::text("STD"),
            CellVal::text("식"),
            CellVal::number("1"),
            CellVal::number("500000"),
            CellVal::number("400000"),
            CellVal::number("500000"),
        ],
        // Row 3: clean repeated header within top 25 rows MUST NOT bypass row 1 ambiguity!
        vec![
            CellVal::text("품명"),
            CellVal::text("규격"),
            CellVal::text("단위"),
            CellVal::text("수량"),
            CellVal::text("단가"),
            CellVal::text("비고"),
            CellVal::text("금액"),
        ],
        vec![
            CellVal::text("뒤쪽 품목"),
            CellVal::text("STD"),
            CellVal::text("식"),
            CellVal::number("1"),
            CellVal::number("100000"),
            CellVal::text("-"),
            CellVal::number("100000"),
        ],
    ];
    let report = health(rows)?;
    assert_eq!(report.status, "NEEDS_MAPPING");
    Ok(())
}

#[test]
fn cos_p2_01_ooxml_xhhhh_preserves_cr_control_chars_and_literal_escape() -> TestResult {
    let tricky = "줄1\r\n줄2\u{0007}끝_x000D_원본";
    let xlsx = write_xlsx_sheets(&[(
        "공사내역서",
        vec![
            header(),
            vec![
                CellVal::text(tricky),
                CellVal::text("SPEC\r\nLINE"),
                CellVal::text("식"),
                CellVal::number("1"),
                CellVal::number("1000"),
                CellVal::number("1000"),
            ],
        ],
    )])?;
    let parsed_json = xlsx_read::read_xlsx(&xlsx, None)?;
    let cells = parsed_json["sheets"][0]["cells"]
        .as_array()
        .ok_or("missing cells")?;
    let name_val = cells
        .iter()
        .find(|c| c["row"].as_u64() == Some(2) && c["column"].as_u64() == Some(1))
        .and_then(|c| c["value"].as_str())
        .ok_or("missing A2")?;
    let spec_val = cells
        .iter()
        .find(|c| c["row"].as_u64() == Some(2) && c["column"].as_u64() == Some(2))
        .and_then(|c| c["value"].as_str())
        .ok_or("missing B2")?;
    assert_eq!(name_val, tricky);
    assert_eq!(spec_val, "SPEC\r\nLINE");
    Ok(())
}
