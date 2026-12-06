#!/usr/bin/env bash
# Installs scrnsht for the current user and binds it to the Print key.
#
#   From a source checkout:  ./install.sh            (builds with cargo)
#   Without one:             curl -fsSL https://raw.githubusercontent.com/sebastienheyd/scrnsht/main/install.sh | bash
#                            (downloads the latest release binary)
#   Uninstall:               ./install.sh --uninstall
#                            curl -fsSL … | bash -s -- --uninstall
#
# Both directions are idempotent.
set -euo pipefail

REPO=sebastienheyd/scrnsht
ASSET=scrnsht-x86_64-linux
BIN="$HOME/.local/bin/scrnsht"
APPS="$HOME/.local/share/applications"
DESKTOP="$APPS/io.scrnsht.Scrnsht.desktop"
MEDIA_KEYS=org.gnome.settings-daemon.plugins.media-keys
KB_PATH=/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/scrnsht/
KB_SCHEMA="$MEDIA_KEYS.custom-keybinding:$KB_PATH"

# Directory of this script when it is run from a source checkout, empty when
# it is piped from curl.
source_dir() {
    local script="${BASH_SOURCE[0]:-}"
    [ -n "$script" ] && [ -f "$script" ] || return 0
    local dir
    dir=$(cd "$(dirname "$(readlink -f "$script")")" && pwd)
    if [ -f "$dir/Cargo.toml" ]; then
        echo "$dir"
    fi
}

# Adds (add) or removes (remove) our entry in the custom keybinding list,
# leaving the other entries untouched.
edit_keybinding_list() {
    local current new
    current=$(gsettings get "$MEDIA_KEYS" custom-keybindings)
    new=$(python3 -c '
import ast, sys
action, path, raw = sys.argv[1:4]
items = ast.literal_eval(raw.removeprefix("@as "))
items = [i for i in items if i != path]
if action == "add":
    items.append(path)
print(items)
' "$1" "$KB_PATH" "$current")
    gsettings set "$MEDIA_KEYS" custom-keybindings "$new"
}

check_runtime_libs() {
    # Read once: piping into `grep -q` can fail with SIGPIPE under pipefail.
    local libs missing=()
    libs=$(ldconfig -p)
    for lib in libgtk-4.so.1 libadwaita-1.so.0; do
        [[ $libs == *"$lib"* ]] || missing+=("$lib")
    done
    if [ ${#missing[@]} -gt 0 ]; then
        echo "Missing libraries: ${missing[*]}" >&2
        echo "Install them with: sudo apt install libgtk-4-1 libadwaita-1-0" >&2
        exit 1
    fi
}

build_from_source() {
    local dir=$1
    if ! command -v cargo >/dev/null && [ -f "$HOME/.cargo/env" ]; then
        # shellcheck source=/dev/null
        source "$HOME/.cargo/env"
    fi
    (cd "$dir" && cargo build --release)
    install -Dm755 "$dir/target/release/scrnsht" "$BIN"
}

download_release() {
    if [ "$(uname -m)" != x86_64 ]; then
        echo "Prebuilt binaries are x86_64 only; build from source instead." >&2
        exit 1
    fi
    local tmp
    tmp=$(mktemp)
    # Expanded now: the local variable no longer exists when the trap fires.
    # shellcheck disable=SC2064
    trap "rm -f '$tmp'" EXIT
    curl -fsSL "https://github.com/$REPO/releases/latest/download/$ASSET" -o "$tmp"
    install -Dm755 "$tmp" "$BIN"
}

write_desktop_entry() {
    mkdir -p "$APPS"
    cat >"$DESKTOP" <<EOF
[Desktop Entry]
Type=Application
Name=scrnsht
Comment=Take and annotate screenshots
Comment[fr]=Capture d'écran et annotation
Exec=$BIN
Icon=applets-screenshooter
Categories=Utility;Graphics;
StartupNotify=false
EOF
    update-desktop-database "$APPS" 2>/dev/null || true
}

do_install() {
    check_runtime_libs
    local dir
    dir=$(source_dir)
    if [ -n "$dir" ]; then
        build_from_source "$dir"
    else
        download_release
    fi
    write_desktop_entry

    # Free the key from GNOME's own screenshot UI first.
    gsettings set org.gnome.shell.keybindings show-screenshot-ui "[]"
    gsettings set "$KB_SCHEMA" name "scrnsht"
    gsettings set "$KB_SCHEMA" command "$BIN"
    gsettings set "$KB_SCHEMA" binding "Print"
    edit_keybinding_list add

    echo "scrnsht installed in $BIN and bound to the Print key."
    if pgrep -x scrnsht >/dev/null; then
        echo "A running instance still holds the clipboard; the new version takes over once it exits."
    fi
}

do_uninstall() {
    edit_keybinding_list remove
    dconf reset -f "$KB_PATH"
    gsettings reset org.gnome.shell.keybindings show-screenshot-ui
    rm -f "$BIN" "$DESKTOP"
    update-desktop-database "$APPS" 2>/dev/null || true

    echo "scrnsht uninstalled; the Print key is back to GNOME."
}

main() {
    case "${1:-}" in
        "") do_install ;;
        --uninstall) do_uninstall ;;
        *)
            echo "usage: install.sh [--uninstall]" >&2
            exit 2
            ;;
    esac
}

# Everything above only defines functions: a truncated download runs nothing.
main "$@"
