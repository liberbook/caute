//! Spell checking of the composer: keeps the marks in step with the text,
//! and does what the menu, the keys and the settings ask for.
//!
//! In the vim key mode these keys work from NORMAL, where the keys belong
//! to the conversation: they act on the message being written below it,
//! because messages already sent cannot be corrected and are never marked.
//! They move the composer's caret, so `i` goes on writing at that word.

use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use sx_application::spelling::{Answer, LanguageChoices};

use super::{Presenter, Reply};
use crate::composer::ComposerMode;
use crate::intent::{Focus, Intent, SpellingIntent as S};
use crate::modal::{Modal, Sheet, SheetKind};
use crate::spelling::{caret_after, is_quiet, is_typing, SpellingVm, Suggested, PREF_SPELLING, PREF_SPELLING_LANGUAGES};
use crate::text::TextEdit;

/// What a front end that draws marks has of the spell checker.
#[derive(Debug, Default)]
pub(crate) struct Spelling {
    /// `None` while checking is switched off: nothing is loaded then.
    checker: Option<SpellingVm>,
    /// Corrections made here that the front end's own text widget has yet
    /// to make.
    corrections: Vec<TextEdit>,
    /// Languages switched on or off by hand.
    choices: LanguageChoices,
}

impl Presenter {
    /// Says that the front end marks misspelled words in the composer
    /// ([`Presenter::spelling_marks`]) and applies
    /// [`Presenter::take_corrections`]. The settings then offer it. Nothing
    /// is loaded before something is written.
    pub fn offer_spelling(&mut self) {
        let preference = |key: &str| self.app.queries().preference(key);
        let on = preference(PREF_SPELLING).as_deref() != Some("off");
        let choices = LanguageChoices::parse(&preference(PREF_SPELLING_LANGUAGES).unwrap_or_default());
        self.spelling = Some(Spelling { checker: on.then(|| self.new_checker(choices.clone())), corrections: Vec::new(), choices });
        self.refresh_sheets();
    }

