//! Spell checking of the composer, driven as a front end would, over
//! in-memory dictionaries.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use caute_application::testing::{ids, FakeBackend};
use caute_application::App;
use caute_presentation::keymode::{Key, KeyPress};
use caute_presentation::modal::{Menu, SheetLine};
use caute_presentation::{Appearance, AppearanceIntent, ClockInfo, Focus, Intent, KeyMode, Modal, Presenter, SpellingIntent, TextEdit};

struct Rig {
    backend: FakeBackend,
    app: Arc<App>,
    ui: Presenter,
    wakes: Arc<AtomicU32>,
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.app.shutdown();
    }
}

fn dictionaries() -> FakeBackend {
    FakeBackend::seeded().with_dictionary("en_US", "hello world the fine day well known").with_dictionary("ru_RU", "привет мир")
}

fn rig_with(backend: FakeBackend) -> Rig {
    let app = App::new(backend.ports());
    let wakes = Arc::new(AtomicU32::new(0));
    let counter = Arc::clone(&wakes);
    let clock = ClockInfo { today: "2026-12-21".into(), zone: 0.into(), now: None };
    let mut ui = Presenter::new(Arc::clone(&app), clock, move || {
        counter.fetch_add(1, Ordering::Relaxed);
    });
    ui.offer_appearance(false);
    ui.offer_spelling();
    ui.start();
    ui.wait_idle();
    let mut rig = Rig { backend, app, ui, wakes };
    rig.act(Intent::OpenChat(ids::BOB));
    rig.act(Intent::Focus(Focus::Composer));
    rig
}

fn rig() -> Rig {
    rig_with(dictionaries())
}

impl Rig {
    fn act(&mut self, intent: Intent) {
        self.ui.handle(intent);
        self.ui.wait_idle();
    }

    fn spell(&mut self, intent: SpellingIntent) {
        self.act(Intent::Spelling(intent));
    }

    /// Letter by letter, as a person does.
    fn type_text(&mut self, text: &str) {
        for ch in text.chars() {
            self.ui.handle(Intent::Edit(TextEdit::Insert(ch.into())));
        }
        self.ui.wait_idle();
    }

    fn text(&self) -> String {
        self.ui.composer().unwrap().text
    }

    fn cursor(&self) -> usize {
        self.ui.composer().unwrap().cursor
    }

    fn marked(&self) -> Vec<String> {
        let text = self.text();
        self.ui.spelling_marks().iter().map(|mark| text[mark.clone()].to_owned()).collect()
    }

    fn menu(&self) -> Menu {
        match self.ui.modals().last() {
            Some(Modal::Menu(menu)) => menu.clone(),
            other => panic!("expected a menu, found {other:?}"),
        }
    }

    /// The word the open menu is about.
    fn asked(&self) -> String {
        self.text()[self.menu().about.expect("a menu about a word")].to_owned()
    }

    fn lines(&self) -> Vec<SheetLine> {
        match self.ui.modals().last() {
            Some(Modal::Sheet(sheet)) => sheet.lines.clone(),
            other => panic!("expected a sheet, found {other:?}"),
        }
    }

    fn pick(&mut self, label: &str) {
        let index = match self.ui.modals().last() {
            Some(Modal::Menu(menu)) => menu.items.iter().position(|item| item.label == label),
            Some(Modal::Sheet(sheet)) => sheet.lines.iter().position(|line| match line {
                SheetLine::Action { label: l, .. } | SheetLine::Toggle { label: l, .. } => l == label,
                _ => false,
            }),
            _ => None,
        };
        self.act(Intent::Pick(index.unwrap_or_else(|| panic!("no {label} in {:?}", self.ui.modals().last()))));
    }

    fn vim(&mut self) {
        self.act(Intent::Appearance(AppearanceIntent::SetKeyMode(KeyMode::Vim)));
    }

    fn keys(&mut self, keys: &str) {
        for ch in keys.chars() {
            assert!(self.ui.press(KeyPress::char(ch)), "{ch} was not used");
        }
        self.ui.wait_idle();
    }

    fn notice(&self) -> String {
        self.ui.status().notice.unwrap_or_default()
    }
}

