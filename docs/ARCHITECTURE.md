# Architecture

This is for developers. The short version, with the crate table and the extension points,
is in the [README](../README.md#architecture). `docs/PLAN.md` is the plan written before the
code. Where the two differ, this file describes the code.

## Layers

```
 front ends       caute-tui            caute (+ caute-ui, caute-draw, caute-font, caute-tray)
                        \                 /
 presentation            caute-presentation            Presenter, view models, Intent
                               |
 application             caute-application             ports, use cases, AppState/Store, App
                               |
 domain                    caute-domain                plain types and rules

 composition    caute-wiring  ->  caute-gateway (-> caute-wire, caute-ffi), caute-platform, caute-spell
```

The rules, enforced by the `[dependencies]` of each crate:

* `caute-domain` has no dependencies at all, not even serde. It holds types and pure
  functions: `Chat`, `Message`, `ChatRef`, `FileTransfer`, `TransferState`, `Role`, the
  ordering key `Message::order_key`, rules such as what may be edited or deleted for everyone,
  and `passphrase_problem`.
* `caute-application` depends only on `caute-domain`. It defines the ports (traits) it needs and
  everything that is true whatever the front end and the backend are. Its boundary is
  `App`: use cases for everything that changes something, `App::queries()` for read-only
  questions. `App::ports()` is private to the crate (tests use `ports_for_tests()`, feature
  `testing`), so the presentation layer cannot call a port at all.
* `caute-presentation` depends only on the two above. It knows nothing of terminals, pixels or
  JSON. Its output is plain data (`ChatListView`, `ConversationView`, `ComposerView`,
  `Modal`, `StatusView`, `Context`), already worded and ordered.
* Infrastructure (`caute-wire`, `caute-ffi`, `caute-gateway`, `caute-platform`, `caute-spell`) implements the ports.
  No inner crate depends on it. JSON types never cross the gateway: `caute-gateway/src/map/`
  turns them into domain types.
* `caute-wiring` is the shared composition root. `caute_wiring::build(&Options, clipboard)`
  returns a complete `caute_application::Ports` on the real core. Each binary's `main.rs`
  chooses between that and `FakeBackend` (`--demo`).
* Only `caute-ffi` may use `unsafe`. Its lint table denies undocumented unsafe blocks.

## Threads

| Thread | Created by | Does |
|---|---|---|
| UI thread | the binary (`run::run` in the terminal client, `caute_ui::run` in the window client) | Waits for input or a wake-up, gives intents to the `Presenter`, calls `Presenter::sync`, draws. It never calls the core |
| `tui-input` | `caute-tui/src/run.rs` `spawn_input` | Blocks in crossterm's `read` and sends input to the UI thread's channel |
| `caute-worker` | `App::new` (`caute-application/src/worker.rs`) | Runs the jobs given to `App::run`, one at a time, in order. Every use case runs here, so the core is called from here |
| `caute-events` | `App::start_event_pump`, started by `Unlock::resume` once the chat runs | Loops on `EventStream::next(5 s)` and calls `App::handle` for each `DomainEvent` |
| guard watcher | `SharedDataGuard` (`caute-wiring/src/guard.rs`) | Every 200 ms, looks for `<data>/simplex.show` created by an official app that started later, deletes it and sends a notification |
| tray | `caute_tray::Tray::start` | One thread per backend (StatusNotifierItem over D-Bus, XEmbed over X11). It sleeps in a blocking read and reports `TrayEvent`s through the window's `Waker` |
| clipboard | `caute/src/clipboard.rs` `SessionClipboard` | Owns the window's clipboard, which belongs to one thread, for copies made on the worker |
| picture loader | `caute/src/pictures.rs` | Reads (through the presenter's `FileReader`, decrypted in memory) and scales pictures stored on this device away from the UI thread |
| notifier | `caute_platform::DesktopNotifier` | `caute-notify` takes notifications from a bounded queue (16; more are dropped, `notify` never blocks) and calls `org.freedesktop.Notifications.Notify` through `caute-dbus`; `caute-notify-read` reads replies and the service's signals (a click calls the hook given by the composition root). Connects on the first notification, again after the bus is lost. `notify-send` only without any session bus, with content-free text, because its command line is public |
| helpers | `caute-platform` | Short threads that wait for `notify-send`, `xdg-open` and clipboard tools, so no zombie processes are left |
| `caute-spell`, `caute-spell-<tag>` | `SpellingDesk` (`caute-application/src/spelling/desk.rs`), when something is first written in the window client | One thread per dictionary loads it and looks words up; the desk's thread hands out the questions and waits with a time limit. All sleep while nothing is asked |
| `script`, `script-read` (two), `script-write`, `script-wait` | `caute_platform::ScriptProcesses`, while a script of the user runs | One thread looks after the run and its time limit; the others each sit in one blocking call (a pipe, the end of the process). None exists while no script runs |
| core-log size | `caute-wiring/src/output.rs` | Every 60 s, cuts `core.log` back when it is over its limit |

The Haskell runtime inside `libsimplex.so` has threads of its own. The core may be called
from any thread.

### The `turn` lock

`App` holds a mutex, `turn`. A job on the worker holds it for the whole job. The event pump
takes it before `Store::dispatch`. The core can report a follow-up to a command (delivery,
file progress) before the command's own result is in the state. Applying them out of order
would lose the follow-up, so an event waits for the job in progress to finish
(`caute-application/src/app.rs`).

Notifications are decided in `App::handle` before the event is applied. A
`MessagesAdded` event produces one `Notifier::notify` per unread message, but only if the
user is not attending (`App::set_attended`, from window focus or terminal focus events) and
the chat's notification setting allows it.

## The application boundary

| What | Where | Rule |
|---|---|---|
| Use cases | `caute-application/src/usecases/<concept>.rs`, built by `App` methods | Everything that changes the core or the state. Checks the domain rule, calls the port, reports the result as a `DomainEvent`. Borrows only its ports |
| Queries | `App::queries()` → `Queries` (`caute-application/src/queries.rs`) | Read-only questions whose answers are not application state (details, settings pages, who reacted, a file's bytes). No method changes anything |
| Ports | `App::ports()`, `pub(crate)` | Only use cases and queries call them. `ports_for_tests()` (feature `testing`) for tests that set up the backend |
| Presenter | `caute-presentation` | The only thing front ends talk to |

One port is handed out on purpose: `Folders` (`caute-application/src/ports/folders.rs`:
`list(&Path) -> Result<Vec<FolderEntry>, String>` with name, `is_dir` and size, `home()`,
`is_dir`, `is_file`). `App::folders()` returns it so the presenter's file browser and `~`
expansion never touch the disk or `$HOME` themselves; it only reads. `caute_platform::LocalFolders`
implements it, `caute_wiring::build` puts it in `Ports`, and `FakeBackend` answers with a small
made-up home folder. Tests pass their own tree with `Presenter::with_folders`.

Use cases are grouped by concept, not by size: one type with `execute`, or a small cohesive
set of methods where the action has a few forms (`ManageAddress { create, delete,
set_auto_accept }`, `GroupMembership { join, leave }`, `ManageGroupLink { create, delete }`,
`ChangeProfile { rename, set_muted }`, `ChangeServers { set_operators, accept_conditions,
save, test }`, `EditTags { create, rename, reorder, delete }`, `DeveloperConsole { send,
clear, record }`, `ChangeNetwork { execute, reconnect, reset_statistics }`). `ChangeChat`
takes a `ChatChange` (favourite, notifications, marked unread, tags): a parameter object for
four settings of one chat row that the core changes with one command; it is deliberate, not
a God object.

Where a use case cannot describe the new state from what the port answered, it reloads the
chat list, with a comment saying why: a new row appears whose title, kind and time only the
core decides (`CreateInvitation`, `Connect`, `PrepareConnection`, `ConnectPrepared`,
`MessageMember`, `CreateGroup`, profile switches). Everything else reports a precise event
(`ChatChanged` with the changed row, `TagsChanged`, `Profiles`, `MessagesRead`, ...).

## State

`caute_application::state`:

* `AppState`: the phase of the session (`Phase`), profiles, the chat list, the open chat
  with its loaded messages (`OpenChat`), transfers and a notice line.
* `AppState::apply(&DomainEvent) -> Changes` is the reducer, and the only code that changes
  the state. Events come from the core (through the gateway) and from use cases, which
  report what they did: a sent message and a received one take the same path, and so do
  the session's phase (`PhaseChanged`), the notice (`Notice`), opening and closing a
  conversation (`ChatOpening`, `ChatClosed`), a page on its way (`PageRequested`), a cleared
  chat (`ChatCleared`) and a closed database (`DataClosed`). `Changes` says which part was
  touched.
* `Store` is the state behind a lock. `dispatch` changes it through the reducer and then
  calls every observer registered with `subscribe(Fn(Changes))`. `take_notice` hands the
  notice line to the presenter (a mailbox; no observer is told). There is no other way in.
* Messages become read when a front end has shown them, as in the classic app: the
  presenter's `rows_shown(range)` (window client: the virtual list's visible rows) or
  `messages_shown(ids)` (terminal: what it drew) runs `MarkShownRead`. Opening or paging a
  chat marks nothing; at the newest message the whole chat is marked read.
* Run grouping is decided once, in `caute-presentation` (`conversation.rs`), for both front
  ends: `continues_run(previous, current)` says whether a message continues the run of the
  one above it (same author, both messages, at most `RUN_GAP_MINUTES` = 5 apart; a date or
  "unread" line passes `None`). Each `MessageRow` carries `run: RunPosition` (`Single`,
  `First`, `Middle`, `Last`), `author` (always filled), `sender` (the name, only where it is
  shown: a member's run start in a group), `show_time` (the time differs from the row
  above in the run), `member` and `avatar` (the member's picture at a run start, from the
  group's members). Because a row's place is in the row, the window client's equality diff
  (`caute/src/rows.rs`) rebuilds exactly the neighbours whose place changed when
  messages are added, loaded above or deleted.
* The window client's appearance (`Presenter::appearance`: interface style, key mode,
  colours; preferences `gui.ui_style`, `gui.key_mode`, `gui.theme`) is offered only by front
  ends that call `Presenter::offer_appearance`; the settings sheet shows the rows only then.
  A change (Settings, a slash command, F8) is an intent like any other; the shell sees the
  new `appearance()` at its next sync and rebuilds what was built for the old one.
* Messages are kept in the core's order (`Message::order_key`: the core's ordering time, then
  the id). A direct chat is ordered by creation on this device, a group by the items' own
  time. `sent_at` is what is shown.

The `Presenter` registers one observer. It sets an atomic "changed" flag and calls the
front end's wake function. The front end's loop then calls `Presenter::sync()`, which copies
a snapshot of the state and refreshes the view models. The observer itself does no work on
the worker or pump thread.

## How an action flows: making a chat a favourite

This follows one small existing feature through every layer.

**1. Input to intent (front end).**

* Terminal: in the chat list, `m` maps to `KeyAction::Do(Intent::ShowChatMenu(None))`
  (`crates/caute-tui/src/keys.rs`, `map_key`, `Context::ChatList`).
* Window: right-click on a row makes the widget emit `Msg::ChatMenu(chat, point)`
  (`crates/caute/src/msg.rs`). `Shell::on_message` turns that into
  `Intent::ShowChatMenu(Some(chat))` (`crates/caute/src/shell.rs`). Keys go through
  `Shell::preview_key` → `keys::map_key` before any widget sees them.

**2. Presenter.** `Presenter::handle(intent)` (`caute-presentation/src/presenter.rs`) routes by
screen. On the main screen with no layer open it calls `handle_main`
(`presenter/main_screen.rs`): `Intent::ShowChatMenu(chat)` → `show_chat_menu`, which pushes
a `Modal::Menu` whose items carry intents. One of them is
`MenuItem::new("Add to favourites", Intent::SetFavorite(chat, true))`
(`presenter/chats.rs`). Choosing it (Enter, a digit, or a click) is `Intent::Activate` or
`Intent::Pick(n)`. `presenter/layers.rs` closes the menu and handles the item's intent:
`Intent::SetFavorite(chat, on)` → `Presenter::set_favorite`.

**3. Use case on the worker.** `set_favorite` does not call the core. It submits a job:

```rust
self.app.run(move |app| app.change_chat().execute(chat, ChatChange::Favorite(on)));
```

`App::change_chat()` builds `usecases::chats::ChangeChat { chats: &*ports.chats, store }`.
It borrows only the port it needs. `ChangeChat::execute` checks that the chat exists, calls
`ChatRepository::set_favorite`, and on success dispatches `DomainEvent::ChatChanged` with the
changed row. An `Err` from any step becomes the state's notice (`App::run`, through
`DomainEvent::Notice`).

