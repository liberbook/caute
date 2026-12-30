# 3. *Analisi del problema* (problem analysis)

Book: "Analisi del problema", "Architettura logica", "Schemi architetturali", "Layers"
(p. 111-114); the worked example's logical architecture (p. 147-160).

The book separates analysis from design: analysis "does not aim to describe which structural and
behavioural properties the solving system must have: that is the goal of design" (p. 111). Its
product is the ***architettura logica*** (logical architecture): "a UML model that describes the
structure (the set of parts), the expected behaviour (of the whole and of each part) and the
interactions, as they can be deduced from the requirements, the problem's features and the
domain, *without any reference to the implementing technologies*" (p. 111). It is "as
independent as possible of any assumption about the implementation environment" (p. 112). It is
the reference for risk analysis, the work plan, the test plan and the choice of technology.

This page gives that logical architecture for Caute in the book's three views. It names
**logical subsystems, not crates**. The crates appear only in [05-design-layers.md](05-design-layers.md),
which maps one onto the other.

## 3.1 Problems found in the scenarios

Reading the scenarios of [01-requirements.md](01-requirements.md) the way the book does (p. 147)
gives these problems:

| P | Problem | From |
|---|---|---|
| P1 | Talk to a chat engine that already exists, holds the data and decides everything about the protocol | UC1-UC10 |
| P2 | Share that data safely with another program that may start at any time | UC1, R2 |
| P3 | React to things that happen outside (messages, deliveries, file progress, connections) while the user acts | UC2-UC7, UC11 |
| P4 | Offer the same functions through two very different user interfaces | R13 |
| P5 | Keep each profile's information apart | UC9 |
| P6 | Settings that come from two places (the classic app's and this program's own) | UC10, N2 |
| P7 | A capability (calls) that must have a place but no implementation | R12 |

## 3.2 Structure view: the logical architecture

The book builds the logical architecture from Jacobson's three kinds of object: *entity* (the
information of the domain), *boundary* (the interface with the outside), and *control* (the glue
that carries out the use cases) (p. 112-113). These become **vertical layers**: *entità*,
*presentazione*, *applicazione/controllo*. Below them come **horizontal layers**: the application
level, then an adaptation layer that "could become a real middleware", then the operating
platform (p. 113-114, Figure 81 on p. 148). Dashed arrows are ***dipendenze logiche*** (logical
dependencies). Two rules come with them. A logical dependency means "needs information from",
not "calls" (p. 150). The control layer must never depend on presentation, which the book states
as a non-functional requirement (p. 149).

The same form applied to this problem:

```mermaid
flowchart TB
    subgraph APP["Livello applicativo (application level)"]
        direction LR
        subgraph PRES["Presentazione (boundary)"]
            direction TB
            TV["Terminal view"]
            WV["Window view"]
            SL["Screen logic<br/>(shared by both views)"]
            TV -.-> SL
            WV -.-> SL
        end
        subgraph CTRL["Controllo (control)"]
            direction TB
            CON["Contracts<br/>(interfaces to the outside)"]
            UCS["Use cases"]
            ST["Session state<br/>and its changes"]
            UCS -.-> CON
            UCS -.-> ST
        end
        subgraph DOM["Dominio (entity)"]
            DM["Domain model<br/>chats, messages, files,<br/>profiles, members, rules"]
        end
        SL -.-> UCS
        SL -.-> ST
        CTRL -.-> DM
        SL -.-> DM
    end
    subgraph ADA["Adattamento / middleware (adaptation layer)"]
        direction LR
        CA["Chat-engine adapter<br/>(commands, events, mapping)"]
        DA["Desktop adapter<br/>(notifications, files, settings,<br/>locks, clipboard, tray)"]
    end
    subgraph PLAT["Piattaforma operativa (operating platform)"]
        direction LR
        ENG["Chat engine"]
        OS["Desktop and operating system"]
    end
    CA -.->|realises| CON
    DA -.->|realises| CON
    CA -.-> ENG
    DA -.-> OS
    WV -.-> OS
    TV -.-> OS
```

<details><summary>PlantUML source</summary>

```plantuml
@startuml
package "Livello applicativo" {
  package "Presentazione" {
    [Terminal view] ..> [Screen logic]
    [Window view] ..> [Screen logic]
  }
  package "Controllo" {
    [Use cases] ..> [Contracts]
    [Use cases] ..> [Session state]
  }
  package "Dominio" {
    [Domain model]
  }
  [Screen logic] ..> [Use cases]
  [Screen logic] ..> [Session state]
  [Screen logic] ..> [Domain model]
  [Use cases] ..> [Domain model]
}
package "Adattamento" {
  [Chat-engine adapter]
  [Desktop adapter]
}
package "Piattaforma operativa" {
  [Chat engine]
  [Desktop and OS]
}
[Chat-engine adapter] ..> [Contracts] : realises
[Desktop adapter] ..> [Contracts] : realises
[Chat-engine adapter] ..> [Chat engine]
[Desktop adapter] ..> [Desktop and OS]
[Window view] ..> [Desktop and OS]
[Terminal view] ..> [Desktop and OS]
@enduml
```
</details>

