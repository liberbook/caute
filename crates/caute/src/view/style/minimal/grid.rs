//! The character grid of the minimal style: a row of columns measured in
//! cells (`caute_ui::grid_cell`, the advance of `0` in the monospace face), so
//! every column of every line starts on a whole cell, and two small helpers
//! ([`Lines`]: a child exactly N text lines tall; [`Bleed`]: a child whose
//! own inner padding is pulled back onto the grid).
//!
//! Pure layout and painting: no view model, no message, no words.

use caute_ui::draw::{Rect, Size};
use caute_ui::{grid_cell, measure, place, Base, Constraints, Label, LayoutCx, Paint, PaintCx, Widget, UNBOUNDED};

use crate::msg::Msg;
use crate::view::W;

/// How wide a column is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Col {
    /// Exactly this many cells.
    Cells(u16),
    /// As many cells as its content takes (rounded up).
    Fit,
    /// What is left, at most this many cells when given.
    Fill(Option<u16>),
    /// A one-pixel vertical rule on the left edge of the cell after the
    /// gap before it; takes no cells (a gap on each side).
    Rule,
}

/// Where the content sits inside its column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Start,
    /// Right-aligned on whole cells.
    End,
}

struct Column {
    col: Col,
    side: Side,
    /// Left out when the line is too narrow for everything: the columns
    /// of the lowest tier first, all of a tier together (the status
    /// line's hints, then less needed words); `None`: always kept.
    optional: Option<u8>,
    child: Option<W>,
    /// Where it starts and how many cells it got, after layout.
    at: u16,
    cells: u16,
}

/// One line of the grid: columns in cells, a gap of whole cells between
/// them, padding in cells at the sides and in pixels above and below,
/// and optionally a background and a one-cell marker at the left edge.
pub struct Grid {
    base: Base,
    columns: Vec<Column>,
    gap: u16,
    left: u16,
    right: u16,
    pad: (f32, f32),
    background: Paint,
    /// The cell (from the left edge) painted as a marker, and its paint.
    marker: Option<(u16, Paint)>,
    cell: f32,
    /// The optional columns of this tier and below were left out at the
    /// last layout (0: none).
    dropped: u8,
}

impl std::fmt::Debug for Grid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Grid").field("columns", &self.columns.len()).field("cell", &self.cell).finish_non_exhaustive()
    }
}

impl Default for Grid {
    fn default() -> Self {
        Self::new()
    }
}

impl Grid {
    pub fn new() -> Self {
        Self {
            base: Base::default(),
            columns: Vec::new(),
            gap: 1,
            left: 0,
            right: 0,
            pad: (0.0, 0.0),
            background: Paint::None,
            marker: None,
            cell: 1.0,
            dropped: 0,
        }
    }

    fn push(mut self, col: Col, side: Side, optional: Option<u8>, child: Option<W>) -> Self {
        self.columns.push(Column { col, side, optional, child, at: 0, cells: 0 });
        self
    }

    /// A column of `col`'s width with `child` at its start.
    pub fn col(self, col: Col, child: impl Widget<Msg> + 'static) -> Self {
        self.push(col, Side::Start, None, Some(Box::new(child)))
    }

    /// A column with `child` right-aligned on whole cells.
    pub fn col_end(self, col: Col, child: impl Widget<Msg> + 'static) -> Self {
        self.push(col, Side::End, None, Some(Box::new(child)))
    }

    /// A column that is left out when the line is too narrow even
    /// without the optional columns of the tiers below `tier` (from 1:
    /// the first to go).
    pub fn optional_at(self, tier: u8, child: impl Widget<Msg> + 'static) -> Self {
        self.push(Col::Fit, Side::Start, Some(tier.max(1)), Some(Box::new(child)))
    }

    /// An empty column (a blank time or name of a run's later line).
    pub fn blank(self, cells: u16) -> Self {
        self.push(Col::Cells(cells), Side::Start, None, None)
    }

    /// A one-pixel rule between the columns before and after it.
    pub fn rule(self) -> Self {
        self.push(Col::Rule, Side::Start, None, None)
    }

    pub fn gap(mut self, cells: u16) -> Self {
        self.gap = cells;
        self
    }

    /// Padding in cells, left and right.
    pub fn sides(mut self, left: u16, right: u16) -> Self {
        self.left = left;
        self.right = right;
        self
    }

    /// Padding in logical pixels, above and below.
    pub fn pad(mut self, top: f32, bottom: f32) -> Self {
        self.pad = (top, bottom);
        self
    }

    pub fn background(mut self, paint: Paint) -> Self {
        self.background = paint;
        self
    }

    /// Paint the first cell of the line (`at` cells from the left) as a marker.
    pub fn marker(mut self, at: u16, paint: Paint) -> Self {
        self.marker = Some((at, paint));
        self
    }

    /// The x of a cell boundary, in physical pixels from the line's left.
    fn x(&self, cells: u16) -> i32 {
        (f32::from(cells) * self.cell).round() as i32
    }

