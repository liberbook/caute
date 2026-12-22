//! What a message carries besides its text, in the flat language: the
//! bordered file row (with its actions, the vim letter marked on them, and
//! the transfer's progress), the inline picture, the link card and the
//! reaction chips.
//!
//! The actions come from the view model (`FileLine::actions`); this module
//! never decides what may be done with a file.

use sx_domain::MessageId;
use sx_presentation::conversation::{FileLine, FileStage, MessageRow};
use sx_presentation::keymode::file_letter;
use sx_presentation::{Intent, KeyMode, MessageAction};
use sx_ui::{
    row, CrossAlign, Image, ImageSource, Label, Paint, Panel, Pressable, ProgressBar, RichSpan, RichText, Widget,
    WidgetExt,
};

use super::parts::{radius, SMALL};
use super::wrappers::Inert;
use crate::msg::{self, Msg};
use crate::view::W;

/// The short word of a file action as the design writes it.
///
/// Stop-gap: the presentation layer has only the long labels ("Receive
/// file"); see the report (`MessageAction::short_label` wanted there).
fn word(action: MessageAction) -> String {
    match action {
        MessageAction::OpenFile => "Open".to_owned(),
        MessageAction::SaveFile => "Save".to_owned(),
        MessageAction::ReceiveFile => "Get".to_owned(),
        MessageAction::CancelFile => "Stop".to_owned(),
        other => other.label().split_whitespace().next().unwrap_or_default().to_owned(),
    }
}

/// One action: `Open` with standard keys; `open` with the letter
/// underlined with vim keys. Getting a file is the one to do: accent, bold.
fn action_word(action: MessageAction, keys: KeyMode) -> RichText<Msg> {
    let hot = action == MessageAction::ReceiveFile;
    let ink = if hot { Paint::Accent } else { Paint::Muted };
    let style = |span: RichSpan| {
        let span = span.color(ink).size(13.0 / 14.0);
        if hot {
            span.bold()
        } else {
            span
        }
    };
    let mut spans = Vec::new();
    if action == MessageAction::CancelFile {
        spans.push(style(RichSpan::new("× ")));
    }
    let word = word(action);
    match (keys, file_letter(action)) {
        (KeyMode::Vim, Some(letter)) => {
            let word = word.to_lowercase();
            match word.find(letter) {
                Some(at) => {
                    let end = at + letter.len_utf8();
                    spans.push(style(RichSpan::new(&word[..at])));
                    let letter = style(RichSpan::new(&word[at..end])).underline();
                    spans.push(if hot { letter } else { letter.color(Paint::Text) });
                    spans.push(style(RichSpan::new(&word[end..])));
                }
                None => spans.push(style(RichSpan::new(word))),
            }
        }
        (KeyMode::Vim, None) => spans.push(style(RichSpan::new(word.to_lowercase()))),
        (KeyMode::Standard, _) => spans.push(style(RichSpan::new(word))),
    }
    RichText::new(spans.into_iter().filter(|span| !span.text.is_empty()).collect())
}

/// Opening and saving a shown picture are in the message's menu; the file
/// row under a picture has something to say only while it moves or failed,
/// or when it can be received.
pub fn says_more_than_the_picture(file: &FileLine) -> bool {
    matches!(file.stage, FileStage::Running { .. } | FileStage::Failed(_))
        || file.actions.iter().any(|action| !matches!(action, MessageAction::OpenFile | MessageAction::SaveFile))
}

