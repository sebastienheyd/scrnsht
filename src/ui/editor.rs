//! Annotation editor window.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio, glib};

use crate::i18n::{tr, trf};
use crate::model::document::Document;
use crate::model::interaction::{Effect, HIT_TOL, Interaction, Tool};
use crate::model::{Color, Point, Shape, Width};
use crate::output::{fixed_dir, save_png, stamp, with_png_extension, write_png};
use crate::render::{draw_scene, draw_selection, export_png};
use crate::ui::view::{View, initial_window_size};

const TOOLS: [(Tool, &str, &str); 9] = [
    (Tool::Select, "↖", "Select"),
    (Tool::Line, "╱", "Line"),
    (Tool::Arrow, "→", "Arrow"),
    (Tool::Dimension, "⟷", "Dimension"),
    (Tool::Rect, "▭", "Rectangle"),
    (Tool::Ellipse, "◯", "Ellipse"),
    (Tool::Pen, "✎", "Pen"),
    (Tool::Text, "T", "Text"),
    (Tool::Highlight, "▮", "Highlighter"),
];

/// Mouse pointer drawn for the Select tool, since no suitable glyph exists.
const SELECT_ICON: &str = "scrnsht-pointer-symbolic";

const COLORS: [(Color, &str); 6] = [
    (Color::Red, "Red"),
    (Color::Yellow, "Yellow"),
    (Color::Green, "Green"),
    (Color::Blue, "Blue"),
    (Color::White, "White"),
    (Color::Black, "Black"),
];

const WIDTHS: [(Width, &str); 3] = [
    (Width::Thin, "Thin"),
    (Width::Medium, "Medium"),
    (Width::Thick, "Thick"),
];

/// Editor state shared across handlers.
struct State {
    doc: Document,
    it: Interaction,
    image: cairo::ImageSurface,
    /// Layout computed at the last draw, used by gestures.
    view: View,
    /// True while text is being typed: shortcuts are suspended.
    editing: bool,
}

impl State {
    fn cancel_gesture(&mut self) -> Effect {
        self.it.cancel(&mut self.doc)
    }
}

/// Editor widgets that the handlers need.
#[derive(Clone)]
struct Editor {
    state: Rc<RefCell<State>>,
    window: adw::ApplicationWindow,
    area: gtk::DrawingArea,
    tool_buttons: Rc<Vec<(Tool, gtk::ToggleButton)>>,
    /// True once closing has been decided (output done or confirmed).
    may_close: Rc<Cell<bool>>,
}