    /// Where each column starts and how wide it is, in cells, after the
    /// last layout (for tests): `None` for a column left out.
    #[cfg(test)]
    pub fn spans(&self) -> Vec<Option<(u16, u16)>> {
        self.columns
            .iter()
            .map(|column| (!gone(column, self.dropped)).then_some((column.at, column.cells)))
            .collect()
    }

    /// The child of column `index`, for tests.
    #[cfg(test)]
    pub fn child(&self, index: usize) -> Option<&dyn Widget<Msg>> {
        self.columns.get(index).and_then(|column| column.child.as_deref())
    }

    /// Lay the columns out, leaving out the optional ones of tier `drop`
    /// and below. Returns the cells used and the height of the tallest child.
    fn arrange(&mut self, cx: &mut LayoutCx<'_>, total: Option<u16>, drop: u8) -> (u16, i32) {
        let cell = self.cell;
        let line = total.map_or(UNBOUNDED, |total| (f32::from(total) * cell) as i32);
        let mut columns = std::mem::take(&mut self.columns);
        for column in columns.iter_mut() {
            column.cells = match column.col {
                Col::Cells(cells) => cells,
                Col::Fit => match column.child.as_deref_mut() {
                    Some(child) => {
                        let size = measure(child, cx, Constraints::loose(Size::new(line, UNBOUNDED)));
                        cells_of(size.w, cell)
                    }
                    None => 0,
                },
                Col::Fill(_) | Col::Rule => 0,
            };
        }
        // A column takes part (and gets a gap before it) unless left out
        // or fitted to nothing (a back button outside a narrow window).
        let present = |column: &Column| !gone(column, drop) && !(column.col == Col::Fit && column.cells == 0);
        let shown = columns.iter().filter(|column| present(column)).count() as u16;
        let fixed: u16 = columns.iter().filter(|column| present(column)).map(|column| column.cells).sum();
        let used = self.left + self.right + fixed + shown.saturating_sub(1) * self.gap;
        let rest = total.map_or(0, |total| total.saturating_sub(used));
        for column in columns.iter_mut().filter(|column| present(column)) {
            if let Col::Fill(max) = column.col {
                column.cells = max.map_or(rest, |max| rest.min(max));
            }
        }
        // Place them.
        let mut at = self.left;
        let mut height = 0;
        let mut first = true;
        for column in columns.iter_mut() {
            if !present(column) {
                if let Some(child) = column.child.as_deref_mut() {
                    child.base_mut().rect = Rect::ZERO;
                }
                column.cells = 0;
                continue;
            }
            if !first {
                at += self.gap;
            }
            first = false;
            column.at = at;
            // One pixel of slack: text of n cells is never cut by rounding.
            let width = self.x(at + column.cells) - self.x(at) + 1;
            if let Some(child) = column.child.as_deref_mut() {
                let size = measure(child, cx, Constraints::loose(Size::new(width.max(0), UNBOUNDED)));
                let start = match column.side {
                    Side::Start => at,
                    Side::End => at + column.cells.saturating_sub(cells_of(size.w, cell)),
                };
                place(child, self.x(start), 0);
                height = height.max(size.h);
            }
            at += column.cells;
        }
        self.columns = columns;
        (at + self.right, height)
    }
}

/// The column is left out when the optional tiers up to `dropped` are.
fn gone(column: &Column, dropped: u8) -> bool {
    column.optional.is_some_and(|tier| tier <= dropped)
}

/// The whole cells a width in pixels takes (text widths are rounded up
/// to whole pixels, so up to one pixel over is still the same cells).
fn cells_of(width: i32, cell: f32) -> u16 {
    ((width as f32 - 1.0) / cell - 0.01).ceil().max(0.0) as u16
}

impl Widget<Msg> for Grid {
    fn base(&self) -> &Base {
        &self.base
    }

    fn base_mut(&mut self) -> &mut Base {
        &mut self.base
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_>, bc: Constraints) -> Size {
        self.cell = grid_cell(cx.fonts.metrics(), cx.theme);
        let total = bc.is_width_bounded().then(|| (bc.max.w as f32 / self.cell).floor().min(f32::from(u16::MAX)) as u16);
        let mut drop = 0;
        let (mut used, mut height) = self.arrange(cx, total, 0);
        let top = self.columns.iter().filter_map(|column| column.optional).max().unwrap_or(0);
        while total.is_some_and(|total| used > total) && drop < top {
            drop += 1;
            (used, height) = self.arrange(cx, total, drop);
        }
        self.dropped = drop;
        let (top, bottom) = (cx.theme.px(self.pad.0), cx.theme.px(self.pad.1));
        // Move the children below the top padding.
        let dropped = self.dropped;
        for column in self.columns.iter_mut() {
            let gone = gone(column, dropped);
            if let Some(child) = column.child.as_deref_mut() {
                if gone {
                    child.base_mut().rect = Rect::ZERO;
                    continue;
                }
                let rect = child.base().rect;
                place(child, rect.x, rect.y + top);
            }
        }
        let width = if bc.is_width_bounded() { bc.max.w } else { self.x(used) };
        bc.constrain(Size::new(width, height + top + bottom))
    }

