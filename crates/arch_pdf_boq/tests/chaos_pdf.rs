//! 20-Case Zero-PII Synthetic Korean Construction PDF Chaos Corpus (`arch_pdf_boq`).
//!
//! Covers wrapped multi-line descriptions, cover pages (`갑지`), landscape 10-column component BOQs,
//! repeated headers/footers/carry-over traps, page-to-page x-coordinate shifts, Korean accounting
//! negative notations (`(x)`, `△x`, `▲x`, `-x`), Korean units & fractional quantities, leading-zero
//! codes, tightly spaced right-aligned numeric columns, fail-closed security/resource bounds,
//! ArchPDF dual attachments, and a 120-item multi-page roundtrip benchmark.

use arch_boq::export_xlsx::{CellVal, write_xlsx_sheets};
use arch_boq::samples::build_demo_pack;
use arch_pdf_boq::{
    PdfBoqError, embed_ccase_into_pdf, embed_evidence_into_pdf, export_boq_xlsx_to_pdf,
    extract_ccase_from_pdf, extract_evidence_from_pdf, extract_pdf_to_boq_xlsx,
};
use arch_schema::{
    DisputeKind, EvidenceHeader, EvidenceLeaf, EvidenceLeafKind, SourceRole, parse_decimal,
    seal_evidence_bundle, sha256_hex,
};
use pdf_oxide::writer::{DocumentBuilder, EmbeddedFont, PageSize};
use std::error::Error;
use std::time::Instant;

type TestResult = Result<(), Box<dyn Error>>;

fn load_korean_font() -> Option<EmbeddedFont> {
    for path in [
        r"C:\Windows\Fonts\malgun.ttf",
        r"C:\Windows\Fonts\NanumGothic.ttf",
    ] {
        if let Ok(bytes) = std::fs::read(path)
            && !bytes.is_empty()
            && let Ok(font) = EmbeddedFont::from_data(Some("ChaosKor".to_owned()), bytes)
        {
            return Some(font);
        }
    }
    None
}

fn new_korean_builder() -> Result<(DocumentBuilder, &'static str), Box<dyn Error>> {
    let mut b = DocumentBuilder::new().title("합성 공사내역서 카오스 테스트");
    if let Some(ef) = load_korean_font() {
        b = b.register_embedded_font("ChaosKor", ef);
        Ok((b, "ChaosKor"))
    } else {
        Ok((b, "Helvetica"))
    }
}

struct PlacedSpan<'a> {
    x: f32,
    y: f32,
    size: f32,
    text: &'a str,
}

fn build_pdf_pages(pages: &[(f32, f32, Vec<PlacedSpan<'_>>)]) -> Result<Vec<u8>, Box<dyn Error>> {
    let (mut b, font_name) = new_korean_builder()?;
    for (w, h, spans) in pages {
        let mut page = b.page(PageSize::Custom(*w, *h));
        for sp in spans {
            page = page.font(font_name, sp.size).at(sp.x, sp.y).text(sp.text);
        }
        page.done();
    }
    Ok(b.build()?)
}

fn sp(x: f32, y: f32, text: &str) -> PlacedSpan<'_> {
    PlacedSpan {
        x,
        y,
        size: 8.5,
        text,
    }
}

fn sp_sz(x: f32, y: f32, size: f32, text: &str) -> PlacedSpan<'_> {
    PlacedSpan { x, y, size, text }
}

// ============================================================================
// Group A: Multi-Line & Wrapped Descriptions (4 cases)
// ============================================================================

#[test]
fn a01_wrapped_name_numbers_on_top_line() -> TestResult {
    let spans = vec![
        sp(40.0, 760.0, "품명"),
        sp(180.0, 760.0, "규격"),
        sp(270.0, 760.0, "단위"),
        sp(320.0, 760.0, "수량"),
        sp(390.0, 760.0, "단가"),
        sp(470.0, 760.0, "금액"),
        // Item 1: wrapped across two lines, numbers on top line
        sp(40.0, 735.0, "고강도 철근 가공조립"),
        sp(180.0, 735.0, "SD400 D16"),
        sp(270.0, 735.0, "TON"),
        sp(320.0, 735.0, "10"),
        sp(390.0, 735.0, "1,200,000"),
        sp(470.0, 735.0, "12,000,000"),
        sp(40.0, 722.0, "(지하2층 기초 슬래브)"),
        // Item 2: normal single line
        sp(40.0, 700.0, "레미콘 타설"),
        sp(180.0, 700.0, "25-24-15"),
        sp(270.0, 700.0, "㎥"),
        sp(320.0, 700.0, "20"),
        sp(390.0, 700.0, "100,000"),
        sp(470.0, 700.0, "2,000,000"),
    ];
    let pdf = build_pdf_pages(&[(595.0, 842.0, spans)])?;
    let res = extract_pdf_to_boq_xlsx(&pdf, "a01_wrapped_top.pdf")?;
    assert_eq!(
        res.report.status, "CONVERTED_BOQ_VERIFIED",
        "preview={:?} hc={:?}",
        res.report.preview_rows, res.report.health_check
    );
    let hc = res.report.health_check.as_ref().ok_or("missing hc")?;
    assert_eq!(hc.summary.item_count, 2);
    assert_eq!(hc.summary.recomputed_total, "14000000");
    assert!(
        hc.items[0].name.contains("지하2층 기초 슬래브"),
        "wrapped continuation line was dropped: {:?}",
        hc.items[0].name
    );
    Ok(())
}

