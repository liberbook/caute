//! Running the user's scripts on the text of the composer: the list, the
//! run in progress, and putting the result where the text came from.
//!
//! A script starts for one reason only: the user picked it in the list.
//! What it prints is put into the composer as one change and is never sent
//! or run as a command from here. When the text it was given is not there
//! any more (it was edited, sent, or another chat is open), the result
//! waits in the list of that chat instead of landing somewhere else.

use std::ffi::OsString;
use std::ops::Range;
use std::sync::Arc;

use caute_application::scripts::{still_at, ScriptFailure};
use caute_domain::{ChatRef, MessageId};

use super::{Presenter, Reply};
use crate::composer::ComposerMode;
use crate::intent::{Intent, ScriptIntent as S};
use crate::modal::{Menu, MenuItem, Modal, Sheet, SheetKind};
use crate::scripts::{self, Leftover};
use crate::text::{prev_boundary, TextEdit};

/// The part of a text a script works on, and which text that is.
#[derive(Debug, Clone)]
struct Place {
    chat: ChatRef,
    /// The message being changed, when the text is not a new message.
    editing: Option<MessageId>,
    text: String,
    range: Range<usize>,
}

#[derive(Debug)]
struct Job {
    run: u64,
    name: String,
    place: Place,
}

/// A text that can be put into its place later.
#[derive(Debug)]
struct Held {
    name: String,
    text: String,
    place: Place,
}

/// What the presenter knows of scripts. Nothing of it is ever written down.
#[derive(Debug, Default)]
pub(crate) struct Scripts {
    /// The selected part of the composer's text; empty: all of it is meant.
    selection: Range<usize>,
    /// Runs so far: tells a late answer from the one awaited.
    runs: u64,
    running: Option<Job>,
    /// The last result that could not be put in.
    result: Option<Held>,
    /// What the last script replaced, where the front end cannot undo.
    undo: Option<Held>,
}

impl Presenter {
    /// Says that the front end's own text widget holds the composer's text,
    /// with an undo history: changes made here are then handed to it by
    /// [`Presenter::take_corrections`].
    pub fn offer_corrections(&mut self) {
        self.corrections.get_or_insert_default();
    }

    /// Changes made here to the composer's text since the last call, for a
    /// text widget that keeps its own undo history: each `Replace` is one
    /// step, and a `SetCursor` after it leaves nothing selected.
    pub fn take_corrections(&mut self) -> Vec<TextEdit> {
        self.corrections.as_mut().map(std::mem::take).unwrap_or_default()
    }

    /// The part of the composer's text that is selected in the front end's
    /// widget (empty: none). To be told before a key or a click.
    pub fn set_selection(&mut self, selection: Range<usize>) {
        self.scripts.selection = selection;
    }

    /// What the status line says while a script runs.
    pub(crate) fn running_script(&self) -> Option<String> {
        self.scripts.running.as_ref().map(|job| scripts::running(&job.name))
    }

    /// Esc: stops the running script. False when none runs.
    pub(crate) fn cancel_script(&mut self) -> bool {
        let Some(job) = self.scripts.running.take() else {
            return false;
        };
        self.app.scripts().cancel();
        self.say(scripts::failure(&job.name, &ScriptFailure::Cancelled));
        true
    }

    /// Forgets every text not yet sent: the profile changed, or the data is
    /// gone. A running script works on such a text.
    pub(crate) fn forget_unsent(&mut self) {
        self.composer.clear_drafts();
        if self.scripts.running.take().is_some() {
            self.app.scripts().cancel();
        }
        (self.scripts.result, self.scripts.undo) = (None, None);
    }

    /// Forgets the unsent texts of chats that are gone (deleted, or all data
    /// was replaced): a new chat can get the number of one of them.
    pub(crate) fn forget_gone(&mut self) {
        let state = &self.state;
        let exists = |chat| state.chat(chat).is_some();
        self.composer.keep_drafts(exists);
        for held in [&mut self.scripts.result, &mut self.scripts.undo] {
            held.take_if(|held| !exists(held.place.chat));
        }
    }

    pub(crate) fn script_intent(&mut self, intent: S) {
        match intent {
            S::ShowList => self.show_scripts(),
            S::ShowFolder => self.push(Modal::Sheet(Sheet::new(SheetKind::Scripts { listing: self.app.script_listing() }))),
            S::OpenFolder => {
                if let Err(error) = self.app.show_script_folder() {
                    self.say(error.to_string());
                }
                let found = self.app.script_listing();
                for modal in &mut self.modals {
                    if let Modal::Sheet(Sheet { kind: SheetKind::Scripts { listing }, .. }) = modal {
                        listing.clone_from(&found);
                    }
                }
            }
            S::Run { file, name } => self.run_script(file, name),
            S::TakeResult => {
                if let Some(held) = self.scripts.result.take() {
                    let at = self.find(&held.place).unwrap_or_else(|| {
                        let cursor = self.composer.input.cursor();
                        cursor..cursor
                    });
                    self.put_in(at, held.name, held.text);
                }
            }
            S::Undo => {
                if let Some(held) = self.scripts.undo.take() {
                    if let Some(at) = self.find(&held.place) {
                        self.replace_text(at, &held.text);
                    }
                }
            }
        }
    }

