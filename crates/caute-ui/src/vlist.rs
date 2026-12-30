//! A vertical list that only builds, lays out and paints the rows in
//! view, for any number of rows of differing heights.
//!
//! The arithmetic lives in [`ListModel`], which knows nothing about
//! widgets and is tested on its own; [`VirtualList`] is the widget on top.
//!
//! The scroll position is not a pixel offset from the top of all content
//! (which would be a guess: rows not seen yet have only estimated
//! heights) but an *anchor*: a row and how far its top is above the
//! viewport's top. Rows changing size or being added above the anchor
//! therefore never move what is on screen.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use caute_draw::{Rect, Size};

use crate::core::{
    measure, place, route_to_children, Base, Constraints, Event, EventCx, Key, LayoutCx, PaintCx, Widget,
};
use crate::scroll::{ScrollMetrics, Scrollbar};

/// Which edge of the viewport a row is brought to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowAlign {
    Top,
    Center,
    Bottom,
}

/// Row heights and the scroll position of a virtual list.
#[derive(Debug, Clone)]
pub struct ListModel {
    /// Height of each row: measured, or an estimate.
    heights: Vec<i32>,
    measured: Vec<bool>,
    /// Fenwick tree over `heights`: prefix sums in O(log n).
    tree: Vec<i64>,
    estimate: i32,
    /// The first row in view...
    anchor: usize,
    /// ...and how many pixels of it are above the viewport's top.
    offset: i32,
    viewport: i32,
    /// Stay at the bottom as rows are added or change size.
    stick: bool,
    /// The user moved the view: `stick` is decided anew at the next settle.
    moved: bool,
    jump: Option<(usize, RowAlign)>,
    /// With less content than fits, put it at the bottom (as chats do).
    align_bottom: bool,
    /// Set by `settle`.
    visible: Range<usize>,
    pad: i32,
}

