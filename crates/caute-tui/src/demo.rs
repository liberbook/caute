//! `--demo`: the in-memory backend with a little life in it, so the program
//! can be tried and shown without a chat database or a network.

use std::thread;
use std::time::Duration;

use caute_application::events::DomainEvent;
use caute_application::testing::{ids, FakeBackend};
use caute_application::Ports;

/// Builds the demo backend (its passphrase is `demo`) and starts the thread that plays incoming
/// messages, a file offer and a network hiccup once the chat is running.
pub fn start() -> Ports {
    let backend = FakeBackend::demo();
    let ports = backend.ports();
    let spawned = thread::Builder::new().name("demo-script".to_owned()).spawn(move || {
        // Wait for the user to unlock; this is the demo's own thread, not the interface's.
        while !backend.is_started() {
            thread::sleep(Duration::from_millis(200));
        }
        let pause = |seconds: u64| thread::sleep(Duration::from_secs(seconds));
        // A member reports the spam in the group the user moderates.
        if let (caute_domain::ChatRef::Group(rust), Some(spam)) =
            (ids::RUST, backend.messages(ids::RUST).into_iter().find(|m| m.text.to_plain().contains("cheap coins")))
        {
            let _ = backend.receive_report(rust, "dave", spam.id, "spam", "This is an advertisement.");
        }
        pause(4);
        let _ = backend.receive_text(ids::BOB, "By the way, the photos from the trip are ready.");
        pause(3);
        let _ = backend.receive_file(ids::BOB, "trip-photos.zip", 3_566_000);
        pause(4);
        let _ = backend.receive_text(ids::RUST, "@alice the build is _green_ again 🎉");
        pause(5);
        let _ = backend.receive_text(ids::CAROL, "See you on Thursday!");
        pause(6);
        backend.push(DomainEvent::Network { connected: 2, total: 3 });
        pause(4);
        backend.push(DomainEvent::Network { connected: 3, total: 3 });
    });
    // Without the script the demo is only quieter.
    drop(spawned);
    ports
}
