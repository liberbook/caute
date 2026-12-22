//! Containers: rows and columns, a decorated box, stacking, alignment,
//! a replaceable slot and a split pane.

use sx_draw::{Color, Point, Rect, Size, Theme};

use crate::core::{
    measure, place, route_to_children, Base, Constraints, Cursor, Event, EventCx, LayoutCx, PaintCx, PointerButton,
    Widget, UNBOUNDED,
};

/// Space around something, in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Insets {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Insets {
    pub const ZERO: Insets = Insets { left: 0.0, top: 0.0, right: 0.0, bottom: 0.0 };

    pub const fn all(v: f32) -> Self {
        Self { left: v, top: v, right: v, bottom: v }
    }

    pub const fn symmetric(horizontal: f32, vertical: f32) -> Self {
        Self { left: horizontal, top: vertical, right: horizontal, bottom: vertical }
    }

    /// `(left, top, right, bottom)` in physical pixels.
    fn px(&self, theme: &Theme) -> (i32, i32, i32, i32) {
        (theme.px(self.left), theme.px(self.top), theme.px(self.right), theme.px(self.bottom))
    }
}

impl From<f32> for Insets {
    fn from(v: f32) -> Self {
        Insets::all(v)
    }
}

impl From<(f32, f32)> for Insets {
    fn from((horizontal, vertical): (f32, f32)) -> Self {
        Insets::symmetric(horizontal, vertical)
    }
}

impl From<[f32; 4]> for Insets {
    fn from([left, top, right, bottom]: [f32; 4]) -> Self {
        Insets { left, top, right, bottom }
    }
}

/// A colour taken from the theme when painting, so that widgets follow
/// theme changes without being rebuilt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Paint {
    #[default]
    None,
    Background,
    Surface,
    SurfaceHover,
    Text,
    Muted,
    Accent,
    OnAccent,
    Link,
    BubbleSent,
    BubbleReceived,
    Selection,
    Border,
    Danger,
    Success,
    /// Partly working ([`Theme::warning`]).
    Warning,
    Code,
    /// The faint band behind a current line ([`Theme::band`]).
    Band,
    /// One-pixel rules ([`Theme::rule`]).
    Rule,
    /// One of the theme's colours for telling people apart, by index (wraps).
    Person(u8),
    Custom(Color),
    /// One colour in the light theme, another in the dark one.
    Themed { light: Color, dark: Color },
}

impl Paint {
    pub fn resolve(self, theme: &Theme) -> Option<Color> {
        Some(match self {
            Paint::None => return None,
            Paint::Background => theme.background,
            Paint::Surface => theme.surface,
            Paint::SurfaceHover => theme.surface_hover,
            Paint::Text => theme.text,
            Paint::Muted => theme.muted,
            Paint::Band => theme.band,
            Paint::Rule => theme.rule,
            Paint::Person(index) => theme.people[usize::from(index) % theme.people.len()],
            Paint::Accent => theme.accent,
            Paint::OnAccent => theme.on_accent,
            Paint::Link => theme.link,
            Paint::BubbleSent => theme.bubble_sent,
            Paint::BubbleReceived => theme.bubble_received,
            Paint::Selection => theme.selection,
            Paint::Border => theme.border,
            Paint::Danger => theme.danger,
            Paint::Success => theme.success,
            Paint::Warning => theme.warning,
            Paint::Code => theme.code_background,
            Paint::Custom(color) => color,
            Paint::Themed { light, dark } => if theme.dark { dark } else { light },
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    Horizontal,
    Vertical,
}

/// Placement across the direction of a row or column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CrossAlign {
    Start,
    #[default]
    Center,
    End,
    /// Every child as large as the container.
    Stretch,
    /// Every child as large as the largest of them: the container
    /// shrinks to its content, and the content lines up inside it (a
    /// message bubble with its time at the right edge).
    Widest,
}

/// Placement of the children along a row or column when there is room left.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MainAlign {
    #[default]
    Start,
    Center,
    End,
    SpaceBetween,
}

struct FlexChild<M> {
    widget: Box<dyn Widget<M>>,
    /// 0: as large as it wants. Otherwise its share of the room left.
    flex: u32,
    /// Placement across the axis, if not the container's.
    cross: Option<CrossAlign>,
}

/// A row or a column. Fixed children take what they ask for; flexible
/// ones share the rest in proportion to their weights.
pub struct Flex<M> {
    base: Base,
    axis: Axis,
    children: Vec<FlexChild<M>>,
    gap: f32,
    padding: Insets,
    cross: CrossAlign,
    main: MainAlign,
}

impl<M> std::fmt::Debug for Flex<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Flex").field("axis", &self.axis).field("children", &self.children.len()).finish()
    }
}

