# 4. *Piano di collaudo* (test plan) and *collaudo* (testing)

Book: "Piano di collaudo" p. 115-117, "Collaudo" p. 129-131, and the example's test plans
p. 141-146 and 154-164. The test plan is "the set of expected results (consistent with the
requirements) of each part (subsystem, component, ...) defined in the logical architecture, based
on the observable behaviour of each part (ignoring its internal behaviour) in response to specific
stimulus–response situations" (p. 103). It is written **before design**, refined during design,
and left unchanged by implementation. It is executable early, using the Interface and Factory
patterns so that a part can be tested before its collaborators exist (p. 116). The book
distinguishes functional (black-box) from structural (white-box) testing, and recommends
functional tests from the requirements first (Marick, p. 129-130).

On this project the tests were written together with the code, not before the design. The plan
below is reconstructed from the tests that exist and is stated the way the book asks.

## 4.1 Test plan per logical part (stimulus → expected response)

| Logical part | Stimulus | Expected response (observable) | Test double the book would call a stub or mock |
|---|---|---|---|
| Domain model | a rule question (`can_edit`, `delete_modes`, `can_act_on`, `progressed`, `passphrase_problem`, `classify_link`) | the answer stated in the glossary's rules, with no side effect | none: pure functions |
| Session state | a `DomainEvent` | the new `AppState` and the `Changes` flags. Observers are told only when something changed | none |
| Use cases | `execute(...)` with the state in a given condition | the port call made (or refused with `AppError::NotAllowed`), and the event dispatched | `FakeBackend` behind every port |
| Contracts (ports) | each method | the same observable result from the real adapter and from the fake (Liskov) | `FakeBackend` vs `CoreGateway` |
| Chat-engine adapter | a JSON answer or event recorded from the real core | the domain values and `DomainEvent`s it maps to. The exact command string for each action | recorded fixtures `fixtures/core-7.1.6/*.json` (149 files) |
| Screen logic | an `Intent` | the view models (`ChatListView`, `ConversationView`, `ComposerView`, `Modal`, `StatusView`) and the use case submitted | `App` on `FakeBackend` |
| Terminal view | a key or terminal size | the characters drawn in a test buffer | presenter on `FakeBackend` |
| Window view | a key, click or wake-up | the widget tree and the pixels (`Harness`, `--render out.png`) | `Shell` on a headless `Ui` |
| Desktop adapter | a notification, preference write, lock | D-Bus messages on a fake bus, files written, lock held or refused | `caute_dbus::testing::FakeBus` |
| Whole system | the scenarios UC1-UC10 run by two real cores on scratch folders | messages, files and groups pass between the two profiles | none (real core and network) |

## 4.2 The real tests, by layer

Counts are `#[test]` functions on `master` (unit tests in `src/` and integration tests in
`tests/` together).

