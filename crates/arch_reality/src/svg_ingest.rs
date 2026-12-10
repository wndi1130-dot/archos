//! Deterministic Architectural SVG Blueprint Parser, Strict Allowlist AST Re-Serializer,
//! 2-Point Scale Calibrator, and RLVR Verifiable Visual Reward Scorer (`svg_ingest.rs`).
//!
//! Hardened against COS 5e9a4ba5 (T3-01..T3-10):
//! - **T3-01 / T3-02 / T3-03**: Replaces string blacklists with a strict well-formed XML tag-stack
//!   parser + **element & attribute ALLOWLIST** (`svg`, `g`, `rect`, `line`, `polygon`, `polyline`,
//!   `text`, `tspan`; rejects `transform`, `style`, `href`, `xlink:href`, `on*`, `url(...)`,
//!   `<script>`, `<animate>`, `<set>`, `<use>`, `<image>`, `<foreignObject>`, `<!DOCTYPE>`,
//!   multiple roots, unclosed tags) AND **re-serializes `sanitized_svg` purely from validated AST**!
//! - **T3-04 / T3-10**: Strict `Result` parsing on `viewBox` and `points` (even count, finite),
//!   caps vertices/segments/rooms/labels, and uses `BTreeMap` counter for duplicate room IDs.
//! - **T3-05 / T3-06**: Coordinate-independent normalized span floor (`>= 0.01`) and finiteness +
//!   physical sheet bounds check on every intermediate/output float in `calibrate_scale_two_point`.
//! - **T3-07 / T3-08 / T3-09**: RLVR scorer rejects structureless SVGs (`0.0`), drops zero-length
//!   lines, performs **one-to-one greedy bipartite matching** for RoomBox IoU (penalizing duplicate
//!   rooms), and evaluates **multiset + spatial proximity** for Korean text & opening label F1.

use crate::{RealityError, RoomBox};
use arch_schema::sha256_hex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const SVG_INGEST_FORMAT: &str = "archos-svg-blueprint-1";
pub const MAX_SVG_BYTES: usize = 8 * 1024 * 1024;
pub(crate) const MAX_SVG_ELEMENTS: usize = 10_000;
pub(crate) const MAX_SVG_DEPTH: usize = 64;
pub(crate) const MAX_SVG_SEGMENTS: usize = 20_000;
pub(crate) const MAX_POLY_VERTICES: usize = 512;
const MAX_SVG_ROOMS: usize = 500;
const MAX_SVG_LABELS: usize = 2_000;
pub(crate) const MAX_LABEL_BYTES: usize = 1024;
const MAX_ROOM_ID_BYTES: usize = 256;
const MAX_SANITIZED_SVG_BYTES: usize = MAX_SVG_BYTES;
pub(crate) const MAX_VIEWBOX_DIM: f64 = 10_000_000.0;
const MAX_SHEET_MM: f64 = 5_000_000.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SvgLineSegment {
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
    pub is_orthogonal: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SvgTextLabel {
    pub text: String,
    pub norm_u: f64,
    pub norm_v: f64,
    pub is_opening_tag: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ParsedBlueprintSvg {
    pub format: String,
    pub svg_sha256: String,
    pub byte_size: usize,
    pub viewbox: [f64; 4],
    pub element_count: usize,
    pub line_count: usize,
    /// Structural line count (`data-cad-role` in `None | Some("room" | "wall")`) when CAD
    /// annotation clutter (`hatch`, `door_swing`, `grid`, etc.) is present alongside walls.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub structural_line_count: Option<usize>,
    pub orthogonal_line_ratio: f64,
    pub rooms: Vec<RoomBox>,
    pub labels: Vec<SvgTextLabel>,
    pub opening_tag_counts: BTreeMap<String, usize>,
    /// Exact normalized polygon area fraction `[0.0, 1.0]` of viewBox area (`width * height`)
    /// computed via Shoelace formula for closed `<polygon>` and single-subpath closed `<path>`
    /// room candidates inside viewBox, keyed by final deduplicated `room_id`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub room_polygon_areas_norm: BTreeMap<String, f64>,
    /// Freshly re-serialized strictly from the validated allowlist AST (never raw user text!).
    pub sanitized_svg: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TwoPointScaleCalibration {
    pub p1_norm_uv: [f64; 2],
    pub p2_norm_uv: [f64; 2],
    pub known_distance_mm: f64,
    pub svg_span_units: f64,
    pub mm_per_svg_unit: f64,
    pub sheet_width_mm: f64,
    pub sheet_height_mm: f64,
    pub mm_per_pixel_at_2048: f64,
    pub takeoff_precision_warning: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SvgRlvrScore {
    pub xml_valid: bool,
    pub security_clean: bool,
    pub orthogonality_score: f64,
    pub room_bbox_iou: f64,
    pub text_label_f1: f64,
    pub rlvr_reward: f64,
    pub diagnostics: Vec<String>,
}

pub(crate) const ALLOWED_SVG_ELEMENTS: [&str; 9] = [
    "svg", "g", "rect", "line", "polygon", "polyline", "path", "text", "tspan",
];

const ALLOWED_STATIC_ATTRS: [&str; 19] = [
    "xmlns",
    "viewbox",
    "width",
    "height",
    "x",
    "y",
    "x1",
    "y1",
    "x2",
    "y2",
    "points",
    "d",
    "fill",
    "stroke",
    "stroke-width",
    "stroke-dasharray",
    "font-size",
    "data-room-id",
    "data-cad-role",
];

pub(crate) fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if c.is_control() && !matches!(c, '\n' | '\r' | '\t') => {}
            c => out.push(c),
        }
    }
    out
}

pub(crate) fn decode_xml_entities_strict(input: &str) -> Result<String, RealityError> {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let Some(semi) = after.find(';') else {
            return Err(RealityError::Invalid(
                "unterminated XML entity reference".to_owned(),
            ));
        };
        let ent = &after[..semi];
        match ent {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            _ if ent.starts_with("#x") || ent.starts_with("#X") => {
                let cp = u32::from_str_radix(&ent[2..], 16)
                    .map_err(|_| RealityError::Invalid("invalid hex XML entity".to_owned()))?;
                let ch = char::from_u32(cp)
                    .ok_or_else(|| RealityError::Invalid("invalid unicode scalar".to_owned()))?;
                out.push(ch);
            }
            _ if ent.starts_with('#') => {
                let cp = ent[1..]
                    .parse::<u32>()
                    .map_err(|_| RealityError::Invalid("invalid decimal XML entity".to_owned()))?;
                let ch = char::from_u32(cp)
                    .ok_or_else(|| RealityError::Invalid("invalid unicode scalar".to_owned()))?;
                out.push(ch);
            }
            _ => {
                return Err(RealityError::Invalid(format!(
                    "SVG_SECURITY_BLOCKED: unknown XML entity '&{ent};'"
                )));
            }
        }
        rest = &after[semi + 1..];
    }
    out.push_str(rest);
    if out.chars().any(|c| {
        (c < ' ' && !matches!(c, '\r' | '\n' | '\t')) || matches!(c, '\u{fffe}' | '\u{ffff}')
    }) {
        return Err(RealityError::Invalid("invalid XML character".into()));
    }
    Ok(out)
}

fn is_safe_color_value(val: &str) -> bool {
    let t = val.trim();
    if t.is_empty() || t.len() > 48 {
        return false;
    }
    let lower = t.to_ascii_lowercase();
    if lower.contains("url(") || lower.contains("expression(") || lower.contains(':') {
        return false;
    }
    if lower == "none" || lower == "currentcolor" || lower == "transparent" {
        return true;
    }
    if let Some(hex) = lower.strip_prefix('#') {
        return matches!(hex.len(), 3 | 4 | 6 | 8) && hex.bytes().all(|b| b.is_ascii_hexdigit());
    }
    if (lower.starts_with("rgb(") || lower.starts_with("rgba(")) && lower.ends_with(')') {
        return lower.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'(' | b')' | b',' | b'.' | b' ' | b'%')
        });
    }
    lower.bytes().all(|b| b.is_ascii_alphabetic())
}

fn is_safe_num_or_unit(val: &str) -> bool {
    let t = val
        .trim()
        .trim_end_matches("px")
        .trim_end_matches("pt")
        .trim();
    t.parse::<f64>()
        .is_ok_and(|v| v.is_finite() && v.abs() <= MAX_VIEWBOX_DIM)
}

fn is_safe_dasharray(val: &str) -> bool {
    let t = val.trim();
    t == "none"
        || (!t.is_empty()
            && t.len() <= 64
            && t.bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b',' | b' ')))
}

fn is_safe_id_value(val: &str) -> bool {
    let t = val.trim();
    !t.is_empty()
        && t.chars().count() <= 80
        && !t
            .chars()
            .any(|c| c.is_control() || matches!(c, '<' | '>' | '"' | '\'' | '&'))
}

/// Compute the exact unsigned area of a 2D polygon using the Shoelace formula.
#[must_use]
pub fn polygon_shoelace_area(points: &[(f64, f64)]) -> f64 {
    if points.len() < 3 {
        return 0.0;
    }
    let mut twice_area = 0.0_f64;
    for i in 0..points.len() {
        let (x0, y0) = points[i];
        let (x1, y1) = points[(i + 1) % points.len()];
        twice_area += x0 * y1 - x1 * y0;
    }
    0.5 * twice_area.abs()
}

fn orient_2d(a: (f64, f64), b: (f64, f64), c: (f64, f64)) -> f64 {
    (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)
}

fn point_on_segment(a: (f64, f64), b: (f64, f64), p: (f64, f64), tol: f64) -> bool {
    p.0 >= a.0.min(b.0) - tol
        && p.0 <= a.0.max(b.0) + tol
        && p.1 >= a.1.min(b.1) - tol
        && p.1 <= a.1.max(b.1) + tol
}

fn segments_intersect_closed(a: (f64, f64), b: (f64, f64), c: (f64, f64), d: (f64, f64)) -> bool {
    let scale = (b.0 - a.0)
        .abs()
        .max((b.1 - a.1).abs())
        .max((d.0 - c.0).abs())
        .max((d.1 - c.1).abs())
        .max(1.0);
    let tol = 1e-9 * scale;
    if a.0.max(b.0) + tol < c.0.min(d.0)
        || c.0.max(d.0) + tol < a.0.min(b.0)
        || a.1.max(b.1) + tol < c.1.min(d.1)
        || c.1.max(d.1) + tol < a.1.min(b.1)
    {
        return false;
    }
    let eps = 1e-9 * scale * scale;
    let o1 = orient_2d(a, b, c);
    let o2 = orient_2d(a, b, d);
    let o3 = orient_2d(c, d, a);
    let o4 = orient_2d(c, d, b);

    if ((o1 > eps && o2 < -eps) || (o1 < -eps && o2 > eps))
        && ((o3 > eps && o4 < -eps) || (o3 < -eps && o4 > eps))
    {
        return true;
    }
    (o1.abs() <= eps && point_on_segment(a, b, c, tol))
        || (o2.abs() <= eps && point_on_segment(a, b, d, tol))
        || (o3.abs() <= eps && point_on_segment(c, d, a, tol))
        || (o4.abs() <= eps && point_on_segment(c, d, b, tol))
}

/// Returns `true` iff `points` forms a closed simple polygon without self-intersections,
/// touching non-adjacent edges, or 180-degree collinear backtrack spikes (Fable P2-07).
#[must_use]
pub fn is_simple_polygon(points: &[(f64, f64)]) -> bool {
    if points.len() < 3 || points.len() > MAX_POLY_VERTICES + 1 {
        return false;
    }
    let mut ring: Vec<(f64, f64)> = Vec::with_capacity(points.len());
    for &(x, y) in points {
        if !x.is_finite() || !y.is_finite() {
            return false;
        }
        if let Some(&(px, py)) = ring.last()
            && (x - px).hypot(y - py) <= 1e-9
        {
            continue;
        }
        ring.push((x, y));
    }
    while ring.len() >= 2 {
        let first = ring[0];
        let last = ring[ring.len() - 1];
        if (first.0 - last.0).hypot(first.1 - last.1) <= 1e-9 {
            ring.pop();
        } else {
            break;
        }
    }
    let n = ring.len();
    if n < 3 {
        return false;
    }
    for i in 0..n {
        let a = ring[i];
        let b = ring[(i + 1) % n];
        let c = ring[(i + 2) % n];
        // Reject antiparallel collinear backtrack spikes (A -> B -> A/mid).
        let u = (b.0 - a.0, b.1 - a.1);
        let v = (c.0 - b.0, c.1 - b.1);
        let scale = u.0.hypot(u.1).max(v.0.hypot(v.1)).max(1.0);
        let cross = u.0 * v.1 - u.1 * v.0;
        let dot = u.0 * v.0 + u.1 * v.1;
        if cross.abs() <= 1e-9 * scale * scale && dot < 0.0 {
            return false;
        }
        for j in (i + 2)..n {
            if i == 0 && j == n - 1 {
                continue;
            }
            let p = ring[j];
            let q = ring[(j + 1) % n];
            if segments_intersect_closed(a, b, p, q) {
                return false;
            }
        }
    }
    true
}

#[derive(Clone, Debug, PartialEq)]
struct PathSubpath {
    points: Vec<(f64, f64)>,
    closed_by_z: bool,
}

fn is_svg_ascii_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0C)
}

fn starts_svg_number(b: u8) -> bool {
    b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.')
}

fn skip_svg_ws(bytes: &[u8], idx: &mut usize) {
    while *idx < bytes.len() && is_svg_ascii_ws(bytes[*idx]) {
        *idx += 1;
    }
}

pub(crate) fn normalize_coord(v: f64, context: &str) -> Result<f64, RealityError> {
    if !v.is_finite() || v.abs() > MAX_VIEWBOX_DIM {
        return Err(RealityError::Invalid(format!(
            "SVG_MALFORMED_PATH: non-finite or out-of-range coordinate in {context}"
        )));
    }
    Ok(if v == 0.0 { 0.0 } else { v })
}

