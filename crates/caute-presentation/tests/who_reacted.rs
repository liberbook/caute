//! Who reacted (R5): the names while the pointer rests on a reaction, and
//! the sheet, against the in-memory backend.

use std::sync::Arc;

use caute_application::testing::{ids, FakeBackend};
use caute_application::{App, AppError};
use caute_domain::{ChatRef, MessageId, ProfileId};
use caute_presentation::modal::SheetLine;
use caute_presentation::{ClockInfo, Intent, MessageAction, Modal, Presenter};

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

impl Rig {
    /// The chat is open, and its newest message has 👍 `count` times.
    fn new(chat: ChatRef, count: u32, mine: bool) -> (Self, MessageId) {
        let backend = FakeBackend::seeded();
        let message = backend.messages(chat).last().expect("a message").id;
        backend.set_reaction(chat, message, "👍", count, mine).unwrap();
        let app = App::new(backend.ports());
        let clock = ClockInfo { today: "2026-12-21".into(), zone: 0.into(), now: None };
        let mut ui = Presenter::new(Arc::clone(&app), clock, || {});
        ui.start();
        ui.wait_idle();
        let mut rig = Self { backend, app, ui };
        rig.act(Intent::OpenChat(chat));
        (rig, message)
    }

    fn act(&mut self, intent: Intent) {
        self.ui.handle(intent);
        self.ui.wait_idle();
    }

    fn rest(&mut self, message: MessageId, emoji: &str) {
        self.act(hover(message, emoji));
    }

    fn tip(&self) -> Option<String> {
        self.ui.reaction_tip()
    }

