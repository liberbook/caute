//! The Java `.properties` text format: reading it the way
//! `java.util.Properties.load(Reader)` does, and writing a compatible subset.

use std::collections::BTreeMap;

/// Parses properties text into a map. A key given twice keeps its last value,
/// as in Java. Never fails: a malformed `\u` escape is kept as written.
pub(crate) fn parse(text: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for line in logical_lines(text) {
        let (key, value) = split_key_value(&line);
        map.insert(key, value);
    }
    map
}

/// Writes one `key=value` line (with the line break) that [`parse`] and Java
/// read back unchanged.
pub(crate) fn write_entry(out: &mut String, key: &str, value: &str) {
    escape_into(out, key, true);
    out.push('=');
    escape_into(out, value, false);
    out.push('\n');
}

/// Joins continued lines and drops comments, blank lines and leading white
/// space. Escapes are still in place, so a later step can tell `\=` from `=`.
fn logical_lines(text: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current: Option<String> = None;
    // `\r\n` is one line break, not a break followed by an empty line (which
    // would end a continuation too early).
    let text = text.replace("\r\n", "\n");
    for raw in text.split(['\n', '\r']) {
        let natural = raw.trim_start_matches(is_blank);
        let mut line = match current.take() {
            // A continuation: the next line's leading white space is dropped,
            // and it is never treated as a comment.
            Some(started) => started,
            None => {
                if natural.is_empty() || natural.starts_with(['#', '!']) {
                    continue;
                }
                String::new()
            }
        };
        let trailing_backslashes = natural.chars().rev().take_while(|c| *c == '\\').count();
        if trailing_backslashes % 2 == 1 {
            line.push_str(&natural[..natural.len() - 1]);
            current = Some(line);
        } else {
            line.push_str(natural);
            lines.push(line);
        }
    }
    // The file ended inside a continuation.
    if let Some(line) = current {
        lines.push(line);
    }
    lines
}

fn is_blank(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\x0c')
}

/// The key ends at the first unescaped `=`, `:` or white space; the value is
/// what follows after optional white space, one optional `=` or `:`, and
/// optional white space again.
fn split_key_value(line: &str) -> (String, String) {
    let mut key_end = line.len();
    let mut escaped = false;
    for (index, c) in line.char_indices() {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == '=' || c == ':' || is_blank(c) {
            key_end = index;
            break;
        }
    }
    let rest = line[key_end..].trim_start_matches(is_blank);
    let rest = rest.strip_prefix(['=', ':']).unwrap_or(rest);
    let rest = rest.trim_start_matches(is_blank);
    (unescape(&line[..key_end]), unescape(rest))
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    // A `\uD83D`-style high surrogate waiting for its low half.
    let mut pending_high: Option<u32> = None;
    while let Some(c) = chars.next() {
        let mut unit: Option<u32> = None;
        let mut literal: Option<char> = None;
        if c != '\\' {
            literal = Some(c);
        } else {
            match chars.next() {
                Some('t') => literal = Some('\t'),
                Some('n') => literal = Some('\n'),
                Some('r') => literal = Some('\r'),
                Some('f') => literal = Some('\x0c'),
                Some('u') => {
                    let digits: String = chars.clone().take(4).collect();
                    match u32::from_str_radix(&digits, 16) {
                        Ok(value)
                            if digits.len() == 4
                                && digits.chars().all(|d| d.is_ascii_hexdigit()) =>
                        {
                            for _ in 0..4 {
                                chars.next();
                            }
                            unit = Some(value);
                        }
                        // Java refuses the whole file here; keeping the text
                        // loses nothing and lets the other keys be read.
                        _ => {
                            flush_surrogate(&mut out, &mut pending_high);
                            out.push_str("\\u");
                            continue;
                        }
                    }
                }
                Some(other) => literal = Some(other),
                None => {} // a lone backslash at the very end is dropped
            }
        }
        match (unit, literal) {
            (Some(value), _) => match (pending_high.take(), value) {
                (Some(high), 0xDC00..=0xDFFF) => {
                    let code = 0x10000 + ((high - 0xD800) << 10) + (value - 0xDC00);
                    out.push(char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER));
                }
                (previous, _) => {
                    if previous.is_some() {
                        out.push(char::REPLACEMENT_CHARACTER);
                    }
                    if (0xD800..=0xDBFF).contains(&value) {
                        pending_high = Some(value);
                    } else {
                        out.push(char::from_u32(value).unwrap_or(char::REPLACEMENT_CHARACTER));
                    }
                }
            },
            (None, Some(c)) => {
                flush_surrogate(&mut out, &mut pending_high);
                out.push(c);
            }
            (None, None) => {}
        }
    }
    flush_surrogate(&mut out, &mut pending_high);
    out
}

/// Half of a surrogate pair cannot be a Rust `char`; it becomes U+FFFD.
fn flush_surrogate(out: &mut String, pending_high: &mut Option<u32>) {
    if pending_high.take().is_some() {
        out.push(char::REPLACEMENT_CHARACTER);
    }
}