**4. Port → gateway → wire → core.** `ChatRepository` is a trait in
`caute-application/src/ports.rs`. On the real backend it is `CoreGateway`
(`caute-gateway/src/chats.rs`): `set_favorite` → `change_settings` reads the chat's current
`wire::ChatSettings`, changes `favorite`, and sends
`commands::set_chat_settings(chat, &settings)`: `/_settings <chat> {...}`, with the settings as JSON
(`caute-wire/src/commands.rs`, with a test of the exact JSON). `CoreGateway::perform` →
`send_raw` → `caute_ffi::Core::send` (`chat_send_cmd`) blocks until the core answers.
`caute_wire::decode` opens the `{"result"}` / `{"error"}` envelope, and an error becomes an
`AppError` through `caute-gateway/src/errors.rs`.

**5. Back to the screen.** `Store::dispatch` → the presenter's observer → the front end's
wake (`Msg::Wake` through `caute_ui::Waker` in the window client; a channel message in the
terminal client). The UI thread calls `Presenter::sync()`. `Presenter::chat_list()` now has
`favorite: true` for the row, and the front end draws it: a ★ in
`caute-tui/src/ui/chat_list.rs`, and in the window `Shell::reconcile_chat_list` changes
only the rows whose view changed (`caute/src/rows.rs`, `view/chat_list.rs`).

