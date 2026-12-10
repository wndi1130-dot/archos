//! Anti-T3-Code ACP (Agent Client Protocol) Control Plane (`src/acp.rs`).
//!
//! Enforces structural privacy boundaries for connecting external coding/AI CLIs
//! (`OpenCode`, `Codex CLI`, `Claude Code`, `Gemini CLI`, `Ollama Local`):
//! 1. **Zero external credential access**: never reads `~/.codex/*`, `~/.claude*`, `~/.gemini/*`,
//!    `~/.config/opencode/*`, OS keychains, or browser cookies.
//! 2. **Locked ACP Handshake**: `clientCapabilities` ALWAYS declares `fs.readTextFile = false`,
//!    `fs.writeTextFile = false`, and `terminal.create = false`.
//! 3. **Verified Ephemeral Scratch `cwd`**: requires absolute path under trusted temp root,
//!    strict `arch-acp-<id>` basename, and real-FS helper `create_isolated_scratch_dir` refusing
//!    pre-existing directories or symlinks/reparse points (COS 1-2).
//! 4. **Strict Minimal Env Allowlist**: case-deduplicated keys, control-char value rejection,
//!    strips all API keys/tokens/secrets and injects zero-telemetry overrides.
//! 5. **Unconditional Reverse-RPC Rejection**: every agent->client callback is rejected with
//!    `-32003 PermissionDenied` and logged fail-closed.

use crate::audit::{AuditChain, AuditSink};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

