//! Deterministic, offline construction change-order evidence assembly.
pub mod html;
pub use html::render_evidence_html;

use arch_boq::{
    diff_xlsx_revisions, export_change_xlsx, extract_docx_tables, inspect_xlsx_health,
    seal_ccase_from_diff, xray_workbook,
};
use arch_reality::parse_and_sanitize_blueprint_svg;
use arch_schema::{
    ChangeCaseV1, DisputeKind, EvidenceAttachment, EvidenceBundleV1, EvidenceHeader, EvidenceLeaf,
    EvidenceLeafKind, EvidenceRuleRef, EvidenceVerificationReport, EvidenceVerifyOptions,
    SourceRole, canonical_json_bytes, seal_evidence_bundle, sha256_hex, verify_evidence_bundle,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
};

const BEFORE: &str = "src/boq-before.xlsx";
const AFTER: &str = "src/boq-after.xlsx";
const DIFF: &str = "derived/boq-diff.json";
const CASE: &str = "case/change.ccase.json";
const EXPORT: &str = "derived/change-2row.xlsx";
const XLSX: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
const DOCX: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.document";

#[derive(Debug)]
pub enum EvidenceError {
    Boq(arch_boq::BoqError),
    Reality(arch_reality::RealityError),
    Schema(arch_schema::SchemaError),
    Json(serde_json::Error),
    Invalid(String),
    Verification(String),
}

impl EvidenceError {
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::Boq(e) => e.code(),
            Self::Reality(e) => e.code(),
            Self::Schema(e) => e.code,
            Self::Json(_) => "EVIDENCE_JSON_ERROR",
            Self::Invalid(_) => "INVALID_EVIDENCE_INPUT",
            Self::Verification(_) => "EVIDENCE_VERIFICATION_FAILED",
        }
    }
}

impl fmt::Display for EvidenceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Boq(e) => write!(f, "{e}"),
            Self::Reality(e) => write!(f, "{e}"),
            Self::Schema(e) => write!(f, "{e}"),
            Self::Json(e) => write!(f, "{}: {e}", self.code()),
            Self::Invalid(m) | Self::Verification(m) => write!(f, "{}: {m}", self.code()),
        }
    }
}
impl std::error::Error for EvidenceError {}

impl From<arch_boq::BoqError> for EvidenceError {
    fn from(e: arch_boq::BoqError) -> Self {
        Self::Boq(e)
    }
}
impl From<arch_reality::RealityError> for EvidenceError {
    fn from(e: arch_reality::RealityError) -> Self {
        Self::Reality(e)
    }
}
impl From<arch_schema::SchemaError> for EvidenceError {
    fn from(e: arch_schema::SchemaError) -> Self {
        Self::Schema(e)
    }
}
impl From<serde_json::Error> for EvidenceError {
    fn from(e: serde_json::Error) -> Self {
        Self::Json(e)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct NamedBytes<'a> {
    pub file_name: &'a str,
    pub bytes: &'a [u8],
}

#[derive(Clone, Debug)]
pub struct RuleFindingsInput {
    pub leaf_id: String,
    pub producer: String,
    pub file_name: String,
    pub rule_ref: EvidenceRuleRef,
    pub findings_json: Value,
}

#[derive(Clone, Debug)]
pub struct ChangeOrderInputs<'a> {
    pub bundle_id: &'a str,
    pub case_id: &'a str,
    pub project: &'a str,
    pub title: &'a str,
    pub actor: &'a str,
    pub created_at: &'a str,
    pub parents: Vec<String>,
    pub previous_case_digest: Option<String>,
    pub dispute_kinds: Vec<DisputeKind>,
    pub before_boq: NamedBytes<'a>,
    pub after_boq: NamedBytes<'a>,
    pub plan_svgs: &'a [NamedBytes<'a>],
    pub contract_docx: &'a [NamedBytes<'a>],
    pub audit_head_json: Option<Value>,
    pub rule_findings: Vec<RuleFindingsInput>,
}