pub(crate) fn parse_svg_path_number(
    raw: &str,
    bytes: &[u8],
    idx: &mut usize,
) -> Result<f64, RealityError> {
    let start = *idx;
    if *idx >= bytes.len() {
        return Err(RealityError::Invalid(
            "SVG_MALFORMED_PATH: unexpected end of path while reading number".to_owned(),
        ));
    }
    if matches!(bytes[*idx], b'+' | b'-') {
        *idx += 1;
    }
    if *idx >= bytes.len() {
        return Err(RealityError::Invalid(
            "SVG_MALFORMED_PATH: dangling sign in path number".to_owned(),
        ));
    }
    if bytes[*idx].is_ascii_digit() {
        while *idx < bytes.len() && bytes[*idx].is_ascii_digit() {
            *idx += 1;
        }
        if *idx < bytes.len() && bytes[*idx] == b'.' {
            *idx += 1;
            let frac_start = *idx;
            while *idx < bytes.len() && bytes[*idx].is_ascii_digit() {
                *idx += 1;
            }
            if *idx == frac_start {
                return Err(RealityError::Invalid(
                    "SVG_MALFORMED_PATH: trailing decimal point without digits".to_owned(),
                ));
            }
        }
    } else if bytes[*idx] == b'.' {
        *idx += 1;
        let frac_start = *idx;
        while *idx < bytes.len() && bytes[*idx].is_ascii_digit() {
            *idx += 1;
        }
        if *idx == frac_start {
            return Err(RealityError::Invalid(
                "SVG_MALFORMED_PATH: standalone decimal point without digits".to_owned(),
            ));
        }
    } else {
        return Err(RealityError::Invalid(format!(
            "SVG_MALFORMED_PATH: expected numeric digit near byte offset {start}"
        )));
    }

    if *idx < bytes.len() && matches!(bytes[*idx], b'e' | b'E') {
        *idx += 1;
        if *idx < bytes.len() && matches!(bytes[*idx], b'+' | b'-') {
            *idx += 1;
        }
        let exp_start = *idx;
        while *idx < bytes.len() && bytes[*idx].is_ascii_digit() {
            *idx += 1;
        }
        if *idx == exp_start {
            return Err(RealityError::Invalid(
                "SVG_MALFORMED_PATH: malformed scientific exponent".to_owned(),
            ));
        }
    }

    let tok = &raw[start..*idx];
    let v = tok
        .parse::<f64>()
        .map_err(|_| RealityError::Invalid(format!("SVG_MALFORMED_PATH: bad number '{tok}'")))?;
    normalize_coord(v, tok)
}

fn parse_svg_path_pair(
    raw: &str,
    bytes: &[u8],
    idx: &mut usize,
) -> Result<(f64, f64), RealityError> {
    let x = parse_svg_path_number(raw, bytes, idx)?;
    skip_svg_ws(bytes, idx);
    if *idx < bytes.len() && bytes[*idx] == b',' {
        *idx += 1;
        skip_svg_ws(bytes, idx);
    }
    let y = parse_svg_path_number(raw, bytes, idx)?;
    Ok((x, y))
}

fn next_repeat_arg_ready(bytes: &[u8], idx: &mut usize) -> Result<bool, RealityError> {
    skip_svg_ws(bytes, idx);
    if *idx >= bytes.len() {
        return Ok(false);
    }
    if bytes[*idx] == b',' {
        *idx += 1;
        skip_svg_ws(bytes, idx);
        if *idx >= bytes.len() || !starts_svg_number(bytes[*idx]) {
            return Err(RealityError::Invalid(
                "SVG_MALFORMED_PATH: dangling or misplaced comma".to_owned(),
            ));
        }
        return Ok(true);
    }
    Ok(starts_svg_number(bytes[*idx]))
}

fn format_canonical_f64(v: f64) -> String {
    let norm = if v == 0.0 { 0.0 } else { v };
    if norm == 0.0 {
        "0".to_owned()
    } else if norm.abs() < 1e-6 {
        format!("{norm:e}")
    } else {
        format!("{norm}")
    }
}

fn parse_linear_path_d(raw: &str) -> Result<Vec<PathSubpath>, RealityError> {
    let bytes = raw.as_bytes();
    let mut idx = 0usize;
    skip_svg_ws(bytes, &mut idx);
    if idx >= bytes.len() {
        return Ok(Vec::new());
    }

    let mut subpaths: Vec<PathSubpath> = Vec::new();
    let mut current: Option<PathSubpath> = None;
    let mut cur = (0.0_f64, 0.0_f64);
    let mut subpath_start = (0.0_f64, 0.0_f64);
    let mut has_started = false;
    let mut total_raw_edges = 0usize;

    let push_vertex = |sp: &mut PathSubpath,
                       pt: (f64, f64),
                       total_raw_edges: &mut usize|
     -> Result<(), RealityError> {
        if sp.points.len() >= MAX_POLY_VERTICES {
            return Err(RealityError::Invalid(format!(
                "SVG path vertex cap exceeded (max {MAX_POLY_VERTICES})"
            )));
        }
        *total_raw_edges += 1;
        if *total_raw_edges > MAX_SVG_SEGMENTS {
            return Err(RealityError::Invalid(format!(
                "SVG segment cap exceeded (max {MAX_SVG_SEGMENTS})"
            )));
        }
        sp.points.push(pt);
        Ok(())
    };

    while idx < bytes.len() {
        skip_svg_ws(bytes, &mut idx);
        if idx >= bytes.len() {
            break;
        }
        let cmd = bytes[idx];
        match cmd {
            b'C' | b'c' | b'S' | b's' | b'Q' | b'q' | b'T' | b't' | b'A' | b'a' => {
                return Err(RealityError::Invalid(format!(
                    "SVG_UNSUPPORTED_PATH_COMMAND: curve/arc command '{}' is not permitted",
                    cmd as char
                )));
            }
            b'M' | b'm' => {
                idx += 1;
                skip_svg_ws(bytes, &mut idx);
                total_raw_edges = total_raw_edges.saturating_add(1);
                if total_raw_edges > MAX_SVG_SEGMENTS {
                    return Err(RealityError::Invalid(
                        "SVG_PATH_CAP_EXCEEDED: linear path segment/subpath count exceeds cap"
                            .to_owned(),
                    ));
                }
                if let Some(prev) = current.take() {
                    subpaths.push(prev);
                }
                let (px, py) = parse_svg_path_pair(raw, bytes, &mut idx)?;
                let start_pt = if cmd == b'm' && has_started {
                    (
                        normalize_coord(cur.0 + px, "relative m x")?,
                        normalize_coord(cur.1 + py, "relative m y")?,
                    )
                } else {
                    (px, py)
                };
                cur = start_pt;
                subpath_start = start_pt;
                has_started = true;
                let mut sp = PathSubpath {
                    points: vec![start_pt],
                    closed_by_z: false,
                };
                while next_repeat_arg_ready(bytes, &mut idx)? {
                    let (lx, ly) = parse_svg_path_pair(raw, bytes, &mut idx)?;
                    let next_pt = if cmd == b'm' {
                        (
                            normalize_coord(cur.0 + lx, "implicit l x")?,
                            normalize_coord(cur.1 + ly, "implicit l y")?,
                        )
                    } else {
                        (lx, ly)
                    };
                    push_vertex(&mut sp, next_pt, &mut total_raw_edges)?;
                    cur = next_pt;
                }
                current = Some(sp);
            }
            b'L' | b'l' | b'H' | b'h' | b'V' | b'v' => {
                if !has_started {
                    return Err(RealityError::Invalid(format!(
                        "SVG_MALFORMED_PATH: path must begin with M/m before '{}'",
                        cmd as char
                    )));
                }
                idx += 1;
                skip_svg_ws(bytes, &mut idx);
                let sp = current.get_or_insert_with(|| PathSubpath {
                    points: vec![cur],
                    closed_by_z: false,
                });
                let mut first = true;
                while first || next_repeat_arg_ready(bytes, &mut idx)? {
                    first = false;
                    let next_pt = match cmd {
                        b'L' => parse_svg_path_pair(raw, bytes, &mut idx)?,
                        b'l' => {
                            let (dx, dy) = parse_svg_path_pair(raw, bytes, &mut idx)?;
                            (
                                normalize_coord(cur.0 + dx, "relative l x")?,
                                normalize_coord(cur.1 + dy, "relative l y")?,
                            )
                        }
                        b'H' => (parse_svg_path_number(raw, bytes, &mut idx)?, cur.1),
                        b'h' => {
                            let dx = parse_svg_path_number(raw, bytes, &mut idx)?;
                            (normalize_coord(cur.0 + dx, "relative h x")?, cur.1)
                        }
                        b'V' => (cur.0, parse_svg_path_number(raw, bytes, &mut idx)?),
                        b'v' => {
                            let dy = parse_svg_path_number(raw, bytes, &mut idx)?;
                            (cur.0, normalize_coord(cur.1 + dy, "relative v y")?)
                        }
                        _ => {
                            return Err(RealityError::Invalid(
                                "SVG_MALFORMED_PATH: unexpected path command".to_owned(),
                            ));
                        }
                    };
                    push_vertex(sp, next_pt, &mut total_raw_edges)?;
                    cur = next_pt;
                }
            }
            b'Z' | b'z' => {
                if !has_started {
                    return Err(RealityError::Invalid(
                        "SVG_MALFORMED_PATH: Z/z before any M/m subpath".to_owned(),
                    ));
                }
                idx += 1;
                if let Some(mut sp) = current.take() {
                    sp.closed_by_z = true;
                    subpaths.push(sp);
                }
                cur = subpath_start;
            }
            other => {
                return Err(RealityError::Invalid(format!(
                    "SVG_MALFORMED_PATH: unexpected token byte 0x{other:02X} at offset {idx}"
                )));
            }
        }
    }
    if let Some(last) = current.take() {
        subpaths.push(last);
    }
    Ok(subpaths)
}

