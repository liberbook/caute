//! Styled text: breaking into lines, painting, and the geometry that
//! selection and editing need (point to offset, offset to caret,
//! range to rectangles).
//!
//! All offsets are byte offsets into the text and always lie on grapheme
//! cluster boundaries. The layout does not keep the text; the same text
//! and spans are passed again for painting.

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

use crate::canvas::Canvas;
use crate::fonts::{Family, FontBackend, FontKey, FontMetrics, SUBPIXEL_STEPS};
use crate::geom::{Point, Rect};
use crate::theme::Color;

/// How a piece of text looks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextStyle {
    /// Font size in physical pixels per em.
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    /// Monospace, for code.
    pub mono: bool,
    /// `None`: the colour given when painting.
    pub color: Option<Color>,
    /// A filled box behind the text (inline code, highlights).
    pub background: Option<Color>,
    pub underline: bool,
    pub strike: bool,
}

impl TextStyle {
    pub const fn new(size: f32) -> Self {
        Self {
            size,
            bold: false,
            italic: false,
            mono: false,
            color: None,
            background: None,
            underline: false,
            strike: false,
        }
    }

    pub const fn bold(mut self) -> Self {
        self.bold = true;
        self
    }

    pub const fn italic(mut self) -> Self {
        self.italic = true;
        self
    }

    pub const fn mono(mut self) -> Self {
        self.mono = true;
        self
    }

    pub const fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }

    pub const fn background(mut self, color: Color) -> Self {
        self.background = Some(color);
        self
    }

    pub const fn underline(mut self) -> Self {
        self.underline = true;
        self
    }

    pub const fn strike(mut self) -> Self {
        self.strike = true;
        self
    }

    pub const fn font(&self) -> FontKey {
        FontKey {
            family: if self.mono { Family::Mono } else { Family::Sans },
            bold: self.bold,
            italic: self.italic,
        }
    }
}

impl Default for TextStyle {
    fn default() -> Self {
        Self::new(14.0)
    }
}

/// A style and where it stops. Spans follow one another: each covers the
/// text from the previous span's `end` up to its own. Text after the last
/// span takes the last span's style.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Span {
    /// Byte offset just past the span.
    pub end: usize,
    pub style: TextStyle,
}

/// Text with its styles: a convenient owner for the `(text, spans)` pair
/// that [`TextLayout`] works on.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StyledText {
    text: String,
    spans: Vec<Span>,
}

impl StyledText {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn plain(text: impl Into<String>, style: TextStyle) -> Self {
        let text = text.into();
        let spans = vec![Span { end: text.len(), style }];
        Self { text, spans }
    }

    /// Append a run. Returns the index of its span, which hit testing
    /// reports back ([`TextLayout::span_at`]).
    pub fn push(&mut self, text: &str, style: TextStyle) -> usize {
        self.text.push_str(text);
        self.spans.push(Span { end: self.text.len(), style });
        self.spans.len() - 1
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn spans(&self) -> &[Span] {
        &self.spans
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }
}

/// Horizontal placement of lines narrower than the layout width.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Align {
    #[default]
    Start,
    Center,
    End,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextOptions {
    /// Lines are broken (or cut, see `wrap`) at this width.
    /// `f32::INFINITY` for no limit.
    pub max_width: f32,
    /// Break long lines. If false, only explicit newlines start a line.
    pub wrap: bool,
    /// Keep at most this many lines.
    pub max_lines: usize,
    /// Mark text cut by `max_width` (without `wrap`) or `max_lines` with "…".
    pub ellipsis: bool,
    /// Line height as a multiple of the font size.
    pub line_height: f32,
    /// Tab stops, in widths of a space.
    pub tab_width: f32,
    pub align: Align,
    /// Lay the text on a character grid of cells this wide (physical
    /// pixels): every cluster takes one cell, or two for wide characters
    /// (CJK, emoji; see [`cell_count`]), and its glyph is centred in them,
    /// whatever font drew it. `None`: the fonts' own advances.
    pub cell: Option<f32>,
}

impl Default for TextOptions {
    fn default() -> Self {
        Self {
            max_width: f32::INFINITY,
            wrap: true,
            max_lines: usize::MAX,
            ellipsis: false,
            line_height: 1.4,
            tab_width: 4.0,
            align: Align::Start,
            cell: None,
        }
    }
}

impl TextOptions {
    /// Wrapped text of the given width.
    pub fn wrapped(max_width: f32) -> Self {
        Self { max_width, ..Self::default() }
    }

    /// One line, cut with an ellipsis if it is wider than `max_width`.
    pub fn single_line(max_width: f32) -> Self {
        Self { max_width, wrap: false, max_lines: 1, ellipsis: true, ..Self::default() }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Text,
    Space,
    Tab,
    /// Drawn through the emoji font where it has the characters.
    Emoji,
    /// A line break; takes no room.
    Newline,
}

/// One grapheme cluster placed on a line.
#[derive(Debug, Clone, Copy)]
struct Cluster {
    start: u32,
    end: u32,
    /// Left edge, relative to the line's own left edge.
    x: f32,
    advance: f32,
    span: u16,
    kind: Kind,
}

#[derive(Debug, Clone, Copy)]
struct Line {
    /// Range in `clusters`.
    first: u32,
    last: u32,
    /// Byte range of the line's content, without the newline.
    start: u32,
    end: u32,
    /// Offset of the line within the layout width (alignment).
    x: f32,
    /// Width without trailing white space.
    width: f32,
    top: i32,
    height: i32,
    /// Distance from `top` to the baseline.
    ascent: i32,
    /// Where an ellipsis is drawn after the line's (cut) content.
    ellipsis: Option<f32>,
}

/// A line as callers see it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LineInfo {
    /// Byte range of the content, without the newline.
    pub start: usize,
    pub end: usize,
    pub top: i32,
    pub height: i32,
    pub width: f32,
}

/// Where the caret is drawn for an offset.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Caret {
    pub x: f32,
    pub top: i32,
    pub height: i32,
    pub line: usize,
}

