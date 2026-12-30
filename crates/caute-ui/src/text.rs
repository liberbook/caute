//! Text that is shown, not edited: [`Label`] for the interface's own
//! words and [`RichText`] for messages (styles, links, selection).

use std::ops::Range;

use caute_draw::{segment, Align, FontMetrics, Point, Rect, Size, Span, TextLayout, TextOptions, TextStyle, Theme};

use crate::core::{
    measure, place, Base, Constraints, Cursor, Event, EventCx, LayoutCx, PaintCx, PointerButton, Widget, UNBOUNDED,
};
use crate::layout::Paint;

/// What a cached text layout was made for.
#[derive(Debug, Clone, Copy, PartialEq)]
struct LayoutKey {
    width: i32,
    scale: f32,
    font_size: f32,
    dark: bool,
}

impl LayoutKey {
    fn new(theme: &Theme, width: i32) -> Self {
        Self { width, scale: theme.scale, font_size: theme.font_size, dark: theme.dark }
    }
}

/// One or more lines of plain text in one style.
#[derive(Debug)]
pub struct Label {
    base: Base,
    text: String,
    /// Size in logical pixels; `None`: the theme's text size.
    size: Option<f32>,
    bold: bool,
    italic: bool,
    mono: bool,
    color: Paint,
    wrap: bool,
    max_lines: usize,
    align: Align,
    cache: Option<(LayoutKey, [Span; 1], TextLayout)>,
}

impl Label {
    /// A single line, shortened with "…" if it does not fit.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            base: Base::default(),
            text: text.into(),
            size: None,
            bold: false,
            italic: false,
            mono: false,
            color: Paint::Text,
            wrap: false,
            max_lines: 1,
            align: Align::Start,
            cache: None,
        }
    }

    /// Font size in logical pixels.
    pub fn size(mut self, size: f32) -> Self {
        self.size = Some(size);
        self
    }

    pub fn bold(mut self) -> Self {
        self.bold = true;
        self
    }

    pub fn italic(mut self) -> Self {
        self.italic = true;
        self
    }

    pub fn mono(mut self) -> Self {
        self.mono = true;
        self
    }

    pub fn color(mut self, color: Paint) -> Self {
        self.color = color;
        self
    }

    /// Secondary text: smaller and muted.
    pub fn muted(self) -> Self {
        self.color(Paint::Muted)
    }

    /// Break into as many lines as needed.
    pub fn wrap(mut self) -> Self {
        self.wrap = true;
        self.max_lines = usize::MAX;
        self
    }

    /// Break into at most this many lines, the last one shortened.
    pub fn max_lines(mut self, lines: usize) -> Self {
        self.wrap = true;
        self.max_lines = lines.max(1);
        self
    }

    /// Centre or right-align; the label then takes all the width offered.
    pub fn align(mut self, align: Align) -> Self {
        self.align = align;
        self
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Where `needle` is in the laid-out text, in physical pixels of the
    /// window (its first line); `None` when absent or not laid out.
    pub(crate) fn find(&self, needle: &str) -> Option<Rect> {
        let (_, _, layout) = self.cache.as_ref()?;
        locate(layout, &self.text, needle, self.base.rect)
    }

    pub fn set_text(&mut self, text: impl Into<String>) {
        let text = text.into();
        if text != self.text {
            self.text = text;
            self.cache = None;
        }
    }

    pub fn set_color(&mut self, color: Paint) {
        self.color = color;
    }

    fn style(&self, theme: &Theme) -> TextStyle {
        TextStyle {
            bold: self.bold,
            italic: self.italic,
            mono: self.mono,
            ..TextStyle::new(theme.pxf(self.size.unwrap_or(theme.font_size)))
        }
    }

    fn ensure(&mut self, fonts: &dyn FontMetrics, theme: &Theme, width: i32) -> &TextLayout {
        let key = LayoutKey::new(theme, width);
        if self.cache.as_ref().is_none_or(|(cached, ..)| *cached != key) {
            let mut spans = [Span { end: self.text.len(), style: self.style(theme) }];
            let mut options = TextOptions {
                max_width: if width >= UNBOUNDED { f32::INFINITY } else { width as f32 },
                wrap: self.wrap,
                max_lines: self.max_lines,
                ellipsis: true,
                align: self.align,
                ..TextOptions::default()
            };
            fit_to_theme(fonts, theme, &mut spans, &mut options);
            let layout = TextLayout::new(fonts, &self.text, &spans, &options);
            self.cache = Some((key, spans, layout));
        }
        &self.cache.as_ref().expect("just set").2
    }
}