/// Children side by side.
pub fn row<M>() -> Flex<M> {
    Flex::new(Axis::Horizontal)
}

/// Children one below another, each as wide as the column by default.
pub fn column<M>() -> Flex<M> {
    Flex::new(Axis::Vertical).align(CrossAlign::Stretch)
}

impl<M> Flex<M> {
    pub fn new(axis: Axis) -> Self {
        Self {
            base: Base::default(),
            axis,
            children: Vec::new(),
            gap: 0.0,
            padding: Insets::ZERO,
            cross: CrossAlign::Center,
            main: MainAlign::Start,
        }
    }

    /// Add a child that keeps its own size along the axis.
    pub fn child(mut self, widget: impl Widget<M> + 'static) -> Self {
        self.push(Box::new(widget), 0);
        self
    }

    /// Add a child that takes a share of the remaining room.
    pub fn flex(mut self, weight: u32, widget: impl Widget<M> + 'static) -> Self {
        self.push(Box::new(widget), weight.max(1));
        self
    }

    /// Space between children, in logical pixels.
    pub fn gap(mut self, gap: f32) -> Self {
        self.gap = gap;
        self
    }

    pub fn padding(mut self, padding: impl Into<Insets>) -> Self {
        self.padding = padding.into();
        self
    }

    pub fn align(mut self, cross: CrossAlign) -> Self {
        self.cross = cross;
        self
    }

    pub fn main_align(mut self, main: MainAlign) -> Self {
        self.main = main;
        self
    }

    /// Add a fixed child placed across the axis by its own rule: in a
    /// column of left-aligned things, one at the right edge (the time
    /// under a message).
    pub fn child_aligned(mut self, cross: CrossAlign, widget: impl Widget<M> + 'static) -> Self {
        self.children.push(FlexChild { widget: Box::new(widget), flex: 0, cross: Some(cross) });
        self
    }

    pub fn push(&mut self, widget: Box<dyn Widget<M>>, flex: u32) {
        self.children.push(FlexChild { widget, flex, cross: None });
    }

    pub fn clear(&mut self) {
        self.children.clear();
    }

    pub fn len(&self) -> usize {
        self.children.len()
    }

    pub fn is_empty(&self) -> bool {
        self.children.is_empty()
    }
}

/// Sizes along a flex axis: the pure arithmetic of [`Flex`], kept apart
/// so it can be tested without widgets. `fixed` are the sizes of the
/// inflexible children, `weights` the flex weights (0 = fixed). Returns
/// the size of each flexible child.
pub(crate) fn flex_shares(available: i32, used_by_fixed: i32, weights: &[u32]) -> Vec<i32> {
    let total: u64 = weights.iter().map(|w| u64::from(*w)).sum();
    let room = i64::from((available - used_by_fixed).max(0));
    let mut shares = Vec::with_capacity(weights.len());
    let mut given = 0i64;
    let mut seen = 0u64;
    for &weight in weights {
        // Cumulative rounding: the shares add up to the room exactly.
        seen += u64::from(weight);
        let upto = if total == 0 { 0 } else { (room as i128 * seen as i128 / total as i128) as i64 };
        shares.push((upto - given) as i32);
        given = upto;
    }
    shares
}

