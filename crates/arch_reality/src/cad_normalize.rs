//! Bounded CAD geometry import. Only the linear SVG produced here reaches the blueprint parser.

mod curves;
mod path;

use crate::svg_ingest::{
    ALLOWED_SVG_ELEMENTS, Attributes, MAX_LABEL_BYTES, MAX_POLY_VERTICES, MAX_SVG_BYTES,
    MAX_SVG_DEPTH, MAX_SVG_ELEMENTS, MAX_SVG_SEGMENTS, dangerous_attr_value,
    decode_xml_entities_strict, get_attr, normalize_coord, parse_attrs_with, parse_svg_path_number,
    parse_with_room_sources, validate_attr_for_element, xml_escape,
};
use crate::{ParsedBlueprintSvg, RealityError};
use std::collections::BTreeSet;
use std::f64::consts::TAU;

pub const CAD_NORMALIZE_FORMAT: &str = "archos-cad-normalize-1";

#[derive(Clone, Debug)]
pub struct CadNormalizeOptions {
    /// Maximum deviation in root viewBox units, after every affine transform.
    pub max_chord_error: f64,
    pub max_curve_segments_per_cmd: usize,
    pub max_total_output_vertices: usize,
}

impl Default for CadNormalizeOptions {
    fn default() -> Self {
        Self {
            max_chord_error: 0.75,
            max_curve_segments_per_cmd: 32,
            max_total_output_vertices: 16_384,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CadNormalizeReport {
    pub format: String,
    pub normalized_svg: String,
    pub flattened_curve_commands: usize,
    /// Number of source transform attributes, including lists and identity transforms.
    pub flattened_transforms: usize,
    pub flattened_circles: usize,
    pub curved_room_boundary_detected: bool,
    pub warnings: Vec<String>,
}

type CadResult<T> = Result<T, RealityError>;
type Point = (f64, f64);

fn invalid(reason: &str) -> RealityError {
    RealityError::Invalid(format!("CAD_NORMALIZE: {reason}"))
}

fn checked(p: Point) -> CadResult<Point> {
    Ok((
        normalize_coord(p.0, "CAD x")?,
        normalize_coord(p.1, "CAD y")?,
    ))
}

#[derive(Clone, Copy)]
struct Affine([f64; 6]);

impl Affine {
    const ID: Self = Self([1., 0., 0., 1., 0., 0.]);

    fn translate(x: f64, y: f64) -> Self {
        Self([1., 0., 0., 1., x, y])
    }

    // Column vectors: parent * local, and the leftmost transform in a list is outermost.
    fn times(self, rhs: Self) -> CadResult<Self> {
        let [a, b, c, d, e, f] = self.0;
        let [g, h, i, j, k, l] = rhs.0;
        let m = [
            a * g + c * h,
            b * g + d * h,
            a * i + c * j,
            b * i + d * j,
            a * k + c * l + e,
            b * k + d * l + f,
        ];
        for &v in &m {
            normalize_coord(v, "transform matrix")?;
        }
        if (m[0] * m[3] - m[1] * m[2]).abs() < 1e-9 {
            return Err(invalid("singular transform"));
        }
        Ok(Self(m))
    }

    fn point(self, (x, y): Point) -> CadResult<Point> {
        let [a, b, c, d, e, f] = self.0;
        checked((a * x + c * y + e, b * x + d * y + f))
    }
}

fn sin_cos_degrees(deg: f64) -> (f64, f64) {
    match deg.rem_euclid(360.) {
        0. => (0., 1.),
        90. => (1., 0.),
        180. => (0., -1.),
        270. => (-1., 0.),
        a => a.to_radians().sin_cos(),
    }
}

struct Numbers<'a> {
    raw: &'a str,
    pos: usize,
}

impl<'a> Numbers<'a> {
    fn new(raw: &'a str) -> Self {
        Self { raw, pos: 0 }
    }
    fn byte(&self) -> Option<u8> {
        self.raw.as_bytes().get(self.pos).copied()
    }
    fn space(&mut self) -> bool {
        let start = self.pos;
        while self.byte().is_some_and(|b| b.is_ascii_whitespace()) {
            self.pos += 1;
        }
        self.pos != start
    }
    fn eat(&mut self, b: u8) -> bool {
        if self.byte() == Some(b) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn separator(&mut self) -> bool {
        let ws = self.space();
        if self.eat(b',') {
            self.space();
            true
        } else {
            ws
        }
    }
    fn number(&mut self) -> CadResult<f64> {
        parse_svg_path_number(self.raw, self.raw.as_bytes(), &mut self.pos)
    }
}

fn transform_list(raw: &str) -> CadResult<Affine> {
    let mut n = Numbers::new(raw);
    n.space();
    let mut total = Affine::ID;
    loop {
        let start = n.pos;
        while n.byte().is_some_and(|b| b.is_ascii_alphabetic()) {
            n.pos += 1;
        }
        let name = &raw[start..n.pos];
        n.space();
        if !n.eat(b'(') {
            return Err(invalid("expected transform function"));
        }
        n.space();
        let mut args = [0.; 6];
        let mut len = 0;
        loop {
            if len == args.len() {
                return Err(invalid("too many transform arguments"));
            }
            args[len] = n.number()?;
            len += 1;
            let ws = n.space();
            if n.eat(b')') {
                break;
            }
            if n.eat(b',') {
                n.space();
            } else if !ws {
                return Err(invalid("missing transform argument separator"));
            }
        }
        let local = match (name, &args[..len]) {
            ("translate", [x]) => Affine::translate(*x, 0.),
            ("translate", [x, y]) => Affine::translate(*x, *y),
            ("scale", [s]) => Affine([*s, 0., 0., *s, 0., 0.]),
            ("scale", [x, y]) => Affine([*x, 0., 0., *y, 0., 0.]),
            ("matrix", [..]) if len == 6 => Affine(args),
            ("rotate", [deg] | [deg, _, _]) => {
                let (s, c) = sin_cos_degrees(*deg);
                let (x, y) = (args[1], args[2]);
                Affine::translate(x, y)
                    .times(Affine([c, s, -s, c, 0., 0.]))?
                    .times(Affine::translate(-x, -y))?
            }
            _ => return Err(invalid("unsupported transform or argument count")),
        };
        total = total.times(Affine::ID.times(local)?)?;
        let ws = n.space();
        if n.byte().is_none() {
            return Ok(total);
        }
        if n.eat(b',') {
            n.space();
        } else if !ws {
            return Err(invalid("missing transform separator"));
        }
    }
}

struct Budget(usize);
impl Budget {
    fn take(&mut self, count: usize) -> CadResult<()> {
        self.0 = self
            .0
            .checked_sub(count)
            .ok_or_else(|| invalid("total output vertex budget exceeded"))?;
        Ok(())
    }
}

struct Import<'a> {
    options: &'a CadNormalizeOptions,
    budget: Budget,
    elements: usize,
    transforms: usize,
    curves: usize,
    circles: usize,
    curved_contours: BTreeSet<(usize, usize)>,
}

fn coord_attr(attrs: &Attributes, name: &str, fallback: f64) -> CadResult<f64> {
    let Some(raw) = get_attr(attrs, name) else {
        return Ok(fallback);
    };
    let (number, factor) = if let Some(n) = raw.strip_suffix("pt") {
        (n, 96. / 72.)
    } else {
        (raw.strip_suffix("px").unwrap_or(raw), 1.)
    };
    let v = number
        .trim()
        .parse::<f64>()
        .map_err(|_| invalid("invalid geometry coordinate"))?;
    normalize_coord(v * factor, name)
}

fn cad_attr(elem: &str, name: &str, val: &str) -> CadResult<(String, String)> {
    let key = name.to_ascii_lowercase();
    if key == "transform"
        && matches!(
            elem,
            "g" | "rect" | "line" | "polygon" | "polyline" | "path" | "circle" | "text"
        )
        || key == "d" && elem == "path"
        || key == "points" && matches!(elem, "polygon" | "polyline")
        || matches!(key.as_str(), "cx" | "cy" | "r") && elem == "circle"
    {
        if dangerous_attr_value(val) {
            return Err(invalid("SVG_SECURITY_BLOCKED: unsafe CAD attribute"));
        }
        return Ok((key, val.to_owned()));
    }
    let placed = match key.as_str() {
        "points" | "d" | "transform" => false,
        "viewbox" => elem == "svg",
        "width" | "height" => matches!(elem, "svg" | "rect"),
        "x" | "y" => matches!(elem, "rect" | "text" | "tspan"),
        "x1" | "x2" | "y1" | "y2" => elem == "line",
        _ => true,
    };
    if !placed {
        return Err(invalid(
            "SVG_SECURITY_BLOCKED: misplaced geometry attribute",
        ));
    }
    validate_attr_for_element(elem, name, val)
}

fn num(v: f64) -> String {
    if v == 0. {
        "0".into()
    } else if v.abs() < 1e-6 {
        format!("{v:e}")
    } else {
        v.to_string()
    }
}

fn points_string(points: &[Point]) -> String {
    let mut out = String::new();
    for &(x, y) in points {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&num(x));
        out.push(',');
        out.push_str(&num(y));
    }
    out
}

impl Import<'_> {
    fn geometry(&mut self, name: &str, attrs: &mut Attributes, m: Affine) -> CadResult<String> {
        let attr = |key| coord_attr(attrs, key, 0.);
        let mut tag = name;
        let mut geom = Attributes::new();
        let mut xy = |kn: &str, vn: &str, (x, y): Point| {
            geom.push((kn.into(), num(x)));
            geom.push((vn.into(), num(y)));
        };
        match name {
            "rect" => {
                self.budget.take(4)?;
                let (x, y, w, h) = (attr("x")?, attr("y")?, attr("width")?, attr("height")?);
                if w < 0. || h < 0. {
                    return Err(invalid("negative rectangle extent"));
                }
                let corners = [(x, y), (x + w, y), (x + w, y + h), (x, y + h)];
                let [a, b, c, d] = corners.map(|p| checked(p).and_then(|p| m.point(p)));
                let p = [a?, b?, c?, d?];
                if m.0[1] == 0. && m.0[2] == 0. && m.0[0] > 0. && m.0[3] > 0. {
                    xy("x", "y", p[0]);
                    xy(
                        "width",
                        "height",
                        checked((p[1].0 - p[0].0, p[3].1 - p[0].1))?,
                    );
                } else {
                    tag = "polygon";
                    geom.push(("points".into(), points_string(&p)));
                }
            }
            "line" => {
                self.budget.take(2)?;
                xy("x1", "y1", m.point((attr("x1")?, attr("y1")?))?);
                xy("x2", "y2", m.point((attr("x2")?, attr("y2")?))?);
            }
            "text" => {
                self.budget.take(1)?;
                xy("x", "y", m.point((attr("x")?, attr("y")?))?);
            }
            "tspan" => {
                let (has_x, has_y) = (
                    get_attr(attrs, "x").is_some(),
                    get_attr(attrs, "y").is_some(),
                );
                if has_x || has_y {
                    self.budget.take(1)?;
                    if has_x != has_y && (m.0[1] != 0. || m.0[2] != 0.) {
                        return Err(invalid("rotated tspan requires both anchor coordinates"));
                    }
                    let (x, y) = m.point((attr("x")?, attr("y")?))?;
                    if has_x {
                        geom.push(("x".into(), num(x)));
                    }
                    if has_y {
                        geom.push(("y".into(), num(y)));
                    }
                }
            }
            "circle" => {
                let (x, y, r) = (attr("cx")?, attr("cy")?, attr("r")?);
                if r <= 0. {
                    return Err(invalid("circle needs positive radius"));
                }
                let [a, b, k, d, _, _] = m.0;
                let (ax, ay, bx, by) = (a * r, b * r, k * r, d * r);
                let radius = 0.5 * ((ax + by).hypot(ay - bx) + (ax - by).hypot(ay + bx));
                if !radius.is_finite() || radius <= 0. {
                    return Err(invalid("unrepresentable transformed circle"));
                }
                let max_angle = (4.
                    * (self.options.max_chord_error / (2. * radius))
                        .min(0.5)
                        .sqrt()
                        .asin())
                .min(std::f64::consts::PI);
                let needed = (TAU / max_angle).ceil().max(16.);
                let cap = self
                    .options
                    .max_curve_segments_per_cmd
                    .min(MAX_POLY_VERTICES);
                if !needed.is_finite() || needed > cap as f64 {
                    return Err(invalid("circle chord tolerance exceeds vertex budget"));
                }
                let count = needed as usize;
                self.budget.take(count)?;
                let mut points = Vec::with_capacity(count);
                for i in 0..count {
                    let (s, c) = (TAU * i as f64 / count as f64).sin_cos();
                    points.push(m.point(checked((x + r * c, y + r * s))?)?);
                }
                self.curved_contours.insert((self.elements, 0));
                tag = "polygon";
                geom.push(("points".into(), points_string(&points)));
                self.circles += 1;
            }
            "polygon" | "polyline" => {
                let raw = get_attr(attrs, "points").ok_or_else(|| invalid("missing points"))?;
                let mut n = Numbers::new(raw);
                let mut points = Vec::new();
                n.space();
                loop {
                    if points.len() == MAX_POLY_VERTICES {
                        return Err(invalid("polygon vertex cap exceeded"));
                    }
                    self.budget.take(1)?;
                    let x = n.number()?;
                    if !n.separator() {
                        return Err(invalid("missing point separator"));
                    }
                    let y = n.number()?;
                    points.push(m.point((x, y))?);
                    let ws = n.space();
                    if n.byte().is_none() {
                        break;
                    }
                    if n.eat(b',') {
                        n.space();
                    } else if !ws {
                        return Err(invalid("missing point separator"));
                    }
                }
                geom.push(("points".into(), points_string(&points)));
            }
            "path" => {
                let d = get_attr(attrs, "d").ok_or_else(|| invalid("missing path data"))?;
                geom.push(("d".into(), path::linearize(d, m, self)?));
            }
            _ => {}
        }
        attrs.retain(|(k, _)| {
            !matches!(
                k.as_str(),
                "transform"
                    | "x"
                    | "y"
                    | "x1"
                    | "y1"
                    | "x2"
                    | "y2"
                    | "cx"
                    | "cy"
                    | "r"
                    | "d"
                    | "points"
            ) && (name == "svg" || !matches!(k.as_str(), "width" | "height"))
        });
        attrs.append(&mut geom);
        Ok(tag.to_owned())
    }
}

