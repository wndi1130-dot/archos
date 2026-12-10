//! ArchOS Long-Tail Hyeja #6 (Drawing Register 3-Way Audit) & #8 (SVG↔BOQ Opening Reconciliation).
//!
//! Pure Sans-IO, zero-unsafe, deterministic 60-digit Decimal reconciliation engines:
//! - **Hyeja #6 (`audit_drawing_register`)**: Cross-checks Drawing Register (`도면목록`) vs
//!   delivered filenames (`파일명`) vs title blocks (`표제란`) for missing sheets, orphan files,
//!   duplicate numbers, revision drift, and issue-date drift.
//! - **Hyeja #8 (`reconcile_opening_schedule`)**: Cross-checks architectural opening tags
//!   (`WD`/`AD`/`SD`/`FD`/`AW`/etc., directly accepting `arch_reality::ParsedBlueprintSvg::opening_tag_counts`)
//!   against BOQ items (`BoqItemView`) using 60-digit exact Decimal arithmetic while guarding
//!   against rebar grade false positives (`SD400`/`SD500`/`SD600`) and non-count units (`㎡`/`식`).

use crate::BoqError;
use arch_schema::{
    BoqItemView, OFFICIAL_NOTICE, dec_add, dec_sub, decimal_to_canonical, parse_decimal,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const DRAWING_REGISTER_FORMAT: &str = "archos-hyeja-drawing-register-1";
pub const OPENING_RECONCILE_FORMAT: &str = "archos-hyeja-opening-reconcile-1";
pub const MAX_DRAWING_ENTRIES: usize = 10_000;
pub const MAX_OPENING_ITEMS: usize = 50_000;

// =========================================================================
// Hyeja #6 — Drawing Register ↔ Filename ↔ Title Block 3-Way Audit
// =========================================================================

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DrawingRegisterRow {
    pub sheet_no: String,
    pub title: String,
    pub revision: String,
    #[serde(default)]
    pub issue_date: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DrawingFileEntry {
    pub file_name: String,
    #[serde(default)]
    pub parsed_sheet_no: Option<String>,
    #[serde(default)]
    pub parsed_revision: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TitleBlockEntry {
    pub sheet_no: String,
    pub title: String,
    pub revision: String,
    #[serde(default)]
    pub issue_date: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DrawingRegisterAuditInput {
    pub register_rows: Vec<DrawingRegisterRow>,
    pub files: Vec<DrawingFileEntry>,
    #[serde(default)]
    pub title_blocks: Vec<TitleBlockEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DrawingAuditFinding {
    pub severity: String,
    pub code: String,
    pub sheet_no_norm: Option<String>,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DrawingRegisterAuditReport {
    pub format: String,
    pub register_count: usize,
    pub file_count: usize,
    pub title_block_count: usize,
    pub matched_clean_count: usize,
    pub error_count: usize,
    pub warn_count: usize,
    pub all_consistent: bool,
    pub findings: Vec<DrawingAuditFinding>,
    pub official_notice: String,
}

/// Normalize a drawing sheet number for deterministic cross-matching:
/// Preserves Unicode letters (e.g. `"건축-101"` != `"구조-101"`), unifies discipline-to-number
/// separators (`"A-103"`, `"A103"`, `"a_103"` -> `"A-103"`, `"건축101"` -> `"건축-101"`), and
/// preserves digit-to-digit sub-sheet hyphens (`"A-103-1"` != `"A-10-31"`).
#[must_use]
pub fn normalize_sheet_no(raw: &str) -> String {
    let trimmed = raw.trim().to_ascii_uppercase();
    let mut parts: Vec<String> = Vec::new();
    let mut cur = String::new();
    for ch in trimmed.chars() {
        if ch.is_alphanumeric() {
            cur.push(ch);
        } else if matches!(ch, '-' | '_' | ' ' | '.' | '/') && !cur.is_empty() {
            parts.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        parts.push(cur);
    }
    if parts.is_empty() {
        return String::new();
    }
    // Split a glued leading discipline+digits token like "A103" -> ["A", "103"] or
    // "건축101" -> ["건축", "101"] while keeping "A-103-1" != "A-10-31" (Fable P2-09).
    if parts[0].chars().any(char::is_alphabetic) && parts[0].chars().any(|c| c.is_ascii_digit()) {
        let first = parts.remove(0);
        let alpha_byte_end: usize = first
            .chars()
            .take_while(|c| c.is_alphabetic())
            .map(char::len_utf8)
            .sum();
        if alpha_byte_end > 0
            && alpha_byte_end < first.len()
            && first[alpha_byte_end..]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_digit())
        {
            let (alpha, rest) = first.split_at(alpha_byte_end);
            parts.insert(0, rest.to_owned());
            parts.insert(0, alpha.to_owned());
        } else {
            parts.insert(0, first);
        }
    }
    parts.join("-")
}

/// Normalize a revision identifier for deterministic comparison:
/// `"Rev.01"`, `"REV 1"`, `"R01"`, `"r-1"`, `"01"` -> `"1"`; `"Rev.B"`, `"R-b"` -> `"B"`.
#[must_use]
pub fn normalize_revision(raw: &str) -> String {
    let up: String = raw.trim().to_ascii_uppercase();
    let mut s = up.as_str();
    if let Some(rest) = s.strip_prefix("REVISION") {
        s = rest;
    } else if let Some(rest) = s.strip_prefix("REV") {
        s = rest;
    } else if let Some(rest) = s.strip_prefix('R')
        && rest
            .trim_start_matches(['.', '-', '_', ' '])
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric())
    {
        s = rest;
    }
    let cleaned: String = s
        .trim_start_matches(['.', '-', '_', ' '])
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    if !cleaned.is_empty() && cleaned.bytes().all(|b| b.is_ascii_digit()) {
        let stripped = cleaned.trim_start_matches('0');
        if stripped.is_empty() {
            "0".to_owned()
        } else {
            stripped.to_owned()
        }
    } else {
        cleaned
    }
}

fn strip_known_drawing_ext(name: &str) -> &str {
    let lower = name.to_ascii_lowercase();
    for ext in [
        ".pdf", ".dwg", ".dxf", ".svg", ".png", ".jpg", ".jpeg", ".tif", ".tiff", ".plt",
    ] {
        if lower.ends_with(ext) {
            return &name[..name.len() - ext.len()];
        }
    }
    name
}

fn is_sheet_token(tok: &str) -> bool {
    let char_len = tok.chars().count();
    if !(2..=16).contains(&char_len) {
        return false;
    }
    let mut alpha_chars = 0usize;
    let mut byte_idx = 0usize;
    for ch in tok.chars() {
        if ch.is_alphabetic() {
            alpha_chars += 1;
            byte_idx += ch.len_utf8();
        } else {
            break;
        }
    }
    if alpha_chars == 0 || alpha_chars > 3 {
        return false;
    }
    // Reject obvious revision markers like REV1 / R01 / R2 as sheet numbers
    let prefix = &tok[..byte_idx];
    if prefix.eq_ignore_ascii_case("REV") || prefix.eq_ignore_ascii_case("R") {
        return false;
    }
    let rest = &tok[byte_idx..];
    let bytes = rest.as_bytes();
    let mut i = 0usize;
    if i < bytes.len() && matches!(bytes[i], b'-' | b'_') {
        i += 1;
    }
    let digit_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    let digits = i.saturating_sub(digit_start);
    if !(2..=4).contains(&digits) {
        return false;
    }
    if i == bytes.len() {
        return true;
    }
    // Optional sub-sheet suffix like -1 or A (e.g. A-103A, A-103-1)
    let tail = &rest[i..];
    if let Some(sub) = tail.strip_prefix('-') {
        !sub.is_empty() && sub.len() <= 3 && sub.bytes().all(|b| b.is_ascii_alphanumeric())
    } else {
        tail.len() == 1 && tail.bytes().all(|b| b.is_ascii_alphabetic())
    }
}

fn parse_rev_token(tok: &str) -> Option<String> {
    let up = tok.to_ascii_uppercase();
    if let Some(rest) = up
        .strip_prefix("REV.")
        .or_else(|| up.strip_prefix("REV-"))
        .or_else(|| up.strip_prefix("REV_"))
        .or_else(|| up.strip_prefix("REV"))
        && !rest.is_empty()
        && rest.len() <= 6
        && rest.bytes().all(|b| b.is_ascii_alphanumeric())
    {
        return Some(rest.to_owned());
    }
    if let Some(rest) = up.strip_prefix('R')
        && !rest.is_empty()
        && rest.len() <= 3
        && rest.bytes().all(|b| b.is_ascii_digit())
    {
        return Some(rest.to_owned());
    }
    None
}

/// Deterministically extract `(sheet_no, revision)` from a CAD/PDF filename such as
/// `"A-103_3F_평면도_Rev.B.pdf"` or `"S201-구조평면도-R02.dwg"`.
#[must_use]
pub fn extract_sheet_and_rev_from_filename(file_name: &str) -> (Option<String>, Option<String>) {
    let base = file_name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(file_name)
        .trim();
    let stem = strip_known_drawing_ext(base);
    let tokens: Vec<&str> = stem
        .split(['_', ' ', '(', ')', '[', ']'])
        .filter(|t| !t.is_empty())
        .collect();

    let mut sheet: Option<String> = None;
    let mut rev: Option<String> = None;

    for (idx, tok) in tokens.iter().enumerate() {
        if rev.is_none() {
            if let Some(r) = parse_rev_token(tok) {
                rev = Some(r);
                continue;
            }
            if tok.eq_ignore_ascii_case("REV")
                && let Some(next) = tokens.get(idx + 1)
                && !next.is_empty()
                && next.len() <= 6
                && next.bytes().all(|b| b.is_ascii_alphanumeric())
            {
                rev = Some((*next).to_owned());
                continue;
            }
        }
        if sheet.is_none() && is_sheet_token(tok) {
            sheet = Some((*tok).to_owned());
            continue;
        }
        // Handle underscore/space-separated sheet tokens like "A_103.pdf" or "A_103_123_평면도.pdf" (COS P2-03).
        if sheet.is_none()
            && !tok.contains('-')
            && (1..=3).contains(&tok.chars().count())
            && tok.chars().all(char::is_alphabetic)
            && !tok.eq_ignore_ascii_case("REV")
            && !tok.eq_ignore_ascii_case("R")
            && let Some(next) = tokens.get(idx + 1)
            && next.bytes().next().is_some_and(|b| b.is_ascii_digit())
        {
            let cand3 = if let Some(next2) = tokens.get(idx + 2)
                && !next2.is_empty()
                && next2.len() <= 3
                && next2.bytes().all(|b| b.is_ascii_digit())
            {
                let c = format!("{tok}-{next}-{next2}");
                is_sheet_token(&c).then_some(c)
            } else {
                None
            };
            if let Some(c3) = cand3 {
                sheet = Some(c3);
                continue;
            }
            let cand2 = format!("{tok}-{next}");
            if is_sheet_token(&cand2) {
                sheet = Some(cand2);
                continue;
            }
        }
        // Handle hyphen-joined filenames like "A-103-1-평면도", "A-103-123-평면도", or "A-103-3F-Rev.B" (Fable P2-09 + COS P2-02).
        if tok.contains('-') {
            let parts: Vec<&str> = tok.split('-').filter(|p| !p.is_empty()).collect();
            if sheet.is_none() && parts.len() >= 2 {
                let cand3 = if parts.len() >= 3
                    && !parts[2].is_empty()
                    && parts[2].len() <= 3
                    && parts[2].bytes().all(|b| b.is_ascii_digit())
                {
                    let c = format!("{}-{}-{}", parts[0], parts[1], parts[2]);
                    is_sheet_token(&c).then_some(c)
                } else {
                    None
                };
                if let Some(c3) = cand3 {
                    sheet = Some(c3);
                } else {
                    let candidate = format!("{}-{}", parts[0], parts[1]);
                    if is_sheet_token(&candidate) {
                        sheet = Some(candidate);
                    } else if is_sheet_token(parts[0]) {
                        sheet = Some(parts[0].to_owned());
                    }
                }
            }
            if rev.is_none() {
                for (p_idx, p) in parts.iter().enumerate() {
                    if let Some(r) = parse_rev_token(p) {
                        rev = Some(r);
                        break;
                    }
                    if p.eq_ignore_ascii_case("REV")
                        && let Some(next) = parts.get(p_idx + 1)
                        && !next.is_empty()
                        && next.len() <= 6
                        && next.bytes().all(|b| b.is_ascii_alphanumeric())
                    {
                        rev = Some((*next).to_owned());
                        break;
                    }
                }
            }
        }
    }

    (sheet, rev)
}

/// Cross-audit Drawing Register (`도면목록`) vs delivered files (`파일명`) vs title blocks (`표제란`).
pub fn audit_drawing_register(
    input: &DrawingRegisterAuditInput,
) -> Result<DrawingRegisterAuditReport, BoqError> {
    if input.register_rows.len() > MAX_DRAWING_ENTRIES
        || input.files.len() > MAX_DRAWING_ENTRIES
        || input.title_blocks.len() > MAX_DRAWING_ENTRIES
    {
        return Err(BoqError::Invalid(format!(
            "DRAWING_REGISTER_CAP_EXCEEDED: max {MAX_DRAWING_ENTRIES} entries per list"
        )));
    }

    let mut findings: Vec<DrawingAuditFinding> = Vec::new();
    let mut reg_map: BTreeMap<String, &DrawingRegisterRow> = BTreeMap::new();
    let mut dup_reg: BTreeSet<String> = BTreeSet::new();

    for row in &input.register_rows {
        let norm = normalize_sheet_no(&row.sheet_no);
        if norm.is_empty() {
            return Err(BoqError::Invalid(
                "register row has empty sheet_no".to_owned(),
            ));
        }
        if reg_map.insert(norm.clone(), row).is_some() && dup_reg.insert(norm.clone()) {
            findings.push(DrawingAuditFinding {
                severity: "ERROR".to_owned(),
                code: "DUPLICATE_SHEET_IN_REGISTER".to_owned(),
                sheet_no_norm: Some(norm),
                detail: format!(
                    "도면목록에 도면번호 '{}'가 중복 등재되었습니다.",
                    row.sheet_no
                ),
            });
        }
    }

    let mut file_map: BTreeMap<String, Vec<(&DrawingFileEntry, Option<String>)>> = BTreeMap::new();
    for f in &input.files {
        if f.file_name.trim().is_empty() {
            return Err(BoqError::Invalid(
                "file entry has empty file_name".to_owned(),
            ));
        }
        let (auto_sheet, auto_rev) = extract_sheet_and_rev_from_filename(&f.file_name);
        let sheet_opt = f
            .parsed_sheet_no
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(normalize_sheet_no)
            .or_else(|| auto_sheet.as_deref().map(normalize_sheet_no))
            .filter(|s| !s.is_empty());
        let rev_opt = f
            .parsed_revision
            .as_deref()
            .filter(|r| !r.trim().is_empty())
            .map(normalize_revision)
            .or_else(|| auto_rev.as_deref().map(normalize_revision))
            .filter(|r| !r.is_empty());

        let Some(sheet_norm) = sheet_opt else {
            findings.push(DrawingAuditFinding {
                severity: "WARN".to_owned(),
                code: "UNPARSEABLE_FILE_SHEET_NO".to_owned(),
                sheet_no_norm: None,
                detail: format!(
                    "파일 '{}'에서 도면번호를 자동 식별하지 못했습니다(수동 확인 필요).",
                    f.file_name
                ),
            });
            continue;
        };
        file_map.entry(sheet_norm).or_default().push((f, rev_opt));
    }

    for (sheet_norm, list) in &file_map {
        if list.len() > 1 {
            let names: Vec<&str> = list.iter().map(|(e, _)| e.file_name.as_str()).collect();
            findings.push(DrawingAuditFinding {
                severity: "ERROR".to_owned(),
                code: "DUPLICATE_FILE_FOR_SHEET".to_owned(),
                sheet_no_norm: Some(sheet_norm.clone()),
                detail: format!(
                    "도면번호 '{}'에 파일 {}건이 중복 존재합니다: {}",
                    sheet_norm,
                    list.len(),
                    names.join(", ")
                ),
            });
        }
        if !reg_map.contains_key(sheet_norm) {
            let names: Vec<&str> = list.iter().map(|(e, _)| e.file_name.as_str()).collect();
            findings.push(DrawingAuditFinding {
                severity: "WARN".to_owned(),
                code: "ORPHAN_FILE_NOT_IN_REGISTER".to_owned(),
                sheet_no_norm: Some(sheet_norm.clone()),
                detail: format!(
                    "도면목록에 미등재된 고아 파일이 존재합니다: {}",
                    names.join(", ")
                ),
            });
        }
    }

    let mut tb_map: BTreeMap<String, &TitleBlockEntry> = BTreeMap::new();
    let mut dup_tb: BTreeSet<String> = BTreeSet::new();
    for tb in &input.title_blocks {
        let norm = normalize_sheet_no(&tb.sheet_no);
        if norm.is_empty() {
            return Err(BoqError::Invalid(
                "title block entry has empty sheet_no".to_owned(),
            ));
        }
        if tb_map.insert(norm.clone(), tb).is_some() && dup_tb.insert(norm.clone()) {
            findings.push(DrawingAuditFinding {
                severity: "ERROR".to_owned(),
                code: "DUPLICATE_TITLEBLOCK_FOR_SHEET".to_owned(),
                sheet_no_norm: Some(norm),
                detail: format!("표제란 목록에 도면번호 '{}'가 중복되었습니다.", tb.sheet_no),
            });
        }
    }

    let has_title_blocks = !input.title_blocks.is_empty();
    let mut matched_clean_count = 0usize;

    for (sheet_norm, reg) in &reg_map {
        let reg_rev = normalize_revision(&reg.revision);
        let mut sheet_has_issue = dup_reg.contains(sheet_norm);

        match file_map.get(sheet_norm) {
            None => {
                sheet_has_issue = true;
                findings.push(DrawingAuditFinding {
                    severity: "ERROR".to_owned(),
                    code: "MISSING_FILE_FOR_REGISTERED_SHEET".to_owned(),
                    sheet_no_norm: Some(sheet_norm.clone()),
                    detail: format!(
                        "도면목록 등재 도면 '{}'({})의 성과물 파일이 누락되었습니다.",
                        reg.sheet_no, reg.title
                    ),
                });
            }
            Some(files_for_sheet) => {
                if files_for_sheet.len() > 1 {
                    sheet_has_issue = true;
                }
                for (f_entry, f_rev_opt) in files_for_sheet {
                    if let Some(f_rev) = f_rev_opt
                        && !reg_rev.is_empty()
                        && f_rev != &reg_rev
                    {
                        sheet_has_issue = true;
                        findings.push(DrawingAuditFinding {
                            severity: "ERROR".to_owned(),
                            code: "REVISION_MISMATCH_FILE".to_owned(),
                            sheet_no_norm: Some(sheet_norm.clone()),
                            detail: format!(
                                "도면 '{}' 리비전 불일치: 도면목록 '{}' vs 파일 '{}' (추출 '{}').",
                                reg.sheet_no, reg.revision, f_entry.file_name, f_rev
                            ),
                        });
                    }
                }
            }
        }

        if has_title_blocks {
            match tb_map.get(sheet_norm) {
                None => {
                    sheet_has_issue = true;
                    findings.push(DrawingAuditFinding {
                        severity: "WARN".to_owned(),
                        code: "MISSING_TITLEBLOCK".to_owned(),
                        sheet_no_norm: Some(sheet_norm.clone()),
                        detail: format!(
                            "도면 '{}'({})의 표제란 메타데이터가 누락되었습니다.",
                            reg.sheet_no, reg.title
                        ),
                    });
                }
                Some(tb) => {
                    if dup_tb.contains(sheet_norm) {
                        sheet_has_issue = true;
                    }
                    let tb_rev = normalize_revision(&tb.revision);
                    if !reg_rev.is_empty() && !tb_rev.is_empty() && tb_rev != reg_rev {
                        sheet_has_issue = true;
                        findings.push(DrawingAuditFinding {
                            severity: "ERROR".to_owned(),
                            code: "REVISION_MISMATCH_TITLEBLOCK".to_owned(),
                            sheet_no_norm: Some(sheet_norm.clone()),
                            detail: format!(
                                "도면 '{}' 표제란 리비전 불일치: 도면목록 '{}' vs 표제란 '{}'.",
                                reg.sheet_no, reg.revision, tb.revision
                            ),
                        });
                    }
                    if let (Some(rd), Some(td)) = (
                        reg.issue_date
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty()),
                        tb.issue_date
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty()),
                    ) && !issue_dates_equivalent(rd, td)
                    {
                        sheet_has_issue = true;
                        findings.push(DrawingAuditFinding {
                            severity: "WARN".to_owned(),
                            code: "ISSUE_DATE_MISMATCH".to_owned(),
                            sheet_no_norm: Some(sheet_norm.clone()),
                            detail: format!(
                                "도면 '{}' 발행일 불일치: 도면목록 '{}' vs 표제란 '{}'.",
                                reg.sheet_no, rd, td
                            ),
                        });
                    }
                }
            }
        }

        if !sheet_has_issue {
            matched_clean_count += 1;
        }
    }

    let error_count = findings.iter().filter(|f| f.severity == "ERROR").count();
    let warn_count = findings.iter().filter(|f| f.severity == "WARN").count();

    Ok(DrawingRegisterAuditReport {
        format: DRAWING_REGISTER_FORMAT.to_owned(),
        register_count: input.register_rows.len(),
        file_count: input.files.len(),
        title_block_count: input.title_blocks.len(),
        matched_clean_count,
        error_count,
        warn_count,
        all_consistent: error_count == 0 && warn_count == 0,
        findings,
        official_notice: OFFICIAL_NOTICE.to_owned(),
    })
}

// =========================================================================
// Hyeja #8 — SVG Opening Tag Schedule ↔ BOQ Quantity Reconciliation
// =========================================================================

pub use arch_schema::canonicalize_opening_tag;

fn days_in_calendar_month(year: u32, month: u32) -> u32 {
    let leap = (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400);
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => 0,
    }
}

fn parse_calendar_ymd(raw: &str) -> Option<(u32, u32, u32)> {
    let s = raw.trim();
    let (y_str, m_str, d_str) = if s.len() == 8 && s.bytes().all(|b| b.is_ascii_digit()) {
        (&s[0..4], &s[4..6], &s[6..8])
    } else {
        let parts: Vec<&str> = s
            .split(['-', '.', '/', ' '])
            .filter(|p| !p.is_empty())
            .collect();
        if parts.len() != 3
            || parts[0].len() != 4
            || !(1..=2).contains(&parts[1].len())
            || !(1..=2).contains(&parts[2].len())
            || !parts.iter().all(|p| p.bytes().all(|b| b.is_ascii_digit()))
        {
            return None;
        }
        (parts[0], parts[1], parts[2])
    };
    let year: u32 = y_str.parse().ok()?;
    let month: u32 = m_str.parse().ok()?;
    let day: u32 = d_str.parse().ok()?;
    let max_day = days_in_calendar_month(year, month);
    if (1900..=2999).contains(&year) && max_day > 0 && (1..=max_day).contains(&day) {
        Some((year, month, day))
    } else {
        None
    }
}

fn issue_dates_equivalent(a: &str, b: &str) -> bool {
    match (parse_calendar_ymd(a), parse_calendar_ymd(b)) {
        (Some(da), Some(db)) => da == db,
        _ => a.trim() == b.trim(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpeningScheduleInput {
    pub drawing_opening_counts: BTreeMap<String, u64>,
    pub boq_items: Vec<BoqItemView>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpeningReconciliationRow {
    pub opening_tag: String,
    pub drawing_qty: String,
    pub boq_qty: String,
    pub delta_qty: String,
    pub status: String,
    pub matched_boq_rows: Vec<u32>,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpeningReconciliationReport {
    pub format: String,
    pub drawing_tag_kinds: usize,
    pub boq_matched_kinds: usize,
    pub matched_count: usize,
    pub shortage_count: usize,
    pub excess_count: usize,
    pub missing_in_boq_count: usize,
    pub orphan_in_boq_count: usize,
    pub needs_human_count: usize,
    pub all_reconciled: bool,
    pub rows: Vec<OpeningReconciliationRow>,
    pub official_notice: String,
}

/// Detect whether the substring immediately following a recognized opening tag denotes a
/// shorthand range or list such as `WD-1~3`, `WD-1 ~ 3`, `WD-1,2,3`, `WD-1/2` (Fable P2-10),
/// while avoiding false positives on dimensions such as `WD-1, 900x2100` or `WD-1 / 2100H`.
fn has_trailing_range_or_list_shorthand(tail: &str) -> bool {
    let s = tail.trim_start_matches([' ', '\t']);
    let mut chars = s.chars();
    let Some(sep) = chars.next() else {
        return false;
    };
    let is_tilde = matches!(sep, '~' | '～');
    let is_list_sep = matches!(sep, ',' | '/' | '·');
    if !is_tilde && !is_list_sep {
        return false;
    }
    let after_sep = chars.as_str().trim_start_matches([' ', '\t']);
    let digit_len = after_sep.bytes().take_while(u8::is_ascii_digit).count();
    if digit_len == 0 || digit_len > 3 {
        return false;
    }
    let after_digits = &after_sep[digit_len..];
    if let Some(next_ch) = after_digits.chars().next() {
        // Explicit WxH dimension multiplication like `900x2100` or `900×2100`.
        if matches!(next_ch, 'x' | 'X' | '×' | '*') {
            return false;
        }
        // For comma/slash lists (NOT tilde ranges like `WD-1~3H`, COS P2-04), skip 3-digit
        // dimension annotations such as `WD-1, 900W` or `WD-1 / 200T`.
        if !is_tilde
            && digit_len >= 3
            && matches!(next_ch, 'm' | 'M' | 't' | 'T' | 'h' | 'H' | 'w' | 'W')
        {
            return false;
        }
        // Reject longer alphanumeric tokens like `100mm`, `100EA`, or `200KG`; allow 1-letter
        // opening suffix (e.g. `WD-1~3H`, `WD-1/2A`) followed by separator/whitespace/end.
        if next_ch.is_ascii_alphabetic() {
            let mut rest = after_digits.chars();
            let _ = rest.next();
            if rest.next().is_some_and(|c| c.is_ascii_alphanumeric()) {
                return false;
            }
        }
    }
    true
}

fn extract_opening_tags_with_ambiguity(text: &str) -> (Vec<String>, bool) {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    let mut range_or_list = false;
    let mut idx = 0usize;
    let bytes = text.as_bytes();
    while idx < bytes.len() {
        let ch = match text[idx..].chars().next() {
            Some(c) => c,
            None => break,
        };
        if ch.is_ascii_alphanumeric() || ch == '-' {
            let start = idx;
            while idx < bytes.len() {
                let Some(c2) = text[idx..].chars().next() else {
                    break;
                };
                if c2.is_ascii_alphanumeric() || c2 == '-' {
                    idx += c2.len_utf8();
                } else {
                    break;
                }
            }
            let raw_tok = &text[start..idx];
            let trimmed = raw_tok.trim_matches('-');
            if let Some(tag) = canonicalize_opening_tag(trimmed) {
                if seen.insert(tag.clone()) {
                    out.push(tag);
                }
                if has_trailing_range_or_list_shorthand(&text[idx..]) {
                    range_or_list = true;
                }
            }
        } else {
            idx += ch.len_utf8();
        }
    }
    (out, range_or_list)
}

/// Extract all distinct canonical architectural opening tags from a BOQ item's name and spec.
#[must_use]
pub fn extract_opening_tags(text: &str) -> Vec<String> {
    extract_opening_tags_with_ambiguity(text).0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum CountUnitKind {
    WholeAssembly,
    Frame,
    LeafPanel,
}

fn classify_count_unit(unit: &str) -> Option<CountUnitKind> {
    let u = unit.trim().to_ascii_lowercase();
    match u.as_str() {
        "개" | "ea" | "개소" | "조" | "set" | "대" | "본" | "창" | "문" => {
            Some(CountUnitKind::WholeAssembly)
        }
        "틀" => Some(CountUnitKind::Frame),
        "짝" | "매" | "짝수" => Some(CountUnitKind::LeafPanel),
        _ => None,
    }
}

/// Reconcile architectural opening tag quantities between SVG/CAD blueprint counts and BOQ lines
/// using 60-digit exact `pydecimal` arithmetic.
pub fn reconcile_opening_schedule(
    input: &OpeningScheduleInput,
) -> Result<OpeningReconciliationReport, BoqError> {
    if input.drawing_opening_counts.len() > MAX_DRAWING_ENTRIES
        || input.boq_items.len() > MAX_OPENING_ITEMS
    {
        return Err(BoqError::Invalid(
            "OPENING_SCHEDULE_CAP_EXCEEDED: input exceeds safe limit".to_owned(),
        ));
    }

    let mut drawing_map: BTreeMap<String, u64> = BTreeMap::new();
    let mut unrecognized_drawing: Vec<(String, u64)> = Vec::new();
    for (raw_tag, &count) in &input.drawing_opening_counts {
        if let Some(tag) = canonicalize_opening_tag(raw_tag) {
            let entry = drawing_map.entry(tag.clone()).or_insert(0);
            *entry = entry.checked_add(count).ok_or_else(|| {
                BoqError::Invalid(format!(
                    "OPENING_COUNT_OVERFLOW: drawing opening count overflow for '{tag}'"
                ))
            })?;
        } else {
            // Fable P2-06: isolate unrecognized drawing tags into NEEDS_HUMAN instead of hard-failing
            // the entire schedule reconciliation.
            unrecognized_drawing.push((raw_tag.clone(), count));
        }
    }

    struct BoqTagAcc {
        qty_sum: String,
        rows: Vec<u32>,
        needs_human_notes: Vec<String>,
        unit_kinds: BTreeSet<CountUnitKind>,
        raw_units: BTreeSet<String>,
    }

    let mut boq_map: BTreeMap<String, BoqTagAcc> = BTreeMap::new();
    for item in &input.boq_items {
        let combined = format!("{} {}", item.name, item.spec);
        let (tags, range_or_list_ambiguous) = extract_opening_tags_with_ambiguity(&combined);
        if tags.is_empty() {
            continue;
        }
        let multi_tag = tags.len() > 1;
        let unit_kind = classify_count_unit(&item.unit);
        let parsed_qty = parse_decimal(&item.quantity).map(|d| decimal_to_canonical(&d));

        for tag in tags {
            let acc = boq_map.entry(tag).or_insert_with(|| BoqTagAcc {
                qty_sum: "0".to_owned(),
                rows: Vec::new(),
                needs_human_notes: Vec::new(),
                unit_kinds: BTreeSet::new(),
                raw_units: BTreeSet::new(),
            });
            acc.rows.push(item.row);
            if multi_tag {
                acc.needs_human_notes.push(format!(
                    "행 {}: 단일 BOQ 행에 복수 창호기호가 혼재되어 수량 자동 배분 불가",
                    item.row
                ));
                continue;
            }
            if range_or_list_ambiguous {
                acc.needs_human_notes.push(format!(
                    "행 {}: 창호기호 범위·축약 복수 표기('{}') 감지 — 수량 자동 배분 불가(MULTI_OPENING_RANGE_NEEDS_HUMAN)",
                    item.row,
                    combined.trim()
                ));
                continue;
            }
            let Some(kind) = unit_kind else {
                acc.needs_human_notes.push(format!(
                    "행 {}: 비개수 단위('{}')로 기재되어 개수 대조에서 격리(NON_COUNT_UNIT_NEEDS_HUMAN)",
                    item.row, item.unit
                ));
                continue;
            };
            acc.unit_kinds.insert(kind);
            acc.raw_units.insert(item.unit.trim().to_owned());
            match &parsed_qty {
                Ok(q_str) if !q_str.starts_with('-') => {
                    acc.qty_sum = dec_add(&acc.qty_sum, q_str)?;
                }
                Ok(_) => {
                    acc.needs_human_notes.push(format!(
                        "행 {}: 음수 수량('{}') 감지 — 감액·정정 내역 수동 확인 필요",
                        item.row, item.quantity
                    ));
                }
                Err(_) => {
                    acc.needs_human_notes.push(format!(
                        "행 {}: 수량('{}') 파싱 불가",
                        item.row, item.quantity
                    ));
                }
            }
        }
    }

    for acc in boq_map.values_mut() {
        if acc.unit_kinds.len() > 1 {
            let units_joined: Vec<&str> = acc.raw_units.iter().map(String::as_str).collect();
            acc.needs_human_notes.push(format!(
                "서로 다른 성격의 개수 단위([{}])가 동일 창호기호에 혼재되어 문틀·문짝·완제품 중복 합산 방지를 위해 격리(MIXED_COUNT_UNIT_NEEDS_HUMAN)",
                units_joined.join(", ")
            ));
        }
    }

    let all_tags: BTreeSet<String> = drawing_map.keys().chain(boq_map.keys()).cloned().collect();

    let mut rows = Vec::with_capacity(all_tags.len());
    let mut matched_count = 0usize;
    let mut shortage_count = 0usize;
    let mut excess_count = 0usize;
    let mut missing_in_boq_count = 0usize;
    let mut orphan_in_boq_count = 0usize;
    let mut needs_human_count = 0usize;
    let mut boq_matched_kinds = 0usize;

    for tag in all_tags {
        let draw_u64 = drawing_map.get(&tag).copied().unwrap_or(0);
        let draw_str = draw_u64.to_string();

        match boq_map.get(&tag) {
            None => {
                if draw_u64 > 0 {
                    missing_in_boq_count += 1;
                    let delta_str = dec_sub("0", &draw_str)?;
                    rows.push(OpeningReconciliationRow {
                        opening_tag: tag.clone(),
                        drawing_qty: draw_str,
                        boq_qty: "0".to_owned(),
                        delta_qty: delta_str,
                        status: "MISSING_IN_BOQ".to_owned(),
                        matched_boq_rows: Vec::new(),
                        detail: format!(
                            "도면에 창호 '{}' {}개소가 표기되어 있으나 내역서에 해당 기호가 누락되었습니다.",
                            tag, draw_u64
                        ),
                    });
                }
            }
            Some(acc) => {
                boq_matched_kinds += 1;
                let boq_str = acc.qty_sum.clone();
                let delta_str = dec_sub(&boq_str, &draw_str)?;

                if !acc.needs_human_notes.is_empty() {
                    needs_human_count += 1;
                    rows.push(OpeningReconciliationRow {
                        opening_tag: tag,
                        drawing_qty: draw_str,
                        boq_qty: boq_str,
                        delta_qty: delta_str,
                        status: "NEEDS_HUMAN".to_owned(),
                        matched_boq_rows: acc.rows.clone(),
                        detail: acc.needs_human_notes.join(" | "),
                    });
                } else if draw_u64 == 0 {
                    orphan_in_boq_count += 1;
                    rows.push(OpeningReconciliationRow {
                        opening_tag: tag.clone(),
                        drawing_qty: "0".to_owned(),
                        boq_qty: boq_str,
                        delta_qty: delta_str,
                        status: "ORPHAN_IN_BOQ".to_owned(),
                        matched_boq_rows: acc.rows.clone(),
                        detail: format!(
                            "내역서에 창호 '{}'가 계상되어 있으나 도면 추출 수량이 0개소입니다.",
                            tag
                        ),
                    });
                } else if delta_str == "0" {
                    matched_count += 1;
                    rows.push(OpeningReconciliationRow {
                        opening_tag: tag,
                        drawing_qty: draw_str,
                        boq_qty: boq_str,
                        delta_qty: "0".to_owned(),
                        status: "MATCHED".to_owned(),
                        matched_boq_rows: acc.rows.clone(),
                        detail: "도면 창호 수량과 내역서 수량이 정확히 일치합니다.".to_owned(),
                    });
                } else if delta_str.starts_with('-') {
                    shortage_count += 1;
                    rows.push(OpeningReconciliationRow {
                        opening_tag: tag.clone(),
                        drawing_qty: draw_str,
                        boq_qty: boq_str.clone(),
                        delta_qty: delta_str.clone(),
                        status: "BOQ_SHORTAGE".to_owned(),
                        matched_boq_rows: acc.rows.clone(),
                        detail: format!(
                            "내역서 창호 '{}' 수량 부족({}개소 누락 위험): 도면 {} vs 내역서 {}.",
                            tag, delta_str, draw_u64, boq_str
                        ),
                    });
                } else {
                    excess_count += 1;
                    rows.push(OpeningReconciliationRow {
                        opening_tag: tag.clone(),
                        drawing_qty: draw_str,
                        boq_qty: boq_str.clone(),
                        delta_qty: delta_str.clone(),
                        status: "BOQ_EXCESS".to_owned(),
                        matched_boq_rows: acc.rows.clone(),
                        detail: format!(
                            "내역서 창호 '{}' 수량 과다(+{}개소): 도면 {} vs 내역서 {}.",
                            tag, delta_str, draw_u64, boq_str
                        ),
                    });
                }
            }
        }
    }

    for (raw_tag, count) in unrecognized_drawing {
        needs_human_count += 1;
        rows.push(OpeningReconciliationRow {
            opening_tag: raw_tag.clone(),
            drawing_qty: count.to_string(),
            boq_qty: "0".to_owned(),
            delta_qty: "0".to_owned(),
            status: "NEEDS_HUMAN".to_owned(),
            matched_boq_rows: Vec::new(),
            detail: format!(
                "UNRECOGNIZED_DRAWING_TAG: 도면 기호 '{}'는 표준 창호기호 규격(13종 접두어)과 일치하지 않아 수동 확인으로 격리했습니다.",
                raw_tag
            ),
        });
    }

    let all_reconciled = shortage_count == 0
        && excess_count == 0
        && missing_in_boq_count == 0
        && orphan_in_boq_count == 0
        && needs_human_count == 0;

    Ok(OpeningReconciliationReport {
        format: OPENING_RECONCILE_FORMAT.to_owned(),
        drawing_tag_kinds: drawing_map.len(),
        boq_matched_kinds,
        matched_count,
        shortage_count,
        excess_count,
        missing_in_boq_count,
        orphan_in_boq_count,
        needs_human_count,
        all_reconciled,
        rows,
        official_notice: OFFICIAL_NOTICE.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boq_item(row: u32, name: &str, spec: &str, unit: &str, qty: &str) -> BoqItemView {
        BoqItemView {
            row,
            line_key: format!("L{row}"),
            path: vec!["창호공사".to_owned()],
            name: name.to_owned(),
            spec: spec.to_owned(),
            unit: unit.to_owned(),
            quantity: qty.to_owned(),
            material_price: None,
            labor_price: None,
            expense_price: None,
            total_unit_price: Some("100000".to_owned()),
            declared_total: Some("100000".to_owned()),
            recomputed_total: Some("100000".to_owned()),
            mismatch_delta: Some("0".to_owned()),
            price_basis: "TOTAL_UNIT_PRICE".to_owned(),
            flags: Vec::new(),
            note: String::new(),
        }
    }

    #[test]
    fn drawing_register_clean_three_way_match_passes() -> Result<(), BoqError> {
        let rep = audit_drawing_register(&DrawingRegisterAuditInput {
            register_rows: vec![
                DrawingRegisterRow {
                    sheet_no: "A-101".into(),
                    title: "1층 평면도".into(),
                    revision: "Rev.02".into(),
                    issue_date: Some("2026-11-15".into()),
                },
                DrawingRegisterRow {
                    sheet_no: "A-102".into(),
                    title: "2층 평면도".into(),
                    revision: "Rev.B".into(),
                    issue_date: Some("2026-11-15".into()),
                },
            ],
            files: vec![
                DrawingFileEntry {
                    file_name: "A101_1F_평면도_R2.pdf".into(),
                    parsed_sheet_no: None,
                    parsed_revision: None,
                },
                DrawingFileEntry {
                    file_name: "A-102_2F_평면도_RevB.dwg".into(),
                    parsed_sheet_no: None,
                    parsed_revision: None,
                },
            ],
            title_blocks: vec![
                TitleBlockEntry {
                    sheet_no: "A101".into(),
                    title: "1층 평면도".into(),
                    revision: "2".into(),
                    issue_date: Some("2026-11-15".into()),
                },
                TitleBlockEntry {
                    sheet_no: "A-102".into(),
                    title: "2층 평면도".into(),
                    revision: "b".into(),
                    issue_date: Some("2026-11-15".into()),
                },
            ],
        })?;
        assert!(rep.all_consistent, "{rep:?}");
        assert_eq!(rep.matched_clean_count, 2);
        assert_eq!(rep.error_count, 0);
        assert_eq!(rep.warn_count, 0);
        Ok(())
    }

    #[test]
    fn drawing_register_detects_missing_orphan_rev_dup_and_date_drift() -> Result<(), BoqError> {
        let rep = audit_drawing_register(&DrawingRegisterAuditInput {
            register_rows: vec![
                DrawingRegisterRow {
                    sheet_no: "A-101".into(),
                    title: "1층 평면도".into(),
                    revision: "Rev.2".into(),
                    issue_date: Some("2026-11-15".into()),
                },
                DrawingRegisterRow {
                    sheet_no: "A-102".into(),
                    title: "2층 평면도".into(),
                    revision: "Rev.1".into(),
                    issue_date: Some("2026-11-15".into()),
                },
                DrawingRegisterRow {
                    sheet_no: "A-101".into(),
                    title: "중복 도면".into(),
                    revision: "Rev.2".into(),
                    issue_date: Some("2026-11-15".into()),
                },
            ],
            files: vec![
                DrawingFileEntry {
                    file_name: "A-101_1F_Rev.1.pdf".into(),
                    parsed_sheet_no: None,
                    parsed_revision: None,
                },
                DrawingFileEntry {
                    file_name: "S-301_구조상세_Rev.1.pdf".into(),
                    parsed_sheet_no: None,
                    parsed_revision: None,
                },
                DrawingFileEntry {
                    file_name: "현장메모_최종.pdf".into(),
                    parsed_sheet_no: None,
                    parsed_revision: None,
                },
            ],
            title_blocks: vec![TitleBlockEntry {
                sheet_no: "A-101".into(),
                title: "1층 평면도".into(),
                revision: "Rev.3".into(),
                issue_date: Some("2026-11-20".into()),
            }],
        })?;
        assert!(!rep.all_consistent);
        let codes: BTreeSet<&str> = rep.findings.iter().map(|f| f.code.as_str()).collect();
        for expected in [
            "DUPLICATE_SHEET_IN_REGISTER",
            "MISSING_FILE_FOR_REGISTERED_SHEET",
            "ORPHAN_FILE_NOT_IN_REGISTER",
            "UNPARSEABLE_FILE_SHEET_NO",
            "REVISION_MISMATCH_FILE",
            "REVISION_MISMATCH_TITLEBLOCK",
            "ISSUE_DATE_MISMATCH",
            "MISSING_TITLEBLOCK",
        ] {
            assert!(codes.contains(expected), "missing {expected} in {codes:?}");
        }
        Ok(())
    }

    #[test]
    fn opening_reconcile_catches_shortage_excess_missing_orphan_and_ignores_sd400_rebar()
    -> Result<(), BoqError> {
        let mut draw = BTreeMap::new();
        draw.insert("WD-01".to_owned(), 10);
        draw.insert("AD-1".to_owned(), 4);
        draw.insert("FD-2".to_owned(), 3);
        draw.insert("SD-1".to_owned(), 2);

        let items = vec![
            // WD-1 split across 2 rows -> 6 + 4 = 10 -> MATCHED
            boq_item(2, "목재문 설치", "WD-1 900x2100", "EA", "6"),
            boq_item(3, "목재문 추가", "WD1 900x2100", "개소", "4"),
            // AD-1 shortage: 3 vs 4 -> delta -1
            boq_item(4, "알루미늄도어", "AD-1 1200x2100", "틀", "3"),
            // SD-1 excess: 5 vs 2 -> delta +3
            boq_item(5, "강화유리문", "SD-1 1800x2100", "조", "5"),
            // AW-3 orphan in BOQ (0 on drawing)
            boq_item(6, "알루미늄창", "AW-3 1500x1200", "개", "2"),
            // Rebar SD400 / SD500 & non-opening material codes ST-100 / AL-50 must NEVER false-match!
            boq_item(7, "철근 배근", "SD400 D13", "ton", "40"),
            boq_item(8, "고장력철근", "SD500 D16", "ton", "25"),
            boq_item(9, "각파이프", "ST-100 2.3T", "개", "12"),
            boq_item(10, "알루미늄 몰딩", "AL-50", "개", "8"),
        ];

        // Sub-sheet collision guard: A-103-1 != A-10-31 while A-103 == A103.
        assert_eq!(normalize_sheet_no("A-103"), normalize_sheet_no("A103"));
        assert_ne!(normalize_sheet_no("A-103-1"), normalize_sheet_no("A-10-31"));

        let rep = reconcile_opening_schedule(&OpeningScheduleInput {
            drawing_opening_counts: draw,
            boq_items: items,
        })?;
        assert!(!rep.all_reconciled);
        assert_eq!(rep.matched_count, 1);
        assert_eq!(rep.shortage_count, 1);
        assert_eq!(rep.excess_count, 1);
        assert_eq!(rep.missing_in_boq_count, 1);
        assert_eq!(rep.orphan_in_boq_count, 1);
        assert_eq!(rep.needs_human_count, 0);

        let by_tag = |t: &str| rep.rows.iter().find(|r| r.opening_tag == t);
        assert_eq!(by_tag("WD-1").map(|r| r.status.as_str()), Some("MATCHED"));
        assert_eq!(
            by_tag("AD-1").map(|r| (r.status.as_str(), r.delta_qty.as_str())),
            Some(("BOQ_SHORTAGE", "-1"))
        );
        assert_eq!(
            by_tag("SD-1").map(|r| (r.status.as_str(), r.delta_qty.as_str())),
            Some(("BOQ_EXCESS", "3"))
        );
        assert_eq!(
            by_tag("FD-2").map(|r| (r.status.as_str(), r.delta_qty.as_str())),
            Some(("MISSING_IN_BOQ", "-3"))
        );
        assert_eq!(
            by_tag("AW-3").map(|r| r.status.as_str()),
            Some("ORPHAN_IN_BOQ")
        );
        assert!(by_tag("SD-400").is_none());
        assert!(by_tag("SD-500").is_none());
        Ok(())
    }

    #[test]
    fn opening_reconcile_isolates_non_count_units_and_multi_tag_rows() -> Result<(), BoqError> {
        let mut draw = BTreeMap::new();
        draw.insert("AW-1".to_owned(), 6);
        draw.insert("WD-2".to_owned(), 2);

        let items = vec![
            boq_item(2, "시스템창호", "AW-1 로이복층유리", "㎡", "42.5"),
            boq_item(3, "문틀 일괄", "WD-2, WD-3 공용", "개", "4"),
        ];
        let rep = reconcile_opening_schedule(&OpeningScheduleInput {
            drawing_opening_counts: draw,
            boq_items: items,
        })?;
        assert!(!rep.all_reconciled);
        assert_eq!(rep.needs_human_count, 3); // AW-1 (㎡), WD-2 & WD-3 (multi-tag row)
        assert!(rep.rows.iter().all(|r| r.status == "NEEDS_HUMAN"));
        Ok(())
    }

    #[test]
    fn fable_p2_06_09_10_drawing_and_opening_counterexamples_sealed() -> Result<(), BoqError> {
        // P2-09 Counterexample 1: Hangul sheet prefixes stay distinct ("건축-101" != "구조-101").
        assert_eq!(normalize_sheet_no("건축-101"), "건축-101");
        assert_eq!(normalize_sheet_no("건축101"), "건축-101");
        assert_eq!(normalize_sheet_no("구조-101"), "구조-101");
        assert_ne!(
            normalize_sheet_no("건축-101"),
            normalize_sheet_no("구조-101")
        );

        // P2-09 Counterexample 2: 3-segment sub-sheet "A-103-1-평면도.pdf" parses as "A-103-1".
        let (sub_sheet, _) = extract_sheet_and_rev_from_filename("A-103-1-평면도.pdf");
        assert_eq!(sub_sheet.as_deref(), Some("A-103-1"));
        let (base_sheet, base_rev) = extract_sheet_and_rev_from_filename("A-103-3F-Rev.B.pdf");
        assert_eq!(base_sheet.as_deref(), Some("A-103"));
        assert_eq!(base_rev.as_deref(), Some("B"));

        // P2-09 Counterexample 3: issue_date separator differences ("2026-11-15" vs "2026.11.15")
        // do NOT cause false ISSUE_DATE_MISMATCH warnings, and Hangul sheets match cleanly!
        let draw_rep = audit_drawing_register(&DrawingRegisterAuditInput {
            register_rows: vec![
                DrawingRegisterRow {
                    sheet_no: "건축-101".into(),
                    title: "건축 1층 평면도".into(),
                    revision: "Rev.1".into(),
                    issue_date: Some("2026-11-15".into()),
                },
                DrawingRegisterRow {
                    sheet_no: "구조-101".into(),
                    title: "구조 1층 평면도".into(),
                    revision: "Rev.1".into(),
                    issue_date: Some("2026-11-15".into()),
                },
                DrawingRegisterRow {
                    sheet_no: "A-103".into(),
                    title: "평면도".into(),
                    revision: "Rev.1".into(),
                    issue_date: Some("2026-11-15".into()),
                },
                DrawingRegisterRow {
                    sheet_no: "A-103-1".into(),
                    title: "부분상세도".into(),
                    revision: "Rev.1".into(),
                    issue_date: Some("2026-11-15".into()),
                },
            ],
            files: vec![
                DrawingFileEntry {
                    file_name: "건축-101_1F_Rev.1.pdf".into(),
                    parsed_sheet_no: None,
                    parsed_revision: None,
                },
                DrawingFileEntry {
                    file_name: "구조-101_1F_Rev.1.pdf".into(),
                    parsed_sheet_no: None,
                    parsed_revision: None,
                },
                DrawingFileEntry {
                    file_name: "A-103-평면도-Rev.1.pdf".into(),
                    parsed_sheet_no: None,
                    parsed_revision: None,
                },
                DrawingFileEntry {
                    file_name: "A-103-1-평면도-Rev.1.pdf".into(),
                    parsed_sheet_no: None,
                    parsed_revision: None,
                },
            ],
            title_blocks: vec![
                TitleBlockEntry {
                    sheet_no: "건축101".into(),
                    title: "건축 1층 평면도".into(),
                    revision: "1".into(),
                    issue_date: Some("2026.11.15".into()),
                },
                TitleBlockEntry {
                    sheet_no: "구조-101".into(),
                    title: "구조 1층 평면도".into(),
                    revision: "1".into(),
                    issue_date: Some("2026/11/15".into()),
                },
                TitleBlockEntry {
                    sheet_no: "A-103".into(),
                    title: "평면도".into(),
                    revision: "1".into(),
                    issue_date: Some("2026.11.15".into()),
                },
                TitleBlockEntry {
                    sheet_no: "A-103-1".into(),
                    title: "부분상세도".into(),
                    revision: "1".into(),
                    issue_date: Some("2026-11-15".into()),
                },
            ],
        })?;
        assert!(draw_rep.all_consistent, "{draw_rep:?}");
        assert_eq!(draw_rep.matched_clean_count, 4);

        // P2-06 + P2-10: unrecognized drawing key isolated as NEEDS_HUMAN (NOT Err);
        // AW101 / WD101 recognized while SD400 stays ignored;
        // WD-1~3 & FD-1,2,3 range/list rows isolated as NEEDS_HUMAN (not attributed to first tag);
        // WD-1, 900x2100 dimension comma NOT false-flagged;
        // mixed semantic count units (틀 + 짝) isolated as NEEDS_HUMAN instead of summing to 20.
        assert_eq!(canonicalize_opening_tag("AW101").as_deref(), Some("AW-101"));
        assert_eq!(canonicalize_opening_tag("WD101").as_deref(), Some("WD-101"));
        assert_eq!(canonicalize_opening_tag("SD400"), None);
        assert_eq!(
            canonicalize_opening_tag("SD-400").as_deref(),
            Some("SD-400")
        );

        let mut draw = BTreeMap::new();
        draw.insert("AW-101".to_owned(), 5);
        draw.insert("WD-1".to_owned(), 4);
        draw.insert("FD-1".to_owned(), 3);
        draw.insert("SD-1".to_owned(), 10);
        draw.insert("AD-5".to_owned(), 2);
        draw.insert("A-101".to_owned(), 1); // Unrecognized non-opening drawing key

        let items = vec![
            boq_item(2, "시스템창호", "AW101 1500x1200", "개", "5"),
            boq_item(3, "목재문 일괄", "WD-1~3 공용", "개", "12"),
            boq_item(4, "방화문 일괄", "FD-1,2,3 공용", "개", "9"),
            boq_item(5, "강화문 문틀", "SD-1 900x2100", "틀", "10"),
            boq_item(6, "강화문 문짝", "SD-1 900x2100", "짝", "10"),
            boq_item(7, "알루미늄도어", "AD-5, 900x2100", "개", "2"),
        ];
        let rep = reconcile_opening_schedule(&OpeningScheduleInput {
            drawing_opening_counts: draw,
            boq_items: items,
        })?;
        assert!(!rep.all_reconciled);
        let by_tag = |t: &str| rep.rows.iter().find(|r| r.opening_tag == t);
        assert_eq!(by_tag("AW-101").map(|r| r.status.as_str()), Some("MATCHED"));
        assert_eq!(by_tag("AD-5").map(|r| r.status.as_str()), Some("MATCHED"));
        assert_eq!(
            by_tag("WD-1").map(|r| r.status.as_str()),
            Some("NEEDS_HUMAN")
        );
        assert_eq!(
            by_tag("FD-1").map(|r| r.status.as_str()),
            Some("NEEDS_HUMAN")
        );
        assert_eq!(
            by_tag("SD-1").map(|r| r.status.as_str()),
            Some("NEEDS_HUMAN")
        );
        assert!(by_tag("SD-1").is_some_and(|r| r.detail.contains("MIXED_COUNT_UNIT_NEEDS_HUMAN")));
        assert_eq!(
            by_tag("A-101").map(|r| r.status.as_str()),
            Some("NEEDS_HUMAN")
        );
        assert!(by_tag("A-101").is_some_and(|r| r.detail.contains("UNRECOGNIZED_DRAWING_TAG")));

        // COS P1-01 + P2-02 + P2-03 + P2-04 + P2-05 counterexample regression checks:
        assert!(!issue_dates_equivalent("2026-1-11", "2026-11-1"));
        assert!(issue_dates_equivalent("2026-01-05", "2026.1.5"));
        assert!(issue_dates_equivalent("2026-11-15", "20261115"));
        assert_eq!(
            extract_sheet_and_rev_from_filename("A-103-123-평면도.pdf")
                .0
                .as_deref(),
            Some("A-103-123")
        );
        assert_eq!(
            extract_sheet_and_rev_from_filename("A_103.pdf")
                .0
                .as_deref(),
            Some("A-103")
        );
        assert_eq!(
            extract_sheet_and_rev_from_filename("A_103_123_평면도.pdf")
                .0
                .as_deref(),
            Some("A-103-123")
        );
        let mut draw_h = BTreeMap::new();
        draw_h.insert("WD-1".to_owned(), 2);
        let rep_h = reconcile_opening_schedule(&OpeningScheduleInput {
            drawing_opening_counts: draw_h,
            boq_items: vec![boq_item(2, "목재문", "WD-1~3H 공용", "개", "6")],
        })?;
        assert_eq!(rep_h.needs_human_count, 1);
        assert_eq!(rep_h.rows[0].status, "NEEDS_HUMAN");
        let mut draw_ovf = BTreeMap::new();
        draw_ovf.insert("WD-1".to_owned(), u64::MAX);
        draw_ovf.insert("WD01".to_owned(), 1);
        assert!(
            reconcile_opening_schedule(&OpeningScheduleInput {
                drawing_opening_counts: draw_ovf,
                boq_items: Vec::new(),
            })
            .is_err()
        );
        Ok(())
    }
}
