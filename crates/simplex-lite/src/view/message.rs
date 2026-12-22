//! One row of the conversation: a date line, the "unread" line, an event,
//! or a message in its bubble.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use sx_domain::{Format, FormattedText, MessageId};
use sx_presentation::conversation::{DeliveryMark, FileLine, FileStage, Media, MessageRow, Row};
use sx_presentation::{Intent, MessageAction};
use sx_ui::draw::{Align, Color};
use sx_presentation::Density;
use sx_ui::{
    column, row, spacer, Avatar, Button, CrossAlign, Flex, Icon, IconView, Image, ImageSource, Label, Paint, Panel,
    Place, Pressable, ProgressBar, RichSpan, RichText, Separator, TrailingMeta, Widget, WidgetExt,
};

use super::{boxed, Avatars, W};
use crate::msg::Msg;
use crate::widgets::{BubbleWidth, Corner, Scrim, WidthRule};

/// Size of the small text: times, marks.
const SMALL: f32 = 11.5;
/// Room a bubble leaves on the side it is not on.
const OPPOSITE: f32 = 48.0;
/// Room at both edges of the pane.
const MARGIN: f32 = 14.0;
/// Diameter of a member's avatar beside messages, and the room after it.
const AVATAR: f32 = 28.0;
const AVATAR_GAP: f32 = 8.0;

/// Decoded-on-demand previews of the pictures in the open conversation.
pub type Pictures = Rc<RefCell<HashMap<MessageId, ImageSource>>>;

/// What a click on a link of the text does.
#[derive(Debug, Clone)]
enum LinkTarget {
    /// The target and, when it differs, the text shown for it.
    Open(String, Option<String>),
    Simplex(String),
    /// Hidden text: show it.
    Reveal,
}

fn colour(name: &str) -> Option<Paint> {
    Some(match name {
        "red" => Paint::Danger,
        "green" => Paint::Success,
        "blue" => Paint::Accent,
        "yellow" => Paint::Custom(Color::hex(0xB8860B)),
        "cyan" => Paint::Custom(Color::hex(0x1A9FB0)),
        "magenta" => Paint::Custom(Color::hex(0xC0409F)),
        _ => return None,
    })
}

/// The text as styled runs, with the targets of its links. The byte
/// ranges `marks` (of the plain text: search matches) get a highlight.
fn runs(text: &FormattedText, revealed: bool, marks: &[(usize, usize)]) -> (Vec<RichSpan>, Vec<LinkTarget>) {
    let mut links = Vec::new();
    let mut spans = Vec::new();
    let mut offset = 0;
    for span in &text.0 {
        let target = match &span.format {
            Format::Secret => Some(LinkTarget::Reveal),
            Format::Link { target } => Some(LinkTarget::Open(target.clone(), (span.text != *target).then(|| span.text.clone()))),
            Format::SimplexLink { target, .. } => Some(LinkTarget::Simplex(target.clone())),
            Format::Email => Some(LinkTarget::Open(format!("mailto:{}", span.text), None)),
            Format::Phone => Some(LinkTarget::Open(format!("tel:{}", span.text.replace(' ', "")), None)),
            _ => None,
        };
        let link = target.map(|target| {
            links.push(target);
            links.len() as u32 - 1
        });
        let style = |run: RichSpan| match &span.format {
            Format::Plain | Format::Email | Format::Phone | Format::Link { .. } | Format::SimplexLink { .. } => run,
            Format::Bold => run.bold(),
            Format::Italic => run.italic(),
            Format::StrikeThrough => run.strike(),
            Format::Snippet | Format::Command { .. } => run.code(),
            Format::Secret => run.background(Paint::Code),
            Format::Small => run.size(0.86).color(Paint::Muted),
            Format::Colored(name) => match colour(name) {
                Some(paint) => run.color(paint),
                None => run,
            },
            Format::Mention { .. } => run.bold().color(Paint::Accent),
        };
        let linked = |run: RichSpan| match link {
            Some(index) => run.link(index),
            None => run,
        };
        let (start, end) = (offset, offset + span.text.len());
        offset = end;
        if span.format == Format::Secret && !revealed {
            let dots = "•".repeat(span.text.chars().count().clamp(3, 12));
            spans.push(linked(RichSpan::new(dots).background(Paint::Code).color(Paint::Muted)));
            continue;
        }
        // Cut the span where highlights begin and end.
        let mut cuts = vec![start, end];
        for &(from, to) in marks {
            cuts.extend([from, to].into_iter().filter(|at| *at > start && *at < end && span.text.is_char_boundary(at - start)));
        }
        cuts.sort_unstable();
        cuts.dedup();
        for pair in cuts.windows(2) {
            let (from, to) = (pair[0], pair[1]);
            let run = style(RichSpan::new(&span.text[from - start..to - start]));
            let marked = marks.iter().any(|&(a, b)| a <= from && to <= b);
            spans.push(linked(if marked { run.background(Paint::Selection) } else { run }));
        }
    }
    (spans, links)
}