#[test]
fn a_word_is_marked_when_it_is_finished_not_while_it_is_typed() {
    let mut rig = rig();
    rig.type_text("hello wrold");
    assert!(rig.marked().is_empty(), "it may still become a word");
    assert!(!rig.backend.looked_up_words().iter().any(|word| word.starts_with('w')), "its beginnings are not even looked up");
    rig.type_text(" ");
    assert_eq!(rig.marked(), ["wrold"]);
    rig.act(Intent::Edit(TextEdit::Backspace));
    assert!(rig.marked().is_empty(), "back at its end: being typed again");
    rig.act(Intent::Edit(TextEdit::Left));
    assert_eq!(rig.marked(), ["wrold"], "the caret went elsewhere");
}

#[test]
fn leaving_the_text_field_finishes_the_word() {
    let mut rig = rig();
    rig.type_text("wrold");
    rig.act(Intent::Focus(Focus::Conversation));
    assert_eq!(rig.marked(), ["wrold"]);
}

#[test]
fn languages_mix_in_one_sentence() {
    let mut rig = rig();
    rig.type_text("hello привет wrold миир λόγος ");
    assert_eq!(rig.marked(), ["wrold", "миир"]);
}

#[test]
fn marks_follow_the_text_when_it_changes_before_them() {
    let mut rig = rig();
    rig.type_text("hello wrold day ");
    rig.act(Intent::Edit(TextEdit::Replace { start: 0, end: 5, text: "the fine".into() }));
    assert_eq!(rig.marked(), ["wrold"]);
    rig.act(Intent::Edit(TextEdit::Replace { start: 9, end: 14, text: "world".into() }));
    rig.act(Intent::Edit(TextEdit::End));
    assert!(rig.marked().is_empty());
}

#[test]
fn a_known_word_is_looked_up_once() {
    let mut rig = rig();
    rig.type_text("wrold wrold hello hello wrold ");
    assert_eq!(rig.marked().len(), 3);
    assert_eq!(rig.backend.looked_up_words().iter().filter(|word| *word == "wrold").count(), 1);
}

#[test]
fn correct_words_wake_nobody() {
    let mut rig = rig();
    rig.type_text("hello ");
    // Opening the chat can still send a late event on a busy machine, and that wake is not
    // about spelling: wait until nothing has woken the window for a while.
    let mut before = rig.wakes.load(Ordering::Relaxed);
    loop {
        std::thread::sleep(Duration::from_millis(40));
        let now = rig.wakes.load(Ordering::Relaxed);
        if now == before {
            break;
        }
        before = now;
    }
    for ch in "world the fine day ".chars() {
        rig.ui.handle(Intent::Edit(TextEdit::Insert(ch.into())));
    }
    // Long enough for the answers, without `wait_idle`, which wakes.
    std::thread::sleep(Duration::from_millis(60));
    assert_eq!(rig.wakes.load(Ordering::Relaxed), before);
}

#[test]
fn a_correction_keeps_the_caret_with_its_text() {
    let mut rig = rig();
    rig.type_text("hello wrold day ");
    rig.spell(SpellingIntent::SuggestAt(8));
    assert_eq!(rig.menu().items[0].label, "world");
    assert_eq!(rig.menu().about, Some(6..11));
    rig.pick("world");
    assert_eq!((rig.text().as_str(), rig.cursor()), ("hello world day ", 16));
    assert!(rig.marked().is_empty() && rig.ui.modals().is_empty());
    let edit = TextEdit::Replace { start: 6, end: 11, text: "world".into() };
    assert_eq!(rig.ui.take_corrections(), [edit]);
    assert!(rig.ui.take_corrections().is_empty());
}

#[test]
fn a_place_without_a_mark_opens_nothing() {
    let mut rig = rig();
    rig.type_text("hello wrold ");
    rig.spell(SpellingIntent::SuggestAt(2));
    assert!(rig.ui.modals().is_empty());
}

#[test]
fn the_same_key_walks_through_the_marks() {
    let mut rig = rig();
    rig.type_text("wrold hello dya ");
    rig.spell(SpellingIntent::SuggestNext);
    assert_eq!(rig.asked(), "wrold", "round from the end to the first");
    rig.act(Intent::Back);
    rig.spell(SpellingIntent::SuggestNext);
    assert_eq!(rig.asked(), "dya", "its menu was closed: on to the next");
    rig.act(Intent::Back);
    rig.spell(SpellingIntent::SuggestPrevious);
    assert_eq!(rig.asked(), "wrold");
}

