//! What is being written reaches the chat it was written for, once, and is
//! not lost: driven as a front end would, against the in-memory backend.

use std::sync::mpsc::Sender;
use std::sync::Arc;

use sx_application::testing::{ids, FakeBackend};
use sx_application::{App, AppError};
use sx_domain::{ChatRef, MessageId};
use sx_presentation::modal::Menu;
use sx_presentation::composer::ComposerView;
use sx_presentation::{ClockInfo, Focus, Intent, MessageAction, Modal, Presenter, TextEdit};

struct Rig {
    backend: FakeBackend,
    app: Arc<App>,
    ui: Presenter,
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.app.shutdown();
    }
}

/// The seeded data, with this chat open.
fn rig(chat: ChatRef) -> Rig {
    rig_on(FakeBackend::seeded(), chat)
}

fn rig_on(backend: FakeBackend, chat: ChatRef) -> Rig {
    let app = App::new(backend.ports());
    let clock = ClockInfo { today: "2026-12-21".into(), offset_minutes: 0, now: None };
    let mut ui = Presenter::new(Arc::clone(&app), clock, || {});
    ui.start();
    ui.wait_idle();
    let mut rig = Rig { backend, app, ui };
    rig.act(Intent::OpenChat(chat));
    rig
}

impl Rig {
    fn act(&mut self, intent: Intent) {
        self.ui.handle(intent);
        self.ui.wait_idle();
    }

    /// What the user does while the worker is busy with something slow.
    fn quick(&mut self, intent: Intent) {
        self.ui.handle(intent);
        self.ui.sync();
    }

    /// Keeps the worker busy until the returned end is dropped.
    fn busy(&self) -> Sender<()> {
        let (free, wait) = std::sync::mpsc::channel::<()>();
        self.app.run(move |_| {
            let _ = wait.recv();
            Ok(())
        });
        free
    }

    fn write(&mut self, text: &str) {
        self.act(Intent::Edit(TextEdit::Insert(text.into())));
    }

    fn composer(&self) -> ComposerView {
        self.ui.composer().expect("a chat to write in")
    }

    fn text(&self) -> String {
        self.composer().text
    }

    fn attach(&mut self, path: &str) {
        std::fs::write(path, b"x").unwrap();
        self.act(Intent::ShowAttach);
        self.act(Intent::Paste(path.into()));
        assert!(self.composer().attachment.is_some());
    }

    fn message(&self, text: &str) -> MessageId {
        let open = self.ui.state().open.as_ref().expect("an open chat");
        open.messages.iter().rev().find(|m| m.text.to_plain().contains(text)).expect("the message is loaded").id
    }

    /// Selects the newest message with this text and does something with it.
    fn on(&mut self, text: &str, action: MessageAction) {
        self.act(Intent::SelectMessage(self.message(text)));
        self.act(Intent::Message(action));
    }

    fn menu(&self) -> Menu {
        match self.ui.modals().last() {
            Some(Modal::Menu(menu)) => menu.clone(),
            other => panic!("expected a menu, found {other:?}"),
        }
    }

    fn pick(&mut self, label: &str) {
        let at = self.menu().items.iter().position(|item| item.label.starts_with(label));
        self.act(Intent::Pick(at.unwrap_or_else(|| panic!("no \"{label}\" in {:?}", self.menu()))));
    }

    fn open_chat(&self) -> Option<ChatRef> {
        self.ui.conversation().map(|view| view.chat)
    }

    fn sent(&self, chat: ChatRef) -> Vec<String> {
        self.backend.messages(chat).iter().map(|m| m.text.to_plain()).collect()
    }

    fn notice(&self) -> String {
        self.ui.status().notice.unwrap_or_default()
    }

    fn draft(&self, chat: ChatRef) -> Option<String> {
        self.ui.chat_list().rows.iter().find(|row| row.chat == chat).filter(|row| row.draft).map(|row| row.preview.clone())
    }
}

/// An edit left with the pointer while names are offered: nothing is left
/// to choose from (review composer.rs:168; it crashed the window client).
#[test]
fn leaving_an_edit_takes_the_offered_names_away() {
    let mut rig = rig(ids::RUST);
    rig.write("a message of mine");
    rig.act(Intent::Activate);
    rig.on("a message of mine", MessageAction::Edit);
    rig.write(" @");
    assert!(rig.composer().mention.is_some());
    rig.act(Intent::CancelComposerMode);
    assert_eq!(rig.composer().mention, None);
    rig.act(Intent::PickMention(0));
    assert_eq!(rig.text(), "");
}