#[derive(Clone, Debug)]
pub struct BuiltEvidence {
    pub bundle: EvidenceBundleV1,
    pub bundle_json: String,
    pub attachments: Vec<(String, Vec<u8>)>,
    pub verification: EvidenceVerificationReport,
    pub html: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DerivationCheck {
    pub leaf_id: String,
    pub producer: String,
    pub matches: bool,
    pub detail: String,
}

fn basename(id: &str) -> &str {
    id.rsplit('/').next().unwrap_or(id)
}

fn source_leaf(
    id: &str,
    input: NamedBytes<'_>,
    media_type: &str,
    role: SourceRole,
    producer: &str,
    deps: &[&str],
) -> EvidenceLeaf {
    EvidenceLeaf {
        leaf_id: id.to_owned(),
        kind: EvidenceLeafKind::SourceFile,
        role: Some(role),
        file_name: input.file_name.to_owned(),
        media_type: media_type.to_owned(),
        byte_size: input.bytes.len() as u64,
        sha256: sha256_hex(input.bytes),
        producer: producer.to_owned(),
        derived_from: deps.iter().map(|s| (*s).to_owned()).collect(),
        inline_json: None,
    }
}

fn json_leaf(
    id: &str,
    kind: EvidenceLeafKind,
    producer: &str,
    file_name: &str,
    deps: &[&str],
    value: Value,
) -> Result<EvidenceLeaf, EvidenceError> {
    let bytes = canonical_json_bytes(&value)?;
    Ok(EvidenceLeaf {
        leaf_id: id.to_owned(),
        kind,
        role: None,
        file_name: file_name.to_owned(),
        media_type: "application/json".to_owned(),
        byte_size: bytes.len() as u64,
        sha256: sha256_hex(&bytes),
        producer: producer.to_owned(),
        derived_from: deps.iter().map(|s| (*s).to_owned()).collect(),
        inline_json: Some(value),
    })
}

fn derived_json<T: Serialize>(
    id: &str,
    producer: &str,
    deps: &[&str],
    report: T,
) -> Result<EvidenceLeaf, EvidenceError> {
    json_leaf(
        id,
        EvidenceLeafKind::DerivedReport,
        producer,
        basename(id),
        deps,
        serde_json::to_value(report)?,
    )
}

#[derive(Default)]
struct Assembly {
    leaves: Vec<EvidenceLeaf>,
    attachments: Vec<(String, Vec<u8>)>,
}

impl Assembly {
    fn add_source(&mut self, id: &str, input: NamedBytes<'_>, mime: &str, role: SourceRole) {
        self.leaves
            .push(source_leaf(id, input, mime, role, "input", &[]));
        self.attachments.push((id.to_owned(), input.bytes.to_vec()));
    }
}

#[derive(Clone, Copy)]
struct CaseMetadata<'a> {
    case_id: &'a str,
    previous_case_digest: Option<&'a str>,
}

struct Sources<'a> {
    leaves: BTreeMap<&'a str, &'a EvidenceLeaf>,
    bytes: BTreeMap<&'a str, &'a [u8]>,
    duplicates: BTreeSet<&'a str>,
}

