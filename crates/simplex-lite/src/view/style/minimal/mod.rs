//! The minimal style. A placeholder until it is built: it draws as the bubble
//! style does, through that style's public face only.

use std::rc::Rc;

use sx_presentation::chat_list::FilterChip;
use sx_presentation::composer::ComposerView;
use sx_presentation::conversation::{ConversationView, SearchView};
use sx_presentation::Intent;
use sx_ui::draw::Look;

use super::bubbles::Bubbles;
use super::{Prompt, Status, Style};
use crate::view::{Avatars, Shared, W};
use crate::widgets::PaneState;

/// The minimal style.
#[derive(Debug, Clone, Copy, Default)]
pub struct Minimal;

impl Style for Minimal {
    fn look(&self) -> Look {
        Look::Terminal
    }

    fn main_screen(&self, shared: &Shared, divider: f32) -> W {
        Bubbles.main_screen(shared, divider)
    }

    fn chips(&self, chips: &[FilterChip], width: f32) -> W {
        Bubbles.chips(chips, width)
    }

    fn list_empty(&self, text: &str) -> W {
        Bubbles.list_empty(text)
    }

    fn placeholder(&self) -> W {
        Bubbles.placeholder()
    }

    fn conversation_pane(&self, shared: &Shared) -> W {
        Bubbles.conversation_pane(shared)
    }

    fn header(&self, view: &ConversationView, panes: &Rc<PaneState>, avatars: &Avatars) -> W {
        Bubbles.header(view, panes, avatars)
    }

    fn bars(&self, search: Option<&SearchView>, marked: usize) -> W {
        Bubbles.bars(search, marked)
    }

    fn conversation_empty(&self, text: &str) -> W {
        Bubbles.conversation_empty(text)
    }

    fn jump_button(&self) -> W {
        Bubbles.jump_button()
    }

    fn composer_closed(&self, reason: &str, prompt: Option<&(String, Intent)>) -> W {
        Bubbles.composer_closed(reason, prompt)
    }

    fn composer(&self, view: &ComposerView, prompt: &Prompt) -> W {
        Bubbles.composer(view, prompt)
    }

    fn composer_extras(&self, view: &ComposerView) -> W {
        Bubbles.composer_extras(view)
    }

    fn timer(&self, view: &ComposerView) -> W {
        Bubbles.timer(view)
    }

    fn status(&self, status: &Status) -> W {
        Bubbles.status(status)
    }
}
