//! Translation of pointer gestures into document changes.

use super::document::Document;
use super::geometry::{constrain_angle, constrain_square};
use super::{Annotation, Color, Handle, Point, Shape, Width, label_box};

/// Minimum distance, in image pixels, for a drag to create a shape.
pub const MIN_DRAG: f64 = 3.0;
/// Hit-test tolerance, in image pixels.
pub const HIT_TOL: f64 = 6.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Select,
    Line,
    Arrow,
    Dimension,
    Rect,
    Ellipse,
    Pen,
    Text,
    Highlight,
}

impl Tool {
    /// Keyboard shortcut key of the tool.
    pub fn shortcut(self) -> char {
        match self {
            Tool::Select => 'v',
            Tool::Line => 'l',
            Tool::Arrow => 'f',
            Tool::Dimension => 'c',
            Tool::Rect => 'r',
            Tool::Ellipse => 'e',
            Tool::Pen => 'p',
            Tool::Text => 't',
            Tool::Highlight => 's',
        }
    }
}

/// Follow-up the UI must perform after a gesture.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Effect {
    None,
    Redraw,
    /// Open text editing for annotation `index`. `created` is to be passed
    /// unchanged to `Document::finish_text`.
    EditText {
        index: usize,
        created: bool,
    },
}

/// Drag in progress.
enum Drag {
    /// Creation of annotation `index`, started at `start`.
    Draw { index: usize, start: Point },
    /// Move of an existing annotation.
    Move {
        index: usize,
        handle: Handle,
        last: Point,
        checkpointed: bool,
    },
}

/// With `Shift`, the moved end of a line, arrow or dimension rotates in 15°
/// steps around the other end, as when drawing.
fn constrained_end(shape: &Shape, handle: Handle, p: Point) -> Point {
    match (shape, handle) {
        (
            Shape::Line { a, .. } | Shape::Arrow { a, .. } | Shape::Dimension { a, .. },
            Handle::B,
        ) => constrain_angle(*a, p),
        (
            Shape::Line { b, .. } | Shape::Arrow { b, .. } | Shape::Dimension { b, .. },
            Handle::A,
        ) => constrain_angle(*b, p),
        _ => p,
    }
}

/// Active tool, current style and drag state.
pub struct Interaction {
    pub tool: Tool,
    pub color: Color,
    pub width: Width,
    /// Hit-test tolerance, in image pixels; the UI recomputes it from the
    /// zoom so that it stays constant on screen.
    pub hit_tol: f64,
    drag: Option<Drag>,
    /// Last point received during the drag.
    last: Option<Point>,
}

