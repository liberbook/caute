#!/bin/sh
# Builds caute and caute-tui as an AppImage: target/appimage/Caute-<version>-x86_64.AppImage
#
#   packaging/appimage/build.sh   small AppImage; it needs the installed official SimpleX app
#     --with-core                 also put the official chat core inside, for computers without
#                                 that app (Caute-<version>-with-core-x86_64.AppImage)
#     --container                 compile in AlmaLinux 8 with docker or podman, so that the
#                                 programs also run on older distributions
#     --with-demo                 build with the built-in demo data (--demo); off by default
#     --out DIR                   put the AppImage into DIR
#
# Needs cargo (not with --container), curl, objdump (binutils) and, for --with-core, unzip.
# Everything it downloads has a fixed version and SHA-256 below and is kept in target/appimage.
set -eu
umask 022

# The bundled chat core. Its version is not the version of the app: core_source is the
# simplex-chat tag whose simplex-chat.cabal has this core version. Change all three together.
core_version=7.1.7.0
core_sha256=353a08212884e52af570afd9e69b02358b851a503af84357929ba0b56e62d3c7
core_source=v7.1.10

tool_version=1.9.1
tool_sha256=ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0
runtime_version=20251108
runtime_sha256=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d

# Used with --container only.
image=almalinux:8
rust_version=1.100.1
rustup_version=1.29.4
rustup_sha256=dd881cd289f588cae10e098b675fe77e2dc66cba7246a2ef2381f33a0f363c13

# Newest glibc the programs may need without a warning: the one of Ubuntu 22.04.
max_glibc=2.35

usage() {
    sed -n '2,13p' "$0" | sed 's/^# \{0,1\}//'
}

fail() {
    echo "build.sh: $*" >&2
    exit 1
}

root=$(cd "$(dirname "$0")/../.." && pwd)
work=$root/target/appimage
out=$work
features=
with_core=no
container=no
while [ $# -gt 0 ]; do
    case "$1" in
        --with-core) with_core=yes ;;
        --with-demo) features=caute-tui/demo,caute/demo ;;
        --container) container=yes ;;
        --out) [ $# -ge 2 ] || fail "--out needs a folder"; out=$2; shift ;;
        --out=*) out=${1#--out=} ;;
        -h|--help) usage; exit 0 ;;
        *) echo "build.sh: unknown option: $1" >&2; usage >&2; exit 2 ;;
    esac
    shift
done
[ -n "$out" ] || fail "--out needs a folder"

[ "$(uname -m)" = x86_64 ] || fail "only x86_64 is supported."
tools="curl objdump sha256sum"
[ "$with_core" = no ] || tools="$tools unzip"
[ "$container" = yes ] || tools="$tools cargo rustc"
for tool in $tools; do
    command -v "$tool" >/dev/null 2>&1 || fail "$tool was not found."
done

version=$(sed -n '/^\[workspace\.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' "$root/Cargo.toml")
[ -n "$version" ] || fail "no version in $root/Cargo.toml."
cache=$work/cache
mkdir -p "$cache" "$out"
out=$(cd "$out" && pwd)

# fetch URL FILE SHA256: downloads FILE into the cache unless it is there, and checks it.
fetch() {
    file=${2:?}
    if [ ! -e "$cache/$file" ]; then
        echo "downloading $1"
        curl -fsSL -o "$cache/$file.part" "$1" || fail "cannot download $1"
        mv -f "$cache/$file.part" "$cache/$file"
    fi
    if ! echo "$3  $cache/$file" | sha256sum -c - >/dev/null 2>&1; then
        rm -f "${cache:?}/${file:?}"
        fail "$file does not have the expected SHA-256; it was deleted."
    fi
}

# Files get one fixed time, so that the same source gives the same AppImage.
if [ -z "${SOURCE_DATE_EPOCH:-}" ]; then
    SOURCE_DATE_EPOCH=$(git -C "$root" log -1 --format=%ct 2>/dev/null || stat -c %Y "$root/Cargo.toml")
fi
export SOURCE_DATE_EPOCH

# The compiled programs go to a folder of their own: they are built with other flags than
# a normal `cargo build`.
cargo_home=${CARGO_HOME:-${HOME:-}/.cargo}
if [ "$container" = yes ]; then
    engine=$(command -v docker || command -v podman) || fail "--container needs docker or podman."
    echo "building (release, in $image)..."
    fetch "https://static.rust-lang.org/rustup/archive/$rustup_version/x86_64-unknown-linux-gnu/rustup-init" \
        "rustup-init-$rustup_version" "$rustup_sha256"
    build=$work/build-container
    mkdir -p "$build" "$work/cargo"
    # The folders in the container are always /src and /cargo, so no path needs hiding.
    # shellcheck disable=SC2016  # expanded in the container
    "$engine" run --rm -v "$root":/src:ro -v "$build":/target -v "$work/cargo":/cargo \
        -v "$cache/rustup-init-$rustup_version":/rustup-init.download:ro \
        -e CARGO_HOME=/cargo -e RUSTUP_HOME=/cargo/rustup -e CARGO_TARGET_DIR=/target \
        -e RUST_VERSION="$rust_version" -e FEATURES="$features" -w /src "$image" sh -ec '
            # Give what root creates here to the owner of the project.
            trap "chown -R --reference=/src /target /cargo" EXIT
            dnf install -y -q gcc >/dev/null
            if ! /cargo/bin/rustup run "$RUST_VERSION" rustc --version 2>/dev/null; then
                install -m 755 /rustup-init.download /tmp/rustup-init
                /tmp/rustup-init -y -q --no-modify-path --profile minimal --default-toolchain "$RUST_VERSION"
            fi
            /cargo/bin/cargo "+$RUST_VERSION" build --release --locked -p caute-tui -p caute --features "$FEATURES"
        '
