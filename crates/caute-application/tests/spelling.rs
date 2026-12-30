//! The spelling desk over in-memory dictionaries: languages, own words, and
//! what happens when a dictionary does not answer.

use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

use caute_application::spelling::{Answer, Judged, LanguageChoices, Limits, Overview, SpellingDesk};
use caute_application::testing::FakeBackend;
use caute_application::App;

struct Rig {
    app: Arc<App>,
    desk: SpellingDesk,
    answers: Receiver<Answer>,
}

const QUICK: Limits = Limits { load: Duration::from_secs(5), check: Duration::from_millis(150), suggest: Duration::from_millis(150) };

fn rig(backend: &FakeBackend) -> Rig {
    let app = App::new(backend.ports());
    let (send, answers) = channel();
    let desk = app.spelling_within(QUICK, move |answer| {
        let _ = send.send(answer);
    });
    Rig { app, desk, answers }
}

impl Rig {
    fn answer(&self) -> Answer {
        self.answers.recv_timeout(Duration::from_secs(10)).expect("an answer")
    }

    /// The misspelled pieces of these words.
    fn wrong(&mut self, words: &str) -> Vec<String> {
        self.desk.check(7, words.split_whitespace().map(str::to_owned).collect());
        match self.answer() {
            Answer::Checked { epoch: 7, words } => {
                words.iter().flat_map(|Judged { word, wrong }| wrong.iter().map(|range| word[range.clone()].to_owned())).collect()
            }
            other => panic!("{other:?}"),
        }
    }

    fn suggestions(&mut self, word: &str) -> Vec<String> {
        self.desk.suggest(3, word.to_owned());
        match self.answer() {
            Answer::Suggested { ticket: 3, words } => words,
            other => panic!("{other:?}"),
        }
    }

    fn overview(&mut self) -> Overview {
        self.desk.overview();
        match self.answer() {
            Answer::Overview(overview) => overview,
            other => panic!("{other:?}"),
        }
    }
}

fn two_languages() -> FakeBackend {
    FakeBackend::seeded().with_dictionary("en_US", "hello world well known web it's").with_dictionary("ru_RU", "привет мир сайт по-русски")
}

#[test]
fn nothing_is_loaded_before_the_first_question() {
    let backend = two_languages();
    let mut rig = rig(&backend);
    rig.desk.choose(LanguageChoices::parse("-ru_RU"));
    rig.desk.wait_idle();
    assert!(!rig.desk.is_started() && backend.opened_dictionaries().is_empty());
    rig.desk.check(1, Vec::new());
    assert_eq!(rig.answer(), Answer::Checked { epoch: 1, words: Vec::new() });
    assert_eq!(backend.opened_dictionaries(), ["en_US"], "an empty question gets the dictionaries ready");
}

#[test]
fn a_word_is_right_in_any_language_of_its_alphabet() {
    let mut rig = rig(&two_languages().with_dictionary("it_IT", "ciao mondo"));
    assert_eq!(rig.wrong("hello ciao wrold привет миир"), ["wrold", "миир"]);
    assert!(rig.wrong("λόγος").is_empty(), "no dictionary for this alphabet");
    assert_eq!(rig.wrong("it\u{2019}s itt\u{2019}s"), ["itt\u{2019}s"], "a printed apostrophe is one too");
}

#[test]
fn hyphenated_words_are_right_whole_or_by_their_parts() {
    let mut rig = rig(&two_languages());
    assert!(rig.wrong("well-known по-русски web-сайт a-b").is_empty());
    assert_eq!(rig.wrong("well-knwon wbe-сайт"), ["knwon", "wbe"], "only the wrong part is marked");
}

#[test]
fn own_and_ignored_words_are_right_also_at_the_start_of_a_sentence() {
    let backend = two_languages();
    backend.ports().personal_words.add("simplexer").unwrap();
    let mut rig = rig(&backend);
    assert_eq!(rig.wrong("simplexer Simplexer natali Natali"), ["natali", "Natali"]);
    rig.desk.accept("Natali".to_owned(), false);
    assert_eq!(rig.wrong("natali Natali"), ["natali"], "a name keeps its capital");
    assert_eq!(rig.overview().own_words, 1);
    rig.desk.accept("natali".to_owned(), true);
    assert_eq!(rig.overview().own_words, 2);
}

