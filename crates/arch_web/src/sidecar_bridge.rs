//! Loopback-Only (`127.0.0.1`) Zero-Dependency HTTP/1.1 Bridge for Local Vision Sidecar
//! (`sidecar_bridge.rs`).
//!
//! Security & Egress Invariants (`af98` + `eea9` Wave 3):
//! - **Zero new dependencies**: uses pure `std::net::TcpStream` inside `spawn_blocking`.
//! - **Pinned IPv4 Loopback**: connects ONLY to `SocketAddrV4::new(Ipv4Addr::LOCALHOST, port)`
//!   configured exclusively via CLI `--sidecar-port <u16>` (NEVER from browser JSON!).
//! - **Zero DNS / Zero Proxy / Zero Redirect**: `TcpStream` never performs DNS lookup or reads
//!   `HTTP_PROXY`/`HTTPS_PROXY`, and rejects all `3xx` statuses without reading `Location`.
//! - **Strict Caps & Cancellation**: 1.5s connect, 10s write, 16 KiB header cap, 4 MiB body cap,
//!   12 MiB request cap, 500ms read timeout slices honoring `AtomicBool` client-disconnect cancel,
//!   and explicit rejection of HTTP smuggling (`Content-Length` + `Transfer-Encoding`) or compressed
//!   `Content-Encoding` responses.

use arch_reality::{
    SIDECAR_DEFAULT_MAX_TOKENS, SidecarCompletion, UNLIMITED_SVG_MODEL_ID, VisionSidecarTask,
    build_chat_request_body, parse_chat_completion_body,
};
use serde::Serialize;
use serde_json::Value;
use std::fmt;
use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub const MAX_SIDECAR_REQ_BYTES: usize = 12 * 1024 * 1024;
pub const MAX_SIDECAR_RESP_HEAD_BYTES: usize = 16 * 1024;
pub const MAX_SIDECAR_RESP_BODY_BYTES: usize = 4 * 1024 * 1024;
pub const SIDECAR_CONNECT_TIMEOUT: Duration = Duration::from_millis(1500);
pub const SIDECAR_WRITE_TIMEOUT: Duration = Duration::from_secs(10);
pub const SIDECAR_PROBE_TIMEOUT: Duration = Duration::from_millis(800);
pub const SIDECAR_READ_SLICE: Duration = Duration::from_millis(500);

pub const RECOMMENDED_SERVE_COMMAND: &str = "vllm serve baidu/Unlimited-SVG --enable-lora --lora-modules kr-arch=D:\\archos_models\\unlimited_svg_kr_arch\\lora_kr_arch_v2 --host 127.0.0.1 --port 10000 --served-model-name Unlimited-SVG";