    fn new_checker(&self, choices: LanguageChoices) -> SpellingVm {
        let inbox = Arc::clone(&self.inbox);
        let awaited = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&awaited);
        let desk = self.app.spelling(move |answer| {
            let wake = flag.load(Ordering::Acquire) || !is_quiet(&answer);
            inbox.put(Reply::Spelling(answer), wake);
        });
        SpellingVm::new(desk, choices, awaited)
    }

    fn checker(&mut self) -> Option<&mut SpellingVm> {
        self.spelling.as_mut()?.checker.as_mut()
    }

    /// Whether the front end offers spell checking, and whether it is on.
    pub(crate) fn spelling_setting(&self) -> Option<bool> {
        self.spelling.as_ref().map(|spelling| spelling.checker.is_some())
    }

    /// The misspelled parts of the composer's text: byte ranges, in order.
    pub fn spelling_marks(&self) -> &[Range<usize>] {
        self.spelling.as_ref().and_then(|spelling| spelling.checker.as_ref()).map_or(&[], SpellingVm::marks)
    }

    /// The mark being dealt with: its menu is open, or a key went to it.
    pub fn current_mark(&self) -> Option<Range<usize>> {
        self.spelling.as_ref()?.checker.as_ref()?.current().cloned()
    }

    /// Corrections of the composer's text made since the last call, for a
    /// text widget that keeps its own undo history: each is one edit.
    pub fn take_corrections(&mut self) -> Vec<TextEdit> {
        self.spelling.as_mut().map(|spelling| std::mem::take(&mut spelling.corrections)).unwrap_or_default()
    }

    /// Tells the checker the text as it is now. Costs a comparison when
    /// nothing changed.
    pub(crate) fn refresh_spelling(&mut self, typed: bool) {
        let Some(checker) = self.spelling.as_mut().and_then(|spelling| spelling.checker.as_mut()) else {
            return;
        };
        let input = &self.composer.input;
        // A slash command is not a message; `//text` is one.
        let command = self.composer.mode() == &ComposerMode::New && input.text().starts_with('/') && !input.text().starts_with("//");
        checker.update((!command).then_some(input.text()), input.cursor(), typed, self.focus == Focus::Composer);
    }

    /// Whether this intent types into the word at the caret.
    pub(crate) fn types(intent: &Intent) -> bool {
        matches!(intent, Intent::Edit(edit) if is_typing(edit))
    }

    /// A character typed while suggestions are on their way.
    pub(crate) fn spelling_key(&mut self, ch: char) -> bool {
        self.checker().is_some_and(|checker| checker.typed_ahead(ch))
    }

    /// Waits for the answers that are due. False when there were none.
    pub(crate) fn wait_for_spelling(&mut self) -> bool {
        self.checker().is_some_and(SpellingVm::wait_idle)
    }

    /// An answer of the spelling desk. True when there is something new to draw.
    pub(crate) fn spelling_answer(&mut self, answer: Answer) -> bool {
        match answer {
            Answer::Checked { epoch, words } => {
                let Some(checker) = self.checker() else {
                    return false;
                };
                let changed = checker.checked(epoch, words);
                match checker.take_deferred() {
                    Some(intent) => {
                        self.handle(Intent::Spelling(intent));
                        true
                    }
                    None => changed,
                }
            }
            Answer::Suggested { ticket, words } => {
                // Another layer was opened meanwhile: the menu would cover it.
                if !self.modals.is_empty() {
                    if let Some(checker) = self.checker() {
                        checker.cancel_request();
                    }
                    return false;
                }
                match self.checker().and_then(|checker| checker.suggested(ticket, words)) {
                    Some(Suggested::Open(menu)) => self.push(Modal::Menu(menu)),
                    Some(Suggested::Chosen(intent)) => self.handle(intent),
                    None => return false,
                }
                true
            }
            Answer::Overview(found) => {
                for modal in &mut self.modals {
                    if let Modal::Sheet(Sheet { kind: SheetKind::Spelling { overview, .. }, .. }) = modal {
                        *overview = Some(found.clone());
                    }
                }
                true
            }
        }
    }

    pub(crate) fn spelling_intent(&mut self, intent: S) {
        match intent {
            S::ShowPage => {
                let Some(on) = self.spelling_setting() else {
                    return;
                };
                self.push(Modal::Sheet(Sheet::new(SheetKind::Spelling { on, overview: None })));
                if let Some(checker) = self.checker() {
                    checker.overview();
                }
            }
            S::SetOn(on) => self.switch_spelling(on),
            S::SetLanguage { tag, on } => {
                let Some(spelling) = &mut self.spelling else {
                    return;
                };
                spelling.choices.set(&tag, on);
                let choices = spelling.choices.clone();
                self.keep_spelling(PREF_SPELLING_LANGUAGES, choices.to_text());
                if let Some(checker) = self.checker() {
                    checker.choose(choices);
                }
            }
            S::Replace { at, word, with } => self.correct(at, &word, &with),
            S::Add(word) => {
                if let Some(checker) = self.checker() {
                    checker.accept(&word, true);
                    self.app.run(move |app| app.add_word().execute(&word));
                }
            }
            S::Ignore(word) => {
                if let Some(checker) = self.checker() {
                    checker.accept(&word, false);
                }
            }
            S::SuggestAt(at) => {
                if let Some(mark) = self.checker().and_then(|checker| checker.mark_at(at)) {
                    // The caret stays where the user writes.
                    if let Some(checker) = self.checker() {
                        checker.suggest(mark);
                    }
                }
            }
            ref key @ S::Suggest => self.with_mark(key, |checker| checker.here().or_else(|| checker.beside(true)), Self::suggest),
            ref key @ S::SuggestNext => {
                // At a word whose menu was closed again, the next one is meant.
                let next = |checker: &SpellingVm| match checker.current() {
                    Some(_) => checker.beside(true),
                    None => checker.here().or_else(|| checker.beside(true)),
                };
                self.with_mark(key, next, Self::suggest);
            }
            ref key @ S::SuggestPrevious => self.with_mark(key, |checker| checker.beside(false), Self::suggest),
            ref key @ S::Step { forward } => self.with_mark(key, |checker| checker.beside(forward), Self::go_to_mark),
            ref key @ S::AddHere => self.with_mark(
                key,
                |checker| checker.here().or_else(|| checker.beside(true)),
                |ui, mark| {
                    let seen = ui.checker().is_some_and(|checker| checker.here().as_ref() == Some(&mark));
                    let word = ui.checker().map(|checker| checker.word(&mark).to_owned()).unwrap_or_default();
                    if seen {
                        ui.say(format!("“{word}” was added to your words."));
                        ui.spelling_intent(S::Add(word));
                    } else {
                        // Not a word the user was looking at: shown first.
                        ui.go_to_mark(mark);
                        ui.say(format!("“{word}” is not in the dictionary. The same keys add it."));
                    }
                },
            ),
        }
    }

    /// Finds a mark for a key and does something with it, or says why there
    /// is none. While words are still being looked up the key waits.
    fn with_mark(&mut self, key: &S, find: impl FnOnce(&SpellingVm) -> Option<Range<usize>>, act: impl FnOnce(&mut Self, Range<usize>)) {
        if self.spelling.is_none() {
            return;
        }
        let Some(checker) = self.checker() else {
            return self.say("Spell checking is off. The settings switch it on.");
        };
        if checker.is_asking() || checker.defer(key) {
            return;
        }
        match find(checker) {
            Some(mark) => act(self, mark),
            None => self.say("No misspelled words in the message being written."),
        }
    }

    fn go_to_mark(&mut self, mark: Range<usize>) {
        self.composer.edit(&TextEdit::SetCursor(mark.end));
        self.refresh_spelling(false);
        if let Some(checker) = self.checker() {
            checker.set_current(mark);
        }
    }

    /// Suggestions asked for with a key: the caret goes along.
    fn suggest(&mut self, mark: Range<usize>) {
        self.go_to_mark(mark.clone());
        if let Some(checker) = self.checker() {
            checker.suggest(mark);
        }
    }

    /// Puts `with` in place of `word`, if it is still there.
    fn correct(&mut self, at: Range<usize>, word: &str, with: &str) {
        if self.composer.input.text().get(at.clone()) != Some(word) {
            return;
        }
        let cursor = caret_after(self.composer.input.cursor(), &at, with.len());
        let edit = TextEdit::Replace { start: at.start, end: at.end, text: with.to_owned() };
        self.composer.edit(&edit);
        self.composer.edit(&TextEdit::SetCursor(cursor));
        if let Some(spelling) = &mut self.spelling {
            spelling.corrections.push(edit);
        }
    }

    fn switch_spelling(&mut self, on: bool) {
        if self.spelling.is_none() {
            return;
        }
        // Switching off lets go of the dictionaries and of every word known.
        let choices = self.spelling.as_ref().map(|spelling| spelling.choices.clone()).unwrap_or_default();
        let checker = on.then(|| self.new_checker(choices));
        if let Some(spelling) = &mut self.spelling {
            spelling.checker = checker;
        }
        self.keep_spelling(PREF_SPELLING, if on { "on" } else { "off" }.to_owned());
        for modal in &mut self.modals {
            if let Modal::Sheet(Sheet { kind: SheetKind::Spelling { on: shown, overview }, .. }) = modal {
                (*shown, *overview) = (on, None);
            }
        }
        if let Some(checker) = self.checker() {
            checker.overview();
        }
    }

    fn keep_spelling(&self, key: &'static str, value: String) {
        self.ask(move |app, _| app.save_setting().execute(key, &value));
    }
}
