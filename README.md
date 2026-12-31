# Caute

[![AppImage](https://github.com/liberbook/caute/actions/workflows/appimage.yml/badge.svg)](https://github.com/liberbook/caute/actions/workflows/appimage.yml)
[![Release](https://img.shields.io/github/v/release/liberbook/caute)](https://github.com/liberbook/caute/releases/latest)
[![License: AGPL-3.0](https://img.shields.io/badge/license-AGPL--3.0-blue)](LICENSE)
[![Rust 1.88+](https://img.shields.io/badge/rust-1.88%2B-orange)](docs/MANUAL.md#requirements)
[![Linux](https://img.shields.io/badge/platform-Linux-lightgrey)](docs/MANUAL.md#requirements)

A small, unofficial client for the [SimpleX](https://simplex.chat) network on Linux, written
in Rust: one program for the terminal and one that opens a window.

| Normal style, light | Minimal style, dark, vim keys |
|---|---|
| [![The window client in the normal style with the light theme](docs/screenshots/normal-light.png)](docs/screenshots/normal-light.png) | [![The window client in the minimal style with the dark theme](docs/screenshots/minimal-dark.png)](docs/screenshots/minimal-dark.png) |

The terminal client, `caute-tui`:

[![The terminal client](docs/screenshots/terminal.png)](docs/screenshots/terminal.png)

All pictures show the built-in demo data.

## Download

[![Download the latest release](https://img.shields.io/badge/Download-latest%20release-2ea44f?style=for-the-badge)](https://github.com/liberbook/caute/releases/latest)

**The ready programs are on the [latest release page](https://github.com/liberbook/caute/releases/latest),
in the list called "Assets" at the bottom of that page.** They are built by the CI of this
repository. Pick one file:

| Your system | File in "Assets" | Then |
|---|---|---|
| Any Linux | `Caute-…-x86_64.AppImage` | `chmod +x Caute-*.AppImage`, then `./Caute-*.AppImage` (add `--tui` for the terminal client) |
| Any Linux, without the official SimpleX app | `Caute-…-with-core-x86_64.AppImage` | the same; the official chat core is inside |
| Debian, Ubuntu | `caute_…_amd64.deb` | `sudo apt install ./caute_*_amd64.deb`, then `caute` or `caute-tui` |
| Fedora, RHEL | `caute-…-1.x86_64.rpm` | `sudo dnf install ./caute-*.x86_64.rpm`, then `caute` or `caute-tui` |
| Any Linux, by hand | `caute-…-x86_64.tar.gz` | unpack; the programs are in `bin/` |
| Arch Linux | AUR: `caute-bin` (ready programs) or `caute` (builds from source) | `caute` or `caute-tui` |

`SHA256SUMS` in the same list has the checksums. The two files named "Source code" there are
the source, not the programs.

All files except the AppImage "with-core" need the official SimpleX desktop app installed:
Caute loads its chat core. Details: [AppImage](packaging/appimage/README.md),
[.deb, .rpm and .tar.gz](packaging/linux/README.md), [AUR](packaging/aur/README.md). To build
it yourself, see [Build and run](#build-and-run).

## The name

*Caute* is Latin for "with caution". Spinoza sealed his letters with a signet ring that showed
a rose, his initials and this one word.

He had reasons for it. He was expelled from his community in 1656 for his ideas. He published
the *Theological-Political Treatise* in 1670 without his name and with a false place of
printing, and it was banned a few years later. The *Ethics* stayed in his desk and was printed
only after his death in 1677. The same treatise argues that in a free state everyone may think
what they like and say what they think. For Spinoza caution was not silence: it was the way to
keep thinking and writing freely among people who would rather he did not.

A private messenger is a tool of the same kind. This one also tries to live by the word in a
plainer sense: it is small, it adds no cryptography or protocol code of its own, and it never
touches your data while the official app is using it.

## What it is

* `caute-tui` runs in a terminal.
* `caute` opens a window. It draws its own interface on the CPU, with no toolkit, no web
  engine and no GPU.

Both run on the official SimpleX chat core, `libsimplex.so`, loaded from the installed SimpleX
desktop app. Messages, files, servers, encryption and the database are all handled by that
core; Caute turns key presses into core commands and shows what the core reports. By default
it uses the same data as the official app, so your profiles, contacts and history are there.

**This is not an official SimpleX Chat program and is not affiliated with SimpleX Chat Ltd.**

**Status:** in daily use by its author, and covered by automatic tests. Make a copy of your
SimpleX database before the first run: see [the checklist](docs/TESTING-ON-REAL-DATA.md).

## What works

Text chat and file exchange for contacts, groups and private notes:

* the chat list with search, filters and tags;
* replies, edits, deletions, reactions and who added them, forwarding, mentions, disappearing
  messages, message info, search in a chat;
* files and pictures, with progress;
* one-time links, addresses, contact requests, incognito;
* groups with members, roles, links and preferences; reports for moderators;
* several and hidden profiles; network, server and privacy settings;
* database tools: passphrase, export, import, stop and start;
* in the window client: two interface styles, standard or vim keys, spell checking, your own
  scripts on the text you write, and a tray icon.

Calls, linked devices and channels are not there yet: see
[Not implemented yet](docs/MANUAL.md#not-implemented-yet) and
[Known problems](docs/MANUAL.md#known-problems).

## Requirements

* Linux, x86_64, with X11 or Wayland for the window client.
* The official SimpleX desktop app, installed: it provides the chat core. Caute was tested
  with core 7.1.6 (inside app 7.1.7); with another series than 7.1 it says so at start.
* To build: Rust 1.88 or newer.

Details are in the [manual](docs/MANUAL.md#requirements).

## Build and run

```
cargo build --release -p caute-tui -p caute
target/release/caute          # the window
target/release/caute-tui      # the terminal
```

`./install.sh` builds and installs both into `~/.local`, with a menu entry and icon.

To look at it without any chat data, build with the demo feature and start with `--demo`
(passphrase `demo`):

```
cargo build --release -p caute --features caute/demo
target/release/caute --demo
```

**Close the official app before starting Caute on your real data.** The two must never use
the same database at once; Caute checks this and refuses to start if the official app is
running.

## Documentation

| Document | What is in it |
|---|---|
| [docs/MANUAL.md](docs/MANUAL.md) | requirements, sharing data with the official app, all keys, styles, scripts, spelling, the command line, performance, tests, privacy notes, what is missing |
| [docs/TESTING-ON-REAL-DATA.md](docs/TESTING-ON-REAL-DATA.md) | a checklist for the first run on your real chats |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | the layers, the interfaces between them, and how a feature is added |
| [architecture/](architecture/README.md) | requirements, models and design documents with diagrams |
| [packaging/appimage/README.md](packaging/appimage/README.md) | building and using the AppImage |
| [packaging/linux/README.md](packaging/linux/README.md) | the .deb, .rpm and .tar.gz packages |
| [packaging/aur/README.md](packaging/aur/README.md) | the two AUR packages |

## License

Caute is under the GNU Affero General Public License, version 3 only: see [LICENSE](LICENSE).
The libraries it is built with keep their own licences, listed with their texts in
[THIRD-PARTY-LICENSES.md](THIRD-PARTY-LICENSES.md) (written by `tools/third-party-licenses.py`).

The SimpleX Chat core is not part of this project and is not built in. It is loaded at run
time from the installed official app, and it is under the AGPL-3.0 as well; its source is at
<https://github.com/simplex-chat/simplex-chat>.

The canvas, font lookup, glyph cache and PNG writer in `caute-draw` started as copies from an
earlier program of the same author (MIT OR Apache-2.0).
