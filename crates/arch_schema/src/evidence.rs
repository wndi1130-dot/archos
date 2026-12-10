//! RFC 6962 Merkle evidence bundles, with offline verification and selective disclosure.

use crate::{
    OFFICIAL_NOTICE, SchemaError, SignatureEntry, SourceRole, VerificationReport,
    canonical_json_bytes, check_no_duplicate_json_keys, constant_time_eq, is_lower_hex_64,
    sha256_hex, verify_ccase_json,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub const EVIDENCE_FORMAT: &str = "archos-evidence-bundle-1";
pub const EVIDENCE_HASH_ALG: &str = "SHA-256/RFC6962-MERKLE";
pub const MAX_EVIDENCE_LEAVES: usize = 4096;
pub const MAX_EVIDENCE_BUNDLE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EvidenceLeafKind {
    SourceFile,
    DerivedReport,
    ChangeCase,
    RuleFindings,
    AuditHead,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DisputeKind {
    DesignChange,
    EscPriceEscalation,
    SafetyCostSettlement,
    UnfairSpecialTerms,
}

/// Evidence rule references preserve the originating rule pack's verdict vocabulary.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuleRef {
    pub pack_id: String,
    pub effective_date: String,
    pub clause_code: String,
    pub verdict: String,
    pub note: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceLeaf {
    pub leaf_id: String,
    pub kind: EvidenceLeafKind,
    pub role: Option<SourceRole>,
    pub file_name: String,
    pub media_type: String,
    pub byte_size: u64,
    pub sha256: String,
    pub producer: String,
    pub derived_from: Vec<String>,
    pub inline_json: Option<Value>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceHeader {
    pub format: String,
    pub bundle_id: String,
    pub project: String,
    pub title: String,
    pub dispute_kinds: Vec<DisputeKind>,
    pub created_at: String,
    pub actor: String,
    pub official_notice: String,
    pub parents: Vec<String>,
    pub rule_refs: Vec<RuleRef>,
    pub hash_alg: String,
    pub leaf_count: u32,
    pub merkle_root: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceBundleV1 {
    pub header: EvidenceHeader,
    pub leaves: Vec<EvidenceLeaf>,
    pub bundle_digest: String,
    pub signatures: Vec<SignatureEntry>,
}

/// Audit path ordered from the leaf towards the root, as in RFC 6962.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MerkleInclusionProof {
    pub leaf_index: usize,
    pub tree_size: usize,
    pub leaf_hash: [u8; 32],
    pub audit_path: Vec<[u8; 32]>,
}

#[derive(Clone, Copy, Debug)]
pub struct EvidenceAttachment<'a> {
    pub leaf_id: &'a str,
    pub bytes: &'a [u8],
}

#[derive(Clone, Copy, Debug, Default)]
pub struct EvidenceVerifyOptions<'a> {
    pub expected_bundle_digest: Option<&'a str>,
    pub known_parent_digests: &'a [&'a str],
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvidenceVerificationReport {
    pub valid: bool,
    pub assurance_level: String,
    pub recorded_root: Option<String>,
    pub recomputed_root: Option<String>,
    pub recorded_digest: Option<String>,
    pub recomputed_digest: Option<String>,
    pub leaves_total: usize,
    pub leaves_bytes_verified: usize,
    pub leaves_bytes_missing: usize,
    pub parents_unknown: Vec<String>,
    pub ccase_reports: Vec<VerificationReport>,
    pub checks: Vec<String>,
    pub errors: Vec<String>,
}

impl Default for EvidenceVerificationReport {
    fn default() -> Self {
        Self {
            valid: false,
            assurance_level: "INVALID".to_owned(),
            recorded_root: None,
            recomputed_root: None,
            recorded_digest: None,
            recomputed_digest: None,
            leaves_total: 0,
            leaves_bytes_verified: 0,
            leaves_bytes_missing: 0,
            parents_unknown: Vec::new(),
            ccase_reports: Vec::new(),
            checks: Vec::new(),
            errors: Vec::new(),
        }
    }
}

fn hex_hash(hash: &[u8; 32]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(64);
    for b in hash {
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn contains_float(value: &Value) -> bool {
    let mut pending = vec![value];
    while let Some(value) = pending.pop() {
        match value {
            // Fable C3 P2-04: reject ANY JSON number that is neither i64 nor u64 (catches floats,
            // >u64::MAX integers, AND 1e999 even when serde_json/arbitrary_precision is active).
            Value::Number(n) if !(n.is_i64() || n.is_u64()) => return true,
            Value::Array(values) => pending.extend(values),
            Value::Object(map) => pending.extend(map.values()),
            _ => {}
        }
    }
    false
}

/// The payload is excluded, but its SHA-256 and all metadata are committed.
pub fn leaf_hash(leaf: &EvidenceLeaf) -> Result<[u8; 32], SchemaError> {
    if leaf.inline_json.as_ref().is_some_and(contains_float) {
        return Err(SchemaError::invalid(
            "inline_json contains a floating-point number",
        ));
    }
    #[derive(Serialize)]
    struct Metadata<'a> {
        leaf_id: &'a str,
        kind: EvidenceLeafKind,
        role: Option<SourceRole>,
        file_name: &'a str,
        media_type: &'a str,
        byte_size: u64,
        sha256: &'a str,
        producer: &'a str,
        derived_from: &'a [String],
    }
    let bytes = canonical_json_bytes(&Metadata {
        leaf_id: &leaf.leaf_id,
        kind: leaf.kind,
        role: leaf.role,
        file_name: &leaf.file_name,
        media_type: &leaf.media_type,
        byte_size: leaf.byte_size,
        sha256: &leaf.sha256,
        producer: &leaf.producer,
        derived_from: &leaf.derived_from,
    })?;
    let mut hash = Sha256::new();
    hash.update([0]);
    hash.update(bytes);
    Ok(hash.finalize().into())
}

fn node_hash(left: &[u8; 32], right: &[u8; 32]) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update([1]);
    hash.update(left);
    hash.update(right);
    hash.finalize().into()
}

// Called only for n > 1: highest set bit of n - 1.
fn split_point(n: usize) -> usize {
    1usize << (usize::BITS - 1 - (n - 1).leading_zeros())
}

#[must_use]
pub fn merkle_root(leaf_hashes: &[[u8; 32]]) -> [u8; 32] {
    match leaf_hashes {
        [] => Sha256::digest(b"").into(),
        [leaf] => *leaf,
        _ => {
            let (left, right) = leaf_hashes.split_at(split_point(leaf_hashes.len()));
            node_hash(&merkle_root(left), &merkle_root(right))
        }
    }
}

fn build_path(hashes: &[[u8; 32]], index: usize, path: &mut Vec<[u8; 32]>) {
    if hashes.len() <= 1 {
        return;
    }
    let k = split_point(hashes.len());
    let (left, right) = hashes.split_at(k);
    if index < k {
        build_path(left, index, path);
        path.push(merkle_root(right));
    } else {
        build_path(right, index - k, path);
        path.push(merkle_root(left));
    }
}

#[must_use]
pub fn merkle_inclusion_proof(
    leaf_hashes: &[[u8; 32]],
    index: usize,
) -> Option<MerkleInclusionProof> {
    let leaf_hash = *leaf_hashes.get(index)?;
    let mut audit_path = Vec::new();
    build_path(leaf_hashes, index, &mut audit_path);
    Some(MerkleInclusionProof {
        leaf_index: index,
        tree_size: leaf_hashes.len(),
        leaf_hash,
        audit_path,
    })
}

fn reconstruct(
    leaf: &[u8; 32],
    index: usize,
    n: usize,
    path: &mut std::slice::Iter<'_, [u8; 32]>,
) -> Option<[u8; 32]> {
    if n == 1 {
        return Some(*leaf);
    }
    let k = split_point(n);
    if index < k {
        let child = reconstruct(leaf, index, k, path)?;
        Some(node_hash(&child, path.next()?))
    } else {
        let child = reconstruct(leaf, index - k, n - k, path)?;
        Some(node_hash(path.next()?, &child))
    }
}

/// Verify both the exact audit path shape and the committed root.
/// NOTE: When verifying an untrusted proof, prefer [`verify_inclusion_for_leaf`] which pins
/// both the recomputed `leaf_hash(leaf)` and the verifier's trusted `expected_tree_size`.
#[must_use]
pub fn verify_inclusion(proof: &MerkleInclusionProof, root_hex: &str) -> bool {
    if proof.leaf_index >= proof.tree_size || !is_lower_hex_64(root_hex) {
        return false;
    }
    let mut path = proof.audit_path.iter();
    let root = reconstruct(
        &proof.leaf_hash,
        proof.leaf_index,
        proof.tree_size,
        &mut path,
    );
    root.is_some_and(|hash| path.next().is_none() && constant_time_eq(&hex_hash(&hash), root_hex))
}

/// Hardened selective-disclosure inclusion verifier (COS Audit #5 P2-04 + Fable C3 P1-01):
/// Recomputes `leaf_hash(leaf)` internally, pins `proof.tree_size == expected_tree_size`,
/// and verifies that any present `leaf.inline_json` matches `leaf.sha256` & `leaf.byte_size`
/// (and is forbidden on `SourceFile` leaves) so selective-disclosure payloads cannot be forged.
#[must_use]
pub fn verify_inclusion_for_leaf(
    leaf: &EvidenceLeaf,
    proof: &MerkleInclusionProof,
    expected_tree_size: usize,
    root_hex: &str,
) -> bool {
    if expected_tree_size == 0
        || proof.tree_size != expected_tree_size
        || !is_lower_hex_64(&leaf.sha256)
    {
        return false;
    }
    if let Some(ref inline_val) = leaf.inline_json {
        if leaf.kind == EvidenceLeafKind::SourceFile || contains_float(inline_val) {
            return false;
        }
        let Ok(canon_bytes) = canonical_json_bytes(inline_val) else {
            return false;
        };
        if canon_bytes.len() as u64 != leaf.byte_size
            || !constant_time_eq(&sha256_hex(&canon_bytes), &leaf.sha256)
        {
            return false;
        }
    }
    let Ok(expected_hash) = leaf_hash(leaf) else {
        return false;
    };
    if !constant_time_eq(&hex_hash(&expected_hash), &hex_hash(&proof.leaf_hash)) {
        return false;
    }
    verify_inclusion(proof, root_hex)
}

fn valid_leaf_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 96
        && !id.starts_with('/')
        && !id.contains("..")
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._/-".contains(&b))
}