The book's example puts the contracts (interfaces) inside the control subsystem, split into "a
contracts part and a realisation part", so that the outside depends on control and never the
reverse (p. 153). This architecture follows that choice. The contracts are owned by Control, and
the adaptation layer *realises* them. The arrow from the adaptation layer to Control is a
logical dependency that points upwards. That is not a breach: it is the Explicit Interface
arrangement the book takes from POSA4 (p. 126). Design calls it Dependency Inversion, and
[05-design-layers.md](05-design-layers.md) discusses it.

### Logical subsystems and their responsibilities

| Subsystem | Jacobson kind | Responsibility | Glossary terms it uses |
|---|---|---|---|
| Domain model | entity | The things of the problem and their rules, such as what may be edited, who may moderate, how a transfer progresses, how chats are ordered | chat, message, file transfer, profile, member, role, tag |
| Use cases | control | One action of a scenario each: check the rule, ask the outside, report what happened | all actions of UC1-UC13 |
| Session state | control | The one picture of what is known now (phase, profiles, chats, open chat, notice), changed only by events | session, notice |
| Contracts | control | What the use cases need from the outside, stated without technology | chat engine, notification, clipboard |
| Screen logic | boundary | What is on screen, in words and order. Turns user actions into intents. The same for both views | intent, front end |
| Terminal view, Window view | boundary | Draw the screen logic's output and read keys or the pointer | front end, tray |
| Chat-engine adapter | adaptation | Speaks the engine's language and translates it to and from domain terms | chat core |
| Desktop adapter | adaptation | Notifications, opening files, preferences, the classic app's settings and lock, clipboard | classic app, notification |

The book's quality checklist (p. 112) asks four questions.

- Can one descend through levels of abstraction? Yes: three bands, then subsystems.
- Are the dependencies logical rather than implementation-driven? Yes: every arrow is "needs
  information from".
- Do terms appear that are not in the glossary? Two do: "contracts" and "intent". Intent is in
  the glossary. Contracts is a term of the method, not of the problem.
- Are glossary terms missing? "Tray" is used only by the window view, which is a boundary
  detail. Calls (R12) have only a contract and no subsystem, by design.

## 3.3 Interaction view

The book asks, for each pair of communicating parts, whether communication is direct or
indirect, and whether it is a request–response, a dispatch, or an event/signal. It also asks
whether the system is concentrated or distributed, homogeneous or heterogeneous. It advises
picking "the least constraining form" and not collapsing everything into method calls too early
(p. 151-153).

| Parts | Nature of the information | Logical form chosen | Why |
|---|---|---|---|
| Screen logic → Use cases | a user action | **dispatch** (fire and forget): the screen must never wait | UI responsiveness (N1). Results come back as state changes, not as replies |
| Use cases → Contracts → Chat engine | commands to the engine | **request–response**, synchronous on a background executor | The engine answers each command. A use case needs the answer to report an event |
| Chat engine → Session state | things that happened (new message, delivery, progress) | **event/signal**, indirect: the engine does not know who listens | The engine emits events at its own pace (P3) |
| Session state → Screen logic | "something changed, and which part" | **event (notification)**; the screen pulls a snapshot when it is ready | Decouples the threads that change the state from the one that draws |
| Screen logic → Contracts (questions such as details, settings) | data that is not session state | request–response on the background executor, the answer posted back | Kept out of the session state |
| Desktop → Window view (tray click, notification click, second start) | a request to show the window | **event** into the view's loop | These come from other processes |

The system is **concentrated** (one process) but **heterogeneous**: the engine is a Haskell
library with its own runtime, inside a Rust program. This is the main source of the abstraction
gap below.

## 3.4 Behaviour view

The book expresses the expected behaviour of each part through its **test plan**, written before
design (p. 115-117, 158-162). It expresses the system's behaviour through an interface and one
sequence diagram (p. 162-164). For this system:

- **Expected behaviour of the parts** is in [04-test-plan.md](04-test-plan.md): one table of
  stimulus → expected response per logical subsystem.
- **Behaviour of the whole** is one life cycle, the session. It is closed until unlocked, open
  and running while the user works, possibly stopped, and closed again at the end. At the
  logical level:

```mermaid
stateDiagram-v2
    [*] --> Closed
    Closed --> Opening : user gives passphrase
    Opening --> Closed : refused (wrong passphrase, upgrade declined, data in use)
    Opening --> NeedsProfile : opened, no profile
    NeedsProfile --> Working : first profile created
    Opening --> Working : opened, profile active
    Working --> Paused : user stops the chat
    Paused --> Working : user starts the chat
    Working --> Closed : data closed (import, delete all)
    Working --> [*] : quit
    Paused --> [*] : quit
```

