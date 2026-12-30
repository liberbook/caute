//! Keeps a text widget and a text field of the presentation layer in step.
//!
//! The widget edits freely (selection, clipboard, input methods, the
//! mouse); the presentation layer owns the text and takes only single
//! [`TextEdit`]s. After the widget changed, [`edits`] finds the shortest
//! run of edits that brings the presenter's field to the same text and
//! cursor. It is checked on a copy of the field first, so what is sent is
//! known to arrive where it should.

use caute_presentation::text::graphemes;
use caute_presentation::{TextEdit, TextInput};

fn apply_all(field: &TextInput, edits: &[TextEdit]) -> TextInput {
    let mut copy = field.clone();
    for edit in edits {
        copy.apply(edit);
    }
    copy
}

/// Largest index not above `at` that is a character boundary of both texts.
fn boundary(a: &str, b: &str, mut at: usize) -> usize {
    while !(a.is_char_boundary(at) && b.is_char_boundary(at)) {
        at -= 1;
    }
    at
}

/// The change as "these bytes became that text, the cursor is here".
/// Typing and deleting one character keep their own edits (the presenter
/// reads them: a typed `@` opens the mention list, say).
fn splice(field: &TextInput, text: &str, cursor: usize) -> Vec<TextEdit> {
    let old = field.text();
    let prefix = old.bytes().zip(text.bytes()).take_while(|(a, b)| a == b).count();
    let prefix = boundary(old, text, prefix);
    let room = old.len().min(text.len()) - prefix;
    let mut suffix = old.bytes().rev().zip(text.bytes().rev()).take(room).take_while(|(a, b)| a == b).count();
    while !(old.is_char_boundary(old.len() - suffix) && text.is_char_boundary(text.len() - suffix)) {
        suffix -= 1;
    }
    let (removed_end, inserted) = (old.len() - suffix, &text[prefix..text.len() - suffix]);
    let removed = &old[prefix..removed_end];
    let mut out = Vec::new();
    if removed.is_empty() && inserted.is_empty() {
        // Only the cursor moved.
    } else if removed.is_empty() && field.cursor() == prefix {
        out.push(TextEdit::Insert(inserted.to_owned()));
    } else if inserted.is_empty() && field.cursor() == removed_end && graphemes(removed).count() == 1 {
        out.push(TextEdit::Backspace);
    } else {
        out.push(TextEdit::Replace { start: prefix, end: removed_end, text: inserted.to_owned() });
    }
    if cursor != prefix + inserted.len() || out.is_empty() {
        out.push(TextEdit::SetCursor(cursor));
    }
    out
}

/// Everything typed anew: always right, never short.
fn retype(text: &str, cursor: usize) -> Vec<TextEdit> {
    let cursor = boundary(text, text, cursor.min(text.len()));
    let mut out = vec![TextEdit::Clear];
    if cursor > 0 {
        out.push(TextEdit::Insert(text[..cursor].to_owned()));
    }
    if cursor < text.len() {
        out.push(TextEdit::Insert(text[cursor..].to_owned()));
        out.extend(graphemes(&text[cursor..]).map(|_| TextEdit::Left));
    }
    out
}

/// The edits that turn `field` into `text` with the cursor at byte `cursor`.
/// Empty when it is there already.
pub fn edits(field: &TextInput, text: &str, cursor: usize) -> Vec<TextEdit> {
    let cursor = cursor.min(text.len());
    if field.text() == text && (field.cursor() == cursor || field.all_selected()) {
        return Vec::new();
    }
    let short = splice(field, text, cursor);
    let after = apply_all(field, &short);
    if after.text() == text && after.cursor() == cursor {
        return short;
    }
    retype(text, cursor)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(text: &str, cursor: usize) -> TextInput {
        let mut field = TextInput::with_text(text);
        field.set_cursor(cursor);
        field
    }

    fn check(old: &str, old_cursor: usize, new: &str, new_cursor: usize) -> Vec<TextEdit> {
        let start = field(old, old_cursor);
        let found = edits(&start, new, new_cursor);
        let after = apply_all(&start, &found);
        assert_eq!((after.text(), after.cursor()), (new, new_cursor), "{old:?} -> {new:?}");
        found
    }

    #[test]
    fn typing_is_one_insert_and_deleting_one_backspace() {
        assert_eq!(check("hel", 3, "hell", 4), [TextEdit::Insert("l".into())]);
        assert_eq!(check("hello", 5, "hell", 4), [TextEdit::Backspace]);
        assert_eq!(check("", 0, "pasted\ntext", 11), [TextEdit::Insert("pasted\ntext".into())]);
        assert!(check("same", 2, "same", 2).is_empty());
    }

    #[test]
    fn edits_in_the_middle_and_cursor_moves_arrive() {
        check("hello world", 11, "hello brave world", 11);
        check("hello brave world", 3, "hello world", 6);
        check("abc", 3, "abc", 0);
        check("aaaa", 4, "aaa", 1);
        // A selection replaced by other text.
        check("one two three", 13, "one 2 three", 5);
        // Characters of several bytes and of several code points.
        check("naïve 👍🏽 text", 0, "naïve 👍 text", 11);
        check("日本語", 9, "日本", 3);
        check("flag 🇫🇷!", 13, "flag !", 5);
        // One edit each, not one per character.
        assert_eq!(check("abcdef", 6, "abcdef", 0), [TextEdit::SetCursor(0)]);
        assert_eq!(
            check("one two three", 13, "one 2 three", 5),
            [TextEdit::Replace { start: 4, end: 7, text: "2".into() }]
        );
    }

    #[test]
    fn a_selected_suggestion_is_replaced_whole() {
        let mut start = TextInput::with_text("~/Downloads/a.pdf");
        start.select_all();
        let found = edits(&start, "x", 1);
        let after = apply_all(&start, &found);
        assert_eq!((after.text(), after.cursor()), ("x", 1));
        // Untouched, it stays selected.
        assert!(edits(&start, "~/Downloads/a.pdf", 3).is_empty());
    }
}
