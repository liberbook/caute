//! The view-model rules for grid views (the window client's minimal style,
//! the terminal client), driven through the presenter as a front end
//! would: the name column, cut names and their colours, the full name of
//! the current message's author, the "N new" rule, the filter words, the
//! key mode's button words, delivery marks and sending a failed message again.

use std::sync::Arc;
use std::time::{Duration, Instant};

use caute_application::events::DomainEvent;
use caute_application::testing::{ids, FakeBackend};
use caute_application::App;
use caute_domain::{ChatRef, Delivery, MemberId, Message, MessageId, Role, Sender};
use caute_presentation::conversation::{DeliveryMark, MessageRow, Row};
use caute_presentation::grid::{middle_cut, sender_colour, NAME_MAX};
use caute_presentation::{AppearanceIntent, ClockInfo, Focus, Intent, KeyMode, MessageAction, Presenter, TextEdit};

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

fn rig() -> Rig {
    let backend = FakeBackend::seeded();
    let app = App::new(backend.ports());
    let clock = ClockInfo { today: "2026-12-21".into(), zone: 0.into(), now: None };
    let mut ui = Presenter::new(Arc::clone(&app), clock, || {});
    ui.offer_appearance(true);
    ui.start();
    ui.wait_idle();
    Rig { backend, app, ui }
}

impl Rig {
    fn act(&mut self, intent: Intent) {
        self.ui.handle(intent);
        self.ui.wait_idle();
    }

