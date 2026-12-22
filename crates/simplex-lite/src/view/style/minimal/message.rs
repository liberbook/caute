//! One row of the conversation on the grid: `5ch time | 6ch name | rule |
//! text (≤ 84ch)`, a day rule (`── Tue 22 Dec · 20h idle ──`), the unread
//! line, or an event (a dim line in the text column). A message's lines
//! (forwarded, quote, picture, file, link, report, text with its marks,
//! reactions) all stand in the text column, so wrapping never reaches
//! under the time or the name; a run's later rows leave both blank.
//!
//! It draws the row it is given and turns clicks into `Msg`s; every word,
//! time and size comes from the view model.

use sx_presentation::conversation::{DayRule, DeliveryMark, MessageRow, Row};
use sx_presentation::Intent;
use sx_ui::{column, row, CrossAlign, Image, Label, Paint, Pressable, RichSpan, RichText, Separator, WidgetExt};

use super::file;
use super::grid::{Col, Grid, Lines};
use super::runs::{linked, runs, LinkTarget};
use crate::msg::Msg;
use crate::view::{boxed, Pictures, W};

/// The columns of a message row, in cells.
pub const TIME: u16 = 5;
pub const NAME: u16 = 6;
/// The widest the text column gets.
pub const TEXT: u16 = 84;
/// The thread's padding at the sides (the left one holds the marker).
pub const SIDE: u16 = 2;
/// How many text lines a picture's preview takes.
pub const PICTURE_LINES: u16 = 5;
/// The widest a preview gets, in logical pixels.
const PICTURE_WIDTH: f32 = 320.0;

/// A stable colour for an author: one of the theme's four people colours.
pub fn person(name: &str) -> Paint {
    // FNV-1a: the same name gets the same colour on every run.
    let hash = name.bytes().fold(0x811c_9dc5_u32, |hash, byte| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193));
    Paint::Person((hash % 4) as u8)
}

/// The text of a line, `id`'s links routed to their messages.
fn rich(spans: Vec<RichSpan>, links: Vec<LinkTarget>, row: &MessageRow) -> RichText<Msg> {
    let id = row.id;
    RichText::new(spans).selectable().on_link(move |index| match links.get(index as usize) {
        Some(target) => target.msg(id),
        None => Msg::MessageClicked(id),
    })
}

/// A dim line of the text column, with an optional click.
fn dim_line(text: impl Into<String>, target: Option<LinkTarget>, row: &MessageRow) -> RichText<Msg> {
    let mut links = Vec::new();
    let span = RichSpan::new(text);
    let span = match target {
        Some(target) => linked(span, Paint::Muted, target, &mut links),
        None => span.color(Paint::Muted),
    };
    rich(vec![span], links, row)
}

/// What trails the message's last line: timer, `edited`, the tick.
fn marks(message: &MessageRow) -> Vec<RichSpan> {
    let dim = |text: String| RichSpan::new(text).color(Paint::Muted);
    let mut spans = Vec::new();
    if let Some(timed) = &message.timed {
        spans.push(dim(format!(" {timed}")));
    }
    if message.edited {
        spans.push(dim(" edited".to_owned()));
    }
    match &message.delivery {
        DeliveryMark::None => {}
        DeliveryMark::Pending => spans.push(dim(" …".to_owned())),
        DeliveryMark::Sent => spans.push(dim(" ✓".to_owned())),
        DeliveryMark::Delivered => spans.push(dim(" ✓✓".to_owned())),
        DeliveryMark::Failed(_) => spans.push(RichSpan::new(" ✓").color(Paint::Danger).strike()),
    }
    spans
}

/// The lines of a message, all in its text column.
fn body(message: &MessageRow, pictures: &Pictures) -> W {
    let id = message.id;
    let mut lines = column::<Msg>().align(CrossAlign::Start);
    if message.forwarded {
        lines = lines.child(dim_line("forwarded", None, message));
    }
    if let Some(quote) = &message.quote {
        let target = quote.target.map(|target| LinkTarget::Do(Msg::Do(Intent::JumpTo(target))));
        lines = lines.child(dim_line(format!("↳ {}: {}", quote.author, quote.text), target, message).max_lines(1));
    }
    if let Some(reason) = &message.deleted {
        lines = lines.child(dim_line(reason.clone(), None, message));
    }
    if let Some(reason) = &message.report {
        lines = lines.child(Label::new(reason).color(Paint::Danger).bold());
    }
    if let Some(picture) = pictures.borrow().get(&id).cloned() {
        // A small preview on whole lines of the text column; a click shows it whole.
        // 13 px text at 1.6: 20.8 logical pixels a line; `Lines` keeps the height exact.
        let image = Image::new(picture).max_size(PICTURE_WIDTH, f32::from(PICTURE_LINES) * 20.8);
        let preview = Lines::new(PICTURE_LINES, image);
        let whole = message.picture.as_ref().is_some_and(|line| line.file.is_some() && !line.video);
        lines = lines.child(boxed(if whole {
            Pressable::new(preview).no_highlight().on_click(move || Msg::ShowPicture(id)).boxed()
        } else {
            preview.boxed()
        }));
    }
    let has_text = !message.text.0.is_empty();
    if let Some(line) = &message.file {
        let mut links = Vec::new();
        let mut spans = file::line(id, line, &mut links);
        if !has_text {
            spans.extend(marks(message));
        }
        lines = lines.child(rich(spans, links, message));
    }
    if let Some((title, uri)) = &message.link {
        let target = Some(LinkTarget::Open(uri.clone(), None));
        lines = lines.child(dim_line(format!("▸ {title}  {uri}"), target, message));
    }
    if has_text || message.file.is_none() {
        let mut links = Vec::new();
        let mut spans = runs(&message.text, message.revealed, &message.matches, &mut links);
        spans.extend(marks(message));
        let text = rich(spans, links, message);
        lines = lines.child(if message.deleted.is_some() { text.color(Paint::Muted) } else { text });
    }
    if let DeliveryMark::Failed(reason) = &message.delivery {
        lines = lines.child(Label::new(reason).color(Paint::Danger).wrap());
    }
    if !message.reactions.is_empty() {
        let mut links = Vec::new();
        let mut spans = Vec::new();
        for (index, chip) in message.reactions.iter().enumerate() {
            if index > 0 {
                spans.push(RichSpan::new("  "));
            }
            let words = format!("{} {}", chip.emoji, chip.count);
            let paint = if chip.mine { Paint::Accent } else { Paint::Muted };
            let target = LinkTarget::Do(Msg::Do(Intent::ReactWith { message: id, emoji: chip.emoji.clone() }));
            spans.push(linked(RichSpan::new(words), paint, target, &mut links));
        }
        lines = lines.child(rich(spans, links, message));
    }
    lines.boxed()
}

