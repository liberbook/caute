//! A message's formatted text as styled runs, shared by every style:
//! formatting, links (opened through `Intent::OpenLink`, which carries the
//! confirm rule), simplex links, hidden text and search highlights.
//!
//! The few choices a style makes (how a link, a code snippet or small text
//! looks; which palette slot "cyan" takes) come in an [`Ink`]. It draws the
//! text it is given; it parses no command and decides nothing about links.

use caute_domain::{Format, FormattedText, MessageId};
use caute_presentation::{Intent, MessageAction};
use caute_ui::{Paint, RichSpan, RichText};

use crate::msg::Msg;

/// How a style inks the formats that differ between styles.
#[derive(Debug, Clone, Copy)]
pub struct Ink {
    pub link: fn(RichSpan) -> RichSpan,
    pub code: fn(RichSpan) -> RichSpan,
    pub small: fn(RichSpan) -> RichSpan,
    /// The palette slot of the colour a message names "cyan".
    pub cyan: Paint,
}

impl Ink {
    /// The colours a message may name, as palette slots.
    fn colour(&self, name: &str) -> Option<Paint> {
        Some(match name {
            "red" => Paint::Danger,
            "green" => Paint::Accent,
            "blue" => Paint::Person(0),
            "magenta" => Paint::Person(1),
            "yellow" => Paint::Person(2),
            "cyan" => self.cyan,
            _ => return None,
        })
    }
}

/// A message's text as a selectable rich text whose links send their
/// messages; `trailing` (dim marks: ticks, `edited`) follows its last word.
pub fn message_text(text: &FormattedText, revealed: bool, marks: &[(usize, usize)], ink: &Ink, id: MessageId, trailing: Vec<RichSpan>) -> RichText<Msg> {
    let mut links = Vec::new();
    let mut spans = runs(text, revealed, marks, ink, &mut links);
    spans.extend(trailing);
    RichText::new(spans).selectable().on_link(move |index| match links.get(index as usize) {
        Some(target) => target.msg(id),
        None => Msg::MessageAction(id, MessageAction::Reveal),
    })
}

/// What a click on a link of the text does.
#[derive(Debug, Clone)]
pub enum LinkTarget {
    /// The target and, when it differs, the text shown for it.
    Open(String, Option<String>),
    Simplex(String),
    /// Hidden text: show it.
    Reveal,
    /// Something else of the line (a file key, a reaction, a quote).
    Do(Msg),
}

impl LinkTarget {
    /// The message a click on this link sends; `id` is the message's.
    pub fn msg(&self, id: MessageId) -> Msg {
        match self {
            Self::Open(target, shown) => Msg::Do(Intent::OpenLink { target: target.clone(), shown: shown.clone() }),
            Self::Simplex(target) => Msg::SimplexLink(target.clone()),
            Self::Reveal => Msg::MessageAction(id, MessageAction::Reveal),
            Self::Do(msg) => msg.clone(),
        }
    }
}

/// The text as styled runs, appending to `links` the targets of its
/// links. The byte ranges `marks` (of the plain text) get a highlight.
pub fn runs(text: &FormattedText, revealed: bool, marks: &[(usize, usize)], ink: &Ink, links: &mut Vec<LinkTarget>) -> Vec<RichSpan> {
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
            Format::Plain | Format::Email | Format::Phone => run,
            Format::Link { .. } | Format::SimplexLink { .. } => (ink.link)(run),
            Format::Bold => run.bold(),
            Format::Italic => run.italic(),
            Format::StrikeThrough => run.strike(),
            Format::Snippet | Format::Command { .. } => (ink.code)(run),
            Format::Secret => run.background(Paint::Band),
            Format::Small => (ink.small)(run),
            Format::Colored(name) => match ink.colour(name) {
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
    spans
}

/// A span in `paint` that does `target` when clicked, appended to `links`.
pub fn linked(span: RichSpan, paint: Paint, target: LinkTarget, links: &mut Vec<LinkTarget>) -> RichSpan {
    links.push(target);
    span.link(links.len() as u32 - 1).color(paint)
}