#[test]
fn a_key_finishes_the_word_being_typed() {
    let mut rig = rig();
    rig.type_text("hello wrold");
    rig.spell(SpellingIntent::SuggestNext);
    assert_eq!(rig.asked(), "wrold");
    rig.pick("world");
    assert_eq!((rig.text().as_str(), rig.cursor()), ("hello world", 11));
    rig.spell(SpellingIntent::SuggestNext);
    assert_eq!(rig.notice(), "No misspelled words in the message being written.");
}

#[test]
fn adding_and_ignoring_clear_every_mark_of_the_word() {
    let mut rig = rig();
    rig.type_text("natali and Natali or bzz ");
    assert_eq!(rig.marked(), ["natali", "and", "Natali", "or", "bzz"]);
    rig.spell(SpellingIntent::SuggestAt(1));
    rig.pick("Add to dictionary");
    assert_eq!(rig.marked(), ["and", "or", "bzz"], "also with a capital");
    assert_eq!(rig.backend.own_words(), ["natali"]);
    rig.spell(SpellingIntent::SuggestAt(rig.text().len() - 2));
    rig.pick("Ignore");
    assert_eq!(rig.marked(), ["and", "or"]);
    assert_eq!(rig.backend.own_words(), ["natali"], "ignored words are not kept");
}

#[test]
fn slash_commands_are_not_checked_but_messages_like_them_are() {
    let mut rig = rig();
    rig.type_text("/find wrold ");
    assert!(rig.marked().is_empty() && rig.backend.opened_dictionaries().is_empty());
    rig.act(Intent::Edit(TextEdit::Clear));
    rig.type_text("// wrold ");
    assert_eq!(rig.marked(), ["wrold"]);
}

#[test]
fn drafts_come_back_with_their_marks() {
    let mut rig = rig();
    rig.type_text("hello wrold");
    rig.act(Intent::OpenChat(ids::CAROL));
    assert!(rig.marked().is_empty() && rig.text().is_empty());
    rig.act(Intent::OpenChat(ids::BOB));
    assert_eq!(rig.marked(), ["wrold"], "nobody is typing it");
}

#[test]
fn sending_clears_the_marks() {
    let mut rig = rig();
    rig.type_text("wrold ");
    rig.act(Intent::Activate);
    assert!(rig.text().is_empty() && rig.ui.spelling_marks().is_empty());
}

#[test]
fn a_very_long_text_is_left_alone() {
    let mut rig = rig();
    rig.act(Intent::Paste("wrold ".repeat(200)));
    assert_eq!(rig.marked().len(), 200);
    rig.act(Intent::Edit(TextEdit::Clear));
    rig.act(Intent::Paste("wrold ".repeat(20_000)));
    assert!(rig.marked().is_empty());
}

// ------------------------------------------------------------- waiting

#[test]
fn the_user_interface_never_waits_for_a_slow_dictionary() {
    let slow = Duration::from_millis(400);
    let mut rig = rig_with(dictionaries().with_slow_word("en_US", "bomba", slow));
    let start = Instant::now();
    for ch in "bomba wrold ".chars() {
        rig.ui.handle(Intent::Edit(TextEdit::Insert(ch.into())));
        rig.ui.sync();
    }
    rig.ui.handle(Intent::Spelling(SpellingIntent::SuggestAt(2)));
    assert!(start.elapsed() < slow / 2, "typing took {:?}", start.elapsed());
    // The text changes before the answer: marks are only where the words
    // still are.
    rig.ui.handle(Intent::Edit(TextEdit::Replace { start: 0, end: 6, text: String::new() }));
    rig.ui.handle(Intent::Edit(TextEdit::End));
    rig.ui.wait_idle();
    assert_eq!(rig.text(), "wrold ");
    assert_eq!(rig.marked(), ["wrold"]);
}

#[test]
fn suggestions_for_a_text_that_changed_are_dropped() {
    let mut rig = rig_with(dictionaries());
    rig.type_text("wrold ");
    rig.ui.handle(Intent::Spelling(SpellingIntent::SuggestAt(2)));
    rig.ui.handle(Intent::Edit(TextEdit::Insert("x".into())));
    rig.ui.wait_idle();
    assert!(rig.ui.modals().is_empty());
}

// ----------------------------------------------------------------- vim