#[test]
fn a02_wrapped_name_numbers_on_bottom_line() -> TestResult {
    let spans = vec![
        sp(40.0, 760.0, "품명"),
        sp(180.0, 760.0, "규격"),
        sp(270.0, 760.0, "단위"),
        sp(320.0, 760.0, "수량"),
        sp(390.0, 760.0, "단가"),
        sp(470.0, 760.0, "금액"),
        // Item 1: top line has name prefix ONLY, bottom line has continuation + numbers!
        sp(40.0, 735.0, "외벽 복합판넬"),
        sp(40.0, 722.0, "설치공사(남측)"),
        sp(180.0, 722.0, "T=4mm 알루미늄"),
        sp(270.0, 722.0, "㎡"),
        sp(320.0, 722.0, "50"),
        sp(390.0, 722.0, "80,000"),
        sp(470.0, 722.0, "4,000,000"),
        // Item 2: normal
        sp(40.0, 700.0, "실리콘 코킹"),
        sp(180.0, 700.0, "외부용"),
        sp(270.0, 700.0, "m"),
        sp(320.0, 700.0, "100"),
        sp(390.0, 700.0, "5,000"),
        sp(470.0, 700.0, "500,000"),
    ];
    let pdf = build_pdf_pages(&[(595.0, 842.0, spans)])?;
    let res = extract_pdf_to_boq_xlsx(&pdf, "a02_wrapped_bottom.pdf")?;
    assert_eq!(
        res.report.status, "CONVERTED_BOQ_VERIFIED",
        "preview={:?} hc={:?}",
        res.report.preview_rows, res.report.health_check
    );
    let hc = res.report.health_check.as_ref().ok_or("missing hc")?;
    assert_eq!(hc.summary.item_count, 2);
    assert_eq!(hc.summary.recomputed_total, "4500000");
    assert!(
        hc.items[0].name.contains("외벽 복합판넬") && hc.items[0].name.contains("설치공사"),
        "bottom-line wrapped name not stitched: {:?}",
        hc.items[0].name
    );
    Ok(())
}

#[test]
fn a03_wrapped_spec_two_lines_preserves_both() -> TestResult {
    let spans = vec![
        sp(40.0, 760.0, "품명"),
        sp(165.0, 760.0, "규격"),
        sp(280.0, 760.0, "단위"),
        sp(330.0, 760.0, "수량"),
        sp(395.0, 760.0, "단가"),
        sp(475.0, 760.0, "금액"),
        sp(40.0, 735.0, "철골 기둥 제작"),
        sp(165.0, 735.0, "H-250x250x9x14"),
        sp(280.0, 735.0, "TON"),
        sp(330.0, 735.0, "8"),
        sp(395.0, 735.0, "2,500,000"),
        sp(475.0, 735.0, "20,000,000"),
        sp(165.0, 722.0, "SS275 열연형강"),
    ];
    let pdf = build_pdf_pages(&[(595.0, 842.0, spans)])?;
    let res = extract_pdf_to_boq_xlsx(&pdf, "a03_wrapped_spec.pdf")?;
    assert_eq!(
        res.report.status, "CONVERTED_BOQ_VERIFIED",
        "preview={:?} hc={:?}",
        res.report.preview_rows, res.report.health_check
    );
    let hc = res.report.health_check.as_ref().ok_or("missing hc")?;
    assert_eq!(hc.summary.item_count, 1);
    assert_eq!(hc.summary.recomputed_total, "20000000");
    assert!(
        hc.items[0].spec.contains("H-250x250x9x14") && hc.items[0].spec.contains("SS275"),
        "wrapped spec lost second line: {:?}",
        hc.items[0].spec
    );
    Ok(())
}

#[test]
fn a04_long_korean_spec_touching_neighbor_does_not_merge_into_unit_or_qty() -> TestResult {
    // Long spec string closely approaching the Unit column (4pt gap!) must NOT fuse with Unit/Qty.
    let spans = vec![
        sp_sz(36.0, 760.0, 8.0, "품명"),
        sp_sz(125.0, 760.0, 8.0, "규격"),
        sp_sz(272.0, 760.0, 8.0, "단위"),
        sp_sz(320.0, 760.0, 8.0, "수량"),
        sp_sz(385.0, 760.0, 8.0, "단가"),
        sp_sz(465.0, 760.0, 8.0, "금액"),
        sp_sz(36.0, 735.0, 8.0, "철골 보 설치"),
        sp_sz(125.0, 735.0, 8.0, "D250×125×6×9 SS275 열연형강"),
        sp_sz(272.0, 735.0, 8.0, "TON"),
        sp_sz(320.0, 735.0, 8.0, "12.5"),
        sp_sz(385.0, 735.0, 8.0, "2,000,000"),
        sp_sz(465.0, 735.0, 8.0, "25,000,000"),
        sp_sz(36.0, 715.0, 8.0, "볼트 체결"),
        sp_sz(125.0, 715.0, 8.0, "F10T M20"),
        sp_sz(272.0, 715.0, 8.0, "EA"),
        sp_sz(320.0, 715.0, 8.0, "400"),
        sp_sz(385.0, 715.0, 8.0, "3,000"),
        sp_sz(465.0, 715.0, 8.0, "1,200,000"),
    ];
    let pdf = build_pdf_pages(&[(595.0, 842.0, spans)])?;
    let res = extract_pdf_to_boq_xlsx(&pdf, "a04_long_spec.pdf")?;
    assert_eq!(
        res.report.status, "CONVERTED_BOQ_VERIFIED",
        "preview={:?} hc={:?}",
        res.report.preview_rows, res.report.health_check
    );
    let hc = res.report.health_check.as_ref().ok_or("missing hc")?;
    assert_eq!(hc.summary.item_count, 2);
    assert_eq!(hc.items[0].unit, "TON");
    assert_eq!(hc.items[0].quantity, "12.5");
    assert_eq!(hc.summary.recomputed_total, "26200000");
    Ok(())
}

// ============================================================================
// Group B: Multi-Page, Cover Page & Landscape Layouts (4 cases)
// ============================================================================

