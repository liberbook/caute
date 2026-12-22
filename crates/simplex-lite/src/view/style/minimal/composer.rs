//! The composer as a prompt: one hint line above it (the commands that
//! match while one is typed, the selected one inverted; otherwise the
//! reply or edit banner, the attachment, the names offered for a
//! mention), then `sam@reading-group ❯ ` and a flat text field, with
//! `file`, the timer and the send button as words at the end.
//!
//! It draws the `ComposerView` and the `Prompt`; it parses no command
//! (the matching names come in `ComposerView::commands`).

use sx_presentation::composer::ComposerView;
use sx_presentation::Intent;
use sx_ui::{column, spacer, Button, Label, Paint, Panel, Pressable, RichSpan, RichText, Slot, TextInput, WidgetExt};

use super::chat_list::{action, FIELD_PAD};
use super::grid::{Bleed, Col, Grid};
use super::message::SIDE;
use super::Prompt;
use crate::msg::{FieldId, Msg, COMPOSER, COMPOSER_EXTRAS, SEND, TIMER};
use crate::view::W;
use crate::widgets::Watch;

/// Size of the hint line's text.
const HINT: f32 = 12.0;

fn hint_line() -> Grid {
    Grid::new().sides(SIDE, SIDE).gap(2)
}

/// A word of the hint line, inverted on the accent when chosen.
fn chosen(word: &str, on: bool) -> Panel<Msg> {
    let label = Label::new(word).size(HINT);
    if on {
        Panel::new(label.color(Paint::OnAccent).bold()).background(Paint::Accent)
    } else {
        Panel::new(label)
    }
}

/// What goes into the composer's slot when nothing can be written: why,
/// and the chat's prompt (connect, join) as a highlighted word.
pub fn disabled(reason: &str, prompt: Option<&(String, Intent)>) -> W {
    let mut line = Grid::new().sides(SIDE, SIDE).gap(2).pad(6.0, 8.0).col(Col::Fill(None), Label::new(reason).muted().wrap());
    if let Some((label, intent)) = prompt {
        let intent = intent.clone();
        let word = Label::new(format!("[{label}]")).bold().color(Paint::Accent);
        line = line.col(Col::Fit, Pressable::new(word).no_highlight().on_click(move || Msg::Do(intent.clone())));
    }
    line.boxed()
}

/// The line above the prompt.
pub fn extras(view: &ComposerView) -> W {
    if let Some(commands) = &view.commands {
        let mut line = hint_line();
        for (index, name) in commands.names.iter().enumerate() {
            line = line.col(Col::Fit, chosen(name, index == commands.selected));
        }
        let words = match &commands.usage {
            Some((usage, what)) => format!("{usage}  {what}"),
            None => "tab to complete".to_owned(),
        };
        return line.col(Col::Fill(None), Label::new(words).size(HINT).muted()).boxed();
    }
    let mut lines = column::<Msg>();
    if let Some((names, selected)) = &view.mention {
        let mut line = hint_line();
        for (index, name) in names.iter().enumerate() {
            let word = Pressable::new(chosen(&format!("@{name}"), index == *selected)).no_highlight().on_click(move || Msg::Mention(index));
            line = line.col(Col::Fit, word);
        }
        lines = lines.child(line);
    }
    if let Some(banner) = &view.banner {
        let words = RichText::<Msg>::new(vec![
            RichSpan::new(format!("↳ {}", banner.title)).color(Paint::Accent).bold(),
            RichSpan::new(format!("  {}", banner.text)).color(Paint::Muted),
        ])
        .max_lines(1);
        let line = hint_line().col(Col::Fill(None), words).col(Col::Fit, action("cancel", Msg::Do(Intent::CancelComposerMode)));
        lines = lines.child(line);
    }
    if let Some(attachment) = &view.attachment {
        let words = RichText::<Msg>::new(vec![RichSpan::new("▸ ").color(Paint::Muted), RichSpan::new(attachment.clone())]).max_lines(1);
        let line = hint_line().col(Col::Fill(None), words).col(Col::Fit, action("remove", Msg::Do(Intent::RemoveAttachment)));
        lines = lines.child(line);
    }
    lines.boxed()
}

/// The timer as a word: `timer`, or `timer 1h` once chosen.
pub fn timer(view: &ComposerView) -> W {
    let words = match &view.timer {
        Some(timer) => format!("timer {timer}"),
        None => "timer".to_owned(),
    };
    action(&words, Msg::Do(Intent::ShowTimerMenu)).boxed()
}

/// The prompt: who writes where.
fn prompt_words(prompt: &Prompt) -> RichText<Msg> {
    let (_, chat) = &prompt.chat;
    let mut spans = Vec::new();
    if !prompt.user.is_empty() {
        // The user's name opens the profiles.
        spans.push(RichSpan::new(prompt.user.clone()).bold().link(0).color(Paint::Accent));
        spans.push(RichSpan::new("@").color(Paint::Muted));
    }
    // The chat in the first person colour, without its prefix: `@` already joins it.
    spans.push(RichSpan::new(chat.clone()).color(Paint::Person(0)));
    spans.push(RichSpan::new(" ❯").color(Paint::Accent).bold());
    RichText::new(spans).max_lines(1).on_link(|_| Msg::Do(Intent::ShowProfiles))
}

/// The composer of a chat one can write in: built once, then changed
/// through the ids of its parts.
pub fn area(view: &ComposerView, prompt: &Prompt) -> W {
    let field = TextInput::area()
        .bare()
        .lines(1, 8)
        .submit_on_enter()
        .text_value(&view.text)
        .on_change(|_| Msg::Text(FieldId::Composer))
        .with_id(COMPOSER);
    let send = Button::new(view.action).flat().on_click(|| Msg::Send).with_id(SEND);
    let line = Grid::new()
        .sides(SIDE, SIDE)
        .pad(2.0, 0.0)
        .col(Col::Fit, prompt_words(prompt))
        .col(Col::Fill(None), Bleed::new(Watch::new(field, || Msg::FieldPressed(FieldId::Composer)), FIELD_PAD.0, FIELD_PAD.1))
        .col(Col::Fit, action("file", Msg::Do(Intent::ShowAttach)))
        .col(Col::Fit, Slot::new(spacer::<Msg>()).with_id(TIMER))
        .col(Col::Fit, Bleed::new(send, 0.0, 6.0));
    Panel::new(column().child(Slot::new(spacer::<Msg>()).with_id(COMPOSER_EXTRAS)).child(line)).padding([0.0, 4.0, 0.0, 8.0]).boxed()
}
