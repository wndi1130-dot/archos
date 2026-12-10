//! `arch_svg_synth` — CPU-Fast Synthetic Architectural Floorplan Dataset Generator
//! & Deterministic RLVR Reward Verifier CLI (for `baidu/Unlimited-SVG` LoRA fine-tuning).
//!
//! Hardened against COS 5e9a4ba5 (T3-13, T3-14, T3-15):
//! - **T3-13 (Visual-Semantic Parity)**: Renders EVERY room code & opening tag visibly onto the
//!   raster PNG via a deterministic 5x7 bitmap glyph rasterizer so EVERY `<text>` element in the
//!   ground-truth SVG is genuinely observable in the input PNG (zero hallucination supervision!).
//! - **T3-14**: Refuses writing into a non-empty output directory unless `--overwrite` is passed.
//! - **T3-15**: `--score` enforces a bounded `MAX_SVG_BYTES + 1` file read before loading memory.

use arch_reality::{MAX_SVG_BYTES, score_svg_candidate};
use image::{Rgb, RgbImage};
use serde_json::json;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

#[path = "arch_svg_synth/torture.rs"]
mod torture;

/// Deterministic splitmix64 PRNG so synthetic datasets are 100% reproducible from `--seed`.
struct Rng(u64);
impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn range_usize(&mut self, lo: usize, hi_excl: usize) -> usize {
        if hi_excl <= lo {
            return lo;
        }
        lo + (self.next_u64() as usize) % (hi_excl - lo)
    }
    fn range_i32(&mut self, lo: i32, hi_incl: i32) -> i32 {
        if hi_incl <= lo {
            return lo;
        }
        let span = (hi_incl - lo + 1) as u64;
        lo + (self.next_u64() % span) as i32
    }
}

/// Visually rendered room codes (100% drawn on BOTH PNG pixels and ground-truth SVG text!).
const ROOM_CODES: [&str; 10] = [
    "RM-CORR", "RM-MEET", "RM-OFFC", "RM-REST", "RM-STAIR", "RM-MECH", "RM-ELEC", "RM-STOR",
    "RM-LOBBY", "RM-SERV",
];
const OPENING_TAGS: [&str; 6] = ["WD-1", "WD-2", "AD-1", "AD-2", "SD-1", "AW-1"];

/// Minimal crisp 5x7 bitmap font (uppercase A-Z, 0-9, '-', ' ', ':', '(', ')') for zero-dep PNG label rendering.
fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch.to_ascii_uppercase() {
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1E],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0E],
        'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' => [0x11, 0x1B, 0x15, 0x11, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11],
        'Y' => [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04],
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x06, 0x08, 0x10, 0x1F],
        '3' => [0x1E, 0x01, 0x01, 0x0E, 0x01, 0x01, 0x1E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x0E, 0x10, 0x1E, 0x11, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x01, 0x0E],
        '-' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        ':' => [0x00, 0x04, 0x00, 0x00, 0x00, 0x04, 0x00],
        ',' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x04, 0x08],
        _ => [0x00; 7],
    }
}

fn draw_bitmap_text(img: &mut RgbImage, x0: u32, y0: u32, text: &str, scale: u32, color: Rgb<u8>) {
    let iw = img.width();
    let ih = img.height();
    let mut cx = x0;
    for ch in text.chars() {
        let rows = glyph_5x7(ch);
        for (ry, bits) in rows.iter().enumerate() {
            for rx in 0..5u32 {
                if (bits >> (4 - rx)) & 1 == 1 {
                    for sy in 0..scale {
                        for sx in 0..scale {
                            let px = cx + rx * scale + sx;
                            let py = y0 + (ry as u32) * scale + sy;
                            if px < iw && py < ih {
                                img.put_pixel(px, py, color);
                            }
                        }
                    }
                }
            }
        }
        cx = cx.saturating_add(6 * scale);
    }
}