impl<M: 'static> Widget<M> for Flex<M> {
    fn base(&self) -> &Base {
        &self.base
    }

    fn base_mut(&mut self) -> &mut Base {
        &mut self.base
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_>, bc: Constraints) -> Size {
        let horizontal = self.axis == Axis::Horizontal;
        let (left, top, right, bottom) = self.padding.px(cx.theme);
        let gap = cx.theme.px(self.gap);
        let inner = bc.shrink(left + right, top + bottom);
        let (main_max, cross_max) = if horizontal { (inner.max.w, inner.max.h) } else { (inner.max.h, inner.max.w) };
        let cross_min = if horizontal { inner.min.h } else { inner.min.w };
        let gaps = gap * (self.children.len() as i32 - 1).max(0);
        let stretch = self.cross == CrossAlign::Stretch && cross_max < UNBOUNDED;
        let main_of = |size: Size| if horizontal { size.w } else { size.h };
        let cross_of = |size: Size| if horizontal { size.h } else { size.w };

        let weights: Vec<u32> = self.children.iter().filter(|c| c.flex > 0).map(|c| c.flex).collect();
        // One pass measures every child; `Widest` needs a second one
        // with the size found in the first.
        let pass = |children: &mut [FlexChild<M>], cx: &mut LayoutCx<'_>, cross: (i32, i32)| {
            let child_bc = |own: Option<CrossAlign>, main: Option<i32>, main_limit: i32| {
                let main = main.map_or((0, main_limit), |m| (m, m));
                // A child placed by its own rule keeps its own size
                // across the axis instead of being stretched.
                let cross = match own {
                    Some(CrossAlign::Start | CrossAlign::Center | CrossAlign::End) => (0, cross.1),
                    _ => cross,
                };
                if horizontal {
                    Constraints { min: Size::new(main.0, cross.0), max: Size::new(main.1, cross.1) }
                } else {
                    Constraints { min: Size::new(cross.0, main.0), max: Size::new(cross.1, main.1) }
                }
            };
            // Fixed children first; what they leave is shared out.
            let mut used = gaps;
            let mut cross_size = cross_min;
            for child in children.iter_mut().filter(|c| c.flex == 0) {
                let limit = if main_max >= UNBOUNDED { UNBOUNDED } else { (main_max - used).max(0) };
                let size = measure(&mut *child.widget, cx, child_bc(child.cross, None, limit));
                used += main_of(size);
                cross_size = cross_size.max(cross_of(size));
            }
            if main_max < UNBOUNDED {
                let shares = flex_shares(main_max, used, &weights);
                for (child, share) in children.iter_mut().filter(|c| c.flex > 0).zip(shares) {
                    let size = measure(&mut *child.widget, cx, child_bc(child.cross, Some(share), share));
                    used += main_of(size);
                    cross_size = cross_size.max(cross_of(size));
                }
            } else {
                // Nothing to share in unbounded room: flexible children
                // are as large as they like.
                for child in children.iter_mut().filter(|c| c.flex > 0) {
                    let size = measure(&mut *child.widget, cx, child_bc(child.cross, None, UNBOUNDED));
                    used += main_of(size);
                    cross_size = cross_size.max(cross_of(size));
                }
            }
            (used, cross_size)
        };
        let first_cross = if stretch { (cross_max, cross_max) } else { (0, cross_max) };
        let (mut used, mut cross_size) = pass(&mut self.children, cx, first_cross);
        if self.cross == CrossAlign::Widest {
            let widest = cross_size.min(cross_max);
            (used, cross_size) = pass(&mut self.children, cx, (widest, widest));
        }
        if stretch {
            cross_size = cross_max;
        }
        cross_size = cross_size.min(cross_max);

        let main_min = if horizontal { inner.min.w } else { inner.min.h };
        let main_size = used.max(main_min).min(main_max);
        let free = (main_size - used).max(0);
        let count = self.children.len() as i32;
        let (mut at, between) = match self.main {
            MainAlign::Start => (0, 0),
            MainAlign::Center => (free / 2, 0),
            MainAlign::End => (free, 0),
            MainAlign::SpaceBetween if count > 1 => (0, free / (count - 1)),
            MainAlign::SpaceBetween => (0, 0),
        };
        for child in &mut self.children {
            let size = child.widget.base().rect.size();
            let across = match child.cross.unwrap_or(self.cross) {
                CrossAlign::Start | CrossAlign::Stretch | CrossAlign::Widest => 0,
                CrossAlign::Center => (cross_size - cross_of(size)) / 2,
                CrossAlign::End => cross_size - cross_of(size),
            };
            let (x, y) = if horizontal { (at, across) } else { (across, at) };
            place(&mut *child.widget, left + x, top + y);
            at += main_of(size) + gap + between;
        }
        let (w, h) = if horizontal { (main_size, cross_size) } else { (cross_size, main_size) };
        Size::new(w + left + right, h + top + bottom)
    }

    fn paint(&mut self, cx: &mut PaintCx<'_, '_>) {
        for child in &mut self.children {
            cx.child(&mut *child.widget);
        }
    }

    fn for_each_child(&mut self, f: &mut dyn FnMut(&mut dyn Widget<M>)) {
        for child in &mut self.children {
            f(&mut *child.widget);
        }
    }
}

