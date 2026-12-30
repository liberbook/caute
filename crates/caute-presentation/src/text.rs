//! A text buffer with a cursor, shared by every text field of both front ends.
//!
//! Editing moves by what the user sees as one character (a letter with its
//! accents, an emoji with its modifiers), not by bytes or code points. The
//! grouping below covers the common cases without a Unicode table: combining
//! marks, variation selectors, emoji modifiers, joined emoji and flags.

/// One edit or cursor movement of a text field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextEdit {
    /// Typed or pasted text, put at the cursor.
    Insert(String),
    Newline,
    Backspace,
    Delete,
    Left,
    Right,
    WordLeft,
    WordRight,
    /// Start of the line the cursor is on.
    Home,
    End,
    /// The line above or below, keeping the column.
    Up,
    Down,
    DeleteWordBack,
    DeleteToLineStart,
    Clear,
    /// The bytes `start..end` become `text`; the cursor goes after it. For
    /// a front end whose own text widget edited freely (selection, input
    /// method, mouse) and reports the change in one piece. Out-of-range or
    /// mid-character positions are moved to the nearest boundary below.
    Replace { start: usize, end: usize, text: String },
    /// The cursor goes to this byte (moved down to a character boundary).
    SetCursor(usize),
}

fn extends(c: char) -> bool {
    matches!(c as u32,
        0x0300..=0x036F | 0x0483..=0x0489 | 0x0591..=0x05BD | 0x064B..=0x065F | 0x0E31 | 0x0E34..=0x0E3A
        | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x200C | 0x20D0..=0x20FF | 0x3099..=0x309A
        | 0xFE00..=0xFE0F | 0xFE20..=0xFE2F | 0x1F3FB..=0x1F3FF | 0xE0020..=0xE007F)
}

fn regional(c: char) -> bool {
    (0x1F1E6..=0x1F1FF).contains(&(c as u32))
}

/// Byte index just after the character group starting at `at`.
pub fn next_boundary(text: &str, at: usize) -> usize {
    let mut chars = text[at..].char_indices().peekable();
    let Some((_, first)) = chars.next() else {
        return text.len();
    };
    let mut end = at + first.len_utf8();
    if first == '\r' && chars.peek().is_some_and(|(_, c)| *c == '\n') {
        return end + 1;
    }
    if regional(first) {
        if let Some((_, second)) = chars.peek().filter(|(_, c)| regional(*c)) {
            return end + second.len_utf8();
        }
    }
    while let Some((_, c)) = chars.peek().copied() {
        if extends(c) {
            end += c.len_utf8();
            chars.next();
        } else if c == '\u{200D}' {
            // A joiner glues the next character on (family and profession emoji).
            end += c.len_utf8();
            chars.next();
            if let Some((_, joined)) = chars.next() {
                end += joined.len_utf8();
            }
        } else {
            break;
        }
    }
    end
}

/// Byte index of the start of the character group ending at `at`.
pub fn prev_boundary(text: &str, at: usize) -> usize {
    // Groups are found forwards, so walk from the start of the line.
    let line_start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    if line_start == at {
        return at.saturating_sub(1);
    }
    let mut index = line_start;
    loop {
        let next = next_boundary(text, index);
        if next >= at {
            return index;
        }
        index = next;
    }
}

/// The text split into what the user sees as single characters.
pub fn graphemes(text: &str) -> impl Iterator<Item = &str> {
    let mut at = 0;
    std::iter::from_fn(move || {
        (at < text.len()).then(|| {
            let end = next_boundary(text, at);
            let piece = &text[at..end];
            at = end;
            piece
        })
    })
}

/// Text being edited, with the cursor as a byte index on a character boundary.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TextInput {
    text: String,
    cursor: usize,
    /// The whole text is selected: typing replaces it, deleting empties the
    /// field, moving the cursor only drops the selection. Set for fields
    /// that open with a suggestion in them.
    all_selected: bool,
}

/// Whatever was typed is overwritten when the field goes away, so a
/// password typed into a form does not linger in freed memory.
impl Drop for TextInput {
    fn drop(&mut self) {
        caute_domain::wipe(&mut self.text);
    }
}

impl TextInput {
    pub fn new() -> Self {
        Self::default()
    }

    /// A field holding `text`, the cursor at its end.
    pub fn with_text(text: impl Into<String>) -> Self {
        let text = text.into();
        Self { cursor: text.len(), text, all_selected: false }
    }

    /// Selects the whole text, so that the next typed character replaces it.
    pub fn select_all(&mut self) {
        self.cursor = self.text.len();
        self.all_selected = !self.text.is_empty();
    }

