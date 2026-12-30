# 2. *Modello del dominio* (domain model)

Book: the first domain model belongs to the requirements (p. 102, 106) and is completed in
problem analysis (p. 111). Classes come from the nouns of the glossary (p. 44-45). For structure,
the book asks of each element whether it is atomic or composite, whether its state can change,
what its properties are, and what it depends on (p. 42). It classifies operations as primitive,
getter, predicate, selector, modifier, converter and so on, and calls an element without
modifiers *puramente funzionale* ("purely functional", p. 77-78). The worked example keeps
domain entities immutable, with no `setXXX` (p. 140-145).

The domain model is the crate `caute-domain` (1,743 lines, 33 unit tests). It has **no
dependencies at all**, not even `serde` (verified: `cargo tree -p caute-domain` lists nothing). Its
types are plain data with their rules as methods, and it does no IO. In the book's terms the
domain is *puramente funzionale*. The only state-changing operations are the transformers
`FileTransfer::progressed`, `Message::with_my_reaction` and `GroupPreferences::with`, which
consume a value and return the changed copy.

Stereotypes: an `<<entity>>` has an identity (an id) that stays as its state changes, and a
`<<value object>>` is defined by its value. Only the members needed to read the model are shown.
All fields are on `master` (`crates/caute-domain/src/*.rs`).

## 2.1 Structure: chats, profiles, connections

```mermaid
classDiagram
    direction LR
    class Profile {
        <<entity>>
        +id: ProfileId
        +display_name: String
        +full_name: String
        +active: bool
        +hidden: bool
        +notifications: bool
        +title() String
    }
    class Chat {
        <<entity>>
        +chat: ChatRef
        +kind: ChatKind
        +title: String
        +last: Option~Message~
        +stats: ChatStats
        +updated_at: Timestamp
        +favorite: bool
        +notifications: NotificationMode
        +tags: Vec~TagId~
        +in_preset(filter) bool
        +can_send() bool
        +is_unread() bool
        +notifies(mentions_me) bool
        +matches(query) bool
        +list_order(a, b)$ Ordering
    }
    class ChatRef {
        <<value object>>
        Direct(ContactId)
        Group(GroupId)
        Notes(i64)
        Request(i64)
        Connection(ConnectionId)
        +is_conversation() bool
    }
    class ChatKind {
        <<value object>>
        Direct
        Group
        Notes
        Request
        Connection
    }
    class PendingConnection {
        <<entity>>
        +id: ConnectionId
        +stage: ConnectionStage
        +initiated: bool
        +link: Option~String~
        +incognito: bool
    }
    class ConnectionStage {
        <<enumeration>>
        LinkCreated
        Connecting
        Ready
        Failed
    }
    class ChatStats {
        <<value object>>
        +unread: u32
        +unread_mentions: u32
        +marked_unread: bool
        +reports: u32
    }
    class Tag {
        <<entity>>
        +id: TagId
        +emoji: Option~String~
        +text: String
    }
    class NotificationMode {
        <<enumeration>>
        All
        MentionsOnly
        Muted
    }
    Chat *-- ChatRef
    Chat *-- ChatKind
    Chat *-- ChatStats
    Chat --> NotificationMode
    Chat ..> Tag : tags by TagId
    ChatKind *-- PendingConnection : Connection
    PendingConnection --> ConnectionStage
    Chat o-- Message : last
```

`ChatKind::Group` carries `{ my_role: Role, member: bool, invited: bool, members: u32 }`, and
`ChatKind::Direct` carries `{ ready: bool }`. The ids (`ProfileId`, `ContactId`, `GroupId`,
`MemberId`, `MessageId`, `FileId`, `TagId`, `ConnectionId`) are newtypes over `i64`, made by
the `id!` macro in `ids.rs`. `Timestamp` wraps the core's ISO text, and `clock()` and `date()`
select its parts. `PresetFilter` (`Favorites`, `Contacts`, `Groups`, `Businesses`, `Notes`) is
the argument of `Chat::in_preset`.

## 2.2 Structure: messages and files