/// The band and the marker of a row: the current message, marked ones,
/// found ones and those that mention the user.
fn band(grid: Grid, message: &MessageRow) -> Grid {
    match (message.selected, message.marked, message.found || message.mentions_me) {
        (_, true, _) => grid.background(Paint::Selection).marker(0, Paint::Accent),
        (true, _, _) => grid.background(Paint::Band).marker(0, Paint::Accent),
        (false, false, true) => grid.marker(0, Paint::Accent),
        _ => grid,
    }
}

/// The columns of time and name: shown at the start of a run (the time
/// again where it changed), blank in its later rows.
fn lead(grid: Grid, message: &MessageRow, words: Option<(String, Paint)>) -> Grid {
    let grid = if message.run.starts() || message.show_time {
        grid.col(Col::Cells(TIME), Label::new(&message.time).muted())
    } else {
        grid.blank(TIME)
    };
    match words {
        Some((name, paint)) => grid.col_end(Col::Cells(NAME), Label::new(name).bold().color(paint)),
        None => grid.blank(NAME),
    }
}

/// A message: time, name, the rule and its lines.
fn message(message: &MessageRow, pictures: &Pictures) -> W {
    let id = message.id;
    Pressable::new(message_grid(message, pictures))
        .no_highlight()
        .on_click(move || Msg::MessageClicked(id))
        .on_context(move |at| Msg::MessageMenu(id, at))
        .boxed()
}

/// The grid of a message row: columns time, name, rule, text.
pub fn message_grid(message: &MessageRow, pictures: &Pictures) -> Grid {
    let name = message.run.starts().then(|| {
        if message.mine {
            ("me".to_owned(), Paint::Muted)
        } else {
            (message.author.clone(), person(&message.author))
        }
    });
    let grid = lead(Grid::new().sides(SIDE, SIDE), message, name).rule().col(Col::Fill(Some(TEXT)), boxed(body(message, pictures)));
    band(grid, message)
}

/// An event: its time, no name, a dim line in the text column.
fn event(message: &MessageRow) -> W {
    let id = message.id;
    let line = dim_line(message.text.to_plain(), None, message);
    let grid = lead(Grid::new().sides(SIDE, SIDE), message, None).rule().col(Col::Fill(Some(TEXT)), line);
    Pressable::new(band(grid, message))
        .no_highlight()
        .on_click(move || Msg::MessageClicked(id))
        .on_context(move |at| Msg::MessageMenu(id, at))
        .boxed()
}

/// Words between two rules across the thread.
fn rule_line(words: Vec<RichSpan>) -> W {
    let line = row::<Msg>()
        .gap(8.0)
        .align(CrossAlign::Center)
        .flex(1, Separator::horizontal())
        .child(RichText::<Msg>::new(words))
        .flex(1, Separator::horizontal());
    Grid::new().sides(SIDE, SIDE).pad(6.0, 6.0).col(Col::Fill(None), line).boxed()
}

fn day(rule: &DayRule) -> W {
    let mut words = vec![RichSpan::new(rule.short.clone()).color(Paint::Muted)];
    if let Some(idle) = &rule.idle {
        words.push(RichSpan::new(format!(" · {idle}")).color(Paint::Muted));
    }
    rule_line(words)
}

fn unread(words: &str) -> W {
    rule_line(vec![RichSpan::new(words).color(Paint::Accent).bold()])
}

/// The widget of one row.
pub fn message_row(row: &Row, pictures: &Pictures) -> W {
    match row {
        Row::Day(rule) => day(rule),
        Row::Unread(words) => unread(words),
        Row::Message(row) if row.event => event(row),
        Row::Message(row) => message(row, pictures),
    }
}