The design version with the code's real `Phase` enum is in
[08-design-behaviour.md](08-design-behaviour.md#81-session-phase).

## 3.5 *Abstraction gap* (the distance from problem to technology)

The book measures the distance between the abstractions of the problem and those of the
available platform. Higher-level platforms start "closer to the application domain, reducing the
abstraction gap" (p. 95). Here the gap is large on both sides:

| Side | What the problem speaks of | What the technology offers | Gap filled by (design) |
|---|---|---|---|
| Chat engine | chats, messages, files, profiles, events | a C ABI (`chat_migrate_init`, `chat_send_cmd`, `chat_recv_msg_wait`, ...) over a Haskell runtime. Commands are strings such as `/_send ...`, answers are JSON `{"result"}`/`{"error"}`, every returned string must be `free()`d, and field names change between core versions | three adaptation crates: `caute-ffi` (safe handle over `dlopen` and the GHC runtime), `caute-wire` (JSON types and command strings, tolerant of unknown tags), `caute-gateway` (ports implemented, JSON mapped to domain types) |
| Window | lists, bubbles, text fields, menus, a tray | a pixel buffer (`softbuffer`), window events (`winit`), font files, X11 and D-Bus protocols. There is no toolkit, by requirement N1 | `caute-font` (reads fonts, fills glyphs), `caute-draw` (canvas, choice of fonts, images), `caute-ui` (retained widget tree, text editing, virtual list, file chooser), `caute-tray` (StatusNotifierItem and XEmbed), `caute-dbus` (a D-Bus client written by hand) |
| Terminal | the same screens | a character grid (`ratatui`, `crossterm`) | small: `caute-tui/src/ui` |
| Desktop | "notify", "open", "the classic app is running" | D-Bus `org.freedesktop.Notifications`, `xdg-open`, `fcntl` record locks, `/proc` scans, inotify | `caute-platform`, `caute-ffi::record_lock`, `caute-wiring::guard` |
| Spelling | "this word is misspelled", "did you mean" | Hunspell `.aff`/`.dic` files in one of many encodings, the `spellbook` engine, `_XKB_RULES_NAMES` on the X11 root window | `caute-spell`; `SpellingDesk` for threads and time limits |
| Scripts | "rewrite this text with my program" | processes, pipes that block, process groups, file permissions | `caute-platform::scripts`, two calls in `caute-ffi::process`; `ScriptDesk` for the rules |

Filling the window gap required about 21,000 lines (`caute-font`, `caute-draw`, `caute-ui`, `caute-tray`, `caute-dbus`).
This is the price of requirement N1, and the largest single risk (below).

## 3.6 *Analisi dei rischi* (risk analysis)

The book analyses risks for the process, as "the critical parts in relation to resources, skills
and technologies" (p. 114), and for the product, through dependability (p. 115).

| Risk | Kind | Mitigation in the architecture |
|---|---|---|
| The core cannot be hosted from Rust (runtime, threads, memory) | technology | Phase 0 spike, `caute-probe`. `caute-ffi` is the only `unsafe` crate |
| The core's JSON changes between versions (7.0 → 7.1) | interoperability | `caute-wire` decodes unknown tags to `Unknown`. Fixtures recorded from core 7.1.6 |
| Two programs on one database corrupt it | data safety (critical) | `DataLock` + `ClassicProbes` + `SharedDataGuard` holding the classic app's `fcntl` lock |
| Wrong settings, e.g. running without the user's proxy | security | Classic settings are read at start and pushed before `/_start`. The chat is not started if the core refuses them (`Session::start` in `caute-gateway/src/session.rs`) |
| Events applied before the command that caused them | correctness | the `turn` mutex in `App` |
| Hand-drawn UI: text shaping, accessibility, IME | technology, usability | Stated as known limits in `docs/PLAN.md`. Font traits leave room for a shaper. The terminal client is unaffected |
| Passphrase leakage | security | `Secret` wiped on drop. Never stored. `notify-send` used without content |

## 3.7 *Piano di lavoro* (work plan)

The book derives the work plan from the logical architecture and the risks, and sorts
requirements into essential, desirable and optional, to be delivered in releases (p. 118). The
plan actually followed (`docs/PLAN.md`, "Phases") was:

| Phase | Content | Book's step (p. 99) |
|---|---|---|
| 0 | Spike: host the core, record fixtures | risky parts first |
| 1 | Domain, application, gateway, platform | prototype of the core subsystems |
| 2 | Presentation and terminal client: all of text chat and files (R3-R9) | essential requirements, primary scenarios |
| 3 | Window client, notifications | second iteration |
| 4 | Remaining parity: network, privacy, database, tray, console (R10, R13) | secondary requirements |
| 5 | Later: calls, linked mobile, channels | optional |
