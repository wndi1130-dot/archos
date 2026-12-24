//! ArchOS Wave 1 Zero-Telemetry Local Loopback Workbench (`arch_web`).
//!
//! Binds strictly to `127.0.0.1`, serves embedded offline assets (`include_bytes!`, 0 CDN),
//! enforces strict security headers (`CSP`, `no-store`, `nosniff`, `no-referrer`, `DENY` framing),
//! defends against DNS rebinding and cross-site POST CSRF via strict `Host` + `Origin` +
//! `Sec-Fetch-Site` + per-launch CSPRNG `X-ArchOS-Session` checks, and performs zero outbound
//! network calls or telemetry.

mod agent_hub;
mod sidecar_bridge;

use agent_hub::{AgentRunHub, StartRunInput};
use arch_acp::acp::AgentAdapterKind;
use arch_acp::chat_runner::{ChatAgentKind, MAX_CHAT_XLSX_BYTES};
use arch_acp::run_live_harness_simulation;
use arch_acp::runner::{
    discover_local_agent_clis, resolve_arch_mcp_binary, run_live_arch_mcp_stdio_proof,
};
use arch_boq::export_xlsx::{CellVal, write_xlsx_sheets};
use arch_boq::samples::{build_demo_pack, build_demo_rollup_workbook};
use arch_boq::{
    AreaRoomInput, AreaRoundingMode, CompletionSettlementInput, ContractClockInput,
    DefectClassificationContext, DrawingRegisterAuditInput, OpeningScheduleInput, SafetyFeeInput,
    SafetyWorkType, audit_completion_settlement, audit_drawing_register, audit_workbook_rollup,
    calc_safety_management_fee, check_area_rounding_parity, classify_defect_liability_report,
    diff_xlsx_revisions, evaluate_contract_clock, export_change_xlsx, extract_docx_tables,
    inspect_xlsx_health, level_quotes, reconcile_opening_schedule, scan_unfair_subcontract_clauses,
    seal_ccase_from_diff, verify_phased_xlsx_conservation, xray_workbook,
};
use arch_evidence::{
    ChangeOrderInputs, NamedBytes, RuleFindingsInput, build_change_order_bundle,
    reverify_derivations,
};
use arch_pdf_boq::{
    MAX_PDF_BYTES, build_demo_boq_pdf, embed_ccase_into_pdf, embed_evidence_into_pdf,
    export_boq_xlsx_to_pdf, extract_ccase_from_pdf, extract_evidence_from_pdf,
    extract_pdf_to_boq_xlsx,
};
use arch_reality::{
    CadNormalizeOptions, E2eeShareEnvelope, MAX_PHOTO_BYTES, MAX_SVG_BYTES, PromotePinMeta,
    RealityDemoBundle, RealitySharePayload, RoomBox, UNLIMITED_SVG_MODEL_ID,
    build_demo_reality_commit, calibrate_scale_two_point, draft_room_areas,
    ingest_cad_blueprint_svg, ingest_sidecar_svg_output, open_e2ee_envelope,
    parse_and_sanitize_blueprint_svg, prepare_sidecar_canvas_png, promote_pin_to_ccase,
    remap_pin_for_revision, seal_e2ee_envelope, sidecar_contract_catalog,
    strip_exif_and_reencode_png, validate_sidecar_port,
};
use arch_redact::{
    CustomEntity, EntityKind, PriceBlindMode, RedactionPolicy, RedactionSession,
    anonymize_for_bug_report,
};
use arch_schema::{
    BoqDiffReport, BoqItemView, DisputeKind, EvidenceAttachment, EvidenceRuleRef,
    EvidenceVerifyOptions, PinRemapState, SemanticAnchor, SpatialPinV1, canonical_digest,
    constant_time_eq, sha256_hex, validate_boq_diff_report, verify_ccase_json,
    verify_evidence_bundle,
};
use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sidecar_bridge::{SidecarConfig, SidecarError, probe_models, run_blueprint_to_svg};
use std::collections::VecDeque;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const INDEX_HTML_TEMPLATE: &str = include_str!("../assets/index.html");
const APP_CSS: &[u8] = include_bytes!("../assets/app.css");
const APP_JS: &[u8] = include_bytes!("../assets/app.js");
const ICON_SVG: &[u8] = include_bytes!("../assets/icon.svg");
const FAVICON_ICO: &[u8] = include_bytes!("../assets/favicon.ico");
const SESSION_PLACEHOLDER: &str = "__ARCHOS_SESSION__";
const SESSION_HEADER: &str = "x-archos-session";
const MAX_VERIFIED_DIFFS: usize = 64;

/// 43+ MiB JSON request limit so a full 32 MiB binary file fits after RFC 4648 Base64 (+33%) + JSON wrapper.
const MAX_BODY_BYTES: usize = MAX_PDF_BYTES.div_ceil(3) * 4 + 256 * 1024;
const MAX_CONCURRENT_PDF_JOBS: usize = 2;
const CSP_HEADER: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'";

struct AppState {
    port: u16,
    session_token: String,
    index_html: String,
    /// Server-side session registry of canonical digests for diffs genuinely computed from XLSX
    /// inputs during this session (C-02 cryptographic source binding).
    verified_diff_digests: Mutex<VecDeque<String>>,
    /// Concurrency limiter for heavy PDF/Excel blocking conversion routes (COS 3-2 + af98 P1).
    pdf_convert_sem: Arc<tokio::sync::Semaphore>,
    /// Optional CLI-pinned `127.0.0.1` loopback Unlimited-SVG sidecar config (disabled by default).
    sidecar: Option<SidecarConfig>,
    /// Dedicated single-slot semaphore for loopback GPU vision sidecar calls.
    sidecar_sem: Arc<tokio::sync::Semaphore>,
    /// Multi-thread live agent chat runner & lossless SSE event hub.
    agent_hub: Arc<AgentRunHub>,
}

impl AppState {
    fn register_verified_diff(&self, diff: &BoqDiffReport) -> Result<(), &'static str> {
        let digest = canonical_digest(diff).map_err(|_| "diff digest computation failed")?;
        let mut guard = self
            .verified_diff_digests
            .lock()
            .map_err(|_| "verified diff registry lock poisoned")?;
        if !guard.iter().any(|d| d == &digest) {
            if guard.len() >= MAX_VERIFIED_DIFFS {
                let _ = guard.pop_front();
            }
            guard.push_back(digest);
        }
        Ok(())
    }

    fn is_verified_diff(&self, diff: &BoqDiffReport) -> Result<bool, &'static str> {
        let digest = canonical_digest(diff).map_err(|_| "diff digest computation failed")?;
        let guard = self
            .verified_diff_digests
            .lock()
            .map_err(|_| "verified diff registry lock poisoned")?;
        Ok(guard.iter().any(|d| constant_time_eq(d, &digest)))
    }
}

fn security_headers() -> HeaderMap {
    let mut h = HeaderMap::new();
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(CSP_HEADER),
    );
    h.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-store, max-age=0"),
    );
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    h
}

fn asset_response(bytes: &'static [u8], content_type: &'static str) -> Response {
    let mut headers = security_headers();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    (StatusCode::OK, headers, bytes).into_response()
}

fn json_ok<T: Serialize>(value: &T) -> Response {
    let mut headers = security_headers();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    match serde_json::to_vec(value) {
        Ok(body) => (StatusCode::OK, headers, body).into_response(),
        Err(e) => json_err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "SERIALIZE",
            &e.to_string(),
        ),
    }
}

fn json_err(status: StatusCode, code: &str, message: &str) -> Response {
    let mut headers = security_headers();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    let body = json!({"error": code, "message": message}).to_string();
    (status, headers, body).into_response()
}

/// Cryptographically random 32-byte (64 lower-hex) per-launch session token.
fn generate_session_token() -> Result<String, &'static str> {
    let mut buf = [0u8; 32];
    getrandom::fill(&mut buf).map_err(|_| "OS CSPRNG unavailable for session token")?;
    let mut out = String::with_capacity(64);
    for b in buf {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    Ok(out)
}

/// Cryptographically random scaling factor in `[0.37, 2.83] \ {1.00}` for `ScaledRatio`.
fn generate_random_alpha() -> Result<String, &'static str> {
    let mut buf = [0u8; 2];
    getrandom::fill(&mut buf).map_err(|_| "OS CSPRNG unavailable for scaling alpha")?;
    let raw = u16::from_le_bytes(buf);
    // 246 possible values: 37..=99 (63) and 101..=283 (183), strictly skipping 100 (1.00).
    let mut hundredths = (raw % 246) + 37;
    if hundredths >= 100 {
        hundredths += 1;
    }
    Ok(format!("{}.{:02}", hundredths / 100, hundredths % 100))
}

/// Format Unix epoch seconds into strict UTC RFC-3339 (`YYYY-MM-DDTHH:MM:SSZ`).
fn format_unix_secs_rfc3339(total_secs: u64) -> String {
    let days = (total_secs / 86_400).cast_signed();
    let rem = total_secs % 86_400;
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;
    let sec = rem % 60;

    // Howard Hinnant `civil_from_days` algorithm (exact proleptic Gregorian calendar).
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

fn now_utc_rfc3339() -> Result<String, &'static str> {
    let dur = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| "system clock is before Unix epoch")?;
    Ok(format_unix_secs_rfc3339(dur.as_secs()))
}

/// Strict RFC 4648 Base64 decoder (zero external dependency).
/// Rejects padding before the final block, malformed padding (`AA=A`, `AA=!`),
/// and non-zero canonical padding bits (`AB==`, `AAB=`).
fn decode_base64(input: &str) -> Result<Vec<u8>, &'static str> {
    fn val(b: u8) -> Result<u8, &'static str> {
        match b {
            b'A'..=b'Z' => Ok(b - b'A'),
            b'a'..=b'z' => Ok(b - b'a' + 26),
            b'0'..=b'9' => Ok(b - b'0' + 52),
            b'+' => Ok(62),
            b'/' => Ok(63),
            _ => Err("invalid base64 character"),
        }
    }
    let clean: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if !clean.len().is_multiple_of(4) {
        return Err("invalid base64 length");
    }
    let chunks = clean.as_chunks::<4>().0;
    let total_chunks = chunks.len();
    let mut out = Vec::with_capacity(total_chunks * 3);
    for (idx, chunk) in chunks.iter().enumerate() {
        let is_last = idx + 1 == total_chunks;
        if !is_last && chunk.contains(&b'=') {
            return Err("base64 padding before final block");
        }
        let a = val(chunk[0])?;
        let b = val(chunk[1])?;
        if chunk[2] == b'=' {
            if chunk[3] != b'=' {
                return Err("malformed base64 padding");
            }
            if (b & 0x0F) != 0 {
                return Err("non-canonical base64 padding bits");
            }
            out.push((a << 2) | (b >> 4));
        } else {
            let c = val(chunk[2])?;
            if chunk[3] == b'=' {
                if (c & 0x03) != 0 {
                    return Err("non-canonical base64 padding bits");
                }
                out.push((a << 2) | (b >> 4));
                out.push((b << 4) | (c >> 2));
            } else {
                let d = val(chunk[3])?;
                out.push((a << 2) | (b >> 4));
                out.push((b << 4) | (c >> 2));
                out.push((c << 6) | d);
            }
        }
    }
    Ok(out)
}

/// Standard RFC 4648 Base64 encoder (zero external dependency).
fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = if chunk.len() > 1 {
            u32::from(chunk[1])
        } else {
            0
        };
        let b2 = if chunk.len() > 2 {
            u32::from(chunk[2])
        } else {
            0
        };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(char::from(TABLE[((triple >> 18) & 0x3F) as usize]));
        out.push(char::from(TABLE[((triple >> 12) & 0x3F) as usize]));
        if chunk.len() > 1 {
            out.push(char::from(TABLE[((triple >> 6) & 0x3F) as usize]));
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(char::from(TABLE[(triple & 0x3F) as usize]));
        } else {
            out.push('=');
        }
    }
    out
}

fn is_allowed_host(host: &str, port: u16) -> bool {
    let h = host.trim().to_ascii_lowercase();
    let allowed_ip = format!("127.0.0.1:{port}");
    let allowed_local = format!("localhost:{port}");
    if h == allowed_ip || h == allowed_local {
        return true;
    }
    port == 80 && (h == "127.0.0.1" || h == "localhost")
}

fn is_allowed_origin(origin: &str, port: u16) -> bool {
    let o = origin.trim().to_ascii_lowercase();
    let allowed_ip = format!("http://127.0.0.1:{port}");
    let allowed_local = format!("http://localhost:{port}");
    if o == allowed_ip || o == allowed_local {
        return true;
    }
    port == 80 && (o == "http://127.0.0.1" || o == "http://localhost")
}

/// DNS-rebinding + cross-site CSRF guard middleware (C-01).
async fn loopback_security_guard(
    State(state): State<Arc<AppState>>,
    req: Request,
    next: Next,
) -> Response {
    // 1. Strict `Host` allowlist on EVERY request (blocks DNS rebinding).
    let Some(host_val) = req
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
    else {
        return json_err(
            StatusCode::FORBIDDEN,
            "HOST_REQUIRED",
            "Missing or non-ASCII Host header",
        );
    };
    if !is_allowed_host(host_val, state.port) {
        return json_err(
            StatusCode::FORBIDDEN,
            "HOST_NOT_ALLOWED",
            "Only loopback Host (127.0.0.1 / localhost) is permitted",
        );
    }

    // 2. On state-changing / API calls, enforce Origin + Sec-Fetch-Site + CSPRNG session token.
    let is_api_or_mut = req.uri().path().starts_with("/api/")
        || !matches!(*req.method(), Method::GET | Method::HEAD);
    if is_api_or_mut {
        if let Some(origin_raw) = req.headers().get(header::ORIGIN) {
            let Ok(origin_str) = origin_raw.to_str() else {
                return json_err(
                    StatusCode::FORBIDDEN,
                    "ORIGIN_NOT_ALLOWED",
                    "Invalid Origin header",
                );
            };
            if !is_allowed_origin(origin_str, state.port) {
                return json_err(
                    StatusCode::FORBIDDEN,
                    "ORIGIN_NOT_ALLOWED",
                    "Cross-origin request blocked by loopback policy",
                );
            }
        }
        if let Some(sfs_raw) = req.headers().get("sec-fetch-site") {
            let Ok(sfs) = sfs_raw.to_str() else {
                return json_err(
                    StatusCode::FORBIDDEN,
                    "CROSS_SITE_BLOCKED",
                    "Invalid Sec-Fetch-Site header",
                );
            };
            if !matches!(sfs, "same-origin" | "none") {
                return json_err(
                    StatusCode::FORBIDDEN,
                    "CROSS_SITE_BLOCKED",
                    "Cross-site browser request blocked",
                );
            }
        }
        let token = req
            .headers()
            .get(SESSION_HEADER)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        if !constant_time_eq(token, &state.session_token) {
            return json_err(
                StatusCode::FORBIDDEN,
                "INVALID_SESSION_TOKEN",
                "Missing or invalid X-ArchOS-Session header",
            );
        }
    }

    let mut resp = next.run(req).await;
    // Stamp security headers onto EVERY response, including framework 400/404/413/422 errors (af98 P2).
    for (k, v) in security_headers() {
        if let Some(name) = k {
            resp.headers_mut().entry(name).or_insert(v);
        }
    }
    resp
}

async fn route_index(State(state): State<Arc<AppState>>) -> Response {
    let mut headers = security_headers();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    (StatusCode::OK, headers, state.index_html.clone()).into_response()
}
async fn route_css() -> Response {
    asset_response(APP_CSS, "text/css; charset=utf-8")
}
async fn route_js() -> Response {
    asset_response(APP_JS, "application/javascript; charset=utf-8")
}
async fn review_asset(axum::extract::Path(path): axum::extract::Path<String>) -> Response {
    const JS: &str = "application/javascript; charset=utf-8";
    match path.as_str() {
        "review-core.js" => asset_response(include_bytes!("../assets/review-core.js"), JS),
        "report.js" => asset_response(include_bytes!("../assets/report.js"), JS),
        "report.css" => asset_response(
            include_bytes!("../assets/report.css"),
            "text/css; charset=utf-8",
        ),
        "report-regular.ttf" => asset_response(
            include_bytes!("../assets/report-fonts/Pretendard-Regular.ttf"),
            "font/ttf",
        ),
        "report-bold.ttf" => asset_response(
            include_bytes!("../assets/report-fonts/Pretendard-Bold.ttf"),
            "font/ttf",
        ),
        "report-font-license.txt" => asset_response(
            include_bytes!("../assets/report-fonts/Pretendard-LICENSE.txt"),
            "text/plain; charset=utf-8",
        ),
        "review.js" => asset_response(include_bytes!("../assets/review.js"), JS),
        "drawing.js" => asset_response(include_bytes!("../assets/drawing.js"), JS),
        "review.css" => asset_response(
            include_bytes!("../assets/review.css"),
            "text/css; charset=utf-8",
        ),
        "sample.pdf" => asset_response(include_bytes!("../assets/sample.pdf"), "application/pdf"),
        "pdf.min.mjs" => asset_response(include_bytes!("../assets/pdfjs/pdf.min.mjs"), JS),
        "pdf.worker.min.mjs" => {
            asset_response(include_bytes!("../assets/pdfjs/pdf.worker.min.mjs"), JS)
        }
        _ => include!(concat!(env!("OUT_DIR"), "/pdf_resources.rs")),
    }
}
async fn route_icon_svg() -> Response {
    asset_response(ICON_SVG, "image/svg+xml; charset=utf-8")
}
async fn route_favicon_ico() -> Response {
    asset_response(FAVICON_ICO, "image/x-icon")
}
async fn route_live() -> Response {
    json_ok(&json!({
        "status": "ok",
        "egress": "ZERO_OUTBOUND",
        "telemetry": "DISABLED_BY_CONSTRUCTION",
        "engine": "archos-wave1-rust"
    }))
}

#[derive(Deserialize)]
struct HealthReq {
    file_name: String,
    xlsx_b64: String,
    sheet: Option<String>,
}

async fn route_health(State(state): State<Arc<AppState>>, Json(req): Json<HealthReq>) -> Response {
    let Ok(permit) = Arc::clone(&state.pdf_convert_sem).try_acquire_owned() else {
        return json_err(
            StatusCode::TOO_MANY_REQUESTS,
            "WORKLOAD_BUSY",
            "다른 내역서/PDF 연산이 진행 중입니다. 잠시 후 다시 시도하세요.",
        );
    };
    let bytes = match decode_base64(&req.xlsx_b64) {
        Ok(b) => b,
        Err(e) => return json_err(StatusCode::BAD_REQUEST, "INVALID_BASE64", e),
    };
    let file_name = req.file_name;
    let sheet = req.sheet;
    match tokio::task::spawn_blocking(move || {
        let _permit = permit;
        inspect_xlsx_health(&bytes, &file_name, sheet.as_deref())
    })
    .await
    {
        Ok(Ok(rep)) => json_ok(&rep),
        Ok(Err(e)) => json_err(StatusCode::UNPROCESSABLE_ENTITY, e.code(), &e.to_string()),
        Err(_) => json_err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "TASK_JOIN",
            "worker join failed",
        ),
    }
}

async fn route_demo_health() -> Response {
    match build_demo_pack().and_then(|p| inspect_xlsx_health(&p.before_xlsx, p.before_name, None)) {
        Ok(rep) => json_ok(&rep),
        Err(e) => json_err(StatusCode::INTERNAL_SERVER_ERROR, e.code(), &e.to_string()),
    }
}

const MAX_ROLLUP_XLSX_BYTES: usize = 16 * 1024 * 1024;
const MAX_ROLLUP_B64_LEN: usize = MAX_ROLLUP_XLSX_BYTES.div_ceil(3) * 4 + 1024;
const MAX_ROLLUP_BODY_BYTES: usize = MAX_ROLLUP_B64_LEN + 16 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RollupReq {
    file_name: String,
    xlsx_b64: String,
}

async fn route_rollup(State(state): State<Arc<AppState>>, Json(req): Json<RollupReq>) -> Response {
    let trimmed_name = req.file_name.trim();
    if trimmed_name.is_empty() || trimmed_name.len() > 255 {
        return json_err(
            StatusCode::BAD_REQUEST,
            "INVALID_FILE_NAME",
            "file_name must be 1..=255 bytes",
        );
    }
    if req.xlsx_b64.len() > MAX_ROLLUP_B64_LEN {
        return json_err(
            StatusCode::PAYLOAD_TOO_LARGE,
            "XLSX_TOO_LARGE",
            "xlsx_b64 exceeds 16 MiB rollup safety cap",
        );
    }
    let file_name = trimmed_name.to_owned();
    let Ok(permit) = Arc::clone(&state.pdf_convert_sem).try_acquire_owned() else {
        return json_err(
            StatusCode::TOO_MANY_REQUESTS,
            "WORKLOAD_BUSY",
            "다른 내역서/PDF 연산이 진행 중입니다. 잠시 후 다시 시도하세요.",
        );
    };
    let bytes = match decode_base64(&req.xlsx_b64) {
        Ok(b) if b.is_empty() => {
            return json_err(StatusCode::BAD_REQUEST, "EMPTY_XLSX", "xlsx_b64 is empty");
        }
        Ok(b) if b.len() > MAX_ROLLUP_XLSX_BYTES => {
            return json_err(
                StatusCode::PAYLOAD_TOO_LARGE,
                "XLSX_TOO_LARGE",
                "decoded xlsx exceeds 16 MiB rollup safety cap",
            );
        }
        Ok(b) => b,
        Err(e) => return json_err(StatusCode::BAD_REQUEST, "INVALID_BASE64", e),
    };
    match tokio::task::spawn_blocking(move || {
        let _permit = permit;
        audit_workbook_rollup(&bytes, &file_name)
    })
    .await
    {
        Ok(Ok(rep)) => json_ok(&rep),
        Ok(Err(e)) => json_err(StatusCode::UNPROCESSABLE_ENTITY, e.code(), &e.to_string()),
        Err(_) => json_err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "TASK_JOIN",
            "worker join failed",
        ),
    }
}

async fn route_demo_rollup(State(state): State<Arc<AppState>>) -> Response {
    let Ok(permit) = Arc::clone(&state.pdf_convert_sem).try_acquire_owned() else {
        return json_err(
            StatusCode::TOO_MANY_REQUESTS,
            "WORKLOAD_BUSY",
            "다른 내역서/PDF 연산이 진행 중입니다. 잠시 후 다시 시도하세요.",
        );
    };
    match tokio::task::spawn_blocking(move || {
        let _permit = permit;
        build_demo_rollup_workbook().and_then(|(name, bytes)| audit_workbook_rollup(&bytes, name))
    })
    .await
    {
        Ok(Ok(rep)) => json_ok(&rep),
        Ok(Err(e)) => json_err(StatusCode::INTERNAL_SERVER_ERROR, e.code(), &e.to_string()),
        Err(_) => json_err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "TASK_JOIN",
            "worker join failed",
        ),
    }
}