#[test]
fn b01_cover_page_and_multipage_detail() -> TestResult {
    // Page 1: 갑지 cover page (narrative text only, no BOQ header)
    let page1 = vec![
        sp_sz(180.0, 720.0, 14.0, "공 사 내 역 서 (갑 지)"),
        sp_sz(80.0, 660.0, 10.0, "공사명 : 합성 건축물 신축공사"),
        sp_sz(80.0, 635.0, 10.0, "설계일 : 2026년 12월"),
        sp_sz(80.0, 610.0, 10.0, "합계금액 : 일금 오백만원정"),
    ];
    // Page 2: detail BOQ page 1
    let page2 = vec![
        sp(40.0, 760.0, "품명"),
        sp(170.0, 760.0, "규격"),
        sp(260.0, 760.0, "단위"),
        sp(315.0, 760.0, "수량"),
        sp(385.0, 760.0, "단가"),
        sp(465.0, 760.0, "금액"),
        sp(40.0, 735.0, "터파기"),
        sp(170.0, 735.0, "기계굴착"),
        sp(260.0, 735.0, "㎥"),
        sp(315.0, 735.0, "100"),
        sp(385.0, 735.0, "20,000"),
        sp(465.0, 735.0, "2,000,000"),
    ];
    // Page 3: detail BOQ page 2
    let page3 = vec![
        sp(40.0, 760.0, "품명"),
        sp(170.0, 760.0, "규격"),
        sp(260.0, 760.0, "단위"),
        sp(315.0, 760.0, "수량"),
        sp(385.0, 760.0, "단가"),
        sp(465.0, 760.0, "금액"),
        sp(40.0, 735.0, "되메우기"),
        sp(170.0, 735.0, "기계다짐"),
        sp(260.0, 735.0, "㎥"),
        sp(315.0, 735.0, "150"),
        sp(385.0, 735.0, "20,000"),
        sp(465.0, 735.0, "3,000,000"),
    ];
    let pdf = build_pdf_pages(&[
        (595.0, 842.0, page1),
        (595.0, 842.0, page2),
        (595.0, 842.0, page3),
    ])?;
    let res = extract_pdf_to_boq_xlsx(&pdf, "b01_cover_detail.pdf")?;
    assert_eq!(
        res.report.status, "CONVERTED_BOQ_VERIFIED",
        "preview={:?} hc={:?}",
        res.report.preview_rows, res.report.health_check
    );
    let hc = res.report.health_check.as_ref().ok_or("missing hc")?;
    assert_eq!(hc.summary.item_count, 2);
    assert_eq!(hc.summary.recomputed_total, "5000000");
    Ok(())
}

#[test]
fn b02_landscape_a4_10col_component_boq() -> TestResult {
    // Landscape A4 (842 x 595 pt) with 10 columns including 재료비/노무비/경비/합계!
    let spans = vec![
        sp_sz(28.0, 540.0, 7.5, "품명"),
        sp_sz(125.0, 540.0, 7.5, "규격"),
        sp_sz(195.0, 540.0, 7.5, "단위"),
        sp_sz(240.0, 540.0, 7.5, "수량"),
        sp_sz(295.0, 540.0, 7.5, "재료비단가"),
        sp_sz(375.0, 540.0, 7.5, "재료비금액"),
        sp_sz(455.0, 540.0, 7.5, "노무비단가"),
        sp_sz(535.0, 540.0, 7.5, "노무비금액"),
        sp_sz(615.0, 540.0, 7.5, "합계단가"),
        sp_sz(705.0, 540.0, 7.5, "합계금액"),
        // Row 1
        sp_sz(28.0, 515.0, 7.5, "방수 시트 시공"),
        sp_sz(125.0, 515.0, 7.5, "T=2.0mm"),
        sp_sz(195.0, 515.0, 7.5, "㎡"),
        sp_sz(240.0, 515.0, 7.5, "10"),
        sp_sz(295.0, 515.0, 7.5, "15,000"),
        sp_sz(375.0, 515.0, 7.5, "150,000"),
        sp_sz(455.0, 515.0, 7.5, "25,000"),
        sp_sz(535.0, 515.0, 7.5, "250,000"),
        sp_sz(615.0, 515.0, 7.5, "40,000"),
        sp_sz(705.0, 515.0, 7.5, "400,000"),
        // Row 2
        sp_sz(28.0, 495.0, 7.5, "보호모르타르"),
        sp_sz(125.0, 495.0, 7.5, "T=30mm"),
        sp_sz(195.0, 495.0, 7.5, "㎡"),
        sp_sz(240.0, 495.0, 7.5, "10"),
        sp_sz(295.0, 495.0, 7.5, "8,000"),
        sp_sz(375.0, 495.0, 7.5, "80,000"),
        sp_sz(455.0, 495.0, 7.5, "12,000"),
        sp_sz(535.0, 495.0, 7.5, "120,000"),
        sp_sz(615.0, 495.0, 7.5, "20,000"),
        sp_sz(705.0, 495.0, 7.5, "200,000"),
    ];
    let pdf = build_pdf_pages(&[(842.0, 595.0, spans)])?;
    let res = extract_pdf_to_boq_xlsx(&pdf, "b02_landscape_10col.pdf")?;
    assert_eq!(
        res.report.status, "CONVERTED_BOQ_VERIFIED",
        "preview={:?} hc={:?}",
        res.report.preview_rows, res.report.health_check
    );
    let hc = res.report.health_check.as_ref().ok_or("missing hc")?;
    assert_eq!(hc.summary.item_count, 2);
    assert_eq!(hc.summary.recomputed_total, "600000");
    assert_eq!(hc.items[0].material_price.as_deref(), Some("15000"));
    assert_eq!(hc.items[0].labor_price.as_deref(), Some("25000"));
    Ok(())
}

#[test]
fn b03_repeated_headers_footers_and_carryover_rows() -> TestResult {
    let page1 = vec![
        sp(40.0, 760.0, "품명"),
        sp(170.0, 760.0, "규격"),
        sp(260.0, 760.0, "단위"),
        sp(315.0, 760.0, "수량"),
        sp(385.0, 760.0, "단가"),
        sp(465.0, 760.0, "금액"),
        sp(40.0, 735.0, "조적 벽돌쌓기"),
        sp(170.0, 735.0, "0.5B 시멘트"),
        sp(260.0, 735.0, "㎡"),
        sp(315.0, 735.0, "20"),
        sp(385.0, 735.0, "50,000"),
        sp(465.0, 735.0, "1,000,000"),
        // Inline subtotal / carry-over at bottom of page 1
        sp(40.0, 710.0, "소계"),
        sp(465.0, 710.0, "1,000,000"),
        sp(265.0, 30.0, "- 1 -"),
    ];
    let page2 = vec![
        sp(40.0, 760.0, "품명"),
        sp(170.0, 760.0, "규격"),
        sp(260.0, 760.0, "단위"),
        sp(315.0, 760.0, "수량"),
        sp(385.0, 760.0, "단가"),
        sp(465.0, 760.0, "금액"),
        // Carry-over from previous page
        sp(40.0, 735.0, "전페이지 이월"),
        sp(465.0, 735.0, "1,000,000"),
        sp(40.0, 710.0, "미장 바르기"),
        sp(170.0, 710.0, "시멘트 18mm"),
        sp(260.0, 710.0, "㎡"),
        sp(315.0, 710.0, "30"),
        sp(385.0, 710.0, "30,000"),
        sp(465.0, 710.0, "900,000"),
        sp(255.0, 30.0, "Page 2 / 2"),
    ];
    let pdf = build_pdf_pages(&[(595.0, 842.0, page1), (595.0, 842.0, page2)])?;
    let res = extract_pdf_to_boq_xlsx(&pdf, "b03_footers_carryover.pdf")?;
    assert_eq!(
        res.report.status, "CONVERTED_BOQ_VERIFIED",
        "preview={:?} hc={:?}",
        res.report.preview_rows, res.report.health_check
    );
    let hc = res.report.health_check.as_ref().ok_or("missing hc")?;
    assert_eq!(hc.summary.item_count, 2);
    assert_eq!(hc.summary.recomputed_total, "1900000");
    assert!(res.report.preview_rows.iter().all(|r| {
        !r.iter()
            .any(|c| c.contains("Page 2") || c.trim() == "- 1 -")
    }));
    Ok(())
}

