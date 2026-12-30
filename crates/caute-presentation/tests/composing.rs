//! What is being written reaches the chat it was written for, once, and is
//! not lost: driven as a front end would, against the in-memory backend.

use std::sync::mpsc::Sender;
use std::sync::Arc;

use caute_application::testing::{ids, FakeBackend};
use caute_application::{App, AppError};
use caute_domain::{ChatRef, MessageId};
use caute_presentation::modal::Menu;
use caute_presentation::composer::ComposerView;
use caute_presentation::{ClockInfo, Focus, Intent, MessageAction, Modal, Presenter, TextEdit};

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
    let clock = ClockInfo { today: "2026-12-21".into(), zone: 0.into(), now: None };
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
    let file = std::env::temp_dir().join(format!("caute-plan-{}.odt", std::process::id()));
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

fn refuse(rig: &Rig) {
    rig.backend.fail_next(AppError::Core("Large msg".into()));
}

// review F13
#[test]
fn a_refused_message_comes_back_whole() {
    let mut rig = rig(ids::BOB);
    rig.on("Are you coming", MessageAction::Reply);
    rig.write("a long answer");
    let file = std::env::temp_dir().join(format!("caute-moved-{}.odt", std::process::id()));
    rig.attach(file.to_str().unwrap());
    rig.act(Intent::SetTimer(Some(300)));
    let before = rig.composer();
    refuse(&rig);
    rig.act(Intent::Activate);
    assert_eq!(rig.notice(), "Large msg");
    assert_eq!(rig.composer(), before);
    // Sent again, it goes out as it was meant.
    rig.act(Intent::Activate);
    let sent = rig.backend.messages(ids::BOB).pop().unwrap();
    assert_eq!((sent.text.to_plain().as_str(), sent.disappears_after), ("a long answer", Some(300)));
    assert!(sent.quote.is_some() && sent.file.is_some());
    assert_eq!(rig.text(), "");
    let _ = std::fs::remove_file(file);
}

// review F13
#[test]
fn a_refused_message_waits_as_the_draft_of_its_chat() {
    let mut rig = rig(ids::BOB);
    rig.write("for bob");
    refuse(&rig);
    let busy = rig.busy();
    rig.quick(Intent::Activate);
    rig.quick(Intent::OpenChat(ids::CAROL));
    drop(busy);
    rig.ui.wait_idle();
    assert_eq!((rig.open_chat(), rig.text().as_str()), (Some(ids::CAROL), ""));
    assert_eq!(rig.draft(ids::BOB).as_deref(), Some("for bob"));
    rig.act(Intent::OpenChat(ids::BOB));
    assert_eq!(rig.text(), "for bob");
}

// review F13
#[test]
fn a_refused_edit_is_still_an_edit() {
    let mut rig = rig(ids::BOB);
    rig.write("half a thought");
    rig.on("Lovely", MessageAction::Edit);
    rig.write(" (changed)");
    let before = rig.composer();
    refuse(&rig);
    rig.act(Intent::Activate);
    assert_eq!(rig.notice(), "Large msg");
    assert_eq!(rig.composer(), before);
    rig.act(Intent::Activate);
    assert!(rig.sent(ids::BOB).iter().any(|text| text.ends_with(" (changed)")));
    assert_eq!(rig.text(), "half a thought", "the message begun before the edit");
}

// review F13
#[test]
fn a_refused_forward_can_be_tried_again() {
    let mut rig = rig(ids::BOB);
    forward(&mut rig, "Are you coming", ids::CAROL);
    rig.write("see this");
    let before = rig.composer();
    refuse(&rig);
    rig.act(Intent::Activate);
    assert_eq!((rig.open_chat(), rig.notice().as_str()), (Some(ids::BOB), "Large msg"));
    assert_eq!(rig.composer(), before);
    rig.act(Intent::Activate);
    assert_eq!(rig.open_chat(), Some(ids::CAROL));
    assert!(rig.sent(ids::CAROL).ends_with(&["Are you coming on Friday?".to_owned(), "see this".to_owned()]));
}

// review F13
#[test]
fn a_comment_refused_after_its_forward_is_left_in_the_other_chat() {
    let mut rig = rig(ids::BOB);
    // Only a group's mentions are asked for between the two: the forward
    // itself goes through, the comment does not.
    forward(&mut rig, "Are you coming", ids::RUST);
    rig.write("see this");
    let backend = rig.backend.clone();
    rig.app.store().subscribe(move |changes| {
        if changes.chat_list {
            backend.fail_next(AppError::Core("Large msg".into()));
        }
    });
    rig.act(Intent::Activate);
    assert_eq!(rig.sent(ids::RUST).last().map(String::as_str), Some("Are you coming on Friday?"));
    assert_eq!((rig.open_chat(), rig.text().as_str(), rig.composer().action), (Some(ids::RUST), "see this", "Send"));
}

