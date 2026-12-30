//! What belongs to one profile never reaches the state while another is
//! active, and notifications show only what the preview setting allows.
#![cfg(feature = "testing")]

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use caute_application::events::{DomainEvent, Occurrence};
use caute_application::ports::EventStream;
use caute_application::testing::{ids, FakeBackend};
use caute_application::App;

/// An event stream that, once armed, holds one event back until released:
/// the event was taken from the core before a profile switch and is handed
/// to the application after it.
struct Gate {
    inner: Arc<dyn EventStream>,
    state: Mutex<(Option<Occurrence>, bool, bool)>, // (held event, entered, released)
    changed: Condvar,
}

impl EventStream for Gate {
    fn next(&self, timeout: Duration) -> caute_application::Result<Option<Occurrence>> {
        let mut state = self.state.lock().unwrap();
        if state.0.is_some() {
            state.1 = true;
            self.changed.notify_all();
            while !state.2 {
                state = self.changed.wait(state).unwrap();
            }
            return Ok(state.0.take());
        }
        drop(state);
        self.inner.next(timeout)
    }
}

fn wait(what: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !what() {
        assert!(Instant::now() < deadline, "did not happen in time");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn an_event_of_the_previous_profile_is_not_applied_after_a_switch() {
    let backend = FakeBackend::seeded();
    let gate = Arc::new(Gate { inner: backend.ports().events, state: Mutex::new((None, false, false)), changed: Condvar::new() });
    let mut ports = backend.ports();
    ports.events = gate.clone();
    let app = App::new(ports);
    app.unlock().execute(None, false).unwrap();
    let carol = app.store().read(|state| state.chat(ids::CAROL).cloned()).expect("alice's contact");

    // The pump takes an event of alice's profile ...
    gate.state.lock().unwrap().0 = Some(Occurrence { profile: Some(ids::ALICE), event: DomainEvent::ChatChanged(carol) });
    wait(|| gate.state.lock().unwrap().1);
    // ... the user switches to the work profile meanwhile ...
    app.switch_profile().execute(ids::WORK, None).unwrap();
    assert!(app.store().read(|state| state.chat(ids::CAROL).is_none()));
    // ... and the event arrives afterwards.
    gate.state.lock().unwrap().2 = true;
    gate.changed.notify_all();
    wait(|| gate.state.lock().unwrap().0.is_none());
    // Give the pump the moment it needs to apply what it took.
    std::thread::sleep(Duration::from_millis(100));
    app.shutdown();
    assert!(app.store().read(|state| state.chat(ids::CAROL).is_none()), "alice's chat showed up in the work profile");
}

// review app-4 (app.rs:261)
#[test]
fn the_first_message_after_a_profile_switch_is_shown() {
    let backend = FakeBackend::seeded();
    let app = App::new(backend.ports());
    app.unlock().execute(None, false).unwrap();
    wait(|| app.store().read(|state| state.network == (3, 3)));
    // The pump waits for the next event while alice's profile is active.
    std::thread::sleep(Duration::from_millis(50));
    app.switch_profile().execute(ids::WORK, None).unwrap();
    let chat = app.store().read(|state| state.chats.iter().find(|c| matches!(c.chat, caute_domain::ChatRef::Direct(_))).unwrap().chat);
    app.open_chat().execute(chat).unwrap();
    let message = backend.receive_text(chat, "are you in the office?").unwrap();
    wait(|| app.store().read(|state| state.message(chat, message.id).is_some()));
    app.shutdown();
}

fn profile(id: caute_domain::ProfileId, name: &str, hidden: bool) -> caute_domain::Profile {
    caute_domain::Profile { image: None, id, display_name: name.into(), full_name: String::new(), active: false, hidden, notifications: !hidden }
}

#[test]
fn other_profiles_notify_by_the_preview_setting_and_hidden_ones_never() {
    use caute_application::notifications::NotificationPreview;
    let backend = FakeBackend::seeded();
    let app = App::new(backend.ports());
    app.unlock().execute(None, false).unwrap();
    let chat = app.store().read(|state| state.chat(ids::CAROL).cloned()).unwrap();
    let message = backend.receive_text(ids::CAROL, "the code is 42").unwrap();
    let before = app.store().snapshot();
    let event = |profile| DomainEvent::ProfileMessages { profile, chat: chat.clone(), messages: vec![message.clone()] };

    // The default, as in the classic app, is the message text; hidden here.
    assert_eq!(NotificationPreview::DEFAULT, NotificationPreview::Message);
    app.change_privacy().set_notification_preview(NotificationPreview::Hidden).unwrap();
    backend.push(event(profile(ids::WORK, "work", false)));
    backend.push(event(profile(ids::HIDDEN, "incognita", true)));
    wait(|| !backend.notifications().is_empty());
    std::thread::sleep(Duration::from_millis(50));
    app.change_privacy().set_notification_preview(NotificationPreview::Contact).unwrap();
    backend.push(event(profile(ids::WORK, "work", false)));
    wait(|| backend.notifications().len() >= 2);
    app.shutdown();
    let shown: Vec<(String, String)> = backend.notifications().into_iter().filter(|(_, text)| text == "new message").collect();
    assert_eq!(
        shown,
        [
            ("Contact hidden: (profile work)".to_owned(), "new message".to_owned()),
            ("Carol (profile work)".to_owned(), "new message".to_owned()),
        ]
    );
    assert!(!backend.notifications().iter().any(|(title, _)| title.contains("incognita")));
    let after = app.store().snapshot();
    assert_eq!(before.chats.len(), after.chats.len(), "nothing of another profile is shown");
}

// review app-8 (app.rs:299)
#[test]
fn a_blocked_members_message_raises_no_notification() {
    let backend = FakeBackend::seeded();
    let app = App::new(backend.ports());
    app.unlock().execute(None, false).unwrap();
    app.set_attended(false);
    let row = app.store().read(|state| state.chat(ids::RUST).cloned()).unwrap();
    let template = backend.messages(ids::RUST).into_iter().find(|m| m.is_message() && m.sender != caute_domain::Sender::Me).unwrap();
    let message = |id, text: &str, deletion| caute_domain::Message {
        id: caute_domain::MessageId(id),
        text: caute_domain::FormattedText::plain(text),
        delivery: caute_domain::Delivery::Unread,
        deletion,
        ..template.clone()
    };
    let blocked = message(9001, "an insult", Some(caute_domain::Deletion::Blocked));
    // Of the active profile, and of another one.
    backend.push(DomainEvent::MessagesAdded { chat: ids::RUST, messages: vec![blocked.clone()] });
    backend.push(DomainEvent::ProfileMessages { profile: profile(ids::WORK, "work", false), chat: row, messages: vec![blocked] });
    backend.push(DomainEvent::MessagesAdded { chat: ids::RUST, messages: vec![message(9002, "hello all", None)] });
    // Events come in order: with this one the earlier ones are done.
    let texts = || backend.notifications().into_iter().map(|(_, text)| text).collect::<Vec<_>>();
    wait(|| texts().iter().any(|text| text.contains("hello all")));
    app.shutdown();
    assert_eq!(texts().len(), 1, "{:?}", texts());
}

#[test]
fn a_chat_stopped_in_the_classic_app_is_opened_but_not_started() {
    use caute_application::ports::settings_keys;
    let backend = FakeBackend::seeded();
    let app = App::new(backend.ports());
    app.ports_for_tests().preferences.set(settings_keys::CLASSIC_CHAT_STOPPED, "true").unwrap();
    app.unlock().execute(None, false).unwrap();
    assert_eq!(app.store().read(|state| state.phase.clone()), caute_application::state::Phase::Stopped);
    assert!(!backend.is_started());
    assert!(app.store().read(|state| !state.chats.is_empty()), "the chats can be read");
    app.start_chat().execute().unwrap();
    assert!(backend.is_started());
    app.shutdown();
}
