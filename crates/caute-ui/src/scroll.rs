//! A scrollbar (shared by everything that scrolls) and a scroll area
//! around one child.

use caute_draw::{Rect, Size};

use crate::core::{
    measure, place, route_to_children, Base, Constraints, Event, EventCx, Id, Key, LayoutCx, PaintCx,
    PointerButton, Widget, UNBOUNDED,
};

/// Width of the bar and least length of its thumb, in logical pixels.
const BAR_WIDTH: f32 = 10.0;
const MIN_THUMB: f32 = 28.0;
/// Pixels per wheel notch are decided by the host; this is the step of
/// one arrow-less "line" for keyboard scrolling, in logical pixels.
const PAGE_OVERLAP: f32 = 40.0;

/// What a scrollbar shows: all in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScrollMetrics {
    pub content: i64,
    pub viewport: i64,
    pub offset: i64,
}

impl ScrollMetrics {
    pub fn max_offset(&self) -> i64 {
        (self.content - self.viewport).max(0)
    }
}

/// Position and length of the thumb along a track of `track` pixels, or
/// `None` when everything fits and no bar is needed.
pub fn thumb_geometry(track: i32, metrics: ScrollMetrics, min_thumb: i32) -> Option<(i32, i32)> {
    let max_offset = metrics.max_offset();
    if max_offset == 0 || track <= 0 || metrics.content <= 0 {
        return None;
    }
    let length = (i64::from(track) * metrics.viewport / metrics.content).clamp(i64::from(min_thumb.min(track)), i64::from(track));
    let travel = i64::from(track) - length;
    let position = travel * metrics.offset.clamp(0, max_offset) / max_offset;
    Some((position as i32, length as i32))
}

/// The scroll offset that puts the thumb's start at `position`.
pub fn offset_for_thumb(track: i32, metrics: ScrollMetrics, min_thumb: i32, position: i32) -> i64 {
    let Some((_, length)) = thumb_geometry(track, metrics, min_thumb) else {
        return 0;
    };
    let travel = i64::from(track - length);
    if travel <= 0 {
        return 0;
    }
    (i64::from(position).clamp(0, travel) * metrics.max_offset() + travel / 2) / travel
}

/// A vertical scrollbar at the right edge of some area. Not a widget of
/// its own: the scrolling widget owns one and passes events through it.
#[derive(Debug, Default)]
pub struct Scrollbar {
    /// While dragging: pointer offset from the thumb's top.
    grab: Option<i32>,
    hovered: bool,
}

impl Scrollbar {
    /// Width taken at the right edge, in physical pixels.
    pub fn width(theme: &caute_draw::Theme) -> i32 {
        theme.px(BAR_WIDTH)
    }

    fn track(area: Rect, theme: &caute_draw::Theme) -> Rect {
        let width = Self::width(theme);
        Rect::new(area.right() - width, area.y, width, area.h)
    }

    fn thumb(area: Rect, metrics: ScrollMetrics, theme: &caute_draw::Theme) -> Option<Rect> {
        let track = Self::track(area, theme);
        let (position, length) = thumb_geometry(track.h, metrics, theme.px(MIN_THUMB))?;
        Some(Rect::new(track.x, track.y + position, track.w, length))
    }

    pub fn is_dragging(&self) -> bool {
        self.grab.is_some()
    }