impl ListModel {
    /// `estimate` is the assumed height of rows not measured yet; it only
    /// affects the scrollbar.
    pub fn new(estimate: i32) -> Self {
        Self {
            heights: Vec::new(),
            measured: Vec::new(),
            tree: vec![0],
            estimate: estimate.max(1),
            anchor: 0,
            offset: 0,
            viewport: 0,
            stick: false,
            moved: false,
            jump: None,
            align_bottom: false,
            visible: 0..0,
            pad: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.heights.len()
    }

    pub fn is_empty(&self) -> bool {
        self.heights.is_empty()
    }

    pub fn viewport(&self) -> i32 {
        self.viewport
    }

    pub fn set_viewport(&mut self, height: i32) {
        self.viewport = height.max(0);
    }

    pub fn set_align_bottom(&mut self, align_bottom: bool) {
        self.align_bottom = align_bottom;
    }

    /// Whether the view is at the bottom and follows it.
    pub fn is_at_bottom(&self) -> bool {
        self.stick
    }

    /// The first row in view and how much of it is hidden above.
    pub fn anchor(&self) -> (usize, i32) {
        (self.anchor, self.offset)
    }

    /// Rows in view, as of the last [`ListModel::settle`].
    pub fn visible(&self) -> Range<usize> {
        self.visible.clone()
    }

    /// Where the top of the first visible row is, relative to the
    /// viewport's top (zero or negative, or positive with `align_bottom`).
    pub fn first_row_y(&self) -> i32 {
        self.pad - self.offset
    }

    pub fn height(&self, row: usize) -> i32 {
        self.heights.get(row).copied().unwrap_or(0)
    }

    pub fn is_measured(&self, row: usize) -> bool {
        self.measured.get(row).copied().unwrap_or(false)
    }

    // ----- Fenwick tree -----

    fn rebuild(&mut self) {
        let n = self.heights.len();
        self.tree = vec![0; n + 1];
        for i in 1..=n {
            self.tree[i] += i64::from(self.heights[i - 1]);
            let parent = i + i.isolate_lowest_one();
            if parent <= n {
                self.tree[parent] += self.tree[i];
            }
        }
    }

    fn add(&mut self, row: usize, delta: i64) {
        let mut i = row + 1;
        while i < self.tree.len() {
            self.tree[i] += delta;
            i += i.isolate_lowest_one();
        }
    }

    /// Total height of the rows before `row`.
    pub fn top_of(&self, row: usize) -> i64 {
        let mut i = row.min(self.len());
        let mut sum = 0;
        while i > 0 {
            sum += self.tree[i];
            i -= i.isolate_lowest_one();
        }
        sum
    }

    pub fn total_height(&self) -> i64 {
        self.top_of(self.len())
    }

    /// The row containing pixel `y` of the content, and `y` within it.
    fn row_at(&self, y: i64) -> (usize, i32) {
        let n = self.len();
        if n == 0 {
            return (0, 0);
        }
        let mut position = 0;
        let mut remaining = y.max(0);
        let mut step = n.next_power_of_two();
        while step > 0 {
            let next = position + step;
            if next <= n && self.tree[next] <= remaining {
                position = next;
                remaining -= self.tree[next];
            }
            step >>= 1;
        }
        if position >= n {
            (n - 1, self.heights[n - 1])
        } else {
            (position, remaining as i32)
        }
    }

    /// Record a row's real height.
    pub fn set_height(&mut self, row: usize, height: i32) {
        if row >= self.len() {
            return;
        }
        let height = height.max(1);
        let delta = i64::from(height) - i64::from(self.heights[row]);
        self.heights[row] = height;
        self.measured[row] = true;
        if delta != 0 {
            self.add(row, delta);
        }
    }

    // ----- changes to the rows -----

    /// Replace all rows by `len` new ones, at the top.
    pub fn reset(&mut self, len: usize) {
        self.heights = vec![self.estimate; len];
        self.measured = vec![false; len];
        self.rebuild();
        self.anchor = 0;
        self.offset = 0;
        self.stick = false;
        self.moved = false;
        self.jump = None;
    }

    /// Rows were added at the end.
    pub fn append(&mut self, count: usize) {
        let estimate = self.estimate;
        self.heights.extend(std::iter::repeat_n(estimate, count));
        self.measured.extend(std::iter::repeat_n(false, count));
        self.rebuild();
    }

    /// Rows were added at the start ("load older messages"): what is on
    /// screen stays where it is.
    pub fn prepend(&mut self, count: usize) {
        let was_empty = self.is_empty();
        let estimate = self.estimate;
        self.heights.splice(0..0, std::iter::repeat_n(estimate, count));
        self.measured.splice(0..0, std::iter::repeat_n(false, count));
        self.rebuild();
        if !was_empty {
            self.anchor += count;
            if let Some((row, _)) = &mut self.jump {
                *row += count;
            }
        }
    }

    /// `count` rows were put in before row `at`, and what was at `at` and
    /// after it stays where it is on screen (older messages loaded under
    /// a date line that stays the first row).
    pub fn insert_before(&mut self, at: usize, count: usize) {
        let at = at.min(self.len());
        if count == 0 {
            return;
        }
        if self.anchor < at && at < self.len() && at <= self.visible.end {
            // The rows go in inside the view. Anchor on the first row that
            // keeps its place: its top is below the viewport's top by the
            // rows between (all in view, so their heights are known).
            let between = self.top_of(at) - self.top_of(self.anchor);
            self.offset = self.offset.saturating_sub(between.min(i64::from(i32::MAX)) as i32);
            self.anchor = at;
        }
        let was_empty = self.is_empty();
        let estimate = self.estimate;
        self.heights.splice(at..at, std::iter::repeat_n(estimate, count));
        self.measured.splice(at..at, std::iter::repeat_n(false, count));
        self.rebuild();
        if !was_empty {
            if self.anchor >= at {
                self.anchor += count;
            }
            if let Some((row, _)) = &mut self.jump {
                if *row >= at {
                    *row += count;
                }
            }
        }
    }

    /// A row was taken out.
    pub fn remove(&mut self, row: usize) {
        if row >= self.len() {
            return;
        }
        self.heights.remove(row);
        self.measured.remove(row);
        self.rebuild();
        if row < self.anchor {
            self.anchor -= 1;
        } else if row == self.anchor {
            self.offset = 0;
        }
    }

    /// A row was put in before `row`.
    pub fn insert(&mut self, row: usize) {
        let row = row.min(self.len());
        self.heights.insert(row, self.estimate);
        self.measured.insert(row, false);
        self.rebuild();
        if row <= self.anchor && self.len() > 1 {
            self.anchor += 1;
        }
    }

    /// A row's content changed: measure it again when it is next in view.
    pub fn invalidate(&mut self, row: usize) {
        if let Some(measured) = self.measured.get_mut(row) {
            *measured = false;
        }
    }

    /// Every row has to be measured again (the width changed). Known
    /// heights stay as estimates, so the scrollbar hardly moves.
    pub fn invalidate_all(&mut self) {
        self.measured.fill(false);
    }

    // ----- scrolling -----

    /// Move the content up by `dy` pixels (negative: down).
    pub fn scroll_by(&mut self, dy: i32) {
        // Walking row by row measures every row on the way, which is
        // right for the wheel and wrong for a leap: far moves go by the
        // estimated positions instead, like the scrollbar.
        if i64::from(dy).abs() > 4 * i64::from(self.viewport.max(1)) {
            self.scroll_to_offset(self.metrics().offset.saturating_add(i64::from(dy)));
            return;
        }
        self.offset = self.offset.saturating_add(dy);
        self.moved = true;
        self.jump = None;
    }

    pub fn scroll_to(&mut self, row: usize, align: RowAlign) {
        self.jump = Some((row, align));
        self.moved = true;
    }

    pub fn scroll_to_bottom(&mut self) {
        self.stick = true;
        self.moved = false;
        self.jump = None;
    }

    /// Scroll so that `offset` pixels of the (estimated) content are
    /// above the viewport: what dragging the scrollbar does.
    pub fn scroll_to_offset(&mut self, offset: i64) {
        let (row, within) = self.row_at(offset);
        self.anchor = row;
        self.offset = within;
        self.moved = true;
        self.jump = None;
    }

    /// For the scrollbar: estimated content height and position.
    pub fn metrics(&self) -> ScrollMetrics {
        ScrollMetrics {
            content: self.total_height(),
            viewport: i64::from(self.viewport),
            offset: self.top_of(self.anchor) + i64::from(self.offset),
        }
    }

    fn measured_height(&mut self, row: usize, measure: &mut dyn FnMut(usize) -> i32) -> i32 {
        if !self.measured[row] {
            let height = measure(row);
            self.set_height(row, height);
        }
        self.heights[row]
    }

    /// Bring the position within bounds and measure every row in view
    /// (through `measure`, only those not measured yet). Returns the rows
    /// in view. Call after any change, before reading positions.
    pub fn settle(&mut self, measure: &mut dyn FnMut(usize) -> i32) -> Range<usize> {
        let len = self.len();
        self.pad = 0;
        if len == 0 {
            self.anchor = 0;
            self.offset = 0;
            self.moved = false;
            self.jump = None;
            self.visible = 0..0;
            return 0..0;
        }
        self.anchor = self.anchor.min(len - 1);
        if let Some((row, align)) = self.jump.take() {
            self.anchor = row.min(len - 1);
            let height = self.measured_height(self.anchor, measure);
            self.offset = match align {
                RowAlign::Top => 0,
                RowAlign::Center => (height - self.viewport) / 2,
                RowAlign::Bottom => height - self.viewport,
            };
        } else if self.stick && !self.moved {
            self.anchor = len - 1;
            self.offset = self.measured_height(len - 1, measure) - self.viewport;
        }

        let mut end;
        let mut bottom;
        let mut pulled_back = false;
        loop {
            // Walk up while the anchor's top is below the viewport's top...
            while self.offset < 0 && self.anchor > 0 {
                self.anchor -= 1;
                self.offset += self.measured_height(self.anchor, measure);
            }
            if self.offset < 0 {
                self.offset = 0;
            }
            // ...and down while the anchor is wholly above it.
            while self.anchor + 1 < len && self.offset >= self.measured_height(self.anchor, measure) {
                self.offset -= self.heights[self.anchor];
                self.anchor += 1;
            }
            // Fill the viewport.
            end = self.anchor;
            bottom = -self.offset;
            while end < len && bottom < self.viewport {
                bottom += self.measured_height(end, measure);
                end += 1;
            }
            // Past the end: come back so the last row touches the bottom.
            if bottom < self.viewport && (self.anchor > 0 || self.offset > 0) && !pulled_back {
                self.offset -= self.viewport - bottom;
                pulled_back = true;
                continue;
            }
            break;
        }
        let at_bottom = end == len && bottom <= self.viewport;
        if self.moved {
            self.stick = at_bottom;
            self.moved = false;
        }
        if self.align_bottom && bottom < self.viewport {
            self.pad = self.viewport - bottom;
        }
        self.visible = self.anchor..end;
        self.visible.clone()
    }
}

type RowBuilder<M> = Box<dyn FnMut(usize) -> Box<dyn Widget<M>>>;
type ScrollCallback<M> = Box<dyn Fn(Range<usize>, bool) -> Option<M>>;

/// Rows this far outside the view keep their widgets, so that scrolling
/// back and forth a little does not rebuild them.
const KEEP_ROWS: usize = 12;
/// Height assumed for rows not seen yet, in logical pixels.
const ESTIMATED_ROW: f32 = 56.0;

/// A virtualised list. Rows are widgets made on demand by a builder
/// function; the application says how many rows there are and tells the
/// list when that changes.
pub struct VirtualList<M> {
    base: Base,
    model: ListModel,
    build: RowBuilder<M>,
    /// Widgets of the rows in or near view.
    rows: BTreeMap<usize, Box<dyn Widget<M>>>,
    /// Rows whose widget is laid out for the current width and theme.
    fresh: BTreeSet<usize>,
    width: i32,
    follow_bottom: bool,
    bar: Scrollbar,
    on_scroll: Option<ScrollCallback<M>>,
}

impl<M> std::fmt::Debug for VirtualList<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VirtualList")
            .field("len", &self.model.len())
            .field("visible", &self.model.visible())
            .field("realised", &self.rows.len())
            .finish()
    }
}

