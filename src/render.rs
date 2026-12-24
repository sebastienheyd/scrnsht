//! Cairo rendering of annotations, shared by the on-screen display and the PNG export.

use std::path::Path;

use crate::model::document::Document;
use crate::model::{Annotation, Color, Point, Shape, Width};
use pangocairo::pango;

/// A Cairo drawing error has no useful recourse here: the surface simply
/// stays incomplete.
fn ok(r: Result<(), cairo::Error>) {
    let _ = r;
}

fn set_color(cr: &cairo::Context, c: Color, alpha: f64) {
    let (r, g, b) = c.rgb();
    cr.set_source_rgba(r, g, b, alpha);
}

/// Contrasting background (RGBA) for a text: black for light colors, white
/// otherwise.
pub fn backdrop(c: Color) -> (f64, f64, f64, f64) {
    match c {
        Color::White | Color::Yellow => (0.0, 0.0, 0.0, 0.8),
        _ => (1.0, 1.0, 1.0, 0.85),
    }
}

/// Margin, and corner radius, of the background around a text.
pub fn text_pad(width: Width) -> f64 {
    width.font_px() * 0.2
}

fn rounded_rect(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    use std::f64::consts::{FRAC_PI_2, PI};
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -FRAC_PI_2, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, FRAC_PI_2);
    cr.arc(x + r, y + h - r, r, FRAC_PI_2, PI);
    cr.arc(x + r, y + r, r, PI, 3.0 * FRAC_PI_2);
    cr.close_path();
}

fn layout(cr: &cairo::Context, text: &str, width: Width) -> pango::Layout {
    let layout = pangocairo::functions::create_layout(cr);
    let mut font = pango::FontDescription::from_string("Sans");
    font.set_absolute_size(width.font_px() * f64::from(pango::SCALE));
    layout.set_font_description(Some(&font));
    layout.set_text(text);
    layout
}

/// Draws `text` on a contrasting background, top-left corner at `at`.
fn draw_text_box(cr: &cairo::Context, at: Point, text: &str, color: Color, width: Width) {
    let layout = layout(cr, text, width);
    let (w, h) = layout.pixel_size();
    let pad = text_pad(width);
    let (r, g, b, a) = backdrop(color);
    cr.set_source_rgba(r, g, b, a);
    rounded_rect(
        cr,
        at.x - pad,
        at.y - pad,
        f64::from(w) + 2.0 * pad,
        f64::from(h) + 2.0 * pad,
        pad,
    );
    ok(cr.fill());
    set_color(cr, color, 1.0);
    cr.move_to(at.x, at.y);
    pangocairo::functions::show_layout(cr, &layout);
}

/// Size in pixels of a text rendered by Pango.
fn text_size(cr: &cairo::Context, text: &str, width: Width) -> (f64, f64) {
    let (w, h) = layout(cr, text, width).pixel_size();
    (f64::from(w), f64::from(h))
}

fn head_len(width: Width) -> f64 {
    4.0 * width.stroke_px() + 8.0
}

/// Filled arrowhead at `tip`, oriented from `from` toward `tip`. Returns the
/// base of the head, where the line must stop.
fn arrow_head(cr: &cairo::Context, from: Point, tip: Point, width: Width) -> Point {
    let (dx, dy) = (tip.x - from.x, tip.y - from.y);
    let len = (dx * dx + dy * dy).sqrt();
    if len == 0.0 {
        return tip;
    }
    let (ux, uy) = (dx / len, dy / len);
    let l = head_len(width).min(len);
    let half = l * 0.45;
    let base = Point {
        x: tip.x - ux * l,
        y: tip.y - uy * l,
    };
    cr.move_to(tip.x, tip.y);
    cr.line_to(base.x - uy * half, base.y + ux * half);
    cr.line_to(base.x + uy * half, base.y - ux * half);
    cr.close_path();
    ok(cr.fill());
    // The line stops slightly before the base so it doesn't stick out of the sides.
    Point {
        x: base.x + ux * l * 0.2,
        y: base.y + uy * l * 0.2,
    }
}

fn segment(cr: &cairo::Context, a: Point, b: Point) {
    cr.move_to(a.x, a.y);
    cr.line_to(b.x, b.y);
    ok(cr.stroke());
}

