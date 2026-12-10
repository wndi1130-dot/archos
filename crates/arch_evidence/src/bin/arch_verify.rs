//! `arch_verify` — Standalone Zero-Network Offline Legal Evidence & `.ccase` Verifier CLI.
//!
//! Independent command-line verifier for construction dispute experts, public auditors, and
//! subcontractors verifying ArchOS artifacts offline:
//! - `arch_verify ccase <file.ccase.json> [--json]`
//! - `arch_verify evidence <bundle.evidence.json> [--attach <leaf_id>=<path>]... [--expected-digest <hex64>] [--reverify-derivations] [--json]`
//! - `arch_verify prove <bundle.evidence.json> --leaf <leaf_id> [--out <proof.json>]`
//! - `arch_verify check-proof <proof.json> --expected-root <hex64> --expected-tree-size <N> [--json]`
//!
//! Exit codes:
//! - `0`: Cryptographic & structural verification PASSED (including all derivation checks when requested).
//! - `2`: Tampering, hash mismatch, missing attachment, or verification failure (Fail-Closed).
//! - `1`: Usage error or local file I/O error.

use arch_evidence::reverify_derivations;
use arch_schema::{
    EvidenceAttachment, EvidenceBundleV1, EvidenceLeaf, EvidenceVerifyOptions,
    MAX_EVIDENCE_BUNDLE_BYTES, MerkleInclusionProof, canonical_json_bytes,
    check_no_duplicate_json_keys, constant_time_eq, leaf_hash, merkle_inclusion_proof,
    verify_ccase_json, verify_evidence_bundle, verify_inclusion_for_leaf,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;
use std::process::ExitCode;

const MAX_CCASE_BYTES: usize = 4 * 1024 * 1024;
const MAX_ATTACHMENT_BYTES: usize = 32 * 1024 * 1024;
const MAX_PROOF_BYTES: usize = 2 * 1024 * 1024;
const SELECTIVE_PROOF_FORMAT: &str = "archos-rfc6962-selective-proof-1";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SelectiveDisclosureProofFile {
    format: String,
    bundle_digest: String,
    merkle_root: String,
    tree_size: usize,
    leaf: EvidenceLeaf,
    proof: MerkleInclusionProof,
}

fn read_bounded(path: &Path, max_bytes: usize) -> Result<Vec<u8>, String> {
    let f = File::open(path).map_err(|e| format!("failed to open '{}': {e}", path.display()))?;
    let mut limited = f.take((max_bytes as u64).saturating_add(1));
    let mut buf = Vec::new();
    limited
        .read_to_end(&mut buf)
        .map_err(|e| format!("failed to read '{}': {e}", path.display()))?;
    if buf.len() > max_bytes {
        return Err(format!(
            "FILE_TOO_LARGE: '{}' exceeds {} byte safety cap",
            path.display(),
            max_bytes
        ));
    }
    Ok(buf)
}

fn usage_text() -> String {
    [
        "ArchOS Offline Legal Evidence Verifier (arch_verify)",
        "Usage:",
        "  arch_verify ccase <file.ccase.json> [--json]",
        "  arch_verify evidence <bundle.evidence.json> [--attach <leaf_id>=<path>]... [--expected-digest <hex64>] [--reverify-derivations] [--allow-missing-attachments] [--json]",
        "  arch_verify prove <bundle.evidence.json> --leaf <leaf_id> [--out <proof.json>]",
        "  arch_verify check-proof <proof.json> --expected-root <hex64> --expected-tree-size <N> [--json]",
        "Exit codes: 0 = PASS, 2 = VERIFICATION_FAILED, 1 = USAGE_OR_IO_ERROR",
    ]
    .join("\n")
}

fn cmd_ccase(args: &[String]) -> (i32, String, String) {
    let mut path: Option<&str> = None;
    let mut as_json = false;
    for a in args {
        if a == "--json" {
            as_json = true;
        } else if a.starts_with("--") {
            return (
                1,
                String::new(),
                format!("unknown flag '{a}'\n{}", usage_text()),
            );
        } else if path.is_none() {
            path = Some(a.as_str());
        } else {
            return (1, String::new(), format!("unexpected extra argument '{a}'"));
        }
    }
    let Some(p) = path else {
        return (1, String::new(), usage_text());
    };
    let bytes = match read_bounded(Path::new(p), MAX_CCASE_BYTES) {
        Ok(b) => b,
        Err(e) => return (1, String::new(), e),
    };
    let rep = verify_ccase_json(&bytes);
    let code = if rep.valid { 0 } else { 2 };
    let out = if as_json {
        serde_json::to_string_pretty(&rep).unwrap_or_else(|_| "{\"valid\":false}".to_owned())
    } else if rep.valid {
        format!(
            "PASS ccase ({}) digest={}",
            rep.authenticity_level,
            rep.recomputed_digest.as_deref().unwrap_or("-")
        )
    } else {
        format!("FAIL ccase: {}", rep.errors.join(" | "))
    };
    (code, out, String::new())
}

fn cmd_evidence(args: &[String]) -> (i32, String, String) {
    let mut path: Option<&str> = None;
    let mut attach_specs: Vec<(String, String)> = Vec::new();
    let mut expected_digest: Option<String> = None;
    let mut reverify = false;
    let mut allow_missing = false;
    let mut as_json = false;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => {
                as_json = true;
                i += 1;
            }
            "--reverify-derivations" => {
                reverify = true;
                i += 1;
            }
            "--allow-missing-attachments" => {
                allow_missing = true;
                i += 1;
            }
            "--expected-digest" if i + 1 < args.len() => {
                expected_digest = Some(args[i + 1].clone());
                i += 2;
            }
            "--attach" if i + 1 < args.len() => {
                let spec = &args[i + 1];
                let Some((leaf_id, file_path)) = spec.split_once('=') else {
                    return (
                        1,
                        String::new(),
                        format!("invalid --attach '{spec}'; expected <leaf_id>=<path>"),
                    );
                };
                if leaf_id.is_empty() || file_path.is_empty() {
                    return (
                        1,
                        String::new(),
                        format!("invalid --attach '{spec}'; leaf_id and path must be non-empty"),
                    );
                }
                attach_specs.push((leaf_id.to_owned(), file_path.to_owned()));
                i += 2;
            }
            a if a.starts_with("--") => {
                return (
                    1,
                    String::new(),
                    format!("unknown or incomplete flag '{a}'"),
                );
            }
            a => {
                if path.is_none() {
                    path = Some(a);
                    i += 1;
                } else {
                    return (1, String::new(), format!("unexpected extra argument '{a}'"));
                }
            }
        }
    }

    let Some(bundle_path) = path else {
        return (1, String::new(), usage_text());
    };
    let bundle_bytes = match read_bounded(Path::new(bundle_path), MAX_EVIDENCE_BUNDLE_BYTES) {
        Ok(b) => b,
        Err(e) => return (1, String::new(), e),
    };

    let mut owned_attachments: Vec<(String, Vec<u8>)> = Vec::with_capacity(attach_specs.len());
    for (leaf_id, fp) in attach_specs {
        match read_bounded(Path::new(&fp), MAX_ATTACHMENT_BYTES) {
            Ok(bytes) => owned_attachments.push((leaf_id, bytes)),
            Err(e) => return (1, String::new(), e),
        }
    }
    let att_views: Vec<EvidenceAttachment<'_>> = owned_attachments
        .iter()
        .map(|(id, b)| EvidenceAttachment {
            leaf_id: id.as_str(),
            bytes: b.as_slice(),
        })
        .collect();

    let opts = EvidenceVerifyOptions {
        expected_bundle_digest: expected_digest.as_deref(),
        known_parent_digests: &[],
    };
    let rep = verify_evidence_bundle(&bundle_bytes, &att_views, &opts);

    let mut derivation_checks = None;
    let mut derivation_ok = true;
    let mut extra_errors: Vec<String> = Vec::new();
    // Fable C3 P2-03: fail-closed on missing attachments unless explicitly opted in (and NEVER allow missing when --reverify-derivations is set).
    let attachments_ok = if rep.leaves_bytes_missing > 0 && (reverify || !allow_missing) {
        extra_errors.push(format!(
            "MISSING_ATTACHMENTS: {} leaf attachment(s) missing (pass --attach or --allow-missing-attachments)",
            rep.leaves_bytes_missing
        ));
        false
    } else {
        true
    };
    if reverify {
        if !rep.valid || !attachments_ok {
            derivation_ok = false;
        } else {
            match serde_json::from_slice::<EvidenceBundleV1>(&bundle_bytes) {
                Ok(bundle) => {
                    let checks = reverify_derivations(&bundle, &att_views);
                    if checks.iter().any(|c| !c.matches) {
                        derivation_ok = false;
                    }
                    derivation_checks = Some(checks);
                }
                Err(e) => {
                    derivation_ok = false;
                    extra_errors.push(format!("bundle deserialize error: {e}"));
                }
            }
        }
    }

    let overall_valid = rep.valid && attachments_ok && derivation_ok;
    let code = if overall_valid { 0 } else { 2 };
    let out = if as_json {
        serde_json::to_string_pretty(&json!({
            "valid": overall_valid,
            "verification": rep,
            "derivation_checks": derivation_checks,
            "extra_errors": extra_errors,
        }))
        .unwrap_or_else(|_| "{\"valid\":false}".to_owned())
    } else if overall_valid {
        format!(
            "PASS evidence ({}) leaves={} verified={} missing={} root={} digest={}",
            rep.assurance_level,
            rep.leaves_total,
            rep.leaves_bytes_verified,
            rep.leaves_bytes_missing,
            rep.recomputed_root.as_deref().unwrap_or("-"),
            rep.recomputed_digest.as_deref().unwrap_or("-")
        )
    } else {
        let mut errs = rep.errors.clone();
        errs.extend(extra_errors);
        if let Some(ref checks) = derivation_checks {
            for c in checks.iter().filter(|c| !c.matches) {
                errs.push(format!("derivation mismatch {}: {}", c.leaf_id, c.detail));
            }
        }
        format!("FAIL evidence: {}", errs.join(" | "))
    };
    (code, out, String::new())
}

