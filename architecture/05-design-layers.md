# 5. *Progetto*: the layered architecture (design: layers)

Book: "Layers", "Layer verticali", "Livelli orizzontali" (p. 113-114); "Sviluppo top-down"
(p. 123-128), where the first design question, *how to organise the required functions in
coherent sets that can be developed and changed independently?*, is answered with the POSA4
**Layers** pattern (p. 124-125). Then come **Domain Model**, **Explicit Interface** +
**Encapsulated Implementation**, **Broker** and, for the presentation, **MVC** / **PAC**
(p. 125-128). The worked example's layer diagram is Figure 81 (p. 148), and its rules are on
p. 149.

## 5.1 The book's layering schemes

The book gives three schemes, all *"puramente logic[i]"* ("purely logical", p. 125, 149):

| Scheme | Layers, top to bottom | Page |
|---|---|---|
| Jacobson's vertical layers | *presentazione* (boundary) · *applicazione / controllo* (control) · *entità* / *dominio* (entity) | 112-114, 148 |
| Horizontal layers | *livello applicativo* (application level) · *servizi di base* (basic services) / middleware · *piattaforma di supporto* (support platform) · *sistema operativo* (operating system) | 114, 148 |
| POSA4 Layers in design | *Presentazione* · *Processi di business* (business processes) · *Oggetti di business* (business objects) · *Infrastruttura* (infrastructure) · *Accesso* (access, e.g. databases) | 125 |

The book's dependency rules (p. 149):

1. The heart of the application (control) depends on the domain model.
2. The whole application layer depends on the adaptation layer below it, which depends on the
   operating platform.
3. Presentation depends on control, *"e non viceversa"* ("and not the other way round").
4. Interfaces (contracts) live in the control layer, so that an outer part depends on control
   and not the reverse (p. 153).

## 5.2 The layer diagram of Caute, in the book's form

The form is Figure 81: one band per horizontal layer, with the vertical layers side by side in
the application band, and dashed arrows for the dependencies. Every arrow below is a real
`[dependencies]` entry of a `Cargo.toml`, confirmed with `cargo tree` (table 5.3). To stay
readable, the diagram leaves out an arrow that a longer path already implies: for example,
`caute-presentation → caute-domain` exists but is not drawn.

```mermaid
flowchart TB
    subgraph APP["Livello applicativo (application level)"]
        direction LR
        subgraph PRES["Presentazione"]
            direction TB
            TUI["caute-tui<br/>(terminal client)"]
            GUI["caute<br/>(window client)"]
            PRESN["caute-presentation<br/>(Presenter, view models, Intent)"]
        end
        subgraph CTRL["Controllo"]
            APPL["caute-application<br/>(ports = contracts, use cases,<br/>AppState / Store, App)"]
        end
        subgraph DOMN["Dominio"]
            DOM["caute-domain"]
        end
    end
    subgraph COMP["Composition root"]
        WIR["caute-wiring"]
    end
    subgraph ADA["Adattamento / servizi di base (adaptation, basic services)"]
        direction LR
        GW["caute-gateway"]
        WIRE["caute-wire"]
        PLATF["caute-platform"]
        SPELL["caute-spell"]
        UI["caute-ui"]
        TRAY["caute-tray"]
        DRAW["caute-draw"]
        FONT["caute-font"]
        DBUS["caute-dbus"]
        FFI["caute-ffi"]
    end
    subgraph OSP["Piattaforma operativa (operating platform)"]
        direction LR
        CORE[("libsimplex.so<br/>(loaded at run time)")]
        EXT["crates.io: winit, softbuffer, arboard,<br/>image, ratatui, crossterm,<br/>serde, libloading, libc, x11rb"]
        LNX["Linux, X11 / Wayland, D-Bus"]
    end
    TUI -.-> PRESN
    GUI -.-> PRESN
    PRESN -.-> APPL
    APPL -.-> DOM
    TUI -.-> WIR
    GUI -.-> WIR
    GUI -.-> UI
    GUI -.-> TRAY
    WIR -.-> GW
    WIR -.-> PLATF
    WIR -.-> SPELL
    WIR -.-> FFI
    GW -.->|implements ports of| APPL
    PLATF -.->|implements ports of| APPL
    SPELL -.->|implements ports of| APPL
    GW -.-> WIRE
    GW -.-> FFI
    PLATF -.-> DBUS
    TRAY -.-> DBUS
    TRAY -.-> DRAW
    UI -.-> DRAW
    FFI -.->|dlopen| CORE
    ADA -.-> EXT
    TUI -.-> EXT
    ADA -.-> LNX
```

<details><summary>PlantUML source</summary>

