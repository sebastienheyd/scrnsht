//! Annotation list, selection and undo/redo history.

use super::{Annotation, Color, Handle, Point, Shape, Width};

/// Annotations of the capture, in drawing order, with the selection and the
/// history. The history stores snapshots of the list.
#[derive(Default)]
pub struct Document {
    pub annotations: Vec<Annotation>,
    pub selected: Option<usize>,
    undo: Vec<Vec<Annotation>>,
    redo: Vec<Vec<Annotation>>,
    /// Redo stack cleared by the last checkpoint, restored if that checkpoint
    /// is discarded: a click with no effect must not lose the redo history.
    stashed_redo: Vec<Vec<Annotation>>,
}

impl Document {
    pub fn new() -> Self {
        Self::default()
    }

    /// Records the state before a change and clears the redo stack.
    pub fn checkpoint(&mut self) {
        self.undo.push(self.annotations.clone());
        self.stashed_redo = std::mem::take(&mut self.redo);
    }

    /// Drops the last checkpoint, for an action abandoned without effect.
    pub fn discard_checkpoint(&mut self) {
        if self.undo.pop().is_some() {
            self.redo = std::mem::take(&mut self.stashed_redo);
        }
    }

    pub(super) fn undo(&mut self) -> bool {
        let Some(prev) = self.undo.pop() else {
            return false;
        };
        self.redo
            .push(std::mem::replace(&mut self.annotations, prev));
        self.after_history_move();
        true
    }

