//! Two small local wrappers: [`FitOrHide`] shows its child at the end of
//! the room it is given, or not at all when it does not fit (the key hints
//! of the status bar in a narrow window, as the design's media query drops
//! them); [`Inert`] draws its child but leaves the pointer to what is
//! around it (styled words inside a clickable action).
//!
//! Pure layout and routing; they decide nothing about what the child says.

use sx_ui::draw::Size;
use sx_ui::{measure, place, Base, Constraints, Event, EventCx, LayoutCx, PaintCx, Widget, UNBOUNDED};

use crate::msg::Msg;
use crate::view::W;

pub struct FitOrHide {
    base: Base,
    child: W,
    shown: bool,
}

impl std::fmt::Debug for FitOrHide {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FitOrHide").field("shown", &self.shown).finish_non_exhaustive()
    }
}

impl FitOrHide {
    pub fn new(child: W) -> Self {
        Self { base: Base::default(), child, shown: true }
    }
}

impl Widget<Msg> for FitOrHide {
    fn base(&self) -> &Base {
        &self.base
    }

    fn base_mut(&mut self) -> &mut Base {
        &mut self.base
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_>, bc: Constraints) -> Size {
        let free = Constraints::loose(Size::new(UNBOUNDED, bc.max.h));
        let natural = measure(&mut *self.child, cx, free);
        self.shown = natural.w <= bc.max.w;
        if !self.shown {
            return Size::new(bc.max.w, 0);
        }
        place(&mut *self.child, bc.max.w - natural.w, 0);
        Size::new(bc.max.w, natural.h)
    }

    fn paint(&mut self, cx: &mut PaintCx<'_, '_>) {
        if self.shown {
            cx.child(&mut *self.child);
        }
    }

    fn for_each_child(&mut self, f: &mut dyn FnMut(&mut dyn Widget<Msg>)) {
        if self.shown {
            f(&mut *self.child);
        }
    }
}

/// Its child, painted, but deaf to input: a rich text would take the
/// pointer from the pressable around it.
pub struct Inert {
    base: Base,
    child: W,
}

impl std::fmt::Debug for Inert {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Inert").finish_non_exhaustive()
    }
}

impl Inert {
    pub fn new(child: W) -> Self {
        Self { base: Base::default(), child }
    }
}

impl Widget<Msg> for Inert {
    fn base(&self) -> &Base {
        &self.base
    }

    fn base_mut(&mut self) -> &mut Base {
        &mut self.base
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_>, bc: Constraints) -> Size {
        let size = measure(&mut *self.child, cx, bc);
        place(&mut *self.child, 0, 0);
        size
    }

    fn paint(&mut self, cx: &mut PaintCx<'_, '_>) {
        cx.child(&mut *self.child);
    }

    fn event(&mut self, _cx: &mut EventCx<'_, Msg>, _event: &Event) -> bool {
        false
    }

    fn for_each_child(&mut self, f: &mut dyn FnMut(&mut dyn Widget<Msg>)) {
        f(&mut *self.child);
    }
}