**Events from the core** take the other path. `CoreGateway` implements `EventStream::next`
(`caute-gateway/src/session.rs`). It waits in `Core::receive` (`chat_recv_msg_wait`), and
`take_in` maps each JSON event with `map/event.rs` into zero or more `DomainEvent`s. Where a
row must be re-read, it reads it from the database and works through bursts of up to 256
events before reading. The `caute-events` thread calls `App::handle` → (notification) →
`Store::dispatch` → `AppState::apply` → observers → wake → `sync` → redraw.

**Tests for this feature:** `crates/caute-application/tests/usecases.rs` (`ChangeChat` with
`FakeBackend`, including an unknown chat), `caute-wire` (`set_chat_settings` JSON), and
`crates/caute-gateway/tests/e2e.rs` (`set_favorite` on the real core).

## Adding a feature end to end

Use the steps above as a template:

1. **Domain.** Add the data or rule to `caute-domain`, with unit tests. No IO.
2. **Port.** If the core must be asked something new, add a method to the port of that
   concept, or a new narrow trait in `caute-application/src/ports/` and a field to `Ports`.
   During the parallel build the traits were frozen, which is why some concepts have a
   second trait (`ProfileControl` next to `Profiles`, `ChatOpening` next to
   `ChatRepository`); new work extends the existing port instead.
