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

## 5.2 The layer diagram of SimpleX Lite, in the book's form

The form is Figure 81: one band per horizontal layer, with the vertical layers side by side in
the application band, and dashed arrows for the dependencies. Every arrow below is a real
`[dependencies]` entry of a `Cargo.toml`, confirmed with `cargo tree` (table 5.3). To stay
readable, the diagram leaves out an arrow that a longer path already implies: for example,
`sx-presentation → sx-domain` exists but is not drawn.

```mermaid
flowchart TB
    subgraph APP["Livello applicativo (application level)"]
        direction LR
        subgraph PRES["Presentazione"]
            direction TB
            TUI["simplex-tui<br/>(terminal client)"]
            GUI["simplex-lite<br/>(window client)"]
            PRESN["sx-presentation<br/>(Presenter, view models, Intent)"]
        end
        subgraph CTRL["Controllo"]
            APPL["sx-application<br/>(ports = contracts, use cases,<br/>AppState / Store, App)"]
        end
        subgraph DOMN["Dominio"]
            DOM["sx-domain"]
        end
    end
    subgraph COMP["Composition root"]
        WIR["sx-wiring"]
    end
    subgraph ADA["Adattamento / servizi di base (adaptation, basic services)"]
        direction LR
        GW["sx-gateway"]
        WIRE["sx-wire"]
        PLATF["sx-platform"]
        SPELL["sx-spell"]
        UI["sx-ui"]
        TRAY["sx-tray"]
        DRAW["sx-draw"]
        FONT["sx-font"]
        DBUS["sx-dbus"]
        FFI["sx-ffi"]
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
    [simplex-tui]
    [simplex-lite]
    [sx-presentation]
  }
  package "Controllo" {
    [sx-application]
  }
  package "Dominio" {
    [sx-domain]
  }
}
package "Composition root" {
  [sx-wiring]
}
package "Adattamento / servizi di base" {
  [sx-gateway]
  [sx-wire]
  [sx-platform]
  [sx-spell]
  [sx-ui]
  [sx-tray]
  [sx-draw]
  [sx-font]
  [sx-dbus]
  [sx-ffi]
}
package "Piattaforma operativa" {
  database "libsimplex.so" as core
  [crates.io libraries] as ext
  [Linux X11 Wayland D-Bus] as lnx
}
[simplex-tui] ..> [sx-presentation]
[simplex-lite] ..> [sx-presentation]
[sx-presentation] ..> [sx-application]
[sx-application] ..> [sx-domain]
[simplex-tui] ..> [sx-wiring]
[simplex-lite] ..> [sx-wiring]
[simplex-lite] ..> [sx-ui]
[simplex-lite] ..> [sx-tray]
[sx-wiring] ..> [sx-gateway]
[sx-wiring] ..> [sx-platform]
[sx-wiring] ..> [sx-spell]
[sx-wiring] ..> [sx-ffi]
[sx-gateway] ..> [sx-application] : implements ports
[sx-platform] ..> [sx-application] : implements ports
[sx-spell] ..> [sx-application] : implements ports
[sx-gateway] ..> [sx-wire]
[sx-gateway] ..> [sx-ffi]
[sx-platform] ..> [sx-dbus]
[sx-tray] ..> [sx-dbus]
[sx-tray] ..> [sx-draw]
[sx-ui] ..> [sx-draw]
[sx-draw] ..> [sx-font]
[sx-ffi] ..> core : dlopen
@enduml
```
</details>

`sx-probe` is a separate spike binary that depends only on `sx-ffi` and is not part of either
client, so it is left out.

**The dependency rule as it holds in this code.** Within the application band, arrows go only
from presentation to control to domain (book rules 1 and 3). The adaptation band depends
*upwards* on `sx-application`, because that is where the ports are declared (book rule 4: the
contracts live in control). No crate of the application band depends on any crate of the
adaptation band. The binaries reach the adaptation band only through `sx-wiring`, except for the
window client's own drawing crates `sx-ui` and `sx-tray` (see 5.5).

