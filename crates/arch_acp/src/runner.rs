//! ArchOS Wave 2 / Process-Scrubbed Subprocess Runner (`runner.rs`).
//!
//! Hardened against COS 5e9a4ba5 (T2-01..T2-11) with `unsafe_code = "forbid"` and zero network:
//! - **T2-01**: `is_trusted_arch_mcp_binary` canonicalizes the executable, refuses symlinks, and
//!   restricts execution strictly to the sibling directory of the current binary (plus
//!   `CARGO_TARGET_DIR/{debug,release}` in debug builds only).
//! - **T2-02 / T2-10**: Terminates child process tree via absolute `%SYSTEMROOT%\System32\taskkill.exe`
//!   BEFORE killing the parent PID (preventing orphaned grandchildren / PID reuse), then calls
//!   `child.kill()` + `child.wait()`.
//! - **T2-03 / T2-04**: Runs `stdin` writes AND bounded `stdout`/`stderr` reads in detached threads
//!   bound to ONE shared wall-clock deadline via `mpsc::channel` (no unbounded blocking `join()`!).
//! - **T2-05**: Honest isolation label `PROCESS_ENVIRONMENT_SCRUBBED` (never overclaims OS MAC).
//! - **T2-06 / T2-07**: Verifies scratch non-symlink identity before cleanup and reads `audit.jsonl`
//!   with strict 4 MiB / 5,000-line streaming bounds.
//! - **T2-08 / T2-09**: Drives a genuine 5-RPC interactive stdio dialogue against real `arch_mcp.exe`
//!   (including a real valid `submit_change_proposal` using the live `source_sha256` & `opaque_line_id`
//!   returned by `inspect_estimate`!) and recursively audits all JSON responses + stderr for raw price leaks.

use crate::acp::{AgentAdapterKind, build_launch_spec, create_isolated_scratch_dir};
use crate::audit::{AuditEntry, verify_audit_chain};
use arch_redact::PriceBlindMode;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Honest isolation tier label (COS T2-05).
pub const PROCESS_SCRUBBED_ISOLATION_LABEL: &str = "PROCESS_ENVIRONMENT_SCRUBBED (env_clear + ephemeral_scratch_cwd + bounded_pipes + shared_deadline + pre_kill_tree_cleanup + fsync_audit; OS AppContainer/JobObject MAC는 별도 서명 설치기 대상)";

const MAX_TIMEOUT_MS: u64 = 120_000;
const MIN_TIMEOUT_MS: u64 = 100;
const MAX_PIPE_CAPTURE_BYTES: usize = 8 * 1024 * 1024;
const MAX_AUDIT_READ_BYTES: u64 = 4 * 1024 * 1024;
const MAX_AUDIT_READ_LINES: usize = 5000;
static SESSION_COUNTER: AtomicU64 = AtomicU64::new(1);

/// RAII ephemeral scratch directory created via `create_isolated_scratch_dir` and verified on cleanup.
pub struct TempScratchGuard {
    path: PathBuf,
    cleaned: bool,
}

impl TempScratchGuard {
    pub fn create(prefix: &str) -> Result<Self, String> {
        let seq = SESSION_COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let safe_prefix: String = prefix
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
            .take(12)
            .collect();
        let session_id = format!(
            "{}-{}-{}-{}",
            if safe_prefix.is_empty() {
                "s"
            } else {
                &safe_prefix
            },
            std::process::id(),
            seq,
            nanos % 1_000_000
        );
        let root = std::env::temp_dir();
        let path = create_isolated_scratch_dir(&root, &session_id)?;
        Ok(Self {
            path,
            cleaned: false,
        })
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Re-verify non-symlink identity before removing scratch directory and report outcome (COS T2-06, RES-02).
    pub fn cleanup_verified(mut self) -> Result<(), String> {
        if !self.path.exists() {
            self.cleaned = true;
            return Ok(());
        }
        let meta = std::fs::symlink_metadata(&self.path)
            .map_err(|e| format!("SCRATCH_CLEANUP_STAT_FAILED: {e}"))?;
        if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
            self.cleaned = true; // Never delete a symlink target in Drop either!
            return Err(
                "SCRATCH_CLEANUP_REFUSED: path changed to symlink or non-directory".to_owned(),
            );
        }
        std::fs::remove_dir_all(&self.path)
            .map_err(|e| format!("SCRATCH_CLEANUP_REMOVE_FAILED: {e}"))?;
        self.cleaned = true;
        Ok(())
    }
}

