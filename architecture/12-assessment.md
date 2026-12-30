# 12. Assessment: the project against the book's method

This page is not part of the book's artefact list. It compares how Caute was built, and
the architecture it has on `master`, with the book's process and architecture. The project
was built incrementally from `docs/PLAN.md`, several crates at a time, under the working rules in
`docs/RULES.md`.
The statements below are facts that can be checked in the files named.

## 12.1 Where the project conforms

| Book element | How the project meets it |
|---|---|
| Layers, and "presentation depends on control, not the reverse" (p. 113-114, 149) | Crate boundaries enforce it, so the compiler rejects a wrong dependency. `caute-domain` has no dependencies. No inner crate depends on any adapter crate (table 5.3). |
| Contracts placed in the control layer and realised outside (p. 153), Explicit Interface + Encapsulated Implementation (p. 126) | 40 port traits in `caute-application`, implemented by `caute-gateway`, `caute-platform`, `caute-wiring` and the fake. `App::ports()` is `pub(crate)`, so the presentation cannot bypass the use cases. |
| Domain Model with entities whose rules are operations, immutable values (p. 125, 140-145) | `caute-domain`: plain data, rules as methods, no setters. Changes return new values (`progressed`, `with_my_reaction`, `GroupPreferences::with`). |
| An "adaptation layer that could become a middleware" between the application and the platform (p. 148-149, 213) | `caute-gateway` + `caute-wire` + `caute-ffi` for the core. `caute-ui` + `caute-draw` + `caute-tray` + `caute-dbus` form an independent UI platform that could be reused. |
| Test plan executable early through interfaces and stand-ins (p. 116, 175) | `FakeBackend` implements every port. Use cases, presenter and both front ends are tested without the core (795 tests). Real-core system tests exist (`caute-gateway/tests/e2e.rs`). |
| MVC/PAC for keeping presentation aligned with lower layers (p. 128) | MVVM: `Presenter` plus view models, an observer on `Store`, and two views. |
| Patterns chosen for a named problem (p. 88; `docs/PLAN.md`) | `docs/PLAN.md` gives a pattern table with the problem each solves. [10-patterns.md](10-patterns.md) confirms most of them in the code. |
| Iterative process, risky parts first, essential requirements before the rest (p. 99, 118) | Phase 0 spike (`caute-probe`), then core subsystems, then the terminal client with all chat functions, then the window client, then parity. |
| Recording decisions *and their reasons* (p. 101-102) | `docs/PLAN.md` has "Decisions taken during the build" and "Corrections to the original plan". `docs/ARCHITECTURE.md` describes the code as built. |

## 12.2 Where it does not conform

### Process and artefacts

1. **The models came after the code.** The book's process is model-first: requirements,
   problem analysis and test plan are written before design, and the code "specialises" the
   design model (p. 97-99, 129). This project started from a technical plan (`docs/PLAN.md`)
   that already named crates, libraries and threads. That is a design document. Before this
   folder there was no glossary, no use-case model, no scenarios, no domain class diagram, no
   test plan per requirement and no traceability matrix. The models here are a *reverse
   engineering*. They describe the code faithfully, but they did not guide it.