#[derive(Deserialize)]
struct AnonReq {
    use_demo: Option<bool>,
    file_name: Option<String>,
    xlsx_b64: Option<String>,
}

async fn route_health_anonymize(
    State(state): State<Arc<AppState>>,
    Json(req): Json<AnonReq>,
) -> Response {
    let Ok(permit) = Arc::clone(&state.pdf_convert_sem).try_acquire_owned() else {
        return json_err(
            StatusCode::TOO_MANY_REQUESTS,
            "WORKLOAD_BUSY",
            "다른 내역서/PDF 연산이 진행 중입니다. 잠시 후 다시 시도하세요.",
        );
    };
    let use_demo = req.use_demo.unwrap_or(false);
    let pre_decoded = if use_demo {
        None
    } else {
        let Some(b64) = req.xlsx_b64.as_deref() else {
            return json_err(StatusCode::BAD_REQUEST, "MISSING_FILE", "xlsx_b64 required");
        };
        match decode_base64(b64) {
            Ok(b) => Some((b, req.file_name.unwrap_or_else(|| "upload.xlsx".to_owned()))),
            Err(e) => return json_err(StatusCode::BAD_REQUEST, "INVALID_BASE64", e),
        }
    };
    let res = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let rep = if let Some((bytes, fname)) = pre_decoded {
            inspect_xlsx_health(&bytes, &fname, None)
        } else {
            build_demo_pack().and_then(|p| inspect_xlsx_health(&p.before_xlsx, p.before_name, None))
        };
        rep.map(|r| anonymize_for_bug_report(&r))
    })
    .await;
    match res {
        Ok(Ok(r)) => json_ok(&r),
        Ok(Err(e)) => json_err(StatusCode::UNPROCESSABLE_ENTITY, e.code(), &e.to_string()),
        Err(_) => json_err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "TASK_JOIN",
            "worker join failed",
        ),
    }
}

#[derive(Deserialize)]
struct DiffReq {
    project: String,
    before_name: String,
    before_b64: String,
    after_name: String,
    after_b64: String,
}

async fn route_diff(State(state): State<Arc<AppState>>, Json(req): Json<DiffReq>) -> Response {
    let Ok(permit) = Arc::clone(&state.pdf_convert_sem).try_acquire_owned() else {
        return json_err(
            StatusCode::TOO_MANY_REQUESTS,
            "WORKLOAD_BUSY",
            "다른 내역서/PDF 연산이 진행 중입니다. 잠시 후 다시 시도하세요.",
        );
    };
    let before = match decode_base64(&req.before_b64) {
        Ok(b) => b,
        Err(e) => return json_err(StatusCode::BAD_REQUEST, "INVALID_BASE64", e),
    };
    let after = match decode_base64(&req.after_b64) {
        Ok(b) => b,
        Err(e) => return json_err(StatusCode::BAD_REQUEST, "INVALID_BASE64", e),
    };
    let before_name = req.before_name;
    let after_name = req.after_name;
    let project = req.project;
    let res = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        diff_xlsx_revisions(&before, &before_name, &after, &after_name, &project)
    })
    .await;
    match res {
        Ok(Ok(d)) => {
            if let Err(e) = state.register_verified_diff(&d) {
                return json_err(StatusCode::INTERNAL_SERVER_ERROR, "REGISTRY_ERROR", e);
            }
            json_ok(&d)
        }
        Ok(Err(e)) => json_err(StatusCode::UNPROCESSABLE_ENTITY, e.code(), &e.to_string()),
        Err(_) => json_err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "TASK_JOIN",
            "worker join failed",
        ),
    }
}

#[derive(Deserialize)]
struct DemoDiffReq {
    project: Option<String>,
}

async fn route_demo_diff(
    State(state): State<Arc<AppState>>,
    Json(req): Json<DemoDiffReq>,
) -> Response {
    let prj = req.project.as_deref().unwrap_or("PRJ-2026-DEMO");
    match build_demo_pack().and_then(|p| {
        diff_xlsx_revisions(
            &p.before_xlsx,
            p.before_name,
            &p.after_xlsx,
            p.after_name,
            prj,
        )
    }) {
        Ok(d) => {
            if let Err(e) = state.register_verified_diff(&d) {
                return json_err(StatusCode::INTERNAL_SERVER_ERROR, "REGISTRY_ERROR", e);
            }
            json_ok(&d)
        }
        Err(e) => json_err(StatusCode::INTERNAL_SERVER_ERROR, e.code(), &e.to_string()),
    }
}

async fn route_diff_export_xlsx(
    State(state): State<Arc<AppState>>,
    Json(diff): Json<BoqDiffReport>,
) -> Response {
    if let Err(e) = validate_boq_diff_report(&diff) {
        return json_err(StatusCode::UNPROCESSABLE_ENTITY, e.code, &e.message);
    }
    match state.is_verified_diff(&diff) {
        Ok(true) => {}
        Ok(false) => {
            return json_err(
                StatusCode::UNPROCESSABLE_ENTITY,
                "UNVERIFIED_DIFF_SOURCE",
                "Export requires a BoqDiffReport computed by this session from real XLSX inputs",
            );
        }
        Err(e) => return json_err(StatusCode::INTERNAL_SERVER_ERROR, "REGISTRY_ERROR", e),
    }
    match export_change_xlsx(&diff) {
        Ok(bytes) => {
            let mut headers = security_headers();
            headers.insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static(
                    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
                ),
            );
            headers.insert(
                header::CONTENT_DISPOSITION,
                HeaderValue::from_static("attachment; filename=\"change_boq_2row.xlsx\""),
            );
            (StatusCode::OK, headers, bytes).into_response()
        }
        Err(e) => json_err(StatusCode::UNPROCESSABLE_ENTITY, e.code(), &e.to_string()),
    }
}

#[derive(Deserialize)]
struct SealReq {
    diff: BoqDiffReport,
    case_id: String,
    title: String,
    actor: String,
}

async fn route_ccase_seal(
    State(state): State<Arc<AppState>>,
    Json(req): Json<SealReq>,
) -> Response {
    if let Err(e) = validate_boq_diff_report(&req.diff) {
        return json_err(StatusCode::UNPROCESSABLE_ENTITY, e.code, &e.message);
    }
    match state.is_verified_diff(&req.diff) {
        Ok(true) => {}
        Ok(false) => {
            return json_err(
                StatusCode::UNPROCESSABLE_ENTITY,
                "UNVERIFIED_DIFF_SOURCE",
                "Sealing requires a BoqDiffReport computed by this session from real XLSX inputs",
            );
        }
        Err(e) => return json_err(StatusCode::INTERNAL_SERVER_ERROR, "REGISTRY_ERROR", e),
    }
    let ts = match now_utc_rfc3339() {
        Ok(t) => t,
        Err(e) => return json_err(StatusCode::INTERNAL_SERVER_ERROR, "CLOCK_ERROR", e),
    };
    match seal_ccase_from_diff(
        &req.diff,
        &req.case_id,
        &req.title,
        &req.actor,
        &ts,
        None,
        vec![],
        vec![],
    ) {
        Ok(c) => json_ok(&c),
        Err(e) => json_err(StatusCode::UNPROCESSABLE_ENTITY, e.code(), &e.to_string()),
    }
}

#[derive(Deserialize)]
struct VerifyReq {
    ccase_json: String,
}

async fn route_ccase_verify(Json(req): Json<VerifyReq>) -> Response {
    let rep = verify_ccase_json(req.ccase_json.as_bytes());
    json_ok(&rep)
}

#[derive(Deserialize)]
struct VendorInput {
    vendor_name: String,
    file_name: String,
    xlsx_b64: String,
}

#[derive(Deserialize)]
struct QuotesReq {
    vendors: Vec<VendorInput>,
}

async fn route_quotes_level(
    State(state): State<Arc<AppState>>,
    Json(req): Json<QuotesReq>,
) -> Response {
    let Ok(permit) = Arc::clone(&state.pdf_convert_sem).try_acquire_owned() else {
        return json_err(
            StatusCode::TOO_MANY_REQUESTS,
            "WORKLOAD_BUSY",
            "다른 내역서/PDF 연산이 진행 중입니다. 잠시 후 다시 시도하세요.",
        );
    };
    let mut decoded = Vec::with_capacity(req.vendors.len());
    for v in req.vendors {
        match decode_base64(&v.xlsx_b64) {
            Ok(b) => decoded.push((v.vendor_name, v.file_name, b)),
            Err(e) => return json_err(StatusCode::BAD_REQUEST, "INVALID_BASE64", e),
        }
    }
    let res = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let refs: Vec<(String, String, &[u8])> = decoded
            .iter()
            .map(|(vn, fnm, b)| (vn.clone(), fnm.clone(), b.as_slice()))
            .collect();
        level_quotes(&refs)
    })
    .await;
    match res {
        Ok(Ok(rep)) => json_ok(&rep),
        Ok(Err(e)) => json_err(StatusCode::UNPROCESSABLE_ENTITY, e.code(), &e.to_string()),
        Err(_) => json_err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "TASK_JOIN",
            "worker join failed",
        ),
    }
}

async fn route_demo_quotes() -> Response {
    match build_demo_pack().and_then(|p| {
        level_quotes(&[
            (
                "A건설".to_owned(),
                p.vendor_a_name.to_owned(),
                p.vendor_a_xlsx.as_slice(),
            ),
            (
                "B건설".to_owned(),
                p.vendor_b_name.to_owned(),
                p.vendor_b_xlsx.as_slice(),
            ),
            (
                "C건설(누락주의)".to_owned(),
                p.vendor_c_name.to_owned(),
                p.vendor_c_xlsx.as_slice(),
            ),
        ])
    }) {
        Ok(rep) => json_ok(&rep),
        Err(e) => json_err(StatusCode::INTERNAL_SERVER_ERROR, e.code(), &e.to_string()),
    }
}

#[derive(Deserialize)]
struct FirewallReq {
    use_demo: Option<bool>,
    file_name: Option<String>,
    xlsx_b64: Option<String>,
    price_mode: String,
    quarantine_free_text: bool,
    custom_firms: Vec<String>,
}

async fn route_firewall_simulate(
    State(state): State<Arc<AppState>>,
    Json(req): Json<FirewallReq>,
) -> Response {
    let Ok(permit) = Arc::clone(&state.pdf_convert_sem).try_acquire_owned() else {
        return json_err(
            StatusCode::TOO_MANY_REQUESTS,
            "WORKLOAD_BUSY",
            "다른 내역서/PDF 연산이 진행 중입니다. 잠시 후 다시 시도하세요.",
        );
    };
    // Fix af98 P2: default `use_demo` to `xlsx_b64.is_none()` so real uploaded files are NEVER
    // silently replaced with demo data when callers omit `use_demo`.
    let use_demo = req.use_demo.unwrap_or_else(|| req.xlsx_b64.is_none());
    let pre_decoded = if use_demo {
        None
    } else {
        let Some(b64) = req.xlsx_b64.as_deref() else {
            return json_err(StatusCode::BAD_REQUEST, "MISSING_FILE", "xlsx_b64 required");
        };
        match decode_base64(b64) {
            Ok(b) => Some((b, req.file_name.unwrap_or_else(|| "upload.xlsx".to_owned()))),
            Err(e) => return json_err(StatusCode::BAD_REQUEST, "INVALID_BASE64", e),
        }
    };

    let price_mode_str = req.price_mode;
    let quarantine_free_text = req.quarantine_free_text;
    let custom_firms = req.custom_firms;
    let res =
        tokio::task::spawn_blocking(move || -> Result<Value, (StatusCode, String, String)> {
            let _permit = permit;
            let rep = if let Some((bytes, fname)) = pre_decoded {
                inspect_xlsx_health(&bytes, &fname, None)
            } else {
                build_demo_pack()
                    .and_then(|p| inspect_xlsx_health(&p.before_xlsx, p.before_name, None))
            };
            let report = rep.map_err(|e| {
                (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    e.code().to_owned(),
                    e.to_string(),
                )
            })?;

            let price_mode = match price_mode_str.as_str() {
                "OFF" => PriceBlindMode::Off,
                "SCALED" => match generate_random_alpha() {
                    Ok(alpha) => PriceBlindMode::ScaledRatio {
                        alpha_decimal: alpha,
                    },
                    Err(e) => {
                        return Err((
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "RNG_ERROR".to_owned(),
                            e.to_owned(),
                        ));
                    }
                },
                _ => PriceBlindMode::StrictQuantityOnly,
            };
            let custom_entities = custom_firms
                .into_iter()
                .map(|v| CustomEntity {
                    kind: EntityKind::Firm,
                    value: v,
                })
                .collect();
            let policy = RedactionPolicy {
                price_mode,
                quarantine_free_text,
                custom_entities,
            };
            let mut sess = RedactionSession::new(policy)
                .map_err(|e| (StatusCode::BAD_REQUEST, e.code.to_owned(), e.message))?;
            let wire = sess.redact_health_report(&report).map_err(|e| {
                (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    e.code.to_owned(),
                    e.message,
                )
            })?;
            let raw_preview: Value = json!({
                "file_name": report.file_name,
                "declared_total": report.summary.declared_total,
                "recomputed_total": report.summary.recomputed_total,
                "items": report.items,
            });
            Ok(json!({"raw_preview": raw_preview, "wire": wire}))
        })
        .await;

    match res {
        Ok(Ok(payload)) => json_ok(&payload),
        Ok(Err((status, code, msg))) => json_err(status, &code, &msg),
        Err(_) => json_err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "TASK_JOIN",
            "worker join failed",
        ),
    }
}

#[derive(Deserialize)]
struct PdfToExcelReq {
    file_name: String,
    pdf_b64: String,
}

async fn route_pdf_to_excel(
    State(state): State<Arc<AppState>>,
    Json(req): Json<PdfToExcelReq>,
) -> Response {
    let Ok(permit) = Arc::clone(&state.pdf_convert_sem).try_acquire_owned() else {
        return json_err(
            StatusCode::TOO_MANY_REQUESTS,
            "CONVERSION_BUSY",
            "동시 PDF 변환 작업 한도(2건)를 초과했습니다. 잠시 후 다시 시도하세요.",
        );
    };
    if req.file_name.len() > 255 {
        return json_err(
            StatusCode::BAD_REQUEST,
            "INVALID_FILE_NAME",
            "file_name too long",
        );
    }
    let pdf_b64 = req.pdf_b64;
    let file_name = req.file_name;
    let res = tokio::task::spawn_blocking(move || {
        // COS 3-2: keep semaphore permit alive until blocking work finishes even if HTTP cancels
        let _permit = permit;
        let bytes = decode_base64(&pdf_b64)
            .map_err(|e| (StatusCode::BAD_REQUEST, "INVALID_BASE64", e.to_owned()))?;
        let bundle = extract_pdf_to_boq_xlsx(&bytes, &file_name)
            .map_err(|e| (StatusCode::UNPROCESSABLE_ENTITY, e.code(), e.to_string()))?;
        let xlsx_b64 = bundle.xlsx_bytes.as_deref().map(encode_base64);
        Ok::<_, (StatusCode, &'static str, String)>((bundle.report, xlsx_b64))
    })
    .await;
    match res {
        Ok(Ok((report, xlsx_b64))) => json_ok(&json!({
            "report": report,
            "xlsx_b64": xlsx_b64,
        })),
        Ok(Err((status, code, msg))) => json_err(status, code, &msg),
        Err(e) => json_err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "WORKER_JOIN_ERROR",
            &e.to_string(),
        ),
    }
}

#[derive(Deserialize)]
struct ExcelToPdfReq {
    use_demo: Option<bool>,
    file_name: Option<String>,
    xlsx_b64: Option<String>,
}

async fn route_excel_to_pdf(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ExcelToPdfReq>,
) -> Response {
    let Ok(permit) = Arc::clone(&state.pdf_convert_sem).try_acquire_owned() else {
        return json_err(
            StatusCode::TOO_MANY_REQUESTS,
            "CONVERSION_BUSY",
            "동시 PDF 변환 작업 한도(2건)를 초과했습니다. 잠시 후 다시 시도하세요.",
        );
    };
    if req.file_name.as_deref().is_some_and(|n| n.len() > 255) {
        return json_err(
            StatusCode::BAD_REQUEST,
            "INVALID_FILE_NAME",
            "file_name too long",
        );
    }
    let use_demo = req.use_demo.unwrap_or(false);
    let xlsx_b64 = req.xlsx_b64;
    let file_name = req
        .file_name
        .unwrap_or_else(|| "boq_upload.xlsx".to_owned());

    let res = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let bundle = if use_demo {
            build_demo_boq_pdf()
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.code(), e.to_string()))?
        } else {
            let Some(b64) = xlsx_b64.as_deref() else {
                return Err((
                    StatusCode::BAD_REQUEST,
                    "MISSING_FILE",
                    "xlsx_b64 required".to_owned(),
                ));
            };
            let bytes = decode_base64(b64)
                .map_err(|e| (StatusCode::BAD_REQUEST, "INVALID_BASE64", e.to_owned()))?;
            export_boq_xlsx_to_pdf(&bytes, &file_name, None)
                .map_err(|e| (StatusCode::UNPROCESSABLE_ENTITY, e.code(), e.to_string()))?
        };
        let pdf_b64 = encode_base64(&bundle.pdf_bytes);
        Ok::<_, (StatusCode, &'static str, String)>((bundle.report, pdf_b64))
    })
    .await;
    match res {
        Ok(Ok((report, pdf_b64))) => json_ok(&json!({
            "report": report,
            "pdf_b64": pdf_b64,
        })),
        Ok(Err((status, code, msg))) => json_err(status, code, &msg),
        Err(e) => json_err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "WORKER_JOIN_ERROR",
            &e.to_string(),
        ),
    }
}

async fn route_pdf_demo_roundtrip(State(state): State<Arc<AppState>>) -> Response {
    let Ok(permit) = Arc::clone(&state.pdf_convert_sem).try_acquire_owned() else {
        return json_err(
            StatusCode::TOO_MANY_REQUESTS,
            "CONVERSION_BUSY",
            "동시 PDF 변환 작업 한도(2건)를 초과했습니다. 잠시 후 다시 시도하세요.",
        );
    };
    let res = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let pdf_bundle = build_demo_boq_pdf()?;
        let extract_bundle =
            extract_pdf_to_boq_xlsx(&pdf_bundle.pdf_bytes, &pdf_bundle.report.pdf_file_name)?;
        let pdf_b64 = encode_base64(&pdf_bundle.pdf_bytes);
        let xlsx_b64 = extract_bundle.xlsx_bytes.as_deref().map(encode_base64);
        Ok::<_, arch_pdf_boq::PdfBoqError>((
            pdf_bundle.report,
            pdf_b64,
            extract_bundle.report,
            xlsx_b64,
        ))
    })
    .await;
    match res {
        Ok(Ok((pdf_report, pdf_b64, extract_report, xlsx_b64))) => json_ok(&json!({
            "pdf_report": pdf_report,
            "pdf_b64": pdf_b64,
            "extract_report": extract_report,
            "xlsx_b64": xlsx_b64,
        })),
        Ok(Err(e)) => json_err(StatusCode::INTERNAL_SERVER_ERROR, e.code(), &e.to_string()),
        Err(e) => json_err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "WORKER_JOIN_ERROR",
            &e.to_string(),
        ),
    }
}

#[derive(Deserialize)]
struct AcpSimulateReq {
    adapter: Option<String>,
    price_mode: Option<String>,
}

async fn route_acp_simulate(
    State(state): State<Arc<AppState>>,
    Json(req): Json<AcpSimulateReq>,
) -> Response {
    let Ok(permit) = Arc::clone(&state.pdf_convert_sem).try_acquire_owned() else {
        return json_err(
            StatusCode::TOO_MANY_REQUESTS,
            "CONVERSION_BUSY",
            "동시 무거운 작업 한도(2건)를 초과했습니다. 잠시 후 다시 시도하세요.",
        );
    };
    let kind = match req.adapter.as_deref().unwrap_or("OPEN_CODE") {
        "CODEX_CLI" => AgentAdapterKind::CodexCli,
        "CLAUDE_CODE" => AgentAdapterKind::ClaudeCode,
        "GEMINI_CLI" => AgentAdapterKind::GeminiCli,
        "OLLAMA_LOCAL" => AgentAdapterKind::OllamaLocal,
        _ => AgentAdapterKind::OpenCode,
    };
    let price_mode = match req.price_mode.as_deref().unwrap_or("STRICT") {
        "OFF" => PriceBlindMode::Off,
        "SCALED" => match generate_random_alpha() {
            Ok(alpha) => PriceBlindMode::ScaledRatio {
                alpha_decimal: alpha,
            },
            Err(e) => return json_err(StatusCode::INTERNAL_SERVER_ERROR, "RNG_ERROR", e),
        },
        _ => PriceBlindMode::StrictQuantityOnly,
    };
    let ts = match now_utc_rfc3339() {
        Ok(t) => t,
        Err(e) => return json_err(StatusCode::INTERNAL_SERVER_ERROR, "CLOCK_ERROR", e),
    };
    let res = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        run_live_harness_simulation(kind, price_mode, &ts)
    })
    .await;
    match res {
        Ok(Ok(sim)) => json_ok(&json!({
            "adapters": AgentAdapterKind::all_descriptors(),
            "simulation": sim,
        })),
        Ok(Err(e)) => json_err(StatusCode::UNPROCESSABLE_ENTITY, "ACP_SIM_ERROR", &e),
        Err(e) => json_err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "WORKER_JOIN_ERROR",
            &e.to_string(),
        ),
    }
}

#[derive(Deserialize)]
struct RealityCommitReq {
    use_demo: Option<bool>,
    photo_name: Option<String>,
    photo_b64: Option<String>,
    norm_u: Option<f64>,
    norm_v: Option<f64>,
    memo: Option<String>,
}

const MAX_PHOTO_B64_LEN: usize = MAX_PHOTO_BYTES.div_ceil(3) * 4 + 1024;

