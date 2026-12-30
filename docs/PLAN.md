# Lightweight SimpleX Chat client for Linux (Rust: TUI + custom-drawn GUI)

> Written before the code. For the architecture as built, see `docs/ARCHITECTURE.md` and `docs/MANUAL.md`.

## Context

The classic SimpleX desktop client is a JVM/Compose app (about 62,000 lines of UI, 176 core
commands). The goal is a much lighter Linux client with the same functionality, built the way
an earlier program of the same author is: Rust, own CPU-drawn UI (winit + softbuffer + ab_glyph), no toolkit,
no web engine. A terminal UI is wanted as well. Decisions taken:

- Rust, custom UI like that program's, **plus a TUI**. Both sit on one shared, UI-free core.
- **Same data as the classic app** (`~/.local/share/simplex`, prefix `simplex_v1`).
- First: everything about **text chat and file exchange**. Calls are not built now, but the
  architecture must leave a place for them. Linked mobile / device migration and
  channels / relays / moderation tools come later.
- **Clean architecture**: separated layers, interfaces between them, domain models, SOLID,
  and object-oriented design patterns where they solve a real problem (not for their own sake).

Will it be faster? The UI part, yes: expect millisecond start and roughly 15-30 MB, as in
that program, against hundreds of MB for the JVM client. But the Haskell core
(`libsimplex.so`, 61 MB, GHC runtime) is loaded in both cases and will dominate memory and
start-up time; Phase 0 measures this and tunes the runtime heap options. These numbers are
expectations, not measurements.

Facts found (all verified read-only):

- `/opt/simplex/lib/app/resources/libsimplex.so` (installed app **7.1.6**) exports the C API
  (`chat_migrate_init`, `chat_send_cmd`, `chat_recv_msg_wait`, `chat_parse_markdown`,
  `chat_read_file`/`chat_write_file`/`chat_encrypt_file`/`chat_decrypt_file`,
  `chat_resize_image*`, ...) and loads without missing dependencies. `hs_init_with_rtsopts`
  is in `libHSrts-1.0.2_thr-ghc9.6.3.so` beside it.
- Every returned string is malloc'ed by Haskell and must be `free()`d. Responses are
  `{"result":{...}}` or `{"error":{...}}`; events come only from `chat_recv_msg_wait`
  (timeout in microseconds, `""` on timeout). Commands may be sent from any thread.
- Template for a native host: `simplex-chat/packages/simplex-chat-nodejs/cpp/simplex.{h,cc}`
  and `packages/simplex-chat-python/src/simplex_chat/_native.py`.
- Start-up order used by the classic app (`Core.kt:62-180`, `SimpleXAPI.kt:578-611`):
  migrate-init -> `/set file paths {...}` -> `/_files_encrypt on|off` -> `/u` -> `/_operators`
  -> `/_network {...}` -> `/_check running` -> `/users` -> `/_show_address`, `/_ttl`,
  `/_get chats <uid> pcc=on`, `/_get tags <uid>` -> receiver -> `/_start main=on`.
- The database passphrase may not be stored (`StoreDBPassphrase=false`); the new client must
  then ask for it at start. (When it is stored, it is
  Base64 of the key in `EncryptedDBPassphrase` in `~/.config/simplex/settings.properties`.)
- The classic app keeps network settings (SOCKS proxy, private routing, ...) and
  "encrypt local files" in `settings.properties` and pushes them to the core at start. The new
  client must read them, otherwise it would silently run with defaults (e.g. without the proxy).
- Two programs must never open the same database, and the classic app may be running.
- The checkout here is 7.0.4, the installed core 7.1.6: decoding must tolerate unknown fields
  and tags. Reference for types: `apps/multiplatform/.../model/ChatModel.kt`, `SimpleXAPI.kt`
  (`CC.cmdString` 3956-4174, `CR` 6533+), `bots/api/{COMMANDS,EVENTS,TYPES}.md`,
  `apps/multiplatform/spec/api.md`. Message markdown arrives pre-parsed as `formattedText`.

## Architecture

A Cargo workspace. Four layers;
a crate may depend only on layers further in. Crate boundaries make the rule enforceable:
the compiler rejects a wrong dependency.

