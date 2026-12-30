//! Message text with formatting, already parsed.

/// Text as a sequence of spans, each with at most one format.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FormattedText(pub Vec<Span>);

/// A run of text with one format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub format: Format,
}

/// How a span is shown, or what it does when activated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Format {
    Plain,
    Bold,
    Italic,
    StrikeThrough,
    /// Inline code.
    Snippet,
    /// Hidden until the reader reveals it.
    Secret,
    Small,
    /// A named colour (`red`, `green`, `blue`, ...).
    Colored(String),
    /// A web link; `target` differs from the text for `[text](url)` links.
    Link { target: String },
    /// A SimpleX invitation, address, group or channel link.
    SimplexLink { target: String, kind: String },
    Email,
    Phone,
    /// `@name` of a group member.
    Mention { member: String },
    /// A bot command.
    Command { command: String },
}

impl FormattedText {
    /// Unformatted text as a single span.
    pub fn plain(text: impl Into<String>) -> Self {
        let text = text.into();
        if text.is_empty() {
            Self::default()
        } else {
            Self(vec![Span { text, format: Format::Plain }])
        }
    }

    /// The text without any formatting.
    pub fn to_plain(&self) -> String {
        self.0.iter().map(|span| span.text.as_str()).collect()
    }

    /// Every link in the text, in order.
    /// Every link with the text it is shown as: `Some(text)` when the visible
    /// text is not the target itself (`[text](target)`).
    pub fn links_shown(&self) -> impl Iterator<Item = (&str, Option<&str>)> {
        self.0.iter().filter_map(|span| match &span.format {
            Format::Link { target } | Format::SimplexLink { target, .. } => {
                Some((target.as_str(), (span.text != *target).then_some(span.text.as_str())))
            }
            _ => None,
        })
    }

    pub fn links(&self) -> impl Iterator<Item = &str> {
        self.0.iter().filter_map(|span| match &span.format {
            Format::Link { target } | Format::SimplexLink { target, .. } => Some(target.as_str()),
            _ => None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_round_trip_and_links() {
        assert_eq!(FormattedText::plain("").0.len(), 0);
        let text = FormattedText(vec![
            Span { text: "see ".into(), format: Format::Plain },
            Span { text: "here".into(), format: Format::Link { target: "https://example.org".into() } },
        ]);
        assert_eq!(text.to_plain(), "see here");
        assert_eq!(text.links().collect::<Vec<_>>(), ["https://example.org"]);
    }
}