async fn route_reality_commit(
    State(state): State<Arc<AppState>>,
    Json(req): Json<RealityCommitReq>,
) -> Response {
    let Ok(permit) = Arc::clone(&state.pdf_convert_sem).try_acquire_owned() else {
        return json_err(
            StatusCode::TOO_MANY_REQUESTS,
            "CONVERSION_BUSY",
            "동시 미디어 처리 한도(2건)를 초과했습니다. 잠시 후 다시 시도하세요.",
        );
    };
    let ts = match now_utc_rfc3339() {
        Ok(t) => t,
        Err(e) => return json_err(StatusCode::INTERNAL_SERVER_ERROR, "CLOCK_ERROR", e),
    };
    let u = req.norm_u.unwrap_or(0.46);
    let v = req.norm_v.unwrap_or(0.48);
    if !u.is_finite() || !v.is_finite() || !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
        return json_err(
            StatusCode::BAD_REQUEST,
            "INVALID_PIN_COORDS",
            "norm_u and norm_v must be finite numbers in [0.0, 1.0]",
        );
    }
    let memo = req
        .memo
        .unwrap_or_else(|| "3층 복도 칸막이벽 경량스터드 +12㎡ 현장 실측 사진 첨부".to_owned());
    if memo.len() > 2000 {
        return json_err(
            StatusCode::BAD_REQUEST,
            "MEMO_TOO_LONG",
            "memo exceeds 2000 bytes",
        );
    }
    if req.photo_name.as_deref().is_some_and(|n| n.len() > 255) {
        return json_err(
            StatusCode::BAD_REQUEST,
            "INVALID_FILE_NAME",
            "photo_name too long",
        );
    }
    if req
        .photo_b64
        .as_deref()
        .is_some_and(|b| b.len() > MAX_PHOTO_B64_LEN)
    {
        return json_err(
            StatusCode::PAYLOAD_TOO_LARGE,
            "PHOTO_TOO_LARGE",
            "photo_b64 exceeds 24 MiB photo cap",
        );
    }
    let use_demo = req.use_demo.unwrap_or(req.photo_b64.is_none());
    let photo_b64 = req.photo_b64;
    let photo_name = req
        .photo_name
        .unwrap_or_else(|| "site_upload.png".to_owned());

    let res = tokio::task::spawn_blocking(
        move || -> Result<RealityDemoBundle, (StatusCode, &'static str, String)> {
            let _permit = permit;
            if use_demo {
                return build_demo_reality_commit(u, v, &memo, &ts)
                    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.code(), e.to_string()));
            }
            let Some(b64) = photo_b64.as_deref() else {
                return Err((
                    StatusCode::BAD_REQUEST,
                    "MISSING_PHOTO",
                    "photo_b64 required".to_owned(),
                ));
            };
            let raw_bytes = decode_base64(b64)
                .map_err(|e| (StatusCode::BAD_REQUEST, "INVALID_BASE64", e.to_owned()))?;
            let stripped_photo = strip_exif_and_reencode_png(&raw_bytes, &photo_name)
                .map_err(|e| (StatusCode::UNPROCESSABLE_ENTITY, e.code(), e.to_string()))?;

            let rev_a_sha = sha256_hex(b"ARCHOS-SYNTHETIC-DRAWING-A103-REV-A");
            let rev_b_sha = sha256_hex(b"ARCHOS-SYNTHETIC-DRAWING-A103-REV-B-SHIFTED");
            let rel_u = ((u - 0.20) / 0.50).clamp(0.0, 1.0);
            let rel_v = ((v - 0.25) / 0.50).clamp(0.0, 1.0);
            let rev_a_pin = SpatialPinV1 {
                pin_id: "PIN-A103-USER".to_owned(),
                sheet_id: "A-103 (합성 데모 3층 평면도)".to_owned(),
                source_sha256: rev_a_sha,
                rev_id: "REV-A".to_owned(),
                norm_xy: [u, v],
                world_mm: Some([u * 18_000.0, v * 12_000.0]),
                semantic_anchor: Some(SemanticAnchor {
                    room_id: Some("3F-CORRIDOR".to_owned()),
                    room_rel_uv: Some([rel_u, rel_v]),
                    nearest_entity_handle: Some("WALL-STUDS-304".to_owned()),
                    grid_ref: Some("X3-Y2".to_owned()),
                    ifc_guid: Some("2O2Fr$t4X7Zf8NOew3FLOH".to_owned()),
                    bcf_viewpoint_guid: Some("a8f1c9b2-3d44-4a51-91f2-archos-user".to_owned()),
                }),
                remap_state: PinRemapState::AnchoredExact,
                memo: memo.clone(),
                photos: vec![stripped_photo.evidence.clone()],
            };
            let rev_b_rooms = vec![RoomBox {
                room_id: "3F-CORRIDOR".to_owned(),
                min_uv: [0.26, 0.20],
                max_uv: [0.76, 0.70],
            }];
            let rev_b_remap =
                remap_pin_for_revision(&rev_a_pin, "REV-B", &rev_b_sha, &rev_b_rooms, None)
                    .map_err(|e| (StatusCode::UNPROCESSABLE_ENTITY, e.code(), e.to_string()))?;
            let ccase = promote_pin_to_ccase(
                rev_a_pin.clone(),
                &PromotePinMeta {
                    case_id: "CC-REALITY-USER-01",
                    project: "PRJ-LOCAL",
                    title: "현장 사진 핀 설계변경 요청",
                    actor: "site-engineer-local",
                    created_at_rfc3339: &ts,
                    drawing_file_name: "A103_3F_Plan_RevA_SYNTHETIC_DEMO.pdf",
                    drawing_byte_size: 1_048_576,
                },
            )
            .map_err(|e| (StatusCode::UNPROCESSABLE_ENTITY, e.code(), e.to_string()))?;
            let ccase_json = serde_json::to_vec(&ccase).map_err(|e| {
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "SERIALIZE",
                    e.to_string(),
                )
            })?;
            let ccase_valid = verify_ccase_json(&ccase_json).valid;
            let payload = RealitySharePayload {
                pin: rev_a_pin.clone(),
                ccase: ccase.clone(),
                clean_photo_b64: stripped_photo.clean_png_b64.clone(),
                photo_media_type: "image/png".to_owned(),
                requested_change_note: memo,
            };
            let sealed_share = seal_e2ee_envelope(&payload)
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.code(), e.to_string()))?;
            Ok(RealityDemoBundle {
                is_synthetic_demo_sheet: true,
                sheet_provenance_notice: "업로드한 현장 사진은 EXIF 물리 말소 및 SHA-256 해시 검증 완료 · 단 배경 평면도(A-103 Rev A/B)는 합성 데모 도면입니다"
                    .to_owned(),
                stripped_photo,
                rev_a_pin,
                rev_b_remap,
                ccase,
                ccase_valid,
                sealed_share,
            })
        },
    )
    .await;

    match res {
        Ok(Ok(bundle)) => json_ok(&bundle),
        Ok(Err((status, code, msg))) => json_err(status, code, &msg),
        Err(e) => json_err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "WORKER_JOIN_ERROR",
            &e.to_string(),
        ),
    }
}

#[derive(Deserialize)]
struct RealityOpenReq {
    envelope: E2eeShareEnvelope,
    fragment_key: String,
}

async fn route_reality_open(
    State(state): State<Arc<AppState>>,
    Json(req): Json<RealityOpenReq>,
) -> Response {
    let Ok(permit) = Arc::clone(&state.pdf_convert_sem).try_acquire_owned() else {
        return json_err(
            StatusCode::TOO_MANY_REQUESTS,
            "CONVERSION_BUSY",
            "동시 미디어 처리 한도(2건)를 초과했습니다. 잠시 후 다시 시도하세요.",
        );
    };
    let res = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        open_e2ee_envelope(&req.envelope, &req.fragment_key)
    })
    .await;
    match res {
        Ok(Ok(payload)) => json_ok(&payload),
        Ok(Err(e)) => json_err(StatusCode::UNPROCESSABLE_ENTITY, e.code(), &e.to_string()),
        Err(e) => json_err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "WORKER_JOIN_ERROR",
            &e.to_string(),
        ),
    }
}

// =========================================================================
// Wave 1.5 + Track 2 (Tier-2 OS Sandbox) + Track 3 (SVG / Vision Sidecar)
// =========================================================================

const MAX_OFFICE_FILE_BYTES: usize = 32 * 1024 * 1024;
const MAX_OFFICE_B64_LEN: usize = MAX_OFFICE_FILE_BYTES.div_ceil(3) * 4 + 1024;
const MAX_AREA_ROOMS_TOTAL_STR_BYTES: usize = 512 * 1024;

#[derive(Deserialize)]
struct Wave15XrayReq {
    use_demo: Option<bool>,
    file_name: Option<String>,
    xlsx_b64: Option<String>,
}

async fn route_wave15_xray(
    State(state): State<Arc<AppState>>,
    Json(req): Json<Wave15XrayReq>,
) -> Response {
    let Ok(permit) = Arc::clone(&state.pdf_convert_sem).try_acquire_owned() else {
        return json_err(
            StatusCode::TOO_MANY_REQUESTS,
            "CONVERSION_BUSY",
            "동시 처리 한도(2건)를 초과했습니다.",
        );
    };
    if req.file_name.as_deref().is_some_and(|n| n.len() > 255) {
        return json_err(
            StatusCode::BAD_REQUEST,
            "INVALID_FILE_NAME",
            "file_name too long",
        );
    }
    if req
        .xlsx_b64
        .as_deref()
        .is_some_and(|b| b.len() > MAX_OFFICE_B64_LEN)
    {
        return json_err(
            StatusCode::PAYLOAD_TOO_LARGE,
            "XLSX_TOO_LARGE",
            "xlsx_b64 exceeds 32 MiB cap",
        );
    }
    let use_demo = req.use_demo.unwrap_or(req.xlsx_b64.is_none());
    let file_name = req
        .file_name
        .unwrap_or_else(|| "boq_xray_sample.xlsx".to_owned());
    let xlsx_b64 = req.xlsx_b64;

    let res = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let bytes = if use_demo {
            let pack = build_demo_pack()
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.code(), e.to_string()))?;
            pack.before_xlsx
        } else {
            let Some(b64) = xlsx_b64.as_deref() else {
                return Err((
                    StatusCode::BAD_REQUEST,
                    "MISSING_FILE",
                    "xlsx_b64 required".to_owned(),
                ));
            };
            let decoded = decode_base64(b64)
                .map_err(|e| (StatusCode::BAD_REQUEST, "INVALID_BASE64", e.to_owned()))?;
            if decoded.len() > MAX_OFFICE_FILE_BYTES {
                return Err((
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "XLSX_TOO_LARGE",
                    "decoded xlsx exceeds 32 MiB cap".to_owned(),
                ));
            }
            decoded
        };
        xray_workbook(&bytes, &file_name)
            .map_err(|e| (StatusCode::UNPROCESSABLE_ENTITY, e.code(), e.to_string()))
    })
    .await;
    match res {
        Ok(Ok(rep)) => json_ok(&rep),
        Ok(Err((st, code, msg))) => json_err(st, code, &msg),
        Err(e) => json_err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "WORKER_JOIN_ERROR",
            &e.to_string(),
        ),
    }
}

#[derive(Deserialize)]
struct Wave15DocxReq {
    file_name: String,
    docx_b64: String,
}

async fn route_wave15_docx_tables(
    State(state): State<Arc<AppState>>,
    Json(req): Json<Wave15DocxReq>,
) -> Response {
    let Ok(permit) = Arc::clone(&state.pdf_convert_sem).try_acquire_owned() else {
        return json_err(
            StatusCode::TOO_MANY_REQUESTS,
            "CONVERSION_BUSY",
            "동시 처리 한도(2건)를 초과했습니다.",
        );
    };
    if req.file_name.len() > 255 {
        return json_err(
            StatusCode::BAD_REQUEST,
            "INVALID_FILE_NAME",
            "file_name too long",
        );
    }
    if req.docx_b64.len() > MAX_OFFICE_B64_LEN {
        return json_err(
            StatusCode::PAYLOAD_TOO_LARGE,
            "DOCX_TOO_LARGE",
            "docx_b64 exceeds 32 MiB cap",
        );
    }
    let file_name = req.file_name;
    let docx_b64 = req.docx_b64;
    let res = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let bytes = decode_base64(&docx_b64)
            .map_err(|e| (StatusCode::BAD_REQUEST, "INVALID_BASE64", e.to_owned()))?;
        if bytes.len() > MAX_OFFICE_FILE_BYTES {
            return Err((
                StatusCode::PAYLOAD_TOO_LARGE,
                "DOCX_TOO_LARGE",
                "decoded docx exceeds 32 MiB cap".to_owned(),
            ));
        }
        extract_docx_tables(&bytes, &file_name)
            .map_err(|e| (StatusCode::UNPROCESSABLE_ENTITY, e.code(), e.to_string()))
    })
    .await;
    match res {
        Ok(Ok(rep)) => json_ok(&rep),
        Ok(Err((st, code, msg))) => json_err(st, code, &msg),
        Err(e) => json_err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "WORKER_JOIN_ERROR",
            &e.to_string(),
        ),
    }
}

#[derive(Deserialize)]
struct SeumterAreaReq {
    use_demo: Option<bool>,
    decimal_places: Option<u32>,
    mode: Option<String>,
    rooms: Option<Vec<AreaRoomInput>>,
}

async fn route_wave15_seumter_area(
    State(state): State<Arc<AppState>>,
    Json(req): Json<SeumterAreaReq>,
) -> Response {
    let Ok(permit) = Arc::clone(&state.pdf_convert_sem).try_acquire_owned() else {
        return json_err(
            StatusCode::TOO_MANY_REQUESTS,
            "CONVERSION_BUSY",
            "동시 처리 한도(2건)를 초과했습니다.",
        );
    };
    let places = req.decimal_places.unwrap_or(2);
    // COS W-02: reject unknown rounding modes instead of silently falling back to HALF_UP
    let mode = match req.mode.as_deref() {
        None | Some("HALF_UP") => AreaRoundingMode::HalfUp,
        Some("TRUNCATE_DOWN") => AreaRoundingMode::TruncateDown,
        Some(other) => {
            return json_err(
                StatusCode::BAD_REQUEST,
                "INVALID_ROUNDING_MODE",
                &format!("unsupported mode '{other}'; expected HALF_UP or TRUNCATE_DOWN"),
            );
        }
    };
    let rooms = if req.use_demo.unwrap_or(req.rooms.is_none()) {
        vec![
            AreaRoomInput {
                floor: "3F".to_owned(),
                room_name: "사무실A".to_owned(),
                exact_area_m2: "42.1344".to_owned(),
            },
            AreaRoomInput {
                floor: "3F".to_owned(),
                room_name: "회의실".to_owned(),
                exact_area_m2: "28.4542".to_owned(),
            },
            AreaRoomInput {
                floor: "3F".to_owned(),
                room_name: "3F 복도".to_owned(),
                exact_area_m2: "19.2238".to_owned(),
            },
            AreaRoomInput {
                floor: "3F".to_owned(),
                room_name: "기계실".to_owned(),
                exact_area_m2: "11.0910".to_owned(),
            },
        ]
    } else {
        req.rooms.unwrap_or_default()
    };
    if rooms.len() > 2000 {
        return json_err(
            StatusCode::BAD_REQUEST,
            "TOO_MANY_ROOMS",
            "rooms exceeds 2000 limit",
        );
    }
    let total_str_bytes: usize = rooms
        .iter()
        .map(|r| r.floor.len() + r.room_name.len() + r.exact_area_m2.len())
        .sum();
    if total_str_bytes > MAX_AREA_ROOMS_TOTAL_STR_BYTES {
        return json_err(
            StatusCode::PAYLOAD_TOO_LARGE,
            "ROOMS_PAYLOAD_TOO_LARGE",
            "total rooms string payload exceeds 512 KiB cap",
        );
    }
    // COS W-04: offload exact Decimal parity calculation to blocking worker pool with permit
    let res = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        check_area_rounding_parity(&rooms, places, mode)
    })
    .await;
    match res {
        Ok(Ok(rep)) => json_ok(&rep),
        Ok(Err(e)) => json_err(StatusCode::UNPROCESSABLE_ENTITY, e.code(), &e.to_string()),
        Err(e) => json_err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "WORKER_JOIN_ERROR",
            &e.to_string(),
        ),
    }
}

async fn route_wave15_phased_demo(State(state): State<Arc<AppState>>) -> Response {
    let Ok(permit) = Arc::clone(&state.pdf_convert_sem).try_acquire_owned() else {
        return json_err(
            StatusCode::TOO_MANY_REQUESTS,
            "CONVERSION_BUSY",
            "동시 처리 한도(2건)를 초과했습니다.",
        );
    };
    let res = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let hdr = vec![
            CellVal::text("품명"),
            CellVal::text("규격"),
            CellVal::text("단위"),
            CellVal::text("수량"),
            CellVal::text("단가"),
            CellVal::text("금액"),
        ];
        let total = write_xlsx_sheets(&[(
            "총차내역",
            vec![
                hdr.clone(),
                vec![
                    CellVal::text("레미콘 타설"),
                    CellVal::text("25-24-15"),
                    CellVal::text("㎥"),
                    CellVal::number("100"),
                    CellVal::number("95000"),
                    CellVal::number("9500000"),
                ],
                vec![
                    CellVal::text("철근 배근"),
                    CellVal::text("SD400 D13"),
                    CellVal::text("ton"),
                    CellVal::number("40"),
                    CellVal::number("1100000"),
                    CellVal::number("44000000"),
                ],
                vec![
                    CellVal::text("방수 시트"),
                    CellVal::text("t=2.0"),
                    CellVal::text("㎡"),
                    CellVal::number("300"),
                    CellVal::number("28000"),
                    CellVal::number("8400000"),
                ],
            ],
        )])?;
        let p1 = write_xlsx_sheets(&[(
            "1차분",
            vec![
                hdr.clone(),
                vec![
                    CellVal::text("레미콘 타설"),
                    CellVal::text("25-24-15"),
                    CellVal::text("㎥"),
                    CellVal::number("60"),
                    CellVal::number("95000"),
                    CellVal::number("5700000"),
                ],
                vec![
                    CellVal::text("철근 배근"),
                    CellVal::text("SD400 D13"),
                    CellVal::text("ton"),
                    CellVal::number("25"),
                    CellVal::number("1100000"),
                    CellVal::number("27500000"),
                ],
            ],
        )])?;
        let p2 = write_xlsx_sheets(&[(
            "2차분",
            vec![
                hdr,
                vec![
                    CellVal::text("레미콘 타설"),
                    CellVal::text("25-24-15"),
                    CellVal::text("㎥"),
                    CellVal::number("50"),
                    CellVal::number("95000"),
                    CellVal::number("4750000"),
                ],
                vec![
                    CellVal::text("철근 배근"),
                    CellVal::text("SD400 D13"),
                    CellVal::text("ton"),
                    CellVal::number("15"),
                    CellVal::number("1100000"),
                    CellVal::number("16500000"),
                ],
                vec![
                    CellVal::text("미등재 가설휀스"),
                    CellVal::text("H=2.4m"),
                    CellVal::text("m"),
                    CellVal::number("30"),
                    CellVal::number("45000"),
                    CellVal::number("1350000"),
                ],
            ],
        )])?;
        verify_phased_xlsx_conservation(
            (&total, "장기계속_총차내역.xlsx"),
            &[
                ("1차", &p1, "1차분_내역.xlsx"),
                ("2차", &p2, "2차분_내역.xlsx"),
            ],
        )
    })
    .await;
    match res {
        Ok(Ok(rep)) => json_ok(&rep),
        Ok(Err(e)) => json_err(StatusCode::UNPROCESSABLE_ENTITY, e.code(), &e.to_string()),
        Err(e) => json_err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "WORKER_JOIN_ERROR",
            &e.to_string(),
        ),
    }
}

async fn route_archpdf_demo(State(state): State<Arc<AppState>>) -> Response {
    let Ok(permit) = Arc::clone(&state.pdf_convert_sem).try_acquire_owned() else {
        return json_err(
            StatusCode::TOO_MANY_REQUESTS,
            "CONVERSION_BUSY",
            "동시 PDF 처리 한도(2건)를 초과했습니다.",
        );
    };
    let ts = match now_utc_rfc3339() {
        Ok(t) => t,
        Err(e) => return json_err(StatusCode::INTERNAL_SERVER_ERROR, "CLOCK_ERROR", e),
    };
    let res = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let pack = build_demo_pack().map_err(|e| e.to_string())?;
        let diff = diff_xlsx_revisions(
            &pack.before_xlsx,
            pack.before_name,
            &pack.after_xlsx,
            pack.after_name,
            "PRJ-ARCHPDF-DEMO",
        )
        .map_err(|e| e.to_string())?;
        let ccase = seal_ccase_from_diff(
            &diff,
            "CC-ARCHPDF-DEMO-01",
            "ArchPDF 무손실 .ccase 임베딩 시연",
            "local-workbench",
            &ts,
            None,
            Vec::new(),
            Vec::new(),
        )
        .map_err(|e| e.to_string())?;
        let ccase_bytes = serde_json::to_vec(&ccase).map_err(|e| e.to_string())?;
        let pdf_bundle = export_boq_xlsx_to_pdf(&pack.before_xlsx, pack.before_name, None)
            .map_err(|e| e.to_string())?;
        let archpdf_bytes =
            embed_ccase_into_pdf(&pdf_bundle.pdf_bytes, &ccase_bytes).map_err(|e| e.to_string())?;
        let extracted_proof = extract_ccase_from_pdf(&archpdf_bytes)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "embedded proof missing after save".to_owned())?;
        Ok::<_, String>((
            format!("ArchPDF_{}", pdf_bundle.report.pdf_file_name),
            archpdf_bytes.len(),
            sha256_hex(&archpdf_bytes),
            encode_base64(&archpdf_bytes),
            extracted_proof,
        ))
    })
    .await;
    match res {
        Ok(Ok((pdf_file_name, byte_size, pdf_sha256, archpdf_b64, extracted_proof))) => {
            json_ok(&json!({
                "pdf_file_name": pdf_file_name,
                "byte_size": byte_size,
                "pdf_sha256": pdf_sha256,
                "archpdf_b64": archpdf_b64,
                "extracted_proof": extracted_proof,
            }))
        }
        Ok(Err(e)) => json_err(StatusCode::UNPROCESSABLE_ENTITY, "ARCHPDF_ERROR", &e),
        Err(e) => json_err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "WORKER_JOIN_ERROR",
            &e.to_string(),
        ),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AgentRunStartReq {
    adapter: String,
    prompt: String,
    price_mode: Option<String>,
    model: Option<String>,
    thread_id: Option<String>,
    timeout_secs: Option<u64>,
    xlsx_name: Option<String>,
    xlsx_b64: Option<String>,
    after_xlsx_name: Option<String>,
    after_xlsx_b64: Option<String>,
    #[serde(default)]
    run_compiler_gate_demo: bool,
    #[serde(default)]
    review_only: bool,
}

