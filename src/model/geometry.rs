//! Plane geometry: distances and Shift-key constraints.

use super::Point;

/// Distance from `p` to the segment `[a, b]`, clamped at the endpoints.
pub fn dist_to_segment(p: Point, a: Point, b: Point) -> f64 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len2 = dx * dx + dy * dy;
    let t = if len2 == 0.0 {
        0.0
    } else {
        (((p.x - a.x) * dx + (p.y - a.y) * dy) / len2).clamp(0.0, 1.0)
    };
    let (cx, cy) = (a.x + t * dx, a.y + t * dy);
    ((p.x - cx).powi(2) + (p.y - cy).powi(2)).sqrt()
}

/// Snaps `b` to the nearest multiple-of-15° direction as seen from `a`,
/// keeping the length.
pub fn constrain_angle(a: Point, b: Point) -> Point {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len = (dx * dx + dy * dy).sqrt();
    let step = 15f64.to_radians();
    let angle = (dy.atan2(dx) / step).round() * step;
    Point {
        x: a.x + len * angle.cos(),
        y: a.y + len * angle.sin(),
    }
}

/// Returns the opposite corner of a square: side equal to the larger of the
/// two offsets, in the direction of `b`.
pub fn constrain_square(a: Point, b: Point) -> Point {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let side = dx.abs().max(dy.abs());
    Point {
        x: a.x + side.copysign(dx),
        y: a.y + side.copysign(dy),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constrain_angle_snaps_to_15_degrees() {
        // ~4.6° → 0°, length preserved.
        let b = constrain_angle(Point { x: 0., y: 0. }, Point { x: 100., y: 8. });
        assert!(b.y.abs() < 1e-9 && (b.x - 100.32).abs() < 0.01);
        // ~43.5° → 45°.
        let b = constrain_angle(Point { x: 0., y: 0. }, Point { x: 100., y: 95. });
        assert!((b.x - b.y).abs() < 1e-9);
    }

    #[test]
    fn constrain_square_keeps_signs() {
        assert_eq!(
            constrain_square(Point { x: 10., y: 10. }, Point { x: -20., y: 30. }),
            Point { x: -20., y: 40. }
        );
    }

    #[test]
    fn dist_to_segment_clamps_to_ends() {
        assert_eq!(
            dist_to_segment(
                Point { x: -3., y: 4. },
                Point { x: 0., y: 0. },
                Point { x: 10., y: 0. }
            ),
            5.0
        );
    }
}
