# 10. Design patterns catalogue

Book: "I (design) pattern" (p. 86-92) and "Sviluppo top-down" (p. 123-128). A pattern names a
problem, its forces and a solution. Patterns come at three levels: *architectural pattern*
(subsystems and their relations), *design pattern* (refines a subsystem without changing the
overall structure), and *idiom* (p. 88-89). The book's reference system is POSA4 and its 13
problem areas (p. 90-91). The book's chain of design questions leads to Layers, Domain Model,
Explicit Interface, Encapsulated Implementation, Broker and MVC/PAC (p. 124-128).
`docs/PLAN.md` asked for "patterns where they solve a real problem (not for their own sake)".

Each entry below was checked in the code on `master`. "Participants" names real types, and
"Evidence" gives the file.

## 10.1 Architectural patterns

| Pattern | Problem it solves here | Participants | Evidence |
|---|---|---|---|
| **Layers** (POSA4, book p. 124-125) | Keep domain and screen logic independent of the chat core and of the UI technology | crates `caute-domain` ← `caute-application` ← `caute-presentation` ← front ends; adapters implement the inner ports | `Cargo.toml` of each crate, [05-design-layers.md](05-design-layers.md) |
| **Domain Model** (POSA4, p. 125) | Rules such as "what may be edited or deleted for everyone", "who may moderate", ordering | `Message`, `Chat`, `Role`, `FileTransfer`, `GroupPreferences` | `caute-domain/src/*.rs` |
| **Explicit Interface + Encapsulated Implementation** (POSA4, p. 126) / **Ports and Adapters** | A use case must not depend on how the core is reached. Tests and the demo need another backend | 40 port traits; `CoreGateway`, platform adapters, `FakeBackend` | `caute-application/src/ports.rs`, `ports/*.rs` |
| **Model–View–ViewModel / Presentation Model** (the book offers MVC and PAC, p. 128) | Two front ends with the same screen logic. Views must stay current with lower layers | `Presenter`, `ChatListVm`, `ConversationVm`, `ComposerVm`, `Modal`; views in `caute-tui/src/ui`, `caute/src/view` | `caute-presentation/src/presenter.rs` |
| **Unidirectional data flow (Reducer + Store)**, an idiom from Elm/Redux | One place where state changes. Events from the core and from use cases are treated alike | `DomainEvent`, `AppState::apply`, `Store::dispatch` | `caute-application/src/state.rs`, `events.rs` |
| **Active Object** (POSA2; POSA4 concurrency) | The UI thread must never block on the core. Commands must run in order | `App::run`, `Worker` (queue + one thread), jobs as closures | `caute-application/src/app.rs`, `worker.rs` |
| **Composition Root / Dependency Injection** (book p. 28-29: constructor injection) | Only one place may name concrete infrastructure types | `caute_wiring::build_with`, each `main.rs`, `App::new(ports)` | `caute-wiring/src/lib.rs` |

The **Broker** of the book's chain (p. 127) is not used. The system is concentrated in one
process, as the book's own example assumes (p. 152), so there is no remote communication to hide.

## 10.2 Design patterns (GoF and POSA)