/// Text broken into lines for a width.
#[derive(Debug, Clone)]
pub struct TextLayout {
    clusters: Vec<Cluster>,
    lines: Vec<Line>,
    width: f32,
    height: i32,
    truncated: bool,
    /// The grid's cell width, when laid on one.
    cell: Option<f32>,
}

/// Characters that are drawn as colour emoji without a variation selector
/// (Unicode `Emoji_Presentation`), below U+1F000.
fn is_default_emoji(ch: char) -> bool {
    matches!(ch as u32,
        0x231A..=0x231B | 0x23E9..=0x23EC | 0x23F0 | 0x23F3 | 0x25FD..=0x25FE | 0x2614..=0x2615
        | 0x2648..=0x2653 | 0x267F | 0x2693 | 0x26A1 | 0x26AA..=0x26AB | 0x26BD..=0x26BE
        | 0x26C4..=0x26C5 | 0x26CE | 0x26D4 | 0x26EA | 0x26F2..=0x26F3 | 0x26F5 | 0x26FA | 0x26FD
        | 0x2705 | 0x270A..=0x270B | 0x2728 | 0x274C | 0x274E | 0x2753..=0x2755 | 0x2757
        | 0x2795..=0x2797 | 0x27B0 | 0x27BF | 0x2B1B..=0x2B1C | 0x2B50 | 0x2B55)
}

fn is_emoji_cluster(cluster: &str) -> bool {
    let mut chars = cluster.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first as u32 >= 0x1F000 || is_default_emoji(first) || chars.any(|ch| ch == '\u{fe0f}')
}

/// Scripts written without spaces, where a line may break between any
/// two characters.
fn is_ideographic(ch: char) -> bool {
    matches!(ch as u32, 0x2E80..=0x2FFF | 0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF
        | 0xF900..=0xFAFF | 0xFF66..=0xFF9F | 0x20000..=0x3FFFD)
}

/// How many cells of a character grid a grapheme cluster takes: 2 for
/// East Asian wide and full-width characters and for emoji, 0 for a lone
/// combining mark or a zero-width character, 1 otherwise.
pub fn cell_count(cluster: &str) -> usize {
    let Some(first) = cluster.chars().next() else {
        return 0;
    };
    if is_emoji_cluster(cluster) {
        return 2;
    }
    match first as u32 {
        0x0300..=0x036F | 0x200B..=0x200F | 0x2060..=0x2064 | 0xFE00..=0xFE0F => 0,
        0x1100..=0x115F | 0x2E80..=0x303E | 0x3041..=0x33FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xA000..=0xA4CF
        | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6
        | 0x20000..=0x3FFFD => 2,
        _ => 1,
    }
}

/// The cells a whole string takes on a character grid (see [`cell_count`]).
pub fn cell_width(text: &str) -> usize {
    text.graphemes(true).map(cell_count).sum()
}

/// Closing punctuation that must not start a line.
fn is_closing(ch: char) -> bool {
    matches!(ch, '、' | '。' | '，' | '．' | '！' | '？' | '）' | '」' | '』' | '】' | '〉' | '》' | '：' | '；')
}

struct Builder<'a> {
    metrics: &'a dyn FontMetrics,
    options: TextOptions,
    clusters: Vec<Cluster>,
    lines: Vec<Line>,
    /// First cluster of the line being filled, and its byte offset.
    line_first: usize,
    line_start: usize,
    pen: f32,
    /// A cluster index at which the current line may be broken.
    break_at: Option<usize>,
    /// Whether a break is allowed after the cluster added last.
    break_after_previous: bool,
    /// Last character on the line and its font, for kerning.
    previous: Option<(char, FontKey, f32)>,
}

impl Builder<'_> {
    /// End the current line before cluster `at`; clusters from `at` on
    /// move to the next line.
    fn end_line(&mut self, at: usize, content_end: usize, next_start: usize) {
        self.lines.push(Line {
            first: self.line_first as u32,
            last: at as u32,
            start: self.line_start as u32,
            end: content_end as u32,
            x: 0.0,
            width: 0.0,
            top: 0,
            height: 0,
            ascent: 0,
            ellipsis: None,
        });
        let shift = self.clusters.get(at).map_or(self.pen, |c| c.x);
        for cluster in &mut self.clusters[at..] {
            cluster.x -= shift;
        }
        self.pen -= shift;
        self.line_first = at;
        self.line_start = next_start;
        self.break_at = None;
        if at == self.clusters.len() {
            self.previous = None;
            self.break_after_previous = false;
        }
    }

    fn add(&mut self, start: usize, text: &str, span: usize, font: FontKey, px: f32) {
        let end = start + text.len();
        let first = text.chars().next().unwrap_or(' ');
        let index = self.clusters.len();
        if first == '\n' || first == '\r' {
            self.clusters.push(Cluster {
                start: start as u32,
                end: end as u32,
                x: self.pen,
                advance: 0.0,
                span: span as u16,
                kind: Kind::Newline,
            });
            self.end_line(index + 1, start, end);
            self.pen = 0.0;
            return;
        }

        let kind = match first {
            '\t' => Kind::Tab,
            // A no-break space keeps its neighbours on one line.
            _ if first.is_whitespace() && first != '\u{a0}' => Kind::Space,
            _ if is_emoji_cluster(text) => Kind::Emoji,
            _ => Kind::Text,
        };
        let breaks_freely = kind == Kind::Emoji || is_ideographic(first);
        if index > self.line_first && (self.break_after_previous || breaks_freely) && !is_closing(first) {
            self.break_at = Some(index);
        }

        let mut kerning = 0.0;
        let advance = match (kind, self.options.cell) {
            (Kind::Tab, Some(cell)) => {
                let stop = (cell * self.options.tab_width).max(1.0);
                ((self.pen / stop).floor() + 1.0) * stop - self.pen
            }
            (_, Some(cell)) => cell * cell_count(text).max(usize::from(kind == Kind::Space)) as f32,
            (kind, None) => match kind {
            Kind::Tab => {
                let stop = (self.metrics.advance(font, px, ' ') * self.options.tab_width).max(1.0);
                ((self.pen / stop).floor() + 1.0) * stop - self.pen
            }
            Kind::Emoji => emoji_cluster_advance(self.metrics, font, px, text),
            _ => {
                if let Some((left, left_font, left_px)) = self.previous {
                    if left_font == font && left_px == px {
                        kerning = self.metrics.kerning(font, px, left, first);
                    }
                }
                text.chars().map(|ch| self.metrics.advance(font, px, ch)).sum()
            }
            },
        };

        // White space may hang over the edge; anything else that does not
        // fit goes to the next line, with its word if there is a break
        // point on this line.
        let hangs = matches!(kind, Kind::Space | Kind::Tab);
        while self.options.wrap
            && !hangs
            && index > self.line_first
            && self.pen + kerning + advance > self.options.max_width + 0.01
        {
            let at = self.break_at.take().filter(|&at| at > self.line_first).unwrap_or(index);
            let content_end = self.clusters.get(at).map_or(start, |c| c.start as usize);
            self.end_line(at, content_end, content_end);
            if at == index {
                kerning = 0.0;
            }
        }

        self.clusters.push(Cluster {
            start: start as u32,
            end: end as u32,
            x: self.pen + kerning,
            advance,
            span: span as u16,
            kind,
        });
        self.pen += kerning + advance;
        self.break_after_previous = hangs || breaks_freely;
        self.previous = match kind {
            Kind::Text => text.chars().next_back().map(|ch| (ch, font, px)),
            _ => None,
        };
    }
}