/// The first line of `needle` in `text` laid out as `layout` at `rect`.
fn locate(layout: &TextLayout, text: &str, needle: &str, rect: Rect) -> Option<Rect> {
    let start = text.find(needle)?;
    let first = *layout.selection_rects(start..start + needle.len()).first()?;
    Some(Rect::new(rect.x + first.x, rect.y + first.y, first.w, first.h))
}

/// Text under a theme that sets everything on a character grid
/// ([`Theme::grid`]): the monospace face, clusters on cells of the width of
/// its `0` at the theme's text size (one grid for the whole window, so
/// columns line up across sizes; a text that is smaller throughout takes
/// cells of its own size), no text larger than that size, and taller lines. Every text widget of
/// this crate lays its text out through here.
pub(crate) fn fit_to_theme(fonts: &dyn FontMetrics, theme: &Theme, spans: &mut [Span], options: &mut TextOptions) {
    if !theme.grid {
        return;
    }
    // One face at one size: larger text (dialog titles, headings) would
    // not fit its cells and is set apart by weight only.
    let most = theme.text_px();
    let mut biggest: f32 = 0.0;
    for span in spans.iter_mut() {
        span.style.mono = true;
        span.style.size = span.style.size.min(most);
        biggest = biggest.max(span.style.size);
    }
    // Text that is all smaller (hints, previews) takes cells of its own
    // size, so it is not spaced out; a grid view starts it on a whole cell.
    let scale = if biggest > 0.0 { biggest / most } else { 1.0 };
    options.cell = Some(grid_cell(fonts, theme) * scale);
    options.line_height = GRID_LINE_HEIGHT;
}

/// Line height of text on a grid, as a multiple of its size.
pub const GRID_LINE_HEIGHT: f32 = 1.6;

/// The width of one cell of the character grid in physical pixels: the
/// advance of `0` in the monospace face at the theme's text size.
pub fn grid_cell(fonts: &dyn FontMetrics, theme: &Theme) -> f32 {
    fonts.advance(caute_draw::FontKey::MONO, theme.text_px(), '0').max(1.0)
}

impl<M: 'static> Widget<M> for Label {
    fn base(&self) -> &Base {
        &self.base
    }

    fn base_mut(&mut self) -> &mut Base {
        &mut self.base
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_>, bc: Constraints) -> Size {
        let fill = self.align != Align::Start && bc.is_width_bounded();
        let layout = self.ensure(cx.fonts.metrics(), cx.theme, bc.max.w);
        let width = if fill { bc.max.w } else { layout.width().ceil() as i32 };
        Size::new(width, layout.height())
    }

    fn paint(&mut self, cx: &mut PaintCx<'_, '_>) {
        let rect = self.base.rect;
        let color = self.color.resolve(cx.theme).unwrap_or(cx.theme.text);
        // Laid out for the width it was offered; a parent may have given
        // it less in the end.
        let Some((_, spans, layout)) = &self.cache else {
            return;
        };
        let y = rect.y + (rect.h - layout.height()) / 2;
        cx.canvas.push_clip(rect);
        layout.paint(cx.canvas, cx.fonts, &self.text, spans, Point::new(rect.x, y), color);
        cx.canvas.pop_clip();
    }
}

/// A run of text in a [`RichText`], with its look given in terms of the
/// theme, so one value serves light and dark, any scale.
#[derive(Debug, Clone, PartialEq)]
pub struct RichSpan {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub mono: bool,
    pub strike: bool,
    pub underline: bool,
    /// [`Paint::None`]: the text colour of the whole block.
    pub color: Paint,
    pub background: Paint,
    /// Size as a multiple of the theme's text size.
    pub size: f32,
    /// Makes the run a link; the number comes back in the `on_link` call.
    pub link: Option<u32>,
}