| Pattern | Problem | Participants (roles) | Evidence |
|---|---|---|---|
| **Facade** | Hide the core's C API (pointers, `free`, GHC runtime start) | Facade `Runtime`, `Core`; subsystem `libsimplex.so` | `caute-ffi/src/lib.rs`, `runtime.rs` |
| **Facade** | One entry to the application layer for the presenter | Facade `App`; subsystem use cases, `Store`, `Worker`, ports | `caute-application/src/app.rs` |
| **Adapter** (object adapter) / **anti-corruption layer** | The core's JSON and command strings change between versions. Only the gateway may know them | Target: port traits. Adapter: `CoreGateway`. Adaptee: `Core` + `caute-wire`. Mappers in `map/` | `caute-gateway/src/*.rs`, `map/*.rs` |
| **Adapter** | Desktop services behind ports | `DesktopNotifier` (D-Bus), `SystemOpener` (`xdg-open`), `CommandClipboard`, `Osc52Clipboard`, `FilePreferences`, `ClassicSettings` (`PassphraseSource`) | `caute-platform/src/*.rs` |
| **Repository** | The chat list and message pages behave like a collection whose source is the core's database | `ChatRepository`, `ChatOpening`, `Reports` | `caute-application/src/ports.rs`, `ports/paging.rs` |
| **Command** | One set of user actions for two front ends. Rebindable keys. Testable without a UI | `Intent` (157 variants), `MenuItem` carrying an `Intent`, `KeyAction::Do(Intent)`; invoker `Presenter::handle` | `caute-presentation/src/intent.rs`, `modal.rs`, both `keys.rs` |
| **Command** | Each user action in the application layer is one object | 68 use-case types with `execute`, built by `App` methods | `caute-application/src/usecases/*.rs` |
| **Observer** | Views redraw when the state changes, without polling | Subject `Store` (`subscribe`, `announce`); observer closure registered by `Presenter::new` (sets a flag and calls `wake`); `Changes` says what was touched | `state.rs`, `presenter.rs` |
| **Decorator** | Add behaviour to a port implementation without changing it | `SharedDataGuard` around `InstanceGuard` (`DataLock`); `LayeredPreferences` around `Preferences`; `SavedNetwork` around the gateway's `NetworkControl` | `caute-wiring/src/guard.rs`, `settings.rs` |
| **Composite** | Layout, hit testing and painting over one tree | `Widget<M>` trait; containers in `layout.rs` (`column`, rows); leaves `Label`, `TextField`, ... | `caute-ui/src/core.rs`, `layout.rs` |
| **Composite** (of stores) | Some preferences are global, others per data folder | `RoutedPreferences` holding two `Preferences` | `caute-platform/src/preferences.rs` |
| **Null Object** | Calls and notifications are optional without `if` checks | `NoCalls` (`CallHandler`), `SilentNotifier` (`Notifier`), `NoSpelling` (`DictionarySource` and its companions), `NoScripts` (`ScriptFolder`, `ScriptRunner`), `NoClipboard` | `caute-application/src/ports.rs`, `caute-wiring/src/lib.rs` |
| **Strategy** | Behaviour chosen at the composition root | `Clipboard` (`CommandClipboard`, `Osc52Clipboard`, `SessionClipboard`, `NoClipboard`); `Notifier` falls back from D-Bus to `NotifySend`; `ClassicAppProbe` (`ProcessScan`, `LockTableProbe`) | `caute-wiring/src/lib.rs`, `caute-platform/src/notifier.rs`, `classic_probe.rs` |
| **State** (*Methods for States*, book p. 127) | Each state allows different actions, with no flag combinations | `Phase` → `Presenter::screen` and `handle`; `ComposerMode` → `Presenter::send`; `UnlockStage` → `handle_unlock`; `TransferState` with `can_receive` / `can_cancel` | [08-design-behaviour.md](08-design-behaviour.md) |
| **Factory method** (mapping functions) | One place turns a core tag into a domain variant | `map::file::state`, `map::chat` (connection stage), `map::event::translate` | `caute-gateway/src/map/*.rs` |
| **Mock object / Test double** (book p. 175) | Test every layer without the core | `FakeBackend` (all ports), `FakeFolders`, `caute_dbus::testing::FakeBus`, `Harness` | `caute-application/src/testing/`, `caute-presentation/src/files.rs`, `caute-dbus/src/testing.rs`, `caute-ui/src/harness.rs` |
| **Wrapper Facade** (POSA2) | Safe RAII handles over OS calls | `RecordLock` (`fcntl`), `FolderWatch` (inotify), `OutputCapture` (dup of fds) | `caute-ffi/src/*.rs` |
| **Producer–consumer with monitor** (POSA2 *Monitor Object*) | The receiver thread produces events, the pump consumes them, and nothing polls | `CoreGateway::memory` (`Mutex`) + `wake` (`Condvar`), `queue_global`, `wait_pending` | `caute-gateway/src/gateway.rs` |
| **Mailbox** | Answers of queries are not state, but must reach the UI thread | `Inbox::post(Reply)`, emptied by `Presenter::sync` | `caute-presentation/src/presenter.rs` |
| **Parameter Object** | Four settings of a chat row that the core changes with one command | `ChatChange` for `ChangeChat` | `caute-application/src/usecases/chats.rs` |

## 10.3 Planned patterns that are not in the code

| Planned in `docs/PLAN.md` | Finding |
|---|---|
| Factory `ContentView` per `MessageContent` | No `ContentView` type exists. Message content is turned into rows by `conversation.rs` (presentation), and each front end draws `MessageRow`s with a `match`. |
| Observer on `EventStream` | `EventStream` is pulled (`next(timeout)`) by the pump, not observed. Observer is used on `Store` only. |
| `Clock` port | Not present. Time zone and "now" come from `ClockInfo`, a value given to the presenter by the front end (`ClockInfo::now(zone)`, with a `TimeZone` that knows the offset of each date). |
| Strategy for "message-content renderers per front end" | Not a separate abstraction: each view module draws rows. |
