# AUR packages

Two packages for Arch Linux. They conflict: install one of them.

| Package | What it does |
|---|---|
| `caute` | downloads the source of a release and compiles it with `cargo` |
| `caute-bin` | installs the programs of the release (`caute-<version>-x86_64.tar.gz`) |

Both install `caute`, `caute-tui`, the menu entry, the icons, the licences and the documents.
The chat core is not in them: install the official app (`simplex-desktop-bin`), or name a core
library with `--core-lib` or `$SIMPLEX_LIB`.

## For a new version

In each `PKGBUILD` set `pkgver`, set `pkgrel` back to 1, and renew the checksum:

```
updpkgsums                       # from pacman-contrib; or: makepkg -g
makepkg --printsrcinfo > .SRCINFO
makepkg -f                       # try it
```

The AUR keeps each package in a repository of its own, holding only `PKGBUILD` and `.SRCINFO`.
