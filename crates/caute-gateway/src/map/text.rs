//! Formatted message text.

use caute_domain::{Format, FormattedText, Span};
use caute_wire::model as wire;

/// The spans the core parsed, or the plain text when it found no formatting.
pub fn formatted(spans: Option<&[wire::FormattedText]>, plain: &str) -> FormattedText {
    match spans {
        Some(spans) if !spans.is_empty() => FormattedText(spans.iter().map(span).collect()),
        _ => FormattedText::plain(plain),
    }
}

fn span(span: &wire::FormattedText) -> Span {
    let mut text = span.text.clone();
    let format = match &span.format {
        None => Format::Plain,
        Some(format) => match format {
            wire::Format::Bold => Format::Bold,
            wire::Format::Italic => Format::Italic,
            wire::Format::StrikeThrough => Format::StrikeThrough,
            wire::Format::Snippet => Format::Snippet,
            wire::Format::Secret => Format::Secret,
            wire::Format::Small => Format::Small,
            wire::Format::Colored { color } => Format::Colored(color.clone()),
            wire::Format::Uri => Format::Link { target: span.text.clone() },
            wire::Format::HyperLink { show_text, link_uri } => {
                if let Some(shown) = show_text {
                    text.clone_from(shown);
                }
                Format::Link { target: link_uri.clone() }
            }
            wire::Format::SimplexLink { show_text, link_type, simplex_uri } => {
                if let Some(shown) = show_text {
                    text.clone_from(shown);
                }
                Format::SimplexLink { target: simplex_uri.clone(), kind: link_type.clone() }
            }
            wire::Format::Command { command_str } => Format::Command { command: command_str.clone() },
            wire::Format::Mention { member_name } => Format::Mention { member: member_name.clone() },
            wire::Format::Email => Format::Email,
            wire::Format::Phone => Format::Phone,
            // A format from a newer core: the text is still shown.
            wire::Format::Unknown(_) => Format::Plain,
        },
    };
    Span { text, format }
}

/// The result of the core's markdown parser for `text`.
pub fn parsed(json: &str, text: &str) -> FormattedText {
    let parsed = serde_json::from_str::<wire::ParsedMarkdown>(json).unwrap_or_default();
    formatted(parsed.formatted_text.as_deref(), text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::fixtures::fixture;

    #[test]
    fn parsed_markdown_becomes_spans() {
        let text = parsed(fixture!("parse_markdown"), "ignored");
        assert_eq!(text.to_plain(), "hello bold italic code @alice secret");
        assert_eq!(text.0[1], Span { text: "bold".into(), format: Format::Bold });
        assert_eq!(text.0[5].format, Format::Snippet);
        assert_eq!(text.0[7].format, Format::Mention { member: "alice".into() });
        assert_eq!(text.0[9].format, Format::Secret);
    }

    #[test]
    fn text_without_formatting_stays_plain() {
        assert_eq!(parsed("{}", "just text"), FormattedText::plain("just text"));
        assert_eq!(parsed("not json", "x"), FormattedText::plain("x"));
        assert_eq!(formatted(Some(&[]), ""), FormattedText::default());
    }

    #[test]
    fn links_keep_their_target_and_shown_text() {
        let spans: Vec<wire::FormattedText> = serde_json::from_str(
            r#"[{"format":{"type":"uri"},"text":"https://a.example"},
                {"format":{"type":"hyperLink","showText":"here","linkUri":"https://b.example"},"text":"[here](https://b.example)"},
                {"format":{"type":"simplexLink","linkType":"contact","simplexUri":"simplex:/contact#x","smpHosts":["s"]},"text":"https://s/a#x"},
                {"format":{"type":"colored","color":"red"},"text":"r"},
                {"format":{"type":"sparkle"},"text":"new"}]"#,
        )
        .unwrap();
        let text = formatted(Some(&spans), "");
        assert_eq!(text.links().collect::<Vec<_>>(), ["https://a.example", "https://b.example", "simplex:/contact#x"]);
        assert_eq!(text.0[1].text, "here");
        assert_eq!(text.0[2].format, Format::SimplexLink { target: "simplex:/contact#x".into(), kind: "contact".into() });
        assert_eq!(text.0[3].format, Format::Colored("red".into()));
        assert_eq!(text.0[4], Span { text: "new".into(), format: Format::Plain });
    }
}
