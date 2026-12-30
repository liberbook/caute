# AppImage

One file with both programs, for x86_64 Linux. It is started without installing anything:

```
chmod +x Caute-0.1.0-x86_64.AppImage
./Caute-0.1.0-x86_64.AppImage                # the window client, caute
./Caute-0.1.0-x86_64.AppImage --tui          # the terminal client, caute-tui
```

`--tui` must be the first argument. All other arguments go to the program. Where there is no
FUSE, put `--appimage-extract-and-run` before them.

## Which chat core it uses

The first of these that is there:

1. the library named with `--core-lib` or `$SIMPLEX_LIB` (the option wins)
2. the library of the installed official app, `/opt/simplex/lib/app/resources/libsimplex.so`
3. the library inside the AppImage, if it was built with `--with-core`

The official app's library comes first because both programs use the same database. A newer core
upgrades it, and an older core cannot open it afterwards (see "Database upgrades" in the
[manual](../../docs/MANUAL.md#database-upgrades)). An official app that is itself an AppImage or a Flatpak is not found in step 2. If you
use one of those with the same data, do not use an AppImage of Caute with a core of another
version.

To see the choice without starting anything:

```
CAUTE_APPRUN_DEBUG=1 ./Caute-0.1.0-x86_64.AppImage
```

## Building it

```
packaging/appimage/build.sh                  # small; needs the installed official app
packaging/appimage/build.sh --with-core      # with the official chat core inside
packaging/appimage/build.sh --container      # for older distributions, see below
```

The result is in `target/appimage/`, or in the folder given with `--out DIR`. An AppImage with
the core inside has `-with-core` in its name. `--with-demo` adds the demo data.

The script needs Rust, `curl`, `objdump` and, for `--with-core`, `unzip`. It downloads
`appimagetool` (unless one is in `PATH`), the start code of the AppImage and the chat core. Their
versions and SHA-256 sums are at the top of `build.sh`. The paths of your computer are kept out of
the programs, and the script stops if it finds one.

To bundle another core, change `core_version`, `core_sha256` and `core_source` together.
`core_source` is the tag of `simplex-chat` with the source code. Its number is **not** the number
of the core: look for the tag whose `simplex-chat.cabal` has the version of the core. For example,
core 7.1.7.0 belongs to `v7.1.10`. The version and the address of the source are written into the
AppImage, in `usr/lib/simplex/CORE.txt`.

## Older distributions

A program needs at least the glibc it was compiled with, or one close to it. The script prints
what the programs need and warns above 2.35 (Ubuntu 22.04). For an AppImage to give to others, use
`--container`. It compiles in AlmaLinux 8 (glibc 2.28) with docker or podman, and Rust is
installed only inside `target/appimage/`.

The chat core has needs of its own: glibc 2.34 and OpenSSL 3 (`libcrypto.so.3`), for example
Ubuntu 22.04 or Debian 12.

## What stays outside

No system library is in the AppImage. The programs are linked only with glibc and `libgcc_s`. The
window client loads the X11 or Wayland libraries of the system when it starts: `libwayland-client`,
or `libX11`, `libX11-xcb`, `libXcursor` and `libXi`, and `libxkbcommon` (with `libxkbcommon-x11`
on X11). They have to match the desktop, and most desktops have them all. The chat core uses the
system's `libcrypto`, `libgmp` and `libz`, as in the official app. Fonts and small tools such as
`fc-match`, `xdg-open` and `notify-send` also come from the system (see "Requirements" in the
[manual](../../docs/MANUAL.md#requirements)).