fn text(message: &MessageRow) -> RichText<Msg> {
    let (spans, links) = runs(&message.text, message.revealed, &message.matches);
    let id = message.id;
    let rich = RichText::new(spans).selectable().on_link(move |index| match links.get(index as usize) {
        Some(LinkTarget::Open(target, shown)) => Msg::Do(Intent::OpenLink { target: target.clone(), shown: shown.clone() }),
        Some(LinkTarget::Simplex(target)) => Msg::SimplexLink(target.clone()),
        Some(LinkTarget::Reveal) | None => Msg::MessageAction(id, MessageAction::Reveal),
    });
    if message.deleted.is_some() {
        rich.color(Paint::Muted)
    } else {
        rich
    }
}

fn centered(label: Label) -> Panel<Msg> {
    Panel::new(label.align(Align::Center)).align_x(Place::Center)
}

fn day(label: &str) -> W {
    let pill = Panel::new(Label::new(label).size(12.0).muted()).padding((12.0, 3.0)).background(Paint::Surface).radius(11.0);
    Panel::new(pill).align_x(Place::Center).padding((14.0, 5.0)).boxed()
}

fn unread(label: &str) -> W {
    let line = row::<Msg>()
        .gap(10.0)
        .align(CrossAlign::Center)
        .flex(1, Separator::horizontal())
        .child(Label::new(label).size(12.0).bold().color(Paint::Accent))
        .flex(1, Separator::horizontal());
    Panel::new(line).padding((14.0, 8.0)).boxed()
}

fn event(message: &MessageRow) -> W {
    let words = format!("{}  ·  {}", message.text.to_plain(), message.time);
    let label = Label::new(words).size(12.0).italic().muted().wrap().max_lines(3);
    let inner = Pressable::new(Panel::new(centered(label)).max_width(520.0)).no_highlight();
    let id = message.id;
    let inner = inner.on_context(move |at| Msg::MessageMenu(id, at));
    let fill = if message.selected || message.marked { Paint::SurfaceHover } else { Paint::None };
    Panel::new(inner).align_x(Place::Center).padding((14.0, 3.0)).background(fill).boxed()
}

fn media_icon(media: &Media) -> Icon {
    match media {
        Media::Image => Icon::Image,
        Media::Voice { .. } => Icon::Mic,
        Media::Video { .. } => Icon::Play,
        Media::File => Icon::File,
    }
}

/// Whether the file line has anything to say under a picture that is
/// shown: opening and saving are in the message's menu, as in the
/// classic app, so only receiving, progress and failure are left.
fn says_more_than_the_picture(file: &FileLine) -> bool {
    matches!(file.stage, FileStage::Running { .. } | FileStage::Failed(_))
        || file.actions.iter().any(|action| !matches!(action, MessageAction::OpenFile | MessageAction::SaveFile))
}