3. **Fake.** Implement it on `FakeBackend` (`caute-application/src/testing/`) so that use cases,
   the presenter, both front ends and `--demo` work without a core.
4. **Use case or query.** For an action: a type in the concept's module of
   `caute-application/src/usecases/`, borrowing only the ports it uses, a constructor method on
   `App`, reporting its result as an event, with tests of the allowed path and the refusal in
   `caute-application/tests/`. For a read-only question: a method on `Queries`.
5. **Wire.** Command builder in `caute-wire/src/commands.rs` (test the exact string against the
   official app's `SimpleXAPI.kt`). Response or event types in `responses.rs` / `model.rs`.
   Unknown tags must keep decoding to `Unknown`.
6. **Gateway.** Implement the port on `CoreGateway` in the matching file and map with
   functions in `map/`, tested on a fixture. Expose it from `CoreGateway::ports`
   (`CorePorts`) and pass it through in `caute_wiring::build`.
7. **Presentation.** An `Intent` variant (`caute-presentation/src/intent.rs`), handling in the
   presenter (`presenter/*.rs`, by concept: `chats`, `messages`, `people`, `groups`,
   `chat_details`, `reactors`, `settings`, `reports`, `layers`, `main_screen`; sheet lines in `sheets`
   and `detail_sheets`), what it shows in a view model, a menu item or a sheet, and
   tests in `caute-presentation/tests/`.
8. **Front ends.** A key in both `keys.rs` maps and in both `HELP` tables if it needs a key.
   Drawing in `caute-tui/src/ui/` and `caute/src/view/`. Tests: the terminal client
   draws into a test buffer (`caute-tui/src/ui/tests.rs`). The window client drives `Shell`
   on a headless `Ui` (`caute/src/tests.rs`) and can be checked visually with
   `caute --demo --render out.png` and the scripted options.
9. **Real core.** A step in `caute-gateway/tests/e2e.rs`.

## Fake backend and fixtures

`caute_application::testing::FakeBackend` (feature `testing`) implements every port in memory.
`FakeBackend::seeded()` and `FakeBackend::demo()` hold a few profiles, chats, messages,
members, pictures and files (`testing/seed.rs`, with names in `testing::ids`). The fake's
ports are in `testing/ports.rs` (session, profiles, chats, messages, people, groups,
platform), `testing/settings.rs` (what a chat allows, members, links, network, servers,
database, privacy, own profile, console) and `testing/reports.rs` (reports, chat opening,
reset). Builder methods set up
special cases: `with_passphrase`, `with_stored_passphrase`, `with_upgrade`,
`with_open_failure`, `held_by` (data in use), `with_step` (how long one step of a transfer, delivery or connection takes). Tests push
events with `push` / `push_after`, fail the next call with `fail_next`, and inspect results
with `messages`, `notifications`, `opened`, `clipboard_text`, `exports` and others. The demo
of both binaries is the same backend, so the demo and the tests show the same data.

`fixtures/core-7.1.6/*.json` are answers and events recorded from the real core 7.1.6.
The gateway's unit tests read them with `include_str!` (for example
`caute-gateway/src/session.rs` reads `migrate_init.json`).