#[test]
fn b04_shifted_x_coordinates_between_pages() -> TestResult {
    // Page 1 at left margin x=36; Page 2 has binding margin shift (+30pt) WITHOUT repeated header!
    let page1 = vec![
        sp(36.0, 760.0, "품명"),
        sp(160.0, 760.0, "규격"),
        sp(246.0, 760.0, "단위"),
        sp(300.0, 760.0, "수량"),
        sp(366.0, 760.0, "단가"),
        sp(446.0, 760.0, "금액"),
        sp(36.0, 735.0, "타일 붙이기"),
        sp(160.0, 735.0, "300x300"),
        sp(246.0, 735.0, "㎡"),
        sp(300.0, 735.0, "10"),
        sp(366.0, 735.0, "45,000"),
        sp(446.0, 735.0, "450,000"),
    ];
    let shift = 30.0_f32;
    let page2 = vec![
        sp(36.0 + shift, 760.0, "석재 붙이기"),
        sp(160.0 + shift, 760.0, "화강석 T=30"),
        sp(246.0 + shift, 760.0, "㎡"),
        sp(300.0 + shift, 760.0, "5"),
        sp(366.0 + shift, 760.0, "120,000"),
        sp(446.0 + shift, 760.0, "600,000"),
    ];
    let pdf = build_pdf_pages(&[(595.0, 842.0, page1), (595.0, 842.0, page2)])?;
    let res = extract_pdf_to_boq_xlsx(&pdf, "b04_shifted_x.pdf")?;
    assert_eq!(
        res.report.status, "CONVERTED_BOQ_VERIFIED",
        "preview={:?} hc={:?}",
        res.report.preview_rows, res.report.health_check
    );
    let hc = res.report.health_check.as_ref().ok_or("missing hc")?;
    assert_eq!(hc.summary.item_count, 2);
    assert_eq!(hc.summary.recomputed_total, "1050000");
    Ok(())
}

// ============================================================================
// Group C: Korean Numbers, Units & Negative Adjustments (5 cases)
// ============================================================================

#[test]
fn c01_korean_negative_deductions_all_four_notations() -> TestResult {
    let spans = vec![
        sp(36.0, 760.0, "품명"),
        sp(165.0, 760.0, "규격"),
        sp(250.0, 760.0, "단위"),
        sp(300.0, 760.0, "수량"),
        sp(370.0, 760.0, "단가"),
        sp(460.0, 760.0, "금액"),
        sp(36.0, 735.0, "기본 골조공사"),
        sp(165.0, 735.0, "RC"),
        sp(250.0, 735.0, "식"),
        sp(300.0, 735.0, "1"),
        sp(370.0, 735.0, "10,000,000"),
        sp(460.0, 735.0, "10,000,000"),
        sp(36.0, 715.0, "감액1 괄호"),
        sp(165.0, 715.0, "공제"),
        sp(250.0, 715.0, "식"),
        sp(300.0, 715.0, "1"),
        sp(370.0, 715.0, "(1,250,000)"),
        sp(460.0, 715.0, "(1,250,000)"),
        sp(36.0, 695.0, "감액2 백삼각"),
        sp(165.0, 695.0, "공제"),
        sp(250.0, 695.0, "식"),
        sp(300.0, 695.0, "1"),
        sp(370.0, 695.0, "△1,250,000"),
        sp(460.0, 695.0, "△1,250,000"),
        sp(36.0, 675.0, "감액3 흑삼각"),
        sp(165.0, 675.0, "공제"),
        sp(250.0, 675.0, "식"),
        sp(300.0, 675.0, "1"),
        sp(370.0, 675.0, "▲1,250,000"),
        sp(460.0, 675.0, "▲1,250,000"),
        sp(36.0, 655.0, "감액4 마이너스"),
        sp(165.0, 655.0, "공제"),
        sp(250.0, 655.0, "식"),
        sp(300.0, 655.0, "1"),
        sp(370.0, 655.0, "-1,250,000"),
        sp(460.0, 655.0, "-1,250,000"),
    ];
    let pdf = build_pdf_pages(&[(595.0, 842.0, spans)])?;
    let res = extract_pdf_to_boq_xlsx(&pdf, "c01_negatives.pdf")?;
    assert_eq!(
        res.report.status, "CONVERTED_BOQ_VERIFIED",
        "preview={:?} hc={:?}",
        res.report.preview_rows, res.report.health_check
    );
    let hc = res.report.health_check.as_ref().ok_or("missing hc")?;
    assert_eq!(hc.summary.item_count, 5);
    assert_eq!(hc.summary.recomputed_total, "5000000");
    Ok(())
}