/// Opens an editing window on `image`.
pub fn open_editor(app: &adw::Application, image: cairo::ImageSurface) {
    let (img_w, img_h) = (image.width(), image.height());
    let state = Rc::new(RefCell::new(State {
        doc: Document::new(),
        it: Interaction::new(Tool::Arrow),
        image,
        view: View::fit(1.0, 1.0, 1.0, 1.0, 1.0),
        editing: false,
    }));

    let window = adw::ApplicationWindow::new(app);
    window.set_title(Some("scrnsht"));
    let (mon_w, mon_h, mon_scale) = monitor_size();
    let (w, h) = initial_window_size(img_w, img_h, mon_w, mon_h, mon_scale);
    window.set_default_size(w, h);

    let area = gtk::DrawingArea::builder()
        .hexpand(true)
        .vexpand(true)
        .build();

    let mut tool_buttons = Vec::new();
    let tools_box = gtk::Box::new(gtk::Orientation::Horizontal, 2);
    for (tool, glyph, name) in TOOLS {
        let b = gtk::ToggleButton::builder()
            .tooltip_text(format!(
                "{} ({})",
                tr(name),
                tool.shortcut().to_ascii_uppercase()
            ))
            .css_classes(["flat"])
            .build();
        if tool == Tool::Select {
            b.set_icon_name(SELECT_ICON);
        } else {
            b.set_label(glyph);
        }
        if let Some((_, first)) = tool_buttons.first() {
            b.set_group(Some(first));
        }
        tools_box.append(&b);
        tool_buttons.push((tool, b));
    }

    let editor = Editor {
        state: state.clone(),
        window: window.clone(),
        area: area.clone(),
        tool_buttons: Rc::new(tool_buttons),
        may_close: Rc::new(Cell::new(false)),
    };

    for (tool, b) in editor.tool_buttons.iter() {
        let (tool, ed) = (*tool, editor.clone());
        b.connect_toggled(move |b| {
            if b.is_active() {
                ed.state.borrow_mut().it.tool = tool;
                ed.update_cursor();
            }
        });
    }

    let style_box = gtk::Box::new(gtk::Orientation::Horizontal, 2);
    style_box.append(&color_buttons(&editor));
    style_box.append(&gtk::Separator::new(gtk::Orientation::Vertical));
    style_box.append(&width_buttons(&editor));

    let undo = gtk::Button::builder()
        .icon_name("edit-undo-symbolic")
        .tooltip_text(tr("Undo (Ctrl+Z)"))
        .build();
    let redo = gtk::Button::builder()
        .icon_name("edit-redo-symbolic")
        .tooltip_text(tr("Redo (Ctrl+Shift+Z)"))
        .build();
    {
        let ed = editor.clone();
        undo.connect_clicked(move |_| ed.undo());
        let ed = editor.clone();
        redo.connect_clicked(move |_| ed.redo());
    }

    let header = adw::HeaderBar::new();
    header.pack_start(&tools_box);
    header.set_title_widget(Some(&style_box));
    header.pack_end(&redo);
    header.pack_end(&undo);

    let bottom = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(8)
        .halign(gtk::Align::End)
        .margin_top(6)
        .margin_bottom(6)
        .margin_start(12)
        .margin_end(12)
        .build();
    for (label, action, suggested) in [
        ("Save As…", "win.save-as", false),
        ("Copy", "win.copy", false),
        ("Save", "win.save", true),
    ] {
        let b = gtk::Button::builder()
            .label(tr(label))
            .action_name(action)
            .build();
        if suggested {
            b.add_css_class("suggested-action");
        }
        bottom.append(&b);
    }

    let content = adw::ToolbarView::new();
    content.add_top_bar(&header);
    content.set_content(Some(&area));
    content.add_bottom_bar(&bottom);
    window.set_content(Some(&content));

    editor.connect_drawing();
    editor.connect_gestures();
    editor.connect_keys();
    editor.connect_outputs(app);
    editor.connect_close();

    // Initial tool: the arrow, the most common annotation.
    if let Some((_, b)) = editor.tool_buttons.iter().find(|(t, _)| *t == Tool::Arrow) {
        b.set_active(true);
    }
    window.present();
}

/// Logical size and exact scale factor (fractional included) of the first
/// monitor, or reasonable defaults if there is none.
fn monitor_size() -> (i32, i32, f64) {
    gdk::Display::default()
        .and_then(|d| d.monitors().item(0))
        .and_downcast::<gdk::Monitor>()
        .map(|m| (m.geometry().width(), m.geometry().height(), m.scale()))
        .unwrap_or((1920, 1080, 1.0))
}

/// Color swatches, as an exclusive group.
fn color_buttons(editor: &Editor) -> gtk::Box {
    let bx = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    let mut first: Option<gtk::ToggleButton> = None;
    for (color, name) in COLORS {
        let swatch = gtk::DrawingArea::builder()
            .content_width(18)
            .content_height(18)
            .build();
        swatch.set_draw_func(move |_, cr, w, h| {
            let (r, g, b) = color.rgb();
            let (cx, cy) = (f64::from(w) / 2.0, f64::from(h) / 2.0);
            cr.arc(cx, cy, 8.0, 0.0, std::f64::consts::TAU);
            cr.set_source_rgb(r, g, b);
            let _ = cr.fill_preserve();
            cr.set_source_rgba(0.5, 0.5, 0.5, 0.8);
            cr.set_line_width(1.0);
            let _ = cr.stroke();
        });
        let b = gtk::ToggleButton::builder()
            .child(&swatch)
            .tooltip_text(tr(name))
            .css_classes(["flat"])
            .active(color == Color::default())
            .build();
        match &first {
            Some(f) => b.set_group(Some(f)),
            None => first = Some(b.clone()),
        }
        let ed = editor.clone();
        b.connect_toggled(move |b| {
            if b.is_active() {
                ed.set_style(Some(color), None);
            }
        });
        bx.append(&b);
    }
    bx
}