impl<'a> Sources<'a> {
    fn new(leaves: &'a [EvidenceLeaf], attachments: &[EvidenceAttachment<'a>]) -> Self {
        let mut out = Self {
            leaves: BTreeMap::new(),
            bytes: BTreeMap::new(),
            duplicates: BTreeSet::new(),
        };
        for leaf in leaves {
            if out.leaves.insert(&leaf.leaf_id, leaf).is_some() {
                out.duplicates.insert(&leaf.leaf_id);
            }
        }
        for a in attachments {
            if out.bytes.insert(a.leaf_id, a.bytes).is_some() {
                out.duplicates.insert(a.leaf_id);
            }
        }
        out
    }

    fn get(&self, id: &str) -> Result<NamedBytes<'a>, EvidenceError> {
        let invalid = |reason: &str| EvidenceError::Invalid(format!("{id}: {reason}"));
        if self.duplicates.contains(id) {
            return Err(invalid("duplicate source or attachment"));
        }
        let leaf = self
            .leaves
            .get(id)
            .ok_or_else(|| invalid("source leaf missing"))?;
        let bytes = self
            .bytes
            .get(id)
            .ok_or_else(|| invalid("source attachment missing"))?;
        if leaf.kind != EvidenceLeafKind::SourceFile
            || leaf.inline_json.is_some()
            || !leaf.derived_from.is_empty()
            || leaf.byte_size != bytes.len() as u64
            || leaf.sha256 != sha256_hex(bytes)
        {
            return Err(invalid("source metadata or payload mismatch"));
        }
        Ok(NamedBytes {
            file_name: &leaf.file_name,
            bytes,
        })
    }
}

fn attachments_view(attachments: &[(String, Vec<u8>)]) -> Vec<EvidenceAttachment<'_>> {
    attachments
        .iter()
        .map(|(id, bytes)| EvidenceAttachment { leaf_id: id, bytes })
        .collect()
}

fn plan_summary(input: NamedBytes<'_>) -> Result<Value, EvidenceError> {
    let text = std::str::from_utf8(input.bytes)
        .map_err(|e| EvidenceError::Invalid(format!("SVG is not UTF-8: {e}")))?;
    let parsed = parse_and_sanitize_blueprint_svg(text)?;
    Ok(json!({
        "svg_sha256": parsed.svg_sha256,
        "byte_size": parsed.byte_size,
        "element_count": parsed.element_count,
        "line_count": parsed.line_count,
        "room_ids": parsed.rooms.iter().map(|r| &r.room_id).collect::<Vec<_>>(),
        "opening_tag_counts": parsed.opening_tag_counts,
    }))
}

fn indexed_id(id: &str, prefix: &str, suffix: &str) -> Option<usize> {
    let middle = id.strip_prefix(prefix)?.strip_suffix(suffix)?;
    let index: usize = middle.parse().ok()?;
    (index > 0 && middle == format!("{index:02}")).then_some(index)
}

struct Expected {
    id: String,
    producer: &'static str,
    result: Result<(EvidenceLeaf, Option<Vec<u8>>), EvidenceError>,
}

fn inline_expected(
    id: &str,
    producer: &'static str,
    result: Result<EvidenceLeaf, EvidenceError>,
) -> Expected {
    Expected {
        id: id.to_owned(),
        producer,
        result: result.map(|leaf| (leaf, None)),
    }
}

