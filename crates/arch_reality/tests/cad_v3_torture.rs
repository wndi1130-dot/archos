use arch_reality::{
    CAD_NORMALIZE_FORMAT, CadNormalizeOptions, CadNormalizeReport, MAX_SVG_BYTES,
    calibrate_scale_two_point, draft_room_areas, ingest_cad_blueprint_svg,
    normalize_cad_svg_to_linear, parse_and_sanitize_blueprint_svg, score_svg_candidate,
};
use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

type Test = Result<(), Box<dyn Error>>;
type P = (f64, f64);

fn sheet(body: &str) -> String {
    format!(r#"<svg viewBox="0 0 200 200">{body}</svg>"#)
}

fn normalize(body: &str) -> Result<CadNormalizeReport, arch_reality::RealityError> {
    normalize_cad_svg_to_linear(&sheet(body), &CadNormalizeOptions::default())
}

fn path(d: &str) -> String {
    format!(r#"<path d="{d}"/>"#)
}

fn vertices(svg: &str) -> Result<Vec<P>, Box<dyn Error>> {
    let d = svg
        .split_once(" d=\"")
        .ok_or("missing canonical path")?
        .1
        .split('"')
        .next()
        .ok_or("missing d")?;
    let mut words = d.split_ascii_whitespace();
    let mut pts = Vec::new();
    while let Some(op) = words.next() {
        if op == "Z" {
            continue;
        }
        assert!(matches!(op, "M" | "L"));
        pts.push((
            words.next().ok_or("missing x")?.parse()?,
            words.next().ok_or("missing y")?.parse()?,
        ));
    }
    Ok(pts)
}

fn near(a: f64, b: f64, tol: f64) {
    assert!((a - b).abs() <= tol, "{a} vs {b}, tolerance {tol}");
}
fn has_point(points: &[P], p: P) -> bool {
    points.iter().any(|&(x, y)| (x - p.0).hypot(y - p.1) < 1e-9)
}

#[test]
fn quarter_circle_endpoints_radius_chord_error_and_linear_gate() -> Test {
    for d in ["M 100 60 A 40 40 0 0 1 60 100", "m100 60 a40 40 0 01-40 40"] {
        let raw = sheet(&path(d));
        assert!(parse_and_sanitize_blueprint_svg(&raw).is_err());
        let report = normalize_cad_svg_to_linear(&raw, &Default::default())?;
        assert_eq!(report.format, CAD_NORMALIZE_FORMAT);
        assert_eq!(report.flattened_curve_commands, 1);
        let points = vertices(&report.normalized_svg)?;
        assert_eq!(points.first(), Some(&(100., 60.)));
        assert_eq!(points.last(), Some(&(60., 100.)));
        for &(x, y) in &points {
            assert!(x >= 60. && y >= 60.);
            near((x - 60.).hypot(y - 60.), 40., 1e-9);
        }
        for p in points.windows(2) {
            let (x, y) = ((p[0].0 + p[1].0) / 2., (p[0].1 + p[1].1) / 2.);
            near((x - 60.).hypot(y - 60.), 40., 0.75);
        }
        assert_eq!(
            parse_and_sanitize_blueprint_svg(&report.normalized_svg)?.line_count,
            points.len() - 1
        );
    }
    Ok(())
}

#[test]
fn ellipse_rotation_radii_correction_and_all_four_arc_choices() -> Test {
    // The endpoints are opposite on a vertical ellipse of axes 10 and 40. SVG scales the
    // undersized radii (4,1) by ten, before rotating the ellipse through 90 degrees.
    for sweep in [0, 1] {
        let d = format!("M100 60 A4 1 90 0 {sweep} 100 140");
        let pts = vertices(&normalize(&path(&d))?.normalized_svg)?;
        for &(x, y) in &pts {
            near(
                ((x - 100.) / 10.).powi(2) + ((y - 100.) / 40.).powi(2),
                1.,
                1e-9,
            );
        }
        assert!(
            pts.iter()
                .any(|&(x, _)| if sweep == 1 { x > 105. } else { x < 95. })
        );
    }
    for (large, sweep, center) in [
        (0, 1, (60., 60.)),
        (1, 1, (100., 100.)),
        (0, 0, (100., 100.)),
        (1, 0, (60., 60.)),
    ] {
        let pts = vertices(
            &normalize(&path(&format!("M100 60A40 40 0 {large} {sweep} 60 100")))?.normalized_svg,
        )?;
        let mut polygonal_length = 0.;
        for p in pts.windows(2) {
            near((p[1].0 - center.0).hypot(p[1].1 - center.1), 40., 1e-8);
            polygonal_length += (p[1].0 - p[0].0).hypot(p[1].1 - p[0].1);
        }
        near(
            polygonal_length,
            40. * std::f64::consts::FRAC_PI_2 * (1 + 2 * large) as f64,
            2.,
        );
    }
    let pts = vertices(&normalize(&path("M1 2 A0 5 20 0 0 7 9 a2 4 0 1 1 0 0"))?.normalized_svg)?;
    assert_eq!(pts, [(1., 2.), (7., 9.)]);
    Ok(())
}

#[test]
fn quadratic_and_smooth_reflection_have_the_exact_midpoints() -> Test {
    for d in ["M10 70 Q30 30 50 70 T90 70", "m10 70 q20 -40 40 0 t40 0"] {
        let report = normalize(&path(d))?;
        let pts = vertices(&report.normalized_svg)?;
        assert_eq!(report.flattened_curve_commands, 2);
        for p in [(10., 70.), (30., 50.), (50., 70.), (70., 90.), (90., 70.)] {
            assert!(has_point(&pts, p));
        }
    }
    Ok(())
}

#[test]
fn cubic_and_smooth_reflection_have_the_exact_midpoints() -> Test {
    for d in [
        "M10 70 C10 30 50 30 50 70 S90 110 90 70",
        "m10 70 c0 -40 40 -40 40 0 s40 40 40 0",
    ] {
        let report = normalize(&path(d))?;
        let pts = vertices(&report.normalized_svg)?;
        assert_eq!(report.flattened_curve_commands, 2);
        for p in [(10., 70.), (30., 40.), (50., 70.), (70., 100.), (90., 70.)] {
            assert!(has_point(&pts, p));
        }
    }
    // A collinear control polygon may reverse past the endpoints.
    let pts = vertices(&normalize(&path("M50 50Q150 50 52 50"))?.normalized_svg)?;
    assert!(pts.iter().any(|p| p.0 > 95.));
    Ok(())
}

#[test]
fn curved_warning_tracks_only_accepted_closed_room_contours() -> Test {
    let curved = normalize(r#"<path data-room-id="방" d="M20 20 Q60 5 100 20 V100 H20Z"/>"#)?;
    assert!(curved.curved_room_boundary_detected);
    assert_eq!(curved.warnings, ["CURVED_BOUNDARY_APPROXIMATED"]);
    for raw in [
        r#"<path data-cad-role="door_swing" d="M20 20 Q60 5 100 20 V100 H20Z"/>"#,
        r#"<path d="M10 10H100V100H10Z M120 50 Q150 30 180 50"/>"#,
        r#"<path d="M10 10H100V100H10Z M120 50 q1 -1 2 0 z"/>"#,
        r#"<path d="M10 10M20 20 Q60 10 100 20"/>"#,
    ] {
        let report = normalize(raw)?;
        assert!(!report.curved_room_boundary_detected);
        assert!(report.warnings.is_empty());
    }
    Ok(())
}

#[test]
fn nested_transform_order_pivots_and_exact_corners() -> Test {
    let raw = sheet(
        r#"<g transform="translate(10,20)"><g transform="rotate(90 50 50) scale(2)">
        <rect data-room-id="R" x="3" y="4" width="10" height="6"/>
        <text x="3" y="4">거실</text></g></g>"#,
    );
    assert!(parse_and_sanitize_blueprint_svg(&raw).is_err());
    let (r, p) = ingest_cad_blueprint_svg(&raw, &Default::default())?;
    assert_eq!(r.flattened_transforms, 2);
    assert!(!r.normalized_svg.contains("transform"));
    assert!(r.normalized_svg.contains("102,26 102,46 90,46 90,26"));
    assert_eq!(p.rooms[0].min_uv, [90. / 200., 26. / 200.]);
    assert_eq!(p.rooms[0].max_uv, [102. / 200., 46. / 200.]);
    assert_eq!(
        (p.labels[0].norm_u, p.labels[0].norm_v),
        (102. / 200., 26. / 200.)
    );
    let r = normalize(
        r#"<rect x="1" y="2" width="3" height="4" transform="translate(10) scale(3)"/>"#,
    )?;
    assert!(
        r.normalized_svg
            .contains(r#"<rect x="13" y="6" width="9" height="12"/>"#)
    );
    let r = normalize(r#"<rect width="10" height="20" transform="matrix(1 .5 1 1 0 0)"/>"#)?;
    assert!(r.normalized_svg.contains("0,0 10,5 30,25 20,20"));
    Ok(())
}

#[test]
fn singular_nonfinite_out_of_range_and_malformed_values_fail_closed() {
    for t in [
        "matrix(0,0,0,0,0,0)",
        "matrix(1 1 1 1.0000000001 0 0)",
        "scale(0)",
        "scale(NaN)",
        "translate(inf)",
        "scale(1e100)",
        "translate(9999999) scale(2)",
        "rotate(45 1)",
        "translate(,1)",
        "scale(1,,2)",
        "scale(2,)",
        "scale(2),",
        "flip(1)",
    ] {
        assert!(
            normalize(&format!(r#"<line x2="10" transform="{t}"/>"#)).is_err(),
            "{t}"
        );
    }
    for body in [
        r#"<g transform="scale(.001)"><g transform="scale(.001)"/></g>"#,
        r#"<line x1="10000001"/>"#,
        r#"<circle cx="NaN" r="2"/>"#,
        r#"<path d="M1 1Q1 2 1 Inf"/>"#,
        r#"<path d="M0 0A2 2 0 2 1 4 4"/>"#,
    ] {
        assert!(normalize(body).is_err());
    }
}

#[test]
fn hard_budgets_apply_before_expansion_in_root_units() {
    let opt = CadNormalizeOptions {
        max_total_output_vertices: 5,
        ..Default::default()
    };
    for body in [
        r#"<circle r="1"/>"#,
        r#"<rect width="5" height="2"/><line x2="1"/>"#,
        r#"<path d="M0 0Q0 100 100 0"/>"#,
        r#"<polyline points="0,0 1,1 2,2 3,3 4,4 5,5"/>"#,
    ] {
        assert!(normalize_cad_svg_to_linear(&sheet(body), &opt).is_err());
    }
    let opt = CadNormalizeOptions {
        max_curve_segments_per_cmd: 1,
        ..Default::default()
    };
    let tiny = r#"<path d="M0 0Q0 .1 1 0"/>"#;
    assert!(normalize_cad_svg_to_linear(&sheet(tiny), &opt).is_ok());
    assert!(
        normalize_cad_svg_to_linear(
            &sheet(&format!(r#"<g transform="scale(100)">{tiny}</g>"#)),
            &opt
        )
        .is_err()
    );
    for d in ["M50 50A40 40 0 1 1 100 100", "M0 0C100 100 100 -100 200 0"] {
        assert!(normalize_cad_svg_to_linear(&sheet(&path(d)), &opt).is_err());
    }
    for tol in [0., -1., f64::NAN, f64::INFINITY] {
        assert!(
            normalize_cad_svg_to_linear(
                &sheet(""),
                &CadNormalizeOptions {
                    max_chord_error: tol,
                    ..Default::default()
                }
            )
            .is_err()
        );
    }
}

#[test]
fn stage_one_rejects_active_xml_entities_duplicates_and_smuggled_roots() {
    for body in [
        "<script/>",
        "<foreignObject/>",
        "<use/>",
        "<image/>",
        "<animate/>",
        "<set/>",
        r#"<g onload="x"/>"#,
        r#"<rect style="color:red"/>"#,
        r#"<rect href="x"/>"#,
        r#"<path xlink:href="x"/>"#,
        r#"<rect fill="url(#s)"/>"#,
        r#"<text>&unlisted;</text>"#,
        r#"<rect id="java&#x73;cript:x"/>"#,
        r#"<rect id="vbscript:x"/>"#,
        r#"<rect id="data:text/plain,x"/>"#,
        r#"<circle r="2" R="3"/>"#,
        r#"<g transform="scale(1)" transform="scale(1)"/>"#,
        r#"<circle r="2"cx="1"/>"#,
        r#"<rect d="M0 0"/>"#,
        r#"<text>&#0;</text>"#,
        "<!DOCTYPE svg>",
        "<g></svg>",
        "<svg></svg>",
    ] {
        assert!(normalize(body).is_err(), "{body}");
    }
    for raw in [
        "<!DOCTYPE svg><svg></svg>",
        "<script/><svg></svg>",
        "<svg></svg><script/>",
        "<svg></svg><svg></svg>",
    ] {
        assert!(normalize_cad_svg_to_linear(raw, &Default::default()).is_err());
    }
}

#[test]
fn bytes_depth_and_element_caps_cover_the_raw_document() {
    assert!(normalize(&" ".repeat(MAX_SVG_BYTES)).is_err());
    assert!(normalize(&(String::from("<g>").repeat(64) + &"</g>".repeat(64))).is_err());
    assert!(normalize(&"<g/>".repeat(10_000)).is_err());
    assert!(normalize(&"<g/>".repeat(9_999)).is_ok());
}

#[test]
fn circle_becomes_a_closed_16_vertex_polygon_under_affine_scale() -> Test {
    let src = r#"<circle data-cad-role="grid" cx="10" cy="20" r="5" transform="translate(4,6) scale(2,3)"/>"#;
    assert!(parse_and_sanitize_blueprint_svg(&sheet(src)).is_err());
    let (r, p) = ingest_cad_blueprint_svg(&sheet(src), &Default::default())?;
    assert_eq!(r.flattened_circles, 1);
    assert!(r.normalized_svg.contains("<polygon"));
    assert!(!r.normalized_svg.contains("<circle"));
    let points = r
        .normalized_svg
        .split_once("points=\"")
        .ok_or("missing points")?
        .1
        .split('"')
        .next()
        .ok_or("points")?;
    assert_eq!(points.split_whitespace().count(), 16);
    for pair in points.split_whitespace() {
        let (x, y) = pair.split_once(',').ok_or("point")?;
        near(
            ((x.parse::<f64>()? - 24.) / 10.).powi(2) + ((y.parse::<f64>()? - 66.) / 15.).powi(2),
            1.,
            1e-9,
        );
    }
    assert!(p.rooms.is_empty());
    assert_eq!(p.line_count, 16);
    Ok(())
}

#[test]
fn double_shell_and_four_unlabeled_rooms_never_double_count_area() -> Test {
    let rooms = [(22, 22), (102, 22), (22, 102), (102, 102)]
        .map(|(x, y)| format!(r#"<rect x="{x}" y="{y}" width="74" height="74"/>"#))
        .join("");
    for role in ["", r#" data-cad-role="wall""#] {
        for shell in [
            format!(r#"<rect{role} x="15" y="15" width="170" height="170"/>"#),
            format!(r#"<polygon{role} points="15,15 185,15 185,185 15,185"/>"#),
        ] {
            for body in [format!("{shell}{rooms}"), format!("{rooms}{shell}")] {
                let p = parse_and_sanitize_blueprint_svg(&sheet(&body))?;
                assert_eq!(p.rooms.len(), 4);
                let c = calibrate_scale_two_point(p.viewbox, [0., 0.], [1., 0.], 20000.)?;
                let mut area = 0.;
                for row in draft_room_areas(&p, &c)? {
                    area += row.area_m2.parse::<f64>()?;
                }
                near(area, 4. * 7.4 * 7.4, 0.01);
            }
        }
    }
    Ok(())
}

#[test]
fn strip_thresholds_use_physical_aspect_and_protect_explicit_rooms() -> Test {
    let raw = r#"<svg viewBox="0 0 800 200"><rect x="20" y="20" width="400" height="50"/>
        <polygon points="10,10 150,10 150,20 10,20"/><path d="M20 30h400v50H20Z"/>
        <rect id="wall-handle" x="30" y="20" width="11" height="70"/>
        <rect data-room-id="진입로" x="20" y="20" width="400" height="50"/></svg>"#;
    let p = parse_and_sanitize_blueprint_svg(raw)?;
    assert_eq!(p.rooms.len(), 1);
    assert_eq!(p.rooms[0].room_id, "진입로");
    Ok(())
}

#[test]
fn annotation_diagonals_keep_geometry_caps_and_leave_wall_score_unchanged() -> Test {
    let base = r#"<rect data-room-id="R" x="10" y="10" width="120" height="100"/>"#;
    let mut body = String::from(base);
    for i in 0..20 {
        body.push_str(&format!(
            r#"<line data-cad-role="hatch" x1="{i}" y1="6" x2="{}" y2="10"/>"#,
            i + 4
        ));
    }
    body.push_str(r#"<polyline data-cad-role="door_swing" points="10,10 14,11 18,15"/>"#);
    let tiled = sheet(&body);
    assert_eq!(parse_and_sanitize_blueprint_svg(&tiled)?.line_count, 26);
    assert_eq!(score_svg_candidate(&tiled, &tiled).orthogonality_score, 1.);
    let ordinary = tiled.replace(r#" data-cad-role="hatch""#, "");
    assert!(score_svg_candidate(&ordinary, &ordinary).orthogonality_score < 0.2);
    for bad in ["unknown", "circle", "ROOM", "grid wall", ""] {
        let b = format!(r#"<rect data-cad-role="{bad}"/>"#);
        assert!(parse_and_sanitize_blueprint_svg(&sheet(&b)).is_err());
        assert!(normalize(&b).is_err());
    }
    Ok(())
}

#[test]
fn inside_furniture_and_columns_with_and_without_metadata_are_filtered() -> Test {
    for room in [
        r#"<rect x="10" y="10" width="140" height="140"/>"#,
        r#"<rect data-room-id="거실" x="10" y="10" width="140" height="140"/>"#,
    ] {
        let clutter = r#"<rect x="20" y="20" width="17" height="17"/>
            <path id="block-17" d="M70 20h40v40H70Z"/>
            <polygon points="25,70 55,70 55,100 25,100"/>
            <rect data-room-id="not-a-room" data-cad-role="column" x="160" y="20" width="30" height="80"/>
            <rect data-cad-role="furniture" x="160" y="110" width="30" height="60"/>"#;
        let p = parse_and_sanitize_blueprint_svg(&sheet(&format!("{clutter}{room}")))?;
        assert_eq!(p.rooms.len(), 1);
        assert_eq!(p.rooms[0].min_uv, [0.05, 0.05]);
    }
    // Explicit child rooms survive even when they meet the relative furniture threshold.
    let p = parse_and_sanitize_blueprint_svg(&sheet(
        r#"<rect data-room-id="P" width="140" height="140"/>
        <rect data-room-id="C" x="10" y="10" width="20" height="20"/>"#,
    ))?;
    assert_eq!(p.rooms.len(), 2);
    Ok(())
}

#[test]
fn dimensions_grids_and_elevations_never_become_opening_tags_or_room_names() -> Test {
    let mut body = String::from(r#"<rect x="10" y="10" width="150" height="150"/>"#);
    for label in [
        "X1", "X99", "Y2", "Y99", "A", "Z", "3,600", "4,800", "12,400", "12400", "GL+0.00",
        "FL+3,200", "SL-100", "1:100", "WD-1", "FD-1", "AW-101", "SD-2", "거실",
    ] {
        body.push_str(&format!(r#"<text x="30" y="30">{label}</text>"#));
    }
    body.push_str(r#"<text data-cad-role="dimension" x="30" y="30">WD-99</text>"#);
    let p = parse_and_sanitize_blueprint_svg(&sheet(&body))?;
    let expected = ["WD-1", "FD-1", "AW-101", "SD-2"]
        .map(|s| (s.to_owned(), 1))
        .into_iter()
        .collect();
    assert_eq!(p.opening_tag_counts, expected);
    assert_eq!(p.rooms[0].room_id, "거실");
    Ok(())
}

const APARTMENT: &str = r#"<rect data-cad-role="wall" x="5" y="5" width="190" height="160"/>
    <path data-room-id="L" d="M10 20 H90 V50 H50 V100 H10Z"/>
    <path data-room-id="U" d="M105 20 H125 V65 H165 V20 H185 V100 H105Z"/>
    <rect data-cad-role="column" x="12" y="22" width="6" height="6"/>"#;

#[test]
fn concave_rooms_use_independent_rectangle_areas_and_two_point_scale() -> Test {
    let p = parse_and_sanitize_blueprint_svg(&sheet(APARTMENT))?;
    let cal = calibrate_scale_two_point(p.viewbox, [0.1, 0.2], [0.6, 0.2], 10_000.)?;
    let exact = BTreeMap::from([("L", 80. * 30. + 40. * 50.), ("U", 80. * 80. - 40. * 45.)]);
    assert_eq!(p.rooms.len(), 2);
    for row in draft_room_areas(&p, &cal)? {
        let units = exact[row.room_id.as_str()];
        near(
            p.room_polygon_areas_norm[&row.room_id],
            units / 40_000.,
            0.001,
        );
        assert_eq!(row.basis, "POLYGON_SHOELACE");
        near(row.area_m2.parse()?, units * 0.01, 0.01);
    }
    Ok(())
}

#[test]
fn quarter_turn_preserves_each_floor_area_and_room_identity() -> Test {
    let (_, base) = ingest_cad_blueprint_svg(&sheet(APARTMENT), &Default::default())?;
    for degrees in [90, 180, 270] {
        let raw = sheet(&format!(
            r#"<g transform="rotate({degrees} 100 100)">{APARTMENT}</g>"#
        ));
        let (_, rotated) = ingest_cad_blueprint_svg(&raw, &Default::default())?;
        assert_eq!(rotated.rooms.len(), 2);
        for (id, area) in &base.room_polygon_areas_norm {
            near(rotated.room_polygon_areas_norm[id], *area, 1e-6);
        }
        near(
            base.room_polygon_areas_norm.values().sum(),
            rotated.room_polygon_areas_norm.values().sum(),
            1e-6,
        );
    }
    Ok(())
}

// Cargo reserves this directory inside the configured target specifically for integration
// test artifacts. Keep the generated pairs there for inspection without touching source files.
fn scratch(label: &str) -> io::Result<PathBuf> {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"));
    fs::create_dir_all(root)?;
    for n in 0..1000 {
        let dir = root.join(format!("{label}-{}-{n}", std::process::id()));
        match fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("no unused CAD test directory"))
}

// Only the Child handle returned by spawn is waited on or terminated. A hung CLI cannot
// block the test runner indefinitely. Each invocation emits at most one short JSON/status.
fn cli(args: &[&str], out: &Path) -> io::Result<Output> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_arch_svg_synth"))
        .args(args)
        .arg("--out")
        .arg(out)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let deadline = Instant::now() + Duration::from_secs(60);
    while child.try_wait()?.is_none() {
        if Instant::now() >= deadline {
            child.kill()?;
            child.wait()?;
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "CAD fixture generation timed out",
            ));
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    child.wait_with_output()
}

fn successful(output: Output) -> Result<String, Box<dyn Error>> {
    if !output.status.success() {
        return Err(format!(
            "synth {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        )
        .into());
    }
    Ok(String::from_utf8(output.stdout)?)
}

fn dataset_bytes(dir: &Path, count: usize) -> Result<BTreeMap<String, Vec<u8>>, Box<dyn Error>> {
    let mut files = BTreeMap::new();
    for sub in ["images", "svgs"] {
        let mut n = 0;
        for item in fs::read_dir(dir.join(sub))? {
            let entry = item?;
            let key = format!("{sub}/{}", entry.file_name().to_string_lossy());
            files.insert(key, fs::read(entry.path())?);
            n += 1;
        }
        assert_eq!(n, count);
    }
    files.insert("dataset.jsonl".into(), fs::read(dir.join("dataset.jsonl"))?);
    Ok(files)
}

fn verify_raster_labels(img: &image::RgbImage, p: &arch_reality::ParsedBlueprintSvg) {
    let scale = (img.width() / 256).max(1);
    for label in &p.labels {
        let x = (label.norm_u * f64::from(img.width())).round() as u32;
        let baseline = (label.norm_v * f64::from(img.height())).round() as u32;
        let (advance, height) = if label.text.is_ascii() {
            (6, 7)
        } else {
            (12, 11)
        };
        for (i, ch) in label.text.chars().enumerate() {
            let left = x + i as u32 * advance * scale;
            let dark = (baseline - height * scale..baseline)
                .flat_map(|y| (left..left + (advance - 1) * scale).map(move |cx| (cx, y)))
                .filter(|&(cx, y)| img.get_pixel(cx, y).0[0] < 160)
                .count();
            assert!(
                dark >= 2 * scale.pow(2) as usize,
                "missing raster glyph {ch} in {}",
                label.text
            );
        }
    }
}

#[test]
fn val_v3_torture_30_pairs_have_exact_independent_truth_and_reproducible_bytes() -> Test {
    let out = scratch("val_v3_torture")?;
    let args = [
        "--difficulty",
        "torture",
        "--count",
        "30",
        "--size",
        "256",
        "--seed",
        "71203",
    ];
    successful(cli(&args, &out)?)?;
    let bytes = dataset_bytes(&out, 30)?;
    let manifest = std::str::from_utf8(&bytes["dataset.jsonl"])?;
    let rooms: BTreeSet<_> = ["A-LIVING", "A-KITCHEN", "B-BED", "B-BATH"]
        .into_iter()
        .collect();
    let tags: BTreeMap<_, _> = ["WD-1", "FD-1", "AW-1", "SD-1"]
        .map(|s| (s.to_owned(), 1))
        .into_iter()
        .collect();
    let mut shapes = BTreeSet::new();
    let (mut clean, mut total_rooms, mut false_rooms, mut total_tags, mut false_tags) =
        (0, 0, 0, 0, 0);
    let mut rewards = Vec::new();
    for (i, line) in manifest.lines().enumerate() {
        let rec: serde_json::Value = serde_json::from_str(line)?;
        assert_eq!(rec["id"], format!("plan_{i:05}"));
        assert_eq!(rec["visual_text_parity"], true);
        assert_eq!(rec["synthetic_provenance"], "ARCHOS_SYNTH_ZERO_PII");
        let svg_key = rec["svg_path"].as_str().ok_or("missing svg_path")?;
        let png_key = rec["image"].as_str().ok_or("missing image")?;
        let svg = std::str::from_utf8(&bytes[svg_key])?;
        assert_eq!(rec["target_svg"], svg);
        let gt = parse_and_sanitize_blueprint_svg(svg)?;
        clean += 1;
        let actual: BTreeSet<_> = gt.rooms.iter().map(|r| r.room_id.as_str()).collect();
        total_rooms += gt.rooms.len();
        false_rooms += actual.difference(&rooms).count();
        assert_eq!(actual, rooms);
        assert_eq!(gt.rooms.len(), rooms.len());
        assert_eq!(gt.room_polygon_areas_norm.len(), 4);
        for r in &gt.rooms {
            shapes.insert((
                r.room_id.clone(),
                r.min_uv.map(f64::to_bits),
                r.max_uv.map(f64::to_bits),
            ));
            if matches!(r.room_id.as_str(), "A-LIVING" | "B-BED") {
                let bbox = (r.max_uv[0] - r.min_uv[0]) * (r.max_uv[1] - r.min_uv[1]);
                assert!(gt.room_polygon_areas_norm[&r.room_id] < bbox - 0.001);
            }
        }
        false_tags += gt
            .opening_tag_counts
            .keys()
            .filter(|k| !tags.contains_key(*k))
            .count();
        total_tags += gt.opening_tag_counts.values().sum::<usize>();
        assert_eq!(gt.opening_tag_counts, tags);
        for role in [
            "room",
            "wall",
            "hatch",
            "grid",
            "dimension",
            "door_swing",
            "column",
            "furniture",
            "opening_tag",
            "title",
        ] {
            assert!(svg.contains(&format!(r#"data-cad-role="{role}""#)));
        }
        for label in [
            "X1", "X2", "X3", "X4", "Y1", "Y2", "Y3", "3,600", "4,200", "6,000", "거실", "주방",
            "안방", "욕실",
        ] {
            assert!(gt.labels.iter().any(|l| l.text == label));
        }
        let img = image::load_from_memory_with_format(&bytes[png_key], image::ImageFormat::Png)?
            .to_rgb8();
        assert_eq!(img.dimensions(), (256, 256));
        verify_raster_labels(&img, &gt);
        let score = score_svg_candidate(svg, svg);
        assert!(score.xml_valid && score.security_clean);
        assert!(score.rlvr_reward >= 0.999);
        rewards.push(score.rlvr_reward);
    }
    assert_eq!(clean, 30);
    assert!(shapes.len() >= 30);
    let mut second = args.to_vec();
    second.push("--overwrite");
    successful(cli(&second, &out)?)?;
    let repeat = dataset_bytes(&out, 30)?;
    assert_eq!(
        bytes.keys().collect::<Vec<_>>(),
        repeat.keys().collect::<Vec<_>>()
    );
    for (name, original) in &bytes {
        assert!(original == &repeat[name], "different bytes for {name}");
    }
    let min = rewards.iter().copied().fold(1., f64::min);
    let avg = rewards.iter().sum::<f64>() / clean as f64;
    assert_eq!(min, 1.);
    println!(
        "val_v3_torture clean={clean}/30 rooms={total_rooms} false_rooms={false_rooms} tags={total_tags} false_tags={false_tags} min_rlvr={min:.3} mean_rlvr={avg:.3} byte_identical={}/{} manifest_sha256={} dir={}",
        bytes.len(),
        repeat.len(),
        arch_schema::sha256_hex(&bytes["dataset.jsonl"]),
        out.display()
    );
    Ok(())
}

#[test]
fn torture_cli_three_pairs_refuses_nonempty_output_and_preserves_existing_files() -> Test {
    let out = scratch("torture_cli")?;
    let args = [
        "--difficulty",
        "torture",
        "--count",
        "3",
        "--size",
        "257",
        "--seed",
        "5",
    ];
    successful(cli(&args, &out)?)?;
    let before = dataset_bytes(&out, 3)?;
    for i in 0..3 {
        let png = &before[&format!("images/plan_{i:05}.png")];
        assert_eq!(image::load_from_memory(png)?.width(), 257);
        let svg = std::str::from_utf8(&before[&format!("svgs/plan_{i:05}.svg")])?;
        assert_eq!(parse_and_sanitize_blueprint_svg(svg)?.rooms.len(), 4);
    }
    let rejected = cli(&args, &out)?;
    assert!(!rejected.status.success());
    assert!(String::from_utf8(rejected.stderr)?.contains("OUTPUT_DIR_NOT_EMPTY"));
    assert!(before == dataset_bytes(&out, 3)?);
    let file = out.join("svgs/plan_00000.svg");
    let name = file.to_str().ok_or("unrepresentable file path")?;
    let scored = successful(cli(&["--score", name, name], &out)?)?;
    let score: serde_json::Value = serde_json::from_str(&scored)?;
    assert_eq!(score["rlvr_reward"], 1.0);
    Ok(())
}

#[test]
fn default_dataset_is_byte_identical_to_explicit_standard_and_rejects_bad_difficulty() -> Test {
    let dir = scratch("standard_cli")?;
    let out = dir.join("dataset");
    for args in [&["--difficulty", "unknown"][..], &["--difficulty"][..]] {
        assert!(!cli(args, &out)?.status.success());
        assert!(!out.exists());
    }
    let args = ["--count", "2", "--size", "256", "--seed", "2026"];
    successful(cli(&args, &out)?)?;
    let before = dataset_bytes(&out, 2)?;
    let mut standard = args.to_vec();
    standard.extend(["--difficulty", "standard", "--overwrite"]);
    successful(cli(&standard, &out)?)?;
    assert!(before == dataset_bytes(&out, 2)?);
    Ok(())
}

#[test]
fn cad_01_near_full_circle_arc_does_not_collapse_from_cancellation() -> Test {
    let raw = sheet(&path("M0 0 A100 100 0 1 1 1e-16 1e-16"));
    let report = normalize_cad_svg_to_linear(&raw, &Default::default())?;
    let pts = vertices(&report.normalized_svg)?;
    assert!(
        pts.len() >= 20,
        "near-360 arc collapsed to {} points",
        pts.len()
    );
    let mut arc_len = 0.0;
    for w in pts.windows(2) {
        arc_len += (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1);
    }
    near(arc_len, std::f64::consts::TAU * 100.0, 25.0);
    Ok(())
}

#[test]
fn cad_02_large_circle_adapts_vertex_count_and_flags_curved_room() -> Test {
    let raw = sheet(r#"<circle data-room-id="원형홀" cx="100" cy="100" r="80"/>"#);
    let (report, parsed) = ingest_cad_blueprint_svg(&raw, &Default::default())?;
    assert_eq!(parsed.rooms.len(), 1);
    assert!(report.curved_room_boundary_detected);
    assert_eq!(report.warnings, ["CURVED_BOUNDARY_APPROXIMATED"]);
    let points = report
        .normalized_svg
        .split_once("points=\"")
        .ok_or("missing points")?
        .1
        .split('"')
        .next()
        .ok_or("points")?;
    let count = points.split_whitespace().count();
    assert!(
        count >= 23,
        "r=80 circle needs >=23 vertices for 0.75 tol, got {count}"
    );
    let sagitta = 80.0 * (1.0 - (std::f64::consts::PI / count as f64).cos());
    assert!(sagitta <= 0.75, "sagitta {sagitta} exceeds 0.75");
    let tight = CadNormalizeOptions {
        max_chord_error: 0.01,
        max_curve_segments_per_cmd: 32,
        ..Default::default()
    };
    assert!(normalize_cad_svg_to_linear(&raw, &tight).is_err());
    Ok(())
}

#[test]
fn cad_03_explicit_room_role_protects_corridor_aspect_ratio() -> Test {
    let raw = sheet(r#"<rect data-cad-role="room" x="10" y="90" width="160" height="15"/>"#);
    let parsed = parse_and_sanitize_blueprint_svg(&raw)?;
    assert_eq!(parsed.rooms.len(), 1);
    Ok(())
}

#[test]
fn cad_04_nested_double_wall_and_single_room_concentric_shell_suppressed() -> Test {
    let rooms = [(22, 22), (102, 22), (22, 102), (102, 102)]
        .map(|(x, y)| format!(r#"<rect x="{x}" y="{y}" width="74" height="74"/>"#))
        .join("");
    let nested = format!(
        r#"<rect x="10" y="10" width="180" height="180"/><rect x="15" y="15" width="170" height="170"/>{rooms}"#
    );
    let p_nested = parse_and_sanitize_blueprint_svg(&sheet(&nested))?;
    assert_eq!(p_nested.rooms.len(), 4);

    let single = r#"<rect x="10" y="10" width="180" height="180"/><rect x="18" y="18" width="164" height="164"/>"#;
    let p_single = parse_and_sanitize_blueprint_svg(&sheet(single))?;
    assert_eq!(p_single.rooms.len(), 1);
    near(p_single.rooms[0].min_uv[0], 18.0 / 200.0, 1e-6);
    Ok(())
}

#[test]
fn cad_05_concave_l_shape_pocket_does_not_delete_outside_bathroom() -> Test {
    let body =
        r#"<path d="M10 10H150V60H60V150H10Z"/><rect x="90" y="90" width="30" height="30"/>"#;
    let parsed = parse_and_sanitize_blueprint_svg(&sheet(body))?;
    assert_eq!(parsed.rooms.len(), 2);
    Ok(())
}

#[test]
fn cad_06_repeated_bare_moveto_subpath_bomb_rejected_fail_closed() {
    let bomb = "M0 0 ".repeat(25_000);
    let raw = sheet(&path(&bomb));
    assert!(parse_and_sanitize_blueprint_svg(&raw).is_err());
}

#[test]
fn cad_07_tspan_role_and_coordinates_respected_on_label_extraction() -> Test {
    let body = r#"<rect x="10" y="10" width="140" height="140"/>
        <text x="10" y="10"><tspan data-cad-role="dimension">WD-99</tspan></text>
        <text><tspan x="40" y="50">거실</tspan></text>"#;
    let parsed = parse_and_sanitize_blueprint_svg(&sheet(body))?;
    assert!(parsed.opening_tag_counts.is_empty());
    assert_eq!(parsed.rooms.len(), 1);
    assert_eq!(parsed.rooms[0].room_id, "거실");
    let living = parsed
        .labels
        .iter()
        .find(|l| l.text == "거실")
        .ok_or("missing living label")?;
    near(living.norm_u, 40.0 / 200.0, 1e-6);
    near(living.norm_v, 50.0 / 200.0, 1e-6);
    Ok(())
}

#[test]
fn cad_08_degenerate_zero_radius_arc_does_not_flag_curved_room() -> Test {
    let raw = sheet(r#"<path data-room-id="방" d="M20 20 A0 40 0 0 1 100 20 V100 H20Z"/>"#);
    let report = normalize_cad_svg_to_linear(&raw, &Default::default())?;
    assert!(!report.curved_room_boundary_detected);
    assert!(report.warnings.is_empty());
    assert_eq!(report.flattened_curve_commands, 0);
    Ok(())
}

#[test]
fn cad_09_entity_outside_root_svg_is_rejected() {
    assert!(normalize_cad_svg_to_linear("<svg></svg>&#32;", &Default::default()).is_err());
    assert!(normalize_cad_svg_to_linear("&#32;<svg></svg>", &Default::default()).is_err());
}

#[test]
fn cad_10_hatch_lines_do_not_penalize_gt_vs_candidate_orthogonality() -> Test {
    let gt = sheet(r#"<rect data-room-id="R" x="10" y="10" width="120" height="100"/>"#);
    let mut cand_body =
        String::from(r#"<rect data-room-id="R" x="10" y="10" width="120" height="100"/>"#);
    for i in 0..20 {
        cand_body.push_str(&format!(
            r#"<line data-cad-role="hatch" x1="{i}" y1="6" x2="{}" y2="10"/>"#,
            i + 4
        ));
    }
    let cand = sheet(&cand_body);
    let score = score_svg_candidate(&gt, &cand);
    near(score.orthogonality_score, 1.0, 1e-9);
    near(score.rlvr_reward, 1.0, 1e-9);

    // Meanwhile, degrading the candidate by dropping the room or inflating un-roled walls drops RLVR.
    let dropped_room = sheet(r#"<line x1="10" y1="10" x2="130" y2="10"/>"#);
    let degraded = score_svg_candidate(&gt, &dropped_room);
    assert!(
        degraded.rlvr_reward < 0.70,
        "expected drop, got {}",
        degraded.rlvr_reward
    );

    // Stage-1 curved + rotated integration check on a multi-room CAD plan.
    let curved_plan = sheet(
        r#"<g transform="rotate(90 100 100)">
            <rect data-cad-role="wall" x="10" y="10" width="180" height="180"/>
            <path data-room-id="L" d="M20 20H140V80H80V140H20Z"/>
            <path data-cad-role="door_swing" d="M80 80 A20 20 0 0 1 100 100"/>
            <text x="40" y="50">거실</text>
        </g>"#,
    );
    let (norm_report, norm_parsed) = ingest_cad_blueprint_svg(&curved_plan, &Default::default())?;
    assert_eq!(norm_report.flattened_transforms, 1);
    assert_eq!(norm_report.flattened_curve_commands, 1);
    assert!(!norm_report.curved_room_boundary_detected);
    assert_eq!(norm_parsed.rooms.len(), 1);
    near(
        norm_parsed.room_polygon_areas_norm["L"],
        (120.0 * 60.0 + 60.0 * 60.0) / 40_000.0,
        1e-6,
    );
    Ok(())
}
