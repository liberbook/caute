# 1. *Requisiti* and *analisi dei requisiti* (requirements and their analysis)

Book: "Requisiti" p. 104-106, "Analisi dei requisiti" p. 106-110, "Requisiti non funzionali"
p. 110. The book asks for the customer's text, a glossary (*vocabolario*, "the list of
definitions of the terms used in stating the requirements", p. 106), use cases with scenarios in
a fixed template (p. 109-110), a list of non-functional requirements, and a first domain model
(next file). It separates *C-requirements* (the customer's) from *D-requirements* (the
developer's, more precise; p. 105-106).

## 1.1 The customer's text (C-requirements)

In short:

- a new interface for SimpleX Chat on Linux, as light as possible, with the functions of the
  classic client;
- a terminal interface and a custom-drawn window interface, in Rust;
- the same data as the classic app;
- text chat and file exchange first; calls later, with an architecture that allows them;
- object-oriented design patterns where they are needed, SOLID, a clean architecture with
  layers separated by interfaces, and domain models.

## 1.2 Functional requirements (D-requirements)

These are derived from the text and from the phase list in `docs/PLAN.md`. Each one is checked
against what `master` implements. The ids are used in [11-traceability.md](11-traceability.md).

| Id | Requirement |
|---|---|
| R1 | At start the user unlocks the database with a passphrase, or the stored one is used. A new data folder gets a database with a chosen passphrase, or none. An older database is upgraded only after the user agrees. A wrong passphrase is asked for again. |
| R2 | The program refuses to open data that the classic app (or another copy) is using. It holds the classic app's lock while running, so a classic app started later sees the data in use. |
| R3 | The chat list shows every kind of chat (contact, group, notes, request, pending connection) with unread counts. It can be searched, filtered (favourites, contacts, groups, businesses, notes, tags) and changed (favourite, notifications, marked unread, tags, clear, delete). |
| R4 | Opening a chat shows it where the user left off. Older and newer pages load on demand. Messages become read when they are shown. |
| R5 | The user sends, replies to, edits, deletes (for me / for everyone / as moderator), reacts to, forwards, reports and copies messages. Mentions and a disappearing timer are supported. Who added a reaction can be seen: the names beside it while the pointer rests there (window client), and all of them on a key. |
| R6 | The user sends any file, picture, voice or video message and receives, cancels, opens and saves files. Progress is shown. |
| R7 | The user connects by a one-time link or an address, previews a link before using it, manages their own address, and accepts or rejects contact requests. Incognito is available. Contact details, alias and security code verification are supported. |
| R8 | Groups: create, invite members, change roles, remove or block members, link, join, leave, group profile and preferences, member details, reports for moderators. |
| R9 | Profiles: list, switch, create, rename, mute, hide or unhide with a password, delete. Another profile's messages never appear in the active one. |
| R10 | Settings: network and servers, privacy, chat preferences and message lifetimes, own profile, database (stop and start the chat, change the passphrase, export, import, delete files, delete everything), developer console. |
| R11 | Desktop notifications for new messages when the user is not looking, following the chat's notification mode and the "notification preview" setting. Messages of other profiles notify unless that profile is hidden or muted. |
| R12 | An incoming call is announced, with the note that calls are not supported yet. There is a place in the architecture for a future call implementation. |
| R13 | Two front ends, terminal and window, offer the same functions. The window client has a system tray and a choice of what closing the window does. |
| R14 | Quitting stops the chat, closes the database and releases every lock. |
| R15 | Misspelled words of the message being written are marked and can be corrected, with no setup, on this computer only (window client). |
| R16 | The user runs programs of their own on the text being written; the output replaces it, is never sent by itself, and nothing a contact sends can start one. |

## 1.3 Non-functional requirements

These use the book's categories (p. 110).

| Id | Category (book) | Requirement |
|---|---|---|
| N1 | *Efficienza* (efficiency) | Light: no toolkit, no web engine, a short dependency list. An idle program does not poll. |
| N2 | *Interoperabilità* (interoperability) | Same data and core as the classic app. The classic app's `settings.properties` is read and never written. Decoding tolerates unknown fields and tags of newer cores. |
| N3 | *Supportabilità*, *generalità* (supportability, generality) | Layers separated by interfaces, SOLID, a domain model, and the dependency rule enforced by crate boundaries. Calls can be added later without changing other crates. |
| N4 | *Gestione degli errori*, *affidabilità* (error handling, reliability) | An error of an action becomes a notice line. Events are applied in order with the commands that caused them. |
| N5 | Security (the book lists it under dependability, p. 115) | The passphrase is never stored and is wiped from memory after use. Notifications through `notify-send` carry no content. The single-instance socket is private to the user. `unsafe` is allowed only in `caute-ffi`. |
| N6 | *Portabilità* (portability) | Linux. The window runs on X11 and Wayland (winit). The tray works through StatusNotifierItem (D-Bus) or XEmbed (X11). |
| N7 | *Requisiti inversi* (inverse requirements: what it must not do) | It never writes into the classic app's settings. It never opens a database another program holds. It does not implement calls, linked mobile or device migration yet. |

## 1.4 Glossary (*vocabolario*)

Every term below is used on the diagrams. The right-hand column gives the code element that
carries it.

| Term | Meaning | In the code |
|---|---|---|
| Chat core | The official SimpleX library (`libsimplex.so`, Haskell). It holds the database and the network protocol. | `caute_ffi::Core`, `caute_ffi::Runtime` |
| Classic app | The official SimpleX desktop client, whose data and settings are shared | `caute_platform::ClassicSettings`, `ClassicProbes` |
| Data folder | Folder with the databases `simplex_v1_chat.db`, `simplex_v1_agent.db` and the files folder | `caute_platform::DataPaths` |
| Passphrase | Key of the encrypted database | `caute_domain::Secret`, `passphrase_problem` |
| Session | One opening of the database and running of the chat | `Session` port, `Phase` |
| Profile | One of the user's identities on this device. One is active. Hidden ones need a password. | `caute_domain::Profile` |
| Chat | One row of the chat list: contact, group, notes, request or pending connection | `caute_domain::Chat`, `ChatKind`, `ChatRef` |
| Contact | The other side of a direct chat | `ChatRef::Direct(ContactId)` |
| Group / member / role | A group chat, its members, and their rank, in order of authority: relay < observer < author < member < moderator < admin < owner (`Role`) | `ChatKind::Group`, `Member`, `Role` |
| Message (chat item) | One item of a conversation, including event lines | `caute_domain::Message`, `Content` |
| Delivery | How far a message has got | `Delivery` |
| Reaction | An emoji added to a message | `Reaction`, `ReactionCount` |
| Reactor | Someone who added a reaction: a member of the group, or the user | `Reactor` |
| File transfer | A file attached to a message and the state of its transfer | `FileTransfer`, `TransferState` |
| Link / invitation / address | One-time invitation link; long-lived contact address; group link | `Connections`, `LinkKind`, `Address` |
| Contact request | Someone asked to connect through the user's address | `ChatRef::Request`, `ChatKind::Request` |
| Pending connection | A connection that is not a contact yet | `PendingConnection`, `ConnectionStage` |
| Tag (chat list) | A user-defined list of chats | `Tag`, `TagId` |
| Notice | One line of feedback to the user, mostly an error of an action | `AppState::notice`, `DomainEvent::Notice` |
| Notification | A desktop notification | `Notifier` port, `Notification` |
| Report | A member's report of a message to the group's moderators | `Content::Report`, `Reports` port |
| Front end | One of the two user interfaces: `caute-tui` or `caute` | binaries |
| Intent | A user action, independent of keys or mouse | `caute_presentation::Intent` |
| Tray | The system-tray icon of the window client | `caute_tray::Tray` |

## 1.5 Use-case diagrams

The book uses UML use-case diagrams with `include`, `extend` and generalisation (p. 108-109).
Mermaid has no use-case diagram, so the diagrams are flowcharts using the legend in
[README.md](README.md#legend). There is one actor, the **User**, plus three secondary
actors: the **Chat core** (with the contacts behind it), the **Desktop** (notification service,
tray, clipboard, file opener) and the **Classic app** (shares the data).

### Session, chats and messages

```mermaid
flowchart LR
    user["actor<br/>User"]
    core["actor<br/>Chat core"]
    desk["actor<br/>Desktop"]
    subgraph sys["Caute"]
        uc1(["UC1 Unlock and start"])
        uc2(["UC2 Open a chat and read"])
        uc3(["UC3 Send a message"])
        uc4(["UC4 Send a file"])
        uc5(["UC5 Receive a file"])
        uc11(["UC11 Be notified of new messages"])
        uc12(["UC12 Quit"])
        ucLoad(["Load chat list"])
        ucMark(["Mark shown messages read"])
        ucProg(["Follow transfer progress"])
    end
    user --- uc1
    user --- uc2
    user --- uc3
    user --- uc5
    user --- uc12
    uc1 -. include .-> ucLoad
    uc2 -. include .-> ucMark
    uc4 -. extend .-> uc3
    uc4 -. include .-> ucProg
    uc5 -. include .-> ucProg
    uc1 --- core
    uc3 --- core
    uc11 --- core
    uc11 --- desk
```

<details><summary>PlantUML source</summary>

```plantuml
@startuml
left to right direction
actor User
actor "Chat core" as Core
actor Desktop
rectangle "Caute" {
  usecase "UC1 Unlock and start" as UC1
  usecase "UC2 Open a chat and read" as UC2
  usecase "UC3 Send a message" as UC3
  usecase "UC4 Send a file" as UC4
  usecase "UC5 Receive a file" as UC5
  usecase "UC11 Be notified" as UC11
  usecase "UC12 Quit" as UC12
  usecase "Load chat list" as L
  usecase "Mark shown messages read" as M
  usecase "Follow transfer progress" as P
}
User -- UC1
User -- UC2
User -- UC3
User -- UC5
User -- UC12
UC1 ..> L : <<include>>
UC2 ..> M : <<include>>
UC4 ..> UC3 : <<extend>>
UC4 ..> P : <<include>>
UC5 ..> P : <<include>>
UC1 -- Core
UC3 -- Core
UC11 -- Core
UC11 -- Desktop
@enduml
```
</details>

### People, groups, profiles and settings

```mermaid
flowchart LR
    user["actor<br/>User"]
    classic["actor<br/>Classic app"]
    subgraph sys["Caute"]
        uc6(["UC6 Connect by link"])
        uc7(["UC7 Answer a contact request"])
        ucInv(["Create invitation link"])
        ucPlan(["Preview the link"])
        uc8(["UC8 Manage a group and its members"])
        uc9(["UC9 Switch profile"])
        ucHid(["Unhide with password"])
        uc10(["UC10 Change the database passphrase"])
        ucSet(["Change settings"])
        uc13(["UC13 Close the window to the tray"])
    end
    user --- uc6
    user --- uc7
    user --- ucInv
    user --- uc8
    user --- uc9
    user --- ucSet
    user --- uc13
    uc6 -. include .-> ucPlan
    ucHid -. extend .-> uc9
    uc10 -. extend .-> ucSet
    classic --- ucSet
```

<details><summary>PlantUML source</summary>

```plantuml
@startuml
left to right direction
actor User
actor "Classic app" as Classic
rectangle "Caute" {
  usecase "UC6 Connect by link" as UC6
  usecase "UC7 Answer a contact request" as UC7
  usecase "Create invitation link" as INV
  usecase "Preview the link" as PLAN
  usecase "UC8 Manage a group and its members" as UC8
  usecase "UC9 Switch profile" as UC9
  usecase "Unhide with password" as HID
  usecase "UC10 Change the database passphrase" as UC10
  usecase "Change settings" as SET
  usecase "UC13 Close the window to the tray" as UC13
}
User -- UC6
User -- UC7
User -- INV
User -- UC8
User -- UC9
User -- SET
User -- UC13
UC6 ..> PLAN : <<include>>
HID ..> UC9 : <<extend>>
UC10 ..> SET : <<extend>>
Classic -- SET
@enduml
```
</details>

The Classic app is tied to "Change settings" because its `settings.properties` gives the
starting values of network and privacy settings (`caute-wiring/src/settings.rs`).

## 1.6 Scenarios (book template, p. 109-110)

The template's fields are *ID*, *Descrizione* (description), *Attori* (actors), *Precondizioni*
(preconditions), *Scenario principale* (main scenario), *Scenari alternativi* (alternative
scenarios) and *Postcondizioni* (postconditions). The book says a scenario "prefigures one or more
test situations, each of which can be written as a test case in terms of the domain entities"
(p. 110). For that reason each scenario below ends with the tests that check it (see
[04-test-plan.md](04-test-plan.md)).

### UC1 Unlock and start

| Field | Content |
|---|---|
| ID | UC1 |
| Descrizione | The user opens the chat database and the chat starts. |
| Attori | User; Chat core; Classic app (holds the data or not) |
| Precondizioni | The program is started. No other program holds the data folder. |
| Scenario principale | 1. The program checks whether a database exists. 2. It tries the stored passphrase, or an empty one, else asks the user. 3. The user types the passphrase. 4. The data lock is taken and the database is opened. 5. The profiles are loaded; one is active. 6. The chat list is loaded and the event stream starts. 7. The chat starts (connects). 8. The main screen shows the chat list. |
| Scenari alternativi | 3a. Wrong passphrase: the user is asked again, and the lock is released. 4a. The database needs an upgrade: the user sees the details and agrees or declines. 4b. The data is in use by the classic app: start fails with the reason. 1a. No database: the user chooses a passphrase (typed twice) or none, then creates the first profile. 7a. The classic app had stopped the chat on this data: the session stops in `Stopped` and the user can start it. |
| Postcondizioni | Phase `Running` (or `Stopped`). The data lock is held. The active profile's chats are in the state. |
| Tests | `usecases.rs`: `unlock_opens_loads_and_starts`, `a_wrong_passphrase_asks_again_and_releases_the_data`, `an_upgrade_happens_only_after_the_user_agreed`, `a_new_database_asks_for_a_profile_then_resumes`; `isolation.rs`: `a_chat_stopped_in_the_classic_app_is_opened_but_not_started`; `presenter.rs`: `a_passphrase_is_asked_for_checked_and_never_shown` |

### UC2 Open a chat and read

| Field | Content |
|---|---|
| ID | UC2 |
| Descrizione | The user opens a chat and reads its messages. |
| Attori | User; Chat core |
| Precondizioni | Phase `Running`. The chat is in the chat list. |
| Scenario principale | 1. The user picks a chat. 2. The conversation is opened around the first unread message. 3. The front end reports which messages it has shown. 4. Those messages are marked read in the core and in the state. 5. Moving up loads older pages; moving down past the loaded part loads newer ones. |
| Scenari alternativi | 2a. Not a conversation (request, pending connection): its card is shown, with a request's first message. 4a. The user marked the chat unread: shown messages are not marked read until another chat is opened. 5a. The user jumps to a quoted or found message: its surroundings are loaded and the conversation is "detached" from its end. 5b. The user asks who added a reaction (R5): in a group the core is asked, once until the reaction changes; in a direct chat the two people are known. The user is named once, as "You". |
| Postcondizioni | `AppState::open` holds the chat. Shown messages are read. |
| Tests | `usecases.rs`: `opening_a_chat_loads_the_page_at_the_first_unread_message_and_reads_it_once_shown`, `older_pages_load_until_the_start`, `jumping_to_a_message_loads_its_surroundings`; `reports_and_reading.rs` (application and presentation); `who_reacted.rs` (presentation) |

### UC3 Send a message

| Field | Content |
|---|---|
| ID | UC3 |
| Descrizione | The user writes and sends a text message, possibly as a reply, with mentions or a timer. |
| Attori | User; Chat core |
| Precondizioni | A conversation the user may write to is open (`Chat::can_send`). |
| Scenario principale | 1. The user types in the composer. 2. The user sends. 3. In a group, typed `@name`s that match exactly one current member become mentions. 4. The core stores and sends the message. 5. The message appears at the end of the conversation and as the chat's preview; the chat moves to the top. 6. Delivery marks update as the core reports them. |
| Scenari alternativi | 1a. Reply: the composer is in mode `Reply`. 1b. Edit: mode `Edit`, refused if `Message::can_edit` is false. 1c. Forward: mode `Forward`. 2a. Empty text and no attachment: nothing happens. 4a. The chat does not allow sending: the notice says so. |
| Postcondizioni | The message is in the core and in `AppState`. The composer is back to `New`. |
| Tests | `usecases.rs`: `sending_appends_the_message_everywhere`, `sending_is_refused_where_the_user_may_not_write`, `only_own_live_messages_are_edited`; `reports_and_reading.rs`: `a_typed_name_goes_out_as_a_mention_in_a_group_only`; `presenter.rs`: `sending_replying_and_editing_go_through_the_composer_modes` |

### UC4 Send a file

| Field | Content |
|---|---|
| ID | UC4 (extends UC3) |
| Descrizione | The user attaches a file, picture, voice or video to a message. |
| Attori | User; Chat core |
| Precondizioni | As UC3. The file is readable. |
| Scenario principale | 1. The user chooses a file in the file browser, pastes one, or drops one on the window. 2. The message is sent with the attachment. A picture gets a thumbnail; a voice or video file gets its length (and a preview frame when `ffmpeg` is present). 3. The transfer moves from waiting to running to complete, and progress is shown. |
| Scenari alternativi | 2a. The chat refuses voice messages: the sound goes as a plain file. 3a. The transfer fails: the reason is shown, and a temporary failure is marked so. |
| Postcondizioni | The message carries a `FileTransfer` in state `Complete`. |
| Tests | `usecases.rs`: `a_file_is_sent_and_its_transfer_completes_by_events`; `presenter.rs`: `the_file_browser_walks_folders_filters_and_attaches`, `an_attachment_and_a_timer_go_out_with_the_message`; e2e `transfer` in `two_profiles_talk_through_the_ports` |

### UC5 Receive a file

| Field | Content |
|---|---|
| ID | UC5 |
| Descrizione | The user accepts a file offered in a message, then opens or saves it. |
| Attori | User; Chat core; Desktop (file opener) |
| Precondizioni | A message with a file in state `Offered` is shown (`FileTransfer::can_receive`). |
| Scenario principale | 1. The user asks to receive. 2. The transfer waits, then runs, then completes, with progress shown. 3. The user opens the file (in the default program) or saves a copy. |
| Scenari alternativi | 1a. The sender cancelled: the notice says so. 2a. The user cancels a running transfer (`can_cancel`); it stays cancelled. 3a. The local copy is encrypted: a decrypted copy is made to open it and removed when another chat is opened, when the open chat is cleared or deleted, and with "Delete files". Pictures shown in the program are decrypted in memory only. |
| Postcondizioni | The file is `Complete`, with a local path. |
| Tests | `usecases.rs`: `an_offered_file_is_received_step_by_step`, `a_running_transfer_can_be_cancelled_and_stays_cancelled`, `decrypted_copies_do_not_outlive_the_chat_they_came_from`, `leaving_a_chat_removes_copies_of_messages_that_are_no_longer_loaded`; `presenter.rs`: `a_file_is_received_opened_and_saved` |

### UC6 Connect by link

| Field | Content |
|---|---|
| ID | UC6 |
| Descrizione | The user pastes a SimpleX link to connect to a contact or join a group. |
| Attori | User; Chat core |
| Precondizioni | Phase `Running`, with an active profile. |
| Scenario principale | 1. The user pastes a link. 2. The link is planned: own, known, new contact, new group, or invalid. 3. The preview is shown. 4. The user connects, optionally incognito. 5. A pending connection appears in the list. 6. As the other side answers, its stage goes `Connecting` → `Ready` and the row becomes a contact. |
| Scenari alternativi | 2a. Own link or invalid link: refused with the reason. 2b. Known: the existing chat is shown. 3a. A link with a profile: a prepared chat is made, which the user connects later (`PrepareConnection`, `ConnectPrepared`). |
| Postcondizioni | A new chat row (pending, then a contact or group). |
| Tests | `usecases.rs`: `a_link_is_planned_before_it_is_used`, `an_invitation_appears_in_the_list_at_once`; `settings_and_details.rs`: `a_link_with_a_profile_is_prepared_shown_and_then_connected`; `presenter.rs`: `connecting_by_link_shows_the_plan_first`; e2e `befriend` |

### UC7 Answer a contact request

| Field | Content |
|---|---|
| ID | UC7 |
| Descrizione | Someone used the user's address. The user accepts or rejects. |
| Attori | User; Chat core |
| Precondizioni | A `ChatRef::Request` row is in the list. |
| Scenario principale | 1. The request appears in the list with its first message. 2. The user accepts, optionally incognito. 3. The request row is replaced by the new contact. |
| Scenari alternativi | 2a. Reject: the row is removed. |
| Postcondizioni | A contact (or nothing). |
| Tests | `usecases.rs`: `a_contact_request_is_accepted_or_rejected`; `settings_and_details.rs`: `a_contact_request_shows_its_first_message`; `presenter.rs`: `a_request_is_answered_and_a_pending_connection_shows_its_link` |

### UC8 Manage a group and its members

| Field | Content |
|---|---|
| ID | UC8 |
| Descrizione | The user creates a group, invites members, and changes roles, removes or blocks members according to their own role. |
| Attori | User; Chat core |
| Precondizioni | The user's role allows the action (`Role::can_manage_members`, `can_act_on`, `assignable`). |
| Scenario principale | 1. The user creates a group with a name. 2. The user invites a contact with a role. 3. The user opens the members, changes a role, or removes a member. |
| Scenari alternativi | 1a. No name: refused. 3a. The target outranks the user: the action is not offered or is refused. 3b. A moderator deletes other members' messages (moderation) or blocks a member for all. |
| Postcondizioni | The group and its members are as changed in the core and the list. |
| Tests | `usecases.rs`: `an_admin_manages_members_below_the_owner`, `an_observer_manages_nobody_and_a_contact_is_not_a_group`, `a_group_needs_a_name`, `inviting_a_member_follows_the_role_rules`, `moderation_needs_rank_over_the_author`; `presenter.rs`: `group_details_and_member_roles_follow_the_users_role` |

### UC9 Switch profile

| Field | Content |
|---|---|
| ID | UC9 |
| Descrizione | The user makes another profile the active one. |
| Attori | User; Chat core |
| Precondizioni | Phase `Running`. More than one profile, or a hidden one with its password. |
| Scenario principale | 1. The user picks a profile. 2. The core makes it active. 3. The open conversation is closed. 4. The profile list and the new profile's chats are loaded. 5. From then on, no event of the old profile reaches the state. |
| Scenari alternativi | 1a. Hidden profile: the user types its password. A wrong one is refused. 5a. A new message arrives for a non-active, visible, unmuted profile: a notification names the profile, and nothing is shown in the list. |
| Postcondizioni | The new profile is active, and the state holds only its chats. |
| Tests | `usecases.rs`: `switching_profile_shows_its_chats_and_closes_the_conversation`; `isolation.rs`: `an_event_of_the_previous_profile_is_not_applied_after_a_switch`, `other_profiles_notify_by_the_preview_setting_and_hidden_ones_never`; `presenter.rs`: `profiles_are_listed_switched_created_and_hidden_ones_need_the_password` |

### UC10 Change the database passphrase (settings and database)

| Field | Content |
|---|---|
| ID | UC10 (extends "Change settings") |
| Descrizione | The user changes the database passphrase. Other database actions (export, import, delete files, delete everything) follow the same pattern: stop the chat, act, start again. |
| Attori | User; Chat core |
| Precondizioni | The database is open (`Running` or `Stopped`). |
| Scenario principale | 1. The user types the current and new passphrase. 2. The new one is checked (`passphrase_problem`, and it must differ). 3. The chat is stopped if running. 4. The core re-encrypts. 5. The database is closed and opened again with the new passphrase. 6. The chat list is reloaded, and the chat starts again if it was running. |
| Scenari alternativi | 4a. Wrong current passphrase: nothing changes, and the chat goes on. 5a. It does not open again: phase `Failed`. |
| Postcondizioni | Same phase as before, new passphrase. |
| Tests | `settings_and_details.rs`: `the_passphrase_is_changed_with_the_chat_stopped_and_the_chat_goes_on`, `a_stopped_chat_stays_stopped_after_a_passphrase_change`, `an_import_ends_at_the_unlock_screen_with_the_archives_passphrase`; e2e `passphrase_reopening_and_refused_network_settings` |

### UC11 Be notified of new messages

| Field | Content |
|---|---|
| ID | UC11 |
| Descrizione | A new message arrives while the user is not looking at the program. |
| Attori | Chat core (primary: it starts the scenario); Desktop |
| Precondizioni | Phase `Running`. The window or terminal does not have focus (`App::set_attended(false)`). |
| Scenario principale | 1. The core reports new messages. 2. For each unread message whose chat notifies (`Chat::notifies`, mentions-only and muted respected), a notification is composed according to the preview setting (message text / contact name / hidden). 3. The desktop shows it. 4. A click on it brings the window up. |
| Scenari alternativi | 1a. The user is looking: no notification. 3a. No session bus: `notify-send` with content-free text. 2a. Another profile: see UC9 5a. |
| Postcondizioni | A notification was shown, and the message is in the state. |
| Tests | `usecases.rs`: `errors_of_a_job_become_the_notice_and_unattended_messages_notify`; `isolation.rs`: `other_profiles_notify_by_the_preview_setting_and_hidden_ones_never`; `caute-platform` notifier unit tests on `FakeBus` |

### UC12 Quit

| Field | Content |
|---|---|
| ID | UC12 |
| Descrizione | The user ends the program. |
| Attori | User; Chat core |
| Precondizioni | Any phase. |
| Scenario principale | 1. The user quits (a key, a menu, the tray's Quit, or closing the window when it does not go to the tray). 2. The front end leaves its loop. 3. The worker finishes queued jobs. 4. The chat stops and the database is closed. 5. The event pump ends. 6. The data locks are released. |
| Scenari alternativi | 1a. Quitting with a plain key, or while a transfer runs: the user is asked first. |
| Postcondizioni | No thread left, the database closed, no lock held. |
| Tests | `presenter.rs`: `quitting_by_a_plain_key_asks_first_and_stopping_a_transfer_too`; `caute-application` worker unit test `jobs_run_in_order_and_finish_waits_for_them` |

### UC13 Close the window to the tray

| Field | Content |
|---|---|
| ID | UC13 (window client) |
| Descrizione | The user clicks the window's close button. |
| Attori | User; Desktop (tray) |
| Precondizioni | The window client runs. |
| Scenario principale | 1. The close button is pressed. 2. `close_decision(tray_shown, behavior)` decides `Hide`, `Quit` or `Ask`. 3. `Hide`: the window hides and the program keeps running in the tray. |
| Scenari alternativi | 2a. No tray shows the icon: always `Quit` (the window could not be brought back). 2b. `Ask`: a question is shown, and the user may have the answer remembered. |
| Postcondizioni | The window is hidden, or UC12 runs. |
| Tests | `presenter.rs`: `closing_the_window_asks_once_and_the_settings_offer_three_choices` (covers `close_decision`) |

### UC14 Correct a misspelled word

| Field | Content |
|---|---|
| ID | UC14 (window client) |
| Descrizione | Misspelled words of the message being written are marked, and the user corrects one. |
| Attori | User; Desktop (installed dictionaries, locale, keyboard layouts) |
| Precondizioni | A chat is open, spell checking is on, a dictionary of the user's language is installed. |
| Scenario principale | 1. The user finishes a word. 2. The word is looked up in the languages that are on. 3. No language accepts it: it is marked. 4. The user asks for suggestions (right click, F7, `z=`). 5. The user picks one, and it replaces the word as one undo step. |
| Scenari alternativi | 2a. A link, a name, code, a word with digits, in capitals or too long: not looked up. 2b. No language that is on has the word's alphabet: not marked. 2c. A dictionary is too slow: it is no longer used, and the settings say so. 4a. The text changes before the suggestions arrive: they are dropped. 5a. "Add to dictionary": the word is kept in the user's own list. 5b. "Ignore": it is accepted until the program ends. |
| Postcondizioni | The message holds the correction. Nothing of the text was stored or sent. |
| Tests | `caute-application/tests/spelling.rs`, `caute-presentation/tests/spelling.rs`, `caute/src/tests_spelling.rs`, `caute-spell/tests/dictionaries.rs` |

### UC15 Run a script on the message

| Field | Content |
|---|---|
| ID | UC15 |
| Descrizione | A program of the user's rewrites the message being written, or the selected part of it. |
| Attori | User; Desktop (the scripts folder, processes) |
| Precondizioni | A chat the user can write in is open. |
| Scenario principale | 1. The user asks for the scripts (F9, `!`, right click). 2. The executable files of the folder are listed. 3. The user picks one. 4. It gets the text on its standard input, in the background. 5. Its output replaces the text as one undo step. |
| Scenari alternativi | 2a. No scripts: the folder and an example are shown, and the folder is made if the user asks. 2b. A file others can change, or not executable: named with the reason, not offered. 4a. Esc, the time limit, too much output: the script and what it started are killed, the text stays. 5a. It failed or printed nothing: the text stays, the reason is shown. 5b. The text or the chat changed meanwhile: the result is held and offered in that chat. |
| Postcondizioni | The message holds the output. Nothing was sent. |
| Tests | `caute-application/tests/scripts.rs`, `caute-presentation/tests/scripts.rs`, `caute/src/tests_scripts.rs`, `caute-platform/src/scripts.rs`, `scripts/run.rs` |

## 1.7 Traceability of this phase

The matrix requirement → use case → model elements → code → tests is in
[11-traceability.md](11-traceability.md), in the form of the book's matrix (p. 105).