#[test]
fn c02_korean_units_and_fractional_quantities() -> TestResult {
    let rows_data = [
        (
            "도장공사",
            "수성페인트",
            "㎡",
            "12.345",
            "10,000",
            "123,450",
        ),
        ("콘크리트", "25-24-15", "㎥", "0.05", "100,000", "5,000"),
        ("도로포장", "아스콘", "㎞", "1.5", "200,000", "300,000"),
        ("가설공사", "현장사무소", "식", "1", "500,000", "500,000"),
        ("맨홀설치", "원형1호", "개소", "3", "150,000", "450,000"),
        ("철근배근", "SD400", "TON", "2.5", "1,000,000", "2,500,000"),
        ("방수공사", "액체방수", "M2", "40", "12,000", "480,000"),
        ("위생도기", "양변기", "EA", "4", "250,000", "1,000,000"),
    ];
    let mut spans = vec![
        sp(36.0, 760.0, "품명"),
        sp(145.0, 760.0, "규격"),
        sp(240.0, 760.0, "단위"),
        sp(295.0, 760.0, "수량"),
        sp(370.0, 760.0, "단가"),
        sp(460.0, 760.0, "금액"),
    ];
    for (idx, (name, spec, unit, qty, price, amt)) in rows_data.iter().enumerate() {
        let y = 735.0 - (idx as f32) * 20.0;
        spans.push(sp(36.0, y, name));
        spans.push(sp(145.0, y, spec));
        spans.push(sp(240.0, y, unit));
        spans.push(sp(295.0, y, qty));
        spans.push(sp(370.0, y, price));
        spans.push(sp(460.0, y, amt));
    }
    let pdf = build_pdf_pages(&[(595.0, 842.0, spans)])?;
    let res = extract_pdf_to_boq_xlsx(&pdf, "c02_units_frac.pdf")?;
    assert_eq!(
        res.report.status, "CONVERTED_BOQ_VERIFIED",
        "preview={:?} hc={:?}",
        res.report.preview_rows, res.report.health_check
    );
    let hc = res.report.health_check.as_ref().ok_or("missing hc")?;
    assert_eq!(hc.summary.item_count, 8);
    assert_eq!(hc.summary.recomputed_total, "5358450");
    assert_eq!(hc.items[0].quantity, "12.345");
    assert_eq!(hc.items[1].quantity, "0.05");
    Ok(())
}

#[test]
fn c03_zero_price_lump_sum_and_leading_zero_codes() -> TestResult {
    let spans = vec![
        sp(36.0, 760.0, "코드"),
        sp(95.0, 760.0, "품명"),
        sp(215.0, 760.0, "단위"),
        sp(270.0, 760.0, "수량"),
        sp(340.0, 760.0, "단가"),
        sp(430.0, 760.0, "금액"),
        sp(36.0, 735.0, "001"),
        sp(95.0, 735.0, "현장정리비"),
        sp(215.0, 735.0, "식"),
        sp(270.0, 735.0, "1"),
        sp(340.0, 735.0, "500,000"),
        sp(430.0, 735.0, "500,000"),
        sp(36.0, 715.0, "0102"),
        sp(95.0, 715.0, "삭제공종(영원)"),
        sp(215.0, 715.0, "식"),
        sp(270.0, 715.0, "1"),
        sp(340.0, 715.0, "0"),
        sp(430.0, 715.0, "0"),
    ];
    let pdf = build_pdf_pages(&[(595.0, 842.0, spans)])?;
    let res = extract_pdf_to_boq_xlsx(&pdf, "c03_leading_zero.pdf")?;
    assert_eq!(
        res.report.status, "CONVERTED_BOQ_VERIFIED",
        "preview={:?} hc={:?}",
        res.report.preview_rows, res.report.health_check
    );
    let hc = res.report.health_check.as_ref().ok_or("missing hc")?;
    assert_eq!(hc.summary.item_count, 2);
    assert_eq!(hc.summary.recomputed_total, "500000");
    // Verify leading-zero codes preserved verbatim as `"001"` and `"0102"` in extracted preview!
    assert_eq!(res.report.preview_rows[1][0], "001");
    assert_eq!(res.report.preview_rows[2][0], "0102");
    Ok(())
}

#[test]
fn c04_tightly_adjacent_right_aligned_price_amount_note() -> TestResult {
    // Tight right-aligned numeric columns (only ~4.5pt gap between price, amount, note) must NOT fuse!
    let spans = vec![
        sp_sz(36.0, 760.0, 8.0, "품명"),
        sp_sz(150.0, 760.0, 8.0, "단위"),
        sp_sz(200.0, 760.0, 8.0, "수량"),
        sp_sz(255.0, 760.0, 8.0, "단가"),
        sp_sz(318.0, 760.0, 8.0, "금액"),
        sp_sz(390.0, 760.0, 8.0, "비고"),
        sp_sz(36.0, 735.0, 8.0, "창호 설치"),
        sp_sz(150.0, 735.0, 8.0, "EA"),
        sp_sz(200.0, 735.0, 8.0, "10"),
        sp_sz(255.0, 735.0, 8.0, "1,250,000"),
        sp_sz(318.0, 735.0, 8.0, "12,500,000"),
        sp_sz(390.0, 735.0, 8.0, "정상"),
        sp_sz(36.0, 715.0, 8.0, "유리 끼우기"),
        sp_sz(150.0, 715.0, 8.0, "㎡"),
        sp_sz(200.0, 715.0, 8.0, "20"),
        sp_sz(255.0, 715.0, 8.0, "85,000"),
        sp_sz(318.0, 715.0, 8.0, "1,700,000"),
        sp_sz(390.0, 715.0, 8.0, "확인"),
    ];
    let pdf = build_pdf_pages(&[(595.0, 842.0, spans)])?;
    let res = extract_pdf_to_boq_xlsx(&pdf, "c04_tight_cols.pdf")?;
    assert_eq!(
        res.report.status, "CONVERTED_BOQ_VERIFIED",
        "preview={:?} hc={:?}",
        res.report.preview_rows, res.report.health_check
    );
    let hc = res.report.health_check.as_ref().ok_or("missing hc")?;
    assert_eq!(hc.summary.item_count, 2);
    assert_eq!(hc.summary.recomputed_total, "14200000");
    Ok(())
}

