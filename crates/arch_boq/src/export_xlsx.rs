//! Deterministic OOXML `.xlsx` generator for Korean 2-row Change BOQ (당초·변경 2줄 내역서).
//!
//! Hardened against audit findings (A-05, C-02):
//! - Calls `arch_schema::validate_boq_diff_report` before exporting.
//! - Prints true `before_name`/`before_spec`/`before_unit` on `당초` rows and `after` fields on `변경` rows.
//! - Rejects malformed numbers (`"."`, `"-."`) even when `CellVal::Num` is constructed directly.
//! - Strips XML 1.0 forbidden characters (`U+FFFE`, `U+FFFF`, control chars) and escapes Excel `_xHHHH_`.
//! - Validates worksheet names (`1..=31` UTF-16 units, forbidden chars `[]*/\?:`, leading/trailing `'`, duplicates).

use crate::BoqError;
use arch_schema::{BoqDiffReport, DiffStatus, validate_boq_diff_report};
use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;
use std::io::{Cursor, Write};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipWriter};

#[derive(Clone, Debug)]
pub enum CellVal {
    Str(String),
    Num(String),
    Empty,
}

impl CellVal {
    #[must_use]
    pub fn text(s: impl Into<String>) -> Self {
        Self::Str(s.into())
    }

    #[must_use]
    pub fn number(s: impl Into<String>) -> Self {
        let raw = s.into();
        if excel_preserves_exact_number(&raw) {
            Self::Num(raw)
        } else {
            Self::Str(raw)
        }
    }
}

#[must_use]
pub fn is_plain_number(s: &str) -> bool {
    let t = s.trim();
    if t.is_empty() {
        return false;
    }
    let body = t.strip_prefix('-').unwrap_or(t);
    if body.is_empty() {
        return false;
    }
    let mut dots = 0usize;
    let mut digits = 0usize;
    for b in body.bytes() {
        if b == b'.' {
            dots += 1;
            if dots > 1 {
                return false;
            }
        } else if b.is_ascii_digit() {
            digits += 1;
        } else {
            return false;
        }
    }
    digits > 0
}

/// Excel IEEE-754 float64 cells silently round numbers exceeding 15 significant digits (A-05 fix).
/// Return `true` only when `s` is a valid plain number AND has `<= 15` significant digits.
#[must_use]
pub fn excel_preserves_exact_number(s: &str) -> bool {
    if !is_plain_number(s) {
        return false;
    }
    let body = s.trim().strip_prefix('-').unwrap_or(s.trim());
    let significant = if body.contains('.') {
        body.trim_end_matches('0').trim_end_matches('.')
    } else {
        body
    };
    significant
        .bytes()
        .skip_while(|b| *b == b'0' || *b == b'.')
        .filter(u8::is_ascii_digit)
        .count()
        <= 15
}

fn col_letters(mut col_1based: usize) -> String {
    let mut chars = Vec::new();
    while col_1based > 0 {
        let rem = (col_1based - 1) % 26;
        chars.push((b'A' + rem as u8) as char);
        col_1based = (col_1based - 1) / 26;
    }
    chars.reverse();
    chars.into_iter().collect()
}