/// Iterative DFS avoids stack exhaustion on a maximally deep dependency chain.
fn validate_graph(leaves: &[EvidenceLeaf], errors: &mut Vec<String>) {
    let ids: BTreeMap<&str, usize> = leaves
        .iter()
        .enumerate()
        .map(|(i, leaf)| (leaf.leaf_id.as_str(), i))
        .collect();
    let mut edges = vec![Vec::new(); leaves.len()];
    for (i, leaf) in leaves.iter().enumerate() {
        for dependency in &leaf.derived_from {
            if let Some(&j) = ids.get(dependency.as_str()) {
                edges[i].push(j);
            } else {
                errors.push(format!(
                    "{}: missing derived_from {dependency}",
                    leaf.leaf_id
                ));
            }
        }
    }
    let mut colors = vec![0u8; leaves.len()];
    for start in 0..leaves.len() {
        if colors[start] != 0 {
            continue;
        }
        colors[start] = 1;
        let mut stack = vec![(start, 0usize)];
        while let Some((node, next)) = stack.last_mut() {
            if let Some(&child) = edges[*node].get(*next) {
                *next += 1;
                match colors[child] {
                    0 => {
                        colors[child] = 1;
                        stack.push((child, 0));
                    }
                    1 => errors.push(format!(
                        "derived_from cycle: {} -> {}",
                        leaves[*node].leaf_id, leaves[child].leaf_id
                    )),
                    _ => {}
                }
            } else {
                colors[*node] = 2;
                stack.pop();
            }
        }
    }
}

