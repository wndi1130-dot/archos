//! Optional Local Vision Sidecar Contract (`vision_sidecar.rs`) — Track 3 + Wave 3.
//!
//! Hardened against COS 5e9a4ba5 (T3-11, T3-12) and Wave 3 audits (`af98` / `eea9`):
//! - **Zero DNS / Strict IPv4 Loopback**: Only `127.0.0.1:<port>` (`>= 1024`) is allowed —
//!   `localhost` and all remote/IPv6 hosts are rejected fail-closed so DNS resolution never occurs.
//! - **Training-Matched 2048×2048 Gray-127 Letterbox Canvas** (`prepare_sidecar_canvas_png`):
//!   Decodes under strict `image::Limits`, composites alpha onto white, scales with CatmullRom
//!   (bicubic-equivalent) into a centered `2048×2048` RGB `(127,127,127)` canvas matching
//!   `scripts/unlimited_svg_lora/unlimited_svg_common.py`, and re-encodes as an EXIF-free PNG.
//! - **Pure Sans-IO**: Zero network dependencies in `arch_reality`; actual `127.0.0.1` socket
//!   exchange lives exclusively in `arch_web::sidecar_bridge`.

use crate::svg_ingest::{
    ParsedBlueprintSvg, TwoPointScaleCalibration, parse_and_sanitize_blueprint_svg,
};
use crate::{MAX_PHOTO_BYTES, RealityError};
use arch_schema::sha256_hex;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64_STD;
use image::codecs::png::PngEncoder;
use image::imageops::{FilterType, resize};
use image::{ColorType, ImageEncoder as _, ImageReader, Limits, Rgb, RgbImage};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::Cursor;

