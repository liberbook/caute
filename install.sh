#!/bin/sh
# Builds and installs caute-tui and caute, with the menu entry and icon.
#
#   ./install.sh                  build (release) and install into ${PREFIX:-$HOME/.local}
#   ./install.sh --uninstall      remove what this script installs from that prefix
#   ./install.sh --no-build       install binaries already built in target/release
#   ./install.sh --with-demo      build with the built-in demo data (--demo); off by default
#   sudo PREFIX=/usr/local ./install.sh --no-build   system-wide, after building as yourself
#                                 (as root it runs only with PREFIX given)
#
# Running it again replaces the installed files. Nothing outside PREFIX is touched,
# except the desktop and icon caches, which are refreshed when their tools exist.
set -eu

usage() {
    sed -n '2,12p' "$0" | sed 's/^# \{0,1\}//'
}

action=install
build=yes
features=
for arg in "$@"; do
    case "$arg" in
        --uninstall) action=uninstall ;;
        --no-build) build=no ;;
        --with-demo) features=demo ;;
        -h|--help) usage; exit 0 ;;
        *) echo "install.sh: unknown option: $arg" >&2; usage >&2; exit 2 ;;
    esac
done

# Root is allowed only with an explicit system prefix: as root, $HOME/.local would be root's.
if [ "$(id -u)" -eq 0 ] && [ -z "${PREFIX:-}" ]; then
    echo "install.sh: refusing to run as root without PREFIX (for example PREFIX=/usr/local)." >&2
    exit 1
fi
if [ -z "${PREFIX:-}" ] && [ -z "${HOME:-}" ]; then
    echo "install.sh: neither PREFIX nor HOME is set." >&2
    exit 1
fi
prefix=${PREFIX:-$HOME/.local}

root=$(cd "$(dirname "$0")" && pwd)
assets=$root/crates/caute/assets
bin_dir=$prefix/bin
app_dir=$prefix/share/applications
icon_dir=$prefix/share/icons/hicolor/scalable/apps

# PNG sizes for desktops that do not draw SVG icons (made from caute.svg
# with rsvg-convert when the icon was designed, not here).
png_sizes="48 64 128 256"
files="$bin_dir/caute-tui $bin_dir/caute $app_dir/caute.desktop $icon_dir/caute.svg"
for size in $png_sizes; do
    files="$files $prefix/share/icons/hicolor/${size}x${size}/apps/caute.png"
done

refresh_caches() {
    if command -v update-desktop-database >/dev/null 2>&1; then
        update-desktop-database "$app_dir" >/dev/null 2>&1 || true
    fi
    if command -v gtk-update-icon-cache >/dev/null 2>&1 && [ -f "$prefix/share/icons/hicolor/index.theme" ]; then
        gtk-update-icon-cache -q -t "$prefix/share/icons/hicolor" >/dev/null 2>&1 || true
    fi
}

if [ "$action" = uninstall ]; then
    removed=0
    for file in $files; do
        if [ -e "$file" ]; then
            rm -f "$file"
            echo "removed $file"
            removed=$((removed + 1))
        fi
    done
    [ "$removed" -eq 0 ] && echo "nothing to remove under $prefix"
    refresh_caches
    echo "Settings and logs are kept: ~/.config/caute, ~/.local/state/caute, ~/.cache/caute."
    echo "Chat data in ~/.local/share/simplex belongs to SimpleX and is never touched by this script."
    exit 0
fi

target=${CARGO_TARGET_DIR:-$root/target}
case "$target" in
    /*) ;;
    *) target=$root/$target ;;
esac
if [ "$build" = yes ]; then
    if ! command -v cargo >/dev/null 2>&1; then
        echo "install.sh: cargo was not found; install Rust 1.88 or newer (https://rustup.rs)." >&2
        exit 1
    fi
    if [ -n "$features" ]; then
        echo "building (release, with demo data)..."
        (cd "$root" && cargo build --release --locked -p caute-tui -p caute --features "caute-tui/$features,caute/$features")
    else
        echo "building (release)..."
        (cd "$root" && cargo build --release --locked -p caute-tui -p caute)
    fi
fi
for name in caute-tui caute; do
    if [ ! -x "$target/release/$name" ]; then
        echo "install.sh: $target/release/$name is missing; run without --no-build." >&2
        exit 1
    fi
done

mkdir -p "$bin_dir" "$app_dir" "$icon_dir"
install -m 755 "$target/release/caute-tui" "$bin_dir/caute-tui"
echo "installed $bin_dir/caute-tui"
install -m 755 "$target/release/caute" "$bin_dir/caute"
echo "installed $bin_dir/caute"
# The menu entry names the program by its full path, so it works even when
# $bin_dir is not in the PATH the desktop session uses.
sed "s|^Exec=caute\$|Exec=$bin_dir/caute|" "$assets/caute.desktop" > "$app_dir/caute.desktop.new"
chmod 644 "$app_dir/caute.desktop.new"
mv -f "$app_dir/caute.desktop.new" "$app_dir/caute.desktop"
echo "installed $app_dir/caute.desktop"
install -m 644 "$assets/caute.svg" "$icon_dir/caute.svg"
echo "installed $icon_dir/caute.svg"
for size in $png_sizes; do
    png_dir=$prefix/share/icons/hicolor/${size}x${size}/apps
    mkdir -p "$png_dir"
    install -m 644 "$assets/caute-$size.png" "$png_dir/caute.png"
done
echo "installed caute.png in $png_sizes px under $prefix/share/icons/hicolor"
refresh_caches

case ":${PATH:-}:" in
    *":$bin_dir:"*) ;;
    *) echo "note: $bin_dir is not in PATH; add it to run caute-tui and caute by name." ;;
esac
if [ ! -e /opt/simplex/lib/app/resources/libsimplex.so ] && [ -z "${SIMPLEX_LIB:-}" ]; then
    echo "note: the chat core /opt/simplex/lib/app/resources/libsimplex.so was not found."
    echo "      Install the SimpleX desktop app, or start with --core-lib FILE (or set SIMPLEX_LIB)."
fi
echo "done. Try: caute-tui --demo   (passphrase: demo)"