pub const ACP_PROTOCOL_VERSION: &str = "1";
pub const ERR_PERMISSION_DENIED: i64 = -32003;
pub const ERR_AUDIT_WRITE_FAILED: i64 = -32004;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AgentAdapterKind {
    OpenCode,
    CodexCli,
    ClaudeCode,
    GeminiCli,
    OllamaLocal,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentAdapterDescriptor {
    pub kind: AgentAdapterKind,
    pub display_name: String,
    pub executable: String,
    pub acp_args: Vec<String>,
    pub mcp_attach_mode: String,
    pub auth_ownership: String,
    pub reads_external_auth_files: bool,
    pub tos_compliance_note: String,
}

impl AgentAdapterKind {
    #[must_use]
    pub fn descriptor(self) -> AgentAdapterDescriptor {
        match self {
            Self::OpenCode => AgentAdapterDescriptor {
                kind: self,
                display_name: "OpenCode (ACP)".to_owned(),
                executable: "opencode".to_owned(),
                acp_args: vec!["acp".to_owned()],
                mcp_attach_mode: "stdio: arch_mcp --price-mode strict --audit-log <path>"
                    .to_owned(),
                auth_ownership: "사용자 로컬 OpenCode CLI 내부 소유 (ArchOS 비접근)".to_owned(),
                reads_external_auth_files: false,
                tos_compliance_note: "공식 ACP + MCP stdio 경로만 사용".to_owned(),
            },
            Self::CodexCli => AgentAdapterDescriptor {
                kind: self,
                display_name: "Codex CLI (GPT / Sol)".to_owned(),
                executable: "codex".to_owned(),
                acp_args: vec!["mcp-server".to_owned()],
                mcp_attach_mode: "stdio: arch_mcp --price-mode strict --audit-log <path>"
                    .to_owned(),
                auth_ownership: "사용자 로컬 Codex CLI 내부 소유 (~/.codex 비접근)".to_owned(),
                reads_external_auth_files: false,
                tos_compliance_note: "비공식 토큰 스크래핑 금지 · 공식 MCP/ACP 연동".to_owned(),
            },
            Self::ClaudeCode => AgentAdapterDescriptor {
                kind: self,
                display_name: "Claude Code".to_owned(),
                executable: "claude".to_owned(),
                acp_args: vec!["--mcp-config".to_owned(), "archos_mcp.json".to_owned()],
                mcp_attach_mode: "stdio: arch_mcp --price-mode strict --audit-log <path>"
                    .to_owned(),
                auth_ownership: "사용자 로컬 Claude Code 내부 소유 (~/.claude 비접근)".to_owned(),
                reads_external_auth_files: false,
                tos_compliance_note: "공식 MCP 도구 등록 · 로컬 파일/셸 권한 차단".to_owned(),
            },
            Self::GeminiCli => AgentAdapterDescriptor {
                kind: self,
                display_name: "Gemini CLI".to_owned(),
                executable: "gemini".to_owned(),
                acp_args: vec!["--experimental-acp".to_owned()],
                mcp_attach_mode: "stdio: arch_mcp --price-mode strict --audit-log <path>"
                    .to_owned(),
                auth_ownership: "사용자 로컬 Gemini CLI 내부 소유 (~/.gemini 비접근)".to_owned(),
                reads_external_auth_files: false,
                tos_compliance_note: "공식 ACP/MCP 경로 · 텔레메트리 비활성 환경변수 강제"
                    .to_owned(),
            },
            Self::OllamaLocal => AgentAdapterDescriptor {
                kind: self,
                display_name: "Ollama (100% 오프라인 로컬 LLM)".to_owned(),
                executable: "ollama".to_owned(),
                acp_args: vec!["serve".to_owned()],
                mcp_attach_mode: "stdio: arch_mcp --price-mode scaled --audit-log <path>"
                    .to_owned(),
                auth_ownership: "인증 불필요 (완전 오프라인 로컬 실행)".to_owned(),
                reads_external_auth_files: false,
                tos_compliance_note: "외부 네트워크 전송 0바이트 에어갭 호환".to_owned(),
            },
        }
    }

    #[must_use]
    pub fn all_descriptors() -> Vec<AgentAdapterDescriptor> {
        vec![
            Self::OpenCode.descriptor(),
            Self::CodexCli.descriptor(),
            Self::ClaudeCode.descriptor(),
            Self::GeminiCli.descriptor(),
            Self::OllamaLocal.descriptor(),
        ]
    }
}

/// Minimal safe environment allowlist for spawning isolated agent subprocesses.
/// Explicitly excludes ALL API keys, OAuth tokens, cookies, cloud creds, and auth paths.
const ENV_ALLOWLIST: [&str; 12] = [
    "PATH",
    "SYSTEMROOT",
    "COMSPEC",
    "WINDIR",
    "TEMP",
    "TMP",
    "LANG",
    "LC_ALL",
    "TERM",
    "COLORTERM",
    "NO_COLOR",
    "TZ",
];

/// Minimal OS-profile environment allowlist for executing user-owned external CLIs
/// (`claude`, `codex`, `opencode`, `gemini`, `ollama`) under the user's own CLI auth.
///
/// ArchOS NEVER reads any external credential file; this allowlist passes ONLY standard
/// OS profile directories and runtime paths so the external CLI itself can locate its own
/// consumer-subscription session, while STILL scrubbing all raw API keys (`OPENAI_API_KEY`,
/// `ANTHROPIC_API_KEY`, `GEMINI_API_KEY`, `AWS_*`, `GH_TOKEN`, cookies, etc.) and pinning
/// `TEMP`/`TMP` inside the ephemeral `arch-acp-*` scratch directory + disabling telemetry.
const USER_CLI_RUNTIME_ENV_ALLOWLIST: [&str; 24] = [
    "PATH",
    "PATHEXT",
    "SYSTEMROOT",
    "SYSTEMDRIVE",
    "COMSPEC",
    "WINDIR",
    "PROGRAMFILES",
    "PROGRAMFILES(X86)",
    "COMMONPROGRAMFILES",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "HOMEDRIVE",
    "HOMEPATH",
    "HOME",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_CACHE_HOME",
    "CODEX_HOME",
    "LANG",
    "LC_ALL",
    "TERM",
    "COLORTERM",
    "TZ",
];

/// Validate an optional `OLLAMA_HOST` value strictly to local loopback endpoints (`127.0.0.1`,
/// `localhost`, or `[::1]` with optional port and optional `http://` scheme — COS SEC-04).
pub fn validate_loopback_ollama_host(raw: Option<&str>) -> Result<String, String> {
    let Some(s) = raw else {
        return Ok("http://127.0.0.1:11434".to_owned());
    };
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return Ok("http://127.0.0.1:11434".to_owned());
    }
    if trimmed.chars().any(char::is_control)
        || trimmed.contains('@')
        || trimmed.contains('?')
        || trimmed.contains('#')
    {
        return Err("REMOTE_OLLAMA_HOST_FORBIDDEN: invalid characters in OLLAMA_HOST".to_owned());
    }
    let rest = if let Some(r) = trimmed.strip_prefix("http://") {
        r
    } else if trimmed.contains("://") {
        return Err(
            "REMOTE_OLLAMA_HOST_FORBIDDEN: only http:// loopback OLLAMA_HOST is allowed".to_owned(),
        );
    } else {
        trimmed
    };
    let host_port = rest.trim_end_matches('/');
    if host_port.contains('/') {
        return Err("REMOTE_OLLAMA_HOST_FORBIDDEN: unexpected path in OLLAMA_HOST".to_owned());
    }
    let (host, port_opt) = if let Some(after_open) = host_port.strip_prefix('[') {
        let Some((ipv6, tail)) = after_open.split_once(']') else {
            return Err("REMOTE_OLLAMA_HOST_FORBIDDEN: malformed IPv6 OLLAMA_HOST".to_owned());
        };
        let port = if tail.is_empty() {
            None
        } else if let Some(p) = tail.strip_prefix(':') {
            Some(p)
        } else {
            return Err("REMOTE_OLLAMA_HOST_FORBIDDEN: malformed IPv6 port".to_owned());
        };
        (ipv6.to_ascii_lowercase(), port)
    } else if let Some((h, p)) = host_port.rsplit_once(':') {
        (h.to_ascii_lowercase(), Some(p))
    } else {
        (host_port.to_ascii_lowercase(), None)
    };

    let is_loopback = matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1");
    if !is_loopback {
        return Err(format!(
            "REMOTE_OLLAMA_HOST_FORBIDDEN: OLLAMA_HOST '{trimmed}' is not a loopback address (127.0.0.1 / localhost / [::1])"
        ));
    }
    let port: u16 = match port_opt {
        None => 11434,
        Some(p) => p
            .parse::<u16>()
            .ok()
            .filter(|&n| n > 0)
            .ok_or_else(|| "REMOTE_OLLAMA_HOST_FORBIDDEN: invalid loopback port".to_owned())?,
    };
    if host == "::1" {
        Ok(format!("http://[::1]:{port}"))
    } else {
        Ok(format!("http://{host}:{port}"))
    }
}

