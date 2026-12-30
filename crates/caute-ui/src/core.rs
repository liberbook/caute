//! The widget contract: one trait, the contexts passed to it, and the
//! events it receives.

use std::any::Any;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use caute_draw::{Canvas, FontBackend, ImageCache, Point, Rect, Size, Theme};

use crate::clipboard::Clipboard;
use crate::icons::IconCache;

/// Identifies a widget for focus, hover, pointer capture and look-up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Id(u64);

impl Id {
    /// A fresh id. Every widget gets one when it is made.
    pub fn next() -> Id {
        // The only process-wide state in the toolkit: a counter, so that
        // ids are unique without threading a generator through every
        // constructor.
        static NEXT: AtomicU64 = AtomicU64::new(1 << 32);
        Id(NEXT.fetch_add(1, Ordering::Relaxed))
    }

    /// An id chosen by the application, to find the widget again later
    /// ([`crate::Ui::with`]). Never collides with automatic ids.
    pub const fn named(name: u32) -> Id {
        Id(name as u64)
    }
}

/// A size no layout ever reaches; stands for "unbounded" while staying
/// safe to add to.
pub const UNBOUNDED: i32 = 1 << 24;

/// The sizes a widget may take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Constraints {
    pub min: Size,
    pub max: Size,
}

impl Constraints {
    /// Exactly this size.
    pub fn tight(size: Size) -> Self {
        Self { min: size, max: size }
    }

    /// Anything up to `max`.
    pub fn loose(max: Size) -> Self {
        Self { min: Size::ZERO, max }
    }

    /// Exactly `width` wide, any height.
    pub fn fixed_width(width: i32) -> Self {
        Self { min: Size::new(width, 0), max: Size::new(width, UNBOUNDED) }
    }

    pub fn constrain(&self, size: Size) -> Size {
        Size::new(
            size.w.clamp(self.min.w, self.max.w.max(self.min.w)),
            size.h.clamp(self.min.h, self.max.h.max(self.min.h)),
        )
    }

    /// The same without minimum sizes.
    pub fn loosen(&self) -> Self {
        Self { min: Size::ZERO, max: self.max }
    }

    /// Less room by `dx`, `dy` (for padding and borders).
    pub fn shrink(&self, dx: i32, dy: i32) -> Self {
        let cut = |v: i32, d: i32| if v >= UNBOUNDED { v } else { (v - d).max(0) };
        Self {
            min: Size::new((self.min.w - dx).max(0), (self.min.h - dy).max(0)),
            max: Size::new(cut(self.max.w, dx), cut(self.max.h, dy)),
        }
    }

    pub fn is_width_bounded(&self) -> bool {
        self.max.w < UNBOUNDED
    }

    pub fn is_height_bounded(&self) -> bool {
        self.max.h < UNBOUNDED
    }
}

/// What every widget has: its identity and where it is in the window.
#[derive(Debug, Clone, Copy)]
pub struct Base {
    pub id: Id,
    /// Position in window pixels (after layout) and size.
    pub rect: Rect,
}

impl Default for Base {
    fn default() -> Self {
        Self { id: Id::next(), rect: Rect::ZERO }
    }
}

/// Access to the concrete type behind a `dyn Widget`.
pub trait AsAny {
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

impl<T: Any> AsAny for T {
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// A node of the interface tree. `M` is the application's message type:
/// what widgets emit when the user does something.
///
/// The tree is walked for layout, painting, hit testing and input alike
/// (the Composite pattern): a container implements [`Widget::for_each_child`]
/// and gets pointer routing, focus traversal and look-up by id from it.
pub trait Widget<M>: AsAny {
    fn base(&self) -> &Base;
    fn base_mut(&mut self) -> &mut Base;