/// All producer computations are shared by assembly and verification. Each invocation
/// reads the original attachments, never a stored derived report.
fn derive_all(
    sources: &Sources<'_>,
    header: &EvidenceHeader,
    case: Option<CaseMetadata<'_>>,
) -> Vec<Expected> {
    let mut out = Vec::new();
    for (source_id, label) in [(BEFORE, "before"), (AFTER, "after")] {
        let health_id = format!("derived/health-{label}.json");
        let xray_id = format!("derived/xray-{label}.json");
        out.push(inline_expected(
            &health_id,
            "inspect_xlsx_health",
            (|| {
                let src = sources.get(source_id)?;
                derived_json(
                    &health_id,
                    "inspect_xlsx_health",
                    &[source_id],
                    inspect_xlsx_health(src.bytes, src.file_name, None)?,
                )
            })(),
        ));
        out.push(inline_expected(
            &xray_id,
            "xray_workbook",
            (|| {
                let src = sources.get(source_id)?;
                derived_json(
                    &xray_id,
                    "xray_workbook",
                    &[source_id],
                    xray_workbook(src.bytes, src.file_name)?,
                )
            })(),
        ));
    }
    let diff = (|| -> Result<_, EvidenceError> {
        let before = sources.get(BEFORE)?;
        let after = sources.get(AFTER)?;
        Ok(diff_xlsx_revisions(
            before.bytes,
            before.file_name,
            after.bytes,
            after.file_name,
            &header.project,
        )?)
    })();
    let diff_ref = || {
        diff.as_ref()
            .map_err(|e| EvidenceError::Invalid(format!("BOQ diff unavailable: {e}")))
    };
    out.push(inline_expected(
        DIFF,
        "diff_xlsx_revisions",
        (|| derived_json(DIFF, "diff_xlsx_revisions", &[BEFORE, AFTER], diff_ref()?))(),
    ));
    out.push(inline_expected(
        CASE,
        "seal_ccase_from_diff",
        (|| {
            let meta = case.ok_or_else(|| {
                EvidenceError::Invalid("missing or invalid ChangeCase metadata".to_owned())
            })?;
            let sealed = seal_ccase_from_diff(
                diff_ref()?,
                meta.case_id,
                &header.title,
                &header.actor,
                &header.created_at,
                meta.previous_case_digest.map(str::to_owned),
                vec![],
                vec![],
            )?;
            json_leaf(
                CASE,
                EvidenceLeafKind::ChangeCase,
                "seal_ccase_from_diff",
                basename(CASE),
                &[DIFF, BEFORE, AFTER],
                serde_json::to_value(sealed)?,
            )
        })(),
    ));
    out.push(Expected {
        id: EXPORT.to_owned(),
        producer: "export_change_xlsx",
        result: (|| {
            let bytes = export_change_xlsx(diff_ref()?)?;
            let leaf = source_leaf(
                EXPORT,
                NamedBytes {
                    file_name: basename(EXPORT),
                    bytes: &bytes,
                },
                XLSX,
                SourceRole::Attachment,
                "export_change_xlsx",
                &[DIFF],
            );
            Ok((leaf, Some(bytes)))
        })(),
    });

    // Use both declared source leaves and derivative IDs, so a missing source
    // cannot silently suppress a check for a known derivative.
    let ids = sources.leaves.keys().chain(sources.bytes.keys()).copied();
    let mut plans = BTreeSet::new();
    let mut contracts = BTreeSet::new();
    for id in ids {
        if let Some(n) =
            indexed_id(id, "src/plan-", ".svg").or_else(|| indexed_id(id, "derived/plan-", ".json"))
        {
            plans.insert(n);
        }
        if let Some(n) = indexed_id(id, "src/contract-", ".docx")
            .or_else(|| indexed_id(id, "derived/contract-tables-", ".json"))
        {
            contracts.insert(n);
        }
    }
    for n in plans {
        let source = format!("src/plan-{n:02}.svg");
        let id = format!("derived/plan-{n:02}.json");
        out.push(inline_expected(
            &id,
            "parse_and_sanitize_blueprint_svg",
            (|| {
                derived_json(
                    &id,
                    "parse_and_sanitize_blueprint_svg",
                    &[&source],
                    plan_summary(sources.get(&source)?)?,
                )
            })(),
        ));
    }
    for n in contracts {
        let source = format!("src/contract-{n:02}.docx");
        let id = format!("derived/contract-tables-{n:02}.json");
        out.push(inline_expected(
            &id,
            "extract_docx_tables",
            (|| {
                let src = sources.get(&source)?;
                derived_json(
                    &id,
                    "extract_docx_tables",
                    &[&source],
                    extract_docx_tables(src.bytes, src.file_name)?,
                )
            })(),
        ));
    }
    out
}

