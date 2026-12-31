# .deb, .rpm and .tar.gz

Three packages with both programs, `caute` (a window) and `caute-tui` (a terminal), for x86_64
Linux with glibc 2.28 or newer:

| File | For |
|---|---|
| `caute_<version>_amd64.deb` | Debian, Ubuntu and systems made from them |
| `caute-<version>-1.x86_64.rpm` | Fedora, RHEL, AlmaLinux, Rocky Linux |
| `caute-<version>-x86_64.tar.gz` | any other distribution, or an install without root |

**The SimpleX chat core is in none of them.** Install the official SimpleX desktop app, which has
it in `/opt/simplex/lib/app/resources/libsimplex.so`, or name another `libsimplex.so` with
`--core-lib FILE` or `$SIMPLEX_LIB`. The core needs more than Caute does: glibc 2.34 and OpenSSL 3
(Ubuntu 22.04, Debian 12, RHEL 9). An [AppImage](../appimage/README.md) with the core inside also
exists.

## Installing and removing

Debian, Ubuntu (the `./` is needed):

```
sudo apt install ./caute_0.1.0_amd64.deb
sudo apt remove caute
```

Fedora, RHEL and the like:

```
sudo dnf install ./caute-0.1.0-1.x86_64.rpm
sudo dnf remove caute
```

The tar.gz has the folders `bin` and `share`. Try it where it is, or copy the two folders into
`~/.local` (or, as root, into `/usr/local`):

```
tar -xzf caute-0.1.0-x86_64.tar.gz
caute-0.1.0/bin/caute
cp -r caute-0.1.0/bin caute-0.1.0/share ~/.local/
```

The menu entry starts `caute` by name, so `~/.local/bin` must be in the `PATH` of the desktop
session. If it is not, write the full path into the entry:

```
sed -i "s|^Exec=caute$|Exec=$HOME/.local/bin/caute|" ~/.local/share/applications/caute.desktop
```

To remove it:

```
cd ~/.local
rm bin/caute bin/caute-tui share/applications/caute.desktop share/icons/hicolor/*/apps/caute.*
rm -r share/licenses/caute share/doc/caute
```

Removing a package leaves settings and logs (`~/.config/caute`, `~/.local/state/caute`,
`~/.cache/caute`) and the chat data (`~/.local/share/simplex`) as they are.

## What is inside

| | tar.gz | deb, rpm |
|---|---|---|
| `caute`, `caute-tui` | `bin/` | `/usr/bin/` |
| menu entry | `share/applications/` | `/usr/share/applications/` |
| icons (SVG and 48, 64, 128, 256 px) | `share/icons/hicolor/` | `/usr/share/icons/hicolor/` |
| licences | `share/licenses/caute/` | rpm: `/usr/share/licenses/caute/`; deb: `copyright` and `THIRD-PARTY-LICENSES.md` in `/usr/share/doc/caute/` |
| README | `share/doc/caute/` | `/usr/share/doc/caute/` |

The packages run no scripts when they are installed or removed.

## What they depend on

| | deb | rpm |
|---|---|---|
| Linked libraries | `libc6`, `libgcc-s1` or `libgcc1` | found by `rpmbuild` |
| X11, Wayland and keyboard libraries, which `caute` loads when it starts | `libx11-6`, `libx11-xcb1`, `libxcursor1`, `libxi6`, `libxkbcommon0`, `libxkbcommon-x11-0`, `libwayland-client0` | the same libraries, by file name |
| `fc-match`, to find fonts | `fontconfig` | `fontconfig` |
| Folders for icons | recommended: `hicolor-icon-theme` | `hicolor-icon-theme` |
| Opening files and links; emoji | recommended: `xdg-utils`, `fonts-noto-color-emoji` | recommended: `xdg-utils`, the Noto colour emoji font |
| Clipboard of `caute-tui`, notifications without a session bus, video previews, spelling | suggested: `wl-clipboard`, `xclip` or `xsel`, `libnotify-bin`, `ffmpeg`, `hunspell-en-us` | suggested: `wl-clipboard`, `xclip`, `notify-send`, `ffmpeg`, `hunspell-en` |

`caute-tui` alone needs only the first row. With the tar.gz you look after all of this yourself;
most desktops have the required ones. What each tool is for is under "Requirements" in the
[manual](../../docs/MANUAL.md#requirements).

## Building them

```
packaging/appimage/build.sh --container      # compiles the programs
packaging/linux/build.sh                     # packs them: tar, deb and rpm
packaging/linux/build.sh tar deb             # only these; needs no docker
```

The result is in `target/packages/`, or in the folder given with `--out DIR`. `--bin DIR` takes the
two programs from another folder. A build on your own computer works too, but then the packages need
its glibc or a newer one.

This script compiles nothing: the packages and the AppImages hold the same programs. It stops if
the programs are missing, have another version than `Cargo.toml`, contain the demo data, or
contain a path of your computer.

It needs GNU `tar`, `gzip`, `xz` and `objdump`. The .deb is written without `dpkg-deb`, so it can
be made on any distribution. The .rpm is made by `rpmbuild` in an AlmaLinux 8 container, with
docker or podman; its settings are in `caute.spec`.

The same programs give the same packages, byte for byte, with the same versions of `tar`, `gzip`,
`xz` and `rpmbuild`. All files get the time of the last commit, or `$SOURCE_DATE_EPOCH`.
