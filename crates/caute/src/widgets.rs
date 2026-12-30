//! Two small widgets the toolkit does not have: one that reports a press
//! on its way to the child, and the two panes that become one in a narrow
//! window.

use std::cell::Cell;
use std::rc::Rc;

use caute_ui::draw::{Rect, Size};
use caute_ui::{
    measure, place, route_to_children, Base, Constraints, Cursor, Event, EventCx, LayoutCx, PaintCx, PointerButton,
    Widget,
};

/// Tells the application that the pointer went down inside, and lets the
/// child have the press as well (a text field that takes the focus).
pub struct Watch<M> {
    base: Base,
    child: Box<dyn Widget<M>>,
    on_press: Box<dyn Fn() -> M>,
}

impl<M> std::fmt::Debug for Watch<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Watch").field("rect", &self.base.rect).finish_non_exhaustive()
    }
}

impl<M> Watch<M> {
    pub fn new(child: impl Widget<M> + 'static, on_press: impl Fn() -> M + 'static) -> Self {
        Self { base: Base::default(), child: Box::new(child), on_press: Box::new(on_press) }
    }
}

impl<M: 'static> Widget<M> for Watch<M> {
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

    fn event(&mut self, cx: &mut EventCx<'_, M>, event: &Event) -> bool {
        if matches!(event, Event::PointerDown { .. }) {
            cx.emit((self.on_press)());
        }
        route_to_children(self, cx, event)
    }

    fn for_each_child(&mut self, f: &mut dyn FnMut(&mut dyn Widget<M>)) {
        f(&mut *self.child);
    }
}

/// Below this width (logical pixels) the window shows one pane.
pub const NARROW: f32 = 620.0;
const GRIP: f32 = 4.0;
const MIN_LIST: f32 = 220.0;
const MIN_CONVERSATION: f32 = 340.0;

/// What the panes and the widgets inside them agree on.
#[derive(Debug, Default)]
pub struct PaneState {
    /// The window is too narrow for both panes (set during layout).
    pub narrow: Cell<bool>,
    /// In a narrow window: show the conversation rather than the list.
    pub show_conversation: Cell<bool>,
}

/// The chat list beside the conversation, with a divider to drag; in a
/// narrow window, one of the two.
pub struct Panes<M> {
    base: Base,
    list: Box<dyn Widget<M>>,
    conversation: Box<dyn Widget<M>>,
    /// Width of the list in logical pixels.
    position: f32,
    state: Rc<PaneState>,
    drag: Option<i32>,
    on_resize: Box<dyn Fn(f32) -> M>,
    /// The list is this many cells of the character grid wide (and cannot
    /// be dragged), not `position` logical pixels.
    cells: Option<u16>,
}

impl<M> std::fmt::Debug for Panes<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Panes").field("position", &self.position).field("state", &self.state).finish_non_exhaustive()
    }
}

impl<M> Panes<M> {
    pub fn new(
        list: impl Widget<M> + 'static,
        conversation: impl Widget<M> + 'static,
        position: f32,
        state: Rc<PaneState>,
        on_resize: impl Fn(f32) -> M + 'static,
    ) -> Self {
        Self {
            base: Base::default(),
            list: Box::new(list),
            conversation: Box::new(conversation),
            position,
            state,
            drag: None,
            on_resize: Box::new(on_resize),
            cells: None,
        }
    }

    /// A list `cells` cells of the theme's character grid wide.
    #[must_use]
    pub fn cells(mut self, cells: u16) -> Self {
        self.cells = Some(cells);
        self
    }

    fn divider(&self) -> Rect {
        let list = self.list.base().rect;
        Rect::new(list.right(), self.base.rect.y, self.conversation.base().rect.x - list.right(), self.base.rect.h)
    }

    fn narrow(&self) -> bool {
        self.state.narrow.get()
    }
}

