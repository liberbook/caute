//! Widgets that follow the key mode while they are on screen: the parts
//! of the main screen that are built once (the chat list's numbers, the
//! search row, the composer) but look different with vim keys.
//!
//! They read the shell's key-mode cell (`Shared::keys`) when they are laid
//! out and painted; they hold no key-mode state of their own and never
//! change it.

use std::cell::Cell;
use std::rc::Rc;

use sx_presentation::KeyMode;
use sx_ui::draw::Size;
use sx_ui::{measure, place, visit, Base, Constraints, LayoutCx, PaintCx, TextInput, Widget};

use crate::msg::{Msg, COMPOSER};
use crate::view::W;

/// One of two children: the one for the key mode in use.
pub struct ByKeys {
    base: Base,
    standard: W,
    vim: W,
    keys: Rc<Cell<KeyMode>>,
}

impl std::fmt::Debug for ByKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ByKeys").field("keys", &self.keys.get()).finish_non_exhaustive()
    }
}

impl ByKeys {
    pub fn new(standard: W, vim: W, keys: &Rc<Cell<KeyMode>>) -> Self {
        Self { base: Base::default(), standard, vim, keys: Rc::clone(keys) }
    }

    fn current(&mut self) -> &mut W {
        match self.keys.get() {
            KeyMode::Vim => &mut self.vim,
            KeyMode::Standard => &mut self.standard,
        }
    }
}

impl Widget<Msg> for ByKeys {
    fn base(&self) -> &Base {
        &self.base
    }

    fn base_mut(&mut self) -> &mut Base {
        &mut self.base
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_>, bc: Constraints) -> Size {
        let child = self.current();
        let size = measure(&mut **child, cx, bc);
        place(&mut **child, 0, 0);
        size
    }

    fn paint(&mut self, cx: &mut PaintCx<'_, '_>) {
        cx.child(&mut **self.current());
    }

    fn for_each_child(&mut self, f: &mut dyn FnMut(&mut dyn Widget<Msg>)) {
        f(&mut **self.current());
    }
}

/// The composer's place in vim's NORMAL mode: while the field is not
/// focused and empty, the `hint` (press i to write…) is painted in its
/// place. Pointer input still goes to the composer, so a click writes.
pub struct VimPrompt {
    base: Base,
    composer: W,
    hint: W,
    keys: Rc<Cell<KeyMode>>,
}

impl std::fmt::Debug for VimPrompt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VimPrompt").field("keys", &self.keys.get()).finish_non_exhaustive()
    }
}

impl VimPrompt {
    pub fn new(composer: W, hint: W, keys: &Rc<Cell<KeyMode>>) -> Self {
        Self { base: Base::default(), composer, hint, keys: Rc::clone(keys) }
    }

    /// The field is there and empty (a closed composer has none).
    fn empty_field(&mut self) -> bool {
        let mut empty = false;
        visit(&mut *self.composer, COMPOSER, &mut |widget| {
            if let Some(field) = widget.as_any_mut().downcast_mut::<TextInput<Msg>>() {
                empty = field.text().is_empty();
            }
        });
        empty
    }
}

impl Widget<Msg> for VimPrompt {
    fn base(&self) -> &Base {
        &self.base
    }

    fn base_mut(&mut self) -> &mut Base {
        &mut self.base
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_>, bc: Constraints) -> Size {
        let size = measure(&mut *self.composer, cx, bc);
        place(&mut *self.composer, 0, 0);
        measure(&mut *self.hint, cx, Constraints::tight(size));
        place(&mut *self.hint, 0, 0);
        size
    }

    fn paint(&mut self, cx: &mut PaintCx<'_, '_>) {
        let normal = self.keys.get() == KeyMode::Vim && cx.state.focus != Some(COMPOSER) && self.empty_field();
        if normal {
            // The hint is not among the children a move of this widget
            // reaches: put it where the composer is now.
            let at = self.composer.base().rect;
            place(&mut *self.hint, at.x, at.y);
            cx.child(&mut *self.hint);
        } else {
            cx.child(&mut *self.composer);
        }
    }

    fn for_each_child(&mut self, f: &mut dyn FnMut(&mut dyn Widget<Msg>)) {
        f(&mut *self.composer);
    }
}