/// Where a child sits in a larger box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Place {
    #[default]
    Start,
    Center,
    End,
    /// As large as the box in this direction.
    Fill,
}

impl Place {
    fn offset(self, room: i32, size: i32) -> i32 {
        match self {
            Place::Start | Place::Fill => 0,
            Place::Center => (room - size) / 2,
            Place::End => room - size,
        }
    }
}

/// A box around one child (or around nothing): padding, background,
/// border, rounded corners, and limits on its size.
pub struct Panel<M> {
    base: Base,
    child: Option<Box<dyn Widget<M>>>,
    padding: Insets,
    background: Paint,
    border: Paint,
    radius: f32,
    width: Option<f32>,
    height: Option<f32>,
    min_width: f32,
    min_height: f32,
    max_width: Option<f32>,
    max_height: Option<f32>,
    /// Where the child goes when the panel is larger than it.
    place: (Place, Place),
    /// Take all the room offered, in each direction.
    expand: (bool, bool),
}

impl<M> std::fmt::Debug for Panel<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Panel").field("rect", &self.base.rect).finish_non_exhaustive()
    }
}

impl<M> Default for Panel<M> {
    fn default() -> Self {
        Self {
            base: Base::default(),
            child: None,
            padding: Insets::ZERO,
            background: Paint::None,
            border: Paint::None,
            radius: 0.0,
            width: None,
            height: None,
            min_width: 0.0,
            min_height: 0.0,
            max_width: None,
            max_height: None,
            place: (Place::Fill, Place::Fill),
            expand: (false, false),
        }
    }
}

impl<M> Panel<M> {
    pub fn new(child: impl Widget<M> + 'static) -> Self {
        Self { child: Some(Box::new(child)), ..Self::default() }
    }

    /// A box with nothing in it: a spacer or a coloured block.
    pub fn empty() -> Self {
        Self::default()
    }

    pub fn padding(mut self, padding: impl Into<Insets>) -> Self {
        self.padding = padding.into();
        self
    }

    pub fn background(mut self, paint: Paint) -> Self {
        self.background = paint;
        self
    }

    pub fn border(mut self, paint: Paint) -> Self {
        self.border = paint;
        self
    }

    /// Corner radius in logical pixels.
    pub fn radius(mut self, radius: f32) -> Self {
        self.radius = radius;
        self
    }

    /// Exact width in logical pixels.
    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = Some(height);
        self
    }

    pub fn min_width(mut self, width: f32) -> Self {
        self.min_width = width;
        self
    }

    pub fn min_height(mut self, height: f32) -> Self {
        self.min_height = height;
        self
    }

    pub fn max_width(mut self, width: f32) -> Self {
        self.max_width = Some(width);
        self
    }

    pub fn max_height(mut self, height: f32) -> Self {
        self.max_height = Some(height);
        self
    }

    /// Take all the room offered and put the child at this place in it.
    pub fn align(mut self, horizontal: Place, vertical: Place) -> Self {
        self.place = (horizontal, vertical);
        self.expand = (true, true);
        self
    }

    /// Take all the width offered and put the child at this place in it;
    /// the height stays the child's. What a chat bubble row needs.
    pub fn align_x(mut self, horizontal: Place) -> Self {
        self.place.0 = horizontal;
        self.expand.0 = true;
        self
    }

    pub fn set_child(&mut self, child: Option<Box<dyn Widget<M>>>) {
        self.child = child;
    }

    pub fn set_background(&mut self, paint: Paint) {
        self.background = paint;
    }
}

