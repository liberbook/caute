//! The composer: what is being answered or changed, the attachment, the
//! names offered for a mention, the text and the send button.

use sx_presentation::composer::ComposerView;
use sx_presentation::Intent;
use sx_ui::draw::Align;
use sx_ui::{
    column, row, spacer, Button, CrossAlign, Icon, IconView, Label, Paint, Panel, Pressable, Slot, TextInput,
    WidgetExt,
};

use crate::view::W;
use crate::msg::{FieldId, Msg, COMPOSER, COMPOSER_EXTRAS, SEND, TIMER};
use crate::widgets::Watch;

/// What goes into the composer's slot when nothing can be written: why,
/// and a button for what the chat waits for (joining a group).
pub fn disabled(reason: &str, prompt: Option<&(String, Intent)>) -> W {
    let mut words = column::<Msg>().gap(8.0).padding((16.0, 12.0)).align(CrossAlign::Center);
    if !reason.is_empty() {
        words = words.child(Label::new(reason).muted().wrap().align(Align::Center));
    }
    if let Some((label, intent)) = prompt {
        let intent = intent.clone();
        words = words.child(Button::new(label).primary().on_click(move || Msg::Do(intent.clone())));
    }
    words.boxed()
}

/// The lines above the text field.
pub fn extras(view: &ComposerView) -> W {
    let mut lines = column::<Msg>();
    if let Some((names, selected)) = &view.mention {
        let mut popup = column::<Msg>().padding((8.0, 4.0));
        for (index, name) in names.iter().enumerate() {
            let fill = if index == *selected { Paint::SurfaceHover } else { Paint::None };
            let entry = Panel::new(Label::new(format!("@{name}"))).padding((8.0, 4.0)).background(fill).radius(6.0);
            popup = popup.child(Pressable::new(entry).radius(6.0).on_click(move || Msg::Mention(index)));
        }
        lines = lines.child(popup);
    }
    if let Some(banner) = &view.banner {
        let mut words = column::<Msg>().gap(1.0).child(Label::new(&banner.title).size(12.5).bold().color(Paint::Accent));
        if !banner.text.is_empty() {
            words = words.child(Label::new(&banner.text).size(13.0).muted());
        }
        let line = row()
            .gap(8.0)
            .padding([14.0, 8.0, 10.0, 0.0])
            .align(CrossAlign::Center)
            .child(Panel::empty().width(3.0).height(30.0).background(Paint::Accent).radius(1.5))
            .flex(1, words)
            .child(Button::icon(Icon::Close).on_click(|| Msg::Do(Intent::CancelComposerMode)));
        lines = lines.child(line);
    }
    if let Some(attachment) = &view.attachment {
        let line = row()
            .gap(8.0)
            .padding([14.0, 8.0, 10.0, 0.0])
            .align(CrossAlign::Center)
            .child(IconView::new(Icon::Attach).size(16.0).color(Paint::Accent))
            .flex(1, Label::new(attachment))
            .child(Button::icon(Icon::Close).on_click(|| Msg::Do(Intent::RemoveAttachment)));
        lines = lines.child(line);
    }
    lines.boxed()
}

/// The timer button: a clock, with the chosen lifetime beside it.
pub fn timer(view: &ComposerView) -> W {
    match &view.timer {
        Some(timer) => Button::new(timer).with_icon(Icon::Clock).flat().on_click(|| Msg::Do(Intent::ShowTimerMenu)).boxed(),
        None => Button::icon(Icon::Clock).on_click(|| Msg::Do(Intent::ShowTimerMenu)).boxed(),
    }
}

/// The composer of a chat one can write in: built once, then changed
/// through the ids of its parts.
pub fn area(view: &ComposerView) -> W {
    let field = TextInput::area()
        .placeholder("Message")
        .lines(1, 8)
        .submit_on_enter()
        .text_value(&view.text)
        .on_change(|_| Msg::Text(FieldId::Composer))
        .with_id(COMPOSER);
    let line = row()
        .gap(6.0)
        .padding((10.0, 10.0))
        .align(CrossAlign::End)
        .child(Button::icon(Icon::Attach).on_click(|| Msg::Do(Intent::ShowAttach)))
        .flex(1, Watch::new(field, || Msg::FieldPressed(FieldId::Composer)))
        .child(Slot::new(spacer::<Msg>()).with_id(TIMER))
        .child(Button::new(view.action).with_icon(Icon::ArrowUp).primary().on_click(|| Msg::Send).with_id(SEND));
    column().child(Slot::new(spacer::<Msg>()).with_id(COMPOSER_EXTRAS)).child(line).boxed()
}