    /// Choose a size within `bc` and lay out the children: measure each
    /// with [`measure`] and position it with [`place`], relative to this
    /// widget's own top-left corner (which is `(0, 0)` during layout; the
    /// parent moves the whole subtree afterwards).
    fn layout(&mut self, cx: &mut LayoutCx<'_>, bc: Constraints) -> Size;

    /// Draw into `cx.canvas` at `self.base().rect`. Children are painted
    /// with [`PaintCx::child`], which skips those outside the damaged area.
    fn paint(&mut self, cx: &mut PaintCx<'_, '_>);

    /// React to input; return whether the event was used. The default
    /// passes pointer events to the child under the pointer.
    fn event(&mut self, cx: &mut EventCx<'_, M>, event: &Event) -> bool {
        route_to_children(self, cx, event)
    }

    /// Call `f` for each direct child, in painting order (the last one
    /// is on top).
    fn for_each_child(&mut self, _f: &mut dyn FnMut(&mut dyn Widget<M>)) {}

    /// Whether Tab stops here.
    fn focusable(&self) -> bool {
        false
    }

    /// Called after a widget somewhere inside this one was sent an event
    /// directly (a key to the focused one, pointer moves to the one
    /// holding the pointer). For widgets made of parts that they watch
    /// rather than get messages from.
    fn after_descendant_event(&mut self, _cx: &mut EventCx<'_, M>) {}
}

/// Builder methods available on every widget.
pub trait WidgetExt<M>: Widget<M> + Sized + 'static {
    /// Give the widget an id chosen by the application.
    fn with_id(mut self, id: Id) -> Self {
        self.base_mut().id = id;
        self
    }

    fn boxed(self) -> Box<dyn Widget<M>> {
        Box::new(self)
    }
}

impl<M, W: Widget<M> + Sized + 'static> WidgetExt<M> for W {}

/// Lay out a child and record its size. Its position is reset to the
/// parent's origin; follow with [`place`].
pub fn measure<M>(child: &mut (impl Widget<M> + ?Sized), cx: &mut LayoutCx<'_>, bc: Constraints) -> Size {
    child.base_mut().rect = Rect::ZERO;
    let size = bc.constrain(child.layout(cx, bc));
    let rect = &mut child.base_mut().rect;
    rect.w = size.w;
    rect.h = size.h;
    size
}

/// Move a laid-out child (with everything inside it) so that its top-left
/// corner is at `(x, y)`.
pub fn place<M>(child: &mut (impl Widget<M> + ?Sized), x: i32, y: i32) {
    let rect = child.base().rect;
    translate(child, x - rect.x, y - rect.y);
}

/// Move a widget and everything inside it.
pub fn translate<M>(widget: &mut (impl Widget<M> + ?Sized), dx: i32, dy: i32) {
    if dx == 0 && dy == 0 {
        return;
    }
    let rect = &mut widget.base_mut().rect;
    rect.x += dx;
    rect.y += dy;
    widget.for_each_child(&mut |child| translate(child, dx, dy));
}

/// Pass a pointer event to the topmost child under the pointer.
pub fn route_to_children<M>(
    widget: &mut (impl Widget<M> + ?Sized),
    cx: &mut EventCx<'_, M>,
    event: &Event,
) -> bool {
    let Some(pos) = event.position() else {
        return false;
    };
    let mut target = None;
    let mut index = 0;
    widget.for_each_child(&mut |child| {
        if child.base().rect.contains(pos) {
            target = Some(index);
        }
        index += 1;
    });
    let Some(target) = target else {
        return false;
    };
    let mut handled = false;
    let mut index = 0;
    widget.for_each_child(&mut |child| {
        if index == target {
            handled = child.event(cx, event);
        }
        index += 1;
    });
    handled
}

/// Find the widget with `id` in the tree and call `f` on it.
pub fn visit<M>(widget: &mut dyn Widget<M>, id: Id, f: &mut dyn FnMut(&mut dyn Widget<M>)) -> bool {
    visit_path(widget, id, &mut |w, is_target| {
        if is_target {
            f(w);
        }
    })
}

/// Find the widget with `id` and call `f` on it (`true`) and then on each
/// of its ancestors from the nearest outwards (`false`). Returns whether
/// the widget was found. This is how key events bubble.
pub(crate) fn visit_path<M>(
    widget: &mut dyn Widget<M>,
    id: Id,
    f: &mut dyn FnMut(&mut dyn Widget<M>, bool),
) -> bool {
    if widget.base().id == id {
        f(widget, true);
        return true;
    }
    let mut found = false;
    widget.for_each_child(&mut |child| {
        if !found {
            found = visit_path(child, id, f);
        }
    });
    if found {
        f(widget, false);
    }
    found
}

/// The ids of all focusable widgets in the subtree, in Tab order.
pub(crate) fn collect_focusable<M>(widget: &mut dyn Widget<M>, out: &mut Vec<Id>) {
    if widget.focusable() {
        out.push(widget.base().id);
    }
    widget.for_each_child(&mut |child| collect_focusable(child, out));
}

/// What the pointer, the keyboard and the window are doing right now.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct UiState {
    /// The widget under the pointer that said it reacts to it.
    pub hot: Option<Id>,
    /// The widget that holds the pointer while a button is down.
    pub active: Option<Id>,
    /// The widget keys go to.
    pub focus: Option<Id>,
    /// Whether the focus was moved with the keyboard, so it deserves a
    /// visible ring.
    pub focus_visible: bool,
    pub pointer: Point,
    pub window_focused: bool,
}

#[derive(Clone, Copy)]
pub struct LayoutCx<'a> {
    pub fonts: &'a dyn FontBackend,
    pub theme: &'a Theme,
}

impl std::fmt::Debug for LayoutCx<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LayoutCx").finish_non_exhaustive()
    }
}