/// The file of a message: what it is, how far it got, what can be done.
/// Under a shown picture (`picture`) opening and saving are left out.
/// `trailing`: the message's time and ticks go on the size line.
fn file(id: MessageId, file: &FileLine, picture: bool, trailing: Option<W>) -> impl Widget<Msg> {
    let kind = match file.media.words() {
        words if words.is_empty() => words,
        words => format!("{words} · "),
    };
    let mut facts = column::<Msg>().gap(2.0).align(CrossAlign::Widest).child(Label::new(&file.name).bold());
    let state = match file.stage.words() {
        words if words.is_empty() => words,
        words => format!(" · {words}"),
    };
    if let FileStage::Running { percent } = &file.stage {
        facts = facts.child(Panel::new(ProgressBar::new(f32::from(*percent) / 100.0)).width(200.0));
    }
    let size = Label::new(format!("{kind}{}{state}", file.size)).size(12.0).muted();
    facts = match trailing {
        // The time goes on the size line, at the right, as on a text line.
        Some(meta) => facts.child(row::<Msg>().gap(12.0).align(CrossAlign::Center).flex(1, size).child(boxed(meta))),
        None => facts.child(size),
    };
    if let FileStage::Failed(reason) = &file.stage {
        facts = facts.child(Label::new(reason).size(12.0).color(Paint::Danger).wrap().max_lines(3));
    }
    let shown = |action: &&MessageAction| !(picture && matches!(action, MessageAction::OpenFile | MessageAction::SaveFile));
    if file.actions.iter().any(|action| shown(&action)) {
        let mut buttons = row::<Msg>().gap(6.0);
        for action in file.actions.iter().filter(shown) {
            let action = *action;
            let button = Button::new(action.label()).on_click(move || Msg::MessageAction(id, action));
            buttons = buttons.child(match action {
                MessageAction::ReceiveFile => button.with_icon(Icon::Download).primary(),
                _ => button,
            });
        }
        facts = facts.child_aligned(CrossAlign::Start, buttons.with_id(crate::msg::file_buttons(id)));
    }
    let icon = Panel::new(IconView::new(media_icon(&file.media)).color(Paint::Accent))
        .padding(6.0)
        .background(Paint::Background)
        .radius(8.0);
    row().gap(10.0).align(CrossAlign::Start).child(icon).child(facts)
}

/// Time, marks and the delivery tick. `time`: print the time (the flat
/// layout has a column for it). `paint`: the colour of the small text.
fn meta_with(message: &MessageRow, time: bool, paint: Paint) -> impl Widget<Msg> {
    let small = |text: &str| Label::new(text).size(SMALL).color(paint);
    let mut line = row::<Msg>().gap(4.0).align(CrossAlign::Center);
    if let Some(timed) = &message.timed {
        line = line.child(IconView::new(Icon::Clock).size(12.0).color(paint)).child(small(timed));
    }
    if message.edited {
        line = line.child(small("edited"));
    }
    if time {
        line = line.child(small(&message.time));
    }
    let tick = match &message.delivery {
        DeliveryMark::None => None,
        DeliveryMark::Pending => Some((Icon::Clock, paint, 12.0)),
        DeliveryMark::Sent => Some((Icon::Check, paint, 15.0)),
        DeliveryMark::Delivered => Some((Icon::DoubleCheck, Paint::Accent, 15.0)),
        DeliveryMark::Failed(_) => Some((Icon::Warning, Paint::Danger, 14.0)),
    };
    if let Some((icon, paint, size)) = tick {
        line = line.child(IconView::new(icon).size(size).color(paint));
    }
    line
}

/// Time, marks and the delivery tick: on the last line of the text.
fn meta(message: &MessageRow) -> impl Widget<Msg> {
    meta_with(message, true, Paint::Muted)
}

fn reactions(message: &MessageRow) -> impl Widget<Msg> {
    let mut line = row::<Msg>().gap(5.0);
    for chip in &message.reactions {
        let words = if chip.count > 1 { format!("{} {}", chip.emoji, chip.count) } else { chip.emoji.clone() };
        let fill = if chip.mine { Paint::Selection } else { Paint::Surface };
        // 2 px above and below keep the chip 24 px high: easy to hit.
        let pill = Panel::new(Label::new(words).size(12.5)).padding((8.0, 2.0)).background(fill).border(Paint::Border).radius(11.0);
        let (id, emoji) = (message.id, chip.emoji.clone());
        line = line.child(
            Pressable::new(pill)
                .no_highlight()
                .radius(11.0)
                .on_click(move || Msg::Do(Intent::ReactWith { message: id, emoji: emoji.clone() })),
        );
    }
    line
}

/// The colour of an author's name: the one of their avatar.
fn name_paint(name: &str) -> Paint {
    Paint::Themed { light: Avatar::text_color(name, false), dark: Avatar::text_color(name, true) }
}

