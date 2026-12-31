#!/bin/sh
# Packs caute and caute-tui as .tar.gz, .deb and .rpm, into target/packages:
#   caute-<version>-x86_64.tar.gz, caute_<version>_amd64.deb, caute-<version>-1.x86_64.rpm
#
#   packaging/linux/build.sh            all three
#   packaging/linux/build.sh tar deb    only the named ones: tar, deb, rpm
#     --bin DIR                         take the two programs from DIR
#     --out DIR                         put the packages into DIR
#
# It compiles nothing. The programs come from `packaging/appimage/build.sh --container`, so
# run that first. The chat core is not in these packages.
#
# Needs GNU tar, gzip, xz, objdump (binutils) and, only for the rpm, docker or podman.
set -eu
umask 022

# rpmbuild runs in this image, the AlmaLinux 8 of the AppImage build.
image=docker.io/library/almalinux@sha256:768bedc30fe0a536adb0a65d2eddb7caad364e514fbddd0ae9e026975f590342

maintainer="Natura Naturans <deus.sive.natura@ethica.invalid>"
homepage=https://github.com/liberbook/caute

usage() {
    sed -n '2,13p' "$0" | sed 's/^# \{0,1\}//'
}

fail() {
    echo "build.sh: $*" >&2
    exit 1
}

root=$(cd "$(dirname "$0")/../.." && pwd)
here=$root/packaging/linux
work=$root/target/packages
bin=$root/target/appimage/build-container/release
out=$work
formats=
while [ $# -gt 0 ]; do
    case "$1" in
        tar|deb|rpm) formats="$formats $1" ;;
        --bin) [ $# -ge 2 ] || fail "--bin needs a folder"; bin=$2; shift ;;
        --bin=*) bin=${1#--bin=} ;;
        --out) [ $# -ge 2 ] || fail "--out needs a folder"; out=$2; shift ;;
        --out=*) out=${1#--out=} ;;
        -h|--help) usage; exit 0 ;;
        *) echo "build.sh: unknown option: $1" >&2; usage >&2; exit 2 ;;
    esac
    shift
done
[ -n "$out" ] || fail "--out needs a folder"
[ -n "$formats" ] || formats="tar deb rpm"

[ "$(uname -m)" = x86_64 ] || fail "only x86_64 is supported."
for tool in tar gzip xz objdump md5sum; do
    command -v "$tool" >/dev/null 2>&1 || fail "$tool was not found."
done
engine=
case "$formats" in
    *rpm*) engine=$(command -v docker || command -v podman) ||
        fail "the rpm needs docker or podman; without them, name the others: build.sh tar deb" ;;
esac

version=$(sed -n '/^\[workspace\.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' "$root/Cargo.toml")
[ -n "$version" ] || fail "no version in $root/Cargo.toml."

# The programs were compiled earlier, so they can be missing, old, or built with demo data.
for program in caute caute-tui; do
    [ -x "$bin/$program" ] ||
        fail "$bin/$program is missing; make it with packaging/appimage/build.sh --container, or give --bin DIR."
    says=$("$bin/$program" --version) || fail "$bin/$program does not start."
    case " $says " in
        *" $version "*) ;;
        *) fail "$bin/$program says \"$says\", but Cargo.toml has $version; build it again." ;;
    esac
    if "$bin/$program" --help | grep -q -e '--demo'; then
        fail "$bin/$program was built with the demo data; build it again without --with-demo."
    fi
done

mkdir -p "$work" "$out"
out=$(cd "$out" && pwd)

# Files get one fixed time, so that the same programs give the same packages.
if [ -z "${SOURCE_DATE_EPOCH:-}" ]; then
    SOURCE_DATE_EPOCH=$(git -C "$root" log -1 --format=%ct 2>/dev/null || stat -c %Y "$root/Cargo.toml")
fi
export SOURCE_DATE_EPOCH

# pack FILE FOLDER MEMBER: an uncompressed tar with nothing of this computer in it.
pack() {
    tar --format=gnu --sort=name --mtime="@$SOURCE_DATE_EPOCH" --owner=0 --group=0 --numeric-owner \
        -cf "$1" -C "$2" "$3"
}

# The tree of the tar.gz; the other two are made from it.
top=caute-$version
tree=$work/tree/$top
assets=$root/crates/caute/assets
icons=$tree/share/icons/hicolor
rm -rf "${work:?}/tree"
mkdir -p "$tree/bin" "$tree/share/applications" "$icons/scalable/apps" \
    "$tree/share/licenses/caute" "$tree/share/doc/caute"
install -m 755 "$bin/caute" "$bin/caute-tui" "$tree/bin/"
install -m 644 "$assets/caute.desktop" "$tree/share/applications/caute.desktop"
install -m 644 "$assets/caute.svg" "$icons/scalable/apps/caute.svg"
for size in 48 64 128 256; do
    mkdir -p "$icons/${size}x${size}/apps"
    install -m 644 "$assets/caute-$size.png" "$icons/${size}x${size}/apps/caute.png"
done
install -m 644 "$root/LICENSE" "$root/THIRD-PARTY-LICENSES.md" "$tree/share/licenses/caute/"
install -m 644 "$root/README.md" "$tree/share/doc/caute/README.md"

# No path of this computer may be left in what is given to others.
for path in "${HOME:-}" "${CARGO_HOME:-${HOME:-}/.cargo}/registry" "$root"; do
    case "$path" in ''|/|/root) continue ;; esac
    if found=$(grep -rlF -- "$path/" "$tree"); then
        fail "the path $path is in: $found"
    fi
done

