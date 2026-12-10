//! ArchOS Wave 2 — `Reality Commit` Engine (`arch_reality`).
//!
//! Hardened against COS f21a6cfe P0/P1/P2 audit findings (zero network, `unsafe_code = "forbid"`):
//! 1. **Physical EXIF / GPS / XMP / Thumbnail Erasure** (`strip_exif_and_reencode_png`):
//!    - Explicit `image::Limits` (`8192x8192`, `32M px`, `192 MiB` decode alloc cap) + `24 MiB` input/output bounds block image decompression bombs.
//!    - Structural PNG chunk verification (`verify_clean_png_chunks`: signature + CRC-32 + `IEND` + strict chunk allowlist `IHDR`/`PLTE`/`tRNS`/`IDAT`/`IEND`) proves 0 metadata chunks without ever triggering false positives on compressed `IDAT` pixel payloads (COS 2-2).
//! 2. **3-Anchor Spatial Pin & Revision Remapper** (`remap_pin_for_revision`):
//!    - Pre-validates input pin coords, `RoomBox` (`min < max`, `[0,1]`, unique `room_id`), and
//!      positive finite `SheetTransform2D` before branching; preserves physical `world_mm` invariance
//!      across margin shifts (COS 2-8, 2-9, 2-10).
//! 3. **Direct `.ccase` v1 Promotion** (`promote_pin_to_ccase`).
//! 4. **Zero-Knowledge AES-256-GCM `#k=` Envelope** (`seal_e2ee_envelope` / `open_e2ee_envelope`):
//!    - Non-colliding canonical JSON array AAD `["archos-reality-e2ee-1", pin_id, rev_id]` (COS 2-5).
//!    - Verifies inner decrypted `pin.pin_id`/`pin.rev_id` match outer envelope + verifies `.ccase`.
//!    - Wraps secret key & plaintext buffers in `zeroize::Zeroizing` (COS 2-7).

pub mod cad_normalize;
pub mod svg_ingest;
pub mod vision_sidecar;

pub use cad_normalize::{
    CAD_NORMALIZE_FORMAT, CadNormalizeOptions, CadNormalizeReport, ingest_cad_blueprint_svg,
    normalize_cad_svg_to_linear,
};
pub use svg_ingest::{
    MAX_SVG_BYTES, ParsedBlueprintSvg, SVG_INGEST_FORMAT, SvgLineSegment, SvgRlvrScore,
    SvgTextLabel, TwoPointScaleCalibration, calibrate_scale_two_point,
    parse_and_sanitize_blueprint_svg, polygon_shoelace_area, score_svg_candidate,
};
pub use vision_sidecar::{
    DEEPSEEK_OCR_MODEL_ID, DEFAULT_UNLIMITED_SVG_ENDPOINT, LetterboxTransform, RoomAreaDraftRow,
    SIDECAR_CANVAS_PX, SIDECAR_DEFAULT_MAX_TOKENS, SidecarCanvas, SidecarCompletion,
    UNLIMITED_SVG_MODEL_ID, VisionSidecarContractInfo, VisionSidecarTask, build_chat_request_body,
    build_unlimited_svg_vllm_request, build_unlimited_svg_vllm_request_with_tokens,
    draft_room_areas, ingest_sidecar_svg_output, parse_chat_completion_body,
    prepare_sidecar_canvas_png, sidecar_contract_catalog, validate_loopback_sidecar_url,
    validate_sidecar_port,
};

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use arch_schema::{
    CCASE_FORMAT, ChangeCaseBody, ChangeCaseV1, OFFICIAL_NOTICE, PhotoEvidence, PinRemapState,
    ReviewState, SemanticAnchor, SourceRef, SourceRole, SpatialPinV1, sha256_hex,
    verify_ccase_json,
};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD as B64_STD, URL_SAFE_NO_PAD as B64_URL};
use image::codecs::png::PngEncoder;
use image::{ColorType, ImageEncoder as _, ImageReader, Limits};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fmt;
use std::io::Cursor;
use zeroize::Zeroizing;

pub const REALITY_E2EE_FORMAT: &str = "archos-reality-e2ee-1";
pub const MAX_PHOTO_BYTES: usize = 24 * 1024 * 1024;
const MAX_IMAGE_DIM: u32 = 8192;
const MAX_IMAGE_PIXELS: u64 = 33_554_432;
const MAX_DECODE_ALLOC_BYTES: u64 = 192 * 1024 * 1024;

#[derive(Debug)]
pub enum RealityError {
    Invalid(String),
    Image(String),
    Crypto(String),
    Schema(String),
}

impl RealityError {
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::Invalid(_) => "INVALID_REALITY_INPUT",
            Self::Image(_) => "IMAGE_DECODE_OR_STRIP_ERROR",
            Self::Crypto(_) => "E2EE_CRYPTO_ERROR",
            Self::Schema(_) => "CCASE_SCHEMA_ERROR",
        }
    }
}

impl fmt::Display for RealityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(m) => write!(f, "INVALID_REALITY_INPUT: {m}"),
            Self::Image(m) => write!(f, "IMAGE_DECODE_OR_STRIP_ERROR: {m}"),
            Self::Crypto(m) => write!(f, "E2EE_CRYPTO_ERROR: {m}"),
            Self::Schema(m) => write!(f, "CCASE_SCHEMA_ERROR: {m}"),
        }
    }
}

impl std::error::Error for RealityError {}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StrippedPhotoBundle {
    pub evidence: PhotoEvidence,
    pub width: u32,
    pub height: u32,
    pub original_byte_size: u64,
    pub clean_byte_size: u64,
    pub original_had_metadata_markers: bool,
    pub remaining_metadata_chunks: usize,
    pub clean_png_b64: String,
    #[serde(skip)]
    pub clean_png_bytes: Vec<u8>,
}

const PNG_SIG: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

/// Structural inspection for metadata in input JPEG/PNG bytes (used for reporting whether the
/// original upload carried EXIF/GPS/XMP/tEXt chunks before stripping).
#[must_use]
pub fn detect_input_metadata_markers(bytes: &[u8]) -> bool {
    if bytes.starts_with(&PNG_SIG)
        && let Ok(chunks) = parse_png_chunk_types(bytes)
    {
        return chunks
            .iter()
            .any(|t| !matches!(t, b"IHDR" | b"PLTE" | b"tRNS" | b"IDAT" | b"IEND"));
    }
    const JPEG_MARKERS: [&[u8]; 4] = [
        b"Exif\0\0",
        b"http://ns.adobe.com/xap",
        b"GPSLatitude",
        b"ICC_PROFILE",
    ];
    JPEG_MARKERS
        .iter()
        .any(|m| bytes.windows(m.len()).any(|w| w == *m))
}