    /// The members react, and the event arrives.
    fn react(&mut self, chat: ChatRef, message: MessageId, emoji: &str, count: u32, mine: bool) {
        self.backend.set_reaction(chat, message, emoji, count, mine).unwrap();
        let there = |ui: &Presenter| {
            let open = ui.state().open.as_ref().unwrap();
            let found = open.messages.iter().find(|m| m.id == message).unwrap();
            found.reactions.iter().any(|r| r.reaction.0 == emoji && (r.count, r.mine) == (count, mine))
        };
        for _ in 0..1000 {
            self.ui.wait_idle();
            if there(&self.ui) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("the reaction did not arrive");
    }

    fn sheet_lines(&self) -> Vec<String> {
        let Some(Modal::Sheet(sheet)) = self.ui.modals().last() else { panic!("no sheet") };
        let words = |line: &SheetLine| match line {
            SheetLine::Header(text) | SheetLine::Text(text) => text.clone(),
            other => panic!("unexpected {other:?}"),
        };
        sheet.lines.iter().map(words).collect()
    }

    /// The lines of the open "Message info" from its "Reactions" header on.
    fn reactions_in_info(&self) -> Vec<String> {
        let Some(Modal::Sheet(sheet)) = self.ui.modals().last() else { panic!("no sheet") };
        assert_eq!(sheet.title, "Message info");
        let words = |line: &SheetLine| match line {
            SheetLine::Header(text) | SheetLine::Text(text) => text.clone(),
            SheetLine::Fact { label, value } => format!("{label}: {value}"),
            other => panic!("unexpected {other:?}"),
        };
        let lines: Vec<String> = sheet.lines.iter().map(words).collect();
        let from = lines.iter().position(|line| line == "Reactions").unwrap_or(lines.len());
        lines[from..].to_vec()
    }
}

fn hover(message: MessageId, emoji: &str) -> Intent {
    Intent::HoverReaction(Some((message, emoji.to_owned())))
}

#[test]
fn resting_on_a_reaction_asks_once_and_names_who_added_it() {
    let (mut rig, message) = Rig::new(ids::RUST, 2, false);
    assert_eq!((rig.tip(), rig.backend.reactors_asked()), (None, 0), "nothing is asked before");
    rig.ui.handle(hover(message, "👍"));
    assert_eq!(rig.tip(), None, "nothing is said until the answer is there");
    rig.ui.wait_idle();
    assert_eq!(rig.tip().as_deref(), Some("👍 carol, bob"));
    rig.act(Intent::HoverReaction(None));
    assert_eq!(rig.tip(), None);
    rig.rest(message, "👍");
    rig.rest(message, "👍");
    assert_eq!(rig.tip().as_deref(), Some("👍 carol, bob"));
    assert_eq!(rig.backend.reactors_asked(), 1, "remembered");
}

#[test]
fn the_user_is_you_whether_the_core_lists_them_or_not() {
    let (mut rig, message) = Rig::new(ids::RUST, 3, true);
    rig.rest(message, "👍");
    assert_eq!(rig.tip().as_deref(), Some("👍 carol, bob, You"));
    let (mut rig, message) = Rig::new(ids::RUST, 3, true);
    rig.backend.leave_the_user_out_of_reactors();
    rig.rest(message, "👍");
    assert_eq!(rig.tip().as_deref(), Some("👍 carol, bob, You"));
}

#[test]
fn a_changed_reaction_is_asked_about_again() {
    let (mut rig, message) = Rig::new(ids::RUST, 1, false);
    rig.rest(message, "👍");
    rig.react(ids::RUST, message, "👍", 2, false);
    assert_eq!(rig.tip(), None, "the names were those of another count");
    rig.rest(message, "👍");
    assert_eq!(rig.tip().as_deref(), Some("👍 carol, bob"));
    // The same count, but one of them is the user now.
    rig.react(ids::RUST, message, "👍", 2, true);
    rig.rest(message, "👍");
    assert_eq!(rig.tip().as_deref(), Some("👍 carol, You"));
    assert_eq!(rig.backend.reactors_asked(), 3);
    // Another reaction of the message leaves these names alone.
    rig.react(ids::RUST, message, "🎉", 1, false);
    rig.rest(message, "👍");
    assert_eq!(rig.backend.reactors_asked(), 3);
}

/// Holds the worker, so that what is asked meanwhile is answered late.
fn busy(rig: &Rig) -> std::sync::mpsc::Sender<()> {
    let (go, wait) = std::sync::mpsc::channel::<()>();
    rig.app.run(move |_| {
        let _ = wait.recv();
        Ok(())
    });
    go
}

#[test]
fn a_late_answer_is_not_shown_for_another_reaction_or_after_leaving() {
    let (mut rig, message) = Rig::new(ids::RUST, 1, false);
    rig.react(ids::RUST, message, "🎉", 2, false);
    let go = busy(&rig);
    rig.ui.handle(hover(message, "👍"));
    rig.ui.handle(hover(message, "🎉"));
    assert_eq!(rig.tip(), None);
    drop(go);
    rig.ui.wait_idle();
    assert_eq!(rig.tip().as_deref(), Some("🎉 carol, bob"), "the names of what is pointed at");

    let (mut rig, message) = Rig::new(ids::RUST, 1, false);
    let go = busy(&rig);
    rig.ui.handle(hover(message, "👍"));
    rig.ui.handle(Intent::HoverReaction(None));
    drop(go);
    rig.ui.wait_idle();
    assert_eq!(rig.tip(), None);
}

#[test]
fn an_answer_from_before_a_change_is_dropped() {
    let (mut rig, message) = Rig::new(ids::RUST, 1, false);
    // The question is on its way when the reaction changes: its answer is in
    // the inbox behind the new state.
    rig.ui.handle(hover(message, "👍"));
    let (done, wait) = std::sync::mpsc::channel();
    rig.app.run(move |_| {
        let _ = done.send(());
        Ok(())
    });
    wait.recv().unwrap();
    rig.backend.set_reaction(ids::RUST, message, "👍", 3, false).unwrap();
    for _ in 0..1000 {
        let count = |app: &App| {
            let state = app.store().snapshot();
            state.open.unwrap().messages.iter().find(|m| m.id == message).unwrap().reactions[0].count
        };
        if count(&rig.app) == 3 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    rig.ui.wait_idle();
    assert_eq!(rig.tip(), None, "one name for a count of three");
    rig.rest(message, "👍");
    assert_eq!(rig.tip().as_deref(), Some("👍 carol, bob, erin"));
}

#[test]
fn a_failed_question_says_nothing_and_is_asked_again_the_next_time() {
    let (mut rig, message) = Rig::new(ids::RUST, 1, false);
    rig.backend.fail_next(AppError::Core("no".into()));
    rig.rest(message, "👍");
    assert_eq!((rig.tip(), rig.ui.status().notice), (None, None));
    rig.rest(message, "👍");
    assert_eq!(rig.tip().as_deref(), Some("👍 carol"));
}

#[test]
fn a_direct_chat_and_the_notes_ask_nothing() {
    for (count, mine, said) in [(1, true, "👍 You"), (1, false, "👍 Bob"), (2, true, "👍 Bob, You")] {
        let (mut rig, message) = Rig::new(ids::BOB, count, mine);
        rig.rest(message, "👍");
        assert_eq!(rig.tip().as_deref(), Some(said));
        // The sheet is there as well, without waiting.
        rig.act(Intent::HoverReaction(None));
        rig.ui.handle(Intent::SelectMessage(message));
        rig.ui.handle(Intent::Message(MessageAction::WhoReacted));
        assert_eq!(rig.sheet_lines()[0], format!("👍  {count}"));
        assert_eq!(rig.sheet_lines()[1..].join(", "), said["👍 ".len()..]);
        assert_eq!(rig.backend.reactors_asked(), 0);
    }
    let (mut rig, message) = Rig::new(ids::NOTES, 1, true);
    rig.rest(message, "👍");
    assert_eq!((rig.tip().as_deref(), rig.backend.reactors_asked()), (Some("👍 You"), 0));
}

#[test]
fn the_sheet_of_a_group_names_the_user_once_and_as_you() {
    for listed in [true, false] {
        let (mut rig, message) = Rig::new(ids::RUST, 2, true);
        if !listed {
            rig.backend.leave_the_user_out_of_reactors();
        }
        rig.act(Intent::SelectMessage(message));
        rig.act(Intent::Message(MessageAction::WhoReacted));
        assert_eq!(rig.sheet_lines(), ["👍  2", "carol", "You"]);
        // Nothing under the sheet can be pointed at.
        let asked = rig.backend.reactors_asked();
        rig.rest(message, "👍");
        assert_eq!((rig.tip(), rig.backend.reactors_asked()), (None, asked));
    }
}

#[test]
fn leaving_the_chat_or_the_profile_forgets_the_names() {
    let (mut rig, message) = Rig::new(ids::RUST, 1, false);
    rig.rest(message, "👍");
    rig.act(Intent::OpenChat(ids::BOB));
    assert_eq!(rig.tip(), None);
    rig.act(Intent::OpenChat(ids::RUST));
    rig.rest(message, "👍");
    assert_eq!(rig.backend.reactors_asked(), 2);

    let first = rig.ui.state().active_profile().unwrap().id;
    let other = rig.ui.state().profiles.iter().find(|p| !p.active).expect("another profile").id;
    let switch = |rig: &mut Rig, to: ProfileId| {
        rig.act(Intent::SwitchProfile(to));
        assert_eq!(rig.ui.state().active_profile().map(|p| p.id), Some(to));
    };
    switch(&mut rig, other);
    assert_eq!(rig.tip(), None);
    switch(&mut rig, first);
    rig.act(Intent::OpenChat(ids::RUST));
    rig.rest(message, "👍");
    assert_eq!(rig.backend.reactors_asked(), 3);
}

#[test]
fn the_names_of_a_bounded_number_of_reactions_are_kept() {
    let (mut rig, message) = Rig::new(ids::RUST, 1, false);
    let emojis: Vec<String> = (0..70).map(|n| format!("e{n}")).collect();
    for emoji in &emojis {
        rig.react(ids::RUST, message, emoji, 1, false);
        rig.rest(message, emoji);
    }
    assert_eq!(rig.backend.reactors_asked(), 70);
    rig.rest(message, &emojis[69]);
    assert_eq!(rig.backend.reactors_asked(), 70, "the latest are kept");
    rig.rest(message, &emojis[0]);
    assert_eq!(rig.backend.reactors_asked(), 71, "the oldest made room");
}

#[test]
fn resting_on_a_reaction_is_not_the_user_doing_something() {
    let (mut rig, message) = Rig::new(ids::RUST, 1, false);
    rig.act(Intent::SelectMessage(message));
    rig.act(Intent::Message(MessageAction::SaveFile));
    let notice = rig.ui.status().notice;
    assert!(notice.is_some());
    rig.rest(message, "👍");
    assert_eq!(rig.ui.status().notice, notice, "a notice is still there to be read");
    assert!(rig.tip().is_some());
}

// R5
#[test]
fn message_info_also_says_who_reacted() {
    for listed in [true, false] {
        let (mut rig, message) = Rig::new(ids::RUST, 3, true);
        if !listed {
            rig.backend.leave_the_user_out_of_reactors();
        }
        rig.react(ids::RUST, message, "🎉", 1, false);
        rig.act(Intent::SelectMessage(message));
        rig.act(Intent::Message(MessageAction::Info));
        assert_eq!(rig.reactions_in_info(), ["Reactions", "👍: carol, bob, You", "🎉: carol"]);
    }
    // Two people: nothing is asked.
    let (mut rig, message) = Rig::new(ids::BOB, 2, true);
    rig.act(Intent::SelectMessage(message));
    rig.act(Intent::Message(MessageAction::Info));
    assert_eq!((rig.reactions_in_info(), rig.backend.reactors_asked()), (vec!["Reactions".to_owned(), "👍: Bob, You".to_owned()], 0));
    // No reactions: no header.
    let (mut rig, message) = Rig::new(ids::RUST, 0, false);
    rig.act(Intent::SelectMessage(message));
    rig.act(Intent::Message(MessageAction::Info));
    assert!(rig.reactions_in_info().is_empty());
}