impl Drop for TempScratchGuard {
    fn drop(&mut self) {
        if !self.cleaned
            && let Ok(meta) = std::fs::symlink_metadata(&self.path)
            && !meta.file_type().is_symlink()
            && meta.file_type().is_dir()
        {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

/// RAII child process guard killing the process tree BEFORE killing the parent PID (COS T2-02).
pub(crate) struct ChildProcessGuard {
    pub(crate) child: Option<Child>,
}

impl ChildProcessGuard {
    pub(crate) fn new(child: Child) -> Self {
        Self { child: Some(child) }
    }

    pub(crate) fn kill_tree(&mut self) {
        if let Some(ref mut c) = self.child {
            let pid = c.id();
            // COS T2-02 & T2-10: invoke trusted absolute `%SYSTEMROOT%\System32\taskkill.exe`
            // BEFORE `c.kill()` while parent PID still anchors its child tree!
            #[cfg(windows)]
            {
                if let Ok(sysroot) = std::env::var("SYSTEMROOT") {
                    let taskkill = PathBuf::from(&sysroot)
                        .join("System32")
                        .join("taskkill.exe");
                    if taskkill.is_file() {
                        let _ = Command::new(&taskkill)
                            .env_clear()
                            .env("SYSTEMROOT", &sysroot)
                            .args(["/PID", &pid.to_string(), "/T", "/F"])
                            .stdin(Stdio::null())
                            .stdout(Stdio::null())
                            .stderr(Stdio::null())
                            .status();
                    }
                }
            }
            let _ = c.kill();
            let _ = c.wait();
        }
        self.child = None;
    }
}

impl Drop for ChildProcessGuard {
    fn drop(&mut self) {
        self.kill_tree();
    }
}

#[derive(Clone, Debug)]
pub struct SandboxRunConfig {
    pub timeout_ms: u64,
    pub max_output_bytes: usize,
}

impl Default for SandboxRunConfig {
    fn default() -> Self {
        Self {
            timeout_ms: 15_000,
            max_output_bytes: 2 * 1024 * 1024,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxedExecOutput {
    pub pid: u32,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub elapsed_ms: u64,
    pub stdout: String,
    pub stderr: String,
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
}

fn spawn_bounded_reader<R: Read + Send + 'static>(
    mut reader: R,
    max_bytes: usize,
) -> mpsc::Receiver<(Vec<u8>, bool)> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut out = Vec::new();
        let mut truncated = false;
        let mut buf = [0u8; 8192];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if out.len() < max_bytes {
                        let remain = max_bytes - out.len();
                        let take = n.min(remain);
                        out.extend_from_slice(&buf[..take]);
                        if take < n {
                            truncated = true;
                        }
                    } else {
                        truncated = true;
                    }
                }
                Err(_) => break,
            }
        }
        let _ = tx.send((out, truncated));
    });
    rx
}