fn is_safe_env_value(v: &str) -> bool {
    v.len() <= 8192 && !v.chars().any(|c| c == '\0' || c == '\n' || c == '\r')
}

/// Build a canonical, case-deduplicated minimal environment map (COS 1-1).
#[must_use]
pub fn build_sanitized_env<I, K, V>(host_env: I, scratch_dir: &str) -> BTreeMap<String, String>
where
    I: IntoIterator<Item = (K, V)>,
    K: AsRef<str>,
    V: AsRef<str>,
{
    let mut out = BTreeMap::new();
    for (k, v) in host_env {
        let upper = k.as_ref().to_ascii_uppercase();
        let val = v.as_ref();
        if ENV_ALLOWLIST.iter().any(|allowed| *allowed == upper) && is_safe_env_value(val) {
            // Canonical uppercase key prevents case-duplicate collisions on Windows!
            out.entry(upper).or_insert_with(|| val.to_owned());
        }
    }
    // Override TEMP/TMP to point strictly inside the isolated scratch directory
    out.insert("TEMP".to_owned(), scratch_dir.to_owned());
    out.insert("TMP".to_owned(), scratch_dir.to_owned());
    out.insert("ARCHOS_TELEMETRY".to_owned(), "0".to_owned());
    out.insert("ARCHOS_SANDBOX_SCRATCH".to_owned(), scratch_dir.to_owned());
    out.insert("DO_NOT_TRACK".to_owned(), "1".to_owned());
    out.insert("NO_TELEMETRY".to_owned(), "1".to_owned());
    out.insert("OTEL_SDK_DISABLED".to_owned(), "true".to_owned());
    out
}