impl<M: 'static> Widget<M> for Panel<M> {
    fn base(&self) -> &Base {
        &self.base
    }

    fn base_mut(&mut self) -> &mut Base {
        &mut self.base
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_>, bc: Constraints) -> Size {
        let theme = cx.theme;
        // The panel's own limits, within what the parent allows.
        let mut own = bc;
        let narrow = |max: i32, limit: Option<f32>| limit.map_or(max, |l| max.min(theme.px(l)));
        own.max.w = narrow(own.max.w, self.max_width.or(self.width));
        own.max.h = narrow(own.max.h, self.max_height.or(self.height));
        own.min.w = own.min.w.max(theme.px(self.width.unwrap_or(self.min_width))).min(own.max.w);
        own.min.h = own.min.h.max(theme.px(self.height.unwrap_or(self.min_height))).min(own.max.h);
        if self.expand.0 && own.max.w < UNBOUNDED {
            own.min.w = own.max.w;
        }
        if self.expand.1 && own.max.h < UNBOUNDED {
            own.min.h = own.max.h;
        }

        let (left, top, right, bottom) = self.padding.px(theme);
        let inner = own.shrink(left + right, top + bottom);
        let child_size = match &mut self.child {
            Some(child) => {
                let mut child_bc = inner;
                if self.place.0 != Place::Fill {
                    child_bc.min.w = 0;
                }
                if self.place.1 != Place::Fill {
                    child_bc.min.h = 0;
                }
                measure(&mut **child, cx, child_bc)
            }
            None => Size::ZERO,
        };
        let size = own.constrain(Size::new(child_size.w + left + right, child_size.h + top + bottom));
        if let Some(child) = &mut self.child {
            let x = left + self.place.0.offset(size.w - left - right, child_size.w);
            let y = top + self.place.1.offset(size.h - top - bottom, child_size.h);
            place(&mut **child, x, y);
        }
        size
    }

    fn paint(&mut self, cx: &mut PaintCx<'_, '_>) {
        let rect = self.base.rect;
        let radius = cx.theme.radius(self.radius);
        if let Some(color) = self.background.resolve(cx.theme) {
            cx.canvas.fill_rounded(rect, radius, color);
        }
        if let Some(color) = self.border.resolve(cx.theme) {
            cx.canvas.stroke_rounded(rect, radius, cx.theme.px(1.0) as f32, color);
        }
        if let Some(child) = &mut self.child {
            // What does not fit is cut off, not drawn over the neighbours.
            cx.canvas.push_clip(rect);
            cx.child(&mut **child);
            cx.canvas.pop_clip();
        }
    }

    fn for_each_child(&mut self, f: &mut dyn FnMut(&mut dyn Widget<M>)) {
        if let Some(child) = &mut self.child {
            f(&mut **child);
        }
    }
}

/// Empty room: fixed, or as much as a row or column has left
/// (`row().flex(1, spacer())`).
pub fn spacer<M>() -> Panel<M> {
    Panel::empty()
}

/// Children on top of one another, the last one in front. Each is placed
/// in the stack's box by its own [`Place`] pair.
pub struct Stack<M> {
    base: Base,
    children: Vec<(Box<dyn Widget<M>>, Place, Place)>,
}

impl<M> std::fmt::Debug for Stack<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Stack").field("children", &self.children.len()).finish()
    }
}

impl<M> Default for Stack<M> {
    fn default() -> Self {
        Self { base: Base::default(), children: Vec::new() }
    }
}

impl<M> Stack<M> {
    pub fn new() -> Self {
        Self::default()
    }

    /// A child filling the whole stack.
    pub fn child(self, widget: impl Widget<M> + 'static) -> Self {
        self.placed(Place::Fill, Place::Fill, widget)
    }