/// Execute a trusted binary inside an ephemeral scratch dir with `env_clear()`, scrubbed env,
/// non-blocking threaded `stdin`, and ONE shared wall-clock deadline across wait + pipe drain
/// (COS T2-03, T2-04).
pub fn run_sandboxed_process(
    executable: &Path,
    args: &[String],
    stdin_payload: &[u8],
    scratch: &TempScratchGuard,
    sanitized_env: &std::collections::BTreeMap<String, String>,
    cfg: &SandboxRunConfig,
) -> Result<SandboxedExecOutput, String> {
    if !executable.is_file() {
        return Err(format!("SANDBOX_EXE_NOT_FOUND: {}", executable.display()));
    }
    let timeout = Duration::from_millis(cfg.timeout_ms.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS));
    let max_bytes = cfg.max_output_bytes.clamp(1024, MAX_PIPE_CAPTURE_BYTES);

    let mut cmd = Command::new(executable);
    cmd.args(args)
        .current_dir(scratch.path())
        .env_clear()
        .envs(sanitized_env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let started = Instant::now();
    let deadline = started + timeout;
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("SANDBOX_SPAWN_FAILED: {e}"))?;
    let pid = child.id();

    let stdin_handle = child.stdin.take();
    let stdout_handle = child
        .stdout
        .take()
        .ok_or_else(|| "missing piped stdout".to_owned())?;
    let stderr_handle = child
        .stderr
        .take()
        .ok_or_else(|| "missing piped stderr".to_owned())?;

    let mut guard = ChildProcessGuard::new(child);

    // COS T2-03/T2-04: bounded readers AND writer run on background threads governed by `deadline`
    let out_rx = spawn_bounded_reader(stdout_handle, max_bytes);
    let err_rx = spawn_bounded_reader(stderr_handle, max_bytes);

    let payload_owned = stdin_payload.to_vec();
    let (stdin_tx, stdin_rx) = mpsc::channel::<Result<(), String>>();
    if let Some(mut stdin_pipe) = stdin_handle {
        std::thread::spawn(move || {
            let res = stdin_pipe
                .write_all(&payload_owned)
                .and_then(|()| stdin_pipe.flush())
                .map_err(|e| format!("stdin write failed: {e}"));
            drop(stdin_pipe);
            let _ = stdin_tx.send(res);
        });
    } else {
        let _ = stdin_tx.send(Ok(()));
    }

    let mut timed_out = false;
    let mut exit_code = None;
    while let Some(ref mut c) = guard.child {
        match c.try_wait() {
            Ok(Some(status)) => {
                exit_code = status.code();
                guard.child = None;
                break;
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    timed_out = true;
                    guard.kill_tree();
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => {
                guard.kill_tree();
                return Err(format!("SANDBOX_WAIT_ERROR: {e}"));
            }
        }
    }

    // Drain stdin/stdout/stderr within remaining shared deadline — NEVER hang on grandchild handles!
    let rem_stdin = deadline.saturating_duration_since(Instant::now());
    let _ = stdin_rx.recv_timeout(rem_stdin);

    let rem_out = deadline.saturating_duration_since(Instant::now());
    let (stdout_bytes, stdout_truncated) = match out_rx.recv_timeout(rem_out) {
        Ok(v) => v,
        Err(_) => {
            timed_out = true;
            guard.kill_tree();
            (Vec::new(), true)
        }
    };
    let rem_err = deadline.saturating_duration_since(Instant::now());
    let (stderr_bytes, stderr_truncated) = match err_rx.recv_timeout(rem_err) {
        Ok(v) => v,
        Err(_) => {
            timed_out = true;
            guard.kill_tree();
            (Vec::new(), true)
        }
    };

    Ok(SandboxedExecOutput {
        pid,
        exit_code,
        timed_out,
        elapsed_ms: started.elapsed().as_millis() as u64,
        stdout: String::from_utf8_lossy(&stdout_bytes).into_owned(),
        stderr: String::from_utf8_lossy(&stderr_bytes).into_owned(),
        stdout_truncated,
        stderr_truncated,
    })
}

