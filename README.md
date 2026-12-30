# Caute

A small client for [SimpleX Chat](https://simplex.chat) on Linux, written in Rust, with two
front ends:

* `caute-tui` runs in a terminal.
* `caute` opens a window. It draws its own interface on the CPU (winit + softbuffer,
  and a font reader of its own). It uses no toolkit, no web engine and no GPU.

Both run on the official SimpleX chat core, `libsimplex.so`, the library inside the installed
SimpleX desktop app. The library is loaded into the process. This project has no
cryptography or protocol code of its own: messages, files, servers and the database are all
handled by the core. This project turns key presses into core commands and shows what the
core reports.

**Status: beta.** It has been tested with automatic tests and scratch profiles, not by long
daily use. Make a copy of your SimpleX database before the first run
([docs/TESTING-ON-REAL-DATA.md](docs/TESTING-ON-REAL-DATA.md)), and see
[Known problems](#known-problems).

**This is not an official SimpleX Chat program and is not affiliated with SimpleX Chat Ltd.**
"The official app" or "the classic app" below means the SimpleX Chat desktop app.

The name is Spinoza's motto, *caute*: "with caution".

What works: text chat and file exchange for contacts, groups and private notes. That
includes the chat list with search, filters and tags; replies, edits, deletions (for me, for
everyone, as moderator), reactions and who added them, forwarding and selecting several messages;
disappearing messages; mentions; message info and delivery; search in a chat; sending and
receiving files and pictures, with progress; one-time links, addresses, contact requests,
incognito; groups with members, roles, links and preferences; reports for moderators;
several and hidden profiles; network and server settings; privacy settings; database tools
(passphrase, export, import, files, stop and start); and a developer console. See
[Not implemented yet](#not-implemented-yet) for what is missing.

## Requirements

| What | Why |
|---|---|
| The official SimpleX desktop app, installed | Provides `libsimplex.so`. Default path: `/opt/simplex/lib/app/resources/libsimplex.so`. Use `--core-lib FILE` or `$SIMPLEX_LIB` for another path (the option wins over the variable). |
| Chat core **7.1.x** | Developed and tested against core 7.1.6 (`/version` of the installed library; recorded answers are in `fixtures/core-7.1.6/`). The core's number is not the app's: app 7.1.7, for example, contains core 7.1.6. The JSON decoder accepts unknown fields and tags, and the renamed field of core 7.2's "message edited" event is read, but no other series than 7.1 has been tested: with one, a notice says so at start and the program goes on. |
| Rust **1.88** or newer, with Cargo | 1.88 is the oldest version the locked dependencies allow (`image` 0.25.10 and `darling` 0.24 need it). Development used 1.100.1. The first build downloads crates from crates.io. |
| Linux with X11 or Wayland | For the window client. The terminal client needs only a terminal (`TERM` set and not `dumb`, at least 20 columns × 7 rows). |
| fontconfig (`fc-match`) and fonts | The window client finds its fonts with `fc-match` (`sans-serif`, `monospace`, `emoji`). Install a colour emoji font (for example Noto Color Emoji) to see emoji. |

Optional tools. Each one is looked up in `PATH`, and the program runs without it:

| Tool | Used for | Without it |
|---|---|---|
| A notification service on the session bus (`org.freedesktop.Notifications`) | Desktop notifications, sent over D-Bus | No notifications |
| `notify-send` | Notifications only when there is no session bus at all; they then say just "New message" | No notifications without a session bus |
| `xdg-open` | Opening files and links in the default program | Opening fails with a message |
| `wl-copy` + `wl-paste`, `xclip` or `xsel` | Clipboard of the terminal client. The window client uses the X11 clipboard directly and these tools only as a fallback | The terminal client copies through the terminal (OSC 52) and cannot paste from the clipboard |
| `ffmpeg` | A preview frame when sending an MP4 video | The video is sent as a plain file |
| A system tray (StatusNotifierItem or XEmbed) | Tray icon of the window client | No icon. Closing the window then quits |

## Build and run

```
cargo build --release -p caute-tui -p caute
target/release/caute-tui
target/release/caute
```

Release builds carry no demo data. To try the programs without a chat database, build with
the `demo` feature (see [Demo mode](#demo-mode)).

Or install both into `~/.local` with the menu entry and icon (see [Install](#install)):

```
./install.sh
```

### Demo mode

`--demo` runs the program on built-in sample data held in memory. The chat core is not
loaded, and no chat data is read or written. The passphrase is `demo`.

The sample data and the in-memory backend are only in builds with the `demo` feature (off by
default, so they do not ship in a normal build). A build without it says "this build has no
demo data" and leaves `--demo`, `--render` and `--bench` out of `--help`.

```
cargo build --release -p caute-tui -p caute --features caute-tui/demo,caute/demo
target/release/caute-tui --demo
target/release/caute --demo
```

The demo has two extra chats for looking at the message layout, "Dana" (direct) and
"Hikers" (group), with the same 42 messages. `CAUTE_DEMO_DENSITY=compact caute --demo`
starts with compact messages.

`CAUTE_DEMO_CLOSE_TO_TRAY=1 caute --demo` starts the demo with "keep running in the
tray" on, to see the tray icon without going through the settings.

The window demo creates a scratch folder `caute-demo` in the system's temporary
folder, so that its file chooser has something to show.

The window demo checks spelling with the system's real dictionaries; words added there are
kept in memory only.

### First start

* With no database in the data folder (the default is `~/.local/share/simplex`), the
  program offers to create one. You can set a passphrase (recommended) or continue without
  one. The passphrase is not stored anywhere, so you must remember it. The next screen
  creates your first profile.
* With a database, the program first tries the passphrase that the official app stored
  (only if the official app is set to store it) and then an empty passphrase. If neither
  works, it asks you for the passphrase.

## Using the same data as the official app

By default both programs use the official app's data: the databases
`simplex_v1_chat.db` and `simplex_v1_agent.db` and the folder `simplex_v1_files` in
`$XDG_DATA_HOME/simplex` (`~/.local/share/simplex`). Your profiles, contacts and history
appear in this client, and anything you do here is seen by the official app later.

**The two programs must never run on the same data at the same time.** Two programs writing
to one database would damage it. Before the database is opened, this client checks:

* whether the official app is running. It looks for a process of the same user that is the
  packaged app (`<root>/bin/simplex` next to `<root>/lib/app/simplex.cfg`) or a JVM with its
  main class. It also looks in the kernel's lock table (`/proc/locks`) for the official
  app's lock on `<data>/simplex.started`. If it finds either, it refuses to start and says
  why.
* whether another copy of this client holds the lock file `<data>/caute.lock`.

While this client runs, it also holds the official app's own lock on
`<data>/simplex.started`. If you start the official app now, it takes this client for a
running copy of itself and creates `<data>/simplex.show`. This client deletes that file at
once, shows a notification and brings its own window to the front (the window client). The
official app then closes without opening the data.
(`caute-wiring/src/guard.rs`, `caute-platform/src/lock.rs`, `caute-platform/src/classic_probe.rs`.)

The window client also opens only one window per data folder. If you start it a second time,
the running window is shown and the second start ends (`caute/src/instance.rs`).
This goes through a socket in `$XDG_RUNTIME_DIR`, or, when that is not set, in
`~/.local/state/caute/run/` (created with mode 0700). A folder that is not the user's
own or is open to others switches the feature off. Connections from other users are not
answered, the only request is `show`, and two starts at the same moment take turns through
a lock file beside the socket.

### Before the first run on your real data

Close the official app completely: quit it from its tray icon or menu, not only its window.
Then copy the two database files:

```
mkdir -p ~/simplex-backup
cp -p ~/.local/share/simplex/simplex_v1_chat.db ~/.local/share/simplex/simplex_v1_agent.db ~/simplex-backup/
```

The databases may have `-wal` and `-shm` files next to them. When no program has the
database open, these files are normally gone. If they are still there, copy them too:
`cp -p ~/.local/share/simplex/simplex_v1_*.db-* ~/simplex-backup/`. Received files are in
`simplex_v1_files` and are not part of this copy. A step-by-step list for the first run is
in [docs/TESTING-ON-REAL-DATA.md](docs/TESTING-ON-REAL-DATA.md).

### Passphrase

The official app can keep the database passphrase in its settings file (`StoreDBPassphrase`,
on by default). If it does, this client reads the passphrase from there
(`EncryptedDBPassphrase`, which on desktop is plain Base64) and does not ask. If it does
not, or if you chose your own passphrase, this client asks for it at every start. The client
never stores a passphrase.

### Database upgrades

A newer chat core may need to upgrade the database schema ("migrations"). This client never
upgrades without asking. The core is first opened in report-only mode. If migrations are
pending, the client lists them and asks. Only after you agree does it open the database again
and apply them (`caute-gateway/src/session.rs`). If you refuse, the program exits.

After an upgrade, an older core cannot open the database. This works in both directions:

* If the official app is updated and upgrades the database, this client (with a core that
  is now older) refuses to open it with "The database was used by a newer version of
  SimpleX Chat". It never downgrades. Because this client uses the installed app's library
  by default, both normally have the same core version. They differ only if you point
  `--core-lib` at another library.
* If this client upgrades the database with a newer `--core-lib`, an older official app
  cannot open it.

### Using a separate folder instead

```
caute-tui --data-dir ~/caute-data
```

With `--data-dir` set to any folder other than the official one, nothing of the official
app is read: neither its settings nor its stored passphrase. The official app's process
check is skipped too, because the official app does not use that folder. The lock on
`<dir>/simplex.started` is still taken.

### Where this client keeps its own things

| What | Where |
|---|---|
| Its settings (including `gui.ui_style`, `gui.key_mode`, `gui.theme`) | `$XDG_CONFIG_HOME/caute/preferences.properties` (`~/.config/caute/`). Only the user can read the file, and it is replaced in one step on every change. The same file is used whatever `--data-dir` is. |
| What the core prints by itself (terminal client) | `$XDG_STATE_HOME/caute/core.log` (`~/.local/state/caute/`). It holds only the core's own output and is cut back when it grows over 512 KB. |
| Words you added to the spell checker (window client) | `words.txt` in the same folder, one word per line. Only the user can read it. |
| Your scripts ([Scripts](#scripts)) | `scripts/` in the same folder. The program makes the folder only when you ask it to, and never puts anything in it. |
| Font lookup cache (window client) | `$XDG_CACHE_HOME/caute/fonts.tsv` (`~/.cache/caute/`). Safe to delete. |
| Lock file | `<data>/caute.lock`. It stays after exit and is harmless. |
| "Show the window" socket (window client) | `$XDG_RUNTIME_DIR`, else `$XDG_STATE_HOME/caute/run/` (mode 0700). The socket is removed at exit; its `.lock` file beside it stays and is harmless. |

The window client does not redirect the core's output. It goes to the standard output and
standard error of wherever the program was started: a terminal, or the desktop session's
log.

### What is read from the official app's settings

The official app's `$XDG_CONFIG_HOME/simplex/settings.properties` is read once at start and
**never written**. It is read only when the official data folder is used. These keys are
used:

* the passphrase keys: `StoreDBPassphrase`, `EncryptedDBPassphrase`,
  `InitializationVectorDBPassphrase`;
* `PrivacyEncryptLocalFiles` (encrypt stored files, default on) and `PrivacyAcceptImages`
  (receive pictures without asking, default on);
* the 20 network keys: `NetworkUseSocksProxy`, `NetworkProxyHostPort`, `NetworkSessionMode`,
  `NetworkSMPProxyMode`, `NetworkSMPProxyFallback`, `NetworkHostMode`, the timeouts,
  keep-alive and ping settings (`caute-gateway/src/network.rs`). A SOCKS proxy set in the
  official app is therefore used from the first connection.

If you change one of these settings here, the new value is saved in this client's own
settings (`network.<key>`, `privacy.encryptLocalFiles`, `privacy.acceptImages`). It does not
change the official app. At each start, each key is taken from the first of these that has
it: this client's saved value, then the official app's value, then the official default
(`caute-wiring/src/settings.rs`).

`ChatStopped` is read: if you stopped the chat in the official app, this client opens with
the chat stopped and offers to start it. `ConfirmDBUpgrades` is not needed, because this
client always asks before an upgrade.

## Keys: terminal client (`caute-tui`)

`F1` (or `?` where no text is typed) shows these keys in the program.

| Everywhere | |
|---|---|
| F1 | keys |
| Tab / Shift+Tab | next / previous pane |
| Esc | close, cancel, go back |
| Ctrl+N | new chat: invite, connect, address, group |
| Ctrl+P | profiles |
| Ctrl+K | search the chat list |
| Ctrl+F | search in the open chat |
| Ctrl+G | contact or group info |
| Ctrl+O | attach a file (in the chat list, the conversation or the composer) |
| F10 | main menu (tags, settings, quit) |
| F2 | settings |
| PgUp / PgDn | page through the list in focus |
| Ctrl+L | redraw the screen |
| Ctrl+Q, Ctrl+C | quit |

| Chat list | |
|---|---|
| ↑ ↓, j k, Home End, g G | move |
| Enter | open the chat (answer a request, show a pending link) |
| / | search by name |
| u, f | filter: unread / favourites |
| t | next filter: contacts, groups, notes, each tag, all |
| T | tags: create, delete, filter |
| m | chat menu: read, favourite, mute, tags, clear, delete, join |
| i | contact or group info |
| n | new chat |
| → or l | go to the conversation |
| q | quit, after a question |

| Conversation | |
|---|---|
| ↑ ↓, j k, PgUp PgDn | select a message. Older messages load as you go |
| Home End, g G | oldest loaded message / newest |
| Enter, m | menu of the message (or of the marked messages) |
| r, e, c | reply / edit / copy text |
| f, +, R | forward / react / who reacted |
| d, Del | delete (for me, for everyone, moderate). Always asks |
| Space | mark for multi-select, then f, c or d |
| o, s, x | file: receive or open / save as / cancel the transfer |
| Q, L | go to the quoted message / open a link |
| v | show or hide hidden text |
| i, I | message info / chat info |
| /, n, N | search in the chat, older match, newer match |
| ← or h | go to the chat list |
| q, Esc | back |

| Writing | |
|---|---|
| Enter | send (save an edit, forward) |
| Alt+Enter, Shift+Enter, Ctrl+J | new line |
| ↑ on the first line | go to the messages |
| @name, Tab | mention a group member |
| Ctrl+O, Ctrl+X | attach a file / remove the attachment |
| Ctrl+T | disappearing-message timer |
| Ctrl+A, Ctrl+E | start / end of line |
| Ctrl+W, Ctrl+U, Ctrl+Backspace | delete word / delete to line start / delete word |
| Ctrl+← Ctrl+→ (or Alt) | previous / next word |

| Menus, questions, sheets, file browser | |
|---|---|
| ↑ ↓, j k, Enter | choose |
| 1-9 | pick a menu item by number |
| y / n | answer a question. On a question that deletes something, Enter alone cancels: move to the confirming button with Tab or an arrow first |
| Space or → / ← or q | sheet: activate / back |
| File browser: Enter, →, Backspace, ← | open a folder, choose a file; the folder above |
| File browser: Alt+↑ | the folder above |
| File browser: Ctrl+T or Alt+H | show or hide hidden files |
| File browser: Tab | type a path instead |
| Upgrade question: Enter or y / n or q | agree / refuse (and quit) |

Paste (bracketed paste) goes into the text field in use, or into the message being written.
It is never read as keys. In the file browser, a pasted folder is opened and a pasted file is
attached.

Mouse (off with `--no-mouse`): click to open or select, right-click for the menu, wheel to
scroll.

## Keys: window client (`caute`)

`F1` shows the keys in the program. Keys that are not listed here go to the widget in focus:
typing, caret movement, selection and the clipboard in text fields; the keys of a menu or of
the file chooser.

| Everywhere | |
|---|---|
| F1 | keys |
| Esc | close, cancel, go back |
| Tab / Shift+Tab | next / previous pane or field |
| Ctrl+N | new chat |
| Ctrl+K | search the chat list |
| Ctrl+F, F3, Shift+F3 | search in the open chat, next / previous match |
| Ctrl+G | contact or group info |
| Ctrl+P, Ctrl+, | profiles / settings |
| F10 | main menu |
| F8 | light / dark theme |
| PgUp PgDn | scroll the conversation (whatever has the focus) |
| Ctrl+Home, Ctrl+End | oldest loaded message / newest |
| Ctrl+Q | quit |

| Chat list (when it has the focus) | |
|---|---|
| ↑ ↓, j k, Home End, g G, Enter | move, open the chat |
| / | search by name |
| u, f, t | filter: unread / favourites / next kind or tag |
| T | tags (chat lists) |
| m, i | chat menu / contact or group info |
| n, p, s | new chat / profiles / settings |
| q | quit (asks first) |
| → or l | go to the conversation |

| Messages (↑ from the text field selects the newest) | |
|---|---|
| ↑ ↓, j k, Home End, g G | select a message. Older messages load as you go |
| Enter, m | menu of the message (or of the marked messages) |
| r, e | reply / edit |
| c, y, Ctrl+C | copy text (Ctrl+C copies the mouse selection if there is one) |
| f, + or a, R | forward / react / who reacted |
| d, Del | delete (for me, for everyone, moderate) |
| Space | mark for multi-select |
| o, s, x | file: receive or open / save as / cancel the transfer |
| Q, L | go to the quoted message / open the link |
| v | show or hide hidden text |
| i, I | message info / chat info |
| /, n, N | search in the chat, next / previous match |
| ← or h | go to the chat list |
| q | back |

| Writing | |
|---|---|
| Enter | send (save an edit, forward) |
| Shift+Enter | new line |
| @name, Tab | mention a group member |
| Ctrl+O, Ctrl+Shift+X | attach a file / remove the attachment |
| Ctrl+T | disappearing-message timer |
| F7, Shift+F7 | suggestions for the next / previous misspelled word ([Spelling](#spelling-window-client)) |
| F9 | run one of your [scripts](#scripts) on the selected text or the whole message; Esc stops it |
| Ctrl+V with a file's path or `file://` URI on the clipboard | attach that file (what file managers put on the clipboard) |
| Ctrl+C, Ctrl+X, Ctrl+V, Ctrl+A, Ctrl+Z | copy, cut, paste, select all, undo |

| Menus and dialogs | |
|---|---|
| ↑ ↓, Enter | choose |
| 1-9 | pick a menu item by number |
| y / n | answer a question |
| ← → | move between the buttons of a question |
| Tab, ↑ ↓ | move between the fields of a form |

Mouse:

| | |
|---|---|
| Click | open a chat, follow a link, press a button |
| Right-click | menu of the chat or of the message |
| Rest on a reaction | the names of who added it (the first ones, when there are many; `R` lists them all) |
| Drag, double-click | select text within one message. Ctrl+C copies it |
| Wheel | scroll. Older messages load near the top |
| Drop a file on the window | attach it to the message being written |
| Drag the divider | width of the chat list (remembered) |

### Interface styles (window client)

Two styles, one setting: Settings → Appearance → "Interface style", the command
`/style normal|minimal`, or `--style` on the command line (for one run). The change
applies at once to the whole window (chat list, header, conversation, composer, status line,
menus, dialogs, the screens before the chats); the open chat stays open where it was. The
designs are in `docs/design/`.

| Style | What it looks like |
|---|---|
| `normal` (default) | The soft terminal design: avatars (round for a person, a rounded square for a group or the notes), sans-serif names and messages, monospace only for times, sizes, file names, keys and the status line; flat message blocks, one header per run of one author; files as a bordered row with Open / Save / Get; the current message on a faint band with an accent edge; a bordered composer; a status line with the chat, unread count, servers and key hints |
| `minimal` | The terminal design (`docs/design/terminal-chat-design-update.html`): one monospace face on a character grid, two panes and a status line. A chat list 38 characters wide: `chats 6  [+ new]`, the filter words `all unread groups contacts notes` (then `favourites`, businesses and your tags where they exist), rows of two lines (`index  #Name  +2  age`, then the last message, dim), newest first, and a legend. Messages `time  name │ text`: 5 characters of time, a name column as wide as the longest name in the chat (6 to 16; a longer name is cut in the middle, `alexande…vlovsky`, and keeps its own of six sender colours; the status line shows the current message's author in full), at most 84 of text; a run leaves time and name blank; long text wraps under the text column. Files `- name 188M [open] [save]` on this device, `↓ name 2.3M [get]` to fetch (vim keys: `[o]pen [s]ave [g]et`). `✓` sent, `✓✓` delivered, `!` failed with `[retry]` in the warning colour. A `2 new` rule above the first unread message. The prompt `you@chat >` ends with `[+ attach]` and `[send ↵]`; the command hints above it. The status line: `srv 4/4`, unread, two or three hints, the key switch `keys std·vim` and the clock (the hints give way first when the window is narrow; the clock is never cut). Green only for unread, a file to fetch and send; orange only for failures. No rounded corners, icons, avatars or bubbles; the only non-ASCII glyphs are `↓ ✓ ↵ … ·` |

Both styles have a light and a dark palette (the designs' colour tokens; where a dim grey
did not reach the design's contrast its lightness was moved one step: the minimal style's dim
text is 6.28:1 dark and 6.26:1 light on the background, its six sender colours at least 5.5:1
even on the band of the current message).
F8 or `/theme light|dark` switches.

The choice is kept in the preference `gui.ui_style` (`normal`, `minimal`; any other
word, such as `bubbles` from an earlier version, reads as `normal`). Without it, an older
`gui.message_density` is read once as a hint: `compact` becomes `minimal`. The terminal client has one layout and does not show the
setting.

### Key modes (window client)

Settings → Appearance → "Keys", `/keys vim|standard`, `--keys`, or a click on the key switch
in the status line (`keys: vim · standard` in the normal style, `keys std·vim` in the minimal
style). Kept in `gui.key_mode`; standard keys are the default. Either mode works with either
style and theme. Vim mode shows NORMAL or INSERT in the status line: INSERT while the message
field has the keys, NORMAL otherwise; with standard keys there is no mode label. The
status-line hints change with the mode. The minimal style writes its buttons in the mode's
manner: standard keys bracket the whole word (`[+ new]`, `[+ attach]`, `[open]`), vim keys
the key that does it (`[n]ew`, `[a]ttach`, `[o]pen`).

| Action | Standard | Vim |
|---|---|---|
| Write a message | click the field, type | `i` |
| Send | Enter | Enter (in INSERT) |
| New line | Shift+Enter | Shift+Enter |
| Leave the field | Esc | Esc → NORMAL |
| Move between messages | ↑ ↓ in the thread (↑ in an empty field selects the newest; Esc goes back to the field) | `j` / `k` |
| Newest / oldest | End / Home in the thread (Ctrl+End / Ctrl+Home anywhere) | `G` / `gg` (they make the newest / oldest message the current one) |
| Reply to the current message | Ctrl+R (or `r` in the thread) | `r` |
| Who reacted to the current message | `R` in the thread, rest the pointer on a reaction, or open the message info | `R` |
| Open / save / get a file | click the action (`o` `s` in the thread) | `o` / `s` / `g` |
| Search | Ctrl+K (chat list), Ctrl+F (this chat) | `/` |
| Suggestions for a misspelled word | F7 / Shift+F7 (next / previous), or right click on it | `z=` (F7 works too) |
| Next / previous misspelled word | F7 / Shift+F7 | `]s` / `[s` |
| Add a misspelled word to your dictionary | its menu | `zg` |
| Run a script on the message | F9, or right click in the field | `!` (F9 works too) |
| Next / previous chat | Alt+↓ / Alt+↑ | `gt` / `gT` (a contact request is opened without popping its accept/reject menu; Enter answers it) |
| Go to chat by number | Alt+1…9 | `1…9` then Enter (more digits work) |
| Commands | `/` in the field | `:` (with an empty message field) |
| New chat | Ctrl+N (`n` in the chat list) | `n` |
| Attach a file | Ctrl+O | `a` (in the conversation) |
| Send a failed message again | the message menu → "Send again", or `[retry]` (minimal style) | the same |

In vim mode every other key of the standard map still works where vim names nothing (`e`
edit, `d` delete, `f` forward, `+` react, Space mark, `m` menu, ...). Where the two disagree,
vim mode follows the design and standard mode keeps the old keys:

* `i`: vim writes; in standard mode it is still message info (`i`) / chat info (chat list).
* `g`: vim starts `gg`, `gt`, `gT`; `g` followed by any other key gets the current message's
  file and then does that key. In standard mode `g` (and Home) goes to the top of a list.
* `o`: vim opens the file; standard `o` receives or opens it, whichever the file allows.
* `/` in the chat list: both search the list. In the thread both search the chat.
* digits: vim collects a chat number; in menus digits still pick an item.

### Scripts

A script is any program of yours that reads text and prints text: it can correct slips,
change the case, translate, or ask a tool of your choice. Put it in
`~/.config/caute/scripts/`, in any language, and make it executable for you alone:

```sh
mkdir -p -m 700 ~/.config/caute/scripts
install -m 700 docs/examples/scripts/* ~/.config/caute/scripts/   # fix-typos, upper, reflow
```

A new one is as short as this:

```sh
#!/bin/sh
sed 's/teh/the/g'
```

Saved as `teh` in that folder, it is ready after `chmod 700 teh`.

* **Run one**: F9 while writing (both clients), or right-click in the field (window client),
  or `!` in vim's NORMAL. Pick it with Enter, its number or a click. The file's name is the
  script's name.
* **What it works on**: the selected text, or the whole message if nothing is selected (the
  terminal client has no selection). The output takes its place, with the cursor after it and
  nothing selected, so that typing on cannot overwrite it.
* **Take it back**: Ctrl+Z, in one step. In the terminal client, F9 offers "Undo".
* **While it runs** you can go on writing; the status line shows it and Esc stops it. After
  30 seconds it is stopped. One script runs at a time.
* **If that part of the text changed, or you went to another chat meanwhile**, nothing is
  overwritten: F9 offers the result in the chat it was started in, until you quit.
* **If it fails** (an exit code other than 0, output that is not UTF-8, more than 256 KB),
  or prints nothing, your text stays and the status line says why, with the first line the
  script wrote to its standard error.

What you can rely on:

* Only you start a script. Nothing that somebody sends you can.
* The result is never sent by itself, and a `/command` in it is only text until you press
  Enter.
* The script gets the text on its standard input and nothing else: no name of a contact or
  chat, neither in its arguments nor in its environment. It runs in the scripts folder,
  with your normal environment and your rights: it can do whatever you can, so use only
  scripts you trust.
* Files that other users can change are not run, nor is anything if they can change the
  folder. F9 names what was left out, and why. Hidden files and backups (`~`, `.bak`) are skipped.
* Stopping a script also stops what it started, except a program that moved itself to a
  session of its own (`setsid`).

### Spelling (window client)

Misspelled words in the message you are writing get a wavy line: red in the normal style,
grey in the minimal one, where orange is kept for failures. The word you are typing is left
alone until you finish it. There is nothing to set up: the program uses the Hunspell
dictionaries installed on the system, for the languages of the system and of your keyboard
layouts (on Wayland the layouts cannot be read, so only the system's language counts).

* **Correct a word**: right-click it, or press F7 (Shift+F7 goes backwards). The menu has up
  to five suggestions, "Add to dictionary" and "Ignore" (until the program is closed).
  Enter takes the first one, a digit any of them, Ctrl+Z takes the correction back.
* **Vim keys**, in NORMAL with the keys in the conversation: `]s` and `[s` go to the next
  and previous marked word, `z=` shows the suggestions, `zg` adds the word. They act on the
  message being written, as messages already sent cannot be corrected and are not checked.
  NORMAL stays on; `i` goes on writing right after that word. `zg` for a word the caret is not
  at only goes to it and shows it; the second `zg` adds it.
* **Settings → Spelling** switches checking and each language on or off. If the dictionary of
  the system's language is missing, it names the package to install, such as `hunspell-it`;
  open the page again after installing it.

A word is right if any of the languages that are on, in the word's alphabet, accepts it, so
languages can be mixed in one message. A word in an alphabet without a dictionary
is not marked. Links, addresses, `@names`, `#names`, commands, `` `code` ``, words with
digits, words in capitals and words of more than 30 letters are not checked, nor is a text
over 64 KB.

Everything stays on this computer: nothing is downloaded, what you write is not logged, and
only the words you add yourself are saved. Dictionaries are read when you first write
something, on threads of their own; with checking off none is read. A dictionary that takes
far too long is no longer used, and the settings page says so.



Typing `/` as the first character in the message field lists the matching commands above it;
Tab completes (a choice of words too: `/style m` → `/style minimal`), Enter runs. A command is
never sent as text; an unknown one shows a notice. `//text` sends a message that starts with
`/text`. Each command does what an existing menu item or key does.

| Command | Does |
|---|---|
| `/file [path]` | attach a file (the file browser, or the file at the path) |
| `/find [text]` | search in this chat |
| `/mute`, `/unmute` | notifications of this chat off / on |
| `/quote` | reply to the current message, or to the newest |
| `/info` | contact or group info |
| `/new` | new chat: invite, connect, address, group |
| `/connect <link>` | connect through a SimpleX link (shows the link's plan first) |
| `/profile` | your profiles |
| `/settings` | settings |
| `/timer` | disappearing-message timer |
| `/read` | mark this chat read |
| `/style normal\|minimal` | interface style |
| `/keys standard\|vim` | key mode |
| `/theme light\|dark` | colours |
| `/help` | keys and commands |
| `/quit` | quit |

The list lives in one registry (`caute_presentation::commands::COMMANDS`): the hints,
completion, the help list (F1) and execution all read it.

### Tray (window client)

The icon is shown whenever the desktop has a tray. It uses StatusNotifierItem over D-Bus
(KDE, GNOME with the AppIndicator extension, waybar and others) and falls back to the X11
XEmbed tray (i3bar, awesome, stalonetray and others); without either, nothing is shown. The
tooltip shows the number of unread messages, and the icon gets a dot while there are any.
Clicking the icon shows the window (the official app's behaviour). The menu has: Show/Hide
window, the unread count, "Keep running in tray when closed" (checked only when that is the
choice), and Quit; the XEmbed menu follows the light/dark theme and takes ↑ ↓, Enter and Esc.

What the window's close button does is asked the first time, as in the official app: "Keep
Caute running in the tray when the window is closed?", with "Remember my choice"
(on by default). Settings → "When the window is closed…" offers ask / keep running in the
tray / quit. The choice is kept in the preference `window.close_to_tray` (`ask`, `tray` or
`quit`; the `true` and `false` stored by earlier versions read as `tray` and `quit`). Without
a tray the close button always quits and nothing is asked, since a hidden window could not
be brought back; if the tray goes away while the window is hidden, the window comes back.
While hidden, messages are notified; another start, a click on a notification or the
official app starting brings the window back. `--no-tray` turns the icon off (there is no
separate setting for it), and closing the window then always quits.

## Command line

`caute-tui --help`:

```
Usage: caute-tui [OPTIONS]

Options:
  --demo             Run on built-in demo data (passphrase: demo); nothing is read or
                     written, no chat core is loaded
  --data-dir <DIR>   Folder with the chat databases (default: $XDG_DATA_HOME/simplex,
                     that is ~/.local/share/simplex - the data of the SimpleX desktop app)
  --core-lib <FILE>  Path of libsimplex.so, the chat core (default: $SIMPLEX_LIB, then
                     /opt/simplex/lib/app/resources/libsimplex.so of the installed app)
  --no-mouse         Leave the mouse to the terminal (its own text selection works then)
  --no-color         No colours, only bold, dim and reverse (also when NO_COLOR is set)
  -V, --version      Show the version
  -h, --help         Show this text
```

`caute --help`:

```
Usage: caute [OPTIONS]

Options:
  --demo               Run on built-in demo data (passphrase: demo); nothing is read or written
  --data-dir <DIR>     Folder with the chat databases (default: ~/.local/share/simplex)
  --core-lib <FILE>    Path of libsimplex.so (default: $SIMPLEX_LIB, then the installed app's)
  --theme light|dark   Colours (default: what was chosen last, else light)
  --style normal|minimal
                       Interface style for this run (default: the setting, else normal)
  --keys standard|vim  Key mode for this run (default: the setting, else standard)
  --size <W>x<H>       Size of the window in logical pixels (default: 1100x720)
  --scale <FACTOR>     Display scale for --render and --bench (a window takes the display's)
  --render <FILE.png>  Draw one frame into a file instead of opening a window (with --demo)
  --bench              Print paint timings without a window (with --demo)
  --passphrase-demo    With --demo: type the passphrase by itself
  --open-chat <NAME>   Open the chat with this name once the chats are there
  --type <TEXT>        Put text into the message field
  --send               Send what is in the message field
  --attach <FILE>      Attach a file to the message being written
  --show <WHAT>        Bring a part on screen (or, for receive, act on the newest file)
  --profile <NAME>     Create the first profile of a new database with this name
  --invite <FILE>      Create a one-time invitation and write its link into FILE
  --connect <LINK>     Connect through a link
  --wait-text <TEXT>   Wait until the open chat has a message with this text
  --save-files <DIR>   Save every received file of the open chat into DIR
  --wait-ms <N>        Wait N milliseconds
                       (the scripted options run in the order given, each when the program is ready)
  --no-tray            Show no tray icon (closing the window then always quits)
  --exit-after-ms <N>  Close the window by itself after N milliseconds
  --stats              Print start-up and paint timings when the window closes
  -h, --help           Show this text
  -V, --version        Show the version
```

Both accept `--option=value` as well as `--option value`. The scripted options (`--open-chat`
to `--wait-ms`) are for tests and demonstrations. With `--demo`, they unlock the demo by
themselves. A run with scripted steps or `--exit-after-ms` skips the one-window-per-data
check.

## Architecture

A Cargo workspace of 17 crates in four layers. A crate depends only on crates further in.
The crate boundaries enforce this: a dependency in the wrong direction does not compile.

```
 FRONT ENDS     caute-tui (bin)                 caute (bin)
                ratatui, crossterm                   |      |       \
                     |                               |    caute-ui     caute-tray
                     |                               |  widgets      tray icon
                     |                               |      \       /
                     |                               |      caute-draw    canvas, choice of fonts, images
                     |                               |         |
                     |                               |      caute-font    reads font files, fills glyphs
                     \___________     _______________/
                                 \   /
 PRESENTATION               caute-presentation          view models, intents, presenter
                                   |
 APPLICATION                caute-application           use cases, ports (traits), state, worker
                                   |
 DOMAIN                       caute-domain              entities and rules; no IO, no dependencies

 COMPOSITION    caute-wiring    picks the real adapters for both front ends
                   |
 INFRASTRUCTURE    +-- caute-gateway    the application's ports on the chat core
                   |      +-- caute-wire   JSON types and command strings of the core API
                   |      '-- caute-ffi    libsimplex.so binding (the only crate with `unsafe`)
                   |-- caute-spell      the system's Hunspell dictionaries and languages
                   '-- caute-platform   Linux: paths, settings, locks, notifications, opener, clipboard

 TOOLS          caute-probe     loads the core on a scratch folder, times start-up, records fixtures
```

| Crate | Responsibility | Depends on |
|---|---|---|
| `caute-domain` | Profiles, chats, contacts, groups, members, messages, file transfers, formatted text; rules (what may be edited, deleted, moderated; what a role allows; ordering) | nothing |
| `caute-application` | The ports (traits), one use-case type per action, the read-only `Queries`, `AppState` and its `Store` (observable, changed only by the reducer), `App` (ports + worker thread + event pump). The `testing` feature adds `FakeBackend` | caute-domain |
| `caute-presentation` | `Presenter`: intents in, ready-to-draw views out (`ChatListVm`, `ConversationVm`, `ComposerVm`, modals, sheets, forms, the file browser, text fields) | caute-application, caute-domain |
| `caute-wire` | The core's JSON as Rust types (tolerant: unknown tags are kept as `Unknown`), command-string builders | serde, serde_json |
| `caute-ffi` | Loads `libsimplex.so`, starts the Haskell runtime once, frees every returned string; `RecordLock` (fcntl) and `OutputCapture` (fd 1 and 2) | libloading, libc |
| `caute-gateway` | `CoreGateway` implements the core-backed ports; maps wire types to domain types (`map/`); start-up sequence, migrations, events | caute-domain, caute-application, caute-wire, caute-ffi, serde_json, image |
| `caute-platform` | `DataPaths`, `ClassicSettings` (read-only), `FilePreferences`, `DataLock` + classic-app probes, `DesktopNotifier`, `SystemOpener`, `CommandClipboard`, `Osc52Clipboard`, `utc_offsets` (time zone table), core log | caute-domain, caute-application (std only) |
| `caute-spell` | `HunspellFolders` (finds and reads the installed dictionaries), `SessionLanguages` (locale, X11 keyboard layouts); the only crate that knows `spellbook` | caute-application, spellbook, x11rb |
| `caute-wiring` | `build()`: every port on the real core and this system; settings precedence; `SharedDataGuard`; `capture_core_output()` | caute-application, caute-gateway, caute-platform, caute-spell, caute-domain, caute-ffi |
| `caute-draw` | Pixel canvas, fonts with fallback and colour emoji, text layout and hit testing, image decoding, PNG output | caute-font, image, unicode-segmentation |
| `caute-font` | One face of a TrueType or OpenType file: characters, metrics, outlines, kerning, ligatures, emoji pictures; filling an outline into a coverage mask. Knows nothing of the program | nothing |
| `caute-ui` | Retained widget tree (`Widget`, `Ui`), virtual list, text input, menus, dialogs, file chooser, window host, headless `Harness` | caute-draw, winit, softbuffer, arboard |
| `caute-tray` | Tray icon: StatusNotifierItem over D-Bus, or XEmbed with a popup menu | caute-draw, caute-dbus, x11rb |
| `caute-dbus` | A small hand-written D-Bus client: session bus address, SASL EXTERNAL, marshalling, messages | (std only) |
| `caute-tui` | Terminal front end: draws views, maps keys and mouse to intents | caute-domain, caute-application (`testing` with the `demo` feature), caute-presentation, caute-wiring, ratatui, crossterm, unicode-width |
| `caute` | Window front end: `Shell` reconciles widgets with views; key map, tray, single window | caute-domain, caute-application (`testing` with the `demo` feature), caute-presentation, caute-wiring, caute-ui, caute-tray |
| `caute-probe` | Measurement and fixture tool on a scratch folder | caute-ffi |

`--demo` runs on `FakeBackend` from the `testing` feature of `caute-application`. Each front end
turns that feature on only through its own `demo` feature (and for its tests, as a
dev-dependency), so normal builds do not contain it.

### Layering rules

* `caute-domain` depends on nothing. `caute-application` depends only on `caute-domain`.
  `caute-presentation` depends only on these two: no terminal, no pixels, no JSON.
* `caute-wire`, `caute-ffi`, `caute-gateway` and `caute-platform` are infrastructure. No inner crate
  depends on them. Wire types never reach an inner layer: the gateway maps them first.
* Concrete adapters are chosen in one shared place, `caute_wiring::build`, and in each binary's
  `main.rs`, which picks between that and the demo backend.
* `unsafe` is forbidden by a workspace lint everywhere except `caute-ffi`, where every
  `unsafe` block must carry a `SAFETY` comment (`clippy::undocumented_unsafe_blocks = deny`).

### The application boundary: use cases and queries

Outer layers reach the application only through `App`:

* **Use cases** (`caute-application/src/usecases/`, one module per concept: `chats`, `messages`,
  `files`, `people`, `groups`, `members`, `linking`, `links`, `preferences`, `profiles`,
  `reports`, `session`, `settings`, `database`) are everything that changes the core or the
  state. Each is a type built by an `App` method (for example
  `app.group_membership().leave(g)`, `app.manage_address().create()`,
  `app.change_servers().save(..)`, ...), borrows only the ports it needs, checks the domain
  rule, calls the port and reports the result to the store as a `DomainEvent`.
* **Queries** (`App::queries()`, `caute-application/src/queries.rs`) answer read-only questions
  that are not application state (contact details, settings pages, who reacted, the bytes
  of a picture). The facade offers no method that changes anything.
* `App::ports()` is private to the application crate. Tests and the end-to-end test that
  set up the backend around the application use `App::ports_for_tests()` (feature
  `testing`).
* Front ends talk only to the `Presenter` (intents in, views out; a few direct calls such as
  `rows_shown`, `messages_shown`, `remember`, `set_attended`, `file_reader`).

### Ports

Defined in `crates/caute-application/src/ports.rs` and `ports/`. All are implemented by
`FakeBackend`. `Connections` makes and answers connections (invitations, the plan of a link
with its preview, connecting at once, requests, the address); `PreparedConnections` only
makes a chat for a link and connects it later. `ProfileControl` hides, shows and deletes
profiles; `Profiles` lists, creates, switches, renames and mutes them.

| Group | Ports | Real implementation |
|---|---|---|
| Chat core | `Session`, `EventStream`, `Profiles`, `ChatRepository`, `Messaging`, `FileTransfers`, `LocalFiles`, `Markdown`, `Connections`, `Contacts`, `Groups`, `ChatPreferences`, `MessageLifetimes`, `GroupMembers`, `ReactionDetails`, `GroupLinks`, `TagEditor`, `PreparedConnections`, `Servers`, `Database`, `CoreControl`, `Privacy`, `ProfileEditor`, `Console`, `Reports`, `ChatOpening`, `ProfileControl`, `DataReset` | `caute_gateway::CoreGateway` |
| Network | `NetworkControl` | `caute_wiring` `SavedNetwork` (the gateway, plus saving to preferences) |
| Platform | `Preferences`, `PassphraseSource`, `InstanceGuard`, `Notifier`, `Opener`, `Clipboard` | `FilePreferences`, `ClassicSettings`, `SharedDataGuard` over `DataLock`, `DesktopNotifier`, `SystemOpener`, `CommandClipboard` / `Osc52Clipboard` (terminal) or the window's clipboard thread (`caute/src/clipboard.rs`) |
| Calls | `CallHandler` | `NoCalls` (null object) |
| Spelling | `DictionarySource`, `Dictionary`, `SystemLanguages`, `PersonalWords` | `caute_spell` `HunspellFolders`, `SessionLanguages`; `caute_platform::WordFile`; `NoSpelling` (null object) |
| Scripts | `ScriptFolder`, `ScriptRunner` (gives a `RunningScript`) | `caute_platform` `ScriptDir`, `ScriptProcesses`; `NoScripts` (null object) |

### Patterns used, and where

| Pattern | Where | Problem it solves |
|---|---|---|
| Ports and adapters | `caute-application` ports; `CoreGateway`, `caute-platform` types | The application is tested without the core or the desktop |
| Adapter / anti-corruption layer | `caute-gateway/src/map/` | Only the mappers know the core's JSON, which changes between versions |
| Facade | `caute_ffi::Core`, `caute_ffi::Runtime` | Pointers, `free` and runtime start behind a safe handle |
| Repository | `ChatRepository` | Chat list and message pages read like a collection |
| Command | `caute_presentation::Intent`; use-case types (`usecases/`); the slash-command registry `caute_presentation::commands`; the vim bindings table `caute_presentation::keymode::NORMAL_KEYS` | One action vocabulary for two front ends and for tests; one source for commands and keys, their hints and help |
| Strategy / Abstract factory | `caute/src/view/style` (`Style`, implemented by `normal`, `minimal`), chosen in `shell.rs` | One setting changes the whole family of widgets; a style difference lives in its own module |
| Observer | `Store::subscribe` (`caute-application/src/state.rs`), used by `Presenter::new` | Front ends are woken only when state changed |
| Reducer | `AppState::apply(&DomainEvent) -> Changes`, the only writer of the state (`Store` has `dispatch` and `take_notice`, no direct update) | Incoming events and local results change state the same way |
| Facade | `App::queries()` (`Queries`) | The presentation layer can ask questions but cannot reach a mutating port method |
| State | `Phase` (`Locked`, `Unlocking`, `WrongPassphrase`, `UpgradeNeeded`, `NoProfile`, `Running`, `Stopped`, `Failed`); `ComposerMode`; `TransferState`; the vim key mode (`keymode::step`, `Pending`) | Each state allows different actions |
| Null object | `NoCalls`, `SilentNotifier` | Calls and notifications are optional without `if`s |
| Composite | `caute_ui::Widget` tree | Layout, painting and hit testing walk one structure |
| MVVM | `caute-presentation` + both front ends | Screen logic is written once |
| Decorator | `SharedDataGuard` wraps a `DataLock`; `SavedNetwork` wraps the gateway | Extra behaviour without changing the wrapped type |
| Composite probe | `ClassicProbes` (several `ClassicAppProbe`s) | Lock-table and process checks combined |

### Extension points

| To add | Implement | Example in the tree |
|---|---|---|
| Calls | `caute_application::ports::CallHandler` | `NoCalls` |
| Another notification mechanism | `ports::Notifier` | `caute_platform::DesktopNotifier`, `SilentNotifier` |
| Another way to open files | `ports::Opener` | `caute_platform::SystemOpener` |
| Another spelling engine | `ports::DictionarySource` and `ports::Dictionary` | `caute_spell::HunspellFolders` |
| Another way to run scripts (a sandbox) | `ports::ScriptRunner` | `caute_platform::ScriptProcesses` |
| Another clipboard | `ports::Clipboard` (application) or `caute_ui::Clipboard` (widgets) | `CommandClipboard`, `Osc52Clipboard`, `caute_ui::ArboardClipboard` |
| Another passphrase source (keyring) | `ports::PassphraseSource` | `caute_platform::ClassicSettings` |
| Another check for a running official app | `caute_platform::ClassicAppProbe` | `LockTableProbe`, `ProcessScan` |
| Another way to make video previews | `caute_gateway::FrameSource` | `caute_gateway::Ffmpeg` |
| Another font source or shaping engine | `caute_draw` `FontLocator`, or `FontMetrics` + `GlyphSource` | `Fontconfig`, `FontSet`, `FixedFonts` (tests) |
| Another file system view for the file browser | `caute_presentation::files::Folders` | `LocalFolders` |
| Another front end | feed `Intent`s to `caute_presentation::Presenter`, draw its views | `crates/caute-tui/src/run.rs`, `crates/caute/src/shell.rs` |
| Other key bindings | map keys to `KeyAction` / `Intent` | `crates/caute-tui/src/keys.rs`, `crates/caute/src/keys.rs` |
| Another interface style (window) | `view::style::Style` in a module beside `normal`, `minimal`; a `UiStyle` variant; one arm in `view::style::for_setting` | `crates/caute/src/view/style/` |
| Another slash command | one entry in `caute_presentation::commands::COMMANDS` and one arm in `parse`/`Command::intents` | `/mute` |
| Another palette | `caute_draw::Look` and its tokens in `theme.rs` (with the contrast test) | `Look::Terminal`, `Look::Soft` |
| A new core-backed capability | a new port trait in `caute-application`, implemented on `CoreGateway` and `FakeBackend`, added to `Ports` | `Reports` (`ports/reports.rs`, `caute-gateway/src/reports.rs`) |

More detail, including how one action flows through all layers, is in
[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Performance

These numbers were measured during development on one recent laptop, with a release build and
core 7.1.6.

The chat core is the largest part of memory. It is the same library the official app loads.
`caute-probe` loads it on a fresh scratch folder, without network (`caute-probe --data-dir DIR`):

| Step | Time | Resident memory after it |
|---|---|---|
| Load `libsimplex.so` and start the Haskell runtime (`-A64m -H64m -xn`, as the official apps use) | 134 ms | 107 MB |
| Create and migrate a new database | 264 ms | 128 MB |
| Start-up commands (`/version` … `/_get tags`) | 6 ms | 147 MB |

With `--alloc 4 --heap 0`, resident memory after start-up was 176 MB instead of 149 MB, so
the defaults were kept. With `--start` the probe also connects to the servers.

The user interface without the core, in demo mode:

| Measurement | Result | How |
|---|---|---|
| Terminal client, resident memory, chat list shown | 4.5 MB | `caute-tui --demo` in tmux 120×40, `VmRSS` |
| Window client, resident memory, unlock screen | 16 MB | `caute --demo --no-tray`, `VmRSS` after 2 s |
| Window client, resident memory, chat list (1100×720) | 28 MB | `--demo --passphrase-demo --no-tray`, `VmRSS` after 3 s |
| Window client, first frame after process start | 7-17 ms | `--stats` |
| First frame without a window (fonts loaded, glyphs drawn) | 10-22 ms | `--bench` |
| Full repaint / full layout + repaint, 1280×800, conversation open | about 1.0 ms / 0.9 ms | `--bench --open-chat "Rust friends"` |
| Typing one character (key map, field, presenter, partial paint) | 0.1 ms average, 1.8 ms worst | same |
| Typing words, spell checking off / on (two languages) | 0.26 ms / 0.28 ms average | `--bench` |
| A misspelled word finished, until its mark is painted | 0.8 ms average | same |
| Memory for the dictionaries of two languages | 22 MB, once something is written | same |
| One wheel notch in the conversation | 0.35 ms average, 2.1 ms worst | same |
| An incoming message (state, views, row appended, layout, paint) | 1.6-2.0 ms average, 3.9 ms worst | same |
| Binary size (stripped, thin LTO) | `caute-tui` 6.8 MB, `caute` 11.6 MB (0.65 MB of it spelling) | `ls -l` |

So on real data, expect roughly 150 MB for the core plus 5-30 MB for the interface. Memory
grows with what the core loads. This was not measured on a large real database.

To measure again:

```
cargo build --release -p caute-probe -p caute --features caute/demo
target/release/caute-probe --data-dir /tmp/some-new-empty-folder [--alloc MB --heap MB --moving-gc --start]
target/release/caute --demo --bench --open-chat "Rust friends"
target/release/caute --demo --passphrase-demo --exit-after-ms 3000 --stats
cargo run --release -p caute-ui --example gallery -- --bench      # the widget toolkit alone
```

Without `--open-chat`, `--bench` opens the demo's chat with Bob, so that the typing, wheel
and incoming-message lines measure something.

## Tests

Unit tests are next to the code. Integration tests are in `crates/*/tests/`. Use cases and
view models run against `FakeBackend` (no core, no screen). The gateway's mappers run on
answers recorded from the real core (`fixtures/core-7.1.6/`, 149 files). The window client's
tests drive the `Shell` over a headless `Ui`. The terminal client's tests draw into a
ratatui test buffer.

```
cargo test -p caute-domain -p caute-wire -p caute-platform -p caute-spell -p caute-wiring -p caute-gateway -p caute-font -p caute-draw -p caute-ui -p caute-tray
cargo test -p caute-application --features testing     # the fake backend and the use-case tests need the feature
cargo test -p caute-presentation -p caute-tui -p caute
cargo clippy -p <crate> --all-targets
```

`cargo test --workspace` also works. The binaries turn on the `testing` feature for the
whole workspace build. Without `--features testing`, `cargo test -p caute-application` skips
`tests/usecases.rs`, `tests/more.rs` and `tests/later.rs`.

### End-to-end tests on the real core

`crates/caute-gateway/tests/e2e.rs` runs the gateway on the real `libsimplex.so` with fresh
profiles in scratch folders. All four tests are `#[ignore]`d by default. Two of them
(`two_profiles_talk_through_the_ports`, `later_fixes_on_the_real_core`) use the public
SimpleX servers, so they need network access and take several minutes. The other two need
only the core:

```
mkdir /tmp/caute-e2e            # must not hold a database: the test refuses otherwise
CAUTE_E2E_DIR=/tmp/caute-e2e cargo test -p caute-gateway --test e2e -- --ignored --nocapture
```

`SIMPLEX_LIB` selects another core. The steps include: connecting by a one-time link and by
an address; text, quote, edit, reaction and delete for everyone; files of 5 kB, 20 kB and
1.5 MB (XFTP), with local encryption on and off; a picture received automatically; message
order and paging; contact and group preferences; message lifetime; groups (create, invite,
join, join by link, also incognito, roles, block, security codes); mentions; reports; group
events; several and hidden profiles; the console; privacy, own profile, network and server
settings; stop and start; export, passphrase change, removing encryption, import and
deleting all data; voice and video messages (video with `ffmpeg` if installed); and a chat
with 120 unread messages read page by page. Each step prints `[PASS]` or `[FAIL]`.

## Privacy and security notes

* **Stored files.** With "encrypt local files" on (the official default), received and sent
  files are stored encrypted by the core. Pictures shown in the program (in a message or full
  size) are decrypted in memory (`LocalFiles::read`, the core's `chat_read_file`): nothing is
  written. To open a file in another program, this client asks the core for a **decrypted
  copy in `<data>/tmp/open-<file id>/`** (a folder only you can enter). The copies of a
  chat's files are removed when another chat is opened, and all of them when the session
  starts or stops. A picture pasted from the clipboard is written, before sending, to a
  private folder there too. "Save as" writes a decrypted copy where you choose.
* **Typed passphrases.** The unlock, new-database and change-passphrase fields keep what is
  typed in a buffer that is overwritten when the field is emptied or dropped, and hand it on
  as a `Secret` (overwritten when dropped).
* **Database passphrase.** It is never written by this client. It is read from the official
  app's settings only when that app is set to store it. Changing it here (Settings →
  Database) re-encrypts the database through the core. A database exported by the core is a
  zip archive that is not encrypted beyond the database's own encryption, and the program
  says so before exporting. Export is refused while the database still has the random
  passphrase the official app gave it, because nobody could open that archive.
* **Notifications** go to the desktop's notification service over the session bus
  (`org.freedesktop.Notifications`), as the chat's name and what the notification preview
  setting allows of the message (plain, escaped when the service reads markup, up to a length
  limit). Notifications from one chat replace each other instead of piling up; clicking one
  brings the window client's window to the front. They are sent only while the window or
  terminal does not have the focus, and they follow each chat's setting (all, mentions only,
  muted). The terminal client knows about focus only if the terminal reports focus changes.
  Only when there is no session bus at all does the client fall back to `notify-send`, and
  then it shows just "New message": a program's command line can be read by every user of
  the computer (`/proc/<pid>/cmdline`), so no name or text is ever passed that way.
* **Clipboard.** Copied message text goes to the system clipboard, where other programs can
  read it. Without a clipboard tool, the terminal client sends it to the terminal (OSC 52),
  which may pass it on, for example over SSH.
* **Core output.** The terminal client writes what the core prints by itself to
  `~/.local/state/caute/core.log` (up to 512 KB). The window client leaves it on
  standard output and standard error. What the core prints there is up to the core.
* **Developer console.** Raw commands and events are kept in memory only while recording is
  on (`developer.recordConsole`, off by default). They are not written to disk.
* **Network settings** from the official app (SOCKS proxy, private routing and others) are
  applied before the chat starts. With `--data-dir` on another folder they are not, and the
  official defaults are used. This client's own saved network settings
  (`~/.config/caute/preferences.properties`) apply to **every** data folder.
* Opening files and links uses `xdg-open`. Names that `xdg-open` could read as an option are
  refused.

## Install

```
./install.sh                    # cargo build --release, then install into ~/.local
./install.sh --uninstall        # remove what it installed
./install.sh --no-build         # install what is already in target/release ($CARGO_TARGET_DIR)
./install.sh --with-demo        # build with the demo data (--demo); normal installs have none

cargo build --release -p caute-tui -p caute      # system-wide: build as yourself,
sudo PREFIX=/usr/local ./install.sh --no-build            # then install as root
```

The script installs `bin/caute-tui`, `bin/caute`,
`share/applications/caute.desktop` (its `Exec` set to the installed program's full
path), `share/icons/hicolor/scalable/apps/caute.svg` and the same icon as PNG in
48, 64, 128 and 256 px (`share/icons/hicolor/<n>x<n>/apps/caute.png`, for desktops
that do not draw SVG icons) under
`${PREFIX:-$HOME/.local}`, and refreshes the desktop and icon caches when their tools exist.
Running it again replaces the files. As root it refuses to run unless `PREFIX` is given.
Uninstalling leaves settings, logs and all chat data alone.

### AppImage

`packaging/appimage/build.sh` builds one file that holds both programs:

```
packaging/appimage/build.sh                # small; needs the installed official SimpleX app
packaging/appimage/build.sh --with-core    # with the official chat core inside
packaging/appimage/build.sh --container    # compiled on an old system, to run on older distributions
```

It prefers the library of an installed official app over its own copy, because both programs
use the same database. See [packaging/appimage/README.md](packaging/appimage/README.md).

## Not implemented yet

Known gaps, from the code:

* **Calls.** No audio or video calls. An incoming call is shown as a notice ("X is calling
  — calls are not supported in this client yet"), and as a notification while the window or
  terminal is not attended; the core adds the call to the chat as an item (later "missed
  call"). The call is not rejected, as in the classic app. `CallHandler` is the extension
  point (see its documentation).
* **Live messages** (the text sent while typing, `/_send … live=on`). About a day of work:
  composer state, a 3 s timer in the presenter, `Messaging::send_live` / `update_live`.
* **Several attachments at once.** One file per message is attached; the classic app sends
  several as several messages, the text with the first. About half a day (composer list of
  attachments, a send loop in `SendMessage`, multi-select in the file browser).
* **Link previews** when sending a link. The classic app fetches the page itself (in Kotlin,
  through the SOCKS proxy when one is set, unless `PrivacyLinkPreviews` is off). Left out:
  it needs an HTTP client and makes a request to a third party.
* **Per-contact delivery-receipt override** (`ChatSettings.sendRcpts`). The wire type has it;
  about two hours (a `ChatChange` variant, a field on `Chat`, a menu item).
* **Member support chats and admission review** are not shown. Their items are kept out of
  the group's conversation (only the group's row is refreshed); members waiting for review
  are listed as "pending approval".
* **Drafts** are kept as in the classic app: one draft, in memory only, lost on restart. A
  message that could not be sent is kept too and comes back when its chat is opened with an
  empty field.
* **Linked mobile** (using the phone through the desktop), **device migration**.
* **Channels and relays management**.
* **Custom themes and wallpapers.** Only built-in light and dark themes, in the window client.
* **App lock / passcode.**
* **Updater.** Update the official app for a new core and rebuild this program.
* **Voice recording.** Voice messages are received, and an `.m4a` file of at most five
  minutes is sent as a voice message, but nothing is recorded in the program. Audio and video
  are played by the system's default program.
* **Pasting image data** into the window client. The presenter takes it
  (`Intent::PasteImage(bytes)`: a PNG or JPEG is written to a private temporary file and
  attached), but the window's clipboard does not hand image data over yet. A file path or
  `file://` URI on the clipboard is attached. Dropping a file works.
* **Text shaping in the window client.** Arabic, Hebrew and Indic scripts are drawn letter by
  letter, left to right, without joining or reordering. Right-to-left text is not supported.
  Latin, Greek, Cyrillic, CJK and emoji (including flags, skin tones and joined sequences)
  are drawn correctly. The terminal client relies on the terminal.
* **Accessibility.** The window client has no accessibility tree, so screen readers cannot
  read it. The terminal client is plain text in a terminal.
* **Spelling in the terminal client.** The spell checker is wired in and shared, but the
  terminal's message field does not mark words yet.
* **Text selection** in the window client works within one message only, not across several
  messages.
* **Fonts.** Variable fonts are drawn at their default instance, glyphs are not hinted, and
  only the older `kern` table is used for kerning, not `GPOS`. Emoji need a font with PNG
  pictures (`CBDT` or `sbix`); layered vector emoji (`COLR`, `SVG`) are not drawn in colour.
* **Window title on GNOME with Wayland.** The title bar there has its buttons but no text.
* **Wayland app id.** The window client does not set one. On X11 its `WM_CLASS` is the
  program name, `caute`, which matches the `.desktop` file. On Wayland, some
  compositors may not link the window with its menu entry and icon.
* **One window.** No separate windows for chats or images.
* The settings sheet shows the client as `caute` in both front ends.
* Only Linux. The core path, locks and tools are Linux-specific.
* Tested only against chat core 7.1.6. A core of another series than 7.1 is used, with a
  notice at start that it was not tested.

## Known problems

* **An import that fails halfway** can leave a new chat database beside an old agent
  database. The data from before the import stays in the two `.bak` files next to them.
* **Forwarding a message whose file is no longer there** forwards the text and says nothing
  about the file.
* **A message its author deleted** still shows its text, dimmed; the official app hides it.
* **A comment written while forwarding** stays as the draft of the chat the message came
  from, if the forward is left without sending.
* **A very large picture** is decoded on the window's own thread when it is opened full
  size, which can stop the window for a moment.
* **Who reacted:** if one person removes a reaction and another adds the same one at the same
  moment, the names shown stay the old ones until the reactions change again.
* **Wayland** was not tried on a real desktop: hiding to the tray and the start without
  focus were written from the window library's source.

## License

Caute is under the GNU Affero General Public License, version 3 only: see [LICENSE](LICENSE).
The libraries it is built with keep their own licences, listed with their texts in
[THIRD-PARTY-LICENSES.md](THIRD-PARTY-LICENSES.md) (written by `tools/third-party-licenses.py`).

The SimpleX Chat core is not part of this project and is not built in. It is loaded at run
time from the installed official app, and it is under the AGPL-3.0 as well; its source is at
<https://github.com/simplex-chat/simplex-chat>.

The canvas, font lookup, glyph cache and PNG writer in `caute-draw` started as copies from an
earlier program of the same author (MIT OR Apache-2.0).