struct SynthRoom {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    code: &'static str,
    opening: &'static str,
}

fn draw_thick_rect(
    img: &mut RgbImage,
    x0: u32,
    y0: u32,
    w: u32,
    h: u32,
    thick: u32,
    color: Rgb<u8>,
) {
    let iw = img.width();
    let ih = img.height();
    let x1 = x0.saturating_add(w).min(iw.saturating_sub(1));
    let y1 = y0.saturating_add(h).min(ih.saturating_sub(1));
    for t in 0..thick {
        for x in x0..=x1 {
            if y0 + t < ih {
                img.put_pixel(x, y0 + t, color);
            }
            if y1 >= t && y1 - t < ih {
                img.put_pixel(x, y1 - t, color);
            }
        }
        for y in y0..=y1 {
            if x0 + t < iw {
                img.put_pixel(x0 + t, y, color);
            }
            if x1 >= t && x1 - t < iw {
                img.put_pixel(x1 - t, y, color);
            }
        }
    }
}

fn apply_scan_degradation(img: &mut RgbImage, rng: &mut Rng) {
    let w = img.width();
    let h = img.height();
    let fold_y = rng.range_usize((h as usize) / 4, ((h as usize) * 3) / 4) as u32;
    for y in 0..h {
        for x in 0..w {
            let p = img.get_pixel_mut(x, y);
            let jitter = rng.range_i32(-8, 8);
            let fold_dark = if y.abs_diff(fold_y) <= 1 { -16 } else { 0 };
            for ch in &mut p.0 {
                let v = i32::from(*ch) + jitter + fold_dark;
                *ch = v.clamp(0, 255) as u8;
            }
        }
    }
}