/// Smoothed stroke: curves passing through the segment midpoints.
fn pen_path(cr: &cairo::Context, points: &[Point]) {
    let Some(first) = points.first() else {
        return;
    };
    cr.move_to(first.x, first.y);
    if points.len() == 1 {
        cr.line_to(first.x, first.y);
        return;
    }
    let mut cur = *first;
    for w in points.windows(2).skip(1) {
        let (ctrl, next) = (w[0], w[1]);
        let mid = Point {
            x: (ctrl.x + next.x) / 2.0,
            y: (ctrl.y + next.y) / 2.0,
        };
        // Quadratic curve converted to cubic.
        cr.curve_to(
            cur.x + 2.0 / 3.0 * (ctrl.x - cur.x),
            cur.y + 2.0 / 3.0 * (ctrl.y - cur.y),
            mid.x + 2.0 / 3.0 * (ctrl.x - mid.x),
            mid.y + 2.0 / 3.0 * (ctrl.y - mid.y),
            mid.x,
            mid.y,
        );
        cur = mid;
    }
    let last = points[points.len() - 1];
    cr.line_to(last.x, last.y);
}

fn draw_one(cr: &cairo::Context, a: &Annotation) {
    let stroke = a.width.stroke_px();
    cr.set_line_width(stroke);
    cr.set_line_cap(cairo::LineCap::Round);
    cr.set_line_join(cairo::LineJoin::Round);
    set_color(cr, a.color, 1.0);
    match &a.shape {
        Shape::Line { a: p, b: q } => segment(cr, *p, *q),
        Shape::Arrow { a: p, b: q } => {
            let end = arrow_head(cr, *p, *q, a.width);
            segment(cr, *p, end);
        }
        Shape::Dimension { a: p, b: q, label } => {
            let (dx, dy) = (q.x - p.x, q.y - p.y);
            let len = (dx * dx + dy * dy).sqrt();
            if len > 0.0 {
                let (nx, ny) = (-dy / len * 3.0 * stroke, dx / len * 3.0 * stroke);
                for e in [p, q] {
                    segment(
                        cr,
                        Point {
                            x: e.x - nx,
                            y: e.y - ny,
                        },
                        Point {
                            x: e.x + nx,
                            y: e.y + ny,
                        },
                    );
                }
            }
            let start = arrow_head(cr, *q, *p, a.width);
            let end = arrow_head(cr, *p, *q, a.width);
            segment(cr, start, end);
            if !label.is_empty() {
                let (w, h) = text_size(cr, label, a.width);
                let at = Point {
                    x: (p.x + q.x - w) / 2.0,
                    y: (p.y + q.y - h) / 2.0,
                };
                draw_text_box(cr, at, label, a.color, a.width);
            }
        }
        Shape::Rect { a: p, b: q } => {
            cr.rectangle(p.x, p.y, q.x - p.x, q.y - p.y);
            ok(cr.stroke());
        }
        Shape::Ellipse { a: p, b: q } => {
            let (rx, ry) = ((q.x - p.x).abs() / 2.0, (q.y - p.y).abs() / 2.0);
            if rx > 0.0 && ry > 0.0 {
                cr.save().ok();
                cr.translate((p.x + q.x) / 2.0, (p.y + q.y) / 2.0);
                cr.scale(rx, ry);
                cr.arc(0.0, 0.0, 1.0, 0.0, std::f64::consts::TAU);
                cr.restore().ok();
                ok(cr.stroke());
            }
        }
        Shape::Pen { points } => {
            pen_path(cr, points);
            ok(cr.stroke());
        }
        Shape::Text { at, text } => {
            if !text.is_empty() {
                draw_text_box(cr, *at, text, a.color, a.width);
            }
        }
        Shape::Highlight { a: p, b: q } => {
            set_color(cr, a.color, 0.35);
            cr.rectangle(p.x, p.y, q.x - p.x, q.y - p.y);
            ok(cr.fill());
        }
    }
}

/// Draws all annotations in image coordinates, without the handles. The text
/// of annotation `editing` is left out: the entry field shows it instead.
fn draw_annotations(cr: &cairo::Context, doc: &Document, editing: Option<usize>) {
    for (i, a) in doc.annotations.iter().enumerate() {
        cr.save().ok();
        if editing == Some(i) {
            let mut a = a.clone();
            if let Shape::Text { text, .. } | Shape::Dimension { label: text, .. } = &mut a.shape {
                text.clear();
            }
            draw_one(cr, &a);
        } else {
            draw_one(cr, a);
        }
        cr.restore().ok();
    }
}

