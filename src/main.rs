mod capture;
mod i18n;
mod model;
mod output;
mod render;
mod ui;

use adw::prelude::*;
use gtk::{gio, glib};

use capture::CaptureOutcome;

const APP_ID: &str = "io.scrnsht.Scrnsht";

fn main() -> glib::ExitCode {
    ui::register_resources();
    let app = adw::Application::builder().application_id(APP_ID).build();
    // Every activation, including one from a second invocation relayed to
    // the already running instance, starts a new capture.
    app.connect_activate(start_capture);
    app.run()
}

fn start_capture(app: &adw::Application) {
    // Without a window, the application would quit during the capture.
    let guard = app.hold();
    let app = app.clone();
    glib::spawn_future_local(async move {
        let _guard = guard;
        match capture::capture_interactive().await {
            Ok(CaptureOutcome::Image(path)) => match render::load_png(&path) {
                Ok(image) => {
                    capture::discard_gnome_copy(&path);
                    ui::editor::open_editor(&app, image);
                }
                Err(e) => notify_failure(&app, &e),
            },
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