fn synthesize_floorplan_pair(
    sample_idx: usize,
    canvas_px: u32,
    rng: &mut Rng,
) -> (String, RgbImage) {
    let margin = canvas_px / 10;
    let inner_w = canvas_px - margin * 2;
    let inner_h = canvas_px - margin * 2;
    let cols = rng.range_usize(2, 4) as u32;
    let rows = rng.range_usize(2, 4) as u32;
    let cell_w = inner_w / cols;
    let cell_h = inner_h / rows;
    let text_scale = (canvas_px / 256).max(1);

    let mut rooms = Vec::new();
    for r in 0..rows {
        for c in 0..cols {
            let x = margin + c * cell_w;
            let y = margin + r * cell_h;
            let code = ROOM_CODES[rng.range_usize(0, ROOM_CODES.len())];
            let opening = OPENING_TAGS[rng.range_usize(0, OPENING_TAGS.len())];
            rooms.push(SynthRoom {
                x,
                y,
                w: cell_w,
                h: cell_h,
                code,
                opening,
            });
        }
    }

    let title_text = format!("A-{:03} PLAN 1:100", sample_idx + 1);
    let title_y = canvas_px - margin / 2;

    // 1. Build ground-truth SVG whose EVERY <text> is visually rendered onto the PNG (COS T3-13)!
    let mut svg = String::with_capacity(4096);
    svg.push_str(&format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {canvas_px} {canvas_px}" width="{canvas_px}" height="{canvas_px}">"##
    ));
    svg.push_str(&format!(
        r##"<rect x="0" y="0" width="{canvas_px}" height="{canvas_px}" fill="#FFFFFF"/>"##
    ));
    for c in 0..=cols {
        let gx = margin + c * cell_w;
        svg.push_str(&format!(
            r##"<line x1="{gx}" y1="{}" x2="{gx}" y2="{}" stroke="#CCCCCC" stroke-width="1" stroke-dasharray="6 4"/>"##,
            margin / 2,
            canvas_px - margin / 2
        ));
    }
    for r in 0..=rows {
        let gy = margin + r * cell_h;
        svg.push_str(&format!(
            r##"<line x1="{}" y1="{gy}" x2="{}" y2="{gy}" stroke="#CCCCCC" stroke-width="1" stroke-dasharray="6 4"/>"##,
            margin / 2,
            canvas_px - margin / 2
        ));
    }
    for (idx, rm) in rooms.iter().enumerate() {
        let rid = format!("R{:02}-{}", idx + 1, rm.code);
        svg.push_str(&format!(
            r##"<rect data-room-id="{rid}" x="{}" y="{}" width="{}" height="{}" fill="#F8F9FA" stroke="#111111" stroke-width="4"/>"##,
            rm.x, rm.y, rm.w, rm.h
        ));
        let lx = rm.x + rm.w / 8;
        let ly = rm.y + rm.h / 2;
        svg.push_str(&format!(
            r##"<text x="{lx}" y="{ly}" font-size="{}" fill="#111111">{}</text>"##,
            7 * text_scale,
            rm.code
        ));
        let ox = rm.x + rm.w / 3;
        let oy = rm.y + 14 * text_scale;
        svg.push_str(&format!(
            r##"<text x="{ox}" y="{oy}" font-size="{}" fill="#333333">{}</text>"##,
            6 * text_scale,
            rm.opening
        ));
    }
    svg.push_str(&format!(
        r##"<text x="{margin}" y="{title_y}" font-size="{}" fill="#222222">{title_text}</text></svg>"##,
        6 * text_scale
    ));

    // 2. Render exact matching raster PNG (walls + openings + VISIBLE bitmap text!) + scan degradation
    let mut img = RgbImage::from_pixel(canvas_px, canvas_px, Rgb([250, 249, 246]));
    for c in 0..=cols {
        let gx = margin + c * cell_w;
        for y in (margin / 2)..(canvas_px - margin / 2) {
            if (y / 8).is_multiple_of(2) && gx < canvas_px {
                img.put_pixel(gx, y, Rgb([205, 205, 205]));
            }
        }
    }
    for r in 0..=rows {
        let gy = margin + r * cell_h;
        for x in (margin / 2)..(canvas_px - margin / 2) {
            if (x / 8).is_multiple_of(2) && gy < canvas_px {
                img.put_pixel(x, gy, Rgb([205, 205, 205]));
            }
        }
    }
    for rm in &rooms {
        draw_thick_rect(&mut img, rm.x, rm.y, rm.w, rm.h, 4, Rgb([22, 22, 24]));
        let dx = rm.x + rm.w / 2;
        draw_thick_rect(
            &mut img,
            dx.saturating_sub(14),
            rm.y,
            28,
            8,
            2,
            Rgb([70, 70, 90]),
        );
        // Visually draw the exact room code & opening tag on the PNG (COS T3-13)!
        let lx = rm.x + rm.w / 8;
        let ly = rm.y + rm.h / 2;
        draw_bitmap_text(
            &mut img,
            lx,
            ly.saturating_sub(4 * text_scale),
            rm.code,
            text_scale,
            Rgb([18, 18, 22]),
        );
        let ox = rm.x + rm.w / 3;
        let oy = rm.y + 10 * text_scale;
        draw_bitmap_text(&mut img, ox, oy, rm.opening, text_scale, Rgb([45, 45, 55]));
    }
    draw_bitmap_text(
        &mut img,
        margin,
        title_y.saturating_sub(4 * text_scale),
        &title_text,
        text_scale,
        Rgb([30, 30, 35]),
    );
    apply_scan_degradation(&mut img, rng);

    (svg, img)
}

fn read_svg_file_bounded(path: &Path) -> io::Result<String> {
    let f = File::open(path)?;
    let mut limited = f.take((MAX_SVG_BYTES as u64) + 1);
    let mut buf = Vec::new();
    limited.read_to_end(&mut buf)?;
    if buf.len() > MAX_SVG_BYTES {
        return Err(io::Error::other(format!(
            "SVG_FILE_TOO_LARGE: {} exceeds {} bytes",
            path.display(),
            MAX_SVG_BYTES
        )));
    }
    String::from_utf8(buf).map_err(|_| io::Error::other("SVG file is not valid UTF-8"))
}