#[test]
fn c05_intentional_arithmetic_error_never_falsely_verified() -> TestResult {
    // 10 * 50,000 = 500,000, but PDF declares 650,000 -> MUST detect error honestly!
    let spans = vec![
        sp(36.0, 760.0, "품명"),
        sp(165.0, 760.0, "규격"),
        sp(250.0, 760.0, "단위"),
        sp(300.0, 760.0, "수량"),
        sp(370.0, 760.0, "단가"),
        sp(460.0, 760.0, "금액"),
        sp(36.0, 735.0, "오류품목"),
        sp(165.0, 735.0, "T=10"),
        sp(250.0, 735.0, "㎡"),
        sp(300.0, 735.0, "10"),
        sp(370.0, 735.0, "50,000"),
        sp(460.0, 735.0, "650,000"),
        sp(36.0, 715.0, "정상품목"),
        sp(165.0, 715.0, "T=20"),
        sp(250.0, 715.0, "㎡"),
        sp(300.0, 715.0, "2"),
        sp(370.0, 715.0, "100,000"),
        sp(460.0, 715.0, "200,000"),
        sp(36.0, 695.0, "합계"),
        sp(460.0, 695.0, "850,000"),
    ];
    let pdf = build_pdf_pages(&[(595.0, 842.0, spans)])?;
    let res = extract_pdf_to_boq_xlsx(&pdf, "c05_arith_err.pdf")?;
    assert_eq!(res.report.status, "CONVERTED_BOQ_WITH_ERRORS");
    let hc = res.report.health_check.as_ref().ok_or("missing hc")?;
    assert!(hc.summary.error_count >= 1);
    assert_eq!(hc.summary.recomputed_total, "700000");
    assert_eq!(hc.summary.declared_total.as_deref(), Some("850000"));
    Ok(())
}

// ============================================================================
// Group D: Adversarial & Security Fail-Closed Guards (4 cases)
// ============================================================================

#[test]
fn d01_scanned_image_only_multipage_fails_closed() -> TestResult {
    let mut b = DocumentBuilder::new();
    b.a4_page().done();
    b.a4_page().done();
    b.a4_page().done();
    let pdf = b.build()?;
    let res = extract_pdf_to_boq_xlsx(&pdf, "d01_scanned_3p.pdf")?;
    assert_eq!(res.report.status, "SCANNED_IMAGE_ONLY");
    assert_eq!(res.report.page_count, 3);
    assert_eq!(res.report.unextracted_page_count, 3);
    assert!(res.xlsx_bytes.is_none());
    Ok(())
}

#[test]
fn d02_truncated_corrupt_and_non_pdf_bytes_fail_closed() -> TestResult {
    assert!(matches!(
        extract_pdf_to_boq_xlsx(b"NOT_A_PDF_HEADER", "bad.pdf"),
        Err(PdfBoqError::Invalid(_))
    ));
    assert!(extract_pdf_to_boq_xlsx(b"%PDF-1.7\n1 0 obj << /Type /Catalog", "trunc.pdf").is_err());
    assert!(extract_pdf_to_boq_xlsx(b"%PDF-1.4\n%%EOF", "corrupt.pdf").is_err());
    Ok(())
}

#[test]
fn d03_oversized_and_dense_garbage_pdf_bounded_rejection() -> TestResult {
    // 1. Oversized (>32 MiB) fails closed immediately before PDF parsing
    let mut huge = vec![0u8; 32 * 1024 * 1024 + 16];
    huge[..8].copy_from_slice(b"%PDF-1.7");
    assert!(matches!(
        extract_pdf_to_boq_xlsx(&huge, "huge.pdf"),
        Err(PdfBoqError::Invalid(ref m)) if m.contains("32 MiB")
    ));

    // 2. Dense garbage span PDF (>256 distinct x-columns on a single page -> COLUMN_LIMIT_EXCEEDED)
    let mut b = DocumentBuilder::new();
    let mut page = b.page(PageSize::Custom(5000.0, 842.0));
    for col in 0..270 {
        let x = 10.0 + (col as f32) * 16.0;
        page = page.font("Helvetica", 6.0).at(x, 700.0).text("X");
        page = page.font("Helvetica", 6.0).at(x, 680.0).text("Y");
    }
    page.done();
    let dense_pdf = b.build()?;
    let res = extract_pdf_to_boq_xlsx(&dense_pdf, "dense_cols.pdf");
    assert!(
        matches!(res, Err(PdfBoqError::Invalid(ref m)) if m.contains("COLUMN_LIMIT_EXCEEDED")),
        "expected COLUMN_LIMIT_EXCEEDED, got: {res:?}"
    );
    Ok(())
}

#[test]
fn d04_archpdf_dual_attachments_coexist_with_table_extraction_and_tamper_guard() -> TestResult {
    let pack = build_demo_pack()?;
    let diff = arch_boq::diff_xlsx_revisions(
        &pack.before_xlsx,
        pack.before_name,
        &pack.after_xlsx,
        pack.after_name,
        "PRJ-CHAOS-D04",
    )?;
    let ccase = arch_boq::seal_ccase_from_diff(
        &diff,
        "CC-CHAOS-D04",
        "카오스 이중 첨부 무결성 테스트",
        "chaos-tester",
        "2026-12-02T00:00:00Z",
        None,
        Vec::new(),
        Vec::new(),
    )?;
    let ccase_bytes = serde_json::to_vec(&ccase)?;

    let ev_bundle = seal_evidence_bundle(
        EvidenceHeader {
            format: String::new(),
            bundle_id: "EV-CHAOS-D04".to_owned(),
            project: "PRJ-CHAOS-D04".to_owned(),
            title: "카오스 증거 번들".to_owned(),
            dispute_kinds: vec![DisputeKind::DesignChange],
            created_at: "2026-12-02T00:00:00Z".to_owned(),
            actor: "chaos-tester".to_owned(),
            official_notice: String::new(),
            parents: Vec::new(),
            rule_refs: Vec::new(),
            hash_alg: String::new(),
            leaf_count: 0,
            merkle_root: String::new(),
        },
        vec![EvidenceLeaf {
            leaf_id: "before-src".to_owned(),
            kind: EvidenceLeafKind::SourceFile,
            role: Some(SourceRole::BeforeBoq),
            file_name: pack.before_name.to_owned(),
            media_type: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
                .to_owned(),
            sha256: sha256_hex(&pack.before_xlsx),
            byte_size: pack.before_xlsx.len() as u64,
            producer: "chaos_pdf".to_owned(),
            derived_from: Vec::new(),
            inline_json: None,
        }],
    )?;
    let ev_bytes = serde_json::to_vec(&ev_bundle)?;

    // Build clean Korean BOQ PDF, embed BOTH official attachments, then run table extraction + audit
    let clean_xlsx = write_xlsx_sheets(&[(
        "내역서",
        vec![
            vec![
                CellVal::text("품명"),
                CellVal::text("규격"),
                CellVal::text("단위"),
                CellVal::text("수량"),
                CellVal::text("단가"),
                CellVal::text("금액"),
            ],
            vec![
                CellVal::text("합성 콘크리트"),
                CellVal::text("25-24-15"),
                CellVal::text("㎥"),
                CellVal::number("10"),
                CellVal::number("100000"),
                CellVal::number("1000000"),
            ],
        ],
    )])?;
    let base_pdf = export_boq_xlsx_to_pdf(&clean_xlsx, "d04_base.xlsx", None)?.pdf_bytes;
    let dual = embed_evidence_into_pdf(&embed_ccase_into_pdf(&base_pdf, &ccase_bytes)?, &ev_bytes)?;

    let extracted = extract_pdf_to_boq_xlsx(&dual, "d04_dual.pdf")?;
    assert_eq!(extracted.report.status, "CONVERTED_BOQ_VERIFIED");
    assert_eq!(extracted.report.embedded_ccase_status, "PRESENT_VALID");
    let got_ccase = extract_ccase_from_pdf(&dual)?.ok_or("missing ccase")?;
    assert!(got_ccase.valid);
    let got_ev = extract_evidence_from_pdf(&dual, Some(&ev_bundle.bundle_digest))?
        .ok_or("missing evidence")?;
    assert!(got_ev.valid);
    assert_eq!(got_ev.assurance_level, "ANCHOR_MATCHED");

    // Wrong anchor MUST fail closed!
    let bad_ev = extract_evidence_from_pdf(&dual, Some(&"f".repeat(64)))?.ok_or("missing")?;
    assert!(!bad_ev.valid);
    Ok(())
}