pub const DEFAULT_UNLIMITED_SVG_ENDPOINT: &str = "http://127.0.0.1:10000/v1/chat/completions";
pub const UNLIMITED_SVG_MODEL_ID: &str = "Unlimited-SVG";
pub const DEEPSEEK_OCR_MODEL_ID: &str = "DeepSeek-OCR";
pub const SIDECAR_CANVAS_PX: u32 = 2048;
pub const SIDECAR_DEFAULT_MAX_TOKENS: u32 = 4096;
pub const SIDECAR_MAX_MODEL_TEXT_BYTES: usize = 2 * 1024 * 1024;
const ALLOWED_SIDECAR_PATH: &str = "/v1/chat/completions";
const PNG_MAGIC: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
const MAX_SIDECAR_IMAGE_DIM: u32 = 8192;
const MAX_SIDECAR_IMAGE_PIXELS: u64 = 33_554_432;
const MAX_SIDECAR_DECODE_ALLOC_BYTES: u64 = 192 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum VisionSidecarTask {
    /// `baidu/Unlimited-SVG` (0.5B active / 3B total MoE, MIT) — raster blueprint -> editable SVG
    BlueprintToSvg,
    /// `DeepSeek-OCR` (shared DeepEncoder + DeepSeek-V2 MoE runtime) — scanned BOQ -> Markdown/HTML table
    ScannedBoqOcr,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VisionSidecarContractInfo {
    pub task: VisionSidecarTask,
    pub model_id: String,
    pub license: String,
    pub active_params: String,
    pub total_params: String,
    pub weight_size_bf16: String,
    pub required_endpoint_policy: String,
    pub architectural_boundary_note: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LetterboxTransform {
    pub src_w: u32,
    pub src_h: u32,
    pub scaled_w: u32,
    pub scaled_h: u32,
    pub offset_x: u32,
    pub offset_y: u32,
    pub canvas_px: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SidecarCanvas {
    #[serde(skip)]
    pub png_bytes: Vec<u8>,
    pub png_sha256: String,
    pub source_sha256: String,
    pub transform: LetterboxTransform,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SidecarCompletion {
    pub content: String,
    pub finish_reason: Option<String>,
    pub completion_tokens: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoomAreaDraftRow {
    pub room_id: String,
    pub area_m2: String,
    pub basis: String,
    pub basis_note: String,
}

#[must_use]
pub fn sidecar_contract_catalog() -> Vec<VisionSidecarContractInfo> {
    vec![
        VisionSidecarContractInfo {
            task: VisionSidecarTask::BlueprintToSvg,
            model_id: "baidu/Unlimited-SVG".to_owned(),
            license: "MIT".to_owned(),
            active_params: "~0.5B (MoE 6/64 routed + 2 shared)".to_owned(),
            total_params: "~3B".to_owned(),
            weight_size_bf16: "6.21 GB (safetensors)".to_owned(),
            required_endpoint_policy: "LOOPBACK_IPV4_ONLY (127.0.0.1 · /v1/chat/completions)"
                .to_owned(),
            architectural_boundary_note: "스캔 평면도·카톡 도면 캡처 → 편집 가능한 SVG 초안 및 RoomBox 추출 전용 (정밀 치수는 2-Point 스케일 보정 및 Rust 검증 게이트 통과 필수)".to_owned(),
        },
        VisionSidecarContractInfo {
            task: VisionSidecarTask::ScannedBoqOcr,
            model_id: "deepseek-ai/DeepSeek-OCR".to_owned(),
            license: "MIT".to_owned(),
            active_params: "~0.5B (동일 DeepEncoder + DeepSeek-V2 MoE 런타임 공유)".to_owned(),
            total_params: "~3B".to_owned(),
            weight_size_bf16: "~6.2 GB".to_owned(),
            required_endpoint_policy: "LOOPBACK_IPV4_ONLY (127.0.0.1 · /v1/chat/completions)"
                .to_owned(),
            architectural_boundary_note: "텍스트 없는 스캔 내역서 PDF(SCANNED_IMAGE_ONLY)만 표 구조로 추출 후 반드시 arch_boq 60자리 Exact Decimal 자동 검산기 통과".to_owned(),
        },
    ]
}

/// Validate a CLI-configured loopback sidecar port (non-privileged `>= 1024`, not self-port).
pub fn validate_sidecar_port(port: u16, own_port: u16) -> Result<u16, RealityError> {
    if port < 1024 {
        return Err(RealityError::Invalid(
            "SIDECAR_PORT_DENIED: privileged port (<1024) not allowed".to_owned(),
        ));
    }
    if port == own_port {
        return Err(RealityError::Invalid(
            "SIDECAR_PORT_DENIED: sidecar port cannot equal arch_web own port".to_owned(),
        ));
    }
    Ok(port)
}

/// Fail-closed structural validator ensuring sidecar endpoints ONLY point to pinned IPv4 loopback
/// `http://127.0.0.1:<port>/v1/chat/completions` (zero DNS lookup — `localhost` rejected).
pub fn validate_loopback_sidecar_url(url: &str) -> Result<String, RealityError> {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.len() > 128 || trimmed.chars().any(char::is_control) {
        return Err(RealityError::Invalid(
            "SIDECAR_URL_INVALID: empty or malformed URL".to_owned(),
        ));
    }
    if trimmed.contains('@')
        || trimmed.contains('?')
        || trimmed.contains('#')
        || trimmed.contains('\\')
        || trimmed.contains(char::is_whitespace)
    {
        return Err(RealityError::Invalid(
            "SIDECAR_URL_DENIED: credentials, query, fragment, or whitespace not allowed"
                .to_owned(),
        ));
    }
    let Some(rest) = trimmed.strip_prefix("http://") else {
        return Err(RealityError::Invalid(
            "SIDECAR_URL_DENIED: loopback sidecar must start with http://127.0.0.1:<port>"
                .to_owned(),
        ));
    };
    let Some((authority, path_tail)) = rest.split_once('/') else {
        return Err(RealityError::Invalid(
            "SIDECAR_URL_DENIED: exact path /v1/chat/completions required".to_owned(),
        ));
    };
    let full_path = format!("/{path_tail}");
    if full_path != ALLOWED_SIDECAR_PATH {
        return Err(RealityError::Invalid(format!(
            "SIDECAR_PATH_DENIED: only {ALLOWED_SIDECAR_PATH} is allowed, got '{full_path}'"
        )));
    }
    let Some((host, port_str)) = authority.split_once(':') else {
        return Err(RealityError::Invalid(
            "SIDECAR_URL_DENIED: explicit loopback port required".to_owned(),
        ));
    };
    if host != "127.0.0.1" {
        return Err(RealityError::Invalid(format!(
            "ZERO_EGRESS_BLOCKED: non-127.0.0.1 sidecar host '{host}' rejected (DNS lookup disabled)"
        )));
    }
    let port: u16 = port_str
        .parse()
        .map_err(|_| RealityError::Invalid("invalid sidecar port".to_owned()))?;
    if port < 1024 {
        return Err(RealityError::Invalid(
            "SIDECAR_URL_DENIED: privileged port (<1024) not allowed".to_owned(),
        ));
    }
    Ok(trimmed.to_owned())
}

/// Decode a raster PNG/JPEG blueprint under strict memory limits, composite alpha onto white,
/// scale preserving aspect ratio into a centered `2048×2048` gray `(127,127,127)` canvas matching
/// `unlimited_svg_common.py`, and re-encode as an EXIF-stripped clean PNG.
pub fn prepare_sidecar_canvas_png(raw: &[u8]) -> Result<SidecarCanvas, RealityError> {
    if raw.is_empty() || raw.len() > MAX_PHOTO_BYTES {
        return Err(RealityError::Invalid(format!(
            "SIDECAR_IMAGE_SIZE: input must be 1B..={MAX_PHOTO_BYTES}B"
        )));
    }
    let source_sha256 = sha256_hex(raw);

    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDECAR_IMAGE_DIM);
    limits.max_image_height = Some(MAX_SIDECAR_IMAGE_DIM);
    limits.max_alloc = Some(MAX_SIDECAR_DECODE_ALLOC_BYTES);

    let mut reader = ImageReader::new(Cursor::new(raw))
        .with_guessed_format()
        .map_err(|e| RealityError::Image(format!("image format probe failed: {e}")))?;
    reader.limits(limits.clone());
    let (src_w, src_h) = reader
        .into_dimensions()
        .map_err(|e| RealityError::Image(format!("image dimensions rejected: {e}")))?;
    if src_w == 0 || src_h == 0 || u64::from(src_w) * u64::from(src_h) > MAX_SIDECAR_IMAGE_PIXELS {
        return Err(RealityError::Image(format!(
            "image dimensions {src_w}x{src_h} exceed safe pixel cap"
        )));
    }

    let mut reader = ImageReader::new(Cursor::new(raw))
        .with_guessed_format()
        .map_err(|e| RealityError::Image(format!("image format probe failed: {e}")))?;
    reader.limits(limits.clone());
    let dyn_img = reader
        .decode()
        .map_err(|e| RealityError::Image(format!("image decode failed: {e}")))?;

    // Composite RGBA over solid white so transparent CAD exports never turn black.
    let rgba = dyn_img.to_rgba8();
    let mut rgb = RgbImage::new(src_w, src_h);
    for (x, y, px) in rgba.enumerate_pixels() {
        let a = u16::from(px[3]);
        let inv = 255 - a;
        let r = ((u16::from(px[0]) * a + 255 * inv) / 255) as u8;
        let g = ((u16::from(px[1]) * a + 255 * inv) / 255) as u8;
        let b = ((u16::from(px[2]) * a + 255 * inv) / 255) as u8;
        rgb.put_pixel(x, y, Rgb([r, g, b]));
    }

    let scale = (f64::from(SIDECAR_CANVAS_PX) / f64::from(src_w))
        .min(f64::from(SIDECAR_CANVAS_PX) / f64::from(src_h));
    let scaled_w = ((f64::from(src_w) * scale).round() as u32).clamp(1, SIDECAR_CANVAS_PX);
    let scaled_h = ((f64::from(src_h) * scale).round() as u32).clamp(1, SIDECAR_CANVAS_PX);
    let offset_x = (SIDECAR_CANVAS_PX - scaled_w) / 2;
    let offset_y = (SIDECAR_CANVAS_PX - scaled_h) / 2;

    let resized = resize(&rgb, scaled_w, scaled_h, FilterType::CatmullRom);
    let mut canvas =
        RgbImage::from_pixel(SIDECAR_CANVAS_PX, SIDECAR_CANVAS_PX, Rgb([127, 127, 127]));
    for (x, y, px) in resized.enumerate_pixels() {
        canvas.put_pixel(x + offset_x, y + offset_y, *px);
    }

    let mut png_bytes = Vec::new();
    let encoder = PngEncoder::new(&mut png_bytes);
    encoder
        .write_image(
            canvas.as_raw(),
            SIDECAR_CANVAS_PX,
            SIDECAR_CANVAS_PX,
            ColorType::Rgb8.into(),
        )
        .map_err(|e| RealityError::Image(format!("sidecar PNG encode failed: {e}")))?;

    let png_sha256 = sha256_hex(&png_bytes);
    Ok(SidecarCanvas {
        png_bytes,
        png_sha256,
        source_sha256,
        transform: LetterboxTransform {
            src_w,
            src_h,
            scaled_w,
            scaled_h,
            offset_x,
            offset_y,
            canvas_px: SIDECAR_CANVAS_PX,
        },
    })
}

/// Build an OpenAI-compatible vLLM chat-completion JSON payload after validating that
/// `padded_png_b64` decodes to a bounded PNG image (COS T3-12).
pub fn build_unlimited_svg_vllm_request(
    padded_png_b64: &str,
    task: VisionSidecarTask,
) -> Result<Value, RealityError> {
    build_unlimited_svg_vllm_request_with_tokens(padded_png_b64, task, SIDECAR_DEFAULT_MAX_TOKENS)
}

pub fn build_unlimited_svg_vllm_request_with_tokens(
    padded_png_b64: &str,
    task: VisionSidecarTask,
    max_tokens: u32,
) -> Result<Value, RealityError> {
    let max_b64 = MAX_PHOTO_BYTES.div_ceil(3) * 4 + 64;
    if padded_png_b64.is_empty() || padded_png_b64.len() > max_b64 {
        return Err(RealityError::Invalid(
            "padded_png_b64 is empty or exceeds PNG size cap".to_owned(),
        ));
    }
    let decoded = B64_STD
        .decode(padded_png_b64)
        .map_err(|_| RealityError::Invalid("padded_png_b64 is not valid Base64".to_owned()))?;
    if decoded.len() < 8 || decoded[..8] != PNG_MAGIC {
        return Err(RealityError::Invalid(
            "SIDECAR_IMAGE_INVALID: payload must be a valid PNG image".to_owned(),
        ));
    }
    let (model, prompt) = match task {
        VisionSidecarTask::BlueprintToSvg => (UNLIMITED_SVG_MODEL_ID, "<image> SVG:"),
        VisionSidecarTask::ScannedBoqOcr => (
            DEEPSEEK_OCR_MODEL_ID,
            "<image>\n<|grounding|>Convert the document to markdown table.",
        ),
    };
    let clamped_tokens = max_tokens.clamp(256, 30_000);
    let data_url = format!("data:image/png;base64,{padded_png_b64}");
    Ok(json!({
        "model": model,
        "messages": [
            {
                "role": "user",
                "content": [
                    { "type": "image_url", "image_url": { "url": data_url } },
                    { "type": "text", "text": prompt }
                ]
            }
        ],
        "temperature": 0,
        "top_p": 1,
        "max_tokens": clamped_tokens
    }))
}

/// Build serialized JSON request bytes from raw PNG bytes for direct HTTP/1.1 transport.
pub fn build_chat_request_body(
    canvas_png: &[u8],
    task: VisionSidecarTask,
    max_tokens: u32,
) -> Result<Vec<u8>, RealityError> {
    if canvas_png.len() < 8 || canvas_png[..8] != PNG_MAGIC {
        return Err(RealityError::Invalid(
            "SIDECAR_IMAGE_INVALID: canvas_png must be a valid PNG".to_owned(),
        ));
    }
    let b64 = B64_STD.encode(canvas_png);
    let val = build_unlimited_svg_vllm_request_with_tokens(&b64, task, max_tokens)?;
    serde_json::to_vec(&val)
        .map_err(|e| RealityError::Invalid(format!("sidecar request serialize failed: {e}")))
}

/// Extract text completion from an OpenAI-compatible `/v1/chat/completions` JSON response body.
pub fn parse_chat_completion_body(body: &[u8]) -> Result<SidecarCompletion, RealityError> {
    let parsed: Value = serde_json::from_slice(body)
        .map_err(|e| RealityError::Invalid(format!("SIDECAR_BAD_JSON: {e}")))?;
    let choice0 = parsed
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .ok_or_else(|| RealityError::Invalid("SIDECAR_MISSING_CHOICES".to_owned()))?;
    let content = choice0
        .get("message")
        .and_then(|m| m.get("content"))
        .and_then(Value::as_str)
        .ok_or_else(|| RealityError::Invalid("SIDECAR_MISSING_CONTENT".to_owned()))?;
    if content.len() > SIDECAR_MAX_MODEL_TEXT_BYTES {
        return Err(RealityError::Invalid(format!(
            "SIDECAR_CONTENT_TOO_LARGE: {} bytes exceeds {SIDECAR_MAX_MODEL_TEXT_BYTES}",
            content.len()
        )));
    }
    let finish_reason = choice0
        .get("finish_reason")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    let completion_tokens = parsed
        .get("usage")
        .and_then(|u| u.get("completion_tokens"))
        .and_then(Value::as_u64);
    Ok(SidecarCompletion {
        content: content.to_owned(),
        finish_reason,
        completion_tokens,
    })
}

/// Compute honest draft room areas (`m^2`) from parsed rooms and a verified 2-point scale
/// calibration. Uses exact Shoelace polygon area (`basis = "POLYGON_SHOELACE"`) whenever the SVG
/// parser extracted a single closed `<polygon>` or `<path Z>` room outline inside `viewBox`, and
/// honestly falls back to bounding-box area (`basis = "BBOX"`) for rectangles or compound/open
/// outlines so L/U-shaped rooms are never misrepresented.
pub fn draft_room_areas(
    parsed: &ParsedBlueprintSvg,
    cal: &TwoPointScaleCalibration,
) -> Result<Vec<RoomAreaDraftRow>, RealityError> {
    if !cal.sheet_width_mm.is_finite()
        || !cal.sheet_height_mm.is_finite()
        || cal.sheet_width_mm <= 0.0
        || cal.sheet_height_mm <= 0.0
    {
        return Err(RealityError::Invalid(
            "invalid calibration sheet dimensions for area draft".to_owned(),
        ));
    }
    let sheet_w_m = cal.sheet_width_mm / 1000.0;
    let sheet_h_m = cal.sheet_height_mm / 1000.0;
    let sheet_area_m2 = sheet_w_m * sheet_h_m;
    let mut rows = Vec::with_capacity(parsed.rooms.len());
    for room in &parsed.rooms {
        let (area_m2, basis, basis_note) = if let Some(&poly_frac) =
            parsed.room_polygon_areas_norm.get(&room.room_id)
            && poly_frac.is_finite()
            && poly_frac > 0.0
            && poly_frac <= 1.0
        {
            (
                poly_frac * sheet_area_m2,
                "POLYGON_SHOELACE".to_owned(),
                "닫힌 단순 다각형(Shoelace 공식) 기반 초안 면적 — 2점 스케일 보정 및 최종 실측 검수 필수"
                    .to_owned(),
            )
        } else {
            let du = (room.max_uv[0] - room.min_uv[0]).max(0.0);
            let dv = (room.max_uv[1] - room.min_uv[1]).max(0.0);
            let w_m = du * sheet_w_m;
            let h_m = dv * sheet_h_m;
            (
                w_m * h_m,
                "BBOX".to_owned(),
                "외접 사각형(RoomBox) 기준 초안 면적 — L/U자 비정형 실은 수동 검수 필수".to_owned(),
            )
        };
        if !area_m2.is_finite() || area_m2 > 10_000_000.0 {
            return Err(RealityError::Invalid(format!(
                "computed room area out of finite physical bounds for '{}'",
                room.room_id
            )));
        }
        rows.push(RoomAreaDraftRow {
            room_id: room.room_id.clone(),
            area_m2: format!("{area_m2:.4}"),
            basis,
            basis_note,
        });
    }
    Ok(rows)
}

/// Parse and sanitize raw text output returned by a local `Unlimited-SVG` sidecar into verified
/// clickable `RoomBox` anchors and AST-reserialized safe SVG markup.
pub fn ingest_sidecar_svg_output(raw_model_text: &str) -> Result<ParsedBlueprintSvg, RealityError> {
    parse_and_sanitize_blueprint_svg(raw_model_text)
}
