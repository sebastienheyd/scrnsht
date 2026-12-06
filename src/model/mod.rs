//! Annotation model, independent of GTK and Cairo.

pub mod document;
pub mod geometry;
pub mod interaction;

use geometry::dist_to_segment;

/// Point in image pixels.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

/// Palette colors.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Color {
    #[default]
    Red,
    Yellow,
    Green,
    Blue,
    White,
    Black,
}

impl Color {
    /// RGB components between 0 and 1.
    pub fn rgb(self) -> (f64, f64, f64) {
        match self {
            Color::Red => (0.89, 0.11, 0.14),
            Color::Yellow => (0.98, 0.80, 0.08),
            Color::Green => (0.18, 0.65, 0.25),
            Color::Blue => (0.15, 0.40, 0.90),
            Color::White => (1.0, 1.0, 1.0),
            Color::Black => (0.0, 0.0, 0.0),
        }
    }
}

/// Stroke width; the text size follows it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Width {
    #[default]
    Thin,
    Medium,
    Thick,
}

impl Width {
    pub fn stroke_px(self) -> f64 {
        match self {
            Width::Thin => 3.0,
            Width::Medium => 6.0,
            Width::Thick => 10.0,
        }
    }

    pub fn font_px(self) -> f64 {
        match self {
            Width::Thin => 20.0,
            Width::Medium => 30.0,
            Width::Thick => 46.0,
        }
    }
}

/// Geometric shape of an annotation.
#[derive(Clone, PartialEq, Debug)]
pub enum Shape {
    Line {
        a: Point,
        b: Point,
    },
    /// Arrowhead at `b`.
    Arrow {
        a: Point,
        b: Point,
    },
    Dimension {
        a: Point,
        b: Point,
        label: String,
    },
    Rect {
        a: Point,
        b: Point,
    },
    Ellipse {
        a: Point,
        b: Point,
    },
    Pen {
        points: Vec<Point>,
    },
    /// `at` is the top-left corner of the text.
    Text {
        at: Point,
        text: String,
    },
    Highlight {
        a: Point,
        b: Point,
    },
}

#[derive(Clone, PartialEq, Debug)]
pub struct Annotation {
    pub shape: Shape,
    pub color: Color,
    pub width: Width,
}

/// Part of an annotation under the pointer. `A` and `B` are the stored
/// points; `C` = (b.x, a.y) and `D` = (a.x, b.y) are the other two corners
/// of a rectangle, ellipse or highlight.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Handle {
    Body,
    A,
    B,
    C,
    D,
}

/// Approximate box of a text whose top-left corner is `at`: the model knows
/// nothing about Pango, so the box is only used for hit testing.
pub fn text_box(at: Point, text: &str, width: Width) -> (Point, Point) {
    let font = width.font_px();
    let w = 0.6 * font * text.chars().count() as f64;
    let h = 1.2 * font;
    (
        at,
        Point {
            x: at.x + w,
            y: at.y + h,
        },
    )
}

/// Approximate box of a dimension label, centered on the segment midpoint.
pub fn label_box(a: Point, b: Point, label: &str, width: Width) -> (Point, Point) {
    let (_, size) = text_box(Point { x: 0.0, y: 0.0 }, label, width);
    let at = Point {
        x: (a.x + b.x - size.x) / 2.0,
        y: (a.y + b.y - size.y) / 2.0,
    };
    text_box(at, label, width)
}

fn in_box(p: Point, (lo, hi): (Point, Point), tol: f64) -> bool {
    p.x >= lo.x.min(hi.x) - tol
        && p.x <= lo.x.max(hi.x) + tol
        && p.y >= lo.y.min(hi.y) - tol
        && p.y <= lo.y.max(hi.y) + tol
}

fn near(p: Point, q: Point, tol: f64) -> bool {
    ((p.x - q.x).powi(2) + (p.y - q.y).powi(2)).sqrt() <= tol
}