fn validate_leaves(leaves: &[EvidenceLeaf], errors: &mut Vec<String>) {
    if leaves.is_empty() || leaves.len() > MAX_EVIDENCE_LEAVES {
        errors.push("leaf count outside allowed range".to_owned());
        return;
    }
    for (i, leaf) in leaves.iter().enumerate() {
        if !valid_leaf_id(&leaf.leaf_id) {
            errors.push(format!("invalid leaf_id: {}", leaf.leaf_id));
        }
        if i > 0 && leaves[i - 1].leaf_id.as_bytes() >= leaf.leaf_id.as_bytes() {
            errors.push(format!("duplicate or unsorted leaf_id: {}", leaf.leaf_id));
        }
        if !is_lower_hex_64(&leaf.sha256) {
            errors.push(format!("{}: invalid sha256", leaf.leaf_id));
        }
        if let Some(value) = &leaf.inline_json {
            if leaf.kind == EvidenceLeafKind::SourceFile {
                errors.push(format!(
                    "{}: SourceFile cannot contain inline_json",
                    leaf.leaf_id
                ));
            }
            if contains_float(value) {
                errors.push(format!(
                    "{}: inline_json contains a floating-point number",
                    leaf.leaf_id
                ));
            }
            match canonical_json_bytes(value) {
                Ok(bytes) => {
                    if !constant_time_eq(&sha256_hex(&bytes), &leaf.sha256) {
                        errors.push(format!("{}: inline_json sha256 mismatch", leaf.leaf_id));
                    }
                    if bytes.len() as u64 != leaf.byte_size {
                        errors.push(format!("{}: inline_json byte_size mismatch", leaf.leaf_id));
                    }
                }
                Err(e) => errors.push(format!("{}: {e}", leaf.leaf_id)),
            }
        }
    }
    validate_graph(leaves, errors);
}

fn validate_parents(header: &EvidenceHeader, errors: &mut Vec<String>) {
    for parent in &header.parents {
        if !is_lower_hex_64(parent) {
            errors.push(format!("invalid parent digest: {parent}"));
        }
    }
}

fn root_for(leaves: &[EvidenceLeaf]) -> Result<String, SchemaError> {
    let hashes = leaves
        .iter()
        .map(leaf_hash)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(hex_hash(&merkle_root(&hashes)))
}

pub fn seal_evidence_bundle(
    mut header: EvidenceHeader,
    leaves: Vec<EvidenceLeaf>,
) -> Result<EvidenceBundleV1, SchemaError> {
    let mut errors = Vec::new();
    validate_leaves(&leaves, &mut errors);
    validate_parents(&header, &mut errors);
    if !errors.is_empty() {
        return Err(SchemaError::invalid(errors.join("; ")));
    }
    header.format = EVIDENCE_FORMAT.to_owned();
    header.hash_alg = EVIDENCE_HASH_ALG.to_owned();
    header.official_notice = OFFICIAL_NOTICE.to_owned();
    header.leaf_count = leaves.len() as u32;
    header.merkle_root = root_for(&leaves)?;
    let bundle_digest = sha256_hex(&canonical_json_bytes(&header)?);
    let bundle = EvidenceBundleV1 {
        header,
        leaves,
        bundle_digest,
        signatures: Vec::new(),
    };
    if canonical_json_bytes(&bundle)?.len() > MAX_EVIDENCE_BUNDLE_BYTES {
        return Err(SchemaError::invalid("evidence bundle exceeds byte limit"));
    }
    Ok(bundle)
}

