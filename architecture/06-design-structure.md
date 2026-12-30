# 6. *Progetto*: structure per layer (design: class diagrams)

Book: the *struttura* dimension (p. 42-54): class diagrams for the parts of each layer. The design
step after Layers splits each layer into **domain objects** (Domain Model pattern) and separates
each part's **Explicit Interface** from its **Encapsulated Implementation** (p. 125-127). A
behaviour is always attached to a structural element (p. 39).

Each diagram covers one layer or one subsystem. Patterns are marked with a note naming the
pattern and its role (catalogue: [10-patterns.md](10-patterns.md)). The legend is in
[README.md](README.md#legend). All files are under `crates/`.

## 6.1 Control: the ports (contracts) and their implementers

`caute-application` declares **40 port traits**, in `ports.rs` and `ports/*.rs`. All are
`Send + Sync` and are held as `Arc<dyn Trait>` in the struct `Ports` (`app.rs`). Three kinds of
implementer exist: `CoreGateway` (one object implementing 29 ports on the chat core), platform
adapters, and `FakeBackend` (all 36).

### 6.1.1 Engine ports (a selection) and their implementers

```mermaid
classDiagram
    direction TB
    class Session {
        <<port>>
        +open(passphrase, allow_upgrade) Result~OpenOutcome~
        +start() Result
        +stop() Result
        +version() Result~String~
    }
    class EventStream {
        <<port>>
        +next(timeout) Result~Option~Occurrence~~
    }
    class ChatRepository {
        <<port>>
        +chats(profile) Result~Vec~Chat~~
        +messages(chat, page) Result~Vec~Message~~
        +mark_messages_read(chat, ids) Result
        +set_favorite(chat, favorite) Result
    }
    class Messaging {
        <<port>>
        +send(chat, message) Result~Vec~Message~~
        +edit(chat, message, text) Result~Message~
        +delete(chat, messages, mode) Result
        +react(chat, message, reaction, add) Result
    }
    class FileTransfers {
        <<port>>
        +receive(file) Result
        +cancel(file) Result
    }
    class Profiles {
        <<port>>
        +list() Result~Vec~Profile~~
        +switch(profile, password) Result~Profile~
    }
    class Connections {
        <<port>>
        +plan(profile, link) Result~PlannedLink~
        +connect(profile, link, incognito) Result
        +accept(request, incognito) Result
    }
    class CoreGateway {
        <<adapter>>
        caute-gateway gateway.rs
        +new(config) Arc~CoreGateway~
        +ports() CorePorts
    }
    class FakeBackend {
        <<fake>>
        caute-application testing
        +seeded()$ FakeBackend
        +demo()$ FakeBackend
        +push(event)
        +fail_next(error)
    }
    Session <|.. CoreGateway
    EventStream <|.. CoreGateway
    ChatRepository <|.. CoreGateway
    Messaging <|.. CoreGateway
    FileTransfers <|.. CoreGateway
    Profiles <|.. CoreGateway
    Connections <|.. CoreGateway
    Session <|.. FakeBackend
    EventStream <|.. FakeBackend
    ChatRepository <|.. FakeBackend
    Messaging <|.. FakeBackend
    FileTransfers <|.. FakeBackend
    Profiles <|.. FakeBackend
    Connections <|.. FakeBackend
```

*Patterns:* **Adapter** (POSA4 *Object Adapter*, p. 125): `CoreGateway` adapts the core's
command language to the ports. **Repository**: `ChatRepository`. **Explicit Interface +
Encapsulated Implementation** (p. 126): every port. The fake makes each port substitutable
(Liskov).

### 6.1.2 Desktop ports and their implementers

```mermaid
classDiagram
    direction LR
    class Preferences {
        <<port>>
        +get(key) Option~String~
        +set(key, value) Result
    }
    class PassphraseSource {
        <<port>>
        +stored() Option~String~
        +is_initial_random() bool
    }
    class InstanceGuard {
        <<port>>
        +acquire() Result
        +release()
    }
    class Notifier {
        <<port>>
        +notify(title, text)
    }
    class Opener {
        <<port>>
        +open(target) Result
    }
    class Clipboard {
        <<port>>
        +copy(text) Result
        +paste() Option~String~
    }
    class CallHandler {
        <<port>>
        +incoming(contact, name, video)
        +available() bool
    }
    class FilePreferences { <<adapter>> }
    class RoutedPreferences { <<adapter>> }
    class LayeredPreferences { <<decorator>> }
    class ClassicSettings { <<adapter>> }
    class DataLock { <<adapter>> }
    class SharedDataGuard { <<decorator>> }
    class DesktopNotifier { <<adapter>> }
    class SilentNotifier { <<null object>> }
    class SystemOpener { <<adapter>> }
    class CommandClipboard { <<adapter>> }
    class Osc52Clipboard { <<adapter>> }
    class SessionClipboard { <<adapter>> }
    class NoCalls { <<null object>> }
    Preferences <|.. FilePreferences
    Preferences <|.. RoutedPreferences
    Preferences <|.. LayeredPreferences
    LayeredPreferences o-- Preferences : own
    RoutedPreferences o-- Preferences : global, per data folder
    PassphraseSource <|.. ClassicSettings
    InstanceGuard <|.. DataLock
    InstanceGuard <|.. SharedDataGuard
    SharedDataGuard o-- InstanceGuard : own
    Notifier <|.. DesktopNotifier
    Notifier <|.. SilentNotifier
    Opener <|.. SystemOpener
    Clipboard <|.. CommandClipboard
    Clipboard <|.. Osc52Clipboard
    Clipboard <|.. SessionClipboard
    CallHandler <|.. NoCalls
```

Locations: `FilePreferences`, `RoutedPreferences` (`caute-platform/src/preferences.rs`);
`ClassicSettings` (`classic_settings.rs`); `DataLock` (`lock.rs`); `DesktopNotifier`
(`notifier.rs`, falling back to `NotifySend` in `notifier/notify_send.rs`); `SystemOpener`
(`opener.rs`); `CommandClipboard`, `Osc52Clipboard` (`clipboard.rs`); `LayeredPreferences`,
`SavedNetwork` (`caute-wiring/src/settings.rs`); `SharedDataGuard` (`caute-wiring/src/guard.rs`);
`NoClipboard` (`caute-wiring/src/lib.rs`, not drawn); `SessionClipboard`
(`caute/src/clipboard.rs`); `SilentNotifier`, `NoCalls` (`caute-application/src/ports.rs`).
`DataLock` asks a second interface, `ClassicAppProbe` (implemented by `ClassicProbes`,
`ProcessScan` and `LockTableProbe` in `classic_probe.rs`), whether the classic app runs.

*Patterns:* **Decorator**: `SharedDataGuard` wraps an `InstanceGuard` and adds the classic app's
lock and the `simplex.show` watcher. `LayeredPreferences` wraps `Preferences` and adds the
classic app's values as fallbacks. `SavedNetwork` wraps the gateway's `NetworkControl` and saves
each change. **Composite**: `RoutedPreferences` routes keys to one of two stores. **Null
Object**: `NoCalls`, `SilentNotifier`, `NoSpelling`, `NoScripts`. **Strategy**: the clipboard chosen at the composition
root.

### 6.1.3 All ports

| Port | File | Real implementer |
|---|---|---|
| `Session`, `EventStream`, `Profiles`, `ChatRepository`, `Messaging`, `FileTransfers`, `LocalFiles`, `Markdown`, `Connections`, `Contacts`, `Groups` | `ports.rs` | `CoreGateway` |
| `Preferences`, `PassphraseSource`, `InstanceGuard`, `Notifier`, `Opener`, `Clipboard`, `CallHandler` | `ports.rs` | platform adapters (above) |
| `Console` | `ports/console.rs` | `CoreGateway` |
| `DictionarySource`, `Dictionary`, `SystemLanguages`, `PersonalWords` | `ports/spelling.rs` | `HunspellFolders`, its dictionaries and `SessionLanguages` (`caute-spell`), `WordFile` (`caute-platform`); `NoSpelling` |
| `ScriptFolder`, `ScriptRunner`, `RunningScript` | `ports/scripts.rs` | `ScriptDir`, `ScriptProcesses` (`caute-platform`); `NoScripts` |
| `Database`, `CoreControl`, `Privacy`, `ProfileEditor` | `ports/database.rs` | `CoreGateway` |
| `PreparedConnections` | `ports/linking.rs` | `CoreGateway` |
| `GroupMembers`, `ReactionDetails`, `GroupLinks`, `TagEditor` | `ports/members.rs` | `CoreGateway` |
| `NetworkControl`, `Servers` | `ports/network.rs` | `SavedNetwork` (decorating `CoreGateway`), `CoreGateway` |
| `ChatOpening` | `ports/paging.rs` | `CoreGateway` |
| `ChatPreferences`, `MessageLifetimes` | `ports/preferences.rs` | `CoreGateway` |
| `ProfileControl` | `ports/profile_control.rs` | `CoreGateway` |
| `Reports` | `ports/reports.rs` | `CoreGateway` |
| `DataReset` | `ports/reset.rs` | `CoreGateway` |

`FakeBackend` implements all 40 ports. `ports/server_address.rs` holds a value type
(`ServerAddress`) and no port. The plan's ports `Clock` and the planned `FileOpener` name do not
exist: the clock is a value of the presentation layer (`ClockInfo`), and the opener is called
`Opener`.

## 6.2 Control: the application façade and the use cases

The boundary of `caute-application` is `App` (`app.rs`). A front end gets an `Arc<App>` and calls
`App::run(job)` with a closure that executes **use cases**. `App::ports()` is `pub(crate)`, so
nothing outside the crate can call a port. `App::queries()` gives read-only questions
(`Queries`, `queries.rs`).

```mermaid
classDiagram
    direction LR
    class App {
        <<facade>>
        -ports: Ports
        -store: Arc~Store~
        -worker: Worker
        -turn: Mutex
        -attended: AtomicBool
        +new(ports)$ Arc~App~
        +run(job)
        +store() Arc~Store~
        +queries() Queries
        +set_attended(attended)
        +start_event_pump()
        +shutdown()
        +send_message() SendMessage
        +receive_file() ReceiveFile
        +open_chat() OpenChat
        +switch_profile() SwitchProfile
        +change_chat() ChangeChat
        +unlock() Unlock
        -handle(taken_for, event)
    }
    class Worker {
        +spawn(name)$ Worker
        +submit(job)
        +finish()
    }
    class Ports {
        +session: Arc~Session~
        +events: Arc~EventStream~
        +chats: Arc~ChatRepository~
        +messaging: Arc~Messaging~
        +transfers: Arc~FileTransfers~
        +notifier: Arc~Notifier~
        +calls: Arc~CallHandler~
        ... 41 fields
    }
    class Queries {
        +contact_details(contact) Result
        +group_members(group) Result
        +message_details(chat, message) Result
        +network_settings() Result
        +file_bytes(file) Result
    }
    class SendMessage {
        <<use case>>
        +messaging: Messaging
        +groups: Groups
        +markdown: Markdown
        +store: Store
        +execute(target, outgoing) Result
    }
    class ReceiveFile {
        <<use case>>
        +transfers: FileTransfers
        +store: Store
        +execute(chat, id) Result
    }
    class SwitchProfile {
        <<use case>>
        +profiles: Profiles
        +chats: ChatRepository
        +store: Store
        +execute(profile, password) Result
    }
    class Unlock {
        <<use case>>
        +is_new_database() bool
        +create(passphrase) Result
        +execute(passphrase, allow_upgrade) Result
        +resume() Result
    }
    class Store
    App *-- Ports
    App *-- Worker
    App *-- Store
    App ..> SendMessage : builds
    App ..> ReceiveFile : builds
    App ..> SwitchProfile : builds
    App ..> Unlock : builds
    App ..> Queries : builds
    SendMessage --> Store : dispatch
    ReceiveFile --> Store : dispatch
    SwitchProfile --> Store : dispatch
```

*Patterns:* **Facade**: `App`. **Command**: each use case is an object with `execute`, and
`App::run` queues closures as commands on the `Worker`. In POSA terms the worker is an
**Active Object**: requests are queued and executed in order on one thread. **Interface
Segregation**: a use case borrows only the ports it uses (`SendMessage` gets `messaging`,
`groups`, `markdown`). It is built by an `App` method such as `App::send_message()`.

`Unlock` is the exception. It holds `&Arc<App>`, because it must start the event pump
(`app.start_event_pump()`) and call other use cases (`load_chat_list`). The database use cases
(`StopChat`, `StartChat`, `ChangePassphrase`, `ExportArchive`, `ImportArchive`, `DeleteFiles`,
`DeleteAllData`) also take the whole `App`, because they stop and restart the chat around their
work (`while_stopped` in `usecases/database.rs`).

### All use cases, by module (`caute-application/src/usecases/`)

| Module | Use cases |
|---|---|
| `session.rs` | `Unlock` |
| `chats.rs` | `LoadChatList`, `OpenChat`, `OpenLatest`, `LoadOlder`, `LoadNewer`, `JumpToMessage`, `MarkRead`, `MarkShownRead`, `ChangeChat`, `RemoveChat` |
| `messages.rs` | `SendMessage`, `EditMessage`, `DeleteMessages`, `React`, `Forward`, `ReportMessage`, `CopyText` |
| `files.rs` | `ReceiveFile`, `CancelFile`, `OpenFile`, `StagePicture`, `SaveFile` |
| `links.rs` | `OpenLink` |
| `people.rs` | `CreateInvitation`, `Connect`, `AnswerRequest`, `ManageAddress`, `SetAlias`, `VerifyContact` |
| `linking.rs` | `PrepareConnection`, `ConnectPrepared` |
| `groups.rs` | `CreateGroup`, `ManageMembers`, `GroupMembership`, `ManageGroupLink`, `UpdateGroup`, `InviteMember` |
| `members.rs` | `VerifyMember`, `BlockMember`, `MessageMember`, `ChangeGroupLinkRole`, `EditTags` |
| `profiles.rs` | `SwitchProfile`, `CreateProfile`, `ChangeProfile`, `HideProfile`, `DeleteProfile` |
| `preferences.rs` | `SetContactPreferences`, `SetGroupPreferences`, `SetChatLifetime`, `SetProfileLifetime` |
| `settings.rs` | `ChangeNetwork`, `ChangePrivacy`, `UpdateOwnProfile`, `ChangeServers`, `SaveSetting`, `DeveloperConsole` |
| `database.rs` | `StopChat`, `StartChat`, `ChangePassphrase`, `ExportArchive`, `ImportArchive`, `DeleteFiles`, `DeleteAllData` |
| `reports.rs` | `LoadReports`, `ArchiveReports`, `DeleteReports` |

That makes 68 use-case types. Notifications and incoming calls are not use cases. `App::handle`
decides them before an event is applied.

## 6.3 Control: state, store, reducer and events

```mermaid
classDiagram
    direction LR
    class Store {
        -state: Mutex~AppState~
        -observers: Mutex~Vec~Observer~~
        +read(f) R
        +snapshot() AppState
        +dispatch(event)
        +take_notice() Option~String~
        +subscribe(observer)
    }
    class AppState {
        +phase: Phase
        +profiles: Vec~Profile~
        +chats: Vec~Chat~
        +tags: Vec~Tag~
        +open: Option~OpenChat~
        +network: tuple
        +notice: Option~String~
        +apply(event) Changes
        +active_profile() Option~Profile~
        +chat(chat) Option~Chat~
        +unread_total() u32
    }
    class OpenChat {
        +chat: ChatRef
        +messages: Vec~Message~
        +reached_start: bool
        +loading: bool
        +detached: bool
        +first_unread: Option~MessageId~
    }
    class Changes {
        <<value object>>
        +phase: bool
        +profiles: bool
        +chat_list: bool
        +conversation: bool
        +notice: bool
        +network: bool
        +any() bool
    }
    class Phase {
        <<enumeration>>
        Locked
        Unlocking
        WrongPassphrase
        UpgradeNeeded
        NoProfile
        Running
        Stopped
        Failed
    }
    class DomainEvent {
        <<event>>
        Profiles
        ChatList
        ChatChanged
        ChatRemoved
        MessagesAdded
        MessageChanged
        MessagesRemoved
        FileProgress
        PageLoaded
        Network
        IncomingCall
        ProfileMessages
        PhaseChanged
        Notice
        ChatOpening
        ChatClosed
        DataClosed
        ... 26 variants
    }
    class Observer {
        <<interface>>
        Fn(Changes)
    }
    Store *-- AppState
    Store o-- "*" Observer
    AppState *-- Phase
    AppState *-- "0..1" OpenChat
    AppState ..> DomainEvent : apply
    AppState ..> Changes : returns
    Store ..> Changes : announces
```

`DomainEvent` (`events.rs`) has 26 variants. The variants up to `ProfileMessages` come from the
core through the gateway. The variants after it (`PhaseChanged`, `Notice`, `ChatOpening`,
`ChatClosed`, `PageRequested`, `ChatCleared`, `DataClosed`) come only from use cases. A sent
message and a received one take the same path (`MessagesAdded`).

*Patterns:* **Observer**: `Store::subscribe` and `announce`. **Reducer** (the Redux/Elm
architecture, not a GoF pattern): `AppState::apply(&DomainEvent) -> Changes` is the only code
that changes the state. `Store` exposes no mutable access. `AppState` has public helper
mutators (`open_chat`, `set_phase`, `update_chat`) used by `apply` and by `tests/reducer.rs`, but
nothing outside the crate can reach the store's `AppState` mutably. `Store::snapshot` hands out a
copy.

## 6.4 Presentation: presenter, view models and intents

```mermaid
classDiagram
    direction LR
    class Presenter {
        <<view model>>
        -app: Arc~App~
        -inbox: Arc~Inbox~
        -changed: Arc~AtomicBool~
        -state: AppState
        -list: ChatListVm
        -conversation: ConversationVm
        -composer: ComposerVm
        -modals: Vec~Modal~
        -focus: Focus
        +new(app, clock, wake)$ Presenter
        +start()
        +handle(intent)
        +sync() bool
        +screen() Screen
        +context() Context
        +chat_list() ChatListView
        +conversation() Option~ConversationView~
        +composer() Option~ComposerView~
        +status() StatusView
        +rows_shown(rows)
        +messages_shown(ids)
    }
    class Intent {
        <<command>>
        157 variants
        Up, Down, Activate, Back
        Edit(TextEdit), Paste(String)
        ShowChatMenu, SetFavorite
        Message(MessageAction)
        Settings(SettingsIntent)
        Quit ...
    }
    class ChatListVm { <<view model>> }
    class ConversationVm { <<view model>> }
    class ComposerVm {
        <<view model>>
        -mode: ComposerMode
        +set_mode(mode)
        +start_edit(message, source)
        +cancel_mode()
        +take_outgoing() Outgoing
    }
    class Modal {
        <<view model>>
        Menu
        Confirm
        Form
        Sheet
        Files
    }
    class Inbox {
        +post(reply)
        +notice(text)
    }
    class Reply {
        Update
        Prepared
        Contact
        Found
        Show
        Attach ...
    }
    class Folders {
        <<port>>
        caute-application ports/folders.rs
    }
    class LocalFolders {
        <<adapter>>
        caute-platform folders.rs
    }
    Presenter *-- ChatListVm
    Presenter *-- ConversationVm
    Presenter *-- ComposerVm
    Presenter *-- "*" Modal
    Presenter *-- Inbox
    Inbox o-- "*" Reply
    Presenter ..> Intent : handles
    Presenter --> Folders : App folders
    Folders <|.. LocalFolders
```

Output types for the front ends: `ChatListView`/`ChatRow` (`chat_list.rs`),
`ConversationView`/`MessageRow`/`Row`/`FileLine` (`conversation.rs`), `ComposerView`
(`composer.rs`), `Modal`, `Menu`, `Form`, `Sheet` (`modal.rs`), `StatusView`, `Screen`,
`UnlockView` and `Context` (`presenter.rs`).

The `Presenter`'s handling is split by concept over `presenter/*.rs`: `main_screen`
(`handle_main`), `layers` (`handle_layer`), `chats`, `messages`, `people`, `groups`,
`chat_details`, `reactors`, `settings`, `reports`, `sheets`, `detail_sheets`.

*Patterns:* **MVVM / Presentation Model**: `Presenter` and the `*Vm` types hold screen logic
and ready-to-draw state, and two views draw them (the book offers MVC and PAC for this problem,
p. 128). **Command**: `Intent`, and menu items carry an `Intent` (`MenuItem::new("Add to
favourites", Intent::SetFavorite(chat, true))`). **State**: `ComposerMode` (`New`, `Reply`,
`Edit`, `Forward`). **Mailbox**: `Inbox` receives the answers of `Queries` from the worker
thread.

### The front ends (views)

```mermaid
classDiagram
    direction LR
    class Presenter { <<view model>> }
    class Shell {
        caute shell.rs
        +new(app, options, wake)$ Shell
        +preview_key(key, ui) bool
        +file_dropped(path, ui)
        -on_message(message, ui)
        -settle(ui)
        -reconcile(ui)
        -reconcile_chat_list(ui)
    }
    class Gui {
        caute main.rs
        implements caute_ui App
    }
    class Msg {
        <<message>>
        Wake
        ChatMenu
        Window ...
    }
    class Ui~M~ {
        caute-ui ui.rs
    }
    class Widget~M~ {
        <<interface>>
        caute-ui core.rs
    }
    class Harness { caute-ui harness.rs }
    class Tray { caute-tray lib.rs }
    class TuiLoop {
        caute-tui run.rs
        run(app, time_zone, mouse, screen)
    }
    class TuiKeys {
        caute-tui keys.rs
        map_key(key, context) KeyAction
    }
    Gui *-- Shell
    Gui --> Tray
    Shell *-- Presenter
    Shell ..> Ui~M~
    Ui~M~ o-- Widget~M~ : tree
    Harness ..> Widget~M~
    Shell ..> Msg
    TuiLoop *-- Presenter
    TuiLoop ..> TuiKeys
```

`TuiLoop` and `TuiKeys` are not types. They stand for the free functions `run::run` and
`keys::map_key` of the terminal client. *Patterns:* **Composite** (`Widget<M>` tree in `caute-ui`),
**Retained mode with reconciliation** (`Shell::reconcile` compares new view models with the last
drawn ones, `Drawn`, and rebuilds only what changed, `rows.rs`).

## 6.5 Adaptation: the gateway

```mermaid
classDiagram
    direction LR
    class CoreGateway {
        <<adapter>>
        -config: GatewayConfig
        -core: RwLock~Option~Arc~Core~~~
        -memory: Mutex~Memory~
        -wake: Condvar
        -receiver: Mutex~Option~Receiver~~
        +ports() CorePorts
        ~send_raw(command) Result~String~
        ~ask(command) Result
        ~request(command) Result~Response~
        ~perform(command) Result
        ~receive_events(core, stop)
        -take_in(core, event)
        -absorb(event, rows)
        ~wait_pending(timeout) Option~DomainEvent~
        ~set_active_user(user)
    }
    class Memory {
        active_user: Option~i64~
        pending: VecDeque~Queued~
        profiles: HashMap
        shown: HashSet~ChatRef~
    }
    class Receiver {
        thread caute-core-events
    }
    class CorePorts {
        29 Arc dyn port fields
    }
    class EventMapper {
        <<module>>
        map event.rs
        +translate(response)$ Vec~Outcome~
        +is_global(response)$ bool
    }
    class Outcome {
        Event
        Messages
        ChatRow
        Replaced
    }
    class Wire {
        <<module>>
        caute-wire
        commands send_messages, receive_file
        decode(json) Reply
        Response, ChatError
    }
    class Core {
        <<facade>>
        caute-ffi
    }
    CoreGateway *-- Memory
    CoreGateway *-- "0..1" Receiver
    CoreGateway ..> CorePorts : ports
    CoreGateway ..> EventMapper
    EventMapper ..> Outcome
    CoreGateway ..> Wire
    CoreGateway --> Core
```

`EventMapper` and `Wire` stand for modules, not types: `caute-gateway/src/map/` (`event.rs`,
`chat.rs`, `message.rs`, `file.rs`, `group.rs`, `people.rs`, `profile.rs`, `text.rs`, `time.rs`,
`event_text.rs`), and `caute-wire` (`commands.rs`, `responses.rs`, `model.rs`, `envelope.rs`).
The ports are implemented in one file per concept: `chats.rs`, `messaging.rs`, `files.rs`,
`people.rs`, `groups.rs`, `members.rs`, `linking.rs`, `profiles.rs`, `settings.rs`,
`preferences.rs`, `database.rs`, `console.rs`, `reports.rs`, `session.rs`.

*Patterns:* **Adapter / Anti-corruption layer**: JSON types never leave the gateway, and
`map/` turns them into domain values. **Producer–consumer** with a condition variable: the
receiver thread queues events into `Memory::pending`, and `EventStream::next` waits on `wake`.
**Factory** of domain values: `map/file.rs::state` (core status → `TransferState`),
`map/chat.rs` (connection status → `ConnectionStage`).

## 6.6 The composition root

```mermaid
classDiagram
    direction LR
    class SxWiring {
        <<composition root>>
        caute-wiring lib.rs
        +build(options, clipboard)$ Result~Ports~
        +build_with(options, clipboard, hooks)$ Result~Ports~
        +capture_core_output()$ CoreOutput
        +terminal_clipboard(output)$ Clipboard
    }
    class Options {
        +data_dir: Option~PathBuf~
        +core_lib: Option~PathBuf~
    }
    class Hooks {
        +notification_clicked: Option~Hook~
        +show_requested: Option~Hook~
    }
    class Ports
    class CoreGateway { <<adapter>> }
    class GatewayConfig
    class DataPaths { caute-platform }
    class ClassicSettings { <<adapter>> }
    class SharedDataGuard { <<decorator>> }
    class DataLock { <<adapter>> }
    class DesktopNotifier { <<adapter>> }
    class LayeredPreferences { <<decorator>> }
    class SavedNetwork { <<decorator>> }
    class NoCalls { <<null object>> }
    class MainRs {
        <<composition root>>
        caute-tui and caute main.rs
    }
    MainRs ..> SxWiring : real core
    MainRs ..> Ports : FakeBackend with --demo
    SxWiring ..> Options
    SxWiring ..> Hooks
    SxWiring ..> DataPaths
    SxWiring ..> ClassicSettings
    SxWiring ..> GatewayConfig
    SxWiring ..> CoreGateway : new
    SxWiring ..> SharedDataGuard
    SharedDataGuard o-- DataLock
    SxWiring ..> DesktopNotifier
    SxWiring ..> LayeredPreferences
    SxWiring ..> SavedNetwork
    SxWiring ..> NoCalls
    SxWiring ..> Ports : returns
```

`build_with` (`caute-wiring/src/lib.rs:75`) proceeds as follows:

1. Resolve paths (`DataPaths::from_process_env`).
2. Read the classic settings.
3. Configure the gateway from layered preferences: network, encryption of local files,
   auto-receive of media, console recording, `ffmpeg`.
4. Create `CoreGateway` and take its `CorePorts`.
5. Start `DesktopNotifier`.
6. Build `SharedDataGuard(DataLock)`, with the classic-app probe when the classic data folder is
   used.
7. Choose a clipboard.
8. Build `SystemOpener`, restricted to the chat's file folders.
9. Return `Ports`, with `NoCalls` for `calls` and `SavedNetwork` for `network`.

Each binary's `main` chooses between this and `FakeBackend` (`--demo`, feature `demo`), then
calls `App::new(ports)`.

*Patterns:* **Composition Root** / **Dependency Injection** by constructor (the book lists
constructor, setter and interface injection, p. 28-29). **Strategy** selection: clipboard,
notifier fallback.

## 6.7 The FFI facade

```mermaid
classDiagram
    direction LR
    class Runtime {
        <<facade>>
        -symbols: Symbols
        +load(path, options)$ Result~Runtime~
        +open(prefix, key, confirm) Result~Opened~
        +parse_markdown(text) Result~String~
        +read_file(path, key, nonce) Result
        +decrypt_file(from, key, nonce, to) Result
    }
    class Opened {
        +report: String
        +core: Option~Core~
    }
    class Core {
        <<facade>>
        -controller: pointer
        +send(command) Result~String~
        +receive(micros) Result~Option~String~~
        +encrypt_file(from, to) Result
        +write_file(path, data) Result
        +close_store() Result
    }
    class Symbols {
        dlopen symbol table
    }
    class RtsOptions
    class FfiError {
        <<enumeration>>
        AlreadyLoaded
        NulInArgument
        NullResult
        Unsupported
        File ...
    }
    class RecordLock { fcntl lock }
    class OutputCapture { fd 1 and 2 to core.log }
    class FolderWatch { inotify }
    Runtime *-- Symbols
    Runtime ..> RtsOptions
    Runtime ..> Opened : open
    Opened *-- "0..1" Core
    Core --> Runtime
    Runtime ..> FfiError
```

`caute-ffi` (`lib.rs`, `runtime.rs`, `symbols.rs`, `record_lock.rs`, `output.rs`, `inotify.rs`,
`peer.rs`) is the only crate allowed `unsafe`. `Runtime::load` `dlopen`s `libsimplex.so` and
starts the GHC runtime once per process (`FfiError::AlreadyLoaded` otherwise). The runtime is
`'static`, and `Core` is `Send + Sync` because the core accepts calls from any thread. Every
string returned by the core is copied and `free()`d inside the facade.

*Pattern:* **Facade**, and **Wrapper Facade** in POSA terms (p. 127, "adaptation and
extension"): pointers, `free` and the runtime start are hidden behind a safe handle.

## 6.8 The window client's interface styles and the Folders port

(Added on the `ui-styles` branch; the diagrams above describe `master`.)

The window client draws its main screen in one of three **interface styles**. `Style`
(`caute/src/view/style/mod.rs`) is one trait whose methods build every part of the
main screen (panes, chat-list rows, filters, conversation rows, header, bars, composer,
status line). `for_setting` picks the implementation once, from the setting `UiStyle`, and
`Shell` holds it as `Rc<dyn Style>`; the theme follows the style's `Look`. When the
presenter's `Appearance` changes (style, key mode, colours), the shell builds the screen again
with the new style (`caute/src/appearance.rs`). A style draws view models and emits
`Msg`s only: words, widths in cells, colour slots, button labels per key mode and which
actions exist come from `caute-presentation` (`grid.rs`, `keymode::ActionWords`,
`StatusLine`, `ChatListView::filters`, `MessageRow::{grid_name, name_cells, colour}`).

```mermaid
classDiagram
    direction LR
    class Shell {
        caute shell.rs
        -style: Rc~dyn Style~
        -reconcile_appearance(ui)
    }
    class Style {
        <<interface>>
        +look() Look
        +main_screen(shared, divider) W
        +chips(chips, words, width) W
        +conversation_pane(shared) W
        +header(view, panes, avatars) W
        +composer(view, prompt) W
        +send_label(action, words) String
        +status(status) W
    }
    class Normal { view/style/normal }
    class Minimal {
        view/style/minimal
        grid, chat_list, message, file, composer, status
    }
    class for_setting {
        <<factory>>
        for_setting(UiStyle) Rc~dyn Style~
    }
    class Presenter { <<view model>> }
    class Appearance {
        <<value object>>
        style: UiStyle
        keys: KeyMode
        dark: bool
    }
    class ActionWords {
        <<value object>>
        caute-presentation keymode.rs
        +new_chat() String
        +attach() String
        +submit(action) String
        +file(action) String
    }
    class grid {
        caute-presentation grid.rs
        +name_cells(names) usize
        +middle_cut(name, max) String
        +sender_colour(name) u8
        +prompt(user, chat) String
    }
    class Look {
        <<enumeration>>
        caute-draw theme.rs
        Classic
        Soft
        Terminal
    }
    Style <|.. Normal
    Style <|.. Minimal
    for_setting ..> Style : creates
    Shell --> Style
    Shell --> Presenter
    Presenter ..> Appearance
    Presenter ..> ActionWords : StatusLine words
    Presenter ..> grid : rows, prompt
    Style ..> Look
    note for Style "Strategy and Abstract Factory: one value builds the whole family of widgets"
```

*Patterns:* **Strategy** with **Abstract Factory** (`Style`, `for_setting`), **Null object**
(a style without a part returns an empty widget), **State** for the vim key mode
(`keymode::step`, the mode following the presenter's focus), **Command + registry** for the
slash commands (`commands::COMMANDS`) and the NORMAL key table (`keymode::NORMAL_KEYS`). A
third style is a module beside these, a `UiStyle` variant and one arm in `for_setting`.

The **Folders port** moved the file browser's reading of folders and `$HOME` out of the
presentation layer (it was finding 6 of [12-assessment.md](12-assessment.md)). The trait is
declared in the application layer, implemented in the platform crate, put into `Ports` at the
composition root and handed to the presenter by `App::folders()`; the presenter's file
browser and `~` expansion use only the trait. It only reads.

```mermaid
classDiagram
    direction LR
    class Folders {
        <<port>>
        caute-application ports/folders.rs
        +list(path) Result~Vec~FolderEntry~~
        +home() PathBuf
        +is_dir(path) bool
        +is_file(path) bool
    }
    class FolderEntry {
        <<value object>>
        name: String
        is_dir: bool
        size: u64
    }
    class LocalFolders {
        <<adapter>>
        caute-platform folders.rs
    }
    class FakeBackend {
        <<fake>>
        caute-application testing/folders.rs
    }
    class Ports {
        +folders: Arc~dyn Folders~
    }
    class App {
        <<facade>>
        +folders() Arc~dyn Folders~
    }
    class Presenter {
        <<view model>>
        +with_folders(folders) Presenter
    }
    class FileBrowser {
        <<view model>>
        caute-presentation files.rs
    }
    class build {
        <<composition root>>
        caute_wiring::build
    }
    Folders <|.. LocalFolders
    Folders <|.. FakeBackend
    Folders ..> FolderEntry
    Ports o-- Folders
    App *-- Ports
    build ..> LocalFolders : creates
    Presenter --> App
    Presenter --> Folders : from App folders
    FileBrowser ..> Folders : list
```