/// Draws the handles of the selected annotation, at a constant on-screen
/// size. `view_scale` is the image → screen factor. Never in the export.
pub fn draw_selection(cr: &cairo::Context, doc: &Document, view_scale: f64) {
    let Some(a) = doc.selected.and_then(|i| doc.annotations.get(i)) else {
        return;
    };
    let px = 1.0 / view_scale;
    cr.save().ok();
    cr.set_line_width(1.5 * px);
    let handles: Vec<Point> = match &a.shape {
        Shape::Line { a, b } | Shape::Arrow { a, b } | Shape::Dimension { a, b, .. } => {
            vec![*a, *b]
        }
        Shape::Rect { a, b } | Shape::Ellipse { a, b } | Shape::Highlight { a, b } => {
            vec![*a, *b, Point { x: b.x, y: a.y }, Point { x: a.x, y: b.y }]
        }
        Shape::Pen { .. } | Shape::Text { .. } => Vec::new(),
    };
    // Dashed frame for shapes without handles.
    let frame = match &a.shape {
        Shape::Text { at, text } => {
            let (w, h) = text_size(cr, text, a.width);
            let pad = text_pad(a.width);
            Some((at.x - pad, at.y - pad, w + 2.0 * pad, h + 2.0 * pad))
        }
        Shape::Pen { points } if !points.is_empty() => {
            let (lo, hi) = points.iter().fold((points[0], points[0]), |(lo, hi), q| {
                (
                    Point {
                        x: lo.x.min(q.x),
                        y: lo.y.min(q.y),
                    },
                    Point {
                        x: hi.x.max(q.x),
                        y: hi.y.max(q.y),
                    },
                )
            });
            let m = a.width.stroke_px();
            Some((
                lo.x - m,
                lo.y - m,
                hi.x - lo.x + 2.0 * m,
                hi.y - lo.y + 2.0 * m,
            ))
        }
        _ => None,
    };
    if let Some((x, y, w, h)) = frame {
        cr.set_dash(&[4.0 * px, 4.0 * px], 0.0);
        cr.set_source_rgb(0.1, 0.1, 0.1);
        cr.rectangle(x, y, w, h);
        ok(cr.stroke_preserve());
        cr.set_dash(&[4.0 * px, 4.0 * px], 4.0 * px);
        cr.set_source_rgb(1.0, 1.0, 1.0);
        ok(cr.stroke());
        cr.set_dash(&[], 0.0);
    }
    let half = 5.0 * px;
    for h in handles {
        cr.rectangle(h.x - half, h.y - half, 2.0 * half, 2.0 * half);
        cr.set_source_rgb(1.0, 1.0, 1.0);
        ok(cr.fill_preserve());
        cr.set_source_rgb(0.1, 0.1, 0.1);
        ok(cr.stroke());
    }
    cr.restore().ok();
}

/// Paints the image then the annotations, clipped to the image frame: what is
/// displayed is exactly what will be exported, except the text being edited.
pub fn draw_scene(
    cr: &cairo::Context,
    image: &cairo::ImageSurface,
    doc: &Document,
    editing: Option<usize>,
) {
    cr.save().ok();
    cr.rectangle(
        0.0,
        0.0,
        f64::from(image.width()),
        f64::from(image.height()),
    );
    cr.clip();
    if cr.set_source_surface(image, 0.0, 0.0).is_ok() {
        ok(cr.paint());
    }
    draw_annotations(cr, doc, editing);
    cr.restore().ok();
}

/// Paints the source and the annotations onto a surface of the same size, then
/// encodes the result as PNG.
pub fn export_png(source: &cairo::ImageSurface, doc: &Document) -> Result<Vec<u8>, cairo::Error> {
    let out = cairo::ImageSurface::create(cairo::Format::ARgb32, source.width(), source.height())?;
    {
        let cr = cairo::Context::new(&out)?;
        draw_scene(&cr, source, doc, None);
    }
    let mut png = Vec::new();
    out.write_to_png(&mut png).map_err(|e| match e {
        cairo::IoError::Cairo(e) => e,
        cairo::IoError::Io(_) => cairo::Error::WriteError,
    })?;
    Ok(png)
}

