//! The hand-drawn look: pencil-like paths for every shape. Randomness comes from the
//! shape's id, so a shape wobbles the same way on every screen, in every redraw and in
//! the PNG, and keeps its wobble when it moves (paths are in the shape's own
//! coordinates, relative to its origin).

use std::f64::consts::{PI, TAU};
use std::fmt::Write as _;

/// Random numbers from a seed: SplitMix64, the same on every platform.
pub(super) struct Rng(u64);

impl Rng {
    /// Seeded from a shape id (FNV-1a).
    pub(super) fn new(seed: &str) -> Self {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in seed.bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        Rng(h)
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// In `[0, 1)`.
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// In `[-by, by)`.
    fn spread(&mut self, by: f64) -> f64 {
        (self.unit() * 2.0 - 1.0) * by
    }
}

/// A number for SVG: one decimal is plenty.
fn n(v: f64) -> f64 {
    let r = (v * 10.0).round() / 10.0;
    if r == 0.0 { 0.0 } else { r }
}

/// How far a pencil line strays, for a line this long drawn this wide.
fn stray(length: f64, width: f64) -> f64 {
    (2.4 + width * 0.3).min(length * 0.08).max(0.2)
}

/// One pencil pass from `a` to `b` as a cubic curve: the ends land a little off and run
/// a little past, and the middle bows slightly.
fn pass(d: &mut String, rng: &mut Rng, a: (f64, f64), b: (f64, f64), width: f64) {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let length = dx.hypot(dy);
    let s = stray(length, width);
    let (ux, uy) = if length > 0.0 {
        (dx / length, dy / length)
    } else {
        (1.0, 0.0)
    };
    // Perpendicular.
    let (px, py) = (-uy, ux);
    let over = (length * 0.05).min(width * 1.5 + 4.0);
    let start = (
        a.0 - ux * rng.unit() * over + rng.spread(s),
        a.1 - uy * rng.unit() * over + rng.spread(s),
    );
    let end = (
        b.0 + ux * rng.unit() * over + rng.spread(s),
        b.1 + uy * rng.unit() * over + rng.spread(s),
    );
    let bow = (length * 0.035).min(9.0) + s;
    let control = |t: f64, off: f64| (a.0 + dx * t + px * off, a.1 + dy * t + py * off);
    let c1 = control(0.25 + rng.spread(0.08), rng.spread(bow));
    let c2 = control(0.75 + rng.spread(0.08), rng.spread(bow));
    let _ = write!(
        d,
        "M{} {} C{} {} {} {} {} {} ",
        n(start.0),
        n(start.1),
        n(c1.0),
        n(c1.1),
        n(c2.0),
        n(c2.1),
        n(end.0),
        n(end.1)
    );
}

/// A line drawn twice, like a quick pencil stroke gone over again.
pub(super) fn line(d: &mut String, rng: &mut Rng, a: (f64, f64), b: (f64, f64), width: f64) {
    pass(d, rng, a, b, width);
    pass(d, rng, a, b, width);
}

/// A rectangle: four lines, each drawn twice, so the corners cross a little.
pub(super) fn rectangle(d: &mut String, rng: &mut Rng, a: (f64, f64), b: (f64, f64), width: f64) {
    let corners = [a, (b.0, a.1), b, (a.0, b.1)];
    for i in 0..4 {
        line(d, rng, corners[i], corners[(i + 1) % 4], width);
    }
}

/// An ellipse in the box from `a` to `b`: two loops that start somewhere random, wobble
/// in radius, and run a little past where they started.
pub(super) fn ellipse(d: &mut String, rng: &mut Rng, a: (f64, f64), b: (f64, f64), width: f64) {
    let (cx, cy) = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
    let (rx, ry) = ((b.0 - a.0).abs() / 2.0, (b.1 - a.1).abs() / 2.0);
    let perimeter = PI * (rx + ry);
    let count = ((perimeter / 25.0) as usize).clamp(8, 32);
    let s = stray(perimeter, width) * 2.0;
    for _ in 0..2 {
        // Each loop is a little bigger or smaller than the other.
        let (gx, gy) = (rng.spread(s), rng.spread(s));
        let start = rng.unit() * TAU;
        let sweep = TAU + 0.2 + rng.unit() * 0.4;
        let step = sweep / count as f64;
        let points: Vec<(f64, f64)> = (0..=count)
            .map(|i| {
                let t = start + step * i as f64;
                (
                    cx + (rx + gx + rng.spread(s * 0.6)) * t.cos(),
                    cy + (ry + gy + rng.spread(s * 0.6)) * t.sin(),
                )
            })
            .collect();
        smooth_curve(d, &points);
    }
}

/// A Catmull-Rom curve through `points`, as cubic Béziers.
fn smooth_curve(d: &mut String, points: &[(f64, f64)]) {
    let Some(first) = points.first() else {
        return;
    };
    let _ = write!(d, "M{} {} ", n(first.0), n(first.1));
    let at = |i: isize| points[i.clamp(0, points.len() as isize - 1) as usize];
    for i in 0..points.len() as isize - 1 {
        let (p0, p1, p2, p3) = (at(i - 1), at(i), at(i + 1), at(i + 2));
        let c1 = (p1.0 + (p2.0 - p0.0) / 6.0, p1.1 + (p2.1 - p0.1) / 6.0);
        let c2 = (p2.0 - (p3.0 - p1.0) / 6.0, p2.1 - (p3.1 - p1.1) / 6.0);
        let _ = write!(
            d,
            "C{} {} {} {} {} {} ",
            n(c1.0),
            n(c1.1),
            n(c2.0),
            n(c2.1),
            n(p2.0),
            n(p2.1)
        );
    }
}

/// A freehand stroke as a filled outline, like a pencil pressed harder in the middle:
/// thin at both ends, with the width drifting a little along the way. The width at each
/// point depends only on the points before it and the stroke's length, so a stroke
/// being drawn doesn't flicker.
pub(super) fn pencil(d: &mut String, rng: &mut Rng, points: &[(f64, f64)], width: f64) {
    let half = width / 2.0;
    // Drop repeated points: they have no direction.
    let mut pts: Vec<(f64, f64)> = Vec::with_capacity(points.len());
    for &p in points {
        if pts
            .last()
            .is_none_or(|q: &(f64, f64)| (p.0 - q.0).hypot(p.1 - q.1) > 0.01)
        {
            pts.push(p);
        }
    }
    if pts.len() < 2 {
        // A dot.
        if let Some((x, y)) = pts.first() {
            let r = n(half.max(0.5));
            let _ = write!(
                d,
                "M{} {} a{r} {r} 0 1 0 {} 0 a{r} {r} 0 1 0 {} 0 Z",
                n(x - r),
                n(*y),
                n(2.0 * r),
                n(-2.0 * r)
            );
        }
        return;
    }
    // Distance along the stroke to each point.
    let mut along = vec![0.0];
    for w in pts.windows(2) {
        let last = along[along.len() - 1];
        along.push(last + (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1));
    }
    let total = along[along.len() - 1];
    let taper = (width * 5.0).min(total / 3.0).max(0.001);
    // Pressure drifts smoothly: a new random level every so often along the stroke.
    let knot_every = (width * 6.0).max(12.0);
    let knots: Vec<f64> = (0..=((total / knot_every) as usize + 1))
        .map(|_| 1.0 + rng.spread(0.15))
        .collect();
    let pressure = |s: f64| {
        let k = s / knot_every;
        let i = k as usize;
        let f = k - i as f64;
        knots[i] * (1.0 - f) + knots[(i + 1).min(knots.len() - 1)] * f
    };
    let radius: Vec<f64> = along
        .iter()
        .map(|&s| {
            let end = (s.min(total - s) / taper).min(1.0);
            // Ease the taper: round, not pointed.
            let ease = 1.0 - (1.0 - end).powi(2);
            half * pressure(s) * (0.3 + 0.7 * ease)
        })
        .collect();
    let normal = |i: usize| {
        let dir = |a: (f64, f64), b: (f64, f64)| {
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let l = dx.hypot(dy);
            (dx / l, dy / l)
        };
        let before = (i > 0).then(|| dir(pts[i - 1], pts[i]));
        let after = (i + 1 < pts.len()).then(|| dir(pts[i], pts[i + 1]));
        let (dx, dy, scale) = match (before, after) {
            (Some(a), Some(b)) => {
                let (sx, sy) = (a.0 + b.0, a.1 + b.1);
                let l = sx.hypot(sy);
                if l < 1e-6 {
                    (a.0, a.1, 1.0)
                } else {
                    // Keep the width across a bend (a mitre), but not without limit.
                    let cos_half = (sx / l * a.0 + sy / l * a.1).abs().max(0.5);
                    (sx / l, sy / l, 1.0 / cos_half)
                }
            }
            (Some(a), None) | (None, Some(a)) => (a.0, a.1, 1.0),
            (None, None) => (1.0, 0.0, 1.0),
        };
        (-dy * scale, dx * scale)
    };
    let side = |sign: f64| -> Vec<(f64, f64)> {
        (0..pts.len())
            .map(|i| {
                let (nx, ny) = normal(i);
                (
                    pts[i].0 + nx * radius[i] * sign,
                    pts[i].1 + ny * radius[i] * sign,
                )
            })
            .collect()
    };
    let (left, right) = (side(1.0), side(-1.0));
    let _ = write!(d, "M{} {} ", n(left[0].0), n(left[0].1));
    for p in &left[1..] {
        let _ = write!(d, "L{} {} ", n(p.0), n(p.1));
    }
    let cap = |d: &mut String, r: f64, to: (f64, f64)| {
        let r = n(r.max(0.1));
        let _ = write!(d, "A{r} {r} 0 0 1 {} {} ", n(to.0), n(to.1));
    };
    let last = pts.len() - 1;
    cap(d, radius[last], right[last]);
    for p in right[..last].iter().rev() {
        let _ = write!(d, "L{} {} ", n(p.0), n(p.1));
    }
    cap(d, radius[0], left[0]);
    d.push('Z');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_seed_gives_the_same_numbers() {
        let (mut a, mut b, mut c) = (Rng::new("abc"), Rng::new("abc"), Rng::new("abd"));
        let xs: Vec<f64> = (0..5).map(|_| a.unit()).collect();
        let ys: Vec<f64> = (0..5).map(|_| b.unit()).collect();
        let zs: Vec<f64> = (0..5).map(|_| c.unit()).collect();
        assert_eq!(xs, ys);
        assert_ne!(xs, zs);
        assert!(xs.iter().all(|x| (0.0..1.0).contains(x)));
    }

    #[test]
    fn a_line_stays_close_to_where_it_was_drawn() {
        for seed in ["a", "b", "c", "d"] {
            let mut d = String::new();
            line(&mut d, &mut Rng::new(seed), (0.0, 0.0), (100.0, 0.0), 4.0);
            let numbers: Vec<f64> = d
                .split(|c: char| c.is_ascii_alphabetic() || c == ' ')
                .filter_map(|t| t.parse().ok())
                .collect();
            for xy in numbers.chunks(2) {
                assert!((-14.0..=114.0).contains(&xy[0]), "{d}");
                assert!(xy[1].abs() <= 14.0, "{d}");
            }
        }
    }

    #[test]
    fn a_pencil_stroke_is_one_closed_outline_and_a_dot_is_round() {
        let mut d = String::new();
        let points = [(0.0, 0.0), (10.0, 0.0), (20.0, 5.0), (30.0, 5.0)];
        pencil(&mut d, &mut Rng::new("s"), &points, 4.0);
        assert!(d.starts_with('M') && d.ends_with('Z'));
        assert_eq!(d.matches('M').count(), 1);
        let mut dot = String::new();
        pencil(&mut dot, &mut Rng::new("s"), &[(5.0, 5.0), (5.0, 5.0)], 4.0);
        assert_eq!(dot, "M3 5 a2 2 0 1 0 4 0 a2 2 0 1 0 -4 0 Z");
    }

    #[test]
    fn a_growing_stroke_keeps_its_start() {
        let pts: Vec<(f64, f64)> = (0..60).map(|i| (i as f64 * 3.0, 0.0)).collect();
        let outline = |k: usize| {
            let mut d = String::new();
            pencil(&mut d, &mut Rng::new("s"), &pts[..k], 4.0);
            d
        };
        // Past the start's taper, adding points doesn't change what was drawn.
        let (short, long) = (outline(40), outline(60));
        let head = |d: &str| d.split(" L").take(12).collect::<Vec<_>>().join(" L");
        assert_eq!(head(&short), head(&long));
    }
}