fn emoji_cluster_advance(metrics: &dyn FontMetrics, font: FontKey, px: f32, cluster: &str) -> f32 {
    metrics
        .emoji_advance(px, cluster)
        .unwrap_or_else(|| cluster.chars().map(|ch| metrics.advance(font, px, ch)).sum())
}

fn style_at(spans: &[Span], index: usize) -> TextStyle {
    spans.get(index).or(spans.last()).map(|s| s.style).unwrap_or_default()
}

impl TextLayout {
    /// Lay out `text` with the styles of `spans` (see [`Span`]).
    pub fn new(metrics: &dyn FontMetrics, text: &str, spans: &[Span], options: &TextOptions) -> Self {
        // Offsets are kept in 32 bits; nothing shown in a window comes
        // near, but a hostile paste must not wrap around.
        let text = &text[..crate::segment::floor_char_boundary(text, text.len().min(u32::MAX as usize / 2))];
        let mut builder = Builder {
            metrics,
            options: *options,
            clusters: Vec::with_capacity(text.len()),
            lines: Vec::new(),
            line_first: 0,
            line_start: 0,
            pen: 0.0,
            break_at: None,
            break_after_previous: false,
            previous: None,
        };
        let mut span = 0;
        for (start, cluster) in text.grapheme_indices(true) {
            while span + 1 < spans.len() && start >= spans[span].end {
                span += 1;
            }
            let style = style_at(spans, span);
            builder.add(start, cluster, span.min(u16::MAX as usize), style.font(), style.size);
        }
        let count = builder.clusters.len();
        builder.end_line(count, text.len(), text.len());

        let Builder { clusters, mut lines, .. } = builder;
        let mut truncated = false;
        let max_lines = options.max_lines.max(1);
        if lines.len() > max_lines {
            lines.truncate(max_lines);
            truncated = true;
        }

        // Vertical metrics and widths, line by line.
        let mut top = 0;
        let mut width = 0.0f32;
        let mut span = 0;
        let line_count = lines.len();
        for (number, line) in lines.iter_mut().enumerate() {
            let on_line = &clusters[line.first as usize..line.last as usize];
            // An empty line is as tall as the text around it.
            while span + 1 < spans.len() && line.start as usize >= spans[span].end {
                span += 1;
            }
            let mut px = style_at(spans, span).size;
            if let Some(tallest) = on_line.iter().map(|c| style_at(spans, c.span as usize).size).reduce(f32::max)
            {
                px = tallest;
            }
            let v = metrics.v_metrics(FontKey::SANS, px);
            line.height = (px * options.line_height).round().max(1.0) as i32;
            line.ascent = ((line.height as f32 - (v.ascent + v.descent)) / 2.0 + v.ascent).round() as i32;
            line.top = top;
            top += line.height;

            let ink_end = |clusters: &[Cluster]| {
                clusters
                    .iter()
                    .rev()
                    .find(|c| !matches!(c.kind, Kind::Space | Kind::Tab | Kind::Newline))
                    .map_or(0.0, |c| c.x + c.advance)
            };
            line.width = ink_end(on_line);

            let cut_by_lines = truncated && number + 1 == line_count;
            let cut_by_width = !options.wrap && line.width > options.max_width + 0.01;
            if options.ellipsis && (cut_by_lines || cut_by_width) {
                let style = on_line.last().map_or(style_at(spans, span), |c| style_at(spans, c.span as usize));
                let mark = metrics.advance(style.font(), style.size, '…');
                // Drop clusters from the end until the mark fits.
                let mut last = line.last as usize;
                while last > line.first as usize {
                    let c = &clusters[last - 1];
                    let fits = c.x + c.advance + mark <= options.max_width + 0.01;
                    let blank = matches!(c.kind, Kind::Space | Kind::Tab | Kind::Newline);
                    if fits && !blank {
                        break;
                    }
                    last -= 1;
                }
                line.last = last as u32;
                line.end = clusters.get(last).map_or(line.end, |c| c.start).max(line.start);
                if last > line.first as usize {
                    line.end = clusters[last - 1].end;
                } else {
                    line.end = line.start;
                }
                let end_x = ink_end(&clusters[line.first as usize..last]);
                line.ellipsis = Some(end_x);
                line.width = end_x + mark;
                truncated = true;
            }
            width = width.max(line.width);
        }

        if options.max_width.is_finite() {
            for line in &mut lines {
                let free = (options.max_width - line.width).max(0.0);
                line.x = match options.align {
                    Align::Start => 0.0,
                    Align::Center => (free / 2.0).floor(),
                    Align::End => free,
                };
            }
        }
        Self { clusters, lines, width, height: top, truncated, cell: options.cell }
    }