/// The bordered file row: `▸ name … size open save`, `↓ name size get`,
/// or with a transfer running a thin bar, its percent and `× stop`.
pub fn file_row(id: MessageId, file: &FileLine, picture: bool, keys: KeyMode) -> W {
    let receivable = file.actions.contains(&MessageAction::ReceiveFile);
    let glyph = Label::new(if receivable { "↓" } else { "▸" }).size(SMALL).mono().muted();
    let mut line = row::<Msg>()
        .gap(8.0)
        .align(CrossAlign::Center)
        .child(glyph)
        .flex(1, Label::new(&file.name).size(12.5).mono().max_lines(1));
    let kind = file.media.words();
    if !kind.is_empty() {
        line = line.child(Label::new(kind).size(SMALL).muted());
    }
    match &file.stage {
        FileStage::Running { percent } => {
            let bar = Panel::new(ProgressBar::new(f32::from(*percent) / 100.0)).width(90.0);
            line = line.child(bar).child(Label::new(file.stage.words()).size(SMALL).mono().color(Paint::Accent));
        }
        FileStage::Failed(_) => line = line.child(Label::new(file.stage.words()).size(SMALL).mono().color(Paint::Danger)),
        stage => {
            let words = stage.words();
            if !words.is_empty() {
                line = line.child(Label::new(words).size(SMALL).mono().muted());
            }
        }
    }
    line = line.child(Label::new(&file.size).size(SMALL).mono().muted());
    let shown = |action: &&MessageAction| !(picture && matches!(action, MessageAction::OpenFile | MessageAction::SaveFile));
    let mut actions = row::<Msg>().gap(12.0).align(CrossAlign::Center);
    for action in file.actions.iter().filter(shown) {
        let action = *action;
        let word = Pressable::new(Inert::new(action_word(action, keys).boxed())).no_highlight().on_click(move || Msg::MessageAction(id, action));
        actions = actions.child(word);
    }
    line = line.child(actions.with_id(msg::file_buttons(id)));
    let mut whole = sx_ui::column::<Msg>().gap(3.0).child(line);
    if let FileStage::Failed(reason) = &file.stage {
        whole = whole.child(Label::new(reason).size(SMALL).color(Paint::Danger).wrap().max_lines(3));
    }
    Panel::new(whole).padding((10.0, 5.0)).border(Paint::Rule).radius(radius(6.0)).boxed()
}

/// The picture of a message, inline, opening whole on a click when its
/// file is here.
pub fn picture(message: &MessageRow, source: ImageSource) -> W {
    let id = message.id;
    let image = Image::new(source).max_size(360.0, 280.0).radius(8.0);
    let whole = message.picture.as_ref().is_some_and(|line| line.file.is_some() && !line.video);
    if whole {
        Pressable::new(image)
            .no_highlight()
            .radius(radius(8.0))
            .on_click(move || Msg::ShowPicture(id))
            .with_id(msg::bubble_picture(id))
            .boxed()
    } else {
        image.boxed()
    }
}

/// A link's preview: its title and address in a bordered row, opening the
/// address (through the confirm rule of `OpenLink`).
pub fn link_card(title: &str, uri: &str) -> W {
    let words = sx_ui::column::<Msg>()
        .gap(1.0)
        .child(Label::new(title).bold().max_lines(2).wrap())
        .child(Label::new(uri).size(SMALL).mono().color(Paint::Link).max_lines(1));
    let card = Panel::new(words).padding((10.0, 5.0)).border(Paint::Rule).radius(radius(6.0));
    let target = uri.to_owned();
    Pressable::new(card)
        .no_highlight()
        .on_click(move || Msg::Do(Intent::OpenLink { target: target.clone(), shown: None }))
        .boxed()
}

/// The reactions under the body: small ruled chips, on the band when the
/// user is among those who reacted.
pub fn reactions(message: &MessageRow) -> impl Widget<Msg> {
    let mut line = row::<Msg>().gap(6.0);
    for chip in &message.reactions {
        let mut words = Label::new(&chip.emoji).size(12.5);
        if chip.count > 1 {
            words = Label::new(format!("{} {}", chip.emoji, chip.count)).size(12.5);
        }
        let fill = if chip.mine { Paint::Band } else { Paint::None };
        let edge = if chip.mine { Paint::Accent } else { Paint::Rule };
        let pill = Panel::new(words).padding((7.0, 1.0)).background(fill).border(edge).radius(radius(6.0));
        let (id, emoji) = (message.id, chip.emoji.clone());
        line = line.child(
            Pressable::new(pill)
                .no_highlight()
                .radius(radius(6.0))
                .on_click(move || Msg::Do(Intent::ReactWith { message: id, emoji: emoji.clone() })),
        );
    }
    line
}