2. **No technology-free logical architecture.** The book separates *analisi del problema*
   (what parts the problem needs, with no technology) from *progetto*. The plan merged them: the
   first architecture drawing already has `caute-ffi`, `serde` and `winit`. The consequence is
   visible in [03-problem-analysis.md](03-problem-analysis.md#35-abstraction-gap-the-distance-from-problem-to-technology).
   The abstraction gap was never measured before the choice of a hand-drawn UI, which added
   about 18,000 lines.
3. **Requirements were never written as requirements.** The owner's text was a short paragraph.
   "Same functionality as the classic client" was turned directly into feature lists per phase.
   The book's C-/D-requirements split, its non-functional list, and essential / desirable /
   optional priorities (p. 105-110, 118) were not used. In particular, the efficiency
   requirement (N1) is not measured by any test.
4. **The test plan was not derived from scenarios.** Tests are many and good, but they are
   organised by layer and file, not by requirement or scenario. The link from requirement to
   test exists only in this folder's matrix ([11-traceability.md](11-traceability.md)).
5. **The documents drifted from the code.**
   - The thread table of `docs/ARCHITECTURE.md` lists `caute-events` but omits `caute-core-events`,
     the gateway's receiving thread (`caute-gateway/src/gateway.rs:436`), which is the thread that
     actually calls `Core::receive`.
   - `docs/PLAN.md` names a `Clock` port, a `ContentView` factory, `Contact`/`Group` entities and
     a `FileOpener` port. None exist (see [02-domain-model.md](02-domain-model.md#25-differences-from-the-planned-domain-model)
     and [10-patterns.md](10-patterns.md#103-planned-patterns-that-are-not-in-the-code)). The
     plan says it was "written before the code", so this is expected, but nothing lists the
     differences.
   - `docs/PLAN.md:230` says "Nothing is written into the data folder". The sentence is about
     settings. The program's own lock file `caute.lock` does live in the data folder
     (`caute-platform/src/paths.rs:137`, `lock_file`).

### Architecture

6. **IO in the presentation layer.** *(Resolved on `ui-styles`: the `Folders` port, see
   [6.8](06-design-structure.md#68-the-window-clients-interface-styles-and-the-folders-port).)* `caute-presentation/src/files.rs:44-63` (`LocalFolders`,
   implementing `Folders`) reads directories with `std::fs::read_dir` and `std::fs::metadata`,
   and reads `$HOME`. `caute-presentation/src/composer.rs:138` and `:532` read `$HOME` too. The
   seam exists, because `Folders` is a trait and tests use `FakeFolders`. But the real adapter
   sits in the presentation crate instead of the adaptation layer, and the default
   (`folders: Arc::new(LocalFolders)` in `Presenter::new`) is chosen there rather than at the
   composition root.
7. **A front-end module names infrastructure outside `main.rs`.** `caute/src/instance.rs`
   (lines 99, 112, 127, 237) calls `caute_wiring::peer_uid` / `caute_wiring::own_uid` (re-exports of
   `caute-ffi`). `docs/RULES.md` says only `main.rs` does that. The effect is small, but it is a
   second place where the window client depends on an `unsafe` crate's functions.
8. **The reducer rule is enforced by the `Store`, not by types.** `AppState` has public
   mutators (`open_chat`, `close_chat`, `set_phase`, `set_notice`, `update_chat`,
   `caute-application/src/state.rs:125-153`). Code holding a `&mut AppState` could change state
   without an event. Today only `apply` and `tests/reducer.rs` do, and `Store` never hands out
   `&mut`. Making them `pub(crate)` would make the documented rule ("the only code that changes
   the state") a compiled one.
9. **Large central types.**
   - `Intent` has 157 variants.
   - The presenter is about 6,000 lines over `presenter.rs` and 11 modules.
   - `Ports` has 41 fields.
   - `CoreGateway` implements 29 traits on one object.

   The code is split by concept into files, but the types are not split. For the book's quality
   question "can one descend through levels of abstraction or is it a heap of classes?" (p. 112),
   the presenter is the weakest point.
10. **Doubled ports from the parallel build.** `ProfileControl` sits next to `Profiles`, and
    `ChatOpening` next to `ChatRepository`. They exist because of the "frozen contract" rule
    (`docs/ARCHITECTURE.md`, "Adding a feature", step 2). The concept is split over two
    interfaces for historical, not logical, reasons.
11. **Use cases that hold the whole `App`.** `Unlock` and the database use cases take
    `&Arc<App>` (to start the pump, or stop and start the chat). The rest borrow only their
    ports. This is a dependency from a use case back to the façade that builds it. It is
    documented, but it breaks the "borrows only its ports" rule.
12. **The test double lives in production code.** `FakeBackend` is in `caute-application`
    behind a feature flag. It is not compiled into release binaries, but it is the largest
    module of the control layer (`testing/`).

## 12.3 Recommendations

1. **Keep this folder as the model, and work model-first from now on.** For each new feature,
   first add or extend a scenario in [01-requirements.md](01-requirements.md), then the domain
   and port changes in [02-domain-model.md](02-domain-model.md) and
   [06-design-structure.md](06-design-structure.md), then a row in
   [11-traceability.md](11-traceability.md), then the code. The `ui-styles` work (style seam,
   key-mode state machine, slash-command registry) is a good first case. Its key-mode machine
   belongs in [08-design-behaviour.md](08-design-behaviour.md) before it is merged.
2. **Name tests after scenarios**, or add the scenario id in a doc comment (`/// UC4`), so the
   matrix can be generated instead of maintained by hand.
3. *(Done on `ui-styles`.)* **Move `LocalFolders` out of `caute-presentation`.** Put it in `caute-platform` and inject it at the
   composition root through `Presenter::with_folders`, which exists already. Pass the home
   folder in the same way.
4. **Make `AppState`'s mutators `pub(crate)`** (tests can use `apply` instead).
5. **Split `Intent`** into sub-enums per concept, as `SettingsIntent` and `MessageAction`
   already are. Consider splitting `Presenter` into per-screen presenters that share the state
   snapshot.
6. **Merge the doubled ports** (`ProfileControl` into `Profiles`, `ChatOpening` into
   `ChatRepository`) now that the contract is no longer frozen.
7. **Fix the drift in `docs/ARCHITECTURE.md`**: add `caute-core-events` to the thread table, and
   point to this folder for the models.
8. **Measure N1.** Add a repeatable start-up and memory measurement (the `--bench` harness is a
   start), since lightness is the project's first stated goal.
9. **Add a composite-structure view for calls when they come.** `CallHandler` is the only
   extension point. The book's component vocabulary (provides/requires, p. 179) fits that
   addition.