### Recording new fixtures

Always use a new scratch folder. `caute-probe` refuses a folder that already holds a database
(unless `--reuse` is given). The `probe` example refuses the official data folder and opens
every folder with an empty passphrase.

* Start-up answers: `caute-probe --data-dir DIR --fixtures OUT [--start]` saves the answer to
  each start-up command (`version.json`, `users.json`, `get_chats.json`, ...) and every event
  received (`event_NN.json`).
* Anything else: the `caute-gateway` example `probe` runs raw commands on one or more scratch
  cores from a script on standard input:

  ```
  cargo run -p caute-gateway --example probe -- alice=/tmp/fx/a bob=/tmp/fx/b < script
  ```

  Script lines: `NAME /command` sends a command and prints the answer, `NAME !save FILE`
  saves the last answer, `NAME !grab VAR /json/pointer` keeps a value as `$VAR`, and
  `!wait SECONDS` prints the events of every core for that long. Remove the profile data you
  do not want to keep before committing a fixture.
* The developer console in either front end (Settings → Developer console) shows the raw
  commands and events of a running session while recording is on.

## The window client

`caute` has no immediate-mode redraw of everything. `Shell` (`src/shell.rs`) owns the
presenter. `Shell::settle` calls `Presenter::sync` and then `Shell::reconcile`, the one place
that changes the widget tree. It compares the new view models with the last drawn ones
(`Drawn`) and rebuilds only what changed. The two lists change row by row (`src/rows.rs`).
Text fields are kept in step with the presenter's text inputs by `src/text_sync.rs`.