fn quote_card(message: &MessageRow) -> Option<Pressable<Msg>> {
    let quote = message.quote.as_ref()?;
    let words = column::<Msg>()
        .gap(1.0)
        .align(CrossAlign::Start)
        .child(Label::new(&quote.author).size(12.0).bold().color(name_paint(&quote.author)))
        .child(Label::new(&quote.text).size(13.0).muted().wrap().max_lines(2));
    let card = Panel::new(words)
        .padding((8.0, 4.0))
        .background(Paint::Background)
        .radius(6.0);
    Some(match quote.target {
        Some(target) => Pressable::new(card).no_highlight().on_click(move || Msg::Do(Intent::JumpTo(target))),
        None => Pressable::new(card).no_highlight(),
    })
}

/// The picture of a message, opening in full on a click when its file is
/// here. `time`: the message's time in a pill over its corner.
fn picture_widget(message: &MessageRow, picture: ImageSource, max: (f32, f32), time: Option<W>) -> W {
    let id = message.id;
    let image = Image::new(picture).max_size(max.0, max.1).radius(8.0);
    let image: W = match time {
        Some(meta) => Corner::new(image, Scrim::new(boxed(meta))).boxed(),
        None => image.boxed(),
    };
    let whole = message.picture.as_ref().is_some_and(|line| line.file.is_some() && !line.video);
    if whole {
        Pressable::new(boxed(image))
            .no_highlight()
            .radius(8.0)
            .on_click(move || Msg::ShowPicture(id))
            .with_id(crate::msg::bubble_picture(id))
            .boxed()
    } else {
        image
    }
}

/// What goes into a message's body, in either layout.
struct Body {
    content: Flex<Msg>,
    /// The time and ticks found a place in the body.
    meta_placed: bool,
}

/// The parts of a message after its name: marks, quote, picture, file,
/// link card, report, text. `trailing` makes the time and ticks trail the
/// text, the file's size line or a caption-less picture; `None` leaves
/// them out (the caller puts them somewhere).
fn body(message: &MessageRow, pictures: &Pictures, compact: bool, trailing: &dyn Fn() -> Option<W>) -> Body {
    let id = message.id;
    let mut content = column::<Msg>().gap(3.0).align(CrossAlign::Widest);
    if message.forwarded {
        let mark = row::<Msg>()
            .gap(4.0)
            .align(CrossAlign::Center)
            .child(IconView::new(Icon::Reply).size(12.0).color(Paint::Muted))
            .child(Label::new("forwarded").size(12.0).italic().muted());
        content = content.child_aligned(CrossAlign::Start, mark);
    }
    if let Some(card) = quote_card(message) {
        content = if compact { content.child_aligned(CrossAlign::Start, Panel::new(card).max_width(520.0)) } else { content.child(card) };
    }
    if let Some(reason) = &message.deleted {
        let mark = row::<Msg>()
            .gap(5.0)
            .align(CrossAlign::Center)
            .child(IconView::new(Icon::Trash).size(13.0).color(Paint::Muted))
            .child(Label::new(reason).size(12.5).italic().muted());
        content = content.child_aligned(CrossAlign::Start, mark);
    }
    let has_text = !message.text.0.is_empty();
    let failed = matches!(message.delivery, DeliveryMark::Failed(_));
    let mut meta_placed = false;
    let picture = pictures.borrow().get(&id).cloned();
    let shown = picture.is_some();
    let file_row = message.file.as_ref().filter(|line| !shown || says_more_than_the_picture(line));
    if let Some(picture) = picture {
        // A picture alone carries its time over its corner.
        let alone = !has_text && file_row.is_none() && !failed && !compact;
        let time = if alone { trailing().map(|_| meta_with(message, true, Paint::Custom(Color::hex(0xF2F4F7))).boxed()) } else { None };
        meta_placed |= time.is_some();
        let max = if compact { (240.0, 180.0) } else { (340.0, 260.0) };
        content = content.child_aligned(CrossAlign::Start, boxed(picture_widget(message, picture, max, time)));
    }
    if let Some(line) = file_row {
        let time = if !has_text && !failed && !meta_placed { trailing() } else { None };
        meta_placed |= time.is_some();
        let row = file(id, line, shown, time);
        content = if compact { content.child_aligned(CrossAlign::Start, Panel::new(row).max_width(520.0)) } else { content.child(row) };
    }
    if let Some((title, uri)) = &message.link {
        let words = column::<Msg>()
            .gap(2.0)
            .align(CrossAlign::Start)
            .child(Label::new(title).bold())
            .child(Label::new(uri).size(12.0).color(Paint::Link));
        // The card shows its address, which is where it leads.
        let target = uri.clone();
        let card = Panel::new(words).padding((10.0, 6.0)).background(Paint::Background).radius(8.0);
        content = content.child_aligned(
            CrossAlign::Start,
            Pressable::new(card).no_highlight().on_click(move || Msg::Do(Intent::OpenLink { target: target.clone(), shown: None })),
        );
    }
    if let Some(reason) = &message.report {
        let mark = row::<Msg>()
            .gap(5.0)
            .align(CrossAlign::Center)
            .child(IconView::new(Icon::Warning).size(13.0).color(Paint::Danger))
            .child(Label::new(reason).size(12.5).bold().color(Paint::Danger));
        content = content.child_aligned(CrossAlign::Start, mark);
    }
    if has_text {
        match (failed, trailing()) {
            (false, Some(time)) => {
                let mut line = TrailingMeta::new(text(message), boxed(time));
                if compact {
                    line = line.gap(6.0).follow();
                }
                content = content.child(line);
                meta_placed = true;
            }
            _ => content = content.child_aligned(CrossAlign::Start, text(message)),
        }
    }
    if let DeliveryMark::Failed(reason) = &message.delivery {
        content = content.child_aligned(CrossAlign::Start, Label::new(reason).size(12.0).color(Paint::Danger).wrap().max_lines(3));
    }
    Body { content, meta_placed }
}

