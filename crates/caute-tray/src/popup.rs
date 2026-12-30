//! The menu of the XEmbed icon: an XEmbed tray has no menus of its own, so
//! the items are laid out and drawn here, into plain `0x00RRGGBB` pixels.

use caute_draw::{Canvas, Color, FontBackend, Point, Rect, TextLayout, TextOptions, TextStyle, Theme};

use crate::model::{ItemKind, MenuItem};

/// A menu laid out at a display scale.
#[derive(Debug, Clone)]
pub(crate) struct Popup {
    pub items: Vec<MenuItem>,
    /// Top and height of each item, in pixels.
    rows: Vec<(i32, i32)>,
    pub width: i32,
    pub height: i32,
    scale: f32,
}

const ITEM_HEIGHT: f32 = 28.0;
const SEPARATOR_HEIGHT: f32 = 9.0;
const PAD_X: f32 = 12.0;
const CHECK_SPACE: f32 = 24.0;
const MIN_WIDTH: f32 = 200.0;
const FONT_PX: f32 = 14.0;

fn px(value: f32, scale: f32) -> i32 {
    (value * scale).round() as i32
}

impl Popup {
    pub(crate) fn new(items: Vec<MenuItem>, scale: f32, fonts: &dyn FontBackend) -> Self {
        let style = TextStyle::new(FONT_PX * scale);
        let widest = items
            .iter()
            .filter(|item| item.kind != ItemKind::Separator)
            .map(|item| {
                let spans = [caute_draw::Span { end: item.label.len(), style }];
                TextLayout::new(fonts, &item.label, &spans, &TextOptions::single_line(f32::INFINITY)).width()
            })
            .fold(0.0f32, f32::max);
        let width = (widest.ceil() as i32 + px(2.0 * PAD_X + CHECK_SPACE, scale)).max(px(MIN_WIDTH, scale));
        let border = px(1.0, scale).max(1);
        let mut top = border + px(4.0, scale);
        let mut rows = Vec::with_capacity(items.len());
        for item in &items {
            let height = px(if item.kind == ItemKind::Separator { SEPARATOR_HEIGHT } else { ITEM_HEIGHT }, scale);
            rows.push((top, height));
            top += height;
        }
        let height = top + px(4.0, scale) + border;
        Self { items, rows, width, height, scale }
    }

    /// The item under a point of the popup that can be chosen.
    pub(crate) fn hit(&self, x: i32, y: i32) -> Option<usize> {
        if x < 0 || x >= self.width {
            return None;
        }
        let index = self.rows.iter().position(|(top, height)| y >= *top && y < top + height)?;
        let item = &self.items[index];
        (item.enabled && item.kind != ItemKind::Separator && item.action.is_some()).then_some(index)
    }

    /// The item a key press moves the highlight to: the next (or previous)
    /// one that can be chosen, from `from` (none: from the edge), wrapping.
    pub(crate) fn step(&self, from: Option<usize>, down: bool) -> Option<usize> {
        let count = self.items.len();
        let choosable = |index: usize| {
            let item = &self.items[index];
            item.enabled && item.kind != ItemKind::Separator && item.action.is_some()
        };
        let mut at = from;
        for _ in 0..count {
            let next = match (at, down) {
                (None, true) => 0,
                (None, false) => count.checked_sub(1)?,
                (Some(index), true) => (index + 1) % count,
                (Some(index), false) => (index + count - 1) % count,
            };
            if choosable(next) {
                return Some(next);
            }
            at = Some(next);
        }
        None
    }