#[derive(Clone, Debug)]
pub struct SidecarConfig {
    pub port: u16,
    pub total_timeout: Duration,
    pub model_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SidecarError {
    Offline(String),
    Timeout(&'static str),
    Redirect(u16),
    BadStatus(u16),
    BadResponse(String),
    TooLarge(&'static str),
    Cancelled,
}

impl SidecarError {
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::Offline(_) => "SIDECAR_OFFLINE",
            Self::Timeout(_) => "SIDECAR_TIMEOUT",
            Self::Redirect(_) => "SIDECAR_REDIRECT_BLOCKED",
            Self::BadStatus(_) => "SIDECAR_BAD_STATUS",
            Self::BadResponse(_) => "SIDECAR_BAD_RESPONSE",
            Self::TooLarge(_) => "SIDECAR_PAYLOAD_TOO_LARGE",
            Self::Cancelled => "SIDECAR_CANCELLED",
        }
    }
}

impl fmt::Display for SidecarError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Offline(m) => write!(f, "SIDECAR_OFFLINE: {m}"),
            Self::Timeout(stage) => write!(f, "SIDECAR_TIMEOUT during {stage}"),
            Self::Redirect(code) => {
                write!(f, "SIDECAR_REDIRECT_BLOCKED: HTTP {code} redirect refused")
            }
            Self::BadStatus(code) => write!(f, "SIDECAR_BAD_STATUS: HTTP {code}"),
            Self::BadResponse(m) => write!(f, "SIDECAR_BAD_RESPONSE: {m}"),
            Self::TooLarge(part) => write!(f, "SIDECAR_PAYLOAD_TOO_LARGE: {part} exceeds limit"),
            Self::Cancelled => write!(f, "SIDECAR_CANCELLED: client disconnected"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RespHead {
    pub status: u16,
    pub content_length: Option<usize>,
    pub chunked: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct SidecarStatusReport {
    pub state: String,
    pub endpoint: Option<String>,
    pub expected_model: String,
    pub served_models: Vec<String>,
    pub probe_ms: u64,
    pub serve_command: String,
    pub egress_policy: String,
}

#[must_use]
pub fn loopback_addr(port: u16) -> SocketAddr {
    SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port))
}

#[must_use]
pub fn build_http1_request(
    method: &'static str,
    path: &'static str,
    port: u16,
    body: Option<&[u8]>,
) -> Vec<u8> {
    let mut head = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAccept: application/json\r\nConnection: close\r\n"
    );
    if let Some(b) = body {
        head.push_str("Content-Type: application/json\r\n");
        head.push_str(&format!("Content-Length: {}\r\n", b.len()));
    }
    head.push_str("\r\n");
    let mut wire = head.into_bytes();
    if let Some(b) = body {
        wire.extend_from_slice(b);
    }
    wire
}

pub fn parse_http1_response_head(head: &[u8]) -> Result<RespHead, SidecarError> {
    let text = std::str::from_utf8(head)
        .map_err(|_| SidecarError::BadResponse("non-UTF8 HTTP response headers".to_owned()))?;
    let mut lines = text.split("\r\n");
    let status_line = lines
        .next()
        .ok_or_else(|| SidecarError::BadResponse("empty HTTP status line".to_owned()))?;
    let mut parts = status_line.split_whitespace();
    let proto = parts.next().unwrap_or("");
    if !proto.starts_with("HTTP/1.") {
        return Err(SidecarError::BadResponse(format!(
            "unsupported HTTP protocol '{proto}'"
        )));
    }
    let status_str = parts
        .next()
        .ok_or_else(|| SidecarError::BadResponse("missing HTTP status code".to_owned()))?;
    let status: u16 = status_str
        .parse()
        .map_err(|_| SidecarError::BadResponse(format!("invalid status '{status_str}'")))?;

    let mut content_length: Option<usize> = None;
    let mut chunked = false;
    let mut seen_te = false;

    for line in lines {
        if line.is_empty() {
            continue;
        }
        // Reject obs-fold (leading SP/HTAB) per RFC 9112 §5.2 (COS Audit #5 P2-02).
        if line.starts_with(' ') || line.starts_with('\t') {
            return Err(SidecarError::BadResponse(
                "obs-fold continuation header refused".to_owned(),
            ));
        }
        let Some((name, raw_val)) = line.split_once(':') else {
            return Err(SidecarError::BadResponse(
                "malformed HTTP response header line".to_owned(),
            ));
        };
        // Reject invalid token characters or whitespace in header field-name (RFC 9110 §5.6.2).
        if name.is_empty()
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
        {
            return Err(SidecarError::BadResponse(
                "invalid HTTP response header name".to_owned(),
            ));
        }
        let lower_name = name.to_ascii_lowercase();
        let val = raw_val.trim();
        match lower_name.as_str() {
            "content-length" => {
                let parsed: usize = val.parse().map_err(|_| {
                    SidecarError::BadResponse(format!("invalid Content-Length '{val}'"))
                })?;
                if content_length.is_some() {
                    return Err(SidecarError::BadResponse(
                        "duplicate Content-Length header".to_owned(),
                    ));
                }
                content_length = Some(parsed);
            }
            "transfer-encoding" => {
                if seen_te {
                    return Err(SidecarError::BadResponse(
                        "duplicate Transfer-Encoding header".to_owned(),
                    ));
                }
                seen_te = true;
                if val.eq_ignore_ascii_case("chunked") {
                    chunked = true;
                } else {
                    return Err(SidecarError::BadResponse(format!(
                        "unsupported Transfer-Encoding '{val}'"
                    )));
                }
            }
            "content-encoding" if !val.eq_ignore_ascii_case("identity") => {
                return Err(SidecarError::BadResponse(format!(
                    "compressed Content-Encoding '{val}' refused"
                )));
            }
            _ => {}
        }
    }

    if content_length.is_some() && chunked {
        return Err(SidecarError::BadResponse(
            "ambiguous HTTP framing: both Content-Length and Transfer-Encoding present".to_owned(),
        ));
    }

    Ok(RespHead {
        status,
        content_length,
        chunked,
    })
}

