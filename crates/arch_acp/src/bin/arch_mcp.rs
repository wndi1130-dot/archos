//! ArchOS Anti-T3-Code Zero-Telemetry MCP Stdio Server (`arch_mcp`).
//!
//! Hardened against COS f21a6cfe 1-4 & 1-9:
//! - Bounded line reader (`MAX_RPC_LINE_BYTES = 2 MiB`) prevents stdin OOM attacks.
//! - Persistent `--audit-log <path>` is mandatory by default (uses `AuditChain::open_file`
//!   with exclusive lock + hash-chain resume); in-memory audit requires explicit `--ephemeral-audit-ok`.
//! - Supports `--price-mode strict|scaled|off` cleanly.

use arch_acp::audit::{AuditChain, AuditSink, MemoryAuditSink};
use arch_acp::mcp::McpHarnessServer;
use arch_boq::samples::build_demo_pack;
use arch_boq::{diff_xlsx_revisions, inspect_xlsx_health};
use arch_redact::{PriceBlindMode, RedactionPolicy};
use serde_json::Value;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_RPC_LINE_BYTES: usize = 2 * 1024 * 1024;

fn utc_now_string() -> String {
    let total_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (total_secs / 86_400).cast_signed();
    let rem = total_secs % 86_400;
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;
    let sec = rem % 60;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097).cast_unsigned();
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe.cast_signed() + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{min:02}:{sec:02}Z")
}

/// Read one newline-delimited UTF-8 JSON-RPC frame up to `MAX_RPC_LINE_BYTES`.
fn read_bounded_line<R: BufRead>(reader: &mut R, out: &mut Vec<u8>) -> io::Result<Option<bool>> {
    out.clear();
    let mut total = 0usize;
    loop {
        let buf = reader.fill_buf()?;
        if buf.is_empty() {
            return if total == 0 {
                Ok(None)
            } else {
                Ok(Some(total > MAX_RPC_LINE_BYTES))
            };
        }
        if let Some(pos) = buf.iter().position(|&b| b == b'\n') {
            let take = pos + 1;
            let overflowed = total + take > MAX_RPC_LINE_BYTES;
            if !overflowed {
                out.extend_from_slice(&buf[..pos]);
            }
            reader.consume(take);
            return Ok(Some(overflowed));
        }
        let len = buf.len();
        total = total.saturating_add(len);
        if total <= MAX_RPC_LINE_BYTES {
            out.extend_from_slice(buf);
        }
        reader.consume(len);
    }
}

