# 9. Components and *deployment*

Book: the **component diagram** is "the final stage of the evolution of the logical
architecture", drawn at the end of design (p. 52-53). The **deployment diagram** is the
lowest-level view before code (p. 54). In "Tecnologie" (p. 178-180), components are described by
the interfaces they **provide** (export) and **require** (import), and the interface is a
contract. The OSGi chapter separates **deployment dependencies** (one unit needs another to be
installed) from **service dependencies** (one unit uses a service another publishes), and
prefers loose dependencies (p. 183-186). "Deployment" in the process means packaging and
installation (p. 131).

## 9.1 Component view (provided and required interfaces)

Each crate is a component. Mermaid has no UML component notation, so the convention here is: a
box is a component, `--provides-->` points from a component to the interface group it
implements, and `-.requires.->` points from a component to the interface group it uses. The
interface groups are the port sets of [06-design-structure.md](06-design-structure.md#613-all-ports).

```mermaid
flowchart LR
    subgraph IF["Interfaces owned by sx-application"]
        EP(["Engine ports<br/>Session, EventStream, ChatRepository,<br/>Messaging, FileTransfers, ... 29"])
        DP(["Desktop ports<br/>Preferences, PassphraseSource, InstanceGuard,<br/>Notifier, Opener, Clipboard, CallHandler"])
        AF(["App facade<br/>App::run, use cases, Queries, Store"])
        PF(["Presenter API<br/>handle(Intent), sync(), *_view()"])
    end
    APPL["sx-application"]
    PRES["sx-presentation"]
    GW["sx-gateway"]
    PLAT["sx-platform"]
    WIR["sx-wiring"]
    TUI["simplex-tui"]
    GUI["simplex-lite"]
    FFI["sx-ffi"]
    CORE[("libsimplex.so<br/>C API: chat_migrate_init,<br/>chat_send_cmd, chat_recv_msg_wait, ...")]
    APPL -- provides --> AF
    APPL -. requires .-> EP
    APPL -. requires .-> DP
    GW -- provides --> EP
    PLAT -- provides --> DP
    WIR -- provides --> DP
    PRES -. requires .-> AF
    PRES -- provides --> PF
    TUI -. requires .-> PF
    GUI -. requires .-> PF
    GW -. requires .-> FFI
    FFI -. requires .-> CORE
    TUI -. requires .-> WIR
    GUI -. requires .-> WIR
```

`sx-wiring` provides some desktop ports itself (`SharedDataGuard`, `LayeredPreferences`,
`NoClipboard`) and one engine port as a decorator (`SavedNetwork`). `simplex-lite` provides
`Clipboard` (`SessionClipboard`). All interface use is **service dependency** in the book's
sense: a component reaches another only through a trait. The only **deployment dependency** on
something outside the build is `libsimplex.so`. It is not linked: `sx-ffi` `dlopen`s it at run
time from `--core-lib`, `$SIMPLEX_LIB`, or `/opt/simplex/lib/app/resources/libsimplex.so`
(`GatewayConfig::DEFAULT_CORE_LIB`), with the GHC runtime library `libHSrts-*_thr-*.so` beside
it.

## 9.2 Deployment view: one machine, one process, shared files

```mermaid
flowchart TB
    subgraph HOST["Linux desktop (one user)"]
        subgraph PROC["process simplex-lite or simplex-tui"]
            direction TB
            UIT["UI thread"]
            WK["sx-worker"]
            EV["sx-events"]
            RCV["sx-core-events"]
            AUX["notifier, tray, guard watcher,<br/>clipboard, picture loader,<br/>instance listener, helpers"]
            LIB[("libsimplex.so + GHC RTS<br/>loaded with dlopen")]
            WK --> LIB
            RCV --> LIB
        end
        subgraph DATA["data folder (shared with the classic app)<br/>$XDG_DATA_HOME/simplex or --data-dir"]
            DB[("simplex_v1_chat.db<br/>simplex_v1_agent.db")]
            FILES["simplex_v1_files/, simplex_v1_assets/,<br/>tmp/, remote_hosts/"]
            CL["simplex.started<br/>(classic lock, fcntl byte 0)"]
            SHOW["simplex.show<br/>(classic app's request)"]
            OWNL["simplex-lite.lock"]
        end
        subgraph CFG["configuration"]
            CS["$XDG_CONFIG_HOME/simplex/settings.properties<br/>(classic, read only)"]
            OP["$XDG_CONFIG_HOME/simplex-lite/preferences.properties<br/>and data/&lt;hash&gt;.properties"]
        end
        subgraph STATE["state and runtime"]
            LOG["$XDG_STATE_HOME/simplex-lite/core.log"]
            SOCK["simplex-lite-&lt;hash&gt;.sock<br/>in $XDG_RUNTIME_DIR (window client)"]
        end
        BUS{{"D-Bus session bus:<br/>org.freedesktop.Notifications,<br/>StatusNotifierWatcher"}}
        DISP{{"X11 or Wayland display:<br/>window, clipboard, XEmbed tray"}}
        TOOLS["external programs:<br/>xdg-open, notify-send, ffmpeg,<br/>wl-copy / xclip / xsel"]
        CLASSIC["classic SimpleX app<br/>(may start later)"]
    end
    NET(("SimpleX SMP and XFTP servers"))
    LIB --> DB
    LIB --> FILES
    LIB --> NET
    AUX --> CL
    AUX --> SHOW
    AUX --> OWNL
    AUX --> BUS
    UIT --> DISP
    AUX --> TOOLS
    UIT --> OP
    UIT --> CS
    PROC --> LOG
    AUX --> SOCK
    CLASSIC -.-> CL
    CLASSIC -.-> SHOW
```

| Artefact | Owner | Used by (code) | Notes |
|---|---|---|---|
| `simplex_v1_chat.db`, `simplex_v1_agent.db` | the core | `Session::open` (`sx-gateway/src/session.rs`) | encrypted with the passphrase. Never opened by Rust code directly |
| `simplex_v1_files/` and the other folders | the core | `GatewayConfig`'s `Folders`, `LocalFiles` | files may be stored encrypted ("encrypt local files"). Decrypted copies for opening are removed when another chat opens, when the open chat is cleared or deleted, with "Delete files", and when the profile changes |
| `simplex.started` | classic app's convention | `RecordLock` (`sx-ffi/src/record_lock.rs`), `SharedDataGuard` | held while the program uses the data |
| `simplex.show` | created by a classic app started later | `SharedDataGuard` watcher | deleted at once, and a notification tells the user |
| `simplex-lite.lock` | this program | `DataLock` (`sx-platform/src/lock.rs`, `DataPaths::lock_file`) | the program's own lock **in the data folder** |
| `settings.properties` (classic) | classic app | `ClassicSettings` | read, never written. Network, privacy and the stored passphrase if enabled |
| `preferences.properties`, `data/<hash>.properties` | this program | `FilePreferences`, `RoutedPreferences` | `gui.*`, `files.*`, `window.*` are global. `network.*`, `privacy.*`, `developer.*` are per data folder |
| `core.log` | this program | `capture_core_output`, `OutputCapture` | file descriptors 1 and 2 of the process, trimmed above 512 KB |
| `simplex-lite-<hash>.sock` | window client | `simplex-lite/src/instance.rs` | a second start writes `show`. Peer uid checked |

## 9.3 Packaging and installation

`install.sh` at the repository root builds (release) and installs `simplex-tui` and
`simplex-lite` into `${PREFIX:-$HOME/.local}` (`--with-demo` adds the demo data, `--uninstall`
removes them), with the desktop entry
(`crates/simplex-lite/assets/simplex-lite.desktop`, icons). The build is
`cargo build --release`. The `demo` feature (in-memory backend) is off by default, so release
binaries do not carry the fake backend. Nothing of the core is built or shipped: the installed
official app supplies `libsimplex.so`.
