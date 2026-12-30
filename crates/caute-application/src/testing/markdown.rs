//! A small part of the core's message markdown, enough to show every format.

use caute_domain::{Format, FormattedText, Span};

const COLOURS: [&str; 6] = ["red", "green", "blue", "yellow", "cyan", "magenta"];

fn paired(mark: char) -> Option<Format> {
    Some(match mark {
        '*' => Format::Bold,
        '_' => Format::Italic,
        '~' => Format::StrikeThrough,
        '`' => Format::Snippet,
        '#' => Format::Secret,
        _ => return None,
    })
}

/// A word that is a format of its own: a link or a mention.
fn word_format(word: &str) -> Option<Format> {
    if word.starts_with("simplex:/") || word.starts_with("https://simplex.chat/") {
        let kind = if word.contains("invitation") { "invitation" } else { "contact" };
        Some(Format::SimplexLink { target: word.to_owned(), kind: kind.to_owned() })
    } else if word.starts_with("https://") || word.starts_with("http://") {
        Some(Format::Link { target: word.to_owned() })
    } else if word.len() > 1 && word.starts_with('@') {
        Some(Format::Mention { member: word[1..].trim_end_matches([',', '.', '!', '?']).to_owned() })
    } else {
        None
    }
}

/// Splits `text` into formatted spans.
pub fn parse(text: &str) -> FormattedText {
    let mut spans: Vec<Span> = Vec::new();
    let mut plain = String::new();
    let flush = |plain: &mut String, spans: &mut Vec<Span>| {
        if !plain.is_empty() {
            spans.push(Span { text: std::mem::take(plain), format: Format::Plain });
        }
    };
    let mut rest = text;
    let mut at_word_start = true;
    while let Some(first) = rest.chars().next() {
        if at_word_start {
            // `!1 red text!`
            let colour = rest.strip_prefix('!').and_then(|r| {
                let digit = r.chars().next()?.to_digit(10)? as usize;
                let body = r.get(1..)?.strip_prefix(' ')?;
                let end = body.find('!')?;
                (digit >= 1 && digit <= COLOURS.len() && end > 0).then(|| (COLOURS[digit - 1], &body[..end], end + 4))
            });
            if let Some((colour, body, used)) = colour {
                flush(&mut plain, &mut spans);
                spans.push(Span { text: body.to_owned(), format: Format::Colored(colour.to_owned()) });
                rest = &rest[used..];
                at_word_start = false;
                continue;
            }
            if let Some(format) = paired(first) {
                let body = &rest[first.len_utf8()..];
                let line_end = body.find('\n').unwrap_or(body.len());
                if let Some(end) = body[..line_end].find(first).filter(|end| *end > 0 && !body.starts_with(' ')) {
                    flush(&mut plain, &mut spans);
                    spans.push(Span { text: body[..end].to_owned(), format });
                    rest = &body[end + first.len_utf8()..];
                    at_word_start = false;
                    continue;
                }
            }
            let word_end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            if let Some(format) = word_format(&rest[..word_end]) {
                // Punctuation after a mention stays outside it.
                let used = match &format {
                    Format::Mention { member } => member.len() + 1,
                    _ => word_end,
                };
                flush(&mut plain, &mut spans);
                spans.push(Span { text: rest[..used].to_owned(), format });
                rest = &rest[used..];
                at_word_start = false;
                continue;
            }
        }
        plain.push(first);
        at_word_start = first.is_whitespace();
        rest = &rest[first.len_utf8()..];
    }
    flush(&mut plain, &mut spans);
    FormattedText(spans)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_are_found_and_the_text_is_kept() {
        let text = parse("hi *bold* and _it_ `x = 1` #pin# !1 hot! https://a.b @bob, bye");
        let formats: Vec<_> = text.0.iter().filter(|s| s.format != Format::Plain).map(|s| (&*s.text, &s.format)).collect();
        assert_eq!(formats[0], ("bold", &Format::Bold));
        assert_eq!(formats[1], ("it", &Format::Italic));
        assert_eq!(formats[2], ("x = 1", &Format::Snippet));
        assert_eq!(formats[3], ("pin", &Format::Secret));
        assert_eq!(formats[4], ("hot", &Format::Colored("red".into())));
        assert_eq!(formats[5], ("https://a.b", &Format::Link { target: "https://a.b".into() }));
        assert_eq!(formats[6], ("@bob", &Format::Mention { member: "bob".into() }));
        assert!(text.to_plain().ends_with("@bob, bye"));
    }

    #[test]
    fn unpaired_marks_stay_plain() {
        assert_eq!(parse("2 * 3 and snake_case"), FormattedText::plain("2 * 3 and snake_case"));
        assert_eq!(parse("multi\nline").to_plain(), "multi\nline");
    }
}