/// Escape Excel OOXML `_xHHHH_` literal escape sequences (`_x0041_` -> `_x005F_x0041_`).
fn escape_excel_xhhhh(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if i + 7 <= bytes.len()
            && bytes[i] == b'_'
            && bytes[i + 1] == b'x'
            && bytes[i + 6] == b'_'
            && bytes[i + 2..i + 6].iter().all(u8::is_ascii_hexdigit)
        {
            out.push_str("_x005F_");
            i += 1; // keep `xHHHH_` to be copied normally
        } else {
            let ch = raw[i..].chars().next().unwrap_or('\u{FFFD}');
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn is_valid_xml_char(c: char) -> bool {
    let u = c as u32;
    matches!(u, 0x09 | 0x0A | 0x0D | 0x20..=0xD7FF | 0xE000..=0xFFFD | 0x10000..=0x10FFFF)
}

fn xml_escape_attr(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for c in raw.chars() {
        if !is_valid_xml_char(c) {
            out.push('\u{FFFD}');
            continue;
        }
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

/// Escape Excel cell text losslessly per ECMA-376 `ST_Xstring` (COS audit `2eb73ebf` P2-01):
/// 1. Protect any literal `_xHHHH_` sequences (`_x005F_xHHHH_`).
/// 2. Encode `\r` and XML 1.0 disallowed control chars (`0x00..=0x08`, `0x0B`, `0x0C`, `0x0E..=0x1F`,
///    `0xFFFE`, `0xFFFF`) as `_xHHHH_` so both Excel and `xlsx_read` roundtrip exact text without
///    losing CR or replacing control chars with `U+FFFD`.
fn xml_escape_cell_text(raw: &str) -> String {
    let protected = escape_excel_xhhhh(raw);
    let mut out = String::with_capacity(protected.len());
    for c in protected.chars() {
        if c == '\r' || !is_valid_xml_char(c) {
            let _ = write!(out, "_x{:04X}_", c as u32);
            continue;
        }
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

fn validate_sheet_names(sheets: &[(&str, Vec<Vec<CellVal>>)]) -> Result<(), BoqError> {
    let mut seen = BTreeSet::new();
    for (name, _) in sheets {
        let utf16_len = name.encode_utf16().count();
        if utf16_len == 0 || utf16_len > 31 {
            return Err(BoqError::invalid(format!(
                "invalid worksheet name length (1..=31 UTF-16 required): '{name}'"
            )));
        }
        if name.starts_with('\'') || name.ends_with('\'') {
            return Err(BoqError::invalid(format!(
                "worksheet name cannot start or end with apostrophe: '{name}'"
            )));
        }
        if name.trim() != *name {
            return Err(BoqError::invalid(format!(
                "worksheet name cannot have leading or trailing whitespace: '{name}'"
            )));
        }
        if name.chars().any(|c| {
            matches!(c, '[' | ']' | '*' | '/' | '\\' | '?' | ':')
                || c.is_control()
                || !is_valid_xml_char(c)
        }) {
            return Err(BoqError::invalid(format!(
                "worksheet name contains forbidden Excel/XML/control characters: '{name}'"
            )));
        }
        let lower = name.to_lowercase();
        if !seen.insert(lower) {
            return Err(BoqError::invalid(format!(
                "duplicate worksheet name (case-insensitive): '{name}'"
            )));
        }
    }
    Ok(())
}

fn build_sheet_xml(rows: &[Vec<CellVal>], strings: &HashMap<&str, usize>) -> String {
    let mut xml = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>"#,
    );
    xml.reserve(rows.len().saturating_mul(256));
    let columns: Vec<_> = (1..=rows.iter().map(Vec::len).max().unwrap_or(0))
        .map(col_letters)
        .collect();
    for (r_idx, row) in rows.iter().enumerate() {
        let r_num = r_idx + 1;
        let _ = write!(xml, r#"<row r="{r_num}">"#);
        for (c_idx, cell) in row.iter().enumerate() {
            match cell {
                CellVal::Empty => {}
                CellVal::Num(n) if excel_preserves_exact_number(n) => {
                    let trimmed = n.trim();
                    let _ = write!(
                        xml,
                        r#"<c r="{}{r_num}"><v>{trimmed}</v></c>"#,
                        columns[c_idx]
                    );
                }
                CellVal::Num(s) | CellVal::Str(s) => {
                    if let Some(index) = strings.get(s.as_str()) {
                        // Shared strings remain literal text, including formula-like text.
                        let _ = write!(
                            xml,
                            r#"<c r="{}{r_num}" t="s"><v>{index}</v></c>"#,
                            columns[c_idx]
                        );
                    }
                }
            }
        }
        xml.push_str("</row>");
    }
    xml.push_str("</sheetData></worksheet>");
    xml
}

/// Build a valid, deterministic multi-sheet OOXML `.xlsx` archive from raw sheet tables.
pub fn write_xlsx_sheets(sheets: &[(&str, Vec<Vec<CellVal>>)]) -> Result<Vec<u8>, BoqError> {
    if sheets.is_empty() {
        return Err(BoqError::invalid("at least one sheet is required"));
    }
    validate_sheet_names(sheets)?;
    let mut strings = HashMap::new();
    let mut unique = Vec::new();
    for (_, rows) in sheets {
        for cell in rows.iter().flatten() {
            let value = match cell {
                CellVal::Str(value) => Some(value),
                CellVal::Num(value) if !excel_preserves_exact_number(value) => Some(value),
                _ => None,
            };
            if let Some(value) = value
                && !strings.contains_key(value.as_str())
            {
                strings.insert(value.as_str(), unique.len());
                unique.push(value.as_str());
            }
        }
    }

    let mut cursor = Cursor::new(Vec::<u8>::new());
    let mut zip = ZipWriter::new(&mut cursor);
    let fixed_dt = DateTime::from_date_and_time(1980, 1, 1, 0, 0, 0)
        .map_err(|e| BoqError::export(format!("fixed zip timestamp error: {e}")))?;
    let opts = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .compression_level(Some(1))
        .system(zip::System::Unix)
        .unix_permissions(0o644)
        .last_modified_time(fixed_dt);

    let mut add = |name: &str, content: &str| -> Result<(), BoqError> {
        zip.start_file(name, opts)
            .map_err(|e| BoqError::export(format!("zip start {name}: {e}")))?;
        zip.write_all(content.as_bytes())
            .map_err(|e| BoqError::export(format!("zip write {name}: {e}")))?;
        Ok(())
    };

    let mut ct = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>"#,
    );
    for idx in 1..=sheets.len() {
        ct.push_str(&format!(
            r#"<Override PartName="/xl/worksheets/sheet{idx}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>"#
        ));
    }
    ct.push_str(r#"<Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/></Types>"#);
    add("[Content_Types].xml", &ct)?;

    add(
        "_rels/.rels",
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#,
    )?;

    let mut wb = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets>"#,
    );
    let mut rels = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    );
    for (i, (name, _)) in sheets.iter().enumerate() {
        let idx = i + 1;
        let safe_name = xml_escape_attr(name);
        wb.push_str(&format!(
            r#"<sheet name="{safe_name}" sheetId="{idx}" r:id="rId{idx}"/>"#
        ));
        rels.push_str(&format!(
            r#"<Relationship Id="rId{idx}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet{idx}.xml"/>"#
        ));
    }
    let style_rid = sheets.len() + 1;
    let shared_rid = style_rid + 1;
    let _ = write!(
        rels,
        r#"<Relationship Id="rId{shared_rid}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings" Target="sharedStrings.xml"/>"#
    );
    rels.push_str(&format!(
        r#"<Relationship Id="rId{style_rid}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#
    ));
    wb.push_str("</sheets></workbook>");
    add("xl/workbook.xml", &wb)?;
    add("xl/_rels/workbook.xml.rels", &rels)?;
    let mut shared = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">"#,
    );
    for value in unique {
        shared.push_str("<si><t xml:space=\"preserve\">");
        shared.push_str(&xml_escape_cell_text(value));
        shared.push_str("</t></si>");
    }
    shared.push_str("</sst>");
    add("xl/sharedStrings.xml", &shared)?;

    add(
        "xl/styles.xml",
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><fonts count="1"><font><sz val="10"/><name val="Malgun Gothic"/></font></fonts><fills count="1"><fill><patternFill patternType="none"/></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/></cellXfs></styleSheet>"#,
    )?;

    for (i, (_, rows)) in sheets.iter().enumerate() {
        let idx = i + 1;
        let xml = build_sheet_xml(rows, &strings);
        add(&format!("xl/worksheets/sheet{idx}.xml"), &xml)?;
    }

    zip.finish()
        .map_err(|e| BoqError::export(format!("zip finish: {e}")))?;
    Ok(cursor.into_inner())
}

fn status_ko(status: DiffStatus) -> &'static str {
    match status {
        DiffStatus::Same => "변동없음",
        DiffStatus::Changed => "변경",
        DiffStatus::Added => "신규",
        DiffStatus::Removed => "삭제",
        DiffStatus::NeedsReview => "확인필요",
    }
}

/// Export a Korean 2-row Change BOQ workbook after running the common domain validator.
pub fn export_change_xlsx(diff: &BoqDiffReport) -> Result<Vec<u8>, BoqError> {
    validate_boq_diff_report(diff)?;

    let mut s1 = vec![vec![
        CellVal::text("구분"),
        CellVal::text("공종경로"),
        CellVal::text("품명"),
        CellVal::text("규격"),
        CellVal::text("단위"),
        CellVal::text("수량"),
        CellVal::text("단가"),
        CellVal::text("금액"),
        CellVal::text("증감수량"),
        CellVal::text("증감금액"),
        CellVal::text("상태"),
        CellVal::text("원본행"),
        CellVal::text("근거/사유"),
    ]];

    for row in &diff.rows {
        let path = row.path.join(" > ");
        let tags = row.reason_tags.join(", ");
        let b_name = row.before_name.as_deref().unwrap_or(&row.name);
        let b_spec = row.before_spec.as_deref().unwrap_or(&row.spec);
        let b_unit = row.before_unit.as_deref().unwrap_or(&row.unit);

        // Row 1: 당초 (uses TRUE before metadata)
        s1.push(vec![
            CellVal::text("당초"),
            CellVal::text(&path),
            CellVal::text(b_name),
            CellVal::text(b_spec),
            CellVal::text(b_unit),
            row.before_qty
                .as_deref()
                .map_or(CellVal::Empty, CellVal::number),
            row.before_unit_price
                .as_deref()
                .map_or(CellVal::Empty, CellVal::number),
            CellVal::number(&row.before_amount),
            CellVal::Empty,
            CellVal::Empty,
            CellVal::text(status_ko(row.status)),
            row.before_row
                .map_or(CellVal::Empty, |r| CellVal::text(format!("당초 {r}행"))),
            CellVal::Empty,
        ]);
        // Row 2: 변경
        s1.push(vec![
            CellVal::text("변경"),
            CellVal::text(&path),
            CellVal::text(&row.name),
            CellVal::text(&row.spec),
            CellVal::text(&row.unit),
            row.after_qty
                .as_deref()
                .map_or(CellVal::Empty, CellVal::number),
            row.after_unit_price
                .as_deref()
                .map_or(CellVal::Empty, CellVal::number),
            CellVal::number(&row.after_amount),
            row.delta_qty
                .as_deref()
                .map_or(CellVal::Empty, CellVal::number),
            CellVal::number(&row.delta_amount),
            CellVal::text(if row.needs_human {
                "사람확인필요"
            } else {
                status_ko(row.status)
            }),
            row.after_row
                .map_or(CellVal::Empty, |r| CellVal::text(format!("변경 {r}행"))),
            CellVal::text(&tags),
        ]);
    }

    s1.push(vec![
        CellVal::text("합계(당초)"),
        CellVal::Empty,
        CellVal::text("총계"),
        CellVal::Empty,
        CellVal::Empty,
        CellVal::Empty,
        CellVal::Empty,
        CellVal::number(&diff.summary.before_total),
        CellVal::Empty,
        CellVal::Empty,
        CellVal::Empty,
        CellVal::Empty,
        CellVal::Empty,
    ]);
    s1.push(vec![
        CellVal::text("합계(변경)"),
        CellVal::Empty,
        CellVal::text("총계"),
        CellVal::Empty,
        CellVal::Empty,
        CellVal::Empty,
        CellVal::Empty,
        CellVal::number(&diff.summary.after_total),
        CellVal::Empty,
        CellVal::number(&diff.summary.delta_total),
        CellVal::Empty,
        CellVal::Empty,
        CellVal::text(&diff.official_notice),
    ]);

    let s2 = vec![
        vec![
            CellVal::text("항목"),
            CellVal::text("값"),
            CellVal::text("비고"),
        ],
        vec![
            CellVal::text("고지"),
            CellVal::text(&diff.official_notice),
            CellVal::Empty,
        ],
        vec![
            CellVal::text("프로젝트"),
            CellVal::text(&diff.project),
            CellVal::Empty,
        ],
        vec![
            CellVal::text("당초 파일"),
            CellVal::text(&diff.before_source.file_name),
            CellVal::text(format!("SHA-256: {}", diff.before_source.sha256)),
        ],
        vec![
            CellVal::text("변경 파일"),
            CellVal::text(&diff.after_source.file_name),
            CellVal::text(format!("SHA-256: {}", diff.after_source.sha256)),
        ],
        vec![
            CellVal::text("당초 합계"),
            CellVal::number(&diff.summary.before_total),
            CellVal::text("원"),
        ],
        vec![
            CellVal::text("변경 합계"),
            CellVal::number(&diff.summary.after_total),
            CellVal::text("원"),
        ],
        vec![
            CellVal::text("총 증감액"),
            CellVal::number(&diff.summary.delta_total),
            CellVal::text("원"),
        ],
        vec![
            CellVal::text("수량 증감 요인"),
            CellVal::number(&diff.summary.quantity_effect_total),
            CellVal::text("원"),
        ],
        vec![
            CellVal::text("단가 변동 요인"),
            CellVal::number(&diff.summary.price_effect_total),
            CellVal::text("원"),
        ],
        vec![
            CellVal::text("단위 변경 미분류 요인"),
            CellVal::number(&diff.summary.unit_change_unclassified_total),
            CellVal::text("원 (환산 불가)"),
        ],
        vec![
            CellVal::text("신규 추가 요인"),
            CellVal::number(&diff.summary.added_total),
            CellVal::text(format!("{}건", diff.summary.added_count)),
        ],
        vec![
            CellVal::text("삭제 요인"),
            CellVal::number(&diff.summary.removed_total),
            CellVal::text(format!("{}건", diff.summary.removed_count)),
        ],
        vec![
            CellVal::text("사람 확인 필요 건수"),
            CellVal::number(diff.summary.needs_human_count.to_string()),
            CellVal::text("건"),
        ],
        vec![
            CellVal::text("원본 검산 오류 건수"),
            CellVal::number(diff.summary.source_health_error_count.to_string()),
            CellVal::text("건 (당초+변경)"),
        ],
    ];

    let mut s3 = vec![vec![
        CellVal::text("품명"),
        CellVal::text("규격"),
        CellVal::text("상태"),
        CellVal::text("당초행"),
        CellVal::text("변경행"),
        CellVal::text("증감금액"),
        CellVal::text("사람확인필요"),
        CellVal::text("사유"),
    ]];
    for row in diff
        .rows
        .iter()
        .filter(|r| r.needs_human || r.status != DiffStatus::Same)
    {
        s3.push(vec![
            CellVal::text(&row.name),
            CellVal::text(&row.spec),
            CellVal::text(status_ko(row.status)),
            row.before_row
                .map_or(CellVal::Empty, |r| CellVal::number(r.to_string())),
            row.after_row
                .map_or(CellVal::Empty, |r| CellVal::number(r.to_string())),
            CellVal::number(&row.delta_amount),
            CellVal::text(if row.needs_human { "예" } else { "아니오" }),
            CellVal::text(row.reason_tags.join(", ")),
        ]);
    }

    write_xlsx_sheets(&[
        ("당초변경_2줄내역서", s1),
        ("증감요인_요약", s2),
        ("검토필요_근거", s3),
    ])
}
