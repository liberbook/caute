//! The composer as a prompt: one hint line above it (the commands that
//! match while one is typed, the selected one inverted; otherwise the
//! reply or edit banner, the attachment, the names offered for a
//! mention), then `sam@reading-group > ` and a flat text field, with the
//! timer, `[+ attach]` and `[send ↵]` at the end. In vim's NORMAL mode
//! with nothing written, the line says which keys to press instead
//! (`i write · / search · …`), over the field and the buttons.
//!
//! It draws the `ComposerView` and the `Prompt`; it parses no command
//! (the matching names come in `ComposerView::commands`) and words no
//! button (they come in `Prompt::words`).

use caute_presentation::composer::ComposerView;
use caute_presentation::keymode::normal_prompt_words;
use caute_presentation::Intent;
use caute_ui::{column, spacer, Button, Label, Paint, Panel, Place, Pressable, RichSpan, RichText, Slot, Stack, TextInput, WidgetExt};

use super::chat_list::{action, FIELD_PAD, SMALL};
use super::grid::{Bleed, Col, Grid};
use super::message::SIDE;
use super::Prompt;
use crate::msg::{FieldId, Msg, COMPOSER, COMPOSER_EXTRAS, SEND, TIMER};
use crate::view::W;
use crate::widgets::Watch;

/// The toolkit's padding around a button's words, pulled back onto the grid.
const BUTTON_PAD: (f32, f32) = (14.0, 6.0);

fn hint_line() -> Grid {
    Grid::new().sides(SIDE, SIDE).gap(2)
}

/// A word of the hint line, inverted (the text colour behind it) when chosen.
fn chosen(word: &str, on: bool) -> Panel<Msg> {
    let label = Label::new(word).size(SMALL);
    if on {
        Panel::new(label.color(Paint::Background).bold()).background(Paint::Text)
    } else {
        Panel::new(label.muted())
    }
}

/// What goes into the composer's slot when nothing can be written: why,
/// and the chat's prompt (connect, join) as a bracketed word.
pub fn disabled(reason: &str, prompt: Option<&(String, Intent)>) -> W {
    let mut line = Grid::new().sides(SIDE, SIDE).gap(2).pad(6.0, 8.0).col(Col::Fill(None), Label::new(reason).muted().wrap());
    if let Some((label, intent)) = prompt {
        let intent = intent.clone();
        let word = Label::new(format!("[{}]", label.to_lowercase())).bold();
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
            None => "tab completes".to_owned(),
        };
        return line.col(Col::Fill(None), Label::new(words).size(SMALL).muted()).boxed();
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
            RichSpan::new(banner.title.clone()).bold(),
            RichSpan::new(format!("  {}", banner.text)).color(Paint::Muted),
        ])
        .max_lines(1);
        let line = hint_line().col(Col::Fill(None), words).col(Col::Fit, action("cancel", Msg::Do(Intent::CancelComposerMode)));
        lines = lines.child(line);
    }
    if let Some(attachment) = &view.attachment {
        let words = RichText::<Msg>::new(vec![RichSpan::new("- ").color(Paint::Muted), RichSpan::new(attachment.clone())]).max_lines(1);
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

/// The prompt: who writes where, then `>` in the accent; dim in NORMAL.
/// A click on it shows the profiles.
fn prompt_words(prompt: &Prompt) -> Pressable<Msg> {
    let who = RichSpan::new(prompt.line.clone());
    let who = if prompt.vim_normal { who.color(Paint::Muted) } else { who };
    let mark = RichSpan::new(" >");
    let mark = if prompt.vim_normal { mark.color(Paint::Muted) } else { mark.color(Paint::Accent).bold() };
    Pressable::new(RichText::<Msg>::new(vec![who, mark]).max_lines(1)).no_highlight().on_click(|| Msg::Do(Intent::ShowProfiles))
}

/// The composer of a chat one can write in: built once (again when the
/// prompt or the key mode changes), then changed through the ids of its parts.
pub fn area(view: &ComposerView, prompt: &Prompt) -> W {
    let field = TextInput::area()
        .bare()
        .lines(1, 8)
        .submit_on_enter()
        .text_value(&view.text)
        .on_change(|_| Msg::Text(FieldId::Composer))
        .on_caret(|| Msg::Text(FieldId::Composer))
        .on_mark(Msg::MarkMenu)
        .on_menu(|| Msg::ComposerMenu)
        .with_id(COMPOSER);
    let send = Button::new(prompt.words.submit(view.action)).flat().ink(Paint::Accent).on_click(|| Msg::Send).with_id(SEND);
    let tail = Grid::new()
        .gap(2)
        .col(Col::Fill(None), Bleed::new(Watch::new(field, || Msg::FieldPressed(FieldId::Composer)), FIELD_PAD.0, FIELD_PAD.1))
        .col(Col::Fit, Slot::new(spacer::<Msg>()).with_id(TIMER))
        .col(Col::Fit, action(&prompt.words.attach(), Msg::Do(Intent::ShowAttach)))
        .col(Col::Fit, Bleed::new(send, BUTTON_PAD.0, BUTTON_PAD.1));
    let mut tail = Stack::new().placed(Place::Fill, Place::Start, tail);
    if prompt.vim_normal && view.text.is_empty() {
        // NORMAL with nothing written: the keys to press lie over the field
        // and the buttons (which stay, with their ids); a click writes.
        let words = Panel::new(Label::new(normal_prompt_words()).muted()).background(Paint::Background);
        let words = Pressable::new(words).no_highlight().on_click(|| Msg::FieldPressed(FieldId::Composer));
        tail = tail.placed(Place::Fill, Place::Center, words);
    }
    let line = Grid::new().sides(SIDE, SIDE).gap(1).pad(2.0, 0.0).col(Col::Fit, prompt_words(prompt)).col(Col::Fill(None), tail);
    Panel::new(column().child(Slot::new(spacer::<Msg>()).with_id(COMPOSER_EXTRAS)).child(line)).padding([0.0, 4.0, 0.0, 8.0]).boxed()
}
