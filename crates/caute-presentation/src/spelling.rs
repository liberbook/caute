//! Spell checking of the message being written, as a view model: which
//! parts of the text are marked, which mark is being dealt with, and the
//! wording of the menu and the settings page.
//!
//! [`SpellingVm`] is told the text after every change and keeps the marks
//! in step. It asks the application's desk only about words it does not
//! know yet, and never waits: answers come later through the presenter's
//! inbox. Marks are always worked out from the text as it is now and the
//! words known so far, so an answer that comes late can add a mark where
//! its word still stands, but never one in the wrong place.
//!
//! The word being typed is left alone until it is finished: the caret went
//! past it or elsewhere, or the keys went to another pane.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use caute_application::spelling::{words, Answer, Judged, LanguageChoices, Overview, SpellingDesk};

use crate::intent::{Intent, SpellingIntent};
use crate::modal::{Menu, MenuItem, SheetLine};
use crate::text::TextEdit;

/// "on" (the default) or "off".
pub const PREF_SPELLING: &str = "gui.spelling";
/// The languages switched on or off by hand ([`LanguageChoices`]).
pub const PREF_SPELLING_LANGUAGES: &str = "gui.spelling_languages";

/// Longer texts are not checked. The core sends no message anywhere near
/// this long; it only bounds the work after a mistaken paste.
const LONGEST_TEXT: usize = 64 * 1024;
/// Words remembered between changes of the text.
const REMEMBERED: usize = 4096;

/// What is known of a word.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Verdict {
    /// The question it answers; an older one is asked again, and holds
    /// until the new answer is there, so marks do not flicker.
    epoch: u64,
    /// The misspelled parts, within the word.
    wrong: Vec<Range<usize>>,
}

/// Suggestions asked for and not here yet.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Request {
    ticket: u64,
    mark: Range<usize>,
}

/// What came of the suggestions asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Suggested {
    Open(Menu),
    /// The choice was made before the menu was there.
    Chosen(Intent),
}

/// The marks of the text being written, and what is known of its words.
#[derive(Debug)]
pub struct SpellingVm {
    desk: SpellingDesk,
    text: String,
    cursor: usize,
    /// The words of `text`.
    words: Vec<Range<usize>>,
    verdicts: HashMap<String, Verdict>,
    pending: HashSet<String>,
    epoch: u64,
    marks: Vec<Range<usize>>,
    /// The caret stands where it was left by typing.
    typing: bool,
    /// The mark being dealt with (its menu is open, or it was stepped to).
    current: Option<Range<usize>>,
    request: Option<Request>,
    tickets: u64,
    /// Asked for while words were still being looked up; done after.
    deferred: Option<SpellingIntent>,
    /// The number typed before the menu was there (`z=1` in one go).
    picked: Option<usize>,
    /// Shared with the desk's side: an answer is waited for, even one that
    /// finds nothing wrong (marks may go away, or a key waits for it).
    awaited: Arc<AtomicBool>,
    /// Something was asked since the last [`SpellingVm::wait_idle`].
    asked: bool,
}

/// Whether an edit is one of typing: letters added at the caret or taken
/// away. Text with spaces in it is pasted, and its last word finished.
pub(crate) fn is_typing(edit: &TextEdit) -> bool {
    match edit {
        TextEdit::Insert(text) | TextEdit::Replace { text, .. } => !text.contains(char::is_whitespace),
        TextEdit::Backspace | TextEdit::Delete | TextEdit::DeleteWordBack => true,
        _ => false,
    }
}

impl SpellingVm {
    pub(crate) fn new(mut desk: SpellingDesk, choices: LanguageChoices, awaited: Arc<AtomicBool>) -> Self {
        desk.choose(choices);
        Self {
            desk,
            text: String::new(),
            cursor: 0,
            words: Vec::new(),
            verdicts: HashMap::new(),
            pending: HashSet::new(),
            epoch: 0,
            marks: Vec::new(),
            typing: false,
            current: None,
            request: None,
            tickets: 0,
            deferred: None,
            picked: None,
            awaited,
            asked: false,
        }
    }

    /// The misspelled parts of the text, in order: byte ranges.
    pub fn marks(&self) -> &[Range<usize>] {
        &self.marks
    }

    /// The mark being dealt with.
    pub fn current(&self) -> Option<&Range<usize>> {
        self.current.as_ref()
    }