/// Structurally parse a PNG stream verifying signature, chunk lengths, exact IEEE CRC-32,
/// and strict termination at `IEND` with zero trailing bytes (COS 2-2).
pub fn parse_png_chunk_types(bytes: &[u8]) -> Result<Vec<[u8; 4]>, RealityError> {
    if bytes.len() < 8 || bytes[..8] != PNG_SIG {
        return Err(RealityError::Image("invalid PNG signature".to_owned()));
    }
    let mut pos = 8usize;
    let mut types = Vec::new();
    let mut saw_iend = false;
    while pos < bytes.len() {
        if saw_iend {
            return Err(RealityError::Image(
                "trailing bytes after PNG IEND chunk".to_owned(),
            ));
        }
        if pos + 12 > bytes.len() {
            return Err(RealityError::Image("truncated PNG chunk header".to_owned()));
        }
        let len = u32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
            as usize;
        let ctype: [u8; 4] = [
            bytes[pos + 4],
            bytes[pos + 5],
            bytes[pos + 6],
            bytes[pos + 7],
        ];
        let data_start = pos + 8;
        let Some(data_end) = data_start.checked_add(len) else {
            return Err(RealityError::Image("PNG chunk length overflow".to_owned()));
        };
        let Some(crc_end) = data_end.checked_add(4) else {
            return Err(RealityError::Image("PNG chunk CRC overflow".to_owned()));
        };
        if crc_end > bytes.len() {
            return Err(RealityError::Image(
                "truncated PNG chunk payload".to_owned(),
            ));
        }
        let expected_crc = u32::from_be_bytes([
            bytes[data_end],
            bytes[data_end + 1],
            bytes[data_end + 2],
            bytes[data_end + 3],
        ]);
        let computed_crc = crc32_ieee(&bytes[pos + 4..data_end]);
        if computed_crc != expected_crc {
            return Err(RealityError::Image("PNG chunk CRC-32 mismatch".to_owned()));
        }
        types.push(ctype);
        if ctype == *b"IEND" {
            saw_iend = true;
        }
        pos = crc_end;
    }
    if !saw_iend {
        return Err(RealityError::Image("PNG missing IEND chunk".to_owned()));
    }
    Ok(types)
}

/// Count non-pixel metadata chunks structurally (ignoring compressed `IDAT` pixel payload bytes!).
pub fn count_png_metadata_chunks(png_bytes: &[u8]) -> Result<usize, RealityError> {
    let types = parse_png_chunk_types(png_bytes)?;
    Ok(types
        .iter()
        .filter(|t| !matches!(*t, b"IHDR" | b"PLTE" | b"tRNS" | b"IDAT" | b"IEND"))
        .count())
}

fn sanitize_photo_name(raw: &str) -> String {
    let clean: String = raw
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
        })
        .take(160)
        .collect();
    let stem = clean
        .trim()
        .trim_end_matches(".jpg")
        .trim_end_matches(".JPG")
        .trim_end_matches(".jpeg")
        .trim_end_matches(".JPEG")
        .trim_end_matches(".png")
        .trim_end_matches(".PNG");
    if stem.is_empty() {
        "site_photo_clean.png".to_owned()
    } else {
        format!("{stem}_clean.png")
    }
}

fn build_bounded_reader(raw_bytes: &[u8]) -> Result<ImageReader<Cursor<&[u8]>>, RealityError> {
    let mut reader = ImageReader::new(Cursor::new(raw_bytes))
        .with_guessed_format()
        .map_err(|e| RealityError::Image(format!("이미지 형식 판별 실패: {e}")))?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_DIM);
    limits.max_image_height = Some(MAX_IMAGE_DIM);
    limits.max_alloc = Some(MAX_DECODE_ALLOC_BYTES);
    reader.limits(limits);
    Ok(reader)
}

/// Physically erase all EXIF, GPS, XMP, camera serial, and IFD1 thumbnail metadata by decoding
/// bounded pixels and re-encoding a fresh pixel-only PNG, then verifying PNG chunk structure.
pub fn strip_exif_and_reencode_png(
    raw_bytes: &[u8],
    original_name: &str,
) -> Result<StrippedPhotoBundle, RealityError> {
    if raw_bytes.is_empty() {
        return Err(RealityError::Invalid("빈 이미지 파일입니다".to_owned()));
    }
    if raw_bytes.len() > MAX_PHOTO_BYTES {
        return Err(RealityError::Invalid(format!(
            "이미지 크기 상한(24 MiB) 초과: {} bytes",
            raw_bytes.len()
        )));
    }
    let original_had_metadata_markers = detect_input_metadata_markers(raw_bytes);

    // 1. Inspect header dimensions BEFORE decoding pixels (blocks decompression bombs!)
    let (width, height) = build_bounded_reader(raw_bytes)?
        .into_dimensions()
        .map_err(|e| RealityError::Image(format!("이미지 크기 헤더 파싱 실패: {e}")))?;
    if width == 0 || height == 0 || width > MAX_IMAGE_DIM || height > MAX_IMAGE_DIM {
        return Err(RealityError::Invalid(format!(
            "이미지 해상도 범위 초과(1..={MAX_IMAGE_DIM}): {width}x{height}"
        )));
    }
    let pixels = u64::from(width).saturating_mul(u64::from(height));
    if pixels > MAX_IMAGE_PIXELS {
        return Err(RealityError::Invalid(format!(
            "이미지 픽셀 수 상한({MAX_IMAGE_PIXELS}) 초과: {pixels}"
        )));
    }

    // 2. Decode raw RGBA8 pixel buffer under explicit `image::Limits`
    let dyn_img = build_bounded_reader(raw_bytes)?
        .decode()
        .map_err(|e| RealityError::Image(format!("이미지 픽셀 디코딩 실패: {e}")))?;
    let rgba = dyn_img.to_rgba8();

    // 3. Re-encode fresh PNG strictly from raw pixels
    let mut clean_png_bytes = Vec::new();
    let encoder = PngEncoder::new(&mut clean_png_bytes);
    encoder
        .write_image(rgba.as_raw(), width, height, ColorType::Rgba8.into())
        .map_err(|e| RealityError::Image(format!("무메타 PNG 재인코딩 실패: {e}")))?;
    if clean_png_bytes.len() > MAX_PHOTO_BYTES {
        return Err(RealityError::Invalid(format!(
            "출력 PNG 크기 상한(24 MiB) 초과: {} bytes",
            clean_png_bytes.len()
        )));
    }

    // 4. Structural PNG chunk-allowlist verification (COS 2-2: zero IDAT false positives!)
    let remaining_metadata_chunks = count_png_metadata_chunks(&clean_png_bytes)?;
    if remaining_metadata_chunks > 0 {
        return Err(RealityError::Image(
            "EXIF_STRIP_VERIFICATION_FAILED: 재인코딩 PNG에 비허용 메타 청크가 잔존합니다"
                .to_owned(),
        ));
    }

    let clean_name = sanitize_photo_name(original_name);
    let clean_sha256 = sha256_hex(&clean_png_bytes);
    let clean_byte_size = clean_png_bytes.len() as u64;
    let evidence = PhotoEvidence {
        name: clean_name,
        media_type: "image/png".to_owned(),
        byte_size: clean_byte_size,
        sha256: clean_sha256,
        exif_stripped: true,
    };

    Ok(StrippedPhotoBundle {
        evidence,
        width,
        height,
        original_byte_size: raw_bytes.len() as u64,
        clean_byte_size,
        original_had_metadata_markers,
        remaining_metadata_chunks,
        clean_png_b64: B64_STD.encode(&clean_png_bytes),
        clean_png_bytes,
    })
}