impl RichSpan {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            bold: false,
            italic: false,
            mono: false,
            strike: false,
            underline: false,
            color: Paint::None,
            background: Paint::None,
            size: 1.0,
            link: None,
        }
    }

    pub fn bold(mut self) -> Self {
        self.bold = true;
        self
    }

    pub fn italic(mut self) -> Self {
        self.italic = true;
        self
    }

    pub fn strike(mut self) -> Self {
        self.strike = true;
        self
    }

    pub fn underline(mut self) -> Self {
        self.underline = true;
        self
    }

    /// Inline code: monospace on a tinted background.
    pub fn code(mut self) -> Self {
        self.mono = true;
        self.background = Paint::Code;
        self
    }

    pub fn color(mut self, color: Paint) -> Self {
        self.color = color;
        self
    }

    pub fn background(mut self, background: Paint) -> Self {
        self.background = background;
        self
    }

    pub fn size(mut self, factor: f32) -> Self {
        self.size = factor;
        self
    }

    pub fn link(mut self, id: u32) -> Self {
        self.link = Some(id);
        self.color = Paint::Link;
        self
    }
}

impl From<&str> for RichSpan {
    fn from(text: &str) -> Self {
        RichSpan::new(text)
    }
}

type LinkCallback<M> = Box<dyn Fn(u32) -> M>;

/// Styled, wrapped text: a message body. Links react to the pointer and
/// to clicks; with [`RichText::selectable`] the text can be selected by
/// dragging (double click: a word, triple: all) and copied with Ctrl+C.
pub struct RichText<M> {
    base: Base,
    runs: Vec<RichSpan>,
    /// All runs joined; offsets below are into this.
    text: String,
    color: Paint,
    max_lines: usize,
    selectable: bool,
    on_link: Option<LinkCallback<M>>,
    on_link_rest: Option<LinkCallback<M>>,
    /// Selection as (where it started, where the pointer is).
    selection: Option<(usize, usize)>,
    hovered_link: Option<u32>,
    pressed_link: Option<u32>,
    dragging: bool,
    cache: Option<(LayoutKey, Vec<Span>, TextLayout)>,
}

impl<M> std::fmt::Debug for RichText<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RichText").field("text", &self.text).field("selection", &self.selection).finish()
    }
}

impl<M> RichText<M> {
    pub fn new(runs: Vec<RichSpan>) -> Self {
        let text = runs.iter().map(|run| run.text.as_str()).collect();
        Self {
            base: Base::default(),
            runs,
            text,
            color: Paint::Text,
            max_lines: usize::MAX,
            selectable: false,
            on_link: None,
            on_link_rest: None,
            selection: None,
            hovered_link: None,
            pressed_link: None,
            dragging: false,
            cache: None,
        }
    }

    /// Unstyled text.
    pub fn plain(text: impl Into<String>) -> Self {
        Self::new(vec![RichSpan::new(text)])
    }

    pub fn selectable(mut self) -> Self {
        self.selectable = true;
        self
    }

    pub fn color(mut self, color: Paint) -> Self {
        self.color = color;
        self
    }

    pub fn max_lines(mut self, lines: usize) -> Self {
        self.max_lines = lines.max(1);
        self
    }

    /// Called with a link's number when it is clicked.
    pub fn on_link(mut self, f: impl Fn(u32) -> M + 'static) -> Self {
        self.on_link = Some(Box::new(f));
        self
    }