```plantuml
@startuml
package "Livello applicativo" {
  package "Presentazione" {
    [caute-tui]
    [caute]
    [caute-presentation]
  }
  package "Controllo" {
    [caute-application]
  }
  package "Dominio" {
    [caute-domain]
  }
}
package "Composition root" {
  [caute-wiring]
}
package "Adattamento / servizi di base" {
  [caute-gateway]
  [caute-wire]
  [caute-platform]
  [caute-spell]
  [caute-ui]
  [caute-tray]
  [caute-draw]
  [caute-font]
  [caute-dbus]
  [caute-ffi]
}
package "Piattaforma operativa" {
  database "libsimplex.so" as core
  [crates.io libraries] as ext
  [Linux X11 Wayland D-Bus] as lnx
}
[caute-tui] ..> [caute-presentation]
[caute] ..> [caute-presentation]
[caute-presentation] ..> [caute-application]
[caute-application] ..> [caute-domain]
[caute-tui] ..> [caute-wiring]
[caute] ..> [caute-wiring]
[caute] ..> [caute-ui]
[caute] ..> [caute-tray]
[caute-wiring] ..> [caute-gateway]
[caute-wiring] ..> [caute-platform]
[caute-wiring] ..> [caute-spell]
[caute-wiring] ..> [caute-ffi]
[caute-gateway] ..> [caute-application] : implements ports
[caute-platform] ..> [caute-application] : implements ports
[caute-spell] ..> [caute-application] : implements ports
[caute-gateway] ..> [caute-wire]
[caute-gateway] ..> [caute-ffi]
[caute-platform] ..> [caute-dbus]
[caute-tray] ..> [caute-dbus]
[caute-tray] ..> [caute-draw]
[caute-ui] ..> [caute-draw]
[caute-draw] ..> [caute-font]
[caute-ffi] ..> core : dlopen
@enduml
```
</details>

`caute-probe` is a separate spike binary that depends only on `caute-ffi` and is not part of either
client, so it is left out.

**The dependency rule as it holds in this code.** Within the application band, arrows go only
from presentation to control to domain (book rules 1 and 3). The adaptation band depends
*upwards* on `caute-application`, because that is where the ports are declared (book rule 4: the
contracts live in control). No crate of the application band depends on any crate of the
adaptation band. The binaries reach the adaptation band only through `caute-wiring`, except for the
window client's own drawing crates `caute-ui` and `caute-tray` (see 5.5).

## 5.3 Verification table: crate → direct dependencies

Source: `cargo tree -p <crate> --depth 1 --edges normal` on `master` (offline, metadata only),
compared with each `Cargo.toml`. They agree for every crate. Dev-dependencies are listed apart.

| Crate | Lines (src) | Direct dependencies (normal) | Dev-only | Allowed by the rule? |
|---|---:|---|---|---|
| `caute-domain` | 1,743 | *(none)* | | yes: the domain depends on nothing |
| `caute-application` | 8,388 | `caute-domain` | | yes |
| `caute-presentation` | 10,097 | `caute-application`, `caute-domain` | `caute-application[testing]` | yes |
| `caute-wire` | 3,153 | `serde`, `serde_json` | | yes: infrastructure, knows no inner crate |
| `caute-ffi` | 1,173 | `libc`, `libloading` | | yes |
| `caute-gateway` | 8,407 | `caute-application`, `caute-domain`, `caute-wire`, `caute-ffi`, `serde_json`, `image` | `caute-application[testing]` | yes: implements ports |
| `caute-dbus` | 1,407 | *(none)* | | yes |
| `caute-platform` | 3,718 | `caute-application`, `caute-domain`, `caute-dbus` | `caute-dbus[testing]` | yes: implements ports |
| `caute-spell` | 453 | `caute-application`, `spellbook`, `x11rb` | | yes: implements ports |
| `caute-font` | 3,543 | *(none)* | | yes: knows fonts only |
| `caute-draw` | 4,584 | `caute-font`, `image`, `unicode-segmentation` | | yes |
| `caute-ui` | 9,921 | `caute-draw`, `winit`, `softbuffer`, `arboard` | | yes |
| `caute-tray` | 2,574 | `caute-dbus`, `caute-draw`, `x11rb` | | yes |
| `caute-wiring` | 917 | `caute-application`, `caute-domain`, `caute-gateway`, `caute-platform`, `caute-spell`, `caute-ffi` | | yes: composition root |
| `caute-tui` | 3,718 | `caute-application`, `caute-domain`, `caute-presentation`, `caute-wiring`, `ratatui`, `crossterm`, `unicode-width` | `caute-application[testing]` | see 5.5 |
| `caute` | 7,851 | `caute-application`, `caute-domain`, `caute-presentation`, `caute-wiring`, `caute-ui`, `caute-tray` | `caute-application[testing]` | see 5.5 |
| `caute-probe` | 262 | `caute-ffi` | | tool |

Checks that follow from the table:

- `caute-domain` has an empty dependency list, so the domain is pure.
- No crate among `caute-domain`, `caute-application` and `caute-presentation` depends on `caute-wire`,
  `caute-ffi`, `caute-gateway`, `caute-platform`, `caute-dbus`, `caute-ui`, `caute-draw`, `caute-font` or `caute-tray`. The
  compiler enforces this.