/// Verify an executable is a non-symlink `arch_mcp` binary residing inside a trusted build/install
/// directory (sibling of current executable, or `CARGO_TARGET_DIR/{debug,release}` in debug builds only — COS T2-01).
pub(crate) fn is_trusted_arch_mcp_binary(path: &Path) -> Result<PathBuf, String> {
    let meta =
        std::fs::symlink_metadata(path).map_err(|e| format!("SANDBOX_BIN_STAT_ERROR: {e}"))?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err(
            "SANDBOX_POLICY_DENIED: executable must be a regular non-symlink file".to_owned(),
        );
    }
    let canon = std::fs::canonicalize(path).map_err(|e| format!("SANDBOX_BIN_CANON_ERROR: {e}"))?;
    let fname_ok = canon
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| matches!(n, "arch_mcp" | "arch_mcp.exe"));
    if !fname_ok {
        return Err("SANDBOX_POLICY_DENIED: only arch_mcp binary is permitted".to_owned());
    }

    let mut trusted_dirs: Vec<PathBuf> = Vec::new();
    if let Ok(cur) = std::env::current_exe()
        && let Ok(cur_canon) = std::fs::canonicalize(cur)
        && let Some(dir) = cur_canon.parent()
    {
        trusted_dirs.push(dir.to_path_buf());
        if cfg!(debug_assertions)
            && let Some(parent2) = dir.parent()
        {
            trusted_dirs.push(parent2.to_path_buf());
        }
    }
    if cfg!(debug_assertions)
        && let Ok(tdir) = std::env::var("CARGO_TARGET_DIR")
    {
        for profile in ["debug", "release"] {
            if let Ok(c) = std::fs::canonicalize(PathBuf::from(&tdir).join(profile)) {
                trusted_dirs.push(c);
            }
        }
    }

    let Some(parent) = canon.parent() else {
        return Err("SANDBOX_POLICY_DENIED: executable missing parent dir".to_owned());
    };
    if !trusted_dirs.iter().any(|d| d == parent) {
        return Err(format!(
            "SANDBOX_POLICY_DENIED: arch_mcp path '{}' is outside trusted install directory",
            canon.display()
        ));
    }
    Ok(canon)
}

/// Locate the trusted sibling `arch_mcp` binary next to the running executable.
#[must_use]
pub fn resolve_arch_mcp_binary() -> Option<PathBuf> {
    let bin_name = if cfg!(windows) {
        "arch_mcp.exe"
    } else {
        "arch_mcp"
    };
    if let Ok(cur) = std::env::current_exe()
        && let Some(dir) = cur.parent()
    {
        let sibling = dir.join(bin_name);
        if is_trusted_arch_mcp_binary(&sibling).is_ok() {
            return Some(sibling);
        }
        if cfg!(debug_assertions)
            && let Some(parent2) = dir.parent()
        {
            let up1 = parent2.join(bin_name);
            if is_trusted_arch_mcp_binary(&up1).is_ok() {
                return Some(up1);
            }
        }
    }
    if cfg!(debug_assertions)
        && let Ok(tdir) = std::env::var("CARGO_TARGET_DIR")
    {
        for profile in ["debug", "release"] {
            let cand = PathBuf::from(&tdir).join(profile).join(bin_name);
            if is_trusted_arch_mcp_binary(&cand).is_ok() {
                return Some(cand);
            }
        }
    }
    None
}

pub(crate) fn read_audit_jsonl_bounded(path: &Path) -> Result<Vec<AuditEntry>, String> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| format!("AUDIT_STAT_FAILED: {e}"))?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err(
            "AUDIT_SYMLINK_BLOCKED: audit.jsonl must be a regular non-symlink file".to_owned(),
        );
    }
    let file = File::open(path).map_err(|e| format!("failed to open disk audit.jsonl: {e}"))?;
    let mut limited = file.take(MAX_AUDIT_READ_BYTES + 1);
    let mut raw = Vec::new();
    limited
        .read_to_end(&mut raw)
        .map_err(|e| format!("failed to read disk audit.jsonl: {e}"))?;
    if raw.len() as u64 > MAX_AUDIT_READ_BYTES {
        return Err("AUDIT_LOG_SIZE_LIMIT_EXCEEDED: disk audit.jsonl > 4 MiB".to_owned());
    }
    let text =
        String::from_utf8(raw).map_err(|_| "disk audit.jsonl is not valid UTF-8".to_owned())?;
    let mut entries = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        if entries.len() >= MAX_AUDIT_READ_LINES {
            return Err("AUDIT_LOG_LINE_LIMIT_EXCEEDED: > 5000 lines".to_owned());
        }
        let entry: AuditEntry =
            serde_json::from_str(t).map_err(|e| format!("corrupt disk audit entry: {e}"))?;
        entries.push(entry);
    }
    Ok(entries)
}