    /// A child of its own size at a place in the stack (a badge in a
    /// corner, a "jump to bottom" button over a list).
    pub fn placed(mut self, horizontal: Place, vertical: Place, widget: impl Widget<M> + 'static) -> Self {
        self.children.push((Box::new(widget), horizontal, vertical));
        self
    }
}

impl<M: 'static> Widget<M> for Stack<M> {
    fn base(&self) -> &Base {
        &self.base
    }

    fn base_mut(&mut self) -> &mut Base {
        &mut self.base
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_>, bc: Constraints) -> Size {
        // The stack is as large as its largest child, or as the room
        // offered when a child wants to fill it.
        let mut size = bc.min;
        for (child, horizontal, vertical) in &mut self.children {
            let mut child_bc = bc.loosen();
            if *horizontal == Place::Fill && bc.is_width_bounded() {
                child_bc.min.w = bc.max.w;
            }
            if *vertical == Place::Fill && bc.is_height_bounded() {
                child_bc.min.h = bc.max.h;
            }
            let s = measure(&mut **child, cx, child_bc);
            size = Size::new(size.w.max(s.w), size.h.max(s.h));
        }
        for (child, horizontal, vertical) in &mut self.children {
            let s = child.base().rect.size();
            place(&mut **child, horizontal.offset(size.w, s.w), vertical.offset(size.h, s.h));
        }
        size
    }

    fn paint(&mut self, cx: &mut PaintCx<'_, '_>) {
        for (child, ..) in &mut self.children {
            cx.child(&mut **child);
        }
    }

    fn for_each_child(&mut self, f: &mut dyn FnMut(&mut dyn Widget<M>)) {
        for (child, ..) in &mut self.children {
            f(&mut **child);
        }
    }
}

/// Holds one child that the application swaps for another: the place
/// where a screen changes (`ui.with::<Slot<_>, _>(id, |slot| slot.set(..))`).
pub struct Slot<M> {
    base: Base,
    child: Box<dyn Widget<M>>,
}

impl<M> std::fmt::Debug for Slot<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Slot").field("rect", &self.base.rect).finish_non_exhaustive()
    }
}

impl<M> Slot<M> {
    pub fn new(child: impl Widget<M> + 'static) -> Self {
        Self { base: Base::default(), child: Box::new(child) }
    }

    pub fn set(&mut self, child: impl Widget<M> + 'static) {
        self.child = Box::new(child);
    }

    pub fn set_boxed(&mut self, child: Box<dyn Widget<M>>) {
        self.child = child;
    }
}

impl<M: 'static> Widget<M> for Slot<M> {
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

    fn for_each_child(&mut self, f: &mut dyn FnMut(&mut dyn Widget<M>)) {
        f(&mut *self.child);
    }
}

/// A child that reports a message each time its timer runs out: the
/// widget a timer asked for with [`crate::Ui::request_timer`] goes to (a
/// clock that is drawn again each minute). Otherwise just its child.
pub struct Ticker<M> {
    base: Base,
    child: Box<dyn Widget<M>>,
    message: M,
}

impl<M> std::fmt::Debug for Ticker<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ticker").field("rect", &self.base.rect).finish_non_exhaustive()
    }
}

impl<M> Ticker<M> {
    pub fn new(child: Box<dyn Widget<M>>, message: M) -> Self {
        Self { base: Base::default(), child, message }
    }
}

impl<M: Clone + 'static> Widget<M> for Ticker<M> {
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
        if matches!(event, Event::Timer) {
            cx.emit(self.message.clone());
            return true;
        }
        // Whatever it ticks for stays usable: a click in a status line.
        route_to_children(self, cx, event)
    }

    fn for_each_child(&mut self, f: &mut dyn FnMut(&mut dyn Widget<M>)) {
        f(&mut *self.child);
    }
}

/// A thin line between things.
#[derive(Debug)]
pub struct Separator {
    base: Base,
    axis: Axis,
    paint: Paint,
    /// How much of the paint shows over the background (255: all of it).
    strength: u8,
}

impl Separator {
    /// A line across a column.
    pub fn horizontal() -> Self {
        Self { base: Base::default(), axis: Axis::Horizontal, paint: Paint::Border, strength: 255 }
    }