`caute-ui` is a retained widget tree (`Widget<M>`, messages of the application's type `M`).
`Ui` routes input, focus and hover, and tracks damage, so that typing repaints only the
field. When the pointer stays on a zone a widget named (`EventCx::rest_on`), the widget gets
`Event::PointerRest` and the application may answer with `Ui::show_tip`: a painted box, not a
layer, that takes no events and goes at the next input. The names of who reacted use it
(`Intent::HoverReaction`, `Presenter::reaction_tip`). `caute_ui::run` hosts the tree in a winit
window with softbuffer. `Harness` runs the same tree without a window for tests and
`--render`. The window icon is set from `art::window_icon()`;
`art.rs` draws the one icon design (`assets/icon-source.svg`) in code: on a light plate for
the window and launcher, transparent for the tray, with a light grey ramp when the tray's
panel is dark (`caute_tray::IconLook`).
No X11 class or Wayland app id is set explicitly, so winit uses the executable name as
`WM_CLASS` on X11 and sets no app id on Wayland.

### Spell checking

| Piece | Where | Knows |
|---|---|---|
| `DictionarySource`, `Dictionary`, `SystemLanguages`, `PersonalWords`, `NoSpelling` | `caute-application/src/ports/spelling.rs` | what is asked of the system |
| which languages, which parts of a text are words, `SpellingDesk` | `caute-application/src/spelling/` | the rules; threads and time limits |
| `SpellingVm`, the menu, the settings lines, `SpellingIntent` | `caute-presentation/src/spelling.rs`, `presenter/spelling.rs` | what is marked and offered |
| marked ranges, `on_mark`, `replace_range` | `caute-ui` `TextInput` | ranges, nothing of spelling |
| `draw_wave`, `Theme::mark` | `caute-draw` | pixels |
| `HunspellFolders`, `SessionLanguages` | `caute-spell` | Hunspell files, `spellbook`, X11 |

After every intent the presenter compares the composer's text with the one it checked last
(`refresh_spelling`). Words it has judged before come from a bounded memory; the others go
to the desk with an *epoch*, which changes with the languages and the user's words, and
suggestions carry a *ticket*. Answers with an old epoch or ticket are dropped, and an answer is about words, not
places, so a late one cannot mark the wrong part of a text that has changed. The desk wakes
the window only for a word that is wrong or an answer somebody waits for.

`SpellingDesk` limits how long a dictionary may take (30 s to load, 2 s for 64 words, 8 s to
suggest). One that is slower is left behind on its thread and named in the settings: a
broken or malicious `.aff` file can make the engine run for very long
(helix-editor/spellbook issue 22), which is also why words over 30 letters are never asked
and the threads have 16 MB of stack.

A correction is made in the presenter's text and handed to the window as a `TextEdit`
(`take_corrections`), so the field makes the same edit in its own undo history. The caret
goes both ways (`on_caret`, `Shell::pull_caret`), because `]s` moves it from the presenter
and F7 starts from where the field has it. A front end that never calls
`Presenter::offer_spelling` (the terminal client) has no checker and no settings row.

### The user's scripts

| Piece | Where | Knows |
|---|---|---|
| `ScriptFolder`, `ScriptRunner`, `RunningScript`, `NoScripts` | `caute-application/src/ports/scripts.rs` | what is asked of the system |
| `offered`, `read_result`, `still_at`, `ScriptDesk` | `caute-application/src/scripts.rs` | names, what output is accepted, whether the text is still there, one at a time |
| `ScriptIntent`, the list, the folder page, the notices | `caute-presentation/src/scripts.rs`, `presenter/scripts.rs` | what is offered, where a result goes |
| `ScriptDir`, `ScriptProcesses` | `caute-platform/src/scripts.rs`, `scripts/run.rs` | files, permissions, processes |
| `kill_group`, `wait_exited` | `caute-ffi/src/process.rs` | the two system calls `std` lacks |

Only `Presenter::run_script` starts a script, and only an intent of the user reaches it; no
domain event does. A script gets its text on standard input; its arguments are empty and
nothing is added to its environment.

Each script leads a process group of its own. A cancel, the time limit, too much output and
`App::shutdown` kill the group. `wait_exited` waits without collecting the process
(`waitid` with `WNOWAIT`), so its number cannot be given to another process between the wait
and the kill. `caute-platform` holds no `unsafe` and does not depend on `caute-ffi`: the two calls
are handed in by `caute-wiring` as `ProcessCalls`. When the script itself has ended but
something it started still holds its output open, the run waits 300 ms more and then takes
what was printed.

The presenter remembers the chat, the message being edited and the text around the part.
When the script is done, `still_at` finds the part again: the result goes in if it is
untouched, also when text was added before or after it. Otherwise it is held for the F9 list
of that chat. The edit goes to the window as a `TextEdit` through `take_corrections`, like a
spelling correction, and is one step of the field's undo. A front end without an undo (the
terminal client does not call `offer_corrections`) gets an "Undo" entry in the list instead.
Drafts, held results and undo texts are forgotten together (`forget_unsent`) when the profile
changes, and those of a chat are forgotten when that chat is gone from the list.

## The terminal client

`caute-tui` draws with ratatui on crossterm. `run.rs` is the loop: input and wake-ups
arrive on one channel, and the loop sleeps in `recv` (no polling). Keys that arrive in a
burst are taken as pasted text, not commands, when the terminal does not use bracketed
paste. Before the core is loaded, `main` calls `caute_wiring::capture_core_output()`, which
sends file descriptors 1 and 2 to `core.log` and keeps the real terminal for drawing.


## Interface styles, key modes and slash commands

What is shared lives in the presentation layer as data, so that the views stay thin and the
terminal client can adopt it:

