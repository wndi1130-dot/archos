//! ArchOS Wave 1.5 High-ROI Long-Tail Utilities (`wave15.rs`).
//!
//! Hardened against COS 5e9a4ba5 (T1-06..T1-17):
//! - **T1-06/T1-07**: Cumulative `MAX_TOTAL_UNCOMPRESSED_BYTES` (64 MiB) + strict `MAX_ZIP_ENTRIES`
//!   (2048, fail-closed instead of silently truncating!) + streaming per-worksheet scan.
//! - **T1-08/T1-09/T1-10**: Proper state-machine XML tokenizer stripping comments, handling CDATA,
//!   namespace prefixes (`x:sheet`, `ns:tbl`), whitespace around `=` (`state = "veryHidden"`),
//!   self-closing tags (`<w:p />`), non-empty formula cache `<v>`, `t="str"` `<v>`, and fail-closed
//!   DOCX table/row/col limits (never silently dropping rows!).
//! - **T1-11/T1-12**: Per-floor AND building-wide Seumter `0.01㎡` area parity (`is_exact_parity`
//!   requires EVERY floor + building total to match!) with explicit truncation-override notice.
//! - **T1-13..T1-17**: Phased BOQ conservation validates `status == "PARSED"`, non-empty items,
//!   zero health errors, distinct phase labels & file digests, rejects negative phase quantities/amounts,
//!   keys by `(path, name, spec)` AND catches intra-report unit collisions!

use crate::{BoqError, inspect_xlsx_health};
use arch_schema::{
    HealthCheckReport, Severity, dec_add, dec_sub, decimal_to_canonical, norm_unit_compat,
    parse_decimal, quantize_ctx, sha256_hex,
};
use pydecimal::{Decimal, Rounding};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read};
use zip::ZipArchive;

pub const XRAY_FORMAT: &str = "archos-xray-1";
pub const DOCX_EXTRACT_FORMAT: &str = "archos-docx-tables-1";
pub const AREA_PARITY_FORMAT: &str = "archos-area-parity-1";
pub const PHASED_CONSERVATION_FORMAT: &str = "archos-phased-conservation-1";

const MAX_ZIP_ENTRIES: usize = 2048;
const MAX_XML_ENTRY_BYTES: usize = 16 * 1024 * 1024;
const MAX_TOTAL_UNCOMPRESSED_BYTES: usize = 64 * 1024 * 1024;
const MAX_DOCX_TABLES: usize = 64;
const MAX_DOCX_ROWS_PER_TABLE: usize = 2000;
const MAX_DOCX_COLS_PER_ROW: usize = 64;
const MAX_XML_DEPTH: usize = 128;

fn norm_key(s: &str) -> String {
    pytext::casefold(&pytext::remove_spaces(&pytext::nfkc(s)))
}

// =========================================================================
// Safe Namespace-Aware State-Machine XML Event Tokenizer (COS T1-08/T1-10)
// =========================================================================

#[derive(Debug, Clone)]
enum XmlToken {
    Start {
        local_name: String,
        attrs: Vec<(String, String)>,
        self_closing: bool,
    },
    End {
        local_name: String,
    },
    Text(String),
}

fn local_xml_name(raw: &str) -> String {
    raw.rsplit_once(':')
        .map_or(raw, |(_, local)| local)
        .to_owned()
}

