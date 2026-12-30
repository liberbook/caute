//! The user's scripts, driven as a front end without a text widget of its
//! own would (the terminal): the text field is the presenter's, and so is
//! taking a change back.

use std::sync::Arc;
use std::time::{Duration, Instant};

use caute_application::ports::ScriptEnd;
use caute_application::testing::{ids, FakeBackend};
use caute_application::App;
use caute_domain::ChatRef;
use caute_presentation::keymode::{Key, KeyPress};
use caute_presentation::modal::SheetKind;
use caute_presentation::{ClockInfo, Focus, Intent, Modal, Presenter, ScriptIntent, TextEdit};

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

fn rig(backend: FakeBackend) -> Rig {
    let app = App::new(backend.ports());
    let clock = ClockInfo { today: "2026-12-24".into(), zone: 0.into(), now: None };
    let mut ui = Presenter::new(Arc::clone(&app), clock, || {});
    ui.start();
    ui.wait_idle();
    let mut rig = Rig { backend, app, ui };
    rig.open(ids::BOB);
    rig
}

fn upper() -> FakeBackend {
    FakeBackend::seeded().with_text_script("upper", str::to_uppercase)
}

impl Rig {
    fn act(&mut self, intent: Intent) {
        self.ui.handle(intent);
        self.ui.wait_idle();
    }

    fn open(&mut self, chat: ChatRef) {
        self.act(Intent::OpenChat(chat));
        self.act(Intent::Focus(Focus::Composer));
    }

    fn write(&mut self, text: &str) {
        self.act(Intent::Edit(TextEdit::Insert(text.into())));
    }

    fn text(&self) -> String {
        self.ui.composer().unwrap().text
    }

    fn notice(&self) -> String {
        self.ui.status().notice.unwrap_or_default()
    }

    fn list(&mut self) -> Vec<String> {
        self.act(Intent::Scripts(ScriptIntent::ShowList));
        match self.ui.modals().last() {
            Some(Modal::Menu(menu)) => menu.items.iter().map(|item| item.label.clone()).collect(),
            _ => Vec::new(),
        }
    }

    fn start(&mut self, label: &str) {
        let at = self.list().iter().position(|item| item == label).unwrap_or_else(|| panic!("no {label}"));
        self.act(Intent::Pick(at));
    }

    fn finish(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while self.ui.status().running.is_some() {
            assert!(Instant::now() < deadline, "the script did not end");
            std::thread::sleep(Duration::from_millis(1));
            self.ui.sync();
        }
    }

    fn run(&mut self, label: &str) {
        self.start(label);
        self.finish();
    }
}

#[test]
fn without_an_undo_of_its_own_the_list_takes_a_change_back() {
    let mut rig = rig(upper());
    rig.write("hello");
    rig.run("upper");
    assert_eq!(rig.text(), "HELLO");
    assert!(rig.ui.take_corrections().is_empty(), "nobody asked for them");
    rig.write(" there");
    rig.start("Undo “upper”");
    assert_eq!(rig.text(), "hello there", "what was written since stays");
    assert_eq!(rig.list()[0], "upper", "once");
}

#[test]
fn an_undo_that_does_not_fit_any_more_is_not_offered() {
    let mut rig = rig(upper());
    rig.write("hello");
    rig.run("upper");
    rig.act(Intent::Edit(TextEdit::Backspace));
    assert_eq!(rig.list()[0], "upper");
}

#[test]
fn a_front_end_with_an_undo_gets_the_change_instead() {
    let mut rig = rig(upper());
    rig.ui.offer_corrections();
    rig.write("one two");
    rig.ui.set_selection(4..7);
    rig.run("upper");
    assert_eq!(rig.text(), "one TWO");
    assert_eq!(rig.ui.take_corrections(), [TextEdit::Replace { start: 4, end: 7, text: "TWO".into() }, TextEdit::SetCursor(7)]);
    assert_eq!(rig.list()[0], "upper", "no undo in the list");
}

#[test]
fn a_selection_that_is_none_means_the_whole_text() {
    let mut rig = rig(upper());
    rig.write("жук");
    // Out of the text, and inside a letter: told before the text changed.
    for selection in [5..90, 1..3, 2..2] {
        rig.ui.set_selection(selection);
        rig.run("upper");
    }
    assert_eq!(rig.backend.script_runs().iter().map(|(_, text)| text.as_str()).collect::<Vec<_>>(), ["жук", "ЖУК", "ЖУК"]);
    assert_eq!(rig.notice(), "“upper” changed nothing.");
}