fn check_match(
    field: &str,
    recorded: &str,
    recomputed: &str,
    report: &mut EvidenceVerificationReport,
) {
    if constant_time_eq(recorded, recomputed) {
        report.checks.push(format!("{field}: match"));
    } else {
        report.errors.push(format!("{field}: mismatch"));
    }
}

fn verify_case(
    bytes: &[u8],
    id: &str,
    sources: &BTreeSet<&str>,
    report: &mut EvidenceVerificationReport,
) {
    let case_report = verify_ccase_json(bytes);
    if !case_report.valid {
        report
            .errors
            .push(format!("{id}: ChangeCase verification failed"));
    }
    // Parse the strict typed case only after the independent verifier has inspected it.
    if let Ok(case) = serde_json::from_slice::<crate::ChangeCaseV1>(bytes) {
        for source in &case.sources {
            if !sources.contains(source.sha256.as_str()) {
                report.errors.push(format!(
                    "{id}: ChangeCase source missing: {}",
                    source.sha256
                ));
            }
        }
    }
    report.ccase_reports.push(case_report);
}

fn verify_payloads(
    leaves: &[EvidenceLeaf],
    attachments: &[EvidenceAttachment<'_>],
    report: &mut EvidenceVerificationReport,
) {
    let ids: BTreeSet<&str> = leaves.iter().map(|leaf| leaf.leaf_id.as_str()).collect();
    let sources: BTreeSet<&str> = leaves
        .iter()
        .filter(|leaf| leaf.kind == EvidenceLeafKind::SourceFile)
        .map(|leaf| leaf.sha256.as_str())
        .collect();
    let mut by_id = BTreeMap::new();
    for attachment in attachments {
        if !ids.contains(attachment.leaf_id) {
            report
                .errors
                .push(format!("unknown attachment: {}", attachment.leaf_id));
        }
        if by_id.insert(attachment.leaf_id, attachment.bytes).is_some() {
            report
                .errors
                .push(format!("duplicate attachment: {}", attachment.leaf_id));
        }
    }
    for leaf in leaves {
        let inline = leaf
            .inline_json
            .as_ref()
            .and_then(|value| canonical_json_bytes(value).ok());
        let attached = by_id.get(leaf.leaf_id.as_str()).copied();
        if attached.is_none() && inline.is_none() {
            report.leaves_bytes_missing += 1;
            if leaf.kind == EvidenceLeafKind::ChangeCase {
                report.checks.push(format!(
                    "{}: ChangeCase content unavailable; embedded case and source links not checked",
                    leaf.leaf_id
                ));
            }
            continue;
        }
        let mut valid = true;
        for bytes in [attached, inline.as_deref()].into_iter().flatten() {
            if bytes.len() as u64 != leaf.byte_size {
                report
                    .errors
                    .push(format!("{}: payload byte_size mismatch", leaf.leaf_id));
                valid = false;
            }
            if !constant_time_eq(&sha256_hex(bytes), &leaf.sha256) {
                report
                    .errors
                    .push(format!("{}: payload sha256 mismatch", leaf.leaf_id));
                valid = false;
            }
        }
        if leaf.inline_json.as_ref().is_some_and(contains_float)
            || (leaf.kind == EvidenceLeafKind::SourceFile && leaf.inline_json.is_some())
        {
            valid = false;
        }
        if valid {
            report.leaves_bytes_verified += 1;
        }
        if leaf.kind == EvidenceLeafKind::ChangeCase
            && let Some(bytes) = attached.or(inline.as_deref())
        {
            verify_case(bytes, &leaf.leaf_id, &sources, report);
        }
    }
}

#[must_use]
pub fn verify_evidence_bundle(
    bundle_json: &[u8],
    attachments: &[EvidenceAttachment<'_>],
    opts: &EvidenceVerifyOptions<'_>,
) -> EvidenceVerificationReport {
    let mut report = EvidenceVerificationReport::default();
    if bundle_json.len() > MAX_EVIDENCE_BUNDLE_BYTES {
        report
            .errors
            .push("evidence bundle exceeds byte limit".to_owned());
        return report;
    }
    if std::str::from_utf8(bundle_json).is_err() {
        report.errors.push("bundle is not UTF-8".to_owned());
        return report;
    }
    if let Err(e) = check_no_duplicate_json_keys(bundle_json) {
        report.errors.push(format!("strict JSON: {e}"));
        return report;
    }
    let bundle: EvidenceBundleV1 = match serde_json::from_slice(bundle_json) {
        Ok(bundle) => bundle,
        Err(e) => {
            report.errors.push(format!("schema: {e}"));
            return report;
        }
    };
    let header = &bundle.header;
    report.recorded_root = Some(header.merkle_root.clone());
    report.recorded_digest = Some(bundle.bundle_digest.clone());
    report.leaves_total = bundle.leaves.len();

    if header.format != EVIDENCE_FORMAT {
        report.errors.push("format mismatch".to_owned());
    }
    if header.hash_alg != EVIDENCE_HASH_ALG {
        report.errors.push("hash_alg mismatch".to_owned());
    }
    if header.official_notice != OFFICIAL_NOTICE {
        report.errors.push("official_notice mismatch".to_owned());
    }
    if header.leaf_count as usize != bundle.leaves.len() {
        report.errors.push("leaf_count mismatch".to_owned());
    }
    if !is_lower_hex_64(&header.merkle_root) {
        report.errors.push("invalid merkle_root".to_owned());
    }
    if !is_lower_hex_64(&bundle.bundle_digest) {
        report.errors.push("invalid bundle_digest".to_owned());
    }
    validate_parents(header, &mut report.errors);
    for parent in &header.parents {
        if !opts
            .known_parent_digests
            .iter()
            .any(|known| constant_time_eq(known, parent))
        {
            report.parents_unknown.push(parent.clone());
        }
    }
    validate_leaves(&bundle.leaves, &mut report.errors);
    if bundle.leaves.len() <= MAX_EVIDENCE_LEAVES {
        verify_payloads(&bundle.leaves, attachments, &mut report);
        match root_for(&bundle.leaves) {
            Ok(root) => {
                check_match("merkle_root", &header.merkle_root, &root, &mut report);
                report.recomputed_root = Some(root);
            }
            Err(e) => report.errors.push(format!("merkle_root: {e}")),
        }
    }
    match canonical_json_bytes(header) {
        Ok(bytes) => {
            let digest = sha256_hex(&bytes);
            check_match("bundle_digest", &bundle.bundle_digest, &digest, &mut report);
            if let Some(expected) = opts.expected_bundle_digest {
                check_match("expected_bundle_digest", expected, &digest, &mut report);
            }
            report.recomputed_digest = Some(digest);
        }
        Err(e) => report.errors.push(format!("bundle_digest: {e}")),
    }

    let structural_valid = report.errors.is_empty();
    if !bundle.signatures.is_empty() {
        report
            .errors
            .push("UNVERIFIED_SIGNATURE_PRESENT: no trusted key registry".to_owned());
    }
    if structural_valid {
        if !bundle.signatures.is_empty() {
            report.assurance_level = "UNVERIFIED_SIGNATURE".to_owned();
        } else {
            report.valid = true;
            report.assurance_level = if opts.expected_bundle_digest.is_some() {
                "ANCHOR_MATCHED"
            } else {
                "SELF_HASH_ONLY"
            }
            .to_owned();
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn header() -> EvidenceHeader {
        EvidenceHeader {
            format: String::new(),
            bundle_id: "bundle-1".to_owned(),
            project: "project".to_owned(),
            title: "evidence".to_owned(),
            dispute_kinds: vec![DisputeKind::DesignChange],
            created_at: "2026-12-01T00:00:00Z".to_owned(),
            actor: "reviewer".to_owned(),
            official_notice: String::new(),
            parents: vec![sha256_hex(b"parent")],
            rule_refs: Vec::new(),
            hash_alg: String::new(),
            leaf_count: 0,
            merkle_root: String::new(),
        }
    }

    fn source(id: &str, bytes: &[u8]) -> EvidenceLeaf {
        EvidenceLeaf {
            leaf_id: id.to_owned(),
            kind: EvidenceLeafKind::SourceFile,
            role: Some(SourceRole::Attachment),
            file_name: format!("{id}.bin"),
            media_type: "application/octet-stream".to_owned(),
            byte_size: bytes.len() as u64,
            sha256: sha256_hex(bytes),
            producer: "test".to_owned(),
            derived_from: Vec::new(),
            inline_json: None,
        }
    }

    fn inline(id: &str, value: Value) -> Result<EvidenceLeaf, SchemaError> {
        let bytes = canonical_json_bytes(&value)?;
        let mut leaf = source(id, &bytes);
        leaf.kind = EvidenceLeafKind::DerivedReport;
        leaf.role = None;
        leaf.inline_json = Some(value);
        Ok(leaf)
    }

    fn fixture() -> Result<EvidenceBundleV1, SchemaError> {
        let mut report = inline("b", json!({"count": 7, "status": "checked"}))?;
        report.derived_from.push("a".to_owned());
        seal_evidence_bundle(header(), vec![source("a", b"original"), report])
    }

    fn verify(bundle: &EvidenceBundleV1) -> Result<EvidenceVerificationReport, SchemaError> {
        Ok(verify_evidence_bundle(
            &canonical_json_bytes(bundle)?,
            &[],
            &EvidenceVerifyOptions::default(),
        ))
    }

    #[test]
    fn rfc6962_vectors_and_every_inclusion_path() -> Result<(), SchemaError> {
        // Independent SHA-256 fixtures for inputs [0x00, i], i=0..6.
        let hashes: Vec<[u8; 32]> = (0u8..7).map(|i| Sha256::digest([0, i]).into()).collect();
        assert_eq!(
            hex_hash(&merkle_root(&[])),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        let vectors = [
            (
                1,
                "96a296d224f285c67bee93c30f8a309157f0daa35dc5b87e410b78630a09cfc7",
            ),
            (
                2,
                "a20bf9a7cc2dc8a08f5f415a71b19f6ac427bab54d24eec868b5d3103449953a",
            ),
            (
                3,
                "3b6cccd7e3e023ff393006f030315ee7ad9eb111b022b41fba7e5b7a3973f688",
            ),
            (
                5,
                "b855b42d6c30f5b087e05266783fbd6e394f7b926013ccaa67700a8b0c5a596f",
            ),
            (
                7,
                "3560191803028444b232018ac047fdb561c09c23a7a6876c85e08b5e4d48e9f3",
            ),
        ];
        for (n, expected) in vectors {
            let subset = &hashes[..n];
            assert_eq!(hex_hash(&merkle_root(subset)), expected);
            assert!(merkle_inclusion_proof(subset, n).is_none());
            for index in 0..n {
                let proof = merkle_inclusion_proof(subset, index)
                    .ok_or_else(|| SchemaError::invalid("missing proof"))?;
                assert!(verify_inclusion(&proof, expected));
                let mut tampered = proof.clone();
                tampered.leaf_hash[0] ^= 1;
                assert!(!verify_inclusion(&tampered, expected));
                let mut excess = proof.clone();
                excess.audit_path.push([0; 32]);
                assert!(!verify_inclusion(&excess, expected));
                let mut bad_index = proof.clone();
                bad_index.leaf_index = n;
                assert!(!verify_inclusion(&bad_index, expected));
                if !proof.audit_path.is_empty() {
                    let mut tampered = proof.clone();
                    tampered.audit_path[0][0] ^= 1;
                    assert!(!verify_inclusion(&tampered, expected));
                    tampered.audit_path.pop();
                    assert!(!verify_inclusion(&tampered, expected));
                }
            }
        }
        assert!(merkle_inclusion_proof(&[], 0).is_none());
        Ok(())
    }

    #[test]
    fn roundtrip_anchor_and_attachment_verification() -> Result<(), SchemaError> {
        let bundle = fixture()?;
        let bytes = canonical_json_bytes(&bundle)?;
        let attachment = [EvidenceAttachment {
            leaf_id: "a",
            bytes: b"original",
        }];
        let report = verify_evidence_bundle(&bytes, &attachment, &EvidenceVerifyOptions::default());
        assert!(report.valid, "{:?}", report.errors);
        assert_eq!(report.assurance_level, "SELF_HASH_ONLY");
        assert_eq!(report.leaves_bytes_verified, 2);
        assert_eq!(report.leaves_bytes_missing, 0);
        assert_eq!(report.parents_unknown, bundle.header.parents);
        let known = [bundle.header.parents[0].as_str()];
        let opts = EvidenceVerifyOptions {
            expected_bundle_digest: Some(&bundle.bundle_digest),
            known_parent_digests: &known,
        };
        let report = verify_evidence_bundle(&bytes, &attachment, &opts);
        assert!(report.valid);
        assert_eq!(report.assurance_level, "ANCHOR_MATCHED");
        assert!(report.parents_unknown.is_empty());
        let wrong = sha256_hex(b"wrong");
        let opts = EvidenceVerifyOptions {
            expected_bundle_digest: Some(&wrong),
            ..opts
        };
        let report = verify_evidence_bundle(&bytes, &attachment, &opts);
        assert!(!report.valid);
        assert_eq!(report.assurance_level, "INVALID");
        Ok(())
    }

    #[test]
    fn redaction_preserves_commitment_and_proof() -> Result<(), SchemaError> {
        let mut bundle = fixture()?;
        let before = leaf_hash(&bundle.leaves[1])?;
        let hashes = bundle
            .leaves
            .iter()
            .map(leaf_hash)
            .collect::<Result<Vec<_>, _>>()?;
        let proof = merkle_inclusion_proof(&hashes, 1)
            .ok_or_else(|| SchemaError::invalid("missing proof"))?;
        bundle.leaves[1].inline_json = None;
        assert_eq!(before, leaf_hash(&bundle.leaves[1])?);
        assert_eq!(root_for(&bundle.leaves)?, bundle.header.merkle_root);
        assert!(verify_inclusion(&proof, &bundle.header.merkle_root));
        let report = verify(&bundle)?;
        assert!(report.valid);
        assert_eq!(report.leaves_bytes_missing, 2);
        Ok(())
    }

    #[test]
    fn metadata_payload_order_and_graph_tampering() -> Result<(), SchemaError> {
        let bundle = fixture()?;
        let mut edited = bundle.clone();
        edited.leaves[0].file_name.push('x');
        assert!(!verify(&edited)?.valid);
        let mut edited = bundle.clone();
        edited.leaves[1].inline_json = Some(json!({"count": 8, "status": "checked"}));
        assert!(!verify(&edited)?.valid);
        let mut edited = bundle.clone();
        edited.leaves.swap(0, 1);
        assert!(!verify(&edited)?.valid);
        assert!(seal_evidence_bundle(header(), edited.leaves).is_err());
        let mut edited = bundle.clone();
        edited.leaves[0].derived_from.push("b".to_owned());
        assert!(!verify(&edited)?.valid);
        assert!(seal_evidence_bundle(header(), edited.leaves).is_err());
        let mut edited = bundle.clone();
        edited.leaves[1].derived_from.push("missing".to_owned());
        assert!(seal_evidence_bundle(header(), edited.leaves).is_err());
        let bytes = canonical_json_bytes(&bundle)?;
        let attachment = [EvidenceAttachment {
            leaf_id: "a",
            bytes: b"priginal",
        }];
        assert!(
            !verify_evidence_bundle(&bytes, &attachment, &EvidenceVerifyOptions::default()).valid
        );
        Ok(())
    }

    #[test]
    fn strict_json_and_float_rejection() -> Result<(), SchemaError> {
        let mut bundle = fixture()?;
        let report = verify_evidence_bundle(
            br#"{"header":{},"header":{}}"#,
            &[],
            &EvidenceVerifyOptions::default(),
        );
        assert!(!report.valid);
        assert!(
            report
                .errors
                .iter()
                .any(|e| e.contains("DUPLICATE_JSON_KEY"))
        );
        let mut raw =
            serde_json::to_value(&bundle).map_err(|e| SchemaError::invalid(e.to_string()))?;
        raw["unexpected"] = json!(true);
        let report = verify_evidence_bundle(
            &canonical_json_bytes(&raw)?,
            &[],
            &EvidenceVerifyOptions::default(),
        );
        assert!(!report.valid);
        let float = inline("b", json!({"nested":[{"number":1.5}]}))?;
        assert!(leaf_hash(&float).is_err());
        assert!(seal_evidence_bundle(header(), vec![float.clone()]).is_err());
        bundle.leaves[1] = float;
        assert!(!verify(&bundle)?.valid);
        Ok(())
    }

    #[test]
    fn signature_never_upgrades_assurance() -> Result<(), SchemaError> {
        let mut bundle = fixture()?;
        bundle.signatures.push(SignatureEntry {
            key_id: sha256_hex(b"key"),
            algorithm: "Ed25519".to_owned(),
            signer: "untrusted".to_owned(),
            signed_at: "2026-12-01T00:00:00Z".to_owned(),
            signature_hex: "00".repeat(64),
        });
        let bytes = canonical_json_bytes(&bundle)?;
        let opts = EvidenceVerifyOptions {
            expected_bundle_digest: Some(&bundle.bundle_digest),
            ..EvidenceVerifyOptions::default()
        };
        let report = verify_evidence_bundle(&bytes, &[], &opts);
        assert!(!report.valid);
        assert_eq!(report.assurance_level, "UNVERIFIED_SIGNATURE");
        bundle.leaves[0].sha256 = sha256_hex(b"tamper");
        assert_eq!(verify(&bundle)?.assurance_level, "INVALID");
        Ok(())
    }

    #[test]
    fn rejects_illegal_leaf_and_parent_metadata() -> Result<(), SchemaError> {
        for id in ["", "/absolute", "a/../b", "Upper", "a b"] {
            assert!(seal_evidence_bundle(header(), vec![source(id, b"x")]).is_err());
        }
        assert!(seal_evidence_bundle(header(), vec![]).is_err());
        assert!(
            seal_evidence_bundle(header(), vec![source("a", b"x"), source("a", b"x")]).is_err()
        );
        let mut h = header();
        h.parents.push("BAD".to_owned());
        assert!(seal_evidence_bundle(h, vec![source("a", b"x")]).is_err());
        let mut leaf = inline("a", json!({"x":1}))?;
        leaf.kind = EvidenceLeafKind::SourceFile;
        assert!(seal_evidence_bundle(header(), vec![leaf]).is_err());
        Ok(())
    }

    #[test]
    fn change_case_sources_are_bound_to_source_leaves() -> Result<(), SchemaError> {
        let original = source("a", b"original");
        let case = crate::ChangeCaseV1::seal(crate::ChangeCaseBody {
            format: crate::CCASE_FORMAT.to_owned(),
            case_id: "case-1".to_owned(),
            project: "project".to_owned(),
            title: "change".to_owned(),
            created_at: "2026-12-01T00:00:00Z".to_owned(),
            actor: "reviewer".to_owned(),
            official_notice: OFFICIAL_NOTICE.to_owned(),
            previous_hash: None,
            sources: vec![crate::SourceRef {
                role: SourceRole::Attachment,
                file_name: original.file_name.clone(),
                sha256: original.sha256.clone(),
                byte_size: original.byte_size,
                media_type: original.media_type.clone(),
            }],
            boq_diff: None,
            rule_refs: Vec::new(),
            pins: Vec::new(),
            review_state: crate::ReviewState::Open,
            decision: None,
        })?;
        let mut leaf = inline(
            "b",
            serde_json::to_value(&case).map_err(|e| SchemaError::invalid(e.to_string()))?,
        )?;
        leaf.kind = EvidenceLeafKind::ChangeCase;
        let bundle = seal_evidence_bundle(header(), vec![original.clone(), leaf.clone()])?;
        let report = verify(&bundle)?;
        assert!(report.valid, "{:?}", report.errors);
        assert_eq!(report.ccase_reports.len(), 1);
        assert!(report.ccase_reports[0].valid);
        let absent = seal_evidence_bundle(header(), vec![leaf.clone()])?;
        let report = verify(&absent)?;
        assert!(!report.valid);
        assert!(
            report
                .errors
                .iter()
                .any(|e| e.contains("ChangeCase source missing"))
        );
        let mut invalid = case;
        invalid.case_digest = sha256_hex(b"forged");
        let mut invalid_leaf = inline(
            "b",
            serde_json::to_value(&invalid).map_err(|e| SchemaError::invalid(e.to_string()))?,
        )?;
        invalid_leaf.kind = EvidenceLeafKind::ChangeCase;
        let forged = seal_evidence_bundle(header(), vec![original.clone(), invalid_leaf])?;
        assert!(!verify(&forged)?.valid);
        let bytes = canonical_json_bytes(&leaf.inline_json)?;
        leaf.inline_json = None;
        let redacted = seal_evidence_bundle(header(), vec![original, leaf])?;
        let report = verify_evidence_bundle(
            &canonical_json_bytes(&redacted)?,
            &[EvidenceAttachment {
                leaf_id: "b",
                bytes: &bytes,
            }],
            &EvidenceVerifyOptions::default(),
        );
        assert!(report.valid, "{:?}", report.errors);
        assert_eq!(report.ccase_reports.len(), 1);
        Ok(())
    }

    #[test]
    fn bounds_and_attachment_identity_are_enforced() -> Result<(), SchemaError> {
        let leaves: Vec<_> = (0..=MAX_EVIDENCE_LEAVES)
            .map(|i| source(&format!("leaf-{i:04}"), b"x"))
            .collect();
        assert!(seal_evidence_bundle(header(), leaves).is_err());
        let oversized = vec![b' '; MAX_EVIDENCE_BUNDLE_BYTES + 1];
        let report = verify_evidence_bundle(&oversized, &[], &EvidenceVerifyOptions::default());
        assert!(!report.valid);
        let bundle = fixture()?;
        let bytes = canonical_json_bytes(&bundle)?;
        let attachments = [
            EvidenceAttachment {
                leaf_id: "a",
                bytes: b"original",
            },
            EvidenceAttachment {
                leaf_id: "a",
                bytes: b"original",
            },
            EvidenceAttachment {
                leaf_id: "unknown",
                bytes: b"x",
            },
        ];
        let report =
            verify_evidence_bundle(&bytes, &attachments, &EvidenceVerifyOptions::default());
        assert!(!report.valid);
        assert!(
            report
                .errors
                .iter()
                .any(|e| e.contains("duplicate attachment"))
        );
        assert!(
            report
                .errors
                .iter()
                .any(|e| e.contains("unknown attachment"))
        );

        // Audit #5 P2-04: verify_inclusion_for_leaf binds BOTH recomputed leaf hash and tree_size!
        let leaf_hashes: Vec<[u8; 32]> = bundle
            .leaves
            .iter()
            .map(leaf_hash)
            .collect::<Result<_, _>>()?;
        let real_proof = merkle_inclusion_proof(&leaf_hashes, 0)
            .ok_or_else(|| SchemaError::invalid("missing proof for index 0"))?;
        let mut forged_proof = real_proof.clone();
        forged_proof.tree_size = 1;
        forged_proof.leaf_index = 0;
        forged_proof.audit_path.clear();
        let leaf_a = bundle
            .leaves
            .first()
            .ok_or_else(|| SchemaError::invalid("missing leaf 0"))?;
        assert!(!verify_inclusion_for_leaf(
            leaf_a,
            &forged_proof,
            bundle.leaves.len(),
            &bundle.header.merkle_root
        ));
        assert!(verify_inclusion_for_leaf(
            leaf_a,
            &real_proof,
            bundle.leaves.len(),
            &bundle.header.merkle_root
        ));

        // Fable C3 P1-01: tampering inline_json while preserving sha256/byte_size MUST fail!
        let inline_idx = bundle
            .leaves
            .iter()
            .position(|l| l.inline_json.is_some())
            .ok_or_else(|| SchemaError::invalid("missing inline leaf"))?;
        let inline_proof = merkle_inclusion_proof(&leaf_hashes, inline_idx)
            .ok_or_else(|| SchemaError::invalid("missing inline proof"))?;
        let mut forged_inline_leaf = bundle.leaves[inline_idx].clone();
        assert!(verify_inclusion_for_leaf(
            &forged_inline_leaf,
            &inline_proof,
            bundle.leaves.len(),
            &bundle.header.merkle_root
        ));
        forged_inline_leaf.inline_json = Some(json!({"forged_shortfall": "0"}));
        assert!(!verify_inclusion_for_leaf(
            &forged_inline_leaf,
            &inline_proof,
            bundle.leaves.len(),
            &bundle.header.merkle_root
        ));

        // Fable C3 P2-04: non-i64/u64 JSON numbers (huge exponent / float) rejected BOTH with and without arbitrary_precision.
        let float_val: Value = serde_json::from_str(r#"{"x": 1.5}"#)
            .map_err(|e| SchemaError::invalid(e.to_string()))?;
        assert!(contains_float(&float_val));
        let parsed_huge: Result<Value, _> = serde_json::from_str(r#"{"x": 1e999}"#);
        assert!(parsed_huge.map_or(true, |v| contains_float(&v)));
        Ok(())
    }
}
