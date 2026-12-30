//! The composer: a bordered box under the thread with `+` (attach), the
//! message field, the timer and `Send ↵`; above it the lines of what is
//! answered or changed, the attachment, mention names and slash-command
//! hints; in vim's NORMAL mode the "press i to write" line in its place.
//!
//! Draws the `ComposerView`; must not parse commands or decide what can be
//! sent.

use caute_presentation::composer::ComposerView;
use caute_presentation::Intent;
use caute_ui::draw::Align;
use caute_ui::{
    column, key_cap, row, spacer, Button, CrossAlign, Icon, Label, Paint, Panel, Place, Pressable, Slot, Stack, TextInput,
    WidgetExt,
};

use super::parts::{radius, SMALL};
use super::super::Prompt;
use crate::msg::{FieldId, Msg, COMPOSER, COMPOSER_EXTRAS, SEND, TIMER};
use crate::view::{boxed, W};
use crate::widgets::Watch;

/// Margins of the box: `4px 18px 12px`.
const MARGIN: [f32; 4] = [18.0, 4.0, 18.0, 12.0];

/// The bordered box around a composer line.
fn boxed_line(line: impl caute_ui::Widget<Msg> + 'static) -> Panel<Msg> {
    Panel::new(line).padding((12.0, 6.0)).border(Paint::Rule).radius(radius(8.0))
}

/// The composer's place when nothing can be written: why, and a button
/// for what the chat waits for (connecting, joining).
pub fn disabled(reason: &str, prompt: Option<&(String, Intent)>) -> W {
    let mut words = column::<Msg>().gap(8.0).padding((18.0, 12.0)).align(CrossAlign::Center);
    if !reason.is_empty() {
        words = words.child(Label::new(reason).size(13.0).muted().wrap().align(Align::Center));
    }
    if let Some((label, intent)) = prompt {
        let intent = intent.clone();
        words = words.child(Button::new(label).primary().on_click(move || Msg::Do(intent.clone())));
    }
    words.boxed()
}

/// A dim line above the box with a close button: the banner and the
/// attachment.
fn extra_line(title: Option<&str>, text: &str, close: Intent) -> W {
    let mut words = row::<Msg>().gap(8.0).align(CrossAlign::Center);
    if let Some(title) = title {
        words = words.child(Label::new(title).size(13.0).bold().color(Paint::Accent));
    }
    words = words.flex(1, Label::new(text).size(13.0).muted().max_lines(1));
    let line = words.child(Button::icon(Icon::Close).on_click(move || Msg::Do(close.clone())));
    Panel::new(line).padding([MARGIN[0] + 4.0, 2.0, MARGIN[2], 0.0]).boxed()
}

/// The lines above the box.
pub fn extras(view: &ComposerView) -> W {
    let mut lines = column::<Msg>();
    if let Some((names, selected)) = &view.mention {
        let mut popup = column::<Msg>().padding([MARGIN[0], 4.0, MARGIN[2], 0.0]);
        for (index, name) in names.iter().enumerate() {
            let fill = if index == *selected { Paint::Band } else { Paint::None };
            let entry = Panel::new(Label::new(format!("@{name}")).size(13.0)).padding((8.0, 3.0)).background(fill).radius(radius(4.0));
            popup = popup.child(Pressable::new(entry).radius(radius(4.0)).on_click(move || Msg::Mention(index)));
        }
        lines = lines.child(popup);
    }
    if let Some(hint) = &view.commands {
        let mut names = row::<Msg>().gap(12.0);
        for (index, name) in hint.names.iter().enumerate() {
            let label = Label::new(name).size(SMALL).mono();
            names = names.child(if index == hint.selected { label.bold().color(Paint::Accent) } else { label.muted() });
        }
        let mut block = column::<Msg>().gap(2.0).padding([MARGIN[0] + 4.0, 4.0, MARGIN[2], 0.0]).child(names);
        if let Some((usage, what)) = &hint.usage {
            block = block.child(
                row::<Msg>()
                    .gap(10.0)
                    .child(Label::new(usage).size(SMALL).mono())
                    .flex(1, Label::new(what).size(SMALL).muted().max_lines(2).wrap()),
            );
        }
        lines = lines.child(block);
    }
    if let Some(banner) = &view.banner {
        lines = lines.child(boxed(extra_line(Some(&banner.title), &banner.text, Intent::CancelComposerMode)));
    }
    if let Some(attachment) = &view.attachment {
        lines = lines.child(boxed(extra_line(Some("+"), attachment, Intent::RemoveAttachment)));
    }
    lines.boxed()
}

