//! Headless tests of spell checking in the window: real key and pointer
//! events through the shell, over in-memory dictionaries. What is marked,
//! offered and corrected, in both styles and both key modes.

use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use caute_application::testing::{ids, FakeBackend};
use caute_application::App;
use caute_domain::ChatRef;
use caute_presentation::modal::Modal;
use caute_presentation::{AppearanceIntent, Context, Intent, KeyMode, Screen, SpellingIntent, UiStyle};
use caute_ui::draw::{FixedFonts, Rect, Theme};
use caute_ui::{Key, Mods};

use crate::driver::Headless;
use crate::msg::{self, Msg};
use crate::shell::Options;

type Field = caute_ui::TextInput<Msg>;

const CTRL: Mods = Mods { ctrl: true, ..Mods::NONE };
const STYLES: [UiStyle; 2] = [UiStyle::Normal, UiStyle::Minimal];

struct Rig {
    backend: FakeBackend,
    app: Arc<App>,
    h: Headless,
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.app.shutdown();
    }
}

fn dictionaries() -> FakeBackend {
    FakeBackend::seeded().with_dictionary("en_US", "hello world the fine day").with_dictionary("ru_RU", "привет мир")
}

fn rig_with(backend: FakeBackend, style: UiStyle, keys: KeyMode) -> Rig {
    let app = App::new(backend.ports());
    let options = Options { divider: 320.0, style: Some(style), keys: Some(keys), ..Options::default() };
    let h = Headless::new(Arc::clone(&app), options, (1000, 700), Theme::light(), Rc::new(FixedFonts));
    let mut rig = Rig { backend, app, h };
    rig.until(|h| h.shell.presenter().screen() == Screen::Main);
    rig.open(ids::BOB);
    if rig.context() != Context::Composer {
        rig.key(Key::Char('i'));
    }
    assert_eq!(rig.context(), Context::Composer);
    rig
}

fn rig(style: UiStyle, keys: KeyMode) -> Rig {
    rig_with(dictionaries(), style, keys)
}

/// The same test in every style and key mode.
fn everywhere(test: impl Fn(&mut Rig)) {
    for style in STYLES {
        for keys in [KeyMode::Standard, KeyMode::Vim] {
            test(&mut rig(style, keys));
        }
    }
}

