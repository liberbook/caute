//! A local widget: a child on a rounded fill with a 2 px edge along its
//! start, as the design marks the current chat and the current message
//! (`border-inline-start: 2px solid accent` on the band).
//!
//! Pure drawing; it takes its paints from the caller and decides nothing.

use caute_ui::draw::{Rect, Size};
use caute_ui::{measure, place, Base, Constraints, LayoutCx, Paint, PaintCx, Widget};

use crate::msg::Msg;
use crate::view::W;

/// The width of the edge, logical pixels; every row keeps it (transparent
/// when unmarked) so that rows line up.
pub const EDGE: f32 = 2.0;

pub struct Edged {
    base: Base,
    child: W,
    fill: Paint,
    edge: Paint,
    /// Corner radius, logical pixels (scaled by the theme's corner factor,
    /// as panels are).
    radius: f32,
}

impl std::fmt::Debug for Edged {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Edged").field("fill", &self.fill).field("edge", &self.edge).finish_non_exhaustive()
    }
}

impl Edged {
    pub fn new(child: W, fill: Paint, edge: Paint, radius: f32) -> Self {
        Self { base: Base::default(), child, fill, edge, radius }
    }
}

impl Widget<Msg> for Edged {
    fn base(&self) -> &Base {
        &self.base
    }

    fn base_mut(&mut self) -> &mut Base {
        &mut self.base
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_>, bc: Constraints) -> Size {
        let edge = cx.theme.px(EDGE);
        let inner = Constraints {
            min: Size::new((bc.min.w - edge).max(0), bc.min.h),
            max: Size::new((bc.max.w - edge).max(0), bc.max.h),
        };
        let size = measure(&mut *self.child, cx, inner);
        place(&mut *self.child, edge, 0);
        Size::new(size.w + edge, size.h)
    }

    fn paint(&mut self, cx: &mut PaintCx<'_, '_>) {
        let rect = self.base.rect;
        let radius = cx.theme.pxf(self.radius) * cx.theme.corners;
        if let Some(fill) = self.fill.resolve(cx.theme) {
            cx.canvas.fill_rounded(rect, radius, fill);
        }
        if let Some(edge) = self.edge.resolve(cx.theme) {
            let bar = Rect::new(rect.x, rect.y, cx.theme.px(EDGE), rect.h);
            cx.canvas.fill_rounded(bar, cx.theme.pxf(1.0), edge);
        }
        cx.child(&mut *self.child);
    }

    fn for_each_child(&mut self, f: &mut dyn FnMut(&mut dyn Widget<Msg>)) {
        f(&mut *self.child);
    }
}