    /// Handle a pointer event for the bar of `area`. `Some(offset)` means
    /// the event was the bar's; the offset is where to scroll to (it may
    /// equal the current one).
    pub fn event<M>(
        &mut self,
        owner: Id,
        cx: &mut EventCx<'_, M>,
        event: &Event,
        area: Rect,
        metrics: ScrollMetrics,
    ) -> Option<i64> {
        let track = Self::track(area, cx.theme);
        let thumb = Self::thumb(area, metrics, cx.theme)?;
        let min_thumb = cx.theme.px(MIN_THUMB);
        match event {
            Event::PointerMove { pos, .. } => {
                if let Some(grab) = self.grab {
                    return Some(offset_for_thumb(track.h, metrics, min_thumb, pos.y - grab - track.y));
                }
                let over = track.contains(*pos);
                if over != self.hovered {
                    self.hovered = over;
                    cx.request_paint(track);
                }
                if over {
                    cx.set_hot(owner);
                    return Some(metrics.offset);
                }
                None
            }
            Event::PointerDown { pos, button: PointerButton::Left, .. } if track.contains(*pos) => {
                if thumb.contains(*pos) {
                    self.grab = Some(pos.y - thumb.y);
                    cx.capture_pointer(owner);
                    cx.request_paint(track);
                    Some(metrics.offset)
                } else if pos.y < thumb.y {
                    Some((metrics.offset - metrics.viewport).max(0))
                } else {
                    Some((metrics.offset + metrics.viewport).min(metrics.max_offset()))
                }
            }
            Event::PointerUp { .. } if self.grab.is_some() => {
                self.grab = None;
                cx.request_paint(track);
                Some(metrics.offset)
            }
            Event::PointerLeave if self.hovered => {
                self.hovered = false;
                cx.request_paint(track);
                None
            }
            _ => None,
        }
    }

    pub fn paint(&self, cx: &mut PaintCx<'_, '_>, area: Rect, metrics: ScrollMetrics) {
        let Some(thumb) = Self::thumb(area, metrics, cx.theme) else {
            return;
        };
        let active = self.hovered || self.grab.is_some();
        // Slim until the pointer comes near, like most desktop bars.
        let inset = if active { cx.theme.px(2.0) } else { cx.theme.px(3.0) };
        let bar = Rect::new(thumb.x + inset, thumb.y + inset, thumb.w - 2 * inset, thumb.h - 2 * inset);
        let alpha = if self.grab.is_some() { 200 } else if self.hovered { 150 } else { 90 };
        cx.canvas.fill_rounded_alpha(bar, bar.w as f32 / 2.0, cx.theme.muted, alpha);
    }
}

/// One child, taller than the area it is shown in, moved by the wheel,
/// the scrollbar and the paging keys.
pub struct ScrollArea<M> {
    base: Base,
    child: Box<dyn Widget<M>>,
    offset: i32,
    content: i32,
    bar: Scrollbar,
}

impl<M> std::fmt::Debug for ScrollArea<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScrollArea").field("offset", &self.offset).field("content", &self.content).finish()
    }
}

impl<M> ScrollArea<M> {
    pub fn new(child: impl Widget<M> + 'static) -> Self {
        Self { base: Base::default(), child: Box::new(child), offset: 0, content: 0, bar: Scrollbar::default() }
    }

    /// How far the content is scrolled, in physical pixels.
    pub fn offset(&self) -> i32 {
        self.offset
    }

    pub fn set_offset(&mut self, offset: i32) {
        self.offset = offset.max(0);
    }

    fn metrics(&self) -> ScrollMetrics {
        ScrollMetrics {
            content: i64::from(self.content),
            viewport: i64::from(self.base.rect.h),
            offset: i64::from(self.offset),
        }
    }

    fn scroll_to(&mut self, cx: &mut EventCx<'_, M>, offset: i64) -> bool {
        let offset = offset.clamp(0, self.metrics().max_offset()) as i32;
        if offset == self.offset {
            return false;
        }
        self.offset = offset;
        place(&mut *self.child, self.base.rect.x, self.base.rect.y - offset);
        cx.request_paint(self.base.rect);
        true
    }
}

