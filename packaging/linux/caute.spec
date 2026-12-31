# Used by build.sh, which gives caute_version and mounts the finished files at /tree.
Name:           caute
Version:        %{caute_version}
Release:        1
Summary:        Small unofficial client for the SimpleX network
License:        AGPL-3.0-only
URL:            https://github.com/liberbook/caute
Packager:       Natura Naturans <deus.sive.natura@ethica.invalid>

# glibc and libgcc are found by rpmbuild in the programs. These libraries are not: the window
# client loads them when it starts (dlopen). They are named by file, not by package, because
# the package names differ between distributions.
Requires:       libX11.so.6()(64bit)
Requires:       libX11-xcb.so.1()(64bit)
Requires:       libXcursor.so.1()(64bit)
Requires:       libXi.so.6()(64bit)
Requires:       libxkbcommon.so.0()(64bit)
Requires:       libxkbcommon-x11.so.0()(64bit)
Requires:       libwayland-client.so.0()(64bit)
# fc-match
Requires:       fontconfig
Requires:       hicolor-icon-theme
Recommends:     xdg-utils
Recommends:     (google-noto-color-emoji-fonts or google-noto-emoji-color-fonts)
Suggests:       wl-clipboard
Suggests:       xclip
Suggests:       /usr/bin/notify-send
Suggests:       /usr/bin/ffmpeg
Suggests:       hunspell-en

# The programs are packed as they are: no stripping, no debug package.
%global debug_package %{nil}
%global __os_install_post %{nil}
%global _build_id_links none

# The same programs give the same rpm.
%global _buildhost localhost
%global use_source_date_epoch_as_buildtime 1
%global clamp_mtime_to_source_date_epoch 1
%global source_date_epoch_from_changelog 0

%global _binary_filedigest_algorithm 8

%description
Caute is a private messenger with two programs: caute opens a window and
caute-tui runs in a terminal.

The SimpleX chat core is not in this package. Install the official SimpleX
desktop app, which contains it, or set SIMPLEX_LIB to the path of
libsimplex.so. By default Caute uses the same data as the official app; the
two must not run at the same time.

This is not an official SimpleX Chat program.

%install
mkdir -p %{buildroot}/usr
cp -R --preserve=mode,timestamps /tree/bin /tree/share %{buildroot}/usr/

%files
%defattr(-,root,root,-)
/usr/bin/caute
/usr/bin/caute-tui
/usr/share/applications/caute.desktop
/usr/share/icons/hicolor/*/apps/caute.*
%dir /usr/share/licenses/caute
%license /usr/share/licenses/caute/LICENSE
%license /usr/share/licenses/caute/THIRD-PARTY-LICENSES.md
%dir /usr/share/doc/caute
%doc /usr/share/doc/caute/README.md

%changelog
* %(LC_ALL=C date -u -d "@$SOURCE_DATE_EPOCH" "+%a %b %d %Y") %{packager} - %{version}-%{release}
- Release %{version}. The changes are listed at %{url}/releases
