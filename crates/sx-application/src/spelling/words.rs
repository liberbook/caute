//! What is a word worth checking in a message being written.
//!
//! A message is prose with things in it that are not: links, mentions,
//! commands, code, names of files. Marking those would teach people to
//! ignore the marks, so whatever does not look like prose is left out.

use std::ops::Range;

use super::language::Script;

/// Words longer than this are not checked: nobody writes them, and the
/// compounding rules of some dictionaries take exponential time on them
/// (<https://github.com/helix-editor/spellbook/issues/22>).
pub const LONGEST: usize = 30;

/// Joins letters into one word when it stands between them.
fn is_joiner(ch: char) -> bool {
    matches!(ch, '\'' | '\u{2019}' | '-' | '\u{2010}' | '\u{2011}')
}

pub(super) fn is_hyphen(ch: char) -> bool {
    matches!(ch, '-' | '\u{2010}' | '\u{2011}')
}

fn is_combining(ch: char) -> bool {
    matches!(ch as u32, 0x300..=0x36F | 0x483..=0x489 | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF)
}

/// Whether a run of letters is one a dictionary can judge.
fn judgeable(word: &str) -> bool {
    let letters = word.chars().filter(|ch| ch.is_alphabetic()).count();
    // One letter is an initial or a variable; all capitals an abbreviation
    // (`PDF`, `PDFs`) or shouting. Accents typed as separate characters are not how the
    // dictionaries spell them.
    let capitals = word.strip_suffix('s').map_or(word, |stem| stem.trim_end_matches(is_joiner));
    let shouted = capitals.chars().any(char::is_uppercase) && !capitals.chars().any(char::is_lowercase);
    let strange = word.chars().any(|ch| ch.is_numeric() || is_combining(ch));
    letters >= 2 && word.chars().count() <= LONGEST && !shouted && !strange
}

/// A piece of text between spaces that is no prose: a link, an address, a
/// mention, a command or path, a dotted or underscored name, a hashtag.
fn is_no_prose(chunk: &str) -> bool {
    let inner = |mark: char| {
        chunk.match_indices(mark).any(|(at, _)| {
            let ascii = |ch: Option<char>| ch.is_some_and(|ch| ch.is_ascii_alphanumeric());
            ascii(chunk[..at].chars().next_back()) && ascii(chunk[at + mark.len_utf8()..].chars().next())
        })
    };
    let bare = chunk.trim_start_matches(['(', '[', '"', '\'', '«', '“', '*', '!']);
    let lower = bare.get(..8).unwrap_or(bare).to_ascii_lowercase();
    chunk.contains("://")
        || chunk.contains('@')
        || ["www.", "simplex:", "mailto:", "~/", "./", "../"].iter().any(|start| lower.starts_with(start))
        || (bare.starts_with('/') && bare[1..].starts_with(char::is_alphanumeric))
        || (bare.starts_with('#') && bare.matches('#').count() == 1 && bare[1..].starts_with(char::is_alphanumeric))
        || inner('.')
        || inner('_')
}

/// The words of one prose chunk that starts at `base` of the text.
fn words_of(chunk: &str, base: usize, out: &mut Vec<Range<usize>>) {
    let mut start = None;
    let mut chars = chunk.char_indices().peekable();
    while let Some((at, ch)) = chars.next() {
        let part = ch.is_alphanumeric() || is_combining(ch);
        let next_part = chars.peek().is_some_and(|(_, next)| next.is_alphanumeric());
        if part || (start.is_some() && is_joiner(ch) && next_part) {
            start.get_or_insert(at);
            if chars.peek().is_some() {
                continue;
            }
        }
        let end = if part { at + ch.len_utf8() } else { at };
        if let Some(start) = start.take() {
            let word = &chunk[start..end];
            let one_script = word.contains(is_hyphen) || Script::of_word(word).is_some_and(|script| script != Script::Other);
            if one_script && judgeable(word) {
                out.push(base + start..base + end);
            }
        }
    }
}

/// The words of a message to check, in order. Never overlapping, each at
/// least two letters.
pub fn words(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut at = 0;
    let mut fresh = true;
    while let Some(ch) = text[at..].chars().next() {
        let rest = &text[at..];
        if ch.is_whitespace() {
            at += ch.len_utf8();
            fresh = true;
        } else if ch == '`' {
            // Code, to its closing mark; one not closed yet is being
            // written and goes to the end of the line.
            let line = rest.find('\n').unwrap_or(rest.len());
            at += rest[1..line].find('`').map_or(line, |close| close + 2);
            fresh = false;
        } else if fresh && rest.starts_with("@'") {
            // A mention of a name with spaces.
            let line = rest.find('\n').unwrap_or(rest.len());
            at += rest[2..line].find('\'').map_or(line, |close| close + 3);
            fresh = false;
        } else {
            let end = rest.find(|ch: char| ch.is_whitespace() || ch == '`').unwrap_or(rest.len());
            if !is_no_prose(&rest[..end]) {
                words_of(&rest[..end], at, &mut out);
            }
            at += end;
            fresh = false;
        }
    }
    out
}