/// Build a synthetic architectural site photo PNG WITH injected `eXIf` + `tEXt` GPS/Owner canary
/// chunks so automated tests and live UI demos can prove physical metadata destruction end-to-end.
pub fn build_demo_site_photo_with_exif_canary() -> Result<Vec<u8>, RealityError> {
    let w = 240u32;
    let h = 160u32;
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let idx = ((y * w + x) * 4) as usize;
            let is_grid = x % 32 == 0 || y % 32 == 0;
            let is_box = ((80..=160).contains(&x) && (y == 48 || y == 112))
                || ((48..=112).contains(&y) && (x == 80 || x == 160));
            let is_crack =
                (56..=104).contains(&y) && (x as i32 - (116 + ((y as i32 - 56) / 6))).abs() <= 1;
            let (r, g, b) = if is_box {
                (240, 184, 92)
            } else if is_crack {
                (255, 143, 134)
            } else if is_grid {
                (58, 58, 63)
            } else {
                let shade = 34 + (((x ^ y) & 15) as u8);
                (shade, shade, shade + 4)
            };
            rgba[idx] = r;
            rgba[idx + 1] = g;
            rgba[idx + 2] = b;
            rgba[idx + 3] = 255;
        }
    }

    let mut clean = Vec::new();
    let encoder = PngEncoder::new(&mut clean);
    encoder
        .write_image(&rgba, w, h, ColorType::Rgba8.into())
        .map_err(|e| RealityError::Image(format!("demo photo encode error: {e}")))?;

    let iend_len = 12usize;
    if clean.len() < iend_len + 8 {
        return Err(RealityError::Image("unexpected short PNG".to_owned()));
    }
    let split = clean.len() - iend_len;
    let mut poisoned = Vec::with_capacity(clean.len() + 256);
    poisoned.extend_from_slice(&clean[..split]);
    append_png_chunk(
        &mut poisoned,
        b"tEXt",
        b"Comment\0GPSLatitude=37.5012N;GPSLongitude=127.0396E;Owner=HanbitSiteDemo;Phone=010-9876-5432",
    );
    append_png_chunk(
        &mut poisoned,
        b"eXIf",
        b"Exif\0\0MM\0*\0\0\0\x08\0\0GPS_CANARY_MUST_BE_ERASED",
    );
    poisoned.extend_from_slice(&clean[split..]);
    Ok(poisoned)
}

fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            if (crc & 1) != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