/// Width buttons, as an exclusive group.
fn width_buttons(editor: &Editor) -> gtk::Box {
    let bx = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    let mut first: Option<gtk::ToggleButton> = None;
    for (width, name) in WIDTHS {
        let sample = gtk::DrawingArea::builder()
            .content_width(22)
            .content_height(18)
            .build();
        sample.set_draw_func(move |area, cr, w, h| {
            let fg = area.color();
            cr.set_source_rgba(
                f64::from(fg.red()),
                f64::from(fg.green()),
                f64::from(fg.blue()),
                f64::from(fg.alpha()),
            );
            cr.set_line_width(width.stroke_px() * 0.6);
            cr.set_line_cap(cairo::LineCap::Round);
            let y = f64::from(h) / 2.0;
            cr.move_to(4.0, y);
            cr.line_to(f64::from(w) - 4.0, y);
            let _ = cr.stroke();
        });
        let b = gtk::ToggleButton::builder()
            .child(&sample)
            .tooltip_text(tr(name))
            .css_classes(["flat"])
            .active(width == Width::default())
            .build();
        match &first {
            Some(f) => b.set_group(Some(f)),
            None => first = Some(b.clone()),
        }
        let ed = editor.clone();
        b.connect_toggled(move |b| {
            if b.is_active() {
                ed.set_style(None, Some(width));
            }
        });
        bx.append(&b);
    }
    bx
}

impl Editor {
    /// Copy, Save and Save As… actions, and their shortcuts.
    fn connect_outputs(&self, app: &adw::Application) {
        for (name, accel) in [
            ("copy", "<Control>c"),
            ("save", "<Control>s"),
            ("save-as", "<Control><Shift>s"),
        ] {
            let action = gio::SimpleAction::new(name, None);
            let ed = self.clone();
            action.connect_activate(move |_, _| match name {
                "copy" => ed.copy(),
                "save" => ed.save(),
                _ => ed.save_as(),
            });
            self.window.add_action(&action);
            app.set_accels_for_action(&format!("win.{name}"), &[accel]);
        }
    }

    /// Outputs are suspended while text is being typed, so that `Ctrl+C`
    /// copies the typed text and not the screenshot.
    fn set_outputs_enabled(&self, enabled: bool) {
        for name in ["copy", "save", "save-as"] {
            if let Some(a) = self
                .window
                .lookup_action(name)
                .and_downcast::<gio::SimpleAction>()
            {
                a.set_enabled(enabled);
            }
        }
    }

    fn export(&self) -> Result<Vec<u8>, String> {
        let st = self.state.borrow();
        export_png(&st.image, &st.doc).map_err(|e| trf("rendering failed: {}", &[&e.to_string()]))
    }

    /// Puts the annotated image on the clipboard and closes the window.
    /// The application stays alive as long as it owns the clipboard.
    fn copy(&self) {
        let texture = self.export().and_then(|png| {
            gdk::Texture::from_bytes(&glib::Bytes::from_owned(png))
                .map_err(|e| trf("unreadable image: {}", &[&e.to_string()]))
        });
        let texture = match texture {
            Ok(t) => t,
            Err(e) => return self.show_error(tr("Copy failed"), &e),
        };
        let clipboard = self.window.clipboard();
        clipboard.set_texture(&texture);
        if let Some(app) = self.window.application() {
            keep_alive_for_clipboard(&app, &clipboard);
        }
        self.force_close();
    }

    /// Saves to the fixed folder, notifies the path and closes the window.
    fn save(&self) {
        let dir = fixed_dir(&pictures_dir());
        let result = self.export().and_then(|png| {
            save_png(&dir, &now_stamp(), &png)
                .map_err(|e| trf("{}: {}", &[&dir.display().to_string(), &e.to_string()]))
        });
        match result {
            Ok(path) => {
                if let Some(app) = self.window.application() {
                    let n = gio::Notification::new(tr("Screenshot saved"));
                    n.set_body(Some(&path.display().to_string()));
                    app.send_notification(None, &n);
                }
                self.force_close();
            }
            Err(e) => self.show_error(tr("Save failed"), &e),
        }
    }

