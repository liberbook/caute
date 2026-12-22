//! One row of the thread: the day line, the unread line, an event, or a
//! message as a flat block (avatar, `Name  13:04` once per run, the body),
//! at most 760 px wide; the current message on the band with an accent edge.
//!
//! Draws `Row`s as they come: times, sizes, names and the run are worded
//! and decided by the presentation layer.

use sx_presentation::conversation::{DayRule, DeliveryMark, MessageRow, Row};
use sx_presentation::KeyMode;
use sx_ui::draw::Align;
use sx_ui::{column, row, spacer, CrossAlign, Label, Paint, Panel, Place, Pressable, RichSpan, WidgetExt};

use super::attachment::{self, says_more_than_the_picture};
use super::parts::{between_rules, marked, Mark, SMALL};
use super::person::{self, Shape, AVATAR};
use super::text::text;
use crate::msg::Msg;
use crate::view::{boxed, Avatars, Pictures, W};

/// The widest a message block gets (logical pixels).
pub const MAX_WIDTH: f32 = 760.0;
/// Room between the thread's edges and its rows.
const EDGE: f32 = 10.0;

/// What drawing a row needs besides the row.
pub struct RowCx<'a> {
    pub pictures: &'a Pictures,
    pub avatars: &'a Avatars,
    /// Action letters are marked on files with vim keys.
    pub keys: KeyMode,
}

/// `Tue 22 Dec · 20h idle` between rules.
fn day(rule: &DayRule) -> W {
    let words = match &rule.idle {
        Some(idle) => format!("{} · {idle}", rule.short),
        None => rule.short.clone(),
    };
    Panel::new(boxed(between_rules(Label::new(words).size(SMALL).mono().muted()))).padding((EDGE + 8.0, 8.0)).boxed()
}

/// The first unread message is below this line.
fn unread(words: &str) -> W {
    Panel::new(boxed(between_rules(Label::new(words).size(SMALL).mono().bold().color(Paint::Accent)))).padding((EDGE + 8.0, 6.0)).boxed()
}

/// Something that happened: a centred dim italic line.
fn event(message: &MessageRow) -> W {
    let words = format!("{}  ·  {}", message.text.to_plain(), message.time);
    let label = Label::new(words).size(13.0).italic().muted().wrap().max_lines(3).align(Align::Center);
    let id = message.id;
    let line = Pressable::new(Panel::new(label).max_width(560.0)).no_highlight().on_context(move |at| Msg::MessageMenu(id, at));
    let mark = if message.selected { Mark::Band } else if message.marked { Mark::Picked } else { Mark::Plain };
    let line = marked(Panel::new(line).align_x(Place::Center), mark, [8.0, 3.0, 8.0, 3.0]);
    Panel::new(boxed(line)).padding((EDGE, 2.0)).boxed()
}

/// The colour of an author's name and initials: dim for the user's own.
fn ink(message: &MessageRow) -> Paint {
    if message.mine {
        Paint::Muted
    } else {
        person::colour(&message.author)
    }
}

/// `Name  13:04` and the marks that belong to the whole message.
fn header(message: &MessageRow) -> W {
    let mut line = row::<Msg>()
        .gap(8.0)
        .align(CrossAlign::Center)
        .child(Label::new(message.display_author()).bold().color(ink(message)))
        .child(Label::new(&message.time).size(SMALL).mono().muted());
    if let Some(timed) = &message.timed {
        line = line.child(Label::new(format!("⏱ {timed}")).size(SMALL).mono().muted());
    }
    line.boxed()
}

/// The dim marks after the text: the time of a later message of the run,
/// `edited`, the delivery tick.
fn trailing(message: &MessageRow) -> Vec<RichSpan> {
    let dim = |words: &str| RichSpan::new(words).color(Paint::Muted).size(12.0 / 14.0);
    let mut spans = Vec::new();
    if !message.run.starts() && message.show_time {
        spans.push(dim(&format!("  {}", message.time)));
    }
    if message.edited {
        spans.push(dim("  edited"));
    }
    match &message.delivery {
        DeliveryMark::None => {}
        DeliveryMark::Pending => spans.push(dim("  …")),
        DeliveryMark::Sent => spans.push(dim("  ✓")),
        DeliveryMark::Delivered => spans.push(dim("  ✓✓")),
        DeliveryMark::Failed(_) => spans.push(RichSpan::new("  ✗").color(Paint::Danger)),
    }
    spans
}

