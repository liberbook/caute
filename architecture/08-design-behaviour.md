# 8. *Progetto*: behaviour (design: state machines)

Book: the *comportamento* dimension (p. 77-86): UML state machines (behavioural and protocol)
and activity diagrams. In the worked example, the Lexer is designed as a Mealy finite-state
automaton and then mapped systematically onto code (p. 165-175). The **State** pattern
(*Objects for States*, *Methods for States*, p. 127) is the design answer when "each state allows
different actions".

Rust gives these machines a direct form: a state is an `enum`, and a transition is an assignment
or an event, usually in a `match` on the current state. Each diagram below is drawn from a real
`enum`, and each transition is labelled with the code that causes it.

## 8.1 Session phase

`caute_application::state::Phase` (`state.rs`). It changes only through
`DomainEvent::PhaseChanged` or `DomainEvent::DataClosed`, and those are dispatched by the use
cases named on the arrows. Each phase also selects the `Screen` of the presenter
(`Presenter::screen`): `Locked`, `Unlocking`, `WrongPassphrase`, `UpgradeNeeded` and `Failed` →
`Screen::Unlock`; `NoProfile` → `Screen::FirstProfile`; `Running` → `Screen::Main`; `Stopped`
→ `Screen::Stopped`.

```mermaid
stateDiagram-v2
    [*] --> Locked
    Locked --> Unlocking : Unlock.execute
    WrongPassphrase --> Unlocking : Unlock.execute, passphrase typed again
    UpgradeNeeded --> Unlocking : Unlock.execute, allow_upgrade = true
    Failed --> Unlocking : Unlock.execute, retry with the same passphrase
    Unlocking --> Failed : guard.acquire or open error, OpenOutcome Failed, or profiles and chats cannot be read
    Unlocking --> WrongPassphrase : OpenOutcome WrongPassphrase
    Unlocking --> UpgradeNeeded : OpenOutcome UpgradeNeeded
    Unlocking --> NoProfile : opened, no active profile
    Unlocking --> Running : Unlock.resume, Session.start
    Unlocking --> Stopped : Unlock.resume, classic chatStopped, or the start fails
    NoProfile --> Running : CreateProfile then Unlock.resume
    Running --> Stopped : StopChat, or while_stopped during export, import, passphrase change
    Stopped --> Running : StartChat, or start_again after while_stopped
    Running --> Failed : ChangePassphrase cannot reopen
    Running --> Locked : DataClosed from ImportArchive, DeleteAllData
    Stopped --> Locked : DataClosed, also after a failed import or deletion that closed the database
    Running --> [*] : App.shutdown
    Stopped --> [*] : App.shutdown
```

`Unlock::execute` releases the data lock on every failure (`guard.release()`). Leaving
`Locked` through the presenter has two paths. With an existing database, `Presenter::start`
tries the stored or empty passphrase (`unlock(None, false)`). With a new database,
`is_new_database()` makes the unlock view show `UnlockStage::NewDatabase` and wait for a
passphrase typed twice.

## 8.2 Composer modes

`caute_presentation::composer::ComposerMode`. The transitions are made by the presenter
(`presenter/messages.rs`) through `ComposerVm::set_mode`, `start_edit` and `cancel_mode`. The
mode is kept in the draft when another chat is opened.

```mermaid
stateDiagram-v2
    [*] --> New
    New --> Reply : MessageAction Reply, set_mode(Reply)
    New --> Edit : MessageAction Edit, start_edit(message, source)
    New --> Forward : forward target chosen, set_mode(Forward)
    Reply --> New : send
    Edit --> New : send (EditMessage)
    Forward --> New : send (Forward then SendMessage comment)
    Reply --> New : cancel_mode
    Edit --> New : cancel_mode, text dropped
    Forward --> New : cancel_mode
```

Edit and Forward set the unfinished message aside (text, reply, attachment, timer). When they
end, by a send or by `cancel_mode`, that message comes back, so the mode after them is the
one before them (`New` or `Reply`), not always `New`.

A send that the core refuses is not lost. If the user did nothing since sending, it is back
in the field at once, with its mode. If the user did anything since, the field is not
touched: the refused message, edit or forward waits in a list of its own in `ComposerVm`, in
the order of sending, and comes back whole when its chat is opened with an empty field. A
notice says so. It is kept apart from the single draft.

What `send` does depends on the mode (`Presenter::send` in `presenter/messages.rs`):

- `New` and `Reply` run `SendMessage`. `Outgoing::reply_to` is set from the mode by
  `ComposerVm::take_outgoing`.
- `Edit` runs `EditMessage`, and refuses an empty text.
- `Forward` runs `Forward`, then sends the typed text as a comment.

This is the *State* pattern in its *Methods for States* form: one `match` per operation.

## 8.3 File transfer

