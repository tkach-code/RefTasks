//! How one member looks at a Drawing: pan and zoom.

use super::*;

/// The least and most a member can zoom.
pub(super) const ZOOM_MIN: f64 = 0.1;
pub(super) const ZOOM_MAX: f64 = 4.0;
/// Space left around the drawing by Fit, in screen pixels.
pub(super) const FIT_MARGIN: f64 = 40.0;

/// How one member looks at a Drawing: a point `(x, y)` of the drawing is shown at
/// `(x * scale + dx, y * scale + dy)` on the board. Each member has their own; it is
/// never shared.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    pub dx: f64,
    pub dy: f64,
    pub scale: f64,
}

impl Default for View {
    fn default() -> Self {
        Self {
            dx: 0.0,
            dy: 0.0,
            scale: 1.0,
        }
    }
}

impl View {
    /// The drawing point shown at a board point.
    pub fn to_drawing(&self, (sx, sy): (f64, f64)) -> (f64, f64) {
        ((sx - self.dx) / self.scale, (sy - self.dy) / self.scale)
    }

    /// The board point where a drawing point is shown.
    pub fn to_screen(&self, (x, y): (f64, f64)) -> (f64, f64) {
        (x * self.scale + self.dx, y * self.scale + self.dy)
    }

    /// Moved by a distance in screen pixels.
    pub fn pan(self, by: (f64, f64)) -> View {
        View {
            dx: self.dx + by.0,
            dy: self.dy + by.1,
            ..self
        }
    }

    /// Zoomed to `scale` (kept within 10–400%), keeping the drawing point under the
    /// board point `at` where it is.
    pub fn zoom_to(self, scale: f64, at: (f64, f64)) -> View {
        let (x, y) = self.to_drawing(at);
        let scale = scale.clamp(ZOOM_MIN, ZOOM_MAX);
        View {
            dx: at.0 - x * scale,
            dy: at.1 - y * scale,
            scale,
        }
    }

    /// A two-finger gesture: the fingers' midpoint moved from `from` to `to`, and their
    /// distance changed by `ratio`. What was under the old midpoint ends up under the new.
    pub fn pinch(self, from: (f64, f64), to: (f64, f64), ratio: f64) -> View {
        let (x, y) = self.to_drawing(from);
        let scale = (self.scale * ratio).clamp(ZOOM_MIN, ZOOM_MAX);
        View {
            dx: to.0 - x * scale,
            dy: to.1 - y * scale,
            scale,
        }
    }

    /// The view that shows all of `bounds`, centered on a board of `size` with a margin.
    /// It never zooms in past 100%, so a small sketch isn't blown up. With nothing to
    /// show, it is 100% at the origin.
    pub fn fit(bounds: Option<Bounds>, size: (f64, f64)) -> View {
        let Some(b) = bounds else {
            return View::default();
        };
        let room = (
            (size.0 - 2.0 * FIT_MARGIN).max(1.0),
            (size.1 - 2.0 * FIT_MARGIN).max(1.0),
        );
        let scale = (room.0 / b.width().max(1.0))
            .min(room.1 / b.height().max(1.0))
            .clamp(ZOOM_MIN, 1.0);
        let center = ((b.min_x + b.max_x) / 2.0, (b.min_y + b.max_y) / 2.0);
        View {
            dx: size.0 / 2.0 - center.0 * scale,
            dy: size.1 / 2.0 - center.1 * scale,
            scale,
        }
    }

    /// The zoom as a whole percentage, for the readout.
    pub fn percent(&self) -> u32 {
        (self.scale * 100.0).round() as u32
    }

