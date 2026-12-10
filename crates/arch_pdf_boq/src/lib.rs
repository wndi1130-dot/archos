//! Construction-Aware Bidirectional PDF <-> Excel BOQ Engine (`arch_pdf_boq`).
//!
//! Zero-network pure-Rust crate (`pdf_oxide` with `default-features = false`, `unsafe_code = "forbid"`):
//! 1. **PDF -> Construction Excel (`.xlsx`)**:
//!    - Strict resource budgets BEFORE dense matrix allocation (`MAX_SPANS_PER_PAGE`,
//!      `MAX_TOTAL_SPANS`, `MAX_TOTAL_ROWS`, `MAX_COLUMNS`, `MAX_TOTAL_CELLS`, `MAX_CELL_CHARS`,
//!      `MAX_XLSX_OUTPUT_BYTES`) and full finite/range bbox validation.
//!    - Dual-strategy extraction: `pdf_oxide` spatial table extraction + deterministic PDF-space
//!      horizontal interval projection (`[x0, x1]`) excluding wide spanning cells, with multi-page
//!      column schema verification & automatic column remapping.
//!    - Fail-closed `SCANNED_IMAGE_ONLY` AND `PARTIAL_EXTRACTION_REQUIRES_REVIEW` guards:
//!      refuses to fabricate empty sheets or falsely claim `CONVERTED_BOQ_VERIFIED` when any page
//!      is scanned/unextractable or when BOQ arithmetic errors exist (`CONVERTED_BOQ_WITH_ERRORS`).
//!    - Strict Korean construction number normalization (parentheses `(1,200,000)`, Unicode minus
//!      `−`, delta `△`/`▲`, strict thousands grouping, leading-zero preservation) applied ONLY to
//!      numeric BOQ columns when column schema is recognized.
//! 2. **Construction Excel (`.xlsx`) -> Printable A4 Korean PDF**:
//!    - Parses and verifies the BOQ first via `arch_boq::inspect_xlsx_health` (rejects empty BOQs).
//!    - Renders a crisp A4 engineering table via `pdf_oxide::writer::DocumentBuilder` with
//!      Korean TTF subsetting (`EmbeddedFont::from_data`), NEVER silently truncating numeric
//!      monetary/quantity cells (auto-scales down to 5.5pt, fails closed on overflow).

pub mod archpdf;

pub use archpdf::{
    ARCHPDF_ATTACHMENT_NAME, ARCHPDF_EVIDENCE_ATTACHMENT_NAME, ArchPdfExtractedEvidence,
    ArchPdfExtractedProof, embed_ccase_into_pdf, embed_evidence_into_pdf, extract_ccase_from_pdf,
    extract_evidence_from_pdf,
};

use arch_boq::export_xlsx::{CellVal, excel_preserves_exact_number, write_xlsx_sheets};
use arch_boq::{BoqError, inspect_xlsx_health};
use arch_schema::{HealthCheckReport, OFFICIAL_NOTICE, sha256_hex};
use pdf_oxide::PdfDocument;
use pdf_oxide::layout::{TextChar, TextSpan};
use pdf_oxide::writer::{DocumentBuilder, EmbeddedFont, LineStyle};
use serde::{Deserialize, Serialize};
use std::fmt;

pub const PDF_TO_EXCEL_FORMAT: &str = "archos-pdf-boq-1";
pub const EXCEL_TO_PDF_FORMAT: &str = "archos-excel-pdf-1";

pub const MAX_PDF_BYTES: usize = 32 * 1024 * 1024;
const MAX_PDF_PAGES: usize = 200;
const MAX_SPANS_PER_PAGE: usize = 50_000;
const MAX_TOTAL_SPANS: usize = 200_000;
const MAX_CHARS_PER_PAGE: usize = 250_000;
const MAX_TOTAL_CHARS: usize = 1_000_000;
const MAX_TOTAL_ROWS: usize = 50_000;
const MAX_COLUMNS: usize = 256;
const MAX_TOTAL_CELLS: usize = 1_000_000;
const MAX_CELL_CHARS: usize = 32_767;
const MAX_XLSX_OUTPUT_BYTES: usize = 32 * 1024 * 1024;
const MAX_COORD_ABS: f32 = 100_000.0;
const MAX_DIM_PT: f32 = 10_000.0;
const MAX_FONT_PT: f32 = 500.0;

#[derive(Debug)]
pub enum PdfBoqError {
    Invalid(String),
    Pdf(String),
    Boq(BoqError),
}

impl PdfBoqError {
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::Invalid(_) => "INVALID_PDF_INPUT",
            Self::Pdf(_) => "PDF_PARSE_ERROR",
            Self::Boq(e) => e.code(),
        }
    }
}