```mermaid
classDiagram
    direction LR
    class Message {
        <<entity>>
        +id: MessageId
        +sender: Sender
        +sent_at: Timestamp
        +ordered_at: Timestamp
        +content: Content
        +text: FormattedText
        +delivery: Delivery
        +edited: bool
        +deletion: Option~Deletion~
        +quote: Option~Quote~
        +file: Option~FileTransfer~
        +reactions: Vec~ReactionCount~
        +disappears_after: Option~u32~
        +mentions_me: bool
        +editable: bool
        +deletable_for_everyone: bool
        +order_key() tuple
        +direction() Direction
        +is_message() bool
        +can_edit() bool
        +delete_modes() Vec~DeleteMode~
        +can_moderate(my_role) bool
        +can_reply() bool
        +is_unread() bool
        +with_my_reaction(reaction, add) Message
    }
    class Sender {
        <<value object>>
        Me
        Contact
        Member
    }
    class Content {
        <<value object>>
        Text
        Link
        Image
        Video
        Voice
        File
        Report
        Event
        Unknown
    }
    class Delivery {
        <<enumeration>>
        Pending
        Sent
        Delivered
        Failed
        Unread
        Read
    }
    class FileTransfer {
        <<entity>>
        +id: FileId
        +name: String
        +size: u64
        +direction: TransferDirection
        +state: TransferState
        +local_path: Option~String~
        +encryption: Option
        +can_receive() bool
        +can_cancel() bool
        +is_available() bool
        +percent() Option~u8~
        +progressed(done, total) FileTransfer
    }
    class TransferState {
        <<value object>>
        Offered
        Waiting
        Running
        Complete
        Cancelled
        Failed
    }
    class FormattedText {
        <<value object>>
        +plain(text)$ FormattedText
        +to_plain() String
        +links() Iterator
    }
    class Span {
        <<value object>>
        +text: String
        +format: Format
    }
    class Quote {
        <<value object>>
        +message: Option~MessageId~
        +author: String
        +text: String
    }
    class ReactionCount {
        <<value object>>
        +reaction: Reaction
        +count: u32
        +mine: bool
    }
    Message *-- Sender
    Message *-- Content
    Message *-- Delivery
    Message *-- FormattedText
    Message *-- "0..1" Quote
    Message *-- "0..1" FileTransfer
    Message *-- "*" ReactionCount
    FileTransfer *-- TransferState
    FormattedText *-- "*" Span
```

`Sender::Member` carries `{ id: MemberId, name: String, role: Role }`. `Deletion` (`ByAuthor`,
`Moderated { by }`, `Blocked`) says why a message is shown as removed. `DeleteMode` is
`ForMe` or `ForEveryone`. `Format` lists the core's markdown kinds (`Bold`, `Link`, `Mention`,
`Secret`, ...).

## 2.3 Structure: groups, preferences and other rules

```mermaid
classDiagram
    direction LR
    class Role {
        <<enumeration>>
        Relay
        Observer
        Author
        Member
        Moderator
        Admin
        Owner
        +can_send() bool
        +can_moderate() bool
        +can_manage_members() bool
        +can_edit_group() bool
        +can_act_on(target) bool
        +assignable(current) Vec~Role~
    }
    class Member {
        <<entity>>
        +id: MemberId
        +display_name: String
        +profile_name: String
        +role: Role
        +status: MemberStatus
        +blocked_by_me: bool
        +blocked_for_all: bool
    }
    class MemberStatus {
        <<enumeration>>
        Invited
        PendingApproval
        Connecting
        Active
        Left
        Removed
        GroupDeleted
        Unknown
        +is_current() bool
    }
    class GroupPreferences {
        <<value object>>
        +get(feature) Option
        +allows(feature, role) bool
        +disappearing_after() Option~u32~
        +with(feature, enabled, role) GroupPreferences
        +problem() Option~String~
    }
    class ContactPreferences {
        <<value object>>
        +get(feature) Option
        +disappearing_after() Option~u32~
    }
    class ContactPreferencesUpdate {
        <<value object>>
        +problem() Option~String~
    }
    class Secret {
        <<value object>>
        +new(text)$ Secret
        +expose() str
        +is_empty() bool
    }
    class DomainRules {
        <<utility>>
        +passphrase_problem(passphrase)$ Option
        +classify_link(target)$ Result
        +link_text_differs(target, shown)$ bool
    }
    Member --> Role
    Member --> MemberStatus
    GroupPreferences ..> Role
```

`DomainRules` is not a type. It groups the free functions `passphrase_problem`
(`preferences.rs`), `classify_link` and `link_text_differs` (`link.rs`), and the module
`sanitize` (`picture`, `display_name`, `file_name`). `Secret` wipes its text on `Drop` and
prints nothing in `Debug` (`secret.rs`).

## 2.4 Interaction and behaviour of the domain

Following the book, each part gets all three dimensions.

- **Interaction.** None. Domain types do not call anything outside themselves. Other layers call
  them: use cases check rules before calling a port (`ReceiveFile` checks
  `FileTransfer::can_receive`, `EditMessage` checks `Message::can_edit`, `SendMessage` checks
  `Chat::can_send`). The reducer orders messages by `Message::order_key`.
- **Behaviour.** Behaviour is expressed by the rule methods above, and by three state machines
  whose transitions are decided outside the domain and recorded in its enums: `TransferState`,
  `ConnectionStage` and `MemberStatus`. They are drawn in
  [08-design-behaviour.md](08-design-behaviour.md). The domain itself enforces only one
  transition rule: `FileTransfer::progressed` never moves `Complete` or `Cancelled` back to
  `Running`.

## 2.5 Differences from the planned domain model

`docs/PLAN.md` listed entities and value objects that do not exist as types on `master`.

| Planned | On `master` |
|---|---|
| `Contact`, `Group` entities | No such types. A contact or group is a `Chat` with `ChatKind::Direct` / `ChatKind::Group` and a `ChatRef`. Details are application-layer data (`ContactDetails`, `GroupDetails` in `caute-application/src/ports.rs`). |
| `Connection` | `PendingConnection` |
| `MessageContent` | `Content` |
| `DeliveryStatus` | `Delivery` |
| `TimedTtl` | `Option<u32>` fields (`disappears_after`) |
| "how a file transfer moves between states" as rules | only `progressed`; the other transitions come from the core through the gateway's `map/file.rs` |
