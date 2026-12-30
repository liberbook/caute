//! The windowless heart of the toolkit: owns the widget tree and the
//! layers above it, routes events, tracks focus, hover and damage, and
//! paints into any canvas. The window host and the test harness are thin
//! shells around this.

use std::rc::Rc;
use std::time::{Duration, Instant};

use caute_draw::{Canvas, FontBackend, ImageCache, Point, Rect, Size, Theme};

use crate::clipboard::Clipboard;
use crate::core::{
    collect_focusable, measure, place, visit, visit_path, Anchor, Constraints, Cursor, Event, EventCx, Id, Key,
    LayerKind, LayoutCx, Mods, Outbox, PaintCx, UiState, Widget,
};
use crate::icons::IconCache;
use crate::tip::Tips;

/// Decoded pictures are kept up to this many bytes.
const IMAGE_CACHE_BYTES: usize = 32 * 1024 * 1024;

/// How far outside its rectangle a layer may draw (its shadow), in
/// logical pixels: this much around it is repainted when it closes.
pub(crate) const SHADOW_REACH: f32 = 5.0;

/// Identifies an open layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LayerId(u64);

struct Layer<M> {
    id: LayerId,
    kind: LayerKind,
    anchor: Anchor,
    widget: Box<dyn Widget<M>>,
    /// What had the focus before a modal layer took it.
    saved_focus: Option<Id>,
    expires: Option<Instant>,
}

pub struct Ui<M> {
    root: Box<dyn Widget<M>>,
    layers: Vec<Layer<M>>,
    fonts: Rc<dyn FontBackend>,
    images: ImageCache,
    icons: IconCache,
    clipboard: Box<dyn Clipboard>,
    theme: Theme,
    size: Size,
    state: UiState,
    now: Instant,
    needs_layout: bool,
    damage: Rect,
    cursor: Cursor,
    timers: Vec<(Id, Instant)>,
    ime: Option<Rect>,
    messages: Vec<M>,
    hot_request: Option<Id>,
    rest_request: Option<(Id, Rect)>,
    tips: Tips<M>,
    next_layer: u64,
}

impl<M> std::fmt::Debug for Ui<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ui")
            .field("size", &self.size)
            .field("state", &self.state)
            .field("layers", &self.layers.len())
            .field("damage", &self.damage)
            .finish_non_exhaustive()
    }
}