/// Distance from `p` to the outline of the ellipse inscribed in the `a`-`b`
/// frame, approximated by a 64-sided polygon.
fn dist_to_ellipse(p: Point, a: Point, b: Point) -> f64 {
    let (cx, cy) = ((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
    let (rx, ry) = ((b.x - a.x).abs() / 2.0, (b.y - a.y).abs() / 2.0);
    let at = |i: usize| {
        let t = i as f64 * std::f64::consts::TAU / 64.0;
        Point {
            x: cx + rx * t.cos(),
            y: cy + ry * t.sin(),
        }
    };
    (0..64)
        .map(|i| dist_to_segment(p, at(i), at(i + 1)))
        .fold(f64::INFINITY, f64::min)
}

fn corners(a: Point, b: Point) -> [(Handle, Point); 4] {
    [
        (Handle::A, a),
        (Handle::B, b),
        (Handle::C, Point { x: b.x, y: a.y }),
        (Handle::D, Point { x: a.x, y: b.y }),
    ]
}

fn rect_outline_dist(p: Point, a: Point, b: Point) -> f64 {
    let [(_, a), (_, b), (_, c), (_, d)] = corners(a, b);
    [(a, c), (c, b), (b, d), (d, a)]
        .into_iter()
        .map(|(s, e)| dist_to_segment(p, s, e))
        .fold(f64::INFINITY, f64::min)
}

impl Annotation {
    /// Part of the annotation under `p`, with a tolerance `tol` in image
    /// pixels. Handles take precedence over the body.
    pub fn hit(&self, p: Point, tol: f64) -> Option<Handle> {
        let reach = tol + self.width.stroke_px() / 2.0;
        let body = Some(Handle::Body);
        match &self.shape {
            Shape::Line { a, b } | Shape::Arrow { a, b } | Shape::Dimension { a, b, .. } => {
                if near(p, *a, reach) {
                    return Some(Handle::A);
                }
                if near(p, *b, reach) {
                    return Some(Handle::B);
                }
                if dist_to_segment(p, *a, *b) <= reach {
                    return body;
                }
                if let Shape::Dimension { label, .. } = &self.shape
                    && !label.is_empty()
                    && in_box(p, label_box(*a, *b, label, self.width), tol)
                {
                    return body;
                }
                None
            }
            Shape::Rect { a, b } | Shape::Ellipse { a, b } | Shape::Highlight { a, b } => {
                if let Some((h, _)) = corners(*a, *b)
                    .into_iter()
                    .find(|(_, c)| near(p, *c, reach))
                {
                    return Some(h);
                }
                let on_body = match &self.shape {
                    Shape::Rect { .. } => rect_outline_dist(p, *a, *b) <= reach,
                    Shape::Ellipse { .. } => dist_to_ellipse(p, *a, *b) <= reach,
                    _ => in_box(p, (*a, *b), tol),
                };
                on_body.then_some(Handle::Body)
            }
            Shape::Pen { points } => {
                let hit = match points.as_slice() {
                    [only] => near(p, *only, reach),
                    pts => pts
                        .windows(2)
                        .any(|w| dist_to_segment(p, w[0], w[1]) <= reach),
                };
                hit.then_some(Handle::Body)
            }
            Shape::Text { at, text } => {
                in_box(p, text_box(*at, text, self.width), tol).then_some(Handle::Body)
            }
        }
    }

    /// Moves the whole annotation.
    pub fn translate(&mut self, dx: f64, dy: f64) {
        let shift = |q: &mut Point| {
            q.x += dx;
            q.y += dy;
        };
        match &mut self.shape {
            Shape::Line { a, b }
            | Shape::Arrow { a, b }
            | Shape::Dimension { a, b, .. }
            | Shape::Rect { a, b }
            | Shape::Ellipse { a, b }
            | Shape::Highlight { a, b } => {
                shift(a);
                shift(b);
            }
            Shape::Pen { points } => points.iter_mut().for_each(shift),
            Shape::Text { at, .. } => shift(at),
        }
    }

    /// Moves handle `h` to `p`. No effect for `Body` or for a handle the
    /// shape does not have.
    pub fn move_handle(&mut self, h: Handle, p: Point) {
        match (&mut self.shape, h) {
            (
                Shape::Line { a, .. }
                | Shape::Arrow { a, .. }
                | Shape::Dimension { a, .. }
                | Shape::Rect { a, .. }
                | Shape::Ellipse { a, .. }
                | Shape::Highlight { a, .. },
                Handle::A,
            ) => *a = p,
            (
                Shape::Line { b, .. }
                | Shape::Arrow { b, .. }
                | Shape::Dimension { b, .. }
                | Shape::Rect { b, .. }
                | Shape::Ellipse { b, .. }
                | Shape::Highlight { b, .. },
                Handle::B,
            ) => *b = p,
            (
                Shape::Rect { a, b } | Shape::Ellipse { a, b } | Shape::Highlight { a, b },
                Handle::C,
            ) => {
                b.x = p.x;
                a.y = p.y;
            }
            (
                Shape::Rect { a, b } | Shape::Ellipse { a, b } | Shape::Highlight { a, b },
                Handle::D,
            ) => {
                a.x = p.x;
                b.y = p.y;
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_width_is_thin() {
        assert_eq!(Width::default(), Width::Thin);
    }

    fn p(x: f64, y: f64) -> Point {
        Point { x, y }
    }

    fn ann(shape: Shape) -> Annotation {
        Annotation {
            shape,
            color: Color::default(),
            width: Width::default(),
        }
    }

    #[test]
    fn hit_line_endpoints_before_body() {
        let a = ann(Shape::Line {
            a: p(0., 0.),
            b: p(100., 0.),
        });
        assert_eq!(a.hit(p(1., 1.), 5.), Some(Handle::A));
        assert_eq!(a.hit(p(50., 2.), 5.), Some(Handle::Body));
        assert_eq!(a.hit(p(50., 20.), 5.), None);
    }

    #[test]
    fn hit_rect_outline_only() {
        let a = ann(Shape::Rect {
            a: p(0., 0.),
            b: p(100., 100.),
        });
        assert_eq!(a.hit(p(50., 1.), 5.), Some(Handle::Body));
        assert_eq!(a.hit(p(50., 50.), 5.), None);
    }

    #[test]
    fn hit_highlight_inside() {
        let a = ann(Shape::Highlight {
            a: p(0., 0.),
            b: p(100., 100.),
        });
        assert_eq!(a.hit(p(50., 50.), 5.), Some(Handle::Body));
    }

    #[test]
    fn hit_text_uses_text_box() {
        let a = ann(Shape::Text {
            at: p(10., 10.),
            text: "abc".into(),
        });
        assert_eq!(a.hit(p(20., 20.), 0.), Some(Handle::Body));
        assert_eq!(a.hit(p(200., 20.), 0.), None);
    }

    #[test]
    fn translate_and_move_handle() {
        let mut a = ann(Shape::Dimension {
            a: p(0., 0.),
            b: p(100., 0.),
            label: "12 mm".into(),
        });
        a.translate(5., -5.);
        assert_eq!(
            a.shape,
            Shape::Dimension {
                a: p(5., -5.),
                b: p(105., -5.),
                label: "12 mm".into()
            }
        );
        a.move_handle(Handle::B, p(0., 50.));
        assert_eq!(
            a.shape,
            Shape::Dimension {
                a: p(5., -5.),
                b: p(0., 50.),
                label: "12 mm".into()
            }
        );
    }

    #[test]
    fn rect_has_four_corner_handles() {
        let mut a = ann(Shape::Rect {
            a: p(0., 0.),
            b: p(100., 50.),
        });
        assert_eq!(a.hit(p(100., 0.), 5.), Some(Handle::C));
        assert_eq!(a.hit(p(0., 50.), 5.), Some(Handle::D));
        a.move_handle(Handle::C, p(120., -10.));
        assert_eq!(
            a.shape,
            Shape::Rect {
                a: p(0., -10.),
                b: p(120., 50.)
            }
        );
    }
}