fn escape_into(out: &mut String, text: &str, is_key: bool) {
    for (index, c) in text.chars().enumerate() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\x0c' => out.push_str("\\f"),
            // In a value only a leading space would be lost on reading.
            ' ' if is_key || index == 0 => out.push_str("\\ "),
            '=' | ':' | '#' | '!' if is_key => {
                out.push('\\');
                out.push(c);
            }
            // Other control characters could not be told from line structure.
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get(text: &str, key: &str) -> Option<String> {
        parse(text).get(key).cloned()
    }

    #[test]
    fn plain_lines_comments_and_blank_lines() {
        let text = "#Mon Dec 21 11:59:02 CET 2026\n! other comment\n\n  \t\nA=1\nB = two words \n  C:3\nD 4\nE\n";
        let map = parse(text);
        assert_eq!(map.len(), 5);
        assert_eq!(map["A"], "1");
        // Trailing white space belongs to the value, leading does not.
        assert_eq!(map["B"], "two words ");
        assert_eq!(map["C"], "3");
        assert_eq!(map["D"], "4");
        assert_eq!(map["E"], "");
    }

    #[test]
    fn only_the_first_separator_splits() {
        assert_eq!(get("K=a=b:c", "K").as_deref(), Some("a=b:c"));
        assert_eq!(get("K = =x", "K").as_deref(), Some("=x"));
        assert_eq!(
            get("url=socks\\://h\\:9050", "url").as_deref(),
            Some("socks://h:9050")
        );
    }

    #[test]
    fn escapes_in_keys_and_values() {
        assert_eq!(get("a\\=b\\:c\\ d=v", "a=b:c d").as_deref(), Some("v"));
        assert_eq!(
            get("K=one\\ntwo\\ttab\\\\slash\\rcr\\fff", "K").as_deref(),
            Some("one\ntwo\ttab\\slash\rcr\x0cff")
        );
        // An unknown escape is the character itself.
        assert_eq!(get("K=\\q\\#\\!\\\"", "K").as_deref(), Some("q#!\""));
        // A value may start with an escaped space.
        assert_eq!(get("K=\\  x", "K").as_deref(), Some("  x"));
        // JSON as the classic app stores it.
        assert_eq!(
            get("P={\"host\"\\:\"localhost\",\"port\"\\:9050}", "P").as_deref(),
            Some("{\"host\":\"localhost\",\"port\":9050}")
        );
    }

    #[test]
    fn unicode_escapes_and_raw_utf8() {
        assert_eq!(get("K=\\u0416\\u00e9\\u4E2D", "K").as_deref(), Some("Жé中"));
        assert_eq!(get("K=\\uD83D\\uDE00!", "K").as_deref(), Some("😀!"));
        assert_eq!(
            get("K=Привет 😀 中文", "K").as_deref(),
            Some("Привет 😀 中文")
        );
        assert_eq!(get("Ключ=значение", "Ключ").as_deref(), Some("значение"));
    }

    #[test]
    fn broken_unicode_escapes_do_not_lose_the_file() {
        assert_eq!(get("K=\\u12\nL=ok", "L").as_deref(), Some("ok"));
        assert_eq!(get("K=\\u12zz", "K").as_deref(), Some("\\u12zz"));
        assert_eq!(get("K=\\uD83Dx", "K").as_deref(), Some("\u{FFFD}x"));
        assert_eq!(get("K=\\uDE00", "K").as_deref(), Some("\u{FFFD}"));
    }

    #[test]
    fn line_continuations() {
        let text = "K=one \\\n    two\\\n\tthree\nL=a\\\\\nM=b\\\\\\\n  c\n";
        let map = parse(text);
        assert_eq!(map["K"], "one twothree");
        // An even number of backslashes is not a continuation.
        assert_eq!(map["L"], "a\\");
        assert_eq!(map["M"], "b\\c");
    }

    #[test]
    fn a_continued_line_is_not_a_comment_and_may_end_the_file() {
        assert_eq!(get("K=a\\\n#b", "K").as_deref(), Some("a#b"));
        assert_eq!(get("K=a\\", "K").as_deref(), Some("a"));
    }

    #[test]
    fn all_line_endings_and_last_value_wins() {
        let map = parse("A=1\r\nB=2\rC=3\nA=4\r\nD=x\\\r\n  y\r\n");
        assert_eq!(map["D"], "xy");
        assert_eq!(map["A"], "4");
        assert_eq!(map["B"], "2");
        assert_eq!(map["C"], "3");
    }

    #[test]
    fn written_entries_read_back_unchanged() {
        let cases = [
            ("plain", "value"),
            ("key with = : # ! and space", " leading and trailing "),
            ("multi", "line one\nline two\r\n\ttabbed"),
            ("slashes", "C:\\dir\\file\\"),
            ("юникод", "😀 中文 \u{1}\u{7f}"),
            ("#hash", "!bang=#x"),
            ("empty", ""),
        ];
        let mut text = String::new();
        for (key, value) in cases {
            write_entry(&mut text, key, value);
        }
        let map = parse(&text);
        assert_eq!(map.len(), cases.len());
        for (key, value) in cases {
            assert_eq!(map.get(key).map(String::as_str), Some(value), "key {key:?}");
        }
    }
}