async fn route_agent_run_start(
    State(state): State<Arc<AppState>>,
    Json(req): Json<AgentRunStartReq>,
) -> Response {
    let Some(adapter) = ChatAgentKind::parse_wire(&req.adapter) else {
        return json_err(
            StatusCode::BAD_REQUEST,
            "INVALID_ADAPTER",
            &format!(
                "unsupported adapter '{}'; expected ARCHOS_SANDBOX_MCP, CLAUDE_CODE, CODEX_CLI, OPEN_CODE, GEMINI_CLI, or OLLAMA_LOCAL",
                req.adapter
            ),
        );
    };
    if req.review_only
        && (req.thread_id.is_some()
            || req.xlsx_name.is_some()
            || req.after_xlsx_name.is_some()
            || req.xlsx_b64.is_some()
            || req.after_xlsx_b64.is_some()
            || req.run_compiler_gate_demo
            || req.price_mode.as_deref() != Some("STRICT")
            || !matches!(
                adapter,
                ChatAgentKind::OllamaLocal | ChatAgentKind::ClaudeCode | ChatAgentKind::CodexCli
            ))
    {
        return json_err(
            StatusCode::BAD_REQUEST,
            "REVIEW_CONTEXT",
            "가림 검토에는 새 대화와 가린 질문만 사용할 수 있습니다.",
        );
    }
    let (price_mode, price_mode_label) = match req.price_mode.as_deref() {
        None => (PriceBlindMode::StrictQuantityOnly, "STRICT".to_owned()),
        Some(m) if m.eq_ignore_ascii_case("STRICT") => {
            (PriceBlindMode::StrictQuantityOnly, "STRICT".to_owned())
        }
        Some(m) if m.eq_ignore_ascii_case("SCALED") => {
            let alpha = match generate_random_alpha() {
                Ok(a) => a,
                Err(e) => return json_err(StatusCode::INTERNAL_SERVER_ERROR, "RNG_ERROR", e),
            };
            (
                PriceBlindMode::ScaledRatio {
                    alpha_decimal: alpha,
                },
                "SCALED".to_owned(),
            )
        }
        Some(m) if m.eq_ignore_ascii_case("OFF") => (PriceBlindMode::Off, "OFF".to_owned()),
        Some(bad) => {
            return json_err(
                StatusCode::BAD_REQUEST,
                "INVALID_PRICE_MODE",
                &format!("unsupported price_mode '{bad}'; expected STRICT, SCALED, or OFF"),
            );
        }
    };
    let xlsx_bytes = if let Some(b64) = req.xlsx_b64.as_deref() {
        if b64.len() > MAX_CHAT_XLSX_BYTES.div_ceil(3) * 4 + 64 {
            return json_err(
                StatusCode::BAD_REQUEST,
                "XLSX_TOO_LARGE",
                "첨부 .xlsx 파일은 16 MiB 이하만 허용됩니다.",
            );
        }
        match decode_base64(b64) {
            Ok(b) if !b.is_empty() && b.len() <= MAX_CHAT_XLSX_BYTES => Some(b),
            Ok(b) if b.is_empty() => {
                return json_err(
                    StatusCode::BAD_REQUEST,
                    "EMPTY_XLSX",
                    "xlsx_b64는 비어 있을 수 없습니다.",
                );
            }
            Ok(_) => {
                return json_err(
                    StatusCode::BAD_REQUEST,
                    "XLSX_TOO_LARGE",
                    "첨부 .xlsx 파일은 16 MiB 이하만 허용됩니다.",
                );
            }
            Err(e) => return json_err(StatusCode::BAD_REQUEST, "INVALID_XLSX_BASE64", e),
        }
    } else {
        None
    };
    let after_xlsx_bytes = if let Some(b64) = req.after_xlsx_b64.as_deref() {
        if xlsx_bytes.is_none() {
            return json_err(
                StatusCode::BAD_REQUEST,
                "AFTER_WITHOUT_BEFORE_XLSX",
                "after_xlsx_b64는 기준(before) xlsx_b64와 함께 전달해야 합니다.",
            );
        }
        if b64.len() > MAX_CHAT_XLSX_BYTES.div_ceil(3) * 4 + 64 {
            return json_err(
                StatusCode::BAD_REQUEST,
                "AFTER_XLSX_TOO_LARGE",
                "변경 .xlsx 파일은 16 MiB 이하만 허용됩니다.",
            );
        }
        match decode_base64(b64) {
            Ok(b) if !b.is_empty() && b.len() <= MAX_CHAT_XLSX_BYTES => Some(b),
            Ok(b) if b.is_empty() => {
                return json_err(
                    StatusCode::BAD_REQUEST,
                    "EMPTY_AFTER_XLSX",
                    "after_xlsx_b64는 비어 있을 수 없습니다.",
                );
            }
            Ok(_) => {
                return json_err(
                    StatusCode::BAD_REQUEST,
                    "AFTER_XLSX_TOO_LARGE",
                    "변경 .xlsx 파일은 16 MiB 이하만 허용됩니다.",
                );
            }
            Err(e) => return json_err(StatusCode::BAD_REQUEST, "INVALID_AFTER_XLSX_BASE64", e),
        }
    } else {
        None
    };
    let now_utc = match now_utc_rfc3339() {
        Ok(t) => t,
        Err(e) => return json_err(StatusCode::INTERNAL_SERVER_ERROR, "CLOCK_ERROR", e),
    };
    match state.agent_hub.start_run(StartRunInput {
        adapter,
        price_mode,
        price_mode_label,
        model: req.model,
        prompt: req.prompt,
        thread_id: req.thread_id,
        xlsx_bytes,
        xlsx_name: req.xlsx_name,
        after_xlsx_bytes,
        after_xlsx_name: req.after_xlsx_name,
        timeout_secs: req.timeout_secs,
        run_compiler_gate_demo: req.run_compiler_gate_demo,
        review_only: req.review_only,
        now_utc,
    }) {
        Ok(summary) => json_ok(&summary),
        Err((status, code, msg)) => json_err(status, code, &msg),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AgentRunEventsReq {
    run_id: String,
    #[serde(default)]
    after_seq: u64,
}

async fn route_agent_run_events(
    State(state): State<Arc<AppState>>,
    Json(req): Json<AgentRunEventsReq>,
) -> Response {
    match state
        .agent_hub
        .stream_events_response(&req.run_id, req.after_seq)
    {
        Ok(resp) => resp,
        Err((status, code, msg)) => json_err(status, code, &msg),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AgentRunCancelReq {
    run_id: String,
}

async fn route_agent_run_cancel(
    State(state): State<Arc<AppState>>,
    Json(req): Json<AgentRunCancelReq>,
) -> Response {
    match state.agent_hub.cancel_run(&req.run_id) {
        Ok(summary) => json_ok(&summary),
        Err((status, code, msg)) => json_err(status, code, &msg),
    }
}

async fn route_agent_runs_list(State(state): State<Arc<AppState>>) -> Response {
    match state.agent_hub.list_snapshot() {
        Ok(snap) => json_ok(&snap),
        Err((status, code, msg)) => json_err(status, code, &msg),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AcpAdaptersReq {
    price_mode: Option<String>,
}

async fn route_acp_adapters(
    State(state): State<Arc<AppState>>,
    Json(req): Json<AcpAdaptersReq>,
) -> Response {
    let Ok(permit) = Arc::clone(&state.pdf_convert_sem).try_acquire_owned() else {
        return json_err(
            StatusCode::TOO_MANY_REQUESTS,
            "WORKLOAD_BUSY",
            "다른 연산이 진행 중입니다. 잠시 후 다시 시도하세요.",
        );
    };
    let mode_flag = match req.price_mode.as_deref() {
        None => "strict",
        Some(m) if m.eq_ignore_ascii_case("STRICT") => "strict",
        Some(m) if m.eq_ignore_ascii_case("SCALED") => "scaled",
        Some(m) if m.eq_ignore_ascii_case("OFF") => "off",
        Some(bad) => {
            return json_err(
                StatusCode::BAD_REQUEST,
                "INVALID_PRICE_MODE",
                &format!("unsupported price_mode '{bad}'; expected STRICT, SCALED, or OFF"),
            );
        }
    }
    .to_owned();
    let res = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let mcp_bin = resolve_arch_mcp_binary();
        let arch_mcp_available = mcp_bin.is_some();
        let mcp_path_str = mcp_bin
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| "<BUILD_REQUIRED: cargo build -p arch_acp --bin arch_mcp>".to_owned());
        // PowerShell/POSIX single-quote literal prevents `$()` or backtick interpolation (COS P2-02).
        let ps_quoted_mcp = format!("'{}'", mcp_path_str.replace('\'', "''"));
        let clis = discover_local_agent_clis();
        let adapters: Vec<Value> = clis
            .into_iter()
            .map(|cli| {
                let snippet = if arch_mcp_available {
                    json!({
                        "mcpServers": {
                            "archos-construction-vault": {
                                "command": mcp_path_str,
                                "args": [
                                    "--demo",
                                    "--price-mode",
                                    mode_flag,
                                    "--audit-log",
                                    "<LOCAL_AUDIT_PATH>/audit.jsonl"
                                ],
                                "env": {
                                    "ARCHOS_TELEMETRY": "0",
                                    "DO_NOT_TRACK": "1",
                                    "NO_TELEMETRY": "1",
                                    "OTEL_SDK_DISABLED": "true"
                                }
                            }
                        }
                    })
                } else {
                    json!({
                        "_error": "TRUSTED_ARCH_MCP_BINARY_NOT_BUILT",
                        "_build_command": "cargo build -p arch_acp --bin arch_mcp"
                    })
                };
                let attach_hint = if !arch_mcp_available {
                    "먼저 `cargo build -p arch_acp --bin arch_mcp`로 신뢰된 arch_mcp 바이너리를 빌드하세요.".to_owned()
                } else {
                    match cli.adapter {
                        AgentAdapterKind::ClaudeCode => {
                            "claude --mcp-config archos_mcp.json".to_owned()
                        }
                        AgentAdapterKind::CodexCli => format!(
                            "codex mcp add archos-vault -- {ps_quoted_mcp} --demo --price-mode {mode_flag} --audit-log audit.jsonl"
                        ),
                        AgentAdapterKind::OpenCode => {
                            "opencode acp (opencode.json의 mcp 섹션에 archos_mcp.json 내용 등록)"
                                .to_owned()
                        }
                        AgentAdapterKind::GeminiCli => {
                            "gemini --experimental-acp (~/.gemini/settings.json의 mcpServers에 등록)"
                                .to_owned()
                        }
                        AgentAdapterKind::OllamaLocal => format!(
                            "ollama serve + MCP 브리지에서 {ps_quoted_mcp} --price-mode {mode_flag} 연결"
                        ),
                    }
                };
                json!({
                    "adapter": cli.adapter,
                    "display_name": cli.display_name,
                    "executable": cli.executable,
                    "installed_on_path": cli.installed_on_path,
                    "resolved_path": cli.resolved_path,
                    "reads_external_auth_files": cli.reads_external_auth_files,
                    "attach_command": attach_hint,
                    "mcp_config_snippet": snippet,
                })
            })
            .collect();
        let installed_count = adapters
            .iter()
            .filter(|a| a["installed_on_path"].as_bool() == Some(true))
            .count();
        json!({
            "arch_mcp_available": mcp_bin.is_some(),
            "arch_mcp_path": mcp_path_str,
            "price_mode": mode_flag.to_ascii_uppercase(),
            "installed_count": installed_count,
            "total_adapters": adapters.len(),
            "zero_credential_access": true,
            "adapters": adapters,
        })
    })
    .await;
    match res {
        Ok(val) => json_ok(&val),
        Err(e) => json_err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "WORKER_JOIN_ERROR",
            &e.to_string(),
        ),
    }
}

async fn route_acp_tier2_live_proof(
    State(state): State<Arc<AppState>>,
    Json(req): Json<AcpSimulateReq>,
) -> Response {
    let Ok(permit) = Arc::clone(&state.pdf_convert_sem).try_acquire_owned() else {
        return json_err(
            StatusCode::TOO_MANY_REQUESTS,
            "CONVERSION_BUSY",
            "동시 실행 한도(2건)를 초과했습니다.",
        );
    };
    let kind = match req.adapter.as_deref().unwrap_or("OPEN_CODE") {
        "CODEX_CLI" => AgentAdapterKind::CodexCli,
        "CLAUDE_CODE" => AgentAdapterKind::ClaudeCode,
        "GEMINI_CLI" => AgentAdapterKind::GeminiCli,
        "OLLAMA_LOCAL" => AgentAdapterKind::OllamaLocal,
        _ => AgentAdapterKind::OpenCode,
    };
    let price_mode = match req.price_mode.as_deref().unwrap_or("STRICT") {
        "OFF" => PriceBlindMode::Off,
        "SCALED" => match generate_random_alpha() {
            Ok(alpha) => PriceBlindMode::ScaledRatio {
                alpha_decimal: alpha,
            },
            Err(e) => return json_err(StatusCode::INTERNAL_SERVER_ERROR, "RNG_ERROR", e),
        },
        _ => PriceBlindMode::StrictQuantityOnly,
    };
    let res = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let clis = discover_local_agent_clis();
        let Some(bin) = resolve_arch_mcp_binary() else {
            return Err("arch_mcp 바이너리를 찾지 못했습니다 (`cargo build -p arch_acp --bin arch_mcp` 필요)".to_owned());
        };
        let proof = run_live_arch_mcp_stdio_proof(&bin, kind, price_mode)?;
        Ok((proof, clis))
    })
    .await;
    match res {
        Ok(Ok((proof, installed_clis))) => json_ok(&json!({
            "proof": proof,
            "installed_clis": installed_clis,
        })),
        Ok(Err(e)) => json_err(StatusCode::UNPROCESSABLE_ENTITY, "TIER2_PROOF_ERROR", &e),
        Err(e) => json_err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "WORKER_JOIN_ERROR",
            &e.to_string(),
        ),
    }
}

#[derive(Deserialize)]
struct RealitySvgIngestReq {
    use_demo: Option<bool>,
    svg_text: Option<String>,
    p1_norm_uv: Option<[f64; 2]>,
    p2_norm_uv: Option<[f64; 2]>,
    known_distance_mm: Option<f64>,
    #[serde(default)]
    normalize_cad: bool,
}

async fn route_reality_svg_ingest(
    State(state): State<Arc<AppState>>,
    Json(req): Json<RealitySvgIngestReq>,
) -> Response {
    let Ok(permit) = Arc::clone(&state.pdf_convert_sem).try_acquire_owned() else {
        return json_err(
            StatusCode::TOO_MANY_REQUESTS,
            "CONVERSION_BUSY",
            "동시 처리 한도(2건)를 초과했습니다.",
        );
    };
    let use_demo = req.use_demo.unwrap_or(req.svg_text.is_none());
    let svg_text = req.svg_text;
    let normalize_cad = req.normalize_cad;

    // COS W-03: NEVER apply demo [0.10,0.16]/[0.50,0.16]/9000mm calibration to user-uploaded SVGs!
    let calibration_params = if use_demo {
        Some((
            req.p1_norm_uv.unwrap_or([0.10, 0.16]),
            req.p2_norm_uv.unwrap_or([0.50, 0.16]),
            req.known_distance_mm.unwrap_or(9000.0),
        ))
    } else {
        match (req.p1_norm_uv, req.p2_norm_uv, req.known_distance_mm) {
            (Some(p1), Some(p2), Some(mm)) => Some((p1, p2, mm)),
            (None, None, None) => None,
            _ => {
                return json_err(
                    StatusCode::BAD_REQUEST,
                    "INCOMPLETE_CALIBRATION_PARAMS",
                    "p1_norm_uv, p2_norm_uv, and known_distance_mm must all be provided together for custom SVG calibration",
                );
            }
        }
    };

    if svg_text.as_deref().is_some_and(|s| s.len() > MAX_SVG_BYTES) {
        return json_err(
            StatusCode::PAYLOAD_TOO_LARGE,
            "SVG_TOO_LARGE",
            "SVG exceeds 8 MiB safety cap",
        );
    }

    let res = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let raw_svg = if use_demo {
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1000 620">
  <rect x="0" y="0" width="1000" height="620" fill="#0D0D0F" />
  <rect data-room-id="3F-CORRIDOR" x="100" y="100" width="400" height="360" fill="#14141A" stroke="#9A99FF" stroke-width="3" />
  <text x="140" y="150" fill="#E4E4EA" font-size="18">3F 복도</text>
  <rect data-room-id="MEETING-301" x="500" y="100" width="380" height="220" fill="#17171D" stroke="#6E6E78" stroke-width="3" />
  <text x="540" y="150" fill="#E4E4EA" font-size="18">회의실 301</text>
  <rect data-room-id="MECH-302" x="500" y="320" width="380" height="140" fill="#17171D" stroke="#6E6E78" stroke-width="3" />
  <text x="540" y="365" fill="#E4E4EA" font-size="18">기계실 302</text>
  <text x="275" y="96" fill="#F0B85C" font-size="14">WD-1</text>
  <text x="680" y="96" fill="#F0B85C" font-size="14">WD-1</text>
  <text x="505" y="260" fill="#F0B85C" font-size="14">AD-1</text>
</svg>"##
                .to_owned()
        } else {
            svg_text.unwrap_or_default()
        };
        let (parsed, cad_normalize) = if normalize_cad {
            let (cad_rep, parsed) =
                ingest_cad_blueprint_svg(&raw_svg, &CadNormalizeOptions::default())?;
            (
                parsed,
                Some(json!({
                    "format": cad_rep.format,
                    "flattened_transforms": cad_rep.flattened_transforms,
                    "flattened_curve_commands": cad_rep.flattened_curve_commands,
                    "flattened_circles": cad_rep.flattened_circles,
                    "curved_room_boundary_detected": cad_rep.curved_room_boundary_detected,
                    "warnings": cad_rep.warnings,
                })),
            )
        } else {
            (parse_and_sanitize_blueprint_svg(&raw_svg)?, None)
        };
        let calibration = match calibration_params {
            Some((p1, p2, known_mm)) => {
                Some(calibrate_scale_two_point(parsed.viewbox, p1, p2, known_mm)?)
            }
            None => None,
        };
        Ok::<_, arch_reality::RealityError>((
            parsed,
            calibration,
            sidecar_contract_catalog(),
            cad_normalize,
        ))
    })
    .await;
    match res {
        Ok(Ok((parsed, calibration, sidecar_catalog, cad_normalize))) => json_ok(&json!({
            "parsed": parsed,
            "calibration": calibration,
            "sidecar_catalog": sidecar_catalog,
            "cad_normalize": cad_normalize,
        })),
        Ok(Err(e)) => json_err(StatusCode::UNPROCESSABLE_ENTITY, e.code(), &e.to_string()),
        Err(e) => json_err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "WORKER_JOIN_ERROR",
            &e.to_string(),
        ),
    }
}