fn distance(a: Point, b: Point) -> f64 {
    ((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt()
}

impl Interaction {
    pub fn new(tool: Tool) -> Self {
        Self {
            tool,
            color: Color::default(),
            width: Width::default(),
            hit_tol: HIT_TOL,
            drag: None,
            last: None,
        }
    }

    fn new_shape(&self, p: Point) -> Option<Shape> {
        let (a, b) = (p, p);
        Some(match self.tool {
            Tool::Select => return None,
            Tool::Line => Shape::Line { a, b },
            Tool::Arrow => Shape::Arrow { a, b },
            Tool::Dimension => Shape::Dimension {
                a,
                b,
                label: String::new(),
            },
            Tool::Rect => Shape::Rect { a, b },
            Tool::Ellipse => Shape::Ellipse { a, b },
            Tool::Pen => Shape::Pen { points: vec![p] },
            Tool::Text => Shape::Text {
                at: p,
                text: String::new(),
            },
            Tool::Highlight => Shape::Highlight { a, b },
        })
    }

    /// Abandons a creation left in progress (drag never released), leaving no
    /// trace in the document or the history.
    fn abandon_draw(&mut self, doc: &mut Document) {
        if let Some(Drag::Draw { index, .. }) = self.drag.take()
            && index < doc.annotations.len()
        {
            doc.annotations.remove(index);
            doc.discard_checkpoint();
        }
    }

    pub fn press(&mut self, doc: &mut Document, p: Point, _shift: bool) -> Effect {
        self.abandon_draw(doc);
        self.last = Some(p);
        let Some(shape) = self.new_shape(p) else {
            return match doc.topmost_hit(p, self.hit_tol) {
                Some((index, handle)) => {
                    doc.selected = Some(index);
                    self.drag = Some(Drag::Move {
                        index,
                        handle,
                        last: p,
                        checkpointed: false,
                    });
                    Effect::Redraw
                }
                None => {
                    doc.selected = None;
                    Effect::Redraw
                }
            };
        };
        // The Text tool on an existing text or dimension opens it for editing:
        // otherwise the first press of a double-click would create a text on top.
        if self.tool == Tool::Text
            && let Some(index) = editable_at(doc, p, self.hit_tol, true)
        {
            return Effect::EditText {
                index,
                created: false,
            };
        }
        doc.selected = None;
        doc.checkpoint();
        let index = doc.push(Annotation {
            shape,
            color: self.color,
            width: self.width,
        });
        if self.tool == Tool::Text {
            return Effect::EditText {
                index,
                created: true,
            };
        }
        self.drag = Some(Drag::Draw { index, start: p });
        Effect::Redraw
    }

    pub fn drag(&mut self, doc: &mut Document, p: Point, shift: bool) -> Effect {
        if self.drag.is_some() {
            self.last = Some(p);
        }
        match &mut self.drag {
            None => Effect::None,
            Some(Drag::Draw { index, start }) => {
                let Some(a) = doc.annotations.get_mut(*index) else {
                    return Effect::None;
                };
                match &mut a.shape {
                    Shape::Pen { points } => points.push(p),
                    Shape::Line { .. } | Shape::Arrow { .. } | Shape::Dimension { .. } => {
                        let b = if shift { constrain_angle(*start, p) } else { p };
                        a.move_handle(Handle::B, b);
                    }
                    Shape::Rect { .. } | Shape::Ellipse { .. } | Shape::Highlight { .. } => {
                        let b = if shift {
                            constrain_square(*start, p)
                        } else {
                            p
                        };
                        a.move_handle(Handle::B, b);
                    }
                    Shape::Text { .. } => return Effect::None,
                }
                Effect::Redraw
            }
            Some(Drag::Move {
                index,
                handle,
                last,
                checkpointed,
            }) => {
                if p == *last || *index >= doc.annotations.len() {
                    return Effect::None;
                }
                if !*checkpointed {
                    doc.checkpoint();
                    *checkpointed = true;
                }
                let a = &mut doc.annotations[*index];
                match handle {
                    Handle::Body => a.translate(p.x - last.x, p.y - last.y),
                    h => {
                        let target = if shift {
                            constrained_end(&a.shape, *h, p)
                        } else {
                            p
                        };
                        a.move_handle(*h, target);
                    }
                }
                *last = p;
                Effect::Redraw
            }
        }
    }

    pub fn release(&mut self, doc: &mut Document, p: Point, shift: bool) -> Effect {
        let effect = self.drag(doc, p, shift);
        self.last = None;
        let Some(Drag::Draw { index, .. }) = self.drag.take() else {
            return effect;
        };
        let Some(a) = doc.annotations.get(index) else {
            return effect;
        };
        let extent = match &a.shape {
            Shape::Line { a, b }
            | Shape::Arrow { a, b }
            | Shape::Dimension { a, b, .. }
            | Shape::Rect { a, b }
            | Shape::Ellipse { a, b }
            | Shape::Highlight { a, b } => distance(*a, *b),
            Shape::Pen { points } => points
                .iter()
                .map(|q| distance(points[0], *q))
                .fold(0.0, f64::max),
            Shape::Text { .. } => return effect,
        };
        if extent < MIN_DRAG {
            doc.annotations.remove(index);
            doc.discard_checkpoint();
            return Effect::Redraw;
        }
        if matches!(a.shape, Shape::Dimension { .. }) {
            return Effect::EditText {
                index,
                created: true,
            };
        }
        Effect::Redraw
    }

    /// Ends the drag in progress at the last known point, when the gesture is
    /// cancelled without a release.
    pub fn cancel(&mut self, doc: &mut Document) -> Effect {
        match self.last {
            Some(p) => self.release(doc, p, false),
            None => Effect::None,
        }
    }

    /// A double-click on a text or dimension opens it for editing, whatever
    /// the active tool.
    pub fn double_click(&mut self, doc: &mut Document, p: Point) -> Effect {
        self.abandon_draw(doc);
        self.drag = None;
        self.last = None;
        match editable_at(doc, p, self.hit_tol, false) {
            Some(index) => Effect::EditText {
                index,
                created: false,
            },
            None => Effect::None,
        }
    }

    /// Undoes the last change. Refused during a drag: it would continue on a
    /// replaced list, under an index that is no longer valid.
    pub fn undo(&self, doc: &mut Document) -> bool {
        self.drag.is_none() && doc.undo()
    }

    /// Redoes the last undone change. Refused during a drag.
    pub fn redo(&self, doc: &mut Document) -> bool {
        self.drag.is_none() && doc.redo()
    }

    /// Deletes the selected annotation. Refused during a drag, which would
    /// otherwise move the next annotation.
    pub fn delete_selected(&self, doc: &mut Document) -> bool {
        self.drag.is_none() && doc.delete_selected()
    }
}

/// Topmost text or dimension under `p`. With `label_only`, a dimension only
/// responds on its label (Text tool: a click near the stroke places a text).
fn editable_at(doc: &Document, p: Point, tol: f64, label_only: bool) -> Option<usize> {
    doc.annotations
        .iter()
        .enumerate()
        .rev()
        .find(|(_, a)| match &a.shape {
            Shape::Text { .. } => a.hit(p, tol).is_some(),
            Shape::Dimension { a: s, b: e, label } if label_only => {
                let (lo, hi) = label_box(*s, *e, label, a.width);
                p.x >= lo.x - tol && p.x <= hi.x + tol && p.y >= lo.y - tol && p.y <= hi.y + tol
            }
            Shape::Dimension { .. } => a.hit(p, tol).is_some(),
            _ => false,
        })
        .map(|(i, _)| i)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: f64, y: f64) -> Point {
        Point { x, y }
    }

    fn with_tool(tool: Tool) -> Interaction {
        Interaction::new(tool)
    }

    fn gesture(it: &mut Interaction, doc: &mut Document, pts: &[Point], shift: bool) -> Effect {
        let (first, rest) = pts.split_first().unwrap();
        it.press(doc, *first, shift);
        for q in &rest[..rest.len().saturating_sub(1)] {
            it.drag(doc, *q, shift);
        }
        it.release(doc, *pts.last().unwrap(), shift)
    }

    fn doc_with(shape: Shape) -> Document {
        let mut doc = Document::new();
        doc.push(Annotation {
            shape,
            color: Color::Red,
            width: Width::Medium,
        });
        doc
    }

    #[test]
    fn drag_line_creates_one_annotation() {
        let mut doc = Document::new();
        let mut it = with_tool(Tool::Line);
        gesture(
            &mut it,
            &mut doc,
            &[p(0., 0.), p(50., 0.), p(100., 0.)],
            false,
        );
        assert_eq!(doc.annotations.len(), 1);
        assert_eq!(
            doc.annotations[0].shape,
            Shape::Line {
                a: p(0., 0.),
                b: p(100., 0.)
            }
        );
    }

    #[test]
    fn click_without_drag_creates_nothing() {
        let mut doc = Document::new();
        let mut it = with_tool(Tool::Rect);
        gesture(&mut it, &mut doc, &[p(10., 10.), p(10., 10.)], false);
        assert!(doc.annotations.is_empty());
        assert!(!doc.undo());
    }

    #[test]
    fn dimension_release_requests_text() {
        let mut doc = Document::new();
        let mut it = with_tool(Tool::Dimension);
        let effect = gesture(&mut it, &mut doc, &[p(0., 0.), p(100., 0.)], false);
        assert_eq!(
            effect,
            Effect::EditText {
                index: 0,
                created: true
            }
        );
    }

    #[test]
    fn text_press_requests_text() {
        let mut doc = Document::new();
        let mut it = with_tool(Tool::Text);
        let effect = it.press(&mut doc, p(10., 10.), false);
        assert_eq!(
            effect,
            Effect::EditText {
                index: 0,
                created: true
            }
        );
        assert_eq!(
            doc.annotations[0].shape,
            Shape::Text {
                at: p(10., 10.),
                text: String::new()
            }
        );
    }

    #[test]
    fn empty_text_is_removed_dimension_kept() {
        let mut doc = Document::new();
        let mut it = with_tool(Tool::Text);
        it.press(&mut doc, p(10., 10.), false);
        it.release(&mut doc, p(10., 10.), false);
        doc.finish_text(0, "  ".into(), true);
        assert_eq!(doc.annotations.len(), 0);

        let mut it = with_tool(Tool::Dimension);
        gesture(&mut it, &mut doc, &[p(0., 0.), p(100., 0.)], false);
        doc.finish_text(0, "  ".into(), true);
        assert_eq!(doc.annotations.len(), 1);
        assert!(
            matches!(&doc.annotations[0].shape, Shape::Dimension { label, .. } if label.is_empty())
        );
    }

    #[test]
    fn shift_constrains_arrow() {
        let mut doc = Document::new();
        let mut it = with_tool(Tool::Arrow);
        gesture(
            &mut it,
            &mut doc,
            &[p(0., 0.), p(100., 8.), p(100., 8.)],
            true,
        );
        let Shape::Arrow { a, b } = doc.annotations[0].shape else {
            panic!("expected an arrow");
        };
        assert_eq!(a, p(0., 0.));
        assert!(b.y.abs() < 1e-9 && (b.x - 100.32).abs() < 0.01);
    }

    #[test]
    fn select_and_drag_moves_body() {
        let mut doc = doc_with(Shape::Line {
            a: p(0., 0.),
            b: p(100., 0.),
        });
        let mut it = with_tool(Tool::Select);
        gesture(&mut it, &mut doc, &[p(50., 0.), p(50., 10.)], false);
        assert_eq!(doc.selected, Some(0));
        assert_eq!(
            doc.annotations[0].shape,
            Shape::Line {
                a: p(0., 10.),
                b: p(100., 10.)
            }
        );
    }

    #[test]
    fn select_and_drag_endpoint_moves_only_that_end() {
        let mut doc = doc_with(Shape::Line {
            a: p(0., 0.),
            b: p(100., 0.),
        });
        let mut it = with_tool(Tool::Select);
        gesture(&mut it, &mut doc, &[p(100., 0.), p(100., 50.)], false);
        assert_eq!(
            doc.annotations[0].shape,
            Shape::Line {
                a: p(0., 0.),
                b: p(100., 50.)
            }
        );
    }

    #[test]
    fn double_click_on_text_requests_edit_with_any_tool() {
        let mut doc = doc_with(Shape::Text {
            at: p(10., 10.),
            text: "abc".into(),
        });
        let mut it = with_tool(Tool::Rect);
        assert_eq!(
            it.double_click(&mut doc, p(20., 20.)),
            Effect::EditText {
                index: 0,
                created: false
            }
        );
    }

    #[test]
    fn select_click_leaves_no_undo_step() {
        let mut doc = doc_with(Shape::Line {
            a: p(0., 0.),
            b: p(100., 0.),
        });
        let mut it = with_tool(Tool::Select);
        gesture(&mut it, &mut doc, &[p(50., 0.), p(50., 0.)], false);
        assert_eq!(doc.selected, Some(0));
        assert!(!doc.undo());
    }

    #[test]
    fn abandoned_new_text_leaves_no_undo_step() {
        let mut doc = Document::new();
        let mut it = with_tool(Tool::Text);
        let Effect::EditText { index, created } = it.press(&mut doc, p(10., 10.), false) else {
            panic!("expected a text edit");
        };
        it.release(&mut doc, p(10., 10.), false);
        doc.finish_text(index, String::new(), created);
        assert!(doc.annotations.is_empty());
        assert!(!doc.undo());
    }

    #[test]
    fn select_drag_is_one_undo_step() {
        let mut doc = doc_with(Shape::Line {
            a: p(0., 0.),
            b: p(100., 0.),
        });
        let mut it = with_tool(Tool::Select);
        gesture(
            &mut it,
            &mut doc,
            &[
                p(50., 0.),
                p(50., 5.),
                p(50., 10.),
                p(50., 15.),
                p(50., 15.),
            ],
            false,
        );
        assert!(doc.undo());
        assert_eq!(
            doc.annotations[0].shape,
            Shape::Line {
                a: p(0., 0.),
                b: p(100., 0.)
            }
        );
        assert!(!doc.undo());
    }

    #[test]
    fn text_press_on_existing_text_edits_it() {
        let mut doc = doc_with(Shape::Text {
            at: p(10., 10.),
            text: "abc".into(),
        });
        let mut it = with_tool(Tool::Text);
        assert_eq!(
            it.press(&mut doc, p(20., 20.), false),
            Effect::EditText {
                index: 0,
                created: false
            }
        );
        assert_eq!(doc.annotations.len(), 1);
        assert!(!doc.undo());
    }

    fn dimension_doc() -> Document {
        doc_with(Shape::Dimension {
            a: p(0., 50.),
            b: p(200., 50.),
            label: "12 mm".into(),
        })
    }

    #[test]
    fn double_click_sequence_leaves_no_ghost() {
        // Actual GTK order: the double-click arrives before the second press.
        for tool in [Tool::Dimension, Tool::Line] {
            let mut doc = dimension_doc();
            let mut it = with_tool(tool);
            let q = p(100., 50.);
            it.press(&mut doc, q, false);
            it.release(&mut doc, q, false);
            let effect = it.double_click(&mut doc, q);
            it.press(&mut doc, q, false);
            it.release(&mut doc, q, false);
            assert_eq!(
                effect,
                Effect::EditText {
                    index: 0,
                    created: false
                }
            );
            assert_eq!(doc.annotations.len(), 1, "{tool:?}");
            assert!(!doc.undo(), "{tool:?}");
        }
    }

    #[test]
    fn double_click_during_draw_discards_it() {
        // Reverse order: the second press has already started a shape.
        let mut doc = dimension_doc();
        let mut it = with_tool(Tool::Line);
        let q = p(100., 50.);
        it.press(&mut doc, q, false);
        let effect = it.double_click(&mut doc, q);
        assert_eq!(
            effect,
            Effect::EditText {
                index: 0,
                created: false
            }
        );
        assert_eq!(doc.annotations.len(), 1);
        assert!(!doc.undo());
    }

    #[test]
    fn press_during_unfinished_draw_discards_it() {
        let mut doc = Document::new();
        let mut it = with_tool(Tool::Line);
        it.press(&mut doc, p(0., 0.), false);
        it.press(&mut doc, p(50., 50.), false);
        it.drag(&mut doc, p(100., 50.), false);
        it.release(&mut doc, p(100., 50.), false);
        assert_eq!(doc.annotations.len(), 1);
        assert!(doc.undo());
        assert!(!doc.undo());
    }

    #[test]
    fn cancel_finishes_drag_at_last_point() {
        let mut doc = Document::new();
        let mut it = with_tool(Tool::Line);
        it.press(&mut doc, p(0., 0.), false);
        it.drag(&mut doc, p(80., 0.), false);
        it.cancel(&mut doc);
        assert_eq!(
            doc.annotations[0].shape,
            Shape::Line {
                a: p(0., 0.),
                b: p(80., 0.)
            }
        );
        // A drag cancelled without movement leaves nothing.
        it.press(&mut doc, p(10., 10.), false);
        it.cancel(&mut doc);
        assert_eq!(doc.annotations.len(), 1);
    }

    #[test]
    fn hit_tolerance_follows_view() {
        let mut doc = doc_with(Shape::Line {
            a: p(0., 0.),
            b: p(100., 0.),
        });
        let mut it = with_tool(Tool::Select);
        it.press(&mut doc, p(50., 15.), false);
        assert_eq!(doc.selected, None);
        // View scaled down to a third: 6 screen px = 18 image px.
        it.hit_tol = 18.0;
        it.press(&mut doc, p(50., 15.), false);
        assert_eq!(doc.selected, Some(0));
    }

    #[test]
    fn text_tool_near_dimension_stroke_creates_text() {
        let mut doc = dimension_doc();
        let mut it = with_tool(Tool::Text);
        assert_eq!(
            it.press(&mut doc, p(180., 52.), false),
            Effect::EditText {
                index: 1,
                created: true
            }
        );
        // On the label, the Text tool edits it.
        assert_eq!(
            it.press(&mut doc, p(100., 50.), false),
            Effect::EditText {
                index: 0,
                created: false
            }
        );
    }

    fn two_rects() -> Document {
        let mut doc = Document::new();
        for x in [0., 200.] {
            doc.push(Annotation {
                shape: Shape::Rect {
                    a: p(x, 0.),
                    b: p(x + 50., 50.),
                },
                color: Color::Red,
                width: Width::Medium,
            });
        }
        doc
    }

    fn rect_x(doc: &Document, i: usize) -> f64 {
        match &doc.annotations[i].shape {
            Shape::Rect { a, .. } => a.x,
            s => panic!("expected a rectangle: {s:?}"),
        }
    }

    #[test]
    fn delete_is_refused_while_moving() {
        let mut doc = two_rects();
        let mut it = with_tool(Tool::Select);
        it.press(&mut doc, p(25., 0.), false);
        it.drag(&mut doc, p(30., 0.), false);
        assert!(!it.delete_selected(&mut doc));
        it.release(&mut doc, p(60., 0.), false);
        // The grabbed rectangle followed the pointer, the other did not move.
        assert_eq!(doc.annotations.len(), 2);
        assert_eq!(rect_x(&doc, 0), 35.);
        assert_eq!(rect_x(&doc, 1), 200.);
        // Once the drag is over, deletion is possible again.
        assert!(it.delete_selected(&mut doc));
        assert_eq!(doc.annotations.len(), 1);
    }

    #[test]
    fn undo_and_redo_are_refused_while_moving() {
        let mut doc = two_rects();
        let mut it = with_tool(Tool::Select);
        it.press(&mut doc, p(25., 0.), false);
        it.drag(&mut doc, p(35., 0.), false);
        assert!(!it.undo(&mut doc));
        assert!(!it.redo(&mut doc));
        it.release(&mut doc, p(55., 0.), false);
        assert_eq!(rect_x(&doc, 0), 30.);
        // The whole move is a single undoable step, then redoable.
        assert!(it.undo(&mut doc));
        assert_eq!(rect_x(&doc, 0), 0.);
        assert!(it.redo(&mut doc));
        assert_eq!(rect_x(&doc, 0), 30.);
    }

    #[test]
    fn undo_is_refused_while_drawing() {
        let mut doc = Document::new();
        let mut it = with_tool(Tool::Rect);
        it.press(&mut doc, p(10., 10.), false);
        assert!(!it.undo(&mut doc));
        it.release(&mut doc, p(80., 80.), false);
        assert_eq!(doc.annotations.len(), 1);
        assert!(it.undo(&mut doc));
        assert!(doc.annotations.is_empty());
        assert!(it.redo(&mut doc));
        assert_eq!(
            doc.annotations[0].shape,
            Shape::Rect {
                a: p(10., 10.),
                b: p(80., 80.)
            }
        );
    }

    #[test]
    fn cancelled_gesture_unlocks_history() {
        let mut doc = Document::new();
        let mut it = with_tool(Tool::Line);
        it.press(&mut doc, p(0., 0.), false);
        it.drag(&mut doc, p(40., 0.), false);
        it.cancel(&mut doc);
        assert_eq!(doc.annotations.len(), 1);
        assert!(it.undo(&mut doc));
        assert!(doc.annotations.is_empty());
    }

    #[test]
    fn shift_constrains_moved_arrow_end() {
        let mut doc = doc_with(Shape::Arrow {
            a: p(0., 0.),
            b: p(100., 0.),
        });
        let mut it = with_tool(Tool::Select);
        gesture(&mut it, &mut doc, &[p(100., 0.), p(100., 95.)], true);
        let Shape::Arrow { a, b } = doc.annotations[0].shape else {
            panic!("expected an arrow");
        };
        assert_eq!(a, p(0., 0.));
        // ~43.5° from the fixed end → 45°.
        assert!((b.x - b.y).abs() < 1e-9, "b = {b:?}");
    }

    #[test]
    fn shift_constrains_moved_dimension_start_around_other_end() {
        let mut doc = doc_with(Shape::Dimension {
            a: p(0., 0.),
            b: p(100., 100.),
            label: "15 mm".into(),
        });
        let mut it = with_tool(Tool::Select);
        gesture(&mut it, &mut doc, &[p(0., 0.), p(8., 0.)], true);
        let Shape::Dimension { a, b, .. } = &doc.annotations[0].shape else {
            panic!("expected a dimension");
        };
        assert_eq!(*b, p(100., 100.));
        // From b, (8, 0) is at ~132°: constrained to 135°, hence on the diagonal.
        assert!(((b.x - a.x) - (b.y - a.y)).abs() < 1e-9, "a = {a:?}");
    }
}