    /// A line down a row.
    pub fn vertical() -> Self {
        Self { base: Base::default(), axis: Axis::Vertical, paint: Paint::Border, strength: 255 }
    }

    /// The line in `paint` instead of the border colour, mixed into the
    /// background: `strength` 255 is the paint itself.
    pub fn color(mut self, paint: Paint, strength: u8) -> Self {
        self.paint = paint;
        self.strength = strength;
        self
    }
}

impl<M: 'static> Widget<M> for Separator {
    fn base(&self) -> &Base {
        &self.base
    }

    fn base_mut(&mut self) -> &mut Base {
        &mut self.base
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_>, bc: Constraints) -> Size {
        let line = cx.theme.px(1.0);
        let along = |max: i32, min: i32| if max < UNBOUNDED { max } else { min };
        match self.axis {
            Axis::Horizontal => Size::new(along(bc.max.w, bc.min.w), line),
            Axis::Vertical => Size::new(line, along(bc.max.h, bc.min.h)),
        }
    }

    fn paint(&mut self, cx: &mut PaintCx<'_, '_>) {
        let color = self.paint.resolve(cx.theme).unwrap_or(cx.theme.border);
        let color = if self.strength == 255 { color } else { cx.theme.background.mix(color, self.strength) };
        cx.canvas.fill_rect(self.base.rect, color);
    }
}

/// Two panes side by side with a divider the user can drag.
pub struct Split<M> {
    base: Base,
    first: Box<dyn Widget<M>>,
    second: Box<dyn Widget<M>>,
    /// Width of the first pane in logical pixels.
    position: f32,
    min_first: f32,
    min_second: f32,
    /// Pointer offset from the divider while dragging.
    drag: Option<i32>,
    on_resize: Option<Box<dyn Fn(f32) -> M>>,
}

impl<M> std::fmt::Debug for Split<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Split").field("position", &self.position).finish_non_exhaustive()
    }
}

/// The divider reacts this far to either side of its line (logical pixels).
const GRIP: f32 = 4.0;

impl<M> Split<M> {
    /// `position` is the first pane's width in logical pixels.
    pub fn new(first: impl Widget<M> + 'static, second: impl Widget<M> + 'static, position: f32) -> Self {
        Self {
            base: Base::default(),
            first: Box::new(first),
            second: Box::new(second),
            position,
            min_first: 120.0,
            min_second: 200.0,
            drag: None,
            on_resize: None,
        }
    }

    /// The least width of each pane, in logical pixels.
    pub fn min_sizes(mut self, first: f32, second: f32) -> Self {
        self.min_first = first;
        self.min_second = second;
        self
    }

    /// Called with the new position when the user lets go of the divider
    /// (to remember it).
    pub fn on_resize(mut self, f: impl Fn(f32) -> M + 'static) -> Self {
        self.on_resize = Some(Box::new(f));
        self
    }

    pub fn position(&self) -> f32 {
        self.position
    }

    pub fn set_position(&mut self, position: f32) {
        self.position = position;
    }

    /// The first pane's width for a total width: the wanted position,
    /// kept within both minimums (the first pane's wins in a window too
    /// narrow for both).
    fn first_width(&self, theme: &Theme, total: i32) -> i32 {
        split_position(theme.px(self.position), theme.px(self.min_first), theme.px(self.min_second), total)
    }

    fn divider(&self) -> Rect {
        let first = self.first.base().rect;
        Rect::new(first.right(), self.base.rect.y, self.second.base().rect.x - first.right(), self.base.rect.h)
    }
}

pub(crate) fn split_position(wanted: i32, min_first: i32, min_second: i32, total: i32) -> i32 {
    wanted.min(total - min_second).max(min_first).clamp(0, total.max(0))
}