impl fmt::Display for PdfBoqError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(m) => write!(f, "INVALID_PDF_INPUT: {m}"),
            Self::Pdf(m) => write!(f, "PDF_PARSE_ERROR: {m}"),
            Self::Boq(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for PdfBoqError {}

impl From<BoqError> for PdfBoqError {
    fn from(value: BoqError) -> Self {
        Self::Boq(value)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PdfToExcelReport {
    pub format: String,
    pub official_notice: String,
    /// Honest extraction + verification tier:
    /// - `CONVERTED_BOQ_VERIFIED`: all pages extracted, BOQ parsed, `item_count > 0`, `error_count == 0`
    /// - `CONVERTED_BOQ_WITH_ERRORS`: all pages extracted, BOQ parsed, arithmetic/structure errors detected
    /// - `PARTIAL_EXTRACTION_REQUIRES_REVIEW`: mixed scanned/blank pages or schema mismatch across pages
    /// - `CONVERTED_RAW_TABLES`: general table extracted without full BOQ column mapping
    /// - `SCANNED_IMAGE_ONLY`: fail-closed zero-text scanned document (no fake `.xlsx`)
    pub status: String,
    pub file_name: String,
    pub file_sha256: String,
    pub byte_size: u64,
    pub page_count: usize,
    pub unextracted_page_count: usize,
    pub text_char_count: usize,
    pub extraction_method: String,
    pub table_count: usize,
    pub row_count: usize,
    pub column_count: usize,
    pub xlsx_file_name: Option<String>,
    pub xlsx_sha256: Option<String>,
    pub warnings: Vec<String>,
    /// First 25 extracted rows for immediate UI preview.
    pub preview_rows: Vec<Vec<String>>,
    /// Automatic 60-digit Exact Decimal BOQ verification on the converted `.xlsx`.
    pub health_check: Option<HealthCheckReport>,
    /// Explicit ArchPDF attachment audit state (`ABSENT`, `PRESENT_VALID`, `PRESENT_INVALID`, `EXTRACTION_FAILED` — COS T1-21).
    pub embedded_ccase_status: String,
    /// Embedded `.ccase` v1 proof if the input PDF is an ArchPDF (`archos_proof.ccase.json`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedded_ccase_proof: Option<ArchPdfExtractedProof>,
}

#[derive(Clone, Debug)]
pub struct PdfToExcelBundle {
    pub report: PdfToExcelReport,
    pub xlsx_bytes: Option<Vec<u8>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExcelToPdfReport {
    pub format: String,
    pub official_notice: String,
    pub source_file_name: String,
    pub source_sha256: String,
    pub pdf_file_name: String,
    pub pdf_sha256: String,
    pub pdf_byte_size: u64,
    pub page_count: usize,
    pub korean_font_embedded: bool,
    pub truncated_text_cells: usize,
    pub warnings: Vec<String>,
    pub source_health: HealthCheckReport,
}

#[derive(Clone, Debug)]
pub struct ExcelToPdfBundle {
    pub report: ExcelToPdfReport,
    pub pdf_bytes: Vec<u8>,
}

fn sanitize_doc_name(raw: &str, fallback: &str) -> String {
    // Take only the final path segment to prevent Windows/POSIX directory traversal leakage.
    let leaf = raw
        .rsplit(['/', '\\'])
        .find(|seg| !seg.trim().is_empty())
        .unwrap_or(raw);
    let cleaned: String = leaf
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
        })
        .take(200)
        .collect();
    let mut collapsed = cleaned.trim().to_owned();
    while collapsed.contains("..") {
        collapsed = collapsed.replace("..", "_");
    }
    let trimmed = collapsed.trim_matches(['.', ' ']);
    if trimmed.is_empty() {
        fallback.to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn validate_pdf_header(bytes: &[u8]) -> Result<(), PdfBoqError> {
    if bytes.is_empty() {
        return Err(PdfBoqError::Invalid("빈 PDF 파일입니다".to_owned()));
    }
    if bytes.len() > MAX_PDF_BYTES {
        return Err(PdfBoqError::Invalid(format!(
            "PDF 크기 상한(32 MiB) 초과: {} bytes",
            bytes.len()
        )));
    }
    let head = &bytes[..bytes.len().min(1024)];
    if !head.windows(5).any(|w| w == b"%PDF-") {
        return Err(PdfBoqError::Invalid(
            "유효한 PDF 시그니처(%PDF-)가 아닙니다".to_owned(),
        ));
    }
    Ok(())
}

/// Validate strict thousands-comma grouping (`1,234,567` or plain digits without commas).
fn is_valid_integer_grouping(whole: &str) -> bool {
    if whole.is_empty() {
        return false;
    }
    if !whole.contains(',') {
        return whole.bytes().all(|b| b.is_ascii_digit());
    }
    let mut parts = whole.split(',');
    let Some(first) = parts.next() else {
        return false;
    };
    if first.is_empty() || first.len() > 3 || !first.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    for group in parts {
        if group.len() != 3 || !group.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
    }
    true
}

/// Clean currency/accounting formatting ONLY when the cell is a strict valid number:
/// - Supports Korean accounting negatives: `-1,200,000`, `−1,200,000` (U+2212), `(1,200,000)`,
///   `△1,200,000`, `▲1,200,000`
/// - Validates strict thousands grouping (rejects malformed `"1,2"` or `"1.2,3"`)
/// - Preserves leading-zero identifiers (`"0012"`), concrete specs (`"25-24-15"`), dates,
///   and >15-digit numbers as text so Excel never corrupts them.
#[must_use]
pub fn clean_boq_number_cell(raw: &str) -> Option<String> {
    let mut s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let mut neg = false;

    // Parenthesized accounting negative, e.g. `(1,200,000)` or `(₩1,200,000원)`
    if let Some(inner) = s.strip_prefix('(').and_then(|t| t.strip_suffix(')')) {
        neg = true;
        s = inner.trim();
    }

    // Reject multi-hyphen specs/dates (e.g. `25-24-15`, `2026-11-30`)
    if s.matches('-').count() > 1 {
        return None;
    }

    // Strip leading sign / Korean deduction triangles (`△`, `▲`) / Unicode minus (`−`)
    for sign in ["-", "\u{2212}", "△", "▲"] {
        if let Some(rest) = s.strip_prefix(sign) {
            if neg {
                return None; // double negative syntax like `(-100)` rejected
            }
            neg = true;
            s = rest.trim();
            break;
        }
    }
    if !neg && let Some(rest) = s.strip_prefix('+') {
        s = rest.trim();
    }

    // Strip currency prefix/suffix
    for prefix in ["₩", "￦", "KRW", "\\"] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.trim();
        }
    }
    // Handle `₩-1,200,000` / `₩△1,200,000`
    for sign in ["-", "\u{2212}", "△", "▲"] {
        if let Some(rest) = s.strip_prefix(sign) {
            if neg {
                return None;
            }
            neg = true;
            s = rest.trim();
            break;
        }
    }
    if let Some(rest) = s.strip_suffix("원") {
        s = rest.trim();
    }
    if s.is_empty() {
        return None;
    }

    let (whole, frac) = match s.split_once('.') {
        Some((w, f)) => {
            if f.is_empty() || !f.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            (w, Some(f))
        }
        None => (s, None),
    };
    if !is_valid_integer_grouping(whole) {
        return None;
    }
    let whole_digits: String = whole.chars().filter(|&c| c != ',').collect();
    // Preserve leading-zero identifier codes like `"0012"` as text (allow `"0"` and `"0.5"`).
    if whole_digits.len() > 1 && whole_digits.starts_with('0') {
        return None;
    }

    let mut cleaned =
        String::with_capacity(whole_digits.len() + frac.map_or(0, |f| f.len() + 1) + 1);
    if neg {
        cleaned.push('-');
    }
    cleaned.push_str(&whole_digits);
    if let Some(f) = frac {
        cleaned.push('.');
        cleaned.push_str(f);
    }

    if !excel_preserves_exact_number(&cleaned) {
        return None;
    }
    Some(cleaned)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ColRole {
    Name,
    Spec,
    Unit,
    Qty,
    UnitPrice,
    Amount,
    Note,
    Other,
}

impl ColRole {
    fn is_numeric_boq_col(self) -> bool {
        matches!(self, Self::Qty | Self::UnitPrice | Self::Amount)
    }
}

fn classify_header_cell(cell: &str) -> ColRole {
    let clean: String = cell.chars().filter(|c| !c.is_whitespace()).collect();
    let lower = clean.to_ascii_lowercase();
    if clean.contains("품명")
        || clean.contains("공종")
        || clean.contains("항목")
        || clean.contains("내역명")
        || lower == "item"
    {
        ColRole::Name
    } else if clean.contains("규격") || lower == "spec" {
        ColRole::Spec
    } else if clean.contains("단위") || lower == "unit" {
        ColRole::Unit
    } else if clean.contains("수량") || lower == "qty" || lower == "quantity" {
        ColRole::Qty
    } else if clean.contains("합계단가") || clean.contains("단가") || lower == "unitprice" {
        ColRole::UnitPrice
    } else if clean.contains("기재금액")
        || clean.contains("금액")
        || clean.contains("재료비")
        || clean.contains("노무비")
        || clean.contains("경비")
        || lower == "amount"
    {
        ColRole::Amount
    } else if clean.contains("비고") || lower == "note" {
        ColRole::Note
    } else {
        ColRole::Other
    }
}

fn to_cell_val(raw: &str, allow_numeric: bool) -> CellVal {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return CellVal::Empty;
    }
    let bounded = if trimmed.chars().count() > MAX_CELL_CHARS {
        trimmed.chars().take(MAX_CELL_CHARS).collect::<String>()
    } else {
        trimmed.to_owned()
    };
    if allow_numeric && let Some(num) = clean_boq_number_cell(&bounded) {
        return CellVal::Num(num);
    }
    CellVal::text(bounded)
}

fn is_valid_span_geometry(sp: &TextSpan) -> bool {
    let b = &sp.bbox;
    b.x.is_finite()
        && b.y.is_finite()
        && b.width.is_finite()
        && b.height.is_finite()
        && b.x.abs() <= MAX_COORD_ABS
        && b.y.abs() <= MAX_COORD_ABS
        && b.width >= 0.0
        && b.height >= 0.0
        && b.width <= MAX_DIM_PT
        && b.height <= MAX_DIM_PT
        && sp.font_size.is_finite()
        && sp.font_size > 0.0
        && sp.font_size <= MAX_FONT_PT
}

fn check_grid_budget_within(
    rows: usize,
    cols: usize,
    max_cells: usize,
) -> Result<usize, PdfBoqError> {
    if rows > MAX_TOTAL_ROWS {
        return Err(PdfBoqError::Invalid(format!(
            "ROW_LIMIT_EXCEEDED: 행 수({rows})가 상한({MAX_TOTAL_ROWS})을 초과했습니다"
        )));
    }
    if cols > MAX_COLUMNS {
        return Err(PdfBoqError::Invalid(format!(
            "COLUMN_LIMIT_EXCEEDED: 열 수({cols})가 상한({MAX_COLUMNS})을 초과했습니다"
        )));
    }
    let cells = rows
        .checked_mul(cols)
        .ok_or_else(|| PdfBoqError::Invalid("CELL_BUDGET_OVERFLOW".to_owned()))?;
    if cells > max_cells || cells > MAX_TOTAL_CELLS {
        return Err(PdfBoqError::Invalid(format!(
            "CELL_LIMIT_EXCEEDED: 총 셀 수({cells})가 잔여 상한({max_cells}/{MAX_TOTAL_CELLS})을 초과했습니다"
        )));
    }
    Ok(cells)
}

fn check_grid_budget(rows: usize, cols: usize) -> Result<(), PdfBoqError> {
    let _ = check_grid_budget_within(rows, cols, MAX_TOTAL_CELLS)?;
    Ok(())
}

/// COS audit `2eb73ebf` P0-03: verify cumulative cross-page row/cell budgets BEFORE allocating
/// dense grids so multi-page sparse tables cannot bypass `MAX_TOTAL_CELLS`.
fn check_cumulative_grid_budget(
    cumulative_rows: usize,
    cumulative_cells: usize,
    add_rows: usize,
    add_cols: usize,
) -> Result<(usize, usize), PdfBoqError> {
    let next_rows = cumulative_rows
        .checked_add(add_rows)
        .ok_or_else(|| PdfBoqError::Invalid("ROW_BUDGET_OVERFLOW".to_owned()))?;
    if next_rows > MAX_TOTAL_ROWS {
        return Err(PdfBoqError::Invalid(format!(
            "ROW_LIMIT_EXCEEDED: 누적 행 수({next_rows})가 상한({MAX_TOTAL_ROWS})을 초과했습니다"
        )));
    }
    let remaining_cells = MAX_TOTAL_CELLS.saturating_sub(cumulative_cells);
    let page_cells = check_grid_budget_within(add_rows, add_cols, remaining_cells)?;
    let next_cells = cumulative_cells
        .checked_add(page_cells)
        .ok_or_else(|| PdfBoqError::Invalid("CELL_BUDGET_OVERFLOW".to_owned()))?;
    Ok((next_rows, next_cells))
}

type ClusteredPageRows = (Vec<Vec<String>>, Vec<(f32, f32)>);

/// Deterministic PDF-coordinate row & column clusterer for Korean BOQ PDFs.
/// When `forced_bands` is `Some`, continuation pages with blank columns (e.g. empty `규격`) snap
/// strictly to the reference BOQ header's x-coordinate bands instead of shifting columns left.
/// Enforces strict geometry & cumulative dense-matrix cell budgets BEFORE allocating the output grid.
fn cluster_spans_to_rows_with_bands(
    spans: &[TextSpan],
    forced_bands: Option<&[(f32, f32)]>,
    remaining_rows: usize,
    remaining_cells: usize,
) -> Result<ClusteredPageRows, PdfBoqError> {
    if spans.len() > MAX_SPANS_PER_PAGE {
        return Err(PdfBoqError::Invalid(format!(
            "SPAN_LIMIT_EXCEEDED: 페이지 span 수({})가 상한({MAX_SPANS_PER_PAGE})을 초과했습니다",
            spans.len()
        )));
    }
    let mut valid: Vec<&TextSpan> = spans
        .iter()
        .filter(|s| !s.text.trim().is_empty() && is_valid_span_geometry(s))
        .collect();
    if valid.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }

    // Standard PDF coordinate space (ISO 32000): y increases upward (top of page = larger y).
    // Never depend on content-stream emission order (fixes COS 2-1 reversed-stream counterexample).
    valid.sort_by(|a, b| {
        b.bbox
            .y
            .total_cmp(&a.bbox.y)
            .then_with(|| a.bbox.x.total_cmp(&b.bbox.x))
    });

    // 1. Group spans into visual horizontal lines by y-center tolerance
    let mut lines: Vec<(f32, Vec<&TextSpan>)> = Vec::new();
    for sp in valid {
        let cy = sp.bbox.y + (sp.bbox.height * 0.5);
        if !cy.is_finite() {
            continue;
        }
        let tol = (sp.font_size.max(8.0) * 0.45).clamp(3.5, 8.0);
        if let Some(last) = lines.last_mut()
            && (last.0 - cy).abs() <= tol
        {
            last.1.push(sp);
        } else {
            lines.push((cy, vec![sp]));
        }
    }
    if lines.len() > remaining_rows || lines.len() > MAX_TOTAL_ROWS {
        return Err(PdfBoqError::Invalid(format!(
            "ROW_LIMIT_EXCEEDED: 페이지 행 수({})가 잔여 상한({remaining_rows}/{MAX_TOTAL_ROWS})을 초과했습니다",
            lines.len()
        )));
    }

    // 2. Within each line, merge tightly adjacent spans into logical cell chunks `(x0, x1, text)`
    let mut line_cells: Vec<Vec<(f32, f32, String)>> = Vec::with_capacity(lines.len());
    let mut min_page_x = f32::INFINITY;
    let mut max_page_x = f32::NEG_INFINITY;
    for (_, mut row_spans) in lines {
        row_spans.sort_by(|a, b| a.bbox.x.total_cmp(&b.bbox.x));
        let mut cells: Vec<(f32, f32, String)> = Vec::new();
        for sp in row_spans {
            let txt = sp.text.trim();
            if txt.is_empty() {
                continue;
            }
            let x0 = sp.bbox.x;
            let char_est = (txt.chars().count().min(200) as f32) * sp.font_size.max(7.0) * 0.45;
            // Trust accurate non-zero PDF glyph bbox widths instead of inflating them with a rough
            // character estimate (prevents long specs or tight numeric columns from bridging neighbors).
            let est_w = if sp.bbox.width > 0.5 {
                sp.bbox.width.min(MAX_DIM_PT)
            } else {
                char_est.min(MAX_DIM_PT)
            };
            let x1 = x0 + est_w;
            if !x1.is_finite() {
                continue;
            }
            min_page_x = min_page_x.min(x0);
            max_page_x = max_page_x.max(x1);
            let gap_thresh = (sp.font_size.max(7.0) * 0.42).clamp(2.2, 5.5);
            if let Some(prev) = cells.last_mut()
                && (x0 - prev.1) <= gap_thresh
            {
                if prev.2.chars().count() < MAX_CELL_CHARS {
                    if !prev.2.ends_with(' ') && !txt.starts_with(' ') {
                        prev.2.push(' ');
                    }
                    prev.2.push_str(txt);
                }
                prev.1 = prev.1.max(x1);
            } else {
                cells.push((x0, x1, txt.to_owned()));
            }
        }
        if !cells.is_empty() {
            line_cells.push(cells);
        }
    }

    cluster_line_cells_to_grid(
        line_cells,
        min_page_x,
        max_page_x,
        forced_bands,
        remaining_cells,
    )
}

fn is_valid_char_geometry(ch: &TextChar) -> bool {
    let b = &ch.bbox;
    !ch.char.is_control()
        && b.x.is_finite()
        && b.y.is_finite()
        && b.width.is_finite()
        && b.height.is_finite()
        && b.x.abs() <= MAX_COORD_ABS
        && b.y.abs() <= MAX_COORD_ABS
        && b.width >= 0.0
        && b.height >= 0.0
        && b.width <= MAX_DIM_PT
        && b.height <= MAX_DIM_PT
        && ch.font_size.is_finite()
        && ch.font_size > 0.0
        && ch.font_size <= MAX_FONT_PT
}

/// Precision character-level cell clusterer operating directly on exact PDF glyph coordinates
/// (`extract_chars`) so upstream `extract_spans` heuristics can never fuse tightly adjacent
/// Korean BOQ columns (e.g., `단위|수량`, `단가|금액`, or long specs touching `TON`).
fn cluster_chars_to_rows_with_bands(
    chars: &[TextChar],
    forced_bands: Option<&[(f32, f32)]>,
    remaining_rows: usize,
    remaining_cells: usize,
) -> Result<ClusteredPageRows, PdfBoqError> {
    if chars.len() > MAX_CHARS_PER_PAGE {
        return Err(PdfBoqError::Invalid(format!(
            "CHAR_LIMIT_EXCEEDED: 페이지 문자 수({})가 상한({MAX_CHARS_PER_PAGE})을 초과했습니다",
            chars.len()
        )));
    }
    let mut valid: Vec<&TextChar> = chars.iter().filter(|c| is_valid_char_geometry(c)).collect();
    if valid.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }

    valid.sort_by(|a, b| {
        b.bbox
            .y
            .total_cmp(&a.bbox.y)
            .then_with(|| a.bbox.x.total_cmp(&b.bbox.x))
    });

    let mut lines: Vec<(f32, Vec<&TextChar>)> = Vec::new();
    for ch in valid {
        let cy = ch.bbox.y + (ch.bbox.height * 0.5);
        if !cy.is_finite() {
            continue;
        }
        let tol = (ch.font_size.max(7.0) * 0.45).clamp(3.0, 7.5);
        if let Some(last) = lines.last_mut()
            && (last.0 - cy).abs() <= tol
        {
            last.1.push(ch);
        } else {
            lines.push((cy, vec![ch]));
        }
    }
    if lines.len() > remaining_rows || lines.len() > MAX_TOTAL_ROWS {
        return Err(PdfBoqError::Invalid(format!(
            "ROW_LIMIT_EXCEEDED: 페이지 행 수({})가 잔여 상한({remaining_rows}/{MAX_TOTAL_ROWS})을 초과했습니다",
            lines.len()
        )));
    }

    let mut line_cells: Vec<Vec<(f32, f32, String)>> = Vec::with_capacity(lines.len());
    let mut min_page_x = f32::INFINITY;
    let mut max_page_x = f32::NEG_INFINITY;
    for (_, mut row_chars) in lines {
        row_chars.sort_by(|a, b| a.bbox.x.total_cmp(&b.bbox.x));
        let mut cells: Vec<(f32, f32, String)> = Vec::new();
        let mut pending_space = false;
        let mut last_font_size = 8.0_f32;

        for ch in row_chars {
            if ch.char.is_whitespace() {
                if !cells.is_empty() {
                    pending_space = true;
                }
                continue;
            }
            let x0 = ch.bbox.x;
            let fsz = ch.font_size.max(7.0);
            let char_w = if ch.bbox.width > 0.05 && ch.bbox.width <= fsz * 1.8 {
                ch.bbox.width
            } else if ch.char.is_ascii() {
                fsz * 0.52
            } else {
                fsz * 0.95
            };
            let x1 = x0 + char_w;
            if !x1.is_finite() {
                continue;
            }
            min_page_x = min_page_x.min(x0);
            max_page_x = max_page_x.max(x1);

            let ref_fsz = fsz.max(last_font_size);
            let col_gap_thresh = (ref_fsz * 0.90).clamp(5.0, 12.0);
            let word_space_thresh = (ref_fsz * 0.24).clamp(1.6, 3.5);

            if let Some(prev) = cells.last_mut() {
                let gap = x0 - prev.1;
                if gap > col_gap_thresh {
                    cells.push((x0, x1, ch.char.to_string()));
                } else {
                    if prev.2.chars().count() < MAX_CELL_CHARS {
                        if (pending_space || gap > word_space_thresh) && !prev.2.ends_with(' ') {
                            prev.2.push(' ');
                        }
                        prev.2.push(ch.char);
                    }
                    prev.1 = prev.1.max(x1);
                }
            } else {
                cells.push((x0, x1, ch.char.to_string()));
            }
            pending_space = false;
            last_font_size = fsz;
        }
        if !cells.is_empty() {
            line_cells.push(cells);
        }
    }

    cluster_line_cells_to_grid(
        line_cells,
        min_page_x,
        max_page_x,
        forced_bands,
        remaining_cells,
    )
}