    fn paint(&mut self, cx: &mut PaintCx<'_, '_>) {
        let rect = self.base.rect;
        if let Some(color) = self.background.resolve(cx.theme) {
            cx.canvas.fill_rect(rect, color);
        }
        if let Some((at, paint)) = self.marker {
            if let Some(color) = paint.resolve(cx.theme) {
                let x = rect.x + self.x(at);
                cx.canvas.fill_rect(Rect::new(x, rect.y, self.x(at + 1) - self.x(at), rect.h), color);
            }
        }
        let line = cx.theme.px(1.0).max(1);
        for column in &self.columns {
            if column.col == Col::Rule {
                let x = rect.x + self.x(column.at);
                cx.canvas.fill_rect(Rect::new(x, rect.y, line, rect.h), cx.theme.rule);
            }
        }
        let dropped = self.dropped;
        for column in self.columns.iter_mut().filter(|column| !gone(column, dropped)) {
            if let Some(child) = column.child.as_deref_mut() {
                cx.child(child);
            }
        }
    }

    fn for_each_child(&mut self, f: &mut dyn FnMut(&mut dyn Widget<Msg>)) {
        let dropped = self.dropped;
        for column in self.columns.iter_mut().filter(|column| !gone(column, dropped)) {
            if let Some(child) = column.child.as_deref_mut() {
                f(child);
            }
        }
    }
}

/// Its child exactly `n` lines of text tall (lines of the theme's text
/// size, measured, so a picture keeps the conversation on its line rhythm).
pub struct Lines {
    base: Base,
    child: W,
    lines: u16,
    probe: Label,
}

impl std::fmt::Debug for Lines {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Lines").field("lines", &self.lines).finish_non_exhaustive()
    }
}

impl Lines {
    pub fn new(lines: u16, child: impl Widget<Msg> + 'static) -> Self {
        Self { base: Base::default(), child: Box::new(child), lines, probe: Label::new("0") }
    }

    /// The height of one text line at the theme's size, in physical pixels.
    pub fn line_height(probe: &mut Label, cx: &mut LayoutCx<'_>) -> i32 {
        <Label as Widget<Msg>>::layout(probe, cx, Constraints::loose(Size::new(UNBOUNDED, UNBOUNDED))).h
    }
}

impl Widget<Msg> for Lines {
    fn base(&self) -> &Base {
        &self.base
    }

    fn base_mut(&mut self) -> &mut Base {
        &mut self.base
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_>, bc: Constraints) -> Size {
        let height = Self::line_height(&mut self.probe, cx) * i32::from(self.lines);
        let size = measure(&mut *self.child, cx, Constraints::loose(Size::new(bc.max.w, height)));
        // Centred in its lines.
        place(&mut *self.child, 0, (height - size.h) / 2);
        bc.constrain(Size::new(size.w, height))
    }

    fn paint(&mut self, cx: &mut PaintCx<'_, '_>) {
        cx.child(&mut *self.child);
    }

    fn for_each_child(&mut self, f: &mut dyn FnMut(&mut dyn Widget<Msg>)) {
        f(&mut *self.child);
    }
}

/// A child with an inner padding of its own (`x`, `y` logical pixels: a
/// bare text field's), laid out so that its content starts where this
/// widget starts: the padding hangs outside, on the grid's gap.
pub struct Bleed {
    base: Base,
    child: W,
    x: f32,
    y: f32,
}

impl std::fmt::Debug for Bleed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Bleed").field("x", &self.x).field("y", &self.y).finish_non_exhaustive()
    }
}

impl Bleed {
    pub fn new(child: impl Widget<Msg> + 'static, x: f32, y: f32) -> Self {
        Self { base: Base::default(), child: Box::new(child), x, y }
    }
}

impl Widget<Msg> for Bleed {
    fn base(&self) -> &Base {
        &self.base
    }

    fn base_mut(&mut self) -> &mut Base {
        &mut self.base
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_>, bc: Constraints) -> Size {
        let (x, y) = (cx.theme.px(self.x), cx.theme.px(self.y));
        let width = if bc.is_width_bounded() { bc.max.w + 2 * x } else { UNBOUNDED };
        let size = measure(&mut *self.child, cx, Constraints::loose(Size::new(width, UNBOUNDED)));
        place(&mut *self.child, -x, -y);
        bc.constrain(Size::new((size.w - 2 * x).max(0), (size.h - 2 * y).max(0)))
    }

    fn paint(&mut self, cx: &mut PaintCx<'_, '_>) {
        cx.child(&mut *self.child);
    }

    fn for_each_child(&mut self, f: &mut dyn FnMut(&mut dyn Widget<Msg>)) {
        f(&mut *self.child);
    }
}