else
    echo "building (release)..."
    build=$work/build
    # Without this the programs would contain the paths of the source files on this computer.
    # The flags are separated by the byte 0x1f, so paths may have spaces.
    CARGO_ENCODED_RUSTFLAGS=$(printf '%s\037%s\037%s' \
        "--remap-path-prefix=$cargo_home=/cargo" \
        "--remap-path-prefix=$(rustc --print sysroot)=/rust" \
        "--remap-path-prefix=$root=/src")
    export CARGO_ENCODED_RUSTFLAGS
    (cd "$root" && CARGO_TARGET_DIR=$build cargo build --release --locked -p caute-tui -p caute --features "$features")
fi

app=$work/AppDir
assets=$root/crates/caute/assets
icons=$app/usr/share/icons/hicolor
licenses=$app/usr/share/licenses/caute
rm -rf "${work:?}/AppDir"
mkdir -p "$app/usr/bin" "$app/usr/share/applications" "$icons/scalable/apps" "$licenses"
install -m 755 "$root/packaging/appimage/AppRun" "$app/AppRun"
install -m 755 "$build/release/caute" "$build/release/caute-tui" "$app/usr/bin/"
install -m 644 "$assets/caute.desktop" "$app/usr/share/applications/caute.desktop"
install -m 644 "$assets/caute.svg" "$icons/scalable/apps/caute.svg"
for size in 48 64 128 256; do
    mkdir -p "$icons/${size}x${size}/apps"
    install -m 644 "$assets/caute-$size.png" "$icons/${size}x${size}/apps/caute.png"
done
ln -s usr/share/applications/caute.desktop "$app/caute.desktop"
ln -s usr/share/icons/hicolor/256x256/apps/caute.png "$app/caute.png"
ln -s caute.png "$app/.DirIcon"
for file in LICENSE THIRD-PARTY-LICENSES.md; do
    if [ -f "$root/$file" ]; then
        install -m 644 "$root/$file" "$licenses/$file"
    else
        echo "warning: $root/$file is missing; do not publish an AppImage without it." >&2
    fi
done

name=Caute-$version
if [ "$with_core" = yes ]; then
    name=$name-with-core
    core_url=https://github.com/simplex-chat/simplex-chat-libs/releases/download/core-$core_version/simplex-chat-libs-linux-x86_64.zip
    fetch "$core_url" "core-$core_version.zip" "$core_sha256"
    mkdir -p "$app/usr/lib"
    unzip -q "$cache/core-$core_version.zip" -d "$app/usr/lib"
    mv "$app/usr/lib/libs" "$app/usr/lib/simplex"
    [ -f "$app/usr/lib/simplex/libsimplex.so" ] || fail "the core archive has no libs/libsimplex.so."
    cat > "$app/usr/lib/simplex/CORE.txt" <<END
SimpleX Chat core $core_version (libsimplex.so and the libraries beside it), unchanged.
License: AGPL-3.0.

Source code:   https://github.com/simplex-chat/simplex-chat/tree/$core_source
Built library: $core_url
SHA-256:       $core_sha256 (of the downloaded archive)
END
fi

# No path of this computer may be left in what is given to others.
for path in "${HOME:-}" "$cargo_home/registry" "$root/crates"; do
    case "$path" in ''|/|/root) continue ;; esac
    if found=$(grep -rlF -- "$path/" "$app"); then
        fail "the path $path is in: $found"
    fi
done

# glibc_of FILE...: the newest glibc version the files ask for.
glibc_of() {
    objdump -T "$@" | sed -n 's/.*GLIBC_\([0-9][0-9.]*\).*/\1/p' | sort -Vu | tail -n 1
}
report_glibc() {
    echo "$1 needs glibc $2 or newer"
    if [ "$(printf '%s\n' "$2" "$max_glibc" | sort -V | tail -n 1)" != "$max_glibc" ]; then
        echo "warning: this is newer than $max_glibc, so older distributions cannot run it; see --container." >&2
    fi
}
report_glibc caute "$(glibc_of "$app/usr/bin/caute")"
report_glibc caute-tui "$(glibc_of "$app/usr/bin/caute-tui")"
if [ "$with_core" = yes ]; then
    report_glibc "the chat core" "$(glibc_of "$app"/usr/lib/simplex/*.so*)"
fi

packer=$(command -v appimagetool || true)
if [ -z "$packer" ]; then
    fetch "https://github.com/AppImage/appimagetool/releases/download/$tool_version/appimagetool-x86_64.AppImage" \
        "appimagetool-$tool_version" "$tool_sha256"
    packer=$cache/appimagetool-$tool_version
    chmod +x "$packer"
fi
# The start code of the AppImage. appimagetool would download the newest one by itself.
fetch "https://github.com/AppImage/type2-runtime/releases/download/$runtime_version/runtime-x86_64" \
    "runtime-$runtime_version" "$runtime_sha256"

find "$app" -exec touch -h -d "@$SOURCE_DATE_EPOCH" {} +
result=$out/$name-x86_64.AppImage
# APPIMAGE_EXTRACT_AND_RUN: appimagetool is an AppImage too, and this way it needs no FUSE.
ARCH=x86_64 APPIMAGE_EXTRACT_AND_RUN=1 "$packer" --no-appstream \
    --runtime-file "$cache/runtime-$runtime_version" "$app" "$result"
echo "done: $result ($(du -h "$result" | cut -f1))"