    /// The popup's pixels, `0x00RRGGBB`, with `hover` highlighted.
    pub(crate) fn paint(&self, fonts: &dyn FontBackend, theme: &Theme, hover: Option<usize>) -> Vec<u32> {
        let (w, h) = (self.width.max(1) as u32, self.height.max(1) as u32);
        let mut pixels = vec![0u32; (w * h) as usize];
        let Some(mut canvas) = Canvas::new(&mut pixels, w, h) else {
            return pixels;
        };
        let s = self.scale;
        let border = px(1.0, s).max(1);
        canvas.fill_rect(Rect::new(0, 0, self.width, self.height), theme.border);
        canvas.fill_rect(Rect::new(border, border, self.width - 2 * border, self.height - 2 * border), theme.surface);
        for (index, (item, (top, height))) in self.items.iter().zip(&self.rows).enumerate() {
            if item.kind == ItemKind::Separator {
                canvas.fill_rect(Rect::new(px(PAD_X, s), top + height / 2, self.width - 2 * px(PAD_X, s), border), theme.border);
                continue;
            }
            if hover == Some(index) {
                canvas.fill_rect(Rect::new(border, *top, self.width - 2 * border, *height), theme.surface_hover);
            }
            if let ItemKind::Check(checked) = item.kind {
                let side = px(14.0, s);
                let x = px(PAD_X, s);
                let y = top + (height - side) / 2;
                canvas.fill_rounded(Rect::new(x, y, side, side), 3.0 * s, theme.muted);
                let inset = px(1.5, s).max(1);
                let inner = Rect::new(x + inset, y + inset, side - 2 * inset, side - 2 * inset);
                canvas.fill_rounded(inner, 2.0 * s, if checked { theme.accent } else { theme.surface });
                if checked {
                    let dot = Rect::new(x + side / 2 - px(3.0, s), y + side / 2 - px(3.0, s), px(6.0, s), px(6.0, s));
                    canvas.fill_rounded(dot, 3.0 * s, theme.on_accent);
                }
            }
            let color: Color = if item.enabled && item.action.is_some() { theme.text } else { theme.muted };
            let style = TextStyle::new(FONT_PX * s);
            let spans = [caute_draw::Span { end: item.label.len(), style }];
            let max = (self.width - px(2.0 * PAD_X + CHECK_SPACE, s)) as f32;
            let layout = TextLayout::new(fonts, &item.label, &spans, &TextOptions::single_line(max));
            let origin = Point::new(px(PAD_X + CHECK_SPACE, s), top + (height - layout.height()) / 2);
            layout.paint(&mut canvas, fonts, &item.label, &spans, origin, color);
        }
        pixels
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::menu;
    use crate::TrayState;

    #[test]
    fn items_are_hit_where_they_are_drawn() {
        let fonts = caute_draw::FixedFonts;
        let state = TrayState { window_visible: true, unread: 2, ..TrayState::default() };
        let popup = Popup::new(menu(&state), 1.0, &fonts);
        assert!(popup.width >= 200 && popup.height > 4 * 28);
        let center = |index: usize| popup.rows[index].0 + popup.rows[index].1 / 2;
        assert_eq!(popup.hit(20, center(0)), Some(0));
        assert_eq!(popup.hit(20, center(1)), None, "the unread line cannot be chosen");
        assert_eq!(popup.hit(20, center(2)), None, "nor a separator");
        assert_eq!(popup.hit(20, center(5)), Some(5));
        assert_eq!(popup.hit(-1, center(0)), None);
        assert_eq!(popup.hit(20, popup.height + 3), None);
        let pixels = popup.paint(&fonts, &Theme::light(), Some(0));
        assert_eq!(pixels.len(), (popup.width * popup.height) as usize);
        let hover = Theme::light().surface_hover.to_pixel();
        assert_eq!(pixels[(center(0) * popup.width + 4) as usize] & 0xFF_FFFF, hover & 0xFF_FFFF);
        // Keys walk the items that can be chosen, round the ends.
        assert_eq!(popup.step(None, true), Some(0));
        assert_eq!(popup.step(Some(0), true), popup.step(Some(2), true));
        assert_eq!(popup.step(Some(0), false), popup.step(None, false));
        let dark = popup.paint(&fonts, &Theme::dark(), None);
        assert_eq!(dark[(center(0) * popup.width + 4) as usize] & 0xFF_FFFF, Theme::dark().surface.to_pixel() & 0xFF_FFFF);
        let doubled = Popup::new(menu(&state), 2.0, &fonts);
        assert!(doubled.height >= 2 * popup.height - 4);
    }
}
