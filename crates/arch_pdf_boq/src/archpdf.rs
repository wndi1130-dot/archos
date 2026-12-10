//! `ArchPDF` Hybrid Proof Document (`archpdf.rs`) — Wave 1.5.
//!
//! Hardened against COS 5e9a4ba5 (T1-18..T1-22):
//! - **T1-18**: Matches ONLY exact official `archos_proof.ccase.json` attachment name; fails closed
//!   if duplicate official proofs OR extra spoofing `*.ccase.json` attachments exist.
//! - **T1-19**: Explicitly separates `.ccase` self-hash verification from PDF visual-page binding
//!   (`pdf_visual_pages_bound: false`, `binding_scope: "DETACHED_ATTACHMENT_SELF_HASH_ONLY"`) so
//!   callers never mistake attachment integrity for an issuer digital signature over PDF pages.
//! - **T1-20**: Strict ASCII/UTF-16BE attachment name decoding (accepts exact ASCII or exact
//!   `\u{FFFD}\u{FFFD}` + `\0<ascii>` UTF-16BE pattern produced by `pdf_oxide`'s `/UF` reader,
//!   rejecting arbitrary character stripping).

use crate::PdfBoqError;
use arch_schema::{
    ChangeCaseV1, EvidenceBundleV1, EvidenceVerifyOptions, verify_ccase_json,
    verify_evidence_bundle,
};
use pdf_oxide::PdfDocument;
use pdf_oxide::api::Pdf;
use pdf_oxide::writer::{AFRelationship, EmbeddedFile};
use serde::{Deserialize, Serialize};