fn cluster_line_cells_to_grid(
    line_cells: Vec<Vec<(f32, f32, String)>>,
    min_page_x: f32,
    max_page_x: f32,
    forced_bands: Option<&[(f32, f32)]>,
    remaining_cells: usize,
) -> Result<ClusteredPageRows, PdfBoqError> {
    if line_cells.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }

    let col_bands: Vec<(f32, f32)> = if let Some(bands) = forced_bands
        && bands.len() >= 2
    {
        bands.to_vec()
    } else {
        // Prefer anchoring column boundaries to a detected BOQ header line when available so a
        // single wide spec/description cell in a body row cannot bridge two adjacent columns.
        let header_anchors: Option<Vec<(f32, f32)>> = line_cells.iter().find_map(|row| {
            let hits = row
                .iter()
                .filter(|(_, _, t)| {
                    !matches!(classify_header_cell(t), ColRole::Other | ColRole::Note)
                })
                .count();
            if hits >= 3 && row.len() >= 4 {
                let mut anchors: Vec<(f32, f32)> =
                    row.iter().map(|(x0, x1, _)| (*x0, *x1)).collect();
                anchors.sort_by(|a, b| a.0.total_cmp(&b.0));
                Some(anchors)
            } else {
                None
            }
        });

        let content_span = (max_page_x - min_page_x).max(100.0);
        // Exclude wide spanning cells (> 40% of line width) from column-band discovery so one merged
        // banner/subtotal description cannot fuse two independent columns (COS 2-2).
        let max_band_cell_w = (content_span * 0.40).min(240.0);

        let mut col_intervals: Vec<(f32, f32)> = Vec::new();
        for row in &line_cells {
            if row.len() >= 2 {
                for (x0, x1, _) in row {
                    if (*x1 - *x0) <= max_band_cell_w {
                        // Skip any body cell that spans across two distinct header column anchors.
                        let bridges_headers = header_anchors.as_ref().is_some_and(|anchors| {
                            anchors
                                .iter()
                                .filter(|&&(hx0, hx1)| x1.min(hx1) - x0.max(hx0) > 0.5)
                                .count()
                                >= 2
                        });
                        if !bridges_headers {
                            col_intervals.push((*x0, *x1));
                        }
                    }
                }
            }
        }

        // 3. Build aligned column bands by projecting strictly overlapping `[x0, x1]` intervals
        col_intervals.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
        let mut discovered: Vec<(f32, f32)> = Vec::new();
        for (x0, x1) in col_intervals {
            if let Some(last) = discovered.last_mut()
                && x0 < last.1 - 0.5
            {
                let would_merge_headers = header_anchors.as_ref().is_some_and(|anchors| {
                    let merged = (last.0, last.1.max(x1));
                    anchors
                        .iter()
                        .filter(|&&(hx0, hx1)| merged.1.min(hx1) - merged.0.max(hx0) > 0.5)
                        .count()
                        >= 2
                });
                if !would_merge_headers {
                    last.1 = last.1.max(x1);
                } else {
                    discovered.push((x0, x1));
                }
            } else {
                discovered.push((x0, x1));
            }
        }
        discovered
    };

    if col_bands.len() < 2 {
        let max_c = line_cells.iter().map(Vec::len).max().unwrap_or(1);
        let _ = check_grid_budget_within(line_cells.len(), max_c, remaining_cells)?;
        return Ok((
            line_cells
                .into_iter()
                .map(|r| r.into_iter().map(|(_, _, t)| t).collect())
                .collect(),
            col_bands,
        ));
    }

    // Enforce cumulative dense-matrix budget BEFORE allocation (COS 1-1 + COS P0-03)!
    let _ = check_grid_budget_within(line_cells.len(), col_bands.len(), remaining_cells)?;

    // 4. Snap EVERY cell (including single-cell rows!) by horizontal overlap first, then nearest
    //    band center — separating overlap vs distance comparisons cleanly (COS 2-2).
    let mut grid: Vec<Vec<String>> = Vec::with_capacity(line_cells.len());
    for row in line_cells {
        let mut r = vec![String::new(); col_bands.len()];
        for (x0, x1, text) in row {
            let cx = (x0 + x1) * 0.5;
            let mut best_overlap_col: Option<(usize, f32)> = None;
            let mut best_dist_col = 0usize;
            let mut best_dist = f32::INFINITY;
            for (ci, &(bx0, bx1)) in col_bands.iter().enumerate() {
                let overlap = x1.min(bx1) - x0.max(bx0);
                if overlap > 0.0 && best_overlap_col.is_none_or(|(_, cur)| overlap > cur) {
                    best_overlap_col = Some((ci, overlap));
                }
                let dist = (cx - (bx0 + bx1) * 0.5).abs();
                if dist < best_dist {
                    best_dist = dist;
                    best_dist_col = ci;
                }
            }
            let target_col = best_overlap_col.map_or(best_dist_col, |(ci, _)| ci);
            if r[target_col].is_empty() {
                r[target_col] = text;
            } else {
                r[target_col].push(' ');
                r[target_col].push_str(&text);
            }
        }
        grid.push(r);
    }

    // Drop trailing completely empty columns ONLY when discovering fresh bands (preserve exact
    // width when aligned to `forced_bands` on continuation pages!).
    if forced_bands.is_none() {
        let max_nonempty = grid
            .iter()
            .filter_map(|r| r.iter().rposition(|c| !c.trim().is_empty()))
            .max()
            .map_or(0, |i| i + 1);
        if max_nonempty > 0 {
            for r in &mut grid {
                r.truncate(max_nonempty);
            }
            let mut trimmed_bands = col_bands;
            trimmed_bands.truncate(max_nonempty);
            return Ok((grid, trimmed_bands));
        }
    }
    Ok((grid, col_bands))
}

fn find_best_boq_header_row(rows: &[Vec<String>]) -> Option<usize> {
    for (idx, r) in rows.iter().enumerate() {
        let mut hits = 0usize;
        for cell in r {
            if !matches!(classify_header_cell(cell), ColRole::Other | ColRole::Note) {
                hits += 1;
            }
        }
        if hits >= 3 {
            return Some(idx);
        }
    }
    None
}

fn header_role_signature(header: &[String]) -> Vec<ColRole> {
    header.iter().map(|c| classify_header_cell(c)).collect()
}

/// Attempt to remap a continuation page's columns onto the base BOQ column schema when column
/// order differs across pages (e.g. `수량` and `단가` swapped — COS 2-3).
fn build_column_remap(
    base_roles: &[ColRole],
    page_roles: &[ColRole],
) -> Option<Vec<Option<usize>>> {
    let mut map = Vec::with_capacity(base_roles.len());
    let mut used = vec![false; page_roles.len()];
    for &br in base_roles {
        if br == ColRole::Other {
            map.push(None);
            continue;
        }
        let found = page_roles
            .iter()
            .enumerate()
            .find(|(idx, r)| !used[*idx] && **r == br)
            .map(|(idx, _)| idx);
        if let Some(pidx) = found {
            used[pidx] = true;
            map.push(Some(pidx));
        } else if br.is_numeric_boq_col() || br == ColRole::Name {
            return None; // Essential BOQ column missing on continuation page -> incompatible schema
        } else {
            map.push(None);
        }
    }
    // Reject if the continuation page has extra unmapped essential BOQ columns
    for (idx, &pr) in page_roles.iter().enumerate() {
        if !used[idx] && (pr.is_numeric_boq_col() || pr == ColRole::Name) {
            return None;
        }
    }
    Some(map)
}

fn remap_row(row: &[String], col_map: &[Option<usize>]) -> Vec<String> {
    col_map
        .iter()
        .map(|opt| {
            opt.and_then(|idx| row.get(idx))
                .cloned()
                .unwrap_or_default()
        })
        .collect()
}

fn boq_header_quality_score(rows: &[Vec<String>]) -> (usize, usize) {
    let Some(hdr_idx) = find_best_boq_header_row(rows) else {
        return (0, 0);
    };
    let hdr = &rows[hdr_idx];
    let mut non_other = 0usize;
    let mut distinct_roles = Vec::new();
    for cell in hdr {
        let role = classify_header_cell(cell);
        if !matches!(role, ColRole::Other) {
            non_other += 1;
            if !distinct_roles.contains(&role) {
                distinct_roles.push(role);
            }
        }
    }
    (distinct_roles.len(), non_other)
}

