//! Interactive screenshot via the `org.freedesktop.portal.Screenshot` portal.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use gtk::gio;
use gtk::gio::prelude::*;
use gtk::glib;
use gtk::prelude::RecentManagerExt;

use crate::i18n::{tr, trf};

const PORTAL_BUS: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";

/// Outcome of a screenshot that did not fail.
#[derive(Debug, PartialEq)]
pub enum CaptureOutcome {
    /// The portal wrote the screenshot to this file.
    Image(PathBuf),
    /// The user cancelled the screenshot.
    Cancelled,
}

/// Screenshot failure.
#[derive(Debug, PartialEq)]
pub enum CaptureError {
    /// The portal is unreachable or refused the call.
    Portal(String),
    /// The portal replied with an unknown code.
    Failed,
    /// Successful reply but without a usable `uri`.
    NoUri,
}

impl std::fmt::Display for CaptureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CaptureError::Portal(msg) => {
                f.write_str(&trf("screenshot portal unreachable: {}", &[msg]))
            }
            CaptureError::Failed => f.write_str(tr("the screenshot portal reported an error")),
            CaptureError::NoUri => f.write_str(tr("the portal returned no image")),
        }
    }
}

/// Opens GNOME's screenshot UI via the portal and waits for the image.
pub async fn capture_interactive() -> Result<CaptureOutcome, CaptureError> {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let portal_err = |e: glib::Error| CaptureError::Portal(e.message().to_string());

    let conn = gio::bus_get_future(gio::BusType::Session)
        .await
        .map_err(portal_err)?;
    let unique = conn
        .unique_name()
        .ok_or_else(|| CaptureError::Portal("D-Bus connection without a unique name".into()))?;
    let token = format!(
        "scrnsht_{}_{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    );
    let handle = format!(
        "{PORTAL_PATH}/request/{}/{token}",
        unique.trim_start_matches(':').replace('.', "_")
    );

    // The subscription must precede the call and install a match rule
    // (DBusSignalFlags::NONE): without it, the signal never arrives.
    let (tx, rx) = futures_channel::oneshot::channel::<(u32, HashMap<String, glib::Variant>)>();
    let tx = RefCell::new(Some(tx));
    let _subscription = conn.subscribe_to_signal(
        Some(PORTAL_BUS),
        Some("org.freedesktop.portal.Request"),
        Some("Response"),
        Some(&handle),
        None,
        gio::DBusSignalFlags::NONE,
        move |signal| {
            if let Some(reply) = signal.parameters.get()
                && let Some(tx) = tx.borrow_mut().take()
            {
                let _ = tx.send(reply);
            }
        },
    );

    let mut options: HashMap<String, glib::Variant> = HashMap::new();
    options.insert("interactive".into(), true.to_variant());
    options.insert("handle_token".into(), token.to_variant());
    conn.call_future(
        Some(PORTAL_BUS),
        PORTAL_PATH,
        "org.freedesktop.portal.Screenshot",
        "Screenshot",
        Some(&("", options).to_variant()),
        Some(glib::VariantTy::new("(o)").unwrap()),
        gio::DBusCallFlags::NONE,
        -1,
    )
    .await
    .map_err(portal_err)?;

    let (code, results) = rx
        .await
        .map_err(|_| CaptureError::Portal("portal reply lost".into()))?;
    interpret_response(code, &results)
}

/// Translates the portal's `Response` signal into a capture outcome.
fn interpret_response(
    code: u32,
    results: &HashMap<String, glib::Variant>,
) -> Result<CaptureOutcome, CaptureError> {
    match code {
        0 => {
            let uri = results
                .get("uri")
                .and_then(|v| v.get::<String>())
                .ok_or(CaptureError::NoUri)?;
            uri_to_path(&uri)
                .map(CaptureOutcome::Image)
                .ok_or(CaptureError::NoUri)
        }
        1 => Ok(CaptureOutcome::Cancelled),
        // GNOME also replies 2 ("other") when the user closes its UI without
        // taking a screenshot. Nothing in the reply tells that apart from a
        // real failure, so leave a trace in the log rather than notify.
        2 => {
            glib::g_message!("scrnsht", "the portal ended without a screenshot (code 2)");
            Ok(CaptureOutcome::Cancelled)
        }
        _ => Err(CaptureError::Failed),
    }
}

/// Converts a (percent-encoded) `file://` URI to a local path.
pub fn uri_to_path(uri: &str) -> Option<PathBuf> {
    let file = gio::File::for_uri(uri);
    if !file.has_uri_scheme("file") {
        return None;
    }
    file.path()
}

/// True if `path` is a PNG stored directly in a subfolder of the pictures
/// directory: that is where GNOME saves its screenshots.
pub fn is_gnome_screenshot(path: &Path, pictures_dir: &Path) -> bool {
    let in_subdir = path.parent().and_then(Path::parent) == Some(pictures_dir);
    // scrnsht's own save folder is never GNOME's.
    let ours = path.parent() == Some(pictures_dir.join("scrnsht").as_path());
    let is_png = path.extension().is_some_and(|e| e == "png");
    in_subdir && !ours && is_png
}

/// Deletes the copy GNOME saved, if it is in the expected place, along with
/// the entry GNOME added to the recent files.
pub fn discard_gnome_copy(path: &Path) {
    let Some(pictures) = glib::user_special_dir(glib::UserDirectory::Pictures) else {
        return;
    };
    if !is_gnome_screenshot(path, &pictures) {
        return;
    }
    if let Err(e) = std::fs::remove_file(path) {
        glib::g_warning!(
            "scrnsht",
            "GNOME copy not deleted ({}): {e}",
            path.display()
        );
        return;
    }
    forget_recent(gio::File::for_path(path).uri().to_string());
}

/// Removes `uri` from the recent files. GNOME may write its entry a little
/// after the portal reply, and an already running process keeps the list in
/// memory: if the entry isn't there yet, watch for it for a few seconds.
fn forget_recent(uri: String) {
    let manager = gtk::RecentManager::default();
    if manager.remove_item(&uri).is_ok() {
        return;
    }
    let hold = gio::Application::default().map(|app| app.hold());
    let handler = manager.connect_changed(move |m| {
        if m.has_item(&uri) {
            let _ = m.remove_item(&uri);
        }
    });
    glib::timeout_add_seconds_local_once(5, move || {
        manager.disconnect(handler);
        drop(hold);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_gnome_ui_without_capture_is_a_cancellation() {
        let none = HashMap::new();
        for code in [1, 2] {
            assert_eq!(
                interpret_response(code, &none),
                Ok(CaptureOutcome::Cancelled)
            );
        }
    }

    #[test]
    fn unexpected_portal_replies_are_errors() {
        let none = HashMap::new();
        assert_eq!(interpret_response(0, &none), Err(CaptureError::NoUri));
        assert_eq!(interpret_response(3, &none), Err(CaptureError::Failed));
    }

    #[test]
    fn uri_to_path_decodes_real_portal_uri() {
        let uri = "file:///home/u/Images/Captures%20d%E2%80%99%C3%A9cran/Capture%20d%E2%80%99%C3%A9cran%20du%202026-12-05%2017-32-27.png";
        assert_eq!(
            uri_to_path(uri).unwrap(),
            PathBuf::from(
                "/home/u/Images/Captures d\u{2019}écran/Capture d\u{2019}écran du 2026-12-05 17-32-27.png"
            )
        );
    }

    #[test]
    fn uri_to_path_rejects_non_file_uri() {
        assert_eq!(uri_to_path("https://example.org/a.png"), None);
    }

    #[test]
    fn gnome_screenshot_only_in_direct_subdir_of_pictures() {
        let pics = Path::new("/home/u/Images");
        assert!(is_gnome_screenshot(
            Path::new("/home/u/Images/Captures d\u{2019}écran/a.png"),
            pics
        ));
        assert!(!is_gnome_screenshot(
            Path::new("/home/u/Images/a.png"),
            pics
        ));
        assert!(!is_gnome_screenshot(
            Path::new("/home/u/Images/x/y/a.png"),
            pics
        ));
        assert!(!is_gnome_screenshot(Path::new("/tmp/Captures/a.png"), pics));
        assert!(!is_gnome_screenshot(
            Path::new("/home/u/Images/Captures/a.jpg"),
            pics
        ));
    }

    #[test]
    fn gnome_screenshot_excludes_scrnsht_dir() {
        let pics = Path::new("/home/u/Images");
        assert!(!is_gnome_screenshot(
            Path::new("/home/u/Images/scrnsht/a.png"),
            pics
        ));
    }
}