    /// The whole text is selected (draw it highlighted).
    pub fn all_selected(&self) -> bool {
        self.all_selected
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Byte index of the cursor.
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// Replaces the text; the cursor goes to the end.
    pub fn set(&mut self, text: impl Into<String>) {
        *self = Self::with_text(text);
    }

    /// Takes the text out, leaving the field empty.
    pub fn take(&mut self) -> String {
        self.cursor = 0;
        self.all_selected = false;
        std::mem::take(&mut self.text)
    }

    /// An empty field for a secret: room is made up front, so typing a
    /// passphrase of usual length never moves it to a new buffer (which would
    /// leave the old one unwiped in freed memory).
    pub fn for_secret() -> Self {
        Self { text: String::with_capacity(256), cursor: 0, all_selected: false }
    }

    /// Takes the text out as a [`caute_domain::Secret`], which is wiped when dropped.
    pub fn take_secret(&mut self) -> caute_domain::Secret {
        caute_domain::Secret::from(self.take())
    }

    /// Moves the cursor to a byte index (clamped to a character boundary).
    pub fn set_cursor(&mut self, at: usize) {
        let mut at = at.min(self.text.len());
        while !self.text.is_char_boundary(at) {
            at -= 1;
        }
        self.cursor = at;
        self.all_selected = false;
    }

    /// The line the cursor is on (from 0) and how many characters precede it there.
    pub fn cursor_position(&self) -> (usize, usize) {
        let before = &self.text[..self.cursor];
        let line_start = before.rfind('\n').map_or(0, |i| i + 1);
        (before.matches('\n').count(), graphemes(&before[line_start..]).count())
    }

    pub fn line_count(&self) -> usize {
        self.text.matches('\n').count() + 1
    }

    /// The text before the cursor, for completion.
    pub fn before_cursor(&self) -> &str {
        &self.text[..self.cursor]
    }

    /// Replaces the bytes `from..cursor` with `with`.
    pub fn replace_before_cursor(&mut self, from: usize, with: &str) {
        self.all_selected = false;
        self.text.replace_range(from..self.cursor, with);
        self.cursor = from + with.len();
    }

    /// The largest character boundary not above `at`, within the text.
    fn floor_boundary(&self, at: usize) -> usize {
        let mut at = at.min(self.text.len());
        while !self.text.is_char_boundary(at) {
            at -= 1;
        }
        at
    }

    fn line_bounds(&self) -> (usize, usize) {
        let start = self.text[..self.cursor].rfind('\n').map_or(0, |i| i + 1);
        let end = self.text[self.cursor..].find('\n').map_or(self.text.len(), |i| self.cursor + i);
        (start, end)
    }

    fn word_left(&self) -> usize {
        let before = &self.text[..self.cursor];
        let trimmed = before.trim_end_matches(|c: char| !c.is_alphanumeric());
        trimmed.rfind(|c: char| !c.is_alphanumeric()).map_or(0, |i| i + trimmed[i..].chars().next().map_or(1, char::len_utf8))
    }

    fn word_right(&self) -> usize {
        let after = &self.text[self.cursor..];
        let skipped = after.len() - after.trim_start_matches(|c: char| !c.is_alphanumeric()).len();
        let word = after[skipped..].find(|c: char| !c.is_alphanumeric()).unwrap_or(after.len() - skipped);
        self.cursor + skipped + word
    }

    /// Moves to the same column of the line `down` lines away. False when there is no such line.
    fn vertical(&mut self, down: bool) -> bool {
        let (start, end) = self.line_bounds();
        let column = graphemes(&self.text[start..self.cursor]).count();
        let (target_start, target_end) = if down {
            if end == self.text.len() {
                return false;
            }
            let next_start = end + 1;
            (next_start, self.text[next_start..].find('\n').map_or(self.text.len(), |i| next_start + i))
        } else {
            if start == 0 {
                return false;
            }
            let prev_end = start - 1;
            (self.text[..prev_end].rfind('\n').map_or(0, |i| i + 1), prev_end)
        };
        let line = &self.text[target_start..target_end];
        self.cursor = target_start + graphemes(line).take(column).map(str::len).sum::<usize>();
        true
    }

    /// Applies an edit. Returns false when it could do nothing (the cursor
    /// was already at the edge), so the caller may give the key another meaning.
    pub fn apply(&mut self, edit: &TextEdit) -> bool {
        if std::mem::take(&mut self.all_selected) {
            match edit {
                TextEdit::Insert(text) if text.is_empty() => {
                    self.all_selected = true;
                    return false;
                }
                // What is typed takes the place of the selection.
                TextEdit::Insert(_) | TextEdit::Newline => {
                    self.take();
                }
                TextEdit::Backspace | TextEdit::Delete | TextEdit::DeleteWordBack | TextEdit::DeleteToLineStart | TextEdit::Clear => {
                    self.take();
                    return true;
                }
                // A front end says exactly what it did: no selection rule applies.
                TextEdit::Replace { .. } | TextEdit::SetCursor(_) => {}
                // Moving keeps the text and drops the selection, towards the side moved to.
                TextEdit::Left | TextEdit::WordLeft | TextEdit::Home => {
                    self.cursor = 0;
                    return true;
                }
                _ => return true,
            }
        }
        let (before_text, before_cursor) = (self.text.len(), self.cursor);
        match edit {
            TextEdit::Insert(text) => {
                // Terminals and clipboards differ on line ends; keep `\n` only.
                let clean: String = text.replace("\r\n", "\n").replace('\r', "\n").chars().filter(|c| *c == '\n' || *c == '\t' || !c.is_control()).collect();
                self.text.insert_str(self.cursor, &clean);
                self.cursor += clean.len();
                return !clean.is_empty();
            }
            TextEdit::Newline => {
                self.text.insert(self.cursor, '\n');
                self.cursor += 1;
            }
            TextEdit::Backspace => {
                let start = prev_boundary(&self.text, self.cursor);
                self.text.replace_range(start..self.cursor, "");
                self.cursor = start;
            }
            TextEdit::Delete => {
                let end = next_boundary(&self.text, self.cursor);
                self.text.replace_range(self.cursor..end, "");
            }
            TextEdit::Left => self.cursor = prev_boundary(&self.text, self.cursor),
            TextEdit::Right => self.cursor = next_boundary(&self.text, self.cursor),
            TextEdit::WordLeft => self.cursor = self.word_left(),
            TextEdit::WordRight => self.cursor = self.word_right(),
            TextEdit::Home => self.cursor = self.line_bounds().0,
            TextEdit::End => self.cursor = self.line_bounds().1,
            TextEdit::Up => return self.vertical(false),
            TextEdit::Down => return self.vertical(true),
            TextEdit::DeleteWordBack => {
                let start = self.word_left();
                self.text.replace_range(start..self.cursor, "");
                self.cursor = start;
            }
            TextEdit::DeleteToLineStart => {
                let start = self.line_bounds().0;
                self.text.replace_range(start..self.cursor, "");
                self.cursor = start;
            }
            TextEdit::Clear => {
                self.take();
            }
            TextEdit::Replace { start, end, text } => {
                let end = self.floor_boundary(*end);
                let start = self.floor_boundary((*start).min(end));
                let before = self.text.clone();
                self.text.replace_range(start..end, text);
                self.cursor = start + text.len();
                return self.text != before || self.cursor != before_cursor;
            }
            TextEdit::SetCursor(at) => self.cursor = self.floor_boundary(*at),
        }
        self.text.len() != before_text || self.cursor != before_cursor
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(text: &str) -> TextInput {
        TextInput::with_text(text)
    }

    #[test]
    fn characters_group_marks_emoji_and_flags() {
        let text = "e\u{301}a👍🏽👩\u{200D}🚀🇩🇪🇫🇷x";
        let groups: Vec<&str> = graphemes(text).collect();
        assert_eq!(groups, ["e\u{301}", "a", "👍🏽", "👩\u{200D}🚀", "🇩🇪", "🇫🇷", "x"]);
    }

    #[test]
    fn a_range_is_replaced_and_the_cursor_set_directly() {
        let mut input = typed("hello world");
        assert!(input.apply(&TextEdit::Replace { start: 6, end: 11, text: "there".into() }));
        assert_eq!((input.text(), input.cursor()), ("hello there", 11));
        assert!(input.apply(&TextEdit::SetCursor(2)));
        assert_eq!(input.cursor(), 2);
        // Positions out of range or inside a character are moved down.
        let mut wide = typed("日本");
        wide.apply(&TextEdit::SetCursor(4));
        assert_eq!(wide.cursor(), 3);
        wide.apply(&TextEdit::Replace { start: 2, end: 99, text: "x".into() });
        assert_eq!((wide.text(), wide.cursor()), ("x", 1));
        assert!(!wide.apply(&TextEdit::Replace { start: 0, end: 1, text: "x".into() }), "no change");
    }

    #[test]
    fn backspace_removes_a_whole_character() {
        let mut input = typed("ok 👩\u{200D}🚀");
        assert!(input.apply(&TextEdit::Backspace));
        assert_eq!(input.text(), "ok ");
        let mut accent = typed("cafe\u{301}");
        accent.apply(&TextEdit::Left);
        assert_eq!(accent.cursor(), 3);
        accent.apply(&TextEdit::Delete);
        assert_eq!(accent.text(), "caf");
        assert!(!accent.apply(&TextEdit::Delete), "nothing after the cursor");
        assert!(!TextInput::new().apply(&TextEdit::Backspace));
    }

    #[test]
    fn insertion_happens_at_the_cursor() {
        let mut input = typed("held");
        input.apply(&TextEdit::Left);
        input.apply(&TextEdit::Left);
        input.apply(&TextEdit::Insert("l".into()));
        input.apply(&TextEdit::End);
        input.apply(&TextEdit::Insert("!\r\nnext\u{7}".into()));
        assert_eq!(input.text(), "helld!\nnext");
        assert_eq!(input.cursor_position(), (1, 4));
        assert_eq!(input.line_count(), 2);
    }

    #[test]
    fn vertical_movement_keeps_the_column_and_reports_the_edges() {
        let mut input = typed("first line\nab\nthird");
        assert!(!input.apply(&TextEdit::Down));
        assert!(input.apply(&TextEdit::Up));
        assert_eq!(input.cursor_position(), (1, 2), "the short line clamps the column");
        assert!(input.apply(&TextEdit::Up));
        assert_eq!(input.cursor_position(), (0, 2));
        assert!(!input.apply(&TextEdit::Up));
        input.apply(&TextEdit::End);
        assert_eq!(input.cursor_position(), (0, 10));
        input.apply(&TextEdit::Home);
        assert_eq!(input.cursor(), 0);
        assert!(input.apply(&TextEdit::Down) && input.apply(&TextEdit::Down));
        assert_eq!(input.cursor_position(), (2, 0));
    }

    #[test]
    fn words_and_lines_are_deleted_backwards() {
        let mut input = typed("one two  three");
        input.apply(&TextEdit::WordLeft);
        assert_eq!(input.before_cursor(), "one two  ");
        input.apply(&TextEdit::DeleteWordBack);
        assert_eq!(input.text(), "one three");
        input.apply(&TextEdit::WordRight);
        assert_eq!(input.cursor(), 9);
        input.apply(&TextEdit::Newline);
        input.apply(&TextEdit::Insert("x y".into()));
        input.apply(&TextEdit::DeleteToLineStart);
        assert_eq!(input.text(), "one three\n");
        input.apply(&TextEdit::Clear);
        assert!(input.is_empty() && input.cursor() == 0);
    }

    #[test]
    fn a_selected_suggestion_is_replaced_by_typing_and_kept_by_moving() {
        let mut input = typed("~/Downloads/a.pdf");
        input.select_all();
        assert!(input.all_selected());
        input.apply(&TextEdit::Insert("/tmp/b.pdf".into()));
        assert_eq!((input.text(), input.all_selected()), ("/tmp/b.pdf", false));
        input.select_all();
        assert!(input.apply(&TextEdit::Left));
        assert_eq!((input.text(), input.cursor(), input.all_selected()), ("/tmp/b.pdf", 0, false));
        input.select_all();
        input.apply(&TextEdit::End);
        input.apply(&TextEdit::Insert("!".into()));
        assert_eq!(input.text(), "/tmp/b.pdf!");
        input.select_all();
        assert!(input.apply(&TextEdit::Backspace));
        assert!(input.is_empty() && !input.all_selected());
        input.select_all();
        assert!(!input.all_selected(), "nothing to select in an empty field");
    }

    #[test]
    fn long_pastes_wide_characters_and_emoji_edit_by_whole_characters() {
        let mut input = TextInput::new();
        let paste = "日本語のテキスト 👩\u{200D}🚀 🇩🇪 e\u{301}\r\nline two\tend ".repeat(400);
        assert!(input.apply(&TextEdit::Insert(paste.clone())));
        assert_eq!(input.line_count(), 401);
        assert!(!input.text().contains('\r'));
        // Walk back over one whole line, a character at a time, and delete it again.
        let line = "line two\tend ";
        for _ in 0..graphemes(line).count() {
            assert!(input.apply(&TextEdit::Backspace));
        }
        assert!(input.text().ends_with("e\u{301}\n"));
        input.apply(&TextEdit::Backspace);
        for expected in ["e\u{301}", " ", "🇩🇪", " ", "👩\u{200D}🚀", " ", "ト"] {
            let before = input.text().len();
            input.apply(&TextEdit::Backspace);
            assert_eq!(before - input.text().len(), expected.len(), "one press removes {expected:?}");
        }
        input.apply(&TextEdit::Insert("x".into()));
        input.apply(&TextEdit::Left);
        input.apply(&TextEdit::Left);
        assert!(input.text().is_char_boundary(input.cursor()));
        assert_eq!(&input.text()[input.cursor()..], "スx");
    }

    #[test]
    fn completion_replaces_what_was_typed() {
        let mut input = typed("hi @bo");
        input.replace_before_cursor(3, "@bob ");
        assert_eq!((input.text(), input.cursor()), ("hi @bob ", 8));
        input.set_cursor(100);
        assert_eq!(input.cursor(), 8);
        assert_eq!(input.take(), "hi @bob ");
    }
}
