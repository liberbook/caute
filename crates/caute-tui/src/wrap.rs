//! Measuring and wrapping text for a grid of terminal cells, where wide
//! characters (CJK, most emoji) take two cells.

use std::ops::Range;

use ratatui::style::Style;
use ratatui::text::{Line, Span};
use caute_presentation::text::graphemes;
use unicode_width::UnicodeWidthStr;

/// Cells a piece of text takes on one line.
pub fn width(text: &str) -> usize {
    graphemes(text).map(cell_width).sum()
}

/// Cells one character group takes. Control characters take none.
///
/// Terminals disagree about joined emoji (a zero-width joiner between two
/// pictures) and about the "emoji style" selector: some draw one wide
/// picture, most draw the parts. So both marks are left out when drawing
/// (see [`to_line`]) and the parts are counted one by one here.
fn cell_width(grapheme: &str) -> usize {
    if grapheme == "\t" {
        return 4;
    }
    grapheme
        .split(JOINER)
        .map(|part| {
            let plain: String;
            let part = if part.contains(EMOJI_STYLE) {
                plain = part.replace(EMOJI_STYLE, "");
                plain.as_str()
            } else {
                part
            };
            UnicodeWidthStr::width(part).min(2)
        })
        .sum()
}

const JOINER: char = '\u{200D}';
const EMOJI_STYLE: char = '\u{FE0F}';

/// The text cut to at most `max` cells, with `…` when something was cut.
pub fn truncate(text: &str, max: usize) -> String {
    if width(text) <= max {
        return text.to_owned();
    }
    let mut out = String::new();
    let mut used = 0;
    for grapheme in graphemes(text) {
        let w = cell_width(grapheme);
        if used + w + 1 > max {
            break;
        }
        out.push_str(grapheme);
        used += w;
    }
    if max > 0 {
        out.push('…');
    }
    out
}

/// Breaks `text` into lines of at most `max` cells, as byte ranges. Lines
/// break after spaces where possible, inside a word when it is longer than a
/// line, and at every `\n`. A space that would start a new line stays at the
/// end of the old one, so every byte of the text is in exactly one range
/// (line breaks excepted) and a cursor position can be found from the ranges.
pub fn wrap_ranges(text: &str, max: usize) -> Vec<Range<usize>> {
    let max = max.max(2);
    let mut lines = Vec::new();
    let mut offset = 0;
    for paragraph in text.split('\n') {
        let (mut start, mut used, mut break_at) = (0, 0, 0);
        let mut at = 0;
        for grapheme in graphemes(paragraph) {
            let w = cell_width(grapheme);
            let space = grapheme == " ";
            if used + w > max && used > 0 && !space {
                let end = if break_at > start { break_at } else { at };
                lines.push(offset + start..offset + end);
                start = end;
                used = width(&paragraph[start..at]);
                break_at = start;
            }
            at += grapheme.len();
            if space {
                break_at = at;
                // Spaces past the edge are kept but take no room.
                used = (used + w).min(max);
            } else {
                used += w;
            }
        }
        lines.push(offset + start..offset + paragraph.len());
        offset += paragraph.len() + 1;
    }
    lines
}

/// Text with one style.
pub type Seg = (String, Style);

/// Wraps styled text into lines of at most `max` cells.
pub fn wrap_segs(segs: &[Seg], max: usize) -> Vec<Vec<Seg>> {
    let text: String = segs.iter().map(|(text, _)| text.as_str()).collect();
    let mut bounds = Vec::with_capacity(segs.len());
    let mut at = 0;
    for (piece, style) in segs {
        bounds.push((at..at + piece.len(), *style));
        at += piece.len();
    }
    wrap_ranges(&text, max)
        .into_iter()
        .map(|line| {
            bounds
                .iter()
                .filter_map(|(range, style)| {
                    let (from, to) = (range.start.max(line.start), range.end.min(line.end));
                    (from < to).then(|| (text[from..to].to_owned(), *style))
                })
                .collect()
        })
        .collect()
}