## 5.3 Verification table: crate → direct dependencies

Source: `cargo tree -p <crate> --depth 1 --edges normal` on `master` (offline, metadata only),
compared with each `Cargo.toml`. They agree for every crate. Dev-dependencies are listed apart.

| Crate | Lines (src) | Direct dependencies (normal) | Dev-only | Allowed by the rule? |
|---|---:|---|---|---|
| `sx-domain` | 1,743 | *(none)* | | yes: the domain depends on nothing |
| `sx-application` | 8,388 | `sx-domain` | | yes |
| `sx-presentation` | 10,097 | `sx-application`, `sx-domain` | `sx-application[testing]` | yes |
| `sx-wire` | 3,153 | `serde`, `serde_json` | | yes: infrastructure, knows no inner crate |
| `sx-ffi` | 1,173 | `libc`, `libloading` | | yes |
| `sx-gateway` | 8,407 | `sx-application`, `sx-domain`, `sx-wire`, `sx-ffi`, `serde_json`, `image` | `sx-application[testing]` | yes: implements ports |
| `sx-dbus` | 1,407 | *(none)* | | yes |
| `sx-platform` | 3,718 | `sx-application`, `sx-domain`, `sx-dbus` | `sx-dbus[testing]` | yes: implements ports |
| `sx-spell` | 453 | `sx-application`, `spellbook`, `x11rb` | | yes: implements ports |
| `sx-font` | 3,543 | *(none)* | | yes: knows fonts only |
| `sx-draw` | 4,584 | `sx-font`, `image`, `unicode-segmentation` | | yes |
| `sx-ui` | 9,921 | `sx-draw`, `winit`, `softbuffer`, `arboard` | | yes |
| `sx-tray` | 2,574 | `sx-dbus`, `sx-draw`, `x11rb` | | yes |
| `sx-wiring` | 917 | `sx-application`, `sx-domain`, `sx-gateway`, `sx-platform`, `sx-spell`, `sx-ffi` | | yes: composition root |
| `simplex-tui` | 3,718 | `sx-application`, `sx-domain`, `sx-presentation`, `sx-wiring`, `ratatui`, `crossterm`, `unicode-width` | `sx-application[testing]` | see 5.5 |
| `simplex-lite` | 7,851 | `sx-application`, `sx-domain`, `sx-presentation`, `sx-wiring`, `sx-ui`, `sx-tray` | `sx-application[testing]` | see 5.5 |
| `sx-probe` | 262 | `sx-ffi` | | tool |

Checks that follow from the table:

- `sx-domain` has an empty dependency list, so the domain is pure.
- No crate among `sx-domain`, `sx-application` and `sx-presentation` depends on `sx-wire`,
  `sx-ffi`, `sx-gateway`, `sx-platform`, `sx-dbus`, `sx-ui`, `sx-draw`, `sx-font` or `sx-tray`. The
  compiler enforces this.
- `serde` / JSON appears only in `sx-wire` and `sx-gateway`.
- `unsafe`: the workspace lint forbids it everywhere except `sx-ffi` (`docs/RULES.md`; the
  `[lints.rust]` table of `sx-ffi/Cargo.toml`).

## 5.4 Mapping the book's layers onto the crates

