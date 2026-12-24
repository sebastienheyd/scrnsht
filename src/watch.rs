//! Waits for the screenshots taken with GNOME's own tool.
//!
//! GNOME disables the video button of its tool when an application opens it.
//! Watching the folder where it saves its screenshots leaves the tool, and its
//! shortcuts, entirely to GNOME.

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

use gtk::gio;
use gtk::gio::prelude::*;
use gtk::glib;

/// Translation domain of GNOME Shell, which names the folder and the files.
const SHELL_DOMAIN: Option<&str> = Some("gnome-shell");

/// Calls `on_screenshot` with each new screenshot, as long as the returned
/// monitor is alive.
pub fn watch(on_screenshot: impl Fn(PathBuf) + 'static) -> Result<gio::FileMonitor, String> {
    let dir = glib::user_special_dir(glib::UserDirectory::Pictures)
        .unwrap_or_else(glib::home_dir)
        .join(glib::dgettext(SHELL_DOMAIN, "Screenshots").as_str());
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let monitor = gio::File::for_path(&dir)
        .monitor_directory(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
        .map_err(|e| format!("{}: {e}", dir.display()))?;

    // The capital letter depends on the version of GNOME.
    let prefixes: Vec<String> = ["Screenshot From %s", "Screenshot from %s"]
        .iter()
        .map(|name| prefix(&glib::dgettext(SHELL_DOMAIN, name)))
        .collect();
    // Created but maybe not entirely written yet.
    let pending = RefCell::new(HashSet::new());
    monitor.connect_changed(move |_, file, _, event| {
        let Some(path) = file.path() else {
            return;
        };
        match event {
            gio::FileMonitorEvent::Created if is_screenshot(&path, &prefixes) => {
                pending.borrow_mut().insert(path);
            }
            gio::FileMonitorEvent::ChangesDoneHint => {
                let new = pending.borrow_mut().remove(&path);
                if new {
                    on_screenshot(path);
                }
            }
            _ => {}
        }
    });
    Ok(monitor)
}

/// Part of a file name template before the date.
fn prefix(template: &str) -> String {
    template.split("%s").next().unwrap_or_default().to_string()
}

fn is_screenshot(path: &Path, prefixes: &[String]) -> bool {
    path.extension().is_some_and(|e| e == "png")
        && path.file_name().is_some_and(|name| {
            let name = name.to_string_lossy();
            prefixes.iter().any(|p| name.starts_with(p.as_str()))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_gnome_screenshots_are_recognised() {
        let prefixes = [
            prefix("Capture d’écran du %s"),
            prefix("Screenshot from %s"),
        ];
        for (name, expected) in [
            ("Capture d’écran du 2026-12-24 09-20-50.png", true),
            ("Capture d’écran du 2026-12-24 09-20-50-1.png", true),
            ("Screenshot from 2026-12-24 09-20-50.png", true),
            ("Capture d’écran du 2026-12-24 09-20-50.jpg", false),
            ("2026-12-24_09-20-50.png", false),
            ("photo.png", false),
        ] {
            assert_eq!(
                is_screenshot(Path::new(name), &prefixes),
                expected,
                "{name}"
            );
        }
    }
}