    /// Called with a link's number when the pointer rests on it: the
    /// application may answer with a few words ([`crate::Ui::show_tip`]).
    pub fn on_link_rest(mut self, f: impl Fn(u32) -> M + 'static) -> Self {
        self.on_link_rest = Some(Box::new(f));
        self
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Where `needle` is in the laid-out text, in physical pixels of the
    /// window (its first line); `None` when absent or not laid out.
    pub(crate) fn find(&self, needle: &str) -> Option<Rect> {
        let (_, _, layout) = self.cache.as_ref()?;
        locate(layout, &self.text, needle, self.base.rect)
    }

    pub fn set_runs(&mut self, runs: Vec<RichSpan>) {
        self.text = runs.iter().map(|run| run.text.as_str()).collect();
        self.runs = runs;
        self.selection = None;
        self.cache = None;
    }

    pub fn selection(&self) -> Option<Range<usize>> {
        self.selection.map(|(a, b)| a.min(b)..a.max(b)).filter(|range| !range.is_empty())
    }

    pub fn selected_text(&self) -> Option<&str> {
        self.selection().and_then(|range| self.text.get(range))
    }

    pub fn select_all(&mut self) {
        self.selection = Some((0, self.text.len()));
    }

    pub fn clear_selection(&mut self) {
        self.selection = None;
    }

    /// Left edge, top, height and width of the last laid-out line, in
    /// physical pixels relative to the text's origin; `None` before layout
    /// or for empty text.
    pub fn last_line(&self) -> Option<(i32, i32, f32)> {
        let (_, _, layout) = self.cache.as_ref()?;
        let line = layout.line(layout.line_count().checked_sub(1)?)?;
        Some((line.top, line.height, line.width))
    }

    fn spans(&self, theme: &Theme) -> Vec<Span> {
        let mut end = 0;
        self.runs
            .iter()
            .map(|run| {
                end += run.text.len();
                let style = TextStyle {
                    size: theme.pxf(theme.font_size * run.size),
                    bold: run.bold,
                    italic: run.italic,
                    mono: run.mono,
                    color: run.color.resolve(theme),
                    background: run.background.resolve(theme),
                    underline: run.underline || (run.link.is_some() && run.link == self.hovered_link),
                    strike: run.strike,
                };
                Span { end, style }
            })
            .collect()
    }

    fn ensure(&mut self, fonts: &dyn FontMetrics, theme: &Theme, width: i32) -> &TextLayout {
        let key = LayoutKey::new(theme, width);
        if self.cache.as_ref().is_none_or(|(cached, ..)| *cached != key) {
            let mut spans = self.spans(theme);
            let mut options = TextOptions {
                max_width: if width >= UNBOUNDED { f32::INFINITY } else { width as f32 },
                max_lines: self.max_lines,
                ellipsis: true,
                ..TextOptions::default()
            };
            fit_to_theme(fonts, theme, &mut spans, &mut options);
            let layout = TextLayout::new(fonts, &self.text, &spans, &options);
            self.cache = Some((key, spans, layout));
        }
        &self.cache.as_ref().expect("just set").2
    }

    /// The offset and the link under a window position.
    fn locate(&self, pos: Point) -> (usize, Option<u32>) {
        let Some((_, _, layout)) = &self.cache else {
            return (0, None);
        };
        let (x, y) = ((pos.x - self.base.rect.x) as f32, pos.y - self.base.rect.y);
        let link = layout.span_at(x, y).and_then(|span| self.runs.get(span)).and_then(|run| run.link);
        (layout.hit(x, y), link)
    }

    /// Where a link is (its first line), in window pixels.
    fn link_rect(&self, link: u32) -> Option<Rect> {
        let (_, _, layout) = self.cache.as_ref()?;
        let mut end = 0;
        let mut range: Option<Range<usize>> = None;
        for run in &self.runs {
            let start = end;
            end += run.text.len();
            if run.link == Some(link) {
                range = Some(range.map_or(start, |range| range.start)..end);
            }
        }
        let first = *layout.selection_rects(range?).first()?;
        let rect = self.base.rect;
        Some(Rect::new(rect.x + first.x, rect.y + first.y, first.w, first.h))
    }

    fn set_hovered_link(&mut self, cx: &mut EventCx<'_, M>, link: Option<u32>) {
        if self.hovered_link != link {
            self.hovered_link = link;
            // The underline is part of the spans; widths do not change,
            // so the layout stays.
            let spans = self.spans(cx.theme);
            if let Some((_, cached, _)) = &mut self.cache {
                *cached = spans;
            }
            cx.request_paint(self.base.rect);
        }
    }
}

impl<M: 'static> Widget<M> for RichText<M> {
    fn base(&self) -> &Base {
        &self.base
    }