fn cmd_prove(args: &[String]) -> (i32, String, String) {
    let mut bundle_path: Option<&str> = None;
    let mut leaf_id: Option<&str> = None;
    let mut out_path: Option<&str> = None;
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--leaf" if i + 1 < args.len() => {
                leaf_id = Some(args[i + 1].as_str());
                i += 2;
            }
            "--out" if i + 1 < args.len() => {
                out_path = Some(args[i + 1].as_str());
                i += 2;
            }
            a if a.starts_with("--") => {
                return (
                    1,
                    String::new(),
                    format!("unknown or incomplete flag '{a}'"),
                );
            }
            a => {
                if bundle_path.is_none() {
                    bundle_path = Some(a);
                    i += 1;
                } else {
                    return (1, String::new(), format!("unexpected extra argument '{a}'"));
                }
            }
        }
    }
    let (Some(bp), Some(lid)) = (bundle_path, leaf_id) else {
        return (1, String::new(), usage_text());
    };
    let bundle_bytes = match read_bounded(Path::new(bp), MAX_EVIDENCE_BUNDLE_BYTES) {
        Ok(b) => b,
        Err(e) => return (1, String::new(), e),
    };
    let ver = verify_evidence_bundle(&bundle_bytes, &[], &EvidenceVerifyOptions::default());
    if !ver.valid {
        return (
            2,
            format!(
                "FAIL prove: source bundle invalid ({})",
                ver.errors.join(" | ")
            ),
            String::new(),
        );
    }
    let bundle: EvidenceBundleV1 = match serde_json::from_slice(&bundle_bytes) {
        Ok(b) => b,
        Err(e) => return (2, format!("FAIL prove: parse error ({e})"), String::new()),
    };
    let Some(idx) = bundle.leaves.iter().position(|l| l.leaf_id == lid) else {
        return (
            2,
            format!("FAIL prove: leaf_id '{lid}' not found in bundle"),
            String::new(),
        );
    };
    let hashes: Result<Vec<[u8; 32]>, _> = bundle.leaves.iter().map(leaf_hash).collect();
    let hashes = match hashes {
        Ok(h) => h,
        Err(e) => {
            return (
                2,
                format!("FAIL prove: leaf hash error ({e})"),
                String::new(),
            );
        }
    };
    let Some(proof) = merkle_inclusion_proof(&hashes, idx) else {
        return (
            2,
            "FAIL prove: inclusion proof construction failed".to_owned(),
            String::new(),
        );
    };
    let doc = SelectiveDisclosureProofFile {
        format: SELECTIVE_PROOF_FORMAT.to_owned(),
        bundle_digest: bundle.bundle_digest,
        merkle_root: bundle.header.merkle_root,
        tree_size: bundle.leaves.len(),
        leaf: bundle.leaves[idx].clone(),
        proof,
    };
    let serialized = match canonical_json_bytes(&doc).and_then(|b| {
        String::from_utf8(b).map_err(|e| arch_schema::SchemaError::invalid(e.to_string()))
    }) {
        Ok(s) => s,
        Err(e) => return (1, String::new(), format!("proof serialize failed: {e}")),
    };
    if let Some(op) = out_path {
        if let Err(e) = fs::write(op, serialized.as_bytes()) {
            return (1, String::new(), format!("failed to write '{op}': {e}"));
        }
        (
            0,
            format!("WROTE selective proof for '{lid}' -> {op}"),
            String::new(),
        )
    } else {
        (0, serialized, String::new())
    }
}