    pub(super) fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop() else {
            return false;
        };
        self.undo
            .push(std::mem::replace(&mut self.annotations, next));
        self.after_history_move();
        true
    }

    fn after_history_move(&mut self) {
        self.selected = None;
        self.stashed_redo.clear();
    }

    /// Adds an annotation above the others and returns its index.
    /// Does not create a checkpoint: the caller is responsible for that.
    pub fn push(&mut self, a: Annotation) -> usize {
        self.annotations.push(a);
        self.annotations.len() - 1
    }

    /// Annotation under `p`, testing the last drawn one first.
    pub fn topmost_hit(&self, p: Point, tol: f64) -> Option<(usize, Handle)> {
        self.annotations
            .iter()
            .enumerate()
            .rev()
            .find_map(|(i, a)| a.hit(p, tol).map(|h| (i, h)))
    }

    fn selected_index(&self) -> Option<usize> {
        self.selected.filter(|&i| i < self.annotations.len())
    }

    pub(super) fn delete_selected(&mut self) -> bool {
        let Some(i) = self.selected_index() else {
            return false;
        };
        self.checkpoint();
        self.annotations.remove(i);
        self.selected = None;
        true
    }

    /// Changes the color and/or stroke width of the selected annotation;
    /// `None` leaves the property as is. Returns `false` without creating a
    /// checkpoint if nothing changes.
    pub fn restyle_selected(&mut self, color: Option<Color>, width: Option<Width>) -> bool {
        let Some(i) = self.selected_index() else {
            return false;
        };
        let a = &self.annotations[i];
        let color = color.unwrap_or(a.color);
        let width = width.unwrap_or(a.width);
        if a.color == color && a.width == width {
            return false;
        }
        self.checkpoint();
        let a = &mut self.annotations[i];
        a.color = color;
        a.width = width;
        true
    }

    /// Finishes editing the text of a `Text` or the label of a `Dimension`.
    /// `created` marks a freshly created annotation, whose checkpoint was
    /// already taken on press.
    pub fn finish_text(&mut self, index: usize, text: String, created: bool) {
        let text = text.trim().to_string();
        let Some(a) = self.annotations.get(index) else {
            return;
        };
        let current = match &a.shape {
            Shape::Text { text, .. } => text,
            Shape::Dimension { label, .. } => label,
            _ => return,
        };
        let is_text = matches!(a.shape, Shape::Text { .. });
        if is_text && text.is_empty() {
            if created {
                self.annotations.remove(index);
                self.discard_checkpoint();
            } else {
                self.checkpoint();
                self.annotations.remove(index);
            }
            self.selected = None;
            return;
        }
        if *current == text {
            return;
        }
        if !created {
            self.checkpoint();
        }
        match &mut self.annotations[index].shape {
            Shape::Text { text: t, .. } => *t = text,
            Shape::Dimension { label, .. } => *label = text,
            _ => {}
        }
    }

    pub fn is_empty(&self) -> bool {
        self.annotations.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: f64, y: f64) -> Point {
        Point { x, y }
    }

    fn rect(a: Point, b: Point) -> Annotation {
        Annotation {
            shape: Shape::Rect { a, b },
            color: Color::Red,
            width: Width::Medium,
        }
    }

    #[test]
    fn undo_redo_roundtrip() {
        let mut doc = Document::new();
        doc.checkpoint();
        assert_eq!(doc.push(rect(p(0., 0.), p(10., 10.))), 0);
        assert!(doc.undo());
        assert_eq!(doc.annotations.len(), 0);
        assert!(doc.redo());
        assert_eq!(doc.annotations.len(), 1);
        assert!(!doc.redo());
    }

    #[test]
    fn new_change_clears_redo() {
        let mut doc = Document::new();
        doc.checkpoint();
        doc.push(rect(p(0., 0.), p(10., 10.)));
        assert!(doc.undo());
        doc.checkpoint();
        assert!(!doc.redo());
    }

    #[test]
    fn topmost_hit_prefers_last_drawn() {
        let mut doc = Document::new();
        doc.push(rect(p(0., 0.), p(100., 100.)));
        doc.push(rect(p(0., 0.), p(100., 100.)));
        assert_eq!(doc.topmost_hit(p(50., 0.), 5.), Some((1, Handle::Body)));
        assert_eq!(doc.topmost_hit(p(50., 50.), 5.), None);
    }

    #[test]
    fn delete_selected_is_undoable() {
        let mut doc = Document::new();
        doc.push(rect(p(0., 0.), p(10., 10.)));
        assert!(!doc.delete_selected());
        doc.selected = Some(0);
        assert!(doc.delete_selected());
        assert_eq!(doc.annotations.len(), 0);
        assert_eq!(doc.selected, None);
        assert!(doc.undo());
        assert_eq!(doc.annotations.len(), 1);
        assert_eq!(doc.selected, None);
    }

    #[test]
    fn restyle_selected_changes_color_and_width() {
        let mut doc = Document::new();
        doc.push(rect(p(0., 0.), p(10., 10.)));
        assert!(!doc.restyle_selected(Some(Color::Blue), Some(Width::Thick)));
        doc.selected = Some(0);
        assert!(doc.restyle_selected(Some(Color::Blue), Some(Width::Thick)));
        assert_eq!(doc.annotations[0].color, Color::Blue);
        assert_eq!(doc.annotations[0].width, Width::Thick);
        assert!(doc.undo());
        assert_eq!(doc.annotations[0].color, Color::Red);
        assert_eq!(doc.annotations[0].width, Width::Medium);
    }

    #[test]
    fn label_edit_is_undoable() {
        let mut doc = Document::new();
        doc.push(Annotation {
            shape: Shape::Dimension {
                a: p(0., 0.),
                b: p(100., 0.),
                label: "12 mm".into(),
            },
            color: Color::Red,
            width: Width::Medium,
        });
        doc.finish_text(0, "15 mm".into(), false);
        assert!(
            matches!(&doc.annotations[0].shape, Shape::Dimension { label, .. } if label == "15 mm")
        );
        assert!(doc.undo());
        assert!(
            matches!(&doc.annotations[0].shape, Shape::Dimension { label, .. } if label == "12 mm")
        );
        assert!(!doc.undo());
    }

    #[test]
    fn discarded_checkpoint_keeps_redo() {
        let mut doc = Document::new();
        doc.checkpoint();
        doc.push(rect(p(0., 0.), p(10., 10.)));
        assert!(doc.undo());
        // Click with no effect: checkpoint taken, then discarded.
        doc.checkpoint();
        doc.discard_checkpoint();
        assert!(doc.redo());
        assert_eq!(doc.annotations.len(), 1);
    }

    #[test]
    fn restyle_width_only_keeps_color() {
        let mut doc = Document::new();
        doc.push(Annotation {
            shape: Shape::Rect {
                a: p(0., 0.),
                b: p(10., 10.),
            },
            color: Color::Blue,
            width: Width::Thin,
        });
        doc.selected = Some(0);
        assert!(doc.restyle_selected(None, Some(Width::Thick)));
        assert_eq!(doc.annotations[0].color, Color::Blue);
        assert_eq!(doc.annotations[0].width, Width::Thick);
    }
}