/// Build a secret-scrubbed minimal OS runtime environment for launching user-owned external
/// CLIs via official stdio streaming. Never passes API keys, bearer tokens, or cloud secrets.
#[must_use]
pub fn build_user_cli_runtime_env<I, K, V>(
    host_env: I,
    scratch_dir: &str,
) -> BTreeMap<String, String>
where
    I: IntoIterator<Item = (K, V)>,
    K: AsRef<str>,
    V: AsRef<str>,
{
    let mut out = BTreeMap::new();
    for (k, v) in host_env {
        let upper = k.as_ref().to_ascii_uppercase();
        let val = v.as_ref();
        if USER_CLI_RUNTIME_ENV_ALLOWLIST
            .iter()
            .any(|allowed| *allowed == upper)
            && is_safe_env_value(val)
        {
            out.entry(upper).or_insert_with(|| val.to_owned());
        }
    }
    out.insert("TEMP".to_owned(), scratch_dir.to_owned());
    out.insert("TMP".to_owned(), scratch_dir.to_owned());
    out.insert("NO_COLOR".to_owned(), "1".to_owned());
    out.insert("ARCHOS_TELEMETRY".to_owned(), "0".to_owned());
    out.insert("ARCHOS_SANDBOX_SCRATCH".to_owned(), scratch_dir.to_owned());
    out.insert("DO_NOT_TRACK".to_owned(), "1".to_owned());
    out.insert("NO_TELEMETRY".to_owned(), "1".to_owned());
    out.insert("OTEL_SDK_DISABLED".to_owned(), "true".to_owned());
    out.insert(
        "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC".to_owned(),
        "1".to_owned(),
    );
    out.insert("OLLAMA_NOHISTORY".to_owned(), "1".to_owned());
    out
}

fn is_valid_session_id(session_id: &str) -> bool {
    !session_id.is_empty()
        && session_id.len() <= 48
        && session_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn is_absolute_path_str(p: &str) -> bool {
    let b = p.as_bytes();
    p.starts_with('/')
        || (b.len() >= 3
            && b[0].is_ascii_alphabetic()
            && b[1] == b':'
            && matches!(b[2], b'\\' | b'/'))
}

/// Validate that a session scratch directory is an absolute, isolated ephemeral `arch-acp-<id>`
/// path containing no traversal, forbidden credential/vault segments, or control characters (COS 1-2).
pub fn validate_ephemeral_scratch_dir(path: &str) -> Result<(), String> {
    let trimmed = path.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return Err("scratch_dir must be a non-empty printable path".to_owned());
    }
    if !is_absolute_path_str(trimmed) {
        return Err("scratch_dir must be an absolute path".to_owned());
    }
    let normalized = trimmed.replace('\\', "/");
    let segments: Vec<&str> = normalized.split('/').filter(|s| !s.is_empty()).collect();
    if segments.len() < 2 {
        return Err("scratch_dir cannot be a filesystem root".to_owned());
    }
    if segments.iter().any(|s| *s == "." || *s == "..") {
        return Err("scratch_dir must not contain '.' or '..' traversal segments".to_owned());
    }
    let lower = normalized.to_ascii_lowercase();
    for forbidden in [
        "/.codex",
        "/.claude",
        "/.gemini",
        "/.config/opencode",
        "/.ssh",
        "/.aws",
        "/vault",
        "도면자료",
        "고객검증",
        "원본자료",
    ] {
        if lower.contains(forbidden) {
            return Err(format!(
                "scratch_dir references forbidden credential or vault path: {forbidden}"
            ));
        }
    }
    let Some(base) = segments.last() else {
        return Err("scratch_dir missing leaf directory".to_owned());
    };
    let Some(suffix) = base.strip_prefix("arch-acp-") else {
        return Err("scratch_dir leaf directory must be 'arch-acp-<session_id>'".to_owned());
    };
    if !is_valid_session_id(suffix) {
        return Err("scratch_dir session_id suffix contains invalid characters".to_owned());
    }
    // Require parent directory to live under a recognized temp root segment
    let has_temp_ancestor = segments[..segments.len() - 1]
        .iter()
        .any(|s| matches!(s.to_ascii_lowercase().as_str(), "temp" | "tmp"));
    if !has_temp_ancestor {
        return Err("scratch_dir must reside under a temp/tmp root directory".to_owned());
    }
    Ok(())
}