/// Wraps plain text in one style.
pub fn wrap_text(text: &str, max: usize, style: Style) -> Vec<Vec<Seg>> {
    wrap_ranges(text, max).into_iter().map(|range| vec![(text[range].to_owned(), style)]).collect()
}

/// Cells a line of segments takes, not counting spaces at its end.
pub fn segs_width(segs: &[Seg]) -> usize {
    let text: String = segs.iter().map(|(text, _)| text.as_str()).collect();
    width(text.trim_end_matches(' '))
}

/// A line for the terminal. Joiners and emoji-style selectors are dropped,
/// so every terminal draws what [`width`] counted.
pub fn to_line(segs: Vec<Seg>) -> Line<'static> {
    let spans = segs.into_iter().map(|(text, style)| {
        let text = if text.contains([JOINER, EMOJI_STYLE, '\t']) {
            text.replace([JOINER, EMOJI_STYLE], "").replace('\t', "    ")
        } else {
            text
        };
        Span::styled(text, style)
    });
    Line::from(spans.collect::<Vec<_>>())
}

/// Where the cursor at byte `cursor` of `text` falls once the text is wrapped:
/// the line and the cell in it.
pub fn cursor_cell(text: &str, ranges: &[Range<usize>], cursor: usize) -> (usize, usize) {
    let line = ranges.iter().rposition(|range| range.start <= cursor).unwrap_or(0);
    let range = ranges.get(line).cloned().unwrap_or(0..0);
    let upto = cursor.min(range.end).max(range.start);
    (line, width(&text[range.start..upto]))
}

/// The byte of `text` at `cell` of a wrapped line, or at the line's end when
/// it is shorter. `None` when there is no such line.
pub fn byte_at_cell(text: &str, ranges: &[Range<usize>], line: usize, cell: usize) -> Option<usize> {
    let range = ranges.get(line)?.clone();
    // The end of a line that goes on below is where the next one starts.
    let goes_on = ranges.get(line + 1).is_some_and(|next| next.start == range.end);
    let (mut at, mut used) = (range.start, 0);
    for grapheme in graphemes(&text[range.clone()]) {
        used += cell_width(grapheme);
        if used > cell || (goes_on && at + grapheme.len() == range.end) {
            break;
        }
        at += grapheme.len();
    }
    Some(at)
}