pub struct PaintCx<'a, 'b> {
    pub canvas: &'a mut Canvas<'b>,
    pub fonts: &'a dyn FontBackend,
    pub theme: &'a Theme,
    pub images: &'a ImageCache,
    pub icons: &'a IconCache,
    pub state: UiState,
}

impl std::fmt::Debug for PaintCx<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PaintCx").field("state", &self.state).finish_non_exhaustive()
    }
}

impl<'a> PaintCx<'a, '_> {
    /// Paint a child unless it lies wholly outside the area being redrawn.
    pub fn child<M>(&mut self, child: &mut (impl Widget<M> + ?Sized)) {
        if self.canvas.is_visible(child.base().rect) {
            child.paint(self);
        }
    }

    pub fn is_hot(&self, id: Id) -> bool {
        self.state.hot == Some(id)
    }

    pub fn is_active(&self, id: Id) -> bool {
        self.state.active == Some(id)
    }

    pub fn is_focused(&self, id: Id) -> bool {
        self.state.focus == Some(id)
    }

    pub fn layout_cx(&self) -> LayoutCx<'a> {
        LayoutCx { fonts: self.fonts, theme: self.theme }
    }
}

/// The shape of the pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Cursor {
    #[default]
    Default,
    /// A hand: something to click.
    Pointer,
    /// An I-beam: text to select or edit.
    Text,
    ResizeHorizontal,
    ResizeVertical,
}

/// Where a layer above the main tree is put (see [`crate::Ui::open_layer`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Anchor {
    /// Top-left corner at this point, moved as needed to stay in the window.
    At(Point),
    /// Under this rectangle (or above it, if there is no room below).
    Below(Rect),
    Center,
    /// Centred near the bottom edge.
    Bottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerKind {
    /// Takes keys first; a click outside closes it.
    Menu,
    /// Dims the window; nothing below reacts until it is closed.
    Modal,
    /// Shown for a while; everything below keeps working.
    Notice,
}

pub(crate) struct LayerRequest<M> {
    pub kind: LayerKind,
    pub anchor: Anchor,
    pub widget: Box<dyn Widget<M>>,
}

/// What widgets asked for while handling an event; applied by [`crate::Ui`].
pub(crate) struct Outbox<M> {
    pub messages: Vec<M>,
    pub damage: Rect,
    pub layout: bool,
    pub hot: Option<Id>,
    pub active: Option<Option<Id>>,
    pub focus: Option<Option<Id>>,
    pub cursor: Option<Cursor>,
    pub rest: Option<(Id, Rect)>,
    pub timers: Vec<(Id, Duration)>,
    pub ime: Option<Option<Rect>>,
    pub close_layer: bool,
    pub layers: Vec<LayerRequest<M>>,
}

impl<M> Default for Outbox<M> {
    fn default() -> Self {
        Self {
            messages: Vec::new(),
            damage: Rect::ZERO,
            layout: false,
            hot: None,
            active: None,
            focus: None,
            cursor: None,
            rest: None,
            timers: Vec::new(),
            ime: None,
            close_layer: false,
            layers: Vec::new(),
        }
    }
}

pub struct EventCx<'a, M> {
    pub fonts: &'a dyn FontBackend,
    pub theme: &'a Theme,
    pub state: UiState,
    pub clipboard: &'a mut dyn Clipboard,
    pub(crate) out: &'a mut Outbox<M>,
}

impl<M> std::fmt::Debug for EventCx<'_, M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EventCx").field("state", &self.state).finish_non_exhaustive()
    }
}

impl<'a, M> EventCx<'a, M> {
    /// Send a message to the application.
    pub fn emit(&mut self, message: M) {
        self.out.messages.push(message);
    }

    /// Ask for `rect` to be painted again.
    pub fn request_paint(&mut self, rect: Rect) {
        self.out.damage = self.out.damage.union(rect);
    }

    /// Ask for the whole tree to be laid out (and painted) again: for a
    /// change that alters a widget's size.
    pub fn request_layout(&mut self) {
        self.out.layout = true;
    }

    /// Say that the widget reacts to the pointer being over it. Call on
    /// every pointer move that hits; the widget gets [`Event::PointerLeave`]
    /// when another widget, or none, takes over.
    pub fn set_hot(&mut self, id: Id) {
        self.out.hot = Some(id);
    }

    /// Say that the pointer is over `zone` of the widget, a part that has
    /// something to tell. Call on every pointer move that hits it; the
    /// widget gets [`Event::PointerRest`] once the pointer has stayed there
    /// for a moment. See [`crate::Ui::show_tip`].
    pub fn rest_on(&mut self, id: Id, zone: Rect) {
        self.out.rest = Some((id, zone));
    }

    /// Receive all pointer moves and the button release, wherever the
    /// pointer goes, until that release.
    pub fn capture_pointer(&mut self, id: Id) {
        self.out.active = Some(Some(id));
    }