pub const ARCHPDF_ATTACHMENT_NAME: &str = "archos_proof.ccase.json";
pub const ARCHPDF_EVIDENCE_ATTACHMENT_NAME: &str = "archos_evidence.bundle.json";
const MAX_EMBEDDED_CCASE_BYTES: usize = 4 * 1024 * 1024;
const MAX_EMBEDDED_EVIDENCE_BYTES: usize = 8 * 1024 * 1024;
const _: () = assert!(MAX_EMBEDDED_EVIDENCE_BYTES <= arch_schema::MAX_EVIDENCE_BUNDLE_BYTES);
const MAX_PDF_ATTACHMENTS: usize = 32;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ArchPdfExtractedProof {
    pub attachment_name: String,
    pub attachment_byte_size: usize,
    pub authenticity_level: String,
    /// Honest boundary (COS T1-19): PDF `/EmbeddedFiles` self-hash verifies `.ccase` payload integrity
    /// only — visual PDF page content requires an external digital signature or matched source hash.
    pub binding_scope: String,
    pub valid: bool,
    pub recorded_digest: Option<String>,
    pub recomputed_digest: Option<String>,
    pub errors: Vec<String>,
    pub ccase: Option<ChangeCaseV1>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ArchPdfExtractedEvidence {
    pub attachment_name: String,
    pub attachment_byte_size: usize,
    pub assurance_level: String,
    pub binding_scope: String,
    pub valid: bool,
    pub recorded_root: Option<String>,
    pub recomputed_root: Option<String>,
    pub recorded_digest: Option<String>,
    pub recomputed_digest: Option<String>,
    pub leaves_total: usize,
    pub errors: Vec<String>,
    pub bundle: Option<EvidenceBundleV1>,
}

/// Strictly decode attachment filename returned by `pdf_oxide::PdfDocument::extract_embedded_files()`.
/// Accepts either exact ASCII (`archos_proof.ccase.json`) OR the exact UTF-16BE ASCII pattern
/// `\u{FFFD}\u{FFFD}` followed by `\0` + printable ASCII pairs that `pdf_oxide` emits when reading `/UF`.
fn decode_pdf_oxide_ascii_attachment_name(raw: &str) -> Option<String> {
    if raw.bytes().all(|b| b.is_ascii_graphic()) {
        return Some(raw.to_owned());
    }
    let after_bom = raw.strip_prefix("\u{FFFD}\u{FFFD}")?;
    let chars: Vec<char> = after_bom.chars().collect();
    if chars.is_empty() || !chars.len().is_multiple_of(2) {
        return None;
    }
    let mut out = String::with_capacity(chars.len() / 2);
    for pair in chars.as_chunks::<2>().0 {
        if pair[0] != '\0' || !pair[1].is_ascii_graphic() {
            return None;
        }
        out.push(pair[1]);
    }
    Some(out)
}

fn read_attachments(pdf_bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>, PdfBoqError> {
    let doc = PdfDocument::from_bytes(pdf_bytes.to_vec())
        .map_err(|e| PdfBoqError::Pdf(format!("ArchPDF parse error: {e}")))?;
    let files = doc
        .extract_embedded_files()
        .map_err(|e| PdfBoqError::Pdf(format!("ArchPDF embedded file read error: {e}")))?;
    if files.len() > MAX_PDF_ATTACHMENTS {
        return Err(PdfBoqError::Invalid(format!(
            "ARCHPDF_TOO_MANY_ATTACHMENTS: {} (max {MAX_PDF_ATTACHMENTS})",
            files.len()
        )));
    }
    files
        .into_iter()
        .map(|(raw_name, bytes)| {
            let name = decode_pdf_oxide_ascii_attachment_name(&raw_name).ok_or_else(|| {
                PdfBoqError::Invalid(
                    "ARCHPDF_UNDECODABLE_ATTACHMENT_NAME: 해독할 수 없는 PDF 첨부파일 이름이 감지되어 검증을 중단했습니다"
                        .to_owned(),
                )
            })?;
            Ok((name, bytes))
        })
        .collect()
}

fn json_attachment(name: &str, data: Vec<u8>, description: &str) -> EmbeddedFile {
    EmbeddedFile::new(name, data)
        .with_description(description)
        .with_mime_type("application/json")
        .with_af_relationship(AFRelationship::Data)
}

fn save_with_attachment(
    pdf_bytes: &[u8],
    attachment: EmbeddedFile,
) -> Result<Vec<u8>, PdfBoqError> {
    // pdf_oxide replaces the EmbeddedFiles name tree on save. Queue existing
    // attachments too, so adding either official proof cannot erase the other.
    let existing = read_attachments(pdf_bytes)?;
    if existing.len() >= MAX_PDF_ATTACHMENTS {
        return Err(PdfBoqError::Invalid(format!(
            "ARCHPDF_TOO_MANY_ATTACHMENTS: {} (max {MAX_PDF_ATTACHMENTS})",
            existing.len() + 1
        )));
    }
    let mut pdf = Pdf::from_bytes(pdf_bytes.to_vec())
        .map_err(|e| PdfBoqError::Pdf(format!("ArchPDF open error: {e}")))?;
    for (name, data) in existing {
        if name == attachment.name {
            let code = if name == ARCHPDF_EVIDENCE_ATTACHMENT_NAME {
                "ARCHPDF_DUPLICATE_OFFICIAL_EVIDENCE"
            } else {
                "ARCHPDF_DUPLICATE_OFFICIAL_PROOF"
            };
            return Err(PdfBoqError::Invalid(format!("{code}: {name}")));
        }
        let file = match name.as_str() {
            ARCHPDF_ATTACHMENT_NAME => json_attachment(
                &name,
                data,
                "ArchOS .ccase v1 Deterministic Change Proof (SHA-256 Self-Hash)",
            ),
            ARCHPDF_EVIDENCE_ATTACHMENT_NAME => json_attachment(
                &name,
                data,
                "ArchOS RFC 6962 Evidence Bundle (SHA-256 Merkle Root)",
            ),
            _ => EmbeddedFile::new(&name, data),
        };
        pdf.embed_file_with_options(file)
            .map_err(|e| PdfBoqError::Pdf(format!("ArchPDF embed error: {e}")))?;
    }
    pdf.embed_file_with_options(attachment)
        .map_err(|e| PdfBoqError::Pdf(format!("ArchPDF embed error: {e}")))?;
    pdf.save_to_bytes()
        .map_err(|e| PdfBoqError::Pdf(format!("ArchPDF save error: {e}")))
}

/// Embed a verified canonical `archos-ccase-1` JSON document into an existing PDF byte buffer
/// using ISO PDF `/Names/EmbeddedFiles` + `/AFRelationship /Data`.
///
/// Fails closed if `ccase_json` does not pass `verify_ccase_json` (never embeds forged proofs!).
pub fn embed_ccase_into_pdf(pdf_bytes: &[u8], ccase_json: &[u8]) -> Result<Vec<u8>, PdfBoqError> {
    if pdf_bytes.len() < 8 || !pdf_bytes.starts_with(b"%PDF-") {
        return Err(PdfBoqError::Invalid(
            "유효한 PDF 바이트가 아닙니다".to_owned(),
        ));
    }
    if ccase_json.is_empty() || ccase_json.len() > MAX_EMBEDDED_CCASE_BYTES {
        return Err(PdfBoqError::Invalid(
            "ccase JSON 크기가 허용 범위(1B~4MiB)를 벗어났습니다".to_owned(),
        ));
    }

    // Fail-closed: verify .ccase integrity BEFORE embedding into PDF!
    let verification = verify_ccase_json(ccase_json);
    if !verification.valid {
        return Err(PdfBoqError::Invalid(format!(
            "INVALID_CCASE_REFUSED_EMBED: {}",
            verification.errors.join(" | ")
        )));
    }

    save_with_attachment(
        pdf_bytes,
        json_attachment(
            ARCHPDF_ATTACHMENT_NAME,
            ccase_json.to_vec(),
            "ArchOS .ccase v1 Deterministic Change Proof (SHA-256 Self-Hash)",
        ),
    )
}

/// Embed a verified RFC 6962 evidence bundle; invalid bundles are refused.
pub fn embed_evidence_into_pdf(
    pdf_bytes: &[u8],
    bundle_json: &[u8],
) -> Result<Vec<u8>, PdfBoqError> {
    if pdf_bytes.len() < 8 || !pdf_bytes.starts_with(b"%PDF-") {
        return Err(PdfBoqError::Invalid(
            "유효한 PDF 바이트가 아닙니다".to_owned(),
        ));
    }
    if bundle_json.is_empty() || bundle_json.len() > MAX_EMBEDDED_EVIDENCE_BYTES {
        return Err(PdfBoqError::Invalid(
            "Evidence JSON 크기가 허용 범위(1B~8MiB)를 벗어났습니다".to_owned(),
        ));
    }
    let verification = verify_evidence_bundle(bundle_json, &[], &EvidenceVerifyOptions::default());
    if !verification.valid {
        return Err(PdfBoqError::Invalid(format!(
            "INVALID_EVIDENCE_REFUSED_EMBED: {}",
            verification.errors.join(" | ")
        )));
    }
    save_with_attachment(
        pdf_bytes,
        json_attachment(
            ARCHPDF_EVIDENCE_ATTACHMENT_NAME,
            bundle_json.to_vec(),
            "ArchOS RFC 6962 Evidence Bundle (SHA-256 Merkle Root)",
        ),
    )
}

/// Extract and verify the UNIQUE official `archos_proof.ccase.json` attachment from a PDF.
/// Fails closed on duplicate proofs, spoofing `*.ccase.json` attachments, or oversized payloads.
pub fn extract_ccase_from_pdf(
    pdf_bytes: &[u8],
) -> Result<Option<ArchPdfExtractedProof>, PdfBoqError> {
    if pdf_bytes.len() < 8 || !pdf_bytes.starts_with(b"%PDF-") {
        return Err(PdfBoqError::Invalid(
            "유효한 PDF 바이트가 아닙니다".to_owned(),
        ));
    }
    let files = read_attachments(pdf_bytes)?;

    let mut official_matches: Vec<(String, Vec<u8>)> = Vec::new();
    let mut rogue_ccase_count = 0usize;
    for (norm, bytes) in files {
        if norm == ARCHPDF_ATTACHMENT_NAME {
            official_matches.push((norm, bytes));
        } else if norm.ends_with(".ccase.json") {
            rogue_ccase_count += 1;
        }
    }

    if rogue_ccase_count > 0 {
        return Err(PdfBoqError::Invalid(format!(
            "ARCHPDF_AMBIGUOUS_ATTACHMENT: 비공식 .ccase.json 첨부 {rogue_ccase_count}건이 감지되었습니다"
        )));
    }
    if official_matches.len() > 1 {
        return Err(PdfBoqError::Invalid(format!(
            "ARCHPDF_DUPLICATE_OFFICIAL_PROOF: {ARCHPDF_ATTACHMENT_NAME} 첨부가 {}개 중복되었습니다",
            official_matches.len()
        )));
    }

    let Some((name, data)) = official_matches.into_iter().next() else {
        return Ok(None);
    };

    if data.len() > MAX_EMBEDDED_CCASE_BYTES {
        return Err(PdfBoqError::Invalid(
            "첨부된 .ccase.json 크기가 4MiB 한도를 초과했습니다".to_owned(),
        ));
    }

    let ver = verify_ccase_json(&data);
    let ccase = if ver.valid {
        serde_json::from_slice::<ChangeCaseV1>(&data).ok()
    } else {
        None
    };

    Ok(Some(ArchPdfExtractedProof {
        attachment_name: name,
        attachment_byte_size: data.len(),
        authenticity_level: ver.authenticity_level,
        binding_scope:
            "DETACHED_ATTACHMENT_SELF_HASH_ONLY (첨부 .ccase 자체 해시 검증 · PDF 시각 페이지 전자서명 미포함)"
                .to_owned(),
        valid: ver.valid,
        recorded_digest: ver.recorded_digest,
        recomputed_digest: ver.recomputed_digest,
        errors: ver.errors,
        ccase,
    }))
}

/// Extract and verify the unique official evidence attachment, optionally
/// against a trusted external bundle digest. PDF page content is not bound.
pub fn extract_evidence_from_pdf(
    pdf_bytes: &[u8],
    expected_bundle_digest: Option<&str>,
) -> Result<Option<ArchPdfExtractedEvidence>, PdfBoqError> {
    if pdf_bytes.len() < 8 || !pdf_bytes.starts_with(b"%PDF-") {
        return Err(PdfBoqError::Invalid(
            "유효한 PDF 바이트가 아닙니다".to_owned(),
        ));
    }
    let files = read_attachments(pdf_bytes)?;
    let mut official_matches = Vec::new();
    let mut rogue_count = 0usize;
    for (name, data) in files {
        if name == ARCHPDF_EVIDENCE_ATTACHMENT_NAME {
            official_matches.push((name, data));
        } else if name.ends_with(".bundle.json") || name.ends_with(".evidence.json") {
            rogue_count += 1;
        }
    }
    if rogue_count > 0 {
        return Err(PdfBoqError::Invalid(format!(
            "ARCHPDF_AMBIGUOUS_EVIDENCE_ATTACHMENT: 비공식 Evidence 첨부 {rogue_count}건이 감지되었습니다"
        )));
    }
    if official_matches.len() > 1 {
        return Err(PdfBoqError::Invalid(format!(
            "ARCHPDF_DUPLICATE_OFFICIAL_EVIDENCE: {ARCHPDF_EVIDENCE_ATTACHMENT_NAME} 첨부가 {}개 중복되었습니다",
            official_matches.len()
        )));
    }
    let Some((name, data)) = official_matches.into_iter().next() else {
        return Ok(None);
    };
    if data.len() > MAX_EMBEDDED_EVIDENCE_BYTES {
        return Err(PdfBoqError::Invalid(
            "첨부된 Evidence JSON 크기가 8MiB 한도를 초과했습니다".to_owned(),
        ));
    }
    let ver = verify_evidence_bundle(
        &data,
        &[],
        &EvidenceVerifyOptions {
            expected_bundle_digest,
            known_parent_digests: &[],
        },
    );
    let bundle = if ver.valid {
        serde_json::from_slice::<EvidenceBundleV1>(&data).ok()
    } else {
        None
    };
    Ok(Some(ArchPdfExtractedEvidence {
        attachment_name: name,
        attachment_byte_size: data.len(),
        assurance_level: ver.assurance_level,
        binding_scope: "DETACHED_ATTACHMENT_SELF_HASH_ONLY (첨부 RFC 6962 번들 자체 해시·머클 루트 검증 · PDF 시각 페이지 전자서명 미포함)"
            .to_owned(),
        valid: ver.valid,
        recorded_root: ver.recorded_root,
        recomputed_root: ver.recomputed_root,
        recorded_digest: ver.recorded_digest,
        recomputed_digest: ver.recomputed_digest,
        leaves_total: ver.leaves_total,
        errors: ver.errors,
        bundle,
    }))
}
