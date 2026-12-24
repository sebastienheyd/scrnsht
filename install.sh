#!/usr/bin/env bash
# Installs scrnsht for the current user: it waits in the background and opens
# its editor on the screenshots taken with GNOME's own tool.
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
SHELL_KEYS=org.gnome.shell.keybindings
UNIT="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/scrnsht.service"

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

# Earlier versions took the Print key with a custom shortcut and changed GNOME's
# own ones: undo that, leaving the shortcuts chosen by the user untouched.
remove_old_shortcut() {
    [ "$(gsettings get "$KB_SCHEMA" name)" != "''" ] || return 0

    # Release the key first: GNOME loses its own binding on a key if it is set
    # while scrnsht still holds that key.
    gsettings set "$KB_SCHEMA" binding ""
    sleep 1
    local list
    list=$(python3 -c '
import ast, sys
path, raw = sys.argv[1:3]
print([i for i in ast.literal_eval(raw.removeprefix("@as ")) if i != path])
' "$KB_PATH" "$(gsettings get "$MEDIA_KEYS" custom-keybindings)")
    gsettings set "$MEDIA_KEYS" custom-keybindings "$list"
    dconf reset -f "$KB_PATH"

    case "$(gsettings get "$SHELL_KEYS" show-screenshot-ui)" in
        "['<Shift>Print']" | "@as []") gsettings reset "$SHELL_KEYS" show-screenshot-ui ;;
    esac
    if [ "$(gsettings get "$SHELL_KEYS" screenshot)" = "@as []" ]; then
        gsettings reset "$SHELL_KEYS" screenshot
    fi
}

write_service() {
    mkdir -p "$(dirname "$UNIT")"
    cat >"$UNIT" <<EOF
[Unit]
Description=Open the scrnsht editor on new GNOME screenshots
PartOf=graphical-session.target
After=graphical-session.target

[Service]
ExecStart="$BIN" --watch
Restart=on-failure
RestartSec=5

[Install]
WantedBy=graphical-session.target
EOF
    systemctl --user daemon-reload
    systemctl --user enable --quiet scrnsht.service
    # Also replaces the version that is running.
    systemctl --user restart scrnsht.service
}

user_systemd() {
    systemctl --user show-environment >/dev/null 2>&1
}

# The service cannot start while an instance launched another way is running.
# systemd tries again every few seconds.
warn_if_not_running() {
    sleep 1
    if ! systemctl --user is-active --quiet scrnsht.service; then
        echo "The service is not running yet: another scrnsht instance is probably open." >&2
        echo "It starts by itself once that instance exits. Details: systemctl --user status scrnsht.service" >&2
    fi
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
    if ! user_systemd; then
        echo "scrnsht needs a systemd user session: run this script from your GNOME session." >&2
        exit 1
    fi
    local dir
    dir=$(source_dir)
    if [ -n "$dir" ]; then
        build_from_source "$dir"
    else
        download_release
    fi
    write_desktop_entry

    remove_old_shortcut
    write_service

    echo "scrnsht installed in $BIN. Press Print to take a screenshot: the editor opens on it."
    warn_if_not_running
}

do_uninstall() {
    systemctl --user disable --now --quiet scrnsht.service 2>/dev/null || true
    rm -f "$UNIT"
    systemctl --user daemon-reload 2>/dev/null || true
    remove_old_shortcut
    rm -f "$BIN" "$DESKTOP"
    update-desktop-database "$APPS" 2>/dev/null || true

    echo "scrnsht uninstalled."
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