    /// Width of the widest line, without trailing white space.
    pub fn width(&self) -> f32 {
        self.width
    }

    pub fn height(&self) -> i32 {
        self.height
    }

    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// Whether text was cut (by `max_lines`, or by the width without wrapping).
    pub fn is_truncated(&self) -> bool {
        self.truncated
    }

    pub fn line(&self, index: usize) -> Option<LineInfo> {
        self.lines.get(index).map(|line| LineInfo {
            start: line.start as usize,
            end: line.end as usize,
            top: line.top,
            height: line.height,
            width: line.width,
        })
    }

    /// The line an offset belongs to. An offset where a long line was
    /// wrapped belongs to the start of the following line.
    pub fn line_of(&self, offset: usize) -> usize {
        let after = self.lines.partition_point(|line| line.start as usize <= offset);
        after.saturating_sub(1)
    }

    fn line_at_y(&self, y: i32) -> usize {
        let after = self.lines.partition_point(|line| line.top <= y);
        after.saturating_sub(1)
    }

    fn visible_clusters(&self, line: &Line) -> &[Cluster] {
        &self.clusters[line.first as usize..line.last as usize]
    }

    /// The offset nearest to a point (relative to the layout's top-left
    /// corner): where a click puts the caret.
    pub fn hit(&self, x: f32, y: i32) -> usize {
        let Some(line) = self.lines.get(self.line_at_y(y)) else {
            return 0;
        };
        let x = x - line.x;
        let mut clusters = self.visible_clusters(line);
        if let [rest @ .., last] = clusters {
            if last.kind == Kind::Newline {
                clusters = rest;
            }
        }
        for (i, cluster) in clusters.iter().enumerate() {
            if x < cluster.x + cluster.advance / 2.0 {
                return cluster.start as usize;
            }
            // On a wrapped line, a click past the end stays before the
            // hanging space: after it the caret would show on the next line.
            let is_last = i + 1 == clusters.len();
            if is_last && cluster.kind == Kind::Space && (cluster.end as usize) < self.text_end() {
                let wrapped = self.lines.iter().any(|l| l.start == cluster.end && l.first == line.last);
                if wrapped {
                    return cluster.start as usize;
                }
            }
        }
        clusters.last().map_or(line.start as usize, |c| c.end as usize)
    }

    fn text_end(&self) -> usize {
        self.clusters.last().map_or(0, |c| c.end as usize)
    }

    /// The span under a point, if the point is on a character.
    pub fn span_at(&self, x: f32, y: i32) -> Option<usize> {
        if y < 0 || y >= self.height {
            return None;
        }
        let line = self.lines.get(self.line_at_y(y))?;
        let x = x - line.x;
        self.visible_clusters(line)
            .iter()
            .find(|c| c.kind != Kind::Newline && x >= c.x && x < c.x + c.advance)
            .map(|c| c.span as usize)
    }

    /// Where to draw the caret for an offset.
    pub fn caret(&self, offset: usize) -> Caret {
        let index = self.line_of(offset);
        let Some(line) = self.lines.get(index) else {
            return Caret { x: 0.0, top: 0, height: 0, line: 0 };
        };
        let clusters = self.visible_clusters(line);
        let x = match clusters.iter().find(|c| offset < c.end as usize) {
            Some(cluster) => cluster.x,
            None => clusters.last().map_or(0.0, |c| c.x + c.advance),
        };
        Caret { x: line.x + x, top: line.top, height: line.height, line: index }
    }

    /// The offset one line up (`lines < 0`) or down from `offset`, keeping
    /// the horizontal position `x`. `None` if there is no such line.
    pub fn vertical_move(&self, offset: usize, lines: i32, x: f32) -> Option<usize> {
        let current = self.line_of(offset) as i64;
        let target = current + i64::from(lines);
        if target < 0 || target >= self.lines.len() as i64 {
            return None;
        }
        let line = &self.lines[target as usize];
        Some(self.hit(x, line.top + line.height / 2))
    }

    /// Rectangles covering a range of text, one per line, relative to the
    /// layout's top-left corner. A selected line break shows as a small
    /// extension past the line's end.
    pub fn selection_rects(&self, range: Range<usize>) -> Vec<Rect> {
        let mut rects = Vec::new();
        if range.start >= range.end {
            return rects;
        }
        for (number, line) in self.lines.iter().enumerate() {
            let next_start = self.lines.get(number + 1).map_or(usize::MAX, |l| l.start as usize);
            if range.end <= line.start as usize || range.start >= next_start {
                continue;
            }
            let (mut from, mut to) = (f32::MAX, f32::MIN);
            for cluster in self.visible_clusters(line) {
                if (cluster.start as usize) < range.end && (cluster.end as usize) > range.start {
                    let extra = if cluster.kind == Kind::Newline { line.height as f32 * 0.3 } else { 0.0 };
                    from = from.min(cluster.x);
                    to = to.max(cluster.x + cluster.advance + extra);
                }
            }
            if from < to {
                let x0 = (line.x + from).floor() as i32;
                let x1 = (line.x + to).ceil() as i32;
                rects.push(Rect::new(x0, line.top, x1 - x0, line.height));
            }
        }
        rects
    }