struct CancelOnDrop(Arc<AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

async fn route_reality_sidecar_status(State(state): State<Arc<AppState>>) -> Response {
    let cfg = state.sidecar.clone();
    match tokio::task::spawn_blocking(move || probe_models(cfg.as_ref())).await {
        Ok(rep) => json_ok(&rep),
        Err(_) => json_err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "TASK_JOIN",
            "worker join failed",
        ),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SidecarBlueprintReq {
    file_name: String,
    image_b64: String,
    floor: Option<String>,
    p1_norm_uv: Option<[f64; 2]>,
    p2_norm_uv: Option<[f64; 2]>,
    known_distance_mm: Option<f64>,
}

async fn route_reality_sidecar_blueprint_to_svg(
    State(state): State<Arc<AppState>>,
    Json(req): Json<SidecarBlueprintReq>,
) -> Response {
    let Some(cfg) = state.sidecar.clone() else {
        return json_err(
            StatusCode::CONFLICT,
            "SIDECAR_DISABLED",
            "로컬 비전 사이드카가 비활성화되어 있습니다. --sidecar-port <포트>로 127.0.0.1 로컬 서버를 연결하세요.",
        );
    };
    let Ok(permit) = Arc::clone(&state.sidecar_sem).try_acquire_owned() else {
        return json_err(
            StatusCode::TOO_MANY_REQUESTS,
            "SIDECAR_BUSY",
            "로컬 비전 사이드카가 이미 도면을 처리 중입니다.",
        );
    };
    let raw_bytes = match decode_base64(&req.image_b64) {
        Ok(b) => b,
        Err(e) => return json_err(StatusCode::BAD_REQUEST, "INVALID_BASE64", e),
    };
    if raw_bytes.is_empty() || raw_bytes.len() > MAX_PHOTO_BYTES {
        return json_err(
            StatusCode::BAD_REQUEST,
            "SIDECAR_IMAGE_SIZE",
            "도면 이미지는 1B~24MiB 범위여야 합니다.",
        );
    }
    let cal_params = match (req.p1_norm_uv, req.p2_norm_uv, req.known_distance_mm) {
        (Some(p1), Some(p2), Some(dist)) => Some((p1, p2, dist)),
        (None, None, None) => None,
        _ => {
            return json_err(
                StatusCode::BAD_REQUEST,
                "INCOMPLETE_CALIBRATION",
                "2점 스케일 보정은 p1_norm_uv, p2_norm_uv, known_distance_mm 세 값을 모두 제공해야 합니다.",
            );
        }
    };
    let floor_label = req.floor.unwrap_or_else(|| "1F".to_owned());
    let file_name = req.file_name;
    let cancel_flag = Arc::new(AtomicBool::new(false));
    let _cancel_guard = CancelOnDrop(Arc::clone(&cancel_flag));

    let res =
        tokio::task::spawn_blocking(move || -> Result<Value, (StatusCode, String, String)> {
            let _permit = permit;
            let canvas = prepare_sidecar_canvas_png(&raw_bytes).map_err(|e| {
                (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    e.code().to_owned(),
                    e.to_string(),
                )
            })?;
            let started = Instant::now();
            let completion =
                run_blueprint_to_svg(&cfg, &canvas.png_bytes, &cancel_flag).map_err(|e| {
                    let status = match e {
                        SidecarError::Offline(_) => StatusCode::SERVICE_UNAVAILABLE,
                        SidecarError::Timeout(_) => StatusCode::GATEWAY_TIMEOUT,
                        SidecarError::Cancelled => StatusCode::REQUEST_TIMEOUT,
                        _ => StatusCode::BAD_GATEWAY,
                    };
                    (status, e.code().to_owned(), e.to_string())
                })?;
            let elapsed_ms = started.elapsed().as_millis() as u64;
            let mut warnings = Vec::new();
            if completion.finish_reason.as_deref() == Some("length") {
                return Err((
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "SIDECAR_TRUNCATED".to_owned(),
                    "모델 출력이 max_tokens 상한에서 잘렸습니다(불완전 SVG 차단).".to_owned(),
                ));
            }
            let raw_output_sha256 = sha256_hex(completion.content.as_bytes());
            let raw_output_bytes = completion.content.len();
            let parsed = ingest_sidecar_svg_output(&completion.content).map_err(|e| {
                (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "SIDECAR_SVG_REJECTED".to_owned(),
                    e.to_string(),
                )
            })?;
            let calibration = if let Some((p1, p2, dist)) = cal_params {
                Some(
                    calibrate_scale_two_point(parsed.viewbox, p1, p2, dist).map_err(|e| {
                        (
                            StatusCode::UNPROCESSABLE_ENTITY,
                            e.code().to_owned(),
                            e.to_string(),
                        )
                    })?,
                )
            } else {
                warnings
                    .push("2점 스케일 보정 미입력: 실 면적 초안 계산을 생략했습니다.".to_owned());
                None
            };
            let (area_rows, area_draft) = if let Some(ref cal) = calibration {
                let rows = draft_room_areas(&parsed, cal).map_err(|e| {
                    (
                        StatusCode::UNPROCESSABLE_ENTITY,
                        e.code().to_owned(),
                        e.to_string(),
                    )
                })?;
                let draft_inputs: Vec<AreaRoomInput> = rows
                    .iter()
                    .map(|r| AreaRoomInput {
                        room_name: r.room_id.clone(),
                        floor: floor_label.clone(),
                        exact_area_m2: r.area_m2.clone(),
                    })
                    .collect();
                let parity = if draft_inputs.is_empty() {
                    None
                } else {
                    check_area_rounding_parity(&draft_inputs, 2, AreaRoundingMode::HalfUp).ok()
                };
                (rows, parity)
            } else {
                (Vec::new(), None)
            };
            Ok(json!({
                "input": {
                    "file_name": file_name,
                    "sha256": canvas.source_sha256,
                    "canvas_sha256": canvas.png_sha256,
                    "letterbox": canvas.transform,
                },
                "inference": {
                    "elapsed_ms": elapsed_ms,
                    "finish_reason": completion.finish_reason,
                    "completion_tokens": completion.completion_tokens,
                    "raw_output_sha256": raw_output_sha256,
                    "raw_output_bytes": raw_output_bytes,
                },
                "parsed": parsed,
                "calibration": calibration,
                "area_rows": area_rows,
                "area_draft": area_draft,
                "warnings": warnings,
            }))
        })
        .await;

    match res {
        Ok(Ok(val)) => json_ok(&val),
        Ok(Err((status, code, msg))) => json_err(status, &code, &msg),
        Err(_) => json_err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "TASK_JOIN",
            "worker join failed",
        ),
    }
}

async fn route_hyeja_safety_fee(Json(req): Json<SafetyFeeInput>) -> Response {
    match calc_safety_management_fee(&req) {
        Ok(rep) => json_ok(&rep),
        Err(e) => json_err(StatusCode::UNPROCESSABLE_ENTITY, e.code(), &e.to_string()),
    }
}

async fn route_hyeja_settlement(Json(req): Json<CompletionSettlementInput>) -> Response {
    match audit_completion_settlement(&req) {
        Ok(rep) => json_ok(&rep),
        Err(e) => json_err(StatusCode::UNPROCESSABLE_ENTITY, e.code(), &e.to_string()),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HyejaDefectReq {
    use_demo: Option<bool>,
    file_name: Option<String>,
    xlsx_b64: Option<String>,
    items: Option<Vec<BoqItemView>>,
    context: DefectClassificationContext,
}

async fn route_hyeja_defect_liability(
    State(state): State<Arc<AppState>>,
    Json(req): Json<HyejaDefectReq>,
) -> Response {
    if let Some(items) = req.items {
        return match arch_boq::classify_defect_liability(&items, &req.context) {
            Ok(rep) => json_ok(&rep),
            Err(e) => json_err(StatusCode::UNPROCESSABLE_ENTITY, e.code(), &e.to_string()),
        };
    }
    let Ok(permit) = Arc::clone(&state.pdf_convert_sem).try_acquire_owned() else {
        return json_err(
            StatusCode::TOO_MANY_REQUESTS,
            "WORKLOAD_BUSY",
            "다른 내역서/PDF 연산이 진행 중입니다. 잠시 후 다시 시도하세요.",
        );
    };
    let use_demo = req.use_demo.unwrap_or_else(|| req.xlsx_b64.is_none());
    let pre_decoded = if use_demo {
        None
    } else {
        let Some(b64) = req.xlsx_b64.as_deref() else {
            return json_err(
                StatusCode::BAD_REQUEST,
                "MISSING_FILE",
                "xlsx_b64 or items required",
            );
        };
        match decode_base64(b64) {
            Ok(b) => Some((b, req.file_name.unwrap_or_else(|| "upload.xlsx".to_owned()))),
            Err(e) => return json_err(StatusCode::BAD_REQUEST, "INVALID_BASE64", e),
        }
    };
    let ctx = req.context;
    let res = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let health = if let Some((bytes, fname)) = pre_decoded {
            inspect_xlsx_health(&bytes, &fname, None)?
        } else {
            let p = build_demo_pack()?;
            inspect_xlsx_health(&p.before_xlsx, p.before_name, None)?
        };
        classify_defect_liability_report(&health, &ctx)
    })
    .await;
    match res {
        Ok(Ok(rep)) => json_ok(&rep),
        Ok(Err(e)) => json_err(StatusCode::UNPROCESSABLE_ENTITY, e.code(), &e.to_string()),
        Err(_) => json_err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "TASK_JOIN",
            "worker join failed",
        ),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HyejaUnfairReq {
    contract_text: String,
}

async fn route_hyeja_unfair_clauses(Json(req): Json<HyejaUnfairReq>) -> Response {
    match scan_unfair_subcontract_clauses(&req.contract_text) {
        Ok(rep) => json_ok(&rep),
        Err(e) => json_err(StatusCode::UNPROCESSABLE_ENTITY, e.code(), &e.to_string()),
    }
}

async fn route_hyeja_contract_clock(Json(req): Json<ContractClockInput>) -> Response {
    match evaluate_contract_clock(&req) {
        Ok(rep) => json_ok(&rep),
        Err(e) => json_err(StatusCode::UNPROCESSABLE_ENTITY, e.code(), &e.to_string()),
    }
}

async fn route_hyeja_drawing_register(
    State(state): State<Arc<AppState>>,
    Json(req): Json<DrawingRegisterAuditInput>,
) -> Response {
    let Ok(permit) = Arc::clone(&state.pdf_convert_sem).try_acquire_owned() else {
        return json_err(
            StatusCode::TOO_MANY_REQUESTS,
            "WORKLOAD_BUSY",
            "다른 내역서/PDF 연산이 진행 중입니다. 잠시 후 다시 시도하세요.",
        );
    };
    let res = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        audit_drawing_register(&req)
    })
    .await;
    match res {
        Ok(Ok(rep)) => json_ok(&rep),
        Ok(Err(e)) => json_err(StatusCode::UNPROCESSABLE_ENTITY, e.code(), &e.to_string()),
        Err(_) => json_err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "TASK_JOIN",
            "worker join failed",
        ),
    }
}

async fn route_hyeja_opening_reconcile(
    State(state): State<Arc<AppState>>,
    Json(req): Json<OpeningScheduleInput>,
) -> Response {
    let Ok(permit) = Arc::clone(&state.pdf_convert_sem).try_acquire_owned() else {
        return json_err(
            StatusCode::TOO_MANY_REQUESTS,
            "WORKLOAD_BUSY",
            "다른 내역서/PDF 연산이 진행 중입니다. 잠시 후 다시 시도하세요.",
        );
    };
    let res = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        reconcile_opening_schedule(&req)
    })
    .await;
    match res {
        Ok(Ok(rep)) => json_ok(&rep),
        Ok(Err(e)) => json_err(StatusCode::UNPROCESSABLE_ENTITY, e.code(), &e.to_string()),
        Err(_) => json_err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "TASK_JOIN",
            "worker join failed",
        ),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EvidenceDemoReq {
    project: Option<String>,
    bundle_id: Option<String>,
    title: Option<String>,
}

async fn route_evidence_demo_bundle(
    State(state): State<Arc<AppState>>,
    Json(req): Json<EvidenceDemoReq>,
) -> Response {
    let Ok(permit) = Arc::clone(&state.pdf_convert_sem).try_acquire_owned() else {
        return json_err(
            StatusCode::TOO_MANY_REQUESTS,
            "WORKLOAD_BUSY",
            "다른 내역서/PDF/증빙 번들 연산이 진행 중입니다. 잠시 후 다시 시도하세요.",
        );
    };
    let ts = match now_utc_rfc3339() {
        Ok(t) => t,
        Err(e) => return json_err(StatusCode::INTERNAL_SERVER_ERROR, "CLOCK_ERROR", e),
    };
    let project = req.project.unwrap_or_else(|| "PRJ-2026-DEMO".to_owned());
    let bundle_id = req
        .bundle_id
        .unwrap_or_else(|| "EVID-2026-DEMO-01".to_owned());
    let title = req
        .title
        .unwrap_or_else(|| "설계변경·분쟁 제출용 RFC 6962 법적 증빙 번들 (합성 데모)".to_owned());
    if project.len() > 200 || bundle_id.len() > 120 || title.len() > 300 {
        return json_err(
            StatusCode::BAD_REQUEST,
            "INVALID_EVIDENCE_META",
            "project, bundle_id, or title exceeds length limit",
        );
    }

    let res = tokio::task::spawn_blocking(move || -> Result<Value, (StatusCode, String, String)> {
        let _permit = permit;
        let demo = build_demo_pack().map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                e.code().to_owned(),
                e.to_string(),
            )
        })?;
        let demo_svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1000 620"><rect data-room-id="3F-CORRIDOR" x="100" y="100" width="400" height="360" fill="#14141A" stroke="#9A99FF" stroke-width="3"/><text x="140" y="150">3F 복도</text></svg>"##.as_bytes();
        let plans = [NamedBytes {
            file_name: "A103_3F_Plan_DEMO.svg",
            bytes: demo_svg,
        }];
        let safety = calc_safety_management_fee(&SafetyFeeInput {
            work_type: SafetyWorkType::Building,
            material_cost_krw: "1800000000".to_owned(),
            direct_labor_cost_krw: "1200000000".to_owned(),
            owner_supplied_material_cost_krw: "900000000".to_owned(),
            health_manager_target: false,
            declared_safety_fee_krw: Some("95000000".to_owned()),
            change_order_input: None,
        })
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                e.code().to_owned(),
                e.to_string(),
            )
        })?;
        let unfair = scan_unfair_subcontract_clauses(
            "설계변경으로 발생하는 모든 추가 비용은 수급사업자가 부담하며 발주처 지시 지연에 따른 간접비는 청구할 수 없다.",
        )
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                e.code().to_owned(),
                e.to_string(),
            )
        })?;
        let rule_findings = vec![
            RuleFindingsInput {
                leaf_id: "rules/safety_fee.json".to_owned(),
                producer: "hyeja_rules::calc_safety_management_fee".to_owned(),
                file_name: "safety_fee.json".to_owned(),
                rule_ref: EvidenceRuleRef {
                    pack_id: "KR-OSHA-2025-11".to_owned(),
                    effective_date: "2025-02-12".to_owned(),
                    clause_code: "MOEL-2025-11-ART4".to_owned(),
                    verdict: "REVIEW".to_owned(),
                    note: "산업안전보건관리비 관급자재 1.2배 상한 비교 검증".to_owned(),
                },
                findings_json: serde_json::to_value(safety).map_err(|e| {
                    (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "SERIALIZE".to_owned(),
                        e.to_string(),
                    )
                })?,
            },
            RuleFindingsInput {
                leaf_id: "rules/unfair_clauses.json".to_owned(),
                producer: "hyeja_rules::scan_unfair_subcontract_clauses".to_owned(),
                file_name: "unfair_clauses.json".to_owned(),
                rule_ref: EvidenceRuleRef {
                    pack_id: "KR-SUBCONTRACT-2026".to_owned(),
                    effective_date: "2026-01-01".to_owned(),
                    clause_code: "SUBCONTRACT-ART3-4".to_owned(),
                    verdict: "WARNING".to_owned(),
                    note: "부당특약 의심 조항 패턴 스캔 (법률 자문 아님)".to_owned(),
                },
                findings_json: serde_json::to_value(unfair).map_err(|e| {
                    (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "SERIALIZE".to_owned(),
                        e.to_string(),
                    )
                })?,
            },
        ];
        let inp = ChangeOrderInputs {
            bundle_id: &bundle_id,
            case_id: "CC-EVID-DEMO-01",
            project: &project,
            title: &title,
            actor: "local-workbench",
            created_at: &ts,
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
            plan_svgs: &plans,
            contract_docx: &[],
            audit_head_json: Some(json!({
                "seq": 1,
                "entry_hash": sha256_hex(b"archos-local-demo-audit-head"),
                "entry_count": 1
            })),
            rule_findings,
        };
        let built = build_change_order_bundle(&inp).map_err(|e| {
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                e.code().to_owned(),
                e.to_string(),
            )
        })?;
        let att_views: Vec<EvidenceAttachment<'_>> = built
            .attachments
            .iter()
            .map(|(id, bytes)| EvidenceAttachment {
                leaf_id: id.as_str(),
                bytes: bytes.as_slice(),
            })
            .collect();
        let derivation_checks = reverify_derivations(&built.bundle, &att_views);
        let pdf_bundle = export_boq_xlsx_to_pdf(&demo.after_xlsx, demo.after_name, None).map_err(
            |e| {
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    e.code().to_owned(),
                    e.to_string(),
                )
            },
        )?;
        let archpdf_bytes =
            embed_evidence_into_pdf(&pdf_bundle.pdf_bytes, built.bundle_json.as_bytes()).map_err(
                |e| {
                    (
                        StatusCode::UNPROCESSABLE_ENTITY,
                        e.code().to_owned(),
                        e.to_string(),
                    )
                },
            )?;
        let archpdf_extracted =
            extract_evidence_from_pdf(&archpdf_bytes, Some(&built.bundle.bundle_digest))
                .map_err(|e| {
                    (
                        StatusCode::UNPROCESSABLE_ENTITY,
                        e.code().to_owned(),
                        e.to_string(),
                    )
                })?
                .ok_or_else(|| {
                    (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "ARCHPDF_EVIDENCE_MISSING".to_owned(),
                        "embedded evidence missing after save".to_owned(),
                    )
                })?;
        Ok(json!({
            "bundle_digest": built.bundle.bundle_digest,
            "merkle_root": built.bundle.header.merkle_root,
            "leaf_count": built.bundle.header.leaf_count,
            "verification": built.verification,
            "derivation_checks": derivation_checks,
            "bundle_json": built.bundle_json,
            "html": built.html,
            "archpdf_evidence": {
                "pdf_file_name": format!("ArchPDF_Evidence_{}", pdf_bundle.report.pdf_file_name),
                "byte_size": archpdf_bytes.len(),
                "pdf_sha256": sha256_hex(&archpdf_bytes),
                "archpdf_b64": encode_base64(&archpdf_bytes),
                "valid": archpdf_extracted.valid,
                "assurance_level": archpdf_extracted.assurance_level,
                "binding_scope": archpdf_extracted.binding_scope,
            },
        }))
    })
    .await;

    match res {
        Ok(Ok(val)) => json_ok(&val),
        Ok(Err((st, code, msg))) => json_err(st, &code, &msg),
        Err(e) => json_err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "WORKER_JOIN_ERROR",
            &e.to_string(),
        ),
    }
}

const MAX_EVIDENCE_SOURCE_LEAF_BYTES: usize = 16 * 1024 * 1024;
/// 24 MiB decoded total (~32 MiB Base64) leaves >10 MiB JSON/escape headroom under MAX_BODY_BYTES (~42.9 MiB).
const MAX_EVIDENCE_TOTAL_SOURCE_BYTES: usize = 24 * 1024 * 1024;
const MAX_EVIDENCE_SVGS: usize = 8;
const MAX_EVIDENCE_DOCX: usize = 4;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EvidenceSvgUpload {
    file_name: String,
    svg_text: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EvidenceDocxUpload {
    file_name: String,
    docx_b64: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EvidenceBuildReq {
    project: Option<String>,
    bundle_id: Option<String>,
    case_id: Option<String>,
    title: Option<String>,
    actor: Option<String>,
    before_name: String,
    before_xlsx_b64: String,
    after_name: String,
    after_xlsx_b64: String,
    #[serde(default)]
    plan_svgs: Vec<EvidenceSvgUpload>,
    #[serde(default)]
    contract_docx: Vec<EvidenceDocxUpload>,
    #[serde(default)]
    dispute_kinds: Vec<DisputeKind>,
    #[serde(default)]
    include_archpdf: Option<bool>,
}

async fn route_evidence_build(
    State(state): State<Arc<AppState>>,
    Json(req): Json<EvidenceBuildReq>,
) -> Response {
    let Ok(permit) = Arc::clone(&state.pdf_convert_sem).try_acquire_owned() else {
        return json_err(
            StatusCode::TOO_MANY_REQUESTS,
            "WORKLOAD_BUSY",
            "다른 내역서/PDF/증빙 번들 연산이 진행 중입니다. 잠시 후 다시 시도하세요.",
        );
    };
    let ts = match now_utc_rfc3339() {
        Ok(t) => t,
        Err(e) => return json_err(StatusCode::INTERNAL_SERVER_ERROR, "CLOCK_ERROR", e),
    };
    let project = req.project.unwrap_or_else(|| "PRJ-2026".to_owned());
    let bundle_id = req.bundle_id.unwrap_or_else(|| "EVID-2026-01".to_owned());
    let case_id = req.case_id.unwrap_or_else(|| "CC-2026-01".to_owned());
    let title = req
        .title
        .unwrap_or_else(|| "설계변경·분쟁 제출용 RFC 6962 법적 증빙 번들".to_owned());
    let actor = req.actor.unwrap_or_else(|| "local-workbench".to_owned());
    if project.trim().is_empty()
        || project.len() > 200
        || bundle_id.trim().is_empty()
        || bundle_id.len() > 120
        || case_id.trim().is_empty()
        || case_id.len() > 120
        || title.trim().is_empty()
        || title.len() > 300
        || actor.trim().is_empty()
        || actor.len() > 120
        || req.before_name.trim().is_empty()
        || req.before_name.len() > 256
        || req.after_name.trim().is_empty()
        || req.after_name.len() > 256
    {
        return json_err(
            StatusCode::BAD_REQUEST,
            "INVALID_EVIDENCE_META",
            "metadata or file name is empty or exceeds length limit",
        );
    }
    if req.plan_svgs.len() > MAX_EVIDENCE_SVGS || req.contract_docx.len() > MAX_EVIDENCE_DOCX {
        return json_err(
            StatusCode::BAD_REQUEST,
            "TOO_MANY_ATTACHMENTS",
            "plan_svgs (max 8) or contract_docx (max 4) exceeds attachment limit",
        );
    }
    let before_bytes = match decode_base64(&req.before_xlsx_b64) {
        Ok(b) if !b.is_empty() && b.len() <= MAX_EVIDENCE_SOURCE_LEAF_BYTES => b,
        Ok(_) => {
            return json_err(
                StatusCode::PAYLOAD_TOO_LARGE,
                "EVIDENCE_FILE_SIZE_INVALID",
                "before_xlsx must be 1B..=16MiB",
            );
        }
        Err(e) => return json_err(StatusCode::BAD_REQUEST, "INVALID_BASE64", e),
    };
    let after_bytes = match decode_base64(&req.after_xlsx_b64) {
        Ok(b) if !b.is_empty() && b.len() <= MAX_EVIDENCE_SOURCE_LEAF_BYTES => b,
        Ok(_) => {
            return json_err(
                StatusCode::PAYLOAD_TOO_LARGE,
                "EVIDENCE_FILE_SIZE_INVALID",
                "after_xlsx must be 1B..=16MiB",
            );
        }
        Err(e) => return json_err(StatusCode::BAD_REQUEST, "INVALID_BASE64", e),
    };
    let mut total_bytes = before_bytes.len().saturating_add(after_bytes.len());
    let mut decoded_svgs: Vec<(String, Vec<u8>)> = Vec::with_capacity(req.plan_svgs.len());
    for svg in req.plan_svgs {
        if svg.file_name.trim().is_empty() || svg.file_name.len() > 256 {
            return json_err(
                StatusCode::BAD_REQUEST,
                "INVALID_EVIDENCE_META",
                "plan_svgs file_name is empty or exceeds 256 bytes",
            );
        }
        if svg.svg_text.is_empty() || svg.svg_text.len() > MAX_SVG_BYTES {
            return json_err(
                StatusCode::PAYLOAD_TOO_LARGE,
                "EVIDENCE_FILE_SIZE_INVALID",
                "plan SVG must be 1B..=8MiB",
            );
        }
        total_bytes = total_bytes.saturating_add(svg.svg_text.len());
        decoded_svgs.push((svg.file_name, svg.svg_text.into_bytes()));
    }
    let mut decoded_docx: Vec<(String, Vec<u8>)> = Vec::with_capacity(req.contract_docx.len());
    for doc in req.contract_docx {
        if doc.file_name.trim().is_empty() || doc.file_name.len() > 256 {
            return json_err(
                StatusCode::BAD_REQUEST,
                "INVALID_EVIDENCE_META",
                "contract_docx file_name is empty or exceeds 256 bytes",
            );
        }
        let bytes = match decode_base64(&doc.docx_b64) {
            Ok(b) if !b.is_empty() && b.len() <= MAX_EVIDENCE_SOURCE_LEAF_BYTES => b,
            Ok(_) => {
                return json_err(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "EVIDENCE_FILE_SIZE_INVALID",
                    "contract_docx must be 1B..=16MiB",
                );
            }
            Err(e) => return json_err(StatusCode::BAD_REQUEST, "INVALID_BASE64", e),
        };
        total_bytes = total_bytes.saturating_add(bytes.len());
        decoded_docx.push((doc.file_name, bytes));
    }
    if total_bytes > MAX_EVIDENCE_TOTAL_SOURCE_BYTES {
        return json_err(
            StatusCode::PAYLOAD_TOO_LARGE,
            "EVIDENCE_TOTAL_TOO_LARGE",
            "combined evidence source files exceed 24 MiB decoded limit (within 42.9 MiB JSON transport cap)",
        );
    }

    let before_name = req.before_name;
    let after_name = req.after_name;
    let dispute_kinds = if req.dispute_kinds.is_empty() {
        vec![DisputeKind::DesignChange]
    } else {
        req.dispute_kinds
    };
    let include_archpdf = req.include_archpdf.unwrap_or(true);

    let res = tokio::task::spawn_blocking(move || -> Result<Value, (StatusCode, String, String)> {
        let _permit = permit;
        let plan_views: Vec<NamedBytes<'_>> = decoded_svgs
            .iter()
            .map(|(name, bytes)| NamedBytes {
                file_name: name.as_str(),
                bytes: bytes.as_slice(),
            })
            .collect();
        let docx_views: Vec<NamedBytes<'_>> = decoded_docx
            .iter()
            .map(|(name, bytes)| NamedBytes {
                file_name: name.as_str(),
                bytes: bytes.as_slice(),
            })
            .collect();
        let inp = ChangeOrderInputs {
            bundle_id: &bundle_id,
            case_id: &case_id,
            project: &project,
            title: &title,
            actor: &actor,
            created_at: &ts,
            parents: Vec::new(),
            previous_case_digest: None,
            dispute_kinds,
            before_boq: NamedBytes {
                file_name: &before_name,
                bytes: &before_bytes,
            },
            after_boq: NamedBytes {
                file_name: &after_name,
                bytes: &after_bytes,
            },
            plan_svgs: &plan_views,
            contract_docx: &docx_views,
            audit_head_json: None,
            rule_findings: Vec::new(),
        };
        let built = build_change_order_bundle(&inp).map_err(|e| {
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                e.code().to_owned(),
                e.to_string(),
            )
        })?;
        let att_views: Vec<EvidenceAttachment<'_>> = built
            .attachments
            .iter()
            .map(|(id, bytes)| EvidenceAttachment {
                leaf_id: id.as_str(),
                bytes: bytes.as_slice(),
            })
            .collect();
        let derivation_checks = reverify_derivations(&built.bundle, &att_views);

        let archpdf_evidence = if include_archpdf {
            let pdf_bundle = export_boq_xlsx_to_pdf(&after_bytes, &after_name, None).map_err(
                |e| {
                    (
                        StatusCode::UNPROCESSABLE_ENTITY,
                        e.code().to_owned(),
                        e.to_string(),
                    )
                },
            )?;
            let archpdf_bytes =
                embed_evidence_into_pdf(&pdf_bundle.pdf_bytes, built.bundle_json.as_bytes())
                    .map_err(|e| {
                        (
                            StatusCode::UNPROCESSABLE_ENTITY,
                            e.code().to_owned(),
                            e.to_string(),
                        )
                    })?;
            let archpdf_extracted =
                extract_evidence_from_pdf(&archpdf_bytes, Some(&built.bundle.bundle_digest))
                    .map_err(|e| {
                        (
                            StatusCode::UNPROCESSABLE_ENTITY,
                            e.code().to_owned(),
                            e.to_string(),
                        )
                    })?
                    .ok_or_else(|| {
                        (
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "ARCHPDF_EVIDENCE_MISSING".to_owned(),
                            "embedded evidence missing after save".to_owned(),
                        )
                    })?;
            Some(json!({
                "pdf_file_name": format!("ArchPDF_Evidence_{}", pdf_bundle.report.pdf_file_name),
                "byte_size": archpdf_bytes.len(),
                "pdf_sha256": sha256_hex(&archpdf_bytes),
                "archpdf_b64": encode_base64(&archpdf_bytes),
                "valid": archpdf_extracted.valid,
                "assurance_level": archpdf_extracted.assurance_level,
                "binding_scope": archpdf_extracted.binding_scope,
            }))
        } else {
            None
        };

        Ok(json!({
            "bundle_digest": built.bundle.bundle_digest,
            "merkle_root": built.bundle.header.merkle_root,
            "leaf_count": built.bundle.header.leaf_count,
            "verification": built.verification,
            "derivation_checks": derivation_checks,
            "bundle_json": built.bundle_json,
            "html": built.html,
            "archpdf_evidence": archpdf_evidence,
        }))
    })
    .await;

    match res {
        Ok(Ok(val)) => json_ok(&val),
        Ok(Err((st, code, msg))) => json_err(st, &code, &msg),
        Err(e) => json_err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "WORKER_JOIN_ERROR",
            &e.to_string(),
        ),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EvidenceVerifyReq {
    bundle_json: String,
    expected_bundle_digest: Option<String>,
}

async fn route_evidence_verify(
    State(state): State<Arc<AppState>>,
    Json(req): Json<EvidenceVerifyReq>,
) -> Response {
    let Ok(permit) = Arc::clone(&state.pdf_convert_sem).try_acquire_owned() else {
        return json_err(
            StatusCode::TOO_MANY_REQUESTS,
            "WORKLOAD_BUSY",
            "다른 내역서/PDF/증빙 번들 연산이 진행 중입니다. 잠시 후 다시 시도하세요.",
        );
    };
    if req.bundle_json.len() > MAX_SVG_BYTES {
        return json_err(
            StatusCode::PAYLOAD_TOO_LARGE,
            "EVIDENCE_BUNDLE_TOO_LARGE",
            "bundle_json exceeds 8 MiB safety cap",
        );
    }
    let res = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let opts = EvidenceVerifyOptions {
            expected_bundle_digest: req.expected_bundle_digest.as_deref(),
            known_parent_digests: &[],
        };
        verify_evidence_bundle(req.bundle_json.as_bytes(), &[], &opts)
    })
    .await;
    match res {
        Ok(rep) => json_ok(&rep),
        Err(e) => json_err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "WORKER_JOIN_ERROR",
            &e.to_string(),
        ),
    }
}

