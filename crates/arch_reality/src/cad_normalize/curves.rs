use super::{Affine, CadResult, Point, invalid, sin_cos_degrees};
use std::f64::consts::{PI, TAU};

fn midpoint(a: Point, b: Point) -> Point {
    ((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5)
}

fn chord_distance(p: Point, a: Point, b: Point) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = dx.hypot(dy);
    if len == 0. {
        return (p.0 - a.0).hypot(p.1 - a.1);
    }
    let (ux, uy) = (dx / len, dy / len);
    let along = ((p.0 - a.0) * ux + (p.1 - a.1) * uy).clamp(0., len);
    (p.0 - a.0 - along * ux).hypot(p.1 - a.1 - along * uy)
}

#[derive(Clone, Copy)]
pub(super) enum Bezier {
    Quad(Point, Point, Point),
    Cubic(Point, Point, Point, Point),
}

impl Bezier {
    fn split(self) -> (Self, Self) {
        match self {
            Self::Quad(a, b, c) => {
                let (ab, bc) = (midpoint(a, b), midpoint(b, c));
                let mid = midpoint(ab, bc);
                (Self::Quad(a, ab, mid), Self::Quad(mid, bc, c))
            }
            Self::Cubic(a, b, c, d) => {
                let (ab, bc, cd) = (midpoint(a, b), midpoint(b, c), midpoint(c, d));
                let (abc, bcd) = (midpoint(ab, bc), midpoint(bc, cd));
                let mid = midpoint(abc, bcd);
                (Self::Cubic(a, ab, abc, mid), Self::Cubic(mid, bcd, cd, d))
            }
        }
    }

    pub(super) fn flatten(
        self,
        error: f64,
        limit: usize,
        emit: &mut impl FnMut(Point) -> CadResult<()>,
    ) -> CadResult<bool> {
        if limit == 0 {
            return Err(invalid("curve vertex budget exceeded"));
        }
        let curved = match self {
            Self::Quad(a, b, c) => chord_distance(b, a, c) > 1e-9,
            Self::Cubic(a, b, c, d) => chord_distance(b, a, d).max(chord_distance(c, a, d)) > 1e-9,
        };
        let mut spare = limit - 1;
        self.subdivide(error, &mut spare, 0, emit)?;
        Ok(curved)
    }

    fn subdivide(
        self,
        error: f64,
        spare: &mut usize,
        depth: usize,
        emit: &mut impl FnMut(Point) -> CadResult<()>,
    ) -> CadResult<()> {
        // The finite chord's error tube is convex. If all control points are inside it,
        // the entire Bézier segment lies inside it, including collinear reversals.
        let (bound, end) = match self {
            Self::Quad(a, b, c) => (chord_distance(b, a, c), c),
            Self::Cubic(a, b, c, d) => (chord_distance(b, a, d).max(chord_distance(c, a, d)), d),
        };
        if bound <= error {
            return emit(end);
        }
        if *spare == 0 || depth >= 48 {
            return Err(invalid("Bezier chord tolerance exceeds subdivision budget"));
        }
        *spare -= 1;
        let (left, right) = self.split();
        left.subdivide(error, spare, depth + 1, emit)?;
        right.subdivide(error, spare, depth + 1, emit)
    }
}

pub(super) struct Arc {
    pub radii: Point,
    pub degrees: f64,
    pub large: bool,
    pub sweep: bool,
}

impl Arc {
    pub(super) fn flatten(
        &self,
        endpoints: (Point, Point),
        m: Affine,
        error: f64,
        limit: usize,
        emit: &mut impl FnMut(Point) -> CadResult<()>,
    ) -> CadResult<bool> {
        let (from, to) = endpoints;
        if from == to {
            return Ok(false);
        }
        if limit == 0 {
            return Err(invalid("arc vertex budget exceeded"));
        }
        let (mut rx, mut ry) = (self.radii.0.abs(), self.radii.1.abs());
        if rx == 0. || ry == 0. {
            emit(m.point(to)?)?;
            return Ok(false);
        }

        // SVG 1.1 F.6.5–6.6. Work in the rotated unit circle to avoid fourth powers
        // of the radii in the center calculation.
        let (s, c) = sin_cos_degrees(self.degrees);
        let (dx, dy) = ((from.0 - to.0) * 0.5, (from.1 - to.1) * 0.5);
        let (xp, yp) = (c * dx + s * dy, -s * dx + c * dy);
        let mut u = xp / rx;
        let mut v = yp / ry;
        let mut norm = u.hypot(v);
        if !norm.is_finite() || norm == 0. {
            return Err(invalid("unrepresentable arc radii"));
        }
        if norm > 1. {
            rx *= norm;
            ry *= norm;
            u /= norm;
            v /= norm;
            norm = 1.;
        }
        let sign = if self.large == self.sweep { -1. } else { 1. };
        let offset = sign * ((1. - norm) * (1. + norm)).sqrt();
        let (cx1, cy1) = (offset * (v / norm), -offset * (u / norm));
        let center = (
            c * rx * cx1 - s * ry * cy1 + (from.0 + to.0) * 0.5,
            s * rx * cx1 + c * ry * cy1 + (from.1 + to.1) * 0.5,
        );
        let start = (u - cx1, v - cy1);
        let theta = start.1.atan2(start.0);
        // Cancellation-free central angle from half-chord length `norm` on the unit circle.
        let minor = 2.0 * norm.clamp(0.0, 1.0).asin();
        let mag = if self.large { TAU - minor } else { minor };
        let delta = if self.sweep { mag } else { -mag };

        // Largest singular value of the root-space ellipse axes bounds the sagitta under
        // arbitrary shear or nonuniform scale. The half-angle form also works for tiny errors.
        let [a, b, k, d, _, _] = m.0;
        let (ax, ay, bx, by) = (
            (a * c + k * s) * rx,
            (b * c + d * s) * rx,
            (-a * s + k * c) * ry,
            (-b * s + d * c) * ry,
        );
        let radius = 0.5 * ((ax + by).hypot(ay - bx) + (ax - by).hypot(ay + bx));
        if !radius.is_finite() || radius <= 0. {
            return Err(invalid("unrepresentable transformed ellipse"));
        }
        let max_angle = (4. * (error / (2. * radius)).min(0.5).sqrt().asin()).min(PI);
        let count = (delta.abs() / max_angle).ceil().max(1.);
        if !count.is_finite() || count > limit as f64 {
            return Err(invalid("arc chord tolerance exceeds vertex budget"));
        }
        let count = count as usize;
        for i in 1..count {
            let (st, ct) = (theta + delta * (i as f64 / count as f64)).sin_cos();
            let p = (
                center.0 + c * rx * ct - s * ry * st,
                center.1 + s * rx * ct + c * ry * st,
            );
            emit(m.point(super::checked(p)?)?)?;
        }
        emit(m.point(to)?)?;
        Ok(true)
    }
}