impl<M> VirtualList<M> {
    /// A list of `len` rows; `build` makes the widget of a row when it
    /// comes into view (and again after [`VirtualList::invalidate`]).
    pub fn new(len: usize, build: impl FnMut(usize) -> Box<dyn Widget<M>> + 'static) -> Self {
        let mut model = ListModel::new(ESTIMATED_ROW as i32);
        model.reset(len);
        Self {
            base: Base::default(),
            model,
            build: Box::new(build),
            rows: BTreeMap::new(),
            fresh: BTreeSet::new(),
            width: -1,
            follow_bottom: false,
            bar: Scrollbar::default(),
            on_scroll: None,
        }
    }

    /// Behave like a conversation: start at the bottom, stay there while
    /// rows are appended, and sit at the bottom when there are few rows.
    pub fn chat(mut self) -> Self {
        self.follow_bottom = true;
        self.model.set_align_bottom(true);
        self.model.scroll_to_bottom();
        self
    }

    /// Called when the user scrolls, with the rows in view and whether
    /// the view is at the bottom: to load older rows near the top, to
    /// mark messages read, to show a "jump to bottom" button.
    pub fn on_scroll(mut self, f: impl Fn(Range<usize>, bool) -> Option<M> + 'static) -> Self {
        self.on_scroll = Some(Box::new(f));
        self
    }

