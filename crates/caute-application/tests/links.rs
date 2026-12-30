//! Opening links from messages, against the in-memory backend.
#![cfg(feature = "testing")]

use caute_application::testing::FakeBackend;
use caute_application::usecases::links::LinkOutcome;
use caute_application::{App, AppError};

#[test]
fn web_links_are_opened_and_others_refused() {
    let backend = FakeBackend::new();
    let app = App::new(backend.ports());
    assert_eq!(app.open_link().execute("https://example.com/a", None), Ok(LinkOutcome::Opened));
    for bad in ["file:///etc/passwd", "smb://h/s", "javascript:x", "example.com", "steam://run"] {
        assert!(matches!(app.open_link().execute(bad, None), Err(AppError::NotAllowed(_))), "{bad}");
        assert!(matches!(app.open_link().confirmed(bad), Err(AppError::NotAllowed(_))), "{bad}");
    }
    assert_eq!(backend.opened(), vec!["https://example.com/a".to_owned()]);
}

#[test]
fn simplex_links_are_connected_in_the_app() {
    let backend = FakeBackend::new();
    let app = App::new(backend.ports());
    let link = "https://smp6.simplex.im/a#key";
    assert_eq!(app.open_link().execute(link, None), Ok(LinkOutcome::ConnectInApp(link.to_owned())));
    assert!(backend.opened().is_empty());
}

#[test]
fn a_link_whose_text_names_another_target_is_confirmed_first() {
    let backend = FakeBackend::new();
    let app = App::new(backend.ports());
    let outcome = app.open_link().execute("https://evil.example", Some("https://bank.example")).unwrap();
    assert_eq!(
        outcome,
        LinkOutcome::ConfirmFirst { target: "https://evil.example".into(), shown: "https://bank.example".into() }
    );
    assert!(backend.opened().is_empty());
    assert_eq!(app.open_link().execute("https://a.example", Some("a.example")), Ok(LinkOutcome::Opened));
    assert_eq!(app.open_link().confirmed("https://evil.example"), Ok(LinkOutcome::Opened));
    assert_eq!(backend.opened(), vec!["https://a.example".to_owned(), "https://evil.example".to_owned()]);
}