    /// Takes in the text and caret as they are now. `typed`: the change
    /// came from typing, so the word at the caret may go on. `writing`: the
    /// text field has the keys. `None` as text: nothing here is prose.
    pub(crate) fn update(&mut self, text: Option<&str>, cursor: usize, typed: bool, writing: bool) {
        let text = text.filter(|text| text.len() <= LONGEST_TEXT).unwrap_or_default();
        let changed = self.text != text;
        let moved = self.cursor != cursor;
        let typing = writing && if changed { typed } else { self.typing && !moved };
        if !changed && !moved && typing == self.typing {
            return;
        }
        self.typing = typing;
        self.cursor = cursor;
        if changed {
            text.clone_into(&mut self.text);
            self.words = words::words(text);
            self.cancel_request();
        }
        if self.current.as_ref().is_some_and(|mark| changed || (moved && !(mark.start..=mark.end).contains(&cursor))) {
            self.current = None;
        }
        self.look();
    }

    /// Marks what is known to be wrong and asks about what is not known.
    /// True when the marks changed.
    fn look(&mut self) -> bool {
        let mut marks = Vec::new();
        let mut unknown = Vec::new();
        for range in &self.words {
            if self.typing && range.start < self.cursor && self.cursor <= range.end {
                continue;
            }
            let word = &self.text[range.clone()];
            let verdict = self.verdicts.get(word);
            if let Some(verdict) = verdict {
                marks.extend(verdict.wrong.iter().map(|part| range.start + part.start..range.start + part.end));
            }
            if verdict.is_none_or(|verdict| verdict.epoch != self.epoch) && !self.pending.contains(word) {
                self.pending.insert(word.to_owned());
                unknown.push(word.to_owned());
            }
        }
        // The first letter typed gets the dictionaries ready, so the first
        // finished word does not wait for them.
        if !unknown.is_empty() || (!self.desk.is_started() && !self.text.is_empty()) {
            self.asked = true;
            self.desk.check(self.epoch, unknown);
        }
        let changed = marks != self.marks;
        self.marks = marks;
        if self.current.as_ref().is_some_and(|mark| !self.marks.contains(mark)) {
            self.current = None;
        }
        changed
    }

    /// Words were looked up. True when the marks changed.
    pub(crate) fn checked(&mut self, epoch: u64, judged: Vec<Judged>) -> bool {
        if epoch != self.epoch {
            return false;
        }
        for Judged { word, wrong } in judged {
            self.pending.remove(&word);
            self.verdicts.insert(word, Verdict { epoch, wrong });
        }
        if self.verdicts.len() > REMEMBERED {
            let here: HashSet<&str> = self.words.iter().map(|range| &self.text[range.clone()]).collect();
            self.verdicts.retain(|word, _| here.contains(word.as_str()));
        }
        if self.pending.is_empty() {
            self.awaited.store(false, Ordering::Release);
        }
        self.look()
    }

    /// What was known may have changed: every word is asked about again.
    fn ask_again(&mut self) {
        self.epoch += 1;
        self.pending.clear();
        self.awaited.store(true, Ordering::Release);
        self.look();
        self.awaited.store(!self.pending.is_empty(), Ordering::Release);
    }

    /// A key asked about the marks: the word at the caret counts as
    /// finished, and if words are still being looked up, `intent` is kept
    /// for when they are known (true).
    pub(crate) fn defer(&mut self, intent: &SpellingIntent) -> bool {
        self.awaited.store(true, Ordering::Release);
        self.typing = false;
        self.look();
        let waits = self.words.iter().any(|range| self.pending.contains(&self.text[range.clone()]));
        self.awaited.store(waits, Ordering::Release);
        self.deferred = waits.then(|| intent.clone());
        waits
    }

    /// What was kept, once every word is known.
    pub(crate) fn take_deferred(&mut self) -> Option<SpellingIntent> {
        self.deferred.take_if(|_| self.pending.is_empty())
    }

    pub(crate) fn choose(&mut self, choices: LanguageChoices) {
        self.desk.choose(choices);
        self.overview();
        self.ask_again();
    }

    /// The word is right from now on.
    pub(crate) fn accept(&mut self, word: &str, kept: bool) {
        self.desk.accept(word.to_owned(), kept);
        self.verdicts.insert(word.to_owned(), Verdict { epoch: self.epoch, wrong: Vec::new() });
        self.ask_again();
    }

    pub(crate) fn overview(&mut self) {
        self.asked = true;
        self.desk.overview();
    }

    /// Waits until every question was answered; false when none is open.
    pub(crate) fn wait_idle(&mut self) -> bool {
        self.desk.wait_idle();
        std::mem::take(&mut self.asked)
    }

    // ---- going through the marks

    /// The mark at a place of the text, its end included.
    pub(crate) fn mark_at(&self, at: usize) -> Option<Range<usize>> {
        self.marks.iter().find(|mark| (mark.start..=mark.end).contains(&at)).cloned()
    }