    pub fn request_focus(&mut self, id: Id) {
        self.out.focus = Some(Some(id));
    }

    pub fn clear_focus(&mut self) {
        self.out.focus = Some(None);
    }

    pub fn set_cursor(&mut self, cursor: Cursor) {
        self.out.cursor = Some(cursor);
    }

    /// Deliver [`Event::Timer`] to the widget `id` after `delay`. One
    /// pending timer per widget: a new request replaces the old.
    pub fn request_timer(&mut self, id: Id, delay: Duration) {
        self.out.timers.push((id, delay));
    }

    /// Tell the input method where text is being entered (`None`: nowhere).
    pub fn set_ime_area(&mut self, area: Option<Rect>) {
        self.out.ime = Some(area);
    }

    /// Close the layer (menu, dialog) this widget is in.
    pub fn close_layer(&mut self) {
        self.out.close_layer = true;
    }

    /// Open a layer above everything.
    pub fn open_layer(&mut self, kind: LayerKind, anchor: Anchor, widget: Box<dyn Widget<M>>) {
        self.out.layers.push(LayerRequest { kind, anchor, widget });
    }

    pub fn is_hot(&self, id: Id) -> bool {
        self.state.hot == Some(id)
    }

    pub fn is_focused(&self, id: Id) -> bool {
        self.state.focus == Some(id)
    }

    pub fn layout_cx(&self) -> LayoutCx<'a> {
        LayoutCx { fonts: self.fonts, theme: self.theme }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerButton {
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Mods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub logo: bool,
}

impl Mods {
    pub const NONE: Mods = Mods { shift: false, ctrl: false, alt: false, logo: false };
    pub const SHIFT: Mods = Mods { shift: true, ..Mods::NONE };
    pub const CTRL: Mods = Mods { ctrl: true, ..Mods::NONE };
    pub const CTRL_SHIFT: Mods = Mods { ctrl: true, shift: true, ..Mods::NONE };

    /// Whether a key press with these is a command rather than text.
    pub fn is_command(&self) -> bool {
        self.ctrl || self.alt || self.logo
    }
}

/// A key, by meaning. Letters arrive as lower-case [`Key::Char`] whatever
/// the modifiers; the text a press produces is in [`KeyEvent::text`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Enter,
    Escape,
    Tab,
    Backspace,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    F(u8),
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyEvent {
    pub key: Key,
    pub mods: Mods,
    /// The text this press types, if any.
    pub text: Option<String>,
    pub repeat: bool,
}

impl KeyEvent {
    pub fn new(key: Key, mods: Mods) -> Self {
        let text = match key {
            Key::Char(ch) if !mods.is_command() => {
                Some(if mods.shift { ch.to_uppercase().collect() } else { ch.to_string() })
            }
            _ => None,
        };
        Self { key, mods, text, repeat: false }
    }

    /// Ctrl+`letter` without other modifiers (Shift allowed if `shift`).
    pub fn is_ctrl(&self, letter: char) -> bool {
        self.mods.ctrl && !self.mods.alt && self.key == Key::Char(letter)
    }
}

/// Input-method (compose, CJK input) events.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ime {
    /// Text being composed, not part of the content yet, with the caret
    /// range inside it. Empty text ends the composition.
    Preedit(String, Option<(usize, usize)>),
    /// Composed text to insert.
    Commit(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    PointerDown {
        pos: Point,
        button: PointerButton,
        mods: Mods,
        /// 1 for a click, 2 for a double click, 3 for a triple click.
        clicks: u8,
    },
    PointerUp {
        pos: Point,
        button: PointerButton,
        mods: Mods,
    },
    PointerMove {
        pos: Point,
        mods: Mods,
    },
    /// The pointer is no longer over this widget (see [`EventCx::set_hot`]).
    PointerLeave,
    /// The pointer has stayed for a moment where [`EventCx::rest_on`] said.
    PointerRest,
    /// Scrolling, in pixels; positive `dy` moves the content up (towards
    /// its end).
    Wheel {
        pos: Point,
        dx: f32,
        dy: f32,
        mods: Mods,
    },
    Key(KeyEvent),
    Ime(Ime),
    /// The widget got (`true`) or lost the keyboard focus.
    Focus(bool),
    /// A timer asked for with [`EventCx::request_timer`] ran out.
    Timer,
    /// A file was dropped on the window.
    FileDrop {
        pos: Point,
        path: PathBuf,
    },
}

impl Event {
    /// Where the pointer is, for events that are routed by position.
    pub fn position(&self) -> Option<Point> {
        match self {
            Event::PointerDown { pos, .. }
            | Event::PointerUp { pos, .. }
            | Event::PointerMove { pos, .. }
            | Event::Wheel { pos, .. }
            | Event::FileDrop { pos, .. } => Some(*pos),
            _ => None,
        }
    }
}