#[test]
fn a_script_can_write_into_an_empty_message() {
    let mut rig = rig(FakeBackend::seeded().with_text_script("greet", |_| "Dear all,".into()));
    rig.run("greet");
    assert_eq!(rig.text(), "Dear all,");
}

#[test]
fn printing_nothing_keeps_the_text() {
    let mut rig = rig(FakeBackend::seeded().with_script("quiet", |_| ScriptEnd::Exited { code: Some(0), output: Vec::new(), errors: Vec::new() }));
    rig.write("hello");
    rig.run("quiet");
    assert_eq!((rig.text().as_str(), rig.notice().as_str()), ("hello", "“quiet” printed nothing. Your text was kept."));
}

#[test]
fn a_reply_keeps_its_script_but_an_edit_is_another_text() {
    let mut rig = rig(upper());
    rig.write("hello");
    rig.backend.hold_scripts();
    rig.start("upper");
    rig.act(Intent::Focus(Focus::Conversation));
    rig.act(Intent::Up);
    rig.act(Intent::Message(caute_presentation::MessageAction::Reply));
    rig.backend.release_scripts();
    rig.finish();
    assert_eq!(rig.text(), "HELLO", "the same message, now a reply");

    let mut rig = self::rig(upper());
    let own = rig.backend.messages(ids::BOB).iter().rev().find(|message| message.sender == caute_domain::Sender::Me).unwrap().id;
    rig.write("hello");
    rig.backend.hold_scripts();
    rig.start("upper");
    rig.act(Intent::SelectMessage(own));
    rig.act(Intent::Message(caute_presentation::MessageAction::Edit));
    let editing = rig.text();
    if rig.ui.composer().unwrap().action == "Save" {
        rig.backend.release_scripts();
        rig.finish();
        assert_eq!(rig.text(), editing);
        assert!(rig.notice().starts_with("Your text changed"), "{}", rig.notice());
    }
}

#[test]
fn a_message_sent_meanwhile_leaves_the_result_in_the_list() {
    let mut rig = rig(upper());
    rig.write("hello");
    rig.backend.hold_scripts();
    rig.start("upper");
    rig.act(Intent::Activate);
    let sent = rig.backend.messages(ids::BOB);
    assert_eq!(sent.last().unwrap().text.to_plain(), "hello");
    rig.backend.release_scripts();
    rig.finish();
    assert_eq!(rig.text(), "", "nothing appears by itself");
    assert_eq!(rig.backend.messages(ids::BOB).len(), sent.len());
    rig.start("Insert the result of “upper” at the cursor");
    assert_eq!(rig.text(), "HELLO");
}

#[test]
fn incoming_messages_start_nothing_and_a_script_learns_only_the_text() {
    let mut rig = rig(upper());
    for text in ["!upper", "/upper", "upper", "F9"] {
        rig.backend.receive_text(ids::BOB, text).unwrap();
    }
    rig.ui.wait_idle();
    assert!(rig.backend.script_runs().is_empty());
    rig.write("hello");
    rig.run("upper");
    assert_eq!(rig.backend.script_runs(), [("upper".to_owned(), "hello".to_owned())]);
}

#[test]
fn another_profile_never_sees_what_was_written_in_this_one() {
    let mut rig = rig(upper());
    rig.write("hello");
    rig.backend.hold_scripts();
    rig.start("upper");
    rig.act(Intent::SwitchProfile(ids::WORK));
    assert_eq!(rig.ui.status().running, None);
    assert_eq!(rig.backend.cancelled_scripts(), 1);
}

#[test]
fn esc_belongs_to_the_script_only_while_it_runs() {
    let mut rig = rig(upper());
    let escape = KeyPress::key(Key::Escape);
    assert!(!rig.ui.press(escape));
    rig.write("hello");
    rig.backend.hold_scripts();
    rig.start("upper");
    rig.act(Intent::ShowHelp);
    assert!(!rig.ui.press(escape), "a layer on top closes first");
    rig.act(Intent::Back);
    assert!(rig.ui.press(escape));
    assert!(!rig.ui.press(escape));
    // The late answer of the stopped script changes nothing.
    std::thread::sleep(Duration::from_millis(20));
    rig.ui.sync();
    assert_eq!(rig.text(), "hello");
}

#[test]
fn a_folder_without_scripts_opens_its_page() {
    let mut rig = rig(FakeBackend::seeded());
    assert!(rig.list().is_empty());
    assert!(matches!(rig.ui.modals().last(), Some(Modal::Sheet(sheet)) if matches!(sheet.kind, SheetKind::Scripts { .. }) && sheet.title == "Scripts"));
}