/// The part of a one-line field that fits `room` cells with the cursor in
/// view, and the cell the cursor is at. A secret field shows a dot per character.
pub fn field_window(text: &str, cursor: usize, room: usize, secret: bool) -> (String, usize) {
    let pieces: Vec<&str> = graphemes(text).collect();
    let cells = |piece: &str| if secret { 1 } else { cell_width(piece) };
    let cursor_index = graphemes(&text[..cursor.min(text.len())]).count();
    let mut before: usize = pieces[..cursor_index].iter().map(|piece| cells(piece)).sum();
    let mut start = 0;
    while before >= room.max(1) && start < cursor_index {
        before -= cells(pieces[start]);
        start += 1;
    }
    let mut shown = String::new();
    let mut used = 0;
    for piece in &pieces[start..] {
        let w = cells(piece);
        if used + w > room {
            break;
        }
        shown.push_str(if secret { "•" } else { piece });
        used += w;
    }
    (shown, before)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wrapped(text: &str, max: usize) -> Vec<&str> {
        wrap_ranges(text, max).into_iter().map(|range| &text[range]).collect()
    }

    #[test]
    fn wide_characters_and_joined_emoji_count_two_cells() {
        assert_eq!(width("abc"), 3);
        assert_eq!(width("日本語"), 6);
        assert_eq!(width("👩\u{200D}🚀"), 4, "drawn as its two parts");
        assert_eq!(width("❤\u{FE0F}"), width("❤"));
        assert_eq!(width("e\u{301}"), 1);
        assert_eq!(width("🇩🇪"), 2);
    }

    #[test]
    fn lines_break_at_spaces_and_inside_long_words() {
        assert_eq!(wrapped("the quick brown fox", 10), ["the quick ", "brown fox"]);
        assert_eq!(wrapped("abcdefghijkl", 5), ["abcde", "fghij", "kl"]);
        assert_eq!(wrapped("a\n\nb", 5), ["a", "", "b"]);
        assert_eq!(wrapped("", 5), [""]);
        assert_eq!(wrapped("full line then", 9), ["full line ", "then"], "the space stays on the first line");
    }

    #[test]
    fn a_cell_of_a_wrapped_line_is_found_in_the_text() {
        let text = "the quick brown\nab\n日本語";
        let ranges = wrap_ranges(text, 10);
        let at = |line, cell| byte_at_cell(text, &ranges, line, cell).map(|at| (at, cursor_cell(text, &ranges, at)));
        assert_eq!(at(0, 4), Some((4, (0, 4))));
        assert_eq!(at(0, 10), Some((9, (0, 9))), "not on the line below");
        assert_eq!(at(1, 99), Some((15, (1, 5))), "the end of a line the user broke");
        assert_eq!(at(2, 5), Some((18, (2, 2))));
        assert_eq!(at(3, 3), Some((22, (3, 2))), "never inside a wide character");
        assert_eq!(at(4, 0), None);
    }

    #[test]
    fn wide_text_never_overflows_a_line() {
        let text = "日本語のテキストも折り返します and emoji 👩\u{200D}🚀🚀 too";
        for max in [4, 7, 10, 15] {
            for line in wrapped(text, max) {
                assert!(width(line.trim_end_matches(' ')) <= max, "{line:?} is wider than {max}");
            }
        }
        assert_eq!(wrapped("日本語", 4), ["日本", "語"]);
        let joined: String = wrapped(text, 7).concat();
        assert_eq!(joined, text, "nothing is lost");
    }

    #[test]
    fn styles_survive_wrapping() {
        let bold = Style::default().add_modifier(ratatui::style::Modifier::BOLD);
        let segs = vec![("plain and ".to_owned(), Style::default()), ("bold words here".to_owned(), bold)];
        let lines = wrap_segs(&segs, 12);
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0], [("plain and ".to_owned(), Style::default())]);
        assert_eq!(lines[1], [("bold words ".to_owned(), bold)]);
        assert_eq!(segs_width(&lines[1]), 10);
    }

    #[test]
    fn the_cursor_is_found_in_wrapped_text() {
        let text = "hello wide 日本 world\nnext";
        let ranges = wrap_ranges(text, 10);
        assert_eq!(cursor_cell(text, &ranges, 0), (0, 0));
        assert_eq!(cursor_cell(text, &ranges, 8), (0, 8));
        let after_wide = text.find(" world").unwrap();
        assert_eq!(cursor_cell(text, &ranges, after_wide), (1, 4));
        assert_eq!(cursor_cell(text, &ranges, text.len()), (2, 4));
    }

    #[test]
    fn truncation_marks_the_cut() {
        assert_eq!(truncate("short", 10), "short");
        assert_eq!(truncate("a longer text", 8), "a longe…");
        assert_eq!(truncate("日本語日本語", 7), "日本語…");
    }

    #[test]
    fn a_long_field_scrolls_to_keep_the_cursor_in_view() {
        assert_eq!(field_window("short", 5, 10, false), ("short".to_owned(), 5));
        assert_eq!(field_window("0123456789abcdef", 16, 8, false), ("9abcdef".to_owned(), 7));
        assert_eq!(field_window("0123456789abcdef", 2, 8, false), ("01234567".to_owned(), 2));
        assert_eq!(field_window("pässwörd", "pässwörd".len(), 20, true), ("••••••••".to_owned(), 8));
        assert_eq!(field_window("日本語", 3, 10, false).1, 2);
    }
}