    /// Asks for a location, starting from the fixed folder, then saves.
    /// Cancelling leaves the window open.
    fn save_as(&self) {
        let dir = fixed_dir(&pictures_dir());
        // The dialog can only open on an existing folder.
        let _ = std::fs::create_dir_all(&dir);
        let dialog = gtk::FileDialog::builder()
            .title(tr("Save As…"))
            .modal(true)
            .initial_folder(&gio::File::for_path(&dir))
            .initial_name(format!("{}.png", now_stamp()))
            .build();
        let ed = self.clone();
        dialog.save(Some(&self.window), gio::Cancellable::NONE, move |res| {
            let file = match res {
                Ok(file) => file,
                Err(e)
                    if e.matches(gtk::DialogError::Dismissed)
                        || e.matches(gtk::DialogError::Cancelled) =>
                {
                    return;
                }
                Err(e) => return ed.show_error(tr("Save failed"), e.message()),
            };
            let Some(chosen) = file.path() else {
                return ed.show_error(tr("Save failed"), tr("not a local location"));
            };
            let path = with_png_extension(&chosen);
            // The dialog only confirmed overwriting for the typed name: if the
            // extension was added, the final name must not exist.
            let overwrite = path == chosen;
            let written = ed.export().and_then(|png| {
                write_png(&path, &png, overwrite).map_err(|e| match e.kind() {
                    std::io::ErrorKind::AlreadyExists => {
                        trf("{} already exists", &[&path.display().to_string()])
                    }
                    _ => trf("{}: {}", &[&path.display().to_string(), &e.to_string()]),
                })
            });
            match written {
                Ok(()) => ed.force_close(),
                Err(e) => ed.show_error(tr("Save failed"), &e),
            }
        });
    }

    fn show_error(&self, title: &str, message: &str) {
        let dialog = adw::AlertDialog::new(Some(title), Some(message));
        dialog.add_response("ok", "OK");
        dialog.present(Some(&self.window));
    }

    fn connect_drawing(&self) {
        let state = self.state.clone();
        self.area.set_draw_func(move |area, cr, w, h| {
            let mut st = state.borrow_mut();
            let (img_w, img_h) = (f64::from(st.image.width()), f64::from(st.image.height()));
            // Exact scale of the surface: scale_factor() rounds 1.25 up to 2.
            let device_scale = area
                .native()
                .and_then(|n| n.surface())
                .map_or(1.0, |s| s.scale());
            let view = View::fit(img_w, img_h, f64::from(w), f64::from(h), device_scale);
            st.view = view;
            cr.translate(view.ox, view.oy);
            cr.scale(view.scale, view.scale);
            // Same rendering as the export, clipped to the image; only the
            // handles may overflow.
            draw_scene(cr, &st.image, &st.doc);
            draw_selection(cr, &st.doc, view.scale);
        });
    }

    fn connect_gestures(&self) {
        let drag = gtk::GestureDrag::new();
        let ed = self.clone();
        drag.connect_drag_begin(move |g, x, y| {
            // While typing (popover opened by a double-click, for example), a
            // press must not start anything.
            if ed.state.borrow().editing {
                return;
            }
            let shift = shift_held(g);
            let effect = ed.with_point(x, y, |st, p| st.it.press(&mut st.doc, p, shift));
            ed.apply(effect);
        });
        let ed = self.clone();
        drag.connect_drag_update(move |g, dx, dy| {
            let Some((x, y)) = g.start_point() else {
                return;
            };
            let shift = shift_held(g);
            let effect = ed.with_point(x + dx, y + dy, |st, p| st.it.drag(&mut st.doc, p, shift));
            ed.apply(effect);
        });
        let ed = self.clone();
        drag.connect_drag_end(move |g, dx, dy| {
            let Some((x, y)) = g.start_point() else {
                // Gesture cancelled: the start point is no longer known.
                let effect = ed.state.borrow_mut().cancel_gesture();
                ed.apply(effect);
                return;
            };
            let shift = shift_held(g);
            let effect =
                ed.with_point(x + dx, y + dy, |st, p| st.it.release(&mut st.doc, p, shift));
            ed.apply(effect);
        });
        let ed = self.clone();
        drag.connect_cancel(move |_, _| {
            let effect = ed.state.borrow_mut().cancel_gesture();
            ed.apply(effect);
        });
        self.area.add_controller(drag);

        let click = gtk::GestureClick::new();
        let ed = self.clone();
        click.connect_pressed(move |_, n_press, x, y| {
            if n_press == 2 {
                let effect = ed.with_point(x, y, |st, p| st.it.double_click(&mut st.doc, p));
                ed.apply(effect);
            }
        });
        self.area.add_controller(click);
    }