/// Everything under the header.
fn body(message: &MessageRow, cx: &RowCx<'_>) -> W {
    let id = message.id;
    let mut body = column::<Msg>().gap(4.0).align(CrossAlign::Stretch);
    if message.forwarded {
        body = body.child(Label::new("forwarded").size(13.0).italic().muted());
    }
    if let Some(quote) = &message.quote {
        let words = Label::new(format!("↳ {}: {}", quote.author, quote.text)).size(13.0).muted().max_lines(2).wrap();
        let line = Pressable::new(words).no_highlight();
        body = body.child(match quote.target {
            Some(target) => line.on_click(move || Msg::Do(sx_presentation::Intent::JumpTo(target))),
            None => line,
        });
    }
    if let Some(reason) = &message.deleted {
        body = body.child(Label::new(reason).size(13.0).italic().muted());
    }
    if let Some(reason) = &message.report {
        body = body.child(Label::new(format!("⚑ {reason}")).size(13.0).bold().color(Paint::Danger));
    }
    let picture = cx.pictures.borrow().get(&id).cloned();
    let shown = picture.is_some();
    if let Some(source) = picture {
        body = body.child_aligned(CrossAlign::Start, boxed(attachment::picture(message, source)));
    }
    if let Some((title, uri)) = &message.link {
        body = body.child(boxed(attachment::link_card(title, uri)));
    }
    let has_text = !message.text.0.is_empty();
    let marks = trailing(message);
    let mut marks_placed = false;
    if has_text {
        body = body.child(text(message, marks.clone()));
        marks_placed = true;
    }
    if let Some(file) = message.file.as_ref().filter(|file| !shown || says_more_than_the_picture(file)) {
        body = body.child(boxed(attachment::file_row(id, file, shown, cx.keys)));
    }
    if !marks_placed && !marks.is_empty() {
        body = body.child(sx_ui::RichText::<Msg>::new(marks));
    }
    if let DeliveryMark::Failed(_) = &message.delivery {
        body = body.child(Label::new(message.delivery.words()).size(SMALL).color(Paint::Danger).wrap().max_lines(3));
    }
    if !message.reactions.is_empty() {
        body = body.child_aligned(CrossAlign::Start, attachment::reactions(message));
    }
    body.boxed()
}

/// A message: the avatar and the header open its run; the rest of the run
/// keeps their indent.
fn block(message: &MessageRow, cx: &RowCx<'_>) -> W {
    let id = message.id;
    let starts = message.run.starts();
    let face: W = if starts {
        let image = cx.avatars.get(message.avatar.as_deref());
        person::avatar(message.display_author(), Shape::Person, ink(message), image).boxed()
    } else {
        Panel::new(spacer::<Msg>()).width(AVATAR).boxed()
    };
    let mut content = column::<Msg>().gap(4.0).align(CrossAlign::Stretch);
    if starts {
        content = content.child(boxed(header(message)));
    }
    content = content.child(boxed(body(message, cx)));
    let line = row::<Msg>().gap(10.0).align(CrossAlign::Start).child(boxed(face)).flex(1, content);
    let mark = if message.marked {
        Mark::Picked
    } else if message.selected {
        Mark::Current
    } else if message.found || message.mentions_me {
        Mark::Band
    } else {
        Mark::Plain
    };
    // A run reads as one block: room above its first message and below
    // its last, little between.
    let top = if starts { 6.0 } else { 1.0 };
    let bottom = if message.run.ends() { 6.0 } else { 1.0 };
    let shape = marked(line, mark, [6.0, top, 8.0, bottom]);
    let pressable = Pressable::new(boxed(shape))
        .no_highlight()
        .on_click(move || Msg::MessageClicked(id))
        .on_context(move |at| Msg::MessageMenu(id, at));
    let gap = if message.run.ends() { 2.0 } else { 0.0 };
    Panel::new(Panel::new(pressable).max_width(MAX_WIDTH)).padding([EDGE, 0.0, EDGE, gap]).boxed()
}

/// The widget of one row.
pub fn message_row(row: &Row, cx: &RowCx<'_>) -> W {
    match row {
        Row::Day(rule) => day(rule),
        Row::Unread(words) => unread(words),
        Row::Message(message) if message.event => event(message),
        Row::Message(message) => block(message, cx),
    }
}