- `serde` / JSON appears only in `caute-wire` and `caute-gateway`.
- `unsafe`: the workspace lint forbids it everywhere except `caute-ffi` (`docs/RULES.md`; the
  `[lints.rust]` table of `caute-ffi/Cargo.toml`).

## 5.4 Mapping the book's layers onto the crates

| Book layer (scheme) | Crate(s) | Why |
|---|---|---|
| *Dominio* / *entità* (Jacobson); *Oggetti di business* (POSA4) | `caute-domain` | entities, value objects and rules, no IO |
| *Controllo* / *applicazione* (Jacobson); *Processi di business* (POSA4) | `caute-application` | use cases (`usecases/*.rs`), the session state (`state.rs`), the contracts (`ports.rs`, `ports/*.rs`), the application façade `App` |
| *Presentazione* (Jacobson and POSA4), screen logic | `caute-presentation` | `Presenter`, view models, `Intent`; no terminal, pixels or JSON |
| *Presentazione*, the views (boundary objects) | `caute-tui` (`ui/`, `keys.rs`, `run.rs`), `caute` (`view/`, `shell.rs`, `keys.rs`, `rows.rs`) | draw view models, turn input into intents |
| *Servizi di base* / middleware (adaptation layer, Exp09Platform in the example) for the chat engine | `caute-gateway`, `caute-wire` | translate between the contracts and the engine's command language |
| *Infrastruttura* (POSA4) | `caute-platform`, `caute-dbus`, `caute-spell` | domain-independent services: notifications, opener, clipboard, preferences, locks, paths, dictionaries |
| *Accesso* (POSA4: access to external stores) | `caute-gateway` (through the core, which owns the SQLite databases), `caute-platform::FilePreferences` (own preferences files) | this program never opens a database itself: the core does |
| *Piattaforma di supporto* (support platform) | `caute-ffi` + `libsimplex.so`; `caute-ui`, `caute-draw`, `caute-font`, `caute-tray` over winit/softbuffer/x11rb | the bindings and the hand-written UI toolkit form a platform that the views are built on |
| *Sistema operativo* | Linux, X11/Wayland, D-Bus session bus | |
| (no book layer) composition | `caute-wiring` and each binary's `main.rs` | chooses the concrete adapters (see 5.5) |

## 5.5 Where the code's layering differs from the book's scheme

1. **The front ends depend on `caute-application` directly, not only on `caute-presentation`.** Both
   binaries name `App` and `Ports` in `main.rs` to build the application
   (`App::new(ports)`, `app.shutdown()`), because the binary is also the composition root. In
   the book's scheme the view would depend only on control's contracts. The views themselves
   (`caute-tui/src/ui`, `caute/src/view`) speak only to the `Presenter`. This is the
   usual Clean Architecture arrangement ("main" belongs to the outermost ring), not a leak.
2. **Contracts depend downwards on the adaptation band.** This was discussed in 3.2. The
   book's own example places the interfaces in the control package and lets the outer parts
   depend on them (p. 153), so the upward arrows `caute-gateway → caute-application` and
   `caute-platform → caute-application` follow the book. They are Dependency Inversion in design terms.
3. **A separate composition layer.** The book does not name one. `caute-wiring` is a crate of its
   own, depended on by both binaries, so that only it names `CoreGateway`, `DesktopNotifier`,
   `DataLock` and the other concrete types. A small exception: `caute/src/instance.rs`
   calls `caute_wiring::peer_uid` and `caute_wiring::own_uid` (re-exported from `caute-ffi`) outside
   `main.rs`. That is the window client's single-instance socket. `docs/RULES.md` says "only a
   binary's `main.rs` names concrete infrastructure types". The rule is bent here, harmlessly,
   since these are free functions and not port implementations.
4. **The window client depends on its toolkit crates directly** (`caute-ui`, `caute-tray`, and
   through them `caute-draw`, `caute-dbus`). In the book's horizontal scheme this is presentation
   using the support platform, which is allowed: a view may depend on the platform's API.
   `caute-tray` and `caute-platform` share `caute-dbus`. It is a basic service used by two adapters.
5. **The presentation layer does a little IO.** `caute-presentation/src/files.rs` implements the
   `Folders` trait with `LocalFolders`, which calls `std::fs::read_dir` (lines 44-63). Reading
   `$HOME` happens in `files.rs:63` and `composer.rs:138, 532`. The file browser's data comes
   from the disk without passing through a port of `caute-application`. The seam is there, because
   `Folders` is a trait and tests use `FakeFolders`. Strictly, though, the adapter lives in the
   presentation layer and not in the adaptation layer. See [12-assessment.md](12-assessment.md).
6. **The fake backend lives inside the control layer** (`caute-application/src/testing/`, behind
   the `testing` feature). The book's mock objects are test artefacts, and putting them in the
   application crate makes them available to every other crate's tests and to `--demo`. Release
   builds do not include it: the binaries' `demo` feature is off by default.
7. **No separate *Accesso* layer.** The core owns persistence, so the POSA4 access layer is
   inside the external platform. The program's own persistence (preferences files) is in
   `caute-platform`.