    /// The SVG transform that applies this view.
    pub fn transform(&self) -> String {
        format!(
            "matrix({} 0 0 {} {} {})",
            self.scale, self.scale, self.dx, self.dy
        )
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixtures::*;
    use super::*;

    fn close(a: (f64, f64), b: (f64, f64)) -> bool {
        (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9
    }

    #[test]
    fn view_converts_both_ways_and_pans() {
        let v = View {
            dx: 100.0,
            dy: -50.0,
            scale: 2.0,
        };
        assert_eq!(v.to_screen((10.0, 10.0)), (120.0, -30.0));
        assert!(close(v.to_drawing(v.to_screen((3.5, -7.0))), (3.5, -7.0)));
        let moved = v.pan((5.0, 5.0));
        assert_eq!(moved.to_screen((10.0, 10.0)), (125.0, -25.0));
        assert_eq!(moved.scale, 2.0);
        assert_eq!(v.transform(), "matrix(2 0 0 2 100 -50)");
        assert_eq!(View::default().to_drawing((7.0, 8.0)), (7.0, 8.0));
    }

    #[test]
    fn zooming_keeps_the_point_under_the_cursor_and_is_clamped() {
        let v = View::default().pan((30.0, 40.0));
        let at = (200.0, 150.0);
        let under = v.to_drawing(at);
        let z = v.zoom_to(2.5, at);
        assert_eq!(z.scale, 2.5);
        assert!(close(z.to_drawing(at), under));
        assert_eq!(v.zoom_to(100.0, at).scale, ZOOM_MAX);
        assert_eq!(v.zoom_to(0.001, at).scale, ZOOM_MIN);
        assert!(close(v.zoom_to(0.001, at).to_drawing(at), under));
        assert_eq!(z.percent(), 250);
        assert_eq!(View { scale: 0.333, ..z }.percent(), 33);
    }

    #[test]
    fn pinching_follows_the_fingers() {
        let v = View::default();
        let (from, to) = ((100.0, 100.0), (150.0, 120.0));
        let under = v.to_drawing(from);
        let p = v.pinch(from, to, 2.0);
        assert_eq!(p.scale, 2.0);
        assert!(
            close(p.to_drawing(to), under),
            "what was under the fingers stays"
        );
        // Only moving both fingers pans.
        assert_eq!(v.pinch(from, to, 1.0), v.pan((50.0, 20.0)));
        assert_eq!(v.pinch(from, from, 100.0).scale, ZOOM_MAX);
    }

    #[test]
    fn fit_centers_the_drawing_with_a_margin() {
        let size = (800.0, 600.0);
        // Twice as big as the room: zoomed out to fit, limited by the width.
        let big = Bounds {
            min_x: -1000.0,
            min_y: 0.0,
            max_x: 440.0,
            max_y: 300.0,
        };
        let v = View::fit(Some(big), size);
        assert!((v.scale - 0.5).abs() < 1e-9);
        let (left, top) = v.to_screen((big.min_x, big.min_y));
        let (right, bottom) = v.to_screen((big.max_x, big.max_y));
        assert!((left - FIT_MARGIN).abs() < 1e-9 && (size.0 - right - FIT_MARGIN).abs() < 1e-9);
        assert!(
            (top - (size.1 - bottom)).abs() < 1e-9,
            "centered up and down"
        );
        // A small sketch is centered at 100%, not blown up.
        let small = Bounds {
            min_x: 10.0,
            min_y: 10.0,
            max_x: 30.0,
            max_y: 20.0,
        };
        let v = View::fit(Some(small), size);
        assert_eq!(v.scale, 1.0);
        assert_eq!(v.to_screen((20.0, 15.0)), (400.0, 300.0));
        // A huge one stops at 10%.
        let huge = Bounds {
            max_x: 1e7,
            ..small
        };
        assert_eq!(View::fit(Some(huge), size).scale, ZOOM_MIN);
        // Nothing to fit: 100% at the origin.
        assert_eq!(View::fit(None, size), View::default());
        // Fit works on the scene's bounds.
        let shapes = [rect("r", 0.0, 0.0, 100.0, 100.0)];
        let v = View::fit(scene_bounds(&shapes), size);
        assert_eq!(v.to_screen((50.0, 50.0)), (400.0, 300.0));
    }
}