// ============================================================================
// Group E: Large Multi-Page Roundtrip & Edge Hygiene (3 cases)
// ============================================================================

#[test]
fn e01_120_item_multipage_roundtrip_bit_accurate_and_timed() -> TestResult {
    let mut rows: Vec<Vec<CellVal>> = vec![vec![
        CellVal::text("품명"),
        CellVal::text("규격"),
        CellVal::text("단위"),
        CellVal::text("수량"),
        CellVal::text("단가"),
        CellVal::text("금액"),
    ]];
    let mut expected_total: i64 = 0;
    for i in 1..=120_i64 {
        let qty = i;
        let price = 15_000_i64 + (i % 7) * 1_000;
        let amt = qty * price;
        expected_total += amt;
        rows.push(vec![
            CellVal::text(format!("합성 공종품목 {i:03}")),
            CellVal::text(format!("SPEC-{i:03}")),
            CellVal::text("㎡"),
            CellVal::number(qty.to_string()),
            CellVal::number(price.to_string()),
            CellVal::number(amt.to_string()),
        ]);
    }
    rows.push(vec![
        CellVal::text("합계"),
        CellVal::Empty,
        CellVal::Empty,
        CellVal::Empty,
        CellVal::Empty,
        CellVal::number(expected_total.to_string()),
    ]);
    let xlsx = write_xlsx_sheets(&[("내역서", rows)])?;

    let t0 = Instant::now();
    let pdf_bundle = export_boq_xlsx_to_pdf(&xlsx, "e01_120items.xlsx", None)?;
    let export_pdf_ms = t0.elapsed().as_millis();
    assert!(pdf_bundle.report.page_count >= 3);

    let t1 = Instant::now();
    let extracted =
        extract_pdf_to_boq_xlsx(&pdf_bundle.pdf_bytes, &pdf_bundle.report.pdf_file_name)?;
    let extract_xlsx_ms = t1.elapsed().as_millis();
    println!(
        "CHAOS_PDF_120 pages={} export_pdf_ms={export_pdf_ms} extract_xlsx_ms={extract_xlsx_ms}",
        pdf_bundle.report.page_count
    );

    assert_eq!(extracted.report.status, "CONVERTED_BOQ_VERIFIED");
    let hc = extracted.report.health_check.as_ref().ok_or("missing hc")?;
    assert_eq!(hc.summary.item_count, 120);
    assert_eq!(hc.summary.error_count, 0);
    assert_eq!(
        parse_decimal(&hc.summary.recomputed_total)?,
        parse_decimal(&expected_total.to_string())?
    );
    Ok(())
}

#[test]
fn e02_korean_filename_sanitization_and_windows_path_traversal_defense() -> TestResult {
    let spans = vec![
        sp(40.0, 760.0, "품명"),
        sp(170.0, 760.0, "단위"),
        sp(240.0, 760.0, "수량"),
        sp(310.0, 760.0, "단가"),
        sp(390.0, 760.0, "금액"),
        sp(40.0, 735.0, "합성 배관"),
        sp(170.0, 735.0, "m"),
        sp(240.0, 735.0, "5"),
        sp(310.0, 735.0, "10,000"),
        sp(390.0, 735.0, "50,000"),
    ];
    let pdf = build_pdf_pages(&[(595.0, 842.0, spans)])?;
    let hostile_name = r"..\..\Windows\System32\..\공사_내역서(최종):2026?.pdf";
    let res = extract_pdf_to_boq_xlsx(&pdf, hostile_name)?;
    let fname = &res.report.file_name;
    let xname = res
        .report
        .xlsx_file_name
        .as_deref()
        .ok_or("missing xlsx name")?;
    for s in [fname.as_str(), xname] {
        assert!(!s.contains(".."), "path traversal `..` survived in `{s}`");
        assert!(!s.contains('/'), "slash survived in `{s}`");
        assert!(!s.contains('\\'), "backslash survived in `{s}`");
        assert!(!s.contains(':'), "colon survived in `{s}`");
        assert!(!s.contains('?'), "question mark survived in `{s}`");
        assert!(s.contains("공사_내역서"), "Korean basename lost in `{s}`");
    }
    Ok(())
}