    /// Draws a wavy line under a range of the text, which is painted with
    /// its top-left corner at `origin` in letters of `text_px`. It stays
    /// within the height of its lines.
    pub fn paint_wave(&self, canvas: &mut Canvas<'_>, range: Range<usize>, origin: Point, text_px: f32, color: Color) {
        let height = crate::wave::wave_height(text_px);
        for rect in self.selection_rects(range) {
            let ascent = self.lines.iter().find(|line| line.top == rect.y).map_or(rect.h, |line| line.ascent);
            // Just below the letters, where an underline goes.
            let below = ascent + ((text_px * 0.1).round() as i32).max(1);
            let y = rect.y + below.min(rect.h - height).max(0);
            crate::wave::draw_wave(canvas, origin.x + rect.x, origin.y + y, rect.w, text_px, color);
        }
    }

    /// Paint the text with its top-left corner at `origin`. `color` is
    /// used where a span sets none.
    pub fn paint(
        &self,
        canvas: &mut Canvas<'_>,
        fonts: &dyn FontBackend,
        text: &str,
        spans: &[Span],
        origin: Point,
        color: Color,
    ) {
        self.paint_selected(canvas, fonts, text, spans, origin, color, None);
    }

    /// [`TextLayout::paint`] with a range of text shown as selected: its
    /// background in the given colour, under the glyphs.
    #[allow(clippy::too_many_arguments)]
    pub fn paint_selected(
        &self,
        canvas: &mut Canvas<'_>,
        fonts: &dyn FontBackend,
        text: &str,
        spans: &[Span],
        origin: Point,
        color: Color,
        selection: Option<(Range<usize>, Color)>,
    ) {
        let clip = canvas.clip();
        let visible = |line: &Line| {
            // Glyphs may reach a little outside their line box.
            let top = origin.y + line.top;
            top + 2 * line.height > clip.y && top - line.height < clip.bottom()
        };
        self.paint_backgrounds(canvas, spans, origin, &visible);
        if let Some((range, background)) = selection {
            for rect in self.selection_rects(range) {
                canvas.fill_rect(rect.translate(origin.x, origin.y), background);
            }
        }
        let steps = f32::from(SUBPIXEL_STEPS);
        for line in self.lines.iter().filter(|line| visible(line)) {
            let baseline = origin.y + line.top + line.ascent;
            let left = origin.x as f32 + line.x;
            // Decorations are drawn per run of clusters with one style.
            let mut run: Option<(usize, f32, f32)> = None;
            let clusters = self.visible_clusters(line);
            for (i, cluster) in clusters.iter().enumerate() {
                let style = style_at(spans, cluster.span as usize);
                let ink = style.color.unwrap_or(color);
                let slice = text.get(cluster.start as usize..cluster.end as usize).unwrap_or("");
                let mut pen = left + cluster.x;
                if self.cell.is_some() && !matches!(cluster.kind, Kind::Space | Kind::Tab | Kind::Newline) {
                    // On a grid: the glyph's own advance, whatever font has
                    // it, is centred in the cells the cluster takes.
                    let natural = match fonts.emoji_advance(style.size, slice).filter(|_| cluster.kind == Kind::Emoji) {
                        Some(advance) => advance,
                        None => slice.chars().map(|ch| fonts.advance(style.font(), style.size, ch)).sum(),
                    };
                    pen += (cluster.advance - natural) / 2.0;
                }
                match cluster.kind {
                    Kind::Space | Kind::Tab | Kind::Newline => {}
                    Kind::Emoji if fonts.emoji_advance(style.size, slice).is_some() => {
                        let mut part = 0;
                        while let Some((emoji, advance)) = fonts.emoji(style.size, slice, part) {
                            if let Some(emoji) = emoji {
                                let x = pen.round() as i32 + emoji.left;
                                canvas.draw_bitmap(&emoji.bitmap, x, baseline + emoji.top);
                            }
                            pen += advance;
                            part += 1;
                        }
                    }
                    // No colour font: whatever the text fonts have.
                    Kind::Emoji | Kind::Text => {
                        for ch in slice.chars() {
                            pen += draw_glyph(canvas, fonts, style, ch, pen, baseline, ink, steps);
                        }
                    }
                }
                if style.underline || style.strike {
                    let end = left + cluster.x + cluster.advance;
                    run = match run {
                        Some((span, from, _)) if span == cluster.span as usize => Some((span, from, end)),
                        _ => Some((cluster.span as usize, left + cluster.x, end)),
                    };
                }
                let run_ends = clusters.get(i + 1).is_none_or(|next| next.span != cluster.span);
                if let Some((span, from, to)) = run.filter(|_| run_ends) {
                    run = None;
                    let style = style_at(spans, span);
                    let ink = style.color.unwrap_or(color);
                    let thickness = (style.size / 14.0).round().max(1.0) as i32;
                    let (x, w) = (from.round() as i32, (to - from).round() as i32);
                    if style.underline {
                        let y = baseline + (style.size * 0.12).round().max(1.0) as i32;
                        canvas.hline(x, y, w, thickness, ink);
                    }
                    if style.strike {
                        let y = baseline - (style.size * 0.27).round() as i32;
                        canvas.hline(x, y, w, thickness, ink);
                    }
                }
            }
            if let Some(x) = line.ellipsis {
                let style = clusters.last().map_or(style_at(spans, 0), |c| style_at(spans, c.span as usize));
                let ink = style.color.unwrap_or(color);
                draw_glyph(canvas, fonts, style, '…', left + x, baseline, ink, steps);
            }
        }
    }

