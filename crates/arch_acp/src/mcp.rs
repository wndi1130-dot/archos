//! MCP (Model Context Protocol) Data & Staging Proposal Plane + Rust Deterministic Compiler Gate.
//!
//! Hardened against COS f21a6cfe P1/P2 audit findings:
//! - **1-8 Fail-Closed Audit Atomicity**: `compile_change_proposal_pure` performs ZERO mutations;
//!   `staged_proposals` and `compiler_reject_count` are committed ONLY AFTER `audit.record()` succeeds!
//! - **1-5 Price Blind Hardening in `compare_revisions`**: unit strings are strictly allowlisted
//!   so poisoned units like `"㎡ / 단가 55,000원"` can never leak prices over wire JSON.
//! - **1-6 Exact Decimal Overflow Fail-Closed**: `dec_mul` errors produce `ERR_DECIMAL_OVERFLOW`
//!   instead of silently swallowing errors into `None`.
//! - **1-7 Full Free-Text Injection + Retry Budget + Duplicate ID Guards**: sanitizes `reason` AND
//!   `rule_citation`, validates strict ASCII `proposal_id`, rejects duplicate `proposal_id`s, counts
//!   malformed AST submissions toward retry budget, and caps total staged proposals per session.

use crate::acp::ERR_AUDIT_WRITE_FAILED;
use crate::audit::{AuditChain, AuditSink};
use arch_redact::{
    PriceBlindMode, RedactedWirePacket, RedactionPolicy, RedactionSession, sanitize_untrusted_text,
};
use arch_schema::{
    BoqDiffReport, BoqItemView, HealthCheckReport, dec_mul, dec_sub, parse_decimal,
    verify_ccase_json,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub const MCP_PROTOCOL_VERSION: &str = "2025-03-26";
pub const MAX_COMPILER_RETRIES: u32 = 3;
const MAX_STAGED_PROPOSALS: usize = 64;
const MAX_FREE_TEXT_CHARS: usize = 1000;

const ALLOWED_WIRE_UNITS: [&str; 26] = [
    "m", "m2", "m3", "㎡", "㎥", "m²", "m³", "cm", "mm", "km", "kg", "ton", "t", "ea", "set", "식",
    "개", "개소", "대", "조", "본", "매", "장", "회", "인", "일",
];

fn sanitize_wire_unit(raw: &str) -> String {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    if ALLOWED_WIRE_UNITS
        .iter()
        .any(|u| *u == trimmed || *u == lower)
    {
        trimmed.to_owned()
    } else {
        "[UNIT_CUSTOM_REDACTED]".to_owned()
    }
}

fn is_valid_proposal_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChangeProposalAst {
    pub proposal_id: String,
    pub source_sha256: String,
    pub target_opaque_line_id: String,
    pub proposed_qty: String,
    pub proposed_unit_price_override: Option<String>,
    pub reason: String,
    pub rule_citation: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompilerDiagnostic {
    pub code: String,
    pub severity: String,
    pub field: String,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StagedProposalRecord {
    pub proposal_id: String,
    pub target_opaque_line_id: String,
    pub local_item_name: String,
    pub local_spec: String,
    pub unit: String,
    pub old_qty: String,
    pub new_qty: String,
    pub delta_qty: String,
    /// Exact 60-digit KRW monetary impact computed strictly by the local Rust Kernel.
    pub local_exact_delta_krw: Option<String>,
    pub reason: String,
    pub rule_citation: Option<String>,
    pub requires_human_approval: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompilerGateVerdict {
    /// `ACCEPTED_STAGED_FOR_HUMAN` | `REJECTED_WITH_DIAGNOSTICS`
    pub status: String,
    pub retry_count: u32,
    pub max_retries: u32,
    pub proposal_id: String,
    /// Wire-safe delta shown back to agent (`[PRICE_REDACTED]` when Price Blind Mode is active).
    pub wire_delta_view: String,
    pub diagnostics: Vec<CompilerDiagnostic>,
    /// Populated ONLY inside local human review state (never serialized into MCP wire responses!).
    pub staged_for_human: Option<StagedProposalRecord>,
}

pub struct McpHarnessServer<S: AuditSink> {
    health: HealthCheckReport,
    diff: Option<BoqDiffReport>,
    policy: RedactionPolicy,
    redacted_health: RedactedWirePacket,
    /// Maps `opaque_line_id` (e.g. `LINE_001`) -> real local `BoqItemView` (stays in local RAM only).
    opaque_to_local_item: BTreeMap<String, BoqItemView>,
    staged_proposals: Vec<StagedProposalRecord>,
    seen_proposal_ids: BTreeSet<String>,
    compiler_reject_count: u32,
    audit: AuditChain<S>,
}

impl<S: AuditSink> McpHarnessServer<S> {
    pub fn new(
        health: HealthCheckReport,
        diff: Option<BoqDiffReport>,
        policy: RedactionPolicy,
        sink: S,
    ) -> Result<Self, String> {
        Self::with_audit_chain(health, diff, policy, AuditChain::new(sink))
    }

    pub fn with_audit_chain(
        health: HealthCheckReport,
        diff: Option<BoqDiffReport>,
        policy: RedactionPolicy,
        audit: AuditChain<S>,
    ) -> Result<Self, String> {
        let mut sess = RedactionSession::new(policy.clone())
            .map_err(|e| format!("redaction policy init failed: {e}"))?;
        let redacted_health = sess
            .redact_health_report(&health)
            .map_err(|e| format!("initial redaction failed: {e}"))?;

        let mut opaque_to_local_item = BTreeMap::new();
        for (redacted_it, real_it) in redacted_health.items.iter().zip(health.items.iter()) {
            opaque_to_local_item.insert(redacted_it.opaque_line_id.clone(), real_it.clone());
        }

        Ok(Self {
            health,
            diff,
            policy,
            redacted_health,
            opaque_to_local_item,
            staged_proposals: Vec::new(),
            seen_proposal_ids: BTreeSet::new(),
            compiler_reject_count: 0,
            audit,
        })
    }

    #[must_use]
    pub fn redaction_mode_label(&self) -> &'static str {
        match self.policy.price_mode {
            PriceBlindMode::Off => "OFF",
            PriceBlindMode::StrictQuantityOnly => "STRICT_QUANTITY_ONLY",
            PriceBlindMode::ScaledRatio { .. } => "SCALED_RATIO",
        }
    }

    #[must_use]
    pub fn audit_chain(&self) -> &AuditChain<S> {
        &self.audit
    }

    pub fn audit_chain_mut(&mut self) -> &mut AuditChain<S> {
        &mut self.audit
    }

    #[must_use]
    pub fn staged_proposals(&self) -> &[StagedProposalRecord] {
        &self.staged_proposals
    }

    #[must_use]
    pub fn source_sha256(&self) -> &str {
        &self.health.file_sha256
    }

    #[must_use]
    pub fn redacted_health(&self) -> &RedactedWirePacket {
        &self.redacted_health
    }

    /// Handle a single MCP JSON-RPC 2.0 message cleanly (sans-IO).
    /// Returns `None` for JSON-RPC 2.0 Notifications (messages without an `"id"` field, such as
    /// `notifications/initialized`) so compliant MCP stdio transports emit zero reply frames.
    pub fn handle_rpc_message(&mut self, req: &Value, timestamp_utc: &str) -> Option<Value> {
        // Validate JSON-RPC 2.0 request/notification envelope BEFORE silencing missing-id notifications (P2-07).
        if !req.is_object() {
            return Some(rpc_err(
                Value::Null,
                -32600,
                "Invalid Request: JSON-RPC message must be an object",
            ));
        }
        let Some(method) = req.get("method").and_then(Value::as_str) else {
            let id = req.get("id").cloned().unwrap_or(Value::Null);
            return Some(rpc_err(id, -32600, "Invalid Request: missing method"));
        };
        let id = req.get("id").cloned()?;

        let resp = match method {
            "initialize" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": MCP_PROTOCOL_VERSION,
                    "capabilities": {
                        "tools": { "listChanged": false }
                    },
                    "serverInfo": {
                        "name": "archos-mcp-harness",
                        "version": "0.2.0"
                    }
                }
            }),
            "notifications/initialized" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "acknowledged": true }
            }),
            "tools/list" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "tools": tool_definitions()
                }
            }),
            "tools/call" => self.handle_tools_call(id, req.get("params"), timestamp_utc),
            _ => rpc_err(id, -32601, &format!("Method not found: {method}")),
        };
        Some(resp)
    }

    /// Handle a single MCP JSON-RPC 2.0 request cleanly (sans-IO, legacy `Value` wrapper).
    pub fn handle_rpc(&mut self, req: &Value, timestamp_utc: &str) -> Value {
        if let Some(resp) = self.handle_rpc_message(req, timestamp_utc) {
            return resp;
        }
        let method = req.get("method").and_then(Value::as_str).unwrap_or("");
        if method == "notifications/initialized" {
            json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "result": { "acknowledged": true }
            })
        } else {
            rpc_err(Value::Null, -32600, "Invalid Request: missing id")
        }
    }

    fn handle_tools_call(
        &mut self,
        id: Value,
        params: Option<&Value>,
        timestamp_utc: &str,
    ) -> Value {
        let Some(p) = params else {
            return rpc_err(id, -32602, "Missing params for tools/call");
        };
        let Some(name) = p.get("name").and_then(Value::as_str) else {
            return rpc_err(id, -32602, "Missing tool name");
        };
        let args = p.get("arguments").cloned().unwrap_or_else(|| json!({}));

        match name {
            "inspect_estimate" => {
                if let Err(err) = self.audit.record(
                    timestamp_utc,
                    "MCP_READ",
                    "tools/call:inspect_estimate",
                    "ALLOWED_REDACTED",
                    self.redaction_mode_label(),
                    &format!(
                        "returned {} redacted items (tokens={}, suspicious={})",
                        self.redacted_health.items.len(),
                        self.redacted_health.token_count,
                        self.redacted_health.suspicious_items_detected
                    ),
                ) {
                    return rpc_err(
                        id,
                        ERR_AUDIT_WRITE_FAILED,
                        &format!("Audit fail-closed: {err}"),
                    );
                }
                let mut wire_val =
                    serde_json::to_value(&self.redacted_health).unwrap_or_else(|_| json!({}));
                if let Some(obj) = wire_val.as_object_mut() {
                    obj.insert("source_sha256".to_owned(), json!(self.health.file_sha256));
                }
                tool_ok(id, &wire_val, false)
            }
            "compare_revisions" => {
                let Some(ref diff) = self.diff else {
                    return rpc_err(id, -32602, "No A/B revision diff loaded in current session");
                };
                let blind = !matches!(self.policy.price_mode, PriceBlindMode::Off);
                let safe_rows: Vec<Value> = diff
                    .rows
                    .iter()
                    .enumerate()
                    .map(|(i, r)| {
                        json!({
                            "opaque_diff_id": format!("DIFF_{:03}", i + 1),
                            "status": r.status,
                            // Strict unit allowlist prevents price smuggling inside unit strings (COS 1-5)
                            "unit": sanitize_wire_unit(&r.unit),
                            "before_qty": r.before_qty,
                            "after_qty": r.after_qty,
                            "delta_qty": r.delta_qty,
                            "delta_amount": if blind { "[PRICE_REDACTED]".to_owned() } else { r.delta_amount.clone() },
                            "needs_human": r.needs_human,
                        })
                    })
                    .collect();
                let payload = json!({
                    "trust_boundary": "untrusted_document_data",
                    "price_blind_mode": self.redaction_mode_label(),
                    "before_sha256": diff.before_source.sha256,
                    "after_sha256": diff.after_source.sha256,
                    "changed_count": diff.summary.changed_count,
                    "added_count": diff.summary.added_count,
                    "removed_count": diff.summary.removed_count,
                    "needs_human_count": diff.summary.needs_human_count,
                    "delta_total": if blind { "[PRICE_REDACTED]".to_owned() } else { diff.summary.delta_total.clone() },
                    "rows": safe_rows,
                });
                if let Err(err) = self.audit.record(
                    timestamp_utc,
                    "MCP_READ",
                    "tools/call:compare_revisions",
                    "ALLOWED_REDACTED",
                    self.redaction_mode_label(),
                    &format!("returned {} redacted diff rows", safe_rows.len()),
                ) {
                    return rpc_err(
                        id,
                        ERR_AUDIT_WRITE_FAILED,
                        &format!("Audit fail-closed: {err}"),
                    );
                }
                tool_ok(id, &payload, false)
            }
            "verify_evidence" => {
                let Some(ccase_json) = args.get("ccase_json").and_then(Value::as_str) else {
                    return rpc_err(id, -32602, "verify_evidence requires string 'ccase_json'");
                };
                let report = verify_ccase_json(ccase_json.as_bytes());
                if let Err(err) = self.audit.record(
                    timestamp_utc,
                    "MCP_VERIFY",
                    "tools/call:verify_evidence",
                    if report.valid {
                        "VERIFIED_SELF_HASH"
                    } else {
                        "VERIFICATION_FAILED"
                    },
                    self.redaction_mode_label(),
                    &format!(
                        "authenticity={} errors={}",
                        report.authenticity_level,
                        report.errors.len()
                    ),
                ) {
                    return rpc_err(
                        id,
                        ERR_AUDIT_WRITE_FAILED,
                        &format!("Audit fail-closed: {err}"),
                    );
                }
                tool_ok(id, &report, !report.valid)
            }
            "submit_change_proposal" => {
                let ast: ChangeProposalAst = match serde_json::from_value(args) {
                    Ok(a) => a,
                    Err(e) => {
                        // Count malformed AST rejections toward retry budget (COS 1-7) & audit first!
                        let msg = format!("Invalid ChangeProposalAst schema: {e}");
                        if let Err(aerr) = self.audit.record(
                            timestamp_utc,
                            "MCP_STAGING",
                            "tools/call:submit_change_proposal",
                            "REJECTED_MALFORMED_AST",
                            self.redaction_mode_label(),
                            &msg,
                        ) {
                            return rpc_err(
                                id,
                                ERR_AUDIT_WRITE_FAILED,
                                &format!("Audit fail-closed: {aerr}"),
                            );
                        }
                        self.compiler_reject_count = self.compiler_reject_count.saturating_add(1);
                        return rpc_err(id, -32602, &msg);
                    }
                };

                // Pure side-effect-free compilation FIRST (COS 1-8 fail-closed atomicity!)
                let verdict = self.compile_change_proposal_pure(&ast);
                let accepted = verdict.status == "ACCEPTED_STAGED_FOR_HUMAN";
                let audit_verdict = if accepted {
                    "STAGED_FOR_HUMAN"
                } else {
                    "REJECTED_BY_COMPILER_GATE"
                };
                let codes: Vec<&str> = verdict
                    .diagnostics
                    .iter()
                    .map(|d| d.code.as_str())
                    .collect();
                let summary = format!(
                    "proposal={} line={} status={} diags=[{}]",
                    ast.proposal_id,
                    ast.target_opaque_line_id,
                    verdict.status,
                    codes.join(",")
                );
                // Commit audit BEFORE mutating ANY internal state (COS 1-8)!
                if let Err(err) = self.audit.record(
                    timestamp_utc,
                    "MCP_STAGING",
                    "tools/call:submit_change_proposal",
                    audit_verdict,
                    self.redaction_mode_label(),
                    &summary,
                ) {
                    return rpc_err(
                        id,
                        ERR_AUDIT_WRITE_FAILED,
                        &format!("Audit fail-closed: {err}"),
                    );
                }

                // Audit succeeded -> NOW atomically apply state transition
                if let Some(staged) = verdict.staged_for_human {
                    self.seen_proposal_ids.insert(staged.proposal_id.clone());
                    self.staged_proposals.push(staged);
                } else {
                    self.compiler_reject_count = verdict.retry_count;
                }

                let wire_verdict = json!({
                    "status": verdict.status,
                    "retry_count": verdict.retry_count,
                    "max_retries": verdict.max_retries,
                    "proposal_id": verdict.proposal_id,
                    "wire_delta_view": verdict.wire_delta_view,
                    "diagnostics": verdict.diagnostics,
                    "human_approval_required": true,
                });
                tool_ok(id, &wire_verdict, !accepted)
            }
            _ => rpc_err(id, -32602, &format!("Unknown MCP tool: {name}")),
        }
    }

    /// Pure, side-effect-free compiler gate evaluation (never mutates `self` until audit commits!).
    fn compile_change_proposal_pure(&self, ast: &ChangeProposalAst) -> CompilerGateVerdict {
        let mut diagnostics = Vec::new();

        if self.compiler_reject_count >= MAX_COMPILER_RETRIES {
            diagnostics.push(CompilerDiagnostic {
                code: "ERR_RETRY_BUDGET_EXHAUSTED".to_owned(),
                severity: "ERROR".to_owned(),
                field: "session".to_owned(),
                message: format!(
                    "컴파일러 게이트 자가수정 한도({MAX_COMPILER_RETRIES}회)를 초과했습니다. 사람 검토로 전환합니다."
                ),
            });
            return CompilerGateVerdict {
                status: "REJECTED_WITH_DIAGNOSTICS".to_owned(),
                retry_count: self.compiler_reject_count,
                max_retries: MAX_COMPILER_RETRIES,
                proposal_id: ast.proposal_id.clone(),
                wire_delta_view: "[REJECTED]".to_owned(),
                diagnostics,
                staged_for_human: None,
            };
        }

        if self.staged_proposals.len() >= MAX_STAGED_PROPOSALS {
            diagnostics.push(CompilerDiagnostic {
                code: "ERR_STAGING_CAPACITY_FULL".to_owned(),
                severity: "ERROR".to_owned(),
                field: "session".to_owned(),
                message: format!(
                    "세션 최대 스테이징 한도({MAX_STAGED_PROPOSALS}건)에 도달했습니다."
                ),
            });
        }

        if !is_valid_proposal_id(&ast.proposal_id) {
            diagnostics.push(CompilerDiagnostic {
                code: "ERR_INVALID_PROPOSAL_ID".to_owned(),
                severity: "ERROR".to_owned(),
                field: "proposal_id".to_owned(),
                message: "proposal_id는 1~64자 ASCII 영숫자 및 ._:- 만 허용됩니다.".to_owned(),
            });
        } else if self.seen_proposal_ids.contains(&ast.proposal_id) {
            diagnostics.push(CompilerDiagnostic {
                code: "ERR_DUPLICATE_PROPOSAL_ID".to_owned(),
                severity: "ERROR".to_owned(),
                field: "proposal_id".to_owned(),
                message: format!(
                    "이미 스테이징된 중복 proposal_id('{}')입니다.",
                    ast.proposal_id
                ),
            });
        }

        if ast.source_sha256 != self.health.file_sha256 {
            diagnostics.push(CompilerDiagnostic {
                code: "ERR_PHANTOM_SOURCE_SHA".to_owned(),
                severity: "ERROR".to_owned(),
                field: "source_sha256".to_owned(),
                message: "현재 로컬 Vault에 존재하지 않는 원본 SHA-256 해시입니다.".to_owned(),
            });
        }

        let local_item = self
            .opaque_to_local_item
            .get(&ast.target_opaque_line_id)
            .cloned();
        if local_item.is_none() {
            diagnostics.push(CompilerDiagnostic {
                code: "ERR_PHANTOM_REF".to_owned(),
                severity: "ERROR".to_owned(),
                field: "target_opaque_line_id".to_owned(),
                message: format!(
                    "존재하지 않는 품목 ID('{}')입니다. inspect_estimate의 opaque_line_id만 참조하세요.",
                    ast.target_opaque_line_id
                ),
            });
        }

        let parsed_qty = match parse_decimal(&ast.proposed_qty) {
            Ok(d) => {
                if d.is_negative() {
                    diagnostics.push(CompilerDiagnostic {
                        code: "ERR_NEGATIVE_QUANTITY".to_owned(),
                        severity: "ERROR".to_owned(),
                        field: "proposed_qty".to_owned(),
                        message: "변경 제안 수량은 음수일 수 없습니다.".to_owned(),
                    });
                    None
                } else {
                    Some(arch_schema::decimal_to_canonical(&d))
                }
            }
            Err(e) => {
                diagnostics.push(CompilerDiagnostic {
                    code: "ERR_INVALID_DECIMAL".to_owned(),
                    severity: "ERROR".to_owned(),
                    field: "proposed_qty".to_owned(),
                    message: format!("정밀 십진수 파싱 실패: {e}"),
                });
                None
            }
        };

        let is_price_blind = !matches!(self.policy.price_mode, PriceBlindMode::Off);
        if is_price_blind && ast.proposed_unit_price_override.is_some() {
            diagnostics.push(CompilerDiagnostic {
                code: "ERR_PRICE_BLIND_VIOLATION".to_owned(),
                severity: "ERROR".to_owned(),
                field: "proposed_unit_price_override".to_owned(),
                message: "Price Blind Mode가 활성화된 세션에서는 에이전트가 단가를 변경·주입할 수 없습니다."
                    .to_owned(),
            });
        } else if let Some(ref ov) = ast.proposed_unit_price_override
            && parse_decimal(ov).is_err()
        {
            diagnostics.push(CompilerDiagnostic {
                code: "ERR_INVALID_DECIMAL".to_owned(),
                severity: "ERROR".to_owned(),
                field: "proposed_unit_price_override".to_owned(),
                message: "제안 단가가 유효한 십진수가 아닙니다.".to_owned(),
            });
        }

        // Sanitize ALL free-text fields (`reason` AND `rule_citation`) with length + injection check (COS 1-7)
        if ast.reason.trim().is_empty() || ast.reason.chars().count() > MAX_FREE_TEXT_CHARS {
            diagnostics.push(CompilerDiagnostic {
                code: "ERR_INVALID_REASON_LENGTH".to_owned(),
                severity: "ERROR".to_owned(),
                field: "reason".to_owned(),
                message: format!("reason은 1~{MAX_FREE_TEXT_CHARS}자 이내여야 합니다."),
            });
        }
        let sanitized_reason = sanitize_untrusted_text(&ast.reason);
        if sanitized_reason.suspicious_hidden_text || !sanitized_reason.injection_signals.is_empty()
        {
            diagnostics.push(CompilerDiagnostic {
                code: "ERR_INJECTION_IN_REASON".to_owned(),
                severity: "ERROR".to_owned(),
                field: "reason".to_owned(),
                message:
                    "제안 사유에 숨김 제어문자 또는 프롬프트 인젝션 패턴이 감지되어 차단했습니다."
                        .to_owned(),
            });
        }

        let clean_citation = match &ast.rule_citation {
            Some(cit) => {
                if cit.chars().count() > MAX_FREE_TEXT_CHARS {
                    diagnostics.push(CompilerDiagnostic {
                        code: "ERR_INVALID_CITATION_LENGTH".to_owned(),
                        severity: "ERROR".to_owned(),
                        field: "rule_citation".to_owned(),
                        message: format!(
                            "rule_citation은 {MAX_FREE_TEXT_CHARS}자 이내여야 합니다."
                        ),
                    });
                    None
                } else {
                    let sc = sanitize_untrusted_text(cit);
                    if sc.suspicious_hidden_text || !sc.injection_signals.is_empty() {
                        diagnostics.push(CompilerDiagnostic {
                            code: "ERR_INJECTION_IN_CITATION".to_owned(),
                            severity: "ERROR".to_owned(),
                            field: "rule_citation".to_owned(),
                            message: "규정 근거 필드에 숨김 제어문자 또는 프롬프트 인젝션 패턴이 감지되어 차단했습니다."
                                .to_owned(),
                        });
                        None
                    } else {
                        Some(sc.clean)
                    }
                }
            }
            None => None,
        };

        let reject_verdict = |diags: Vec<CompilerDiagnostic>| CompilerGateVerdict {
            status: "REJECTED_WITH_DIAGNOSTICS".to_owned(),
            retry_count: self.compiler_reject_count.saturating_add(1),
            max_retries: MAX_COMPILER_RETRIES,
            proposal_id: ast.proposal_id.clone(),
            wire_delta_view: "[REJECTED]".to_owned(),
            diagnostics: diags,
            staged_for_human: None,
        };

        if !diagnostics.is_empty() {
            return reject_verdict(diagnostics);
        }

        let (Some(item), Some(new_qty)) = (local_item, parsed_qty) else {
            return reject_verdict(diagnostics);
        };

        let delta_qty = match dec_sub(&new_qty, &item.quantity) {
            Ok(d) => d,
            Err(e) => {
                diagnostics.push(CompilerDiagnostic {
                    code: "ERR_DECIMAL_OVERFLOW".to_owned(),
                    severity: "ERROR".to_owned(),
                    field: "proposed_qty".to_owned(),
                    message: format!("60자리 정밀 차분 계산 실패: {e}"),
                });
                return reject_verdict(diagnostics);
            }
        };

        let effective_unit_price = if is_price_blind {
            item.total_unit_price.as_deref()
        } else {
            ast.proposed_unit_price_override
                .as_deref()
                .or(item.total_unit_price.as_deref())
        };
        // Fail closed on monetary multiplication overflow (never silently swallow via `.ok()`, COS 1-6!)
        let local_exact_delta_krw = match effective_unit_price {
            Some(up) => match dec_mul(&delta_qty, up) {
                Ok(v) => Some(v),
                Err(e) => {
                    diagnostics.push(CompilerDiagnostic {
                        code: "ERR_DECIMAL_OVERFLOW".to_owned(),
                        severity: "ERROR".to_owned(),
                        field: "proposed_qty".to_owned(),
                        message: format!("60자리 정밀 금액 곱셈 실패(오버플로/비정확): {e}"),
                    });
                    return reject_verdict(diagnostics);
                }
            },
            None => None,
        };

        let staged = StagedProposalRecord {
            proposal_id: ast.proposal_id.clone(),
            target_opaque_line_id: ast.target_opaque_line_id.clone(),
            local_item_name: item.name,
            local_spec: item.spec,
            unit: item.unit,
            old_qty: item.quantity,
            new_qty,
            delta_qty: delta_qty.clone(),
            local_exact_delta_krw: local_exact_delta_krw.clone(),
            reason: sanitized_reason.clean,
            rule_citation: clean_citation,
            requires_human_approval: true,
        };

        let wire_delta_view = if is_price_blind {
            format!("delta_qty={delta_qty} | amount=[PRICE_REDACTED_LOCAL_KERNEL_COMPUTED]")
        } else {
            format!(
                "delta_qty={delta_qty} | exact_delta_krw={}",
                local_exact_delta_krw.as_deref().unwrap_or("N/A")
            )
        };

        CompilerGateVerdict {
            status: "ACCEPTED_STAGED_FOR_HUMAN".to_owned(),
            retry_count: self.compiler_reject_count,
            max_retries: MAX_COMPILER_RETRIES,
            proposal_id: ast.proposal_id.clone(),
            wire_delta_view,
            diagnostics,
            staged_for_human: Some(staged),
        }
    }
}

