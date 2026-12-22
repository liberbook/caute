//! The text of a message as styled runs: formatting, links (opened through
//! `Intent::OpenLink`, which keeps the confirm rule), simplex links, hidden
//! text and the highlights of a search. The run splitting is the bubble
//! style's view code; the colours follow the soft palette.
//!
//! Draws only what the view model gives; must not parse or word anything.

use sx_domain::{Format, FormattedText};
use sx_presentation::conversation::MessageRow;
use sx_presentation::{Intent, MessageAction};
use sx_ui::{Paint, RichSpan, RichText};

use crate::msg::Msg;

/// What a click on a link of the text does.
#[derive(Debug, Clone)]
enum LinkTarget {
    /// The target and, when it differs, the text shown for it.
    Open(String, Option<String>),
    Simplex(String),
    /// Hidden text: show it.
    Reveal,
}

/// The named colours of formatted text, from the theme's person colours
/// (the soft palette has no others).
fn colour(name: &str) -> Option<Paint> {
    Some(match name {
        "red" => Paint::Danger,
        "green" => Paint::Accent,
        "blue" => Paint::Person(0),
        "magenta" => Paint::Person(1),
        "yellow" => Paint::Person(2),
        "cyan" => Paint::Link,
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
            Format::Secret => run.background(Paint::Band),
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
            spans.push(linked(RichSpan::new(dots).background(Paint::Band).color(Paint::Muted)));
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

/// The message's text, selectable, with `trailing` (the dim marks: ticks,
/// `edited`) after its last word.
pub fn text(message: &MessageRow, trailing: Vec<RichSpan>) -> RichText<Msg> {
    let (mut spans, links) = runs(&message.text, message.revealed, &message.matches);
    spans.extend(trailing);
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