/// Normalize a complete, standalone CAD SVG and validate the emitted linear document.
pub fn normalize_cad_svg_to_linear(
    raw_svg: &str,
    opts: &CadNormalizeOptions,
) -> CadResult<CadNormalizeReport> {
    ingest_cad_blueprint_svg(raw_svg, opts).map(|(report, _)| report)
}

/// Import using the same Stage-2 validation and room classification as direct linear SVG ingestion.
pub fn ingest_cad_blueprint_svg(
    raw_svg: &str,
    opts: &CadNormalizeOptions,
) -> CadResult<(CadNormalizeReport, ParsedBlueprintSvg)> {
    if raw_svg.is_empty() || raw_svg.len() > MAX_SVG_BYTES {
        return Err(invalid("SVG byte limit"));
    }
    if !opts.max_chord_error.is_finite()
        || opts.max_chord_error <= 0.
        || opts.max_curve_segments_per_cmd == 0
        || opts.max_total_output_vertices == 0
    {
        return Err(invalid("invalid curve or vertex limits"));
    }
    if raw_svg
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        return Err(invalid("invalid XML control character"));
    }
    let mut state = Import {
        options: opts,
        budget: Budget(opts.max_total_output_vertices.min(MAX_SVG_SEGMENTS)),
        elements: 0,
        transforms: 0,
        curves: 0,
        circles: 0,
        curved_contours: BTreeSet::new(),
    };
    let mut stack: Vec<(String, String, Affine)> = Vec::new();
    let mut out = String::new();
    let mut input = raw_svg.strip_prefix('\u{feff}').unwrap_or(raw_svg);
    while !input.is_empty() {
        if let Some(comment) = input.strip_prefix("<!--") {
            let (body, rest) = comment
                .split_once("-->")
                .ok_or_else(|| invalid("unterminated comment"))?;
            if body.contains("--") {
                return Err(invalid("malformed XML comment"));
            }
            input = rest;
            continue;
        }
        if let Some(tag) = input.strip_prefix('<') {
            if tag.starts_with(['!', '?']) {
                return Err(invalid(
                    "SVG_SECURITY_BLOCKED: XML declarations not allowed",
                ));
            }
            let mut quote = None;
            let end = tag
                .bytes()
                .position(|b| {
                    match (quote, b) {
                        (_, b'<') => return true,
                        (Some(q), b) if q == b => quote = None,
                        (None, b'\'' | b'"') => quote = Some(b),
                        (None, b'>') => return true,
                        _ => {}
                    }
                    false
                })
                .ok_or_else(|| invalid("unterminated XML tag"))?;
            if tag.as_bytes()[end] != b'>' {
                return Err(invalid("malformed XML tag"));
            }
            let body = &tag[..end];
            input = &tag[end + 1..];
            if let Some(close) = body.strip_prefix('/') {
                let (source, output, _) =
                    stack.pop().ok_or_else(|| invalid("unexpected end tag"))?;
                if close.trim_end() != source {
                    return Err(invalid("mismatched end tag"));
                }
                out.push_str(&format!("</{output}>"));
            } else {
                let empty = body.ends_with('/');
                let raw = body.strip_suffix('/').unwrap_or(body);
                let i = raw.find(char::is_whitespace).unwrap_or(raw.len());
                let name = &raw[..i];
                let parent = stack.last().map(|f| f.0.as_str());
                if (!ALLOWED_SVG_ELEMENTS.contains(&name) && name != "circle")
                    || !match parent {
                        None => name == "svg" && state.elements == 0,
                        Some("svg" | "g") => !matches!(name, "svg" | "tspan"),
                        Some("text" | "tspan") => name == "tspan",
                        _ => false,
                    }
                {
                    return Err(invalid("SVG_SECURITY_BLOCKED: invalid element or nesting"));
                }
                state.elements += 1;
                if state.elements > MAX_SVG_ELEMENTS || stack.len() >= MAX_SVG_DEPTH {
                    return Err(invalid("SVG element or depth limit"));
                }
                let mut attrs = parse_attrs_with(name, &raw[i..], cad_attr)?;
                let mut m = stack.last().map_or(Affine::ID, |f| f.2);
                if let Some(t) = get_attr(&attrs, "transform") {
                    m = m.times(transform_list(t)?)?;
                    state.transforms += 1;
                }
                let output = state.geometry(name, &mut attrs, m)?;
                out.push('<');
                out.push_str(&output);
                for (k, v) in attrs {
                    out.push_str(&format!(" {k}=\"{}\"", xml_escape(&v)));
                }
                if empty && name == "svg" {
                    out.push_str("></svg>");
                } else if empty {
                    out.push_str("/>");
                } else {
                    out.push('>');
                    stack.push((name.into(), output, m));
                }
            }
        } else {
            let end = input.find('<').unwrap_or(input.len());
            let raw_chunk = &input[..end];
            if stack
                .last()
                .is_some_and(|f| matches!(f.0.as_str(), "text" | "tspan"))
            {
                let text = decode_xml_entities_strict(raw_chunk)?;
                if text.len() > MAX_LABEL_BYTES {
                    return Err(invalid("text label byte limit"));
                }
                if dangerous_attr_value(&text) {
                    return Err(invalid("SVG_SECURITY_BLOCKED: unsafe text"));
                }
                out.push_str(&xml_escape(&text));
            } else if !raw_chunk
                .bytes()
                .all(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
            {
                return Err(invalid("unexpected XML character data"));
            }
            input = &input[end..];
        }
        if out.len() > MAX_SVG_BYTES {
            return Err(invalid("normalized SVG byte limit"));
        }
    }
    if !stack.is_empty() || state.elements == 0 {
        return Err(invalid("incomplete SVG document"));
    }
    let (parsed, sources) = parse_with_room_sources(&out)?;
    let curved = sources.iter().any(|s| state.curved_contours.contains(s));
    let report = CadNormalizeReport {
        format: CAD_NORMALIZE_FORMAT.into(),
        normalized_svg: parsed.sanitized_svg.clone(),
        flattened_transforms: state.transforms,
        flattened_curve_commands: state.curves,
        flattened_circles: state.circles,
        curved_room_boundary_detected: curved,
        warnings: if curved {
            vec!["CURVED_BOUNDARY_APPROXIMATED".into()]
        } else {
            Vec::new()
        },
    };
    Ok((report, parsed))
}
