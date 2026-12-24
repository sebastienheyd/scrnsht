//! Waits for the screenshots taken with GNOME's own tool.
//!
//! GNOME disables the video button of its tool when an application opens it.
//! Watching the folder where it saves its screenshots leaves the tool, and its
//! shortcuts, entirely to GNOME.

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gtk::gio;
use gtk::gio::prelude::*;
use gtk::glib;

/// Translation domain of GNOME Shell, which names the folder and the files.
const SHELL_DOMAIN: Option<&str> = Some("gnome-shell");

/// Watches the folder as long as it is alive.
pub struct Watcher {
    dir: PathBuf,
    names: Vec<Name>,
    /// Files created but maybe not entirely written yet.
    pending: RefCell<HashSet<PathBuf>>,
    monitor: RefCell<Option<gio::FileMonitor>>,
    on_screenshot: Box<dyn Fn(PathBuf)>,
}

impl Watcher {
    /// Calls `on_screenshot` with each new screenshot.
    pub fn start(on_screenshot: impl Fn(PathBuf) + 'static) -> Result<Rc<Self>, String> {
        let watcher = Rc::new(Self {
            dir: glib::user_special_dir(glib::UserDirectory::Pictures)
                .unwrap_or_else(glib::home_dir)
                .join(glib::dgettext(SHELL_DOMAIN, "Screenshots").as_str()),
            // The capital letter depends on the version of GNOME.
            names: ["Screenshot From %s", "Screenshot from %s"]
                .iter()
                .filter_map(|name| Name::parse(&glib::dgettext(SHELL_DOMAIN, name)))
                .collect(),
            pending: RefCell::default(),
            monitor: RefCell::default(),
            on_screenshot: Box::new(on_screenshot),
        });
        watcher.monitor()?;
        Ok(watcher)
    }

    fn monitor(self: &Rc<Self>) -> Result<(), String> {
        let context = |e: &dyn std::fmt::Display| format!("{}: {e}", self.dir.display());
        std::fs::create_dir_all(&self.dir).map_err(|e| context(&e))?;
        let monitor = gio::File::for_path(&self.dir)
            .monitor_directory(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
            .map_err(|e| context(&e))?;
        let watcher = Rc::downgrade(self);
        monitor.connect_changed(move |_, file, _, event| {
            if let (Some(watcher), Some(path)) = (watcher.upgrade(), file.path()) {
                watcher.changed(path, event);
            }
        });
        self.monitor.replace(Some(monitor));
        Ok(())
    }

    fn changed(self: &Rc<Self>, path: PathBuf, event: gio::FileMonitorEvent) {
        match event {
            gio::FileMonitorEvent::Created if is_screenshot(&path, &self.names) => {
                self.pending.borrow_mut().insert(path);
            }
            gio::FileMonitorEvent::ChangesDoneHint => {
                let new = self.pending.borrow_mut().remove(&path);
                if new {
                    (self.on_screenshot)(path);
                }
            }
            // GIO only notices a new folder after a few seconds, which would
            // miss the next screenshot.
            gio::FileMonitorEvent::Deleted if path == self.dir => {
                let watcher = self.clone();
                glib::idle_add_local_once(move || {
                    if let Err(e) = watcher.monitor() {
                        glib::g_critical!("scrnsht", "cannot watch the screenshots: {e}");
                    }
                });
            }
            _ => {}
        }
    }
}

/// File name template of GNOME, around the date.
struct Name {
    before: String,
    after: String,
}

impl Name {
    fn parse(template: &str) -> Option<Self> {
        let (before, after) = template.split_once("%s")?;
        Some(Self {
            before: before.into(),
            after: after.into(),
        })
    }

    /// GNOME adds `-1`, `-2`… to a name that is already taken.
    fn matches(&self, stem: &str) -> bool {
        let Some(rest) = stem.strip_prefix(self.before.as_str()) else {
            return false;
        };
        let Some((date, rest)) = rest.split_at_checked(DATE.len()) else {
            return false;
        };
        let is_date = date.chars().zip(DATE.chars()).all(|(c, d)| match d {
            '0' => c.is_ascii_digit(),
            _ => c == d,
        });
        is_date
            && rest
                .strip_prefix(self.after.as_str())
                .is_some_and(|n| n.is_empty() || n.starts_with('-'))
    }
}

/// Shape of the date in the file names of GNOME.
const DATE: &str = "0000-00-00 00-00-00";

fn is_screenshot(path: &Path, names: &[Name]) -> bool {
    path.extension().is_some_and(|e| e == "png")
        && path.file_stem().is_some_and(|stem| {
            let stem = stem.to_string_lossy();
            names.iter().any(|n| n.matches(&stem))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_gnome_screenshots_are_recognised() {
        let names =
            ["Capture d’écran du %s", "Screenshot from %s"].map(|n| Name::parse(n).unwrap());
        for (name, expected) in [
            ("Capture d’écran du 2026-12-24 09-20-50.png", true),
            ("Capture d’écran du 2026-12-24 09-20-50-1.png", true),
            ("Screenshot from 2026-12-24 09-20-50.png", true),
            ("Capture d’écran du 2026-12-24 09-20-50.jpg", false),
            ("2026-12-24_09-20-50.png", false),
            ("Screenshot from the web.png", false),
            ("photo.png", false),
        ] {
            assert_eq!(is_screenshot(Path::new(name), &names), expected, "{name}");
        }
    }

    #[test]
    fn the_date_can_come_first_in_a_translation() {
        let names = [Name::parse("%s kuvakaappaus").unwrap()];
        for (name, expected) in [
            ("2026-12-24 09-20-50 kuvakaappaus.png", true),
            ("2026-12-24 09-20-50 kuvakaappaus-2.png", true),
            ("2026-12-24 09-20-50.png", false),
            ("photo.png", false),
        ] {
            assert_eq!(is_screenshot(Path::new(name), &names), expected, "{name}");
        }
        assert!(Name::parse("no date").is_none());
    }
}