impl<M: 'static> Ui<M> {
    pub fn new(
        root: Box<dyn Widget<M>>,
        theme: Theme,
        fonts: Rc<dyn FontBackend>,
        clipboard: Box<dyn Clipboard>,
    ) -> Self {
        Self {
            root,
            layers: Vec::new(),
            fonts,
            images: ImageCache::new(IMAGE_CACHE_BYTES),
            icons: IconCache::default(),
            clipboard,
            theme,
            size: Size::ZERO,
            state: UiState { window_focused: true, ..UiState::default() },
            now: Instant::now(),
            needs_layout: true,
            damage: Rect::ZERO,
            cursor: Cursor::Default,
            timers: Vec::new(),
            ime: None,
            messages: Vec::new(),
            hot_request: None,
            rest_request: None,
            tips: Tips::default(),
            next_layer: 1,
        }
    }

    // ----- state the host reads -----

    pub fn size(&self) -> Size {
        self.size
    }

    pub fn theme(&self) -> &Theme {
        &self.theme
    }

    pub fn fonts(&self) -> &Rc<dyn FontBackend> {
        &self.fonts
    }

    pub fn images(&self) -> &ImageCache {
        &self.images
    }

    pub fn state(&self) -> UiState {
        self.state
    }

    pub fn cursor(&self) -> Cursor {
        self.cursor
    }

    /// Where text is being entered, for the input method; `None` when no
    /// text widget has the focus.
    pub fn ime_area(&self) -> Option<Rect> {
        self.ime
    }

    /// Whether anything has to be painted.
    pub fn needs_paint(&self) -> bool {
        self.needs_layout || !self.damage.is_empty()
    }

    /// Messages emitted by widgets since the last call.
    pub fn take_messages(&mut self) -> Vec<M> {
        std::mem::take(&mut self.messages)
    }

    pub fn clipboard(&mut self) -> &mut dyn Clipboard {
        &mut *self.clipboard
    }

    // ----- changes from the application -----

    pub fn set_root(&mut self, root: Box<dyn Widget<M>>) {
        self.root = root;
        self.state.hot = None;
        self.state.active = None;
        self.rest_nowhere();
        // The focused widget may be gone with the old tree.
        if self.state.focus.is_some_and(|focus| !self.contains(focus)) {
            self.state.focus = None;
            self.ime = None;
        }
        self.request_layout();
    }

    pub fn set_theme(&mut self, theme: Theme) {
        if self.theme != theme {
            self.theme = theme;
            self.request_layout();
        }
    }

    pub fn resize(&mut self, size: Size) {
        if self.size != size {
            self.size = size;
            self.request_layout();
        }
    }

    pub fn request_layout(&mut self) {
        self.needs_layout = true;
    }

    /// Repaint everything at the next [`Ui::paint`] (the window's buffer
    /// was lost, for instance).
    pub fn invalidate(&mut self) {
        self.damage = Rect::from_size(self.size);
    }

    /// Change the widget with the given id. `T` is its concrete type.
    /// Returns `None` if there is no such widget or it is of another type.
    /// The tree is laid out again afterwards.
    pub fn with<T: Widget<M> + 'static, R>(&mut self, id: Id, f: impl FnOnce(&mut T) -> R) -> Option<R> {
        let mut f = Some(f);
        let mut result = None;
        let mut apply = |widget: &mut dyn Widget<M>| {
            if let (Some(target), Some(f)) = (widget.as_any_mut().downcast_mut::<T>(), f.take()) {
                result = Some(f(target));
            }
        };
        let found = visit(&mut *self.root, id, &mut apply)
            || self.layers.iter_mut().any(|layer| visit(&mut *layer.widget, id, &mut apply));
        if found {
            self.request_layout();
        }
        result
    }

    /// [`Ui::with`] for a change that leaves every size as it is: the widget
    /// is painted again when `f` returns true, and nothing is laid out.
    pub fn repaint_with<T: Widget<M> + 'static>(&mut self, id: Id, f: impl FnOnce(&mut T) -> bool) {
        let mut f = Some(f);
        let mut damage = Rect::ZERO;
        let mut apply = |widget: &mut dyn Widget<M>| {
            let rect = widget.base().rect;
            if let (Some(target), Some(f)) = (widget.as_any_mut().downcast_mut::<T>(), f.take()) {
                if f(target) {
                    damage = rect;
                }
            }
        };
        let _ = visit(&mut *self.root, id, &mut apply)
            || self.layers.iter_mut().any(|layer| visit(&mut *layer.widget, id, &mut apply));
        self.damage = self.damage.union(damage);
    }

    /// Ask the widget with the given id where something in it is, after a
    /// layout: `f` also gets what measuring needs.
    pub fn locate<T: Widget<M> + 'static, R>(&mut self, id: Id, f: impl FnOnce(&mut T, &LayoutCx<'_>) -> R) -> Option<R> {
        self.ensure_layout();
        let cx = LayoutCx { fonts: &*self.fonts, theme: &self.theme };
        let (mut f, mut result) = (Some(f), None);
        let mut apply = |widget: &mut dyn Widget<M>| {
            if let (Some(target), Some(f)) = (widget.as_any_mut().downcast_mut::<T>(), f.take()) {
                result = Some(f(target, &cx));
            }
        };
        let _ = visit(&mut *self.root, id, &mut apply)
            || self.layers.iter_mut().any(|layer| visit(&mut *layer.widget, id, &mut apply));
        result
    }

    /// Look at the widget with the given id without changing it: nothing
    /// is laid out or painted again afterwards. `T` is its concrete type.
    pub fn read<T: Widget<M> + 'static, R>(&mut self, id: Id, f: impl FnOnce(&T) -> R) -> Option<R> {
        let mut f = Some(f);
        let mut result = None;
        let mut apply = |widget: &mut dyn Widget<M>| {
            if let (Some(target), Some(f)) = (widget.as_any_mut().downcast_mut::<T>(), f.take()) {
                result = Some(f(target));
            }
        };
        let _ = visit(&mut *self.root, id, &mut apply)
            || self.layers.iter_mut().any(|layer| visit(&mut *layer.widget, id, &mut apply));
        result
    }

    /// Whether a widget with this id is in the tree or in a layer.
    /// Where `needle` is shown in a text (a label or rich text) of the
    /// window or its layers, top layer first, in physical pixels (the
    /// first line of the first match). For tests and tools that drive
    /// the window by what it shows, as a person would.
    pub fn find_text(&mut self, needle: &str) -> Option<Rect> {
        self.layout_now();
        fn walk<M: 'static>(widget: &mut dyn Widget<M>, needle: &str) -> Option<Rect> {
            let any = widget.as_any_mut();
            if let Some(label) = any.downcast_ref::<crate::text::Label>() {
                if let Some(rect) = label.find(needle) {
                    return Some(rect);
                }
            } else if let Some(rich) = any.downcast_ref::<crate::text::RichText<M>>() {
                if let Some(rect) = rich.find(needle) {
                    return Some(rect);
                }
            } else if let Some(button) = any.downcast_ref::<crate::controls::Button<M>>() {
                if button.label().contains(needle) {
                    return Some(Widget::<M>::base(button).rect);
                }
            }
            let mut found = None;
            widget.for_each_child(&mut |child| {
                if found.is_none() {
                    found = walk(child, needle);
                }
            });
            found
        }
        for layer in self.layers.iter_mut().rev() {
            if let Some(rect) = walk(&mut *layer.widget, needle) {
                return Some(rect);
            }
        }
        walk(&mut *self.root, needle)
    }

    pub fn contains(&mut self, id: Id) -> bool {
        visit(&mut *self.root, id, &mut |_| {})
            || self.layers.iter_mut().any(|layer| visit(&mut *layer.widget, id, &mut |_| {}))
    }

    pub fn focus(&mut self, id: Option<Id>) {
        self.set_focus(id, false);
    }

    // ----- layers -----

    /// Put a widget above the main tree. See [`LayerKind`] for how each
    /// kind behaves.
    pub fn open_layer(&mut self, kind: LayerKind, anchor: Anchor, widget: Box<dyn Widget<M>>) -> LayerId {
        let id = LayerId(self.next_layer);
        self.next_layer += 1;
        let saved_focus = self.state.focus;
        self.layers.push(Layer { id, kind, anchor, widget, saved_focus, expires: None });
        if kind == LayerKind::Modal {
            let mut ids = Vec::new();
            if let Some(layer) = self.layers.last_mut() {
                collect_focusable(&mut *layer.widget, &mut ids);
            }
            self.set_focus(ids.first().copied(), false);
        }
        // Whatever was under the pointer is covered now.
        self.set_hot(None);
        self.rest_nowhere();
        self.request_layout();
        id
    }

    /// Show a layer for a limited time (a notice).
    pub fn open_notice(&mut self, widget: Box<dyn Widget<M>>, duration: Duration) -> LayerId {
        let id = self.open_layer(LayerKind::Notice, Anchor::Bottom, widget);
        if let Some(layer) = self.layers.last_mut() {
            layer.expires = Some(self.now + duration);
        }
        id
    }

    pub fn close_layer(&mut self, id: LayerId) {
        if let Some(index) = self.layers.iter().position(|layer| layer.id == id) {
            self.close_layer_at(index);
        }
    }

    /// Close the topmost menu or dialog. Returns whether there was one.
    pub fn close_top_layer(&mut self) -> bool {
        match self.layers.iter().rposition(|layer| layer.kind != LayerKind::Notice) {
            Some(index) => {
                self.close_layer_at(index);
                true
            }
            None => false,
        }
    }

    /// Whether the layer is still open (a menu closes by itself when the
    /// user clicks beside it or presses Esc).
    pub fn has_layer(&self, id: LayerId) -> bool {
        self.layers.iter().any(|layer| layer.id == id)
    }

    /// Where the topmost layer is, as last laid out.
    pub fn top_layer_rect(&self) -> Option<Rect> {
        self.layers.last().map(|layer| layer.widget.base().rect)
    }

    pub fn layer_count(&self) -> usize {
        self.layers.len()
    }

    fn close_layer_at(&mut self, index: usize) {
        let layer = self.layers.remove(index);
        if layer.kind == LayerKind::Modal {
            let previous = layer.saved_focus.filter(|id| self.contains(*id));
            self.set_focus(previous, false);
        }
        self.state.active = None;
        // A menu or dialog draws a shadow a little outside its box.
        let reach = self.theme.px(SHADOW_REACH);
        self.damage = self.damage.union(layer.widget.base().rect.inset(-reach));
        if layer.kind == LayerKind::Modal {
            self.invalidate();
        }
    }

    // ----- words beside the pointer -----

    /// Show `text` in a small box beside what the pointer rests on, in the
    /// place of what is said there now. Does nothing while the pointer rests
    /// on nothing, so an answer that comes late may simply be passed on.
    /// The box goes away by itself (see [`crate::EventCx::rest_on`]).
    pub fn show_tip(&mut self, text: &str) {
        let mut cx = LayoutCx { fonts: &*self.fonts, theme: &self.theme };
        let damage = self.tips.show(text, &mut cx, self.size);
        self.damage = self.damage.union(damage);
    }

    /// Take the box away; the pointer goes on resting.
    pub fn hide_tip(&mut self) {
        let damage = self.tips.hide();
        self.damage = self.damage.union(damage);
    }

    /// The user went on to something else: the box goes, and stays away
    /// until the pointer has been elsewhere. Input that reaches
    /// [`Ui::handle`] does this by itself.
    pub fn dismiss_tip(&mut self) {
        let damage = self.tips.dismiss();
        self.damage = self.damage.union(damage);
    }

    /// Whether the pointer rests on something ([`Event::PointerRest`] was
    /// sent, and nothing has happened since).
    pub fn pointer_rests(&self) -> bool {
        self.tips.rests()
    }

    /// What is shown beside the pointer, and where.
    pub fn tip(&self) -> Option<(&str, Rect)> {
        self.tips.shown()
    }

    fn rest_nowhere(&mut self) {
        let damage = self.tips.point(None, self.now);
        self.damage = self.damage.union(damage);
    }

    /// The pointer has stayed for a moment. What it was on may have changed
    /// or moved since, so it is looked at again.
    fn settle_pointer(&mut self) {
        if self.state.active.is_some() {
            return self.rest_nowhere();
        }
        self.handle(&Event::PointerMove { pos: self.state.pointer, mods: Mods::NONE });
        if let Some(owner) = self.tips.settle() {
            self.dispatch_to(owner, &Event::PointerRest);
        }
    }

    // ----- time -----

    /// Tell the toolkit what time it is. Call before handling events;
    /// nothing in here reads the clock on its own, so tests control time.
    pub fn set_now(&mut self, now: Instant) {
        self.now = now;
    }

    pub fn now(&self) -> Instant {
        self.now
    }

    /// Deliver [`Event::Timer`] to the widget `id` after `delay`, from
    /// outside the widgets; as [`crate::EventCx::request_timer`], one
    /// pending timer per widget.
    pub fn request_timer(&mut self, id: Id, delay: Duration) {
        self.timers.retain(|(other, _)| *other != id);
        self.timers.push((id, self.now + delay));
    }

    /// When [`Ui::tick`] next has work to do.
    pub fn next_deadline(&self) -> Option<Instant> {
        let timers = self.timers.iter().map(|(_, at)| *at);
        let notices = self.layers.iter().filter_map(|layer| layer.expires);
        timers.chain(notices).chain(self.tips.deadline()).min()
    }

    /// Run timers that are due at the current time ([`Ui::set_now`]).
    pub fn tick(&mut self) {
        let now = self.now;
        let due: Vec<Id> = self.timers.iter().filter(|(_, at)| *at <= now).map(|(id, _)| *id).collect();
        self.timers.retain(|(_, at)| *at > now);
        for id in due {
            self.dispatch_to(id, &Event::Timer);
        }
        while let Some(index) = self.layers.iter().position(|layer| layer.expires.is_some_and(|at| at <= now)) {
            self.close_layer_at(index);
        }
        if self.tips.deadline().is_some_and(|at| at <= now) {
            self.settle_pointer();
        }
    }

    // ----- events -----

    /// Feed one event in. Returns whether a widget used it; messages for
    /// the application are collected for [`Ui::take_messages`].
    pub fn handle(&mut self, event: &Event) -> bool {
        self.ensure_layout();
        if matches!(event, Event::PointerDown { .. } | Event::Wheel { .. } | Event::Key(_) | Event::Ime(_)) {
            self.dismiss_tip();
        }
        match event {
            Event::PointerMove { pos, .. } => {
                self.state.pointer = *pos;
                if let Some(active) = self.state.active {
                    return self.dispatch_to(active, event).unwrap_or(false);
                }
                self.hot_request = None;
                self.rest_request = None;
                self.cursor = Cursor::Default;
                let handled = self.route_by_position(event);
                let hot = self.hot_request.take();
                self.set_hot(hot);
                let rest = self.rest_request.take();
                let damage = self.tips.point(rest, self.now);
                self.damage = self.damage.union(damage);
                handled
            }
            Event::PointerDown { pos, .. } => {
                self.state.pointer = *pos;
                self.state.focus_visible = false;
                match self.state.active {
                    Some(active) => self.dispatch_to(active, event).unwrap_or(false),
                    None => self.route_by_position(event),
                }
            }
            Event::PointerUp { pos, mods, .. } => {
                self.state.pointer = *pos;
                let handled = match self.state.active.take() {
                    Some(active) => self.dispatch_to(active, event).unwrap_or(false),
                    None => self.route_by_position(event),
                };
                self.state.active = None;
                // What is under the pointer may have changed meanwhile.
                self.handle(&Event::PointerMove { pos: *pos, mods: *mods });
                handled
            }
            Event::PointerLeave => {
                self.set_hot(None);
                self.rest_nowhere();
                true
            }
            Event::Wheel { .. } | Event::FileDrop { .. } => self.route_by_position(event),
            Event::Key(key) => self.handle_key(event, key.key, key.mods.shift),
            Event::Ime(_) => match self.state.focus {
                Some(focus) => self.dispatch_to(focus, event).unwrap_or(false),
                None => false,
            },
            Event::Focus(focused) => {
                self.state.window_focused = *focused;
                if let Some(focus) = self.state.focus {
                    self.dispatch_to(focus, event);
                }
                if !focused {
                    self.set_hot(None);
                    self.rest_nowhere();
                }
                true
            }
            Event::Timer => {
                self.tick();
                true
            }
            // Only ever sent from here, to the widget it is about.
            Event::PointerRest => false,
        }
    }

    fn handle_key(&mut self, event: &Event, key: Key, shift: bool) -> bool {
        // An open menu owns the keyboard.
        if let Some(top) = self.layers.len().checked_sub(1).filter(|&i| self.layers[i].kind == LayerKind::Menu) {
            let handled = self.run(Some(top), |widget, cx| widget.event(cx, event));
            if !handled && key == Key::Escape {
                self.close_layer_at(top);
            }
            return true;
        }
        let modal = self.layers.iter().rposition(|layer| layer.kind == LayerKind::Modal);
        let mut reached_modal_root = false;
        if let Some(focus) = self.state.focus {
            let (found_in, handled) = self.dispatch_key(focus, event);
            if handled {
                return true;
            }
            reached_modal_root = found_in.is_some() && found_in == modal.map(Some);
        }
        if let Some(index) = modal {
            // Keys nothing inside used go to the dialog itself (Esc, Enter).
            if !reached_modal_root && self.run(Some(index), |widget, cx| widget.event(cx, event)) {
                return true;
            }
        }
        if key == Key::Tab {
            self.move_focus(!shift, modal);
            return true;
        }
        // Under a dialog nothing else may react.
        modal.is_some()
    }

    fn move_focus(&mut self, forward: bool, scope: Option<usize>) {
        let mut ids = Vec::new();
        match scope {
            Some(index) => collect_focusable(&mut *self.layers[index].widget, &mut ids),
            None => collect_focusable(&mut *self.root, &mut ids),
        }
        if ids.is_empty() {
            return;
        }
        let current = self.state.focus.and_then(|focus| ids.iter().position(|id| *id == focus));
        let next = match (current, forward) {
            (Some(i), true) => (i + 1) % ids.len(),
            (Some(i), false) => (i + ids.len() - 1) % ids.len(),
            (None, true) => 0,
            (None, false) => ids.len() - 1,
        };
        self.set_focus(Some(ids[next]), true);
    }

    fn set_focus(&mut self, focus: Option<Id>, visible: bool) {
        self.state.focus_visible = visible;
        if self.state.focus == focus {
            return;
        }
        let previous = std::mem::replace(&mut self.state.focus, focus);
        self.ime = None;
        if let Some(previous) = previous {
            self.dispatch_to(previous, &Event::Focus(false));
        }
        if let Some(focus) = focus {
            self.dispatch_to(focus, &Event::Focus(true));
        }
    }

    fn set_hot(&mut self, hot: Option<Id>) {
        if self.state.hot != hot {
            let previous = std::mem::replace(&mut self.state.hot, hot);
            if let Some(previous) = previous {
                self.dispatch_to(previous, &Event::PointerLeave);
            }
            if hot.is_none() {
                self.cursor = Cursor::Default;
            }
        }
    }

    /// Pointer events go to the topmost layer under the pointer; menus
    /// and dialogs shield what is below them.
    fn route_by_position(&mut self, event: &Event) -> bool {
        let Some(pos) = event.position() else {
            return false;
        };
        for index in (0..self.layers.len()).rev() {
            let layer = &self.layers[index];
            if layer.widget.base().rect.contains(pos) {
                self.run(Some(index), |widget, cx| widget.event(cx, event));
                return true;
            }
            match layer.kind {
                LayerKind::Menu => {
                    if matches!(event, Event::PointerDown { .. }) {
                        self.close_layer_at(index);
                    }
                    return true;
                }
                LayerKind::Modal => return true,
                LayerKind::Notice => {}
            }
        }
        self.run(None, |widget, cx| widget.event(cx, event))
    }

    /// Send an event to one widget, wherever it is. `None` if it is gone.
    fn dispatch_to(&mut self, id: Id, event: &Event) -> Option<bool> {
        for layer in (0..self.layers.len()).rev().map(Some).chain([None]) {
            let result = self.run(layer, |widget, cx| {
                let mut handled = false;
                let found = visit_path(widget, id, &mut |node, is_target| {
                    if is_target {
                        handled = node.event(cx, event);
                    } else {
                        node.after_descendant_event(cx);
                    }
                });
                found.then_some(handled)
            });
            if result.is_some() {
                return result;
            }
        }
        None
    }

    /// Send a key to the focused widget and, while unused, to each of
    /// its ancestors. Returns the layer it was found in and whether
    /// anything used it.
    fn dispatch_key(&mut self, id: Id, event: &Event) -> (Option<Option<usize>>, bool) {
        for layer in (0..self.layers.len()).rev().map(Some).chain([None]) {
            let result = self.run(layer, |widget, cx| {
                let mut handled = false;
                let found = visit_path(widget, id, &mut |node, is_target| {
                    if !is_target {
                        node.after_descendant_event(cx);
                    }
                    if !handled {
                        handled = node.event(cx, event);
                    }
                });
                found.then_some(handled)
            });
            if let Some(handled) = result {
                return (Some(layer), handled);
            }
        }
        (None, false)
    }

    /// Call `f` with a tree (a layer's, or the main one) and an event
    /// context, then carry out what the widgets asked for.
    fn run<R>(
        &mut self,
        layer: Option<usize>,
        f: impl FnOnce(&mut dyn Widget<M>, &mut EventCx<'_, M>) -> R,
    ) -> R {
        let mut out = Outbox::default();
        let layer_id = layer.map(|index| self.layers[index].id);
        let result = {
            let widget: &mut dyn Widget<M> = match layer {
                Some(index) => &mut *self.layers[index].widget,
                None => &mut *self.root,
            };
            let mut cx = EventCx {
                fonts: &*self.fonts,
                theme: &self.theme,
                state: self.state,
                clipboard: &mut *self.clipboard,
                out: &mut out,
            };
            f(widget, &mut cx)
        };
        self.apply(out, layer_id);
        result
    }

    fn apply(&mut self, out: Outbox<M>, layer: Option<LayerId>) {
        self.messages.extend(out.messages);
        self.damage = self.damage.union(out.damage);
        self.needs_layout |= out.layout;
        if out.hot.is_some() {
            self.hot_request = out.hot;
        }
        if out.rest.is_some() {
            self.rest_request = out.rest;
        }
        if let Some(cursor) = out.cursor {
            self.cursor = cursor;
        }
        if let Some(active) = out.active {
            self.state.active = active;
        }
        for (id, delay) in out.timers {
            self.timers.retain(|(other, _)| *other != id);
            self.timers.push((id, self.now + delay));
        }
        if let Some(focus) = out.focus {
            self.set_focus(focus, false);
        }
        if let Some(ime) = out.ime {
            self.ime = ime;
        }
        if out.close_layer {
            if let Some(id) = layer {
                self.close_layer(id);
            }
        }
        for request in out.layers {
            self.open_layer(request.kind, request.anchor, request.widget);
        }
    }

    // ----- layout and painting -----

    /// Lay the tree out now if anything asked for it, so that widgets'
    /// rectangles can be read ([`Ui::read`]) before the next event or frame.
    pub fn layout_now(&mut self) {
        self.ensure_layout();
    }

    fn ensure_layout(&mut self) {
        if !self.needs_layout {
            return;
        }
        self.needs_layout = false;
        self.tips.laid_out(self.now);
        let size = self.size;
        let mut cx = LayoutCx { fonts: &*self.fonts, theme: &self.theme };
        measure(&mut *self.root, &mut cx, Constraints::tight(size));
        place(&mut *self.root, 0, 0);
        let margin = self.theme.px(8.0);
        for layer in &mut self.layers {
            let room = Size::new((size.w - 2 * margin).max(0), (size.h - 2 * margin).max(0));
            let s = measure(&mut *layer.widget, &mut cx, Constraints::loose(room));
            let fit = |wanted: i32, extent: i32, window: i32| wanted.min(window - margin - extent).max(margin);
            let origin = match layer.anchor {
                Anchor::Center => Point::new((size.w - s.w) / 2, (size.h - s.h) / 2),
                // Clear of a bar along the bottom edge (a message composer).
                Anchor::Bottom => Point::new((size.w - s.w) / 2, (size.h - s.h - 10 * margin).max(margin)),
                Anchor::At(p) => Point::new(fit(p.x, s.w, size.w), fit(p.y, s.h, size.h)),
                Anchor::Below(r) => {
                    let below = r.bottom() + s.h + margin <= size.h;
                    let y = if below { r.bottom() } else { r.y - s.h };
                    Point::new(fit(r.x, s.w, size.w), fit(y, s.h, size.h))
                }
            };
            place(&mut *layer.widget, origin.x, origin.y);
        }
        self.invalidate();
    }

    /// Paint what changed since the last call and return the area that
    /// was painted (empty if nothing changed). The canvas must still hold
    /// the previous frame; if it does not, call [`Ui::invalidate`] first.
    pub fn paint(&mut self, canvas: &mut Canvas<'_>) -> Rect {
        self.ensure_layout();
        let damage = std::mem::take(&mut self.damage).intersect(canvas.bounds());
        if damage.is_empty() {
            return damage;
        }
        canvas.push_clip(damage);
        canvas.fill_rect(damage, self.theme.background);
        let mut cx = PaintCx {
            canvas,
            fonts: &*self.fonts,
            theme: &self.theme,
            images: &self.images,
            icons: &self.icons,
            state: self.state,
        };
        cx.child(&mut *self.root);
        for layer in &mut self.layers {
            if layer.kind == LayerKind::Modal {
                let all = cx.canvas.bounds();
                cx.canvas.fill_rect_alpha(all, self.theme.scrim, 110);
            }
            cx.child(&mut *layer.widget);
        }
        self.tips.paint(&mut cx);
        canvas.pop_clip();
        damage
    }
}

/// Turns button presses into click counts (double and triple clicks).
#[derive(Debug, Clone, Copy, Default)]
pub struct ClickCounter {
    last: Option<(Instant, Point, u8)>,
}

impl ClickCounter {
    const INTERVAL: Duration = Duration::from_millis(400);
    const DISTANCE: i32 = 4;

    /// Register a press; returns 1, 2 or 3.
    pub fn press(&mut self, at: Instant, pos: Point) -> u8 {
        let count = match self.last {
            Some((time, place, count))
                if at.saturating_duration_since(time) <= Self::INTERVAL
                    && (pos.x - place.x).abs() <= Self::DISTANCE
                    && (pos.y - place.y).abs() <= Self::DISTANCE =>
            {
                count % 3 + 1
            }
            _ => 1,
        };
        self.last = Some((at, pos, count));
        count
    }
}
