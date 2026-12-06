# scrnsht

Screenshot and annotation tool for GNOME on Wayland, written in Rust with GTK 4 and libadwaita.

Press `Print`: GNOME's own capture UI opens (area, window or screen, with or without the pointer). The captured image then opens in an editor where you draw lines, arrows, dimensions, shapes, text and highlights, before copying or saving the result.

It was built to point at details in images, for example a dimension such as "12 → 15 mm" on a 3D preview, and hand the annotated image over to someone else or to an AI assistant.

The interface is in English, or in French when the system language is French.

## Install

Requirements: GNOME on Wayland, GTK ≥ 4.14 and libadwaita ≥ 1.5 (Ubuntu 24.04 or later, x86_64).

```bash
curl -fsSL https://raw.githubusercontent.com/sebastienheyd/scrnsht/main/install.sh | bash
```

The script:

1. downloads the latest release binary to `~/.local/bin/scrnsht`;
2. creates `~/.local/share/applications/io.scrnsht.Scrnsht.desktop`, which identifies the application to GNOME;
3. adds a GNOME custom shortcut `scrnsht` on `Print`, keeping your other custom shortcuts;
4. clears `org.gnome.shell.keybindings show-screenshot-ui`, which held the key.

Run it again to update.

### Uninstall

```bash
curl -fsSL https://raw.githubusercontent.com/sebastienheyd/scrnsht/main/install.sh | bash -s -- --uninstall
```

The shortcut is removed, `show-screenshot-ui` gets its default value back (`Print` opens GNOME's tool again), and the binary and the `.desktop` file are deleted.

### If `Print` does nothing

If the configuration is right but the key does nothing, `gsd-media-keys` probably still holds an old grab on it. Log out and back in.

## Usage

1. Press `Print`, then pick the area in GNOME's UI. Cancelling opens nothing.
2. Annotate the screenshot in the editor.
3. Pick an output. The window then closes.

### Tools

| Tool | Key | Gesture |
|------|-----|---------|
| Select | `V` | Click an annotation, then drag to move it. Drag an end or a corner to reshape it. |
| Line | `L` | Drag from one point to the other. |
| Arrow | `F` | Drag. The head is at the end point. |
| Dimension | `C` | Drag from one end to the other, then type the label ("15 mm", "12 → 15 mm"). |
| Rectangle | `R` | Drag. Outline only. |
| Ellipse | `E` | Drag. Outline only. |
| Pen | `P` | Drag. The stroke is smoothed. |
| Text | `T` | Click, then type. Always drawn on a contrasting background. |
| Highlighter | `S` | Drag a semi-transparent rectangle. |

- `Shift` while drawing, or while dragging an end of a line, arrow or dimension, snaps the angle to 15° steps. With rectangles, ellipses and highlights it gives squares and circles.
- Double-clicking a text or a dimension edits its text, whatever the active tool. While typing, `Enter` confirms and `Escape` cancels.
- Colours: red (default), yellow, green, blue, white, black. Three stroke widths (thin by default); the text size follows the width.
- Changing the colour or the width also applies to the selected annotation.

### Keyboard shortcuts

| Key | Action |
|-----|--------|
| `Ctrl+C` | Copy the annotated image, then close. |
| `Ctrl+S` | Save to the fixed folder, then close. |
| `Ctrl+Shift+S` | Save as…. |
| `Ctrl+Z`, `Ctrl+Shift+Z` | Undo, redo. |
| `Delete` | Delete the selected annotation. |
| `Escape` | Close. If there are annotations, asks for confirmation. |

### Outputs

| Output | Effect |
|--------|--------|
| **Save** | Writes `~/Pictures/scrnsht/YYYY-MM-DD_HH-MM-SS.png` (XDG pictures folder, created when needed). A notification shows the path. Two saves within the same second give `…_2.png`. |
| **Copy** | Puts the PNG on the clipboard. On Wayland, the content disappears with the process, so scrnsht stays alive without a window until something else is copied. |
| **Save As…** | Opens the file dialog on `~/Pictures/scrnsht/`. Cancelling keeps the editor open. |

The export always uses the original resolution of the screenshot, even when the editor shows it scaled down.

## Build from source

Install Rust with [rustup](https://rustup.rs), then the development libraries:

```bash
sudo apt install build-essential pkg-config libgtk-4-dev libadwaita-1-dev
```

From a clone, `./install.sh` builds in release mode and installs the result the same way as above. `./install.sh --uninstall` removes it.

## Development

```bash
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
cargo run
```

| Module | Role |
|--------|------|
| `src/capture.rs` | Screenshot portal call over D-Bus, removal of the copy GNOME saves. |
| `src/model/` | Annotations, geometry, history, tool gestures. No GTK or Cairo, unit tested. |
| `src/render.rs` | Cairo rendering, shared by the display and the PNG export. |
| `src/output.rs` | Fixed folder, timestamped name, writing without overwriting. |
| `src/i18n.rs` | User interface strings and their built-in French translation. |
| `src/ui/` | Editor window (GTK 4 and libadwaita). |

Releases are built by GitHub Actions when a `vX.Y.Z` tag matching the version in `Cargo.toml` is pushed.

## Technical notes

- **Capturing the screen on Wayland**: an application cannot read the screen directly. It goes through the `org.freedesktop.portal.Screenshot` portal (`xdg-desktop-portal`, implemented by `xdg-desktop-portal-gnome`).
- **Interactive mode**: scrnsht calls the portal with `interactive: true`. The portal then shows GNOME's own capture UI, with the area, window or screen choice and the "Show pointer" option. In this mode no prior permission is needed, and the call also works from a keyboard shortcut, without scrnsht being in the foreground.
- **GNOME's copy**: the portal returns the `uri` of a PNG that GNOME saved itself in the screenshots folder (for example `~/Pictures/Screenshots/`). scrnsht loads the image, then deletes that file and its recent-files entry, but only if it is a PNG stored directly in a subfolder of the pictures folder.
- **`Response` signal subscription**: it must be set up before the call, with a D-Bus match rule (`DBusSignalFlags::NONE`). Without it, the signal never arrives.

## License

[MIT](LICENSE)