    fn paint_backgrounds(
        &self,
        canvas: &mut Canvas<'_>,
        spans: &[Span],
        origin: Point,
        visible: &dyn Fn(&Line) -> bool,
    ) {
        if !spans.iter().any(|span| span.style.background.is_some()) {
            return;
        }
        for line in self.lines.iter().filter(|line| visible(line)) {
            let clusters = self.visible_clusters(line);
            let mut i = 0;
            while i < clusters.len() {
                let span = clusters[i].span;
                let mut end = i;
                while end < clusters.len() && clusters[end].span == span {
                    end += 1;
                }
                if let Some(background) = style_at(spans, span as usize).background {
                    let from = clusters[i].x;
                    let last = &clusters[end - 1];
                    let x0 = (origin.x as f32 + line.x + from).floor() as i32;
                    let x1 = (origin.x as f32 + line.x + last.x + last.advance).ceil() as i32;
                    // A little shorter than the line, so boxes on
                    // neighbouring lines do not touch.
                    let pad = (line.height / 12).max(1);
                    let rect = Rect::new(x0, origin.y + line.top + pad, x1 - x0, line.height - 2 * pad);
                    canvas.fill_rounded(rect, (line.height as f32 / 6.0).min(4.0), background);
                }
                i = end;
            }
        }
    }
}