fn cmd_check_proof(args: &[String]) -> (i32, String, String) {
    let mut proof_path: Option<&str> = None;
    let mut expected_root: Option<&str> = None;
    let mut expected_tree_size: Option<usize> = None;
    let mut as_json = false;
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => {
                as_json = true;
                i += 1;
            }
            "--expected-root" if i + 1 < args.len() => {
                expected_root = Some(args[i + 1].as_str());
                i += 2;
            }
            "--expected-tree-size" if i + 1 < args.len() => {
                match args[i + 1].parse::<usize>() {
                    Ok(n) => expected_tree_size = Some(n),
                    Err(_) => {
                        return (
                            1,
                            String::new(),
                            format!("invalid --expected-tree-size '{}'", args[i + 1]),
                        );
                    }
                }
                i += 2;
            }
            a if a.starts_with("--") => {
                return (
                    1,
                    String::new(),
                    format!("unknown or incomplete flag '{a}'"),
                );
            }
            a => {
                if proof_path.is_none() {
                    proof_path = Some(a);
                    i += 1;
                } else {
                    return (1, String::new(), format!("unexpected extra argument '{a}'"));
                }
            }
        }
    }
    let (Some(pp), Some(root), Some(tree_size)) = (proof_path, expected_root, expected_tree_size)
    else {
        return (1, String::new(), usage_text());
    };
    let bytes = match read_bounded(Path::new(pp), MAX_PROOF_BYTES) {
        Ok(b) => b,
        Err(e) => return (1, String::new(), e),
    };
    // Fable C3 P1-01: enforce strict duplicate-key rejection before deserializing proof.json.
    if let Err(e) = check_no_duplicate_json_keys(&bytes) {
        return (
            2,
            if as_json {
                json!({"valid": false, "error": format!("strict JSON error: {e}")}).to_string()
            } else {
                format!("FAIL check-proof: strict JSON error ({e})")
            },
            String::new(),
        );
    }
    let doc: SelectiveDisclosureProofFile = match serde_json::from_slice(&bytes) {
        Ok(d) => d,
        Err(e) => {
            return (
                2,
                if as_json {
                    json!({"valid": false, "error": format!("proof parse error: {e}")}).to_string()
                } else {
                    format!("FAIL check-proof: parse error ({e})")
                },
                String::new(),
            );
        }
    };
    let format_ok = doc.format == SELECTIVE_PROOF_FORMAT
        && doc.tree_size == tree_size
        && constant_time_eq(&doc.merkle_root, root);
    let verified = format_ok && verify_inclusion_for_leaf(&doc.leaf, &doc.proof, tree_size, root);
    let code = if verified { 0 } else { 2 };
    let out = if as_json {
        serde_json::to_string_pretty(&json!({
            "valid": verified,
            "leaf_id": doc.leaf.leaf_id,
            "expected_root": root,
            "expected_tree_size": tree_size,
            "proof_tree_size": doc.proof.tree_size,
        }))
        .unwrap_or_else(|_| "{\"valid\":false}".to_owned())
    } else if verified {
        format!(
            "PASS check-proof leaf='{}' tree_size={} root={}",
            doc.leaf.leaf_id, tree_size, root
        )
    } else {
        format!(
            "FAIL check-proof leaf='{}' does not verify against root={} tree_size={}",
            doc.leaf.leaf_id, root, tree_size
        )
    };
    (code, out, String::new())
}