| What | Where | Notes |
|---|---|---|
| Style and key mode as settings | `caute-presentation/src/appearance.rs` (`UiStyle`, `KeyMode`, `Appearance`) | Words and labels; the old density preference read as a hint |
| Slash commands | `caute-presentation/src/commands.rs` | A registry (`COMMANDS`: name, argument, help); `parse` (text → `Parsed`), `complete`, `hint`; `Command::intents` maps each to existing intents. The presenter runs them on Enter in the composer (`presenter/main_screen.rs`, `run_command`); Tab completes (`complete_command`) |
| Vim key mode | `caute-presentation/src/keymode.rs` | A pure state machine `step(Pending, KeyPress, Place) -> (Pending, Outcome)`; the mode (NORMAL/INSERT) follows the presenter's focus, so it is never a second truth. `NORMAL_KEYS` is the binding table: dispatch, status-line hints, help and file action letters (`file_letter`) read it. Front ends pass keys described neutrally (`KeyPress`) to `Presenter::press` |
| Status line | `Presenter::status_line()` → `StatusLine` | Mode, pending keys, chat, unread, servers, hints for the context and key mode, clock |
| Chat numbers, kind prefix, short age | `ChatRow::{number, prefix, age}` (`chat_list.rs`), `format::short_age` | `Intent::GoToChat(ChatJump::{Number, Next, Previous})`; stepping onto a request opens it quietly (`presenter/chat_jump.rs`) |
| Day rule with idle time | `Row::Day(DayRule { label, short, idle })` | `format::idle_label`: from 4 hours of silence |
| Short file size | `FileLine::size_short` (`format::short_size`) | `188M`, `2.3M` |
| Grid rules | `caute-presentation/src/grid.rs` | The name column's width (`name_cells`: the longest shown name, 6 to 16), the middle cut (`middle_cut`: first 8, `…`, last 7), the sender colour from the name (`sender_colour`, one of six; `colour_slot(name, 4)` for the four-colour palettes), prompt names (`prompt`: `sam@reading-group`). `MessageRow::{grid_name, name_cells, colour}` carry them per row, so the row diff rebuilds every row when a longer name arrives |
| Button words per key mode | `keymode::ActionWords` (in `StatusLine::words`) | `[+ new]` / `[n]ew`, `[+ attach]` / `[a]ttach`, `submit(action)` → `[send ↵]` / `[↵] send`, `file(action)` → `[open]` / `[o]pen`, `retry` |
| Terminal-worded hints | `keymode::terminal_hints(keys, place)`, `terminal_words`, `normal_prompt_words` (in `StatusLine::terminal_hints`) | Two or three per place and mode (`ctrl+k find`, `gt next chat`) |
| Current message's author | `StatusLine::author` | The full name, for a view that cuts names in its rows |
| New-messages rule | `Row::Unread(UnreadRule { label, short })` | `3 unread messages` / `3 new` |
| Filter words | `ChatListView::filters` | `all unread groups contacts notes`, then `favourites`, `businesses`, tags (only where such chats exist); each with its intent |
| Delivery mark | `DeliveryMark::glyph`, `failed` | `✓` `✓✓` `!` `…`; a failed text message offers `MessageAction::Retry` |
| Send a failed message again | `Message::can_retry` (domain), `usecases::messages::RetrySend` (application, `App::retry_send`) | Sends the same text (as a reply to the same message, with the same timer) and deletes the failed copy for the user |

The terminal client keeps its behaviour: it reads `DayRule::label` and `UnreadRule::label` and
offers no styles or vim mode (it does not call `offer_appearance`). It does use the middle cut
for a sender name too long for its line and `DeliveryMark::glyph` (`!` for a failed message,
whose menu offers "Send again").

In the window client, `crates/caute/src/view/style/` is the seam. `Style` (in
`style/mod.rs`) is a Strategy and an Abstract Factory: one value builds the family of widgets
of the main screen (panes, chat-list rows, conversation rows, header, bars, composer, status
line). `normal` and `minimal` implement it, each in its own module tree; nothing
outside asks which style is in use. `shell.rs` picks the implementation with
`style::for_setting` and the theme with `Theme::of(style.look(), dark)`; on a change it
rebuilds the screen and puts the conversation's top row back. The module doc of
`style/mod.rs` lists the widget ids each style must provide. Layers over the window and the
screens before the chats are shared (`view/layers.rs`, `view/unlock.rs`); they follow the
style through the theme: `Theme::corners` scales every radius (0 in the terminal look),
`Theme::grid` puts all text in the monospace face on a character grid
(`caute_draw::TextOptions::cell`; wide characters take two cells and a glyph from a fallback
font is centred in its cells), and the palette.

The `Style` trait passes the chat list's filters both ways (`chips`: the labelled chips the
normal style draws, and the short `words` the minimal style draws) and asks the
style for the send button's words (`send_label`, by default the composer's action; the
minimal style returns `ActionWords::submit`). The minimal style's `grid.rs` lays a line out in
whole cells; its optional columns have tiers (`optional_at`), so the status line drops the
hints first, then the author, then the key switch, and never the clock. `Ui::find_text`
(caute-ui) finds shown words for the headless tests, which click `[get]`, `[+ attach]`,
`[send ↵]`, the filters and `[+ new]` by what is on screen.