#[test]
fn suggestions_come_from_every_language_of_the_alphabet() {
    let mut rig = rig(&two_languages().with_dictionary("it_IT", "vello bello"));
    assert_eq!(rig.suggestions("hello"), ["vello", "well", "bello"], "in turn, without the word itself");
    assert_eq!(rig.suggestions("jello"), ["hello", "vello", "well", "bello"]);
    assert_eq!(rig.suggestions("itt\u{2019}s"), ["it\u{2019}s"], "the user's apostrophe is kept");
    assert!(rig.suggestions(&"a".repeat(40)).is_empty());
}

#[test]
fn languages_change_while_running_and_only_new_ones_are_loaded() {
    let backend = two_languages();
    let mut rig = rig(&backend);
    assert_eq!(rig.wrong("wrold миир"), ["wrold", "миир"]);
    rig.desk.choose(LanguageChoices::parse("-ru_RU"));
    assert_eq!(rig.wrong("wrold миир"), ["wrold"]);
    rig.desk.choose(LanguageChoices::default());
    assert_eq!(rig.wrong("wrold миир"), ["wrold", "миир"]);
    // The first two load at the same time, in either order.
    let mut opened = backend.opened_dictionaries();
    opened[..2].sort();
    assert_eq!(opened, ["en_US", "ru_RU", "ru_RU"]);
}

#[test]
fn the_overview_says_what_is_there_and_what_is_missing() {
    let backend = two_languages().with_unusable_dictionary("hu_HU", "Its encoding is not known.").with_languages(&["it_IT", "en_US"]);
    let overview = rig(&backend).overview();
    let states: Vec<(&str, bool, bool)> = overview.dictionaries.iter().map(|d| (d.name.as_str(), d.on, d.problem.is_some())).collect();
    assert_eq!(states, [("English (US)", true, false), ("Hungarian (HU)", false, true), ("Russian (RU)", false, false)]);
    assert_eq!(overview.missing, [("Italian".to_owned(), "hunspell-it".to_owned())]);
    assert!(backend.opened_dictionaries().is_empty(), "looking loads nothing");
}

#[test]
fn a_dictionary_that_takes_too_long_is_given_up_and_the_others_go_on() {
    let backend = two_languages().with_dictionary("it_IT", "ciao").with_slow_word("it_IT", "bomba", Duration::from_secs(3));
    let mut rig = rig(&backend);
    let asked = Instant::now();
    rig.desk.check(1, vec!["bomba".to_owned(), "wrold".to_owned(), "миир".to_owned()]);
    assert!(asked.elapsed() < Duration::from_millis(50), "asking never waits");
    let Answer::Checked { words, .. } = rig.answer() else { panic!() };
    assert!(asked.elapsed() < Duration::from_secs(2), "nobody waits for the slow one");
    assert_eq!(words.iter().filter(|judged| !judged.wrong.is_empty()).count(), 3);
    assert_eq!(rig.wrong("hello миир"), ["миир"], "the others still answer");
    let overview = rig.overview();
    let italian = overview.dictionaries.iter().find(|d| d.tag == "it_IT").unwrap();
    assert!(italian.problem.as_deref().unwrap().contains("too long"));
    assert_eq!(backend.opened_dictionaries().iter().filter(|tag| *tag == "it_IT").count(), 1, "not tried again");
}

#[test]
fn a_slow_suggestion_is_given_up_too() {
    let backend = two_languages().with_slow_word("en_US", "wrold", Duration::from_secs(3));
    let mut rig = rig(&backend);
    assert!(rig.suggestions("wrold").is_empty());
    assert!(rig.wrong("wrold").is_empty(), "no dictionary is left for this alphabet");
}

#[test]
fn many_words_are_looked_up_in_one_question() {
    let mut rig = rig(&two_languages());
    let words: Vec<String> = (0..500).map(|n| format!("hello{}", "x".repeat(n % 20))).collect();
    let expected = words.iter().filter(|word| *word != "hello").count();
    assert_eq!(rig.wrong(&words.join(" ")).len(), expected);
}

#[test]
fn only_single_words_can_be_added() {
    let backend = two_languages();
    let app = App::new(backend.ports());
    assert!(app.add_word().execute("two words").is_err() && app.add_word().execute("").is_err());
    app.add_word().execute("conatus").unwrap();
    app.add_word().execute("conatus").unwrap();
    assert_eq!(backend.own_words(), ["conatus"]);
    app.shutdown();
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.app.shutdown();
    }
}