    fn connect_keys(&self) {
        let keys = gtk::EventControllerKey::new();
        let ed = self.clone();
        keys.connect_key_pressed(move |_, key, _, mods| ed.on_key(key, mods));
        self.window.add_controller(keys);
    }

    fn on_key(&self, key: gdk::Key, mods: gdk::ModifierType) -> glib::Propagation {
        // Neither while typing nor behind a dialog.
        if self.state.borrow().editing || self.window.visible_dialog().is_some() {
            return glib::Propagation::Proceed;
        }
        let ctrl = mods.contains(gdk::ModifierType::CONTROL_MASK);
        let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);
        let alt = mods.contains(gdk::ModifierType::ALT_MASK);
        match key {
            gdk::Key::Escape => self.window.close(),
            gdk::Key::Delete | gdk::Key::KP_Delete => {
                let deleted = {
                    let st = &mut *self.state.borrow_mut();
                    st.it.delete_selected(&mut st.doc)
                };
                if deleted {
                    self.area.queue_draw();
                }
            }
            k if ctrl && !alt && k.to_lower() == gdk::Key::z => {
                if shift {
                    self.redo();
                } else {
                    self.undo();
                }
            }
            k if !ctrl && !alt => {
                let Some(c) = k.to_unicode().map(|c| c.to_ascii_lowercase()) else {
                    return glib::Propagation::Proceed;
                };
                let Some((_, b)) = self.tool_buttons.iter().find(|(t, _)| t.shortcut() == c) else {
                    return glib::Propagation::Proceed;
                };
                b.set_active(true);
            }
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    }

    /// Any close (Escape, window button) asks for confirmation if there are
    /// annotations, except after an output.
    fn connect_close(&self) {
        let ed = self.clone();
        self.window.connect_close_request(move |_| {
            if ed.may_close.get() || ed.state.borrow().doc.is_empty() {
                return glib::Propagation::Proceed;
            }
            ed.confirm_close();
            glib::Propagation::Stop
        });
    }

    /// Closes without confirmation.
    fn force_close(&self) {
        self.may_close.set(true);
        self.window.close();
    }