impl<M: 'static> Widget<M> for Panes<M> {
    fn base(&self) -> &Base {
        &self.base
    }

    fn base_mut(&mut self) -> &mut Base {
        &mut self.base
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_>, bc: Constraints) -> Size {
        let size = bc.max;
        let narrow = size.w < cx.theme.px(NARROW);
        // Set before the children are laid out: they show a back button by it.
        self.state.narrow.set(narrow);
        if narrow {
            let (shown, hidden) = if self.state.show_conversation.get() {
                (&mut self.conversation, &mut self.list)
            } else {
                (&mut self.list, &mut self.conversation)
            };
            measure(&mut **shown, cx, Constraints::tight(size));
            place(&mut **shown, 0, 0);
            // Laid out (its list keeps its place) but put out of sight.
            measure(&mut **hidden, cx, Constraints::tight(size));
            place(&mut **hidden, -2 * size.w - 16, 0);
            return size;
        }
        let line = cx.theme.px(1.0).max(1);
        let least = cx.theme.px(MIN_LIST);
        let most = (size.w - cx.theme.px(MIN_CONVERSATION)).max(least);
        let width = match self.cells {
            Some(cells) => (caute_ui::grid_cell(cx.fonts, cx.theme) * f32::from(cells)).round() as i32,
            None => cx.theme.px(self.position),
        }
        .clamp(least, most);
        measure(&mut *self.list, cx, Constraints::tight(Size::new(width, size.h)));
        place(&mut *self.list, 0, 0);
        let rest = (size.w - width - line).max(0);
        measure(&mut *self.conversation, cx, Constraints::tight(Size::new(rest, size.h)));
        place(&mut *self.conversation, width + line, 0);
        size
    }

    fn paint(&mut self, cx: &mut PaintCx<'_, '_>) {
        if self.narrow() {
            if self.state.show_conversation.get() {
                cx.child(&mut *self.conversation);
            } else {
                cx.child(&mut *self.list);
            }
            return;
        }
        cx.child(&mut *self.list);
        cx.child(&mut *self.conversation);
        cx.canvas.fill_rect(self.divider(), cx.theme.border);
    }

    fn event(&mut self, cx: &mut EventCx<'_, M>, event: &Event) -> bool {
        if self.narrow() {
            return route_to_children(self, cx, event);
        }
        let id = self.base.id;
        let grip = self.divider().inset_xy(-cx.theme.px(GRIP), 0);
        match event {
            Event::PointerMove { pos, .. } if self.drag.is_some() => {
                let offset = self.drag.unwrap_or(0);
                self.position = (pos.x - offset - self.base.rect.x) as f32 / cx.theme.scale.max(0.1);
                cx.set_cursor(Cursor::ResizeHorizontal);
                cx.request_layout();
                true
            }
            Event::PointerMove { pos, .. } if self.cells.is_none() && grip.contains(*pos) => {
                cx.set_hot(id);
                cx.set_cursor(Cursor::ResizeHorizontal);
                true
            }
            Event::PointerDown { pos, button: PointerButton::Left, .. } if self.cells.is_none() && grip.contains(*pos) => {
                self.drag = Some(pos.x - self.divider().x);
                cx.capture_pointer(id);
                true
            }
            Event::PointerUp { button: PointerButton::Left, .. } if self.drag.take().is_some() => {
                // What was asked for may be more than the window allows.
                self.position = self.list.base().rect.w as f32 / cx.theme.scale.max(0.1);
                cx.emit((self.on_resize)(self.position));
                true
            }
            Event::PointerLeave => true,
            _ => route_to_children(self, cx, event),
        }
    }

    fn for_each_child(&mut self, f: &mut dyn FnMut(&mut dyn Widget<M>)) {
        // Both, also when one is out of sight in a narrow window: it is
        // still found by id and kept up to date, and being placed outside
        // the window it gets no pointer events.
        f(&mut *self.list);
        f(&mut *self.conversation);
    }
}

/// Shows its child only while the window is narrow (the back button of
/// the conversation); otherwise it takes no room.
pub struct NarrowOnly<M> {
    base: Base,
    child: Box<dyn Widget<M>>,
    state: Rc<PaneState>,
}

impl<M> std::fmt::Debug for NarrowOnly<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NarrowOnly").field("state", &self.state).finish_non_exhaustive()
    }
}

impl<M> NarrowOnly<M> {
    pub fn new(child: impl Widget<M> + 'static, state: Rc<PaneState>) -> Self {
        Self { base: Base::default(), child: Box::new(child), state }
    }
}

impl<M: 'static> Widget<M> for NarrowOnly<M> {
    fn base(&self) -> &Base {
        &self.base
    }

    fn base_mut(&mut self) -> &mut Base {
        &mut self.base
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_>, bc: Constraints) -> Size {
        if !self.state.narrow.get() {
            self.child.base_mut().rect = Rect::ZERO;
            return Size::ZERO;
        }
        let size = measure(&mut *self.child, cx, bc.loosen());
        place(&mut *self.child, 0, 0);
        size
    }

    fn paint(&mut self, cx: &mut PaintCx<'_, '_>) {
        if self.state.narrow.get() {
            cx.child(&mut *self.child);
        }
    }

    fn for_each_child(&mut self, f: &mut dyn FnMut(&mut dyn Widget<M>)) {
        if self.state.narrow.get() {
            f(&mut *self.child);
        }
    }
}