/// The parts of a hyphenated word that can be judged by themselves; none
/// for a word without a hyphen.
pub(super) fn parts(word: &str) -> Vec<Range<usize>> {
    if !word.contains(is_hyphen) {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut start = 0;
    for (at, ch) in word.char_indices().filter(|(_, ch)| is_hyphen(*ch)).chain([(word.len(), ' ')]) {
        if judgeable(&word[start..at]) {
            out.push(start..at);
        }
        start = (at + ch.len_utf8()).min(word.len());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str) -> Vec<&str> {
        words(text).into_iter().map(|range| &text[range]).collect()
    }

    #[test]
    fn prose_is_split_into_words() {
        assert_eq!(found("Hello, wrold! It isn't (so) bad…"), ["Hello", "wrold", "It", "isn't", "so", "bad"]);
        assert_eq!(found("L’amico dell'acqua, po' di pane"), ["L’amico", "dell'acqua", "po", "di", "pane"]);
        assert_eq!(found("привет, wrold"), ["привет", "wrold"]);
        assert_eq!(found("two\nlines\tand tabs"), ["two", "lines", "and", "tabs"]);
        assert_eq!(found("a well-known кто-то - dash -- end-"), ["well-known", "кто-то", "dash", "end"]);
        assert_eq!(found("'quoted' ''"), ["quoted"]);
        assert!(found("").is_empty() && found("  \n ").is_empty() && found("!?… 👍🏽 —").is_empty());
    }

    #[test]
    fn links_addresses_and_mentions_are_left_out() {
        assert_eq!(found("see https://exmaple.org/pathh?q=wrod now"), ["see", "now"]);
        assert_eq!(found("(www.exmaple.org) exmaple.org simplex:/contact#abc ok"), ["ok"]);
        assert_eq!(found("mail bbo@exmaple.org or mailto:xyzzy"), ["mail", "or"]);
        assert_eq!(found("hi @krol and @'Krol Bzz' there"), ["hi", "and", "there"]);
        assert_eq!(found("[lnk](https://a.b)"), [""; 0]);
    }

    #[test]
    fn commands_paths_and_names_are_left_out() {
        assert_eq!(found("type /opne or look in ~/dcos or ./srcc"), ["type", "or", "look", "in", "or"]);
        assert_eq!(found("main.rs snake_caze #rustlangg and/or"), ["and", "or"]);
        assert_eq!(found("привет.как дела"), ["привет", "как", "дела"], "a missing space, not a name");
    }

    #[test]
    fn code_and_markup() {
        assert_eq!(found("run `crago biuld` then"), ["run", "then"]);
        assert_eq!(found("open `crago biuld\nnext"), ["open", "next"], "code being written");
        // `#hidden` alone looks like a hashtag; the rest is checked.
        assert_eq!(found("*bold* _slanted_ ~gone~ #hidden words# !1 red!"), ["bold", "slanted", "gone", "words", "red"]);
        assert_eq!(found("``"), [""; 0]);
    }

    #[test]
    fn digits_capitals_initials_and_long_words_are_left_out() {
        assert_eq!(found("COVID-19 3D mp3 x86 2nd NASA USA's PDFs J a I ok As"), ["ok"]);
        let long = "a".repeat(LONGEST);
        assert_eq!(found(&long), [long.as_str()]);
        assert!(found(&"a".repeat(LONGEST + 1)).is_empty());
        assert!(found("cafe\u{301}").is_empty(), "a separate accent cannot be judged");
        assert!(found("приvет 漢字かな").is_empty(), "mixed or unknown scripts");
    }

    #[test]
    fn hyphenated_words_have_parts() {
        let of = |word: &'static str| parts(word).into_iter().map(|range| &word[range]).collect::<Vec<_>>();
        assert_eq!(of("web-сайт"), ["web", "сайт"]);
        assert_eq!(of("USB-кабель"), ["кабель"]);
        assert_eq!(of("e-mail"), ["mail"]);
        assert!(of("plain").is_empty());
    }
}