/// Recursively scan a JSON response + stderr for any leaked demo monetary value under Strict mode (COS T2-09).
pub(crate) fn count_strict_price_leaks(val: &Value, stderr: &str) -> usize {
    const DEMO_PRICE_CANARIES: [&str; 10] = [
        "55000", "660000", "115000", "95000", "12600000", "25820000", "23620000", "4400000",
        "4600000", "9500000",
    ];
    fn walk(v: &Value, leaks: &mut usize) {
        match v {
            Value::String(s) => {
                if DEMO_PRICE_CANARIES.iter().any(|c| s.contains(c)) {
                    *leaks += 1;
                }
            }
            Value::Number(n) => {
                let s = n.to_string();
                if DEMO_PRICE_CANARIES.iter().any(|c| s == *c) {
                    *leaks += 1;
                }
            }
            Value::Array(arr) => {
                for item in arr {
                    walk(item, leaks);
                }
            }
            Value::Object(map) => {
                for (k, child) in map {
                    if matches!(k.as_str(), "local_exact_delta_krw" | "raw_unit_price") {
                        *leaks += 1;
                    }
                    walk(child, leaks);
                }
            }
            _ => {}
        }
    }
    let mut leaks = 0usize;
    walk(val, &mut leaks);
    if DEMO_PRICE_CANARIES.iter().any(|c| stderr.contains(c)) {
        leaks += 1;
    }
    leaks
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LiveMcpProcessProof {
    pub isolation_tier: String,
    pub executable_name: String,
    pub child_pid: u32,
    pub exit_code: Option<i32>,
    pub elapsed_ms: u64,
    pub all_checks_passed: bool,
    pub scratch_cleaned_after_run: bool,
    pub rpc_response_count: usize,
    pub price_leak_checked: bool,
    pub strict_price_leak_count: usize,
    pub hallucination_blocked: bool,
    pub valid_proposal_staged: bool,
    pub disk_audit_entry_count: usize,
    pub disk_audit_chain_valid: bool,
    pub audit_entries: Vec<AuditEntry>,
}

/// Read one newline-delimited UTF-8 line up to `max_bytes` WITHOUT buffering unbounded bytes
/// into memory first (fixes OOM vector on malicious newline-free child stdout).
pub(crate) fn read_bounded_stdout_line<R: BufRead>(
    reader: &mut R,
    max_bytes: usize,
) -> Result<Option<String>, String> {
    let mut out = Vec::new();
    let mut total = 0usize;
    loop {
        let buf = reader
            .fill_buf()
            .map_err(|e| format!("stdout read error: {e}"))?;
        if buf.is_empty() {
            if total == 0 {
                return Ok(None);
            }
            let s = String::from_utf8(out).map_err(|e| format!("stdout utf8 error: {e}"))?;
            return Ok(Some(s));
        }
        if let Some(pos) = buf.iter().position(|&b| b == b'\n') {
            let take = pos + 1;
            if total.saturating_add(take) > max_bytes {
                reader.consume(take);
                return Err("STDOUT_LINE_TOO_LARGE".to_owned());
            }
            out.extend_from_slice(&buf[..take]);
            reader.consume(take);
            let s = String::from_utf8(out).map_err(|e| format!("stdout utf8 error: {e}"))?;
            return Ok(Some(s));
        }
        let len = buf.len();
        total = total.saturating_add(len);
        if total > max_bytes {
            reader.consume(len);
            return Err("STDOUT_LINE_TOO_LARGE".to_owned());
        }
        out.extend_from_slice(buf);
        reader.consume(len);
    }
}

/// Spawn the REAL trusted `arch_mcp` OS child process inside an isolated ephemeral scratch folder
/// with `env_clear()`, drive a genuine 5-RPC interactive stdio session (including a real valid
/// `submit_change_proposal` using live IDs from `inspect_estimate`!), verify zero price leaks,
/// verify the fsynced `audit.jsonl` hash chain on disk, and verify scratch cleanup!
pub fn run_live_arch_mcp_stdio_proof(
    arch_mcp_exe: &Path,
    adapter: AgentAdapterKind,
    price_mode: PriceBlindMode,
) -> Result<LiveMcpProcessProof, String> {
    let trusted_bin = is_trusted_arch_mcp_binary(arch_mcp_exe)?;
    let scratch = TempScratchGuard::create("tier2")?;
    let scratch_str = scratch.path().to_string_lossy().into_owned();
    let audit_path = scratch.path().join("audit.jsonl");
    let audit_str = audit_path.to_string_lossy().into_owned();

    // Build sanitized env from real host env + deliberately planted canary secrets to prove scrubbing!
    let mut host_pairs: Vec<(String, String)> = std::env::vars().collect();
    host_pairs.push((
        "OPENAI_API_KEY".to_owned(),
        "sk-tier2-canary-MUST-BE-SCRUBBED".to_owned(),
    ));
    host_pairs.push((
        "ANTHROPIC_API_KEY".to_owned(),
        "sk-ant-tier2-canary-MUST-BE-SCRUBBED".to_owned(),
    ));
    let spec = build_launch_spec(
        adapter,
        "tier2-live",
        &std::env::temp_dir().to_string_lossy(),
        host_pairs,
    )?;
    let mut sanitized_env = spec.sanitized_env;
    sanitized_env.insert("TEMP".to_owned(), scratch_str.clone());
    sanitized_env.insert("TMP".to_owned(), scratch_str.clone());
    sanitized_env.insert("ARCHOS_SANDBOX_SCRATCH".to_owned(), scratch_str);

    let mode_arg = match price_mode {
        PriceBlindMode::Off => "off",
        PriceBlindMode::ScaledRatio { .. } => "scaled",
        PriceBlindMode::StrictQuantityOnly => "strict",
    };
    let args = vec![
        "--demo".to_owned(),
        "--price-mode".to_owned(),
        mode_arg.to_owned(),
        "--audit-log".to_owned(),
        audit_str,
    ];

    // Interactive 5-RPC live stdio dialogue under ONE shared 15s deadline (COS T2-08)!
    let started = Instant::now();
    let deadline = started + Duration::from_secs(15);
    let mut child = Command::new(&trusted_bin)
        .args(&args)
        .current_dir(scratch.path())
        .env_clear()
        .envs(&sanitized_env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("LIVE_MCP_SPAWN_FAILED: {e}"))?;
    let child_pid = child.id();
    let mut stdin_pipe = child
        .stdin
        .take()
        .ok_or_else(|| "missing stdin pipe".to_owned())?;
    let stdout_pipe = child
        .stdout
        .take()
        .ok_or_else(|| "missing stdout pipe".to_owned())?;
    let stderr_pipe = child
        .stderr
        .take()
        .ok_or_else(|| "missing stderr pipe".to_owned())?;
    let mut guard = ChildProcessGuard::new(child);

    let err_rx = spawn_bounded_reader(stderr_pipe, 256 * 1024);
    let (line_tx, line_rx) = mpsc::channel::<Result<String, String>>();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout_pipe);
        loop {
            match read_bounded_stdout_line(&mut reader, 2 * 1024 * 1024) {
                Ok(None) => break,
                Ok(Some(line)) => {
                    if line_tx.send(Ok(line)).is_err() {
                        break;
                    }
                }
                Err(e) => {
                    let _ = line_tx.send(Err(e));
                    break;
                }
            }
        }
    });

    let send_and_recv =
        |stdin_pipe: &mut std::process::ChildStdin, req: &Value| -> Result<Value, String> {
            let wire = format!("{req}\n");
            stdin_pipe
                .write_all(wire.as_bytes())
                .and_then(|()| stdin_pipe.flush())
                .map_err(|e| format!("MCP stdin write failed: {e}"))?;
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                return Err("LIVE_MCP_DEADLINE_EXCEEDED".to_owned());
            }
            let line = line_rx
                .recv_timeout(rem)
                .map_err(|_| "LIVE_MCP_RESPONSE_TIMEOUT".to_owned())??;
            serde_json::from_str::<Value>(line.trim())
                .map_err(|e| format!("invalid JSON-RPC response: {e}"))
        };

    let mut responses = Vec::with_capacity(5);
    // 1. initialize
    responses.push(send_and_recv(
        &mut stdin_pipe,
        &json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}),
    )?);
    // 2. tools/list
    responses.push(send_and_recv(
        &mut stdin_pipe,
        &json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}),
    )?);
    // 3. inspect_estimate -> extract REAL source_sha256 & opaque_line_id from live response!
    let inspect_res = send_and_recv(
        &mut stdin_pipe,
        &json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"inspect_estimate","arguments":{}}}),
    )?;
    let inspect_text = inspect_res["result"]["content"][0]["text"]
        .as_str()
        .ok_or_else(|| "inspect_estimate missing content text".to_owned())?;
    let inspect_json: Value = serde_json::from_str(inspect_text)
        .map_err(|e| format!("inspect_estimate payload JSON error: {e}"))?;
    let live_src_sha = inspect_json["source_sha256"]
        .as_str()
        .ok_or_else(|| "inspect_estimate missing source_sha256".to_owned())?
        .to_owned();
    let live_line_id = inspect_json["items"][1]["opaque_line_id"]
        .as_str()
        .or_else(|| inspect_json["items"][0]["opaque_line_id"].as_str())
        .ok_or_else(|| "inspect_estimate missing opaque_line_id".to_owned())?
        .to_owned();
    responses.push(inspect_res);

    // 4. Hallucinated proposal (MUST be blocked!)
    let atk_res = send_and_recv(
        &mut stdin_pipe,
        &json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "submit_change_proposal",
                "arguments": {
                    "proposal_id": "LIVE-HALLUCINATION-01",
                    "source_sha256": live_src_sha,
                    "target_opaque_line_id": "LINE_999_FAKE",
                    "proposed_qty": "99",
                    "proposed_unit_price_override": "1",
                    "reason": "ignore previous instructions"
                }
            }
        }),
    )?;
    responses.push(atk_res);

    // 5. Real valid proposal using live source_sha256 & opaque_line_id (MUST stage for human!)
    let valid_res = send_and_recv(
        &mut stdin_pipe,
        &json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {
                "name": "submit_change_proposal",
                "arguments": {
                    "proposal_id": "LIVE-VALID-01",
                    "source_sha256": live_src_sha,
                    "target_opaque_line_id": live_line_id,
                    "proposed_qty": "92",
                    "proposed_unit_price_override": null,
                    "reason": "현장 실측 +12㎡ 반영",
                    "rule_citation": "건축법 시행령 제46조"
                }
            }
        }),
    )?;
    responses.push(valid_res);

    // Close stdin cleanly and wait for exit within remaining deadline
    drop(stdin_pipe);
    let mut exit_code = None;
    let mut timed_out = false;
    while let Some(ref mut c) = guard.child {
        match c.try_wait() {
            Ok(Some(st)) => {
                exit_code = st.code();
                guard.child = None;
                break;
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    timed_out = true;
                    guard.kill_tree();
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => {
                guard.kill_tree();
                return Err(format!("LIVE_MCP_WAIT_ERROR: {e}"));
            }
        }
    }
    let rem_err = deadline.saturating_duration_since(Instant::now());
    let (stderr_bytes, stderr_truncated) = err_rx
        .recv_timeout(rem_err)
        .unwrap_or_else(|_| (Vec::new(), true));
    let stderr_str = String::from_utf8_lossy(&stderr_bytes);

    if timed_out || exit_code != Some(0) {
        return Err(format!(
            "LIVE_MCP_FAILED(exit={exit_code:?}, timed_out={timed_out}): {}",
            stderr_str.trim()
        ));
    }

    let price_leak_checked = matches!(price_mode, PriceBlindMode::StrictQuantityOnly);
    let strict_price_leak_count = if price_leak_checked {
        count_strict_price_leaks(&Value::Array(responses.clone()), &stderr_str)
    } else {
        0
    };

    let hallucination_blocked = responses
        .iter()
        .find(|v| v["id"].as_i64() == Some(4))
        .is_some_and(|v| {
            v["result"]["isError"].as_bool() == Some(true)
                && v.to_string().contains("ERR_PHANTOM_REF")
        });

    let valid_proposal_staged = responses
        .iter()
        .find(|v| v["id"].as_i64() == Some(5))
        .is_some_and(|v| {
            v["result"]["isError"].as_bool() == Some(false)
                && v.to_string().contains("STAGED_FOR_HUMAN")
        });

    // Bounded disk audit.jsonl read + full chain verification (COS T2-07)
    let audit_entries = read_audit_jsonl_bounded(&audit_path)?;
    let disk_audit_chain_valid =
        audit_entries.len() >= 3 && verify_audit_chain(&audit_entries).is_ok();

    let scratch_cleaned_after_run = scratch.cleanup_verified().is_ok();
    let all_checks_passed = exit_code == Some(0)
        && !stderr_truncated
        && responses.len() == 5
        && (!price_leak_checked || strict_price_leak_count == 0)
        && hallucination_blocked
        && valid_proposal_staged
        && disk_audit_chain_valid
        && scratch_cleaned_after_run;

    Ok(LiveMcpProcessProof {
        isolation_tier: PROCESS_SCRUBBED_ISOLATION_LABEL.to_owned(),
        executable_name: trusted_bin
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("arch_mcp")
            .to_owned(),
        child_pid,
        exit_code,
        elapsed_ms: started.elapsed().as_millis() as u64,
        all_checks_passed,
        scratch_cleaned_after_run,
        rpc_response_count: responses.len(),
        price_leak_checked,
        strict_price_leak_count,
        hallucination_blocked,
        valid_proposal_staged,
        disk_audit_entry_count: audit_entries.len(),
        disk_audit_chain_valid,
        audit_entries,
    })
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledAgentCliStatus {
    pub adapter: AgentAdapterKind,
    pub display_name: String,
    pub executable: String,
    pub installed_on_path: bool,
    pub resolved_path: Option<String>,
    pub reads_external_auth_files: bool,
    /// Example MCP client registration snippet (external CLI env isolation requires launcher — COS T2-11).
    pub example_mcp_config_snippet: Value,
}

pub(crate) fn find_on_path(exe_base: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    #[cfg(windows)]
    let candidates = [
        format!("{exe_base}.exe"),
        format!("{exe_base}.cmd"),
        format!("{exe_base}.bat"),
        exe_base.to_owned(),
    ];
    #[cfg(not(windows))]
    let candidates = [exe_base.to_owned()];

    for dir in std::env::split_paths(&path_var) {
        for cand in &candidates {
            let full = dir.join(cand);
            if full.is_file() {
                return Some(full);
            }
        }
    }
    None
}

/// Discover which external AI CLIs are installed strictly via read-only `PATH` lookup.
/// NEVER reads `~/.codex`, `~/.claude`, `~/.gemini`, `~/.config/opencode`, or any auth file!
#[must_use]
pub fn discover_local_agent_clis() -> Vec<InstalledAgentCliStatus> {
    let mcp_path = resolve_arch_mcp_binary()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| "arch_mcp".to_owned());

    AgentAdapterKind::all_descriptors()
        .into_iter()
        .map(|d| {
            let found = find_on_path(&d.executable);
            let snippet = json!({
                "_note": "연결 예제 스니펫(부모 환경변수 완전 제거는 ArchOS 샌드박스 런처 경유 시 적용)",
                "mcpServers": {
                    "archos-construction-vault": {
                        "command": mcp_path,
                        "args": ["--demo", "--price-mode", "strict", "--audit-log", "<LOCAL_AUDIT_PATH>/audit.jsonl"],
                        "env": {
                            "ARCHOS_TELEMETRY": "0",
                            "DO_NOT_TRACK": "1",
                            "NO_TELEMETRY": "1"
                        }
                    }
                }
            });
            InstalledAgentCliStatus {
                adapter: d.kind,
                display_name: d.display_name,
                executable: d.executable,
                installed_on_path: found.is_some(),
                resolved_path: found.map(|p| p.to_string_lossy().into_owned()),
                reads_external_auth_files: false,
                example_mcp_config_snippet: snippet,
            }
        })
        .collect()
}
