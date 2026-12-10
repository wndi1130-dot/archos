//! Paired raster/vector drafting primitives. Geometry is laid out once in a 256-unit sheet.
use super::{Rng, apply_scan_degradation, draw_bitmap_text};
use image::{Rgb, RgbImage};
use std::f64::consts::{FRAC_PI_2, TAU};

type P = (i32, i32);
const PAPER: u8 = 248;
const INK: u8 = 39;

struct Sheet {
    svg: String,
    img: RgbImage,
    turns: usize,
}

fn color(v: u8) -> String {
    format!("#{v:02x}{v:02x}{v:02x}")
}

impl Sheet {
    fn new(size: u32, turns: usize) -> Self {
        Self {
            svg: format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {size} {size}" width="{size}" height="{size}"><rect x="0" y="0" width="{size}" height="{size}" fill="{}"/>"##,
                color(PAPER)
            ),
            img: RgbImage::from_pixel(size, size, Rgb([PAPER; 3])),
            turns,
        }
    }

    fn px(&self, units: i32) -> i32 {
        (units * self.img.width() as i32 + 128) / 256
    }

    fn point(&self, (x, y): P) -> P {
        let (x, y) = match self.turns {
            1 => (256 - y, x),
            2 => (256 - x, 256 - y),
            3 => (y, 256 - x),
            _ => (x, y),
        };
        (self.px(x), self.px(y))
    }

    // Integer Bresenham samples the same endpoints written to the SVG.
    fn ink_line(&mut self, (mut x, mut y): P, (x1, y1): P, gray: u8, width: i32) {
        let (dx, dy) = ((x1 - x).abs(), -(y1 - y).abs());
        let (sx, sy) = ((x1 - x).signum(), (y1 - y).signum());
        let mut err = dx + dy;
        loop {
            for oy in -(width / 2)..(width + 1) / 2 {
                for ox in -(width / 2)..(width + 1) / 2 {
                    if let Some(pixel) = self
                        .img
                        .get_pixel_mut_checked((x + ox) as u32, (y + oy) as u32)
                    {
                        *pixel = Rgb([gray; 3]);
                    }
                }
            }
            if x == x1 && y == y1 {
                break;
            }
            let twice = 2 * err;
            if twice >= dy {
                err += dy;
                x += sx;
            }
            if twice <= dx {
                err += dx;
                y += sy;
            }
        }
    }

    fn line(&mut self, role: &str, p: P, q: P, gray: u8) {
        let (p, q) = (self.point(p), self.point(q));
        let w = self.px(1);
        self.svg.push_str(&format!(r#"<line data-cad-role="{role}" x1="{}" y1="{}" x2="{}" y2="{}" stroke="{}" stroke-width="{w}"/>"#,p.0,p.1,q.0,q.1,color(gray)));
        self.ink_line(p, q, gray, w);
    }

    fn rect(&mut self, role: &str, p: P, q: P, gray: u8, fill: Option<u8>) {
        let ((ax, ay), (bx, by)) = (self.point(p), self.point(q));
        let (l, t, r, b) = (ax.min(bx), ay.min(by), ax.max(bx), ay.max(by));
        let w = self.px(1);
        self.svg.push_str(&format!(r#"<rect data-cad-role="{role}" x="{l}" y="{t}" width="{}" height="{}" stroke="{}" stroke-width="{w}" fill="{}"/>"#,r-l,b-t,color(gray),fill.map(color).unwrap_or_else(|| "none".into())));
        if let Some(v) = fill {
            for y in t..b {
                for x in l..r {
                    self.img.put_pixel(x as u32, y as u32, Rgb([v; 3]));
                }
            }
        }
        let ring = [(l, t), (r, t), (r, b), (l, b), (l, t)];
        for edge in ring.windows(2) {
            self.ink_line(edge[0], edge[1], gray, w);
        }
    }

    fn contour(&mut self, role: &str, room: Option<&str>, points: &[P], closed: bool, gray: u8) {
        let points: Vec<_> = points.iter().map(|&p| self.point(p)).collect();
        let w = self.px(1);
        let mut d = String::new();
        for (i, &(x, y)) in points.iter().enumerate() {
            d.push_str(&format!("{} {x} {y} ", if i == 0 { "M" } else { "L" }));
        }
        for e in points.windows(2) {
            self.ink_line(e[0], e[1], gray, w);
        }
        if closed {
            d.push('Z');
            if let (Some(&a), Some(&b)) = (points.first(), points.last()) {
                self.ink_line(b, a, gray, w);
            }
        }
        let id = room
            .map(|id| format!(" data-room-id=\"{id}\""))
            .unwrap_or_default();
        self.svg.push_str(&format!(r#"<path data-cad-role="{role}"{id} d="{d}" stroke="{}" stroke-width="{w}" fill="none"/>"#,color(gray)));
    }

    fn text(&mut self, role: &str, center: P, label: &str, gray: u8) {
        let scale = (self.img.width() / 256).max(1);
        let korean = !label.is_ascii();
        let (advance, height) = if korean { (12, 11) } else { (6, 7) };
        let w = (advance * label.chars().count() as u32 - 1) * scale;
        let (cx, cy) = center;
        let x = (cx - w as i32 / 2).max(0) as u32;
        let top = (cy - (height * scale) as i32 / 2).max(0) as u32;
        self.svg.push_str(&format!(r#"<text data-cad-role="{role}" x="{x}" y="{}" font-size="{}" fill="{}">{label}</text>"#,top+height*scale,height*scale,color(gray)));
        if korean {
            for (i, ch) in label.chars().enumerate() {
                let left = x + i as u32 * advance * scale;
                for (row, bits) in hangul(ch).iter().enumerate() {
                    for col in 0..11 {
                        if bits & (1 << (10 - col)) != 0 {
                            for sy in 0..scale {
                                for sx in 0..scale {
                                    self.img.put_pixel(
                                        left + col * scale + sx,
                                        top + row as u32 * scale + sy,
                                        Rgb([gray; 3]),
                                    );
                                }
                            }
                        }
                    }
                }
            }
        } else {
            draw_bitmap_text(&mut self.img, x, top, label, scale, Rgb([gray; 3]));
        }
    }

    fn label(&mut self, role: &str, p: P, text: &str, gray: u8) {
        self.text(role, self.point(p), text, gray);
    }

    fn bubble(&mut self, p: P, label: &str) {
        let ring: Vec<_> = (0..16).map(|i| polar(p, 8, TAU * i as f64 / 16.)).collect();
        self.contour("grid", None, &ring, true, 153);
        self.label("grid", p, label, 108);
    }
}

// 11-pixel syllables used by the four room names on the synthetic drawing.
fn hangul(ch: char) -> [u16; 11] {
    match ch {
        '거' => [
            0x004, 0x7c4, 0x044, 0x044, 0x07c, 0x044, 0x084, 0x104, 0x204, 0x404, 0x004,
        ],
        '실' => [
            0x108, 0x108, 0x288, 0x448, 0x008, 0x3f8, 0x008, 0x3f8, 0x200, 0x200, 0x3f8,
        ],
        '주' => [
            0x3f8, 0x040, 0x0a0, 0x110, 0x208, 0, 0x7fc, 0x040, 0x040, 0x040, 0x040,
        ],
        '방' => [
            0x448, 0x448, 0x7c8, 0x44e, 0x7c8, 0x008, 0x0e0, 0x110, 0x110, 0x110, 0x0e0,
        ],
        '안' => [
            0x388, 0x448, 0x44e, 0x448, 0x388, 0x008, 0x200, 0x200, 0x200, 0x200, 0x3f8,
        ],
        '욕' => [
            0x0e0, 0x110, 0x110, 0x0e0, 0x0a0, 0x0a0, 0x7fc, 0, 0x3f8, 0x008, 0x008,
        ],
        _ => [0; 11],
    }
}

fn polar((x, y): P, r: i32, angle: f64) -> P {
    let (s, c) = angle.sin_cos();
    (
        x + (r as f64 * c).round() as i32,
        y + (r as f64 * s).round() as i32,
    )
}

pub(super) fn pair(index: usize, size: u32, rng: &mut Rng) -> (String, RgbImage) {
    let mut s = Sheet::new(size, rng.range_usize(0, 4));
    let left = 36 + rng.range_i32(-2, 2);
    let right = left + 184;
    let top = 52 + rng.range_i32(-2, 2);
    let bottom = 207 + rng.range_i32(-3, 3);
    let mid_x = rng.range_i32(115, 136);
    let mid_y = rng.range_i32(124, 143);
    let axes = [left, left + 48, left + 104, right];
    for (i, &x) in axes.iter().enumerate() {
        s.line("grid", (x, 21), (x, bottom + 8), 214);
        s.bubble((x, 13), &format!("X{}", i + 1));
    }
    for (i, y) in [top, mid_y, bottom].into_iter().enumerate() {
        s.line("grid", (21, y), (right + 8, y), 214);
        s.bubble((13, y), &format!("Y{}", i + 1));
    }
    for (interval, label) in axes.windows(2).zip(["3,600", "4,200", "6,000"]) {
        s.line("dimension", (interval[0], 39), (interval[1], 39), 118);
        s.label(
            "dimension",
            ((interval[0] + interval[1]) / 2, 32),
            label,
            78,
        );
    }
    for x in axes {
        s.line("dimension", (x, 36), (x, top - 2), 130);
        s.line("dimension", (x - 2, 41), (x + 2, 37), 90);
    }

    s.rect("wall", (left, top), (right, bottom), INK, None);
    s.rect(
        "wall",
        (left + 4, top + 4),
        (right - 4, bottom - 4),
        INK,
        None,
    );
    for x in (left + 1..right - 4).step_by(5) {
        s.line("hatch", (x, top + 4), (x + 4, top), 116);
        s.line("hatch", (x, bottom), (x + 4, bottom - 4), 116);
    }
    for y in (top + 5..bottom - 8).step_by(5) {
        s.line("hatch", (left, y + 4), (left + 4, y), 116);
        s.line("hatch", (right - 4, y + 4), (right, y), 116);
    }

    let (l, r, t, b) = (left + 5, right - 5, top + 5, bottom - 5);
    let notch = rng.range_i32(12, 20);
    s.contour(
        "room",
        Some("A-LIVING"),
        &[
            (l, t),
            (mid_x - 1, t),
            (mid_x - 1, mid_y - notch),
            (mid_x - notch, mid_y - notch),
            (mid_x - notch, mid_y - 1),
            (l, mid_y - 1),
        ],
        true,
        INK,
    );
    s.contour(
        "room",
        Some("B-BED"),
        &[
            (mid_x + 1, t),
            (mid_x + 18, t),
            (mid_x + 18, t + notch),
            (r - 18, t + notch),
            (r - 18, t),
            (r, t),
            (r, mid_y - 1),
            (mid_x + 1, mid_y - 1),
        ],
        true,
        INK,
    );
    s.contour(
        "room",
        Some("A-KITCHEN"),
        &[
            (l, mid_y + 1),
            (mid_x - 1, mid_y + 1),
            (mid_x - 1, b),
            (l, b),
        ],
        true,
        INK,
    );
    s.contour(
        "room",
        Some("B-BATH"),
        &[
            (mid_x + 1, mid_y + 1),
            (r, mid_y + 1),
            (r, b),
            (mid_x + 1, b),
        ],
        true,
        INK,
    );

    for (x, y, name, tag) in [
        (l, t, "거실", "WD-1"),
        (mid_x + 1, t, "안방", "FD-1"),
        (l, mid_y + 1, "주방", "AW-1"),
        (mid_x + 1, mid_y + 1, "욕실", "SD-1"),
    ] {
        s.rect("column", (x + 2, y + 2), (x + 7, y + 7), 61, Some(109));
        s.rect(
            "furniture",
            (x + 2, y + 10),
            (x + 16, y + 17),
            126,
            Some(226),
        );
        let hinge = (x + 3, y + 44);
        let arc: Vec<_> = (0..=8)
            .map(|i| polar(hinge, 12, FRAC_PI_2 * i as f64 / 8.))
            .collect();
        s.contour("door_swing", None, &arc, false, 105);
        s.line("door_swing", hinge, (hinge.0, hinge.1 + 12), 105);
        s.label("room", (x + 41, y + 25), name, INK);
        s.label("opening_tag", (x + 41, y + 51), tag, 64);
    }
    s.text(
        "title",
        (s.px(22), s.px(247)),
        &format!("A-{:03}", index + 1),
        INK,
    );
    s.svg.push_str("</svg>");
    apply_scan_degradation(&mut s.img, rng);
    (s.svg, s.img)
}