```
 PRESENTATION      caute-tui (bin)              caute (bin, GUI)
 views, input         |                              |        \
                      |                              |       caute-ui   widgets (composite tree)
                      |                              |       caute-draw canvas, fonts, images
                      \_________  ___________________/
                             caute-presentation      view models + intents, no drawing
                                    |
 APPLICATION                   caute-application     use cases, ports (traits), app state
                                    |
 DOMAIN                         caute-domain         entities, value objects, rules; no IO,
                                                  no JSON, depends on nothing

 INFRASTRUCTURE    caute-gateway   implements the application's ports on the chat core
 (adapters)           |- caute-wire   JSON DTOs + command strings of the core API
                      '- caute-ffi    libsimplex.so binding (the only crate with `unsafe`)
                   caute-platform  preferences, notifications, file opener, clipboard, locks
```

Infrastructure depends on `caute-application` (to implement its traits) and `caute-domain`; nothing
inside depends on infrastructure. The two binaries are the **composition roots**: the only
places where concrete types are chosen and wired together.

### Layers

| Layer / crate | Contents |
|---|---|
| **Domain** `caute-domain` | Entities: `Profile`, `Chat`, `Contact`, `Group`, `Member`, `Message`, `FileTransfer`, `Connection`, `Tag`. Value objects: `ChatRef`, `MessageId`, `MessageContent`, `FormattedText`, `DeliveryStatus`, `Role`, `Reaction`, `TimedTtl`. Rules as methods: may this message be edited / deleted for everyone / moderated by this member, what a role allows, how a file transfer moves between states. Plain Rust types, no serde. |
| **Application** `caute-application` | One use case per type with a single `execute` (`SendMessage`, `EditMessage`, `DeleteMessages`, `React`, `Forward`, `LoadChatPage`, `SearchChat`, `SendFile`, `ReceiveFile`, `CancelFile`, `ConnectByLink`, `CreateInvitation`, `AcceptRequest`, `CreateGroup`, `SwitchProfile`, `StartSession`, ...). The **ports** it needs, as traits (below). `AppState` (chat list, open chat, transfers) changed only by a reducer over domain events, and observable. |
| **Presentation** `caute-presentation` | View models shared by both front ends: `ChatListVm`, `ConversationVm`, `ComposerVm`, `ChatInfoVm`, `NewChatVm`, `SettingsVm`, `UnlockVm`. They take `Intent` values in and expose ready-to-draw state (rows, labels, progress). No terminal, no pixels. |
| `caute-tui`, `caute` | Views only: draw a view model, turn keys / mouse into `Intent`s. `caute-ui` is the GUI's widget set (virtualised list, text field with selection / clipboard / IME, scrollbars, menu, dialog, file chooser); `caute-draw` starts from that program's `fonts` and `render/canvas` code, copied so the project builds on its own. |
| **Infrastructure** `caute-ffi` | `dlopen` libsimplex, `hs_init_with_rtsopts` once (`-A.. -H.. -xn --install-signal-handlers=no`), frees every result. Library path: `--core-lib`, `$SIMPLEX_LIB`, default `/opt/simplex/lib/app/resources/libsimplex.so`. |
| `caute-wire` | serde DTOs for responses / events, command-string builders. Unknown tags decode to `Unknown` with the raw JSON kept. Never leaves the infrastructure layer. |
| `caute-gateway` | Implements the ports on the core; maps DTO <-> domain; receiver thread and command worker thread, so no front end ever blocks. |
| `caute-platform` | `ClassicSettings` (reads `settings.properties`, never writes it), own preferences in `~/.config/caute/`, desktop notifications, opening files, clipboard, instance lock. |

### Ports (interfaces owned by the application layer)

Small and separate, so a use case depends only on what it calls and tests use ten-line fakes:

`Messaging`, `ChatRepository` (list, paging, search), `Contacts`, `Connections`, `Groups`,
`FileTransfers`, `Profiles`, `ServerSettings`, `EventStream` (domain events from the core),
`Markdown`, `LocalFiles` (encrypt / decrypt / thumbnails), `PreferencesStore`,
`PassphraseSource`, `InstanceGuard`, `Notifier`, `FileOpener`, `Clipboard`, `Clock`,
`CallHandler`.

### Patterns, and the problem each one solves here