fn serve_loop<S: AuditSink>(server: &mut McpHarnessServer<S>) -> io::Result<()> {
    let stdin = io::stdin();
    let mut reader = stdin.lock();
    let mut stdout = io::stdout().lock();
    let mut line_buf = Vec::new();
    while let Some(overflowed) = read_bounded_line(&mut reader, &mut line_buf)? {
        if overflowed {
            let err = serde_json::json!({
                "jsonrpc": "2.0",
                "id": null,
                "error": {
                    "code": -32600,
                    "message": "RPC_FRAME_TOO_LARGE: exceeds 2 MiB frame limit"
                }
            });
            writeln!(stdout, "{err}")?;
            stdout.flush()?;
            continue;
        }
        let Ok(line) = std::str::from_utf8(&line_buf) else {
            let err = serde_json::json!({
                "jsonrpc": "2.0",
                "id": null,
                "error": { "code": -32700, "message": "Invalid UTF-8 frame" }
            });
            writeln!(stdout, "{err}")?;
            stdout.flush()?;
            continue;
        };
        if line.trim().is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => {
                let err = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": null,
                    "error": { "code": -32700, "message": e.to_string() }
                });
                writeln!(stdout, "{err}")?;
                stdout.flush()?;
                continue;
            }
        };
        if let Some(resp) = server.handle_rpc_message(&req, &utc_now_string()) {
            writeln!(stdout, "{resp}")?;
            stdout.flush()?;
        }
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let mut xlsx_path: Option<PathBuf> = None;
    let mut after_xlsx_path: Option<PathBuf> = None;
    let mut project_name = "PRJ-LOCAL".to_owned();
    let mut audit_path: Option<PathBuf> = None;
    let mut ephemeral_audit_ok = false;
    let mut price_mode = PriceBlindMode::StrictQuantityOnly;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--xlsx" if i + 1 < args.len() => {
                xlsx_path = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--after-xlsx" if i + 1 < args.len() => {
                after_xlsx_path = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--project" if i + 1 < args.len() => {
                let p = args[i + 1].trim();
                if !p.is_empty() && p.len() <= 80 {
                    project_name = p.to_owned();
                }
                i += 2;
            }
            "--audit-log" if i + 1 < args.len() => {
                audit_path = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--ephemeral-audit-ok" => {
                ephemeral_audit_ok = true;
                i += 1;
            }
            "--price-mode" if i + 1 < args.len() => {
                price_mode = match args[i + 1].to_ascii_lowercase().as_str() {
                    "off" => PriceBlindMode::Off,
                    "scaled" => {
                        // Mix wall clock nanos, monotonic instant, PID, and stack ASLR pointer via SHA-256.
                        // Notice: ScaledRatio is obfuscation-only; if any single public unit price is
                        // known externally, the multiplier can be recovered by division.
                        let nanos = SystemTime::now()
                            .duration_since(UNIX_EPOCH)
                            .map(|d| d.as_nanos())
                            .unwrap_or(137);
                        let stack_hint = std::ptr::from_ref(&args) as usize;
                        let seed_str = format!("{nanos}:{}:{stack_hint}", std::process::id());
                        let digest = arch_schema::sha256_hex(seed_str.as_bytes());
                        let mix = u32::from_str_radix(&digest[..8], 16).unwrap_or(137);
                        let mut hundredths = (mix % 246) + 37;
                        if hundredths >= 100 {
                            hundredths += 1;
                        }
                        eprintln!(
                            "ARCHOS_NOTICE: scaled price mode is obfuscation-only (a single known public unit price reveals the ratio); use --price-mode strict for zero price exposure."
                        );
                        PriceBlindMode::ScaledRatio {
                            alpha_decimal: format!("{}.{:02}", hundredths / 100, hundredths % 100),
                        }
                    }
                    _ => PriceBlindMode::StrictQuantityOnly,
                };
                i += 2;
            }
            _ => i += 1,
        }
    }

    let (health, diff_opt) = if let Some(path) = xlsx_path {
        let before_bytes = std::fs::read(&path)?;
        let before_name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("before.xlsx");
        let health = inspect_xlsx_health(&before_bytes, before_name, None)?;
        let diff_opt = if let Some(after_path) = after_xlsx_path {
            let after_bytes = std::fs::read(&after_path)?;
            let after_name = after_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("after.xlsx");
            Some(diff_xlsx_revisions(
                &before_bytes,
                before_name,
                &after_bytes,
                after_name,
                &project_name,
            )?)
        } else {
            None
        };
        (health, diff_opt)
    } else {
        let pack = build_demo_pack()?;
        let health = inspect_xlsx_health(&pack.before_xlsx, pack.before_name, None)?;
        let diff = diff_xlsx_revisions(
            &pack.before_xlsx,
            pack.before_name,
            &pack.after_xlsx,
            pack.after_name,
            "PRJ-2026-DEMO",
        )?;
        (health, Some(diff))
    };

    let policy = RedactionPolicy {
        price_mode,
        quarantine_free_text: true,
        custom_entities: Vec::new(),
    };

    if let Some(ap) = audit_path {
        let chain = AuditChain::open_file(&ap).map_err(io::Error::other)?;
        let mut server = McpHarnessServer::with_audit_chain(health, diff_opt, policy, chain)
            .map_err(io::Error::other)?;
        serve_loop(&mut server)?;
    } else if ephemeral_audit_ok {
        let mut server =
            McpHarnessServer::new(health, diff_opt, policy, MemoryAuditSink::default())
                .map_err(io::Error::other)?;
        serve_loop(&mut server)?;
    } else {
        return Err(io::Error::other(
            "AUDIT_LOG_REQUIRED: specify --audit-log <path> for durable fail-closed auditing (or --ephemeral-audit-ok for testing)",
        )
        .into());
    }
    Ok(())
}