fn main() -> io::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.len() >= 4 && args[1] == "--score" {
        let gt = read_svg_file_bounded(Path::new(&args[2]))?;
        let cand = read_svg_file_bounded(Path::new(&args[3]))?;
        let score = score_svg_candidate(&gt, &cand);
        let out =
            serde_json::to_string_pretty(&score).map_err(|e| io::Error::other(e.to_string()))?;
        println!("{out}");
        return Ok(());
    }

    let mut out_dir = PathBuf::from("synth_svg_dataset");
    let mut count = 10usize;
    let mut canvas_px = 512u32;
    let mut seed = 2026_1201u64;
    let mut overwrite = false;
    let mut torture = false;

    let mut i = 1usize;
    while i < args.len() {
        match args[i].as_str() {
            "--difficulty" => {
                torture = match args.get(i + 1).map(String::as_str) {
                    Some("standard") => false,
                    Some("torture") => true,
                    _ => {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            "--difficulty requires standard or torture",
                        ));
                    }
                };
                i += 2;
            }
            "--out" if i + 1 < args.len() => {
                out_dir = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--count" if i + 1 < args.len() => {
                count = args[i + 1].parse().unwrap_or(10).clamp(1, 50_000);
                i += 2;
            }
            "--size" if i + 1 < args.len() => {
                canvas_px = args[i + 1].parse().unwrap_or(512).clamp(256, 2048);
                i += 2;
            }
            "--seed" if i + 1 < args.len() => {
                seed = args[i + 1].parse().unwrap_or(2026_1201);
                i += 2;
            }
            "--overwrite" => {
                overwrite = true;
                i += 1;
            }
            _ => i += 1,
        }
    }

    // COS T3-14: refuse writing into a non-empty directory unless --overwrite is explicitly set!
    if out_dir.exists() && !overwrite {
        let has_entries = fs::read_dir(&out_dir)?.next().is_some();
        if has_entries {
            return Err(io::Error::other(format!(
                "OUTPUT_DIR_NOT_EMPTY: {} already contains files (pass --overwrite to replace)",
                out_dir.display()
            )));
        }
    }

    let img_dir = out_dir.join("images");
    let svg_dir = out_dir.join("svgs");
    fs::create_dir_all(&img_dir)?;
    fs::create_dir_all(&svg_dir)?;

    let manifest_path = out_dir.join("dataset.jsonl");
    let mut manifest = File::create(&manifest_path)?;
    let mut rng = Rng(seed);

    for idx in 0..count {
        let (svg, img) = if torture {
            torture::pair(idx, canvas_px, &mut rng)
        } else {
            synthesize_floorplan_pair(idx, canvas_px, &mut rng)
        };
        let stem = format!("plan_{idx:05}");
        let png_rel = format!("images/{stem}.png");
        let svg_rel = format!("svgs/{stem}.svg");
        img.save(out_dir.join(&png_rel))
            .map_err(|e| io::Error::other(format!("PNG save failed: {e}")))?;
        fs::write(out_dir.join(&svg_rel), svg.as_bytes())?;

        let rec = json!({
            "id": stem,
            "image": png_rel,
            "svg_path": svg_rel,
            "prompt": "<image> SVG:",
            "target_svg": svg,
            "canvas_px": canvas_px,
            "visual_text_parity": true,
            "synthetic_provenance": "ARCHOS_SYNTH_ZERO_PII"
        });
        writeln!(manifest, "{rec}")?;
    }
    println!(
        "ARCH_SVG_SYNTH_OK: generated {} pairs ({}x{}px, visual_text_parity=true) -> {}",
        count,
        canvas_px,
        canvas_px,
        out_dir.display()
    );
    Ok(())
}
