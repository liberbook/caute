# 7. *Progetto*: interaction (design: sequence diagrams)

Book: the *interazione* dimension (p. 54-77). The book uses sequence diagrams but warns that they
are "too low-level" for interaction between different kinds of entity. They cannot reliably pair
a reply with its request, and they need lost/found tricks for asynchronous 1-n interaction
(p. 64-77). Following that warning, each diagram below states **on which thread** each
participant runs, and marks asynchronous hand-offs (queues, condition variables, wake-ups) with
dashed open arrows (`--)`) and a note. Solid arrows (`->>`) are synchronous calls. Names are real
functions on `master`.

Every flow below crosses the layers in the same order:

> input → `Intent` → `Presenter` → `App::run` (worker thread) → use case → port → `CoreGateway`
> → `caute_ffi::Core` → core

and back:

> core → receiver thread → `map/` → pending queue → `caute-events` pump → `App::handle` →
> `Store::dispatch` → `AppState::apply` → observer → wake → `Presenter::sync` → redraw

## 7.1 Threads and the `turn` ordering (concurrency view)

| Thread | Created by | Runs | Calls the core? |
|---|---|---|---|
| UI thread | binary: `run::run` (terminal), `caute_ui::run` (window) | input → `Presenter::handle`, `Presenter::sync`, drawing | never |
| `tui-input` | `caute-tui/src/run.rs` `spawn_input` | blocks in crossterm `read`, sends `UiEvent::Input` to the UI channel | no |
| `caute-worker` | `App::new` → `Worker::spawn` (`caute-application/src/worker.rs`) | every job given to `App::run`, one at a time, in order: all use cases and queries | **yes** (commands) |
| `caute-events` | `App::start_event_pump` (from `Unlock::resume`) | `EventStream::next(5 s)` → `App::handle` | no (reads the gateway's queue) |
| `caute-core-events` | `CoreGateway::start_receiver` (`caute-gateway/src/gateway.rs`), when the database opens | `Core::receive` (`chat_recv_msg_wait`, 1 s), `take_in` → `absorb` → queue. Reads chat rows when an event changes one | **yes** (receive, and row reads) |
| GHC runtime threads | `libsimplex.so` | the core itself | |
| guard watcher | `SharedDataGuard` (`caute-wiring/src/guard.rs`) | watches `<data>/simplex.show` | no |
| `caute-notify`, `caute-notify-read` | `DesktopNotifier` (`caute-platform`) | D-Bus `Notify` from a bounded queue (16), and replies and click signals | no |
| tray threads | `caute_tray::Tray::start` | StatusNotifierItem (D-Bus) and XEmbed (X11) backends, reporting `TrayEvent` through the window's `Waker` | no |
| clipboard | `caute/src/clipboard.rs` `SessionClipboard` | owns the window clipboard for copies made on the worker | no |
| picture loader | `caute/src/pictures.rs` | decrypts and scales pictures off the UI thread | no (reads files through `FileReader`) |
| single-instance listener | `caute/src/instance.rs` | accepts `show` from a second start | no |
| helpers, core-log trimmer | `caute-platform`, `caute-wiring/src/output.rs` | wait for `xdg-open`/`notify-send`; trim `core.log` every 60 s | no |

`docs/ARCHITECTURE.md`'s thread table omits `caute-core-events`, the gateway's own receiving
thread. The `caute-events` pump does not call the core. It waits on the gateway's condition
variable (`CoreGateway::wait_pending`), which `caute-core-events` fills.

**The `turn` mutex** (`App::turn`, `caute-application/src/app.rs`): a job holds it for its whole
run (`App::run`), and the pump takes it before applying an event (`App::handle`). The core can
report a follow-up to a command (delivery, file progress) before the command's own result is in
the state. Because of `turn`, such an event waits until the job that sent the command has
dispatched its result.

```mermaid
sequenceDiagram
    autonumber
    participant W as caute-worker (job)
    participant T as App.turn (Mutex)
    participant S as Store
    participant P as caute-events (pump)
    participant G as CoreGateway queue
    W->>T: lock (App::run)
    W->>G: Messaging::send via core
    Note over G: caute-core-events queues a delivery event for the new message
    P->>G: EventStream::next(5 s)
    G-->>P: MessageChanged (delivery)
    P->>T: lock (App::handle) blocks
    W->>S: dispatch(MessagesAdded)
    W->>T: unlock (job ends)
    T-->>P: lock acquired
    P->>S: dispatch(MessageChanged)
    Note over S: message exists, so its delivery mark is applied, not lost
```

## 7.2 Start-up and unlock

```mermaid
sequenceDiagram
    autonumber
    actor U as User
    participant M as main.rs (UI thread)
    participant Wr as caute_wiring
    participant Pr as Presenter
    participant A as App
    participant Wk as caute-worker
    participant Ul as Unlock
    participant Gd as SharedDataGuard
    participant GW as CoreGateway
    participant C as caute_ffi Runtime/Core
    M->>Wr: capture_core_output()
    M->>Wr: build_with(options, clipboard, hooks)
    Wr-->>M: Ports
    M->>A: App::new(ports)
    Note over A: spawns caute-worker
    M->>Pr: Presenter::new(app, clock, wake)
    Pr->>A: store().subscribe(observer)
    M->>Pr: start()
    Pr->>A: unlock().is_new_database()
    Pr-)Wk: App::run(Unlock.execute(None, false))
    Wk->>Ul: execute(passphrase, allow_upgrade)
    Ul->>A: dispatch PhaseChanged(Unlocking)
    Ul->>Gd: InstanceGuard::acquire()
    Ul->>GW: Session::open(passphrase, allow_upgrade)
    GW->>C: Runtime::load, Runtime::open(prefix, key, confirm)
    C-->>GW: Opened{report, core}
    GW->>C: /set file paths, /_files_encrypt, /u
    GW-->>Ul: OpenOutcome::Opened
    Ul->>GW: Profiles::list()
    Ul->>A: dispatch Profiles(profiles)
    Ul->>Ul: resume()
    Ul->>A: load_chat_list().execute() then dispatch ChatList
    Ul->>A: start_event_pump()
    Note over A: spawns caute-events
    Ul->>GW: Session::start() sends /_network then /_start
    Ul->>A: dispatch PhaseChanged(Running)
    A--)Pr: observer sets changed, calls wake
    M->>Pr: sync()
    M->>U: main screen with chat list
```

Alternatives (see [08-design-behaviour.md](08-design-behaviour.md#81-session-phase)):

- `OpenOutcome::WrongPassphrase`: `guard.release()` and `PhaseChanged(WrongPassphrase)`. The
  presenter shows the prompt again, and the user's passphrase comes back through
  `Unlock::execute_secret`.
- `UpgradeNeeded`: the user agrees, and the next call sets `allow_upgrade`.
- No active profile: `PhaseChanged(NoProfile)`, then `CreateProfile` and `Unlock::resume`.
- `classic.chatStopped`: `PhaseChanged(Stopped)` without `Session::start`.

## 7.3 A key press to a change in the core and back (favourite a chat)

This is the flow `docs/ARCHITECTURE.md` describes, with the real names.

```mermaid
sequenceDiagram
    autonumber
    actor U as User
    participant K as keys::map_key (UI)
    participant Pr as Presenter (UI)
    participant A as App
    participant Wk as caute-worker
    participant UC as ChangeChat
    participant GW as CoreGateway
    participant C as Core
    participant S as Store
    U->>K: key m in chat list
    K-->>Pr: handle(Intent::ShowChatMenu(None))
    Pr->>Pr: handle_main, then show_chat_menu pushes Modal::Menu
    U->>K: Enter on "Add to favourites"
    K-->>Pr: handle(Intent::Activate)
    Pr->>Pr: handle_layer closes menu, item Intent::SetFavorite(chat, true)
    Pr-)Wk: App::run(change_chat().execute(chat, ChatChange::Favorite(true)))
    Wk->>A: change_chat()
    A-->>Wk: ChangeChat{chats, store}
    Wk->>UC: execute(chat, Favorite(true))
    UC->>S: read: chat exists?
    UC->>GW: ChatRepository::set_favorite(chat, true)
    GW->>C: send /_settings chat with JSON (send_raw, chat_send_cmd)
    C-->>GW: {"result": ...}
    GW-->>UC: Ok
    UC->>S: dispatch(ChatChanged(row))
    S->>S: AppState::apply returns Changes{chat_list}
    S--)Pr: observer sets changed, calls wake()
    Pr->>Pr: sync() takes snapshot, refreshes ChatListVm
    Pr-->>U: row drawn with a star
```

If any step returns `Err`, `App::run` dispatches `DomainEvent::Notice(error)` and the status
line shows it. In the window client, input arrives as `Msg` on the `caute_ui` loop.
`Shell::preview_key` → `keys::map_key` → `Intent`, and a click goes through
`Shell::on_message`. The redraw happens in `Shell::settle` → `Presenter::sync` →
`Shell::reconcile`.

## 7.4 An event from the core to the screen (a message arrives)

```mermaid
sequenceDiagram
    autonumber
    participant C as Core
    participant R as caute-core-events
    participant GW as CoreGateway
    participant Mp as map event::translate
    participant P as caute-events pump
    participant A as App::handle
    participant N as Notifier
    participant S as Store
    participant Pr as Presenter (UI)
    R->>C: receive(1 s) via chat_recv_msg_wait
    C-->>R: JSON newChatItems
    R->>GW: take_in(core, event)
    GW->>Mp: absorb: caute_wire::decode, translate(response)
    Mp-->>GW: Outcome::Messages, ChatRow
    loop up to BURST = 256 waiting events
        GW->>C: receive(1 ms)
    end
    GW->>GW: announce_rows (re-reads chat rows), queue with owner profile
    GW--)P: wake.notify_all (Condvar)
    P->>GW: EventStream::next(5 s) via wait_pending
    GW-->>P: MessagesAdded{chat, messages}
    P->>A: handle(taken_for, event)
    A->>A: lock turn, drop if profile changed
    alt user not attending
        A->>N: notify(title, text) for each unread message the chat notifies
    end
    A->>S: dispatch(event)
    S->>S: AppState::apply adds messages, preview, counters, order
    S--)Pr: observer sets changed, wake
    Pr->>Pr: sync()
```

Events of another profile are dropped twice. The gateway's `pop` drops any event queued for a
user that is no longer active. `App::handle` drops any event whose active profile changed after
it was taken (`taken_for`). The exceptions are program-wide events: `Network`, `Problem`,
`IncomingCall`, `ProfileMessages`.

## 7.5 Sending a file and following its progress

```mermaid
sequenceDiagram
    autonumber
    actor U as User
    participant Pr as Presenter (UI)
    participant Wk as caute-worker
    participant SM as SendMessage
    participant GW as CoreGateway
    participant C as Core
    participant P as caute-events pump
    participant S as Store
    U->>Pr: choose file in FileBrowser, Intent attaches it
    U->>Pr: send (Activate in composer)
    Pr->>Pr: send() calls ComposerVm::take_outgoing, Outgoing{attachment}
    Pr-)Wk: App::run(send_message().execute(chat, outgoing))
    Wk->>SM: execute
    SM->>S: read Chat::can_send()
    SM->>GW: Messaging::send(chat, outgoing)
    GW->>GW: store_picture or store_outgoing (copy into files folder, thumbnail, voice and video length)
    GW->>C: /_send chat json [ComposedMessage{file_source, msg_content}]
    C-->>GW: newChatItems
    GW-->>SM: Vec of Message, file state Waiting
    SM->>S: dispatch(MessagesAdded)
    loop while bytes flow
        C--)P: sndFileProgressXftp via receiver and map
        P->>S: dispatch(FileProgress{state: Running{done, total}})
    end
    C--)P: sndFileCompleteXftp
    P->>S: dispatch(MessageChanged) with state Complete
```

Receiving is symmetrical. `ReceiveFile::execute` checks `FileTransfer::can_receive`, calls
`FileTransfers::receive` (`commands::receive_file`, with the "encrypt local files" setting),
then dispatches `FileProgress{state: Waiting}`. The core then reports `rcvFileProgressXftp`
and `rcvFileComplete`.

## 7.6 Profile switch, with isolation of events

```mermaid
sequenceDiagram
    autonumber
    participant Pr as Presenter (UI)
    participant Wk as caute-worker
    participant SP as SwitchProfile
    participant GW as CoreGateway
    participant S as Store
    participant P as caute-events pump
    Pr-)Wk: App::run(switch_profile().execute(target, password))
    Note over Wk: job holds App.turn
    Wk->>SP: execute
    SP->>GW: Profiles::switch(profile, password)
    GW->>GW: remove_decrypted_copies
    GW->>GW: /_user command then set_active_user drops pending events of old profile
    SP->>S: dispatch(ChatClosed)
    SP->>GW: Profiles::list()
    SP->>S: dispatch(Profiles)
    SP->>GW: ChatRepository::chats(profile)
    SP->>S: dispatch(ChatList)
    Note over P: an event taken before the switch waits on turn
    P->>P: handle: active profile differs from taken_for, event dropped
```

Test: `crates/caute-application/tests/isolation.rs`,
`an_event_of_the_previous_profile_is_not_applied_after_a_switch`.

## 7.7 Shutdown

```mermaid
sequenceDiagram
    autonumber
    actor U as User
    participant M as main.rs (UI thread)
    participant A as App
    participant Wk as caute-worker
    participant GW as CoreGateway
    participant C as Core
    participant P as caute-events pump
    participant Gd as SharedDataGuard
    U->>M: Quit (Intent::Quit, tray Quit, or CloseDecision::Quit)
    M->>M: front-end loop ends (should_quit, or caute_ui::run returns)
    M->>A: shutdown()
    A->>A: stopping = true
    A->>Wk: Worker::finish() drains queued jobs and joins
    A->>GW: Session::stop()
    GW->>C: /_stop
    GW->>GW: set_core(None) stops caute-core-events
    GW->>C: close_store()
    A->>P: join (pump sees stopping)
    A->>Gd: InstanceGuard::release()
    Note over Gd: classic lock and own lock file released
```

The window client also drops its single-instance socket before `app.shutdown()`
(`caute/src/main.rs`).