    fn confirm_close(&self) {
        let dialog = adw::AlertDialog::new(
            Some(tr("Close without saving?")),
            Some(tr("The annotations will be lost.")),
        );
        dialog.add_response("cancel", tr("Cancel"));
        dialog.add_response("close", tr("Close"));
        dialog.set_response_appearance("close", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        let ed = self.clone();
        dialog.connect_response(None, move |_, response| {
            if response == "close" {
                ed.force_close();
            }
        });
        dialog.present(Some(&self.window));
    }

    fn undo(&self) {
        let undone = {
            let st = &mut *self.state.borrow_mut();
            st.it.undo(&mut st.doc)
        };
        if undone {
            self.area.queue_draw();
        }
    }

    fn redo(&self) {
        let redone = {
            let st = &mut *self.state.borrow_mut();
            st.it.redo(&mut st.doc)
        };
        if redone {
            self.area.queue_draw();
        }
    }

    /// Changes the current color or width, and that of the selection.
    fn set_style(&self, color: Option<Color>, width: Option<Width>) {
        let mut st = self.state.borrow_mut();
        if let Some(c) = color {
            st.it.color = c;
        }
        if let Some(w) = width {
            st.it.width = w;
        }
        // Only the changed property applies to the selection.
        if st.doc.restyle_selected(color, width) {
            drop(st);
            self.area.queue_draw();
        }
    }

    fn update_cursor(&self) {
        let name = match self.state.borrow().it.tool {
            Tool::Select => "default",
            Tool::Text => "text",
            _ => "crosshair",
        };
        self.area.set_cursor_from_name(Some(name));
    }

    /// Converts `(x, y)` to an image point and calls `f` on the state.
    fn with_point<R>(&self, x: f64, y: f64, f: impl FnOnce(&mut State, Point) -> R) -> R {
        let mut st = self.state.borrow_mut();
        let p = st.view.to_image(x, y);
        // Constant tolerance on screen, whatever the zoom.
        st.it.hit_tol = HIT_TOL / st.view.scale;
        f(&mut st, p)
    }

    fn apply(&self, effect: Effect) {
        match effect {
            Effect::None => {}
            Effect::Redraw => self.area.queue_draw(),
            Effect::EditText { index, created } => {
                self.area.queue_draw();
                self.edit_text(index, created);
            }
        }
    }

    /// Opens text entry for annotation `index` in a popover placed on the
    /// annotation.
    fn edit_text(&self, index: usize, created: bool) {
        // Only one popover at a time.
        if self.state.borrow().editing {
            return;
        }
        let (initial, anchor) = {
            let st = self.state.borrow();
            let Some(a) = st.doc.annotations.get(index) else {
                return;
            };
            let (text, p) = match &a.shape {
                Shape::Text { at, text } => (text.clone(), *at),
                Shape::Dimension { a, b, label } => (
                    label.clone(),
                    Point {
                        x: (a.x + b.x) / 2.0,
                        y: (a.y + b.y) / 2.0,
                    },
                ),
                _ => return,
            };
            let v = st.view;
            (text, (p.x * v.scale + v.ox, p.y * v.scale + v.oy))
        };
        self.state.borrow_mut().editing = true;
        self.set_outputs_enabled(false);

        let entry = gtk::Entry::builder()
            .text(initial.as_str())
            .width_chars(18)
            .build();
        let popover = gtk::Popover::builder().child(&entry).build();
        popover.set_parent(&self.area);
        popover.set_pointing_to(Some(&gdk::Rectangle::new(
            anchor.0 as i32,
            anchor.1 as i32,
            1,
            1,
        )));

        // Escape restores the initial text; Enter or a click elsewhere commits.
        let cancelled = Rc::new(Cell::new(false));
        let escape = gtk::EventControllerKey::new();
        escape.set_propagation_phase(gtk::PropagationPhase::Capture);
        {
            let (cancelled, popover) = (cancelled.clone(), popover.clone());
            escape.connect_key_pressed(move |_, key, _, _| {
                if key == gdk::Key::Escape {
                    cancelled.set(true);
                    popover.popdown();
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            });
        }
        entry.add_controller(escape);
        {
            let popover = popover.clone();
            entry.connect_activate(move |_| popover.popdown());
        }
        let ed = self.clone();
        let entry_c = entry.clone();
        popover.connect_closed(move |popover| {
            let text = if cancelled.get() {
                initial.clone()
            } else {
                entry_c.text().to_string()
            };
            {
                let mut st = ed.state.borrow_mut();
                st.doc.finish_text(index, text, created);
                st.editing = false;
            }
            ed.set_outputs_enabled(true);
            ed.area.queue_draw();
            let popover = popover.clone();
            glib::idle_add_local_once(move || popover.unparent());
        });
        popover.popup();
        entry.grab_focus();
    }
}

fn shift_held(g: &impl IsA<gtk::EventController>) -> bool {
    g.current_event_state()
        .contains(gdk::ModifierType::SHIFT_MASK)
}

fn pictures_dir() -> PathBuf {
    glib::user_special_dir(glib::UserDirectory::Pictures)
        .unwrap_or_else(|| glib::home_dir().join("Pictures"))
}

fn now_stamp() -> String {
    glib::DateTime::now_local()
        .map(|dt| stamp(&dt))
        .unwrap_or_else(|_| "capture".into())
}

thread_local! {
    /// Keeps the application alive while it owns the clipboard: on Wayland,
    /// its content disappears with the process.
    static CLIPBOARD_HOLD: RefCell<Option<gio::ApplicationHoldGuard>> = const { RefCell::new(None) };
    static CLIPBOARD_WATCHED: Cell<bool> = const { Cell::new(false) };
}

fn keep_alive_for_clipboard(app: &gtk::Application, clipboard: &gdk::Clipboard) {
    // The new hold is taken before releasing any previous one.
    let guard = app.hold();
    CLIPBOARD_HOLD.with(|h| h.replace(Some(guard)));
    if !CLIPBOARD_WATCHED.replace(true) {
        clipboard.connect_local_notify(|cb| {
            if !cb.is_local() {
                CLIPBOARD_HOLD.with(|h| h.take());
            }
        });
    }
}