/// A message in its bubble. The time and ticks trail the last line of the
/// text (or the file's size line, or sit over a picture's corner); the
/// author's name opens a run in a group, beside the member's avatar; a run
/// is drawn tight, runs apart.
fn bubble(message: &MessageRow, pictures: &Pictures, avatars: &Avatars) -> W {
    let id = message.id;
    let mut head = column::<Msg>().gap(3.0).align(CrossAlign::Widest);
    if let Some(sender) = &message.sender {
        head = head.child_aligned(CrossAlign::Start, Label::new(sender).size(12.5).bold().color(name_paint(sender)));
    }
    let Body { content, meta_placed } = body(message, pictures, false, &|| Some(meta(message).boxed()));
    let mut content = head.child(content);
    if !meta_placed {
        content = content.child_aligned(CrossAlign::End, meta(message));
    }

    let fill = if message.mine { Paint::BubbleSent } else { Paint::BubbleReceived };
    let mut shape = Panel::new(content).padding((10.0, 5.0)).background(fill).radius(12.0);
    if message.found || message.mentions_me {
        shape = shape.border(Paint::Accent);
    }
    let pressable = Pressable::new(shape)
        .no_highlight()
        .radius(12.0)
        .on_click(move || Msg::MessageClicked(id))
        .on_context(move |at| Msg::MessageMenu(id, at));
    // Bubbles keep clear of the far side, so whose message it is reads
    // even in a narrow window; a share of the pane, capped, otherwise.
    let taken = MARGIN * 2.0 + OPPOSITE + if message.member { AVATAR + AVATAR_GAP } else { 0.0 };
    let pressable = WidthRule::new(pressable, BubbleWidth::DEFAULT, taken);
    let side = if message.mine { CrossAlign::End } else { CrossAlign::Start };
    let mut stack = column::<Msg>().gap(2.0).align(CrossAlign::Start).child_aligned(side, pressable);
    if !message.reactions.is_empty() {
        stack = stack.child_aligned(side, reactions(message));
    }
    let fill = match (message.marked, message.selected) {
        (true, _) => Paint::Selection,
        (false, true) => Paint::SurfaceHover,
        (false, false) => Paint::None,
    };
    // Room between runs, little inside one.
    let top = if message.run.starts() { 6.0 } else { 1.0 };
    let (left, right) = if message.mine { (MARGIN + OPPOSITE, MARGIN) } else { (MARGIN, MARGIN + OPPOSITE) };
    let padding = [left, top, right, 1.0];
    if message.member {
        // A member's face once per run, beside its first message (where
        // the name is); the rest of the run keeps the same indent.
        let face = if message.run.starts() {
            Panel::new(Avatar::new(&message.author).size(AVATAR).image(avatars.get(message.avatar.as_deref())))
        } else {
            Panel::new(spacer::<Msg>()).width(AVATAR)
        };
        let body = row::<Msg>().gap(AVATAR_GAP).align(CrossAlign::Start).child(face).flex(1, stack);
        return Panel::new(body).padding(padding).background(fill).boxed();
    }
    Panel::new(stack).padding(padding).background(fill).boxed()
}