fn serialize_linear_path_subpaths(subpaths: &[PathSubpath]) -> String {
    let mut out = String::new();
    for sp in subpaths {
        if sp.points.len() < 2 {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        let first = sp.points[0];
        out.push_str("M ");
        out.push_str(&format_canonical_f64(first.0));
        out.push(' ');
        out.push_str(&format_canonical_f64(first.1));
        for &(x, y) in &sp.points[1..] {
            out.push_str(" L ");
            out.push_str(&format_canonical_f64(x));
            out.push(' ');
            out.push_str(&format_canonical_f64(y));
        }
        if sp.closed_by_z {
            out.push_str(" Z");
        }
    }
    out
}

pub(crate) fn validate_attr_for_element(
    elem: &str,
    raw_name: &str,
    val: &str,
) -> Result<(String, String), RealityError> {
    let name_lower = raw_name.to_ascii_lowercase();
    if name_lower == "transform" {
        return Err(RealityError::Invalid(
            "SVG_UNSUPPORTED_TRANSFORM: transform 속성은 도면 좌표 왜곡 방지를 위해 현재 차단됩니다(선형 좌표로 평탄화 필요)"
                .to_owned(),
        ));
    }
    if dangerous_attr_value(val) {
        return Err(RealityError::Invalid(format!(
            "SVG_SECURITY_BLOCKED: dangerous value for '{raw_name}'"
        )));
    }
    if name_lower == "id" {
        if !is_safe_id_value(val) {
            return Err(RealityError::Invalid(
                "SVG_SECURITY_BLOCKED: invalid id attribute".to_owned(),
            ));
        }
        return Ok(("id".to_owned(), val.trim().to_owned()));
    }
    if !ALLOWED_STATIC_ATTRS.contains(&name_lower.as_str()) {
        return Err(RealityError::Invalid(format!(
            "SVG_SECURITY_BLOCKED: 허용되지 않은 속성('{raw_name}')이 차단되었습니다"
        )));
    }
    match name_lower.as_str() {
        "data-cad-role" => {
            if matches!(elem, "svg" | "g")
                || !matches!(
                    val,
                    "room"
                        | "wall"
                        | "hatch"
                        | "dimension"
                        | "grid"
                        | "furniture"
                        | "column"
                        | "door_swing"
                        | "opening_tag"
                        | "title"
                )
            {
                return Err(RealityError::Invalid(
                    "SVG_SECURITY_BLOCKED: invalid data-cad-role".into(),
                ));
            }
            Ok((name_lower, val.to_owned()))
        }
        "xmlns" => {
            if elem != "svg" || val.trim() != "http://www.w3.org/2000/svg" {
                return Err(RealityError::Invalid(
                    "SVG_SECURITY_BLOCKED: xmlns는 루트 <svg>의 표준 W3C SVG URI만 허용됩니다"
                        .to_owned(),
                ));
            }
            Ok(("xmlns".to_owned(), "http://www.w3.org/2000/svg".to_owned()))
        }
        "viewbox" => {
            let nums = parse_f64_list_strict(val)?;
            if nums.len() != 4
                || nums[2] <= 0.0
                || nums[3] <= 0.0
                || nums.iter().any(|v| v.abs() > MAX_VIEWBOX_DIM)
            {
                return Err(RealityError::Invalid(
                    "invalid SVG viewBox numbers".to_owned(),
                ));
            }
            Ok((
                "viewBox".to_owned(),
                format!("{} {} {} {}", nums[0], nums[1], nums[2], nums[3]),
            ))
        }
        "points" => {
            let nums = parse_f64_list_strict(val)?;
            if nums.len() < 4 || !nums.len().is_multiple_of(2) || nums.len() / 2 > MAX_POLY_VERTICES
            {
                return Err(RealityError::Invalid(
                    "invalid or oversized polygon/polyline points".to_owned(),
                ));
            }
            Ok(("points".to_owned(), val.trim().to_owned()))
        }
        "d" => {
            if elem != "path" {
                return Err(RealityError::Invalid(format!(
                    "SVG_SECURITY_BLOCKED: 'd' 속성은 <path> 요소에만 허용됩니다(<{elem}> 차단)"
                )));
            }
            let subpaths = parse_linear_path_d(val)?;
            Ok(("d".to_owned(), serialize_linear_path_subpaths(&subpaths)))
        }
        "fill" | "stroke" => {
            if !is_safe_color_value(val) {
                return Err(RealityError::Invalid(format!(
                    "SVG_SECURITY_BLOCKED: unsafe color '{val}'"
                )));
            }
            Ok((name_lower, val.trim().to_owned()))
        }
        "stroke-dasharray" => {
            if !is_safe_dasharray(val) {
                return Err(RealityError::Invalid("invalid stroke-dasharray".to_owned()));
            }
            Ok((name_lower, val.trim().to_owned()))
        }
        "data-room-id" => {
            if !is_safe_id_value(val) {
                return Err(RealityError::Invalid("invalid data-room-id".to_owned()));
            }
            Ok((name_lower, val.trim().to_owned()))
        }
        "width" | "height" | "x" | "y" | "x1" | "y1" | "x2" | "y2" | "stroke-width"
        | "font-size" => {
            if !is_safe_num_or_unit(val) {
                return Err(RealityError::Invalid(format!(
                    "invalid numeric SVG attribute '{raw_name}={val}'"
                )));
            }
            Ok((name_lower, val.trim().to_owned()))
        }
        _ => Err(RealityError::Invalid(format!(
            "SVG_SECURITY_BLOCKED: disallowed attribute '{raw_name}'"
        ))),
    }
}

fn parse_f64_list_strict(raw: &str) -> Result<Vec<f64>, RealityError> {
    let mut out = Vec::new();
    for tok in raw.split(|c: char| c.is_ascii_whitespace() || c == ',') {
        if tok.is_empty() {
            continue;
        }
        let v: f64 = tok
            .parse()
            .map_err(|_| RealityError::Invalid(format!("invalid numeric token '{tok}'")))?;
        if !v.is_finite() || v.abs() > MAX_VIEWBOX_DIM {
            return Err(RealityError::Invalid(format!(
                "non-finite or out-of-range coordinate '{tok}'"
            )));
        }
        if out.len() == 2 * MAX_POLY_VERTICES {
            return Err(RealityError::Invalid(
                "invalid or oversized numeric list".to_owned(),
            ));
        }
        out.push(v);
    }
    Ok(out)
}

pub(crate) fn dangerous_attr_value(val: &str) -> bool {
    let lower = val.to_ascii_lowercase();
    ["javascript:", "vbscript:", "data:", "url("]
        .iter()
        .any(|v| lower.contains(v))
}

pub(crate) type Attributes = Vec<(String, String)>;

pub(crate) fn parse_attrs_with(
    elem: &str,
    mut s: &str,
    validate: impl Fn(&str, &str, &str) -> Result<(String, String), RealityError>,
) -> Result<Attributes, RealityError> {
    let mut attrs = Vec::new();
    let mut seen = BTreeSet::new();
    loop {
        s = s.trim_start();
        if s.is_empty() {
            break;
        }
        let name_end = s
            .find(|c: char| c.is_ascii_whitespace() || c == '=')
            .ok_or_else(|| RealityError::Invalid("malformed SVG XML attribute".to_owned()))?;
        let raw_name = &s[..name_end];
        if raw_name.is_empty() {
            return Err(RealityError::Invalid("empty SVG attribute name".to_owned()));
        }
        s = s[name_end..].trim_start();
        let Some(after_eq) = s.strip_prefix('=') else {
            return Err(RealityError::Invalid(
                "SVG attribute missing '='".to_owned(),
            ));
        };
        s = after_eq.trim_start();
        let quote = s
            .chars()
            .next()
            .filter(|&c| c == '"' || c == '\'')
            .ok_or_else(|| {
                RealityError::Invalid("SVG attribute value must be quoted".to_owned())
            })?;
        let rest = &s[1..];
        let val_end = rest
            .find(quote)
            .ok_or_else(|| RealityError::Invalid("unterminated SVG attribute quote".to_owned()))?;
        if rest[..val_end].contains('<') {
            return Err(RealityError::Invalid(
                "invalid literal '<' in XML attribute".into(),
            ));
        }
        let decoded = decode_xml_entities_strict(&rest[..val_end])?;
        let (k, v) = validate(elem, raw_name, &decoded)?;
        if !seen.insert(k.to_ascii_lowercase()) {
            return Err(RealityError::Invalid(format!(
                "SVG_SECURITY_BLOCKED: duplicate attribute '{k}' on <{elem}>"
            )));
        }
        attrs.push((k, v));
        s = &rest[val_end + 1..];
        if s.starts_with(|c: char| !c.is_ascii_whitespace()) {
            return Err(RealityError::Invalid(
                "missing XML attribute separator".into(),
            ));
        }
    }
    Ok(attrs)
}

pub(crate) fn get_attr<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

fn get_f64_attr(attrs: &[(String, String)], name: &str) -> Option<f64> {
    let raw = get_attr(attrs, name)?;
    raw.trim()
        .trim_end_matches("px")
        .trim_end_matches("pt")
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
}

fn is_line_orthogonal(x1: f64, y1: f64, x2: f64, y2: f64) -> bool {
    let dx = (x2 - x1).abs();
    let dy = (y2 - y1).abs();
    let len = dx.hypot(dy);
    if len <= 1e-9 {
        return false;
    }
    // Within ~1.5 degrees of horizontal or vertical (sin(1.5 deg) ≈ 0.0262)
    (dx / len) <= 0.0262 || (dy / len) <= 0.0262
}

fn point_in_or_on_polygon(pt: (f64, f64), poly: &[(f64, f64)]) -> bool {
    if poly.len() < 3 {
        return false;
    }
    let (px, py) = pt;
    let mut inside = false;
    for i in 0..poly.len() {
        let a = poly[i];
        let b = poly[(i + 1) % poly.len()];
        if point_on_segment(a, b, pt, 1e-7) {
            return true;
        }
        if (a.1 > py) != (b.1 > py) {
            let x_intersect = a.0 + (py - a.1) * (b.0 - a.0) / (b.1 - a.1);
            if px < x_intersect {
                inside = !inside;
            }
        }
    }
    inside
}

#[derive(Clone)]
struct RoomCandidate {
    id: Option<String>,
    explicit: bool,
    min: [f64; 2],
    max: [f64; 2],
    polygon_area: Option<f64>,
    polygon_norm: Option<Vec<(f64, f64)>>,
    source: (usize, usize),
}

impl RoomCandidate {
    fn area(&self) -> f64 {
        self.polygon_area
            .unwrap_or((self.max[0] - self.min[0]) * (self.max[1] - self.min[1]))
    }

    fn sample_points_inside(&self, poly: &[(f64, f64)]) -> bool {
        if let Some(inner_poly) = &self.polygon_norm {
            let Some(&mut_prev) = inner_poly.last() else {
                return false;
            };
            let mut prev = mut_prev;
            for &curr in inner_poly {
                let mid = ((prev.0 + curr.0) * 0.5, (prev.1 + curr.1) * 0.5);
                if !point_in_or_on_polygon(curr, poly) || !point_in_or_on_polygon(mid, poly) {
                    return false;
                }
                prev = curr;
            }
            true
        } else {
            let [u0, v0] = self.min;
            let [u1, v1] = self.max;
            let samples = [
                (u0, v0),
                (u1, v0),
                (u1, v1),
                (u0, v1),
                ((u0 + u1) * 0.5, (v0 + v1) * 0.5),
            ];
            samples
                .into_iter()
                .all(|pt| point_in_or_on_polygon(pt, poly))
        }
    }

    fn contains(&self, inner: &Self) -> bool {
        let aabb = (0..2).all(|i| self.min[i] <= inner.min[i] && inner.max[i] <= self.max[i])
            && (self.min != inner.min || self.max != inner.max);
        aabb && self
            .polygon_norm
            .as_deref()
            .is_none_or(|poly| inner.sample_points_inside(poly))
    }

    fn strictly_contains(&self, inner: &Self) -> bool {
        let aabb = (0..2).all(|i| self.min[i] < inner.min[i] && inner.max[i] < self.max[i]);
        aabb && self
            .polygon_norm
            .as_deref()
            .is_none_or(|poly| inner.sample_points_inside(poly))
    }
}

// Compare original sheet lengths for aspect ratio, but normalize each axis independently
// for the thin-strip threshold. Identical boxes are never each other's parent.
fn plausible_room(explicit: bool, spans: [f64; 2], sheet: [f64; 2]) -> bool {
    let [u, v] = spans;
    let (w, h) = (u * sheet[0], v * sheet[1]);
    u > 0.0
        && v > 0.0
        && (explicit
            || ((0.004..=0.85).contains(&(u * v))
                && u.min(v) >= 0.018
                && w.max(h) < 8.0 * w.min(h)))
}

fn structural_rooms(candidates: Vec<RoomCandidate>) -> Vec<RoomCandidate> {
    let mut shells = vec![false; candidates.len()];
    for (index, outer) in candidates.iter().enumerate().filter(|(_, c)| !c.explicit) {
        let inners: Vec<&RoomCandidate> = candidates
            .iter()
            .filter(|inner| {
                outer.strictly_contains(inner)
                    && (inner.explicit
                        || (inner.area() >= 0.008 && inner.area() >= 0.15 * outer.area()))
            })
            .collect();
        let has_concentric_shell = inners
            .iter()
            .any(|inner| inner.area() >= 0.65 * outer.area());
        let has_disjoint_pair = inners.iter().enumerate().any(|(ai, a)| {
            inners[ai + 1..]
                .iter()
                .any(|b| (a.min != b.min || a.max != b.max) && !a.contains(b) && !b.contains(a))
        });
        if has_concentric_shell || has_disjoint_pair {
            shells[index] = true;
        }
    }
    let keep: Vec<_> = candidates
        .iter()
        .enumerate()
        .map(|(i, inner)| {
            inner.explicit
                || (!shells[i]
                    && !candidates.iter().enumerate().any(|(j, parent)| {
                        !shells[j]
                            && parent.contains(inner)
                            && (inner.area() < 0.008 || inner.area() < 0.15 * parent.area())
                    }))
        })
        .collect();
    candidates
        .into_iter()
        .zip(keep)
        .filter_map(|(c, keep)| keep.then_some(c))
        .collect()
}

fn cad_annotation(text: &str) -> bool {
    let s = text.as_bytes();
    let numeric = |c: &u8| c.is_ascii_digit() || matches!(c, b',' | b'.' | b':' | b'+' | b'-');
    (s.len() == 1 && s[0].is_ascii_alphabetic())
        || (matches!(s.first(), Some(b'X' | b'Y' | b'x' | b'y'))
            && (2..=3).contains(&s.len())
            && s[1..].iter().all(u8::is_ascii_digit))
        || (!s.is_empty() && s.iter().all(numeric))
        || (s.len() > 3
            && matches!(&s[..2], b"GL" | b"FL" | b"SL")
            && matches!(s[2], b'+' | b'-')
            && s[3..].iter().all(numeric))
}

/// Strict allowlist XML parser + AST re-serializer for architectural SVGs (COS T3-01..T3-04, T3-10).
/// NEVER returns raw unparsed user text as `sanitized_svg`!
pub fn parse_and_sanitize_blueprint_svg(
    raw_input: &str,
) -> Result<ParsedBlueprintSvg, RealityError> {
    parse_with_room_sources(raw_input).map(|(parsed, _)| parsed)
}

// The source indices let Stage 1 warn only about curves on an extracted room boundary.
pub(crate) fn parse_with_room_sources(
    raw_input: &str,
) -> Result<(ParsedBlueprintSvg, Vec<(usize, usize)>), RealityError> {
    if raw_input.is_empty() || raw_input.len() > MAX_SVG_BYTES {
        return Err(RealityError::Invalid(format!(
            "SVG 크기가 허용 범위(1B~{MAX_SVG_BYTES}B)를 벗어났습니다"
        )));
    }
    let lower = raw_input.to_ascii_lowercase();
    let Some(start) = lower.find("<svg") else {
        return Err(RealityError::Invalid(
            "SVG 시작 태그(<svg)를 찾지 못했습니다".to_owned(),
        ));
    };
    let Some(end_rel) = lower[start..].rfind("</svg>") else {
        return Err(RealityError::Invalid(
            "SVG 종료 태그(</svg>)가 누락되었습니다".to_owned(),
        ));
    };
    let svg_slice = raw_input[start..start + end_rel + 6].trim();

    let mut stack: Vec<String> = Vec::new();
    let mut root_count = 0usize;
    let mut element_count = 0usize;
    let mut viewbox: Option<[f64; 4]> = None;
    let mut lines: Vec<SvgLineSegment> = Vec::new();
    let mut total_segment_budget = 0usize;
    let mut rect_candidates: Vec<RoomCandidate> = Vec::new();
    let mut labels: Vec<SvgTextLabel> = Vec::new();
    let mut opening_tag_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut reserialized = String::with_capacity(svg_slice.len().min(65536));

    let mut active_text_pos: Option<(f64, f64, bool)> = None;
    let mut eligible_lines = 0;
    let mut orthogonal_lines = 0;
    let mut room_label_indices = Vec::new();
    let mut active_text_buf = String::new();

    let mut pos = 0usize;
    let bytes = svg_slice.as_bytes();
    while pos < bytes.len() {
        if bytes[pos] == b'<' {
            let rest = &svg_slice[pos..];
            if rest.starts_with("<!--") {
                let end = rest
                    .find("-->")
                    .ok_or_else(|| RealityError::Invalid("unterminated XML comment".to_owned()))?;
                pos += end + 3;
                continue;
            }
            if rest.starts_with("<!") || rest.starts_with("<?") {
                return Err(RealityError::Invalid(
                    "SVG_SECURITY_BLOCKED: DTD/ENTITY/PI 선언은 허용되지 않습니다".to_owned(),
                ));
            }
            let mut in_quote: Option<u8> = None;
            let mut gt_rel = None;
            for (offset, &b) in rest.as_bytes().iter().enumerate().skip(1) {
                match in_quote {
                    Some(q) if b == q => in_quote = None,
                    None if b == b'"' || b == b'\'' => in_quote = Some(b),
                    None if b == b'>' => {
                        gt_rel = Some(offset);
                        break;
                    }
                    _ => {}
                }
            }
            let gt = gt_rel
                .ok_or_else(|| RealityError::Invalid("unclosed XML tag in SVG".to_owned()))?;
            let inner = rest[1..gt].trim();
            pos += gt + 1;

            if let Some(close_raw) = inner.strip_prefix('/') {
                let close_name = close_raw.trim().to_ascii_lowercase();
                let expected = stack.pop().ok_or_else(|| {
                    RealityError::Invalid("unexpected SVG closing tag".to_owned())
                })?;
                if expected != close_name {
                    return Err(RealityError::Invalid(format!(
                        "SVG_MALFORMED_XML: expected </{expected}>, got </{close_name}>"
                    )));
                }
                if close_name == "text"
                    && let Some((tx, ty, annotation)) = active_text_pos.take()
                {
                    let trimmed = active_text_buf.trim().to_owned();
                    active_text_buf.clear();
                    if !trimmed.is_empty() {
                        if labels.len() >= MAX_SVG_LABELS {
                            return Err(RealityError::Invalid(format!(
                                "SVG_LABEL_CAP_EXCEEDED: text label count exceeds {MAX_SVG_LABELS}"
                            )));
                        }
                        let [vb_x, vb_y, vb_w, vb_h] =
                            viewbox.unwrap_or([0.0, 0.0, 1000.0, 1000.0]);
                        let annotation = annotation || cad_annotation(&trimmed);
                        let canonical_opening = (!annotation)
                            .then(|| arch_schema::canonicalize_opening_tag(&trimmed))
                            .flatten();
                        let is_opening = canonical_opening.is_some();
                        if let Some(canon) = canonical_opening {
                            *opening_tag_counts.entry(canon).or_insert(0) += 1;
                        }
                        if !annotation && !is_opening {
                            room_label_indices.push(labels.len());
                        }
                        labels.push(SvgTextLabel {
                            text: trimmed,
                            norm_u: ((tx - vb_x) / vb_w).clamp(0.0, 1.0),
                            norm_v: ((ty - vb_y) / vb_h).clamp(0.0, 1.0),
                            is_opening_tag: is_opening,
                        });
                    }
                }
                reserialized.push_str(&format!("</{close_name}>"));
            } else {
                let (body, self_closing) = match inner.strip_suffix('/') {
                    Some(b) => (b.trim_end(), true),
                    None => (inner, false),
                };
                let name_end = body.find(char::is_whitespace).unwrap_or(body.len());
                let elem_name = body[..name_end].to_ascii_lowercase();
                if !ALLOWED_SVG_ELEMENTS.contains(&elem_name.as_str()) {
                    return Err(RealityError::Invalid(format!(
                        "SVG_SECURITY_BLOCKED: 허용되지 않은 요소('<{elem_name}>')가 차단되었습니다"
                    )));
                }
                if stack.is_empty() {
                    if elem_name != "svg" || root_count > 0 {
                        return Err(RealityError::Invalid(
                            "SVG_MALFORMED_XML: 단일 루트 <svg> 요소만 허용됩니다".to_owned(),
                        ));
                    }
                    root_count += 1;
                } else if elem_name == "svg" {
                    return Err(RealityError::Invalid(
                        "SVG_SECURITY_BLOCKED: 중첩 <svg> 요소는 허용되지 않습니다".to_owned(),
                    ));
                }

                element_count += 1;
                if element_count > MAX_SVG_ELEMENTS {
                    return Err(RealityError::Invalid(format!(
                        "SVG 요소 수가 상한({MAX_SVG_ELEMENTS})을 초과했습니다"
                    )));
                }
                let attrs =
                    parse_attrs_with(&elem_name, &body[name_end..], validate_attr_for_element)?;

                // Re-serialize strictly from validated AST
                reserialized.push('<');
                reserialized.push_str(&elem_name);
                for (k, v) in &attrs {
                    reserialized.push(' ');
                    reserialized.push_str(k);
                    reserialized.push_str("=\"");
                    reserialized.push_str(&xml_escape(v));
                    reserialized.push('"');
                }
                if self_closing {
                    reserialized.push_str("/>");
                } else {
                    if stack.len() >= MAX_SVG_DEPTH {
                        return Err(RealityError::Invalid(
                            "SVG nesting depth limit exceeded".to_owned(),
                        ));
                    }
                    stack.push(elem_name.clone());
                    reserialized.push('>');
                }

                if elem_name == "svg" {
                    let vb = if let Some(vb_str) = get_attr(&attrs, "viewBox") {
                        let n = parse_f64_list_strict(vb_str)?;
                        [n[0], n[1], n[2], n[3]]
                    } else {
                        let w = get_f64_attr(&attrs, "width")
                            .filter(|&v| v > 0.0)
                            .unwrap_or(1000.0);
                        let h = get_f64_attr(&attrs, "height")
                            .filter(|&v| v > 0.0)
                            .unwrap_or(1000.0);
                        [0.0, 0.0, w, h]
                    };
                    viewbox = Some(vb);
                }

                let [vb_x, vb_y, vb_w, vb_h] = viewbox.unwrap_or([0.0, 0.0, 1000.0, 1000.0]);
                let min_seg_len = 1e-4 * vb_w.max(vb_h);
                let norm_u = |x: f64| ((x - vb_x) / vb_w).clamp(0.0, 1.0);
                let norm_v = |y: f64| ((y - vb_y) / vb_h).clamp(0.0, 1.0);
                let role = get_attr(&attrs, "data-cad-role");
                let room_role = matches!(role, None | Some("room"));
                let explicit = get_attr(&attrs, "data-room-id").is_some() || role == Some("room");
                let accepts_room =
                    |u: f64, v: f64| room_role && plausible_room(explicit, [u, v], [vb_w, vb_h]);
                let make_candidate =
                    |min, max, polygon_area, polygon_norm, subpath| RoomCandidate {
                        id: get_attr(&attrs, "data-room-id")
                            .or_else(|| get_attr(&attrs, "id"))
                            .map(str::to_owned),
                        explicit,
                        min,
                        max,
                        polygon_area,
                        polygon_norm,
                        source: (element_count, subpath),
                    };
                let line_start = lines.len();

                match elem_name.as_str() {
                    "line" => {
                        if let (Some(x1), Some(y1), Some(x2), Some(y2)) = (
                            get_f64_attr(&attrs, "x1"),
                            get_f64_attr(&attrs, "y1"),
                            get_f64_attr(&attrs, "x2"),
                            get_f64_attr(&attrs, "y2"),
                        ) && (x2 - x1).hypot(y2 - y1) > min_seg_len
                        {
                            total_segment_budget += 1;
                            if lines.len() >= MAX_SVG_SEGMENTS
                                || total_segment_budget > MAX_SVG_SEGMENTS
                            {
                                return Err(RealityError::Invalid(
                                    "SVG segment cap exceeded".to_owned(),
                                ));
                            }
                            lines.push(SvgLineSegment {
                                x1,
                                y1,
                                x2,
                                y2,
                                is_orthogonal: is_line_orthogonal(x1, y1, x2, y2),
                            });
                        }
                    }
                    "rect" => {
                        let x = get_f64_attr(&attrs, "x").unwrap_or(0.0);
                        let y = get_f64_attr(&attrs, "y").unwrap_or(0.0);
                        if let (Some(w), Some(h)) = (
                            get_f64_attr(&attrs, "width"),
                            get_f64_attr(&attrs, "height"),
                        ) && w > min_seg_len
                            && h > min_seg_len
                        {
                            let u0 = norm_u(x);
                            let v0 = norm_v(y);
                            let u1 = norm_u(x + w);
                            let v1 = norm_v(y + h);
                            let area_frac = (u1 - u0) * (v1 - v0);
                            if accepts_room(u1 - u0, v1 - v0) {
                                if rect_candidates.len() >= MAX_SVG_ROOMS {
                                    return Err(RealityError::Invalid(
                                        "SVG room cap exceeded".to_owned(),
                                    ));
                                }
                                rect_candidates.push(make_candidate(
                                    [u0, v0],
                                    [u1, v1],
                                    None,
                                    None,
                                    0,
                                ));
                            }
                            if area_frac <= 0.85 {
                                if lines.len() + 4 > MAX_SVG_SEGMENTS {
                                    return Err(RealityError::Invalid(
                                        "SVG segment cap exceeded".to_owned(),
                                    ));
                                }
                                lines.push(SvgLineSegment {
                                    x1: x,
                                    y1: y,
                                    x2: x + w,
                                    y2: y,
                                    is_orthogonal: true,
                                });
                                lines.push(SvgLineSegment {
                                    x1: x + w,
                                    y1: y,
                                    x2: x + w,
                                    y2: y + h,
                                    is_orthogonal: true,
                                });
                                lines.push(SvgLineSegment {
                                    x1: x + w,
                                    y1: y + h,
                                    x2: x,
                                    y2: y + h,
                                    is_orthogonal: true,
                                });
                                lines.push(SvgLineSegment {
                                    x1: x,
                                    y1: y + h,
                                    x2: x,
                                    y2: y,
                                    is_orthogonal: true,
                                });
                            }
                        }
                    }
                    "polygon" | "polyline" => {
                        if let Some(pts_str) = get_attr(&attrs, "points") {
                            let nums = parse_f64_list_strict(pts_str)?;
                            let pairs: Vec<(f64, f64)> = nums
                                .as_chunks::<2>()
                                .0
                                .iter()
                                .map(|&[x, y]| (x, y))
                                .collect();
                            let mut min_x = f64::INFINITY;
                            let mut min_y = f64::INFINITY;
                            let mut max_x = f64::NEG_INFINITY;
                            let mut max_y = f64::NEG_INFINITY;
                            for w in pairs.windows(2) {
                                if (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1) > min_seg_len {
                                    if lines.len() >= MAX_SVG_SEGMENTS {
                                        return Err(RealityError::Invalid(
                                            "SVG segment cap exceeded".to_owned(),
                                        ));
                                    }
                                    lines.push(SvgLineSegment {
                                        x1: w[0].0,
                                        y1: w[0].1,
                                        x2: w[1].0,
                                        y2: w[1].1,
                                        is_orthogonal: is_line_orthogonal(
                                            w[0].0, w[0].1, w[1].0, w[1].1,
                                        ),
                                    });
                                }
                            }
                            if elem_name == "polygon" && pairs.len() >= 3 {
                                let first = pairs[0];
                                let last = pairs[pairs.len() - 1];
                                if (first.0 - last.0).hypot(first.1 - last.1) > min_seg_len {
                                    if lines.len() >= MAX_SVG_SEGMENTS {
                                        return Err(RealityError::Invalid(
                                            "SVG segment cap exceeded".to_owned(),
                                        ));
                                    }
                                    lines.push(SvgLineSegment {
                                        x1: last.0,
                                        y1: last.1,
                                        x2: first.0,
                                        y2: first.1,
                                        is_orthogonal: is_line_orthogonal(
                                            last.0, last.1, first.0, first.1,
                                        ),
                                    });
                                }
                                for &(px, py) in &pairs {
                                    min_x = min_x.min(px);
                                    min_y = min_y.min(py);
                                    max_x = max_x.max(px);
                                    max_y = max_y.max(py);
                                }
                                let u0 = norm_u(min_x);
                                let v0 = norm_v(min_y);
                                let u1 = norm_u(max_x);
                                let v1 = norm_v(max_y);
                                let area_frac = (u1 - u0) * (v1 - v0);
                                if accepts_room(u1 - u0, v1 - v0) {
                                    if rect_candidates.len() >= MAX_SVG_ROOMS {
                                        return Err(RealityError::Invalid(
                                            "SVG room cap exceeded".to_owned(),
                                        ));
                                    }
                                    let in_vb = min_x >= vb_x - 1e-6
                                        && max_x <= vb_x + vb_w + 1e-6
                                        && min_y >= vb_y - 1e-6
                                        && max_y <= vb_y + vb_h + 1e-6;
                                    let raw_poly_norm =
                                        polygon_shoelace_area(&pairs) / (vb_w * vb_h);
                                    let poly_norm = if in_vb
                                        && is_simple_polygon(&pairs)
                                        && raw_poly_norm.is_finite()
                                        && raw_poly_norm > 0.0
                                        && raw_poly_norm <= area_frac + 1e-6
                                    {
                                        Some(raw_poly_norm.min(area_frac))
                                    } else {
                                        None
                                    };
                                    let poly_pts = poly_norm.map(|_| {
                                        pairs
                                            .iter()
                                            .map(|&(px, py)| (norm_u(px), norm_v(py)))
                                            .collect::<Vec<_>>()
                                    });
                                    rect_candidates.push(make_candidate(
                                        [u0, v0],
                                        [u1, v1],
                                        poly_norm,
                                        poly_pts,
                                        0,
                                    ));
                                }
                            }
                        }
                    }
                    "path" => {
                        if let Some(d_str) = get_attr(&attrs, "d") {
                            let subpaths = parse_linear_path_d(d_str)?;
                            let closed_subpath_count = subpaths
                                .iter()
                                .filter(|sp| {
                                    sp.points.len() >= 3
                                        && (sp.closed_by_z
                                            || (sp.points.len() >= 4
                                                && (sp.points[0].0
                                                    - sp.points[sp.points.len() - 1].0)
                                                    .hypot(
                                                        sp.points[0].1
                                                            - sp.points[sp.points.len() - 1].1,
                                                    )
                                                    <= 1e-6))
                                })
                                .count();
                            for (subpath, sp) in subpaths.into_iter().enumerate() {
                                if sp.points.len() < 2 {
                                    continue;
                                }
                                let first = sp.points[0];
                                let last = sp.points[sp.points.len() - 1];
                                let coincident = (first.0 - last.0).hypot(first.1 - last.1) <= 1e-6;
                                let closing_edge = sp.closed_by_z && !coincident;
                                let raw_edges = (sp.points.len() - 1) + usize::from(closing_edge);
                                total_segment_budget += raw_edges;
                                if total_segment_budget > MAX_SVG_SEGMENTS {
                                    return Err(RealityError::Invalid(
                                        "SVG segment cap exceeded".to_owned(),
                                    ));
                                }
                                for w in sp.points.windows(2) {
                                    if (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1) > min_seg_len {
                                        if lines.len() >= MAX_SVG_SEGMENTS {
                                            return Err(RealityError::Invalid(
                                                "SVG segment cap exceeded".to_owned(),
                                            ));
                                        }
                                        lines.push(SvgLineSegment {
                                            x1: w[0].0,
                                            y1: w[0].1,
                                            x2: w[1].0,
                                            y2: w[1].1,
                                            is_orthogonal: is_line_orthogonal(
                                                w[0].0, w[0].1, w[1].0, w[1].1,
                                            ),
                                        });
                                    }
                                }
                                if closing_edge
                                    && (first.0 - last.0).hypot(first.1 - last.1) > min_seg_len
                                {
                                    if lines.len() >= MAX_SVG_SEGMENTS {
                                        return Err(RealityError::Invalid(
                                            "SVG segment cap exceeded".to_owned(),
                                        ));
                                    }
                                    lines.push(SvgLineSegment {
                                        x1: last.0,
                                        y1: last.1,
                                        x2: first.0,
                                        y2: first.1,
                                        is_orthogonal: is_line_orthogonal(
                                            last.0, last.1, first.0, first.1,
                                        ),
                                    });
                                }

                                let is_closed =
                                    sp.closed_by_z || (sp.points.len() >= 4 && coincident);
                                if is_closed && sp.points.len() >= 3 {
                                    let poly_area = polygon_shoelace_area(&sp.points);
                                    if poly_area > 1e-6 {
                                        let mut min_x = f64::INFINITY;
                                        let mut min_y = f64::INFINITY;
                                        let mut max_x = f64::NEG_INFINITY;
                                        let mut max_y = f64::NEG_INFINITY;
                                        for &(px, py) in &sp.points {
                                            min_x = min_x.min(px);
                                            min_y = min_y.min(py);
                                            max_x = max_x.max(px);
                                            max_y = max_y.max(py);
                                        }
                                        let u0 = norm_u(min_x);
                                        let v0 = norm_v(min_y);
                                        let u1 = norm_u(max_x);
                                        let v1 = norm_v(max_y);
                                        let area_frac = (u1 - u0) * (v1 - v0);
                                        if accepts_room(u1 - u0, v1 - v0) {
                                            if rect_candidates.len() >= MAX_SVG_ROOMS {
                                                return Err(RealityError::Invalid(
                                                    "SVG room cap exceeded".to_owned(),
                                                ));
                                            }
                                            let in_vb = min_x >= vb_x - 1e-6
                                                && max_x <= vb_x + vb_w + 1e-6
                                                && min_y >= vb_y - 1e-6
                                                && max_y <= vb_y + vb_h + 1e-6;
                                            let raw_poly_norm = poly_area / (vb_w * vb_h);
                                            let poly_norm = if closed_subpath_count == 1
                                                && in_vb
                                                && is_simple_polygon(&sp.points)
                                                && raw_poly_norm.is_finite()
                                                && raw_poly_norm > 0.0
                                                && raw_poly_norm <= area_frac + 1e-6
                                            {
                                                Some(raw_poly_norm.min(area_frac))
                                            } else {
                                                None
                                            };
                                            let poly_pts = poly_norm.map(|_| {
                                                sp.points
                                                    .iter()
                                                    .map(|&(px, py)| (norm_u(px), norm_v(py)))
                                                    .collect::<Vec<_>>()
                                            });
                                            rect_candidates.push(make_candidate(
                                                [u0, v0],
                                                [u1, v1],
                                                poly_norm,
                                                poly_pts,
                                                subpath,
                                            ));
                                        }
                                    }
                                }
                            }
                        }
                    }
                    "text" if !self_closing => {
                        let tx = get_f64_attr(&attrs, "x").unwrap_or(vb_x);
                        let ty = get_f64_attr(&attrs, "y").unwrap_or(vb_y);
                        active_text_pos =
                            Some((tx, ty, !matches!(role, None | Some("room" | "opening_tag"))));
                        active_text_buf.clear();
                    }
                    "tspan" if !self_closing => {
                        if let Some((tx, ty, annotation)) = active_text_pos.as_mut() {
                            if active_text_buf.trim().is_empty() {
                                if let Some(x) = get_f64_attr(&attrs, "x") {
                                    *tx = x;
                                }
                                if let Some(y) = get_f64_attr(&attrs, "y") {
                                    *ty = y;
                                }
                            }
                            if !matches!(role, None | Some("room" | "opening_tag")) {
                                *annotation = true;
                            }
                        }
                    }
                    _ => {}
                }
                if matches!(role, None | Some("room" | "wall")) {
                    eligible_lines += lines.len() - line_start;
                    orthogonal_lines += lines[line_start..]
                        .iter()
                        .filter(|l| l.is_orthogonal)
                        .count();
                }
            }
        } else {
            let next_lt = svg_slice[pos..].find('<').map_or(bytes.len(), |r| pos + r);
            let txt = decode_xml_entities_strict(&svg_slice[pos..next_lt])?;
            pos = next_lt;
            if active_text_pos.is_some() {
                // COS Audit #5 P1-01 / P2-05: cap label size and escaped output BEFORE cloning/appending.
                if active_text_buf.len().saturating_add(txt.len()) > MAX_LABEL_BYTES {
                    return Err(RealityError::Invalid(format!(
                        "SVG_LABEL_TOO_LARGE: text label exceeds {MAX_LABEL_BYTES} bytes"
                    )));
                }
                let escaped = xml_escape(&txt);
                if reserialized.len().saturating_add(escaped.len()) > MAX_SANITIZED_SVG_BYTES {
                    return Err(RealityError::Invalid(format!(
                        "SVG_SANITIZED_OUTPUT_TOO_LARGE: sanitized output exceeds {MAX_SANITIZED_SVG_BYTES} bytes"
                    )));
                }
                active_text_buf.push_str(&txt);
                reserialized.push_str(&escaped);
            } else if !txt.trim().is_empty() {
                // Only preserve whitespace outside <text>/<tspan>
                return Err(RealityError::Invalid(
                    "SVG_MALFORMED_XML: unexpected stray text outside <text> element".to_owned(),
                ));
            }
        }
        if reserialized.len() > MAX_SANITIZED_SVG_BYTES {
            return Err(RealityError::Invalid(format!(
                "SVG_SANITIZED_OUTPUT_TOO_LARGE: sanitized output exceeds {MAX_SANITIZED_SVG_BYTES} bytes"
            )));
        }
    }

    if !stack.is_empty() || root_count != 1 {
        return Err(RealityError::Invalid(format!(
            "SVG_MALFORMED_XML: unclosed tags [{}]",
            stack.join(", ")
        )));
    }

    let final_vb = viewbox.ok_or_else(|| RealityError::Invalid("missing <svg> root".to_owned()))?;

    // Map room boxes with collision-free deduplication (COS T3-10 + Fable P2-08)
    let mut rooms = Vec::with_capacity(rect_candidates.len());
    let mut room_polygon_areas_norm: BTreeMap<String, f64> = BTreeMap::new();
    let mut used_room_ids: BTreeSet<String> = BTreeSet::new();
    let mut room_sources = Vec::new();
    for (idx, candidate) in structural_rooms(rect_candidates).into_iter().enumerate() {
        let RoomCandidate {
            id: explicit_id,
            min: min_uv,
            max: max_uv,
            polygon_area: poly_norm,
            source,
            ..
        } = candidate;
        room_sources.push(source);
        let matched_label = room_label_indices
            .iter()
            .map(|&i| &labels[i])
            .find(|lbl| {
                !lbl.is_opening_tag
                    && lbl.text.len() <= MAX_ROOM_ID_BYTES
                    && lbl.norm_u >= min_uv[0] - 0.02
                    && lbl.norm_u <= max_uv[0] + 0.02
                    && lbl.norm_v >= min_uv[1] - 0.02
                    && lbl.norm_v <= max_uv[1] + 0.02
            })
            .map(|lbl| lbl.text.clone());

        let base_id = explicit_id
            .or(matched_label)
            .unwrap_or_else(|| format!("ROOM-{:02}", idx + 1));
        if base_id.len() > MAX_ROOM_ID_BYTES {
            return Err(RealityError::Invalid(format!(
                "SVG_ROOM_ID_TOO_LARGE: room_id exceeds {MAX_ROOM_ID_BYTES} bytes"
            )));
        }
        let room_id = if used_room_ids.insert(base_id.clone()) {
            base_id
        } else {
            let mut suffix = 2usize;
            loop {
                let candidate = format!("{base_id}-{suffix}");
                if candidate.len() > MAX_ROOM_ID_BYTES {
                    return Err(RealityError::Invalid(format!(
                        "SVG_ROOM_ID_TOO_LARGE: deduplicated room_id exceeds {MAX_ROOM_ID_BYTES} bytes"
                    )));
                }
                if used_room_ids.insert(candidate.clone()) {
                    break candidate;
                }
                suffix += 1;
            }
        };
        if let Some(area_norm) = poly_norm {
            room_polygon_areas_norm.insert(room_id.clone(), area_norm);
        }
        rooms.push(RoomBox {
            room_id,
            min_uv,
            max_uv,
        });
    }

    let line_count = lines.len();
    // COS T3-07: empty SVG with 0 structural lines gets 0.0 orthogonality (NEVER 1.0!)
    let orthogonal_line_ratio = if eligible_lines == 0 {
        0.0
    } else {
        (orthogonal_lines as f64) / (eligible_lines as f64)
    };

    Ok((
        ParsedBlueprintSvg {
            format: SVG_INGEST_FORMAT.to_owned(),
            svg_sha256: sha256_hex(reserialized.as_bytes()),
            byte_size: reserialized.len(),
            viewbox: final_vb,
            element_count,
            line_count,
            structural_line_count: (eligible_lines != line_count).then_some(eligible_lines),
            orthogonal_line_ratio,
            rooms,
            labels,
            opening_tag_counts,
            room_polygon_areas_norm,
            sanitized_svg: reserialized,
        },
        room_sources,
    ))
}

/// Calibrate real-world physical millimeters from two user-clicked normalized points on an SVG
/// blueprint and one known dimension line (`known_distance_mm`) — hardened against COS T3-05/T3-06.
pub fn calibrate_scale_two_point(
    viewbox: [f64; 4],
    p1_norm_uv: [f64; 2],
    p2_norm_uv: [f64; 2],
    known_distance_mm: f64,
) -> Result<TwoPointScaleCalibration, RealityError> {
    let [_, _, vb_w, vb_h] = viewbox;
    if !vb_w.is_finite()
        || !vb_h.is_finite()
        || !(1.0..=MAX_VIEWBOX_DIM).contains(&vb_w)
        || !(1.0..=MAX_VIEWBOX_DIM).contains(&vb_h)
    {
        return Err(RealityError::Invalid(
            "SVG viewBox dimensions must be finite in [1, 1e7]".to_owned(),
        ));
    }
    if !known_distance_mm.is_finite() || !(10.0..=MAX_SHEET_MM).contains(&known_distance_mm) {
        return Err(RealityError::Invalid(
            "known_distance_mm must be finite in [10mm, 5,000,000mm]".to_owned(),
        ));
    }
    for &[u, v] in &[p1_norm_uv, p2_norm_uv] {
        if !u.is_finite()
            || !v.is_finite()
            || !(0.0..=1.0).contains(&u)
            || !(0.0..=1.0).contains(&v)
        {
            return Err(RealityError::Invalid(
                "calibration points must be finite in [0, 1]".to_owned(),
            ));
        }
    }
    // COS T3-06: coordinate-system-independent normalized span floor (>= 1% of sheet)
    let norm_span = (p2_norm_uv[0] - p1_norm_uv[0]).hypot(p2_norm_uv[1] - p1_norm_uv[1]);
    if !norm_span.is_finite() || norm_span < 0.01 {
        return Err(RealityError::Invalid(
            "두 기준점이 너무 가깝습니다(도면 폭의 1% 이상 떨어진 치수선 양 끝을 클릭하세요)."
                .to_owned(),
        ));
    }
    let dx = (p2_norm_uv[0] - p1_norm_uv[0]) * vb_w;
    let dy = (p2_norm_uv[1] - p1_norm_uv[1]) * vb_h;
    let svg_span_units = dx.hypot(dy);
    if !svg_span_units.is_finite() || svg_span_units <= 0.0 {
        return Err(RealityError::Invalid(
            "invalid SVG calibration span".to_owned(),
        ));
    }
    let mm_per_svg_unit = known_distance_mm / svg_span_units;
    let sheet_width_mm = vb_w * mm_per_svg_unit;
    let sheet_height_mm = vb_h * mm_per_svg_unit;
    let max_dim_mm = sheet_width_mm.max(sheet_height_mm);
    let mm_per_pixel_at_2048 = max_dim_mm / 2048.0;

    // COS T3-05: verify ALL derived physical metrics are finite and physically plausible!
    if !mm_per_svg_unit.is_finite()
        || mm_per_svg_unit <= 0.0
        || !sheet_width_mm.is_finite()
        || !sheet_height_mm.is_finite()
        || !mm_per_pixel_at_2048.is_finite()
        || max_dim_mm > MAX_SHEET_MM
    {
        return Err(RealityError::Invalid(
            "SCALE_OUT_OF_PHYSICAL_BOUNDS: 계산된 도면 물리 크기가 유효 범위(5km)를 초과했습니다"
                .to_owned(),
        ));
    }

    let takeoff_precision_warning = if mm_per_pixel_at_2048 > 10.0 {
        Some(format!(
            "2048px 래스터 기준 1픽셀 ≈ {:.1}mm입니다. 위치 핀·시각 검토용으로 적합하며, 세움터 0.01㎡·정밀 물량 산출은 원본 CAD(DXF) 또는 표기 치수 검증을 병행하세요.",
            mm_per_pixel_at_2048
        ))
    } else {
        None
    };

    Ok(TwoPointScaleCalibration {
        p1_norm_uv,
        p2_norm_uv,
        known_distance_mm,
        svg_span_units,
        mm_per_svg_unit,
        sheet_width_mm,
        sheet_height_mm,
        mm_per_pixel_at_2048,
        takeoff_precision_warning,
    })
}

fn rect_iou(a: &RoomBox, b: &RoomBox) -> f64 {
    let ix0 = a.min_uv[0].max(b.min_uv[0]);
    let iy0 = a.min_uv[1].max(b.min_uv[1]);
    let ix1 = a.max_uv[0].min(b.max_uv[0]);
    let iy1 = a.max_uv[1].min(b.max_uv[1]);
    let iw = (ix1 - ix0).max(0.0);
    let ih = (iy1 - iy0).max(0.0);
    let inter = iw * ih;
    let area_a = (a.max_uv[0] - a.min_uv[0]).max(0.0) * (a.max_uv[1] - a.min_uv[1]).max(0.0);
    let area_b = (b.max_uv[0] - b.min_uv[0]).max(0.0) * (b.max_uv[1] - b.min_uv[1]).max(0.0);
    let union = area_a + area_b - inter;
    if union <= 1e-12 { 0.0 } else { inter / union }
}

/// One-to-one greedy bipartite matching IoU penalized by `max(gt.len(), cand.len())` (COS T3-08).
fn one_to_one_room_iou(gt_rooms: &[RoomBox], cand_rooms: &[RoomBox]) -> f64 {
    if gt_rooms.is_empty() || cand_rooms.is_empty() {
        return 0.0;
    }
    let mut pairs: Vec<(f64, usize, usize)> = Vec::new();
    for (gi, g) in gt_rooms.iter().enumerate() {
        for (ci, c) in cand_rooms.iter().enumerate() {
            let iou = rect_iou(g, c);
            if iou > 0.0 {
                pairs.push((iou, gi, ci));
            }
        }
    }
    pairs.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut used_g = vec![false; gt_rooms.len()];
    let mut used_c = vec![false; cand_rooms.len()];
    let mut matched_iou_sum = 0.0;
    for (iou, gi, ci) in pairs {
        if !used_g[gi] && !used_c[ci] {
            used_g[gi] = true;
            used_c[ci] = true;
            matched_iou_sum += iou;
        }
    }
    let denom = gt_rooms.len().max(cand_rooms.len()) as f64;
    matched_iou_sum / denom
}

/// One-to-one spatial + exact-text multiset F1 (penalizes duplicate count & teleported labels — COS T3-09).
fn spatial_multiset_label_f1(gt: &[SvgTextLabel], cand: &[SvgTextLabel]) -> f64 {
    if gt.is_empty() && cand.is_empty() {
        return 1.0;
    }
    if gt.is_empty() || cand.is_empty() {
        return 0.0;
    }
    let norm = |s: &str| s.split_whitespace().collect::<String>();
    let mut matches: Vec<(f64, usize, usize)> = Vec::new();
    for (gi, g) in gt.iter().enumerate() {
        let gn = norm(&g.text);
        for (ci, c) in cand.iter().enumerate() {
            if gn == norm(&c.text) {
                let dist = (g.norm_u - c.norm_u).hypot(g.norm_v - c.norm_v);
                // Require label to sit within 12% normalized distance of ground-truth location!
                if dist <= 0.12 {
                    matches.push((dist, gi, ci));
                }
            }
        }
    }
    matches.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut used_g = vec![false; gt.len()];
    let mut used_c = vec![false; cand.len()];
    let mut tp = 0usize;
    for (_, gi, ci) in matches {
        if !used_g[gi] && !used_c[ci] {
            used_g[gi] = true;
            used_c[ci] = true;
            tp += 1;
        }
    }
    let prec = (tp as f64) / (cand.len() as f64);
    let rec = (tp as f64) / (gt.len() as f64);
    if prec + rec <= 1e-12 {
        0.0
    } else {
        (2.0 * prec * rec) / (prec + rec)
    }
}

/// Deterministic RLVR verifiable reward scorer hardened against COS T3-07, T3-08, T3-09.
#[must_use]
pub fn score_svg_candidate(ground_truth_svg: &str, candidate_svg: &str) -> SvgRlvrScore {
    let mut diagnostics = Vec::new();
    let Ok(gt) = parse_and_sanitize_blueprint_svg(ground_truth_svg) else {
        return SvgRlvrScore {
            xml_valid: false,
            security_clean: false,
            orthogonality_score: 0.0,
            room_bbox_iou: 0.0,
            text_label_f1: 0.0,
            rlvr_reward: 0.0,
            diagnostics: vec!["GROUND_TRUTH_SVG_INVALID".to_owned()],
        };
    };
    // COS T3-07: structureless ground truth or candidate NEVER gets reward 1.0!
    if gt.line_count == 0 && gt.rooms.is_empty() {
        return SvgRlvrScore {
            xml_valid: true,
            security_clean: true,
            orthogonality_score: 0.0,
            room_bbox_iou: 0.0,
            text_label_f1: 0.0,
            rlvr_reward: 0.0,
            diagnostics: vec!["GROUND_TRUTH_EMPTY_STRUCTURE".to_owned()],
        };
    }

    let cand = match parse_and_sanitize_blueprint_svg(candidate_svg) {
        Ok(p) => p,
        Err(e) => {
            let msg = e.to_string();
            let security_blocked = msg.contains("SVG_SECURITY_BLOCKED");
            return SvgRlvrScore {
                xml_valid: security_blocked,
                security_clean: !security_blocked,
                orthogonality_score: 0.0,
                room_bbox_iou: 0.0,
                text_label_f1: 0.0,
                rlvr_reward: 0.0,
                diagnostics: vec![format!("CANDIDATE_REJECTED: {msg}")],
            };
        }
    };

    if cand.line_count == 0 && cand.rooms.is_empty() {
        return SvgRlvrScore {
            xml_valid: true,
            security_clean: true,
            orthogonality_score: 0.0,
            room_bbox_iou: 0.0,
            text_label_f1: 0.0,
            rlvr_reward: 0.0,
            diagnostics: vec!["CANDIDATE_EMPTY_STRUCTURE".to_owned()],
        };
    }

    // Penalize structural wall line count inflation (prevents padding with dummy ortho lines — COS T3-07)
    // while keeping annotation clutter (`hatch`, `door_swing`, `grid`) decoupled from wall scoring.
    let gt_struct = gt.structural_line_count.unwrap_or(gt.line_count);
    let cand_struct = cand.structural_line_count.unwrap_or(cand.line_count);
    let line_ratio_penalty = if cand_struct > gt_struct.saturating_mul(2).max(16) {
        (gt_struct as f64) / (cand_struct as f64)
    } else {
        1.0
    };
    let orthogonality_score = (cand.orthogonal_line_ratio * line_ratio_penalty).clamp(0.0, 1.0);
    if orthogonality_score < 0.90 {
        diagnostics.push(format!(
            "NON_ORTHOGONAL_OR_INFLATED_WALLS: 유효 직교 점수 {:.1}%",
            orthogonality_score * 100.0
        ));
    }

    let room_bbox_iou = one_to_one_room_iou(&gt.rooms, &cand.rooms);
    let text_label_f1 = spatial_multiset_label_f1(&gt.labels, &cand.labels);

    let rlvr_reward =
        (0.10 * 1.0 + 0.25 * orthogonality_score + 0.40 * room_bbox_iou + 0.25 * text_label_f1)
            .clamp(0.0, 1.0);

    SvgRlvrScore {
        xml_valid: true,
        security_clean: true,
        orthogonality_score,
        room_bbox_iou,
        text_label_f1,
        rlvr_reward,
        diagnostics,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn svg_with(body: &str) -> String {
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1000 600">{body}</svg>"#)
    }

    fn path_svg(d: &str) -> String {
        svg_with(&format!(r#"<path d="{d}"/>"#))
    }

    fn tagged_path_svg(room_id: &str, d: &str) -> String {
        svg_with(&format!(r#"<path data-room-id="{room_id}" d="{d}"/>"#))
    }

    fn expect_rejected(svg: &str, needle: &str) -> TestResult {
        match parse_and_sanitize_blueprint_svg(svg) {
            Ok(_) => {
                Err(format!("expected rejection containing '{needle}', but parsed: {svg}").into())
            }
            Err(e) => {
                let msg = e.to_string();
                if msg.contains(needle) {
                    Ok(())
                } else {
                    Err(format!("expected '{needle}' in error, got '{msg}' for: {svg}").into())
                }
            }
        }
    }

    /// Every `d="..."` value found in a re-serialized SVG.
    fn sanitized_d_values(svg: &str) -> Vec<&str> {
        let mut out = Vec::new();
        let mut rest = svg;
        while let Some(i) = rest.find(" d=\"") {
            let after = &rest[i + 4..];
            let Some(end) = after.find('"') else { break };
            out.push(&after[..end]);
            rest = &after[end + 1..];
        }
        out
    }

    fn canonical_d(d: &str) -> Result<String, Box<dyn std::error::Error>> {
        let parsed = parse_and_sanitize_blueprint_svg(&path_svg(d))?;
        let values = sanitized_d_values(&parsed.sanitized_svg);
        match values.as_slice() {
            [one] => Ok((*one).to_owned()),
            other => Err(format!("expected exactly one d attribute, got {other:?}").into()),
        }
    }

    fn uv_close(a: [f64; 2], b: [f64; 2]) -> bool {
        (a[0] - b[0]).abs() < 1e-12 && (a[1] - b[1]).abs() < 1e-12
    }

    const BASELINE_GT: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1000 600">
  <rect x="0" y="0" width="1000" height="600" fill="#0D0D0F"/>
  <rect data-room-id="R1" x="100" y="100" width="400" height="300" stroke="#9A99FF" fill="none"/>
  <polygon id="R2" points="500,100 850,100 850,400 700,400 700,250 500,250" stroke="#5A5A63" fill="none"/>
  <polyline points="100,450 400,450 400,560" stroke="#5A5A63" fill="none"/>
  <line x1="600" y1="450" x2="900" y2="520"/>
  <text x="150" y="150">거실</text>
  <text x="560" y="150">주방</text>
  <text x="280" y="105">WD-1</text>
</svg>"##;

    const BASELINE_CAND: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1000 600">
  <rect data-room-id="R1" x="110" y="95" width="380" height="310" stroke="#9A99FF" fill="none"/>
  <polygon id="R2" points="505,100 850,100 850,390 700,390 700,250 505,250" stroke="#5A5A63" fill="none"/>
  <polyline points="100,450 400,455 400,560" stroke="#5A5A63" fill="none"/>
  <line x1="600" y1="450" x2="900" y2="530"/>
  <text x="155" y="150">거실</text>
  <text x="560" y="155">주방</text>
  <text x="280" y="105">WD-2</text>
</svg>"##;

    #[test]
    fn zz_capture_pre_path_baseline() -> TestResult {
        let gt = parse_and_sanitize_blueprint_svg(BASELINE_GT)?;
        let cand = parse_and_sanitize_blueprint_svg(BASELINE_CAND)?;
        let score = score_svg_candidate(BASELINE_GT, BASELINE_CAND);
        println!(
            "BASELINE gt_sha={} gt_bytes={} gt_lines={} gt_ortho_bits={:#018x}",
            gt.svg_sha256,
            gt.byte_size,
            gt.line_count,
            gt.orthogonal_line_ratio.to_bits()
        );
        println!(
            "BASELINE cand_sha={} cand_bytes={} cand_lines={} cand_ortho_bits={:#018x}",
            cand.svg_sha256,
            cand.byte_size,
            cand.line_count,
            cand.orthogonal_line_ratio.to_bits()
        );
        for r in gt.rooms.iter().chain(cand.rooms.iter()) {
            println!(
                "BASELINE room id={} min=[{:#018x},{:#018x}] max=[{:#018x},{:#018x}]",
                r.room_id,
                r.min_uv[0].to_bits(),
                r.min_uv[1].to_bits(),
                r.max_uv[0].to_bits(),
                r.max_uv[1].to_bits()
            );
        }
        println!(
            "BASELINE score ortho={:#018x} iou={:#018x} f1={:#018x} reward={:#018x} diag={:?}",
            score.orthogonality_score.to_bits(),
            score.room_bbox_iou.to_bits(),
            score.text_label_f1.to_bits(),
            score.rlvr_reward.to_bits(),
            score.diagnostics
        );
        Ok(())
    }

    #[test]
    fn path_absolute_mlhvz_rect_room_walls_and_canonical_reserialization() -> TestResult {
        let svg = svg_with(
            r##"<g stroke="#9A99FF" fill="none"><path data-room-id="LIVING" d="M 100 100 L 500 100 V 400 H 100 Z" stroke-width="3"/></g><text x="150" y="150">거실</text>"##,
        );
        let parsed = parse_and_sanitize_blueprint_svg(&svg)?;
        assert_eq!(parsed.line_count, 4);
        assert!((parsed.orthogonal_line_ratio - 1.0).abs() < 1e-12);
        assert_eq!(parsed.rooms.len(), 1);
        assert_eq!(parsed.rooms[0].room_id, "LIVING");
        assert!(uv_close(parsed.rooms[0].min_uv, [0.1, 100.0 / 600.0]));
        assert!(uv_close(parsed.rooms[0].max_uv, [0.5, 400.0 / 600.0]));
        // Canonical absolute M/L/Z only: the raw H/V commands never survive.
        assert_eq!(
            sanitized_d_values(&parsed.sanitized_svg),
            vec!["M 100 100 L 500 100 L 500 400 L 100 400 Z"]
        );
        assert!(parsed.sanitized_svg.contains(
            r#"<path data-room-id="LIVING" d="M 100 100 L 500 100 L 500 400 L 100 400 Z" stroke-width="3"/>"#
        ));

        // Untagged closed path: same heuristic as <rect>/<polygon>, room named by the label inside.
        let untagged = svg_with(
            r#"<path d="M 100 100 L 500 100 V 400 H 100 Z"/><text x="150" y="150">거실</text>"#,
        );
        let parsed_untagged = parse_and_sanitize_blueprint_svg(&untagged)?;
        assert_eq!(parsed_untagged.rooms.len(), 1);
        assert_eq!(parsed_untagged.rooms[0].room_id, "거실");
        assert_eq!(parsed_untagged.rooms[0].min_uv, parsed.rooms[0].min_uv);
        assert_eq!(parsed_untagged.rooms[0].max_uv, parsed.rooms[0].max_uv);
        Ok(())
    }

    #[test]
    fn path_rooms_score_identically_to_equivalent_rect_rooms() -> TestResult {
        let rect_svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1000 600">
            <rect x="0" y="0" width="1000" height="600" fill="#0D0D0F" />
            <rect x="100" y="100" width="400" height="300" stroke="#9A99FF" fill="none" />
            <text x="150" y="150">3F 복도</text>
            <rect x="500" y="100" width="350" height="300" stroke="#5A5A63" fill="none" />
            <text x="560" y="150">회의실</text>
            <text x="280" y="105">WD-1</text>
        </svg>"##;
        let path_svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1000 600">
            <rect x="0" y="0" width="1000" height="600" fill="#0D0D0F" />
            <path d="M100 100h400v300h-400z" stroke="#9A99FF" fill="none" />
            <text x="150" y="150">3F 복도</text>
            <path d="M 500,100 850,100 850,400 500,400 Z" stroke="#5A5A63" fill="none" />
            <text x="560" y="150">회의실</text>
            <text x="280" y="105">WD-1</text>
        </svg>"##;
        let from_rect = parse_and_sanitize_blueprint_svg(rect_svg)?;
        let from_path = parse_and_sanitize_blueprint_svg(path_svg)?;
        assert_eq!(from_path.rooms, from_rect.rooms);
        assert_eq!(from_path.line_count, from_rect.line_count);
        assert_eq!(from_path.line_count, 8);
        assert_eq!(
            from_path.orthogonal_line_ratio.to_bits(),
            from_rect.orthogonal_line_ratio.to_bits()
        );
        let score = score_svg_candidate(rect_svg, path_svg);
        assert!(score.xml_valid && score.security_clean);
        assert_eq!(score.room_bbox_iou.to_bits(), 1.0_f64.to_bits());
        assert!((score.rlvr_reward - 1.0).abs() < 1e-12);
        Ok(())
    }

    #[test]
    fn path_relative_commands_and_implicit_repeats() -> TestResult {
        let square = "M 100 100 L 500 100 L 500 400 L 100 400 Z";
        // First `m` is absolute; following pairs are implicit relative `l`.
        assert_eq!(canonical_d("m 100 100 400 0 0 300 -400 0 z")?, square);
        // Pairs after `M` are implicit absolute `L`.
        assert_eq!(canonical_d("M 100 100 500 100 500 400 100 400 Z")?, square);
        assert_eq!(canonical_d("m100,100 l400,0 v300 h-400 z")?, square);
        // Repeated scalars keep repeating the same H/h/V/v command.
        assert_eq!(
            canonical_d("M0 0 h10 20 30 v5 5")?,
            "M 0 0 L 10 0 L 30 0 L 60 0 L 60 5 L 60 10"
        );
        assert_eq!(
            canonical_d("M0 0 H10 20 30 V5 7")?,
            "M 0 0 L 10 0 L 20 0 L 30 0 L 30 5 L 30 7"
        );
        let parsed = parse_and_sanitize_blueprint_svg(&tagged_path_svg(
            "REL",
            "m 100 100 400 0 0 300 -400 0 z",
        ))?;
        assert_eq!(parsed.line_count, 4);
        assert_eq!(parsed.rooms.len(), 1);
        assert!(uv_close(parsed.rooms[0].min_uv, [0.1, 100.0 / 600.0]));
        assert!(uv_close(parsed.rooms[0].max_uv, [0.5, 400.0 / 600.0]));
        Ok(())
    }

    #[test]
    fn path_compact_negative_decimal_and_scientific_syntax() -> TestResult {
        assert_eq!(
            canonical_d("M10-20l50.5.5v100h-50z")?,
            "M 10 -20 L 60.5 -19.5 L 60.5 80.5 L 10.5 80.5 Z"
        );
        assert_eq!(canonical_d("M10-20L30.5-40.25")?, "M 10 -20 L 30.5 -40.25");
        assert_eq!(
            canonical_d("M1e2 2.5E-3L-1.5e+2,.5")?,
            "M 100 0.0025 L -150 0.5"
        );
        assert_eq!(canonical_d("M.5.5.5.5")?, "M 0.5 0.5 L 0.5 0.5");
        assert_eq!(canonical_d("M0,0L1e1-1e1+5+5")?, "M 0 0 L 10 -10 L 5 5");
        Ok(())
    }

    #[test]
    fn path_multi_subpath_relative_m_after_z_uses_previous_subpath_start() -> TestResult {
        // After `z` the current point is the closed subpath's initial point (100,100), so
        // `m 300 0` starts at (400,100) -- NOT at the last drawn vertex (100,300).
        let svg = tagged_path_svg(
            "A",
            "M 100 100 h 200 v 200 h -200 z m 300 0 h 200 v 200 h -200 z",
        );
        let parsed = parse_and_sanitize_blueprint_svg(&svg)?;
        assert_eq!(
            sanitized_d_values(&parsed.sanitized_svg),
            vec![
                "M 100 100 L 300 100 L 300 300 L 100 300 Z M 400 100 L 600 100 L 600 300 L 400 300 Z"
            ]
        );
        assert_eq!(parsed.line_count, 8);
        assert_eq!(parsed.rooms.len(), 2);
        assert_eq!(parsed.rooms[0].room_id, "A");
        assert_eq!(parsed.rooms[1].room_id, "A-2");
        assert!(uv_close(parsed.rooms[0].min_uv, [0.1, 100.0 / 600.0]));
        assert!(uv_close(parsed.rooms[0].max_uv, [0.3, 0.5]));
        assert!(uv_close(parsed.rooms[1].min_uv, [0.4, 100.0 / 600.0]));
        assert!(uv_close(parsed.rooms[1].max_uv, [0.6, 0.5]));

        // Without `Z`, a relative `m` is relative to the last drawn point.
        assert_eq!(
            canonical_d("M 100 100 L 300 100 m 50 50 l 10 0")?,
            "M 100 100 L 300 100 M 350 150 L 360 150"
        );
        // A drawing command right after `Z` starts a new subpath at the same initial point.
        assert_eq!(
            canonical_d("M 0 0 L 10 0 L 10 10 Z L 20 20")?,
            "M 0 0 L 10 0 L 10 10 Z M 0 0 L 20 20"
        );
        // Absolute `M` after `Z` ignores the previous subpath entirely.
        assert_eq!(
            canonical_d("M 100 100 h 10 z M 5 5 h 1")?,
            "M 100 100 L 110 100 Z M 5 5 L 6 5"
        );
        Ok(())
    }

    #[test]
    fn path_l_shape_and_u_shape_rooms_extracted_with_full_bounding_box() -> TestResult {
        let l_shape = tagged_path_svg("L-ROOM", "M100 100 H500 V300 H300 V500 H100 Z");
        let parsed_l = parse_and_sanitize_blueprint_svg(&l_shape)?;
        assert_eq!(parsed_l.line_count, 6);
        assert!((parsed_l.orthogonal_line_ratio - 1.0).abs() < 1e-12);
        assert_eq!(parsed_l.rooms.len(), 1);
        assert_eq!(parsed_l.rooms[0].room_id, "L-ROOM");
        assert!(uv_close(parsed_l.rooms[0].min_uv, [0.1, 100.0 / 600.0]));
        assert!(uv_close(parsed_l.rooms[0].max_uv, [0.5, 500.0 / 600.0]));

        let u_shape = tagged_path_svg("U-ROOM", "M100 100 h100 v300 h200 v-300 h100 v400 h-400 z");
        let parsed_u = parse_and_sanitize_blueprint_svg(&u_shape)?;
        assert_eq!(parsed_u.line_count, 8);
        assert!((parsed_u.orthogonal_line_ratio - 1.0).abs() < 1e-12);
        assert_eq!(parsed_u.rooms.len(), 1);
        assert_eq!(parsed_u.rooms[0].room_id, "U-ROOM");
        assert!(uv_close(parsed_u.rooms[0].min_uv, [0.1, 100.0 / 600.0]));
        assert!(uv_close(parsed_u.rooms[0].max_uv, [0.5, 500.0 / 600.0]));
        Ok(())
    }

    #[test]
    fn path_curve_and_arc_commands_rejected_fail_closed() -> TestResult {
        for cmd in ["C", "c", "S", "s", "Q", "q", "T", "t", "A", "a"] {
            let d = format!("M 10 10 {cmd} 20 20 30 30 40 40");
            expect_rejected(&path_svg(&d), "SVG_UNSUPPORTED_PATH_COMMAND")?;
        }
        // A curve hidden behind valid linear commands is still rejected (never silently skipped).
        expect_rejected(
            &path_svg("M 100 100 H 500 V 400 A 50 50 0 0 1 100 400 Z"),
            "SVG_UNSUPPORTED_PATH_COMMAND",
        )?;
        let gt = path_svg("M 100 100 H 500 V 400 H 100 Z");
        let score = score_svg_candidate(&gt, &path_svg("M 100 100 C 500 100 500 400 100 400 Z"));
        assert_eq!(score.rlvr_reward.to_bits(), 0.0_f64.to_bits());
        assert!(
            score
                .diagnostics
                .iter()
                .any(|d| d.contains("SVG_UNSUPPORTED_PATH_COMMAND"))
        );
        Ok(())
    }

    #[test]
    fn path_malformed_tokens_rejected_fail_closed() -> TestResult {
        let malformed = [
            "L 10 10",
            "10 20 L 1 1",
            "H 5",
            "Z",
            "M 10",
            "M 10 20 L 30",
            "M 1 2 L 3 4 5",
            "M 10 20 L",
            "M L 1 1",
            "M 10 20 X 5",
            "M 10 20 N 5 5",
            "M 10,,20",
            "M ,10 20",
            "M 10 20,",
            "M 10 20, L 1 1",
            "M 1. 2",
            "M . 2",
            "M 1e 2",
            "M 1e+ 2",
            "M -- 1 2",
            "M + 1 2",
            "M 10-",
            "M 10 20 Z 5 5",
            "M 10 20 #",
            "M 10 20; L 1 1",
            "M 0x10 20",
            "M 10 20 L 1_000 5",
            "M 10 20 L 30 40 \u{00A0}",
            "M 10 20 L 30 40 px",
            "M 10 20 L 3 4 %",
            "M (10 20)",
        ];
        for d in malformed {
            expect_rejected(&path_svg(d), "SVG_MALFORMED_PATH")?;
        }
        // Entity-decoded quote can never break out of the attribute: it is not path grammar.
        expect_rejected(
            &path_svg("M0 0 L10 10&#x22; onload=&#x22;alert(1)"),
            "SVG_MALFORMED_PATH",
        )?;
        Ok(())
    }

    #[test]
    fn path_non_finite_and_out_of_range_coordinates_rejected() -> TestResult {
        let bad = [
            "M NaN 0 L 1 1",
            "M 0 0 L nan 1",
            "M Inf 0 L 1 1",
            "M 0 0 L -inf 1",
            "M 0 0 L infinity 1",
            "M 1e999 0 L 1 1",
            "M 0 0 L -1e999 1",
            "M 0 0 L 10000001 0",
            "M 0 0 L 0 -1e8",
            // Relative accumulation must stay inside the coordinate range too.
            "M 9000000 0 l 2000000 0",
            "M 0 -9000000 v -2000000",
            "M 9000000 0 h 600000 600000",
        ];
        for d in bad {
            expect_rejected(&path_svg(d), "SVG_MALFORMED_PATH")?;
        }
        // The exact boundary is still accepted.
        assert_eq!(
            canonical_d("M -10000000 0 L 10000000 0")?,
            "M -10000000 0 L 10000000 0"
        );
        Ok(())
    }

    #[test]
    fn path_dos_caps_enforced() -> TestResult {
        // MAX_POLY_VERTICES per subpath: 512 accepted, 513 rejected.
        let mut d_ok = String::from("M 0 0");
        for i in 1..MAX_POLY_VERTICES {
            d_ok.push_str(&format!(" L {i} 0"));
        }
        let parsed = parse_and_sanitize_blueprint_svg(&path_svg(&d_ok))?;
        assert_eq!(parsed.line_count, MAX_POLY_VERTICES - 1);
        let d_over = format!("{d_ok} L {MAX_POLY_VERTICES} 0");
        expect_rejected(&path_svg(&d_over), "vertex cap")?;
        // The implicit-repeat form hits the same cap.
        let implicit_over = format!("M 0 0 h{}", " 1".repeat(MAX_POLY_VERTICES));
        expect_rejected(&path_svg(&implicit_over), "vertex cap")?;

        // MAX_SVG_SEGMENTS inside one `d`: 40 subpaths x 511 edges = 20,440 > 20,000.
        let subpath = format!("M 0 0 h{} ", " 1".repeat(MAX_POLY_VERTICES - 1));
        expect_rejected(&path_svg(&subpath.repeat(40)), "segment cap")?;

        // MAX_SVG_SEGMENTS across the document also counts zero-length path edges, so the
        // re-serialized output stays bounded: 40 x 511 degenerate edges are rejected, 39 pass.
        let degenerate = format!(
            r#"<path d="M 5 5 h{}"/>"#,
            " 0".repeat(MAX_POLY_VERTICES - 1)
        );
        expect_rejected(&svg_with(&degenerate.repeat(40)), "segment cap")?;
        let parsed_degenerate =
            parse_and_sanitize_blueprint_svg(&svg_with(&degenerate.repeat(39)))?;
        assert_eq!(parsed_degenerate.line_count, 0);

        // MAX_SVG_ROOMS: 500 closed room subpaths accepted (duplicate IDs disambiguated), 501 rejected.
        let square = "M 100 100 h 100 v 100 h -100 z ";
        let parsed_rooms =
            parse_and_sanitize_blueprint_svg(&tagged_path_svg("R", &square.repeat(MAX_SVG_ROOMS)))?;
        assert_eq!(parsed_rooms.rooms.len(), MAX_SVG_ROOMS);
        assert_eq!(parsed_rooms.rooms[0].room_id, "R");
        assert_eq!(parsed_rooms.rooms[1].room_id, "R-2");
        assert_eq!(parsed_rooms.rooms[MAX_SVG_ROOMS - 1].room_id, "R-500");
        expect_rejected(
            &tagged_path_svg("R", &square.repeat(MAX_SVG_ROOMS + 1)),
            "room cap",
        )?;
        Ok(())
    }

    #[test]
    fn path_security_attributes_and_misplaced_d_rejected() -> TestResult {
        let blocked = "SVG_SECURITY_BLOCKED";
        expect_rejected(
            &svg_with(r#"<path style="fill:red" d="M0 0L10 10"/>"#),
            blocked,
        )?;
        expect_rejected(
            &svg_with(r#"<path transform="rotate(45)" d="M0 0L10 10"/>"#),
            "SVG_UNSUPPORTED_TRANSFORM",
        )?;
        expect_rejected(
            &svg_with(r#"<path onclick="alert(1)" d="M0 0L10 10"/>"#),
            blocked,
        )?;
        expect_rejected(
            &svg_with(r#"<path onload = 'alert(1)' d="M0 0L10 10"/>"#),
            blocked,
        )?;
        expect_rejected(&svg_with(r#"<path d="javascript:alert(1)"/>"#), blocked)?;
        expect_rejected(
            &svg_with(r#"<path d="M0 0L10 10 javascript:alert(1)"/>"#),
            blocked,
        )?;
        expect_rejected(
            &svg_with(r#"<path href="https://evil.example/x" d="M0 0L10 10"/>"#),
            blocked,
        )?;
        expect_rejected(
            &svg_with(r##"<path xlink:href="#a" d="M0 0L10 10"/>"##),
            blocked,
        )?;
        expect_rejected(
            &svg_with(r##"<path d="M0 0L10 10" fill="url(#g)"/>"##),
            blocked,
        )?;
        expect_rejected(
            &svg_with(r#"<path d="M0 0L10 10"><script>alert(1)</script></path>"#),
            blocked,
        )?;
        // `d` is only valid on <path>.
        expect_rejected(
            &svg_with(r#"<rect d="M0 0L10 10" x="1" y="1" width="5" height="5"/>"#),
            blocked,
        )?;
        expect_rejected(
            &svg_with(r#"<g d="M0 0L10 10"><path d="M0 0L10 10"/></g>"#),
            blocked,
        )?;
        expect_rejected(
            &svg_with(r#"<line d="M0 0L10 10" x1="0" y1="0" x2="5" y2="5"/>"#),
            blocked,
        )?;
        expect_rejected(
            &svg_with(r#"<polygon d="M0 0L10 10" points="0,0 5,0 5,5"/>"#),
            blocked,
        )?;
        expect_rejected(
            r#"<svg viewBox="0 0 100 100" d="M0 0L10 10"></svg>"#,
            blocked,
        )?;
        Ok(())
    }

    #[test]
    fn path_sanitized_d_is_rebuilt_from_ast_and_idempotent() -> TestResult {
        // Raw tabs, newlines, commas, `+` signs, exponents, lowercase commands and entity-encoded
        // whitespace: none of those bytes survive, only canonical `M x y L x y Z`.
        let raw_d = "\n\tm+1e2,1E2\r\n l4e2,0&#x20;0,+300.50 -400,0\tz ";
        let parsed = parse_and_sanitize_blueprint_svg(&tagged_path_svg("RAW", raw_d))?;
        assert_eq!(
            sanitized_d_values(&parsed.sanitized_svg),
            vec!["M 100 100 L 500 100 L 500 400.5 L 100 400.5 Z"]
        );
        for d in sanitized_d_values(&parsed.sanitized_svg) {
            assert!(
                d.bytes().all(|b| b.is_ascii_digit()
                    || matches!(b, b'M' | b'L' | b'Z' | b' ' | b'.' | b'-' | b'e')),
                "non-canonical byte in re-serialized d: {d}"
            );
        }
        // Re-ingesting the sanitized output is a fixed point (same bytes, same hash, same geometry).
        let again = parse_and_sanitize_blueprint_svg(&parsed.sanitized_svg)?;
        assert_eq!(again.sanitized_svg, parsed.sanitized_svg);
        assert_eq!(again.svg_sha256, parsed.svg_sha256);
        assert_eq!(again.rooms, parsed.rooms);
        assert_eq!(again.line_count, parsed.line_count);

        // Negative zero is normalized; extreme exponents stay short instead of expanding to
        // hundreds of zero digits (bounded output for tiny input).
        assert_eq!(canonical_d("M -0 0 L 5 -0.0")?, "M 0 0 L 5 0");
        assert_eq!(canonical_d("M 1e-300 0 L 5 5")?, "M 1e-300 0 L 5 5");
        assert_eq!(
            canonical_d("M 6.123233995736766e-17 0 L 5 5")?,
            "M 6.123233995736766e-17 0 L 5 5"
        );
        assert_eq!(canonical_d("M 0.000001 0 L 5 5")?, "M 0.000001 0 L 5 5");
        let tiny = canonical_d("M 1e-300 0 L 5 5")?;
        assert_eq!(canonical_d(&tiny)?, tiny);
        Ok(())
    }

    #[test]
    fn path_open_closed_and_degenerate_subpaths() -> TestResult {
        // Open path: walls only, never a room (even when tagged).
        let open = parse_and_sanitize_blueprint_svg(&tagged_path_svg(
            "OPEN",
            "M 100 100 L 500 100 L 500 400",
        ))?;
        assert_eq!(open.line_count, 2);
        assert!(open.rooms.is_empty());

        // Closed by returning to the start (no Z): room extracted, no duplicate closing wall.
        let coincident = parse_and_sanitize_blueprint_svg(&tagged_path_svg(
            "RING",
            "M 100 100 L 500 100 L 500 400 L 100 400 L 100 100",
        ))?;
        assert_eq!(coincident.line_count, 4);
        assert_eq!(coincident.rooms.len(), 1);
        assert_eq!(coincident.rooms[0].room_id, "RING");
        // Returning to the start AND an explicit Z gives the same single room and 4 walls.
        let both = parse_and_sanitize_blueprint_svg(&tagged_path_svg(
            "RING",
            "M 100 100 L 500 100 L 500 400 L 100 400 L 100 100 Z",
        ))?;
        assert_eq!(both.line_count, 4);
        assert_eq!(both.rooms, coincident.rooms);

        // Closed but zero area (back-and-forth line / collinear points): no room.
        let retrace = parse_and_sanitize_blueprint_svg(&tagged_path_svg(
            "FLAT",
            "M 100 100 L 500 400 L 100 100 Z",
        ))?;
        assert_eq!(retrace.line_count, 2);
        assert!(retrace.rooms.is_empty());
        let collinear = parse_and_sanitize_blueprint_svg(&tagged_path_svg(
            "FLAT",
            "M 100 100 L 300 100 L 500 100 Z",
        ))?;
        assert!(collinear.rooms.is_empty());
        assert_eq!(collinear.line_count, 3);

        // Zero-length edges are dropped from the wall list exactly like <polyline>.
        let zero_len =
            parse_and_sanitize_blueprint_svg(&path_svg("M 100 100 L 100 100 L 300 100"))?;
        assert_eq!(zero_len.line_count, 1);

        // Empty / move-only / missing `d` draw nothing and are accepted.
        for body in [
            r#"<path d=""/>"#,
            r#"<path d="   "/>"#,
            r#"<path d="M 10 10"/>"#,
            r#"<path d="M 10 10 Z"/>"#,
            r##"<path stroke="#fff"/>"##,
        ] {
            let parsed = parse_and_sanitize_blueprint_svg(&svg_with(body))?;
            assert_eq!(parsed.line_count, 0);
            assert!(parsed.rooms.is_empty());
        }
        assert_eq!(canonical_d("  M 10 10 ")?, "");
        Ok(())
    }

    #[test]
    fn path_room_heuristic_matches_polygon_and_rect_thresholds() -> TestResult {
        // Same L-shape as <polygon> and as <path>: identical rooms, wall count and orthogonality.
        let as_polygon = parse_and_sanitize_blueprint_svg(&svg_with(
            r#"<polygon id="X" points="100,100 500,100 500,300 300,300 300,500 100,500"/>"#,
        ))?;
        let as_path = parse_and_sanitize_blueprint_svg(&svg_with(
            r#"<path id="X" d="M100 100 L500 100 L500 300 L300 300 L300 500 L100 500 Z"/>"#,
        ))?;
        assert_eq!(as_path.rooms, as_polygon.rooms);
        assert_eq!(as_path.rooms[0].room_id, "X");
        assert_eq!(as_path.line_count, as_polygon.line_count);
        assert_eq!(
            as_path.orthogonal_line_ratio.to_bits(),
            as_polygon.orthogonal_line_ratio.to_bits()
        );

        // Below the 0.4% sheet-area floor: untagged is not a room, `data-room-id` forces it.
        let tiny = "M 10 10 h 20 v 20 h -20 z";
        let untagged_tiny = parse_and_sanitize_blueprint_svg(&path_svg(tiny))?;
        assert!(untagged_tiny.rooms.is_empty());
        assert_eq!(untagged_tiny.line_count, 4);
        let tagged_tiny = parse_and_sanitize_blueprint_svg(&tagged_path_svg("CLOSET", tiny))?;
        assert_eq!(tagged_tiny.rooms.len(), 1);
        assert_eq!(tagged_tiny.rooms[0].room_id, "CLOSET");

        // Sheet border (> 85% of the sheet): walls yes, room only when explicitly tagged.
        let border = "M0 0H1000V600H0Z";
        let untagged_border = parse_and_sanitize_blueprint_svg(&path_svg(border))?;
        assert!(untagged_border.rooms.is_empty());
        assert_eq!(untagged_border.line_count, 4);
        let tagged_border = parse_and_sanitize_blueprint_svg(&tagged_path_svg("SHEET", border))?;
        assert_eq!(tagged_border.rooms.len(), 1);
        assert!(uv_close(tagged_border.rooms[0].min_uv, [0.0, 0.0]));
        assert!(uv_close(tagged_border.rooms[0].max_uv, [1.0, 1.0]));

        // Slanted walls lower the orthogonality ratio just like <polyline>.
        let slanted = parse_and_sanitize_blueprint_svg(&path_svg("M 100 100 L 500 100 L 600 400"))?;
        assert_eq!(slanted.line_count, 2);
        assert!((slanted.orthogonal_line_ratio - 0.5).abs() < 1e-12);
        Ok(())
    }

    #[test]
    fn shoelace_area_exact_and_duplicate_attributes_rejected() -> TestResult {
        // L-shape: 400x400 bbox (= 160,000), true Shoelace area = 120,000.
        let l_pts = [
            (100.0, 100.0),
            (500.0, 100.0),
            (500.0, 300.0),
            (300.0, 300.0),
            (300.0, 500.0),
            (100.0, 500.0),
        ];
        assert!((polygon_shoelace_area(&l_pts) - 120_000.0).abs() < 1e-9);

        // U-shape: 400x400 bbox (= 160,000), center cutout 200x300 (= 60,000) -> 100,000.
        let u_pts = [
            (100.0, 100.0),
            (200.0, 100.0),
            (200.0, 400.0),
            (400.0, 400.0),
            (400.0, 100.0),
            (500.0, 100.0),
            (500.0, 500.0),
            (100.0, 500.0),
        ];
        assert!((polygon_shoelace_area(&u_pts) - 100_000.0).abs() < 1e-9);

        // Duplicate attributes on the same element must be rejected fail-closed (af98 P2).
        expect_rejected(
            &svg_with(r#"<rect x="10" x="900" y="10" width="100" height="100"/>"#),
            "SVG_SECURITY_BLOCKED",
        )?;
        expect_rejected(
            &svg_with(r#"<path d="M0 0L10 10" d="M20 20L30 30"/>"#),
            "SVG_SECURITY_BLOCKED",
        )?;

        // Audit #5 P1-01 / P2-05: oversized <text> label rejected before cloning/amplification.
        let huge_label = "A".repeat(1200);
        expect_rejected(
            &svg_with(&format!(r#"<text x="10" y="10">{huge_label}</text>"#)),
            "SVG_LABEL_TOO_LARGE",
        )?;
        Ok(())
    }

    #[test]
    fn draft_room_areas_uses_exact_shoelace_for_l_shape_polygon_and_path_and_bbox_for_rect()
    -> TestResult {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1000 1000">
            <polygon data-room-id="LIVING_L" points="100,100 500,100 500,300 300,300 300,500 100,500"/>
            <path data-room-id="CORRIDOR_L" d="M 550 100 L 950 100 L 950 300 L 750 300 L 750 500 L 550 500 Z"/>
            <rect data-room-id="RECT_ROOM" x="100" y="600" width="200" height="200"/>
            <path data-room-id="COMPOUND" d="M 600 600 L 800 600 L 800 800 L 600 800 Z M 650 650 L 750 650 L 750 750 L 650 750 Z"/>
        </svg>"#;
        let parsed = parse_and_sanitize_blueprint_svg(svg)?;
        assert!(parsed.room_polygon_areas_norm.contains_key("LIVING_L"));
        assert!(parsed.room_polygon_areas_norm.contains_key("CORRIDOR_L"));
        assert!(!parsed.room_polygon_areas_norm.contains_key("RECT_ROOM"));
        assert!(!parsed.room_polygon_areas_norm.contains_key("COMPOUND"));

        // 1000 SVG units = 10,000 mm = 10 m -> full sheet = 100 m^2.
        let cal = calibrate_scale_two_point(parsed.viewbox, [0.0, 0.0], [1.0, 0.0], 10_000.0)?;
        let rows = crate::vision_sidecar::draft_room_areas(&parsed, &cal)?;
        let by_id = |id: &str| rows.iter().find(|r| r.room_id == id);

        let living = by_id("LIVING_L").ok_or("missing LIVING_L")?;
        assert_eq!(living.basis, "POLYGON_SHOELACE");
        assert_eq!(living.area_m2, "12.0000");

        let corridor = by_id("CORRIDOR_L").ok_or("missing CORRIDOR_L")?;
        assert_eq!(corridor.basis, "POLYGON_SHOELACE");
        assert_eq!(corridor.area_m2, "12.0000");

        let rect = by_id("RECT_ROOM").ok_or("missing RECT_ROOM")?;
        assert_eq!(rect.basis, "BBOX");
        assert_eq!(rect.area_m2, "4.0000");

        let compound = by_id("COMPOUND").ok_or("missing COMPOUND")?;
        assert_eq!(compound.basis, "BBOX");
        assert_eq!(compound.area_m2, "4.0000");
        Ok(())
    }

    #[test]
    fn fable_p2_05_06_07_08_svg_counterexamples_sealed() -> TestResult {
        // P2-05: > MAX_SVG_LABELS fails closed instead of silently dropping labels/openings.
        let mut many_labels = String::new();
        for i in 0..=MAX_SVG_LABELS {
            many_labels.push_str(&format!(r#"<text x="10" y="10">L{i}</text>"#));
        }
        expect_rejected(&svg_with(&many_labels), "SVG_LABEL_CAP_EXCEEDED")?;

        // P2-06: opening tag recognition matches SSOT canonicalize_opening_tag (13 KS prefixes);
        // sheet numbers (A-101), paper sizes (A1), rebar (D13, SD400) are NOT counted as openings,
        // while WD-01 -> WD-1 and AW101 -> AW-101 ARE counted canonically.
        let tag_svg = svg_with(
            r#"
            <line x1="10" y1="10" x2="200" y2="10"/>
            <text x="20" y="20">WD-01</text>
            <text x="30" y="20">WD-1</text>
            <text x="40" y="20">AW101</text>
            <text x="50" y="20">A-101</text>
            <text x="60" y="20">A1</text>
            <text x="70" y="20">D13</text>
            <text x="80" y="20">SD400</text>
            "#,
        );
        let parsed_tags = parse_and_sanitize_blueprint_svg(&tag_svg)?;
        assert_eq!(parsed_tags.opening_tag_counts.get("WD-1").copied(), Some(2));
        assert_eq!(
            parsed_tags.opening_tag_counts.get("AW-101").copied(),
            Some(1)
        );
        assert_eq!(parsed_tags.opening_tag_counts.len(), 2);

        // P2-07: self-intersecting bowtie polygon falls back to BBOX (NOT POLYGON_SHOELACE).
        let bowtie_svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 200">
            <polygon data-room-id="BOWTIE" points="0,0 100,100 100,0 0,50"/>
        </svg>"#;
        let parsed_bowtie = parse_and_sanitize_blueprint_svg(bowtie_svg)?;
        assert!(!parsed_bowtie.room_polygon_areas_norm.contains_key("BOWTIE"));
        let cal = calibrate_scale_two_point(parsed_bowtie.viewbox, [0.0, 0.0], [1.0, 0.0], 2000.0)?;
        let bowtie_areas = crate::vision_sidecar::draft_room_areas(&parsed_bowtie, &cal)?;
        let bowtie = bowtie_areas
            .iter()
            .find(|r| r.room_id == "BOWTIE")
            .ok_or("missing BOWTIE")?;
        assert_eq!(bowtie.basis, "BBOX");

        // P2-08: room_id deduplication avoids collision when explicit "A-2" follows duplicate "A".
        let dup_svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1000 1000">
            <rect data-room-id="A" x="10" y="10" width="200" height="200"/>
            <polygon data-room-id="A" points="300,10 500,10 500,110 400,110 400,210 300,210"/>
            <rect data-room-id="A-2" x="600" y="10" width="200" height="200"/>
        </svg>"#;
        let parsed_dup = parse_and_sanitize_blueprint_svg(dup_svg)?;
        let ids: Vec<&str> = parsed_dup
            .rooms
            .iter()
            .map(|r| r.room_id.as_str())
            .collect();
        assert_eq!(ids, vec!["A", "A-2", "A-2-2"]);
        assert!(parsed_dup.room_polygon_areas_norm.contains_key("A-2"));
        assert!(!parsed_dup.room_polygon_areas_norm.contains_key("A-2-2"));

        // COS P2-06: duplicate 256-byte room_id overflowing MAX_ROOM_ID_BYTES after "-2" suffix fails closed.
        let max_id = "R".repeat(MAX_ROOM_ID_BYTES);
        let dup_max_svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1000 1000">
                <rect x="10" y="10" width="200" height="200"/>
                <text x="50" y="50">{max_id}</text>
                <rect x="300" y="10" width="200" height="200"/>
                <text x="350" y="50">{max_id}</text>
            </svg>"#
        );
        expect_rejected(&dup_max_svg, "SVG_ROOM_ID_TOO_LARGE")?;
        Ok(())
    }
}