    pub fn len(&self) -> usize {
        self.model.len()
    }

    pub fn is_empty(&self) -> bool {
        self.model.is_empty()
    }

    /// Rows in view (as of the last layout).
    pub fn visible_rows(&self) -> Range<usize> {
        self.model.visible()
    }

    pub fn is_at_bottom(&self) -> bool {
        self.model.is_at_bottom()
    }

    /// Replace everything: `len` new rows.
    pub fn reset(&mut self, len: usize) {
        self.model.reset(len);
        self.rows.clear();
        self.fresh.clear();
        if self.follow_bottom {
            self.model.scroll_to_bottom();
        }
    }

    /// `count` rows were added at the end.
    pub fn append(&mut self, count: usize) {
        self.model.append(count);
    }

    /// `count` rows were added at the start; the view does not move.
    pub fn prepend(&mut self, count: usize) {
        self.model.prepend(count);
        self.rows = std::mem::take(&mut self.rows).into_iter().map(|(i, row)| (i + count, row)).collect();
        self.fresh = std::mem::take(&mut self.fresh).into_iter().map(|i| i + count).collect();
    }

    /// `count` rows were put in before row `at`; the rows from `at` on
    /// do not move on screen.
    pub fn insert_before(&mut self, at: usize, count: usize) {
        self.model.insert_before(at, count);
        let shift = |i: usize| if i >= at { i + count } else { i };
        self.rows = std::mem::take(&mut self.rows).into_iter().map(|(i, w)| (shift(i), w)).collect();
        self.fresh = std::mem::take(&mut self.fresh).into_iter().map(shift).collect();
    }

    /// Row `row` was removed.
    pub fn remove(&mut self, row: usize) {
        self.model.remove(row);
        let shift = |i: usize| if i > row { i - 1 } else { i };
        self.rows.remove(&row);
        self.fresh.remove(&row);
        self.rows = std::mem::take(&mut self.rows).into_iter().map(|(i, w)| (shift(i), w)).collect();
        self.fresh = std::mem::take(&mut self.fresh).into_iter().map(shift).collect();
    }

    /// The content of `row` changed: build its widget again.
    pub fn invalidate(&mut self, row: usize) {
        self.model.invalidate(row);
        self.rows.remove(&row);
        self.fresh.remove(&row);
    }