fn is_bare_page_footer_row(row: &[String]) -> bool {
    let non_empty: Vec<&str> = row
        .iter()
        .map(String::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if non_empty.len() != 1 {
        return false;
    }
    let t = non_empty[0];
    if t.starts_with("ArchOS Local BOQ Printout | Page ") {
        return true;
    }
    let compact: String = t.chars().filter(|c| !c.is_whitespace()).collect();
    let lower = compact.to_ascii_lowercase();
    // Matches `- 1 -`, `1 / 3`, `[1]`, `Page 2 / 3`, `page2of3`, `P.2`, `2/3페이지`
    if lower.len() <= 24 {
        let stripped = lower
            .trim_start_matches("page")
            .trim_start_matches("p.")
            .trim_end_matches("페이지")
            .replace("of", "/");
        let has_digit = stripped.bytes().any(|b| b.is_ascii_digit());
        if has_digit
            && stripped
                .chars()
                .all(|c| c.is_ascii_digit() || matches!(c, '/' | '-' | '[' | ']' | '(' | ')' | '.'))
        {
            return true;
        }
    }
    false
}

fn is_page_carryover_row(row: &[String], roles: &[ColRole]) -> bool {
    let name_idx = roles.iter().position(|r| *r == ColRole::Name);
    let Some(idx) = name_idx else {
        return false;
    };
    let raw_name = row.get(idx).map(String::as_str).unwrap_or("");
    let compact: String = raw_name.chars().filter(|c| !c.is_whitespace()).collect();
    matches!(
        compact.as_str(),
        "전페이지이월" | "다음페이지이월" | "전면이월" | "차면이월" | "전쪽이월" | "다음쪽이월"
    )
}

fn is_trade_section_heading(text: &str) -> bool {
    let t = text.trim();
    if t.is_empty() {
        return false;
    }
    if t.starts_with('[') && t.ends_with(']') {
        return true;
    }
    if t.starts_with('제') && (t.contains("장") || t.contains("공종")) {
        return true;
    }
    // Numbered section headers: `1. 토공사`, `2) 기계설비`, `Ⅰ. 건축공사`
    let mut chars = t.chars();
    if let Some(first) = chars.next() {
        if first.is_ascii_digit() {
            let after_digits = chars
                .as_str()
                .trim_start_matches(|c: char| c.is_ascii_digit());
            if after_digits.starts_with('.') || after_digits.starts_with(')') {
                return true;
            }
        } else if matches!(
            first,
            'Ⅰ' | 'Ⅱ' | 'Ⅲ' | 'Ⅳ' | 'Ⅴ' | '가' | '나' | '다' | '라'
        ) && let Some(next) = chars.next()
            && matches!(next, '.' | ')')
        {
            return true;
        }
    }
    false
}

fn row_has_numeric_or_unit(row: &[String], roles: &[ColRole]) -> bool {
    roles.iter().enumerate().any(|(i, role)| {
        (role.is_numeric_boq_col() || *role == ColRole::Unit)
            && row.get(i).is_some_and(|c| !c.trim().is_empty())
    })
}

/// COS audit `2eb73ebf` P1-06: classify subtotal/total rows so wrapped continuation lines NEVER
/// merge into summary rows as if they were ordinary BOQ items.
fn is_subtotal_or_total_row(row: &[String], roles: &[ColRole]) -> bool {
    const BRACKETS: &str = "[]()<>【】〔〕「」";
    let check_text = |raw: &str| {
        let compact: String = raw
            .chars()
            .filter(|c| !c.is_whitespace() && !BRACKETS.contains(*c))
            .collect();
        if compact.is_empty() {
            return false;
        }
        let lower = compact.to_ascii_lowercase();
        matches!(
            lower.as_str(),
            "소계"
                | "합계"
                | "총계"
                | "총합계"
                | "계"
                | "공종계"
                | "공사계"
                | "subtotal"
                | "total"
                | "grandtotal"
        ) || lower.ends_with("소계")
            || lower.ends_with("합계")
            || lower.ends_with("총계")
            || lower.ends_with("공종계")
    };
    if let Some(nc) = roles.iter().position(|r| *r == ColRole::Name)
        && row.get(nc).is_some_and(|s| check_text(s))
    {
        return true;
    }
    roles.iter().enumerate().any(|(i, role)| {
        !role.is_numeric_boq_col()
            && *role != ColRole::Unit
            && row.get(i).is_some_and(|s| check_text(s))
    })
}

/// Stitch 2-line wrapped Korean item descriptions or specs onto their owning BOQ item row within
/// a SINGLE page body slice (never crossing page boundaries or merging onto subtotal/total rows —
/// COS audit `2eb73ebf` P1-06).
fn stitch_wrapped_boq_page_rows(rows: Vec<Vec<String>>, roles: &[ColRole]) -> Vec<Vec<String>> {
    if rows.is_empty() {
        return rows;
    }
    let name_col = roles.iter().position(|r| *r == ColRole::Name);
    let spec_col = roles.iter().position(|r| *r == ColRole::Spec);
    let Some(nc) = name_col else {
        return rows;
    };

    let mut out: Vec<Vec<String>> = Vec::with_capacity(rows.len());
    let mut pending_prefix: Option<(String, String)> = None;
    for row in rows {
        if is_page_carryover_row(&row, roles) {
            continue;
        }
        let has_nums = row_has_numeric_or_unit(&row, roles);
        let is_summary = is_subtotal_or_total_row(&row, roles);
        let name_txt = row.get(nc).map(String::as_str).unwrap_or("").trim();
        let spec_txt = spec_col
            .and_then(|sc| row.get(sc))
            .map(String::as_str)
            .unwrap_or("")
            .trim();
        let has_other_text = roles.iter().enumerate().any(|(i, role)| {
            !matches!(role, ColRole::Name | ColRole::Spec)
                && row.get(i).is_some_and(|c| !c.trim().is_empty())
        });

        let is_text_only_continuation =
            !has_nums && !has_other_text && (!name_txt.is_empty() || !spec_txt.is_empty());

        if is_text_only_continuation && !is_summary && !is_trade_section_heading(name_txt) {
            let prev_is_item = out.last().is_some_and(|prev| {
                row_has_numeric_or_unit(prev, roles) && !is_subtotal_or_total_row(prev, roles)
            });
            let is_spec_only = name_txt.is_empty() && !spec_txt.is_empty();
            let looks_like_suffix = name_txt.starts_with(['(', '[', '-', '+', '·', '※']);

            if prev_is_item
                && (is_spec_only || looks_like_suffix)
                && let Some(prev) = out.last_mut()
            {
                if !name_txt.is_empty() && nc < prev.len() {
                    if !prev[nc].is_empty() {
                        prev[nc].push(' ');
                    }
                    prev[nc].push_str(name_txt);
                }
                if !spec_txt.is_empty()
                    && let Some(sc) = spec_col
                    && sc < prev.len()
                {
                    if !prev[sc].is_empty() {
                        prev[sc].push(' ');
                    }
                    prev[sc].push_str(spec_txt);
                }
                continue;
            }
            if !prev_is_item && pending_prefix.is_none() {
                // Text-only line before an item (bottom-line numbers): hold as prefix for next item.
                pending_prefix = Some((name_txt.to_owned(), spec_txt.to_owned()));
                continue;
            }
        }

        if let Some((pre_name, pre_spec)) = pending_prefix.take() {
            if has_nums && !is_summary {
                let mut merged = row;
                if !pre_name.is_empty() && nc < merged.len() {
                    merged[nc] = if merged[nc].trim().is_empty() {
                        pre_name
                    } else {
                        format!("{pre_name} {}", merged[nc].trim())
                    };
                }
                if !pre_spec.is_empty()
                    && let Some(sc) = spec_col
                    && sc < merged.len()
                {
                    merged[sc] = if merged[sc].trim().is_empty() {
                        pre_spec
                    } else {
                        format!("{pre_spec} {}", merged[sc].trim())
                    };
                }
                out.push(merged);
                continue;
            } else {
                // Next row wasn't a regular item (e.g. subtotal/total/heading) -> emit held row unmodified.
                let mut restored = vec![String::new(); roles.len().max(row.len())];
                if nc < restored.len() {
                    restored[nc] = pre_name;
                }
                if let Some(sc) = spec_col
                    && sc < restored.len()
                {
                    restored[sc] = pre_spec;
                }
                out.push(restored);
            }
        }

        out.push(row);
    }

    if let Some((pre_name, pre_spec)) = pending_prefix.take() {
        let mut restored = vec![String::new(); roles.len()];
        if nc < restored.len() {
            restored[nc] = pre_name;
        }
        if let Some(sc) = spec_col
            && sc < restored.len()
        {
            restored[sc] = pre_spec;
        }
        out.push(restored);
    }

    out
}

fn count_monotonic_band_matches(
    bands: &[(f32, f32)],
    ref_bands: &[(f32, f32)],
    dx: f32,
    tol: f32,
) -> usize {
    let mut matched = 0usize;
    let mut next_ref = 0usize;
    for &(bx0, bx1) in bands {
        let mut found = None;
        for (ri, &(rx0, rx1)) in ref_bands.iter().enumerate().skip(next_ref) {
            if (bx0 - (rx0 + dx)).abs() <= tol || (bx1 - (rx1 + dx)).abs() <= tol {
                found = Some(ri);
                break;
            }
        }
        if let Some(ri) = found {
            matched += 1;
            next_ref = ri + 1;
        }
    }
    matched
}

/// COS audit `2eb73ebf` P1-05: detect a genuine uniform odd/even binding-margin x-shift
/// (`10 < |dx| <= 80`) ONLY when ALL present bands (`>= 3`) align monotonically across multiple
/// columns AND strictly beat zero-shift (`dx = 0`), preventing a blank first column on a
/// continuation page from falsely shifting the reference column bands.
fn compute_verified_uniform_x_shift(bands: &[(f32, f32)], ref_bands: &[(f32, f32)]) -> Option<f32> {
    if bands.len() < 3 || ref_bands.len() < 3 || bands.len() > ref_bands.len() {
        return None;
    }
    let zero_matches = count_monotonic_band_matches(bands, ref_bands, 0.0, 10.0);
    if zero_matches == bands.len() {
        return None;
    }
    let mut best: Option<(usize, f32)> = None;
    for &(bx0, _) in bands.iter().take(2) {
        for &(rx0, _) in ref_bands.iter().take(3) {
            let dx = bx0 - rx0;
            if dx.abs() <= 10.0 || dx.abs() > 80.0 || !dx.is_finite() {
                continue;
            }
            let shifted_matches = count_monotonic_band_matches(bands, ref_bands, dx, 8.0);
            if shifted_matches == bands.len() && shifted_matches > zero_matches {
                let replace = best.is_none_or(|(best_m, best_dx)| {
                    shifted_matches > best_m
                        || (shifted_matches == best_m && dx.abs() < best_dx.abs())
                });
                if replace {
                    best = Some((shifted_matches, dx));
                }
            }
        }
    }
    best.map(|(_, dx)| dx)
}

/// Extract construction tables from a text-based PDF into a deterministic `.xlsx` workbook
/// AND automatically verify the converted BOQ with 60-digit Exact Decimal (`inspect_xlsx_health`).
pub fn extract_pdf_to_boq_xlsx(
    pdf_bytes: &[u8],
    file_name: &str,
) -> Result<PdfToExcelBundle, PdfBoqError> {
    validate_pdf_header(pdf_bytes)?;
    let safe_file_name = sanitize_doc_name(file_name, "upload.pdf");
    let file_sha256 = sha256_hex(pdf_bytes);
    let byte_size = pdf_bytes.len() as u64;

    let doc = PdfDocument::from_bytes(pdf_bytes.to_vec())
        .map_err(|e| PdfBoqError::Pdf(format!("PDF 열기 실패: {e}")))?;
    let page_count = doc
        .page_count()
        .map_err(|e| PdfBoqError::Pdf(format!("페이지 수 조회 실패: {e}")))?;
    if page_count == 0 {
        return Err(PdfBoqError::Invalid(
            "페이지가 없는 빈 PDF입니다".to_owned(),
        ));
    }
    if page_count > MAX_PDF_PAGES {
        return Err(PdfBoqError::Invalid(format!(
            "최대 처리 가능 페이지 수({MAX_PDF_PAGES})를 초과했습니다: {page_count}p"
        )));
    }

    let mut warnings = Vec::new();
    let mut total_text_chars = 0usize;
    let mut total_spans = 0usize;
    let mut total_glyph_chars = 0usize;
    let mut cumulative_rows = 0usize;
    let mut cumulative_cells = 0usize;
    let mut unextracted_pages: Vec<usize> = Vec::new();
    let mut extracted_tables: Vec<(usize, Vec<Vec<String>>)> = Vec::new();
    let mut ref_boq_bands: Option<Vec<(f32, f32)>> = None;
    let mut used_spatial_table = false;
    let mut used_span_cluster = false;

    for p in 0..page_count {
        let remaining_rows = MAX_TOTAL_ROWS.saturating_sub(cumulative_rows);
        let remaining_cells = MAX_TOTAL_CELLS.saturating_sub(cumulative_cells);
        let spans = doc
            .extract_spans(p)
            .map_err(|e| PdfBoqError::Pdf(format!("{}페이지 텍스트 추출 실패: {e}", p + 1)))?;
        total_spans = total_spans.saturating_add(spans.len());
        if total_spans > MAX_TOTAL_SPANS {
            return Err(PdfBoqError::Invalid(format!(
                "SPAN_LIMIT_EXCEEDED: 전체 span 수({total_spans})가 상한({MAX_TOTAL_SPANS})을 초과했습니다"
            )));
        }

        let page_chars: usize = spans
            .iter()
            .map(|s| s.text.chars().filter(|c| !c.is_whitespace()).count())
            .sum();
        total_text_chars = total_text_chars.saturating_add(page_chars);

        // Treat empty pages OR pages with only a bare page number (<= 4 non-ws chars) as unextractable
        // potential scanned pages (COS 3-8 partial scan detection).
        if page_chars == 0 {
            unextracted_pages.push(p + 1);
            continue;
        }

        let raw_chars = doc.extract_chars(p).ok().filter(|c| !c.is_empty());
        if let Some(ref chs) = raw_chars {
            total_glyph_chars = total_glyph_chars.saturating_add(chs.len());
            if total_glyph_chars > MAX_TOTAL_CHARS {
                return Err(PdfBoqError::Invalid(format!(
                    "CHAR_LIMIT_EXCEEDED: 전체 문자 수({total_glyph_chars})가 상한({MAX_TOTAL_CHARS})을 초과했습니다"
                )));
            }
        }

        let (mut clustered, bands) = if let Some(ref chs) = raw_chars {
            cluster_chars_to_rows_with_bands(chs, None, remaining_rows, remaining_cells)?
        } else {
            cluster_spans_to_rows_with_bands(&spans, None, remaining_rows, remaining_cells)?
        };
        let clustered_has_boq = find_best_boq_header_row(&clustered).is_some();
        if clustered_has_boq && ref_boq_bands.is_none() && bands.len() >= 3 {
            ref_boq_bands = Some(bands);
        } else if !clustered_has_boq && let Some(ref rb) = ref_boq_bands {
            // Align headerless continuation pages to reference BOQ header x-bands (compensating for
            // verified multi-column uniform odd/even binding-margin x-shifts — COS P1-05).
            let shifted_bands: Option<Vec<(f32, f32)>> =
                compute_verified_uniform_x_shift(&bands, rb)
                    .map(|dx| rb.iter().map(|&(x0, x1)| (x0 + dx, x1 + dx)).collect());
            let target_bands = shifted_bands.as_deref().unwrap_or(rb.as_slice());
            let (aligned, _) = if let Some(ref chs) = raw_chars {
                cluster_chars_to_rows_with_bands(
                    chs,
                    Some(target_bands),
                    remaining_rows,
                    remaining_cells,
                )?
            } else {
                cluster_spans_to_rows_with_bands(
                    &spans,
                    Some(target_bands),
                    remaining_rows,
                    remaining_cells,
                )?
            };
            if !aligned.is_empty() {
                clustered = aligned;
            }
        }

        let mut spatial_tables: Vec<Vec<Vec<String>>> = Vec::new();
        let mut spatial_budget_rows = cumulative_rows;
        let mut spatial_budget_cells = cumulative_cells;
        if let Ok(tables) = doc.extract_tables(p) {
            for t in tables {
                if t.rows.len() >= 2 && t.col_count >= 2 {
                    let (nr, nc) = check_cumulative_grid_budget(
                        spatial_budget_rows,
                        spatial_budget_cells,
                        t.rows.len(),
                        t.col_count,
                    )?;
                    spatial_budget_rows = nr;
                    spatial_budget_cells = nc;
                    let rows: Vec<Vec<String>> = t
                        .rows
                        .into_iter()
                        .map(|r| {
                            r.cells
                                .into_iter()
                                .map(|c| c.text.trim().to_owned())
                                .collect()
                        })
                        .filter(|r: &Vec<String>| r.iter().any(|c| !c.is_empty()))
                        .collect();
                    if rows.len() >= 2 {
                        spatial_tables.push(rows);
                    }
                }
            }
        }
        let spatial_has_boq = spatial_tables
            .iter()
            .any(|t| find_best_boq_header_row(t).is_some());
        let spatial_rows: usize = spatial_tables.iter().map(Vec::len).sum();
        let spatial_chars: usize = spatial_tables
            .iter()
            .flat_map(|t| t.iter())
            .flat_map(|r| r.iter())
            .map(|c| c.chars().filter(|ch| !ch.is_whitespace()).count())
            .sum();

        // Only prefer spatial table when it captures >= 90% of page text characters, does NOT
        // fuse columns compared to coordinate clustering (`spatial_score >= clustered_score`),
        // AND NEVER discards reference-band-aligned headerless continuation rows (COS Audit #5 P1-05).
        let clustered_score = boq_header_quality_score(&clustered);
        let spatial_score = spatial_tables
            .iter()
            .map(|t| boq_header_quality_score(t))
            .max()
            .unwrap_or((0, 0));
        let used_ref_band_continuation = !clustered_has_boq && ref_boq_bands.is_some();
        let prefer_spatial = !spatial_tables.is_empty()
            && !(used_ref_band_continuation && !spatial_has_boq)
            && (spatial_has_boq || !clustered_has_boq)
            && (!clustered_has_boq || spatial_score >= clustered_score)
            && spatial_rows >= 2
            && spatial_chars.saturating_mul(10) >= page_chars.saturating_mul(9);

        if prefer_spatial {
            for st in spatial_tables {
                let cols = st.iter().map(Vec::len).max().unwrap_or(0);
                let (nr, nc) = check_cumulative_grid_budget(
                    cumulative_rows,
                    cumulative_cells,
                    st.len(),
                    cols,
                )?;
                cumulative_rows = nr;
                cumulative_cells = nc;
                extracted_tables.push((p + 1, st));
            }
            used_spatial_table = true;
        } else if !clustered.is_empty() {
            // Detect single bare page-number line on an otherwise scanned page (COS 3-8)
            if clustered.len() == 1 && is_bare_page_footer_row(&clustered[0]) {
                unextracted_pages.push(p + 1);
            } else {
                let cols = clustered.iter().map(Vec::len).max().unwrap_or(0);
                let (nr, nc) = check_cumulative_grid_budget(
                    cumulative_rows,
                    cumulative_cells,
                    clustered.len(),
                    cols,
                )?;
                cumulative_rows = nr;
                cumulative_cells = nc;
                extracted_tables.push((p + 1, clustered));
                used_span_cluster = true;
            }
        } else if !spatial_tables.is_empty() {
            for st in spatial_tables {
                let cols = st.iter().map(Vec::len).max().unwrap_or(0);
                let (nr, nc) = check_cumulative_grid_budget(
                    cumulative_rows,
                    cumulative_cells,
                    st.len(),
                    cols,
                )?;
                cumulative_rows = nr;
                cumulative_cells = nc;
                extracted_tables.push((p + 1, st));
            }
            used_spatial_table = true;
        } else {
            unextracted_pages.push(p + 1);
        }
    }

    // COS T1-21: never swallow ArchPDF extraction errors into silent `None`!
    let (embedded_ccase_status, embedded_ccase_proof) = match extract_ccase_from_pdf(pdf_bytes) {
        Ok(Some(proof)) if proof.valid => ("PRESENT_VALID".to_owned(), Some(proof)),
        Ok(Some(proof)) => {
            warnings.push(format!(
                "ArchPDF 첨부 증명서 무결성 실패: {}",
                proof.errors.join(" | ")
            ));
            ("PRESENT_INVALID".to_owned(), Some(proof))
        }
        Ok(None) => ("ABSENT".to_owned(), None),
        Err(e) => {
            warnings.push(format!("ArchPDF 첨부 증명서 검사 오류(차단됨): {e}"));
            ("EXTRACTION_FAILED".to_owned(), None)
        }
    };

    // Fail-closed on completely scanned image-only PDFs (NEVER fabricate an empty Excel sheet!)
    if total_text_chars == 0 || extracted_tables.is_empty() {
        warnings.push(
            "텍스트 레이어가 없는 스캔 이미지 PDF입니다. 허위 빈 엑셀을 생성하지 않고 중단했습니다(로컬 OCR 필요)."
                .to_owned(),
        );
        return Ok(PdfToExcelBundle {
            report: PdfToExcelReport {
                format: PDF_TO_EXCEL_FORMAT.to_owned(),
                official_notice: OFFICIAL_NOTICE.to_owned(),
                status: "SCANNED_IMAGE_ONLY".to_owned(),
                file_name: safe_file_name,
                file_sha256,
                byte_size,
                page_count,
                unextracted_page_count: page_count,
                text_char_count: total_text_chars,
                extraction_method: "NONE_SCANNED_IMAGE".to_owned(),
                table_count: 0,
                row_count: 0,
                column_count: 0,
                xlsx_file_name: None,
                xlsx_sha256: None,
                warnings,
                preview_rows: Vec::new(),
                health_check: None,
                embedded_ccase_status,
                embedded_ccase_proof,
            },
            xlsx_bytes: None,
        });
    }

    if !unextracted_pages.is_empty() {
        let page_list: Vec<String> = unextracted_pages.iter().map(|p| format!("{p}p")).collect();
        warnings.push(format!(
            "부분 스캔/빈 페이지 감지: {}에서 텍스트 표를 추출하지 못했습니다. 전체 누락 여부를 반드시 수동 확인하세요.",
            page_list.join(", ")
        ));
    }

    // Schema-checked multi-page table merging (COS 2-3):
    // - Preserve earlier non-BOQ cover/header pages in `meta_rows` (never discard!)
    // - Compare continuation page column roles; remap swapped columns cleanly or isolate onto a
    //   separate sheet with an explicit `SCHEMA_MISMATCH` warning.
    let mut meta_rows: Vec<Vec<String>> = Vec::new();
    let mut boq_rows: Vec<Vec<String>> = Vec::new();
    let mut base_roles: Option<Vec<ColRole>> = None;
    let mut overflow_sheets: Vec<(String, Vec<Vec<String>>)> = Vec::new();
    let mut schema_mismatch_detected = false;

    for (page_num, tbl) in &extracted_tables {
        let filtered: Vec<Vec<String>> = tbl
            .iter()
            .filter(|r| !is_bare_page_footer_row(r))
            .cloned()
            .collect();
        if filtered.is_empty() {
            continue;
        }
        if let Some(hdr_idx) = find_best_boq_header_row(&filtered) {
            let page_roles = header_role_signature(&filtered[hdr_idx]);
            if base_roles.is_none() {
                // Move any prior non-BOQ rows into `meta_rows` instead of discarding them!
                if !boq_rows.is_empty() {
                    meta_rows.append(&mut boq_rows);
                }
                if hdr_idx > 0 {
                    meta_rows.extend(filtered[..hdr_idx].iter().cloned());
                }
                base_roles = Some(page_roles.clone());
                boq_rows.push(filtered[hdr_idx].clone());
                boq_rows.extend(stitch_wrapped_boq_page_rows(
                    filtered[hdr_idx + 1..].to_vec(),
                    &page_roles,
                ));
            } else if let Some(ref base) = base_roles {
                if *base == page_roles {
                    boq_rows.extend(stitch_wrapped_boq_page_rows(
                        filtered[hdr_idx + 1..].to_vec(),
                        base,
                    ));
                } else if let Some(col_map) = build_column_remap(base, &page_roles) {
                    warnings.push(format!(
                        "{page_num}페이지 열 순서가 기준 페이지와 달라 기준 머리글 스키마로 자동 재배치했습니다."
                    ));
                    let remapped: Vec<Vec<String>> = filtered
                        .iter()
                        .skip(hdr_idx + 1)
                        .map(|row| remap_row(row, &col_map))
                        .collect();
                    boq_rows.extend(stitch_wrapped_boq_page_rows(remapped, base));
                } else {
                    schema_mismatch_detected = true;
                    warnings.push(format!(
                        "{page_num}페이지 표 열 스키마가 기준 페이지와 호환되지 않아 별도 시트(추출표_P{page_num})로 분리했습니다."
                    ));
                    overflow_sheets.push((format!("추출표_P{page_num}"), filtered));
                }
            }
        } else if let Some(ref base) = base_roles {
            // Continuation page without repeated header: require compatible column width
            let max_c = filtered.iter().map(Vec::len).max().unwrap_or(0);
            if max_c <= base.len() {
                boq_rows.extend(stitch_wrapped_boq_page_rows(filtered, base));
            } else {
                schema_mismatch_detected = true;
                warnings.push(format!(
                    "{page_num}페이지 열 개수({max_c})가 기준 머리글({})과 달라 별도 시트(추출표_P{page_num})로 분리했습니다.",
                    base.len()
                ));
                overflow_sheets.push((format!("추출표_P{page_num}"), filtered));
            }
        } else {
            boq_rows.extend(filtered);
        }
    }

    let row_count = boq_rows.len();
    let column_count = boq_rows.iter().map(Vec::len).max().unwrap_or(0);
    check_grid_budget(row_count, column_count)?;

    let preview_rows: Vec<Vec<String>> = boq_rows.iter().take(25).cloned().collect();

    // Apply numeric normalization ONLY to numeric BOQ columns when header schema is known (COS 2-4)
    let cell_grid: Vec<Vec<CellVal>> = boq_rows
        .iter()
        .enumerate()
        .map(|(r_idx, r)| {
            r.iter()
                .enumerate()
                .map(|(c_idx, c)| {
                    let allow_num = if let Some(ref roles) = base_roles {
                        r_idx > 0
                            && roles
                                .get(c_idx)
                                .copied()
                                .unwrap_or(ColRole::Other)
                                .is_numeric_boq_col()
                    } else {
                        true
                    };
                    to_cell_val(c, allow_num)
                })
                .collect()
        })
        .collect();

    let mut owned_sheets: Vec<(String, Vec<Vec<CellVal>>)> =
        vec![("추출내역서".to_owned(), cell_grid)];
    if !meta_rows.is_empty() {
        let meta_grid: Vec<Vec<CellVal>> = meta_rows
            .iter()
            .map(|r| r.iter().map(|c| to_cell_val(c, false)).collect())
            .collect();
        owned_sheets.push(("PDF_머리글".to_owned(), meta_grid));
    }
    for (sname, rows) in overflow_sheets {
        let max_c = rows.iter().map(Vec::len).max().unwrap_or(0);
        check_grid_budget(rows.len(), max_c)?;
        let grid: Vec<Vec<CellVal>> = rows
            .iter()
            .map(|r| r.iter().map(|c| to_cell_val(c, false)).collect())
            .collect();
        owned_sheets.push((sname, grid));
    }

    let borrowed_sheets: Vec<(&str, Vec<Vec<CellVal>>)> = owned_sheets
        .iter()
        .map(|(n, g)| (n.as_str(), g.clone()))
        .collect();

    let xlsx_bytes = write_xlsx_sheets(&borrowed_sheets)?;
    if xlsx_bytes.len() > MAX_XLSX_OUTPUT_BYTES {
        return Err(PdfBoqError::Invalid(format!(
            "XLSX_OUTPUT_LIMIT_EXCEEDED: 생성된 .xlsx 크기({})가 상한(32 MiB)을 초과했습니다",
            xlsx_bytes.len()
        )));
    }
    let xlsx_sha256 = sha256_hex(&xlsx_bytes);
    let base_stem = safe_file_name
        .trim_end_matches(".pdf")
        .trim_end_matches(".PDF");
    let xlsx_file_name = format!("{base_stem}_추출내역서.xlsx");

    // Automatically run 60-digit Exact Decimal BOQ Health Check on the generated `.xlsx`!
    let health_check = match inspect_xlsx_health(&xlsx_bytes, &xlsx_file_name, Some("추출내역서"))
    {
        Ok(rep) => Some(rep),
        Err(e) => {
            warnings.push(format!("자동 내역 검산 생략: {e}"));
            None
        }
    };

    let has_partial_or_mismatch = !unextracted_pages.is_empty() || schema_mismatch_detected;
    let status = if has_partial_or_mismatch {
        "PARTIAL_EXTRACTION_REQUIRES_REVIEW"
    } else if let Some(ref hc) = health_check
        && hc.status == "PARSED"
        && hc.summary.item_count > 0
    {
        if hc.summary.error_count == 0 {
            "CONVERTED_BOQ_VERIFIED"
        } else {
            warnings.push(format!(
                "추출된 내역서 자동 검산에서 산식·총계 오류 {}건이 발견되었습니다. 원본 PDF와 대조해 확인하세요.",
                hc.summary.error_count
            ));
            "CONVERTED_BOQ_WITH_ERRORS"
        }
    } else {
        warnings.push(
            "일반 표로 엑셀 변환을 완료했으나 표준 공사내역서 열(품명·단위·수량·단가·금액)이 모두 자동 매핑되지는 않았습니다. 생성된 .xlsx에서 열 머리글을 확인하세요."
                .to_owned(),
        );
        "CONVERTED_RAW_TABLES"
    };

    let extraction_method = match (used_spatial_table, used_span_cluster) {
        (true, true) => "PDF_OXIDE_HYBRID_TABLE_AND_COORDS",
        (true, false) => "PDF_OXIDE_SPATIAL_TABLE",
        (false, true) => "PDF_OXIDE_COORDINATE_CLUSTERING",
        (false, false) => "NONE",
    };

    Ok(PdfToExcelBundle {
        report: PdfToExcelReport {
            format: PDF_TO_EXCEL_FORMAT.to_owned(),
            official_notice: OFFICIAL_NOTICE.to_owned(),
            status: status.to_owned(),
            file_name: safe_file_name,
            file_sha256,
            byte_size,
            page_count,
            unextracted_page_count: unextracted_pages.len(),
            text_char_count: total_text_chars,
            extraction_method: extraction_method.to_owned(),
            table_count: extracted_tables.len(),
            row_count,
            column_count,
            xlsx_file_name: Some(xlsx_file_name),
            xlsx_sha256: Some(xlsx_sha256),
            warnings,
            preview_rows,
            health_check,
            embedded_ccase_status,
            embedded_ccase_proof,
        },
        xlsx_bytes: Some(xlsx_bytes),
    })
}

fn measure_width(font: Option<&EmbeddedFont>, text: &str, font_size: f32) -> f32 {
    if let Some(f) = font {
        return f.text_width(text, font_size);
    }
    text.chars()
        .map(|c| if c.is_ascii() { 0.52 } else { 1.0 })
        .sum::<f32>()
        * font_size
}

/// Fit text cell (non-numeric) with explicit truncation tracking.
fn fit_text_cell(
    font: Option<&EmbeddedFont>,
    raw: &str,
    font_size: f32,
    max_w: f32,
) -> (String, bool) {
    let trimmed = raw.trim();
    if trimmed.is_empty() || measure_width(font, trimmed, font_size) <= max_w {
        return (trimmed.to_owned(), false);
    }
    let ell = if font.is_some() { "…" } else { "..." };
    let ell_w = measure_width(font, ell, font_size);
    let budget = (max_w - ell_w).max(font_size);
    let mut out = String::new();
    for ch in trimmed.chars() {
        let mut next = out.clone();
        next.push(ch);
        if measure_width(font, &next, font_size) > budget {
            break;
        }
        out.push(ch);
    }
    out.push_str(ell);
    (out, true)
}

/// Fit numeric cell WITHOUT EVER truncating digits (COS 2-5):
/// shrinks font size down to `5.0pt`; if still wider than `max_w`, fails closed with error.
fn fit_numeric_cell_exact(
    font: Option<&EmbeddedFont>,
    raw: &str,
    base_size: f32,
    max_w: f32,
) -> Result<(String, f32), PdfBoqError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok((String::new(), base_size));
    }
    let mut size = base_size;
    while size >= 5.0 {
        if measure_width(font, trimmed, size) <= max_w {
            return Ok((trimmed.to_owned(), size));
        }
        size -= 0.5;
    }
    Err(PdfBoqError::Invalid(format!(
        "NUMERIC_CELL_OVERFLOW: 숫자 셀({trimmed})이 A4 열 너비에 손실 없이 들어가지 않아 PDF 출력을 중단했습니다"
    )))
}

