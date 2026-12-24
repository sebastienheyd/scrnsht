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
use crate::render::{backdrop, draw_scene, draw_selection, export_png, text_pad};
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
    /// Annotation whose text is being typed: shortcuts are suspended.
    editing: Option<usize>,
    /// True while an annotation follows the pointer, after Move in the
    /// context menu: the next click drops it.
    carrying: bool,
    /// Pointer position on the drawing area, and whether `Shift` is held.
    pointer: Option<(f64, f64)>,
    shift: bool,
    cursor: &'static str,
}

impl State {
    fn cancel_gesture(&mut self) -> Effect {
        self.it.cancel(&mut self.doc)
    }
}

/// Entry field of the text being typed.
struct TextEntry {
    widget: gtk::Text,
    css: gtk::CssProvider,
    index: usize,
    initial: String,
    created: bool,
}

/// Editor widgets that the handlers need.
#[derive(Clone)]
struct Editor {
    state: Rc<RefCell<State>>,
    window: adw::ApplicationWindow,
    area: gtk::DrawingArea,
    /// Holds the entry field above the drawing area.
    overlay: gtk::Overlay,
    entry: Rc<RefCell<Option<TextEntry>>>,
    tool_buttons: Rc<RefCell<Vec<(Tool, gtk::ToggleButton)>>>,
    /// Controllers and handlers to remove once the window is closed.
    controllers: Rc<RefCell<Vec<(gtk::Widget, gtk::EventController)>>>,
    window_handlers: Rc<RefCell<Vec<glib::SignalHandlerId>>>,
    resize_handler: Rc<RefCell<Option<glib::SignalHandlerId>>>,
    /// Time of the double-click that opened the entry field.
    opened_at: Rc<Cell<Option<u32>>>,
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
        editing: None,
        carrying: false,
        pointer: None,
        shift: false,
        cursor: "",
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
        overlay: gtk::Overlay::builder().child(&area).build(),
        entry: Rc::default(),
        tool_buttons: Rc::new(RefCell::new(tool_buttons)),
        controllers: Rc::default(),
        window_handlers: Rc::default(),
        resize_handler: Rc::default(),
        opened_at: Rc::default(),
        may_close: Rc::new(Cell::new(false)),
    };

    for (tool, b) in editor.tool_buttons.borrow().iter() {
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
    content.set_content(Some(&editor.overlay));
    content.add_bottom_bar(&bottom);
    window.set_content(Some(&content));

    editor.connect_drawing();
    editor.connect_gestures();
    editor.connect_keys();
    editor.connect_outputs(app);
    editor.connect_close();

    // Initial tool: the arrow, the most common annotation.
    if let Some(b) = editor.tool_button(|t| t == Tool::Arrow) {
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
            draw_scene(cr, &st.image, &st.doc, st.editing);
            if st.editing.is_none() {
                draw_selection(cr, &st.doc, view.scale);
            }
        });
    }

    fn connect_gestures(&self) {
        let drag = gtk::GestureDrag::new();
        // Any button; the gesture then follows the one that started it.
        drag.set_button(0);
        let ed = self.clone();
        drag.connect_drag_begin(move |g, x, y| {
            // This press is the double-click that just opened the entry field.
            if ed.opened_at.take() == Some(g.current_event_time()) {
                return;
            }
            // While typing, a press elsewhere only confirms the text.
            if ed.state.borrow().editing.is_some() {
                ed.finish_edit(true);
                return;
            }
            let shift = shift_held(g);
            if ed.state.borrow().carrying {
                if g.current_button() == gdk::BUTTON_PRIMARY {
                    let effect = ed.with_point(x, y, |st, p| {
                        st.carrying = false;
                        st.it.release(&mut st.doc, p, false)
                    });
                    ed.apply(effect);
                }
                return;
            }
            let effect = match g.current_button() {
                gdk::BUTTON_PRIMARY => {
                    ed.with_point(x, y, |st, p| st.it.press(&mut st.doc, p, shift))
                }
                gdk::BUTTON_MIDDLE => ed.with_point(x, y, |st, p| st.it.press_move(&mut st.doc, p)),
                _ => return,
            };
            ed.sync_tool_button();
            ed.apply(effect);
        });
        let ed = self.clone();
        drag.connect_drag_update(move |g, dx, dy| {
            let Some((x, y)) = g.start_point() else {
                return;
            };
            if ed.state.borrow().carrying {
                return;
            }
            let shift = shift_held(g);
            let effect = ed.with_point(x + dx, y + dy, |st, p| st.it.drag(&mut st.doc, p, shift));
            ed.apply(effect);
        });
        let ed = self.clone();
        drag.connect_drag_end(move |g, dx, dy| {
            if ed.state.borrow().carrying {
                return;
            }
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
            if ed.state.borrow().carrying {
                return;
            }
            let effect = ed.state.borrow_mut().cancel_gesture();
            ed.apply(effect);
        });
        self.add_controller(&self.area, drag);

        let click = gtk::GestureClick::new();
        let ed = self.clone();
        click.connect_pressed(move |g, n_press, x, y| {
            if n_press == 2 {
                let effect = ed.with_point(x, y, |st, p| st.it.double_click(&mut st.doc, p));
                if matches!(effect, Effect::EditText { .. }) {
                    ed.opened_at.set(Some(g.current_event_time()));
                }
                ed.apply(effect);
            }
        });
        self.add_controller(&self.area, click);

        let menu = gtk::GestureClick::builder()
            .button(gdk::BUTTON_SECONDARY)
            .build();
        let ed = self.clone();
        menu.connect_pressed(move |_, _, x, y| ed.context_menu(x, y));
        self.add_controller(&self.area, menu);

        let motion = gtk::EventControllerMotion::new();
        let ed = self.clone();
        motion.connect_motion(move |m, x, y| {
            let carrying = {
                let mut st = ed.state.borrow_mut();
                st.pointer = Some((x, y));
                st.shift = shift_held(m);
                st.carrying
            };
            if carrying {
                let effect = ed.with_point(x, y, |st, p| st.it.drag(&mut st.doc, p, false));
                ed.apply(effect);
            } else {
                ed.update_cursor();
            }
        });
        let ed = self.clone();
        motion.connect_leave(move |_| ed.state.borrow_mut().pointer = None);
        self.add_controller(&self.area, motion);

        // The entry field was placed for the previous size.
        let ed = self.clone();
        let handler = self
            .area
            .connect_resize(move |_, _, _| ed.finish_edit_later());
        self.resize_handler.replace(Some(handler));
    }

    /// Menu of the annotation under the pointer, if any.
    fn context_menu(&self, x: f64, y: f64) {
        {
            let st = self.state.borrow();
            if st.editing.is_some() || st.carrying {
                return;
            }
        }
        let hit = self.with_point(x, y, |st, p| {
            let index = st.it.select_at(&mut st.doc, p)?;
            let a = &st.doc.annotations[index];
            let has_text = matches!(a.shape, Shape::Text { .. } | Shape::Dimension { .. });
            Some((index, has_text, a.color, a.width))
        });
        self.area.queue_draw();
        let Some((index, has_text, color, width)) = hit else {
            return;
        };

        let actions = gio::SimpleActionGroup::new();
        let add = |name: &str, run: Box<dyn Fn(&Editor)>| {
            let action = gio::SimpleAction::new(name, None);
            let ed = self.clone();
            action.connect_activate(move |_, _| run(&ed));
            actions.add_action(&action);
        };
        // Done once the menu is gone: when closing, it takes the focus back,
        // which would end the typing.
        let edit = Rc::new(Cell::new(false));
        {
            let edit = edit.clone();
            add("edit", Box::new(move |_| edit.set(true)));
        }
        add("move", Box::new(move |ed| ed.carry(x, y)));
        add("delete", Box::new(Editor::delete_selected));
        // The state marks the current value in the menu.
        let add_choice = |name: &str, current: Option<usize>, run: fn(&Editor, usize)| {
            let action = gio::SimpleAction::new_stateful(
                name,
                Some(glib::VariantTy::INT32),
                &current.map_or(-1, |i| i as i32).to_variant(),
            );
            let ed = self.clone();
            action.connect_activate(move |_, target| {
                if let Some(i) = target.and_then(|t| t.get::<i32>()) {
                    run(&ed, i as usize);
                }
            });
            actions.add_action(&action);
        };
        add_choice(
            "color",
            COLORS.iter().position(|(c, _)| *c == color),
            |ed, i| ed.restyle_selected(Some(COLORS[i].0), None),
        );
        add_choice(
            "width",
            WIDTHS.iter().position(|(w, _)| *w == width),
            |ed, i| ed.restyle_selected(None, Some(WIDTHS[i].0)),
        );
        self.overlay
            .insert_action_group("annotation", Some(&actions));

        let popover = gtk::PopoverMenu::from_model_full(
            &annotation_menu(has_text),
            gtk::PopoverMenuFlags::NESTED,
        );
        // Not on the drawing area, which would cut the bottom of the menu.
        popover.set_parent(&self.overlay);
        popover.set_has_arrow(false);
        popover.set_halign(gtk::Align::Start);
        popover.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        let ed = self.clone();
        popover.connect_closed(move |popover| {
            let (ed, edit, popover) = (ed.clone(), edit.clone(), popover.clone());
            glib::idle_add_local_once(move || {
                popover.unparent();
                ed.release_focus();
                if edit.get() {
                    ed.edit_text(index, false);
                }
            });
        });
        popover.popup();
    }

    /// Makes the annotation at `(x, y)` follow the pointer until a click.
    fn carry(&self, x: f64, y: f64) {
        let effect = self.with_point(x, y, |st, p| {
            let effect = st.it.press_move(&mut st.doc, p);
            st.carrying = effect != Effect::None;
            effect
        });
        self.apply(effect);
    }

    fn delete_selected(&self) {
        let deleted = {
            let st = &mut *self.state.borrow_mut();
            st.it.delete_selected(&mut st.doc)
        };
        if deleted {
            self.apply(Effect::Redraw);
        }
    }

    fn restyle_selected(&self, color: Option<Color>, width: Option<Width>) {
        if self.state.borrow_mut().doc.restyle_selected(color, width) {
            self.area.queue_draw();
        }
    }

    fn connect_keys(&self) {
        let keys = gtk::EventControllerKey::new();
        let ed = self.clone();
        keys.connect_key_pressed(move |_, key, _, mods| {
            ed.track_shift(key, true);
            ed.on_key(key, mods)
        });
        let ed = self.clone();
        keys.connect_key_released(move |_, key, _, _| ed.track_shift(key, false));
        self.add_controller(&self.window, keys);
    }

    fn add_controller(
        &self,
        widget: &impl IsA<gtk::Widget>,
        controller: impl IsA<gtk::EventController>,
    ) {
        let controller = controller.upcast();
        self.controllers
            .borrow_mut()
            .push((widget.clone().upcast(), controller.clone()));
        widget.add_controller(controller);
    }

    /// The handlers own the editor, which owns their widgets: without this, the
    /// screenshot would stay in memory for as long as the application runs.
    fn release(&self) {
        if let Ok(empty) = cairo::ImageSurface::create(cairo::Format::Rgb24, 1, 1) {
            self.state.borrow_mut().image = empty;
        }
        self.release_focus();
        for (widget, controller) in self.controllers.take() {
            widget.remove_controller(&controller);
        }
        self.tool_buttons.take();
        self.overlay
            .insert_action_group("annotation", None::<&gio::SimpleActionGroup>);
        for name in ["copy", "save", "save-as"] {
            self.window.remove_action(name);
        }
        if let Some(entry) = self.entry.take() {
            gtk::style_context_remove_provider_for_display(&self.area.display(), &entry.css);
        }
        self.area.unset_draw_func();
        if let Some(handler) = self.resize_handler.take() {
            self.area.disconnect(handler);
        }
        self.window.set_content(None::<&gtk::Widget>);
        for handler in self.window_handlers.take() {
            self.window.disconnect(handler);
        }
    }

    /// Shift changes what a press would do, even if the pointer is still.
    fn track_shift(&self, key: gdk::Key, held: bool) {
        if matches!(key, gdk::Key::Shift_L | gdk::Key::Shift_R) {
            self.state.borrow_mut().shift = held;
            self.update_cursor();
        }
    }

    fn on_key(&self, key: gdk::Key, mods: gdk::ModifierType) -> glib::Propagation {
        // Neither while typing nor behind a dialog.
        if self.state.borrow().editing.is_some() || self.window.visible_dialog().is_some() {
            return glib::Propagation::Proceed;
        }
        let ctrl = mods.contains(gdk::ModifierType::CONTROL_MASK);
        let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);
        let alt = mods.contains(gdk::ModifierType::ALT_MASK);
        match key {
            gdk::Key::Escape if self.state.borrow().carrying => {
                let effect = {
                    let st = &mut *self.state.borrow_mut();
                    st.carrying = false;
                    st.it.abort_move(&mut st.doc)
                };
                self.apply(effect);
            }
            gdk::Key::Escape => self.window.close(),
            gdk::Key::Delete | gdk::Key::KP_Delete => self.delete_selected(),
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
                let Some(b) = self.tool_button(|t| t.shortcut() == c) else {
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
        // Not "destroy", which waits for the references that this drops.
        let closed = self.window.connect_unrealize(move |_| {
            let ed = ed.clone();
            glib::idle_add_local_once(move || ed.release());
        });
        let ed = self.clone();
        let close = self.window.connect_close_request(move |_| {
            if ed.may_close.get() || ed.state.borrow().doc.is_empty() {
                return glib::Propagation::Proceed;
            }
            ed.confirm_close();
            glib::Propagation::Stop
        });
        self.window_handlers.borrow_mut().extend([closed, close]);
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
            self.apply(Effect::Redraw);
        }
    }

    fn redo(&self) {
        let redone = {
            let st = &mut *self.state.borrow_mut();
            st.it.redo(&mut st.doc)
        };
        if redone {
            self.apply(Effect::Redraw);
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
        // Not while it is being moved, which may still be aborted.
        if !st.carrying && st.doc.restyle_selected(color, width) {
            drop(st);
            self.area.queue_draw();
        }
    }

    fn tool_button(&self, wanted: impl Fn(Tool) -> bool) -> Option<gtk::ToggleButton> {
        let buttons = self.tool_buttons.borrow();
        let (_, b) = buttons.iter().find(|(t, _)| wanted(*t))?;
        Some(b.clone())
    }

    /// Shows the current tool in the toolbar, after a gesture changed it.
    fn sync_tool_button(&self) {
        let tool = self.state.borrow().it.tool;
        if let Some(b) = self.tool_button(|t| t == tool) {
            // Its handler also updates the cursor.
            b.set_active(true);
        }
    }

    /// Open hand where a press would take hold of an annotation, closed hand
    /// while it moves, cursor of the tool elsewhere.
    fn update_cursor(&self) {
        let pointer = self.state.borrow().pointer;
        let can_grab = pointer.is_some_and(|(x, y)| {
            self.with_point(x, y, |st, p| st.it.can_grab(&st.doc, p, st.shift))
        });
        let name = {
            let mut st = self.state.borrow_mut();
            let name = match st.it.tool {
                _ if st.carrying || st.it.is_moving() => "grabbing",
                _ if can_grab => "grab",
                Tool::Select => "default",
                Tool::Text => "text",
                _ => "crosshair",
            };
            if st.cursor == name {
                return;
            }
            st.cursor = name;
            name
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
        self.update_cursor();
        match effect {
            Effect::None => {}
            Effect::Redraw => self.area.queue_draw(),
            Effect::EditText { index, created } => {
                self.area.queue_draw();
                self.edit_text(index, created);
            }
        }
    }

    /// Opens text entry for annotation `index`, in place and with the look of
    /// the final text. `Enter` or a click elsewhere confirms, `Escape` restores
    /// the initial text.
    fn edit_text(&self, index: usize, created: bool) {
        // Only one text at a time.
        if self.state.borrow().editing.is_some() {
            return;
        }
        let (initial, mut at, centered, color, width, view) = {
            let st = self.state.borrow();
            let Some(a) = st.doc.annotations.get(index) else {
                return;
            };
            let (text, p, centered) = match &a.shape {
                Shape::Text { at, text } => (text.clone(), *at, false),
                Shape::Dimension { a, b, label } => (
                    label.clone(),
                    Point {
                        x: (a.x + b.x) / 2.0,
                        y: (a.y + b.y) / 2.0,
                    },
                    true,
                ),
                _ => return,
            };
            (text, p, centered, a.color, a.width, st.view)
        };
        self.state.borrow_mut().editing = Some(index);
        self.set_outputs_enabled(false);
        self.area.queue_draw();

        let font_px = width.font_px() * view.scale;
        let pad = text_pad(width) * view.scale;
        let css = gtk::CssProvider::new();
        css.load_from_string(&text_entry_css(color, font_px, pad));
        gtk::style_context_add_provider_for_display(
            &self.area.display(),
            &css,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );

        let entry = gtk::Text::builder()
            .text(initial.as_str())
            .propagate_text_width(true)
            .halign(gtk::Align::Start)
            .valign(gtk::Align::Start)
            .css_classes(["scrnsht-text"])
            .build();
        // A new text is centered on the height of the click.
        if created && !centered {
            let (_, h) = entry.create_pango_layout(Some("X")).pixel_size();
            at.y -= f64::from(h) / view.scale / 2.0;
            if let Shape::Text { at: a, .. } =
                &mut self.state.borrow_mut().doc.annotations[index].shape
            {
                *a = at;
            }
        }
        // By its corner for a text, by its center for a dimension label.
        let (x, y) = (at.x * view.scale + view.ox, at.y * view.scale + view.oy);
        let place = move |entry: &gtk::Text| {
            let (mut x, mut y) = (x - pad, y - pad);
            if centered {
                let (w, h) = entry.create_pango_layout(Some(&entry.text())).pixel_size();
                x -= f64::from(w) / 2.0;
                y -= f64::from(h) / 2.0;
            }
            entry.set_margin_start(x.round().max(0.0) as i32);
            entry.set_margin_top(y.round().max(0.0) as i32);
        };
        entry.connect_changed(place);

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let ed = self.clone();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                ed.finish_edit(false);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        entry.add_controller(keys);
        let ed = self.clone();
        entry.connect_activate(move |_| ed.finish_edit(true));
        let focus = gtk::EventControllerFocus::new();
        let ed = self.clone();
        focus.connect_leave(move |_| ed.finish_edit_later());
        entry.add_controller(focus);

        self.overlay.add_overlay(&entry);
        place(&entry);
        entry.grab_focus();
        self.entry.replace(Some(TextEntry {
            widget: entry,
            css,
            index,
            initial,
            created,
        }));
    }

    /// Takes the focus away without giving it to a button, which the next key
    /// would press.
    fn release_focus(&self) {
        gtk::prelude::GtkWindowExt::set_focus(&self.window, gtk::Widget::NONE);
    }

    /// Confirms the text once GTK is done with the current event: removing the
    /// field while its focus or its size changes would make GTK loop forever.
    fn finish_edit_later(&self) {
        let current = |ed: &Editor| ed.entry.borrow().as_ref().map(|e| e.widget.clone());
        let Some(widget) = current(self) else {
            return;
        };
        let ed = self.clone();
        glib::idle_add_local_once(move || {
            if current(&ed) == Some(widget) {
                ed.finish_edit(true);
            }
        });
    }

    /// Closes the entry field, keeping the typed text if `confirm`.
    fn finish_edit(&self, confirm: bool) {
        // Taken first: removing the field makes it lose the focus, which
        // leads back here.
        let Some(entry) = self.entry.take() else {
            return;
        };
        let text = if confirm {
            entry.widget.text().to_string()
        } else {
            entry.initial
        };
        {
            let mut st = self.state.borrow_mut();
            st.doc.finish_text(entry.index, text, entry.created);
            st.editing = None;
        }
        self.release_focus();
        self.overlay.remove_overlay(&entry.widget);
        gtk::style_context_remove_provider_for_display(&self.area.display(), &entry.css);
        self.set_outputs_enabled(true);
        self.area.queue_draw();
    }
}

fn annotation_menu(has_text: bool) -> gio::Menu {
    let choices = |action: &str, names: &[&'static str]| {
        let menu = gio::Menu::new();
        for (i, name) in names.iter().enumerate() {
            menu.append(Some(tr(name)), Some(&format!("annotation.{action}({i})")));
        }
        menu
    };
    let modify = gio::Menu::new();
    modify.append_section(
        Some(tr("Colour")),
        &choices("color", &COLORS.map(|(_, name)| name)),
    );
    modify.append_section(
        Some(tr("Stroke width")),
        &choices("width", &WIDTHS.map(|(_, name)| name)),
    );

    let main = gio::Menu::new();
    if has_text {
        main.append(Some(tr("Edit Text")), Some("annotation.edit"));
    }
    main.append(Some(tr("Move")), Some("annotation.move"));
    main.append_submenu(Some(tr("Modify")), &modify);
    let delete = gio::Menu::new();
    delete.append(Some(tr("Delete")), Some("annotation.delete"));
    let menu = gio::Menu::new();
    menu.append_section(None, &main);
    menu.append_section(None, &delete);
    menu
}

/// Gives the entry field the look that `render` gives to the final text.
fn text_entry_css(color: Color, font_px: f64, pad: f64) -> String {
    let rgba = |(r, g, b): (f64, f64, f64), a: f64| {
        format!(
            "rgba({:.0}, {:.0}, {:.0}, {a})",
            r * 255.0,
            g * 255.0,
            b * 255.0
        )
    };
    let fg = rgba(color.rgb(), 1.0);
    let (r, g, b, a) = backdrop(color);
    let bg = rgba((r, g, b), a);
    format!(
        "text.scrnsht-text {{
            font-family: Sans; font-size: {font_px:.2}px; font-weight: normal;
            color: {fg}; caret-color: {fg};
            background: {bg}; border-radius: {pad:.2}px;
            padding: {pad:.2}px; min-width: {pad:.2}px; min-height: 0;
        }}"
    )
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