// review F13
#[test]
fn a_refused_message_does_not_mix_with_an_edit_begun_since() {
    let mut rig = rig(ids::BOB);
    rig.write("a new message");
    refuse(&rig);
    let busy = rig.busy();
    rig.quick(Intent::Activate);
    rig.quick(Intent::SelectMessage(rig.message("Lovely")));
    rig.quick(Intent::Message(MessageAction::Edit));
    let editing = rig.composer();
    drop(busy);
    rig.ui.wait_idle();
    assert_eq!(rig.composer(), editing);
    // The edit refused in turn is taken up again before the message.
    refuse(&rig);
    rig.act(Intent::Activate);
    assert_eq!(rig.composer(), editing);
    rig.act(Intent::Back);
    assert_eq!((rig.text().as_str(), rig.composer().action), ("", "Send"));
    open_again(&mut rig, ids::BOB);
    assert_eq!((rig.text().as_str(), rig.composer().action), ("a new message", "Send"));
}

// review F6
#[test]
fn text_typed_right_after_choosing_a_chat_goes_to_that_chat() {
    let mut rig = rig(ids::BOB);
    let busy = rig.busy();
    rig.quick(Intent::OpenChat(ids::CAROL));
    let shown = rig.open_chat();
    rig.quick(Intent::Edit(TextEdit::Insert("only for carol".into())));
    rig.quick(Intent::Activate);
    drop(busy);
    rig.ui.wait_idle();
    assert_eq!(rig.sent(ids::CAROL).last().map(String::as_str), Some("only for carol"));
    assert!(!rig.sent(ids::BOB).contains(&"only for carol".to_owned()));
    assert_eq!(shown, Some(ids::CAROL), "the chat chosen is the chat shown");
}

// review F6
#[test]
fn what_was_asked_in_the_chat_before_neither_fails_nor_brings_it_back() {
    let mut rig = rig(ids::BOB);
    rig.write("half a thought");
    let old = rig.backend.messages(ids::BOB)[0].id;
    let busy = rig.busy();
    let shown = rig.message("Are you coming");
    rig.quick(Intent::ReactWith { message: shown, emoji: "🚀".into() });
    rig.quick(Intent::JumpTo(old));
    rig.quick(Intent::OpenChat(ids::CAROL));
    rig.quick(Intent::OpenChat(ids::BOB));
    assert_eq!(rig.text(), "half a thought");
    rig.quick(Intent::OpenChat(ids::CAROL));
    rig.quick(Intent::Edit(TextEdit::Insert("for ".into())));
    // Whatever the worker is at, the chat chosen last is the one shown.
    let ui = &mut rig.ui;
    drop(busy);
    let (done, wait) = std::sync::mpsc::channel();
    rig.app.run(move |_| {
        let _ = done.send(());
        Ok(())
    });
    while wait.try_recv().is_err() {
        ui.sync();
        assert_eq!(ui.conversation().map(|view| view.chat), Some(ids::CAROL));
    }
    rig.write("carol");
    assert_eq!((rig.open_chat(), rig.text().as_str()), (Some(ids::CAROL), "for carol"));
    assert!(!rig.ui.conversation().unwrap().rows.is_empty(), "its messages are loaded");
    assert_eq!(rig.draft(ids::BOB).as_deref(), Some("half a thought"));
    let reacted = rig.backend.messages(ids::BOB).into_iter().find(|m| m.id == shown).unwrap();
    assert!(reacted.reactions.iter().any(|r| r.mine), "what was asked for before is done");
}

// review F6
#[test]
fn a_chat_that_cannot_be_opened_does_not_stay_on_screen() {
    let mut rig = rig(ids::BOB);
    let busy = rig.busy();
    rig.app.run(|app| {
        app.store().dispatch(&caute_application::events::DomainEvent::ChatRemoved { chat: ids::CAROL, replaced_by: None });
        Ok(())
    });
    rig.quick(Intent::OpenChat(ids::CAROL));
    drop(busy);
    rig.ui.wait_idle();
    assert_eq!((rig.open_chat(), rig.ui.focus()), (Some(ids::BOB), Focus::ChatList), "nothing typed now goes to Bob");
}