fn append_png_chunk(out: &mut Vec<u8>, chunk_type: &[u8; 4], data: &[u8]) {
    let len = u32::try_from(data.len()).unwrap_or(0);
    out.extend_from_slice(&len.to_be_bytes());
    let crc_start = out.len();
    out.extend_from_slice(chunk_type);
    out.extend_from_slice(data);
    let crc = crc32_ieee(&out[crc_start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

// ============================================================================
// 2. 3-Anchor Spatial Pin & Drawing Revision Remapping (Rev A -> Rev B)
// ============================================================================

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RoomBox {
    pub room_id: String,
    pub min_uv: [f64; 2],
    pub max_uv: [f64; 2],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SheetTransform2D {
    pub scale_x: f64,
    pub scale_y: f64,
    pub offset_u: f64,
    pub offset_v: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PinRemapReport {
    pub original_pin: SpatialPinV1,
    pub remapped_pin: SpatialPinV1,
    pub delta_uv: [f64; 2],
    pub strategy: String,
    pub world_mm_invariant_note: String,
}

fn is_unit_uv(uv: [f64; 2]) -> bool {
    uv[0].is_finite()
        && uv[1].is_finite()
        && (0.0..=1.0).contains(&uv[0])
        && (0.0..=1.0).contains(&uv[1])
}

fn validate_pin_inputs(pin: &SpatialPinV1) -> Result<(), RealityError> {
    if !is_unit_uv(pin.norm_xy) {
        return Err(RealityError::Invalid(
            "pin.norm_xy must be finite in [0,1]".to_owned(),
        ));
    }
    if let Some(w) = pin.world_mm
        && (!w[0].is_finite() || !w[1].is_finite())
    {
        return Err(RealityError::Invalid(
            "pin.world_mm must be finite".to_owned(),
        ));
    }
    if let Some(ref sa) = pin.semantic_anchor
        && let Some(ruv) = sa.room_rel_uv
        && !is_unit_uv(ruv)
    {
        return Err(RealityError::Invalid(
            "pin.semantic_anchor.room_rel_uv must be finite in [0,1]".to_owned(),
        ));
    }
    Ok(())
}

fn validate_room_boxes(rooms: &[RoomBox]) -> Result<(), RealityError> {
    let mut seen = BTreeSet::new();
    for r in rooms {
        if r.room_id.trim().is_empty() || !seen.insert(r.room_id.as_str()) {
            return Err(RealityError::Invalid(format!(
                "INVALID_ROOM_BOX: empty or duplicate room_id '{}'",
                r.room_id
            )));
        }
        if !is_unit_uv(r.min_uv)
            || !is_unit_uv(r.max_uv)
            || r.min_uv[0] >= r.max_uv[0]
            || r.min_uv[1] >= r.max_uv[1]
        {
            return Err(RealityError::Invalid(format!(
                "INVALID_ROOM_BOX: degenerate or inverted bounds for '{}'",
                r.room_id
            )));
        }
    }
    Ok(())
}

/// Remap a 3-anchor `SpatialPinV1` across drawing revisions (Rev A -> Rev B).
/// Strictly pre-validates pin coordinates, `RoomBox` invariants (`min < max`, unique IDs), and
/// `SheetTransform2D` (`scale > 0`, finite) BEFORE branching (COS 2-8, 2-9, 2-10).
pub fn remap_pin_for_revision(
    pin: &SpatialPinV1,
    new_rev_id: &str,
    new_source_sha256: &str,
    rev_b_rooms: &[RoomBox],
    sheet_transform: Option<&SheetTransform2D>,
) -> Result<PinRemapReport, RealityError> {
    if !arch_schema::is_lower_hex_64(new_source_sha256) {
        return Err(RealityError::Invalid(
            "new_source_sha256 must be 64 lowercase hex chars".to_owned(),
        ));
    }
    validate_pin_inputs(pin)?;
    validate_room_boxes(rev_b_rooms)?;
    if let Some(tr) = sheet_transform
        && (!tr.scale_x.is_finite()
            || !tr.scale_y.is_finite()
            || !tr.offset_u.is_finite()
            || !tr.offset_v.is_finite()
            || tr.scale_x <= 0.0
            || tr.scale_y <= 0.0)
    {
        return Err(RealityError::Invalid(
            "INVALID_SHEET_TRANSFORM: scales must be finite and > 0".to_owned(),
        ));
    }

    let mut updated = pin.clone();
    updated.rev_id = new_rev_id.to_owned();
    updated.source_sha256 = new_source_sha256.to_owned();

    if pin.source_sha256 == new_source_sha256 {
        updated.remap_state = PinRemapState::AnchoredExact;
        return Ok(PinRemapReport {
            original_pin: pin.clone(),
            remapped_pin: updated,
            delta_uv: [0.0, 0.0],
            strategy: "EXACT_SOURCE_SHA256".to_owned(),
            world_mm_invariant_note: "동일 도면 SHA-256 — norm_xy 및 world_mm 불변".to_owned(),
        });
    }

    // Priority 1: Semantic Room Anchor (`room_id` + `room_rel_uv`)
    if let Some(ref sa) = pin.semantic_anchor
        && let (Some(rid), Some(rel_uv)) = (&sa.room_id, sa.room_rel_uv)
    {
        if let Some(room) = rev_b_rooms.iter().find(|r| r.room_id == *rid) {
            let new_u = room.min_uv[0] + rel_uv[0] * (room.max_uv[0] - room.min_uv[0]);
            let new_v = room.min_uv[1] + rel_uv[1] * (room.max_uv[1] - room.min_uv[1]);
            if is_unit_uv([new_u, new_v]) {
                let delta = [new_u - pin.norm_xy[0], new_v - pin.norm_xy[1]];
                updated.norm_xy = [new_u, new_v];
                updated.remap_state = PinRemapState::RemappedAuto;
                return Ok(PinRemapReport {
                    original_pin: pin.clone(),
                    remapped_pin: updated,
                    delta_uv: delta,
                    strategy: format!("SEMANTIC_ROOM_ANCHOR({rid})"),
                    world_mm_invariant_note:
                        "도면 시트 여백 이동 재매핑 — 물리 공간 좌표(world_mm) 및 room_rel_uv 보존"
                            .to_owned(),
                });
            }
            // Existing room mapped out of bounds -> fail closed as orphaned (never fall through!)
            updated.remap_state = PinRemapState::OrphanedNeedsReanchor;
            return Ok(PinRemapReport {
                original_pin: pin.clone(),
                remapped_pin: updated,
                delta_uv: [0.0, 0.0],
                strategy: format!("ROOM_OUT_OF_BOUNDS_ORPHANED({rid})"),
                world_mm_invariant_note: "재매핑 좌표 범위 이탈 — 사람 재고정 필요".to_owned(),
            });
        }
        updated.remap_state = PinRemapState::OrphanedNeedsReanchor;
        return Ok(PinRemapReport {
            original_pin: pin.clone(),
            remapped_pin: updated,
            delta_uv: [0.0, 0.0],
            strategy: format!("ROOM_DELETED_ORPHANED({rid})"),
            world_mm_invariant_note: "대상 실(room_id) 삭제됨 — 사람 재고정 필요".to_owned(),
        });
    }

    // Priority 2: Global sheet affine transform (margin/scale change)
    if let Some(tr) = sheet_transform {
        let new_u = pin.norm_xy[0] * tr.scale_x + tr.offset_u;
        let new_v = pin.norm_xy[1] * tr.scale_y + tr.offset_v;
        if is_unit_uv([new_u, new_v]) {
            let delta = [new_u - pin.norm_xy[0], new_v - pin.norm_xy[1]];
            updated.norm_xy = [new_u, new_v];
            updated.remap_state = PinRemapState::RemappedAuto;
            return Ok(PinRemapReport {
                original_pin: pin.clone(),
                remapped_pin: updated,
                delta_uv: delta,
                strategy: "SHEET_AFFINE_TRANSFORM".to_owned(),
                world_mm_invariant_note: "전역 도면 축척·여백 아핀 보정 — 물리 좌표(world_mm) 보존"
                    .to_owned(),
            });
        }
    }

    updated.remap_state = PinRemapState::OrphanedNeedsReanchor;
    Ok(PinRemapReport {
        original_pin: pin.clone(),
        remapped_pin: updated,
        delta_uv: [0.0, 0.0],
        strategy: "OUT_OF_BOUNDS_ORPHANED".to_owned(),
        world_mm_invariant_note: "자동 재매핑 불가 — 사람 재고정 필요".to_owned(),
    })
}

/// Metadata required to promote a verified `SpatialPinV1` into a sealed `.ccase` v1 record.
#[derive(Clone, Debug)]
pub struct PromotePinMeta<'a> {
    pub case_id: &'a str,
    pub project: &'a str,
    pub title: &'a str,
    pub actor: &'a str,
    pub created_at_rfc3339: &'a str,
    pub drawing_file_name: &'a str,
    pub drawing_byte_size: u64,
}

/// Promote a 3-anchor `SpatialPinV1` (with EXIF-stripped photo) into a sealed `.ccase` v1 record.
pub fn promote_pin_to_ccase(
    pin: SpatialPinV1,
    meta: &PromotePinMeta<'_>,
) -> Result<ChangeCaseV1, RealityError> {
    let mut sources = vec![SourceRef {
        role: SourceRole::BeforePlan,
        file_name: meta.drawing_file_name.to_owned(),
        sha256: pin.source_sha256.clone(),
        byte_size: meta.drawing_byte_size,
        media_type: "application/pdf".to_owned(),
    }];
    for photo in &pin.photos {
        sources.push(SourceRef {
            role: SourceRole::FieldPhoto,
            file_name: photo.name.clone(),
            sha256: photo.sha256.clone(),
            byte_size: photo.byte_size,
            media_type: photo.media_type.clone(),
        });
    }

    let body = ChangeCaseBody {
        format: CCASE_FORMAT.to_owned(),
        case_id: meta.case_id.to_owned(),
        project: meta.project.to_owned(),
        title: meta.title.to_owned(),
        created_at: meta.created_at_rfc3339.to_owned(),
        actor: meta.actor.to_owned(),
        official_notice: OFFICIAL_NOTICE.to_owned(),
        previous_hash: None,
        sources,
        boq_diff: None,
        rule_refs: Vec::new(),
        pins: vec![pin],
        review_state: ReviewState::Open,
        decision: None,
    };
    ChangeCaseV1::seal(body).map_err(|e| RealityError::Schema(e.to_string()))
}

// ============================================================================
// 3. Zero-Knowledge E2EE `#k=` Share Envelope (AES-256-GCM, WebCrypto Native)
// ============================================================================

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RealitySharePayload {
    pub pin: SpatialPinV1,
    pub ccase: ChangeCaseV1,
    pub clean_photo_b64: String,
    pub photo_media_type: String,
    pub requested_change_note: String,
}

/// Public encrypted envelope safe to transmit over untrusted relay/chat links.
/// NEVER contains the `#k=` decryption key, plaintext memo, or raw photo!
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct E2eeShareEnvelope {
    pub format: String,
    pub algorithm: String,
    pub pin_id: String,
    pub rev_id: String,
    /// Non-colliding canonical JSON array AAD: `["archos-reality-e2ee-1", pin_id, rev_id]`
    pub aad: String,
    pub nonce_b64url: String,
    pub ciphertext_b64url: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SealedE2eeShare {
    pub envelope: E2eeShareEnvelope,
    /// 256-bit key encoded as 43-char Base64URL (no padding) for `#k=` URL fragment only!
    pub fragment_key_b64url: String,
    pub share_url_fragment: String,
}

fn build_canonical_aad(pin_id: &str, rev_id: &str) -> Result<String, RealityError> {
    if pin_id.trim().is_empty()
        || pin_id.len() > 64
        || pin_id.chars().any(char::is_control)
        || rev_id.trim().is_empty()
        || rev_id.len() > 64
        || rev_id.chars().any(char::is_control)
    {
        return Err(RealityError::Invalid(
            "INVALID_ENVELOPE_IDS: pin_id and rev_id must be 1..=64 printable chars".to_owned(),
        ));
    }
    // Canonical compact JSON array prevents delimiter-collision attacks like `A`+`B|C` vs `A|B`+`C` (COS 2-5)
    serde_json::to_string(&(REALITY_E2EE_FORMAT, pin_id, rev_id))
        .map_err(|e| RealityError::Crypto(format!("AAD serialize error: {e}")))
}

/// Encrypt a `RealitySharePayload` with a fresh 256-bit OS CSPRNG AES-256-GCM key & 96-bit nonce.
pub fn seal_e2ee_envelope(payload: &RealitySharePayload) -> Result<SealedE2eeShare, RealityError> {
    let mut key_bytes = Zeroizing::new([0u8; 32]);
    let mut nonce_bytes = [0u8; 12];
    getrandom::fill(&mut *key_bytes)
        .map_err(|_| RealityError::Crypto("OS CSPRNG unavailable for AES-256 key".to_owned()))?;
    getrandom::fill(&mut nonce_bytes)
        .map_err(|_| RealityError::Crypto("OS CSPRNG unavailable for GCM nonce".to_owned()))?;

    let plaintext = Zeroizing::new(
        serde_json::to_vec(payload)
            .map_err(|e| RealityError::Crypto(format!("payload serialize error: {e}")))?,
    );
    let aad = build_canonical_aad(&payload.pin.pin_id, &payload.pin.rev_id)?;

    let cipher = Aes256Gcm::new_from_slice(&*key_bytes)
        .map_err(|_| RealityError::Crypto("AES-256-GCM key init error".to_owned()))?;
    let nonce = Nonce::from_slice(&nonce_bytes);
    let ciphertext = cipher
        .encrypt(
            nonce,
            Payload {
                msg: plaintext.as_slice(),
                aad: aad.as_bytes(),
            },
        )
        .map_err(|_| RealityError::Crypto("AES-256-GCM encryption failed".to_owned()))?;

    let fragment_key_b64url = B64_URL.encode(*key_bytes);
    let share_url_fragment = format!("#k={fragment_key_b64url}");
    let envelope = E2eeShareEnvelope {
        format: REALITY_E2EE_FORMAT.to_owned(),
        algorithm: "AES-256-GCM".to_owned(),
        pin_id: payload.pin.pin_id.clone(),
        rev_id: payload.pin.rev_id.clone(),
        aad,
        nonce_b64url: B64_URL.encode(nonce_bytes),
        ciphertext_b64url: B64_URL.encode(ciphertext),
    };

    Ok(SealedE2eeShare {
        envelope,
        fragment_key_b64url,
        share_url_fragment,
    })
}

/// Decrypt, authenticate, and cross-verify inner/outer IDs + `.ccase` integrity on an
/// `E2eeShareEnvelope` using the `#k=` Base64URL key (COS 2-5 & 2-7).
pub fn open_e2ee_envelope(
    envelope: &E2eeShareEnvelope,
    fragment_key_b64url: &str,
) -> Result<RealitySharePayload, RealityError> {
    if envelope.format != REALITY_E2EE_FORMAT || envelope.algorithm != "AES-256-GCM" {
        return Err(RealityError::Crypto(
            "unsupported E2EE envelope format/alg".to_owned(),
        ));
    }
    let expected_aad = build_canonical_aad(&envelope.pin_id, &envelope.rev_id)?;
    if envelope.aad != expected_aad {
        return Err(RealityError::Crypto(
            "AAD_BINDING_MISMATCH: envelope pin_id/rev_id tampered".to_owned(),
        ));
    }

    let clean_key = fragment_key_b64url
        .trim()
        .strip_prefix("#k=")
        .unwrap_or(fragment_key_b64url.trim());
    let key_bytes = Zeroizing::new(
        B64_URL
            .decode(clean_key)
            .map_err(|_| RealityError::Crypto("invalid base64url key".to_owned()))?,
    );
    if key_bytes.len() != 32 {
        return Err(RealityError::Crypto(
            "AES-256 key must be 32 bytes".to_owned(),
        ));
    }
    let nonce_bytes = B64_URL
        .decode(&envelope.nonce_b64url)
        .map_err(|_| RealityError::Crypto("invalid base64url nonce".to_owned()))?;
    if nonce_bytes.len() != 12 {
        return Err(RealityError::Crypto(
            "AES-GCM nonce must be 12 bytes".to_owned(),
        ));
    }
    let ciphertext = B64_URL
        .decode(&envelope.ciphertext_b64url)
        .map_err(|_| RealityError::Crypto("invalid base64url ciphertext".to_owned()))?;

    let cipher = Aes256Gcm::new_from_slice(key_bytes.as_slice())
        .map_err(|_| RealityError::Crypto("AES-256-GCM key init error".to_owned()))?;
    let nonce = Nonce::from_slice(&nonce_bytes);
    let plaintext = Zeroizing::new(
        cipher
            .decrypt(
                nonce,
                Payload {
                    msg: &ciphertext,
                    aad: expected_aad.as_bytes(),
                },
            )
            .map_err(|_| {
                RealityError::Crypto(
                    "E2EE_DECRYPT_AUTH_FAILED: 잘못된 #k= 복호화 키이거나 암호문/AAD가 변조되었습니다"
                        .to_owned(),
                )
            })?,
    );

    let payload: RealitySharePayload = serde_json::from_slice(plaintext.as_slice())
        .map_err(|e| RealityError::Crypto(format!("decrypted payload JSON error: {e}")))?;

    // Cross-verify inner payload IDs match outer authenticated envelope IDs (COS 2-5)!
    if payload.pin.pin_id != envelope.pin_id || payload.pin.rev_id != envelope.rev_id {
        return Err(RealityError::Crypto(
            "INNER_OUTER_ID_MISMATCH: 복호화된 내부 pin_id/rev_id가 외부 봉투와 일치하지 않습니다"
                .to_owned(),
        ));
    }
    // Verify decrypted `.ccase` self-hash integrity
    let ccase_bytes =
        serde_json::to_vec(&payload.ccase).map_err(|e| RealityError::Schema(e.to_string()))?;
    let ver = verify_ccase_json(&ccase_bytes);
    if !ver.valid {
        return Err(RealityError::Schema(format!(
            "DECRYPTED_CCASE_INVALID: {}",
            ver.errors.join(" | ")
        )));
    }
    Ok(payload)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RealityDemoBundle {
    pub is_synthetic_demo_sheet: bool,
    pub sheet_provenance_notice: String,
    pub stripped_photo: StrippedPhotoBundle,
    pub rev_a_pin: SpatialPinV1,
    pub rev_b_remap: PinRemapReport,
    pub ccase: ChangeCaseV1,
    pub ccase_valid: bool,
    pub sealed_share: SealedE2eeShare,
}

/// Run a complete end-to-end `Reality Commit` workflow on synthetic demo data.
pub fn build_demo_reality_commit(
    norm_u: f64,
    norm_v: f64,
    memo: &str,
    created_at_rfc3339: &str,
) -> Result<RealityDemoBundle, RealityError> {
    let u = norm_u.clamp(0.0, 1.0);
    let v = norm_v.clamp(0.0, 1.0);
    let poisoned_photo = build_demo_site_photo_with_exif_canary()?;
    let stripped_photo = strip_exif_and_reencode_png(&poisoned_photo, "현장_3F_칸막이벽_촬영.png")?;

    let rev_a_sha = sha256_hex(b"ARCHOS-SYNTHETIC-DRAWING-A103-REV-A");
    let rev_b_sha = sha256_hex(b"ARCHOS-SYNTHETIC-DRAWING-A103-REV-B-SHIFTED");

    let rel_u = ((u - 0.20) / 0.50).clamp(0.0, 1.0);
    let rel_v = ((v - 0.25) / 0.50).clamp(0.0, 1.0);

    let rev_a_pin = SpatialPinV1 {
        pin_id: "PIN-A103-001".to_owned(),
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
            bcf_viewpoint_guid: Some("a8f1c9b2-3d44-4a51-91f2-archos001".to_owned()),
        }),
        remap_state: PinRemapState::AnchoredExact,
        memo: memo.to_owned(),
        photos: vec![stripped_photo.evidence.clone()],
    };

    let rev_b_rooms = vec![RoomBox {
        room_id: "3F-CORRIDOR".to_owned(),
        min_uv: [0.26, 0.20],
        max_uv: [0.76, 0.70],
    }];
    let rev_b_remap = remap_pin_for_revision(&rev_a_pin, "REV-B", &rev_b_sha, &rev_b_rooms, None)?;

    let ccase = promote_pin_to_ccase(
        rev_a_pin.clone(),
        &PromotePinMeta {
            case_id: "CC-REALITY-A103-01",
            project: "PRJ-2026-DEMO",
            title: "3층 복도 칸막이벽 현장 사진 핀 설계변경 요청 (합성 데모)",
            actor: "site-engineer-local",
            created_at_rfc3339,
            drawing_file_name: "SYNTHETIC_DEMO_A103_RevA.pdf",
            drawing_byte_size: 1_048_576,
        },
    )?;
    let ccase_json = serde_json::to_vec(&ccase).map_err(|e| RealityError::Schema(e.to_string()))?;
    let ccase_valid = verify_ccase_json(&ccase_json).valid;

    let payload = RealitySharePayload {
        pin: rev_a_pin.clone(),
        ccase: ccase.clone(),
        clean_photo_b64: stripped_photo.clean_png_b64.clone(),
        photo_media_type: "image/png".to_owned(),
        requested_change_note: memo.to_owned(),
    };
    let sealed_share = seal_e2ee_envelope(&payload)?;

    Ok(RealityDemoBundle {
        is_synthetic_demo_sheet: true,
        sheet_provenance_notice:
            "합성 데모 도면 기준 시연 패키지입니다(실제 현장 도면 PDF/DXF 바이트 바인딩은 Wave 3 도면 로더 연결 시 대체됩니다)."
                .to_owned(),
        stripped_photo,
        rev_a_pin,
        rev_b_remap,
        ccase,
        ccase_valid,
        sealed_share,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exif_gps_and_text_chunks_physically_destroyed_to_zero_bytes()
    -> Result<(), Box<dyn std::error::Error>> {
        let poisoned = build_demo_site_photo_with_exif_canary()?;
        assert!(detect_input_metadata_markers(&poisoned));
        assert!(count_png_metadata_chunks(&poisoned)? >= 2);

        let stripped = strip_exif_and_reencode_png(&poisoned, "site_gps_leak.png")?;
        assert!(stripped.original_had_metadata_markers);
        assert_eq!(stripped.remaining_metadata_chunks, 0);
        assert!(stripped.evidence.exif_stripped);
        assert_eq!(stripped.width, 240);
        assert_eq!(stripped.height, 160);
        assert_eq!(count_png_metadata_chunks(&stripped.clean_png_bytes)?, 0);
        Ok(())
    }

    #[test]
    fn cos_2_2_idat_bytes_matching_text_never_false_positive()
    -> Result<(), Box<dyn std::error::Error>> {
        // Construct a syntactically valid PNG whose IDAT payload literally contains `tEXt` & `eXIf`!
        let mut synthetic_png = PNG_SIG.to_vec();
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&1u32.to_be_bytes());
        ihdr.extend_from_slice(&1u32.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        append_png_chunk(&mut synthetic_png, b"IHDR", &ihdr);
        append_png_chunk(
            &mut synthetic_png,
            b"IDAT",
            b"random_compressed_tEXt_eXIf_Exif\0\0_bytes",
        );
        append_png_chunk(&mut synthetic_png, b"IEND", &[]);

        // Structural parser MUST see 0 metadata chunks (no false positive on IDAT bytes!)
        assert_eq!(count_png_metadata_chunks(&synthetic_png)?, 0);

        // Now append an ACTUAL `tEXt` chunk before IEND -> MUST detect 1 metadata chunk!
        let split = synthetic_png.len() - 12;
        let mut with_text = synthetic_png[..split].to_vec();
        append_png_chunk(&mut with_text, b"tEXt", b"Comment\0real_metadata");
        with_text.extend_from_slice(&synthetic_png[split..]);
        assert_eq!(count_png_metadata_chunks(&with_text)?, 1);
        Ok(())
    }

    #[test]
    fn decompression_bomb_header_rejected_before_pixel_decode() {
        let mut fake_png = PNG_SIG.to_vec();
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&50_000u32.to_be_bytes());
        ihdr.extend_from_slice(&50_000u32.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        append_png_chunk(&mut fake_png, b"IHDR", &ihdr);
        append_png_chunk(&mut fake_png, b"IEND", &[]);
        assert!(strip_exif_and_reencode_png(&fake_png, "bomb.png").is_err());
    }

    #[test]
    fn cos_2_8_inverted_room_box_and_bad_transform_rejected_fail_closed()
    -> Result<(), Box<dyn std::error::Error>> {
        let demo = build_demo_reality_commit(0.45, 0.50, "테스트 메모", "2026-11-30T11:30:00Z")?;
        let rev_b_sha = sha256_hex(b"REV-B");
        // Inverted min > max MUST fail closed!
        let inverted = vec![RoomBox {
            room_id: "3F-CORRIDOR".to_owned(),
            min_uv: [0.8, 0.8],
            max_uv: [0.2, 0.2],
        }];
        assert!(
            remap_pin_for_revision(&demo.rev_a_pin, "REV-B", &rev_b_sha, &inverted, None).is_err()
        );

        // Zero-area min == max MUST fail closed!
        let zero_area = vec![RoomBox {
            room_id: "3F-CORRIDOR".to_owned(),
            min_uv: [0.5, 0.5],
            max_uv: [0.5, 0.5],
        }];
        assert!(
            remap_pin_for_revision(&demo.rev_a_pin, "REV-B", &rev_b_sha, &zero_area, None).is_err()
        );

        // Non-positive scale transform MUST fail closed!
        let bad_tr = SheetTransform2D {
            scale_x: 0.0,
            scale_y: 1.0,
            offset_u: 0.5,
            offset_v: 0.0,
        };
        assert!(
            remap_pin_for_revision(&demo.rev_a_pin, "REV-B", &rev_b_sha, &[], Some(&bad_tr))
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn three_anchor_pin_remaps_across_rev_b_and_detects_deleted_room()
    -> Result<(), Box<dyn std::error::Error>> {
        let demo = build_demo_reality_commit(
            0.45,
            0.50,
            "3층 복도 칸막이벽 경량스터드 +12㎡ 증량 요청",
            "2026-11-30T11:30:00Z",
        )?;
        assert_eq!(demo.rev_a_pin.remap_state, PinRemapState::AnchoredExact);
        assert_eq!(
            demo.rev_b_remap.remapped_pin.remap_state,
            PinRemapState::RemappedAuto
        );
        assert!((demo.rev_b_remap.delta_uv[0] - 0.06).abs() < 1e-6);
        assert!((demo.rev_b_remap.delta_uv[1] - (-0.05)).abs() < 1e-6);

        let rev_c_sha = sha256_hex(b"REV-C-ROOM-DELETED");
        let orphan = remap_pin_for_revision(&demo.rev_a_pin, "REV-C", &rev_c_sha, &[], None)?;
        assert_eq!(
            orphan.remapped_pin.remap_state,
            PinRemapState::OrphanedNeedsReanchor
        );
        Ok(())
    }

    #[test]
    fn cos_2_5_aad_delimiter_collision_and_tamper_fail_closed()
    -> Result<(), Box<dyn std::error::Error>> {
        // Canonical JSON array AAD CANNOT collide on pipe delimiter!
        let aad1 = build_canonical_aad("A", "B|C")?;
        let aad2 = build_canonical_aad("A|B", "C")?;
        assert_ne!(aad1, aad2);

        let demo = build_demo_reality_commit(
            0.48,
            0.52,
            "방화문 900x2100 힌지 보강 및 실측 사진 첨부",
            "2026-11-30T11:30:00Z",
        )?;
        assert!(demo.ccase_valid);

        let env_json = serde_json::to_string(&demo.sealed_share.envelope)?;
        assert!(!env_json.contains("방화문"));
        assert!(!env_json.contains(&demo.sealed_share.fragment_key_b64url));

        let opened = open_e2ee_envelope(
            &demo.sealed_share.envelope,
            &demo.sealed_share.share_url_fragment,
        )?;
        assert_eq!(opened.pin.pin_id, demo.rev_a_pin.pin_id);

        // Wrong key fails closed
        let wrong_key = B64_URL.encode([0x5Au8; 32]);
        assert!(open_e2ee_envelope(&demo.sealed_share.envelope, &wrong_key).is_err());

        // Swapped pin_id fails closed
        let mut tampered_aad = demo.sealed_share.envelope.clone();
        tampered_aad.pin_id = "PIN-OTHER-999".to_owned();
        assert!(open_e2ee_envelope(&tampered_aad, &demo.sealed_share.fragment_key_b64url).is_err());

        // 1-byte ciphertext flip fails closed
        let mut ct = B64_URL.decode(&demo.sealed_share.envelope.ciphertext_b64url)?;
        ct[0] ^= 0x01;
        let mut tampered_ct = demo.sealed_share.envelope.clone();
        tampered_ct.ciphertext_b64url = B64_URL.encode(ct);
        assert!(open_e2ee_envelope(&tampered_ct, &demo.sealed_share.fragment_key_b64url).is_err());
        Ok(())
    }

    #[test]
    fn track3_svg_ingest_sanitizes_xss_extracts_rooms_calibrates_scale_and_scores_rlvr()
    -> Result<(), Box<dyn std::error::Error>> {
        // 1. Security fail-closed: <script>, onclick=, external https:// href all blocked!
        assert!(parse_and_sanitize_blueprint_svg("<svg><script>alert(1)</script></svg>").is_err());
        assert!(
            parse_and_sanitize_blueprint_svg(
                "<svg><rect onclick='alert(1)' width='10' height='10'/></svg>"
            )
            .is_err()
        );
        assert!(
            parse_and_sanitize_blueprint_svg(
                "<svg><image href='https://evil.example/a.png'/></svg>"
            )
            .is_err()
        );

        // 2. Valid architectural floorplan SVG (with standard W3C xmlns) parses cleanly
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1000 600">
            <rect x="0" y="0" width="1000" height="600" fill="#0D0D0F" />
            <rect x="100" y="100" width="400" height="300" stroke="#9A99FF" fill="none" />
            <text x="150" y="150">3F 복도</text>
            <rect x="500" y="100" width="350" height="300" stroke="#5A5A63" fill="none" />
            <text x="560" y="150">회의실</text>
            <text x="280" y="105">WD-1</text>
            <text x="640" y="105">WD-1</text>
            <text x="500" y="250">AD-1</text>
        </svg>"##;
        let parsed = parse_and_sanitize_blueprint_svg(svg)?;
        assert_eq!(parsed.rooms.len(), 2);
        assert_eq!(parsed.rooms[0].room_id, "3F 복도");
        assert_eq!(parsed.rooms[1].room_id, "회의실");
        assert_eq!(parsed.opening_tag_counts.get("WD-1").copied(), Some(2));
        assert_eq!(parsed.opening_tag_counts.get("AD-1").copied(), Some(1));
        assert!((parsed.orthogonal_line_ratio - 1.0).abs() < 1e-6);

        // 3. 2-Point Scale Calibration (400 svg units = 8000 mm -> 20 mm/unit -> 20,000 x 12,000 mm)
        let cal = calibrate_scale_two_point(parsed.viewbox, [0.1, 0.2], [0.5, 0.2], 8000.0)?;
        assert!((cal.mm_per_svg_unit - 20.0).abs() < 1e-6);
        assert!((cal.sheet_width_mm - 20_000.0).abs() < 1e-6);
        assert!((cal.sheet_height_mm - 12_000.0).abs() < 1e-6);

        // 4. RLVR exact match scores 1.0, skewed/missing candidate scores strictly lower
        let exact = score_svg_candidate(svg, svg);
        assert!(exact.xml_valid && exact.security_clean);
        assert!((exact.rlvr_reward - 1.0).abs() < 1e-6);
        let drifted =
            r#"<svg viewBox="0 0 1000 600"><line x1="100" y1="100" x2="350" y2="210" /></svg>"#;
        let bad = score_svg_candidate(svg, drifted);
        assert!(bad.rlvr_reward < 0.35);

        // 5. Loopback sidecar URL guard blocks localhost (no DNS!), remote hosts, IPv6, arbitrary paths, and query/fragment
        assert!(validate_loopback_sidecar_url(DEFAULT_UNLIMITED_SVG_ENDPOINT).is_ok());
        assert!(
            validate_loopback_sidecar_url("http://localhost:10000/v1/chat/completions").is_err()
        );
        assert!(
            validate_loopback_sidecar_url("https://api.openai.com/v1/chat/completions").is_err()
        );
        assert!(
            validate_loopback_sidecar_url("http://192.168.1.50:10000/v1/chat/completions").is_err()
        );
        assert!(validate_loopback_sidecar_url("http://127.0.0.1:10000/other").is_err());
        assert!(
            validate_loopback_sidecar_url("http://127.0.0.1:10000/v1/chat/completions?x=1")
                .is_err()
        );
        assert!(validate_loopback_sidecar_url("http://[::1]:10000/v1/chat/completions").is_err());

        // 6. COS T3-01..T3-09 regressions: unclosed XML, spaced event attr, transform, animate, empty/dup RLVR
        assert!(parse_and_sanitize_blueprint_svg("<svg><rect></svg>").is_err());
        assert!(
            parse_and_sanitize_blueprint_svg(
                r#"<svg viewBox="0 0 100 100"><rect onclick = "alert(1)" x="10" y="10" width="20" height="20"/></svg>"#
            )
            .is_err()
        );
        assert!(
            parse_and_sanitize_blueprint_svg(
                r#"<svg viewBox="0 0 100 100"><rect transform="rotate(45)" x="10" y="10" width="20" height="20"/></svg>"#
            )
            .is_err()
        );
        assert!(
            parse_and_sanitize_blueprint_svg(
                r#"<svg viewBox="0 0 100 100"><animate attributeName="x" to="10"/></svg>"#
            )
            .is_err()
        );
        let empty_score = score_svg_candidate("<svg></svg>", "<svg></svg>");
        assert!((empty_score.rlvr_reward - 0.0).abs() < 1e-6);
        let dup_rooms = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1000 600">
            <rect x="0" y="0" width="1000" height="600" fill="#0D0D0F" />
            <rect x="100" y="100" width="400" height="300" stroke="#9A99FF" fill="none" />
            <rect x="100" y="100" width="400" height="300" stroke="#9A99FF" fill="none" />
            <rect x="100" y="100" width="400" height="300" stroke="#9A99FF" fill="none" />
            <text x="150" y="150">3F 복도</text>
            <rect x="500" y="100" width="350" height="300" stroke="#5A5A63" fill="none" />
            <text x="560" y="150">회의실</text>
            <text x="280" y="105">WD-1</text>
            <text x="640" y="105">WD-1</text>
            <text x="500" y="250">AD-1</text>
        </svg>"##;
        let dup_score = score_svg_candidate(svg, dup_rooms);
        assert!(
            dup_score.room_bbox_iou < 0.75,
            "duplicate rooms must be penalized by 1:1 bipartite IoU, got {}",
            dup_score.room_bbox_iou
        );
        Ok(())
    }
}