/// The timer: the chosen lifetime as a dim word, or a quiet clock.
pub fn timer(view: &ComposerView) -> W {
    match &view.timer {
        Some(timer) => {
            let words = Label::new(format!("⏱ {timer}")).size(SMALL).mono().muted();
            Pressable::new(Panel::new(words).padding((4.0, 2.0))).on_click(|| Msg::Do(Intent::ShowTimerMenu)).boxed()
        }
        None => Button::icon(Icon::Clock).on_click(|| Msg::Do(Intent::ShowTimerMenu)).boxed(),
    }
}

/// The composer of a chat one can write in: built once, then changed
/// through the ids of its parts.
pub fn area(view: &ComposerView, prompt: &Prompt) -> W {
    let field = TextInput::area()
        .bare()
        .placeholder("Message")
        .lines(1, 8)
        .submit_on_enter()
        .text_value(&view.text)
        .on_change(|_| Msg::Text(FieldId::Composer))
        .on_caret(|| Msg::Text(FieldId::Composer))
        .on_mark(Msg::MarkMenu)
        .on_menu(|| Msg::ComposerMenu)
        .with_id(COMPOSER);
    let plus = Pressable::new(Panel::new(Label::new("+").size(16.0).mono().muted()).padding((4.0, 0.0)))
        .radius(radius(4.0))
        .on_click(|| Msg::Do(Intent::ShowAttach));
    let send = row::<Msg>()
        .gap(2.0)
        .align(CrossAlign::Center)
        .child(Button::new(view.action).flat().ink(Paint::Accent).on_click(|| Msg::Send).with_id(SEND))
        .child(key_cap("↵"));
    let line = row()
        .gap(10.0)
        .align(CrossAlign::Center)
        .child(plus)
        .flex(1, Watch::new(field, || Msg::FieldPressed(FieldId::Composer)))
        .child(Slot::new(spacer::<Msg>()).with_id(TIMER))
        .child(send);
    // Full width, own height: a filling child would take the whole pane.
    let mut boxed_field = Stack::new().placed(Place::Fill, Place::Start, boxed_line(line));
    if prompt.vim_normal && view.text.is_empty() {
        // Vim NORMAL with nothing written: the design's prompt lies over the
        // field (which stays, with its ids); a click on it writes.
        let hint = Pressable::new(boxed(vim_hint())).no_highlight().on_click(|| Msg::FieldPressed(FieldId::Composer));
        boxed_field = boxed_field.placed(Place::Fill, Place::Center, hint);
    }
    column()
        .child(Slot::new(spacer::<Msg>()).with_id(COMPOSER_EXTRAS))
        .child(Panel::new(boxed_field).padding(MARGIN))
        .boxed()
}

/// What stands in the composer's place in vim's NORMAL mode.
pub fn vim_hint() -> W {
    let words = |text: &str| Label::new(text).muted();
    let line = row::<Msg>()
        .gap(4.0)
        .align(CrossAlign::Center)
        .child(Label::new("❯").size(13.0).mono().bold().color(Paint::Accent))
        .child(words(" press"))
        .child(key_cap("i"))
        .child(words("to write,"))
        .child(key_cap("/"))
        .child(words("to search,"))
        .child(key_cap(":"))
        .child(words("for commands"));
    // Over the field's own box: inset by its border, the field's words
    // hidden under the background.
    Panel::new(Panel::new(line).padding((11.0, 4.0)).background(Paint::Background)).padding((1.0, 0.0)).boxed()
}
