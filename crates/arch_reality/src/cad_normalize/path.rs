use super::curves::{Arc, Bezier};
use super::{
    Affine, Budget, CadResult, Import, MAX_POLY_VERTICES, Numbers, Point, checked, invalid, num,
};

struct Args<'a, 'b> {
    numbers: &'a mut Numbers<'b>,
    allow_comma: bool,
}

impl Args<'_, '_> {
    fn separate(&mut self) {
        if self.allow_comma {
            self.numbers.separator();
        } else {
            self.numbers.space();
        }
        self.allow_comma = true;
    }
    fn scalar(&mut self) -> CadResult<f64> {
        self.separate();
        self.numbers.number()
    }
    fn point(&mut self, base: Point) -> CadResult<Point> {
        checked((base.0 + self.scalar()?, base.1 + self.scalar()?))
    }
    fn flag(&mut self) -> CadResult<bool> {
        self.separate();
        if self.numbers.eat(b'0') {
            Ok(false)
        } else if self.numbers.eat(b'1') {
            Ok(true)
        } else {
            Err(invalid("arc flag must be 0 or 1"))
        }
    }
}

#[derive(Default)]
struct Contour {
    points: Vec<Point>,
    curved: bool,
}

impl Contour {
    fn push(&mut self, p: Point, budget: &mut Budget) -> CadResult<()> {
        if self.points.len() >= MAX_POLY_VERTICES {
            return Err(invalid("path contour vertex cap exceeded"));
        }
        budget.take(1)?;
        self.points.push(p);
        Ok(())
    }

    fn finish(&mut self, close: bool, out: &mut String, index: &mut usize, state: &mut Import<'_>) {
        if self.points.len() >= 2 {
            if !out.is_empty() {
                out.push(' ');
            }
            for (i, &(x, y)) in self.points.iter().enumerate() {
                out.push_str(if i == 0 { "M " } else { " L " });
                out.push_str(&num(x));
                out.push(' ');
                out.push_str(&num(y));
            }
            if close {
                out.push_str(" Z");
            }
            if self.curved {
                state.curved_contours.insert((state.elements, *index));
            }
            *index += 1;
        }
        self.points.clear();
        self.curved = false;
    }
}

enum Control {
    None,
    Quad(Point),
    Cubic(Point),
}

fn reflect(p: Point, center: Point) -> CadResult<Point> {
    checked((2. * center.0 - p.0, 2. * center.1 - p.1))
}

pub(super) fn linearize(raw: &str, m: Affine, state: &mut Import<'_>) -> CadResult<String> {
    let mut n = Numbers::new(raw);
    let mut out = String::new();
    let mut contour = Contour::default();
    let mut index = 0;
    let mut cur = (0., 0.);
    let mut start = None;
    let mut repeat = None;
    let mut control = Control::None;
    loop {
        n.space();
        let Some(b) = n.byte() else {
            break;
        };
        let explicit = b.is_ascii_alphabetic();
        let cmd = if explicit {
            n.pos += 1;
            b
        } else {
            repeat.ok_or_else(|| invalid("path needs a command"))?
        };
        let kind = cmd.to_ascii_uppercase();
        if kind != b'M' && start.is_none() {
            return Err(invalid("path must start with moveto"));
        }
        let base = if cmd.is_ascii_lowercase() {
            cur
        } else {
            (0., 0.)
        };
        let mut a = Args {
            numbers: &mut n,
            allow_comma: !explicit,
        };
        match kind {
            b'M' => {
                contour.finish(false, &mut out, &mut index, state);
                cur = a.point(base)?;
                start = Some(cur);
                contour.push(m.point(cur)?, &mut state.budget)?;
                repeat = Some(if cmd == b'M' { b'L' } else { b'l' });
                control = Control::None;
            }
            b'Z' => {
                contour.finish(true, &mut out, &mut index, state);
                cur = start.ok_or_else(|| invalid("close without subpath"))?;
                repeat = None;
                control = Control::None;
            }
            b'L' | b'H' | b'V' | b'Q' | b'T' | b'C' | b'S' | b'A' => {
                if contour.points.is_empty() {
                    contour.push(m.point(cur)?, &mut state.budget)?;
                }
                let error = state.options.max_chord_error;
                let limit = state
                    .options
                    .max_curve_segments_per_cmd
                    .min(state.budget.0)
                    .min(MAX_POLY_VERTICES - contour.points.len());
                let mut emit = |p| contour.push(p, &mut state.budget);
                let mut next_control = Control::None;
                let (next_cur, did_curve) = match kind {
                    b'Q' | b'T' => {
                        let cp = if kind == b'Q' {
                            a.point(base)?
                        } else if let Control::Quad(prev) = control {
                            reflect(prev, cur)?
                        } else {
                            cur
                        };
                        let end = a.point(base)?;
                        let curved = Bezier::Quad(m.point(cur)?, m.point(cp)?, m.point(end)?)
                            .flatten(error, limit, &mut emit)?;
                        next_control = Control::Quad(cp);
                        (end, curved)
                    }
                    b'C' | b'S' => {
                        let c1 = if kind == b'C' {
                            a.point(base)?
                        } else if let Control::Cubic(prev) = control {
                            reflect(prev, cur)?
                        } else {
                            cur
                        };
                        let c2 = a.point(base)?;
                        let end = a.point(base)?;
                        let curved =
                            Bezier::Cubic(m.point(cur)?, m.point(c1)?, m.point(c2)?, m.point(end)?)
                                .flatten(error, limit, &mut emit)?;
                        next_control = Control::Cubic(c2);
                        (end, curved)
                    }
                    b'A' => {
                        let arc = Arc {
                            radii: (a.scalar()?, a.scalar()?),
                            degrees: a.scalar()?,
                            large: a.flag()?,
                            sweep: a.flag()?,
                        };
                        let end = a.point(base)?;
                        let curved = arc.flatten((cur, end), m, error, limit, &mut emit)?;
                        (end, curved)
                    }
                    _ => {
                        let end = match kind {
                            b'H' => checked((base.0 + a.scalar()?, cur.1))?,
                            b'V' => checked((cur.0, base.1 + a.scalar()?))?,
                            _ => a.point(base)?,
                        };
                        emit(m.point(end)?)?;
                        (end, false)
                    }
                };
                cur = next_cur;
                if did_curve {
                    contour.curved = true;
                    state.curves += 1;
                }
                control = next_control;
                repeat = Some(cmd);
            }
            _ => return Err(invalid("unsupported path command")),
        }
    }
    contour.finish(false, &mut out, &mut index, state);
    Ok(out)
}