pub fn decode_chunked(raw: &[u8], cap: usize) -> Result<Vec<u8>, SidecarError> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    loop {
        let rest = &raw[pos..];
        let Some(crlf) = find_subslice(rest, b"\r\n") else {
            return Err(SidecarError::BadResponse(
                "incomplete chunked size line".to_owned(),
            ));
        };
        let size_line = std::str::from_utf8(&rest[..crlf])
            .map_err(|_| SidecarError::BadResponse("invalid UTF-8 chunk size".to_owned()))?;
        let hex_part = size_line.split(';').next().unwrap_or("").trim();
        if hex_part.is_empty() {
            return Err(SidecarError::BadResponse("empty chunk hex size".to_owned()));
        }
        let chunk_len = usize::from_str_radix(hex_part, 16)
            .map_err(|_| SidecarError::BadResponse(format!("bad chunk hex '{hex_part}'")))?;
        pos += crlf + 2;
        if chunk_len == 0 {
            // Strict RFC 9112 §7.1 terminator: exact `\r\n` with zero trailing garbage, OR valid
            // `Name: Value\r\n` trailer lines ending in `\r\n\r\n` with zero trailing garbage (P2-01).
            let tail = &raw[pos..];
            if tail == b"\r\n" {
                return Ok(out);
            }
            if let Some(tr_end) = tail.strip_suffix(b"\r\n\r\n") {
                let tr_text = std::str::from_utf8(tr_end).map_err(|_| {
                    SidecarError::BadResponse("invalid UTF-8 chunked trailer".to_owned())
                })?;
                if !tr_text.is_empty()
                    && tr_text
                        .split("\r\n")
                        .all(|l| !l.is_empty() && l.contains(':'))
                {
                    return Ok(out);
                }
            }
            return Err(SidecarError::BadResponse(
                "malformed or trailing data after chunked terminator".to_owned(),
            ));
        }
        if out.len().saturating_add(chunk_len) > cap {
            return Err(SidecarError::TooLarge("chunked response body"));
        }
        let chunk_with_crlf = chunk_len
            .checked_add(2)
            .ok_or(SidecarError::TooLarge("chunked frame overflow"))?;
        if pos.saturating_add(chunk_with_crlf) > raw.len() {
            return Err(SidecarError::BadResponse("truncated chunk data".to_owned()));
        }
        out.extend_from_slice(&raw[pos..pos + chunk_len]);
        if &raw[pos + chunk_len..pos + chunk_with_crlf] != b"\r\n" {
            return Err(SidecarError::BadResponse("missing chunk CRLF".to_owned()));
        }
        pos += chunk_with_crlf;
    }
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