#[test]
fn normal_works_on_the_message_being_written() {
    let mut rig = rig();
    rig.vim();
    rig.type_text("wrold hello dya");
    assert!(rig.ui.press(KeyPress::key(Key::Escape)));
    rig.ui.wait_idle();
    rig.keys("]s");
    assert_eq!((rig.ui.current_mark(), rig.cursor()), (Some(0..5), 5), "round to the first");
    rig.keys("]s");
    assert_eq!(rig.ui.current_mark(), Some(12..15));
    rig.keys("[s");
    assert_eq!(rig.ui.current_mark(), Some(0..5));
    assert_eq!(rig.ui.focus(), Focus::Conversation, "still in NORMAL");
    rig.keys("z=");
    rig.pick("world");
    assert_eq!(rig.text(), "world hello dya");
    assert_eq!(rig.ui.focus(), Focus::Conversation);
}

#[test]
fn a_suggestion_can_be_picked_by_number_in_one_go() {
    let mut rig = rig();
    rig.vim();
    rig.type_text("wrold ");
    rig.ui.press(KeyPress::key(Key::Escape));
    rig.keys("z=1");
    assert_eq!(rig.text(), "world ");
    assert!(rig.ui.modals().is_empty());
}

#[test]
fn zg_shows_a_word_before_it_adds_it() {
    let mut rig = rig();
    rig.vim();
    rig.type_text("wrold hello ");
    rig.ui.press(KeyPress::key(Key::Escape));
    rig.keys("zg");
    assert!(rig.backend.own_words().is_empty(), "the caret was not at it");
    assert!(rig.notice().contains("wrold"));
    rig.keys("zg");
    assert_eq!(rig.backend.own_words(), ["wrold"]);
    assert!(rig.marked().is_empty());
    rig.keys("zq");
    assert_eq!(rig.ui.status_line().pending, "", "an unknown pair does nothing");
}

// ------------------------------------------------------------- settings

#[test]
fn switched_off_nothing_is_loaded_or_marked() {
    let mut rig = rig();
    rig.type_text("wrold ");
    rig.act(Intent::ShowSettings);
    rig.pick("Spelling…");
    rig.pick("Check spelling while writing");
    rig.act(Intent::Back);
    rig.act(Intent::Back);
    assert!(rig.marked().is_empty());
    rig.spell(SpellingIntent::SuggestNext);
    assert!(rig.notice().contains("off"));

    let backend = dictionaries();
    backend.ports().preferences.set("gui.spelling", "off").unwrap();
    let mut rig = rig_with(backend);
    rig.type_text("wrold ");
    assert!(rig.marked().is_empty() && rig.backend.opened_dictionaries().is_empty());
}

#[test]
fn a_language_is_switched_in_the_settings_and_remembered() {
    let backend = dictionaries();
    let mut first = rig_with(backend.clone());
    first.type_text("wrold миир ");
    first.act(Intent::Spelling(SpellingIntent::ShowPage));
    assert!(first.lines().iter().any(|line| matches!(line, SheetLine::Toggle { label, on: true, .. } if label == "Russian (RU)")));
    first.pick("Russian (RU)");
    assert_eq!(first.marked(), ["wrold"]);
    assert!(first.lines().iter().any(|line| matches!(line, SheetLine::Toggle { label, on: false, .. } if label == "Russian (RU)")));
    drop(first);
    let mut again = rig_with(backend);
    again.type_text("wrold миир ");
    assert_eq!(again.marked(), ["wrold"]);
}

#[test]
fn a_front_end_that_offers_nothing_has_nothing() {
    let backend = dictionaries();
    let app = App::new(backend.ports());
    let clock = ClockInfo { today: "2026-12-21".into(), zone: 0.into(), now: None };
    let mut ui = Presenter::new(Arc::clone(&app), clock, || {});
    ui.start();
    ui.wait_idle();
    ui.handle(Intent::OpenChat(ids::BOB));
    ui.wait_idle();
    ui.handle(Intent::Focus(Focus::Composer));
    ui.handle(Intent::Edit(TextEdit::Insert("wrold ".into())));
    ui.handle(Intent::Spelling(SpellingIntent::SuggestNext));
    ui.wait_idle();
    assert!(ui.spelling_marks().is_empty() && backend.opened_dictionaries().is_empty());
    assert_eq!(ui.appearance(), Appearance::default());
    app.shutdown();
}