/// A message as a flat line (compact density): `time  name  text`, the
/// name and time once per run (the time again when the minute changes),
/// own messages as a muted "you" with the ticks after the text.
fn flat_line(message: &MessageRow, pictures: &Pictures) -> W {
    let id = message.id;
    const TIME: f32 = 40.0;
    const NAME: f32 = 76.0;
    let clock = if message.run.starts() || message.show_time { message.time.as_str() } else { "" };
    // Muted text does not contrast enough with the selection fill.
    let small = if message.marked { Paint::Text } else { Paint::Muted };
    let time = Panel::new(Label::new(clock).size(SMALL).color(small)).padding([0.0, 2.0, 0.0, 0.0]).width(TIME);
    let name = if message.run.starts() {
        let paint = if message.mine { small } else { name_paint(&message.author) };
        Panel::new(Label::new(&message.author).size(13.0).bold().color(paint).align(Align::End)).padding([0.0, 1.0, 0.0, 0.0]).width(NAME)
    } else {
        Panel::new(spacer::<Msg>()).width(NAME)
    };
    // No time here: it has its column. Marks and ticks trail the text.
    let marks = message.timed.is_some() || message.edited || message.delivery != DeliveryMark::None;
    let trailing = || marks.then(|| meta_with(message, false, small).boxed());
    let Body { mut content, meta_placed } = body(message, pictures, true, &trailing);
    if marks && !meta_placed {
        content = content.child_aligned(CrossAlign::Start, meta_with(message, false, small));
    }
    if !message.reactions.is_empty() {
        content = content.child_aligned(CrossAlign::Start, reactions(message));
    }
    let line = row::<Msg>().gap(10.0).align(CrossAlign::Start).child(time).child(name).flex(1, Panel::new(content).max_width(720.0));
    let fill = match (message.marked, message.selected, message.found || message.mentions_me) {
        (true, ..) => Paint::Selection,
        (false, true, _) => Paint::SurfaceHover,
        (false, false, true) => Paint::Surface,
        _ => Paint::None,
    };
    let top = if message.run.starts() { 4.0 } else { 1.0 };
    Pressable::new(Panel::new(line).padding([MARGIN, top, MARGIN, 1.0]).background(fill))
        .no_highlight()
        .on_click(move || Msg::MessageClicked(id))
        .on_context(move |at| Msg::MessageMenu(id, at))
        .boxed()
}

/// The widget of one row.
pub fn message_row(row: &Row, pictures: &Pictures, avatars: &Avatars, density: Density) -> W {
    match row {
        Row::Day(label) => day(label),
        Row::Unread(label) => unread(label),
        Row::Message(message) if message.event => event(message),
        Row::Message(message) if density == Density::Compact => flat_line(message, pictures),
        Row::Message(message) => bubble(message, pictures, avatars),
    }
}

/// A picture over the whole window: as large as fits, never larger than
/// it is. A click beside it closes it; the picture itself sits in `slot`
/// so that the whole one can take the preview's place once it is read.
pub fn picture_layer(picture: ImageSource, slot: sx_ui::Id) -> W {
    let mut holder = sx_ui::Slot::new(sx_ui::spacer::<Msg>()).with_id(slot);
    holder.set_boxed(picture_view(picture));
    let backdrop = Panel::new(holder).align(Place::Center, Place::Center).padding(16.0);
    Pressable::new(backdrop).no_highlight().on_click(|| Msg::ClosePicture).boxed()
}

/// The picture inside [`picture_layer`]; a click on it keeps it open.
pub fn picture_view(picture: ImageSource) -> W {
    let image = Image::new(picture).max_size(100_000.0, 100_000.0).radius(6.0);
    Pressable::new(image).no_highlight().on_click(|| Msg::Wake).boxed()
}