pub fn http1_exchange(
    addr: SocketAddr,
    request: &[u8],
    deadline: Instant,
    cancel: &AtomicBool,
) -> Result<(RespHead, Vec<u8>), SidecarError> {
    if !addr.ip().is_loopback() {
        return Err(SidecarError::BadResponse(
            "ZERO_EGRESS_BLOCKED: non-loopback SocketAddr refused".to_owned(),
        ));
    }
    if request.len() > MAX_SIDECAR_REQ_BYTES + 4096 {
        return Err(SidecarError::TooLarge("request payload"));
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(SidecarError::Cancelled);
    }

    let now = Instant::now();
    if now >= deadline {
        return Err(SidecarError::Timeout("connect"));
    }
    let connect_budget = deadline
        .saturating_duration_since(now)
        .min(SIDECAR_CONNECT_TIMEOUT);
    let mut stream = TcpStream::connect_timeout(&addr, connect_budget)
        .map_err(|e| SidecarError::Offline(format!("127.0.0.1 connect failed: {e}")))?;

    // Belt-and-suspenders socket peer/local loopback check after connect.
    let peer = stream
        .peer_addr()
        .map_err(|e| SidecarError::BadResponse(format!("peer_addr error: {e}")))?;
    let local = stream
        .local_addr()
        .map_err(|e| SidecarError::BadResponse(format!("local_addr error: {e}")))?;
    if peer != addr || !local.ip().is_loopback() {
        return Err(SidecarError::BadResponse(
            "ZERO_EGRESS_BLOCKED: socket peer mismatch".to_owned(),
        ));
    }

    // Bounded write loop honoring absolute write deadline and client cancellation per slice (P2-03).
    let write_deadline = (Instant::now() + SIDECAR_WRITE_TIMEOUT).min(deadline);
    let mut written = 0usize;
    while written < request.len() {
        if cancel.load(Ordering::Relaxed) {
            return Err(SidecarError::Cancelled);
        }
        let rem = write_deadline.saturating_duration_since(Instant::now());
        if rem.is_zero() {
            return Err(SidecarError::Timeout("write"));
        }
        let _ = stream.set_write_timeout(Some(rem.min(SIDECAR_READ_SLICE)));
        match stream.write(&request[written..]) {
            Ok(0) => {
                return Err(SidecarError::Offline(
                    "sidecar socket closed during request write".to_owned(),
                ));
            }
            Ok(n) => written += n,
            Err(e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) => {
                continue;
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(SidecarError::Offline(format!("sidecar write failed: {e}"))),
        }
    }
    let _ = stream.flush();

    let mut raw = Vec::new();
    let mut header_end: Option<usize> = None;
    let mut parsed_head: Option<RespHead> = None;
    let mut buf = [0u8; 8192];

    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(SidecarError::Cancelled);
        }
        let rem = deadline.saturating_duration_since(Instant::now());
        if rem.is_zero() {
            return Err(SidecarError::Timeout("read"));
        }
        let slice = rem.min(SIDECAR_READ_SLICE);
        let _ = stream.set_read_timeout(Some(slice));

        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                raw.extend_from_slice(&buf[..n]);
                if header_end.is_none() {
                    if let Some(pos) = find_subslice(&raw, b"\r\n\r\n") {
                        if pos > MAX_SIDECAR_RESP_HEAD_BYTES {
                            return Err(SidecarError::TooLarge("response headers"));
                        }
                        let head = parse_http1_response_head(&raw[..pos])?;
                        if (300..400).contains(&head.status) {
                            return Err(SidecarError::Redirect(head.status));
                        }
                        if head.status != 200 {
                            return Err(SidecarError::BadStatus(head.status));
                        }
                        if let Some(cl) = head.content_length
                            && cl > MAX_SIDECAR_RESP_BODY_BYTES
                        {
                            return Err(SidecarError::TooLarge("Content-Length body"));
                        }
                        header_end = Some(pos + 4);
                        parsed_head = Some(head);
                    } else if raw.len() > MAX_SIDECAR_RESP_HEAD_BYTES {
                        return Err(SidecarError::TooLarge("response headers"));
                    }
                }
                if let (Some(body_start), Some(head)) = (header_end, &parsed_head) {
                    let body_len = raw.len().saturating_sub(body_start);
                    let max_wire = if head.chunked {
                        MAX_SIDECAR_RESP_BODY_BYTES + 256 * 1024
                    } else {
                        MAX_SIDECAR_RESP_BODY_BYTES
                    };
                    if body_len > max_wire {
                        return Err(SidecarError::TooLarge("response body"));
                    }
                    if let Some(cl) = head.content_length
                        && body_len >= cl
                    {
                        break;
                    }
                }
            }
            Err(e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) => {
                continue;
            }
            Err(e) => {
                return Err(SidecarError::BadResponse(format!("socket read error: {e}")));
            }
        }
    }

    let (Some(body_start), Some(head)) = (header_end, parsed_head) else {
        return Err(SidecarError::BadResponse(
            "connection closed before complete HTTP headers".to_owned(),
        ));
    };
    let raw_body = &raw[body_start..];
    let body = if head.chunked {
        decode_chunked(raw_body, MAX_SIDECAR_RESP_BODY_BYTES)?
    } else if let Some(cl) = head.content_length {
        if raw_body.len() < cl {
            return Err(SidecarError::BadResponse(
                "truncated HTTP body shorter than Content-Length".to_owned(),
            ));
        }
        raw_body[..cl].to_vec()
    } else {
        raw_body.to_vec()
    };

    Ok((head, body))
}

