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
    /// Where `press_move` started, to undo the move.
    move_start: Option<Point>,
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
            move_start: None,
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

    /// Handle of the selected annotation under `p`: only its handles are shown.
    fn visible_handle(&self, doc: &Document, p: Point) -> Option<(usize, Handle)> {
        let index = doc.selected?;
        let handle = doc.annotations.get(index)?.hit(p, self.hit_tol)?;
        (handle != Handle::Body).then_some((index, handle))
    }

    /// True if `press` at `p` would take hold of an existing annotation instead
    /// of drawing.
    pub fn can_grab(&self, doc: &Document, p: Point, shift: bool) -> bool {
        self.visible_handle(doc, p).is_some()
            || ((shift || self.tool == Tool::Select) && doc.topmost_hit(p, self.hit_tol).is_some())
    }

    /// True while an existing annotation is being moved or reshaped.
    pub fn is_moving(&self) -> bool {
        matches!(self.drag, Some(Drag::Move { .. }))
    }

    /// With `shift` on an existing annotation, switches to the Select tool
    /// first, so that the same gesture moves or reshapes it.
    pub fn press(&mut self, doc: &mut Document, p: Point, shift: bool) -> Effect {
        self.abandon_draw(doc);
        // The visible handles work with every tool.
        if let Some((index, handle)) = self.visible_handle(doc, p) {
            self.last = Some(p);
            self.drag = Some(Drag::Move {
                index,
                handle,
                last: p,
                checkpointed: false,
            });
            return Effect::Redraw;
        }
        if shift && doc.topmost_hit(p, self.hit_tol).is_some() {
            self.tool = Tool::Select;
        }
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

    /// Starts moving the annotation under `p` as a whole, whatever its kind
    /// and the active tool. Does nothing on an empty spot.
    pub fn press_move(&mut self, doc: &mut Document, p: Point) -> Effect {
        self.abandon_draw(doc);
        self.drag = None;
        self.last = None;
        let Some((index, _)) = doc.topmost_hit(p, self.hit_tol) else {
            return Effect::None;
        };
        doc.selected = Some(index);
        self.last = Some(p);
        self.move_start = Some(p);
        self.drag = Some(Drag::Move {
            index,
            handle: Handle::Body,
            last: p,
            checkpointed: false,
        });
        Effect::Redraw
    }

    /// Puts the annotation being moved as a whole back where it was, leaving
    /// no trace in the history.
    pub fn abort_move(&mut self, doc: &mut Document) -> Effect {
        let (
            Some(Drag::Move {
                index,
                handle,
                last,
                checkpointed,
            }),
            Some(start),
        ) = (self.drag.take(), self.move_start.take())
        else {
            return Effect::None;
        };
        self.last = None;
        if checkpointed && handle == Handle::Body {
            if let Some(a) = doc.annotations.get_mut(index) {
                a.translate(start.x - last.x, start.y - last.y);
            }
            doc.discard_checkpoint();
        }
        Effect::Redraw
    }

    /// Selects the annotation under `p`, whatever the active tool. Refused
    /// during a drag.
    pub fn select_at(&self, doc: &mut Document, p: Point) -> Option<usize> {
        if self.drag.is_some() {
            return None;
        }
        doc.selected = doc.topmost_hit(p, self.hit_tol).map(|(i, _)| i);
        doc.selected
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
    fn shift_press_on_an_element_switches_to_select_and_moves_it() {
        let text = |x, y| Shape::Text {
            at: p(x, y),
            text: "abc".into(),
        };
        for tool in [Tool::Text, Tool::Arrow, Tool::Pen] {
            let mut doc = doc_with(text(10., 10.));
            let mut it = with_tool(tool);
            let effect = gesture(&mut it, &mut doc, &[p(12., 12.), p(42., 32.)], true);
            assert_eq!(effect, Effect::Redraw);
            assert_eq!(it.tool, Tool::Select);
            assert_eq!(doc.selected, Some(0));
            assert_eq!(doc.annotations.len(), 1);
            assert_eq!(doc.annotations[0].shape, text(40., 30.));
        }
    }

    #[test]
    fn shift_press_on_an_end_reshapes_the_element() {
        let mut doc = doc_with(Shape::Line {
            a: p(0., 0.),
            b: p(100., 0.),
        });
        let mut it = with_tool(Tool::Rect);
        it.press(&mut doc, p(100., 0.), true);
        it.release(&mut doc, p(80., 50.), false);
        assert_eq!(
            doc.annotations[0].shape,
            Shape::Line {
                a: p(0., 0.),
                b: p(80., 50.)
            }
        );
    }

    #[test]
    fn shift_press_on_an_empty_spot_keeps_drawing() {
        let mut doc = Document::new();
        let mut it = with_tool(Tool::Rect);
        gesture(&mut it, &mut doc, &[p(0., 0.), p(50., 20.)], true);
        assert_eq!(it.tool, Tool::Rect);
        assert_eq!(
            doc.annotations[0].shape,
            Shape::Rect {
                a: p(0., 0.),
                b: p(50., 50.)
            }
        );
    }

    #[test]
    fn press_move_moves_any_element_with_any_tool() {
        let (a, b) = (p(0., 0.), p(100., 0.));
        let shapes = [
            Shape::Line { a, b },
            Shape::Arrow { a, b },
            Shape::Dimension {
                a,
                b,
                label: "5".into(),
            },
            Shape::Rect { a, b },
            Shape::Ellipse { a, b },
            Shape::Highlight { a, b },
            Shape::Pen { points: vec![a, b] },
            Shape::Text {
                at: a,
                text: "abc".into(),
            },
        ];
        for shape in shapes {
            for tool in [Tool::Text, Tool::Arrow, Tool::Select] {
                let mut doc = doc_with(shape.clone());
                let mut expected = doc.annotations[0].clone();
                expected.translate(30., 20.);
                let mut it = with_tool(tool);
                it.press_move(&mut doc, a);
                it.drag(&mut doc, p(10., 5.), false);
                assert_eq!(it.release(&mut doc, p(30., 20.), false), Effect::Redraw);
                assert_eq!(doc.annotations.len(), 1);
                assert_eq!(doc.annotations[0].shape, expected.shape);
                assert_eq!(it.tool, tool);
                // A single undo restores the initial position.
                assert!(it.undo(&mut doc));
                assert_eq!(doc.annotations[0].shape, shape);
            }
        }
    }

    #[test]
    fn press_move_on_an_empty_spot_creates_nothing() {
        let mut doc = Document::new();
        let mut it = with_tool(Tool::Text);
        assert_eq!(it.press_move(&mut doc, p(5., 5.)), Effect::None);
        assert_eq!(it.release(&mut doc, p(50., 50.), false), Effect::None);
        assert!(doc.annotations.is_empty());
        assert!(!doc.undo());
    }

    #[test]
    fn aborted_move_restores_the_annotation_and_the_history() {
        let shape = Shape::Rect {
            a: p(0., 0.),
            b: p(100., 50.),
        };
        let mut doc = doc_with(shape.clone());
        let mut it = with_tool(Tool::Arrow);
        it.press_move(&mut doc, p(0., 10.));
        it.drag(&mut doc, p(30., 40.), false);
        it.drag(&mut doc, p(60., 20.), false);
        assert_eq!(it.abort_move(&mut doc), Effect::Redraw);
        assert_eq!(doc.annotations[0].shape, shape);
        assert!(!it.undo(&mut doc));
        // Nothing left to abort, and the pointer no longer moves anything.
        assert_eq!(it.abort_move(&mut doc), Effect::None);
        assert_eq!(it.drag(&mut doc, p(90., 90.), false), Effect::None);
    }

    #[test]
    fn select_at_works_with_any_tool_but_not_during_a_drag() {
        let mut doc = doc_with(Shape::Line {
            a: p(0., 0.),
            b: p(100., 0.),
        });
        let mut it = with_tool(Tool::Pen);
        assert_eq!(it.select_at(&mut doc, p(50., 0.)), Some(0));
        assert_eq!(it.select_at(&mut doc, p(50., 80.)), None);
        assert_eq!(doc.selected, None);
        assert_eq!(it.tool, Tool::Pen);
        it.press_move(&mut doc, p(50., 0.));
        assert_eq!(it.select_at(&mut doc, p(50., 0.)), None);
        assert_eq!(doc.selected, Some(0));
    }

    #[test]
    fn visible_handles_can_be_dragged_with_any_tool() {
        for tool in [Tool::Arrow, Tool::Text, Tool::Pen, Tool::Rect] {
            let mut doc = doc_with(Shape::Arrow {
                a: p(0., 0.),
                b: p(100., 0.),
            });
            doc.selected = Some(0);
            let mut it = with_tool(tool);
            let effect = gesture(&mut it, &mut doc, &[p(100., 0.), p(80., 60.)], false);
            assert_eq!(effect, Effect::Redraw);
            assert_eq!(doc.annotations.len(), 1);
            assert_eq!(
                doc.annotations[0].shape,
                Shape::Arrow {
                    a: p(0., 0.),
                    b: p(80., 60.)
                }
            );
            // The handles stay available, and the tool does not change.
            assert_eq!(doc.selected, Some(0));
            assert_eq!(it.tool, tool);
        }
    }

    #[test]
    fn drawing_still_starts_on_the_body_or_on_hidden_handles() {
        for (selected, start) in [(Some(0), p(50., 0.)), (None, p(100., 0.))] {
            let mut doc = doc_with(Shape::Arrow {
                a: p(0., 0.),
                b: p(100., 0.),
            });
            doc.selected = selected;
            let mut it = with_tool(Tool::Arrow);
            gesture(&mut it, &mut doc, &[start, p(60., 90.)], false);
            assert_eq!(doc.annotations.len(), 2);
        }
    }

    #[test]
    fn can_grab_agrees_with_press() {
        for tool in [Tool::Select, Tool::Arrow, Tool::Text] {
            for selected in [None, Some(0)] {
                for shift in [false, true] {
                    // An end, the body, an empty spot.
                    for at in [p(100., 0.), p(50., 0.), p(50., 80.)] {
                        let mut doc = doc_with(Shape::Arrow {
                            a: p(0., 0.),
                            b: p(100., 0.),
                        });
                        doc.selected = selected;
                        let mut it = with_tool(tool);
                        let can_grab = it.can_grab(&doc, at, shift);
                        assert!(!it.is_moving());
                        it.press(&mut doc, at, shift);
                        assert_eq!(
                            it.is_moving(),
                            can_grab,
                            "{tool:?} {selected:?} {shift} {at:?}"
                        );
                    }
                }
            }
        }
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