/// Physically create a fresh, guaranteed-empty, non-symlink scratch directory under a canonical
/// trusted temp root (COS 1-2). Fails closed if the directory already exists or is a symlink!
pub fn create_isolated_scratch_dir(temp_root: &Path, session_id: &str) -> Result<PathBuf, String> {
    if !is_valid_session_id(session_id) {
        return Err("invalid session_id".to_owned());
    }
    let canon_root = std::fs::canonicalize(temp_root)
        .map_err(|e| format!("trusted temp_root canonicalize failed: {e}"))?;
    if !canon_root.is_dir() {
        return Err("trusted temp_root is not a directory".to_owned());
    }
    let leaf = format!("arch-acp-{session_id}");
    let target = canon_root.join(&leaf);
    if target
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return Err("path traversal detected".to_owned());
    }
    // `create_dir` fails atomically if the directory already exists (prevents reusing Vault dir!)
    std::fs::create_dir(&target).map_err(|e| {
        format!(
            "failed to create fresh scratch dir {}: {e}",
            target.display()
        )
    })?;
    let meta = std::fs::symlink_metadata(&target)
        .map_err(|e| format!("scratch metadata check failed: {e}"))?;
    if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
        return Err("scratch target is a symlink or not a real directory".to_owned());
    }
    Ok(target)
}

/// Build the locked ACP `initialize` JSON-RPC 2.0 request (zero fs / zero terminal capabilities).
#[must_use]
pub fn build_acp_initialize_request(req_id: u64) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": req_id,
        "method": "initialize",
        "params": {
            "protocolVersion": ACP_PROTOCOL_VERSION,
            "clientCapabilities": {
                "fs": {
                    "readTextFile": false,
                    "writeTextFile": false
                },
                "terminal": {
                    "create": false
                }
            },
            "clientInfo": {
                "name": "ArchOS-Harness",
                "version": "0.2.0"
            }
        }
    })
}