// review presenter/messages.rs:48
#[test]
fn a_message_menu_acts_on_the_message_it_was_opened_for() {
    let mut rig = rig(ids::BOB);
    let (meant, other) = (rig.message("Are you coming"), rig.message("Lovely"));
    rig.act(Intent::SelectMessage(meant));
    let old = rig.backend.messages(ids::BOB)[0].id;
    // A jump back in time is on its way when the menu opens.
    let busy = rig.busy();
    rig.quick(Intent::JumpTo(old));
    rig.quick(Intent::ShowMessageMenu);
    drop(busy);
    rig.ui.wait_idle();
    rig.pick("Delete for me");
    assert!(!matches!(rig.ui.modals().last(), Some(Modal::Confirm(_))), "that message is not loaded any more");
    assert_eq!(rig.notice(), "The message was not found");

    // The message goes away under the menu: nothing else takes its place.
    let mut rig = self::rig(ids::BOB);
    rig.act(Intent::SelectMessage(meant));
    rig.act(Intent::ShowDeleteMenu);
    rig.act(Intent::Back);
    rig.act(Intent::SelectMessage(other));
    rig.act(Intent::ShowDeleteMenu);
    let removed = caute_application::events::DomainEvent::MessagesRemoved { chat: ids::BOB, ids: vec![other] };
    rig.app.store().dispatch(&removed);
    rig.ui.wait_idle();
    rig.pick("Delete for me");
    assert!(rig.ui.modals().is_empty());
}

// review presenter/messages.rs:48
#[test]
fn an_action_on_a_message_that_is_gone_does_not_take_the_selected_one() {
    let mut rig = rig(ids::BOB);
    rig.act(Intent::SelectMessage(rig.message("Lovely")));
    rig.act(Intent::MessageActionOn { message: MessageId(987_654), action: MessageAction::DeleteForMe });
    assert!(rig.ui.modals().is_empty());
}

// review keymode.rs:270
#[test]
fn the_command_key_of_vim_never_writes_into_a_message() {
    use caute_presentation::keymode::KeyPress;
    let mut rig = rig(ids::BOB);
    rig.ui.offer_appearance(false);
    rig.ui.force_appearance(None, Some(caute_presentation::KeyMode::Vim));
    rig.write("half a thought");
    rig.act(Intent::Focus(Focus::Conversation));
    assert!(rig.ui.press(KeyPress::char(':')));
    assert_eq!((rig.text().as_str(), rig.ui.focus()), ("half a thought", Focus::Conversation));
    assert!(rig.notice().contains("command"), "{}", rig.notice());

    // Nor into an answer, where a command is a text like any other.
    rig.act(Intent::Focus(Focus::Composer));
    rig.act(Intent::Edit(TextEdit::Clear));
    rig.on("Are you coming", MessageAction::Reply);
    rig.act(Intent::Focus(Focus::Conversation));
    rig.ui.press(KeyPress::char(':'));
    assert_eq!(rig.text(), "");

    // An empty field takes it.
    rig.act(Intent::CancelComposerMode);
    rig.act(Intent::Focus(Focus::Conversation));
    rig.ui.press(KeyPress::char(':'));
    assert_eq!((rig.text().as_str(), rig.ui.focus()), ("/", Focus::Composer));
}

// review conversation.rs:35
#[test]
fn private_notes_offer_no_reply_and_no_reaction() {
    let mut rig = rig(ids::NOTES);
    rig.write("a note");
    rig.act(Intent::Activate);
    rig.act(Intent::SelectMessage(rig.message("a note")));
    rig.act(Intent::ShowMessageMenu);
    let labels: Vec<String> = rig.menu().items.into_iter().map(|item| item.label).collect();
    assert!(!labels.iter().any(|label| label.starts_with("Reply") || label.starts_with("React")), "{labels:?}");
    assert!(labels.iter().any(|label| label.starts_with("Forward")), "{labels:?}");
}