Shared view helpers that every style needs live beside the styles, not in one of them:
`view/formatted.rs` (a message's formatted text as styled runs with its link targets, secret
reveal and search highlights; a style passes only its `Ink`: how links, snippets and small
text look) and `view/person_paint.rs` (the stable person colour of a name, one of four, from
`caute_presentation::grid::colour_slot`). No style imports
another style's modules.

Patterns, where they solve something and where to find them:

| Pattern | Where | Why |
|---|---|---|
| Strategy + Abstract Factory | `view/style/mod.rs` (`Style`, `for_setting`) | one value builds a consistent family of screen parts; the shell never asks which style is in use |
| State | `caute-presentation/src/keymode.rs` (`step`), composer modes in `composer.rs` | the vim NORMAL/INSERT and pending-key state is a pure, tested machine; the mode follows the presenter's focus |
| Command + registry | `caute-presentation/src/commands.rs` (`COMMANDS`), `keymode.rs` (`NORMAL_KEYS`) | one table drives dispatch, completion, hints, the action letters and help |
| Observer | the store's `subscribe` (caute-application) wakes the presenter; the shell reconciles the appearance (`caute/src/appearance.rs`) by comparing the presenter's `Appearance` with the one it drew | a setting change reaches every view through one path |
| Composite | `caute-ui` widget tree (`Widget::for_each_child`) | every screen part is a widget of widgets |
| Null object | a style without a part returns an empty widget (`spacer`) instead of making the shell branch: `list_empty("")`, a closed composer without a prompt; the minimal style's header simply ignores the avatars it is given | the shell fills every slot the same way for every style |

Considered and rejected: a per-style "row renderer" trait inside each style (one
implementation each, no test seam); a theme-switch observer list in `caute-ui` (the reconcile
comparison already covers it, with one call site).

The status-line clock is the one timer of an idle window: `presenter/status_clock.rs` says
when the next minute starts; the shell asks `caute-ui` for a timer then (`Ui::request_timer`,
`Ticker`) and on the tick repaints only the status line, so an idle window wakes once a minute.

A third style touches: a new module under `view/style/`, a `UiStyle` variant (with its word
and label), one arm in `for_setting`, and, if it wants its own palette, a `Look` in
`caute-draw/src/theme.rs`.

## Fonts

Two crates with one border between them:

* `caute-font` reads a font file and fills outlines. It has no dependencies and knows neither
  the program nor which font is wanted. `Face<D>` holds the file's bytes (`D: AsRef<[u8]>`) and
  the positions of its tables, checked once when it is opened; each table has its module.
  Outlines go to an `OutlineSink`; `Outline` keeps one in a buffer that is reused, and
  `Rasterizer` fills it. So the reader and the filler do not know each other.
* `caute-draw/src/fonts` chooses. `FontLocator` finds files, `FontSet` loads faces, falls back to
  other fonts, imitates bold and italic, applies emoji ligatures and keeps the caches. The rest
  of the program sees only `FontMetrics` and `GlyphSource`.

**Why our own.** `ttf-parser`, under `ab_glyph`, is no longer maintained (RUSTSEC-2026-0192),
and only a small part of a font library is needed.

**Fonts are not trusted.** Release builds abort on a panic, so `caute-font` must not panic. Reads
are bounds-checked and return `Option`, positions are added with saturating arithmetic, and
lints deny indexing, unchecked arithmetic and `unwrap` in it. `limits.rs` bounds the work per
glyph, nesting, pictures and ligatures. `tests/damage.rs` checks it on damaged fonts; for longer:

```
CAUTE_FONT_DAMAGE_SECONDS=600 cargo test --release -p caute-font --test damage -- --ignored --nocapture
```

**Same result as before.** The reader was compared with `ab_glyph` and `ttf-parser` on some
2,900 faces. `tests/golden.rs` keeps digests of four of them, for the versions of the fonts it
names. Curves are divided into as many lines as before on purpose: finer ones would change
the look of all text a little.

**`GPOS` is read but not used.** The old code kerned with the `kern` table alone, which many
modern fonts no longer have. `Face::pair_positioning` reads the newer table; using it in
`FontSet` would tighten text in those fonts and move line breaks, so it is a separate decision.

**No title text on GNOME's Wayland.** winit draws window title bars itself on Wayland desktops
that do not (GNOME), through `sctk-adwaita`, which would write the title with `ab_glyph` and
`ttf-parser`. The feature `wayland-csd-adwaita-notitle` leaves out both crates and the text; the
bar and its buttons stay. Other desktops, and X11, draw the title themselves.