/// Build the locked ACP `session/new` request pinned to an ephemeral empty scratch folder
/// with mandatory persistent `--audit-log` attached to `arch_mcp` (COS 1-4).
pub fn build_acp_session_new_request(
    req_id: u64,
    scratch_dir: &str,
    audit_log_path: &str,
) -> Result<Value, String> {
    validate_ephemeral_scratch_dir(scratch_dir)?;
    if audit_log_path.trim().is_empty() {
        return Err("audit_log_path is mandatory for MCP session launch".to_owned());
    }
    Ok(json!({
        "jsonrpc": "2.0",
        "id": req_id,
        "method": "session/new",
        "params": {
            "cwd": scratch_dir,
            "mcpServers": [
                {
                    "name": "archos-boq-vault",
                    "transport": "stdio",
                    "command": "arch_mcp",
                    "args": ["--price-mode", "strict", "--audit-log", audit_log_path]
                }
            ]
        }
    }))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcpLaunchSpec {
    pub adapter: AgentAdapterDescriptor,
    pub scratch_cwd: String,
    pub audit_log_path: String,
    pub isolation_tier: String,
    pub initialize_rpc: Value,
    pub session_new_rpc: Value,
    pub sanitized_env: BTreeMap<String, String>,
    pub reverse_rpc_policy: String,
}

pub fn build_launch_spec<I, K, V>(
    kind: AgentAdapterKind,
    session_id: &str,
    temp_root: &str,
    host_env: I,
) -> Result<AcpLaunchSpec, String>
where
    I: IntoIterator<Item = (K, V)>,
    K: AsRef<str>,
    V: AsRef<str>,
{
    if !is_valid_session_id(session_id) {
        return Err("invalid session_id (ASCII alphanumeric, '-', '_' only, 1..=48)".to_owned());
    }
    let sep = if temp_root.ends_with('\\') || temp_root.ends_with('/') {
        ""
    } else if temp_root.contains('\\') {
        "\\"
    } else {
        "/"
    };
    let scratch_cwd = format!("{temp_root}{sep}arch-acp-{session_id}");
    validate_ephemeral_scratch_dir(&scratch_cwd)?;
    let audit_log_path = format!("{scratch_cwd}{sep}audit.jsonl");

    Ok(AcpLaunchSpec {
        adapter: kind.descriptor(),
        initialize_rpc: build_acp_initialize_request(1),
        session_new_rpc: build_acp_session_new_request(2, &scratch_cwd, &audit_log_path)?,
        sanitized_env: build_sanitized_env(host_env, &scratch_cwd),
        scratch_cwd,
        audit_log_path,
        isolation_tier:
            "TIER1_PROTOCOL_AND_SCRATCH_POLICY (OS AppContainer/JobObject enforcement pending Tier 2 runner)"
                .to_owned(),
        reverse_rpc_policy:
            "DENY_ALL_FS_AND_TERMINAL (-32003 PermissionDenied + fail-closed audit)".to_owned(),
    })
}

/// Intercept ANY agent -> client ACP reverse-RPC request.
/// Under ArchOS Anti-T3-Code security policy, agents are NEVER granted filesystem or terminal
/// callbacks; every attempt is logged fail-closed and rejected with `-32003 PermissionDenied`.
pub fn handle_agent_reverse_rpc<S: AuditSink>(
    req: &Value,
    timestamp_utc: &str,
    redaction_mode: &str,
    audit: &mut AuditChain<S>,
) -> Value {
    let id = req.get("id").cloned().unwrap_or(Value::Null);
    let method = req
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or("<missing>");

    let is_dangerous_cb = method.starts_with("fs/")
        || method.starts_with("terminal/")
        || method.starts_with("shell/")
        || method.starts_with("env/")
        || method.starts_with("auth/");

    let verdict = if is_dangerous_cb {
        "BLOCKED_REVERSE_RPC"
    } else {
        "BLOCKED_UNKNOWN_REVERSE_RPC"
    };

    let summary = format!("agent reverse-RPC '{method}' rejected (-32003 PermissionDenied)");
    if let Err(err) = audit.record(
        timestamp_utc,
        "ACP_CONTROL",
        method,
        verdict,
        redaction_mode,
        &summary,
    ) {
        return json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {
                "code": ERR_AUDIT_WRITE_FAILED,
                "message": format!("Fail-closed audit error: {err}")
            }
        });
    }

    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": ERR_PERMISSION_DENIED,
            "message": format!(
                "PermissionDenied: ArchOS Anti-T3-Code policy forbids agent callback '{method}'. Use redacted MCP tools only."
            )
        }
    })
}