| Pattern | Where | Why |
|---|---|---|
| Adapter / anti-corruption layer | `caute-gateway` mappers, `ClassicSettings` | The core's JSON changes between versions (7.0 -> 7.1); only the mappers know it. |
| Facade | `caute-ffi::Core` | Hides pointers, `free`, runtime start behind a safe handle. |
| Repository | `ChatRepository` | Chat list and message paging look like a collection; the source is the core's database. |
| Command | `Intent` values from keys / mouse; use-case objects | One set of actions for two front ends, rebindable keys, testable without a UI. |
| Observer | `AppState` subscriptions, `EventStream` | View models redraw only when their part of the state changes. |
| State | session life cycle (`Locked -> Unlocking -> Migrating -> Running -> Stopped`), composer (`New / Reply / Edit / Forward`), file transfer | Each state allows different actions; no flag combinations. |
| Strategy | `Notifier`, `FileOpener`, `PassphraseSource`, message-content renderers per front end | Behaviour chosen at the composition root or per content kind. |
| Factory | DTO tag -> domain variant; `ContentView` per `MessageContent` | One place to add a new message kind. |
| Null object | `NoCalls` (`CallHandler`), `SilentNotifier` | Calls and notifications are optional without `if` checks everywhere. |
| Composite | `caute-ui` widget tree | Layout, hit testing and painting walk one structure. |
| MVVM | `caute-presentation` + views | The TUI and the GUI share all screen logic; each adds only drawing. |

### SOLID in practice

- **S**: a use case does one thing; mapping, state reduction, drawing and IO are separate types.
- **O**: a new message kind, front end, notifier or (later) the call implementation is a new
  type behind an existing trait; existing code is not edited.
- **L**: every port has a real and a fake implementation used interchangeably by the tests.
- **I**: many narrow ports instead of one "chat API" trait with 176 methods.
- **D**: application and presentation define the traits; infrastructure implements them;
  only `main.rs` of each binary names concrete types.