    /// The mark before or after the caret, going round at the ends.
    pub(crate) fn beside(&self, forward: bool) -> Option<Range<usize>> {
        let mark = if forward {
            self.marks.iter().find(|mark| mark.start >= self.cursor).or(self.marks.first())
        } else {
            self.marks.iter().rev().find(|mark| mark.end < self.cursor).or(self.marks.last())
        };
        mark.cloned()
    }

    /// The mark the caret is at, whether or not it was stepped to.
    pub(crate) fn here(&self) -> Option<Range<usize>> {
        self.current.clone().or_else(|| self.mark_at(self.cursor))
    }

    pub(crate) fn set_current(&mut self, mark: Range<usize>) {
        self.current = Some(mark);
    }

    pub(crate) fn word(&self, mark: &Range<usize>) -> &str {
        self.text.get(mark.clone()).unwrap_or_default()
    }

    // ---- suggestions

    pub(crate) fn is_asking(&self) -> bool {
        self.request.is_some() || self.deferred.is_some()
    }

    /// Asks for suggestions; the menu opens when they are here.
    pub(crate) fn suggest(&mut self, mark: Range<usize>) {
        self.tickets += 1;
        self.asked = true;
        self.request = Some(Request { ticket: self.tickets, mark: mark.clone() });
        self.desk.suggest(self.tickets, self.word(&mark).to_owned());
        self.current = Some(mark);
    }

    /// A character typed while suggestions are on their way: a number is
    /// the choice, made early (true); anything else calls them off.
    pub(crate) fn typed_ahead(&mut self, ch: char) -> bool {
        if !self.is_asking() {
            return false;
        }
        match ch.to_digit(10) {
            Some(number @ 1..=5) => {
                self.picked = Some(number as usize - 1);
                true
            }
            _ => {
                self.cancel_request();
                false
            }
        }
    }

    pub(crate) fn cancel_request(&mut self) {
        self.request = None;
        self.deferred = None;
        self.picked = None;
    }

    /// Suggestions arrived. `None` when nobody waits for them any more.
    pub(crate) fn suggested(&mut self, ticket: u64, words: Vec<String>) -> Option<Suggested> {
        let request = self.request.take_if(|request| request.ticket == ticket)?;
        let mut menu = suggestion_menu(self.word(&request.mark), &request.mark, words);
        // Only a suggestion can be chosen unseen.
        let offered = menu.items.iter().filter(|item| matches!(item.intent, Intent::Spelling(SpellingIntent::Replace { .. }))).count();
        match self.picked.take().filter(|index| *index < offered) {
            Some(index) => Some(Suggested::Chosen(menu.items.swap_remove(index).intent)),
            None => Some(Suggested::Open(menu)),
        }
    }
}

/// The menu of a misspelled word. It opens at the word, which is shown on a
/// band meanwhile, so a title only says what the entries do not.
fn suggestion_menu(word: &str, mark: &Range<usize>, suggestions: Vec<String>) -> Menu {
    let title = if suggestions.is_empty() { format!("No suggestions for “{word}”") } else { String::new() };
    // Enter on a menu without suggestions must not add the misspelling.
    let selected = usize::from(suggestions.is_empty());
    let mut items: Vec<MenuItem> = suggestions
        .into_iter()
        .map(|with| {
            let label = with.clone();
            MenuItem::new(label, Intent::Spelling(SpellingIntent::Replace { at: mark.clone(), word: word.to_owned(), with }))
        })
        .collect();
    items.push(MenuItem::new("Add to dictionary", Intent::Spelling(SpellingIntent::Add(word.to_owned()))));
    items.push(MenuItem::new("Ignore", Intent::Spelling(SpellingIntent::Ignore(word.to_owned()))));
    Menu { selected, ..Menu::new(title, items) }.about_draft(mark.clone())
}

/// Where the caret goes when `at` becomes `length` bytes long: it stays
/// with the text it was in, and after the new word when it was in the old.
pub fn caret_after(cursor: usize, at: &Range<usize>, length: usize) -> usize {
    if cursor <= at.start {
        cursor
    } else if cursor >= at.end {
        cursor - at.len() + length
    } else {
        at.start + length
    }
}

