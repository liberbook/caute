//! Text editing: [`EditBuffer`] is the model (text, caret, selection,
//! undo) and knows nothing about pixels; [`TextInput`] is the widget for
//! one line or many.

use std::ops::Range;
use std::time::Duration;

use caute_draw::{segment, Point, Rect, Size, Span, TextLayout, TextOptions, TextStyle, Theme};

use crate::core::{
    Base, Constraints, Cursor, Event, EventCx, Ime, Key, KeyEvent, LayoutCx, PaintCx, PointerButton, Widget,
};

/// Undo steps kept.
const UNDO_LIMIT: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Snapshot {
    text: String,
    cursor: usize,
    anchor: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditKind {
    /// Typing: consecutive ones undo together, word by word.
    Typing,
    Erasing,
    Other,
}

/// Editable text with a caret and a selection. Offsets are byte offsets
/// on grapheme cluster boundaries: an emoji sequence or an accented
/// letter is stepped over and deleted as one.
#[derive(Debug, Clone)]
pub struct EditBuffer {
    text: String,
    /// Where typing goes; one end of the selection.
    cursor: usize,
    /// The other end of the selection (equal to `cursor` if there is none).
    anchor: usize,
    multiline: bool,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    last_edit: Option<EditKind>,
}

impl EditBuffer {
    pub fn new(multiline: bool) -> Self {
        Self {
            text: String::new(),
            cursor: 0,
            anchor: 0,
            multiline,
            undo: Vec::new(),
            redo: Vec::new(),
            last_edit: None,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn selection(&self) -> Range<usize> {
        self.cursor.min(self.anchor)..self.cursor.max(self.anchor)
    }

    pub fn has_selection(&self) -> bool {
        self.cursor != self.anchor
    }

    pub fn selected_text(&self) -> &str {
        &self.text[self.selection()]
    }

    /// Replace everything; the caret goes to the end and history is dropped.
    pub fn set_text(&mut self, text: &str) {
        self.text = self.clean(text);
        self.cursor = self.text.len();
        self.anchor = self.cursor;
        self.undo.clear();
        self.redo.clear();
        self.last_edit = None;
    }

    /// What may be in the text: no control characters, and line breaks
    /// only in a multi-line buffer (elsewhere they become spaces).
    fn clean(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut chars = text.chars().peekable();
        while let Some(ch) = chars.next() {
            match ch {
                '\r' => {
                    if chars.peek() != Some(&'\n') {
                        out.push(if self.multiline { '\n' } else { ' ' });
                    }
                }
                '\n' => out.push(if self.multiline { '\n' } else { ' ' }),
                '\t' => out.push('\t'),
                ch if ch.is_control() => {}
                ch => out.push(ch),
            }
        }
        out
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot { text: self.text.clone(), cursor: self.cursor, anchor: self.anchor }
    }

    /// Remember the state before an edit, unless the edit continues the
    /// previous one (typing more letters of a word).
    fn checkpoint(&mut self, kind: EditKind, continues: bool) {
        let merge = continues && self.last_edit == Some(kind) && kind != EditKind::Other;
        if !merge {
            self.undo.push(self.snapshot());
            if self.undo.len() > UNDO_LIMIT {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        self.last_edit = Some(kind);
    }

    pub fn undo(&mut self) -> bool {
        let Some(previous) = self.undo.pop() else {
            return false;
        };
        self.redo.push(self.snapshot());
        self.restore(previous);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop() else {
            return false;
        };
        self.undo.push(self.snapshot());
        self.restore(next);
        true
    }

    fn restore(&mut self, snapshot: Snapshot) {
        self.text = snapshot.text;
        self.cursor = snapshot.cursor;
        self.anchor = snapshot.anchor;
        self.last_edit = None;
    }

    /// Type or paste: replaces the selection. Returns whether anything changed.
    pub fn insert(&mut self, text: &str) -> bool {
        let text = self.clean(text);
        if text.is_empty() && !self.has_selection() {
            return false;
        }
        // A word and the space after it are one undo step; the next word
        // starts a new one.
        let single = !self.has_selection() && segment::next_boundary(&text, 0) == text.len();
        let after_space = self.text[..self.cursor].chars().next_back().is_some_and(char::is_whitespace);
        let starts_word = after_space && !text.starts_with(char::is_whitespace);
        self.checkpoint(EditKind::Typing, single && !starts_word);
        let range = self.selection();
        self.text.replace_range(range.clone(), &text);
        self.cursor = range.start + text.len();
        self.anchor = self.cursor;
        true
    }

    fn delete_range(&mut self, range: Range<usize>, continues: bool) -> bool {
        if range.is_empty() {
            return false;
        }
        self.checkpoint(EditKind::Erasing, continues);
        self.text.replace_range(range.clone(), "");
        self.cursor = range.start;
        self.anchor = range.start;
        true
    }

    /// Backspace: the selection, or the cluster before the caret.
    pub fn backspace(&mut self) -> bool {
        if self.has_selection() {
            return self.delete_range(self.selection(), false);
        }
        self.delete_range(segment::prev_boundary(&self.text, self.cursor)..self.cursor, true)
    }

    /// Delete: the selection, or the cluster after the caret.
    pub fn delete(&mut self) -> bool {
        if self.has_selection() {
            return self.delete_range(self.selection(), false);
        }
        self.delete_range(self.cursor..segment::next_boundary(&self.text, self.cursor), true)
    }

    /// Ctrl+Backspace.
    pub fn backspace_word(&mut self) -> bool {
        if self.has_selection() {
            return self.delete_range(self.selection(), false);
        }
        self.delete_range(segment::prev_word(&self.text, self.cursor)..self.cursor, false)
    }

    /// Ctrl+Delete.
    pub fn delete_word(&mut self) -> bool {
        if self.has_selection() {
            return self.delete_range(self.selection(), false);
        }
        self.delete_range(self.cursor..segment::next_word(&self.text, self.cursor), false)
    }

    /// Replace a range that has nothing to do with the caret (a correction
    /// from a menu), as one undo step. Caret and selection stay with the
    /// text they were in; inside the range they go after the new text.
    /// False when the range is not one of this text.
    pub fn replace_range(&mut self, range: Range<usize>, text: &str) -> bool {
        if range.start > range.end || self.text.get(range.clone()).is_none() {
            return false;
        }
        let text = self.clean(text);
        self.checkpoint(EditKind::Other, false);
        let moved = |at: usize| {
            if at <= range.start {
                at
            } else if at >= range.end {
                at - range.len() + text.len()
            } else {
                range.start + text.len()
            }
        };
        let (cursor, anchor) = (moved(self.cursor), moved(self.anchor));
        self.text.replace_range(range, &text);
        // The new text may have joined a character across its edge.
        self.cursor = segment::snap_to_boundary(&self.text, cursor);
        self.anchor = segment::snap_to_boundary(&self.text, anchor);
        true
    }

    /// Remove and return the selected text (Ctrl+X).
    pub fn cut(&mut self) -> Option<String> {
        let selected = self.selected_text().to_owned();
        self.delete_range(self.selection(), false).then_some(selected)
    }

    /// Put the caret at `offset` (snapped to a cluster boundary); with
    /// `extend` the selection grows or shrinks to there.
    pub fn move_to(&mut self, offset: usize, extend: bool) {
        self.cursor = segment::snap_to_boundary(&self.text, offset.min(self.text.len()));
        if !extend {
            self.anchor = self.cursor;
        }
        self.last_edit = None;
    }

    pub fn move_left(&mut self, extend: bool) {
        // Without Shift, a selection collapses to its near end.
        let target = if self.has_selection() && !extend {
            self.selection().start
        } else {
            segment::prev_boundary(&self.text, self.cursor)
        };
        self.move_to(target, extend);
    }

    pub fn move_right(&mut self, extend: bool) {
        let target = if self.has_selection() && !extend {
            self.selection().end
        } else {
            segment::next_boundary(&self.text, self.cursor)
        };
        self.move_to(target, extend);
    }

    pub fn move_word_left(&mut self, extend: bool) {
        self.move_to(segment::prev_word(&self.text, self.cursor), extend);
    }

    pub fn move_word_right(&mut self, extend: bool) {
        self.move_to(segment::next_word(&self.text, self.cursor), extend);
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.cursor = self.text.len();
        self.last_edit = None;
    }

    pub fn select(&mut self, range: Range<usize>) {
        self.move_to(range.start, false);
        self.move_to(range.end, true);
    }

    /// Select the word at `offset` (double click).
    pub fn select_word_at(&mut self, offset: usize) {
        self.select(segment::word_at(&self.text, offset));
    }
}

/// How text offsets map to offsets in what is shown.
enum Shown {
    /// The text itself.
    Plain,
    /// Every cluster shown as a bullet.
    Masked,
    /// Text being composed by an input method is shown at the caret.
    Composing { at: usize, len: usize },
}

const BULLET: char = '•';

type TextCallback<M> = Box<dyn Fn(&str) -> M>;
type MarkCallback<M> = Box<dyn Fn(usize) -> M>;

/// A text field (one line) or text area (several lines, growing with its
/// content up to a limit, then scrolling).
///
/// Keys: arrows, Home/End, Ctrl+arrows by word, Shift to select, Ctrl+A,
/// Ctrl+C/X/V, Ctrl+Z / Ctrl+Y (or Ctrl+Shift+Z), Backspace/Delete (with
/// Ctrl: a word). Mouse: click, drag, double click (word), triple click
/// (all). Input methods: composing text is shown underlined at the caret.
///
/// Ranges of the text can be marked with a wavy line ([`TextInput::set_marks`]);
/// what a mark means is the owner's business, who is told of a right click
/// on one.
pub struct TextInput<M> {
    base: Base,
    buffer: EditBuffer,
    multiline: bool,
    password: bool,
    placeholder: String,
    min_lines: usize,
    max_lines: usize,
    /// In a text area: Enter submits and Shift+Enter breaks the line.
    submit_on_enter: bool,
    on_change: Option<TextCallback<M>>,
    on_submit: Option<TextCallback<M>>,
    on_caret: Option<Box<dyn Fn() -> M>>,
    on_mark: Option<MarkCallback<M>>,
    on_menu: Option<Box<dyn Fn() -> M>>,
    /// Where the owner knows the caret to be.
    told_cursor: usize,
    /// Marked ranges of the text, in order, and the one being dealt with.
    marks: Vec<Range<usize>>,
    current_mark: Option<Range<usize>>,
    /// Text being composed and the caret range within it.
    preedit: Option<(String, Option<(usize, usize)>)>,
    /// What is shown (differs from the text when masked or composing).
    shown: String,
    layout: Option<(i32, f32, TextLayout)>,
    scroll: Point,
    /// The column Up and Down try to keep.
    goal_x: Option<f32>,
    caret_visible: bool,
    selecting: bool,
    lines_shown: usize,
    /// No frame or background: for a field inside something that has them.
    bare: bool,
}

impl<M> std::fmt::Debug for TextInput<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextInput")
            .field("text", if self.password { &"***" } else { &self.buffer.text })
            .field("cursor", &self.buffer.cursor)
            .finish_non_exhaustive()
    }
}

/// A single-line [`TextInput`].
pub type TextField<M> = TextInput<M>;
/// A multi-line [`TextInput`].
pub type TextArea<M> = TextInput<M>;

const PAD_X: f32 = 10.0;
const PAD_Y: f32 = 7.0;
const BLINK: Duration = Duration::from_millis(530);

impl<M> TextInput<M> {
    fn with(multiline: bool) -> Self {
        Self {
            base: Base::default(),
            buffer: EditBuffer::new(multiline),
            multiline,
            password: false,
            placeholder: String::new(),
            min_lines: 1,
            max_lines: if multiline { 6 } else { 1 },
            submit_on_enter: false,
            on_change: None,
            on_submit: None,
            on_caret: None,
            on_mark: None,
            on_menu: None,
            told_cursor: 0,
            marks: Vec::new(),
            current_mark: None,
            preedit: None,
            shown: String::new(),
            layout: None,
            scroll: Point::default(),
            goal_x: None,
            caret_visible: false,
            selecting: false,
            lines_shown: 1,
            bare: false,
        }
    }

    /// One line; Enter submits.
    pub fn field() -> Self {
        Self::with(false)
    }

    /// Several lines; grows from `min_lines` to `max_lines`, then scrolls.
    pub fn area() -> Self {
        Self::with(true)
    }

    /// A field that shows bullets instead of its text.
    pub fn password() -> Self {
        Self { password: true, ..Self::with(false) }
    }

    pub fn placeholder(mut self, text: impl Into<String>) -> Self {
        self.placeholder = text.into();
        self
    }

    pub fn lines(mut self, min: usize, max: usize) -> Self {
        self.min_lines = min.max(1);
        self.max_lines = max.max(self.min_lines);
        self
    }

    /// For a message composer: Enter sends, Shift+Enter breaks the line.
    pub fn submit_on_enter(mut self) -> Self {
        self.submit_on_enter = true;
        self
    }

    /// Called with the text after every change.
    pub fn on_change(mut self, f: impl Fn(&str) -> M + 'static) -> Self {
        self.on_change = Some(Box::new(f));
        self
    }

    /// Called with the text when Enter is pressed.
    pub fn on_submit(mut self, f: impl Fn(&str) -> M + 'static) -> Self {
        self.on_submit = Some(Box::new(f));
        self
    }

    /// Called when the user moved the caret without changing the text.
    pub fn on_caret(mut self, f: impl Fn() -> M + 'static) -> Self {
        self.on_caret = Some(Box::new(f));
        self
    }

    /// Called for a right click on a marked range, with the place in the
    /// text that was clicked.
    pub fn on_mark(mut self, f: impl Fn(usize) -> M + 'static) -> Self {
        self.on_mark = Some(Box::new(f));
        self
    }

    /// Message for a right click anywhere else in the field. Caret and
    /// selection stay as they are: the menu may be about them.
    #[must_use]
    pub fn on_menu(mut self, f: impl Fn() -> M + 'static) -> Self {
        self.on_menu = Some(Box::new(f));
        self
    }

    pub fn text_value(mut self, text: &str) -> Self {
        self.set_text(text);
        self
    }

    /// Draw no frame and no background.
    pub fn bare(mut self) -> Self {
        self.bare = true;
        self
    }

    pub fn text(&self) -> &str {
        self.buffer.text()
    }

    pub fn set_text(&mut self, text: &str) {
        self.buffer.set_text(text);
        self.changed();
    }

    pub fn clear(&mut self) {
        self.set_text("");
    }

    /// Insert at the caret, replacing the selection (an emoji picker, a
    /// pasted file name).
    pub fn insert(&mut self, text: &str) {
        self.buffer.insert(text);
        self.changed();
    }

    pub fn buffer(&self) -> &EditBuffer {
        &self.buffer
    }

    pub fn select_all(&mut self) {
        self.buffer.select_all();
    }

    /// Go on with the text, caret and undo steps of another field (this
    /// one was built in its place).
    pub fn set_buffer(&mut self, buffer: EditBuffer) {
        self.buffer = buffer;
        self.changed();
    }

    /// See [`EditBuffer::replace_range`].
    pub fn replace_range(&mut self, range: Range<usize>, text: &str) -> bool {
        let done = self.buffer.replace_range(range, text);
        self.changed();
        done
    }

    /// Put the caret at `offset`, as [`EditBuffer::move_to`], with nothing
    /// selected. True when that changed anything.
    pub fn set_caret(&mut self, offset: usize) -> bool {
        let moves = self.buffer.cursor() != offset || self.buffer.has_selection();
        if moves {
            self.buffer.move_to(offset, false);
            self.goal_x = None;
        }
        self.told_cursor = self.buffer.cursor();
        moves
    }

    /// Mark these ranges of the text (in order) with a wavy line; `current`
    /// is one of them, shown on a band. They hold until the next call: the
    /// owner sets them again after a change of the text. True when that
    /// changed anything; use it with [`crate::Ui::repaint_with`].
    pub fn set_marks(&mut self, marks: &[Range<usize>], current: Option<Range<usize>>) -> bool {
        if self.marks == marks && self.current_mark == current {
            return false;
        }
        self.marks.clear();
        self.marks.extend_from_slice(marks);
        self.current_mark = current;
        true
    }

    pub fn marks(&self) -> &[Range<usize>] {
        &self.marks
    }

    /// A marked range as offsets in what is shown, if the text still has it.
    fn shown_mark(&self, mark: &Range<usize>) -> Option<Range<usize>> {
        self.buffer.text.get(mark.clone())?;
        (!self.password).then(|| self.text_to_shown(mark.start)..self.text_to_shown(mark.end))
    }

    /// The place in the text under a point that is on a marked range.
    fn marked_place(&mut self, cx: &LayoutCx<'_>, pos: Point) -> Option<usize> {
        let inner = self.inner(cx.theme);
        let (x, y) = (pos.x - inner.x + self.scroll.x, pos.y - inner.y + self.scroll.y);
        self.ensure(cx, inner.w);
        let layout = &self.layout.as_ref()?.2;
        let mark = self.marks.iter().find(|mark| {
            let range = self.shown_mark(mark).unwrap_or_default();
            layout.selection_rects(range).iter().any(|rect| rect.contains(Point::new(x, y)))
        })?;
        Some(mark.start)
    }

    /// Where a range of the text is on screen (its first line), to open a
    /// menu there; for [`crate::Ui::locate`].
    pub fn range_rect(&mut self, cx: &LayoutCx<'_>, range: Range<usize>) -> Option<Rect> {
        let shown = self.shown_mark(&range)?;
        // Scrolled as it will be painted; the field may not have been yet.
        self.reveal_caret(cx);
        let inner = self.inner(cx.theme);
        let rect = *self.layout.as_ref()?.2.selection_rects(shown).first()?;
        Some(rect.translate(inner.x - self.scroll.x, inner.y - self.scroll.y))
    }

    /// Whether the caret is on the first line as it is painted, where a long
    /// line takes several; for [`crate::Ui::locate`].
    pub fn caret_on_first_line(&mut self, cx: &LayoutCx<'_>) -> bool {
        let inner = self.inner(cx.theme);
        let cursor = self.shown_cursor();
        self.ensure(cx, inner.w).line_of(cursor) == 0
    }

    fn changed(&mut self) {
        self.layout = None;
        self.goal_x = None;
        self.told_cursor = self.buffer.cursor();
    }

    fn mapping(&self) -> Shown {
        match &self.preedit {
            _ if self.password => Shown::Masked,
            Some((text, _)) if !text.is_empty() => {
                Shown::Composing { at: self.buffer.selection().start, len: text.len() }
            }
            _ => Shown::Plain,
        }
    }

    /// Offset in the text to offset in what is shown.
    fn text_to_shown(&self, offset: usize) -> usize {
        match self.mapping() {
            Shown::Plain => offset,
            Shown::Masked => segment::clusters(&self.buffer.text[..offset]).count() * BULLET.len_utf8(),
            Shown::Composing { at, len } => {
                if offset > at {
                    offset + len
                } else {
                    offset
                }
            }
        }
    }

    fn shown_to_text(&self, offset: usize) -> usize {
        match self.mapping() {
            Shown::Plain => offset,
            Shown::Masked => {
                let index = offset / BULLET.len_utf8();
                segment::clusters(&self.buffer.text).nth(index).map_or(self.buffer.text.len(), |(start, _)| start)
            }
            Shown::Composing { at, len } => {
                if offset <= at {
                    offset
                } else {
                    offset.saturating_sub(len).max(at)
                }
            }
        }
    }

    /// The face the text is measured and painted in: on a character grid
    /// the monospace one, or the letters would not fill their cells.
    fn style(theme: &Theme) -> TextStyle {
        TextStyle { mono: theme.grid, ..TextStyle::new(theme.text_px()) }
    }

    fn inner(&self, theme: &Theme) -> Rect {
        self.base.rect.inset_xy(theme.px(PAD_X), theme.px(PAD_Y))
    }

    /// The layout of what is shown, for the current width.
    fn ensure(&mut self, cx: &LayoutCx<'_>, inner_width: i32) -> &TextLayout {
        let scale = cx.theme.text_px();
        let stale = self.layout.as_ref().is_none_or(|(width, px, _)| *width != inner_width || *px != scale);
        if stale {
            self.shown = match self.mapping() {
                Shown::Plain => self.buffer.text.clone(),
                Shown::Masked => {
                    segment::clusters(&self.buffer.text).map(|_| BULLET).collect()
                }
                Shown::Composing { at, .. } => {
                    let composing = self.preedit.as_ref().map_or("", |(text, _)| text.as_str());
                    let range = self.buffer.selection();
                    format!("{}{}{}", &self.buffer.text[..at], composing, &self.buffer.text[range.end..])
                }
            };
            let mut options = TextOptions {
                max_width: if self.multiline { inner_width as f32 } else { f32::INFINITY },
                wrap: self.multiline,
                ..TextOptions::default()
            };
            let mut spans = self.spans(cx.theme);
            crate::text::fit_to_theme(cx.fonts.metrics(), cx.theme, &mut spans, &mut options);
            let layout = TextLayout::new(cx.fonts.metrics(), &self.shown, &spans, &options);
            self.layout = Some((inner_width, scale, layout));
        }
        &self.layout.as_ref().expect("just set").2
    }

    fn spans(&self, theme: &Theme) -> Vec<Span> {
        let style = Self::style(theme);
        match self.mapping() {
            Shown::Composing { at, len } => vec![
                Span { end: at, style },
                Span { end: at + len, style: style.underline() },
                Span { end: usize::MAX, style },
            ],
            _ => vec![Span { end: usize::MAX, style }],
        }
    }

    /// Where the caret is in what is shown.
    fn shown_cursor(&self) -> usize {
        match (&self.preedit, self.mapping()) {
            (Some((_, Some((_, end)))), Shown::Composing { at, len }) => at + (*end).min(len),
            (Some(_), Shown::Composing { at, len }) => at + len,
            _ => self.text_to_shown(self.buffer.cursor()),
        }
    }

    /// Scroll so that the caret is in view.
    fn reveal_caret(&mut self, cx: &LayoutCx<'_>) {
        let inner = self.inner(cx.theme);
        let cursor = self.shown_cursor();
        let layout = self.ensure(cx, inner.w);
        let caret = layout.caret(cursor);
        let (height, width) = (layout.height(), layout.width());
        let mut scroll = self.scroll;
        if self.multiline {
            scroll.y = scroll.y.min(caret.top).max(caret.top + caret.height - inner.h);
            scroll.y = scroll.y.clamp(0, (height - inner.h).max(0));
            scroll.x = 0;
        } else {
            let x = caret.x as i32;
            scroll.x = scroll.x.min(x).max(x - inner.w + 1);
            scroll.x = scroll.x.clamp(0, (width.ceil() as i32 - inner.w + 1).max(0));
            scroll.y = 0;
        }
        self.scroll = scroll;
    }

    fn offset_at(&mut self, cx: &LayoutCx<'_>, pos: Point) -> usize {
        let inner = self.inner(cx.theme);
        let scroll = self.scroll;
        let layout = self.ensure(cx, inner.w);
        let shown = layout.hit((pos.x - inner.x + scroll.x) as f32, pos.y - inner.y + scroll.y);
        self.shown_to_text(shown)
    }

    /// After anything that moves the caret or changes the text.
    fn refresh(&mut self, cx: &mut EventCx<'_, M>, text_changed: bool) {
        if text_changed {
            self.changed();
            if let Some(on_change) = &self.on_change {
                cx.emit(on_change(self.buffer.text()));
            }
        } else if self.told_cursor != self.buffer.cursor() {
            self.told_cursor = self.buffer.cursor();
            if let Some(on_caret) = &self.on_caret {
                cx.emit(on_caret());
            }
        }
        let layout_cx = cx.layout_cx();
        let inner = self.inner(cx.theme);
        let lines = self.ensure(&layout_cx, inner.w).line_count().clamp(self.min_lines, self.max_lines);
        if lines != self.lines_shown {
            // The area grows or shrinks: everything around it moves.
            cx.request_layout();
        }
        self.reveal_caret(&layout_cx);
        self.caret_visible = true;
        cx.request_timer(self.base.id, BLINK);
        cx.request_paint(self.base.rect);
        let area = self.caret_rect(&layout_cx);
        cx.set_ime_area(Some(area));
    }

    fn caret_rect(&mut self, cx: &LayoutCx<'_>) -> Rect {
        let inner = self.inner(cx.theme);
        let cursor = self.shown_cursor();
        let scroll = self.scroll;
        let caret = self.ensure(cx, inner.w).caret(cursor);
        // On a character grid the caret is a block one cell wide, as in a terminal.
        let width = if cx.theme.grid { crate::text::grid_cell(cx.fonts.metrics(), cx.theme).round() as i32 } else { cx.theme.px(1.5).max(1) };
        Rect::new(inner.x + caret.x.round() as i32 - scroll.x, inner.y + caret.top - scroll.y, width, caret.height)
    }

    fn handle_key(&mut self, cx: &mut EventCx<'_, M>, key: &KeyEvent) -> bool {
        let (shift, ctrl) = (key.mods.shift, key.mods.ctrl);
        if key.mods.alt || key.mods.logo {
            return false;
        }
        let layout_cx = cx.layout_cx();
        let inner_width = self.inner(cx.theme).w;
        let mut text_changed = false;
        let mut keep_goal = false;
        match key.key {
            Key::Left if ctrl => self.buffer.move_word_left(shift),
            Key::Right if ctrl => self.buffer.move_word_right(shift),
            Key::Left => self.buffer.move_left(shift),
            Key::Right => self.buffer.move_right(shift),
            Key::Up | Key::Down if self.multiline && !ctrl => {
                let cursor = self.text_to_shown(self.buffer.cursor());
                let direction = if key.key == Key::Up { -1 } else { 1 };
                let goal_x = self.goal_x;
                let layout = self.ensure(&layout_cx, inner_width);
                let x = goal_x.unwrap_or_else(|| layout.caret(cursor).x);
                match layout.vertical_move(cursor, direction, x) {
                    Some(target) => {
                        let target = self.shown_to_text(target);
                        self.buffer.move_to(target, shift);
                        self.goal_x = Some(x);
                        keep_goal = true;
                    }
                    // On the first or last line: to the very start or end,
                    // and if already there, let the key go (history,
                    // moving between fields...).
                    None => {
                        let edge = if direction < 0 { 0 } else { self.buffer.text().len() };
                        if self.buffer.cursor() == edge && !shift {
                            return false;
                        }
                        self.buffer.move_to(edge, shift);
                    }
                }
            }
            Key::Home | Key::End => {
                let target = if ctrl || !self.multiline {
                    if key.key == Key::Home { 0 } else { self.buffer.text().len() }
                } else {
                    let cursor = self.text_to_shown(self.buffer.cursor());
                    let layout = self.ensure(&layout_cx, inner_width);
                    let line = layout.line(layout.line_of(cursor));
                    let shown = line.map_or(0, |l| if key.key == Key::Home { l.start } else { l.end });
                    self.shown_to_text(shown)
                };
                self.buffer.move_to(target, shift);
            }
            Key::Backspace => text_changed = if ctrl { self.buffer.backspace_word() } else { self.buffer.backspace() },
            Key::Delete if shift && !ctrl => {
                if let Some(cut) = self.cut() {
                    cx.clipboard.set_text(&cut);
                    text_changed = true;
                }
            }
            Key::Delete => text_changed = if ctrl { self.buffer.delete_word() } else { self.buffer.delete() },
            Key::Enter => {
                let submits = !self.multiline || (self.submit_on_enter && !shift && !ctrl);
                if submits {
                    return match &self.on_submit {
                        Some(on_submit) => {
                            cx.emit(on_submit(self.buffer.text()));
                            true
                        }
                        // Nobody asked: a dialog around may want the key.
                        None => false,
                    };
                }
                text_changed = self.buffer.insert("\n");
            }
            Key::Char('a') if ctrl => self.buffer.select_all(),
            Key::Char('c') | Key::Insert if ctrl => {
                if self.buffer.has_selection() && !self.password {
                    cx.clipboard.set_text(self.buffer.selected_text());
                }
            }
            Key::Char('x') if ctrl => {
                if let Some(cut) = self.cut() {
                    cx.clipboard.set_text(&cut);
                    text_changed = true;
                }
            }
            Key::Char('v') if ctrl => {
                if let Some(text) = cx.clipboard.get_text() {
                    text_changed = self.buffer.insert(&text);
                }
            }
            Key::Insert if shift => {
                if let Some(text) = cx.clipboard.get_text() {
                    text_changed = self.buffer.insert(&text);
                }
            }
            Key::Char('z') if ctrl && !shift => text_changed = self.buffer.undo(),
            Key::Char('y') if ctrl => text_changed = self.buffer.redo(),
            Key::Char('z') if ctrl && shift => text_changed = self.buffer.redo(),
            _ if ctrl => return false,
            _ => match key.text.as_deref() {
                Some(text) if !text.chars().any(char::is_control) => text_changed = self.buffer.insert(text),
                _ => return false,
            },
        }
        if !keep_goal {
            self.goal_x = None;
        }
        self.refresh(cx, text_changed);
        true
    }

    fn cut(&mut self) -> Option<String> {
        // A password is not to be read back through the clipboard.
        if self.password {
            return None;
        }
        self.buffer.cut()
    }
}

impl<M: 'static> Widget<M> for TextInput<M> {
    fn base(&self) -> &Base {
        &self.base
    }

    fn base_mut(&mut self) -> &mut Base {
        &mut self.base
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_>, bc: Constraints) -> Size {
        let (pad_x, pad_y) = (cx.theme.px(PAD_X), cx.theme.px(PAD_Y));
        let width = if bc.is_width_bounded() { bc.max.w } else { cx.theme.px(220.0).max(bc.min.w) };
        let (min_lines, max_lines) = (self.min_lines, self.max_lines);
        let layout = self.ensure(cx, (width - 2 * pad_x).max(0));
        let line_height = layout.line(0).map_or(1, |line| line.height);
        let lines = layout.line_count().clamp(min_lines, max_lines);
        self.lines_shown = lines;
        Size::new(width, lines as i32 * line_height + 2 * pad_y)
    }

    fn paint(&mut self, cx: &mut PaintCx<'_, '_>) {
        let rect = self.base.rect;
        let theme = cx.theme;
        let focused = cx.is_focused(self.base.id);
        if !self.bare {
            let radius = theme.radius(8.0);
            cx.canvas.fill_rounded(rect, radius, theme.background);
            let (color, thickness) = if focused { (theme.accent, theme.pxf(1.5)) } else { (theme.border, theme.pxf(1.0)) };
            cx.canvas.stroke_rounded(rect, radius, thickness.max(1.0), color);
        }
        let inner = self.inner(theme);
        let layout_cx = cx.layout_cx();
        self.reveal_caret(&layout_cx);
        let origin = Point::new(inner.x - self.scroll.x, inner.y - self.scroll.y);
        cx.canvas.push_clip(inner.inset_xy(-1, 0));
        if self.buffer.is_empty() && self.shown.is_empty() {
            let mut spans = [Span { end: usize::MAX, style: Self::style(theme) }];
            let mut options = TextOptions::single_line(inner.w as f32);
            crate::text::fit_to_theme(cx.fonts.metrics(), theme, &mut spans, &mut options);
            let layout = TextLayout::new(cx.fonts.metrics(), &self.placeholder, &spans, &options);
            layout.paint(cx.canvas, cx.fonts, &self.placeholder, &spans, inner.origin(), theme.muted);
        } else {
            let selection = self.buffer.selection();
            let selection = (focused && !selection.is_empty() && self.preedit.is_none())
                .then(|| (self.text_to_shown(selection.start)..self.text_to_shown(selection.end), theme.selection));
            let spans = self.spans(theme);
            if let Some((_, _, layout)) = &self.layout {
                if let Some(current) = self.current_mark.as_ref().and_then(|mark| self.shown_mark(mark)) {
                    for rect in layout.selection_rects(current) {
                        cx.canvas.fill_rect(rect.translate(origin.x, origin.y), theme.band);
                    }
                }
                layout.paint_selected(cx.canvas, cx.fonts, &self.shown, &spans, origin, theme.text, selection);
                for mark in self.marks.iter().filter_map(|mark| self.shown_mark(mark)) {
                    layout.paint_wave(cx.canvas, mark, origin, theme.text_px(), theme.mark);
                }
            }
        }
        if focused && self.caret_visible && cx.state.window_focused {
            let caret = self.caret_rect(&layout_cx);
            if theme.grid {
                // See-through, so the character under the block stays readable.
                cx.canvas.fill_rect_alpha(caret, theme.text, 150);
            } else {
                cx.canvas.fill_rect(caret, theme.text);
            }
        }
        cx.canvas.pop_clip();
    }

    fn event(&mut self, cx: &mut EventCx<'_, M>, event: &Event) -> bool {
        let id = self.base.id;
        match event {
            Event::PointerMove { pos, .. } => {
                cx.set_hot(id);
                cx.set_cursor(Cursor::Text);
                if self.selecting {
                    let offset = self.offset_at(&cx.layout_cx(), *pos);
                    if offset != self.buffer.cursor() {
                        self.buffer.move_to(offset, true);
                        self.refresh(cx, false);
                    }
                }
                true
            }
            Event::PointerDown { pos, button: PointerButton::Left, clicks, mods } => {
                let offset = self.offset_at(&cx.layout_cx(), *pos);
                match clicks {
                    2 => self.buffer.select_word_at(offset),
                    3 => self.buffer.select_all(),
                    _ => self.buffer.move_to(offset, mods.shift),
                }
                self.selecting = *clicks == 1;
                self.goal_x = None;
                cx.capture_pointer(id);
                cx.request_focus(id);
                self.refresh(cx, false);
                true
            }
            Event::PointerDown { pos, button: PointerButton::Right, .. } => {
                let message = match (self.marked_place(&cx.layout_cx(), *pos), &self.on_mark, &self.on_menu) {
                    (Some(place), Some(on_mark), _) => Some(on_mark(place)),
                    (_, _, Some(on_menu)) => Some(on_menu()),
                    _ => None,
                };
                let used = message.is_some();
                message.into_iter().for_each(|message| cx.emit(message));
                used
            }
            Event::PointerUp { button: PointerButton::Left, .. } => {
                self.selecting = false;
                true
            }
            Event::PointerLeave => true,
            Event::Key(key) => self.handle_key(cx, key),
            Event::Ime(Ime::Preedit(text, range)) => {
                self.preedit = (!text.is_empty()).then(|| (text.clone(), *range));
                self.changed();
                self.refresh(cx, false);
                true
            }
            Event::Ime(Ime::Commit(text)) => {
                self.preedit = None;
                self.changed();
                let changed = self.buffer.insert(text);
                self.refresh(cx, changed);
                true
            }
            Event::Focus(true) => {
                self.refresh(cx, false);
                true
            }
            Event::Focus(false) => {
                if self.preedit.take().is_some() {
                    self.changed();
                }
                self.caret_visible = false;
                self.selecting = false;
                cx.set_ime_area(None);
                cx.request_paint(self.base.rect);
                true
            }
            Event::Timer => {
                // No blinking, and so no waking up twice a second, while
                // the window is in the background; `Focus(true)` starts
                // it again.
                if cx.is_focused(id) && cx.state.window_focused {
                    self.caret_visible = !self.caret_visible;
                    cx.request_timer(id, BLINK);
                    let caret = self.caret_rect(&cx.layout_cx());
                    cx.request_paint(caret);
                }
                true
            }
            _ => false,
        }
    }

    fn focusable(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{Id, Mods, WidgetExt};
    use crate::harness::Harness;
    use crate::layout::column;

    const FAMILY: &str = "👨\u{200d}👩\u{200d}👧";

    fn buffer(text: &str) -> EditBuffer {
        let mut b = EditBuffer::new(true);
        b.set_text(text);
        b
    }

    #[test]
    fn typing_replaces_the_selection() {
        let mut b = buffer("hello world");
        b.select(0..5);
        assert_eq!(b.selected_text(), "hello");
        assert!(b.insert("bye"));
        assert_eq!((b.text(), b.cursor(), b.has_selection()), ("bye world", 3, false));
        assert!(!b.insert(""));
    }

    #[test]
    fn a_range_is_replaced_as_one_step_and_the_caret_stays_with_its_text() {
        let mut b = buffer("hello wrold day");
        assert!(b.replace_range(6..11, "worldly"));
        assert_eq!((b.text(), b.cursor()), ("hello worldly day", 17));
        b.undo();
        assert_eq!((b.text(), b.cursor()), ("hello wrold day", 15));
        b.redo();
        b.move_to(2, false);
        b.replace_range(6..13, "x");
        assert_eq!((b.text(), b.cursor()), ("hello x day", 2));
        b.move_to(6, false);
        b.move_to(7, true);
        b.replace_range(0..5, "bye");
        assert_eq!(b.selected_text(), "x", "the selection too");
        assert!(!b.replace_range(9..99, "") && !buffer("é").replace_range(1..2, ""));
    }

    #[test]
    fn marks_are_painted_clicked_and_followed() {
        #[derive(Debug, Clone, PartialEq)]
        enum Said {
            Mark(usize),
            Menu,
            Caret,
            Text,
        }
        let id = Id::named(1);
        let field = TextInput::area().on_mark(Said::Mark).on_caret(|| Said::Caret).on_change(|_| Said::Text).text_value("aaa bbb ccc").with_id(id);
        let mut h = Harness::new(column().child(field), 200, 60);
        h.ui.focus(Some(id));
        h.render();
        let before = h.pixels().to_vec();
        let marks = [4..7, 8..11];
        h.ui.repaint_with::<TextInput<Said>>(id, |field| field.set_marks(&marks, None));
        assert!(h.ui.needs_paint());
        h.render();
        assert_ne!(h.pixels(), &before[..], "the wave is drawn");
        h.ui.repaint_with::<TextInput<Said>>(id, |field| field.set_marks(&marks, None));
        assert!(!h.ui.needs_paint(), "the same marks cost nothing");
        let rect = h.ui.locate::<TextInput<Said>, _>(id, |field, cx| field.range_rect(cx, 4..7)).flatten().unwrap();
        h.messages();
        h.right_click(rect.center().x, rect.center().y);
        assert_eq!(h.messages(), [Said::Mark(4)]);
        h.right_click(rect.x - 10, rect.center().y);
        assert!(h.messages().is_empty(), "beside the mark");
        h.ui.with::<TextInput<Said>, _>(id, |field| {
            field.buffer.select(0..3);
            field.on_menu = Some(Box::new(|| Said::Menu));
        });
        h.right_click(rect.x - 10, rect.center().y);
        assert_eq!(h.messages(), [Said::Menu]);
        assert_eq!(h.ui.read::<TextInput<Said>, _>(id, |field| field.buffer().selection()), Some(0..3), "a menu may be about it");
        h.right_click(rect.center().x, rect.center().y);
        assert_eq!(h.messages(), [Said::Mark(4)], "a mark has its own menu");
        h.ui.with::<TextInput<Said>, _>(id, |field| {
            assert!(field.set_caret(3) && !field.buffer().has_selection(), "at the caret's own place, too");
            assert!(!field.set_caret(3));
            field.set_caret(11);
        });
        h.messages();
        h.key(Key::Left, Mods::NONE);
        assert_eq!(h.messages(), [Said::Caret]);
        h.type_text("x");
        assert_eq!(h.messages(), [Said::Text], "one report for one change");
        // Marks of a text that is gone are left out, not drawn wrongly.
        h.ui.with::<TextInput<Said>, _>(id, |field| field.set_text("é"));
        h.ui.repaint_with::<TextInput<Said>>(id, |field| field.set_marks(&[1..2, 4..7], Some(4..7)));
        h.render();
    }

    /// A field that got the focus before it had a place scrolled for a
    /// width of nothing, and a menu at one of its words opened far away.
    #[test]
    fn on_a_character_grid_the_text_is_painted_in_the_face_it_is_measured_in() {
        use caute_draw::Look;
        assert!(TextInput::<()>::style(&Theme::of(Look::Terminal, true)).mono);
        assert!(!TextInput::<()>::style(&Theme::of(Look::Soft, true)).mono);
    }

    #[test]
    fn a_range_is_found_where_it_will_be_painted() {
        let id = Id::named(1);
        let mut h: Harness<()> = Harness::new(column().child(TextInput::area().text_value("aaa bbb ccc").with_id(id)), 200, 60);
        h.ui.focus(Some(id));
        let place = |h: &mut Harness<()>| h.ui.locate::<TextInput<()>, _>(id, |field, cx| field.range_rect(cx, 4..7)).flatten().unwrap();
        let early = place(&mut h);
        h.render();
        assert_eq!(early, place(&mut h));
        assert!(early.y >= 0, "{early:?}");
    }

    #[test]
    fn clusters_are_stepped_over_and_deleted_whole() {
        let text = format!("a{FAMILY}e\u{301}🇫🇷z");
        let mut b = buffer(&text);
        b.move_left(false); // before z
        b.move_left(false); // before the flag
        assert_eq!(b.cursor(), text.len() - 1 - "🇫🇷".len());
        b.backspace(); // the accented e goes as one
        assert_eq!(b.text(), format!("a{FAMILY}🇫🇷z"));
        b.backspace(); // the whole family
        assert_eq!(b.text(), "a🇫🇷z");
        assert_eq!(b.cursor(), 1);
        b.delete(); // the flag
        assert_eq!(b.text(), "az");
        b.delete();
        b.delete();
        assert_eq!(b.text(), "a");
        assert!(!b.delete(), "nothing after the caret");
        b.backspace();
        assert!(!b.backspace(), "nothing before the caret");
        // An offset inside a cluster is moved to its start.
        let mut b = buffer(&text);
        b.move_to(3, false);
        assert_eq!(b.cursor(), 1);
    }

    #[test]
    fn movement_and_selection() {
        let mut b = buffer("one two three");
        b.move_to(0, false);
        b.move_word_right(false);
        assert_eq!(b.cursor(), 3);
        b.move_word_right(true);
        assert_eq!(b.selected_text(), " two");
        // Without Shift, a selection collapses to the side moved to.
        b.move_left(false);
        assert_eq!((b.cursor(), b.has_selection()), (3, false));
        b.move_word_right(true);
        b.move_right(false);
        assert_eq!(b.cursor(), 7);
        b.move_right(true);
        b.move_right(true);
        b.move_left(true);
        assert_eq!(b.selected_text(), " ");
        b.select_all();
        assert_eq!(b.selection(), 0..13);
        b.select_word_at(5);
        assert_eq!(b.selected_text(), "two");
        b.move_word_left(false);
        assert_eq!(b.cursor(), 4);
        b.move_to(999, false);
        assert_eq!(b.cursor(), 13);
    }

    #[test]
    fn word_deletion_and_cut() {
        let mut b = buffer("one two three");
        assert!(b.backspace_word());
        assert_eq!(b.text(), "one two ");
        b.move_to(0, false);
        assert!(b.delete_word());
        assert_eq!(b.text(), " two ");
        b.select(1..4);
        assert_eq!(b.cut().as_deref(), Some("two"));
        assert_eq!(b.text(), "  ");
        assert_eq!(b.cut(), None);
    }

    #[test]
    fn undo_and_redo_group_typing_by_word() {
        let mut b = buffer("");
        for ch in "hello world".chars() {
            b.insert(&ch.to_string());
        }
        assert!(b.undo());
        assert_eq!(b.text(), "hello ", "the last word goes first");
        assert!(b.undo());
        assert_eq!(b.text(), "");
        assert!(!b.undo());
        assert!(b.redo());
        assert!(b.redo());
        assert_eq!((b.text(), b.cursor()), ("hello world", 11));
        assert!(!b.redo());

        // Moving the caret ends a group; a paste is a step of its own.
        b.move_left(false);
        b.insert("X");
        b.insert("pasted text");
        b.backspace();
        b.backspace();
        b.undo();
        assert_eq!(b.text(), "hello worlXpasted textd", "both erasures are one step");
        b.undo();
        assert_eq!(b.text(), "hello worlXd");
        b.undo();
        assert_eq!(b.text(), "hello world");
        // A new edit after undo forgets what could be redone.
        b.insert("!");
        assert!(!b.redo());
    }

    #[test]
    fn input_is_cleaned() {
        let mut single = EditBuffer::new(false);
        single.insert("a\r\nb\nc\u{7}\u{1b}d\te");
        assert_eq!(single.text(), "a b cd\te");
        let mut multi = EditBuffer::new(true);
        multi.insert("a\r\nb\rc");
        assert_eq!(multi.text(), "a\nb\nc");
        multi.set_text("x\u{0}y");
        assert_eq!(multi.text(), "xy");
    }

    #[derive(Debug, PartialEq)]
    enum Msg {
        Changed(String),
        Submit(String),
    }

    const ID: Id = Id::named(1);

    fn harness(input: TextInput<Msg>) -> Harness<Msg> {
        let input = input.on_change(|t| Msg::Changed(t.into())).on_submit(|t| Msg::Submit(t.into()));
        let mut h = Harness::new(column().child(input.with_id(ID)), 300, 200);
        h.render();
        h.click(20, 15);
        h
    }

    fn text(h: &mut Harness<Msg>) -> String {
        h.ui.with::<TextInput<Msg>, _>(ID, |t| t.text().to_owned()).unwrap()
    }

    fn selection(h: &mut Harness<Msg>) -> String {
        h.ui.with::<TextInput<Msg>, _>(ID, |t| t.buffer().selected_text().to_owned()).unwrap()
    }

    #[test]
    fn field_types_submits_and_reports_changes() {
        let mut h = harness(TextInput::field());
        h.type_text("hi");
        assert_eq!(h.messages(), [Msg::Changed("h".into()), Msg::Changed("hi".into())]);
        h.key(Key::Enter, Mods::NONE);
        assert_eq!(h.messages(), [Msg::Submit("hi".into())]);
        h.key(Key::Home, Mods::NONE);
        h.type_text("oh ");
        assert_eq!(text(&mut h), "oh hi");
        h.key(Key::End, Mods::SHIFT);
        assert_eq!(selection(&mut h), "hi");
        h.key(Key::Backspace, Mods::NONE);
        assert_eq!(text(&mut h), "oh ");
        h.key(Key::Char('z'), Mods::CTRL);
        assert_eq!(text(&mut h), "oh hi");
        h.key(Key::Char('z'), Mods::CTRL_SHIFT);
        assert_eq!(text(&mut h), "oh ");
        h.render();
    }

    #[test]
    fn clipboard_keys() {
        let mut h = harness(TextInput::field());
        h.type_text("copy me");
        h.key(Key::Char('a'), Mods::CTRL);
        h.key(Key::Char('c'), Mods::CTRL);
        assert_eq!(h.ui.clipboard().get_text().as_deref(), Some("copy me"));
        h.key(Key::End, Mods::NONE);
        h.key(Key::Char('v'), Mods::CTRL);
        assert_eq!(text(&mut h), "copy mecopy me");
        h.key(Key::Left, Mods::CTRL_SHIFT);
        h.key(Key::Char('x'), Mods::CTRL);
        assert_eq!(text(&mut h), "copy mecopy ");
        assert_eq!(h.ui.clipboard().get_text().as_deref(), Some("me"));
        // Line breaks pasted into a single line become spaces.
        h.ui.clipboard().set_text("two\nlines");
        h.key(Key::Char('a'), Mods::CTRL);
        h.key(Key::Char('v'), Mods::CTRL);
        assert_eq!(text(&mut h), "two lines");
    }

    #[test]
    fn mouse_places_the_caret_and_selects() {
        // FixedFonts at 14 px: 7 px per character; text starts at x = 10.
        let mut h = harness(TextInput::field().text_value("hello world"));
        h.click(10 + 7 * 5 + 1, 15);
        h.type_text(",");
        assert_eq!(text(&mut h), "hello, world");
        h.double_click(10 + 7 * 9, 15);
        assert_eq!(selection(&mut h), "world");
        h.press(10, 15);
        h.pointer_move(10 + 7 * 5, 15);
        h.release(10 + 7 * 5, 15);
        assert_eq!(selection(&mut h), "hello");
        // Shift+click extends from the caret.
        h.click(10, 15);
        h.press_with(10 + 7 * 3, 15, PointerButton::Left, Mods::SHIFT, 1);
        h.release(10 + 7 * 3, 15);
        assert_eq!(selection(&mut h), "hel");
        // Triple click: everything.
        h.press_with(50, 15, PointerButton::Left, Mods::NONE, 3);
        assert_eq!(selection(&mut h), "hello, world");
    }

    #[test]
    fn area_breaks_lines_grows_and_moves_vertically() {
        let mut h = harness(TextInput::area().lines(1, 3).submit_on_enter());
        let height = |h: &mut Harness<Msg>| {
            h.render();
            h.ui.with::<TextInput<Msg>, _>(ID, |t| t.base().rect.h).unwrap()
        };
        let one = height(&mut h);
        h.type_text("first");
        h.key(Key::Enter, Mods::SHIFT);
        h.type_text("second line");
        assert_eq!(text(&mut h), "first\nsecond line");
        let two = height(&mut h);
        assert_eq!(two - one, 20, "one more line of 14 px text");
        h.messages();
        h.key(Key::Enter, Mods::NONE);
        assert_eq!(h.messages(), [Msg::Submit("first\nsecond line".into())]);

        // Up keeps the column (clamped to the shorter line), Down returns.
        h.key(Key::Up, Mods::NONE);
        h.type_text("!");
        assert_eq!(text(&mut h), "first!\nsecond line");
        h.key(Key::Down, Mods::NONE);
        h.type_text("?");
        assert_eq!(text(&mut h), "first!\nsecond? line");
        // Home and End work on the line; with Ctrl on the whole text.
        h.key(Key::Home, Mods::NONE);
        h.type_text(">");
        h.key(Key::Home, Mods::CTRL);
        h.type_text("<");
        assert_eq!(text(&mut h), "<first!\n>second? line");

        // It stops growing at three lines and scrolls instead.
        h.key(Key::End, Mods::CTRL);
        for _ in 0..5 {
            h.key(Key::Enter, Mods::SHIFT);
        }
        assert_eq!(height(&mut h) - one, 40);
    }

    #[test]
    fn password_is_masked_and_not_copied() {
        let mut h = harness(TextInput::password());
        h.type_text("secret");
        assert_eq!(text(&mut h), "secret");
        let shown = h.ui.with::<TextInput<Msg>, _>(ID, |t| t.shown.clone()).unwrap();
        assert_eq!(shown, "••••••");
        h.key(Key::Char('a'), Mods::CTRL);
        h.key(Key::Char('c'), Mods::CTRL);
        h.key(Key::Char('x'), Mods::CTRL);
        assert_eq!(h.ui.clipboard().get_text(), None);
        assert_eq!(text(&mut h), "secret");
        // Clicking in the middle maps back to the real text.
        h.click(10 + 7 * 3 + 1, 15);
        h.type_text("-");
        assert_eq!(text(&mut h), "sec-ret");
    }

    #[test]
    fn input_method_composition() {
        // The click that focuses the field lands between "a" and "b".
        let mut h = harness(TextInput::field().text_value("ab"));
        h.ui.handle(&Event::Ime(Ime::Preedit("にほ".into(), Some((6, 6)))));
        let shown = h.ui.with::<TextInput<Msg>, _>(ID, |t| t.shown.clone()).unwrap();
        assert_eq!(shown, "aにほb");
        assert_eq!(text(&mut h), "ab", "composing text is not content yet");
        assert!(h.ui.ime_area().is_some());
        h.render();
        h.ui.handle(&Event::Ime(Ime::Preedit(String::new(), None)));
        h.ui.handle(&Event::Ime(Ime::Commit("日本".into())));
        assert_eq!(text(&mut h), "a日本b");
        h.type_text("!");
        assert_eq!(text(&mut h), "a日本!b");
    }

    #[test]
    fn emoji_and_unshaped_scripts_edit_without_trouble() {
        let mut h = harness(TextInput::area());
        h.type_text("x");
        h.ui.handle(&Event::Ime(Ime::Commit(format!("{FAMILY}مرحبا नमस्ते👍🏽"))));
        for _ in 0..40 {
            h.key(Key::Left, Mods::SHIFT);
            h.render();
        }
        h.key(Key::Right, Mods::NONE);
        for _ in 0..40 {
            h.key(Key::Backspace, Mods::NONE);
        }
        assert_eq!(text(&mut h), "");
    }

    #[test]
    fn caret_blinks_only_while_focused() {
        let mut h = harness(TextInput::field());
        assert!(h.ui.next_deadline().is_some());
        let caret = |h: &mut Harness<Msg>| h.ui.with::<TextInput<Msg>, _>(ID, |t| t.caret_visible).unwrap();
        assert!(caret(&mut h));
        h.advance(BLINK);
        assert!(!caret(&mut h));
        h.advance(BLINK);
        assert!(caret(&mut h));
        // A window in the background does not blink (or wake up at all)...
        h.ui.handle(&Event::Focus(false));
        h.advance(BLINK * 3);
        assert!(h.ui.next_deadline().is_none(), "a background window has no timers");
        assert!(!caret(&mut h));
        // ...and starts again when it comes back.
        h.ui.handle(&Event::Focus(true));
        assert!(caret(&mut h) && h.ui.next_deadline().is_some());
        h.ui.focus(None);
        h.advance(BLINK * 3);
        assert!(h.ui.next_deadline().is_none(), "an idle window has no timers");
    }
}