impl Rig {
    fn until(&mut self, what: impl Fn(&Headless) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            self.h.idle();
            if what(&self.h) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out; context {:?}", self.context());
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn act(&mut self, intent: Intent) {
        self.h.shell.message(Msg::Do(intent), &mut self.h.harness.ui);
        self.h.idle();
    }

    fn open(&mut self, chat: ChatRef) {
        self.act(Intent::OpenChat(chat));
        self.until(|h| h.shell.presenter().conversation().is_some_and(|view| view.chat == chat && !view.loading));
    }

    fn context(&self) -> Context {
        self.h.shell.presenter().context()
    }

    fn write(&mut self, text: &str) {
        self.h.type_text(text);
        self.h.idle();
    }

    fn key(&mut self, key: Key) {
        self.key_with(key, Mods::NONE);
    }

    fn key_with(&mut self, key: Key, mods: Mods) {
        self.h.key(key, mods);
        self.h.idle();
    }

    fn field<R>(&mut self, look: impl FnOnce(&Field) -> R) -> R {
        self.h.harness.ui.layout_now();
        self.h.harness.ui.read::<Field, _>(msg::COMPOSER, look).expect("the composer")
    }

    /// The text of the field, which the presenter must agree with.
    fn text(&mut self) -> String {
        let text = self.field(|field| field.text().to_owned());
        assert_eq!(self.h.shell.presenter().composer().unwrap().text, text);
        text
    }

    fn caret(&mut self) -> usize {
        let caret = self.field(|field| field.buffer().cursor());
        assert_eq!(self.h.shell.presenter().composer().unwrap().cursor, caret);
        caret
    }

    /// What the field shows as marked.
    fn marked(&mut self) -> Vec<String> {
        self.field(|field| field.marks().iter().map(|mark| field.text()[mark.clone()].to_owned()).collect())
    }

    fn word_rect(&mut self, word: &str) -> Rect {
        let place = self.h.harness.ui.locate::<Field, _>(msg::COMPOSER, |field, cx| {
            let at = field.text().find(word).expect("the word is there");
            field.range_rect(cx, at..at + word.len())
        });
        place.flatten().expect("it is on screen")
    }

    /// The open menu touches the word, from above or below.
    fn menu_is_at(&mut self, word: &str) {
        let word = self.word_rect(word);
        let menu = self.h.harness.ui.top_layer_rect().expect("a menu");
        assert!(menu.bottom() == word.y || menu.y == word.bottom(), "{menu:?} {word:?}");
    }

    fn right_click(&mut self, word: &str) {
        let at = self.word_rect(word).center();
        self.h.right_click(at.x, at.y);
        self.h.idle();
    }

    fn labels(&self) -> Vec<String> {
        match self.h.shell.presenter().modals().last() {
            Some(Modal::Menu(menu)) => menu.items.iter().map(|item| item.label.clone()).collect(),
            _ => Vec::new(),
        }
    }

    /// Clicks an entry of the menu on screen.
    fn pick(&mut self, label: &str) {
        let index = self.labels().iter().position(|item| item == label).unwrap_or_else(|| panic!("no {label} in {:?}", self.labels()));
        let depth = self.h.shell.presenter().modals().len() - 1;
        self.h.shell.message(Msg::Choose { depth, index }, &mut self.h.harness.ui);
        self.h.idle();
    }
}

#[test]
fn a_word_is_marked_after_the_space() {
    everywhere(|rig| {
        rig.write("hello wrold");
        assert!(rig.marked().is_empty());
        rig.write(" ");
        assert_eq!(rig.marked(), ["wrold"]);
    });
}

#[test]
fn an_arrow_key_or_a_click_elsewhere_finishes_the_word() {
    everywhere(|rig| {
        rig.write("hello wrold");
        rig.key(Key::Home);
        assert_eq!(rig.marked(), ["wrold"], "at once, not at the next key");
        rig.key(Key::End);
        rig.write("x");
        assert!(rig.marked().is_empty());
        let at = rig.word_rect("hello").center();
        rig.h.click(at.x, at.y);
        rig.h.idle();
        assert_eq!(rig.marked(), ["wroldx"]);
    });
}

#[test]
fn a_suggestion_is_picked_with_the_mouse_and_can_be_undone() {
    everywhere(|rig| {
        rig.write("hello wrold day ");
        rig.right_click("wrold");
        assert_eq!(rig.labels(), ["world", "Add to dictionary", "Ignore"]);
        assert!(rig.h.shell.presenter().current_mark().is_some());
        rig.menu_is_at("wrold");
        rig.pick("world");
        assert_eq!((rig.text().as_str(), rig.marked().len()), ("hello world day ", 0));
        assert_eq!(rig.caret(), 16, "a click on a word does not take the caret there");
        rig.key_with(Key::Char('z'), CTRL);
        assert_eq!((rig.text().as_str(), rig.marked().as_slice()), ("hello wrold day ", &["wrold".to_owned()][..]));
        rig.key_with(Key::Char('z'), CTRL);
        assert_ne!(rig.text(), "hello wrold day ", "the steps before it are still there");
    });
}

#[test]
fn a_right_click_beside_a_mark_is_about_the_message() {
    everywhere(|rig| {
        rig.write("hello wrold ");
        rig.right_click("hello");
        assert_eq!(rig.labels()[0], "Run a script…");
    });
}

#[test]
fn f7_opens_the_suggestions_and_enter_takes_the_first() {
    everywhere(|rig| {
        rig.write("wrold hello ");
        rig.key(Key::F(7));
        assert_eq!(rig.labels()[0], "world");
        rig.key(Key::Enter);
        assert_eq!((rig.text().as_str(), rig.caret()), ("world hello ", 5));
        rig.write("s");
        assert_eq!(rig.text(), "worlds hello ", "writing goes on after the word");
        rig.key(Key::F(7));
        assert!(!rig.labels().is_empty(), "the word at the caret counts as finished now");
        rig.key(Key::Escape);
        assert!(rig.labels().is_empty());
        assert_eq!(rig.context(), Context::Composer);
    });
}

#[test]
fn a_word_added_is_not_marked_again() {
    everywhere(|rig| {
        rig.write("natali wrold natali ");
        assert_eq!(rig.marked().len(), 3);
        rig.right_click("natali");
        rig.pick("Add to dictionary");
        assert_eq!(rig.marked(), ["wrold"]);
        assert_eq!(rig.backend.own_words(), ["natali"]);
        rig.write("Natali ");
        assert_eq!(rig.marked(), ["wrold"]);
    });
}

#[test]
fn mixed_languages_and_things_that_are_no_words() {
    everywhere(|rig| {
        rig.write("hello мир wrold миир https://wrold.org @krol `crago` mp3 NASA ");
        assert_eq!(rig.marked(), ["wrold", "миир"]);
    });
}

#[test]
fn an_edit_in_the_middle_moves_the_marks() {
    everywhere(|rig| {
        rig.write("hello wrold ");
        rig.key(Key::Home);
        rig.write("fine ");
        assert_eq!((rig.text().as_str(), rig.marked().as_slice()), ("fine hello wrold ", &["wrold".to_owned()][..]));
        rig.key(Key::End);
        rig.key(Key::Left);
        rig.key(Key::Backspace);
        rig.key(Key::Home);
        assert_eq!(rig.marked(), ["wrol"]);
    });
}

#[test]
fn a_long_paste_is_checked_whole() {
    everywhere(|rig| {
        rig.h.harness.ui.clipboard().set_text(&"hello wrold миир ".repeat(300));
        rig.key_with(Key::Char('v'), CTRL);
        assert_eq!(rig.marked().len(), 600);
        assert!(rig.backend.looked_up_words().len() <= 6, "each word once a language");
        rig.h.harness.render();
    });
}

#[test]
fn a_draft_and_another_style_keep_the_marks() {
    let mut rig = rig(UiStyle::Normal, KeyMode::Standard);
    rig.write("hello wrold and");
    rig.open(ids::CAROL);
    assert!(rig.marked().is_empty());
    rig.open(ids::BOB);
    assert_eq!(rig.marked(), ["wrold", "and"]);
    rig.act(Intent::Appearance(AppearanceIntent::SetStyle(UiStyle::Minimal)));
    assert_eq!(rig.marked(), ["wrold", "and"]);
}

#[test]
fn languages_and_the_whole_are_switched_while_writing() {
    let mut rig = rig(UiStyle::Minimal, KeyMode::Standard);
    rig.write("wrold миир ");
    rig.act(Intent::Spelling(SpellingIntent::SetLanguage { tag: "ru_RU".into(), on: false }));
    assert_eq!(rig.marked(), ["wrold"]);
    rig.act(Intent::Spelling(SpellingIntent::SetOn(false)));
    assert!(rig.marked().is_empty());
    rig.act(Intent::Spelling(SpellingIntent::SetOn(true)));
    assert_eq!(rig.marked(), ["wrold"], "the language stays off");
}

#[test]
fn vim_corrects_the_draft_from_normal() {
    for style in STYLES {
        let mut rig = rig(style, KeyMode::Vim);
        rig.write("wrold hello miir");
        rig.key(Key::Escape);
        assert_eq!(rig.context(), Context::Conversation);
        assert_eq!(rig.marked(), ["wrold", "miir"], "the last word is finished");
        for ch in [']', 's'] {
            rig.h.type_text(&ch.to_string());
        }
        rig.h.idle();
        assert_eq!((rig.caret(), rig.context()), (5, Context::Conversation));
        rig.h.type_text("z=");
        rig.h.idle();
        assert_eq!(rig.labels()[0], "world");
        rig.key(Key::Char('1'));
        assert_eq!((rig.text().as_str(), rig.context()), ("world hello miir", Context::Conversation));
        // `i` goes on writing where the word was, and undo still knows it.
        rig.key(Key::Char('i'));
        assert_eq!((rig.context(), rig.caret()), (Context::Composer, 5));
        rig.key_with(Key::Char('z'), CTRL);
        assert_eq!(rig.text(), "wrold hello miir");
    }
}

#[test]
fn the_window_never_waits_for_a_slow_dictionary() {
    let slow = Duration::from_millis(1500);
    let mut rig = rig_with(dictionaries().with_slow_word("en_US", "bomba", slow), UiStyle::Normal, KeyMode::Standard);
    let start = Instant::now();
    rig.h.type_text("bomba wrold ");
    rig.h.key(Key::F(7), Mods::NONE);
    rig.h.type_text("hello ");
    rig.h.harness.paint_damage();
    assert!(start.elapsed() < slow / 2, "{:?}", start.elapsed());
    assert_eq!(rig.text(), "bomba wrold hello ");
    assert!(rig.marked().is_empty());
    rig.h.idle();
    assert_eq!(rig.marked(), ["bomba", "wrold"]);
    assert!(rig.labels().is_empty(), "the menu was called off by typing on");
}

#[test]
fn the_menu_opens_at_the_word_of_a_text_not_painted_yet() {
    for style in STYLES {
        let mut rig = rig(style, KeyMode::Standard);
        rig.act(Intent::Paste("hello wrold ".to_owned() + &"hello day ".repeat(20)));
        rig.act(Intent::Spelling(SpellingIntent::SuggestNext));
        rig.menu_is_at("wrold");
    }
}

#[test]
fn nothing_is_loaded_before_something_is_written() {
    let mut rig = rig(UiStyle::Normal, KeyMode::Standard);
    rig.h.harness.render();
    assert!(rig.backend.opened_dictionaries().is_empty());
    rig.write("h");
    assert_eq!(rig.backend.opened_dictionaries().len(), 2);
}