/// The settings page. `overview` is `None` while it is being found out.
pub(crate) fn settings_lines(on: bool, overview: Option<&Overview>) -> Vec<SheetLine> {
    let mut lines = vec![SheetLine::Toggle {
        label: "Check spelling while writing".to_owned(),
        on,
        intent: Intent::Spelling(SpellingIntent::SetOn(!on)),
    }];
    if on {
        lines.push(SheetLine::Header("Languages".to_owned()));
        match overview {
            None => lines.push(SheetLine::Text("Loading…".to_owned())),
            Some(overview) => overview_lines(overview, &mut lines),
        }
    }
    lines.push(SheetLine::Header("Privacy".to_owned()));
    lines.push(SheetLine::Text("Words are checked on this computer, with the Hunspell dictionaries of the system. Nothing is sent or downloaded.".to_owned()));
    lines
}

fn overview_lines(overview: &Overview, lines: &mut Vec<SheetLine>) {
    for dictionary in &overview.dictionaries {
        lines.push(match &dictionary.problem {
            Some(problem) => SheetLine::fact(&dictionary.name, problem.clone()),
            None => SheetLine::Toggle {
                label: dictionary.name.clone(),
                on: dictionary.on,
                intent: Intent::Spelling(SpellingIntent::SetLanguage { tag: dictionary.tag.clone(), on: !dictionary.on }),
            },
        });
    }
    for (language, package) in &overview.missing {
        lines.push(SheetLine::Text(format!(
            "There is no dictionary for {language}. Install the package that has it, usually called {package}, and open this page again."
        )));
    }
    if overview.dictionaries.is_empty() && overview.missing.is_empty() {
        lines.push(SheetLine::Text(
            "No dictionaries are installed. Install a package such as hunspell-en_us or hunspell-it, and open this page again.".to_owned(),
        ));
    }
    if overview.own_words > 0 {
        lines.push(SheetLine::fact("Words you added", overview.own_words.to_string()));
    }
}

/// Whether an answer can wait for the next time the program wakes: every
/// word was right.
pub(crate) fn is_quiet(answer: &Answer) -> bool {
    matches!(answer, Answer::Checked { words, .. } if words.iter().all(|judged| judged.wrong.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use caute_application::spelling::DictionaryState;

    #[test]
    fn the_caret_stays_with_its_text() {
        let at = 4..9;
        assert_eq!([0, 4, 6, 9, 12].map(|cursor| caret_after(cursor, &at, 7)), [0, 4, 11, 11, 14]);
        assert_eq!(caret_after(12, &at, 2), 9);
    }

    #[test]
    fn pasted_text_is_not_typing() {
        assert!(is_typing(&TextEdit::Insert("w".into())) && is_typing(&TextEdit::Backspace));
        assert!(!is_typing(&TextEdit::Insert("two words".into())) && !is_typing(&TextEdit::SetCursor(3)));
    }

    #[test]
    fn the_menu_offers_suggestions_first() {
        let menu = suggestion_menu("wrold", &(6..11), vec!["world".into(), "wold".into()]);
        let labels: Vec<&str> = menu.items.iter().map(|item| item.label.as_str()).collect();
        assert_eq!((labels, menu.selected), (vec!["world", "wold", "Add to dictionary", "Ignore"], 0));
        assert_eq!(menu.about, Some(6..11));
        let none = suggestion_menu("qqq", &(0..3), Vec::new());
        assert_eq!((none.title.as_str(), none.items[none.selected].label.as_str()), ("No suggestions for “qqq”", "Ignore"));
    }

    #[test]
    fn the_settings_page_says_what_is_there_and_what_to_install() {
        let state = |tag: &str, name: &str, on, problem: Option<&str>| DictionaryState {
            tag: tag.into(),
            name: name.into(),
            on,
            problem: problem.map(str::to_owned),
        };
        let overview = Overview {
            dictionaries: vec![state("en_US", "English (US)", true, None), state("hu_HU", "Hungarian (HU)", true, Some("It took too long."))],
            missing: vec![("Italian".into(), "hunspell-it".into())],
            own_words: 3,
        };
        let lines = settings_lines(true, Some(&overview));
        let off = Intent::Spelling(SpellingIntent::SetLanguage { tag: "en_US".into(), on: false });
        assert!(lines.contains(&SheetLine::Toggle { label: "English (US)".into(), on: true, intent: off }));
        assert!(lines.contains(&SheetLine::fact("Hungarian (HU)", "It took too long.")));
        assert!(lines.iter().any(|line| matches!(line, SheetLine::Text(text) if text.contains("hunspell-it") && text.contains("Italian"))));
        assert!(lines.contains(&SheetLine::fact("Words you added", "3")));
        assert_eq!(settings_lines(false, None).len(), 3, "switched off: only the switch and what it does");
        let nothing = settings_lines(true, Some(&Overview::default()));
        assert!(nothing.iter().any(|line| matches!(line, SheetLine::Text(text) if text.starts_with("No dictionaries"))));
    }
}
