//! Where a caret may stand in a string: grapheme cluster and word
//! boundaries. A cluster is what a reader takes for one character - a
//! letter with its accents, an emoji with its skin tone, a family joined
//! by zero-width joiners, a flag - and the caret never lands inside one.

use std::ops::Range;

use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};

/// The largest char boundary not after `offset`.
pub fn floor_char_boundary(text: &str, offset: usize) -> usize {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

/// The cluster boundary after `offset` (the text's length at the end).
pub fn next_boundary(text: &str, offset: usize) -> usize {
    let offset = floor_char_boundary(text, offset);
    let mut cursor = GraphemeCursor::new(offset, text.len(), true);
    cursor.next_boundary(text, 0).ok().flatten().unwrap_or(text.len())
}

/// The cluster boundary before `offset` (0 at the start).
pub fn prev_boundary(text: &str, offset: usize) -> usize {
    let offset = floor_char_boundary(text, offset);
    let mut cursor = GraphemeCursor::new(offset, text.len(), true);
    cursor.prev_boundary(text, 0).ok().flatten().unwrap_or(0)
}

/// `offset` moved back to a cluster boundary if it is inside a cluster.
pub fn snap_to_boundary(text: &str, offset: usize) -> usize {
    let offset = floor_char_boundary(text, offset);
    let mut cursor = GraphemeCursor::new(offset, text.len(), true);
    if cursor.is_boundary(text, 0).unwrap_or(true) {
        offset
    } else {
        prev_boundary(text, offset)
    }
}

/// The clusters of a string with their byte offsets.
pub fn clusters(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.grapheme_indices(true)
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Class {
    Space,
    Word,
    Other,
}

fn class(cluster: &str) -> Class {
    match cluster.chars().next() {
        Some(ch) if ch.is_whitespace() => Class::Space,
        Some(ch) if ch.is_alphanumeric() || ch == '_' => Class::Word,
        _ => Class::Other,
    }
}

/// Where Ctrl+Right goes: past any white space, then to the end of the
/// word (or run of punctuation) that follows.
pub fn next_word(text: &str, offset: usize) -> usize {
    let offset = snap_to_boundary(text, offset);
    let mut run = None;
    for (start, cluster) in text[offset..].grapheme_indices(true) {
        let kind = class(cluster);
        match run {
            None if kind == Class::Space => {}
            None => run = Some(kind),
            Some(current) if current != kind => return offset + start,
            Some(_) => {}
        }
    }
    text.len()
}

/// Where Ctrl+Left goes: back over any white space, then to the start of
/// the word (or run of punctuation) before it.
pub fn prev_word(text: &str, offset: usize) -> usize {
    let offset = snap_to_boundary(text, offset);
    let mut run = None;
    for (start, cluster) in text[..offset].grapheme_indices(true).rev() {
        let kind = class(cluster);
        match run {
            None if kind == Class::Space => {}
            None => run = Some(kind),
            Some(current) if current != kind => return start + cluster.len(),
            Some(_) => {}
        }
    }
    0
}

/// The word (or run of spaces, or of punctuation) around `offset`: what a
/// double click selects.
pub fn word_at(text: &str, offset: usize) -> Range<usize> {
    let offset = floor_char_boundary(text, offset);
    let mut last = 0..0;
    for (start, word) in text.split_word_bound_indices() {
        last = start..start + word.len();
        if offset < last.end {
            return last;
        }
    }
    last
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAMILY: &str = "👨\u{200d}👩\u{200d}👧";

    #[test]
    fn clusters_keep_emoji_sequences_and_accents_whole() {
        let text = format!("a{FAMILY}e\u{301}👍🏽🇫🇷1\u{fe0f}\u{20e3}z");
        let parts: Vec<&str> = clusters(&text).map(|(_, c)| c).collect();
        assert_eq!(parts, ["a", FAMILY, "e\u{301}", "👍🏽", "🇫🇷", "1\u{fe0f}\u{20e3}", "z"]);

        // Walking forwards and backwards visits the same boundaries.
        let mut forward = vec![0];
        while *forward.last().unwrap() < text.len() {
            forward.push(next_boundary(&text, *forward.last().unwrap()));
        }
        let mut backward = vec![text.len()];
        while *backward.last().unwrap() > 0 {
            backward.push(prev_boundary(&text, *backward.last().unwrap()));
        }
        backward.reverse();
        assert_eq!(forward, backward);
        assert_eq!(forward.len(), parts.len() + 1);
    }

    #[test]
    fn offsets_inside_a_cluster_or_a_character_are_tolerated() {
        let text = format!("a{FAMILY}b");
        // Offset 3 is inside the first emoji's bytes; 5 is after it, before a joiner.
        assert_eq!(floor_char_boundary(&text, 3), 1);
        assert_eq!(snap_to_boundary(&text, 5), 1);
        assert_eq!(next_boundary(&text, 5), 1 + FAMILY.len());
        assert_eq!(prev_boundary(&text, 5), 1);
        assert_eq!(next_boundary(&text, 999), text.len());
        assert_eq!(prev_boundary("", 0), 0);
        assert_eq!(next_boundary("", 0), 0);
    }

    #[test]
    fn complex_scripts_do_not_break_or_loop() {
        for text in ["مرحبا بالعالم", "नमस्ते दुनिया", "ก็ได้", "e\u{301}\u{302}\u{303}", "\u{200d}\u{200d}", "\r\n\r\n"] {
            let mut at = 0;
            let mut steps = 0;
            while at < text.len() {
                let next = next_boundary(text, at);
                assert!(next > at);
                assert_eq!(prev_boundary(text, next), at);
                at = next;
                steps += 1;
            }
            assert!(steps <= text.chars().count());
            assert_eq!(next_word(text, text.len()), text.len());
            assert_eq!(prev_word(text, 0), 0);
        }
    }

    #[test]
    fn word_movement() {
        let text = "hello, wide  world!";
        assert_eq!(next_word(text, 0), 5);
        assert_eq!(next_word(text, 5), 6, "punctuation is a run of its own");
        assert_eq!(next_word(text, 6), 11);
        assert_eq!(next_word(text, 11), 18);
        assert_eq!(next_word(text, 18), 19);
        assert_eq!(prev_word(text, 19), 18);
        assert_eq!(prev_word(text, 18), 13);
        assert_eq!(prev_word(text, 13), 7);
        assert_eq!(prev_word(text, 3), 0);
        let cyr = "привет мир";
        assert_eq!(next_word(cyr, 0), "привет".len());
        assert_eq!(prev_word(cyr, cyr.len()), "привет ".len());
    }

    #[test]
    fn double_click_word() {
        let text = "one two-three привет";
        assert_eq!(word_at(text, 1), 0..3);
        assert_eq!(word_at(text, 3), 3..4, "the space itself");
        assert_eq!(word_at(text, 5), 4..7);
        assert_eq!(&text[word_at(text, 16)], "привет");
        assert_eq!(word_at(text, text.len()), 14..text.len());
        assert_eq!(word_at("", 0), 0..0);
    }
}