fn fmt_commas(raw: &str) -> String {
    let t = raw.trim();
    if t.is_empty() {
        return "-".to_owned();
    }
    let (neg, body) = match t.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, t),
    };
    let (whole, frac) = match body.split_once('.') {
        Some((w, f)) => (w, Some(f)),
        None => (body, None),
    };
    if !whole.bytes().all(|b| b.is_ascii_digit()) {
        return t.to_owned();
    }
    let mut grouped = String::with_capacity(whole.len() + whole.len() / 3 + 2);
    if neg {
        grouped.push('-');
    }
    for (i, ch) in whole.chars().enumerate() {
        let rem = whole.len() - i;
        if i > 0 && rem.is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    if let Some(f) = frac {
        grouped.push('.');
        grouped.push_str(f);
    }
    grouped
}

#[cfg(target_os = "windows")]
fn load_default_korean_ttf() -> Option<Vec<u8>> {
    for path in [
        r"C:\Windows\Fonts\malgun.ttf",
        r"C:\Windows\Fonts\NanumGothic.ttf",
    ] {
        if let Ok(bytes) = std::fs::read(path)
            && !bytes.is_empty()
        {
            return Some(bytes);
        }
    }
    None
}

#[cfg(not(target_os = "windows"))]
fn load_default_korean_ttf() -> Option<Vec<u8>> {
    None
}

