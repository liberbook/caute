//! The bubble style: messages in rounded bubbles, own on the right, an
//! avatar beside a member's run, a card for the chat list rows. The look the
//! program had before the styles; kept as it was.

mod chat_list;
mod composer;
mod conversation;
mod message;
mod status;

use std::rc::Rc;

use sx_presentation::chat_list::FilterChip;
use sx_presentation::composer::ComposerView;
use sx_presentation::conversation::{ConversationView, SearchView};
use sx_presentation::Intent;
use sx_ui::draw::Look;
use sx_ui::{column, spacer, Separator, Slot, WidgetExt};

use super::{Prompt, Status, Style};
use crate::msg::{Msg, CONVERSATION, PANES, STATUS};
use crate::view::{Avatars, Shared, W};
use crate::widgets::{PaneState, Panes};

/// The bubble style.
#[derive(Debug, Clone, Copy, Default)]
pub struct Bubbles;

impl Style for Bubbles {
    fn look(&self) -> Look {
        Look::Classic
    }

    fn main_screen(&self, shared: &Shared, divider: f32) -> W {
        let conversation = Slot::new(spacer::<Msg>()).with_id(CONVERSATION);
        let list = chat_list::pane(&shared.chats, &shared.avatars);
        let panes = Panes::new(list, conversation, divider, Rc::clone(&shared.panes), Msg::Divider).with_id(PANES);
        column()
            .flex(1, panes)
            .child(Separator::horizontal())
            .child(Slot::new(spacer::<Msg>()).with_id(STATUS))
            .boxed()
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

    fn composer(&self, view: &ComposerView, _prompt: &Prompt) -> W {
        composer::area(view)
    }

    fn composer_extras(&self, view: &ComposerView) -> W {
        composer::extras(view)
    }

    fn timer(&self, view: &ComposerView) -> W {
        composer::timer(view)
    }

    fn status(&self, status: &Status) -> W {
        status::bar(&status.view)
    }
}