// review presenter/scripts.rs:102
#[test]
fn text_for_a_chat_that_is_gone_never_reaches_another() {
    // A deleted contact's number is given to the next new contact.
    let mut rig = rig(ids::BOB);
    rig.write("only for bob");
    let row = rig.backend.chat(ids::BOB).unwrap();
    rig.act(Intent::RemoveChat(ids::BOB, caute_application::usecases::chats::Removal::Delete));
    let newcomer = caute_domain::Chat { title: "Eve".into(), ..row };
    rig.app.store().dispatch(&caute_application::events::DomainEvent::ChatChanged(newcomer));
    rig.ui.wait_idle();
    assert_eq!(rig.draft(ids::BOB), None);

    // The same after all data was replaced.
    let mut rig = self::rig(ids::BOB);
    rig.write("only for bob");
    let chats = rig.ui.state().chats.clone();
    rig.act(Intent::Settings(caute_presentation::SettingsIntent::DeleteAllData));
    rig.app.store().dispatch(&caute_application::events::DomainEvent::ChatList { chats, tags: Vec::new() });
    rig.ui.wait_idle();
    assert_eq!(rig.draft(ids::BOB), None);
}

// ---- what the core refused after the user went on (second review, 1, 2, 5, 6)

fn insert(text: &str) -> Intent {
    Intent::Edit(TextEdit::Insert(text.into()))
}

/// What waits in the open chat comes back into its empty field.
fn open_again(rig: &mut Rig, chat: ChatRef) {
    rig.act(Intent::Back);
    assert_eq!(rig.ui.focus(), Focus::ChatList);
    rig.act(Intent::OpenChat(chat));
}

// second review 1
#[test]
fn a_late_refused_edit_leaves_the_field_to_the_message_being_typed() {
    let mut rig = rig(ids::BOB);
    rig.on("Lovely", MessageAction::Edit);
    rig.write(" (changed)");
    let edit = rig.composer();
    refuse(&rig);
    let busy = rig.busy();
    rig.quick(Intent::Activate);
    rig.quick(insert("see you at the "));
    drop(busy);
    rig.ui.wait_idle();
    assert_eq!((rig.text().as_str(), rig.composer().action), ("see you at the ", "Send"));
    assert!(rig.notice().starts_with("The edit was not sent: Large msg."), "{}", rig.notice());
    rig.quick(insert("station"));
    rig.act(Intent::Activate);
    assert_eq!(rig.sent(ids::BOB).last().map(String::as_str), Some("see you at the station"));
    // Nor does it come under the next message, typed right after that one.
    assert_eq!((rig.text().as_str(), rig.composer().action), ("", "Send"));
    assert!(rig.notice().contains("comes back"), "still said: {}", rig.notice());
    open_again(&mut rig, ids::BOB);
    assert_eq!(rig.composer(), edit);
    rig.act(Intent::Activate);
    assert!(rig.sent(ids::BOB).iter().any(|text| text.starts_with("Lovely") && text.ends_with(" (changed)")));
    assert_eq!(rig.notice(), "", "nothing waits any more");
}

// second review 1
#[test]
fn a_late_refused_forward_does_not_take_what_is_typed_to_the_other_chat() {
    let mut rig = rig(ids::BOB);
    let carols = rig.sent(ids::CAROL).len();
    forward(&mut rig, "Are you coming", ids::CAROL);
    let forward = rig.composer();
    refuse(&rig);
    let busy = rig.busy();
    rig.quick(Intent::Activate);
    rig.quick(insert("only for "));
    drop(busy);
    rig.ui.wait_idle();
    rig.quick(insert("bob"));
    rig.act(Intent::Activate);
    assert_eq!(rig.sent(ids::BOB).last().map(String::as_str), Some("only for bob"));
    assert_eq!(rig.sent(ids::CAROL).len(), carols);
    assert!(rig.draft(ids::BOB).is_some(), "the chat list shows that something waits");
    // Another chat in between does not lose it, looked at or not.
    rig.act(Intent::OpenChat(ids::NOTES));
    rig.act(Intent::OpenChat(ids::BOB));
    assert_eq!(rig.composer(), forward);
    rig.act(Intent::OpenChat(ids::NOTES));
    rig.act(Intent::OpenChat(ids::BOB));
    assert_eq!(rig.composer(), forward);
    rig.act(Intent::Activate);
    assert_eq!(rig.sent(ids::CAROL)[carols..], ["Are you coming on Friday?"]);
}

// second review 1
#[test]
fn a_late_refused_message_does_not_mix_with_the_one_being_typed() {
    let mut rig = rig(ids::BOB);
    rig.write("first");
    refuse(&rig);
    let busy = rig.busy();
    rig.quick(Intent::Activate);
    rig.quick(insert("second"));
    drop(busy);
    rig.ui.wait_idle();
    assert_eq!(rig.text(), "second");
    // With something in the field, opening the chat changes nothing.
    open_again(&mut rig, ids::BOB);
    assert_eq!(rig.text(), "second");
    rig.act(Intent::Activate);
    open_again(&mut rig, ids::BOB);
    assert_eq!(rig.text(), "first");
}