pub fn build_change_order_bundle(
    inp: &ChangeOrderInputs<'_>,
) -> Result<BuiltEvidence, EvidenceError> {
    let mut assembly = Assembly::default();
    assembly.add_source(BEFORE, inp.before_boq, XLSX, SourceRole::BeforeBoq);
    assembly.add_source(AFTER, inp.after_boq, XLSX, SourceRole::AfterBoq);
    for (i, src) in inp.plan_svgs.iter().enumerate() {
        assembly.add_source(
            &format!("src/plan-{:02}.svg", i + 1),
            *src,
            "image/svg+xml",
            SourceRole::Attachment,
        );
    }
    for (i, src) in inp.contract_docx.iter().enumerate() {
        assembly.add_source(
            &format!("src/contract-{:02}.docx", i + 1),
            *src,
            DOCX,
            SourceRole::Attachment,
        );
    }
    let mut rules = inp.rule_findings.iter().collect::<Vec<_>>();
    rules.sort_by(|a, b| a.leaf_id.cmp(&b.leaf_id));
    let header = EvidenceHeader {
        format: String::new(),
        bundle_id: inp.bundle_id.to_owned(),
        project: inp.project.to_owned(),
        title: inp.title.to_owned(),
        dispute_kinds: inp.dispute_kinds.clone(),
        created_at: inp.created_at.to_owned(),
        actor: inp.actor.to_owned(),
        official_notice: arch_schema::OFFICIAL_NOTICE.to_owned(),
        parents: inp.parents.clone(),
        rule_refs: rules.iter().map(|r| r.rule_ref.clone()).collect(),
        hash_alg: String::new(),
        leaf_count: 0,
        merkle_root: String::new(),
    };
    let expected = derive_all(
        &Sources::new(&assembly.leaves, &attachments_view(&assembly.attachments)),
        &header,
        Some(CaseMetadata {
            case_id: inp.case_id,
            previous_case_digest: inp.previous_case_digest.as_deref(),
        }),
    );
    for item in expected {
        let (leaf, bytes) = item.result?;
        if let Some(bytes) = bytes {
            assembly.attachments.push((leaf.leaf_id.clone(), bytes));
        }
        assembly.leaves.push(leaf);
    }
    for rule in rules {
        assembly.leaves.push(json_leaf(
            &rule.leaf_id,
            EvidenceLeafKind::RuleFindings,
            &rule.producer,
            &rule.file_name,
            &[],
            rule.findings_json.clone(),
        )?);
    }
    if let Some(head) = &inp.audit_head_json {
        assembly.leaves.push(json_leaf(
            "audit/head.json",
            EvidenceLeafKind::AuditHead,
            "audit_head",
            "head.json",
            &[],
            head.clone(),
        )?);
    }
    assembly.leaves.sort_by(|a, b| a.leaf_id.cmp(&b.leaf_id));
    assembly.attachments.sort_by(|a, b| a.0.cmp(&b.0));
    let bundle = seal_evidence_bundle(header, assembly.leaves)?;
    let bundle_json = String::from_utf8(canonical_json_bytes(&bundle)?)
        .map_err(|e| EvidenceError::Invalid(e.to_string()))?;
    let attachments = assembly.attachments;
    let view = attachments_view(&attachments);
    let verification = verify_evidence_bundle(
        bundle_json.as_bytes(),
        &view,
        &EvidenceVerifyOptions::default(),
    );
    if !verification.valid || verification.leaves_bytes_missing != 0 {
        return Err(EvidenceError::Verification(format!(
            "bundle verification: {:?}",
            verification.errors
        )));
    }
    let checks = reverify_derivations(&bundle, &view);
    if checks.iter().any(|c| !c.matches) {
        return Err(EvidenceError::Verification(format!(
            "derivation verification: {:?}",
            checks.iter().filter(|c| !c.matches).collect::<Vec<_>>()
        )));
    }
    let html = render_evidence_html(&bundle, &verification, &checks);
    Ok(BuiltEvidence {
        bundle,
        bundle_json,
        attachments,
        verification,
        html,
    })
}