    /// Every row changed.
    pub fn invalidate_all(&mut self) {
        self.model.invalidate_all();
        self.rows.clear();
        self.fresh.clear();
    }

    pub fn scroll_to(&mut self, row: usize, align: RowAlign) {
        self.model.scroll_to(row, align);
    }

    pub fn scroll_to_bottom(&mut self) {
        self.model.scroll_to_bottom();
    }

    /// Scroll by a part of the viewport's height (`1.0`: one page down).
    pub fn scroll_pages(&mut self, pages: f32) {
        self.model.scroll_by((self.model.viewport() as f32 * pages) as i32);
    }

    /// Build, measure and position the rows in view. `origin` is the
    /// list's top-left corner in the coordinates rows are placed in.
    fn sync(&mut self, cx: &mut LayoutCx<'_>, origin: (i32, i32), size: Size) {
        let width = (size.w - Scrollbar::width(cx.theme)).max(0);
        if width != self.width {
            self.width = width;
            self.model.invalidate_all();
            self.fresh.clear();
        }
        self.model.set_viewport(size.h);
        let row_bc = Constraints::fixed_width(width);
        let mut visible = 0..0;
        // Heights known to the model may belong to rows whose widgets
        // were dropped since; building them can change the heights, so
        // settle again until nothing changes (twice is the rule).
        for _ in 0..4 {
            visible = self.model.settle(&mut |row| {
                layout_row(&mut self.rows, &mut self.fresh, &mut self.build, cx, row_bc, row)
            });
            let mut changed = false;
            for row in visible.clone() {
                if !self.fresh.contains(&row) {
                    let height = layout_row(&mut self.rows, &mut self.fresh, &mut self.build, cx, row_bc, row);
                    changed |= height.max(1) != self.model.height(row);
                    self.model.set_height(row, height);
                }
            }
            if !changed {
                break;
            }
        }
        let mut y = origin.1 + self.model.first_row_y();
        for row in visible.clone() {
            if let Some(widget) = self.rows.get_mut(&row) {
                place(&mut **widget, origin.0, y);
            }
            y += self.model.height(row);
        }
        let keep = visible.start.saturating_sub(KEEP_ROWS)..visible.end.saturating_add(KEEP_ROWS);
        self.rows.retain(|row, _| keep.contains(row));
        self.fresh.retain(|row| keep.contains(row));
    }

    fn after_scroll(&mut self, cx: &mut EventCx<'_, M>) {
        let rect = self.base.rect;
        self.sync(&mut cx.layout_cx(), (rect.x, rect.y), rect.size());
        cx.request_paint(rect);
        if let Some(on_scroll) = &self.on_scroll {
            if let Some(message) = on_scroll(self.model.visible(), self.model.is_at_bottom()) {
                cx.emit(message);
            }
        }
    }

    fn rows_area(&self) -> Rect {
        self.base.rect
    }
}

/// Make sure row `row` has a widget laid out for the current width, and
/// return its height.
fn layout_row<M>(
    rows: &mut BTreeMap<usize, Box<dyn Widget<M>>>,
    fresh: &mut BTreeSet<usize>,
    build: &mut RowBuilder<M>,
    cx: &mut LayoutCx<'_>,
    bc: Constraints,
    row: usize,
) -> i32 {
    let widget = rows.entry(row).or_insert_with(|| build(row));
    fresh.insert(row);
    measure(&mut **widget, cx, bc).h
}