**Calls later:** `caute-wire` already carries the call events and `/_call` commands; the gateway
passes them to `CallHandler`. The first implementation is `NoCalls` (shows "call not
supported"); the later one serves the existing `www/call.html` + `call.js` on localhost and
bridges its JSON, as `CallView.desktop.kt` does. No other crate changes.

## Phases

**0. Spike and measurements.** `caute-ffi` + a `caute-probe` binary: load the core, create a profile
in a temporary folder, run `/version`, print timings and memory, try smaller heap options.
Save real JSON responses as test fixtures. Stop and report if the core cannot be hosted.

**1. Domain, application, gateway.** `caute-domain`, `caute-application`, `caute-wire`, `caute-gateway`,
`caute-platform`. Start-up sequence as above; passphrase asked (or taken from the stored
setting); migration confirmation `"error"` first, an upgrade only after the user agrees;
refusal to start when the classic app holds the data (its single-instance lock and a process
check) and an own lock file.

**2. Presentation + TUI: all of text chat and files.**
- Chat list: unread counts, search, tags / chat lists, favourites, mute, notes to self,
  contact requests (accept / reject), pending connections.
- Conversation: paging and jump to unread, formatted text, mentions, reply, edit, delete
  (for me / for everyone / as moderator), reactions, forward, multi-select, disappearing
  messages, message info and delivery status, search in chat, drafts, mark read / unread.
- Files: send any file or picture (with preview thumbnail), receive, cancel, progress,
  encrypted local files, open in the default program, save as. Voice and video messages are
  received as files and opened in the system player.
- Contacts: one-time link, connect by link (plan -> prepare -> connect), own address and its
  settings, incognito, contact info, security code, alias, preferences, clear / delete chat.
- Groups: create, add members, link, roles, remove / block, leave, profile, preferences,
  welcome message, member info.
- Profiles: list, switch, create, hidden profiles.

**3. GUI.** `caute-draw`, `caute-ui`, then views over the same view models, plus inline pictures,
drag and drop, paste of files and images, light / dark themes, desktop notifications.
`--render out.png` draws a view without a window (as that program does), used for tests.

**4. Remaining parity.** Network and servers (operators, conditions, SMP / XFTP servers, proxy,
private routing), privacy settings, database (change passphrase, export / import, delete
files, message lifetime), app lock, custom themes and wallpapers, tray icon, chat console,
server statistics, voice recording.

**5. Later, as agreed.** Calls (through `CallHandler`), linked mobile and device migration,
channels / relays / member admission / support chats / reports.

## Decisions taken during the build (backend)

- **Settings shared with the classic app.** The classic app keeps network and privacy settings
  in its `settings.properties`; this program reads that file and never writes it. What the user
  changes here is saved in this program's own preferences (`~/.config/caute/`): network
  settings under `network.<classic key name>`, "encrypt local files" under
  `privacy.encryptLocalFiles`, "auto-accept images" under `privacy.acceptImages`, the console
  log under `developer.recordConsole`. At start the order is, key by key: own value if present,
  else the classic app's, else the classic default (`caute-wiring/src/settings.rs`). A setting
  changed here therefore does not change the classic app, and a setting changed in the classic
  app is followed here until the same setting is changed here.
- **The classic app's instance lock.** Besides its own lock file, this program takes the
  classic app's lock (an `fcntl` write lock on byte 0 of `<data>/simplex.started`) and holds it
  while it uses the data, so a classic app started later sees the data in use. That app then
  creates `<data>/simplex.show` to ask "the running copy" for its window and, if nobody removes
  the file within a second, offers to start anyway. This program removes the file at once and
  tells the user through a notification, so the classic app exits quietly
  (`caute-wiring/src/guard.rs`, `caute-ffi/src/record_lock.rs`).
- **Order of messages.** The core keeps a direct chat (and the notes) in the order in which
  items were created on this device and a group in the order of the items' own time; a message
  carries both (`Message::sent_at` to show, `Message::ordered_at` to order by).
- **New database.** A front end may ask `App::unlock().is_new_database()` and call
  `create(Some(passphrase))`; one that does not gets an unencrypted database as before. The
  passphrase is stored nowhere.

- **The core's own printing.** The core sometimes writes to standard output and standard
  error. A front end calls `caute_wiring::capture_core_output()` first thing in `main`, before the
  core is loaded: descriptors 1 and 2 then go to `$XDG_STATE_HOME/caute/core.log`
  (cut back when over 512 KB; nothing but the core's output is ever in it) and the program
  writes to the terminal through the `CoreOutput` it got (`caute-ffi/src/output.rs`,
  `caute-wiring/src/output.rs`). `println!`/`eprintln!` after that call end up in the log.
- **Reports.** The core keeps reports apart from the conversation (`/_get chat #g
  content=report`), for the reporter too. They are listed by the `Reports` port and shown in
  their own sheet: all of them to moderators, a member's own to that member. A chat counts the
  reports that wait (`ChatStats::reports`).
- **Event lines.** The gateway words every item that is not a message in full, as the classic
  app does ("bob left", "Delete for everyone: off"); the member stays the message's sender.
  Nothing downstream adds to or guesses from the text.
- **Opening a chat.** A chat opens where the user left off (`/_get chat … initial=`): around
  its first unread message. Only what is loaded into the conversation is marked read
  (`/_read chat items`); `OpenChat::detached` says that newer messages exist, which
  `LoadNewer` pages in, and while it is set new messages are not appended after the gap.
- **Contact cards.** A contact known only by the address in its profile (the preset "Ask
  SimpleX Team") is shown as a chat prepared for connecting and connected with
  `/_connect contact <user> incognito=… <contact>`.
- **Typed mentions.** `SendMessage` makes every `@name` of a group message a mention when the
  core's markdown reads it as one and exactly one current member has that profile name (the
  name the others know, not a private alias).
- **Voice and video.** An `.m4a` of at most five minutes goes out as a voice message, an MP4
  film as a video message when `ffmpeg` is installed to give its preview frame (optional;
  without it, a file). Lengths are read from the MP4 movie header.
- **Settings per data folder.** Settings that belong to the data (`network.*`, `privacy.*`,
  `developer.*`, anything that changes how the core starts or what it stores) are kept in
  `~/.config/caute/data/<FNV-1a hash of the canonical data path>.properties`; only how
  the program looks and where its dialogs start (`gui.*`, `files.*`, `window.*`) stays in the
  global `preferences.properties` (`caute_platform::RoutedPreferences`). Nothing is written into
  the data folder, which the classic app shares. Nothing was migrated.
- **The classic app's "chat stopped".** On the classic app's data with its `ChatStopped` set,
  the database is opened but the chat is not started: the application lands in `Stopped`
  (the classic app asks before starting). Fed to the application as the read-only preference
  `classic.chatStopped`. The classic app upgrades the database silently unless developer
  tools and "confirm upgrades" are on; this program always asks, deliberately.
- **Notification preview.** "Message text / Contact name / Hidden" (`privacy.notificationPreviewMode`,
  classic key `NotificationPreviewMode`). Without a value here or in the classic app the
  default is the classic Message: notifications go over D-Bus, and the `notify-send`
  fallback sends no content. (It was Hidden while notifications went only through
  `notify-send`, whose command line other local users can read.)

## Known limits of the custom-drawn GUI (stated up front)

- There is no text shaping: Latin, Cyrillic, Greek, CJK and single emoji draw well;
  Arabic, Indic scripts, right-to-left text and joined emoji sequences will not be correct
  until a shaping step is added (possible later behind the existing font traits).
- No accessibility (screen readers), and the text field, menus and file chooser are our own
  code, so they need the most testing. The TUI is unaffected.

## Verification

- `cargo test --workspace` and `cargo clippy --workspace --all-targets`:
  domain rules; use cases and view models against fake ports (no core, no UI); mapper tests on
  recorded JSON fixtures; command-string tests against the strings in `SimpleXAPI.kt`.
- Layering check: `cargo tree` shows `caute-domain` with no dependencies and no inner crate
  depending on `caute-wire`, `caute-ffi`, `caute-gateway` or `caute-platform`; `unsafe` forbidden by lint
  everywhere except `caute-ffi`.
- End to end, **only on temporary data folders** (`--data-dir`): two fresh profiles in two
  processes connect by link, exchange messages, reactions, an edit, a delete, a small file and
  a file over 1 MB (XFTP), a group with both. Needs network access to the SimpleX servers.
- TUI driven in `tmux` with scripted keys and captured screens; GUI through `--render` images
  and a real window run.
- Memory and start-up time from `/proc/<pid>/status` and timings, reported next to the classic
  client's.
- The live database in `~/.local/share/simplex` is not opened during development. The first
  run on it is done by the user, with the classic app closed and a copy of the two `.db`
  files made first.

## Notes for the build

- Crates come from crates.io (ratatui, crossterm, serde, serde_json, libloading, arboard are
  not all in the local cache), so the first build needs network access.
- For type reference at the right version, the checkout can be moved to the `v7.1.6` tag
  (a `git fetch`), or kept at 7.0.4 with tolerant decoding; nothing in `simplex-chat/` is
  modified either way.

## Corrections to the original plan

Written after the build; the sections above are left as they were.

- **The application boundary.** The plan's "views call use cases" was kept loosely: the
  presenter made about 60 calls through `App::ports()`, a third of them changing state. Now
  every state-changing action is a use case, read-only questions go through
  `App::queries()`, and `App::ports()` is private to `caute-application` (`ports_for_tests()`
  for tests). See `docs/ARCHITECTURE.md`, "The application boundary".
- **"State is changed only by the reducer"** was not true: use cases also wrote with
  `Store::update`. Phase changes, the notice, opening and closing a conversation, paging,
  clearing a chat and closing the database are now events (`PhaseChanged`, `Notice`,
  `ChatOpening`, `ChatClosed`, `PageRequested`, `ChatCleared`, `DataClosed`), and
  `Store::update` is gone. Events are no longer only "what happens outside": use cases
  report through the same enum.
- **The frozen contract** of `docs/RULES.md` applied to the parallel build only. It left
  second traits for some concepts (`ProfileControl`, `ChatOpening`) and a deprecated
  `Profiles::set_hidden`, which was removed. `Connections::plan` and
  `PreparedConnections::plan` overlapped; there is now one `plan` (with the link's preview)
  on `Connections`, and `PreparedConnections` only prepares and connects.
- **Marking read.** "Only what is loaded into the conversation is marked read" (decisions,
  above) marked a whole page read on opening. As in the classic app, messages are now read
  when a front end reports them shown (`Presenter::rows_shown` / `messages_shown` →
  `MarkShownRead`).
- **Drafts.** One draft, in memory only, as in the classic app (`ChatModel.draft`,
  `draftChatId`); the build had kept one per chat. A message the core refuses after the
  user went on waits apart from the draft and comes back when its chat is opened with an
  empty field.
- **Pictures shown in the program** are read into memory decrypted (`LocalFiles::read`);
  decrypted copies on disk are made only to open a file in another program, and are removed
  when another chat is opened.
- **Calls.** "The first implementation only declines" was not done: the classic app does not
  decline either. The user is told that a contact is calling and that calls are not
  supported; `CallHandler` stays the extension point.
- **Module names.** Modules and test files named after the round they were written in
  (`more`, `later`, `sheets_more`) were renamed by concept (`chat_details`, `settings`,
  `reports`, `detail_sheets`, `testing/settings.rs`, `testing/reports.rs`,
  `tests/settings_and_details.rs`, `tests/reports_and_reading.rs`).