/// Re-run the supported producers. Caller-supplied rule findings and audit heads
/// have no replayable inputs in this format and are covered only by bundle hashing.
#[must_use]
pub fn reverify_derivations(
    bundle: &EvidenceBundleV1,
    attachments: &[EvidenceAttachment<'_>],
) -> Vec<DerivationCheck> {
    let sources = Sources::new(&bundle.leaves, attachments);
    let case = sources
        .leaves
        .get(CASE)
        .and_then(|l| l.inline_json.as_ref())
        .and_then(|v| serde_json::from_value::<ChangeCaseV1>(v.clone()).ok());
    let expected = derive_all(
        &sources,
        &bundle.header,
        case.as_ref().map(|c| CaseMetadata {
            case_id: &c.case_id,
            previous_case_digest: c.previous_hash.as_deref(),
        }),
    );
    let known: BTreeSet<_> = expected.iter().map(|e| e.id.clone()).collect();
    let mut checks = Vec::new();
    for item in expected {
        let result = item.result.and_then(|(expected_leaf, _)| {
            let actual = sources
                .leaves
                .get(item.id.as_str())
                .ok_or_else(|| EvidenceError::Invalid("derived leaf missing".to_owned()))?;
            if sources.duplicates.contains(item.id.as_str()) || **actual != expected_leaf {
                return Err(EvidenceError::Verification(format!(
                    "recomputed leaf mismatch (expected SHA-256 {}, recorded {})",
                    expected_leaf.sha256, actual.sha256
                )));
            }
            Ok(())
        });
        checks.push(DerivationCheck {
            leaf_id: item.id,
            producer: item.producer.to_owned(),
            matches: result.is_ok(),
            detail: match result {
                Ok(()) => "recomputed payload and provenance match".to_owned(),
                Err(e) => e.to_string(),
            },
        });
    }
    for leaf in &bundle.leaves {
        if !known.contains(&leaf.leaf_id)
            && (matches!(
                leaf.kind,
                EvidenceLeafKind::DerivedReport | EvidenceLeafKind::ChangeCase
            ) || (leaf.kind == EvidenceLeafKind::SourceFile && !leaf.derived_from.is_empty()))
        {
            checks.push(DerivationCheck {
                leaf_id: leaf.leaf_id.clone(),
                producer: leaf.producer.clone(),
                matches: false,
                detail: "unsupported derived leaf".to_owned(),
            });
        }
    }
    checks.sort_by(|a, b| a.leaf_id.cmp(&b.leaf_id));
    checks
}

#[cfg(test)]
mod tests {
    use super::*;
    use arch_boq::{
        SafetyFeeInput, SafetyWorkType, calc_safety_management_fee,
        samples::{SyntheticDemoPack, build_demo_pack},
        scan_unfair_subcontract_clauses,
    };

    const SVG: &[u8] = br#"<svg viewBox="0 0 100 100"><line x1="0" y1="0" x2="50" y2="0"/></svg>"#;

    fn rule(id: &str, value: Value) -> RuleFindingsInput {
        RuleFindingsInput {
            leaf_id: format!("rules/{id}.json"),
            producer: "hyeja_rules".to_owned(),
            file_name: format!("{id}.json"),
            rule_ref: EvidenceRuleRef {
                pack_id: "hyeja_rules".to_owned(),
                effective_date: "2025-01-01".to_owned(),
                clause_code: id.to_owned(),
                verdict: "REVIEW".to_owned(),
                note: "synthetic test".to_owned(),
            },
            findings_json: value,
        }
    }

    fn input<'a>(
        demo: &'a SyntheticDemoPack,
        plans: &'a [NamedBytes<'a>],
    ) -> ChangeOrderInputs<'a> {
        ChangeOrderInputs {
            bundle_id: "bundle-01",
            case_id: "case-01",
            project: "테스트 현장",
            title: "설계변경",
            actor: "검토자",
            created_at: "2026-12-01T00:00:00Z",
            parents: vec![sha256_hex(b"parent evidence")],
            previous_case_digest: Some(sha256_hex(b"prior case")),
            dispute_kinds: vec![DisputeKind::DesignChange],
            before_boq: NamedBytes {
                file_name: demo.before_name,
                bytes: &demo.before_xlsx,
            },
            after_boq: NamedBytes {
                file_name: demo.after_name,
                bytes: &demo.after_xlsx,
            },
            plan_svgs: plans,
            contract_docx: &[],
            audit_head_json: Some(
                json!({"seq": 4, "entry_hash": sha256_hex(b"audit"), "entry_count": 4}),
            ),
            rule_findings: vec![],
        }
    }

    #[test]
    fn demo_roundtrip_and_anchor() -> Result<(), EvidenceError> {
        let demo = build_demo_pack()?;
        let plans = [NamedBytes {
            file_name: "plan.svg",
            bytes: SVG,
        }];
        let mut inp = input(&demo, &plans);
        let safety = calc_safety_management_fee(&SafetyFeeInput {
            work_type: SafetyWorkType::Building,
            material_cost_krw: "100000000".to_owned(),
            direct_labor_cost_krw: "200000000".to_owned(),
            owner_supplied_material_cost_krw: "0".to_owned(),
            health_manager_target: false,
            declared_safety_fee_krw: None,
            change_order_input: None,
        })?;
        let unfair = scan_unfair_subcontract_clauses(
            "설계변경으로 발생하는 모든 추가 비용은 수급사업자가 부담한다.",
        )?;
        inp.rule_findings = vec![
            rule("safety", serde_json::to_value(safety)?),
            rule("unfair", serde_json::to_value(unfair)?),
        ];
        let built = build_change_order_bundle(&inp)?;
        assert!(built.verification.valid);
        assert_eq!(built.verification.assurance_level, "SELF_HASH_ONLY");
        assert_eq!(built.verification.leaves_bytes_missing, 0);
        assert_eq!(built.bundle.header.rule_refs.len(), 2);
        let attachments = attachments_view(&built.attachments);
        let checks = reverify_derivations(&built.bundle, &attachments);
        assert_eq!(checks.len(), 8);
        assert!(checks.iter().all(|c| c.matches), "{checks:?}");
        let case = built
            .bundle
            .leaves
            .iter()
            .find(|l| l.leaf_id == CASE)
            .and_then(|l| l.inline_json.as_ref())
            .ok_or_else(|| EvidenceError::Invalid("case missing".to_owned()))?;
        assert_eq!(
            case.get("previous_hash").and_then(Value::as_str),
            inp.previous_case_digest.as_deref()
        );
        let anchored = verify_evidence_bundle(
            built.bundle_json.as_bytes(),
            &attachments,
            &EvidenceVerifyOptions {
                expected_bundle_digest: Some(&built.bundle.bundle_digest),
                known_parent_digests: &[],
            },
        );
        assert!(anchored.valid);
        assert_eq!(anchored.assurance_level, "ANCHOR_MATCHED");
        let again = build_change_order_bundle(&inp)?;
        assert_eq!(built.bundle_json, again.bundle_json);
        assert_eq!(built.attachments, again.attachments);
        Ok(())
    }

    #[test]
    fn tamper_and_resealed_forgery_are_detected() -> Result<(), EvidenceError> {
        let demo = build_demo_pack()?;
        let built = build_change_order_bundle(&input(&demo, &[]))?;
        let mut altered = built.attachments.clone();
        let byte = altered
            .iter_mut()
            .find(|(id, _)| id == AFTER)
            .and_then(|(_, b)| b.first_mut())
            .ok_or_else(|| EvidenceError::Invalid("after missing".to_owned()))?;
        *byte ^= 1;
        let report = verify_evidence_bundle(
            built.bundle_json.as_bytes(),
            &attachments_view(&altered),
            &EvidenceVerifyOptions::default(),
        );
        assert!(!report.valid);
        assert!(
            reverify_derivations(&built.bundle, &attachments_view(&altered))
                .iter()
                .any(|c| c.leaf_id == DIFF && !c.matches)
        );
        let mut forged = built.bundle.clone();
        let diff = forged
            .leaves
            .iter_mut()
            .find(|l| l.leaf_id == DIFF)
            .ok_or_else(|| EvidenceError::Invalid("diff missing".to_owned()))?;
        // A new self-consistent Merkle seal over a fake derived payload is still not a valid derivation.
        let fake = json!({"forged": true});
        let canonical = canonical_json_bytes(&fake)?;
        diff.sha256 = sha256_hex(&canonical);
        diff.byte_size = canonical.len() as u64;
        diff.inline_json = Some(fake);
        let forged = seal_evidence_bundle(forged.header, forged.leaves)?;
        let view = attachments_view(&built.attachments);
        assert!(
            verify_evidence_bundle(
                &canonical_json_bytes(&forged)?,
                &view,
                &EvidenceVerifyOptions::default()
            )
            .valid
        );
        assert!(
            reverify_derivations(&forged, &view)
                .iter()
                .any(|c| c.leaf_id == DIFF && !c.matches)
        );
        let mut missing = built.bundle.clone();
        missing.leaves.retain(|l| l.leaf_id != DIFF);
        assert!(
            reverify_derivations(&missing, &view)
                .iter()
                .any(|c| c.leaf_id == DIFF && !c.matches)
        );
        Ok(())
    }

    #[test]
    fn html_is_escaped_offline_and_printable() -> Result<(), EvidenceError> {
        let demo = build_demo_pack()?;
        let mut inp = input(&demo, &[]);
        inp.title = "<script>alert(1)</script>";
        inp.project = "<script>alert(1)</script> https://example.invalid http://example.invalid & \" ' <img onclick='x'>";
        let built = build_change_order_bundle(&inp)?;
        assert!(!built.html.contains("<script>"));
        assert!(!built.html.contains("<img"));
        assert!(!built.html.contains("http://"));
        assert!(!built.html.contains("https://"));
        assert!(built.html.contains("&lt;script&gt;"));
        assert!(built.html.contains("&amp;"));
        assert!(built.html.contains("&quot;"));
        assert!(built.html.contains("&#39;"));
        assert!(built.html.contains(&built.bundle.bundle_digest));
        assert!(built.html.contains(&built.bundle.header.merkle_root));
        assert!(built.html.contains("@media print"));
        assert!(
            built
                .html
                .contains("외부 대조(내용증명·발송 기록 등) 전 단계 — 자체 해시 일치만 확인됨")
        );
        Ok(())
    }

    #[test]
    fn fable_p2_04_rejects_non_i64_u64_numbers_under_workspace_arbitrary_precision()
    -> Result<(), EvidenceError> {
        // Because `arch_evidence` depends on `arch_boq` -> `xlsx_read` (`serde_json/arbitrary_precision`),
        // this test exercises the EXACT feature-unified binary build against `1e999` and `u64::MAX + 1`.
        for raw_num in [
            "1e999",
            "18446744073709551616",
            "-9223372036854775809",
            "1.5",
        ] {
            let payload = format!(r#"{{"bad":{raw_num}}}"#);
            let val: Value = serde_json::from_str(&payload)?;
            let leaf = json_leaf(
                "derived/bad.json",
                EvidenceLeafKind::DerivedReport,
                "test",
                "bad.json",
                &[],
                val,
            )?;
            let hdr = EvidenceHeader {
                format: String::new(),
                bundle_id: "EVID-FLOAT-TEST".to_owned(),
                project: "PRJ-TEST".to_owned(),
                title: "Float Ban".to_owned(),
                actor: "tester".to_owned(),
                created_at: "2026-12-02T00:00:00Z".to_owned(),
                official_notice: arch_schema::OFFICIAL_NOTICE.to_owned(),
                parents: Vec::new(),
                dispute_kinds: vec![DisputeKind::DesignChange],
                rule_refs: Vec::new(),
                hash_alg: String::new(),
                leaf_count: 0,
                merkle_root: String::new(),
            };
            assert!(
                seal_evidence_bundle(hdr, vec![leaf]).is_err(),
                "expected float/overflow number '{raw_num}' to be rejected under arbitrary_precision"
            );
        }
        Ok(())
    }
}