    fn base_mut(&mut self) -> &mut Base {
        &mut self.base
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_>, bc: Constraints) -> Size {
        let layout = self.ensure(cx.fonts.metrics(), cx.theme, bc.max.w);
        Size::new(layout.width().ceil() as i32, layout.height())
    }

    fn paint(&mut self, cx: &mut PaintCx<'_, '_>) {
        let rect = self.base.rect;
        let color = self.color.resolve(cx.theme).unwrap_or(cx.theme.text);
        let selection = self.selection().map(|range| (range, cx.theme.selection));
        let Some((_, spans, layout)) = &self.cache else {
            return;
        };
        layout.paint_selected(cx.canvas, cx.fonts, &self.text, spans, rect.origin(), color, selection);
    }

    fn event(&mut self, cx: &mut EventCx<'_, M>, event: &Event) -> bool {
        let id = self.base.id;
        match event {
            Event::PointerMove { pos, .. } => {
                let (offset, link) = self.locate(*pos);
                if self.dragging {
                    if let Some((anchor, cursor)) = self.selection {
                        if cursor != offset {
                            self.selection = Some((anchor, offset));
                            // Having moved, the press was not a click on a link.
                            self.pressed_link = None;
                            cx.request_paint(self.base.rect);
                        }
                    }
                    return true;
                }
                self.set_hovered_link(cx, link);
                if self.on_link_rest.is_some() {
                    if let Some(zone) = link.and_then(|link| self.link_rect(link)) {
                        cx.rest_on(id, zone);
                    }
                }
                if link.is_some() {
                    cx.set_cursor(Cursor::Pointer);
                } else if self.selectable {
                    cx.set_cursor(Cursor::Text);
                }
                if link.is_some() || self.selectable {
                    cx.set_hot(id);
                    return true;
                }
                false
            }
            Event::PointerLeave => {
                self.set_hovered_link(cx, None);
                true
            }
            Event::PointerRest => {
                if let (Some(link), Some(on_link_rest)) = (self.hovered_link, &self.on_link_rest) {
                    cx.emit(on_link_rest(link));
                }
                true
            }
            Event::PointerDown { pos, button: PointerButton::Left, clicks, mods } => {
                let (offset, link) = self.locate(*pos);
                self.pressed_link = link;
                if !self.selectable {
                    if link.is_some() {
                        cx.capture_pointer(id);
                    }
                    return link.is_some();
                }
                self.selection = Some(match (*clicks, self.selection) {
                    (2, _) => {
                        let word = segment::word_at(&self.text, offset);
                        (word.start, word.end)
                    }
                    (3, _) => (0, self.text.len()),
                    (_, Some((anchor, _))) if mods.shift => (anchor, offset),
                    _ => (offset, offset),
                });
                self.dragging = *clicks == 1;
                cx.capture_pointer(id);
                cx.request_focus(id);
                cx.request_paint(self.base.rect);
                true
            }
            Event::PointerUp { pos, button: PointerButton::Left, .. } => {
                self.dragging = false;
                let (_, link) = self.locate(*pos);
                let pressed = self.pressed_link.take();
                if let (Some(pressed), Some(on_link)) = (pressed, &self.on_link) {
                    if link == Some(pressed) && self.selection().is_none() {
                        cx.emit(on_link(pressed));
                    }
                }
                // Plain text that is not selectable leaves a release without
                // a link to what is behind it (a pressable row or bubble).
                self.selectable || pressed.is_some()
            }
            Event::Key(key) if self.selectable => {
                if key.is_ctrl('c') {
                    if let Some(text) = self.selected_text() {
                        cx.clipboard.set_text(text);
                    }
                    true
                } else if key.is_ctrl('a') {
                    self.select_all();
                    cx.request_paint(self.base.rect);
                    true
                } else {
                    false
                }
            }
            Event::Focus(false) => {
                // Selecting elsewhere ends the selection here.
                if self.selection.take().is_some() {
                    cx.request_paint(self.base.rect);
                }
                true
            }
            _ => false,
        }
    }
}