// review composer.rs:299
#[test]
fn a_disappearing_timer_is_for_one_message() {
    let mut rig = rig(ids::BOB);
    rig.act(Intent::SetTimer(Some(300)));
    rig.write("gone soon");
    rig.act(Intent::Activate);
    assert_eq!(rig.backend.messages(ids::BOB).last().unwrap().disappears_after, Some(300));
    assert_eq!(rig.composer().timer, None);
    rig.write("to keep");
    rig.act(Intent::Activate);
    assert_eq!(rig.backend.messages(ids::BOB).last().unwrap().disappears_after, None);
}

// review composer.rs:299
#[test]
fn a_timer_without_a_message_replaces_no_draft() {
    let mut rig = rig(ids::BOB);
    rig.write("half a thought");
    rig.act(Intent::OpenChat(ids::CAROL));
    rig.act(Intent::SetTimer(Some(300)));
    rig.act(Intent::OpenChat(ids::NOTES));
    assert_eq!(rig.draft(ids::BOB).as_deref(), Some("half a thought"));
}

fn forward(rig: &mut Rig, text: &str, to: ChatRef) {
    rig.on(text, MessageAction::Forward);
    rig.act(Intent::ForwardTo(to));
    assert_eq!(rig.composer().action, "Forward");
}

// review F10
#[test]
fn a_forward_leaves_the_unfinished_message_where_it_was() {
    let mut rig = rig(ids::BOB);
    rig.write("only for bob");
    let file = std::env::temp_dir().join(format!("sx-plan-{}.odt", std::process::id()));
    rig.attach(file.to_str().unwrap());
    rig.act(Intent::SetTimer(Some(300)));
    let before = rig.composer();
    let carols = rig.sent(ids::CAROL).len();

    forward(&mut rig, "Are you coming", ids::CAROL);
    let composer = rig.composer();
    assert_eq!((composer.text.as_str(), composer.attachment, composer.timer), ("", None, None), "a comment starts empty");
    rig.act(Intent::Activate);
    rig.ui.wait_idle();
    assert_eq!(rig.open_chat(), Some(ids::CAROL));
    assert_eq!(rig.sent(ids::CAROL)[carols..], ["Are you coming on Friday?"], "the message and nothing else");
    assert_eq!(rig.text(), "");
    rig.act(Intent::OpenChat(ids::BOB));
    assert_eq!(rig.composer(), before);
    let _ = std::fs::remove_file(file);
}

// review F10
#[test]
fn a_cancelled_forward_gives_the_unfinished_message_back() {
    let mut rig = rig(ids::BOB);
    rig.write("only for bob");
    forward(&mut rig, "Are you coming", ids::CAROL);
    rig.write("a comment");
    rig.act(Intent::Back);
    assert_eq!((rig.text().as_str(), rig.composer().action), ("only for bob", "Send"));

    // Leaving the chat gives up the forward, not the message.
    forward(&mut rig, "Are you coming", ids::CAROL);
    rig.act(Intent::OpenChat(ids::NOTES));
    assert_eq!(rig.draft(ids::BOB).as_deref(), Some("only for bob"));
}

// review F10
#[test]
fn a_timer_chosen_before_a_forward_or_an_edit_is_still_on_after_it() {
    let mut rig = rig(ids::BOB);
    rig.act(Intent::SetTimer(Some(300)));
    rig.on("Lovely", MessageAction::Edit);
    assert_eq!(rig.composer().timer, None);
    rig.act(Intent::Back);
    assert_eq!(rig.composer().timer.as_deref(), Some("5min"));
    forward(&mut rig, "Are you coming", ids::CAROL);
    rig.write("a comment");
    rig.act(Intent::Back);
    assert_eq!((rig.text().as_str(), rig.composer().timer.as_deref()), ("a comment", Some("5min")));
}

/// The same for an edit, which takes the field as a forward does.
#[test]
fn an_edit_gives_the_unfinished_message_back() {
    let mut rig = rig(ids::BOB);
    rig.write("half a thought");
    rig.on("Lovely", MessageAction::Edit);
    assert!(rig.text().starts_with("Lovely"));
    rig.write("!!");
    rig.act(Intent::Activate);
    assert!(rig.sent(ids::BOB).iter().any(|text| text.starts_with("Lovely") && text.ends_with("!!")));
    assert_eq!((rig.text().as_str(), rig.composer().action), ("half a thought", "Send"));

    // From an edit to a reply: the edited text is not the answer.
    rig.on("Lovely", MessageAction::Edit);
    rig.on("Are you coming", MessageAction::Reply);
    assert_eq!((rig.text().as_str(), rig.composer().action), ("half a thought", "Send"));
}