#[cfg(test)]
fn build_router_with_state(port: u16, session_token: String) -> Router {
    build_router_with_sidecar(port, session_token, None).0
}

fn build_router_with_sidecar(
    port: u16,
    session_token: String,
    sidecar: Option<SidecarConfig>,
) -> (Router, Arc<AgentRunHub>) {
    let index_html = INDEX_HTML_TEMPLATE.replace(SESSION_PLACEHOLDER, &session_token);
    let agent_hub = Arc::new(AgentRunHub::new());
    let state = Arc::new(AppState {
        port,
        session_token,
        index_html,
        verified_diff_digests: Mutex::new(VecDeque::new()),
        pdf_convert_sem: Arc::new(tokio::sync::Semaphore::new(MAX_CONCURRENT_PDF_JOBS)),
        sidecar,
        sidecar_sem: Arc::new(tokio::sync::Semaphore::new(1)),
        agent_hub: Arc::clone(&agent_hub),
    });
    let router = Router::new()
        .route("/", get(route_index))
        .route("/favicon.ico", get(route_favicon_ico))
        .route("/assets/icon.svg", get(route_icon_svg))
        .route("/assets/app.css", get(route_css))
        .route("/assets/app.js", get(route_js))
        .route("/assets/review/{*path}", get(review_asset))
        .route("/live", get(route_live))
        .route("/api/v1/health", post(route_health))
        .route("/api/v1/demo/health", post(route_demo_health))
        .route("/api/v1/health/anonymize", post(route_health_anonymize))
        .route(
            "/api/v1/rollup",
            post(route_rollup).layer(DefaultBodyLimit::max(MAX_ROLLUP_BODY_BYTES)),
        )
        .route("/api/v1/demo/rollup", post(route_demo_rollup))
        .route("/api/v1/diff", post(route_diff))
        .route("/api/v1/demo/diff", post(route_demo_diff))
        .route("/api/v1/diff/export.xlsx", post(route_diff_export_xlsx))
        .route("/api/v1/ccase/seal", post(route_ccase_seal))
        .route("/api/v1/ccase/verify", post(route_ccase_verify))
        .route("/api/v1/quotes/level", post(route_quotes_level))
        .route("/api/v1/demo/quotes", post(route_demo_quotes))
        .route("/api/v1/firewall/simulate", post(route_firewall_simulate))
        .route("/api/v1/pdf/to-excel", post(route_pdf_to_excel))
        .route("/api/v1/excel/to-pdf", post(route_excel_to_pdf))
        .route("/api/v1/pdf/demo-roundtrip", post(route_pdf_demo_roundtrip))
        .route("/api/v1/pdf/archpdf-demo", post(route_archpdf_demo))
        .route("/api/v1/acp/simulate", post(route_acp_simulate))
        .route("/api/v1/acp/adapters", post(route_acp_adapters))
        .route(
            "/api/v1/acp/tier2-live-proof",
            post(route_acp_tier2_live_proof),
        )
        .route("/api/v1/agent/runs/start", post(route_agent_run_start))
        .route("/api/v1/agent/runs/events", post(route_agent_run_events))
        .route("/api/v1/agent/runs/cancel", post(route_agent_run_cancel))
        .route("/api/v1/agent/runs/list", post(route_agent_runs_list))
        .route("/api/v1/reality/commit", post(route_reality_commit))
        .route("/api/v1/reality/open", post(route_reality_open))
        .route("/api/v1/reality/svg-ingest", post(route_reality_svg_ingest))
        .route(
            "/api/v1/reality/sidecar/status",
            post(route_reality_sidecar_status),
        )
        .route(
            "/api/v1/reality/sidecar/blueprint-to-svg",
            post(route_reality_sidecar_blueprint_to_svg),
        )
        .route("/api/v1/hyeja/safety-fee", post(route_hyeja_safety_fee))
        .route("/api/v1/hyeja/settlement", post(route_hyeja_settlement))
        .route(
            "/api/v1/hyeja/defect-liability",
            post(route_hyeja_defect_liability),
        )
        .route(
            "/api/v1/hyeja/unfair-clauses",
            post(route_hyeja_unfair_clauses),
        )
        .route(
            "/api/v1/hyeja/contract-clock",
            post(route_hyeja_contract_clock),
        )
        .route(
            "/api/v1/hyeja/drawing-register",
            post(route_hyeja_drawing_register),
        )
        .route(
            "/api/v1/hyeja/opening-reconcile",
            post(route_hyeja_opening_reconcile),
        )
        .route(
            "/api/v1/evidence/demo-bundle",
            post(route_evidence_demo_bundle),
        )
        .route("/api/v1/evidence/build", post(route_evidence_build))
        .route("/api/v1/evidence/verify", post(route_evidence_verify))
        .route("/api/v1/wave15/xray", post(route_wave15_xray))
        .route("/api/v1/wave15/docx-tables", post(route_wave15_docx_tables))
        .route(
            "/api/v1/wave15/seumter-area",
            post(route_wave15_seumter_area),
        )
        .route("/api/v1/wave15/phased-demo", post(route_wave15_phased_demo))
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .layer(middleware::from_fn_with_state(
            Arc::clone(&state),
            loopback_security_guard,
        ))
        .with_state(state);
    (router, agent_hub)
}

/// Reads `--port N` / `--port=N` from the CLI args. First occurrence wins; 8770 when absent.
fn parse_port(args: &[String]) -> Result<u16, String> {
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        let raw = if arg == "--port" {
            i += 1;
            args.get(i).map_or("", String::as_str)
        } else if let Some(rest) = arg.strip_prefix("--port=") {
            rest
        } else {
            i += 1;
            continue;
        };
        // `--port 0` stays valid: the OS then picks a free loopback port.
        return raw
            .parse::<u16>()
            .map_err(|_| format!("invalid --port '{raw}' (expected 0-65535)"));
    }
    Ok(8770)
}

fn parse_sidecar_config(own_port: u16) -> Result<Option<SidecarConfig>, String> {
    let args: Vec<String> = std::env::args().collect();
    let mut sidecar_port: Option<u16> = None;
    let mut timeout_secs: u64 = 180;
    for pair in args.windows(2) {
        if pair[0] == "--sidecar-port" {
            let p: u16 = pair[1]
                .parse()
                .map_err(|_| format!("invalid --sidecar-port '{}'", pair[1]))?;
            sidecar_port = Some(validate_sidecar_port(p, own_port).map_err(|e| e.to_string())?);
        } else if pair[0] == "--sidecar-timeout-secs" {
            let t: u64 = pair[1]
                .parse()
                .map_err(|_| format!("invalid --sidecar-timeout-secs '{}'", pair[1]))?;
            timeout_secs = t.clamp(10, 600);
        }
    }
    Ok(sidecar_port.map(|port| SidecarConfig {
        port,
        total_timeout: Duration::from_secs(timeout_secs),
        model_id: UNLIMITED_SVG_MODEL_ID.to_owned(),
    }))
}