# The newest glibc version the programs ask for.
glibc=$(objdump -T "$tree/bin/caute" "$tree/bin/caute-tui" |
    sed -n 's/.*GLIBC_\([0-9][0-9.]*\).*/\1/p' | sort -Vu | tail -n 1)
[ -n "$glibc" ] || fail "cannot read the glibc version of the programs."
echo "the programs need glibc $glibc or newer"

build_tar() {
    result=$out/$top-x86_64.tar.gz
    pack "$work/tree/$top.tar" "$work/tree" "$top"
    gzip -9 -n -c "$work/tree/$top.tar" > "$result"
}

# ar_member FILE: writes FILE to stdout as a member of an ar archive.
ar_member() {
    size=$(stat -c %s "$1")
    printf '%-16s%-12s%-6s%-6s%-8s%-10s`\n' "$(basename "$1")" "$SOURCE_DATE_EPOCH" 0 0 100644 "$size"
    cat "$1"
    [ $((size % 2)) -eq 0 ] || echo
}

# A .deb is an ar archive with three files. It is written here without dpkg-deb, so it comes
# out the same on Debian and on other systems.
build_deb() {
    result=$out/caute_${version}_amd64.deb
    deb=$work/deb
    doc=$deb/data/usr/share/doc/caute
    rm -rf "${work:?}/deb"
    mkdir -p "$deb/data/usr" "$deb/control"
    cp -R "$tree/bin" "$tree/share" "$deb/data/usr/"

    # Debian keeps licences in share/doc/<package>, the own one in the file "copyright".
    mv "$deb/data/usr/share/licenses/caute/THIRD-PARTY-LICENSES.md" "$doc/"
    rm "${deb:?}/data/usr/share/licenses/caute/LICENSE"
    rmdir "$deb/data/usr/share/licenses/caute" "$deb/data/usr/share/licenses"
    {
        cat <<END
Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/
Upstream-Name: caute
Upstream-Contact: $homepage/issues
Source: $homepage
Comment: The programs contain Rust libraries with licences of their own. They are listed,
 with their texts, in /usr/share/doc/caute/THIRD-PARTY-LICENSES.md.

Files: *
Copyright: the authors of Caute
License: AGPL-3.0-only

License: AGPL-3.0-only
END
        sed -e 's/^[[:space:]]*$/./' -e 's/^/ /' "$root/LICENSE"
    } > "$doc/copyright"
    gzip -9 -n > "$doc/changelog.gz" <<END
caute ($version) unstable; urgency=medium

  * Release $version. The changes are listed at
    $homepage/releases

 -- $maintainer  $(LC_ALL=C date -u -R -d "@$SOURCE_DATE_EPOCH")
END

    # libx11-6 to libwayland-client0: loaded by the window client when it starts (dlopen).
    cat > "$deb/control/control" <<END
Package: caute
Version: $version
Architecture: amd64
Maintainer: $maintainer
Installed-Size: $(du -sk --apparent-size "$deb/data" | cut -f1)
Depends: libc6 (>= $glibc), libgcc-s1 | libgcc1, fontconfig, libx11-6, libx11-xcb1, libxcursor1, libxi6, libxkbcommon0, libxkbcommon-x11-0, libwayland-client0
Recommends: xdg-utils, fonts-noto-color-emoji, hicolor-icon-theme
Suggests: wl-clipboard | xclip | xsel, libnotify-bin, ffmpeg, hunspell-en-us | hunspell-dictionary
Section: net
Priority: optional
Homepage: $homepage
Description: small unofficial client for the SimpleX network
 Caute is a private messenger with two programs: caute opens a window and
 caute-tui runs in a terminal.
 .
 The SimpleX chat core is not in this package. Install the official SimpleX
 desktop app, which contains it, or set SIMPLEX_LIB to the path of
 libsimplex.so. By default Caute uses the same data as the official app; the
 two must not run at the same time.
 .
 This is not an official SimpleX Chat program.
END
    (cd "$deb/data" && find usr -type f | LC_ALL=C sort | xargs md5sum) > "$deb/control/md5sums"

    echo 2.0 > "$deb/debian-binary"
    for part in control data; do
        pack "$deb/$part.tar" "$deb/$part" .
        xz -6 -T1 "$deb/$part.tar"
    done
    {
        printf '!<arch>\n'
        ar_member "$deb/debian-binary"
        ar_member "$deb/control.tar.xz"
        ar_member "$deb/data.tar.xz"
    } > "$result"
}

build_rpm() {
    result=$out/$top-1.x86_64.rpm
    rm -rf "${work:?}/rpm"
    mkdir -p "$work/rpm"
    find "$tree" -exec touch -h -d "@$SOURCE_DATE_EPOCH" {} +
    echo "building the rpm (in AlmaLinux 8)..."
    # shellcheck disable=SC2016  # expanded in the container
    "$engine" run --rm -v "$tree":/tree:ro -v "$here/caute.spec":/caute.spec:ro -v "$work/rpm":/out \
        -e SOURCE_DATE_EPOCH="$SOURCE_DATE_EPOCH" -e VERSION="$version" "$image" sh -ec '
            # Give what root creates here to the owner of the project.
            trap "chown -R --reference=/tree /out" EXIT
            dnf install -y -q rpm-build >/dev/null
            rpmbuild -bb --quiet --define "caute_version $VERSION" --define "_rpmdir /out" /caute.spec
        '
    mv -f "$work/rpm/x86_64/$top-1.x86_64.rpm" "$result"
}

for format in $formats; do
    "build_$format"
    echo "done: $result ($(du -h "$result" | cut -f1))"
done
rm -rf "${work:?}/tree" "${work:?}/deb" "${work:?}/rpm"