/// Text with a small widget after it (a message's time and ticks): on the
/// text's last line, at the right edge, when the line leaves room for it;
/// otherwise on a line of its own under the text, at the right. So a
/// one-line message is one line high. The width is the text's, widened to
/// the room offered (`min` of the constraints) so the trailing widget sits
/// at the right edge of whatever the text shares a box with.
pub struct TrailingMeta<M> {
    base: Base,
    text: RichText<M>,
    meta: Box<dyn Widget<M>>,
    /// Least room between the last word and the trailing widget.
    gap: f32,
    /// Put the trailing widget right after the last word instead of at
    /// the right edge.
    follow: bool,
}

impl<M> std::fmt::Debug for TrailingMeta<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TrailingMeta").field("text", &self.text).finish()
    }
}

impl<M: 'static> TrailingMeta<M> {
    pub fn new(text: RichText<M>, meta: impl Widget<M> + 'static) -> Self {
        Self { base: Base::default(), text, meta: Box::new(meta), gap: 8.0, follow: false }
    }

    pub fn gap(mut self, gap: f32) -> Self {
        self.gap = gap;
        self
    }

    /// The trailing widget right after the last word (flat layouts),
    /// not at the right edge (bubbles).
    pub fn follow(mut self) -> Self {
        self.follow = true;
        self
    }
}