#[cfg(test)]
mod tests {
    use super::*;
    use sx_presentation::conversation::RunPosition;
    use sx_ui::draw::{FixedFonts, Size, Theme};
    use sx_ui::{Constraints, LayoutCx};

    fn message(text: &str, run: RunPosition, sender: Option<&str>) -> MessageRow {
        MessageRow {
            id: MessageId(1),
            mine: false,
            author: "dana".to_owned(),
            run,
            show_time: true,
            member: sender.is_some(),
            avatar: None,
            sender: sender.map(str::to_owned),
            time: "12:34".to_owned(),
            event: false,
            text: FormattedText::plain(text),
            link: None,
            report: None,
            quote: None,
            file: None,
            reactions: Vec::new(),
            delivery: DeliveryMark::None,
            edited: false,
            deleted: None,
            forwarded: false,
            timed: None,
            mentions_me: false,
            unread: false,
            revealed: false,
            selected: false,
            marked: false,
            found: false,
            matches: Vec::new(),
            picture: None,
            actions: Vec::new(),
        }
    }

    fn laid_out(row: &Row, width: i32, density: Density) -> (W, Size) {
        // FixedFonts: 7 px per character, 20 px lines at 14 px.
        let (fonts, theme) = (FixedFonts, Theme::light());
        let mut cx = LayoutCx { fonts: &fonts, theme: &theme };
        let mut widget = message_row(row, &Pictures::default(), &Avatars::default(), density);
        let size = widget.layout(&mut cx, Constraints::loose(Size::new(width, 10_000)));
        (widget, size)
    }

    fn height(message: MessageRow, width: i32) -> i32 {
        laid_out(&Row::Message(message), width, Density::Comfortable).1.h
    }

    #[test]
    fn a_one_line_message_is_one_line_high() {
        // One text line (20) + bubble padding (2 × 5) + run spacing (1 + 1).
        assert_eq!(height(message("ok", RunPosition::Middle, None), 600), 32);
        // Opening a run adds the gap between runs, not a line.
        assert_eq!(height(message("ok", RunPosition::First, None), 600), 37);
        // Only a full last line sends the time to a line of its own (+16).
        let full = "x".repeat(55);
        assert_eq!(height(message(&full, RunPosition::Middle, None), 600), 48);
        // The name opens a member's run, beside the avatar: one line more.
        assert!(height(message("ok", RunPosition::First, Some("dana")), 600) > 37);
    }

    #[test]
    fn the_bubble_takes_a_share_of_the_pane_capped_and_clear_of_the_far_side() {
        let rule = BubbleWidth::DEFAULT;
        // (pane, room left after margins and the far-side clearance)
        let room = |pane: i32| pane - 28 - 48;
        assert_eq!(rule.limit(420, room(420), 1.0), 294, "70 %");
        assert_eq!(rule.limit(600, room(600), 1.0), 420);
        assert_eq!(rule.limit(900, room(900), 1.0), 630);
        assert_eq!(rule.limit(1400, room(1400), 1.0), 640, "capped");
        assert_eq!(rule.limit(1400, room(1400), 2.0), 980, "the cap is logical pixels");
        // Very narrow: the far side stays clear even when 70 % would not.
        assert_eq!(rule.limit(100, room(100), 1.0), 24);
    }

    #[test]
    fn a_long_message_wraps_to_the_width_rule_and_rewraps_when_the_pane_changes() {
        let row = Row::Message(message(&"word ".repeat(400), RunPosition::Middle, None));
        let h = |pane| laid_out(&row, pane, Density::Comfortable).1.h;
        // The height is a function of the width alone, and narrower means taller.
        assert_eq!(h(900), h(900));
        assert!(h(420) > h(600) && h(600) > h(900));
        // Above the cap the bubble no longer widens.
        assert_eq!(h(1400), h(2000));
    }

    #[test]
    fn compact_lines_are_flat_and_short() {
        let row = Row::Message(message("ok", RunPosition::Middle, None));
        let flat = laid_out(&row, 600, Density::Compact).1.h;
        let bubble = laid_out(&row, 600, Density::Comfortable).1.h;
        assert!(flat < bubble, "{flat} < {bubble}");
        assert_eq!(flat, 22);
    }
}