    /// The menu of the message field, for a pointer.
    pub(crate) fn show_composer_menu(&mut self) {
        if self.can_write() {
            self.push(Modal::Menu(Menu::new(
                "Message",
                vec![
                    MenuItem::new("Run a script…", Intent::Scripts(S::ShowList)).hint("F9"),
                    MenuItem::new("Attach a file…", Intent::ShowAttach),
                    MenuItem::new("Disappearing message…", Intent::ShowTimerMenu),
                ],
            )));
        }
    }

    fn can_write(&self) -> bool {
        self.composer().is_some_and(|composer| composer.disabled.is_none())
    }

    fn show_scripts(&mut self) {
        // "Look again" on the folder's page: the list takes its place.
        if matches!(self.modals.last(), Some(Modal::Sheet(Sheet { kind: SheetKind::Scripts { .. }, .. }))) {
            self.modals.pop();
        }
        if !self.modals.is_empty() {
            return;
        }
        if !self.can_write() {
            return self.say("Scripts work on a message being written. Open a chat you can write in.");
        }
        if self.scripts.running.is_some() {
            // The status line says so, and how to stop it.
            return;
        }
        let listing = self.app.script_listing();
        let here = self.place(0..0).map(|place| (place.chat, place.editing));
        let mut leftovers = Vec::new();
        if let Some(held) = self.scripts.result.as_ref().filter(|held| Some((held.place.chat, held.place.editing)) == here) {
            leftovers.push(Leftover::Result { name: held.name.clone(), in_place: self.find(&held.place).is_some() });
        }
        if let Some(held) = self.scripts.undo.as_ref().filter(|held| self.find(&held.place).is_some()) {
            leftovers.push(Leftover::Undo { name: held.name.clone() });
        }
        match scripts::menu(&listing, &leftovers) {
            // By the caret, which is in view however long the text is.
            Some(menu) => {
                let cursor = self.composer.input.cursor();
                let menu = if cursor > 0 { menu.about_draft(prev_boundary(self.composer.input.text(), cursor)..cursor) } else { menu };
                self.push(Modal::Menu(menu));
            }
            None => self.push(Modal::Sheet(Sheet::new(SheetKind::Scripts { listing }))),
        }
    }

    /// A part of the text being written now.
    fn place(&self, range: Range<usize>) -> Option<Place> {
        let editing = match self.composer.mode() {
            ComposerMode::Edit { message } => Some(*message),
            _ => None,
        };
        Some(Place { chat: self.open_ref()?, editing, text: self.composer.input.text().to_owned(), range })
    }

    /// Where a place is in what is being written now, if it is untouched.
    fn find(&self, place: &Place) -> Option<Range<usize>> {
        let now = self.place(0..0).filter(|now| (now.chat, now.editing) == (place.chat, place.editing))?;
        still_at(&place.text, &place.range, &now.text)
    }

    fn run_script(&mut self, file: OsString, name: String) {
        if self.scripts.running.is_some() || !self.can_write() {
            return;
        }
        let text = self.composer.input.text();
        let selection = self.scripts.selection.clone();
        let range = if text.get(selection.clone()).is_some_and(|part| !part.is_empty()) { selection } else { 0..text.len() };
        let Some(place) = self.place(range.clone()) else {
            return;
        };
        self.scripts.runs += 1;
        let (run, inbox) = (self.scripts.runs, Arc::clone(&self.inbox));
        let started = self.app.scripts().run(&file, place.text[range].to_owned(), move |result| inbox.post(Reply::Script { run, result }));
        if started {
            self.scripts.running = Some(Job { run, name, place });
        }
    }

    /// The end of a run. True when there is something new to draw.
    pub(crate) fn script_ended(&mut self, run: u64, result: Result<String, ScriptFailure>) -> bool {
        // An answer after its cancel is nobody's.
        let Some(job) = self.scripts.running.take_if(|job| job.run == run) else {
            return false;
        };
        let Job { name, place, .. } = job;
        match result {
            Err(failure) => self.say(scripts::failure(&name, &failure)),
            Ok(text) if text == place.text[place.range.clone()] => self.say(format!("“{name}” changed nothing.")),
            Ok(text) => match self.find(&place) {
                Some(at) => self.put_in(at, name, text),
                None => {
                    self.say(if self.open_ref() == Some(place.chat) {
                        format!("Your text changed while “{name}” ran, so it was left alone. F9 offers the result.")
                    } else {
                        format!("“{name}” is done. F9 offers its result in the chat it was started in.")
                    });
                    self.scripts.result = Some(Held { name, text, place });
                }
            },
        }
        true
    }

    fn put_in(&mut self, at: Range<usize>, name: String, text: String) {
        let before = self.composer.input.text()[at.clone()].to_owned();
        let after = self.replace_text(at.clone(), &text);
        self.scripts.undo = match self.corrections {
            Some(_) => None,
            None => self.place(at.start..after).map(|place| Held { name, text: before, place }),
        };
    }

    /// Puts `text` in place of a part of what is written: one undo step,
    /// the caret after it and nothing selected, so typing goes on there.
    fn replace_text(&mut self, at: Range<usize>, text: &str) -> usize {
        let edit = TextEdit::Replace { start: at.start, end: at.end, text: text.to_owned() };
        self.composer.edit(&edit);
        // Text that ends in "@bo" is not somebody typing a name.
        self.composer.close_mention();
        self.scripts.selection = 0..0;
        let cursor = self.composer.input.cursor();
        if let Some(corrections) = &mut self.corrections {
            corrections.extend([edit, TextEdit::SetCursor(cursor)]);
        }
        cursor
    }
}
