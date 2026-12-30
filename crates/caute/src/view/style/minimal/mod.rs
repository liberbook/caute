//! The minimal style: a careful terminal program, after
//! `docs/design/terminal-chat-design-update.html`. One monospace face on a
//! character grid (the theme sets every text on it under `Look::Terminal`),
//! two panes with a one-pixel rule between them, a numbered chat list 38
//! cells wide with a preview line per chat, message rows
//! `time | name | rule | text` with the name column as wide as the
//! chat's longest name, a shell-like prompt with attach and send, and a
//! status line. No rounded corners, shadows, icons, avatars or bubbles;
//! the only non-ASCII glyphs are ↓ ✓ ↵ … · (and ↑ in a hint).
//!
//! Every word, name, width in cells and colour slot comes from the
//! presentation layer (`caute_presentation::grid`, `keymode::ActionWords`,
//! the view models); this module maps them to cells and paints.
//!
//! This file is the `Style` implementation only: it hands each part to the
//! module that draws it. The modules: `grid` (columns in cells), `chat_list`,
//! `conversation`, `message` (one row), `file` (a file as a line of keys),
//! `runs` (formatted text and links), `composer`, `status`.

mod chat_list;
mod composer;
mod conversation;
mod file;
mod grid;
mod message;
mod runs;
mod status;
#[cfg(test)]
mod tests;

use std::rc::Rc;

use caute_presentation::chat_list::FilterChip;
use caute_presentation::composer::ComposerView;
use caute_presentation::conversation::{ConversationView, SearchView};
use caute_presentation::keymode::ActionWords;
use caute_presentation::Intent;
use caute_ui::draw::Look;
use caute_ui::{column, spacer, Separator, Slot, WidgetExt};

use super::{Prompt, Status, Style};
use crate::msg::{Msg, CONVERSATION, PANES, STATUS};
use crate::view::{boxed, Avatars, Shared, W};
use crate::widgets::{PaneState, Panes};

/// The minimal style.
#[derive(Debug, Clone, Copy, Default)]
pub struct Minimal;

impl Style for Minimal {
    fn look(&self) -> Look {
        Look::Terminal
    }

    /// The list is 38 cells wide, as the design has it, whatever width the
    /// divider was dragged to in another style.
    fn main_screen(&self, shared: &Shared, _divider: f32) -> W {
        let conversation = Slot::new(spacer::<Msg>()).with_id(CONVERSATION);
        let list = chat_list::pane(&shared.chats, ActionWords::new(shared.keys.get()));
        let width = (chat_list::WIDTH_CELLS * chat_list::CELL_ESTIMATE).round();
        let panes = Panes::new(boxed(list), conversation, width, Rc::clone(&shared.panes), Msg::Divider).cells(chat_list::WIDTH_CELLS as u16).with_id(PANES);
        column()
            .flex(1, panes)
            .child(Separator::horizontal())
            .child(Slot::new(spacer::<Msg>()).with_id(STATUS))
            .boxed()
    }

    /// The short words: `all unread groups contacts notes`.
    fn chips(&self, _chips: &[FilterChip], words: &[FilterChip], width: f32) -> W {
        chat_list::chips(words, width)
    }

    fn list_empty(&self, text: &str) -> W {
        chat_list::empty(text)
    }

    fn placeholder(&self) -> W {
        conversation::placeholder()
    }

    fn conversation_pane(&self, shared: &Shared) -> W {
        conversation::pane(shared)
    }

    /// No picture: the terminal names the chat by its prefix.
    fn header(&self, view: &ConversationView, panes: &Rc<PaneState>, _avatars: &Avatars) -> W {
        conversation::header(view, panes)
    }

    fn bars(&self, search: Option<&SearchView>, marked: usize) -> W {
        conversation::bars(search, marked)
    }

    fn conversation_empty(&self, text: &str) -> W {
        conversation::empty(text)
    }

    fn jump_button(&self) -> W {
        conversation::jump_button()
    }

    fn composer_closed(&self, reason: &str, prompt: Option<&(String, Intent)>) -> W {
        composer::disabled(reason, prompt)
    }

    fn composer(&self, view: &ComposerView, prompt: &Prompt) -> W {
        composer::area(view, prompt)
    }

    fn composer_extras(&self, view: &ComposerView) -> W {
        composer::extras(view)
    }

    fn timer(&self, view: &ComposerView) -> W {
        composer::timer(view)
    }

    fn send_label(&self, action: &'static str, words: ActionWords) -> String {
        words.submit(action)
    }

    fn status(&self, status: &Status) -> W {
        status::bar(status)
    }
}