`caute_domain::TransferState` (`file.rs`). The states come from the core. `caute-gateway/src/map/file.rs`
`state()` maps each `CIFileStatus` onto one of them: `RcvInvitation` → `Offered`;
`SndStored`, `RcvAccepted` → `Waiting`; `SndTransfer`, `RcvTransfer` → `Running`; `*Complete` →
`Complete`; `*Cancelled` → `Cancelled`; `*Error`, `Invalid`, `Unknown` → `Failed{temporary:
false}`; `*Warning`, `RcvAborted` → `Failed{temporary: true}`. Use cases add `Waiting` after
`ReceiveFile`. The domain forbids one transition: `FileTransfer::progressed` never leaves
`Complete` or `Cancelled`.

```mermaid
stateDiagram-v2
    [*] --> Offered : incoming file (RcvInvitation)
    [*] --> Waiting : sending (SndStored)
    Offered --> Waiting : ReceiveFile, guard can_receive
    Waiting --> Running : progress event, FileProgress
    Running --> Running : progressed(done, total)
    Running --> Complete : SndComplete or RcvComplete
    Waiting --> Cancelled : CancelFile, guard can_cancel
    Running --> Cancelled : CancelFile, guard can_cancel
    Waiting --> Failed : error or warning
    Running --> Failed : error or warning
    Failed --> Waiting : ReceiveFile again when temporary (can_receive)
    Complete --> [*]
    Cancelled --> [*]
```

The guards are the domain predicates: `can_receive` (`file.rs:43`), `can_cancel` (`file.rs:49`)
and `is_available` (`file.rs:55`). The presentation shows the state as `FileStage` (`Offered`,
`Waiting`, `Running{percent}`, `Complete`, `Cancelled`, `Failed`) in `conversation.rs:198`.
`can_receive` is true for a received file in `Offered` or in `Failed { temporary: true }`, which
is the retry arrow. `can_cancel` is true in `Waiting` or `Running`, and also for a file being
sent that is still `Offered`.

## 8.4 Connection stages

`caute_domain::ConnectionStage` (`chat.rs`), mapped from the core's connection status in
`caute-gateway/src/map/chat.rs:139-142`:

- `New` initiated by the user → `LinkCreated`.
- `New` (not initiated), `Prepared`, `Joined`, `Requested`, `Accepted`, `SndReady` →
  `Connecting`.
- `Ready` → `Ready`.
- `Deleted`, `Failed`, unknown → `Failed`.

```mermaid
stateDiagram-v2
    [*] --> LinkCreated : CreateInvitation (user made the link)
    [*] --> Connecting : Connect (user used a link)
    LinkCreated --> Connecting : the other side used the link
    Connecting --> Ready : keys agreed
    Ready --> [*] : ChatRemoved replaced_by contact
    LinkCreated --> Failed : deleted or failed
    Connecting --> Failed : deleted or failed
    Failed --> [*] : RemoveChat
```

The row itself is replaced when the connection becomes a contact:
`DomainEvent::ChatRemoved { chat, replaced_by: Some(contact) }`, built in `map/event.rs` from
`Outcome::Replaced`.

Group members follow a similar life cycle in `MemberStatus` (`group.rs`): `Invited`,
`PendingApproval`, `Connecting`, `Active`, then `Left`, `Removed` or `GroupDeleted`.
`MemberStatus::is_current()` is true for the first four.

## 8.5 Window close and the tray

`caute_presentation::close_decision(tray_shown, CloseBehavior) -> CloseDecision`
(`presenter.rs:252`) is a pure decision table. The window client applies it in
`Gui::close_requested` (`caute/src/main.rs:291`):

| tray shown | `CloseBehavior` (preference `window.close_to_tray`) | `CloseDecision` | effect |
|---|---|---|---|
| no | any | `Quit` | the program ends (UC12) |
| yes | `Quit` | `Quit` | the program ends |
| yes | `Tray` | `Hide` | the window hides |
| yes | `Ask` | `Ask` | on the main screen the question is asked (`Shell::ask_on_close`), otherwise quit |

```mermaid
stateDiagram-v2
    [*] --> Shown
    Shown --> Hidden : close_requested, CloseDecision Hide
    Shown --> Asking : close_requested, CloseDecision Ask on main screen
    Asking --> Hidden : answer Tray (may be remembered)
    Asking --> Shown : question dismissed
    Asking --> Quitting : answer Quit
    Shown --> Quitting : close_requested, CloseDecision Quit
    Hidden --> Shown : TrayEvent Activate or ShowWindow, notification click, second start (show)
    Shown --> Hidden : TrayEvent HideWindow
    Hidden --> Quitting : TrayEvent Quit becomes Intent Quit
    Quitting --> [*] : App.shutdown
```

`TrayEvent::Available(false)` (no tray shows the icon any more) changes `tray_shown`. From then
on, closing always quits, because the window could not be brought back.