impl<M: 'static> Widget<M> for Split<M> {
    fn base(&self) -> &Base {
        &self.base
    }

    fn base_mut(&mut self) -> &mut Base {
        &mut self.base
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_>, bc: Constraints) -> Size {
        let size = bc.constrain(bc.max);
        let line = cx.theme.px(1.0);
        let first = self.first_width(cx.theme, size.w - line);
        measure(&mut *self.first, cx, Constraints::tight(Size::new(first, size.h)));
        place(&mut *self.first, 0, 0);
        let second = (size.w - first - line).max(0);
        measure(&mut *self.second, cx, Constraints::tight(Size::new(second, size.h)));
        place(&mut *self.second, first + line, 0);
        size
    }

    fn paint(&mut self, cx: &mut PaintCx<'_, '_>) {
        cx.child(&mut *self.first);
        cx.child(&mut *self.second);
        let active = self.drag.is_some() || cx.is_hot(self.base.id);
        let color = if active { cx.theme.accent } else { cx.theme.border };
        cx.canvas.fill_rect(self.divider(), color);
    }

    fn event(&mut self, cx: &mut EventCx<'_, M>, event: &Event) -> bool {
        let id = self.base.id;
        let grip = cx.theme.px(GRIP);
        let on_divider = |pos: Point, divider: Rect| divider.inset_xy(-grip, 0).contains(pos);
        match event {
            Event::PointerMove { pos, .. } if self.drag.is_some() => {
                let offset = self.drag.unwrap_or(0);
                let wanted = pos.x - offset - self.base.rect.x;
                self.position = wanted as f32 / cx.theme.scale;
                // Keep what is stored within the limits, so dragging back
                // reacts at once.
                let total = self.base.rect.w - cx.theme.px(1.0);
                self.position = self.first_width(cx.theme, total) as f32 / cx.theme.scale;
                cx.set_cursor(Cursor::ResizeHorizontal);
                cx.request_layout();
                true
            }
            Event::PointerUp { .. } if self.drag.is_some() => {
                self.drag = None;
                if let Some(on_resize) = &self.on_resize {
                    cx.emit(on_resize(self.position));
                }
                cx.request_paint(self.divider().inset_xy(-grip, 0));
                true
            }
            Event::PointerMove { pos, .. } if on_divider(*pos, self.divider()) => {
                if !cx.is_hot(id) {
                    cx.request_paint(self.divider());
                }
                cx.set_hot(id);
                cx.set_cursor(Cursor::ResizeHorizontal);
                true
            }
            Event::PointerDown { pos, button: PointerButton::Left, .. } if on_divider(*pos, self.divider()) => {
                self.drag = Some(pos.x - self.divider().x);
                cx.capture_pointer(id);
                cx.request_paint(self.divider());
                true
            }
            Event::PointerLeave => {
                cx.request_paint(self.divider());
                true
            }
            _ => route_to_children(self, cx, event),
        }
    }

    fn for_each_child(&mut self, f: &mut dyn FnMut(&mut dyn Widget<M>)) {
        f(&mut *self.first);
        f(&mut *self.second);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flex_shares_add_up_exactly() {
        assert_eq!(flex_shares(100, 40, &[1, 1]), [30, 30]);
        assert_eq!(flex_shares(100, 0, &[1, 1, 1]), [33, 33, 34]);
        assert_eq!(flex_shares(100, 0, &[1, 3]), [25, 75]);
        assert_eq!(flex_shares(10, 50, &[1, 2]), [0, 0], "nothing left to share");
        assert_eq!(flex_shares(100, 0, &[]), Vec::<i32>::new());
        for available in [0, 1, 7, 99, 1001] {
            let shares = flex_shares(available, 0, &[3, 1, 2, 5]);
            assert_eq!(shares.iter().sum::<i32>(), available);
            assert!(shares.iter().all(|s| *s >= 0));
        }
    }

    #[test]
    fn split_position_respects_minimums() {
        assert_eq!(split_position(300, 100, 200, 1000), 300);
        assert_eq!(split_position(50, 100, 200, 1000), 100);
        assert_eq!(split_position(900, 100, 200, 1000), 800);
        // Too narrow for both: the first pane keeps its minimum, but
        // never more than there is.
        assert_eq!(split_position(300, 100, 200, 250), 100);
        assert_eq!(split_position(300, 100, 200, 60), 60);
        assert_eq!(split_position(300, 100, 200, -5), 0);
    }
}