pub fn load_png(path: &Path) -> Result<cairo::ImageSurface, String> {
    let mut file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    cairo::ImageSurface::create_from_png(&mut file).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: f64, y: f64) -> Point {
        Point { x, y }
    }

    fn surface(w: i32, h: i32, bg: (f64, f64, f64)) -> cairo::ImageSurface {
        let s = cairo::ImageSurface::create(cairo::Format::ARgb32, w, h).unwrap();
        let cr = cairo::Context::new(&s).unwrap();
        cr.set_source_rgb(bg.0, bg.1, bg.2);
        cr.paint().unwrap();
        s
    }

    #[test]
    fn edited_text_is_hidden_but_the_dimension_stays() {
        let image = surface(200, 100, (0., 0., 0.));
        let render = |shape: &Shape, editing| {
            let mut out = surface(200, 100, (0., 0., 0.));
            let cr = cairo::Context::new(&out).unwrap();
            draw_scene(&cr, &image, &doc_with(shape.clone(), Color::Red), editing);
            drop(cr);
            out.data().unwrap().to_vec()
        };
        let text = |text: &str| Shape::Text {
            at: p(20., 20.),
            text: text.into(),
        };
        let dimension = |label: &str| Shape::Dimension {
            a: p(10., 50.),
            b: p(190., 50.),
            label: label.into(),
        };
        for (full, empty) in [(text("abc"), text("")), (dimension("5"), dimension(""))] {
            assert_ne!(render(&full, None), render(&empty, None));
            assert_eq!(render(&full, Some(0)), render(&empty, None));
            assert_eq!(render(&full, Some(1)), render(&full, None));
        }
    }

    fn doc_with(shape: Shape, color: Color) -> Document {
        let mut doc = Document::new();
        doc.push(Annotation {
            shape,
            color,
            width: Width::Medium,
        });
        doc
    }

    fn draw(s: &cairo::ImageSurface, doc: &Document) {
        let cr = cairo::Context::new(s).unwrap();
        draw_annotations(&cr, doc, None);
    }

    /// (R, G, B) of pixel (x, y) of an ARGB32 surface (bytes B, G, R, A).
    fn rgb_at(s: &mut cairo::ImageSurface, x: usize, y: usize) -> (u8, u8, u8) {
        s.flush();
        let stride = s.stride() as usize;
        let data = s.data().unwrap();
        let i = y * stride + x * 4;
        (data[i + 2], data[i + 1], data[i])
    }

    #[test]
    fn line_pixels_are_red() {
        let mut s = surface(100, 100, (1., 1., 1.));
        draw(
            &s,
            &doc_with(
                Shape::Line {
                    a: p(10., 50.),
                    b: p(90., 50.),
                },
                Color::Red,
            ),
        );
        let (r, g, b) = rgb_at(&mut s, 50, 50);
        assert!(r > 200 && g < 60 && b < 60, "{r} {g} {b}");
    }

    #[test]
    fn highlight_is_translucent() {
        let mut s = surface(100, 100, (0., 0., 0.));
        draw(
            &s,
            &doc_with(
                Shape::Highlight {
                    a: p(10., 10.),
                    b: p(90., 90.),
                },
                Color::Yellow,
            ),
        );
        let (r, _, _) = rgb_at(&mut s, 50, 50);
        assert!((40..=140).contains(&r), "{r}");
    }

    #[test]
    fn dimension_draws_both_heads() {
        let mut s = surface(200, 100, (1., 1., 1.));
        draw(
            &s,
            &doc_with(
                Shape::Dimension {
                    a: p(10., 50.),
                    b: p(190., 50.),
                    label: String::new(),
                },
                Color::Red,
            ),
        );
        let mut colored_near = |cx: i32| {
            (cx - 5..=cx + 5).any(|x| {
                (45..=55).any(|y| {
                    let (r, g, b) = rgb_at(&mut s, x as usize, y as usize);
                    r > 150 && g < 100 && b < 100
                })
            })
        };
        assert!(colored_near(10));
        assert!(colored_near(190));
    }

    #[test]
    fn export_keeps_source_resolution() {
        let source = surface(3840, 2160, (1., 1., 1.));
        let doc = doc_with(
            Shape::Rect {
                a: p(100., 100.),
                b: p(3000., 2000.),
            },
            Color::Blue,
        );
        let png = export_png(&source, &doc).unwrap();
        let back = cairo::ImageSurface::create_from_png(&mut png.as_slice()).unwrap();
        assert_eq!((back.width(), back.height()), (3840, 2160));
    }

    #[test]
    fn export_does_not_include_selection() {
        let source = surface(100, 100, (1., 1., 1.));
        let mut doc = doc_with(
            Shape::Line {
                a: p(10., 50.),
                b: p(90., 50.),
            },
            Color::Red,
        );
        let without = export_png(&source, &doc).unwrap();
        doc.selected = Some(0);
        assert_eq!(export_png(&source, &doc).unwrap(), without);
    }

    #[test]
    fn scene_is_clipped_to_image() {
        // Display area wider than the image: nothing sticks out.
        let image = surface(100, 100, (1., 1., 1.));
        let mut area = surface(200, 100, (0., 0., 0.));
        let doc = doc_with(
            Shape::Line {
                a: p(10., 50.),
                b: p(190., 50.),
            },
            Color::Red,
        );
        {
            let cr = cairo::Context::new(&area).unwrap();
            draw_scene(&cr, &image, &doc, None);
        }
        assert_eq!(rgb_at(&mut area, 150, 50), (0, 0, 0));
        let (r, _, _) = rgb_at(&mut area, 50, 50);
        assert!(r > 200);
    }
}