#[must_use]
pub fn probe_models(cfg: Option<&SidecarConfig>) -> SidecarStatusReport {
    let Some(cfg) = cfg else {
        return SidecarStatusReport {
            state: "DISABLED".to_owned(),
            endpoint: None,
            expected_model: UNLIMITED_SVG_MODEL_ID.to_owned(),
            served_models: Vec::new(),
            probe_ms: 0,
            serve_command: RECOMMENDED_SERVE_COMMAND.to_owned(),
            egress_policy:
                "LOOPBACK_127_0_0_1_ONLY (CLI --sidecar-port required; disabled by default)"
                    .to_owned(),
        };
    };

    let started = Instant::now();
    let cancel = AtomicBool::new(false);
    let addr = loopback_addr(cfg.port);
    let req = build_http1_request("GET", "/v1/models", cfg.port, None);
    let endpoint = format!("http://127.0.0.1:{}/v1/chat/completions", cfg.port);

    match http1_exchange(addr, &req, Instant::now() + SIDECAR_PROBE_TIMEOUT, &cancel) {
        Ok((_head, body)) => {
            let probe_ms = started.elapsed().as_millis() as u64;
            let parsed: Result<Value, _> = serde_json::from_slice(&body);
            let models: Vec<String> = parsed
                .ok()
                .and_then(|v| v.get("data")?.as_array().cloned())
                .unwrap_or_default()
                .into_iter()
                .filter_map(|item| {
                    item.get("id")
                        .and_then(Value::as_str)
                        .map(ToOwned::to_owned)
                })
                .collect();
            let has_expected = models.iter().any(|m| m == &cfg.model_id);
            SidecarStatusReport {
                state: if has_expected {
                    "READY".to_owned()
                } else {
                    "WRONG_SERVICE".to_owned()
                },
                endpoint: Some(endpoint),
                expected_model: cfg.model_id.clone(),
                served_models: models,
                probe_ms,
                serve_command: RECOMMENDED_SERVE_COMMAND.to_owned(),
                egress_policy: "LOOPBACK_127_0_0_1_ONLY (zero DNS, zero proxy, zero redirect)"
                    .to_owned(),
            }
        }
        Err(_) => SidecarStatusReport {
            state: "OFFLINE".to_owned(),
            endpoint: Some(endpoint),
            expected_model: cfg.model_id.clone(),
            served_models: Vec::new(),
            probe_ms: started.elapsed().as_millis() as u64,
            serve_command: RECOMMENDED_SERVE_COMMAND.to_owned(),
            egress_policy: "LOOPBACK_127_0_0_1_ONLY (zero DNS, zero proxy, zero redirect)"
                .to_owned(),
        },
    }
}