impl<M: 'static> Widget<M> for TrailingMeta<M> {
    fn base(&self) -> &Base {
        &self.base
    }

    fn base_mut(&mut self) -> &mut Base {
        &mut self.base
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_>, bc: Constraints) -> Size {
        let room = Constraints::loose(bc.max);
        let text = measure(&mut self.text, cx, room);
        let meta = measure(&mut *self.meta, cx, room);
        let gap = cx.theme.px(self.gap);
        let (top, height, last) = self.text.last_line().unwrap_or((0, text.h, 0.0));
        let inline = last.ceil() as i32 + gap + meta.w;
        let (size, meta_x, meta_y) = if inline <= bc.max.w {
            // Bottoms together: the small text sits on the line's baseline area.
            let w = text.w.max(inline).max(bc.min.w);
            let line_bottom = top + height;
            let y = line_bottom - meta.h - (height - meta.h).max(0) / 6;
            let x = if self.follow { inline - meta.w } else { w - meta.w };
            (Size::new(w, text.h.max(y + meta.h)), x, y)
        } else {
            let w = text.w.max(meta.w).max(bc.min.w);
            (Size::new(w, text.h + meta.h), if self.follow { 0 } else { w - meta.w }, text.h)
        };
        place(&mut self.text, 0, 0);
        place(&mut *self.meta, meta_x, meta_y);
        size
    }

    fn paint(&mut self, cx: &mut PaintCx<'_, '_>) {
        cx.child(&mut self.text);
        cx.child(&mut *self.meta);
    }

    fn for_each_child(&mut self, f: &mut dyn FnMut(&mut dyn Widget<M>)) {
        f(&mut self.text);
        f(&mut *self.meta);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{Key, Mods};
    use crate::harness::Harness;
    use crate::layout::Panel;

    #[derive(Debug, PartialEq)]
    enum Msg {
        Link(u32),
        Row,
    }

    #[test]
    fn plain_rich_text_leaves_clicks_to_a_pressable_parent() {
        let text = RichText::new(vec![RichSpan::new("see "), RichSpan::new("link").link(7), RichSpan::new(" and more")])
            .on_link(Msg::Link);
        let mut h = Harness::new(crate::controls::Pressable::new(text).on_click(|| Msg::Row), 300, 40);
        h.render();
        h.click(3, 10);
        assert_eq!(h.messages(), [Msg::Row], "plain text: the row's click");
        h.click(4 * 7 + 3, 10);
        assert_eq!(h.messages(), [Msg::Link(7)], "a link keeps its click");
    }

    fn rich() -> RichText<Msg> {
        // FixedFonts at 14 px: 7 px per character, lines 20 px tall.
        RichText::new(vec![
            RichSpan::new("see "),
            RichSpan::new("link").link(7),
            RichSpan::new(" and more words here"),
        ])
        .selectable()
        .on_link(Msg::Link)
    }

    #[test]
    fn trailing_meta_shares_the_last_line_when_it_fits() {
        // FixedFonts: 7 px per character, lines 20 px tall.
        let fonts = caute_draw::FixedFonts;
        let theme = Theme::light();
        let mut cx = LayoutCx { fonts: &fonts, theme: &theme };
        let meta = || Label::new("12:34").size(14.0);
        // One short line: one line high, the time after the text.
        let mut short = TrailingMeta::<Msg>::new(RichText::plain("ok"), meta());
        let size = Widget::<Msg>::layout(&mut short, &mut cx, Constraints::loose(Size::new(300, 500)));
        assert_eq!(size.h, 20, "a one-line message is one line high");
        assert_eq!(size.w, 14 + 8 + 35);
        // A full last line pushes the time onto a line of its own.
        let mut full = TrailingMeta::<Msg>::new(RichText::plain("x".repeat(40)), meta());
        let size = Widget::<Msg>::layout(&mut full, &mut cx, Constraints::loose(Size::new(300, 500)));
        assert_eq!(size.h, 40);
    }

    #[test]
    fn label_measures_wraps_and_elides() {
        let mut h = Harness::<Msg>::new(Panel::new(Label::new("hello world")).align(crate::Place::Start, crate::Place::Start), 200, 100);
        h.render();
        // Narrow room: the wrapped variant takes more lines.
        let mut wrapped = Label::new("hello world").wrap();
        let fonts = caute_draw::FixedFonts;
        let theme = Theme::light();
        let mut cx = LayoutCx { fonts: &fonts, theme: &theme };
        let size = Widget::<Msg>::layout(&mut wrapped, &mut cx, Constraints::loose(Size::new(50, 500)));
        assert_eq!(size, Size::new(35, 40));
        let mut single = Label::new("hello world");
        let size = Widget::<Msg>::layout(&mut single, &mut cx, Constraints::loose(Size::new(50, 500)));
        assert_eq!(size.h, 20);
        assert!(size.w <= 50, "elided to fit");
        let mut centred = Label::new("hi").align(Align::Center);
        let size = Widget::<Msg>::layout(&mut centred, &mut cx, Constraints::loose(Size::new(50, 500)));
        assert_eq!(size.w, 50, "takes the width it is centred in");
    }

    #[test]
    fn links_are_clickable_and_change_the_cursor() {
        let mut h = Harness::new(Panel::new(rich()).align(crate::Place::Start, crate::Place::Start), 300, 100);
        h.render();
        // "link" spans x 28..56 on the first line.
        h.pointer_move(40, 10);
        assert_eq!(h.ui.cursor(), Cursor::Pointer);
        h.pointer_move(10, 10);
        assert_eq!(h.ui.cursor(), Cursor::Text);
        h.click(40, 10);
        assert_eq!(h.messages(), [Msg::Link(7)]);
        h.click(10, 10);
        assert!(h.messages().is_empty());
        // Pressing on the link and dragging away selects instead.
        h.press(40, 10);
        h.pointer_move(100, 10);
        h.release(100, 10);
        assert!(h.messages().is_empty());
    }

    #[test]
    fn selection_by_drag_double_click_and_keyboard() {
        let id = crate::Id::named(1);
        let mut h = Harness::new(
            Panel::new(crate::WidgetExt::with_id(rich(), id)).align(crate::Place::Start, crate::Place::Start),
            300,
            100,
        );
        h.render();
        let selected = |h: &mut Harness<Msg>| {
            h.ui.with::<RichText<Msg>, _>(id, |t| t.selected_text().map(str::to_owned)).flatten()
        };
        h.press(0, 10);
        h.pointer_move(29, 10);
        h.release(29, 10);
        assert_eq!(selected(&mut h).as_deref(), Some("see "));
        h.key(Key::Char('c'), Mods::CTRL);
        assert_eq!(h.ui.clipboard().get_text().as_deref(), Some("see "));

        h.double_click(70, 10);
        assert_eq!(selected(&mut h).as_deref(), Some("and"));
        h.key(Key::Char('a'), Mods::CTRL);
        assert_eq!(selected(&mut h).as_deref(), Some("see link and more words here"));
        h.render();
    }
}