fn run_cli(args: &[String]) -> (i32, String, String) {
    let Some(cmd) = args.first().map(String::as_str) else {
        return (1, String::new(), usage_text());
    };
    match cmd {
        "ccase" => cmd_ccase(&args[1..]),
        "evidence" => cmd_evidence(&args[1..]),
        "prove" => cmd_prove(&args[1..]),
        "check-proof" => cmd_check_proof(&args[1..]),
        "-h" | "--help" | "help" => (0, usage_text(), String::new()),
        other => (
            1,
            String::new(),
            format!("unknown subcommand '{other}'\n{}", usage_text()),
        ),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (code, stdout, stderr) = run_cli(&args);
    if !stdout.is_empty() {
        println!("{stdout}");
    }
    if !stderr.is_empty() {
        eprintln!("{stderr}");
    }
    ExitCode::from(code as u8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use arch_boq::samples::build_demo_pack;
    use arch_boq::{diff_xlsx_revisions, seal_ccase_from_diff};
    use arch_evidence::{ChangeOrderInputs, NamedBytes, build_change_order_bundle};
    use arch_schema::DisputeKind;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> Result<std::path::PathBuf, Box<dyn std::error::Error>> {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "arch_verify_test_{tag}_{}_{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir)?;
        Ok(dir)
    }

    #[test]
    fn cli_verifies_valid_and_rejects_tampered_ccase() -> Result<(), Box<dyn std::error::Error>> {
        let dir = temp_dir("ccase")?;
        let demo = build_demo_pack()?;
        let diff = diff_xlsx_revisions(
            &demo.before_xlsx,
            demo.before_name,
            &demo.after_xlsx,
            demo.after_name,
            "PRJ-CLI-01",
        )?;
        let ccase = seal_ccase_from_diff(
            &diff,
            "CC-CLI-01",
            "CLI 테스트",
            "auditor",
            "2026-12-02T00:00:00Z",
            None,
            Vec::new(),
            Vec::new(),
        )?;
        let json_str = serde_json::to_string(&ccase)?;
        let ok_path = dir.join("ok.ccase.json");
        fs::write(&ok_path, json_str.as_bytes())?;

        let (code, out, _) = run_cli(&[
            "ccase".to_owned(),
            ok_path.to_string_lossy().into_owned(),
            "--json".to_owned(),
        ]);
        assert_eq!(code, 0, "{out}");

        let bad_path = dir.join("tampered.ccase.json");
        fs::write(&bad_path, json_str.replacen("PRJ-CLI-01", "PRJ-CLI-99", 1))?;
        let (bad_code, _, _) =
            run_cli(&["ccase".to_owned(), bad_path.to_string_lossy().into_owned()]);
        assert_eq!(bad_code, 2);

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn cli_evidence_reverify_and_selective_disclosure_proof_roundtrip()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = temp_dir("evid")?;
        let demo = build_demo_pack()?;
        let built = build_change_order_bundle(&ChangeOrderInputs {
            bundle_id: "EVID-CLI-01",
            case_id: "CC-CLI-02",
            project: "PRJ-CLI-02",
            title: "설계변경 CLI 검증",
            actor: "auditor",
            created_at: "2026-12-02T00:00:00Z",
            parents: Vec::new(),
            previous_case_digest: None,
            dispute_kinds: vec![DisputeKind::DesignChange],
            before_boq: NamedBytes {
                file_name: demo.before_name,
                bytes: &demo.before_xlsx,
            },
            after_boq: NamedBytes {
                file_name: demo.after_name,
                bytes: &demo.after_xlsx,
            },
            plan_svgs: &[],
            contract_docx: &[],
            audit_head_json: None,
            rule_findings: Vec::new(),
        })?;

        let bundle_path = dir.join("bundle.evidence.json");
        fs::write(&bundle_path, built.bundle_json.as_bytes())?;

        // 1. Missing attachments fail closed by default (Fable C3 P2-03), pass only with --allow-missing-attachments!
        let (miss_default_code, _, _) = run_cli(&[
            "evidence".to_owned(),
            bundle_path.to_string_lossy().into_owned(),
        ]);
        assert_eq!(miss_default_code, 2);
        let (allow_miss_code, _, _) = run_cli(&[
            "evidence".to_owned(),
            bundle_path.to_string_lossy().into_owned(),
            "--allow-missing-attachments".to_owned(),
        ]);
        assert_eq!(allow_miss_code, 0);
        let (miss_reverify_code, _, _) = run_cli(&[
            "evidence".to_owned(),
            bundle_path.to_string_lossy().into_owned(),
            "--allow-missing-attachments".to_owned(),
            "--reverify-derivations".to_owned(),
        ]);
        assert_eq!(miss_reverify_code, 2);

        // 2. Write all attachments & run full --reverify-derivations + --expected-digest -> PASS (0)
        let mut args = vec![
            "evidence".to_owned(),
            bundle_path.to_string_lossy().into_owned(),
            "--expected-digest".to_owned(),
            built.bundle.bundle_digest.clone(),
            "--reverify-derivations".to_owned(),
            "--json".to_owned(),
        ];
        let mut att_paths = Vec::new();
        for (idx, (leaf_id, bytes)) in built.attachments.iter().enumerate() {
            let p = dir.join(format!("att_{idx}.bin"));
            fs::write(&p, bytes)?;
            args.push("--attach".to_owned());
            args.push(format!("{leaf_id}={}", p.to_string_lossy()));
            att_paths.push(p);
        }
        let (ok_code, ok_out, _) = run_cli(&args);
        assert_eq!(ok_code, 0, "{ok_out}");

        // 3. Corrupt 1 byte of first attachment -> FAIL (2)
        if let Some(first_att) = att_paths.first() {
            let mut b = fs::read(first_att)?;
            if let Some(x) = b.first_mut() {
                *x ^= 0xFF;
            }
            fs::write(first_att, b)?;
        }
        let (tamper_code, _, _) = run_cli(&args);
        assert_eq!(tamper_code, 2);

        // 4. Selective disclosure: prove one leaf -> check-proof PASS, wrong tree_size -> FAIL (2)
        let proof_path = dir.join("selective.proof.json");
        let (prove_code, prove_out, _) = run_cli(&[
            "prove".to_owned(),
            bundle_path.to_string_lossy().into_owned(),
            "--leaf".to_owned(),
            "derived/boq-diff.json".to_owned(),
            "--out".to_owned(),
            proof_path.to_string_lossy().into_owned(),
        ]);
        assert_eq!(prove_code, 0, "{prove_out}");

        let (chk_ok, chk_out, _) = run_cli(&[
            "check-proof".to_owned(),
            proof_path.to_string_lossy().into_owned(),
            "--expected-root".to_owned(),
            built.bundle.header.merkle_root.clone(),
            "--expected-tree-size".to_owned(),
            built.bundle.leaves.len().to_string(),
            "--json".to_owned(),
        ]);
        assert_eq!(chk_ok, 0, "{chk_out}");

        // Tree-size forgery check (expected_tree_size != proof.tree_size -> exit 2)
        let (chk_bad, _, _) = run_cli(&[
            "check-proof".to_owned(),
            proof_path.to_string_lossy().into_owned(),
            "--expected-root".to_owned(),
            built.bundle.header.merkle_root.clone(),
            "--expected-tree-size".to_owned(),
            "1".to_owned(),
        ]);
        assert_eq!(chk_bad, 2);

        // Fable C3 P1-01: tampering leaf.inline_json while preserving sha256/byte_size -> FAIL (exit 2)
        let raw_proof = fs::read_to_string(&proof_path)?;
        let forged_proof_path = dir.join("forged_inline.proof.json");
        let forged_inline = raw_proof.replacen("PRJ-CLI-02", "PRJ-FORGED", 1);
        assert_ne!(forged_inline, raw_proof);
        fs::write(&forged_proof_path, forged_inline.as_bytes())?;
        let (chk_forged_inline, _, _) = run_cli(&[
            "check-proof".to_owned(),
            forged_proof_path.to_string_lossy().into_owned(),
            "--expected-root".to_owned(),
            built.bundle.header.merkle_root.clone(),
            "--expected-tree-size".to_owned(),
            built.bundle.leaves.len().to_string(),
        ]);
        assert_eq!(chk_forged_inline, 2);

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }
}