impl<M: 'static> Widget<M> for VirtualList<M> {
    fn base(&self) -> &Base {
        &self.base
    }

    fn base_mut(&mut self) -> &mut Base {
        &mut self.base
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_>, bc: Constraints) -> Size {
        // A list fills the room it is given; unbounded room makes no
        // sense for it, so it then takes a modest default.
        let fallback = Size::new(cx.theme.px(320.0), cx.theme.px(400.0));
        let size = Size::new(
            if bc.is_width_bounded() { bc.max.w } else { fallback.w.max(bc.min.w) },
            if bc.is_height_bounded() { bc.max.h } else { fallback.h.max(bc.min.h) },
        );
        // The theme or fonts may have changed: lay every row out afresh.
        // Their widgets cache what is expensive.
        self.fresh.clear();
        self.model.invalidate_all();
        self.sync(cx, (0, 0), size);
        size
    }

    fn paint(&mut self, cx: &mut PaintCx<'_, '_>) {
        let rect = self.base.rect;
        cx.canvas.push_clip(rect);
        for row in self.model.visible() {
            if let Some(widget) = self.rows.get_mut(&row) {
                cx.child(&mut **widget);
            }
        }
        self.bar.paint(cx, rect, self.model.metrics());
        cx.canvas.pop_clip();
    }

    fn event(&mut self, cx: &mut EventCx<'_, M>, event: &Event) -> bool {
        let metrics = self.model.metrics();
        if let Some(offset) = self.bar.event(self.base.id, cx, event, self.rows_area(), metrics) {
            if offset != metrics.offset {
                self.model.scroll_to_offset(offset);
                self.after_scroll(cx);
            }
            return true;
        }
        match event {
            Event::Wheel { dy, .. } => {
                if route_to_children(self, cx, event) {
                    return true;
                }
                let before = self.model.anchor();
                self.model.scroll_by(*dy as i32);
                self.after_scroll(cx);
                // At either end the wheel is left to an outer scroller.
                before != self.model.anchor()
            }
            Event::Key(key) if !key.mods.alt && !key.mods.logo => {
                let page = (self.model.viewport() * 9 / 10).max(1);
                match (key.key, key.mods.ctrl) {
                    (Key::PageUp, false) => self.model.scroll_by(-page),
                    (Key::PageDown, false) => self.model.scroll_by(page),
                    (Key::Home, true) => self.model.scroll_to(0, RowAlign::Top),
                    (Key::End, true) => {
                        self.model.scroll_to(self.model.len().saturating_sub(1), RowAlign::Bottom)
                    }
                    _ => return false,
                }
                self.after_scroll(cx);
                true
            }
            _ => route_to_children(self, cx, event),
        }
    }

    /// Only the rows in view: widgets kept in reserve beyond it are not
    /// part of the tree.
    fn for_each_child(&mut self, f: &mut dyn FnMut(&mut dyn Widget<M>)) {
        for row in self.model.visible() {
            if let Some(widget) = self.rows.get_mut(&row) {
                f(&mut **widget);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rows of height 10, 20, 30, 10, 20, 30...
    fn h(row: usize) -> i32 {
        10 * (row % 3 + 1) as i32
    }

    fn model(len: usize, viewport: i32) -> ListModel {
        let mut m = ListModel::new(50);
        m.reset(len);
        m.set_viewport(viewport);
        m
    }

    /// Top of each visible row relative to the viewport.
    fn tops(m: &ListModel) -> Vec<(usize, i32)> {
        let mut y = m.first_row_y();
        m.visible()
            .map(|row| {
                let top = y;
                y += m.height(row);
                (row, top)
            })
            .collect()
    }

    #[test]
    fn rows_inserted_under_a_first_row_do_not_move_what_follows() {
        // Row 0 (a date line) is at the top; ten rows go in after it.
        let mut m = model(20, 100);
        m.settle(&mut h);
        m.scroll_by(5);
        m.settle(&mut h);
        let before = tops(&m);
        assert_eq!(before[1], (1, 5));
        m.insert_before(1, 10);
        m.settle(&mut |row| if row == 0 { 10 } else if row <= 10 { 40 } else { h(row - 10) });
        let after = tops(&m);
        // What was row 1 is row 11 now, at the same place.
        assert!(after.contains(&(11, 5)), "{after:?}");
        // Inserting further down than the view leaves it alone as well.
        let seen = tops(&m);
        m.insert_before(28, 3);
        m.settle(&mut |_| 40);
        assert_eq!(tops(&m)[..2], seen[..2]);
    }

    #[test]
    fn measures_only_what_is_in_view() {
        let mut m = model(100_000, 100);
        let mut calls = Vec::new();
        let visible = m.settle(&mut |row| {
            calls.push(row);
            h(row)
        });
        // 10 + 20 + 30 + 10 + 20 = 90, the sixth row reaches 120.
        assert_eq!(visible, 0..6);
        assert_eq!(calls, [0, 1, 2, 3, 4, 5]);
        assert_eq!(tops(&m), [(0, 0), (1, 10), (2, 30), (3, 60), (4, 70), (5, 90)]);
        // Nothing is measured twice.
        m.settle(&mut |_| panic!("already measured"));
        assert_eq!(m.total_height(), 120 + 99_994 * 50, "the rest is estimated");
    }

    #[test]
    fn scrolls_by_pixels_and_clamps_at_both_ends() {
        let mut m = model(9, 50); // heights 10 20 30 10 20 30 10 20 30 = 180
        m.settle(&mut h);
        m.scroll_by(25);
        m.settle(&mut h);
        assert_eq!(m.anchor(), (1, 15));
        assert_eq!(tops(&m)[0], (1, -15));
        m.scroll_by(-1000);
        m.settle(&mut h);
        assert_eq!(m.anchor(), (0, 0));
        assert!(!m.is_at_bottom());
        m.scroll_by(1000);
        m.settle(&mut h);
        // The last row's bottom is at the viewport's bottom.
        assert_eq!(m.anchor(), (7, 0));
        assert_eq!(tops(&m).last(), Some(&(8, 20)));
        assert!(m.is_at_bottom());
        m.scroll_by(-1);
        m.settle(&mut h);
        assert!(!m.is_at_bottom());
        assert_eq!(m.anchor(), (6, 9));
        // With every row measured the scrollbar's numbers are exact.
        m.scroll_by(-1000);
        for _ in 0..20 {
            m.settle(&mut h);
            m.scroll_by(15);
        }
        m.settle(&mut h);
        assert_eq!(m.metrics(), ScrollMetrics { content: 180, viewport: 50, offset: 130 });
    }

    #[test]
    fn content_shorter_than_the_viewport() {
        let mut m = model(2, 100);
        m.scroll_by(40);
        m.settle(&mut h);
        assert_eq!(tops(&m), [(0, 0), (1, 10)], "nothing to scroll");
        assert!(m.is_at_bottom());
        m.set_align_bottom(true);
        m.settle(&mut h);
        assert_eq!(tops(&m), [(0, 70), (1, 80)], "sits at the bottom like a chat");

        let mut empty = model(0, 100);
        empty.scroll_by(10);
        assert_eq!(empty.settle(&mut |_| panic!("no rows")), 0..0);
        assert_eq!(empty.metrics(), ScrollMetrics { content: 0, viewport: 100, offset: 0 });
    }

    #[test]
    fn sticks_to_the_bottom_while_rows_arrive() {
        let mut m = model(9, 50);
        m.scroll_to_bottom();
        m.settle(&mut h);
        assert!(m.is_at_bottom());
        assert_eq!(tops(&m).last(), Some(&(8, 20)));
        m.append(1); // row 9, height 10
        m.settle(&mut h);
        assert_eq!(tops(&m).last(), Some(&(9, 40)), "the new row is in view at the bottom");
        assert!(m.is_at_bottom());

        // The last row grows (an image arrived): still at the bottom.
        m.invalidate(9);
        m.settle(&mut |row| if row == 9 { 45 } else { h(row) });
        assert_eq!(tops(&m).last(), Some(&(9, 5)));

        // After scrolling up, new rows do not move the view.
        m.scroll_by(-30);
        m.settle(&mut h);
        assert!(!m.is_at_bottom());
        let before = tops(&m);
        m.append(5);
        m.settle(&mut h);
        assert_eq!(tops(&m)[..before.len()], before[..]);
        assert!(!m.is_at_bottom());
    }

    #[test]
    fn prepending_keeps_the_view_still() {
        let mut m = model(9, 50);
        m.scroll_by(25);
        m.settle(&mut h);
        let before = tops(&m);
        // Older rows are loaded above. Their heights differ from the
        // estimate, which must not matter.
        m.prepend(30);
        let shifted = |row: usize| if row < 30 { 77 } else { h(row - 30) };
        m.settle(&mut { shifted });
        let after: Vec<(usize, i32)> = tops(&m).into_iter().map(|(row, y)| (row - 30, y)).collect();
        assert_eq!(after, before);
        // Scrolling up from here walks into the new rows smoothly.
        m.scroll_by(-40);
        m.settle(&mut { shifted });
        assert_eq!(m.anchor(), (29, 62), "15 + 10 of the old first row, then 15 into the new last one");

        // Prepending to an empty list starts at the top.
        let mut empty = model(0, 50);
        empty.prepend(3);
        empty.settle(&mut h);
        assert_eq!(empty.anchor(), (0, 0));
    }

    #[test]
    fn rows_resizing_above_the_view_do_not_move_it() {
        let mut m = model(9, 50);
        m.scroll_by(75);
        m.settle(&mut h);
        let before = tops(&m);
        m.invalidate(0);
        m.set_height(0, 500);
        m.settle(&mut h);
        assert_eq!(tops(&m), before);
        assert_eq!(m.metrics().offset, 75 + 490);
    }

    #[test]
    fn jumps_to_rows() {
        let mut m = model(1000, 100);
        m.scroll_to(500, RowAlign::Top);
        m.settle(&mut h);
        assert_eq!(m.anchor(), (500, 0));
        // h(500) = 30: centred means 35 above and below.
        m.scroll_to(500, RowAlign::Center);
        m.settle(&mut h);
        assert!(tops(&m).contains(&(500, 35)));
        m.scroll_to(500, RowAlign::Bottom);
        m.settle(&mut h);
        assert_eq!(tops(&m).last(), Some(&(500, 70)));
        // Out of range: the last row.
        m.scroll_to(usize::MAX, RowAlign::Top);
        m.settle(&mut h);
        assert_eq!(tops(&m).last().unwrap().0, 999);
        assert!(m.is_at_bottom());
        // Row 0 cannot be centred: the top wins.
        m.scroll_to(0, RowAlign::Center);
        m.settle(&mut h);
        assert_eq!(m.anchor(), (0, 0));
    }

    #[test]
    fn removal_and_insertion_keep_the_anchor_row() {
        let mut m = model(9, 50);
        m.scroll_by(35);
        m.settle(&mut h);
        assert_eq!(m.anchor(), (2, 5));
        m.remove(0);
        assert_eq!(m.anchor(), (1, 5));
        m.insert(0);
        assert_eq!(m.anchor(), (2, 5));
        m.remove(2);
        assert_eq!(m.anchor(), (2, 0), "the anchor row itself went: the next one takes its place");
        m.remove(999);
        assert_eq!(m.len(), 8);
        for _ in 0..8 {
            m.remove(0);
        }
        assert_eq!(m.settle(&mut h), 0..0);
    }

    #[test]
    fn scrollbar_offsets_map_to_rows() {
        let mut m = model(100_000, 100);
        m.settle(&mut h);
        m.scroll_to_offset(m.total_height() / 2);
        let visible = m.settle(&mut h);
        assert!((49_990..50_010).contains(&visible.start), "{visible:?}");
        m.scroll_to_offset(i64::MAX);
        m.settle(&mut h);
        assert!(m.is_at_bottom());
        assert_eq!(m.visible().end, 100_000);
        m.scroll_to_offset(-50);
        m.settle(&mut h);
        assert_eq!(m.anchor(), (0, 0));
    }

    #[test]
    fn prefix_sums_agree_with_a_plain_loop() {
        let mut m = model(257, 10);
        for row in (0..257).step_by(3) {
            m.set_height(row, h(row) + row as i32);
        }
        m.remove(100);
        m.insert(5);
        m.prepend(3);
        m.append(2);
        let mut sum = 0i64;
        for row in 0..m.len() {
            assert_eq!(m.top_of(row), sum, "row {row}");
            assert_eq!(m.row_at(sum), (row, 0));
            assert_eq!(m.row_at(sum + i64::from(m.height(row)) - 1), (row, m.height(row) - 1));
            sum += i64::from(m.height(row));
        }
        assert_eq!(m.total_height(), sum);
    }

    #[test]
    fn a_hundred_thousand_rows_stay_fast() {
        let mut m = model(100_000, 800);
        let mut measured = 0usize;
        let mut count = |row: usize| {
            measured += 1;
            h(row) + 20
        };
        m.scroll_to_bottom();
        m.settle(&mut count);
        let started = std::time::Instant::now();
        // A long drag of the wheel upwards, then jumps all over.
        for _ in 0..2000 {
            m.scroll_by(-120);
            m.settle(&mut count);
        }
        for step in 0..1000 {
            m.scroll_to((step * 7919) % 100_000, RowAlign::Center);
            m.settle(&mut count);
        }
        m.prepend(50);
        m.settle(&mut count);
        let elapsed = started.elapsed();
        // Each settle touches a screenful of rows, whatever the total.
        assert!(measured < 60_000, "{measured} rows measured");
        assert!(elapsed.as_millis() < 500, "{elapsed:?}");
    }

    #[test]
    fn zero_height_viewport_and_rows_do_not_hang() {
        let mut m = model(10, 0);
        assert_eq!(m.settle(&mut |_| 0), 0..0);
        m.set_viewport(30);
        m.scroll_by(i32::MAX);
        let visible = m.settle(&mut |_| 0);
        // Rows of no height count as one pixel.
        assert_eq!(visible, 0..10);
        m.scroll_by(i32::MIN);
        m.settle(&mut |_| -5);
        assert_eq!(m.anchor(), (0, 0));
    }
}