pub fn run_blueprint_to_svg(
    cfg: &SidecarConfig,
    canvas_png: &[u8],
    cancel: &AtomicBool,
) -> Result<SidecarCompletion, SidecarError> {
    let body_bytes = build_chat_request_body(
        canvas_png,
        VisionSidecarTask::BlueprintToSvg,
        SIDECAR_DEFAULT_MAX_TOKENS,
    )
    .map_err(|e| SidecarError::BadResponse(e.to_string()))?;
    if body_bytes.len() > MAX_SIDECAR_REQ_BYTES {
        return Err(SidecarError::TooLarge("chat request JSON"));
    }
    let req = build_http1_request("POST", "/v1/chat/completions", cfg.port, Some(&body_bytes));
    let addr = loopback_addr(cfg.port);
    let (_head, resp_body) =
        http1_exchange(addr, &req, Instant::now() + cfg.total_timeout, cancel)?;
    parse_chat_completion_body(&resp_body).map_err(|e| SidecarError::BadResponse(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;

    fn spawn_stub(
        response: Vec<u8>,
    ) -> Result<(u16, Arc<AtomicUsize>), Box<dyn std::error::Error>> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let port = listener.local_addr()?.port();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_clone = Arc::clone(&hits);
        std::thread::spawn(move || {
            if let Ok((mut sock, _)) = listener.accept() {
                hits_clone.fetch_add(1, Ordering::SeqCst);
                let mut tmp = [0u8; 2048];
                let _ = sock.set_read_timeout(Some(Duration::from_millis(200)));
                let _ = sock.read(&mut tmp);
                let _ = sock.write_all(&response);
                let _ = sock.flush();
            }
        });
        Ok((port, hits))
    }

    #[test]
    fn sidecar_http1_handles_200_chunked_redirect_block_smuggling_and_oversize_cl()
    -> Result<(), Box<dyn std::error::Error>> {
        let cancel = AtomicBool::new(false);

        // 1. 200 OK with Content-Length
        let body = br#"{"choices":[{"message":{"content":"<svg/>"},"finish_reason":"stop"}]}"#;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        let mut raw = resp.into_bytes();
        raw.extend_from_slice(body);
        let (port, hits) = spawn_stub(raw)?;
        let req = build_http1_request("POST", "/v1/chat/completions", port, Some(b"{}"));
        let (head, got) = http1_exchange(
            loopback_addr(port),
            &req,
            Instant::now() + Duration::from_secs(3),
            &cancel,
        )
        .map_err(|e| e.to_string())?;
        assert_eq!(head.status, 200);
        assert_eq!(got, body);
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        // 2. 302 Redirect MUST be rejected with zero second connection
        let (port302, hits302) = spawn_stub(
            b"HTTP/1.1 302 Found\r\nLocation: http://169.254.169.254/latest/meta-data\r\nContent-Length: 0\r\n\r\n"
                .to_vec(),
        )?;
        let req302 = build_http1_request("GET", "/v1/models", port302, None);
        let err302 = http1_exchange(
            loopback_addr(port302),
            &req302,
            Instant::now() + Duration::from_secs(3),
            &cancel,
        );
        assert!(matches!(err302, Err(SidecarError::Redirect(302))));
        assert_eq!(hits302.load(Ordering::SeqCst), 1);

        // 3. Oversized Content-Length rejected immediately before reading body
        let (port_big, _) =
            spawn_stub(b"HTTP/1.1 200 OK\r\nContent-Length: 999999999\r\n\r\nshort".to_vec())?;
        let req_big = build_http1_request("GET", "/v1/models", port_big, None);
        let err_big = http1_exchange(
            loopback_addr(port_big),
            &req_big,
            Instant::now() + Duration::from_secs(3),
            &cancel,
        );
        assert!(matches!(err_big, Err(SidecarError::TooLarge(_))));

        // 4. Chunked response decoded cleanly
        let (port_ch, _) = spawn_stub(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n"
                .to_vec(),
        )?;
        let req_ch = build_http1_request("GET", "/v1/models", port_ch, None);
        let (_, body_ch) = http1_exchange(
            loopback_addr(port_ch),
            &req_ch,
            Instant::now() + Duration::from_secs(3),
            &cancel,
        )
        .map_err(|e| e.to_string())?;
        assert_eq!(body_ch, b"hello world");

        // 5. Simultaneous Content-Length + Transfer-Encoding rejected (HTTP smuggling guard)
        let bad_head = b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nTransfer-Encoding: chunked";
        assert!(matches!(
            parse_http1_response_head(bad_head),
            Err(SidecarError::BadResponse(_))
        ));

        // 6. Timeout when stub stalls
        let stall_listener = TcpListener::bind("127.0.0.1:0")?;
        let stall_port = stall_listener.local_addr()?.port();
        let _stall_thread = std::thread::spawn(move || {
            if let Ok((_sock, _)) = stall_listener.accept() {
                std::thread::sleep(Duration::from_secs(2));
            }
        });
        let req_to = build_http1_request("GET", "/v1/models", stall_port, None);
        let err_to = http1_exchange(
            loopback_addr(stall_port),
            &req_to,
            Instant::now() + Duration::from_millis(250),
            &cancel,
        );
        assert!(matches!(err_to, Err(SidecarError::Timeout(_))));

        // 7. probe_models detects READY when Unlimited-SVG is served
        let m_body = r#"{"data":[{"id":"Unlimited-SVG","ok":true}]}"#;
        let (port_m, _) = spawn_stub(
            format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{m_body}",
                m_body.len()
            )
            .into_bytes(),
        )?;
        let cfg = SidecarConfig {
            port: port_m,
            total_timeout: Duration::from_secs(5),
            model_id: UNLIMITED_SVG_MODEL_ID.to_owned(),
        };
        let status = probe_models(Some(&cfg));
        assert_eq!(status.state, "READY");
        assert_eq!(status.served_models, vec!["Unlimited-SVG".to_owned()]);

        // 8. Audit #5 P2-01 / P2-02: reject obs-fold, duplicate TE, and chunked trailing garbage.
        let obs_fold = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n folded: bad";
        assert!(matches!(
            parse_http1_response_head(obs_fold),
            Err(SidecarError::BadResponse(_))
        ));
        let dup_te = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nTransfer-Encoding: chunked";
        assert!(matches!(
            parse_http1_response_head(dup_te),
            Err(SidecarError::BadResponse(_))
        ));
        assert!(matches!(
            decode_chunked(b"5\r\nhello\r\n0\r\n\r\nextra", 1024),
            Err(SidecarError::BadResponse(_))
        ));
        assert!(matches!(
            decode_chunked(b"5\r\nhello\r\n0\r\n", 1024),
            Err(SidecarError::BadResponse(_))
        ));

        // 9. Exact model ID matching rejects lookalike suffix model names.
        let spoof_body = r#"{"data":[{"id":"Unlimited-SVG-evil"}]}"#;
        let (port_s, _) = spawn_stub(
            format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{spoof_body}",
                spoof_body.len()
            )
            .into_bytes(),
        )?;
        let spoof_cfg = SidecarConfig {
            port: port_s,
            total_timeout: Duration::from_secs(5),
            model_id: UNLIMITED_SVG_MODEL_ID.to_owned(),
        };
        assert_eq!(probe_models(Some(&spoof_cfg)).state, "WRONG_SERVICE");
        Ok(())
    }
}