fn decode_xml_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        if let Some(semi) = after.find(';') {
            let ent = &after[..semi];
            match ent {
                "amp" => out.push('&'),
                "lt" => out.push('<'),
                "gt" => out.push('>'),
                "quot" => out.push('"'),
                "apos" => out.push('\''),
                _ if ent.starts_with("#x") || ent.starts_with("#X") => {
                    if let Ok(cp) = u32::from_str_radix(&ent[2..], 16)
                        && let Some(ch) = char::from_u32(cp)
                    {
                        out.push(ch);
                    }
                }
                _ if ent.starts_with('#') => {
                    if let Ok(cp) = ent[1..].parse::<u32>()
                        && let Some(ch) = char::from_u32(cp)
                    {
                        out.push(ch);
                    }
                }
                _ => {
                    out.push('&');
                    out.push_str(ent);
                    out.push(';');
                }
            }
            rest = &after[semi + 1..];
        } else {
            out.push('&');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

fn parse_xml_attributes(mut s: &str) -> Result<Vec<(String, String)>, BoqError> {
    let mut attrs = Vec::new();
    loop {
        s = s.trim_start();
        if s.is_empty() {
            break;
        }
        let name_end = s
            .find(|c: char| c.is_ascii_whitespace() || c == '=')
            .ok_or_else(|| BoqError::invalid("malformed XML attribute"))?;
        let raw_name = &s[..name_end];
        if raw_name.is_empty() {
            return Err(BoqError::invalid("empty XML attribute name"));
        }
        s = s[name_end..].trim_start();
        let Some(after_eq) = s.strip_prefix('=') else {
            return Err(BoqError::invalid("XML attribute missing '='"));
        };
        s = after_eq.trim_start();
        let quote = s
            .chars()
            .next()
            .filter(|&c| c == '"' || c == '\'')
            .ok_or_else(|| BoqError::invalid("XML attribute value must be quoted"))?;
        let rest = &s[1..];
        let val_end = rest
            .find(quote)
            .ok_or_else(|| BoqError::invalid("unterminated XML attribute quote"))?;
        let val = decode_xml_entities(&rest[..val_end]);
        attrs.push((local_xml_name(raw_name), val));
        s = &rest[val_end + 1..];
    }
    Ok(attrs)
}

fn tokenize_xml(xml: &str) -> Result<Vec<XmlToken>, BoqError> {
    let mut tokens = Vec::new();
    let mut stack: Vec<String> = Vec::new();
    let mut pos = 0usize;
    let bytes = xml.as_bytes();

    while pos < bytes.len() {
        if bytes[pos] == b'<' {
            let rest = &xml[pos..];
            if rest.starts_with("<!--") {
                let end = rest
                    .find("-->")
                    .ok_or_else(|| BoqError::invalid("unterminated XML comment"))?;
                pos += end + 3;
                continue;
            }
            if rest.starts_with("<![CDATA[") {
                let end = rest
                    .find("]]>")
                    .ok_or_else(|| BoqError::invalid("unterminated XML CDATA"))?;
                tokens.push(XmlToken::Text(rest[9..end].to_owned()));
                pos += end + 3;
                continue;
            }
            if rest.starts_with("<?") {
                let end = rest
                    .find("?>")
                    .ok_or_else(|| BoqError::invalid("unterminated XML PI"))?;
                pos += end + 2;
                continue;
            }
            if rest.starts_with("<!") {
                // Reject DOCTYPE / ENTITY expansion (XXE defense)
                return Err(BoqError::invalid(
                    "XML_DTD_BLOCKED: DOCTYPE/ENTITY declarations are rejected",
                ));
            }
            // Find closing '>' respecting quotes
            let mut in_quote: Option<u8> = None;
            let mut gt_rel = None;
            for (offset, &b) in rest.as_bytes().iter().enumerate().skip(1) {
                match in_quote {
                    Some(q) if b == q => in_quote = None,
                    None if b == b'"' || b == b'\'' => in_quote = Some(b),
                    None if b == b'>' => {
                        gt_rel = Some(offset);
                        break;
                    }
                    _ => {}
                }
            }
            let gt = gt_rel.ok_or_else(|| BoqError::invalid("unterminated XML tag"))?;
            let inner = rest[1..gt].trim();
            pos += gt + 1;

            if let Some(close_name) = inner.strip_prefix('/') {
                let lname = local_xml_name(close_name.trim());
                let expected = stack
                    .pop()
                    .ok_or_else(|| BoqError::invalid("unexpected XML closing tag"))?;
                if expected != lname {
                    return Err(BoqError::invalid(format!(
                        "mismatched XML closing tag: expected </{expected}>, got </{lname}>"
                    )));
                }
                tokens.push(XmlToken::End { local_name: lname });
            } else {
                let (body, self_closing) = match inner.strip_suffix('/') {
                    Some(b) => (b.trim_end(), true),
                    None => (inner, false),
                };
                let name_end = body.find(char::is_whitespace).unwrap_or(body.len());
                let raw_name = &body[..name_end];
                if raw_name.is_empty() {
                    return Err(BoqError::invalid("empty XML tag name"));
                }
                let lname = local_xml_name(raw_name);
                let attrs = parse_xml_attributes(&body[name_end..])?;
                if !self_closing {
                    if stack.len() >= MAX_XML_DEPTH {
                        return Err(BoqError::invalid("XML nesting depth limit exceeded"));
                    }
                    stack.push(lname.clone());
                }
                tokens.push(XmlToken::Start {
                    local_name: lname,
                    attrs,
                    self_closing,
                });
            }
        } else {
            let next_lt = xml[pos..].find('<').map_or(bytes.len(), |r| pos + r);
            let txt = decode_xml_entities(&xml[pos..next_lt]);
            if !txt.is_empty() {
                tokens.push(XmlToken::Text(txt));
            }
            pos = next_lt;
        }
    }
    if !stack.is_empty() {
        return Err(BoqError::invalid(format!(
            "unclosed XML elements: {}",
            stack.join(", ")
        )));
    }
    Ok(tokens)
}

fn attr_value<'a>(attrs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

// =========================================================================
// 1. Long-Tail #12A: Workbook X-Ray (Streaming, Bounded Budget, Namespace-Aware)
// =========================================================================

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct XrayFinding {
    pub code: String,
    pub severity: Severity,
    pub location: String,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkbookXrayReport {
    pub format: String,
    pub file_name: String,
    pub file_sha256: String,
    pub total_sheets: usize,
    pub hidden_sheet_count: usize,
    pub hidden_row_count: usize,
    pub external_link_count: usize,
    pub formula_error_count: usize,
    pub formula_no_cache_count: usize,
    pub text_number_cell_count: usize,
    pub risk_level: String,
    pub findings: Vec<XrayFinding>,
}

fn read_zip_entry_budgeted(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    idx: usize,
    remaining_total: &mut usize,
) -> Result<(String, Vec<u8>), BoqError> {
    let mut entry = archive
        .by_index(idx)
        .map_err(|e| BoqError::invalid(format!("ZIP entry error: {e}")))?;
    let name = entry
        .name()
        .map_err(|e| BoqError::invalid(format!("ZIP member name error: {e}")))?
        .into_owned();
    let cap = MAX_XML_ENTRY_BYTES.min(*remaining_total);
    if entry.size() > cap as u64 {
        return Err(BoqError::invalid(format!(
            "ZIP_DECOMPRESSION_BUDGET_EXCEEDED: '{name}' exceeds remaining {cap}-byte budget"
        )));
    }
    let mut buf = Vec::with_capacity((entry.size() as usize).min(65536));
    let mut limited = (&mut entry).take((cap + 1) as u64);
    limited
        .read_to_end(&mut buf)
        .map_err(|e| BoqError::invalid(format!("ZIP read error for '{name}': {e}")))?;
    if buf.len() > cap {
        return Err(BoqError::invalid(format!(
            "ZIP_DECOMPRESSION_BUDGET_EXCEEDED: '{name}' expanded beyond {cap}-byte cap"
        )));
    }
    *remaining_total = remaining_total.saturating_sub(buf.len());
    Ok((name, buf))
}

fn looks_like_numeric_string(s: &str) -> bool {
    let cleaned = s.trim().replace([',', '₩', '￦', '원', ' '], "");
    if cleaned.is_empty() {
        return false;
    }
    let digits = cleaned.bytes().filter(u8::is_ascii_digit).count();
    digits > 0 && parse_decimal(&cleaned).is_ok()
}

/// Scan an `.xlsx` workbook's OOXML parts with cumulative 64 MiB decompression budget, strict
/// 2048-entry fail-closed cap, streaming per-worksheet XML parsing, and namespace awareness.
pub fn xray_workbook(bytes: &[u8], file_name: &str) -> Result<WorkbookXrayReport, BoqError> {
    let file_sha256 = sha256_hex(bytes);
    let mut archive = ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| BoqError::invalid(format!("유효한 XLSX ZIP 아카이브가 아닙니다: {e}")))?;

    // COS T1-07: NEVER silently truncate >2048 entries and return CLEAN!
    if archive.len() > MAX_ZIP_ENTRIES {
        return Err(BoqError::invalid(format!(
            "ZIP_ENTRY_LIMIT_EXCEEDED: archive has {} entries (max {MAX_ZIP_ENTRIES})",
            archive.len()
        )));
    }

    let mut remaining_budget = MAX_TOTAL_UNCOMPRESSED_BYTES;
    let mut total_sheets = 0usize;
    let mut hidden_sheet_count = 0usize;
    let mut hidden_row_count = 0usize;
    let mut external_link_count = 0usize;
    let mut formula_error_count = 0usize;
    let mut formula_no_cache_count = 0usize;
    let mut text_number_cell_count = 0usize;
    let mut findings = Vec::new();
    let mut shared_strings: Vec<String> = Vec::new();
    let mut worksheet_indices: Vec<(usize, String)> = Vec::new();

    // Pass 1: inspect entry names, parse workbook.xml & sharedStrings.xml only (no worksheet buffering!)
    for idx in 0..archive.len() {
        let name = archive
            .by_index(idx)
            .map_err(|e| BoqError::invalid(format!("ZIP index error: {e}")))?
            .name()
            .map_err(|e| BoqError::invalid(format!("ZIP member name error: {e}")))?
            .into_owned();
        if name.starts_with("xl/externalLinks/") && name.ends_with(".xml") {
            external_link_count += 1;
            findings.push(XrayFinding {
                code: "XRAY_EXTERNAL_LINK_PART".to_owned(),
                severity: Severity::Error,
                location: name,
                message: "외부 PC 파일 경로 링크 파트가 포함되어 있습니다(타 PC에서 수식 깨짐·유출 위험)."
                    .to_owned(),
            });
        } else if name == "xl/workbook.xml" {
            let (_, data) = read_zip_entry_budgeted(&mut archive, idx, &mut remaining_budget)?;
            let xml = std::str::from_utf8(&data)
                .map_err(|_| BoqError::invalid("workbook.xml is not valid UTF-8"))?;
            for tok in tokenize_xml(xml)? {
                if let XmlToken::Start {
                    local_name, attrs, ..
                } = tok
                    && local_name == "sheet"
                {
                    total_sheets += 1;
                    let sname = attr_value(&attrs, "name").unwrap_or("Sheet");
                    if let Some(state) = attr_value(&attrs, "state")
                        && (state == "hidden" || state == "veryHidden")
                    {
                        hidden_sheet_count += 1;
                        findings.push(XrayFinding {
                            code: "XRAY_HIDDEN_SHEET".to_owned(),
                            severity: Severity::Error,
                            location: format!("Sheet:{sname}"),
                            message: format!(
                                "숨김 시트('{sname}', state={state})가 존재합니다. 제출 전 불필요한 원가·단가 시트 노출 여부를 확인하세요."
                            ),
                        });
                    }
                }
            }
        } else if name == "xl/sharedStrings.xml" {
            let (_, data) = read_zip_entry_budgeted(&mut archive, idx, &mut remaining_budget)?;
            let xml = std::str::from_utf8(&data)
                .map_err(|_| BoqError::invalid("sharedStrings.xml is not valid UTF-8"))?;
            let mut in_si = false;
            let mut in_t = false;
            let mut cur_str = String::new();
            for tok in tokenize_xml(xml)? {
                match tok {
                    XmlToken::Start {
                        local_name,
                        self_closing,
                        ..
                    } => {
                        if local_name == "si" {
                            in_si = !self_closing;
                            cur_str.clear();
                            if self_closing {
                                shared_strings.push(String::new());
                            }
                        } else if in_si && local_name == "t" && !self_closing {
                            in_t = true;
                        }
                    }
                    XmlToken::Text(t) if in_si && in_t => cur_str.push_str(&t),
                    XmlToken::End { local_name } => {
                        if local_name == "t" {
                            in_t = false;
                        } else if local_name == "si" && in_si {
                            shared_strings.push(std::mem::take(&mut cur_str));
                            in_si = false;
                        }
                    }
                    _ => {}
                }
            }
        } else if name.starts_with("xl/worksheets/sheet") && name.ends_with(".xml") {
            worksheet_indices.push((idx, name));
        }
    }

    // Pass 2: stream each worksheet one at a time and drop its bytes immediately (COS T1-06)!
    for (idx, ws_path) in worksheet_indices {
        let (_, data) = read_zip_entry_budgeted(&mut archive, idx, &mut remaining_budget)?;
        let xml = std::str::from_utf8(&data)
            .map_err(|_| BoqError::invalid(format!("{ws_path} is not valid UTF-8")))?;

        let mut in_cell = false;
        let mut cell_ref = String::new();
        let mut cell_type = String::new();
        let mut has_formula = false;
        let mut formula_text = String::new();
        let mut value_text = String::new();
        let mut inline_text = String::new();
        let mut active_sub: Option<&'static str> = None;

        for tok in tokenize_xml(xml)? {
            match tok {
                XmlToken::Start {
                    local_name,
                    attrs,
                    self_closing,
                } => match local_name.as_str() {
                    "row" => {
                        let row_num = attr_value(&attrs, "r").unwrap_or("?");
                        if matches!(attr_value(&attrs, "hidden"), Some("1" | "true")) {
                            hidden_row_count += 1;
                            if findings.len() < 120 {
                                findings.push(XrayFinding {
                                    code: "XRAY_HIDDEN_ROW".to_owned(),
                                    severity: Severity::Warning,
                                    location: format!("{ws_path}#R{row_num}"),
                                    message: format!(
                                        "숨김 행(Row {row_num})이 감지되었습니다. 화면엔 안 보이지만 SUM 합계에 포함되어 총액을 왜곡할 수 있습니다."
                                    ),
                                });
                            }
                        }
                    }
                    "c" => {
                        in_cell = !self_closing;
                        cell_ref = attr_value(&attrs, "r").unwrap_or("?").to_owned();
                        cell_type = attr_value(&attrs, "t").unwrap_or("").to_owned();
                        has_formula = false;
                        formula_text.clear();
                        value_text.clear();
                        inline_text.clear();
                        active_sub = None;
                    }
                    "f" if in_cell => {
                        has_formula = true;
                        if !self_closing {
                            active_sub = Some("f");
                        }
                    }
                    "v" if in_cell && !self_closing => {
                        active_sub = Some("v");
                    }
                    "t" if in_cell && !self_closing => {
                        active_sub = Some("t");
                    }
                    _ => {}
                },
                XmlToken::Text(t) if in_cell => match active_sub {
                    Some("f") => formula_text.push_str(&t),
                    Some("v") => value_text.push_str(&t),
                    Some("t") => inline_text.push_str(&t),
                    _ => {}
                },
                XmlToken::End { local_name } => match local_name.as_str() {
                    "f" | "v" | "t" if in_cell => {
                        active_sub = None;
                    }
                    "c" if in_cell => {
                        in_cell = false;
                        if has_formula {
                            if formula_text.contains('[') && formula_text.contains(']') {
                                external_link_count += 1;
                                if findings.len() < 120 {
                                    findings.push(XrayFinding {
                                        code: "XRAY_EXTERNAL_FORMULA".to_owned(),
                                        severity: Severity::Error,
                                        location: format!("{ws_path}!{cell_ref}"),
                                        message: format!(
                                            "외부 워크북 참조 수식 감지: {}",
                                            formula_text.chars().take(60).collect::<String>()
                                        ),
                                    });
                                }
                            }
                            // COS T1-09: empty `<v></v>` is ALSO missing cache!
                            if value_text.trim().is_empty() {
                                formula_no_cache_count += 1;
                                if findings.len() < 120 {
                                    findings.push(XrayFinding {
                                        code: "XRAY_FORMULA_NO_CACHE".to_owned(),
                                        severity: Severity::Warning,
                                        location: format!("{ws_path}!{cell_ref}"),
                                        message: "수식 셀에 캐시된 계산값(<v>)이 비어 있습니다."
                                            .to_owned(),
                                    });
                                }
                            }
                        }

                        if cell_type == "e" {
                            formula_error_count += 1;
                            if findings.len() < 120 {
                                findings.push(XrayFinding {
                                    code: "XRAY_FORMULA_ERROR".to_owned(),
                                    severity: Severity::Error,
                                    location: format!("{ws_path}!{cell_ref}"),
                                    message: format!(
                                        "엑셀 수식 오류 값({})이 남아 있습니다.",
                                        value_text.trim()
                                    ),
                                });
                            }
                        } else if cell_type == "s" {
                            if let Ok(ss_idx) = value_text.trim().parse::<usize>()
                                && let Some(txt) = shared_strings.get(ss_idx)
                                && looks_like_numeric_string(txt)
                            {
                                text_number_cell_count += 1;
                                if findings.len() < 120 {
                                    findings.push(XrayFinding {
                                        code: "XRAY_TEXT_NUMBER".to_owned(),
                                        severity: Severity::Warning,
                                        location: format!("{ws_path}!{cell_ref}"),
                                        message: format!(
                                            "문자열로 저장된 숫자('{txt}') 감지 — Excel SUM() 집계에서 누락될 수 있습니다."
                                        ),
                                    });
                                }
                            }
                        } else if cell_type == "str" || cell_type == "inlineStr" {
                            // COS T1-09: `t="str"` stores formula string result in `<v>`, `inlineStr` in `<t>`
                            let txt = if !inline_text.is_empty() {
                                inline_text.as_str()
                            } else {
                                value_text.as_str()
                            };
                            if looks_like_numeric_string(txt) {
                                text_number_cell_count += 1;
                                if findings.len() < 120 {
                                    findings.push(XrayFinding {
                                        code: "XRAY_TEXT_NUMBER".to_owned(),
                                        severity: Severity::Warning,
                                        location: format!("{ws_path}!{cell_ref}"),
                                        message: format!(
                                            "문자열 숫자('{txt}') 감지 — Excel SUM() 누락 위험."
                                        ),
                                    });
                                }
                            }
                        }
                    }
                    _ => {}
                },
                _ => {}
            }
        }
    }

    let risk_level = if hidden_sheet_count > 0 || external_link_count > 0 || formula_error_count > 0
    {
        "HIGH_RISK_AUDIT_ALERT"
    } else if hidden_row_count > 0 || formula_no_cache_count > 0 || text_number_cell_count > 0 {
        "MODERATE_REVIEW_NEEDED"
    } else {
        "CLEAN"
    };

    Ok(WorkbookXrayReport {
        format: XRAY_FORMAT.to_owned(),
        file_name: file_name.to_owned(),
        file_sha256,
        total_sheets,
        hidden_sheet_count,
        hidden_row_count,
        external_link_count,
        formula_error_count,
        formula_no_cache_count,
        text_number_cell_count,
        risk_level: risk_level.to_owned(),
        findings,
    })
}

// =========================================================================
// 1B. Long-Tail #12B: Event-Driven Word (`.docx`) Table Extractor (COS T1-10)
// =========================================================================

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractedDocxTable {
    pub table_index: usize,
    pub row_count: usize,
    pub col_count: usize,
    pub rows: Vec<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocxTableExtractReport {
    pub format: String,
    pub file_name: String,
    pub file_sha256: String,
    pub table_count: usize,
    pub total_rows: usize,
    pub tables: Vec<ExtractedDocxTable>,
}

/// Extract all top-level tables from a Word `.docx` document via namespace-aware XML events.
/// Fails closed if table/row/col budgets are exceeded (never silently drops BOQ rows — COS T1-10).
pub fn extract_docx_tables(
    docx_bytes: &[u8],
    file_name: &str,
) -> Result<DocxTableExtractReport, BoqError> {
    let file_sha256 = sha256_hex(docx_bytes);
    let mut archive = ZipArchive::new(Cursor::new(docx_bytes))
        .map_err(|e| BoqError::invalid(format!("유효한 DOCX 파일이 아닙니다: {e}")))?;
    if archive.len() > MAX_ZIP_ENTRIES {
        return Err(BoqError::invalid(format!(
            "DOCX_ZIP_ENTRY_LIMIT_EXCEEDED: {}",
            archive.len()
        )));
    }

    let mut doc_idx = None;
    for idx in 0..archive.len() {
        if let Ok(f) = archive.by_index(idx)
            && f.name().ok().as_deref() == Some("word/document.xml")
        {
            doc_idx = Some(idx);
            break;
        }
    }
    let Some(idx) = doc_idx else {
        return Err(BoqError::invalid(
            "DOCX 내부에 word/document.xml이 존재하지 않습니다",
        ));
    };
    let mut budget = MAX_XML_ENTRY_BYTES;
    let (_, data) = read_zip_entry_budgeted(&mut archive, idx, &mut budget)?;
    let xml = std::str::from_utf8(&data)
        .map_err(|_| BoqError::invalid("word/document.xml is not valid UTF-8"))?;

    let mut tables: Vec<ExtractedDocxTable> = Vec::new();
    let mut total_rows = 0usize;

    let mut tbl_depth = 0usize;
    let mut cur_rows: Vec<Vec<String>> = Vec::new();
    let mut cur_max_cols = 0usize;
    let mut in_tr = false;
    let mut cur_row: Vec<String> = Vec::new();
    let mut in_tc = false;
    let mut cur_paras: Vec<String> = Vec::new();
    let mut in_p = false;
    let mut cur_para = String::new();
    let mut in_t = false;

    for tok in tokenize_xml(xml)? {
        match tok {
            XmlToken::Start {
                local_name,
                self_closing,
                ..
            } => match local_name.as_str() {
                "tbl" if !self_closing => {
                    tbl_depth += 1;
                    if tbl_depth == 1 {
                        if tables.len() >= MAX_DOCX_TABLES {
                            return Err(BoqError::invalid(format!(
                                "DOCX_LIMIT_EXCEEDED: table count exceeds {MAX_DOCX_TABLES}"
                            )));
                        }
                        cur_rows.clear();
                        cur_max_cols = 0;
                    }
                }
                "tr" if tbl_depth == 1 && !self_closing => {
                    if cur_rows.len() >= MAX_DOCX_ROWS_PER_TABLE {
                        return Err(BoqError::invalid(format!(
                            "DOCX_LIMIT_EXCEEDED: table row count exceeds {MAX_DOCX_ROWS_PER_TABLE}"
                        )));
                    }
                    in_tr = true;
                    cur_row.clear();
                }
                "tc" if tbl_depth == 1 && in_tr && !self_closing => {
                    if cur_row.len() >= MAX_DOCX_COLS_PER_ROW {
                        return Err(BoqError::invalid(format!(
                            "DOCX_LIMIT_EXCEEDED: row column count exceeds {MAX_DOCX_COLS_PER_ROW}"
                        )));
                    }
                    in_tc = true;
                    cur_paras.clear();
                }
                "p" if tbl_depth == 1 && in_tc && !self_closing => {
                    in_p = true;
                    cur_para.clear();
                }
                "t" if tbl_depth == 1 && in_tc && !self_closing => {
                    in_t = true;
                }
                _ => {}
            },
            XmlToken::Text(t) if tbl_depth == 1 && in_tc && in_t => {
                cur_para.push_str(&t);
            }
            XmlToken::End { local_name } => match local_name.as_str() {
                "t" => in_t = false,
                "p" if tbl_depth == 1 && in_tc && in_p => {
                    in_p = false;
                    let trimmed = cur_para.trim();
                    if !trimmed.is_empty() {
                        cur_paras.push(trimmed.to_owned());
                    }
                    cur_para.clear();
                }
                "tc" if tbl_depth == 1 && in_tc => {
                    in_tc = false;
                    let trimmed = cur_para.trim();
                    if !trimmed.is_empty() {
                        cur_paras.push(trimmed.to_owned());
                        cur_para.clear();
                    }
                    cur_row.push(cur_paras.join(" "));
                }
                "tr" if tbl_depth == 1 && in_tr => {
                    in_tr = false;
                    if !cur_row.is_empty() {
                        cur_max_cols = cur_max_cols.max(cur_row.len());
                        cur_rows.push(std::mem::take(&mut cur_row));
                    }
                }
                "tbl" if tbl_depth > 0 => {
                    if tbl_depth == 1 {
                        let rc = cur_rows.len();
                        total_rows += rc;
                        tables.push(ExtractedDocxTable {
                            table_index: tables.len() + 1,
                            row_count: rc,
                            col_count: cur_max_cols,
                            rows: std::mem::take(&mut cur_rows),
                        });
                    }
                    tbl_depth -= 1;
                }
                _ => {}
            },
            _ => {}
        }
    }

    Ok(DocxTableExtractReport {
        format: DOCX_EXTRACT_FORMAT.to_owned(),
        file_name: file_name.to_owned(),
        file_sha256,
        table_count: tables.len(),
        total_rows,
        tables,
    })
}

// =========================================================================
// 2. Long-Tail #5: Seumter `0.01㎡` Area Rounding Parity (Per-Floor + Total, COS T1-11/T1-12)
// =========================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AreaRoundingMode {
    HalfUp,
    TruncateDown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AreaRoomInput {
    pub floor: String,
    pub room_name: String,
    /// Exact CAD/calculation area in ㎡ (e.g. `"24.1346"`).
    pub exact_area_m2: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AreaRoomParityRow {
    pub floor: String,
    pub room_name: String,
    pub exact_area_m2: String,
    pub rounded_area_m2: String,
    /// `rounded - exact` (positive means rounded UP, negative means rounded DOWN).
    pub rounding_delta_m2: String,
    pub suggested_adjustment_m2: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FloorAreaParitySummary {
    pub floor: String,
    pub room_count: usize,
    pub exact_sum_m2: String,
    pub target_rounded_total_m2: String,
    pub sum_of_rounded_rooms_m2: String,
    pub parity_gap_m2: String,
    pub is_exact_parity: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AreaParityReport {
    pub format: String,
    pub decimal_places: u32,
    pub rounding_mode: AreaRoundingMode,
    pub exact_sum_m2: String,
    /// `round(Σ exact_area_m2)` — target building total area.
    pub target_rounded_total_m2: String,
    /// `Σ round(room_area_m2)` — sum of individually displayed room areas.
    pub sum_of_rounded_rooms_m2: String,
    /// `sum_of_rounded_rooms_m2 - target_rounded_total_m2`.
    pub parity_gap_m2: String,
    /// `true` ONLY when BOTH building total AND every single floor achieve zero rounding gap (COS T1-11)!
    pub is_exact_parity: bool,
    pub floor_mismatch_count: usize,
    pub adjustment_policy_note: String,
    pub summary_notice: String,
    pub floor_summaries: Vec<FloorAreaParitySummary>,
    pub rows: Vec<AreaRoomParityRow>,
}

fn round_decimal_places(
    d: &Decimal,
    places: u32,
    mode: AreaRoundingMode,
) -> Result<Decimal, BoqError> {
    let r = match mode {
        AreaRoundingMode::HalfUp => Rounding::HalfUp,
        AreaRoundingMode::TruncateDown => Rounding::Down,
    };
    let exp = -i64::from(places);
    quantize_ctx()
        .quantize(d, exp, r)
        .map_err(|e| BoqError::invalid(format!("decimal quantize error: {e}")))
}

fn assign_floor_adjustments(
    indices: &[usize],
    gap_dec: &Decimal,
    step_str: &str,
    step_dec: &Decimal,
    parsed_rows: &mut [(AreaRoomParityRow, Decimal)],
) -> Result<(), BoqError> {
    if gap_dec.is_zero() {
        return Ok(());
    }
    let mut remaining_abs = gap_dec.abs();
    let need_subtract = !gap_dec.is_negative();
    let adj_label = if need_subtract {
        format!("-{step_str}")
    } else {
        format!("+{step_str}")
    };
    let mut order: Vec<usize> = indices.to_vec();
    order.sort_by(|&a, &b| {
        let da = &parsed_rows[a].1;
        let db = &parsed_rows[b].1;
        if need_subtract {
            db.cmp(da)
        } else {
            da.cmp(db)
        }
    });
    for idx in order {
        if remaining_abs < *step_dec {
            break;
        }
        parsed_rows[idx].0.suggested_adjustment_m2 = Some(adj_label.clone());
        let next_str = dec_sub(&decimal_to_canonical(&remaining_abs), step_str)?;
        remaining_abs = parse_decimal(&next_str)?;
    }
    Ok(())
}

/// Detect `0.01㎡` Seumter architectural overview area-table rounding drift BOTH per floor and
/// building-wide (never allowing opposite-sign floor drifts to cancel out — COS T1-11!).
pub fn check_area_rounding_parity(
    rooms: &[AreaRoomInput],
    decimal_places: u32,
    mode: AreaRoundingMode,
) -> Result<AreaParityReport, BoqError> {
    if rooms.is_empty() {
        return Err(BoqError::invalid("최소 1개 이상의 실 면적이 필요합니다"));
    }
    if decimal_places > 4 {
        return Err(BoqError::invalid("decimal_places는 0~4 범위만 지원합니다"));
    }

    let step_str = if decimal_places == 0 {
        "1".to_owned()
    } else {
        format!("0.{}1", "0".repeat((decimal_places - 1) as usize))
    };
    let step_dec = parse_decimal(&step_str)?;

    let mut exact_sum = "0".to_owned();
    let mut rounded_sum = "0".to_owned();
    let mut parsed_rows: Vec<(AreaRoomParityRow, Decimal)> = Vec::with_capacity(rooms.len());
    let mut floor_groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();

    for (idx, r) in rooms.iter().enumerate() {
        let floor_norm = r.floor.trim();
        let floor_label = if floor_norm.is_empty() {
            "(미지정층)".to_owned()
        } else {
            floor_norm.to_owned()
        };
        let exact_dec = parse_decimal(r.exact_area_m2.trim())?;
        if exact_dec.is_negative() {
            return Err(BoqError::invalid(format!(
                "실 '{}' 면적은 음수일 수 없습니다",
                r.room_name
            )));
        }
        let exact_canon = decimal_to_canonical(&exact_dec);
        let rounded_dec = round_decimal_places(&exact_dec, decimal_places, mode)?;
        let rounded_canon = decimal_to_canonical(&rounded_dec);
        let delta_str = dec_sub(&rounded_canon, &exact_canon)?;
        let delta_dec = parse_decimal(&delta_str)?;

        exact_sum = dec_add(&exact_sum, &exact_canon)?;
        rounded_sum = dec_add(&rounded_sum, &rounded_canon)?;
        floor_groups
            .entry(floor_label.clone())
            .or_default()
            .push(idx);
        parsed_rows.push((
            AreaRoomParityRow {
                floor: floor_label,
                room_name: r.room_name.clone(),
                exact_area_m2: exact_canon,
                rounded_area_m2: rounded_canon,
                rounding_delta_m2: delta_str,
                suggested_adjustment_m2: None,
            },
            delta_dec,
        ));
    }

    // Per-floor parity evaluation (COS T1-11)
    let mut floor_summaries = Vec::with_capacity(floor_groups.len());
    let mut floor_mismatch_count = 0usize;
    for (floor_name, indices) in &floor_groups {
        let mut f_exact = "0".to_owned();
        let mut f_rounded = "0".to_owned();
        for &i in indices {
            f_exact = dec_add(&f_exact, &parsed_rows[i].0.exact_area_m2)?;
            f_rounded = dec_add(&f_rounded, &parsed_rows[i].0.rounded_area_m2)?;
        }
        let f_exact_dec = parse_decimal(&f_exact)?;
        let f_target =
            decimal_to_canonical(&round_decimal_places(&f_exact_dec, decimal_places, mode)?);
        let f_gap = dec_sub(&f_rounded, &f_target)?;
        let f_gap_dec = parse_decimal(&f_gap)?;
        let f_ok = f_gap_dec.is_zero();
        if !f_ok {
            floor_mismatch_count += 1;
            assign_floor_adjustments(indices, &f_gap_dec, &step_str, &step_dec, &mut parsed_rows)?;
        }
        floor_summaries.push(FloorAreaParitySummary {
            floor: floor_name.clone(),
            room_count: indices.len(),
            exact_sum_m2: f_exact,
            target_rounded_total_m2: f_target,
            sum_of_rounded_rooms_m2: f_rounded,
            parity_gap_m2: f_gap,
            is_exact_parity: f_ok,
        });
    }

    let exact_sum_dec = parse_decimal(&exact_sum)?;
    let target_rounded_total_m2 =
        decimal_to_canonical(&round_decimal_places(&exact_sum_dec, decimal_places, mode)?);
    let parity_gap_m2 = dec_sub(&rounded_sum, &target_rounded_total_m2)?;
    let total_gap_dec = parse_decimal(&parity_gap_m2)?;
    let is_exact_parity = total_gap_dec.is_zero() && floor_mismatch_count == 0;

    let adjustment_policy_note = match mode {
        AreaRoundingMode::HalfUp => {
            "추천 보정값은 합계 일치를 위한 표시 끝수 조정 제안이며 원본 CAD 면적을 변경하지 않습니다."
                .to_owned()
        }
        AreaRoundingMode::TruncateDown => {
            "주의(TRUNCATE_DOWN): 순수 절사 규칙과 합계 맞춤용 +0.01㎡ 조정은 별개 정책입니다. 조정 적용 시 개별 실 표기가 순수 절사값보다 0.01㎡ 커질 수 있으므로 건축사 검토 후 선택하세요."
                .to_owned()
        }
    };

    let summary_notice = if is_exact_parity {
        format!(
            "세움터 면적표 층별·연면적 끝수 패리티 완전 일치: 전체 {rounded_sum}㎡ == 목표 {target_rounded_total_m2}㎡ ({}개 층 모두 일치).",
            floor_summaries.len()
        )
    } else {
        format!(
            "세움터 끝수 경고! 불일치 층 {floor_mismatch_count}개 · 전체 합계 괴리 {parity_gap_m2}㎡ (실별합 {rounded_sum}㎡ vs 목표 {target_rounded_total_m2}㎡)."
        )
    };

    Ok(AreaParityReport {
        format: AREA_PARITY_FORMAT.to_owned(),
        decimal_places,
        rounding_mode: mode,
        exact_sum_m2: exact_sum,
        target_rounded_total_m2,
        sum_of_rounded_rooms_m2: rounded_sum,
        parity_gap_m2,
        is_exact_parity,
        floor_mismatch_count,
        adjustment_policy_note,
        summary_notice,
        floor_summaries,
        rows: parsed_rows.into_iter().map(|(r, _)| r).collect(),
    })
}

// =========================================================================
// 3. Long-Tail #4: Long-Term Continuing Contract Phased BOQ Conservation (COS T1-13..T1-17)
// =========================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PhaseRowStatus {
    ExactConserved,
    RemainingBalance,
    OverAllocated,
    OrphanPhaseItem,
    UnitMismatch,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhasedConservationRow {
    pub path: String,
    pub name: String,
    pub spec: String,
    pub unit: String,
    pub total_contract_qty: String,
    pub sum_phases_qty: String,
    pub remaining_qty: String,
    pub total_contract_amount: String,
    pub sum_phases_amount: String,
    pub remaining_amount: String,
    pub per_phase_qty: Vec<(String, String)>,
    pub status: PhaseRowStatus,
    /// Informational only: amount differs despite conserved or not-overallocated quantity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount_drift_info: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhasedConservationReport {
    pub format: String,
    pub total_contract_file: String,
    pub phase_labels: Vec<String>,
    pub total_contract_amount: String,
    pub sum_phases_amount: String,
    pub remaining_amount: String,
    pub over_allocated_count: usize,
    pub orphan_item_count: usize,
    pub unit_mismatch_count: usize,
    pub conserved_ok: bool,
    pub rows: Vec<PhasedConservationRow>,
}

fn validate_conservation_input(label: &str, rep: &HealthCheckReport) -> Result<(), BoqError> {
    if rep.status != "PARSED" {
        return Err(BoqError::invalid(format!(
            "PHASED_INPUT_UNPARSED: '{label}' ({}) 상태가 PARSED가 아닙니다 ({})",
            rep.file_name, rep.status
        )));
    }
    if rep.items.is_empty() {
        return Err(BoqError::invalid(format!(
            "PHASED_INPUT_EMPTY: '{label}' ({}) 품목이 비어 있습니다",
            rep.file_name
        )));
    }
    if rep.summary.error_count > 0 {
        return Err(BoqError::invalid(format!(
            "PHASED_INPUT_HAS_ERRORS: '{label}' ({})에 산식·구조 오류 {}건이 있어 보존 검사를 중단했습니다",
            rep.file_name, rep.summary.error_count
        )));
    }
    Ok(())
}

/// Verify multi-phase conservation (`Σ(phase_i) + remaining == total_contract`) across a Korean
/// 장기계속공사 total BOQ and `N` phase BOQ spreadsheets (hardened against COS T1-13..T1-17).
pub fn verify_phased_boq_conservation(
    total_health: &HealthCheckReport,
    phases: &[(String, HealthCheckReport)],
) -> Result<PhasedConservationReport, BoqError> {
    if phases.is_empty() {
        return Err(BoqError::invalid(
            "최소 1개 이상의 차수 내역서가 필요합니다",
        ));
    }
    validate_conservation_input("총차", total_health)?;

    // COS T1-17: reject duplicate phase labels or reused file digests
    let mut seen_labels = BTreeSet::new();
    let mut seen_digests = BTreeSet::new();
    if !total_health.file_sha256.is_empty() {
        seen_digests.insert(total_health.file_sha256.clone());
    }
    for (label, rep) in phases {
        let lbl = label.trim();
        if lbl.is_empty() {
            return Err(BoqError::invalid("차수 명칭이 비어 있습니다"));
        }
        if !seen_labels.insert(lbl.to_owned()) {
            return Err(BoqError::invalid(format!(
                "DUPLICATE_PHASE_LABEL: 중복 차수 명칭('{lbl}')이 입력되었습니다"
            )));
        }
        validate_conservation_input(lbl, rep)?;
        if !rep.file_sha256.is_empty() && !seen_digests.insert(rep.file_sha256.clone()) {
            return Err(BoqError::invalid(format!(
                "DUPLICATE_PHASE_FILE: '{lbl}' ({}) 파일이 총차 또는 타 차수와 동일한 SHA-256입니다",
                rep.file_name
            )));
        }
    }

    // COS T1-14: include trade hierarchy (`path`) in key so different trades/floors never merge!
    type ItemKey = (String, String, String);
    struct TotalAccum {
        path: String,
        name: String,
        spec: String,
        unit: String,
        qty: String,
        amt: String,
    }

    let mut total_map: BTreeMap<ItemKey, TotalAccum> = BTreeMap::new();
    let mut total_contract_amount = "0".to_owned();
    for item in &total_health.items {
        let path_str = item.path.join(" / ");
        let key = (
            norm_key(&path_str),
            norm_key(&item.name),
            norm_key(&item.spec),
        );
        let qty_str = item.quantity.trim();
        if qty_str.is_empty() {
            return Err(BoqError::invalid(format!(
                "MISSING_QUANTITY: 총차 품목 '{}' 수량이 비어 있습니다",
                item.name
            )));
        }
        let qty_dec = parse_decimal(qty_str)?;
        let Some(amt_str) = item
            .recomputed_total
            .as_deref()
            .or(item.declared_total.as_deref())
        else {
            return Err(BoqError::invalid(format!(
                "MISSING_AMOUNT: 총차 품목 '{}' 금액이 비어 있습니다",
                item.name
            )));
        };
        let amt_dec = parse_decimal(amt_str)?;
        if qty_dec.is_negative() || amt_dec.is_negative() {
            return Err(BoqError::invalid(format!(
                "NEGATIVE_TOTAL_CONTRACT_ITEM: 총차 품목 '{}'에 음수 수량/금액이 포함되어 있습니다",
                item.name
            )));
        }
        total_contract_amount = dec_add(&total_contract_amount, amt_str)?;
        if let Some(existing) = total_map.get_mut(&key) {
            // COS T1-13: refuse merging rows with conflicting units!
            if norm_unit_compat(&existing.unit) != norm_unit_compat(&item.unit) {
                return Err(BoqError::invalid(format!(
                    "INTRA_TOTAL_UNIT_CONFLICT: 총차 동일 품목 '{}'에 서로 다른 단위('{}' vs '{}')가 혼재합니다",
                    item.name, existing.unit, item.unit
                )));
            }
            existing.qty = dec_add(&existing.qty, qty_str)?;
            existing.amt = dec_add(&existing.amt, amt_str)?;
        } else {
            total_map.insert(
                key,
                TotalAccum {
                    path: path_str,
                    name: item.name.clone(),
                    spec: item.spec.clone(),
                    unit: item.unit.clone(),
                    qty: qty_str.to_owned(),
                    amt: amt_str.to_owned(),
                },
            );
        }
    }

    struct PhaseAccum {
        path: String,
        name: String,
        spec: String,
        unit: String,
        qty: String,
        amt: String,
        per_phase: Vec<(String, String)>,
        unit_bad: bool,
    }
    let mut phase_accum: BTreeMap<ItemKey, PhaseAccum> = BTreeMap::new();
    let mut sum_phases_amount = "0".to_owned();
    let mut phase_labels = Vec::with_capacity(phases.len());

    for (label, rep) in phases {
        phase_labels.push(label.clone());
        let mut this_phase: BTreeMap<ItemKey, TotalAccum> = BTreeMap::new();
        for item in &rep.items {
            let path_str = item.path.join(" / ");
            let key = (
                norm_key(&path_str),
                norm_key(&item.name),
                norm_key(&item.spec),
            );
            let qty_str = item.quantity.trim();
            if qty_str.is_empty() {
                return Err(BoqError::invalid(format!(
                    "MISSING_QUANTITY: '{label}' 품목 '{}' 수량이 비어 있습니다",
                    item.name
                )));
            }
            let qty_dec = parse_decimal(qty_str)?;
            let Some(amt_str) = item
                .recomputed_total
                .as_deref()
                .or(item.declared_total.as_deref())
            else {
                return Err(BoqError::invalid(format!(
                    "MISSING_AMOUNT: '{label}' 품목 '{}' 금액이 비어 있습니다",
                    item.name
                )));
            };
            let amt_dec = parse_decimal(amt_str)?;
            // COS T1-15: disallow negative phase quantities/amounts hiding prior over-allocation!
            if qty_dec.is_negative() || amt_dec.is_negative() {
                return Err(BoqError::invalid(format!(
                    "NEGATIVE_PHASE_ALLOCATION: '{label}' 품목 '{}'에 음수 수량/금액이 포함되어 있습니다(감액 변경은 별도 변경계약 절차 필요)",
                    item.name
                )));
            }
            sum_phases_amount = dec_add(&sum_phases_amount, amt_str)?;
            if let Some(existing) = this_phase.get_mut(&key) {
                if norm_unit_compat(&existing.unit) != norm_unit_compat(&item.unit) {
                    return Err(BoqError::invalid(format!(
                        "INTRA_PHASE_UNIT_CONFLICT: '{label}' 동일 품목 '{}'에 서로 다른 단위('{}' vs '{}')가 혼재합니다",
                        item.name, existing.unit, item.unit
                    )));
                }
                existing.qty = dec_add(&existing.qty, qty_str)?;
                existing.amt = dec_add(&existing.amt, amt_str)?;
            } else {
                this_phase.insert(
                    key,
                    TotalAccum {
                        path: path_str,
                        name: item.name.clone(),
                        spec: item.spec.clone(),
                        unit: item.unit.clone(),
                        qty: qty_str.to_owned(),
                        amt: amt_str.to_owned(),
                    },
                );
            }
        }
        for (key, row) in this_phase {
            let acc = phase_accum.entry(key).or_insert_with(|| PhaseAccum {
                path: row.path,
                name: row.name,
                spec: row.spec,
                unit: row.unit.clone(),
                qty: "0".to_owned(),
                amt: "0".to_owned(),
                per_phase: Vec::new(),
                unit_bad: false,
            });
            if norm_unit_compat(&acc.unit) != norm_unit_compat(&row.unit) {
                acc.unit_bad = true;
            }
            acc.qty = dec_add(&acc.qty, &row.qty)?;
            acc.amt = dec_add(&acc.amt, &row.amt)?;
            acc.per_phase.push((label.clone(), row.qty));
        }
    }

    let mut rows = Vec::new();
    let mut over_allocated_count = 0usize;
    let mut orphan_item_count = 0usize;
    let mut unit_mismatch_count = 0usize;

    for (key, tot) in &total_map {
        let (ph_qty, ph_amt, per_phase, unit_bad) = match phase_accum.remove(key) {
            Some(acc) => (
                acc.qty,
                acc.amt,
                acc.per_phase,
                acc.unit_bad || norm_unit_compat(&tot.unit) != norm_unit_compat(&acc.unit),
            ),
            None => ("0".to_owned(), "0".to_owned(), Vec::new(), false),
        };
        let rem_qty = dec_sub(&tot.qty, &ph_qty)?;
        let rem_amt = dec_sub(&tot.amt, &ph_amt)?;
        let rem_qty_dec = parse_decimal(&rem_qty)?;
        let rem_amt_dec = parse_decimal(&rem_amt)?;

        let status = if unit_bad {
            unit_mismatch_count += 1;
            PhaseRowStatus::UnitMismatch
        } else if rem_qty_dec.is_negative() {
            over_allocated_count += 1;
            PhaseRowStatus::OverAllocated
        } else if rem_qty_dec.is_zero() {
            PhaseRowStatus::ExactConserved
        } else {
            PhaseRowStatus::RemainingBalance
        };
        let amount_drift_info = (!unit_bad
            && !rem_qty_dec.is_negative()
            && ((rem_qty_dec.is_zero() && !rem_amt_dec.is_zero()) || rem_amt_dec.is_negative()))
        .then(|| "AMOUNT_DRIFT_INFO".to_owned());

        rows.push(PhasedConservationRow {
            path: tot.path.clone(),
            name: tot.name.clone(),
            spec: tot.spec.clone(),
            unit: tot.unit.clone(),
            total_contract_qty: tot.qty.clone(),
            sum_phases_qty: ph_qty,
            remaining_qty: rem_qty,
            total_contract_amount: tot.amt.clone(),
            sum_phases_amount: ph_amt,
            remaining_amount: rem_amt,
            per_phase_qty: per_phase,
            status,
            amount_drift_info,
        });
    }

    for (_, acc) in phase_accum {
        orphan_item_count += 1;
        rows.push(PhasedConservationRow {
            path: acc.path,
            name: acc.name,
            spec: acc.spec,
            unit: acc.unit,
            total_contract_qty: "0".to_owned(),
            sum_phases_qty: acc.qty.clone(),
            remaining_qty: dec_sub("0", &acc.qty)?,
            total_contract_amount: "0".to_owned(),
            sum_phases_amount: acc.amt.clone(),
            remaining_amount: dec_sub("0", &acc.amt)?,
            per_phase_qty: acc.per_phase,
            status: PhaseRowStatus::OrphanPhaseItem,
            amount_drift_info: None,
        });
    }

    let remaining_amount = dec_sub(&total_contract_amount, &sum_phases_amount)?;
    let conserved_ok =
        over_allocated_count == 0 && orphan_item_count == 0 && unit_mismatch_count == 0;

    Ok(PhasedConservationReport {
        format: PHASED_CONSERVATION_FORMAT.to_owned(),
        total_contract_file: total_health.file_name.clone(),
        phase_labels,
        total_contract_amount,
        sum_phases_amount,
        remaining_amount,
        over_allocated_count,
        orphan_item_count,
        unit_mismatch_count,
        conserved_ok,
        rows,
    })
}

/// Convenience helper: inspect raw `.xlsx` bytes for total + phases and run conservation check.
pub fn verify_phased_xlsx_conservation(
    total_xlsx: (&[u8], &str),
    phase_xlsx: &[(&str, &[u8], &str)],
) -> Result<PhasedConservationReport, BoqError> {
    let total_health = inspect_xlsx_health(total_xlsx.0, total_xlsx.1, None)?;
    let mut parsed_phases = Vec::with_capacity(phase_xlsx.len());
    for &(label, bytes, fname) in phase_xlsx {
        let h = inspect_xlsx_health(bytes, fname, None)?;
        parsed_phases.push((label.to_owned(), h));
    }
    verify_phased_boq_conservation(&total_health, &parsed_phases)
}
