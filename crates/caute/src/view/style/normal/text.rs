//! The soft inking of a message's text: snippets as code, small text
//! smaller and dim, "cyan" as the link colour. The run splitting itself is
//! shared (`view::formatted`).

use caute_presentation::conversation::MessageRow;
use caute_ui::{Paint, RichSpan, RichText};

use crate::msg::Msg;
use crate::view::formatted::{message_text, Ink};

/// The normal style's ink.
pub const INK: Ink = Ink { link: |run| run, code: |run| run.code(), small: |run| run.size(0.86).color(Paint::Muted), cyan: Paint::Link };

/// The message's text, selectable, with `trailing` (the dim marks: ticks,
/// `edited`) after its last word.
pub fn text(message: &MessageRow, trailing: Vec<RichSpan>) -> RichText<Msg> {
    let rich = message_text(&message.text, message.revealed, &message.matches, &INK, message.id, trailing);
    if message.deleted.is_some() {
        rich.color(Paint::Muted)
    } else {
        rich
    }
}