| Crate | Layer | Tests | Kind | Where |
|---|---|---|---|---|
| `caute-domain` | domain | 34 | unit, functional | next to each type |
| `caute-application` | application | 159 | unit (worker, notifications, network address parsing) and integration against `FakeBackend` | `tests/usecases.rs`, `reducer.rs`, `isolation.rs`, `links.rs`, `reports_and_reading.rs`, `scripts.rs`, `settings_and_details.rs`, `spelling.rs` |
| `caute-presentation` | presentation | 177 | integration: intents in, view models out | `tests/presenter.rs`, `tests/reports_and_reading.rs`, `tests/scripts.rs`, `tests/spelling.rs`, `tests/who_reacted.rs`, unit tests in `src/` |
| `caute-wire` | infrastructure | 37 | unit: decoding of fixtures, exact command strings (checked against the official `SimpleXAPI.kt`) | `src/commands.rs`, `src/responses.rs` |
| `caute-gateway` | infrastructure | 137 | unit: mapping of recorded fixtures (`map/`, `session.rs`). End to end: 4 tests | `src/**`, `tests/e2e.rs` |
| `caute-ffi` | infrastructure | 15 | unit (RTS options, record lock, output capture, inotify, process groups) | `src/` |
| `caute-platform` | infrastructure | 109 | unit (paths, classic settings, preferences, notifier on `FakeBus`, opener, lock) and real scripts written by the tests | `src/` |
| `caute-spell` | infrastructure | 16 | unit (encodings, locale and layout names) and the engine on small dictionaries made in the test; the real en, it and ru ones where installed | `src/`, `tests/dictionaries.rs` |
| `caute-dbus` | infrastructure | 14 | unit (wire format, connection) | `src/` |
| `caute-wiring` | composition | 11 | unit (settings precedence, guard) | `src/` |
| `caute-tui` | front end | 47 | draws into a test buffer | `src/ui/tests.rs`, `src/keys.rs` |
| `caute-font` | front end support | 38 | unit (every table, on tables built in the tests), damaged fonts (`damage.rs`, with an `#[ignore]`d long run), digests of whole installed fonts (`golden.rs`) | `src/`, `tests/` |
| `caute-draw` | front end support | 51 | unit (canvas, text, images) | `src/` |
| `caute-ui` | front end support | 81 | unit + behaviour of widgets | `src/`, `tests/behaviour.rs` |
| `caute-tray` | front end support | 15 | unit | `src/` |
| `caute` | front end | 146 | drives `Shell` on a headless `Ui` | `src/tests.rs` and others |
| `caute-probe` | tool | 0 | (a spike binary) | |

Total: 1087 test functions.

### The fake backend

`caute_application::testing::FakeBackend` (feature `testing`) implements **every port** in memory
(`testing/ports.rs`, `testing/settings.rs`, `testing/reports.rs`). `FakeBackend::seeded()` and
`FakeBackend::demo()` give a few profiles, chats, messages, members, pictures and files
(`testing/seed.rs`). Builder methods set up special cases: `with_passphrase`,
`with_stored_passphrase`, `with_upgrade`, `with_open_failure`, `held_by`, `with_step`. Tests push
core events with `push` and `push_after`, make the next call fail with `fail_next`, and inspect
with `messages`, `notifications`, `opened`, `clipboard_text`, `exports`. Both binaries' `--demo`
uses the same backend, so the demo shows the same data the tests use.

In the book's terms the fake is the *mock object* used to test a part before its collaborators
are real (p. 175). Making it a full implementation of every port is also what makes the
Liskov claim of `docs/PLAN.md` checkable: the same use-case tests could be run on either backend.

### Real-core end-to-end tests

`crates/caute-gateway/tests/e2e.rs` has four tests, all `#[ignore]`d by default, because they need
`libsimplex.so`, a scratch folder in `CAUTE_E2E_DIR` and (three of them) network access to the
SimpleX servers:

| Test | What it runs |
|---|---|
| `two_profiles_talk_through_the_ports` | two cores in one process: connect by link (`befriend`), messages, reactions, edit, delete, a small file and a file over 1 MB (`transfer`), a group |
| `passphrase_reopening_and_refused_network_settings` | UC10 and the "settings refused → chat not started" rule |
| `settings_database_and_life_cycle_through_the_use_cases` | whole use cases (`App` with the gateway's ports and the fake's platform ports) |
| `later_fixes_on_the_real_core` | regressions found on the real core |

This is the book's *collaudo di sistema* (system test, p. 162-164, 177): the system driven
through its interface with real collaborators.

## 4.3 How to run them

```
cargo test --workspace                       # everything except the ignored end-to-end tests
CAUTE_E2E_DIR=/tmp/scratch cargo test -p caute-gateway --test e2e -- --ignored
```

The end-to-end tests refuse a folder that already holds a database. They never touch the user's
data folder (`docs/TESTING-ON-REAL-DATA.md` describes the manual first run on real data).

## 4.4 What the test plan does not cover

- The tests are not written down per requirement. The matrix in
  [11-traceability.md](11-traceability.md) supplies that link afterwards.
- Nothing tests memory or start-up time, the efficiency requirement N1. Only `--stats` and
  `--bench` of the window client report frame timings.
- The window client's pixel output is checked by tests on the widget tree and by
  `--render out.png` inspected by eye, not by image comparison.
