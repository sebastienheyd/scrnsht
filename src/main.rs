mod capture;
mod i18n;
mod model;
mod output;
mod render;
mod ui;
mod watch;

use std::cell::RefCell;
use std::path::Path;

use adw::prelude::*;
use gtk::{gio, glib};

use capture::CaptureOutcome;

const APP_ID: &str = "io.scrnsht.Scrnsht";

fn main() -> glib::ExitCode {
    ui::register_resources();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let watching = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => false,
        ["--watch"] => true,
        _ => {
            eprintln!("usage: scrnsht [--watch]");
            return glib::ExitCode::from(2);
        }
    };
    let app = adw::Application::builder()
        .application_id(APP_ID)
        // A service starts without an activation.
        .flags(if watching {
            gio::ApplicationFlags::IS_SERVICE
        } else {
            gio::ApplicationFlags::empty()
        })
        .build();
    if watching {
        // Kept until the application exits.
        let watch = RefCell::new(None);
        app.connect_startup(move |app| {
            let editor_app = app.clone();
            match watch::Watcher::start(move |path| {
                open_screenshot(&editor_app, &path);
            }) {
                Ok(watcher) => {
                    watch.replace(Some((watcher, app.hold())));
                }
                Err(e) => {
                    glib::g_critical!("scrnsht", "cannot watch the screenshots: {e}");
                    std::process::exit(1);
                }
            }
        });
    }
    // Every activation, including one from a second invocation relayed to
    // the already running instance, starts a new capture.
    app.connect_activate(move |app| start_capture(app, watching));
    app.run_with_args(&std::env::args().take(1).collect::<Vec<_>>())
}

/// Opens the editor on a screenshot file. Returns whether it could be read.
fn open_screenshot(app: &adw::Application, path: &Path) -> bool {
    match render::load_png(path) {
        Ok(image) => {
            ui::editor::open_editor(app, image);
            true
        }
        Err(e) => {
            notify_failure(app, &e);
            false
        }
    }
}

fn start_capture(app: &adw::Application, watching: bool) {
    // Without a window, the application would quit during the capture.
    let guard = app.hold();
    let app = app.clone();
    glib::spawn_future_local(async move {
        let _guard = guard;
        match capture::capture_interactive().await {
            // The watcher sees this file too.
            Ok(CaptureOutcome::Image(_)) if watching => {}
            Ok(CaptureOutcome::Image(path)) => {
                if open_screenshot(&app, &path) {
                    capture::discard_gnome_copy(&path);
                }
            }
            Ok(CaptureOutcome::Cancelled) => {}
            Err(e) => notify_failure(&app, &e.to_string()),
        }
    });
}

fn notify_failure(app: &adw::Application, message: &str) {
    let n = gio::Notification::new(i18n::tr("Screenshot failed"));
    n.set_body(Some(message));
    app.send_notification(None, &n);
}