| Book layer (scheme) | Crate(s) | Why |
|---|---|---|
| *Dominio* / *entità* (Jacobson); *Oggetti di business* (POSA4) | `sx-domain` | entities, value objects and rules, no IO |
| *Controllo* / *applicazione* (Jacobson); *Processi di business* (POSA4) | `sx-application` | use cases (`usecases/*.rs`), the session state (`state.rs`), the contracts (`ports.rs`, `ports/*.rs`), the application façade `App` |
| *Presentazione* (Jacobson and POSA4), screen logic | `sx-presentation` | `Presenter`, view models, `Intent`; no terminal, pixels or JSON |
| *Presentazione*, the views (boundary objects) | `simplex-tui` (`ui/`, `keys.rs`, `run.rs`), `simplex-lite` (`view/`, `shell.rs`, `keys.rs`, `rows.rs`) | draw view models, turn input into intents |
| *Servizi di base* / middleware (adaptation layer, Exp09Platform in the example) for the chat engine | `sx-gateway`, `sx-wire` | translate between the contracts and the engine's command language |
| *Infrastruttura* (POSA4) | `sx-platform`, `sx-dbus`, `sx-spell` | domain-independent services: notifications, opener, clipboard, preferences, locks, paths, dictionaries |
| *Accesso* (POSA4: access to external stores) | `sx-gateway` (through the core, which owns the SQLite databases), `sx-platform::FilePreferences` (own preferences files) | this program never opens a database itself: the core does |
| *Piattaforma di supporto* (support platform) | `sx-ffi` + `libsimplex.so`; `sx-ui`, `sx-draw`, `sx-font`, `sx-tray` over winit/softbuffer/x11rb | the bindings and the hand-written UI toolkit form a platform that the views are built on |
| *Sistema operativo* | Linux, X11/Wayland, D-Bus session bus | |
| (no book layer) composition | `sx-wiring` and each binary's `main.rs` | chooses the concrete adapters (see 5.5) |

## 5.5 Where the code's layering differs from the book's scheme

1. **The front ends depend on `sx-application` directly, not only on `sx-presentation`.** Both
   binaries name `App` and `Ports` in `main.rs` to build the application
   (`App::new(ports)`, `app.shutdown()`), because the binary is also the composition root. In
   the book's scheme the view would depend only on control's contracts. The views themselves
   (`simplex-tui/src/ui`, `simplex-lite/src/view`) speak only to the `Presenter`. This is the
   usual Clean Architecture arrangement ("main" belongs to the outermost ring), not a leak.
2. **Contracts depend downwards on the adaptation band.** This was discussed in 3.2. The
   book's own example places the interfaces in the control package and lets the outer parts
   depend on them (p. 153), so the upward arrows `sx-gateway → sx-application` and
   `sx-platform → sx-application` follow the book. They are Dependency Inversion in design terms.
3. **A separate composition layer.** The book does not name one. `sx-wiring` is a crate of its
   own, depended on by both binaries, so that only it names `CoreGateway`, `DesktopNotifier`,
   `DataLock` and the other concrete types. A small exception: `simplex-lite/src/instance.rs`
   calls `sx_wiring::peer_uid` and `sx_wiring::own_uid` (re-exported from `sx-ffi`) outside
   `main.rs`. That is the window client's single-instance socket. `docs/RULES.md` says "only a
   binary's `main.rs` names concrete infrastructure types". The rule is bent here, harmlessly,
   since these are free functions and not port implementations.
4. **The window client depends on its toolkit crates directly** (`sx-ui`, `sx-tray`, and
   through them `sx-draw`, `sx-dbus`). In the book's horizontal scheme this is presentation
   using the support platform, which is allowed: a view may depend on the platform's API.
   `sx-tray` and `sx-platform` share `sx-dbus`. It is a basic service used by two adapters.
5. **The presentation layer does a little IO.** `sx-presentation/src/files.rs` implements the
   `Folders` trait with `LocalFolders`, which calls `std::fs::read_dir` (lines 44-63). Reading
   `$HOME` happens in `files.rs:63` and `composer.rs:138, 532`. The file browser's data comes
   from the disk without passing through a port of `sx-application`. The seam is there, because
   `Folders` is a trait and tests use `FakeFolders`. Strictly, though, the adapter lives in the
   presentation layer and not in the adaptation layer. See [12-assessment.md](12-assessment.md).
6. **The fake backend lives inside the control layer** (`sx-application/src/testing/`, behind
   the `testing` feature). The book's mock objects are test artefacts, and putting them in the
   application crate makes them available to every other crate's tests and to `--demo`. Release
   builds do not include it: the binaries' `demo` feature is off by default.
7. **No separate *Accesso* layer.** The core owns persistence, so the POSA4 access layer is
   inside the external platform. The program's own persistence (preferences files) is in
   `sx-platform`.
