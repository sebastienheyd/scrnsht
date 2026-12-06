//! Location and writing of saved screenshots.

use std::path::{Path, PathBuf};

use gtk::glib;

/// Fixed folder for saved screenshots: `<pictures>/scrnsht`.
pub fn fixed_dir(pictures: &Path) -> PathBuf {
    pictures.join("scrnsht")
}

/// `YYYY-MM-DD_HH-MM-SS` timestamp used as the file name.
pub fn stamp(dt: &glib::DateTime) -> String {
    dt.format("%Y-%m-%d_%H-%M-%S")
        .map(|s| s.to_string())
        .unwrap_or_else(|_| "capture".into())
}

/// True if nothing, not even a broken symlink, has this name.
fn is_free(path: &Path) -> bool {
    path.symlink_metadata().is_err()
}

fn candidate(dir: &Path, stamp: &str, n: u32) -> PathBuf {
    match n {
        1 => dir.join(format!("{stamp}.png")),
        n => dir.join(format!("{stamp}_{n}.png")),
    }
}

/// Appends `.png` if the chosen name doesn't already have that extension.
pub fn with_png_extension(path: &Path) -> PathBuf {
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("png"))
    {
        return path.to_path_buf();
    }
    let mut name = path.as_os_str().to_owned();
    name.push(".png");
    PathBuf::from(name)
}

/// Writes the PNG to `path`. Without `overwrite`, fails with `AlreadyExists` if
/// the name is taken, even by a broken symlink. A partially written file is
/// removed.
pub fn write_png(path: &Path, png: &[u8], overwrite: bool) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true);
    if overwrite {
        options.create(true).truncate(true);
    } else {
        options.create_new(true);
    }
    let mut file = options.open(path)?;
    file.write_all(png).inspect_err(|_| {
        let _ = std::fs::remove_file(path);
    })
}

/// Creates the folder if needed and writes the PNG without ever overwriting a
/// file. A partially written file is removed.
pub fn save_png(dir: &Path, stamp: &str, png: &[u8]) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    for n in 1.. {
        let path = candidate(dir, stamp, n);
        if !is_free(&path) {
            continue;
        }
        // If another save took the name in the meantime, move on to the next
        // one instead of overwriting it.
        match write_png(&path, png, false) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    unreachable!("infinite range")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Temporary folder with a unique name, removed at the end of the test.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "scrnsht-test-{name}-{}-{}",
                std::process::id(),
                glib::monotonic_time()
            ));
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn stamp_format() {
        let dt = glib::DateTime::from_local(2026, 12, 5, 17, 32, 27.0).unwrap();
        assert_eq!(stamp(&dt), "2026-12-05_17-32-27");
    }

    #[test]
    fn save_path_avoids_collision() {
        let tmp = TempDir::new("collision");
        let first = save_png(&tmp.0, "2026-12-05_17-32-27", b"a").unwrap();
        let second = save_png(&tmp.0, "2026-12-05_17-32-27", b"b").unwrap();
        assert_eq!(first, tmp.0.join("2026-12-05_17-32-27.png"));
        assert_eq!(second, tmp.0.join("2026-12-05_17-32-27_2.png"));
        assert_eq!(std::fs::read(&first).unwrap(), b"a");
        assert_eq!(std::fs::read(&second).unwrap(), b"b");
    }

    #[test]
    fn save_creates_missing_dir() {
        let tmp = TempDir::new("missing");
        let dir = fixed_dir(&tmp.0);
        assert_eq!(dir, tmp.0.join("scrnsht"));
        assert!(!dir.exists());
        let path = save_png(&dir, "s", b"png").unwrap();
        assert!(path.is_file());
    }

    #[test]
    fn save_skips_broken_symlink() {
        let tmp = TempDir::new("symlink");
        std::fs::create_dir_all(&tmp.0).unwrap();
        std::os::unix::fs::symlink(tmp.0.join("absent"), tmp.0.join("s.png")).unwrap();
        let path = save_png(&tmp.0, "s", b"png").unwrap();
        assert_eq!(path, tmp.0.join("s_2.png"));
    }

    #[test]
    fn png_extension_is_enforced() {
        assert_eq!(
            with_png_extension(Path::new("/d/a")),
            PathBuf::from("/d/a.png")
        );
        assert_eq!(
            with_png_extension(Path::new("/d/a.PNG")),
            PathBuf::from("/d/a.PNG")
        );
        assert_eq!(
            with_png_extension(Path::new("/d/a.txt")),
            PathBuf::from("/d/a.txt.png")
        );
    }

    #[test]
    fn write_new_refuses_existing_and_broken_symlink() {
        let tmp = TempDir::new("write_new");
        std::fs::create_dir_all(&tmp.0).unwrap();
        let target = tmp.0.join("target");
        let link = tmp.0.join("link.png");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let err = write_png(&link, b"png", false).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
        assert!(!target.exists());

        let plain = tmp.0.join("a.png");
        write_png(&plain, b"one", false).unwrap();
        assert!(write_png(&plain, b"two", false).is_err());
        write_png(&plain, b"two", true).unwrap();
        assert_eq!(std::fs::read(&plain).unwrap(), b"two");
    }
}