#[derive(Clone, Debug)]
struct PdfCellPlacement {
    x: f32,
    font_size: f32,
    text: String,
}

#[derive(Clone, Debug)]
struct PdfTableRow {
    cells: Vec<PdfCellPlacement>,
    is_total: bool,
}

/// Convert a Construction BOQ `.xlsx` into a clean, verifiable printable A4 PDF using pure-Rust
/// `pdf_oxide::writer::DocumentBuilder` (explicit A4 grid lines, multi-page headers, Korean TTF
/// subsetting, and zero silent numeric truncation).
pub fn export_boq_xlsx_to_pdf(
    xlsx_bytes: &[u8],
    file_name: &str,
    font_bytes: Option<Vec<u8>>,
) -> Result<ExcelToPdfBundle, PdfBoqError> {
    let safe_file_name = sanitize_doc_name(file_name, "boq_upload.xlsx");
    let health = inspect_xlsx_health(xlsx_bytes, &safe_file_name, None)?;
    if health.items.is_empty() {
        return Err(PdfBoqError::Invalid(
            "EMPTY_BOQ_ITEMS: 출력할 파싱 품목이 0건인 내역서는 PDF로 생성할 수 없습니다"
                .to_owned(),
        ));
    }
    let mut warnings = Vec::new();

    // A4 portrait: 595 x 842 pt. Usable table width: 527 pt (x = 34 .. 561).
    // Generous right-gutter on right-aligned numeric cols guarantees >= 16pt separation from
    // the next left-aligned column so PDF span extractors never fuse adjacent cells.
    const TABLE_LEFT: f32 = 34.0;
    const TABLE_WIDTH: f32 = 527.0;
    const TABLE_RIGHT: f32 = TABLE_LEFT + TABLE_WIDTH;
    const COL_WIDTHS: [f32; 7] = [126.0, 76.0, 32.0, 52.0, 72.0, 92.0, 77.0];
    const COL_NUMERIC: [bool; 7] = [false, false, false, true, true, true, false];
    const COL_RIGHT_ALIGN: [bool; 7] = [false, false, false, true, true, true, true];
    const CELL_PAD_LEFT: f32 = 6.0;
    const CELL_PAD_RIGHT_TEXT: f32 = 6.0;
    const CELL_PAD_RIGHT_NUM: f32 = 10.0;
    const HEADER_H: f32 = 20.0;
    const ROW_H: f32 = 18.0;
    const TABLE_FONT_SIZE: f32 = 8.0;
    const BOTTOM_LIMIT: f32 = 46.0;

    let mut col_x = [0.0_f32; 7];
    let mut acc = TABLE_LEFT;
    for (i, &w) in COL_WIDTHS.iter().enumerate() {
        col_x[i] = acc;
        acc += w;
    }

    let resolved_font = font_bytes.or_else(load_default_korean_ttf);
    let embedded_font = match resolved_font {
        Some(ttf) => match EmbeddedFont::from_data(Some("ArchOSBody".to_owned()), ttf) {
            Ok(f) => Some(f),
            Err(e) => {
                warnings.push(format!("한글 TTF 파싱 실패: {e}"));
                None
            }
        },
        None => None,
    };
    let korean_font_embedded = embedded_font.is_some();

    let has_non_ascii = health
        .items
        .iter()
        .any(|it| !it.name.is_ascii() || !it.spec.is_ascii() || !it.unit.is_ascii());
    if has_non_ascii && !korean_font_embedded {
        return Err(PdfBoqError::Invalid(
            "KOREAN_FONT_REQUIRED: 한글/유니코드 내역서를 손실 없이 PDF로 출력하려면 한글 TTF 글꼴이 필요합니다"
                .to_owned(),
        ));
    }

    let font_name = if korean_font_embedded {
        "ArchOSBody"
    } else {
        "Helvetica"
    };

    let mut truncated_text_cells = 0usize;
    let mut prepare_row = |raw_cols: [&str; 7],
                           is_header: bool,
                           is_total: bool|
     -> Result<PdfTableRow, PdfBoqError> {
        let mut cells = Vec::with_capacity(7);
        for i in 0..7 {
            let pad_r = if COL_NUMERIC[i] {
                CELL_PAD_RIGHT_NUM
            } else {
                CELL_PAD_RIGHT_TEXT
            };
            let max_w = (COL_WIDTHS[i] - CELL_PAD_LEFT - pad_r).max(12.0);
            let raw = raw_cols[i].trim();
            if raw.is_empty() {
                continue;
            }
            let (fitted, fsize) = if COL_NUMERIC[i] && !is_header {
                fit_numeric_cell_exact(embedded_font.as_ref(), raw, TABLE_FONT_SIZE, max_w)?
            } else {
                let (t, was_trunc) =
                    fit_text_cell(embedded_font.as_ref(), raw, TABLE_FONT_SIZE, max_w);
                if was_trunc {
                    truncated_text_cells += 1;
                }
                (t, TABLE_FONT_SIZE)
            };
            if fitted.is_empty() {
                continue;
            }
            let text_w = measure_width(embedded_font.as_ref(), &fitted, fsize);
            let x = if COL_RIGHT_ALIGN[i] {
                (col_x[i] + COL_WIDTHS[i] - pad_r - text_w).max(col_x[i] + CELL_PAD_LEFT)
            } else {
                col_x[i] + CELL_PAD_LEFT
            };
            cells.push(PdfCellPlacement {
                x,
                font_size: fsize,
                text: fitted,
            });
        }
        Ok(PdfTableRow { cells, is_total })
    };

    let header_labels = if korean_font_embedded {
        ["품명", "규격", "단위", "수량", "단가", "금액", "비고"]
    } else {
        ["Item", "Spec", "Unit", "Qty", "UnitPrice", "Amount", "Note"]
    };
    let header_row = prepare_row(header_labels, true, false)?;

    let mut body_rows: Vec<PdfTableRow> = Vec::with_capacity(health.items.len() + 1);
    for it in &health.items {
        let unit_price = it
            .total_unit_price
            .as_deref()
            .map(fmt_commas)
            .unwrap_or_else(|| "-".to_owned());
        let declared = it
            .declared_total
            .as_deref()
            .map(fmt_commas)
            .unwrap_or_else(|| "-".to_owned());
        let note = match (korean_font_embedded, it.mismatch_delta.is_some()) {
            (true, true) => "산식불일치",
            (true, false) => "정상",
            (false, true) => "MISMATCH",
            (false, false) => "OK",
        };
        body_rows.push(prepare_row(
            [
                &it.name,
                &it.spec,
                &it.unit,
                &it.quantity,
                &unit_price,
                &declared,
                note,
            ],
            false,
            false,
        )?);
    }

    let total_display = health
        .summary
        .declared_total
        .as_deref()
        .map(fmt_commas)
        .unwrap_or_else(|| fmt_commas(&health.summary.recomputed_total));
    let recomp_display = fmt_commas(&health.summary.recomputed_total);
    let total_label = if korean_font_embedded {
        "합계"
    } else {
        "Total"
    };
    let total_mismatch = health
        .summary
        .total_mismatch_delta
        .as_deref()
        .is_some_and(|d| d != "0");
    let recomp_note = match (korean_font_embedded, total_mismatch) {
        (true, true) => "불일치",
        (true, false) => "일치",
        (false, true) => "DIFF",
        (false, false) => "OK",
    };
    body_rows.push(prepare_row(
        [total_label, "", "", "", "", &total_display, recomp_note],
        false,
        true,
    )?);

    if truncated_text_cells > 0 {
        warnings.push(format!(
            "긴 텍스트 셀 {truncated_text_cells}개가 A4 열 너비에 맞춰 말줄임(…) 처리되었습니다(수량·단가·금액 숫자는 100% 무손실 출력)."
        ));
    }

    let sha_short = health.file_sha256.get(..16).unwrap_or(&health.file_sha256);
    let title_text = if korean_font_embedded {
        "공사내역서 검증 출력본 (ArchOS Wave 1)".to_owned()
    } else {
        "BOQ Verification Printout (ArchOS Wave 1)".to_owned()
    };
    let meta_text = if korean_font_embedded {
        format!(
            "원본: {} | 시트: {} | 재계산: {} | SHA-256: {}",
            health.file_name, health.selected_sheet, recomp_display, sha_short
        )
    } else {
        format!(
            "File: {} | Sheet: {} | Calc: {} | SHA-256: {}",
            health.file_name, health.selected_sheet, recomp_display, sha_short
        )
    };
    let notice_text = if korean_font_embedded {
        OFFICIAL_NOTICE.to_owned()
    } else {
        "Draft verification printout (human review required before submission).".to_owned()
    };

    let mut builder = DocumentBuilder::new()
        .title(&title_text)
        .creator("ArchOS Local BOQ Engine");
    if let Some(ef) = embedded_font {
        builder = builder.register_embedded_font(font_name, ef);
    }

    let grid_line = LineStyle::new(0.45, 0.72, 0.74, 0.78);
    let border_line = LineStyle::new(0.8, 0.28, 0.30, 0.36);

    let mut page_chunks: Vec<Vec<&PdfTableRow>> = Vec::new();
    let mut cur_chunk: Vec<&PdfTableRow> = Vec::new();
    let mut cur_y = 752.0 - HEADER_H;
    for row in &body_rows {
        if cur_y - ROW_H < BOTTOM_LIMIT && !cur_chunk.is_empty() {
            page_chunks.push(cur_chunk);
            cur_chunk = Vec::new();
            cur_y = 804.0 - HEADER_H;
        }
        cur_chunk.push(row);
        cur_y -= ROW_H;
    }
    if !cur_chunk.is_empty() || page_chunks.is_empty() {
        page_chunks.push(cur_chunk);
    }

    let total_pages = page_chunks.len();
    for (page_idx, chunk) in page_chunks.into_iter().enumerate() {
        let mut page = builder.a4_page();

        let table_top = if page_idx == 0 {
            page = page
                .font(font_name, 13.0)
                .at(TABLE_LEFT, 804.0)
                .text(&title_text)
                .font(font_name, 8.0)
                .at(TABLE_LEFT, 787.0)
                .text(&meta_text)
                .font(font_name, 7.5)
                .at(TABLE_LEFT, 773.0)
                .text(&notice_text);
            754.0_f32
        } else {
            804.0_f32
        };

        let header_bottom = table_top - HEADER_H;
        page = page.filled_rect(
            TABLE_LEFT,
            header_bottom,
            TABLE_WIDTH,
            HEADER_H,
            0.91,
            0.92,
            0.95,
        );
        for cell in &header_row.cells {
            page = page
                .font(font_name, cell.font_size)
                .at(cell.x, header_bottom + 6.5)
                .text(&cell.text);
        }
        page = page.stroke_line(
            TABLE_LEFT,
            header_bottom,
            TABLE_RIGHT,
            header_bottom,
            border_line.clone(),
        );

        let mut row_top = header_bottom;
        for row in chunk {
            let row_bottom = row_top - ROW_H;
            if row.is_total {
                page =
                    page.filled_rect(TABLE_LEFT, row_bottom, TABLE_WIDTH, ROW_H, 0.95, 0.95, 0.98);
            }
            for cell in &row.cells {
                page = page
                    .font(font_name, cell.font_size)
                    .at(cell.x, row_bottom + 5.5)
                    .text(&cell.text);
            }
            page = page.stroke_line(
                TABLE_LEFT,
                row_bottom,
                TABLE_RIGHT,
                row_bottom,
                grid_line.clone(),
            );
            row_top = row_bottom;
        }
        let table_bottom = row_top;

        for &vx in &col_x[1..] {
            page = page.stroke_line(vx, table_bottom, vx, table_top, grid_line.clone());
        }
        page = page.stroke_rect(
            TABLE_LEFT,
            table_bottom,
            TABLE_WIDTH,
            table_top - table_bottom,
            border_line.clone(),
        );

        let footer = format!(
            "ArchOS Local BOQ Printout | Page {} / {}",
            page_idx + 1,
            total_pages
        );
        page = page
            .font("Helvetica", 7.0)
            .at(TABLE_LEFT, 24.0)
            .text(&footer);
        page.done();
    }

    let pdf_bytes = builder
        .build()
        .map_err(|e| PdfBoqError::Pdf(format!("PDF 생성 실패: {e}")))?;
    if pdf_bytes.is_empty() {
        return Err(PdfBoqError::Pdf(
            "생성된 PDF 바이트가 비어 있습니다".to_owned(),
        ));
    }
    let pdf_sha256 = sha256_hex(&pdf_bytes);
    let page_count = PdfDocument::from_bytes(pdf_bytes.clone())
        .and_then(|d| d.page_count())
        .unwrap_or(total_pages);

    let stem = safe_file_name
        .trim_end_matches(".xlsx")
        .trim_end_matches(".XLSX");
    let pdf_file_name = format!("{stem}_검증출력본.pdf");

    Ok(ExcelToPdfBundle {
        report: ExcelToPdfReport {
            format: EXCEL_TO_PDF_FORMAT.to_owned(),
            official_notice: OFFICIAL_NOTICE.to_owned(),
            source_file_name: safe_file_name,
            source_sha256: health.file_sha256.clone(),
            pdf_file_name,
            pdf_sha256,
            pdf_byte_size: pdf_bytes.len() as u64,
            page_count,
            korean_font_embedded,
            truncated_text_cells,
            warnings,
            source_health: health,
        },
        pdf_bytes,
    })
}

