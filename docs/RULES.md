# Working rules

Read `docs/ARCHITECTURE.md` first (layers, ports, how a feature is added), then the public
API of `crates/caute-domain` and `crates/caute-application` (ports in `ports.rs`, events in
`events.rs`, state in `state.rs`, use cases in `usecases/`, wiring in `app.rs`). They are the
contract between all crates.

## Layering (enforced by crate dependencies)

- `caute-domain` depends on nothing. `caute-application` depends on `caute-domain` only.
- `caute-presentation` depends on `caute-application` and `caute-domain` only: no terminal, no pixels,
  no JSON, no infrastructure crate.
- `caute-wire`, `caute-ffi`, `caute-gateway`, `caute-platform` are infrastructure. Nothing in the inner
  layers may depend on them. Wire (JSON) types never appear in a public signature that an
  inner layer sees: the gateway maps them to domain types.
- Front ends (`caute-tui`, `caute`) only draw view models and turn input into intents.
  Only a binary's `main.rs` names concrete infrastructure types (composition root).

## Ports and use cases

A port or a use case is changed where its concept lives: extend the existing trait instead of
adding a second one beside it. (While the crates were first built in parallel the traits were
frozen; see `docs/PLAN.md`, "Corrections to the original plan".)

## Code

- Rust 2021, `unsafe` forbidden (workspace lint) everywhere except `caute-ffi`.
- Small types with one job; depend on traits; no global state; errors are values.
- Patterns only where they solve a problem named in `docs/PLAN.md`.
- Comments say what the code cannot: intent, constraints, why. Plain wording.
- Every crate: `[lints] workspace = true`, unit tests next to the code, clippy clean
  (`cargo clippy -p <crate> --all-targets`), no warnings.
- Dependencies: use the versions in the root `Cargo.toml` `[workspace.dependencies]`; add a
  new one there only if really needed, and keep the dependency list short (lightness is the
  point of this project).

## Safety of the user's data

- Tests and development runs never open `~/.local/share/simplex` or `~/.config/simplex`:
  that is the data of the official SimpleX app, and two programs must not use it at once.
- Anything that starts the chat core in a test uses a fresh, empty folder of its own.
- A running official app is never stopped or signalled.

## References

- The SimpleX Chat sources (the Kotlin app's `model/SimpleXAPI.kt` and `model/ChatModel.kt`,
  the specs in `apps/multiplatform/spec/`, the API documents in `bots/api/`). The types here
  were written against 7.0.4 and are decoded tolerantly, since the installed core is newer.
- Recorded real responses of core 7.1.6: `fixtures/core-7.1.6/*.json`.
- `crates/caute-probe` shows how the core is started; `crates/caute-ffi` is the binding.
