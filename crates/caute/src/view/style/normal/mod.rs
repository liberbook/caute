//! The normal style: the soft terminal design
//! (`docs/design/soft-terminal-chat-concept.html`). A 280 px sidebar of flat
//! rows with avatars (round for a person, a rounded square for a group or
//! the notes), a thread of flat message blocks under one name per run, a
//! bordered composer and a monospace status bar on the band. Vim keys add
//! the mode label, the chat numbers, the current message's accent edge and
//! the action letters, without moving anything.
//!
//! This file is the `Style` implementation only: it puts the parts
//! together and hands each method to the module that draws that part.

mod attachment;
mod chat_list;
mod composer;
mod conversation;
mod edge;
mod message;
mod parts;
mod person;
mod status;
mod text;
mod wrappers;
#[cfg(test)]
mod tests;

use std::rc::Rc;

use caute_presentation::chat_list::FilterChip;
use caute_presentation::composer::ComposerView;
use caute_presentation::conversation::{ConversationView, SearchView};
use caute_presentation::Intent;
use caute_ui::draw::Look;
use caute_ui::{column, spacer, Slot, WidgetExt};

use super::{Prompt, Status, Style};
use crate::msg::{Msg, CONVERSATION, PANES, STATUS};
use crate::view::{Avatars, Shared, W};
use crate::widgets::{PaneState, Panes};

/// The normal style.
#[derive(Debug, Clone, Copy, Default)]
pub struct Normal;

impl Style for Normal {
    fn look(&self) -> Look {
        Look::Soft
    }

    fn main_screen(&self, shared: &Shared, divider: f32) -> W {
        let conversation = Slot::new(spacer::<Msg>()).with_id(CONVERSATION);
        let list = chat_list::pane(&shared.chats, &shared.avatars, &shared.keys);
        let panes = Panes::new(list, conversation, divider, Rc::clone(&shared.panes), Msg::Divider).with_id(PANES);
        column().flex(1, panes).child(Slot::new(spacer::<Msg>()).with_id(STATUS)).boxed()
    }

    fn chips(&self, chips: &[FilterChip], _words: &[FilterChip], width: f32) -> W {
        chat_list::chips(chips, width)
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

    fn header(&self, view: &ConversationView, panes: &Rc<PaneState>, avatars: &Avatars) -> W {
        conversation::header(view, panes, avatars)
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

    fn status(&self, status: &Status) -> W {
        status::bar(status)
    }
}