impl<M: 'static> Widget<M> for ScrollArea<M> {
    fn base(&self) -> &Base {
        &self.base
    }

    fn base_mut(&mut self) -> &mut Base {
        &mut self.base
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_>, bc: Constraints) -> Size {
        let bar = Scrollbar::width(cx.theme);
        let width = if bc.is_width_bounded() { bc.max.w } else { bc.min.w };
        let child_bc = Constraints {
            min: Size::new((width - bar).max(0), 0),
            max: Size::new(if bc.is_width_bounded() { (width - bar).max(0) } else { UNBOUNDED }, UNBOUNDED),
        };
        let child = measure(&mut *self.child, cx, child_bc);
        self.content = child.h;
        let size = bc.constrain(Size::new(child.w + bar, child.h));
        self.offset = self.offset.clamp(0, (self.content - size.h).max(0));
        place(&mut *self.child, 0, -self.offset);
        size
    }

    fn paint(&mut self, cx: &mut PaintCx<'_, '_>) {
        cx.canvas.push_clip(self.base.rect);
        cx.child(&mut *self.child);
        self.bar.paint(cx, self.base.rect, self.metrics());
        cx.canvas.pop_clip();
    }

    fn event(&mut self, cx: &mut EventCx<'_, M>, event: &Event) -> bool {
        let metrics = self.metrics();
        if let Some(offset) = self.bar.event(self.base.id, cx, event, self.base.rect, metrics) {
            self.scroll_to(cx, offset);
            return true;
        }
        match event {
            Event::Wheel { dy, .. } => {
                // Something scrollable inside gets the wheel first.
                route_to_children(self, cx, event) || self.scroll_to(cx, metrics.offset + *dy as i64)
            }
            Event::Key(key) if !key.mods.is_command() => {
                let page = (metrics.viewport - i64::from(cx.theme.px(PAGE_OVERLAP))).max(1);
                let target = match key.key {
                    Key::PageUp => metrics.offset - page,
                    Key::PageDown => metrics.offset + page,
                    Key::Home => 0,
                    Key::End => metrics.max_offset(),
                    _ => return false,
                };
                self.scroll_to(cx, target)
            }
            _ => route_to_children(self, cx, event),
        }
    }

    fn for_each_child(&mut self, f: &mut dyn FnMut(&mut dyn Widget<M>)) {
        f(&mut *self.child);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metrics(content: i64, viewport: i64, offset: i64) -> ScrollMetrics {
        ScrollMetrics { content, viewport, offset }
    }

    #[test]
    fn thumb_covers_the_visible_share() {
        assert_eq!(thumb_geometry(100, metrics(1000, 100, 0), 10), Some((0, 10)));
        assert_eq!(thumb_geometry(100, metrics(1000, 100, 900), 10), Some((90, 10)));
        assert_eq!(thumb_geometry(100, metrics(1000, 100, 450), 10), Some((45, 10)));
        assert_eq!(thumb_geometry(100, metrics(200, 100, 50), 10), Some((25, 50)));
        // Everything fits: no bar.
        assert_eq!(thumb_geometry(100, metrics(100, 100, 0), 10), None);
        assert_eq!(thumb_geometry(100, metrics(50, 100, 0), 10), None);
        assert_eq!(thumb_geometry(0, metrics(1000, 100, 0), 10), None);
    }

    #[test]
    fn thumb_has_a_least_size_and_stays_on_the_track() {
        // A million pixels of content: the thumb would be a hairline.
        let m = metrics(1_000_000, 100, 0);
        assert_eq!(thumb_geometry(100, m, 20), Some((0, 20)));
        assert_eq!(thumb_geometry(100, metrics(1_000_000, 100, 999_900), 20), Some((80, 20)));
        // Offsets out of range are clamped.
        assert_eq!(thumb_geometry(100, metrics(1000, 100, 99_999), 10), Some((90, 10)));
        assert_eq!(thumb_geometry(100, metrics(1000, 100, -5), 10), Some((0, 10)));
        // A track shorter than the least thumb.
        assert_eq!(thumb_geometry(8, m, 20), Some((0, 8)));
    }

    #[test]
    fn dragging_the_thumb_maps_back_to_offsets() {
        let m = metrics(1000, 100, 0);
        assert_eq!(offset_for_thumb(100, m, 10, 0), 0);
        assert_eq!(offset_for_thumb(100, m, 10, 90), 900);
        assert_eq!(offset_for_thumb(100, m, 10, 45), 450);
        assert_eq!(offset_for_thumb(100, m, 10, 500), 900);
        assert_eq!(offset_for_thumb(100, m, 10, -20), 0);
        // Round trip through the geometry.
        for offset in [0, 100, 333, 900] {
            let (position, _) = thumb_geometry(100, metrics(1000, 100, offset), 10).unwrap();
            let back = offset_for_thumb(100, m, 10, position);
            assert!((back - offset).abs() <= 10, "{offset} -> {position} -> {back}");
        }
        assert_eq!(offset_for_thumb(100, metrics(50, 100, 0), 10, 30), 0);
    }
}