// second review 2
#[test]
fn a_refused_message_survives_going_back_to_its_chat() {
    let mut rig = rig(ids::BOB);
    rig.write("a long text for bob");
    refuse(&rig);
    let busy = rig.busy();
    rig.quick(Intent::Activate);
    rig.quick(Intent::OpenChat(ids::CAROL));
    rig.quick(insert("hi carol"));
    drop(busy);
    rig.ui.wait_idle();
    assert_eq!(rig.draft(ids::BOB).as_deref(), Some("a long text for bob"));
    rig.act(Intent::OpenChat(ids::BOB));
    assert_eq!(rig.text(), "a long text for bob");
    // Only looked at: the draft in the other chat is not lost for it, nor it for the draft.
    rig.act(Intent::OpenChat(ids::CAROL));
    assert_eq!(rig.text(), "hi carol");
    rig.act(Intent::OpenChat(ids::BOB));
    assert_eq!(rig.text(), "a long text for bob");
}

// second review 5
#[test]
fn two_refused_messages_come_back_in_the_order_they_were_sent() {
    let mut rig = rig(ids::BOB);
    let backend = rig.backend.clone();
    let busy = rig.busy();
    refuse(&rig);
    rig.quick(insert("first"));
    rig.quick(Intent::Activate);
    rig.app.run(move |_| {
        backend.fail_next(AppError::Core("Large msg".into()));
        Ok(())
    });
    rig.quick(insert("second"));
    rig.quick(Intent::Activate);
    drop(busy);
    rig.ui.wait_idle();
    assert_eq!(rig.text(), "first");
    rig.act(Intent::Activate);
    open_again(&mut rig, ids::BOB);
    assert_eq!(rig.text(), "second");
    rig.act(Intent::Activate);
    assert!(rig.sent(ids::BOB).ends_with(&["first".to_owned(), "second".to_owned()]));
}

// second review 6
#[test]
fn a_refused_file_is_named_and_kept_when_another_was_attached_since() {
    let mut rig = rig(ids::BOB);
    let file = |name: &str| std::env::temp_dir().join(format!("caute-{name}-{}.odt", std::process::id()));
    let (one, two) = (file("one"), file("two"));
    rig.attach(one.to_str().unwrap());
    refuse(&rig);
    let busy = rig.busy();
    rig.quick(Intent::Activate);
    std::fs::write(&two, b"x").unwrap();
    rig.quick(Intent::ShowAttach);
    rig.quick(Intent::Paste(two.to_str().unwrap().into()));
    drop(busy);
    rig.ui.wait_idle();
    assert!(rig.composer().attachment.unwrap().contains("caute-two"));
    assert!(rig.notice().contains("caute-one"), "{}", rig.notice());
    rig.act(Intent::Activate);
    open_again(&mut rig, ids::BOB);
    assert!(rig.composer().attachment.unwrap().contains("caute-one"));
    let _ = (std::fs::remove_file(one), std::fs::remove_file(two));
}

fn far_from_its_end() -> Rig {
    let mut rig = rig(ids::BOB);
    for n in 0..150 {
        rig.backend.receive_text(ids::CAROL, &format!("line {n}")).unwrap();
    }
    rig.ui.wait_idle();
    rig
}

// second review 4
#[test]
fn a_message_sent_before_the_chat_has_loaded_is_shown() {
    let mut rig = far_from_its_end();
    let busy = rig.busy();
    rig.quick(Intent::OpenChat(ids::CAROL));
    rig.quick(insert("quick"));
    rig.quick(Intent::Activate);
    drop(busy);
    rig.ui.wait_idle();
    let open = rig.ui.state().open.as_ref().unwrap();
    assert!(open.messages.iter().any(|m| m.text.to_plain() == "quick"), "{} loaded", open.messages.len());
}

// second review 4: the same question asked too early
#[test]
fn the_end_asked_for_before_the_chat_has_loaded_is_shown() {
    let mut rig = far_from_its_end();
    let busy = rig.busy();
    rig.quick(Intent::OpenChat(ids::CAROL));
    rig.quick(Intent::Bottom);
    drop(busy);
    rig.ui.wait_idle();
    let open = rig.ui.state().open.as_ref().unwrap();
    assert_eq!(open.messages.last().map(|m| m.text.to_plain()).as_deref(), Some("line 149"));
}