/// Generate a live demo printable Korean BOQ PDF directly from `arch_boq::samples::build_demo_pack`.
pub fn build_demo_boq_pdf() -> Result<ExcelToPdfBundle, PdfBoqError> {
    let pack = arch_boq::samples::build_demo_pack()?;
    export_boq_xlsx_to_pdf(&pack.before_xlsx, pack.before_name, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use arch_boq::samples::build_demo_pack;

    #[test]
    fn cos_2_4_accounting_negatives_strict_commas_and_leading_zeros() {
        assert_eq!(
            clean_boq_number_cell("₩12,600,000").as_deref(),
            Some("12600000")
        );
        assert_eq!(
            clean_boq_number_cell("-4,400,000원").as_deref(),
            Some("-4400000")
        );
        assert_eq!(
            clean_boq_number_cell("(1,200,000)").as_deref(),
            Some("-1200000")
        );
        assert_eq!(
            clean_boq_number_cell("\u{2212}1,200,000").as_deref(),
            Some("-1200000")
        );
        assert_eq!(
            clean_boq_number_cell("△1,200,000").as_deref(),
            Some("-1200000")
        );
        assert_eq!(clean_boq_number_cell("120.5").as_deref(), Some("120.5"));
        assert_eq!(clean_boq_number_cell("0").as_deref(), Some("0"));
        assert_eq!(clean_boq_number_cell("0.25").as_deref(), Some("0.25"));
        // Malformed comma grouping MUST be rejected (COS 2-4)
        assert_eq!(clean_boq_number_cell("1,2"), None);
        assert_eq!(clean_boq_number_cell("1.2,3"), None);
        assert_eq!(clean_boq_number_cell("12,34"), None);
        // Leading-zero codes MUST remain text (COS 2-4)
        assert_eq!(clean_boq_number_cell("0012"), None);
        // Concrete specs, dates, units, >15 digits MUST remain text
        assert_eq!(clean_boq_number_cell("25-24-15"), None);
        assert_eq!(clean_boq_number_cell("SD400 D13"), None);
        assert_eq!(clean_boq_number_cell("㎡"), None);
        assert_eq!(clean_boq_number_cell("12345678901234567"), None);
    }

    #[test]
    fn rejects_non_pdf_bytes() {
        assert!(extract_pdf_to_boq_xlsx(b"not a pdf", "fake.pdf").is_err());
        assert!(extract_pdf_to_boq_xlsx(b"", "empty.pdf").is_err());
    }

    #[test]
    fn cos_1_1_sparse_cell_budget_blocks_memory_bomb_before_allocation() {
        assert!(check_grid_budget(10_000, 10_000).is_err());
        assert!(check_grid_budget(10, 300).is_err());
        assert!(check_grid_budget(60_000, 5).is_err());
        assert!(check_grid_budget(1_000, 10).is_ok());
    }

    #[test]
    fn cos_2_3_multipage_swapped_columns_are_remapped_not_corrupted() {
        let base = vec![
            ColRole::Name,
            ColRole::Spec,
            ColRole::Unit,
            ColRole::Qty,
            ColRole::UnitPrice,
            ColRole::Amount,
        ];
        // Page 2 swaps Qty and UnitPrice
        let swapped = vec![
            ColRole::Name,
            ColRole::Spec,
            ColRole::Unit,
            ColRole::UnitPrice,
            ColRole::Qty,
            ColRole::Amount,
        ];
        let map = build_column_remap(&base, &swapped);
        assert_eq!(
            map,
            Some(vec![Some(0), Some(1), Some(2), Some(4), Some(3), Some(5)])
        );
        let p2_row = vec![
            "철근".to_owned(),
            "D13".to_owned(),
            "ton".to_owned(),
            "100000".to_owned(), // UnitPrice in col 3
            "10".to_owned(),     // Qty in col 4
            "1000000".to_owned(),
        ];
        if let Some(m) = map {
            let fixed = remap_row(&p2_row, &m);
            assert_eq!(fixed[3], "10"); // Qty restored to col 3
            assert_eq!(fixed[4], "100000"); // UnitPrice restored to col 4
        }
    }

    #[test]
    fn scanned_image_only_pdf_fails_closed_without_fake_excel()
    -> Result<(), Box<dyn std::error::Error>> {
        let blank_pdf = b"%PDF-1.4\n\
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n\
2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n\
3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] >> endobj\n\
xref\n0 4\n0000000000 65535 f \n0000000009 00000 n \n0000000058 00000 n \n0000000115 00000 n \n\
trailer << /Size 4 /Root 1 0 R >>\nstartxref\n187\n%%EOF\n";
        let res = extract_pdf_to_boq_xlsx(blank_pdf, "scan_only.pdf")?;
        assert_eq!(res.report.status, "SCANNED_IMAGE_ONLY");
        assert!(res.xlsx_bytes.is_none());
        assert!(res.report.health_check.is_none());
        assert!(!res.report.warnings.is_empty());
        Ok(())
    }

    #[test]
    fn cos_3_8_partial_scanned_pdf_never_claims_verified() -> Result<(), Box<dyn std::error::Error>>
    {
        // Build a 2-page PDF: Page 1 has clean ASCII BOQ table, Page 2 is a blank scanned page!
        let mut builder = DocumentBuilder::new();
        builder
            .a4_page()
            .font("Helvetica", 9.0)
            .at(40.0, 760.0)
            .text("Item")
            .at(160.0, 760.0)
            .text("Spec")
            .at(240.0, 760.0)
            .text("Unit")
            .at(300.0, 760.0)
            .text("Qty")
            .at(360.0, 760.0)
            .text("UnitPrice")
            .at(440.0, 760.0)
            .text("Amount")
            .at(40.0, 740.0)
            .text("Concrete")
            .at(160.0, 740.0)
            .text("25-24-15")
            .at(240.0, 740.0)
            .text("m3")
            .at(300.0, 740.0)
            .text("10")
            .at(360.0, 740.0)
            .text("1000")
            .at(440.0, 740.0)
            .text("10000")
            .done();
        // Page 2: empty (simulates scanned image page with no text layer)
        builder.a4_page().done();
        let bytes = builder.build()?;

        let extracted = extract_pdf_to_boq_xlsx(&bytes, "mixed_scan.pdf")?;
        assert_eq!(extracted.report.page_count, 2);
        assert_eq!(extracted.report.unextracted_page_count, 1);
        assert_eq!(
            extracted.report.status,
            "PARTIAL_EXTRACTION_REQUIRES_REVIEW"
        );
        assert!(extracted.report.warnings.iter().any(|w| w.contains("2p")));
        Ok(())
    }

    #[test]
    fn cos_2_5_numeric_pdf_cell_never_silently_truncates_with_ellipsis() {
        // Normal huge construction amount (e.g. 999,999,999,999 -> fits via font shrink)
        let ok = fit_numeric_cell_exact(None, "999,999,999,999", 8.0, 84.0);
        assert!(ok.is_ok());
        if let Ok((txt, _)) = ok {
            assert_eq!(txt, "999,999,999,999");
            assert!(!txt.contains('…'));
        }
        // Extreme 45-digit number impossible in 84pt even at 5.0pt MUST fail closed, never truncate!
        let err = fit_numeric_cell_exact(
            None,
            "123,456,789,012,345,678,901,234,567,890,123,456,789",
            8.0,
            84.0,
        );
        assert!(err.is_err());
    }

    #[test]
    fn roundtrip_demo_boq_honestly_reports_errors_and_preserves_item_fields()
    -> Result<(), Box<dyn std::error::Error>> {
        let pack = build_demo_pack()?;
        let src_health = inspect_xlsx_health(&pack.before_xlsx, pack.before_name, None)?;
        let pdf_out = export_boq_xlsx_to_pdf(&pack.before_xlsx, pack.before_name, None)?;
        assert!(pdf_out.pdf_bytes.starts_with(b"%PDF-"));
        assert!(pdf_out.report.page_count >= 1);

        let extracted = extract_pdf_to_boq_xlsx(&pdf_out.pdf_bytes, &pdf_out.report.pdf_file_name)?;
        let xlsx = extracted
            .xlsx_bytes
            .as_ref()
            .ok_or("expected extracted xlsx bytes")?;
        assert!(xlsx.starts_with(b"PK"));
        assert_eq!(extracted.report.unextracted_page_count, 0);

        if pdf_out.report.korean_font_embedded {
            // Demo BOQ intentionally contains formula/total errors -> MUST NOT claim VERIFIED (COS 2-8)!
            assert_eq!(
                extracted.report.status,
                "CONVERTED_BOQ_WITH_ERRORS",
                "method={} preview={:?} hc={:?}",
                extracted.report.extraction_method,
                extracted.report.preview_rows,
                extracted
                    .report
                    .health_check
                    .as_ref()
                    .map(|h| (&h.summary, &h.items))
            );
            let hc = extracted
                .report
                .health_check
                .as_ref()
                .ok_or("expected auto BOQ health check")?;
            assert_eq!(hc.summary.item_count, src_health.summary.item_count);
            assert_eq!(hc.summary.declared_total, src_health.summary.declared_total);
            assert_eq!(hc.summary.recomputed_total, "25820000");
            assert_eq!(hc.summary.error_count, src_health.summary.error_count);
            // Verify item-by-item quantity, unit_price, declared_total, and recomputed_total parity (COS §5)
            for (orig, got) in src_health.items.iter().zip(hc.items.iter()) {
                assert_eq!(got.name, orig.name);
                assert_eq!(got.unit, orig.unit);
                assert_eq!(got.quantity, orig.quantity);
                assert_eq!(got.total_unit_price, orig.total_unit_price);
                assert_eq!(got.declared_total, orig.declared_total);
                assert_eq!(got.recomputed_total, orig.recomputed_total);
            }
        }
        Ok(())
    }

    #[test]
    fn multipage_clean_korean_boq_roundtrip_achieves_verified_status()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut rows: Vec<Vec<CellVal>> = vec![vec![
            CellVal::text("품명"),
            CellVal::text("규격"),
            CellVal::text("단위"),
            CellVal::text("수량"),
            CellVal::text("단가"),
            CellVal::text("금액"),
        ]];
        let mut expected_total: i64 = 0;
        for i in 1..=55 {
            let qty = i as i64;
            let unit_price = 10_000_i64;
            let amt = qty * unit_price;
            expected_total += amt;
            rows.push(vec![
                CellVal::text(format!("철근 배근 공종 {i:02}")),
                CellVal::text("SD400 D13"),
                CellVal::text("ton"),
                CellVal::Num(qty.to_string()),
                CellVal::Num(unit_price.to_string()),
                CellVal::Num(amt.to_string()),
            ]);
        }
        rows.push(vec![
            CellVal::text("합계"),
            CellVal::Empty,
            CellVal::Empty,
            CellVal::Empty,
            CellVal::Empty,
            CellVal::Num(expected_total.to_string()),
        ]);
        let xlsx = write_xlsx_sheets(&[("내역서", rows)])?;
        let pdf_out = export_boq_xlsx_to_pdf(&xlsx, "다중페이지_정상내역서.xlsx", None)?;
        assert!(pdf_out.report.page_count >= 2, "expected >= 2 pages");

        let extracted = extract_pdf_to_boq_xlsx(&pdf_out.pdf_bytes, &pdf_out.report.pdf_file_name)?;
        if pdf_out.report.korean_font_embedded {
            assert_eq!(extracted.report.status, "CONVERTED_BOQ_VERIFIED");
            let hc = extracted
                .report
                .health_check
                .as_ref()
                .ok_or("expected auto BOQ health check")?;
            assert_eq!(hc.summary.item_count, 55);
            assert_eq!(hc.summary.error_count, 0);
            assert_eq!(hc.summary.recomputed_total, expected_total.to_string());
        }
        Ok(())
    }

    #[test]
    fn wave15_archpdf_embeds_and_extracts_ccase_losslessly_and_rejects_forged()
    -> Result<(), Box<dyn std::error::Error>> {
        let pack = build_demo_pack()?;
        let diff = arch_boq::diff_xlsx_revisions(
            &pack.before_xlsx,
            pack.before_name,
            &pack.after_xlsx,
            pack.after_name,
            "PRJ-ARCHPDF",
        )?;
        let ccase = arch_boq::seal_ccase_from_diff(
            &diff,
            "CC-ARCHPDF-01",
            "ArchPDF 무손실 증명 테스트",
            "archos-tester",
            "2026-12-01T12:00:00Z",
            None,
            Vec::new(),
            Vec::new(),
        )?;
        let ccase_bytes = serde_json::to_vec(&ccase)?;
        let pdf_bundle = export_boq_xlsx_to_pdf(&pack.before_xlsx, pack.before_name, None)?;

        // Embed valid .ccase v1 into A4 PDF
        let archpdf_bytes = embed_ccase_into_pdf(&pdf_bundle.pdf_bytes, &ccase_bytes)?;
        let extracted = extract_ccase_from_pdf(&archpdf_bytes)?
            .ok_or("expected embedded archos_proof.ccase.json")?;
        assert!(extracted.valid);
        assert_eq!(extracted.attachment_name, ARCHPDF_ATTACHMENT_NAME);
        assert_eq!(
            extracted.recorded_digest.as_deref(),
            Some(ccase.case_digest.as_str())
        );
        assert_eq!(extracted.ccase.as_ref(), Some(&ccase));

        // Automatic detection during extract_pdf_to_boq_xlsx
        let full = extract_pdf_to_boq_xlsx(&archpdf_bytes, "proof_demo.pdf")?;
        assert_eq!(full.report.embedded_ccase_status, "PRESENT_VALID");
        let auto_proof = full
            .report
            .embedded_ccase_proof
            .as_ref()
            .ok_or("expected automatic ArchPDF proof detection")?;
        assert!(auto_proof.valid);
        assert!(
            auto_proof
                .binding_scope
                .contains("DETACHED_ATTACHMENT_SELF_HASH_ONLY")
        );
        assert_eq!(
            auto_proof.recorded_digest.as_deref(),
            Some(ccase.case_digest.as_str())
        );

        // Fail-closed: tampered .ccase MUST be refused before embedding!
        let tampered = String::from_utf8(ccase_bytes)?.replace("무손실 증명 테스트", "조작된 증명");
        assert!(embed_ccase_into_pdf(&pdf_bundle.pdf_bytes, tampered.as_bytes()).is_err());
        Ok(())
    }

    #[test]
    fn wave4a_archpdf_evidence_roundtrip_and_anchor() -> Result<(), Box<dyn std::error::Error>> {
        let bundle = evidence_fixture()?;
        let data = serde_json::to_vec(&bundle)?;
        let pdf = build_demo_boq_pdf()?.pdf_bytes;
        assert!(extract_evidence_from_pdf(&pdf, None)?.is_none());
        let embedded = embed_evidence_into_pdf(&pdf, &data)?;
        let extracted = extract_evidence_from_pdf(&embedded, None)?.ok_or("missing evidence")?;
        assert!(extracted.valid);
        assert_eq!(extracted.assurance_level, "SELF_HASH_ONLY");
        assert_eq!(extracted.attachment_name, ARCHPDF_EVIDENCE_ATTACHMENT_NAME);
        assert_eq!(extracted.attachment_byte_size, data.len());
        assert_eq!(extracted.bundle.as_ref(), Some(&bundle));
        assert_eq!(
            extracted.recorded_root.as_deref(),
            Some(bundle.header.merkle_root.as_str())
        );
        assert_eq!(extracted.recorded_root, extracted.recomputed_root);
        assert_eq!(
            extracted.recorded_digest.as_deref(),
            Some(bundle.bundle_digest.as_str())
        );
        assert_eq!(extracted.recorded_digest, extracted.recomputed_digest);
        assert_eq!(extracted.leaves_total, bundle.leaves.len());
        assert_eq!(
            extracted.binding_scope,
            "DETACHED_ATTACHMENT_SELF_HASH_ONLY (첨부 RFC 6962 번들 자체 해시·머클 루트 검증 · PDF 시각 페이지 전자서명 미포함)"
        );
        let anchored = extract_evidence_from_pdf(&embedded, Some(&bundle.bundle_digest))?
            .ok_or("missing anchored evidence")?;
        assert!(anchored.valid);
        assert_eq!(anchored.assurance_level, "ANCHOR_MATCHED");
        let mismatch = extract_evidence_from_pdf(&embedded, Some(&"0".repeat(64)))?
            .ok_or("missing evidence with wrong anchor")?;
        assert!(!mismatch.valid);
        assert!(mismatch.bundle.is_none());
        let mut forged = bundle;
        forged.header.title.push_str(" tampered");
        let result = embed_evidence_into_pdf(&pdf, &serde_json::to_vec(&forged)?);
        assert!(
            matches!(result, Err(PdfBoqError::Invalid(ref msg)) if msg.contains("INVALID_EVIDENCE_REFUSED_EMBED"))
        );
        Ok(())
    }

    fn evidence_fixture() -> Result<arch_schema::EvidenceBundleV1, arch_schema::SchemaError> {
        use arch_schema::{
            DisputeKind, EvidenceHeader, EvidenceLeaf, EvidenceLeafKind, SourceRole,
        };
        let source = b"original source";
        arch_schema::seal_evidence_bundle(
            EvidenceHeader {
                format: String::new(),
                bundle_id: "bundle-archpdf".to_owned(),
                project: "PRJ-ARCHPDF".to_owned(),
                title: "RFC 6962 evidence".to_owned(),
                dispute_kinds: vec![DisputeKind::DesignChange],
                created_at: "2026-12-01T12:00:00Z".to_owned(),
                actor: "archos-tester".to_owned(),
                official_notice: String::new(),
                parents: Vec::new(),
                rule_refs: Vec::new(),
                hash_alg: String::new(),
                leaf_count: 0,
                merkle_root: String::new(),
            },
            vec![EvidenceLeaf {
                leaf_id: "source-1".to_owned(),
                kind: EvidenceLeafKind::SourceFile,
                role: Some(SourceRole::Attachment),
                file_name: "source.bin".to_owned(),
                media_type: "application/octet-stream".to_owned(),
                byte_size: source.len() as u64,
                sha256: sha256_hex(source),
                producer: "test".to_owned(),
                derived_from: Vec::new(),
                inline_json: None,
            }],
        )
    }

    #[test]
    fn wave4a_archpdf_both_official_attachments_survive_either_order()
    -> Result<(), Box<dyn std::error::Error>> {
        let pack = build_demo_pack()?;
        let diff = arch_boq::diff_xlsx_revisions(
            &pack.before_xlsx,
            pack.before_name,
            &pack.after_xlsx,
            pack.after_name,
            "PRJ-ARCHPDF",
        )?;
        let ccase = arch_boq::seal_ccase_from_diff(
            &diff,
            "CC-ARCHPDF-02",
            "ArchPDF coexistence",
            "archos-tester",
            "2026-12-01T12:00:00Z",
            None,
            Vec::new(),
            Vec::new(),
        )?;
        let ccase_data = serde_json::to_vec(&ccase)?;
        let evidence = evidence_fixture()?;
        let evidence_data = serde_json::to_vec(&evidence)?;
        let pdf = export_boq_xlsx_to_pdf(&pack.before_xlsx, pack.before_name, None)?.pdf_bytes;
        let ccase_first = embed_ccase_into_pdf(&pdf, &ccase_data)?;
        let evidence_first = embed_evidence_into_pdf(&pdf, &evidence_data)?;
        assert!(extract_evidence_from_pdf(&ccase_first, None)?.is_none());
        assert!(extract_ccase_from_pdf(&evidence_first)?.is_none());
        for combined in [
            embed_evidence_into_pdf(&ccase_first, &evidence_data)?,
            embed_ccase_into_pdf(&evidence_first, &ccase_data)?,
        ] {
            let extracted_ccase = extract_ccase_from_pdf(&combined)?.ok_or("missing ccase")?;
            assert!(extracted_ccase.valid);
            assert_eq!(extracted_ccase.ccase.as_ref(), Some(&ccase));
            let extracted_evidence =
                extract_evidence_from_pdf(&combined, Some(&evidence.bundle_digest))?
                    .ok_or("missing evidence")?;
            assert!(extracted_evidence.valid);
            assert_eq!(extracted_evidence.assurance_level, "ANCHOR_MATCHED");
            assert_eq!(extracted_evidence.bundle.as_ref(), Some(&evidence));
        }
        Ok(())
    }

    #[test]
    fn wave4a_archpdf_rejects_ambiguous_duplicate_and_undecodable_attachments()
    -> Result<(), Box<dyn std::error::Error>> {
        use pdf_oxide::api::Pdf;
        use pdf_oxide::writer::EmbeddedFile;
        let pdf = build_demo_boq_pdf()?.pdf_bytes;
        let data = serde_json::to_vec(&evidence_fixture()?)?;
        for (name, code) in [
            ("spoof.bundle.json", "ARCHPDF_AMBIGUOUS_EVIDENCE_ATTACHMENT"),
            (
                "spoof.evidence.json",
                "ARCHPDF_AMBIGUOUS_EVIDENCE_ATTACHMENT",
            ),
            (
                ARCHPDF_EVIDENCE_ATTACHMENT_NAME,
                "ARCHPDF_DUPLICATE_OFFICIAL_EVIDENCE",
            ),
            ("증거.txt", "ARCHPDF_UNDECODABLE_ATTACHMENT_NAME"),
        ] {
            let mut doc = Pdf::from_bytes(pdf.clone())?;
            doc.embed_file_with_options(EmbeddedFile::new(
                ARCHPDF_EVIDENCE_ATTACHMENT_NAME,
                data.clone(),
            ))?;
            doc.embed_file_with_options(EmbeddedFile::new(name, data.clone()))?;
            let bytes = doc.save_to_bytes()?;
            let result = extract_evidence_from_pdf(&bytes, None);
            assert!(
                matches!(result, Err(PdfBoqError::Invalid(ref msg)) if msg.contains(code)),
                "{result:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn p1_continuation_page_blank_spec_aligns_to_reference_bands_and_classifies_component_cols()
    -> Result<(), Box<dyn std::error::Error>> {
        use pdf_oxide::geometry::Rect;

        let demo_pdf = build_demo_boq_pdf()?;
        let doc = PdfDocument::from_bytes(demo_pdf.pdf_bytes)?;
        let template = doc
            .extract_spans(0)?
            .into_iter()
            .next()
            .ok_or("expected demo span")?;

        let mk = |x: f32, y: f32, w: f32, text: &str| {
            let mut sp = template.clone();
            sp.text = text.to_owned();
            sp.bbox = Rect {
                x,
                y,
                width: w,
                height: 10.0,
            };
            sp.font_size = 10.0;
            sp
        };

        // Page 1 has full 6 columns: 품명, 규격, 단위, 수량, 단가, 금액
        let p1 = vec![
            mk(40.0, 700.0, 80.0, "품명"),
            mk(150.0, 700.0, 60.0, "규격"),
            mk(240.0, 700.0, 30.0, "단위"),
            mk(300.0, 700.0, 40.0, "수량"),
            mk(380.0, 700.0, 50.0, "단가"),
            mk(460.0, 700.0, 60.0, "금액"),
            mk(40.0, 680.0, 80.0, "콘크리트"),
            mk(150.0, 680.0, 60.0, "25-24-15"),
            mk(240.0, 680.0, 30.0, "m3"),
            mk(300.0, 680.0, 40.0, "10"),
            mk(380.0, 680.0, 50.0, "100000"),
            mk(460.0, 680.0, 60.0, "1000000"),
        ];
        let (rows1, bands1) =
            cluster_spans_to_rows_with_bands(&p1, None, MAX_TOTAL_ROWS, MAX_TOTAL_CELLS)?;
        assert_eq!(rows1.len(), 2);
        assert_eq!(bands1.len(), 6);

        // Page 2 has NO header and ALL `규격` cells are blank!
        let p2 = vec![
            mk(40.0, 700.0, 80.0, "거푸집"),
            mk(240.0, 700.0, 30.0, "m2"),
            mk(300.0, 700.0, 40.0, "25"),
            mk(380.0, 700.0, 50.0, "20000"),
            mk(460.0, 700.0, 60.0, "500000"),
        ];
        // Without forced bands, blank 규격 collapses to 5 cols (shifting 단위 into col 1).
        let (unaligned, _) =
            cluster_spans_to_rows_with_bands(&p2, None, MAX_TOTAL_ROWS, MAX_TOTAL_CELLS)?;
        assert_eq!(unaligned[0].len(), 5);
        // With reference bands locked, col 1 (규격) stays empty and 단위/수량/단가/금액 stay exact!
        let (aligned, _) =
            cluster_spans_to_rows_with_bands(&p2, Some(&bands1), MAX_TOTAL_ROWS, MAX_TOTAL_CELLS)?;
        assert_eq!(aligned[0].len(), 6);
        assert_eq!(aligned[0][0], "거푸집");
        assert_eq!(aligned[0][1], "");
        assert_eq!(aligned[0][2], "m2");
        assert_eq!(aligned[0][3], "25");
        assert_eq!(aligned[0][4], "20000");
        assert_eq!(aligned[0][5], "500000");

        // Component cost columns classify as numeric Amount while unit-price variants stay UnitPrice.
        assert_eq!(classify_header_cell("재료비"), ColRole::Amount);
        assert_eq!(classify_header_cell("노무비"), ColRole::Amount);
        assert_eq!(classify_header_cell("경비"), ColRole::Amount);
        assert_eq!(classify_header_cell("재료비단가"), ColRole::UnitPrice);

        // COS P0-03: cumulative cross-page cell budget rejects BEFORE allocation!
        assert!(check_cumulative_grid_budget(0, MAX_TOTAL_CELLS - 10, 5, 4).is_err());
        assert_eq!(check_cumulative_grid_budget(100, 1000, 5, 4)?, (105, 1020));
        Ok(())
    }
}