    fn until(&mut self, what: impl Fn(&Presenter) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            self.ui.wait_idle();
            self.ui.sync();
            if what(&self.ui) {
                return;
            }
            assert!(Instant::now() < deadline, "the view models did not get there in time");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn messages(&self) -> Vec<MessageRow> {
        let view = self.ui.conversation().expect("a chat is open");
        view.rows
            .into_iter()
            .filter_map(|row| match row {
                Row::Message(message) => Some(message),
                _ => None,
            })
            .collect()
    }

    /// A member's message with `name` and `text` arrives in `chat`.
    fn arrives(&mut self, chat: ChatRef, id: i64, name: &str, text: &str, unread: bool) {
        let mut message: Message = self.backend.messages(chat).into_iter().last().expect("the chat has messages");
        message.id = MessageId(id);
        message.sender = Sender::Member { id: MemberId(id), name: name.to_owned(), role: Role::Member };
        message.text = caute_domain::FormattedText::plain(text);
        message.file = None;
        message.content = caute_domain::Content::Text;
        message.quote = None;
        message.delivery = if unread { Delivery::Unread } else { Delivery::Read };
        self.backend.push(DomainEvent::MessagesAdded { chat, messages: vec![message] });
        let text = text.to_owned();
        self.until(move |ui| ui.conversation().is_some_and(|view| view.rows.iter().any(|row| matches!(row, Row::Message(m) if m.text.to_plain() == text))));
    }
}

#[test]
fn the_name_column_fits_the_longest_name_and_cuts_longer_ones_in_the_middle() {
    let mut rig = rig();
    rig.act(Intent::OpenChat(ids::RUST));
    let before = rig.messages();
    let cells = before[0].name_cells;
    assert!((6..=16).contains(&cells), "{cells}");
    assert!(before.iter().all(|row| row.name_cells == cells), "one width for the whole chat");
    for row in &before {
        if row.mine {
            assert_eq!(row.grid_name, "me");
        } else {
            assert_eq!(row.grid_name, middle_cut(&row.author, NAME_MAX));
            assert_eq!(row.colour, sender_colour(&row.author));
        }
    }
    rig.arrives(ids::RUST, 9001, "alexander-pavlovsky", "Can someone share the notes?", false);
    rig.arrives(ids::RUST, 9002, "alexander-petrovsky", "notes are here", false);
    let after = rig.messages();
    assert!(after.iter().all(|row| row.name_cells == 16), "the column grew to its widest");
    let pavlovsky = after.iter().find(|row| row.author == "alexander-pavlovsky").unwrap();
    let petrovsky = after.iter().find(|row| row.author == "alexander-petrovsky").unwrap();
    assert_eq!(pavlovsky.grid_name, "alexande…vlovsky");
    assert_eq!(petrovsky.grid_name, "alexande…trovsky");
    assert_ne!(pavlovsky.colour, petrovsky.colour, "each keeps its own colour");
}

#[test]
fn the_status_line_names_the_current_messages_author_in_full() {
    let mut rig = rig();
    rig.act(Intent::OpenChat(ids::RUST));
    rig.arrives(ids::RUST, 9002, "alexander-petrovsky", "notes are here", false);
    assert_eq!(rig.ui.status_line().author, None, "no current message");
    let id = rig.messages().into_iter().find(|row| row.author == "alexander-petrovsky").unwrap().id;
    rig.act(Intent::SelectMessage(id));
    let line = rig.ui.status_line();
    assert_eq!(line.author.as_deref(), Some("alexander-petrovsky"));
    assert!(!line.prompt.is_empty() && line.prompt.contains('@'), "{}", line.prompt);
    assert_eq!(line.prompt, line.prompt.to_lowercase());
    assert!(!line.prompt.contains(' '));
}

#[test]
fn the_new_rule_says_how_many_are_new() {
    let mut rig = rig();
    rig.act(Intent::OpenChat(ids::RUST));
    let view = rig.ui.conversation().unwrap();
    if let Some(at) = view.first_unread {
        let Row::Unread(rule) = &view.rows[at] else { panic!("an unread rule") };
        assert!(rule.short.ends_with(" new"), "{}", rule.short);
        assert!(rule.label.contains("unread"));
    }
    let rule = caute_presentation::conversation::UnreadRule::new(2);
    assert_eq!((rule.label.as_str(), rule.short.as_str()), ("2 unread messages", "2 new"));
    assert_eq!(caute_presentation::conversation::UnreadRule::new(1).short, "1 new");
}

#[test]
fn filter_words_start_with_all_and_keep_favourites_and_tags_reachable() {
    let mut rig = rig();
    let list = rig.ui.chat_list();
    let words: Vec<&str> = list.filters.iter().map(|chip| chip.label.as_str()).collect();
    assert_eq!(&words[..5], ["all", "unread", "groups", "contacts", "notes"]);
    assert!(list.filters[0].active, "all, while nothing narrows the list");
    for chip in &list.chips {
        // Every filter of the other styles is reachable from the words too.
        let lower = chip.label.to_lowercase();
        assert!(list.filters.iter().any(|word| word.label.to_lowercase() == lower || word.intent == chip.intent), "{lower} is missing");
    }
    // A click does what the word says.
    let groups = list.filters.iter().find(|chip| chip.label == "groups").unwrap().intent.clone();
    rig.act(groups);
    let list = rig.ui.chat_list();
    assert!(list.filters.iter().find(|chip| chip.label == "groups").unwrap().active);
    assert!(!list.filters[0].active);
    assert!(list.rows.iter().all(|row| row.prefix == '#'));
    rig.act(list.filters[0].intent.clone());
    assert!(rig.ui.chat_list().filters[0].active, "all clears every filter");
}

#[test]
fn button_words_and_hints_follow_the_key_mode() {
    let mut rig = rig();
    assert_eq!(rig.ui.appearance().keys, KeyMode::Standard, "standard keys by default");
    let line = rig.ui.status_line();
    assert_eq!(line.words.new_chat(), "[+ new]");
    assert_eq!(line.words.attach(), "[+ attach]");
    assert_eq!(line.words.send(), "[send ↵]");
    assert!(line.mode.is_none(), "no mode label with standard keys");
    rig.act(Intent::Appearance(AppearanceIntent::SetKeyMode(KeyMode::Vim)));
    let line = rig.ui.status_line();
    assert_eq!(line.words.new_chat(), "[n]ew");
    assert_eq!(line.words.file(MessageAction::ReceiveFile), "[g]et");
    assert_eq!(line.mode, Some("NORMAL"));
    assert!((2..=3).contains(&line.terminal_hints.len()));
}

#[test]
fn a_failed_message_is_marked_and_can_be_sent_again() {
    let mut rig = rig();
    rig.act(Intent::OpenChat(ids::BOB));
    rig.act(Intent::Focus(Focus::Composer));
    rig.act(Intent::Edit(TextEdit::Insert("this will fail".into())));
    rig.act(Intent::Activate);
    rig.until(|ui| ui.conversation().is_some_and(|view| view.rows.iter().any(|row| matches!(row, Row::Message(m) if m.text.to_plain() == "this will fail"))));
    rig.until(|ui| ui.state().open.as_ref().unwrap().messages.last().unwrap().delivery == Delivery::Delivered);
    let mut failed = rig.backend.messages(ids::BOB).into_iter().find(|m| m.text.to_plain() == "this will fail").unwrap();
    failed.delivery = Delivery::Failed("no server".into());
    let id = failed.id;
    rig.backend.push(DomainEvent::MessageChanged { chat: ids::BOB, message: failed });
    rig.until(move |ui| {
        ui.conversation().is_some_and(|view| view.rows.iter().any(|row| matches!(row, Row::Message(m) if m.id == id && m.delivery.failed())))
    });
    let row = rig.messages().into_iter().find(|row| row.id == id).unwrap();
    assert_eq!(row.delivery.glyph(), "!");
    assert_eq!(row.delivery, DeliveryMark::Failed("no server".into()));
    assert_eq!(row.actions.first(), Some(&MessageAction::Retry), "sending again comes first");
    let sent = rig.messages().iter().filter(|row| row.text.to_plain() == "this will fail").count();
    assert_eq!(sent, 1);
    rig.act(Intent::SelectMessage(id));
    rig.act(Intent::Message(MessageAction::Retry));
    rig.until(move |ui| {
        ui.conversation().is_some_and(|view| {
            let rows: Vec<&MessageRow> = view.rows.iter().filter_map(|row| match row { Row::Message(m) => Some(m), _ => None }).collect();
            rows.iter().all(|m| m.id != id) && rows.iter().any(|m| m.text.to_plain() == "this will fail")
        })
    });
    let again = rig.messages().into_iter().find(|row| row.text.to_plain() == "this will fail").unwrap();
    assert!(!again.delivery.failed());
    assert!(!again.actions.contains(&MessageAction::Retry));
    assert!(!rig.backend.messages(ids::BOB).iter().any(|m| m.id == id), "the failed copy is gone");
}

#[test]
fn delivery_glyphs() {
    assert_eq!(DeliveryMark::None.glyph(), "");
    assert_eq!(DeliveryMark::Sent.glyph(), "✓");
    assert_eq!(DeliveryMark::Delivered.glyph(), "✓✓");
    assert_eq!(DeliveryMark::Failed(String::new()).glyph(), "!");
    assert!(DeliveryMark::Failed(String::new()).failed() && !DeliveryMark::Sent.failed());
}

#[test]
fn all_after_unread_with_and_without_a_search() {
    let mut rig = rig();
    let total = rig.ui.chat_list().rows.len();
    let click = |rig: &mut Rig, word: &str| {
        let intent = rig.ui.chat_list().filters.iter().find(|f| f.label == word).unwrap().intent.clone();
        rig.act(intent);
    };
    click(&mut rig, "all");
    click(&mut rig, "unread");
    assert!(rig.ui.chat_list().rows.len() < total);
    click(&mut rig, "unread");
    assert_eq!(rig.ui.chat_list().rows.len(), total, "unread toggles");
    click(&mut rig, "unread");
    click(&mut rig, "all");
    assert_eq!(rig.ui.chat_list().rows.len(), total);
    click(&mut rig, "groups");
    click(&mut rig, "unread");
    click(&mut rig, "all");
    assert_eq!(rig.ui.chat_list().rows.len(), total, "all clears combined filters");
}