/// An occupied port must name the port and how to change it; the raw OS bind error does not.
fn bind_error(addr: SocketAddr, cause: &std::io::Error) -> std::io::Error {
    std::io::Error::new(
        cause.kind(),
        format!("cannot listen on http://{addr}: {cause} (choose another port with --port N)"),
    )
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let port = parse_port(&args).map_err(std::io::Error::other)?;
    let session_token = generate_session_token()?;
    // Strictly loopback 127.0.0.1 only — never expose on 0.0.0.0.
    let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port);
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .map_err(|e| bind_error(addr, &e))?;
    let local = listener.local_addr()?;
    let sidecar = parse_sidecar_config(local.port()).map_err(std::io::Error::other)?;
    let sidecar_note = match &sidecar {
        Some(cfg) => format!("127.0.0.1:{} (loopback-pinned)", cfg.port),
        None => "DISABLED (--sidecar-port not set)".to_owned(),
    };
    let (router, agent_hub) = build_router_with_sidecar(local.port(), session_token, sidecar);
    println!("ArchOS Wave 1-3 Local Workbench: http://{local}/");
    // Double-clicking the Windows build opens the bound loopback address. CLI
    // calls with arguments stay headless for scripts and integration tests.
    #[cfg(windows)]
    if std::env::args_os().len() == 1
        && let Some(root) = std::env::var_os("SystemRoot")
    {
        let explorer = std::path::PathBuf::from(root).join("explorer.exe");
        let url = format!("http://{local}/");
        tokio::spawn(async move {
            let mut command = tokio::process::Command::new(explorer);
            command.arg(&url).kill_on_drop(true);
            let timeout = std::time::Duration::from_secs(15);
            if !matches!(
                tokio::time::timeout(timeout, command.status()).await,
                Ok(Ok(status)) if status.success()
            ) {
                eprintln!("Open {url} in a browser.");
            }
        });
    }
    println!(
        "Security: loopback-only | Host+Origin+Session guarded | zero-telemetry | sidecar={sidecar_note}"
    );
    let hub_shutdown = Arc::clone(&agent_hub);
    axum::serve(listener, router)
        .with_graceful_shutdown(async move {
            let _ = tokio::signal::ctrl_c().await;
            hub_shutdown.shutdown();
        })
        .await?;
    agent_hub.shutdown();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use arch_schema::is_valid_rfc3339;
    use axum::body::Body;
    use http_body_util::BodyExt as _;
    use tower::ServiceExt as _;

    #[test]
    fn port_argument_is_parsed_or_rejected_before_startup() {
        fn argv(args: &[&str]) -> Vec<String> {
            args.iter().map(|a| (*a).to_owned()).collect()
        }
        let accepted: &[(&[&str], u16)] = &[
            (&[], 8770),
            (&["--port", "8790"], 8790),
            (&["--port=8790"], 8790),
            (&["--port", "0"], 0),
            (&["--port=0"], 0),
            (&["--sidecar-port", "8791", "--port", "8790"], 8790),
            (&["--port=8790", "--sidecar-timeout-secs", "60"], 8790),
            // Duplicate flags keep the first value, as before.
            (&["--port", "8790", "--port", "8791"], 8790),
            (&["--port=8790", "--port=8791"], 8790),
        ];
        for (args, expected) in accepted {
            assert_eq!(parse_port(&argv(args)), Ok(*expected), "{args:?}");
        }
        let rejected: &[(&[&str], &str)] = &[
            (&["--port"], ""),
            (&["--port="], ""),
            (&["--port", "abc"], "abc"),
            (&["--port=abc"], "abc"),
            (&["--port", "99999"], "99999"),
            (&["--port", "-1"], "-1"),
            // A missing value must not swallow the next flag and leave the port silently default.
            (&["--port", "--sidecar-port", "8791"], "--sidecar-port"),
        ];
        for (args, raw) in rejected {
            assert_eq!(
                parse_port(&argv(args)),
                Err(format!("invalid --port '{raw}' (expected 0-65535)")),
                "{args:?}"
            );
        }
    }

    #[test]
    fn occupied_port_error_names_the_port_and_the_flag() {
        let occupied = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 8770);
        let cause = std::io::Error::new(
            std::io::ErrorKind::AddrInUse,
            "Only one usage of each socket address is normally permitted",
        );
        let message = bind_error(occupied, &cause).to_string();
        assert!(message.contains("8770"), "{message}");
        assert!(message.contains("--port"), "{message}");
    }

    #[test]
    fn base64_decoder_enforces_strict_rfc4648_padding() -> Result<(), Box<dyn std::error::Error>> {
        assert_eq!(decode_base64("SGVsbG8=")?, b"Hello");
        assert_eq!(decode_base64("YWJjZA==")?, b"abcd");
        assert_eq!(decode_base64("AA==")?, b"\x00");
        assert_eq!(decode_base64("AAA=")?, b"\x00\x00");
        assert_eq!(decode_base64("")?, b"");
        // C-04 counterexamples: must ALL be rejected!
        assert!(decode_base64("abc").is_err());
        assert!(decode_base64("!!!!").is_err());
        assert!(decode_base64("AA=A").is_err());
        assert!(decode_base64("AA=!").is_err());
        assert!(decode_base64("AA==AAAA").is_err());
        assert!(decode_base64("AB==").is_err());
        assert!(decode_base64("AAB=").is_err());
        Ok(())
    }

    #[test]
    fn utc_rfc3339_clock_formats_epoch_leap_and_now() -> Result<(), Box<dyn std::error::Error>> {
        assert_eq!(format_unix_secs_rfc3339(0), "1970-01-01T00:00:00Z");
        // 2024-02-29T23:59:59Z = 1_709_251_199
        assert_eq!(
            format_unix_secs_rfc3339(1_709_251_199),
            "2024-02-29T23:59:59Z"
        );
        let now = now_utc_rfc3339()?;
        assert!(is_valid_rfc3339(&now), "invalid RFC-3339 clock: {now}");
        Ok(())
    }

    #[test]
    fn random_alpha_never_equals_one_and_stays_in_bounds() -> Result<(), Box<dyn std::error::Error>>
    {
        for _ in 0..64 {
            let a = generate_random_alpha()?;
            assert_ne!(a, "1.00");
            let v: f64 = a.parse()?;
            assert!((0.37..=2.83).contains(&v), "out of range alpha: {a}");
        }
        Ok(())
    }

    #[test]
    fn embedded_assets_have_zero_external_cdn_links() -> Result<(), Box<dyn std::error::Error>> {
        let css = std::str::from_utf8(APP_CSS)?;
        let js = std::str::from_utf8(APP_JS)?;
        assert!(INDEX_HTML_TEMPLATE.contains(SESSION_PLACEHOLDER));
        for (name, body) in [
            ("index.html", INDEX_HTML_TEMPLATE),
            ("app.css", css),
            ("app.js", js),
        ] {
            assert!(
                !body.contains("http://") && !body.contains("https://"),
                "Zero-egress violation: external URL found in {name}"
            );
        }
        // COS P0 3-4 regression guard: browser client MUST NEVER POST #k= keys to /api/v1/reality/open!
        assert!(
            !js.contains("/api/v1/reality/open"),
            "Zero-Knowledge violation: app.js must never fall back to sending #k= to server"
        );
        Ok(())
    }

    #[tokio::test]
    async fn c01_loopback_guard_blocks_bad_host_origin_and_missing_session()
    -> Result<(), Box<dyn std::error::Error>> {
        let tok = "a".repeat(64);
        let app = build_router_with_state(8770, tok.clone());

        // 1. DNS rebinding host rejected with 403
        let bad_host = Request::builder()
            .method("GET")
            .uri("/live")
            .header(header::HOST, "evil.attacker.example:8770")
            .body(Body::empty())?;
        let resp = app.clone().oneshot(bad_host).await?;
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);

        // 2. Cross-origin POST rejected with 403 even with valid Host + token
        let bad_origin = Request::builder()
            .method("POST")
            .uri("/api/v1/demo/health")
            .header(header::HOST, "127.0.0.1:8770")
            .header(header::ORIGIN, "https://evil.example")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from("{}"))?;
        let resp = app.clone().oneshot(bad_origin).await?;
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);

        // 3. POST without X-ArchOS-Session rejected with 403
        let no_token = Request::builder()
            .method("POST")
            .uri("/api/v1/demo/health")
            .header(header::HOST, "127.0.0.1:8770")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from("{}"))?;
        let resp = app.clone().oneshot(no_token).await?;
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);

        // 4. Valid loopback Host + same-origin + session token succeeds (200)
        let ok_req = Request::builder()
            .method("POST")
            .uri("/api/v1/demo/health")
            .header(header::HOST, "127.0.0.1:8770")
            .header(header::ORIGIN, "http://127.0.0.1:8770")
            .header("sec-fetch-site", "same-origin")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from("{}"))?;
        let resp = app.clone().oneshot(ok_req).await?;
        assert_eq!(resp.status(), StatusCode::OK);

        // 5. Index HTML injects session token and strips placeholder
        let idx_req = Request::builder()
            .method("GET")
            .uri("/")
            .header(header::HOST, "127.0.0.1:8770")
            .body(Body::empty())?;
        let resp = app.oneshot(idx_req).await?;
        assert_eq!(resp.status(), StatusCode::OK);
        let body = resp.into_body().collect().await?.to_bytes();
        let html = std::str::from_utf8(&body)?;
        assert!(html.contains(&tok));
        assert!(!html.contains(SESSION_PLACEHOLDER));
        Ok(())
    }

    #[tokio::test]
    async fn c02_export_and_seal_reject_forged_diff_with_422()
    -> Result<(), Box<dyn std::error::Error>> {
        let tok = "b".repeat(64);
        let app = build_router_with_state(8770, tok.clone());

        // Obtain a valid demo diff first
        let diff_req = Request::builder()
            .method("POST")
            .uri("/api/v1/demo/diff")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"project":"PRJ-FORGE"}"#))?;
        let resp = app.clone().oneshot(diff_req).await?;
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = resp.into_body().collect().await?.to_bytes();
        let mut diff: BoqDiffReport = serde_json::from_slice(&bytes)?;

        // Forge summary delta_total without updating rows!
        diff.summary.delta_total = "999999999".to_owned();

        let export_req = Request::builder()
            .method("POST")
            .uri("/api/v1/diff/export.xlsx")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&diff)?))?;
        let resp = app.clone().oneshot(export_req).await?;
        assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);

        let seal_payload = json!({
            "diff": diff,
            "case_id": "CC-FORGE-01",
            "title": "위조 테스트",
            "actor": "tester"
        });
        let seal_req = Request::builder()
            .method("POST")
            .uri("/api/v1/ccase/seal")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&seal_payload)?))?;
        let resp = app.clone().oneshot(seal_req).await?;
        assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);

        // Even a mathematically self-consistent diff NOT computed by this session MUST be rejected (422)
        let mut synthetic: BoqDiffReport = serde_json::from_slice(&bytes)?;
        synthetic.project = "PRJ-FABRICATED-CLIENT".to_owned();
        let unverified_export = Request::builder()
            .method("POST")
            .uri("/api/v1/diff/export.xlsx")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&synthetic)?))?;
        let resp = app.clone().oneshot(unverified_export).await?;
        assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);

        // Original server-computed diff succeeds (200)
        let legit_export = Request::builder()
            .method("POST")
            .uri("/api/v1/diff/export.xlsx")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(bytes))?;
        let resp = app.oneshot(legit_export).await?;
        assert_eq!(resp.status(), StatusCode::OK);
        Ok(())
    }

    #[test]
    fn base64_encoder_roundtrips_all_byte_lengths() -> Result<(), Box<dyn std::error::Error>> {
        let all_bytes: Vec<u8> = (0u8..=255u8).collect();
        for sample in [
            &[][..],
            &b"A"[..],
            &b"AB"[..],
            &b"ABC"[..],
            &b"Hello, ArchOS!"[..],
            &all_bytes[..],
        ] {
            let enc = encode_base64(sample);
            let dec = decode_base64(&enc)?;
            assert_eq!(dec, sample);
        }
        Ok(())
    }

    #[tokio::test]
    async fn pdf_roundtrip_and_scan_guard_work_behind_session_guard()
    -> Result<(), Box<dyn std::error::Error>> {
        let tok = "c".repeat(64);
        let app = build_router_with_state(8770, tok.clone());

        // 1. Missing session token must be blocked (403)
        let unauth = Request::builder()
            .method("POST")
            .uri("/api/v1/pdf/demo-roundtrip")
            .header(header::HOST, "127.0.0.1:8770")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from("{}"))?;
        let resp = app.clone().oneshot(unauth).await?;
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);

        // 2. Authenticated 1-click Korean BOQ Excel->PDF->Excel round-trip returns both binaries
        let ok_req = Request::builder()
            .method("POST")
            .uri("/api/v1/pdf/demo-roundtrip")
            .header(header::HOST, "127.0.0.1:8770")
            .header(header::ORIGIN, "http://127.0.0.1:8770")
            .header("sec-fetch-site", "same-origin")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from("{}"))?;
        let resp = app.clone().oneshot(ok_req).await?;
        assert_eq!(resp.status(), StatusCode::OK);
        let body = resp.into_body().collect().await?.to_bytes();
        let val: Value = serde_json::from_slice(&body)?;
        let pdf_b64 = val["pdf_b64"].as_str().ok_or("missing pdf_b64")?;
        let xlsx_b64 = val["xlsx_b64"].as_str().ok_or("missing xlsx_b64")?;
        assert!(decode_base64(pdf_b64)?.starts_with(b"%PDF-"));
        assert!(decode_base64(xlsx_b64)?.starts_with(b"PK"));
        if val["pdf_report"]["korean_font_embedded"].as_bool() == Some(true) {
            // Demo BOQ intentionally contains arithmetic errors -> honest CONVERTED_BOQ_WITH_ERRORS (COS 2-8)
            assert_eq!(
                val["extract_report"]["status"].as_str(),
                Some("CONVERTED_BOQ_WITH_ERRORS")
            );
            assert_eq!(
                val["extract_report"]["health_check"]["summary"]["recomputed_total"].as_str(),
                Some("25820000")
            );
        }

        // 3. Scanned image-only PDF fails closed over HTTP without fabricating xlsx_b64
        let blank_pdf = b"%PDF-1.4\n\
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n\
2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n\
3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] >> endobj\n\
xref\n0 4\n0000000000 65535 f \n0000000009 00000 n \n0000000058 00000 n \n0000000115 00000 n \n\
trailer << /Size 4 /Root 1 0 R >>\nstartxref\n187\n%%EOF\n";
        let scan_payload = json!({
            "file_name": "site_scan.pdf",
            "pdf_b64": encode_base64(blank_pdf),
        });
        let scan_req = Request::builder()
            .method("POST")
            .uri("/api/v1/pdf/to-excel")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&scan_payload)?))?;
        let resp = app.oneshot(scan_req).await?;
        assert_eq!(resp.status(), StatusCode::OK);
        let body = resp.into_body().collect().await?.to_bytes();
        let val: Value = serde_json::from_slice(&body)?;
        assert_eq!(val["report"]["status"].as_str(), Some("SCANNED_IMAGE_ONLY"));
        assert!(val["xlsx_b64"].is_null());
        Ok(())
    }

    #[tokio::test]
    async fn wave2_acp_and_reality_routes_enforce_session_and_e2ee_tamper_guard()
    -> Result<(), Box<dyn std::error::Error>> {
        let tok = "d".repeat(64);
        let app = build_router_with_state(8770, tok.clone());

        // 1. Unauthenticated requests blocked (403)
        for uri in ["/api/v1/acp/simulate", "/api/v1/reality/commit"] {
            let unauth = Request::builder()
                .method("POST")
                .uri(uri)
                .header(header::HOST, "127.0.0.1:8770")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from("{}"))?;
            let resp = app.clone().oneshot(unauth).await?;
            assert_eq!(resp.status(), StatusCode::FORBIDDEN);
        }

        // 2. Authenticated ACP simulation proves G5 zero blast radius + exact local recomputation
        let acp_req = Request::builder()
            .method("POST")
            .uri("/api/v1/acp/simulate")
            .header(header::HOST, "127.0.0.1:8770")
            .header(header::ORIGIN, "http://127.0.0.1:8770")
            .header("sec-fetch-site", "same-origin")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                r#"{"adapter":"OPEN_CODE","price_mode":"STRICT"}"#,
            ))?;
        let resp = app.clone().oneshot(acp_req).await?;
        assert_eq!(resp.status(), StatusCode::OK);
        let body = resp.into_body().collect().await?.to_bytes();
        let val: Value = serde_json::from_slice(&body)?;
        assert_eq!(
            val["simulation"]["blast_radius_vault_writes"].as_u64(),
            Some(0)
        );
        assert_eq!(val["simulation"]["blocked_attacks"].as_u64(), Some(3));
        assert_eq!(val["simulation"]["audit_chain_valid"].as_bool(), Some(true));
        assert_eq!(
            val["simulation"]["staged_proposals_local_human_only"][0]["local_exact_delta_krw"]
                .as_str(),
            Some("660000")
        );

        // 3. Authenticated Reality Commit strips EXIF, remaps Rev A->B, seals .ccase & E2EE
        let rc_req = Request::builder()
            .method("POST")
            .uri("/api/v1/reality/commit")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                r#"{"use_demo":true,"norm_u":0.45,"norm_v":0.50,"memo":"현장 핀 테스트"}"#,
            ))?;
        let resp = app.clone().oneshot(rc_req).await?;
        assert_eq!(resp.status(), StatusCode::OK);
        let body = resp.into_body().collect().await?.to_bytes();
        let rc: Value = serde_json::from_slice(&body)?;
        assert_eq!(
            rc["stripped_photo"]["remaining_metadata_chunks"].as_u64(),
            Some(0)
        );
        assert_eq!(rc["ccase_valid"].as_bool(), Some(true));
        assert_eq!(
            rc["rev_b_remap"]["remapped_pin"]["remap_state"].as_str(),
            Some("REMAPPED_AUTO")
        );

        // 4. E2EE open succeeds with valid `#k=` and fails closed (422) with wrong key
        let open_ok = Request::builder()
            .method("POST")
            .uri("/api/v1/reality/open")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&json!({
                "envelope": rc["sealed_share"]["envelope"],
                "fragment_key": rc["sealed_share"]["share_url_fragment"]
            }))?))?;
        let resp = app.clone().oneshot(open_ok).await?;
        assert_eq!(resp.status(), StatusCode::OK);

        let open_bad = Request::builder()
            .method("POST")
            .uri("/api/v1/reality/open")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&json!({
                "envelope": rc["sealed_share"]["envelope"],
                "fragment_key": "#k=AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
            }))?))?;
        let resp = app.oneshot(open_bad).await?;
        assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
        Ok(())
    }

    #[tokio::test]
    async fn tracks_1_2_3_http_contracts_enforce_session_xss_archpdf_and_tier2_proof()
    -> Result<(), Box<dyn std::error::Error>> {
        let tok = "e".repeat(64);
        let app = build_router_with_state(8770, tok.clone());

        // 1. Seumter 0.01㎡ area parity catches drift
        let seumter_req = Request::builder()
            .method("POST")
            .uri("/api/v1/wave15/seumter-area")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"use_demo":true}"#))?;
        let resp = app.clone().oneshot(seumter_req).await?;
        assert_eq!(resp.status(), StatusCode::OK);
        let val: Value = serde_json::from_slice(&resp.into_body().collect().await?.to_bytes())?;
        assert_eq!(val["is_exact_parity"].as_bool(), Some(false));

        // 2. Phased BOQ conservation catches over-allocation & orphan item
        let phase_req = Request::builder()
            .method("POST")
            .uri("/api/v1/wave15/phased-demo")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from("{}"))?;
        let resp = app.clone().oneshot(phase_req).await?;
        assert_eq!(resp.status(), StatusCode::OK);
        let val: Value = serde_json::from_slice(&resp.into_body().collect().await?.to_bytes())?;
        assert_eq!(val["conserved_ok"].as_bool(), Some(false));
        assert_eq!(val["over_allocated_count"].as_u64(), Some(1));
        assert_eq!(val["orphan_item_count"].as_u64(), Some(1));

        // 3. ArchPDF embeds and losslessly extracts .ccase v1 proof
        let archpdf_req = Request::builder()
            .method("POST")
            .uri("/api/v1/pdf/archpdf-demo")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from("{}"))?;
        let resp = app.clone().oneshot(archpdf_req).await?;
        assert_eq!(resp.status(), StatusCode::OK);
        let val: Value = serde_json::from_slice(&resp.into_body().collect().await?.to_bytes())?;
        assert_eq!(val["extracted_proof"]["valid"].as_bool(), Some(true));

        // 4. SVG ingest blocks XSS <script> (422) and accepts clean Korean floorplan SVG (200)
        let bad_svg_req = Request::builder()
            .method("POST")
            .uri("/api/v1/reality/svg-ingest")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                r#"{"use_demo":false,"svg_text":"<svg><script>alert(1)</script></svg>"}"#,
            ))?;
        let resp = app.clone().oneshot(bad_svg_req).await?;
        assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);

        let ok_svg_req = Request::builder()
            .method("POST")
            .uri("/api/v1/reality/svg-ingest")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"use_demo":true,"known_distance_mm":9000}"#))?;
        let resp = app.clone().oneshot(ok_svg_req).await?;
        assert_eq!(resp.status(), StatusCode::OK);
        let val: Value = serde_json::from_slice(&resp.into_body().collect().await?.to_bytes())?;
        assert_eq!(val["parsed"]["rooms"].as_array().map(Vec::len), Some(3));
        assert_eq!(
            val["parsed"]["opening_tag_counts"]["WD-1"].as_u64(),
            Some(2)
        );
        assert!(val["calibration"].is_object());

        // 5. COS W-02: unknown rounding mode rejected with HTTP 400 (never silently HALF_UP!)
        let bad_mode_req = Request::builder()
            .method("POST")
            .uri("/api/v1/wave15/seumter-area")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"use_demo":true,"mode":"TRUNCATE_DWON"}"#))?;
        let resp = app.clone().oneshot(bad_mode_req).await?;
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);

        // 6. COS W-03: custom uploaded SVG without calibration params returns calibration=null (no fake 9000mm!)
        let user_svg_req = Request::builder()
            .method("POST")
            .uri("/api/v1/reality/svg-ingest")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&json!({
                "use_demo": false,
                "svg_text": "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 1000 600\"><rect x=\"100\" y=\"100\" width=\"400\" height=\"300\" stroke=\"#000\" fill=\"none\"/><text x=\"150\" y=\"150\">실A</text></svg>"
            }))?))?;
        let resp = app.clone().oneshot(user_svg_req).await?;
        assert_eq!(resp.status(), StatusCode::OK);
        let val: Value = serde_json::from_slice(&resp.into_body().collect().await?.to_bytes())?;
        assert!(val["calibration"].is_null());

        // Partial calibration params on custom SVG rejected with HTTP 400
        let partial_cal_req = Request::builder()
            .method("POST")
            .uri("/api/v1/reality/svg-ingest")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&json!({
                "use_demo": false,
                "svg_text": "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 1000 600\"><rect x=\"100\" y=\"100\" width=\"400\" height=\"300\" stroke=\"#000\" fill=\"none\"/></svg>",
                "known_distance_mm": 9000.0
            }))?))?;
        let resp = app.oneshot(partial_cal_req).await?;
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
        Ok(())
    }

    #[tokio::test]
    async fn wave3_csp_on_404_firewall_nondemo_sidecar_stub_and_hyeja_apis()
    -> Result<(), Box<dyn std::error::Error>> {
        use std::io::{Read as _, Write as _};
        use std::net::TcpListener;

        let tok = "deadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeef".to_owned();
        let app_disabled = build_router_with_state(8770, tok.clone());

        // 1. 404 responses carry CSP + nosniff headers (af98 P2).
        let not_found_req = Request::builder()
            .method("GET")
            .uri("/api/v1/does-not-exist")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .body(Body::empty())?;
        let resp404 = app_disabled.clone().oneshot(not_found_req).await?;
        assert_eq!(resp404.status(), StatusCode::NOT_FOUND);
        assert!(
            resp404
                .headers()
                .contains_key(header::CONTENT_SECURITY_POLICY)
        );
        assert_eq!(
            resp404
                .headers()
                .get(header::X_CONTENT_TYPE_OPTIONS)
                .and_then(|v| v.to_str().ok()),
            Some("nosniff")
        );

        // 2. /api/v1/firewall/simulate with real xlsx_b64 and omitted use_demo uses uploaded file, NOT demo!
        let pack = build_demo_pack()?;
        let real_b64 = encode_base64(&pack.after_xlsx);
        let fw_req = Request::builder()
            .method("POST")
            .uri("/api/v1/firewall/simulate")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&json!({
                "file_name": "real_after_boq.xlsx",
                "xlsx_b64": real_b64,
                "price_mode": "STRICT",
                "quarantine_free_text": true,
                "custom_firms": []
            }))?))?;
        let fw_resp = app_disabled.clone().oneshot(fw_req).await?;
        assert_eq!(fw_resp.status(), StatusCode::OK);
        let fw_val: Value =
            serde_json::from_slice(&fw_resp.into_body().collect().await?.to_bytes())?;
        assert_eq!(
            fw_val["raw_preview"]["file_name"].as_str(),
            Some("real_after_boq.xlsx")
        );

        // 3. Disabled sidecar reports DISABLED on status and 409 on blueprint-to-svg.
        let st_req = Request::builder()
            .method("POST")
            .uri("/api/v1/reality/sidecar/status")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from("{}"))?;
        let st_resp = app_disabled.clone().oneshot(st_req).await?;
        assert_eq!(st_resp.status(), StatusCode::OK);
        let st_val: Value =
            serde_json::from_slice(&st_resp.into_body().collect().await?.to_bytes())?;
        assert_eq!(st_val["state"].as_str(), Some("DISABLED"));

        // Unknown field `endpoint_url` rejected fail-closed (deny_unknown_fields -> 422).
        let evil_req = Request::builder()
            .method("POST")
            .uri("/api/v1/reality/sidecar/blueprint-to-svg")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                r#"{"file_name":"p.png","image_b64":"","endpoint_url":"http://169.254.169.254/"}"#,
            ))?;
        let evil_resp = app_disabled.clone().oneshot(evil_req).await?;
        assert_eq!(evil_resp.status(), StatusCode::UNPROCESSABLE_ENTITY);

        // 4. Live loopback 127.0.0.1:0 stub sidecar E2E (valid SVG + 2-point area draft).
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let stub_port = listener.local_addr()?.port();
        let valid_svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1000 600"><path data-room-id="LIVING" d="M 100 100 H 500 V 400 H 100 Z" stroke="#000" fill="none"/><text x="200" y="250">거실</text></svg>"##;
        let stub_body = serde_json::to_vec(&json!({
            "choices": [{
                "message": {"content": valid_svg},
                "finish_reason": "stop"
            }],
            "usage": {"completion_tokens": 42}
        }))?;
        let stub_resp = {
            let mut v = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
                stub_body.len()
            )
            .into_bytes();
            v.extend_from_slice(&stub_body);
            v
        };
        std::thread::spawn(move || {
            if let Ok((mut sock, _)) = listener.accept() {
                let _ = sock.set_read_timeout(Some(Duration::from_secs(5)));
                let mut req_buf = Vec::new();
                let mut tmp = [0u8; 8192];
                let mut target_len: Option<usize> = None;
                while let Ok(n) = sock.read(&mut tmp) {
                    if n == 0 {
                        break;
                    }
                    req_buf.extend_from_slice(&tmp[..n]);
                    if target_len.is_none()
                        && let Some(pos) = req_buf.windows(4).position(|w| w == b"\r\n\r\n")
                    {
                        let head = String::from_utf8_lossy(&req_buf[..pos]);
                        let cl = head
                            .lines()
                            .find_map(|l| {
                                let (k, v) = l.split_once(':')?;
                                k.trim()
                                    .eq_ignore_ascii_case("content-length")
                                    .then(|| v.trim().parse::<usize>().ok())
                                    .flatten()
                            })
                            .unwrap_or(0);
                        target_len = Some(pos + 4 + cl);
                    }
                    if let Some(need) = target_len
                        && req_buf.len() >= need
                    {
                        break;
                    }
                }
                let _ = sock.write_all(&stub_resp);
                let _ = sock.flush();
                let _ = sock.shutdown(std::net::Shutdown::Write);
            }
        });

        let (app_sidecar, _hub_sidecar) = build_router_with_sidecar(
            8770,
            tok.clone(),
            Some(SidecarConfig {
                port: stub_port,
                total_timeout: Duration::from_secs(10),
                model_id: UNLIMITED_SVG_MODEL_ID.to_owned(),
            }),
        );
        // Valid clean PNG bytes directly from arch_reality demo bundle (zero extra crate in arch_web)
        let demo_reality = build_demo_reality_commit(0.46, 0.48, "1F", "2026-12-01T12:00:00Z")?;
        let sc_req = Request::builder()
            .method("POST")
            .uri("/api/v1/reality/sidecar/blueprint-to-svg")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&json!({
                "file_name": "plan_1f.png",
                "image_b64": demo_reality.stripped_photo.clean_png_b64,
                "floor": "1F",
                "p1_norm_uv": [0.1, 0.2],
                "p2_norm_uv": [0.5, 0.2],
                "known_distance_mm": 8000.0
            }))?))?;
        let sc_resp = app_sidecar.oneshot(sc_req).await?;
        assert_eq!(sc_resp.status(), StatusCode::OK);
        let sc_val: Value =
            serde_json::from_slice(&sc_resp.into_body().collect().await?.to_bytes())?;
        assert_eq!(sc_val["parsed"]["rooms"].as_array().map(Vec::len), Some(1));
        assert_eq!(sc_val["area_rows"][0]["room_id"].as_str(), Some("LIVING"));
        assert_eq!(sc_val["area_rows"][0]["area_m2"].as_str(), Some("48.0000"));

        // 5. All 5 Hyeja endpoints smoke-verified via HTTP!
        let safety_req = Request::builder()
            .method("POST")
            .uri("/api/v1/hyeja/safety-fee")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&json!({
                "work_type": "BUILDING",
                "material_cost_krw": "300000000",
                "direct_labor_cost_krw": "200000000",
                "owner_supplied_material_cost_krw": "400000000",
                "health_manager_target": false,
                "declared_safety_fee_krw": "15000000",
                "change_order_input": null
            }))?))?;
        let safety_resp = app_disabled.clone().oneshot(safety_req).await?;
        assert_eq!(safety_resp.status(), StatusCode::OK);

        let settle_req = Request::builder()
            .method("POST")
            .uri("/api/v1/hyeja/settlement")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&json!({
                "lines": [{
                    "item": "HEALTH_INSURANCE",
                    "contract_budget_krw": "5000000",
                    "receipt_amount_krw": "4400000",
                    "receipt_includes_vat": true
                }],
                "unsettled_advance_deduction_krw": null
            }))?))?;
        let settle_resp = app_disabled.clone().oneshot(settle_req).await?;
        assert_eq!(settle_resp.status(), StatusCode::OK);

        let defect_req = Request::builder()
            .method("POST")
            .uri("/api/v1/hyeja/defect-liability")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&json!({
                "use_demo": true,
                "context": {"structure_scale": "LARGE_PUBLIC_BUILDING"}
            }))?))?;
        let defect_resp = app_disabled.clone().oneshot(defect_req).await?;
        assert_eq!(defect_resp.status(), StatusCode::OK);

        let unfair_req = Request::builder()
            .method("POST")
            .uri("/api/v1/hyeja/unfair-clauses")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&json!({
                "contract_text": "제12조 민원처리 비용은 수급사업자가 전액 부담하며 간접비 청구권을 포기한다."
            }))?))?;
        let unfair_resp = app_disabled.clone().oneshot(unfair_req).await?;
        assert_eq!(unfair_resp.status(), StatusCode::OK);
        let unfair_val: Value =
            serde_json::from_slice(&unfair_resp.into_body().collect().await?.to_bytes())?;
        assert!(unfair_val["finding_count"].as_u64().unwrap_or(0) >= 1);

        let clock_req = Request::builder()
            .method("POST")
            .uri("/api/v1/hyeja/contract-clock")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&json!({
                "jurisdiction": "METRO_LOCAL",
                "contract_date": "2026-01-01",
                "as_of_date": "2026-05-01",
                "adjustment_request_date": "2026-04-15",
                "supplement_days": 5,
                "initial_contract_amount_krw": "3000000000",
                "cumulative_increase_krw": "350000000",
                "bid_rate_pct": "84.50"
            }))?))?;
        let clock_resp = app_disabled.oneshot(clock_req).await?;
        assert_eq!(clock_resp.status(), StatusCode::OK);
        let clock_val: Value =
            serde_json::from_slice(&clock_resp.into_body().collect().await?.to_bytes())?;
        assert_eq!(clock_val["esc_window_open_as_of"].as_bool(), Some(true));
        assert_eq!(
            clock_val["pre_contract_review"]["required"].as_bool(),
            Some(true)
        );
        assert_eq!(
            clock_val["low_bid_deliberation"]["required"].as_bool(),
            Some(true)
        );

        // 6. RFC 6962 Legal Evidence Bundle demo-bundle + verify (valid anchor & 1-char tamper rejection)
        let app_evid = build_router_with_state(8770, tok.clone());
        let evid_req = Request::builder()
            .method("POST")
            .uri("/api/v1/evidence/demo-bundle")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&json!({
                "project": "PRJ-EVID-TEST"
            }))?))?;
        let evid_resp = app_evid.clone().oneshot(evid_req).await?;
        assert_eq!(evid_resp.status(), StatusCode::OK);
        let evid_val: Value =
            serde_json::from_slice(&evid_resp.into_body().collect().await?.to_bytes())?;
        assert_eq!(evid_val["verification"]["valid"].as_bool(), Some(true));
        let bundle_json = evid_val["bundle_json"]
            .as_str()
            .ok_or("missing bundle_json")?;
        let bundle_digest = evid_val["bundle_digest"]
            .as_str()
            .ok_or("missing bundle_digest")?;
        let html_doc = evid_val["html"].as_str().ok_or("missing html")?;
        assert!(html_doc.contains("<!doctype html>"));
        assert!(!html_doc.contains("<script"));
        assert_eq!(evid_val["archpdf_evidence"]["valid"].as_bool(), Some(true));
        assert_eq!(
            evid_val["archpdf_evidence"]["assurance_level"].as_str(),
            Some("ANCHOR_MATCHED")
        );

        let verify_ok_req = Request::builder()
            .method("POST")
            .uri("/api/v1/evidence/verify")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&json!({
                "bundle_json": bundle_json,
                "expected_bundle_digest": bundle_digest
            }))?))?;
        let verify_ok_resp = app_evid.clone().oneshot(verify_ok_req).await?;
        assert_eq!(verify_ok_resp.status(), StatusCode::OK);
        let verify_ok_val: Value =
            serde_json::from_slice(&verify_ok_resp.into_body().collect().await?.to_bytes())?;
        assert_eq!(verify_ok_val["valid"].as_bool(), Some(true));
        assert_eq!(
            verify_ok_val["assurance_level"].as_str(),
            Some("ANCHOR_MATCHED")
        );

        let tampered_json = bundle_json.replacen("PRJ-EVID-TEST", "PRJ-EVID-HACK", 1);
        let verify_bad_req = Request::builder()
            .method("POST")
            .uri("/api/v1/evidence/verify")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&json!({
                "bundle_json": tampered_json,
                "expected_bundle_digest": bundle_digest
            }))?))?;
        let verify_bad_resp = app_evid.clone().oneshot(verify_bad_req).await?;
        assert_eq!(verify_bad_resp.status(), StatusCode::OK);
        let verify_bad_val: Value =
            serde_json::from_slice(&verify_bad_resp.into_body().collect().await?.to_bytes())?;
        assert_eq!(verify_bad_val["valid"].as_bool(), Some(false));

        // 7. Wave 4B Hyeja #6 (drawing-register) & #8 (opening-reconcile) HTTP contracts
        let draw_req = Request::builder()
            .method("POST")
            .uri("/api/v1/hyeja/drawing-register")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&json!({
                "register_rows": [
                    {"sheet_no": "A-101", "title": "1F 평면도", "revision": "Rev.2", "issue_date": "2026-11-15"},
                    {"sheet_no": "A-102", "title": "2F 평면도", "revision": "Rev.1", "issue_date": "2026-11-15"}
                ],
                "files": [
                    {"file_name": "A-101_1F_Rev.1.pdf"}
                ],
                "title_blocks": [
                    {"sheet_no": "A-101", "title": "1F 평면도", "revision": "Rev.2", "issue_date": "2026-11-15"}
                ]
            }))?))?;
        let draw_resp = app_evid.clone().oneshot(draw_req).await?;
        assert_eq!(draw_resp.status(), StatusCode::OK);
        let draw_val: Value =
            serde_json::from_slice(&draw_resp.into_body().collect().await?.to_bytes())?;
        assert_eq!(draw_val["all_consistent"].as_bool(), Some(false));
        assert!(draw_val["error_count"].as_u64().unwrap_or(0) >= 2);

        let open_req = Request::builder()
            .method("POST")
            .uri("/api/v1/hyeja/opening-reconcile")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&json!({
                "drawing_opening_counts": {"WD-1": 4, "AD-1": 2},
                "boq_items": [{
                    "row": 2,
                    "line_key": "L2",
                    "path": ["창호공사"],
                    "name": "목재문 설치",
                    "spec": "WD-1 900x2100",
                    "unit": "EA",
                    "quantity": "3",
                    "material_price": null,
                    "labor_price": null,
                    "expense_price": null,
                    "total_unit_price": "150000",
                    "declared_total": "450000",
                    "recomputed_total": "450000",
                    "mismatch_delta": "0",
                    "price_basis": "TOTAL_UNIT_PRICE",
                    "flags": [],
                    "note": ""
                }]
            }))?))?;
        let open_resp = app_evid.clone().oneshot(open_req).await?;
        assert_eq!(open_resp.status(), StatusCode::OK);
        let open_val: Value =
            serde_json::from_slice(&open_resp.into_body().collect().await?.to_bytes())?;
        assert_eq!(open_val["shortage_count"].as_u64(), Some(1));
        assert_eq!(open_val["missing_in_boq_count"].as_u64(), Some(1));

        // 8. Real-file POST /api/v1/evidence/build + SELF_HASH_ONLY vs ANCHOR_MATCHED check
        let demo = build_demo_pack()?;
        let build_req = Request::builder()
            .method("POST")
            .uri("/api/v1/evidence/build")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&json!({
                "project": "PRJ-REAL-BUILD",
                "bundle_id": "EVID-REAL-01",
                "case_id": "CC-REAL-01",
                "title": "실제 파일 기반 설계변경 증빙 번들",
                "actor": "site-engineer",
                "before_name": demo.before_name,
                "before_xlsx_b64": encode_base64(&demo.before_xlsx),
                "after_name": demo.after_name,
                "after_xlsx_b64": encode_base64(&demo.after_xlsx),
                "plan_svgs": [{
                    "file_name": "A-101_1F.svg",
                    "svg_text": r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1000 600"><rect data-room-id="R1" x="100" y="100" width="300" height="200"/><text x="150" y="150">WD-1</text></svg>"##
                }],
                "include_archpdf": true
            }))?))?;
        let build_resp = app_evid.clone().oneshot(build_req).await?;
        assert_eq!(build_resp.status(), StatusCode::OK);
        let build_val: Value =
            serde_json::from_slice(&build_resp.into_body().collect().await?.to_bytes())?;
        assert_eq!(build_val["verification"]["valid"].as_bool(), Some(true));
        assert_eq!(build_val["archpdf_evidence"]["valid"].as_bool(), Some(true));
        let checks = build_val["derivation_checks"]
            .as_array()
            .ok_or("missing derivation_checks")?;
        assert!(!checks.is_empty());
        assert!(checks.iter().all(|c| c["matches"].as_bool() == Some(true)));

        // Verify without expected_bundle_digest yields SELF_HASH_ONLY (Fable P2-11 contract)
        let self_verify_req = Request::builder()
            .method("POST")
            .uri("/api/v1/evidence/verify")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&json!({
                "bundle_json": build_val["bundle_json"]
            }))?))?;
        let self_verify_resp = app_evid.clone().oneshot(self_verify_req).await?;
        assert_eq!(self_verify_resp.status(), StatusCode::OK);
        let self_verify_val: Value =
            serde_json::from_slice(&self_verify_resp.into_body().collect().await?.to_bytes())?;
        assert_eq!(self_verify_val["valid"].as_bool(), Some(true));
        assert_eq!(
            self_verify_val["assurance_level"].as_str(),
            Some("SELF_HASH_ONLY")
        );

        // 9. Multi-agent hub discovery route POST /api/v1/acp/adapters
        let adapters_req = Request::builder()
            .method("POST")
            .uri("/api/v1/acp/adapters")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"price_mode":"SCALED"}"#))?;
        let adapters_resp = app_evid.clone().oneshot(adapters_req).await?;
        assert_eq!(adapters_resp.status(), StatusCode::OK);
        let adapters_val: Value =
            serde_json::from_slice(&adapters_resp.into_body().collect().await?.to_bytes())?;
        assert_eq!(adapters_val["total_adapters"].as_u64(), Some(5));
        assert_eq!(adapters_val["price_mode"].as_str(), Some("SCALED"));
        assert_eq!(adapters_val["zero_credential_access"].as_bool(), Some(true));
        // COS P2-01: unknown price_mode rejected fail-closed with 400
        let bad_mode_req = Request::builder()
            .method("POST")
            .uri("/api/v1/acp/adapters")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"price_mode":"INVALID"}"#))?;
        let bad_mode_resp = app_evid.oneshot(bad_mode_req).await?;
        assert_eq!(bad_mode_resp.status(), StatusCode::BAD_REQUEST);
        Ok(())
    }

    #[tokio::test]
    async fn agent_chat_runner_sse_security_and_replay_contract()
    -> Result<(), Box<dyn std::error::Error>> {
        let tok = "test-session-agent-runner-0123456789".to_owned();
        let (app, hub) = build_router_with_sidecar(8770, tok.clone(), None);

        // 1. Missing session header MUST be blocked with 403
        let unauth_req = Request::builder()
            .method("POST")
            .uri("/api/v1/agent/runs/start")
            .header(header::HOST, "127.0.0.1:8770")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                r#"{"adapter":"ARCHOS_SANDBOX_MCP","prompt":"검산해줘"}"#,
            ))?;
        assert_eq!(
            app.clone().oneshot(unauth_req).await?.status(),
            StatusCode::FORBIDDEN
        );

        // 2. Invalid adapter / model flag injection / bad price_mode / cloud OFF / unverified adapters MUST fail closed
        for (bad_body, expected_status) in [
            (
                r#"{"adapter":"OLLAMA_LOCAL","review_only":true,"prompt":"검토","price_mode":"STRICT","xlsx_b64":"YQ=="}"#,
                StatusCode::BAD_REQUEST,
            ),
            (
                r#"{"adapter":"OLLAMA_LOCAL","review_only":true,"prompt":"검토","price_mode":"STRICT","thread_id":"old"}"#,
                StatusCode::BAD_REQUEST,
            ),
            (
                r#"{"adapter":"OLLAMA_LOCAL","review_only":true,"prompt":"검토","price_mode":"OFF"}"#,
                StatusCode::BAD_REQUEST,
            ),
            (
                r#"{"adapter":"EVIL_AGENT","prompt":"hi"}"#,
                StatusCode::BAD_REQUEST,
            ),
            (
                r#"{"adapter":"ARCHOS_SANDBOX_MCP","prompt":"hi","price_mode":"BOGUS"}"#,
                StatusCode::BAD_REQUEST,
            ),
            (
                r#"{"adapter":"ARCHOS_SANDBOX_MCP","prompt":"hi","model":"--dangerously-skip-permissions"}"#,
                StatusCode::BAD_REQUEST,
            ),
            (
                r#"{"adapter":"ARCHOS_SANDBOX_MCP","prompt":"   "}"#,
                StatusCode::BAD_REQUEST,
            ),
            // COS SEC-03: cloud external CLI + OFF mode MUST be rejected with 400
            (
                r#"{"adapter":"CLAUDE_CODE","prompt":"hi","price_mode":"OFF"}"#,
                StatusCode::BAD_REQUEST,
            ),
            (
                r#"{"adapter":"CODEX_CLI","prompt":"hi","price_mode":"OFF"}"#,
                StatusCode::BAD_REQUEST,
            ),
            // COS SEC-01: unverified tool-isolation adapters MUST be blocked fail-closed with 403
            (
                r#"{"adapter":"OPEN_CODE","prompt":"hi","price_mode":"STRICT"}"#,
                StatusCode::FORBIDDEN,
            ),
            (
                r#"{"adapter":"GEMINI_CLI","prompt":"hi","price_mode":"STRICT"}"#,
                StatusCode::FORBIDDEN,
            ),
        ] {
            let bad_req = Request::builder()
                .method("POST")
                .uri("/api/v1/agent/runs/start")
                .header(header::HOST, "127.0.0.1:8770")
                .header(SESSION_HEADER, tok.as_str())
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(bad_body))?;
            assert_eq!(
                app.clone().oneshot(bad_req).await?.status(),
                expected_status,
                "unexpected status for {bad_body}"
            );
        }

        // 3. Real end-to-end ARCHOS_SANDBOX_MCP with explicit run_compiler_gate_demo=true
        let start_req = Request::builder()
            .method("POST")
            .uri("/api/v1/agent/runs/start")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&json!({
                "adapter": "ARCHOS_SANDBOX_MCP",
                "price_mode": "STRICT",
                "run_compiler_gate_demo": true,
                "prompt": "내역서 오류 요약하고 변경 제안 컴파일러 게이트 검증해줘"
            }))?))?;
        let start_resp = app.clone().oneshot(start_req).await?;
        assert_eq!(start_resp.status(), StatusCode::OK);
        let start_val: Value =
            serde_json::from_slice(&start_resp.into_body().collect().await?.to_bytes())?;
        let run_id = start_val["run_id"]
            .as_str()
            .ok_or("missing run_id")?
            .to_owned();
        let thread_id = start_val["thread_id"]
            .as_str()
            .ok_or("missing thread_id")?
            .to_owned();

        // Stream full SSE transcript
        let ev_req = Request::builder()
            .method("POST")
            .uri("/api/v1/agent/runs/events")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&json!({
                "run_id": run_id,
                "after_seq": 0
            }))?))?;
        let ev_resp = app.clone().oneshot(ev_req).await?;
        assert_eq!(ev_resp.status(), StatusCode::OK);
        let ctype = ev_resp
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        assert!(ctype.starts_with("text/event-stream"));
        let sse_text = String::from_utf8(ev_resp.into_body().collect().await?.to_bytes().to_vec())?;
        assert!(sse_text.contains("event: run.started"));
        assert!(sse_text.contains("event: tool.call"));
        assert!(sse_text.contains("event: assistant.delta"));
        assert!(sse_text.contains("event: audit.summary"));
        assert!(sse_text.contains("\"audit_status\":\"VERIFIED\""));
        assert!(sse_text.contains("\"audit_chain_valid\":true"));
        assert!(sse_text.contains("\"strict_price_leak_count\":0"));
        assert!(sse_text.contains("event: run.completed"));
        assert!(!sse_text.contains("25820000"));

        // COS TEST-01: Mid-stream cursor replay (after_seq = 2) returns exact contiguous seq >= 3
        let mid_req = Request::builder()
            .method("POST")
            .uri("/api/v1/agent/runs/events")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&json!({
                "run_id": run_id,
                "after_seq": 2
            }))?))?;
        let mid_resp = app.clone().oneshot(mid_req).await?;
        assert_eq!(mid_resp.status(), StatusCode::OK);
        let mid_text =
            String::from_utf8(mid_resp.into_body().collect().await?.to_bytes().to_vec())?;
        let seqs: Vec<u64> = mid_text
            .lines()
            .filter_map(|l| l.strip_prefix("id: "))
            .filter_map(|s| s.parse::<u64>().ok())
            .collect();
        assert!(
            seqs.len() >= 3,
            "expected >=3 replayed events, got {seqs:?}"
        );
        assert_eq!(seqs[0], 3);
        for w in seqs.windows(2) {
            assert_eq!(w[1], w[0] + 1, "non-contiguous replay seqs: {seqs:?}");
        }
        assert!(mid_text.contains("event: run.completed"));

        // Idempotent cancel on already-completed run returns 200 with already_terminal=true
        let cancel_req = Request::builder()
            .method("POST")
            .uri("/api/v1/agent/runs/cancel")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(
                &json!({ "run_id": run_id }),
            )?))?;
        let cancel_resp = app.clone().oneshot(cancel_req).await?;
        assert_eq!(cancel_resp.status(), StatusCode::OK);
        let cancel_val: Value =
            serde_json::from_slice(&cancel_resp.into_body().collect().await?.to_bytes())?;
        assert_eq!(cancel_val["already_terminal"].as_bool(), Some(true));
        assert_eq!(cancel_val["state"].as_str(), Some("COMPLETED"));

        // COS UI-02: List endpoint reflects persisted per-turn metadata (adapter, price_mode, run_id)
        let list_req = Request::builder()
            .method("POST")
            .uri("/api/v1/agent/runs/list")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from("{}"))?;
        let list_resp = app.clone().oneshot(list_req).await?;
        assert_eq!(list_resp.status(), StatusCode::OK);
        let list_val: Value =
            serde_json::from_slice(&list_resp.into_body().collect().await?.to_bytes())?;
        let threads = list_val["threads"].as_array().ok_or("missing threads")?;
        assert_eq!(threads.len(), 1);
        assert_eq!(threads[0]["thread_id"].as_str(), Some(thread_id.as_str()));
        let turns = threads[0]["turns"].as_array().ok_or("missing turns")?;
        assert_eq!(turns.len(), 2);
        assert_eq!(turns[0]["role"].as_str(), Some("user"));
        assert_eq!(turns[0]["price_mode"].as_str(), Some("STRICT"));
        assert_eq!(turns[1]["role"].as_str(), Some("assistant"));
        assert_eq!(turns[1]["price_mode"].as_str(), Some("STRICT"));
        assert_eq!(turns[1]["run_id"].as_str(), Some(run_id.as_str()));

        // COS VSM-03 + TEST-01: Ring-buffer eviction (>2000 events) MUST return 410 CURSOR_EXPIRED
        let ring_start = hub
            .start_run(StartRunInput {
                adapter: ChatAgentKind::ArchosSandboxMcp,
                price_mode: PriceBlindMode::StrictQuantityOnly,
                price_mode_label: "STRICT".to_owned(),
                model: None,
                prompt: "링버퍼 커서 만료 테스트".to_owned(),
                thread_id: None,
                xlsx_bytes: None,
                xlsx_name: None,
                after_xlsx_bytes: None,
                after_xlsx_name: None,
                timeout_secs: Some(30),
                run_compiler_gate_demo: false,
                review_only: false,
                now_utc: "2026-12-02T04:30:00Z".to_owned(),
            })
            .map_err(|(_, c, m)| format!("{c}: {m}"))?;
        hub.inject_synthetic_events_for_test(&ring_start.run_id, 2050);
        let expired_req = Request::builder()
            .method("POST")
            .uri("/api/v1/agent/runs/events")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&json!({
                "run_id": ring_start.run_id,
                "after_seq": 0
            }))?))?;
        let expired_resp = app.oneshot(expired_req).await?;
        assert_eq!(expired_resp.status(), StatusCode::GONE);
        hub.shutdown();
        Ok(())
    }

    #[tokio::test]
    async fn rollup_routes_verify_demo_and_enforce_validation_caps()
    -> Result<(), Box<dyn std::error::Error>> {
        let tok = generate_session_token()?;
        let app = build_router_with_state(8770, tok.clone());

        let demo_req = Request::builder()
            .method("POST")
            .uri("/api/v1/demo/rollup")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from("{}"))?;
        let demo_resp = app.clone().oneshot(demo_req).await?;
        assert_eq!(demo_resp.status(), StatusCode::OK);
        let demo_val: Value =
            serde_json::from_slice(&demo_resp.into_body().collect().await?.to_bytes())?;
        assert_eq!(demo_val["status"].as_str(), Some("ROLLUP_VERIFIED"));
        assert_eq!(demo_val["summary"]["matched_trade_count"].as_u64(), Some(3));
        assert_eq!(
            demo_val["waterfall"]["grand_total_recomputed"].as_str(),
            Some("33000000")
        );

        let (name, bytes) = build_demo_rollup_workbook()?;
        let ok_req = Request::builder()
            .method("POST")
            .uri("/api/v1/rollup")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&json!({
                "file_name": name,
                "xlsx_b64": encode_base64(&bytes),
            }))?))?;
        let ok_resp = app.clone().oneshot(ok_req).await?;
        assert_eq!(ok_resp.status(), StatusCode::OK);
        let ok_val: Value =
            serde_json::from_slice(&ok_resp.into_body().collect().await?.to_bytes())?;
        assert_eq!(ok_val["status"].as_str(), Some("ROLLUP_VERIFIED"));

        let bad_b64_req = Request::builder()
            .method("POST")
            .uri("/api/v1/rollup")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&json!({
                "file_name": "bad.xlsx",
                "xlsx_b64": "!!!not-base64!!!",
            }))?))?;
        assert_eq!(
            app.clone().oneshot(bad_b64_req).await?.status(),
            StatusCode::BAD_REQUEST
        );

        let extra_field_req = Request::builder()
            .method("POST")
            .uri("/api/v1/rollup")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&json!({
                "file_name": "a.xlsx",
                "xlsx_b64": "AAAA",
                "unexpected": true,
            }))?))?;
        let extra_status = app.clone().oneshot(extra_field_req).await?.status();
        assert!(
            matches!(
                extra_status,
                StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY
            ),
            "unexpected status for extra field: {extra_status}"
        );

        let empty_xlsx_req = Request::builder()
            .method("POST")
            .uri("/api/v1/rollup")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&json!({
                "file_name": "empty.xlsx",
                "xlsx_b64": "",
            }))?))?;
        assert_eq!(
            app.clone().oneshot(empty_xlsx_req).await?.status(),
            StatusCode::BAD_REQUEST
        );

        let long_name_req = Request::builder()
            .method("POST")
            .uri("/api/v1/rollup")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&json!({
                "file_name": "a".repeat(256),
                "xlsx_b64": "AAAA",
            }))?))?;
        assert_eq!(
            app.clone().oneshot(long_name_req).await?.status(),
            StatusCode::BAD_REQUEST
        );

        let oversize_b64 = "A".repeat(MAX_ROLLUP_B64_LEN + 4);
        let oversize_req = Request::builder()
            .method("POST")
            .uri("/api/v1/rollup")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&json!({
                "file_name": "huge.xlsx",
                "xlsx_b64": oversize_b64,
            }))?))?;
        assert_eq!(
            app.oneshot(oversize_req).await?.status(),
            StatusCode::PAYLOAD_TOO_LARGE
        );
        Ok(())
    }

    #[tokio::test]
    async fn reality_svg_ingest_normalize_cad_opt_in_preserves_strict_default()
    -> Result<(), Box<dyn std::error::Error>> {
        let tok = generate_session_token()?;
        let app = build_router_with_state(8770, tok.clone());
        let curved_svg = r#"<svg viewBox="0 0 200 200"><g transform="rotate(90 100 100)"><path data-room-id="방" d="M20 20 Q60 5 100 20 V100 H20Z"/></g></svg>"#;

        // Default (normalize_cad omitted/false): strict Stage-2 rejects raw transform/curve fail-closed.
        let strict_req = Request::builder()
            .method("POST")
            .uri("/api/v1/reality/svg-ingest")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&json!({
                "use_demo": false,
                "svg_text": curved_svg,
            }))?))?;
        assert_eq!(
            app.clone().oneshot(strict_req).await?.status(),
            StatusCode::UNPROCESSABLE_ENTITY
        );

        // Opt-in normalize_cad = true: Stage-1 flattens transform & curve and reports honest warning.
        let norm_req = Request::builder()
            .method("POST")
            .uri("/api/v1/reality/svg-ingest")
            .header(header::HOST, "127.0.0.1:8770")
            .header(SESSION_HEADER, tok.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&json!({
                "use_demo": false,
                "svg_text": curved_svg,
                "normalize_cad": true,
            }))?))?;
        let norm_resp = app.oneshot(norm_req).await?;
        assert_eq!(norm_resp.status(), StatusCode::OK);
        let val: Value =
            serde_json::from_slice(&norm_resp.into_body().collect().await?.to_bytes())?;
        assert_eq!(val["parsed"]["rooms"].as_array().map(Vec::len), Some(1));
        assert_eq!(
            val["cad_normalize"]["flattened_transforms"].as_u64(),
            Some(1)
        );
        assert_eq!(
            val["cad_normalize"]["flattened_curve_commands"].as_u64(),
            Some(1)
        );
        assert_eq!(
            val["cad_normalize"]["curved_room_boundary_detected"].as_bool(),
            Some(true)
        );
        Ok(())
    }
}