/// Draw one character and return its advance. Glyphs are positioned on a
/// quarter-pixel grid horizontally (so letter spacing stays even at small
/// sizes) and on whole pixels vertically (so baselines stay crisp).
#[allow(clippy::too_many_arguments)]
fn draw_glyph(
    canvas: &mut Canvas<'_>,
    fonts: &dyn FontBackend,
    style: TextStyle,
    ch: char,
    pen: f32,
    baseline: i32,
    color: Color,
    steps: f32,
) -> f32 {
    let font = style.font();
    let snapped = (pen * steps).round();
    let column = (snapped / steps).floor();
    let subpixel = (snapped - column * steps) as u8;
    if let Some(glyph) = fonts.glyph(font, style.size, ch, subpixel) {
        canvas.blend_mask(
            column as i32 + glyph.left,
            baseline + glyph.top,
            glyph.width,
            glyph.height,
            &glyph.coverage,
            color,
        );
    }
    fonts.advance(font, style.size, ch)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fonts::{FixedFonts, FontNames, FontSet, Fontconfig};

    // With `FixedFonts` at size 10: narrow characters are 5 wide, wide
    // ones 10, lines 14 tall.
    const STYLE: TextStyle = TextStyle::new(10.0);

    fn layout(text: &str, width: f32) -> TextLayout {
        let spans = [Span { end: text.len(), style: STYLE }];
        TextLayout::new(&FixedFonts, text, &spans, &TextOptions::wrapped(width))
    }

    fn lines<'a>(layout: &TextLayout, text: &'a str) -> Vec<&'a str> {
        (0..layout.line_count()).map(|i| layout.line(i).unwrap()).map(|l| &text[l.start..l.end]).collect()
    }

    #[test]
    fn a_grid_puts_every_cluster_on_whole_cells_and_wide_ones_on_two() {
        assert_eq!(cell_width("ab"), 2);
        assert_eq!(cell_width("日本"), 4);
        assert_eq!(cell_width("👍"), 2);
        assert_eq!(cell_width("e\u{301}"), 1, "a combining mark joins its letter");
        // Cells of 8 px: wider than the font's 5 px narrow advance.
        let text = "a日b👍 c";
        let spans = [Span { end: text.len(), style: STYLE }];
        let options = TextOptions { cell: Some(8.0), ..TextOptions::wrapped(f32::INFINITY) };
        let l = TextLayout::new(&FixedFonts, text, &spans, &options);
        let xs: Vec<f32> = l.clusters.iter().map(|c| c.x).collect();
        assert_eq!(xs, [0.0, 8.0, 24.0, 32.0, 48.0, 56.0]);
        assert_eq!(l.width(), 64.0);
        // Wrapping counts cells: 4 cells a line.
        let text = "abcdefgh";
        let spans = [Span { end: text.len(), style: STYLE }];
        let options = TextOptions { cell: Some(8.0), ..TextOptions::wrapped(32.0) };
        let l = TextLayout::new(&FixedFonts, text, &spans, &options);
        assert_eq!(lines(&l, text), ["abcd", "efgh"]);
    }

    #[test]
    fn breaks_at_spaces_and_keeps_words_whole() {
        let text = "hello wide world";
        let l = layout(text, 55.0); // 11 characters
        assert_eq!(lines(&l, text), ["hello wide ", "world"]);
        assert_eq!(l.width(), 50.0, "trailing space does not count");
        assert_eq!(l.height(), 28);
        // Exactly fitting text is not broken.
        assert_eq!(layout("hello", 25.0).line_count(), 1);
        assert_eq!(layout("hello", 24.0).line_count(), 2);
    }

    #[test]
    fn a_no_break_space_keeps_its_neighbours_together() {
        let text = "- abcdef";
        assert_eq!(lines(&layout(text, 30.0), text), ["- ", "abcdef"]);
        let text = "-\u{a0}abcdef";
        assert_eq!(lines(&layout(text, 30.0), text), ["-\u{a0}abcd", "ef"], "split only as a long word is");
    }

    #[test]
    fn long_words_are_split_and_spaces_hang() {
        let text = "abcdefghij";
        assert_eq!(lines(&layout(text, 20.0), text), ["abcd", "efgh", "ij"]);
        // Narrower than one character: one per line, never an empty loop.
        assert_eq!(layout(text, 1.0).line_count(), 10);
        assert_eq!(layout(text, 0.0).line_count(), 10);
        assert_eq!(layout(text, -5.0).line_count(), 10);
        let text = "ab      cd";
        assert_eq!(lines(&layout(text, 10.0), text), ["ab      ", "cd"]);
    }

    #[test]
    fn hard_newlines_and_empty_lines() {
        let text = "a\n\nb\r\nc\n";
        let l = layout(text, 100.0);
        assert_eq!(lines(&l, text), ["a", "", "b", "c", ""]);
        assert_eq!(l.height(), 5 * 14);
        let empty = layout("", 100.0);
        assert_eq!((empty.line_count(), empty.height(), empty.width()), (1, 14, 0.0));
        assert_eq!(empty.hit(50.0, 5), 0);
        assert_eq!(empty.caret(0), Caret { x: 0.0, top: 0, height: 14, line: 0 });
    }

    #[test]
    fn wide_characters_break_anywhere_but_not_before_closing_punctuation() {
        let text = "漢字漢字。漢";
        let l = layout(text, 40.0);
        // Four fit, but the full stop must not start a line.
        assert_eq!(lines(&l, text), ["漢字漢", "字。漢"]);
        assert_eq!(l.caret("漢".len()).x, 10.0);
        let mixed = "ab漢字cd";
        assert_eq!(lines(&layout(mixed, 20.0), mixed), ["ab漢", "字cd"]);
    }

    #[test]
    fn tabs_go_to_tab_stops() {
        let text = "a\tb\t\tc";
        let l = layout(text, 1000.0);
        // Tab stops every 4 spaces = 20.
        assert_eq!(l.caret(2).x, 20.0);
        assert_eq!(l.caret(5).x, 60.0);
    }

    #[test]
    fn emoji_sequences_are_one_cluster() {
        let family = "👨\u{200d}👩\u{200d}👧";
        let text = format!("a{family}b👍🏽c");
        let l = layout(&text, 1000.0);
        // a=5, family = three wide = 30, b=5, thumb=10 (the tone is not drawn), c=5.
        assert_eq!(l.width(), 55.0);
        let after_family = 1 + family.len();
        assert_eq!(l.caret(after_family).x, 35.0);
        // Any offset inside the family is treated as its start.
        assert_eq!(l.caret(5).x, 5.0);
        // A click on either half lands on a boundary, never inside.
        assert_eq!(l.hit(12.0, 5), 1);
        assert_eq!(l.hit(30.0, 5), after_family);
        let rects = l.selection_rects(1..after_family);
        assert_eq!(rects, [Rect::new(5, 0, 30, 14)]);
    }

    #[test]
    fn hit_testing_and_carets_round_trip() {
        let text = "hello wide world\nsecond";
        let l = layout(text, 55.0);
        assert_eq!(lines(&l, text), ["hello wide ", "world", "second"]);
        assert_eq!(l.hit(-10.0, -10), 0);
        assert_eq!(l.hit(7.0, 3), 1, "nearer to the boundary before 'e'");
        assert_eq!(l.hit(8.0, 3), 2);
        assert_eq!(l.hit(500.0, 3), 10, "before the space the line was wrapped at");
        assert_eq!(l.hit(500.0, 20), 16, "end of 'world', before the newline");
        assert_eq!(l.hit(12.0, 30), 19);
        assert_eq!(l.hit(500.0, 500), text.len());
        for offset in [0, 3, 10, 11, 16, 17, 23] {
            let caret = l.caret(offset);
            assert_eq!(l.hit(caret.x, caret.top + 1), offset, "offset {offset}");
        }
        assert_eq!(l.caret(11), Caret { x: 0.0, top: 14, height: 14, line: 1 });
        assert_eq!(l.caret(16).x, 25.0);
        assert_eq!(l.caret(17), Caret { x: 0.0, top: 28, height: 14, line: 2 });
        assert_eq!(l.caret(999).line, 2);
        assert_eq!(l.line_of(10), 0);
        assert_eq!(l.line_of(11), 1);
    }

    #[test]
    fn vertical_movement_keeps_the_column() {
        let text = "abcdef\nab\nabcdef";
        let l = layout(text, 1000.0);
        assert_eq!(l.vertical_move(5, 1, 25.0), Some(9), "shorter line: its end");
        assert_eq!(l.vertical_move(9, 1, 25.0), Some(15), "the column is kept");
        assert_eq!(l.vertical_move(15, 1, 25.0), None);
        assert_eq!(l.vertical_move(2, -1, 10.0), None);
        assert_eq!(l.vertical_move(15, -2, 25.0), Some(5));
    }

    #[test]
    fn selection_rectangles_cover_lines_and_line_breaks() {
        let text = "abcd\nef";
        let l = layout(text, 1000.0);
        assert!(l.selection_rects(2..2).is_empty());
        assert_eq!(l.selection_rects(1..3), [Rect::new(5, 0, 10, 14)]);
        let both = l.selection_rects(2..6);
        assert_eq!(both.len(), 2);
        assert_eq!(both[0].x, 10);
        assert!(both[0].w > 10, "the selected newline shows");
        assert_eq!(both[1], Rect::new(0, 14, 5, 14));
        assert_eq!(l.selection_rects(0..999).len(), 2);
    }

    #[test]
    fn ellipsis_for_single_lines_and_line_limits() {
        let text = "hello world";
        let spans = [Span { end: text.len(), style: STYLE }];
        let l = TextLayout::new(&FixedFonts, text, &spans, &TextOptions::single_line(40.0));
        assert_eq!(l.line_count(), 1);
        assert!(l.is_truncated());
        // 7 characters and the mark fit in 40; "hello w" + "…".
        assert_eq!(l.line(0).unwrap().end, 7);
        assert!(l.width() <= 40.0);
        let fits = TextLayout::new(&FixedFonts, text, &spans, &TextOptions::single_line(55.0));
        assert!(!fits.is_truncated());

        let options = TextOptions { max_lines: 2, ellipsis: true, ..TextOptions::wrapped(30.0) };
        let long = "aaaa bbbb cccc dddd";
        let spans = [Span { end: long.len(), style: STYLE }];
        let l = TextLayout::new(&FixedFonts, long, &spans, &options);
        assert_eq!(l.line_count(), 2);
        assert!(l.is_truncated());
        assert_eq!(&long[l.line(1).unwrap().start..l.line(1).unwrap().end], "bbbb");

        // No room even for the mark: nothing but the mark, no panic.
        let tiny = TextLayout::new(&FixedFonts, text, &spans, &TextOptions::single_line(2.0));
        assert_eq!(tiny.line(0).unwrap().end, 0);
    }

    #[test]
    fn spans_set_sizes_and_are_found_by_hit_testing() {
        let mut styled = StyledText::new();
        styled.push("small ", TextStyle::new(10.0));
        let link = styled.push("BIG", TextStyle::new(20.0).underline());
        styled.push(" tail", TextStyle::new(10.0));
        let l = TextLayout::new(&FixedFonts, styled.text(), styled.spans(), &TextOptions::default());
        assert_eq!(l.width(), 30.0 + 30.0 + 25.0);
        assert_eq!(l.height(), 28, "the line is as tall as its largest text");
        assert_eq!(l.span_at(35.0, 10), Some(link));
        assert_eq!(l.span_at(5.0, 10), Some(0));
        assert_eq!(l.span_at(500.0, 10), None);
        assert_eq!(l.span_at(35.0, 100), None);
    }

    #[test]
    fn alignment_shifts_lines_and_hits() {
        let text = "ab";
        let spans = [Span { end: 2, style: STYLE }];
        let options = TextOptions { align: Align::Center, ..TextOptions::wrapped(100.0) };
        let l = TextLayout::new(&FixedFonts, text, &spans, &options);
        assert_eq!(l.caret(0).x, 45.0);
        assert_eq!(l.hit(51.0, 5), 1);
        assert_eq!(l.selection_rects(0..2), [Rect::new(45, 0, 10, 14)]);
        let options = TextOptions { align: Align::End, ..TextOptions::wrapped(100.0) };
        assert_eq!(TextLayout::new(&FixedFonts, text, &spans, &options).caret(0).x, 90.0);
    }

    /// Scripts that need shaping are out of scope, but must lay out, hit
    /// test and paint without panicking or hanging, at any width.
    #[test]
    fn unshaped_scripts_and_odd_input_are_harmless() {
        let samples = [
            "مرحبا بالعالم، كيف حالك؟",
            "नमस्ते दुनिया क्षत्रिय",
            "👨\u{200d}👩\u{200d}👧\u{200d}👦 🏳\u{fe0f}\u{200d}🌈 👍🏽 🇫🇷🇩🇪 1\u{fe0f}\u{20e3}",
            "e\u{301}\u{302}\u{303}\u{304}\u{305}",
            "\u{200d}\u{200d}\u{fe0f}\u{200b}",
            "\t\t\t\n\r\n\r",
            "\u{202e}reversed\u{202c}",
            "a\u{0}b\u{7f}\u{1b}[0m",
            "שלום עולם",
            "ภาษาไทยไม่มีช่องว่าง",
        ];
        let system = FontSet::new(Fontconfig::default(), FontNames::default());
        let mut pixels = vec![0u32; 200 * 100];
        for text in samples {
            for width in [0.0, 7.0, 40.0, 1000.0, f32::INFINITY] {
                let spans = [Span { end: text.len() / 2, style: STYLE.bold() }, Span { end: text.len(), style: STYLE }];
                let fonts: [&dyn FontBackend; 2] = [&FixedFonts, &system];
                for fonts in fonts {
                    let l = TextLayout::new(fonts.metrics(), text, &spans, &TextOptions::wrapped(width));
                    assert!(l.line_count() >= 1 && l.line_count() <= text.len() + 1);
                    let mut offset = 0;
                    while offset < text.len() {
                        let caret = l.caret(offset);
                        assert!(caret.x.is_finite());
                        offset = crate::segment::next_boundary(text, offset);
                    }
                    for y in (0..l.height()).step_by(7) {
                        for x in [-1.0, 0.0, 13.0, 39.0, 5000.0] {
                            let hit = l.hit(x, y);
                            assert!(text.is_char_boundary(hit));
                            assert_eq!(crate::segment::snap_to_boundary(text, hit), hit);
                        }
                    }
                    let _ = l.selection_rects(1..text.len());
                    let mut canvas = Canvas::new(&mut pixels, 200, 100).unwrap();
                    l.paint_selected(
                        &mut canvas,
                        fonts,
                        text,
                        &spans,
                        Point::new(3, 3),
                        Color::WHITE,
                        Some((0..text.len(), Color(0, 0, 255))),
                    );
                }
            }
        }
    }

    #[test]
    fn painting_respects_the_clip_and_draws_decorations() {
        let mut styled = StyledText::new();
        styled.push("ab", STYLE.underline().background(Color(0, 255, 0)));
        styled.push("cd", STYLE.color(Color(255, 0, 0)));
        let l = TextLayout::new(&FixedFonts, styled.text(), styled.spans(), &TextOptions::default());
        let mut pixels = vec![0u32; 40 * 20];
        let mut canvas = Canvas::new(&mut pixels, 40, 20).unwrap();
        canvas.push_clip(Rect::new(0, 0, 13, 20));
        l.paint(&mut canvas, &FixedFonts, styled.text(), styled.spans(), Point::new(0, 0), Color::WHITE);
        canvas.pop_clip();
        let column = |x: usize| (0..20).map(|y| pixels[y * 40 + x]).collect::<Vec<_>>();
        assert!(column(1).contains(&0x00FF_FFFF), "glyph in the default colour");
        assert!(column(1).contains(&0x0000_FF00), "background");
        assert!(column(11).contains(&0x00FF_0000), "the span's own colour");
        assert!(column(16).iter().all(|&p| p == 0), "outside the clip");
    }
}