#[test]
fn e03_mixed_clean_and_error_rows_preserve_exact_declared_vs_recomputed() -> TestResult {
    // Row 1 clean (+1,000,000), Row 2 negative deduction (-200,000), Row 3 error (5*50,000=250,000 declared 300,000)
    // True recomputed = 1,050,000; declared grand total = 1,100,000 -> delta = -50,000
    let spans = vec![
        sp(36.0, 760.0, "품명"),
        sp(165.0, 760.0, "규격"),
        sp(250.0, 760.0, "단위"),
        sp(300.0, 760.0, "수량"),
        sp(370.0, 760.0, "단가"),
        sp(460.0, 760.0, "금액"),
        sp(36.0, 735.0, "정상 골조"),
        sp(165.0, 735.0, "RC"),
        sp(250.0, 735.0, "㎥"),
        sp(300.0, 735.0, "10"),
        sp(370.0, 735.0, "100,000"),
        sp(460.0, 735.0, "1,000,000"),
        sp(36.0, 715.0, "감액 공제"),
        sp(165.0, 715.0, "변경"),
        sp(250.0, 715.0, "식"),
        sp(300.0, 715.0, "1"),
        sp(370.0, 715.0, "△200,000"),
        sp(460.0, 715.0, "△200,000"),
        sp(36.0, 695.0, "오류 마감"),
        sp(165.0, 695.0, "T=15"),
        sp(250.0, 695.0, "㎡"),
        sp(300.0, 695.0, "5"),
        sp(370.0, 695.0, "50,000"),
        sp(460.0, 695.0, "300,000"),
        sp(36.0, 675.0, "합계"),
        sp(460.0, 675.0, "1,100,000"),
    ];
    let pdf = build_pdf_pages(&[(595.0, 842.0, spans)])?;
    let res = extract_pdf_to_boq_xlsx(&pdf, "e03_mixed.pdf")?;
    assert_eq!(res.report.status, "CONVERTED_BOQ_WITH_ERRORS");
    let hc = res.report.health_check.as_ref().ok_or("missing hc")?;
    assert_eq!(hc.summary.item_count, 3);
    assert_eq!(hc.summary.recomputed_total, "1050000");
    assert_eq!(hc.summary.declared_total.as_deref(), Some("1100000"));
    assert_eq!(hc.summary.total_mismatch_delta.as_deref(), Some("-50000"));
    Ok(())
}

#[test]
fn cos_p1_05_blank_first_column_on_continuation_page_does_not_falsely_shift_grid() -> TestResult {
    // Page 1 has 6 columns starting with optional `코드` at x=36, `품명` at x=100 (64pt apart!).
    // Page 2 has NO header and column 0 (`코드`) is completely blank -> MUST NOT apply dx=+64pt shift!
    let page1 = vec![
        sp(36.0, 760.0, "코드"),
        sp(100.0, 760.0, "품명"),
        sp(220.0, 760.0, "단위"),
        sp(275.0, 760.0, "수량"),
        sp(345.0, 760.0, "단가"),
        sp(430.0, 760.0, "금액"),
        sp(36.0, 735.0, "001"),
        sp(100.0, 735.0, "콘크리트 타설"),
        sp(220.0, 735.0, "㎥"),
        sp(275.0, 735.0, "10"),
        sp(345.0, 735.0, "100,000"),
        sp(430.0, 735.0, "1,000,000"),
    ];
    let page2 = vec![
        // Column 0 (`코드` at x=36) intentionally blank!
        sp(100.0, 760.0, "거푸집 설치"),
        sp(220.0, 760.0, "㎡"),
        sp(275.0, 760.0, "20"),
        sp(345.0, 760.0, "30,000"),
        sp(430.0, 760.0, "600,000"),
    ];
    let pdf = build_pdf_pages(&[(595.0, 842.0, page1), (595.0, 842.0, page2)])?;
    let res = extract_pdf_to_boq_xlsx(&pdf, "cos_p1_05_blank_col0.pdf")?;
    assert_eq!(
        res.report.status, "CONVERTED_BOQ_VERIFIED",
        "preview={:?} hc={:?}",
        res.report.preview_rows, res.report.health_check
    );
    let hc = res.report.health_check.as_ref().ok_or("missing hc")?;
    assert_eq!(hc.summary.item_count, 2);
    assert_eq!(hc.summary.recomputed_total, "1600000");
    assert_eq!(hc.items[1].name, "거푸집 설치");
    Ok(())
}

#[test]
fn cos_p1_06_subtotal_row_never_absorbs_following_spec_continuation_line() -> TestResult {
    // Subtotal row with amount followed by a spec-only line for the next item MUST NOT glue onto subtotal!
    let spans = vec![
        sp(36.0, 760.0, "품명"),
        sp(165.0, 760.0, "규격"),
        sp(255.0, 760.0, "단위"),
        sp(305.0, 760.0, "수량"),
        sp(370.0, 760.0, "단가"),
        sp(455.0, 760.0, "금액"),
        sp(36.0, 735.0, "기초 콘크리트"),
        sp(165.0, 735.0, "25-24-15"),
        sp(255.0, 735.0, "㎥"),
        sp(305.0, 735.0, "10"),
        sp(370.0, 735.0, "100,000"),
        sp(455.0, 735.0, "1,000,000"),
        sp(36.0, 715.0, "소계"),
        sp(455.0, 715.0, "1,000,000"),
        // Next line has only spec/description for the next section item (must NOT attach to 소계!)
        sp(165.0, 695.0, "KS D 3504"),
        sp(36.0, 675.0, "철근 배근"),
        sp(165.0, 675.0, "SD400"),
        sp(255.0, 675.0, "ton"),
        sp(305.0, 675.0, "2"),
        sp(370.0, 675.0, "1,000,000"),
        sp(455.0, 675.0, "2,000,000"),
    ];
    let pdf = build_pdf_pages(&[(595.0, 842.0, spans)])?;
    let res = extract_pdf_to_boq_xlsx(&pdf, "cos_p1_06_subtotal_guard.pdf")?;
    let subtotal_row = res
        .report
        .preview_rows
        .iter()
        .find(|r| r.first().is_some_and(|c| c.trim() == "소계"))
        .ok_or("missing 소계 row")?;
    assert!(
        subtotal_row.get(1).is_none_or(|c| !c.contains("KS D 3504")),
        "subtotal row absorbed following spec line: {subtotal_row:?}"
    );
    let hc = res.report.health_check.as_ref().ok_or("missing hc")?;
    assert_eq!(hc.summary.item_count, 2);
    assert_eq!(hc.summary.recomputed_total, "3000000");
    assert!(hc.items[1].spec.contains("KS D 3504"));
    Ok(())
}