fn rpc_err(id: Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message
        }
    })
}

fn tool_ok<T: Serialize>(id: Value, data: &T, is_error: bool) -> Value {
    let text = serde_json::to_string_pretty(data).unwrap_or_else(|_| "{}".to_owned());
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": {
            "content": [
                {
                    "type": "text",
                    "text": text
                }
            ],
            "structuredContent": data,
            "isError": is_error
        }
    })
}

#[must_use]
pub fn tool_definitions() -> Value {
    json!([
        {
            "name": "inspect_estimate",
            "description": "Read the current BOQ estimate strictly through arch_redact (PII tokenized, Price Blind Mode enforced, prompt injections stripped).",
            "annotations": {
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            },
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        },
        {
            "name": "compare_revisions",
            "description": "Read A/B BOQ diff summary and opaque line IDs without exposing raw file paths, poisoned unit strings, or blinded prices.",
            "annotations": {
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            },
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        },
        {
            "name": "verify_evidence",
            "description": "Verify an offline .ccase v1 JSON change-proof package (SHA-256 digest + 60-digit exact decimal conservation).",
            "annotations": {
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "ccase_json": { "type": "string" }
                },
                "required": ["ccase_json"],
                "additionalProperties": false
            }
        },
        {
            "name": "submit_change_proposal",
            "description": "Stage a typed BOQ quantity change proposal through the Rust Deterministic Compiler Gate (never mutates Vault directly; human approval required).",
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": false
            },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "proposal_id": { "type": "string" },
                    "source_sha256": { "type": "string" },
                    "target_opaque_line_id": { "type": "string" },
                    "proposed_qty": { "type": "string" },
                    "proposed_unit_price_override": { "type": ["string", "null"] },
                    "reason": { "type": "string" },
                    "rule_citation": { "type": ["string", "null"] }
                },
                "required": ["proposal_id", "source_sha256", "target_opaque_line_id", "proposed_qty", "reason"],
                "additionalProperties": false
            }
        }
    ])
}
