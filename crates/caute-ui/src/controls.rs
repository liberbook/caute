//! Small controls: button, checkbox and toggle, badge, avatar, progress
//! bar, picture, and a clickable area around anything.

use std::rc::Rc;

use caute_draw::{
    decode_image, fit_size, hash_bytes, image_size, Bitmap, Color, Fit, FontMetrics, ImageKey, Point, Rect, Size,
    Span, TextLayout, TextOptions, TextStyle, Theme,
};

use crate::core::{
    measure, place, route_to_children, Base, Constraints, Cursor, Event, EventCx, Key, LayoutCx, PaintCx,
    PointerButton, Widget, UNBOUNDED,
};
use crate::icons::Icon;
use crate::layout::Paint;

/// One line of interface text, measured and drawn in one go. For the
/// few words on a control this is cheap enough not to cache.
pub(crate) struct Line<'a> {
    text: &'a str,
    spans: [Span; 1],
    layout: TextLayout,
}

impl<'a> Line<'a> {
    pub fn new(fonts: &dyn FontMetrics, theme: &Theme, text: &'a str, style: TextStyle, max_width: f32) -> Self {
        let mut spans = [Span { end: usize::MAX, style }];
        let mut options = TextOptions::single_line(max_width);
        crate::text::fit_to_theme(fonts, theme, &mut spans, &mut options);
        let layout = TextLayout::new(fonts, text, &spans, &options);
        Self { text, spans, layout }
    }

    pub fn width(&self) -> i32 {
        self.layout.width().ceil() as i32
    }

    pub fn height(&self) -> i32 {
        self.layout.height()
    }

    /// Draw with the left edge at `x`, centred vertically on `center_y`.
    pub fn paint(&self, cx: &mut PaintCx<'_, '_>, x: i32, center_y: i32, color: Color) {
        let origin = Point::new(x, center_y - self.layout.height() / 2);
        self.layout.paint(cx.canvas, cx.fonts, self.text, &self.spans, origin, color);
    }
}

pub(crate) fn ui_style(theme: &Theme) -> TextStyle {
    TextStyle::new(theme.text_px())
}

/// A ring around a control that has the keyboard focus.
pub(crate) fn focus_ring(cx: &mut PaintCx<'_, '_>, rect: Rect, radius: f32) {
    let grow = cx.theme.px(2.0);
    cx.canvas.stroke_rounded(rect.inset(-grow), radius + grow as f32, cx.theme.pxf(2.0).max(1.0), cx.theme.accent);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonKind {
    /// The main action: filled with the accent colour.
    Primary,
    /// An ordinary action: outlined.
    Secondary,
    /// No frame until the pointer is over it: toolbars, icon buttons.
    Flat,
    /// A destructive action.
    Danger,
}

type Action<M> = Box<dyn Fn() -> M>;

/// A push button with a label, an icon, or both.
pub struct Button<M> {
    base: Base,
    label: String,
    icon: Option<Icon>,
    kind: ButtonKind,
    enabled: bool,
    on_click: Option<Action<M>>,
    /// Close the menu or dialog the button is in when it is pressed.
    closes_layer: bool,
    /// The colour of a flat button's label and icon (`None`: the text colour).
    ink: Option<Paint>,
    pressed: bool,
    /// Set when the button is activated; for composite widgets that own
    /// a button and ask it rather than receive a message.
    clicked: bool,
}

impl<M> std::fmt::Debug for Button<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Button").field("label", &self.label).field("icon", &self.icon).finish_non_exhaustive()
    }
}

impl<M> Button<M> {
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            base: Base::default(),
            label: label.into(),
            icon: None,
            kind: ButtonKind::Secondary,
            enabled: true,
            on_click: None,
            closes_layer: false,
            ink: None,
            pressed: false,
            clicked: false,
        }
    }

    /// A square button showing only an icon.
    pub fn icon(icon: Icon) -> Self {
        Self { icon: Some(icon), kind: ButtonKind::Flat, ..Self::new("") }
    }

    pub fn with_icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn kind(mut self, kind: ButtonKind) -> Self {
        self.kind = kind;
        self
    }

    pub fn primary(self) -> Self {
        self.kind(ButtonKind::Primary)
    }

    pub fn flat(self) -> Self {
        self.kind(ButtonKind::Flat)
    }

    /// The colour of the label and icon of a flat button (e.g.
    /// `Paint::Accent` for a link-like action). Other kinds keep theirs.
    pub fn ink(mut self, ink: Paint) -> Self {
        self.ink = Some(ink);
        self
    }

    pub fn danger(self) -> Self {
        self.kind(ButtonKind::Danger)
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn on_click(mut self, f: impl Fn() -> M + 'static) -> Self {
        self.on_click = Some(Box::new(f));
        self
    }

    pub fn closes_layer(mut self) -> Self {
        self.closes_layer = true;
        self
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    /// The words on the button.
    pub fn label(&self) -> &str {
        &self.label
    }

    pub fn set_label(&mut self, label: impl Into<String>) {
        self.label = label.into();
    }

    /// Whether the button was activated since this was last asked.
    pub fn take_clicked(&mut self) -> bool {
        std::mem::take(&mut self.clicked)
    }

    fn activate(&mut self, cx: &mut EventCx<'_, M>) {
        self.clicked = true;
        if let Some(on_click) = &self.on_click {
            cx.emit(on_click());
        }
        if self.closes_layer {
            cx.close_layer();
        }
    }

    fn style(&self, theme: &Theme) -> TextStyle {
        let style = ui_style(theme);
        if self.kind == ButtonKind::Primary {
            style.bold()
        } else {
            style
        }
    }
}

const BUTTON_HEIGHT: f32 = 32.0;
const ICON_SIZE: f32 = 20.0;

impl<M: 'static> Widget<M> for Button<M> {
    fn base(&self) -> &Base {
        &self.base
    }

    fn base_mut(&mut self) -> &mut Base {
        &mut self.base
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_>, bc: Constraints) -> Size {
        let theme = cx.theme;
        let height = theme.px(BUTTON_HEIGHT);
        if self.label.is_empty() {
            return Size::new(height, height);
        }
        let pad = theme.px(14.0);
        let icon = if self.icon.is_some() { theme.px(ICON_SIZE) + theme.px(6.0) } else { 0 };
        let room = if bc.is_width_bounded() { (bc.max.w - 2 * pad - icon).max(0) as f32 } else { f32::INFINITY };
        let text = Line::new(cx.fonts.metrics(), cx.theme, &self.label, self.style(theme), room);
        Size::new(text.width() + 2 * pad + icon, height)
    }

    fn paint(&mut self, cx: &mut PaintCx<'_, '_>) {
        let theme = cx.theme;
        let rect = self.base.rect;
        let id = self.base.id;
        let hot = self.enabled && cx.is_hot(id);
        let down = hot && self.pressed;
        let radius = theme.radius(8.0);
        let (fill, ink, frame) = match self.kind {
            ButtonKind::Primary => {
                let fill = if down {
                    theme.accent.mix(Color::BLACK, 40)
                } else if hot {
                    theme.accent.mix(theme.on_accent, 28)
                } else {
                    theme.accent
                };
                (Some(fill), theme.on_accent, None)
            }
            ButtonKind::Secondary | ButtonKind::Danger => {
                let ink = if self.kind == ButtonKind::Danger { theme.danger } else { theme.text };
                let fill = if down { theme.border } else if hot { theme.surface_hover } else { theme.surface };
                (Some(fill), ink, Some(theme.border))
            }
            ButtonKind::Flat => {
                let fill = if down { Some(theme.border) } else if hot { Some(theme.surface_hover) } else { None };
                (fill, self.ink.and_then(|ink| ink.resolve(theme)).unwrap_or(theme.text), None)
            }
        };
        // A disabled button is the same, faded into what is behind it.
        let fade = |color: Color| if self.enabled { color } else { color.mix(theme.surface, 150) };
        if let Some(fill) = fill {
            cx.canvas.fill_rounded(rect, radius, fade(fill));
        }
        if let Some(frame) = frame {
            cx.canvas.stroke_rounded(rect, radius, theme.pxf(1.0).max(1.0), frame);
        }
        if cx.is_focused(id) && cx.state.focus_visible {
            focus_ring(cx, rect, radius);
        }
        let ink = fade(ink);
        let icon_size = theme.px(ICON_SIZE);
        let center = rect.center();
        if self.label.is_empty() {
            if let Some(icon) = self.icon {
                cx.icons.draw(cx.canvas, icon, center, icon_size, ink);
            }
            return;
        }
        let pad = theme.px(14.0);
        let icon_room = if self.icon.is_some() { icon_size + theme.px(6.0) } else { 0 };
        let text = Line::new(cx.fonts.metrics(), cx.theme, &self.label, self.style(theme), (rect.w - 2 * pad - icon_room) as f32);
        let mut x = rect.x + (rect.w - text.width() - icon_room) / 2;
        if let Some(icon) = self.icon {
            cx.icons.draw(cx.canvas, icon, Point::new(x + icon_size / 2, center.y), icon_size, ink);
            x += icon_room;
        }
        text.paint(cx, x, center.y, ink);
    }

    fn event(&mut self, cx: &mut EventCx<'_, M>, event: &Event) -> bool {
        let id = self.base.id;
        let rect = self.base.rect;
        if !self.enabled {
            // Still swallows the pointer, so that what is behind a
            // disabled button does not react in its place.
            return event.position().is_some();
        }
        match event {
            Event::PointerMove { .. } => {
                if !cx.is_hot(id) {
                    cx.request_paint(rect);
                }
                cx.set_hot(id);
                cx.set_cursor(Cursor::Pointer);
                true
            }
            Event::PointerLeave => {
                cx.request_paint(rect);
                true
            }
            Event::PointerDown { button: PointerButton::Left, .. } => {
                self.pressed = true;
                cx.capture_pointer(id);
                cx.request_paint(rect);
                true
            }
            Event::PointerUp { pos, button: PointerButton::Left, .. } => {
                let was_pressed = std::mem::take(&mut self.pressed);
                cx.request_paint(rect);
                if was_pressed && rect.contains(*pos) {
                    self.activate(cx);
                }
                true
            }
            // Space always presses the focused button. Enter does only
            // when the user moved the focus here: a dialog puts the focus
            // on its first control by itself, and Enter must then still
            // mean the dialog's default action.
            Event::Key(key)
                if !key.mods.is_command()
                    && (key.key == Key::Char(' ') || (key.key == Key::Enter && cx.state.focus_visible)) =>
            {
                self.activate(cx);
                cx.request_paint(rect);
                true
            }
            Event::Focus(_) => {
                cx.request_paint(rect.inset(-cx.theme.px(4.0)));
                true
            }
            _ => false,
        }
    }

    fn focusable(&self) -> bool {
        self.enabled
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CheckStyle {
    Box,
    Switch,
}

type Toggled<M> = Box<dyn Fn(bool) -> M>;

/// A checkbox or, with [`Checkbox::toggle`], a switch; both with an
/// optional label that is part of the click area.
pub struct Checkbox<M> {
    base: Base,
    label: String,
    checked: bool,
    style: CheckStyle,
    on_toggle: Option<Toggled<M>>,
    pressed: bool,
}

/// A switch: a [`Checkbox`] drawn as a sliding knob.
pub type Toggle<M> = Checkbox<M>;

impl<M> std::fmt::Debug for Checkbox<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Checkbox").field("label", &self.label).field("checked", &self.checked).finish()
    }
}

impl<M> Checkbox<M> {
    pub fn new(label: impl Into<String>, checked: bool) -> Self {
        Self { base: Base::default(), label: label.into(), checked, style: CheckStyle::Box, on_toggle: None, pressed: false }
    }

    /// The same control drawn as a switch.
    pub fn toggle(label: impl Into<String>, checked: bool) -> Self {
        Self { style: CheckStyle::Switch, ..Self::new(label, checked) }
    }

    pub fn on_toggle(mut self, f: impl Fn(bool) -> M + 'static) -> Self {
        self.on_toggle = Some(Box::new(f));
        self
    }

    pub fn is_checked(&self) -> bool {
        self.checked
    }

    pub fn set_checked(&mut self, checked: bool) {
        self.checked = checked;
    }

    fn mark_size(&self, theme: &Theme) -> Size {
        match self.style {
            CheckStyle::Box => Size::new(theme.px(18.0), theme.px(18.0)),
            CheckStyle::Switch => Size::new(theme.px(36.0), theme.px(20.0)),
        }
    }

    fn flip(&mut self, cx: &mut EventCx<'_, M>) {
        self.checked = !self.checked;
        if let Some(on_toggle) = &self.on_toggle {
            cx.emit(on_toggle(self.checked));
        }
        cx.request_paint(self.base.rect);
    }
}

impl<M: 'static> Widget<M> for Checkbox<M> {
    fn base(&self) -> &Base {
        &self.base
    }

    fn base_mut(&mut self) -> &mut Base {
        &mut self.base
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_>, bc: Constraints) -> Size {
        let mark = self.mark_size(cx.theme);
        let height = cx.theme.px(28.0);
        if self.label.is_empty() {
            return Size::new(mark.w, height);
        }
        let gap = cx.theme.px(8.0);
        let room = if bc.is_width_bounded() { (bc.max.w - mark.w - gap).max(0) as f32 } else { f32::INFINITY };
        let text = Line::new(cx.fonts.metrics(), cx.theme, &self.label, ui_style(cx.theme), room);
        Size::new(mark.w + gap + text.width(), height.max(text.height()))
    }

    fn paint(&mut self, cx: &mut PaintCx<'_, '_>) {
        let theme = cx.theme;
        let rect = self.base.rect;
        let mark = self.mark_size(theme);
        let hot = cx.is_hot(self.base.id);
        let mark_rect = Rect::new(rect.x, rect.y + (rect.h - mark.h) / 2, mark.w, mark.h);
        match self.style {
            CheckStyle::Box => {
                let radius = theme.radius(4.0);
                if self.checked {
                    cx.canvas.fill_rounded(mark_rect, radius, theme.accent);
                    cx.icons.draw(cx.canvas, Icon::Check, mark_rect.center(), mark.w, theme.on_accent);
                } else {
                    cx.canvas.fill_rounded(mark_rect, radius, theme.background);
                    let frame = if hot { theme.muted } else { theme.border.mix(theme.muted, 100) };
                    cx.canvas.stroke_rounded(mark_rect, radius, theme.pxf(1.5).max(1.0), frame);
                }
            }
            CheckStyle::Switch => {
                let track = if self.checked { theme.accent } else { theme.border.mix(theme.muted, 90) };
                cx.canvas.fill_rounded(mark_rect, mark.h as f32 / 2.0, track);
                let inset = theme.px(2.0);
                let knob = mark.h - 2 * inset;
                let x = if self.checked { mark_rect.right() - inset - knob } else { mark_rect.x + inset };
                cx.canvas.fill_circle(Rect::new(x, mark_rect.y + inset, knob, knob), Color::WHITE);
            }
        }
        if cx.is_focused(self.base.id) && cx.state.focus_visible {
            focus_ring(cx, mark_rect, mark.h as f32 / 4.0);
        }
        if !self.label.is_empty() {
            let x = rect.x + mark.w + theme.px(8.0);
            let text = Line::new(cx.fonts.metrics(), cx.theme, &self.label, ui_style(theme), (rect.right() - x) as f32);
            text.paint(cx, x, rect.center().y, theme.text);
        }
    }

    fn event(&mut self, cx: &mut EventCx<'_, M>, event: &Event) -> bool {
        let id = self.base.id;
        match event {
            Event::PointerMove { .. } => {
                if !cx.is_hot(id) {
                    cx.request_paint(self.base.rect);
                }
                cx.set_hot(id);
                cx.set_cursor(Cursor::Pointer);
                true
            }
            Event::PointerLeave => {
                cx.request_paint(self.base.rect);
                true
            }
            Event::PointerDown { button: PointerButton::Left, .. } => {
                self.pressed = true;
                cx.capture_pointer(id);
                true
            }
            Event::PointerUp { pos, button: PointerButton::Left, .. } => {
                // Without a press of its own it is the end of another click,
                // such as the one that closed a menu.
                if std::mem::take(&mut self.pressed) && self.base.rect.contains(*pos) {
                    self.flip(cx);
                }
                true
            }
            Event::Key(key) if !key.mods.is_command() && matches!(key.key, Key::Enter | Key::Char(' ')) => {
                self.flip(cx);
                true
            }
            Event::Focus(_) => {
                cx.request_paint(self.base.rect.inset(-cx.theme.px(4.0)));
                true
            }
            _ => false,
        }
    }

    fn focusable(&self) -> bool {
        true
    }
}

/// A small pill with a count or a word: unread messages, a status.
#[derive(Debug)]
pub struct Badge {
    base: Base,
    text: String,
    fill: Paint,
    ink: Paint,
}

impl Badge {
    pub fn new(text: impl Into<String>) -> Self {
        Self { base: Base::default(), text: text.into(), fill: Paint::Accent, ink: Paint::OnAccent }
    }

    /// A count, shown as "99+" beyond two digits.
    pub fn count(count: u32) -> Self {
        Self::new(if count > 99 { "99+".to_owned() } else { count.to_string() })
    }

    /// A quieter badge (a muted chat).
    pub fn muted(mut self) -> Self {
        self.fill = Paint::Muted;
        self
    }

    pub fn colors(mut self, fill: Paint, ink: Paint) -> Self {
        self.fill = fill;
        self.ink = ink;
        self
    }

    pub fn set_text(&mut self, text: impl Into<String>) {
        self.text = text.into();
    }

    fn style(theme: &Theme) -> TextStyle {
        TextStyle::new(theme.pxf(11.5)).bold()
    }
}

impl<M: 'static> Widget<M> for Badge {
    fn base(&self) -> &Base {
        &self.base
    }

    fn base_mut(&mut self) -> &mut Base {
        &mut self.base
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_>, _bc: Constraints) -> Size {
        let height = cx.theme.px(18.0);
        let text = Line::new(cx.fonts.metrics(), cx.theme, &self.text, Self::style(cx.theme), f32::INFINITY);
        Size::new((text.width() + cx.theme.px(10.0)).max(height), height)
    }

    fn paint(&mut self, cx: &mut PaintCx<'_, '_>) {
        let rect = self.base.rect;
        let fill = self.fill.resolve(cx.theme).unwrap_or(cx.theme.accent);
        let ink = self.ink.resolve(cx.theme).unwrap_or(cx.theme.on_accent);
        cx.canvas.fill_rounded(rect, rect.h as f32 / 2.0 * cx.theme.corners, fill);
        let text = Line::new(cx.fonts.metrics(), cx.theme, &self.text, Self::style(cx.theme), f32::INFINITY);
        text.paint(cx, rect.x + (rect.w - text.width()) / 2, rect.center().y, ink);
    }
}

/// Most pixels of a picture that arrives inside a message or a profile.
/// Anyone can send one, and a few bytes can claim any size, so what it may
/// cost to draw is bounded here (16 MB of pixels). The official apps make
/// them of at most 14 kB, which is far fewer pixels, even in one colour.
const MAX_INLINE_PIXELS: u64 = 4 * 1024 * 1024;

/// An encoded picture (the bytes of a JPEG, PNG, GIF or WebP file) that
/// widgets share and decode when first painted.
#[derive(Debug, Clone)]
pub struct ImageSource {
    key: u64,
    bytes: Rc<[u8]>,
    natural: Option<(u32, u32)>,
}

impl ImageSource {
    pub fn from_bytes(bytes: impl Into<Rc<[u8]>>) -> Self {
        let bytes = bytes.into();
        Self { key: hash_bytes(&bytes), natural: image_size(&bytes), bytes }
    }

    /// From a `data:image/...;base64,...` URI, as chat thumbnails arrive.
    /// `None` also for one with more pixels than a thumbnail has any use for.
    pub fn from_data_uri(uri: &str) -> Option<Self> {
        let pixels = |(width, height)| u64::from(width) * u64::from(height);
        caute_draw::decode_data_uri(uri)
            .map(Self::from_bytes)
            .filter(|source| source.natural.is_none_or(|size| pixels(size) <= MAX_INLINE_PIXELS))
    }

    /// The picture's own size in pixels, if its header could be read.
    pub fn natural_size(&self) -> Option<(u32, u32)> {
        self.natural
    }

    fn bitmap(&self, cx: &PaintCx<'_, '_>, width: i32, height: i32, fit: Fit) -> Option<Rc<Bitmap>> {
        let (width, height) = (width.max(1) as u32, height.max(1) as u32);
        let key = ImageKey { source: self.key, width, height, fit };
        cx.images.get_or_insert(key, || decode_image(&self.bytes, width, height, fit))
    }
}

/// A person or group: a picture cut to a circle, or initials on a colour
/// chosen from the name.
#[derive(Debug)]
pub struct Avatar {
    base: Base,
    name: String,
    image: Option<ImageSource>,
    /// Diameter in logical pixels.
    size: f32,
    /// `Some(radius)`: a rounded square with corners of this radius
    /// (logical pixels), not a circle.
    square: Option<f32>,
    /// `Some(ink)`: initials in this colour on the band colour with a rule
    /// around it, in the monospace face (quiet), not white on a colour.
    quiet: Option<Paint>,
}

/// Background colours for avatars without a picture; all take white text.
const AVATAR_COLORS: [u32; 8] =
    [0x3F7FD9, 0x2E9D6B, 0xC2573B, 0x8A5FC7, 0xB8872B, 0x2B97A8, 0xC4487D, 0x5E6F8A];

impl Avatar {
    pub fn new(name: impl Into<String>) -> Self {
        Self { base: Base::default(), name: name.into(), image: None, size: 40.0, square: None, quiet: None }
    }

    /// A rounded square with corners of `radius` logical pixels.
    pub fn square(mut self, radius: f32) -> Self {
        self.square = Some(radius);
        self
    }

    /// Initials in `ink` on the theme's band with a one-pixel rule around.
    pub fn quiet(mut self, ink: Paint) -> Self {
        self.quiet = Some(ink);
        self
    }

    pub fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }

    pub fn image(mut self, image: Option<ImageSource>) -> Self {
        self.image = image;
        self
    }

    pub fn set_image(&mut self, image: Option<ImageSource>) {
        self.image = image;
    }

    /// Up to two initials: the first letters of the first two words
    /// that start with a letter or a digit. A name without any (only
    /// emoji, say) gives its first character.
    pub fn initials(name: &str) -> String {
        fn first_cluster(word: &str) -> Option<&str> {
            caute_draw::segment::clusters(word).next().map(|(_, cluster)| cluster)
        }
        let mut letters = name
            .split_whitespace()
            .filter_map(first_cluster)
            .filter(|cluster| cluster.chars().next().is_some_and(char::is_alphanumeric));
        match (letters.next(), letters.next()) {
            (Some(first), second) => format!("{first}{}", second.unwrap_or("")).to_uppercase(),
            (None, _) => first_cluster(name.trim()).unwrap_or("?").to_owned(),
        }
    }

    /// The colour of a name written as text, matching its avatar's, dark
    /// enough (light theme) or light enough (dark theme) to read as small text.
    pub fn text_color(name: &str, dark: bool) -> Color {
        let base = Self::color(name);
        if dark {
            base.mix(Color::WHITE, 110)
        } else {
            base.mix(Color::BLACK, 70)
        }
    }

    fn color(name: &str) -> Color {
        Color::hex(AVATAR_COLORS[(hash_bytes(name.as_bytes()) % AVATAR_COLORS.len() as u64) as usize])
    }
}

impl<M: 'static> Widget<M> for Avatar {
    fn base(&self) -> &Base {
        &self.base
    }

    fn base_mut(&mut self) -> &mut Base {
        &mut self.base
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_>, _bc: Constraints) -> Size {
        let side = cx.theme.px(self.size);
        Size::new(side, side)
    }

    fn paint(&mut self, cx: &mut PaintCx<'_, '_>) {
        let rect = self.base.rect;
        let side = rect.w.min(rect.h);
        let picture = self.image.as_ref().and_then(|image| image.bitmap(cx, side, side, Fit::Cover));
        let round = match self.square {
            Some(radius) => cx.theme.pxf(radius).min(side as f32 / 2.0),
            None => side as f32 / 2.0,
        };
        let square = Rect::new(rect.x, rect.y, side, side);
        if let Some(bitmap) = picture {
            cx.canvas.draw_bitmap_rounded(&bitmap, rect.x, rect.y, round);
            return;
        }
        let initials = Self::initials(&self.name);
        let (style, ink) = match self.quiet {
            Some(ink) => {
                cx.canvas.fill_rounded(square, round, cx.theme.band);
                cx.canvas.stroke_rounded(square, round, cx.theme.pxf(1.0).max(1.0), cx.theme.rule);
                (TextStyle::new(side as f32 * 0.37).bold().mono(), ink.resolve(cx.theme).unwrap_or(cx.theme.text))
            }
            None => {
                cx.canvas.fill_rounded(square, round, Self::color(&self.name));
                (TextStyle::new(side as f32 * 0.4).bold(), Color::WHITE)
            }
        };
        let text = Line::new(cx.fonts.metrics(), cx.theme, &initials, style, f32::INFINITY);
        text.paint(cx, rect.x + (side - text.width()) / 2, rect.y + side / 2, ink);
    }
}

/// How far something has got: a file transfer, a migration.
#[derive(Debug)]
pub struct ProgressBar {
    base: Base,
    /// 0.0 to 1.0.
    fraction: f32,
}

impl ProgressBar {
    pub fn new(fraction: f32) -> Self {
        let mut bar = Self { base: Base::default(), fraction: 0.0 };
        bar.set_fraction(fraction);
        bar
    }

    pub fn fraction(&self) -> f32 {
        self.fraction
    }

    pub fn set_fraction(&mut self, fraction: f32) {
        self.fraction = if fraction.is_finite() { fraction.clamp(0.0, 1.0) } else { 0.0 };
    }
}

impl<M: 'static> Widget<M> for ProgressBar {
    fn base(&self) -> &Base {
        &self.base
    }

    fn base_mut(&mut self) -> &mut Base {
        &mut self.base
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_>, bc: Constraints) -> Size {
        let width = if bc.is_width_bounded() { bc.max.w } else { cx.theme.px(160.0).max(bc.min.w) };
        Size::new(width, cx.theme.px(6.0))
    }

    fn paint(&mut self, cx: &mut PaintCx<'_, '_>) {
        let rect = self.base.rect;
        let radius = rect.h as f32 / 2.0 * cx.theme.corners;
        cx.canvas.fill_rounded(rect, radius, cx.theme.border);
        let done = (rect.w as f32 * self.fraction).round() as i32;
        if done > 0 {
            // Never narrower than it is tall, or the round ends collapse.
            let done = done.max(rect.h).min(rect.w);
            cx.canvas.fill_rounded(Rect::new(rect.x, rect.y, done, rect.h), radius, cx.theme.accent);
        }
    }
}

/// A picture, scaled to fit the room it is given.
#[derive(Debug)]
pub struct Image {
    base: Base,
    source: ImageSource,
    fit: Fit,
    /// Largest size in logical pixels.
    max: (f32, f32),
    /// Exact size in logical pixels, for [`Fit::Cover`].
    fixed: Option<(f32, f32)>,
    radius: f32,
}

impl Image {
    /// The whole picture, no larger than its own size, `max` or the room
    /// available.
    pub fn new(source: ImageSource) -> Self {
        Self { base: Base::default(), source, fit: Fit::Contain, max: (320.0, 320.0), fixed: None, radius: 0.0 }
    }

    /// Largest size in logical pixels.
    pub fn max_size(mut self, width: f32, height: f32) -> Self {
        self.max = (width, height);
        self
    }

    /// Fill a box of exactly this size (logical pixels), cropping the
    /// picture's overflowing sides.
    pub fn cover(mut self, width: f32, height: f32) -> Self {
        self.fit = Fit::Cover;
        self.fixed = Some((width, height));
        self
    }

    pub fn radius(mut self, radius: f32) -> Self {
        self.radius = radius;
        self
    }
}

/// The largest size with `natural`'s proportions inside `room`, enlarging
/// as well as shrinking; at least 1x1.
fn enlarge_to_fit(natural: (u32, u32), room: (u32, u32)) -> (u32, u32) {
    let (nw, nh) = (u64::from(natural.0.max(1)), u64::from(natural.1.max(1)));
    let (mw, mh) = (u64::from(room.0.max(1)), u64::from(room.1.max(1)));
    if nw * mh >= nh * mw {
        (mw as u32, ((nh * mw + nw / 2) / nw).clamp(1, mh) as u32)
    } else {
        (((nw * mh + nh / 2) / nh).clamp(1, mw) as u32, mh as u32)
    }
}

impl<M: 'static> Widget<M> for Image {
    fn base(&self) -> &Base {
        &self.base
    }

    fn base_mut(&mut self) -> &mut Base {
        &mut self.base
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_>, bc: Constraints) -> Size {
        let theme = cx.theme;
        if let Some((width, height)) = self.fixed {
            return Size::new(theme.px(width).min(bc.max.w), theme.px(height).min(bc.max.h));
        }
        let room = (
            theme.px(self.max.0).min(bc.max.w).max(1) as u32,
            theme.px(self.max.1).min(bc.max.h).max(1) as u32,
        );
        // A picture that cannot be read still takes a little room, where
        // a placeholder is drawn.
        let natural = self.source.natural_size().unwrap_or((120, 80));
        // Pictures are stored in physical pixels; show them at the
        // display's scale like everything else.
        let natural = ((natural.0 as f32 * theme.scale) as u32, (natural.1 as f32 * theme.scale) as u32);
        let (width, height) = fit_size(natural, room);
        Size::new(width as i32, height as i32)
    }

    fn paint(&mut self, cx: &mut PaintCx<'_, '_>) {
        let rect = self.base.rect;
        let radius = cx.theme.radius(self.radius);
        // `Fit::Contain` never enlarges a picture, but the box is laid out
        // at the display's scale (twice the picture's size at scale 2):
        // ask for the picture scaled to fill the box, proportions kept
        // (cropping is then at most a rounding pixel).
        let bitmap = match (self.fit, self.source.natural_size()) {
            (Fit::Contain, Some(natural)) => {
                let (w, h) = enlarge_to_fit(natural, (rect.w.max(1) as u32, rect.h.max(1) as u32));
                self.source.bitmap(cx, w as i32, h as i32, Fit::Cover)
            }
            _ => self.source.bitmap(cx, rect.w, rect.h, self.fit),
        };
        match bitmap {
            Some(bitmap) => {
                // With `Contain` the bitmap may be a pixel smaller than
                // the box in one direction; centre it.
                let x = rect.x + (rect.w - bitmap.width() as i32) / 2;
                let y = rect.y + (rect.h - bitmap.height() as i32) / 2;
                cx.canvas.draw_bitmap_rounded(&bitmap, x, y, radius);
            }
            None => {
                cx.canvas.fill_rounded(rect, radius, cx.theme.surface_hover);
                let side = cx.theme.px(24.0).min(rect.w).min(rect.h);
                cx.icons.draw(cx.canvas, Icon::Image, rect.center(), side, cx.theme.muted);
            }
        }
    }
}

type ContextAction<M> = Box<dyn Fn(Point) -> M>;

/// Makes anything clickable: a row of a chat list, a message bubble with
/// a context menu. Highlights under the pointer and when selected.
pub struct Pressable<M> {
    base: Base,
    child: Box<dyn Widget<M>>,
    on_click: Option<Action<M>>,
    on_double_click: Option<Action<M>>,
    /// Right click, with the pointer position (for a menu).
    on_context: Option<ContextAction<M>>,
    on_rest: Option<Action<M>>,
    selected: bool,
    highlight: bool,
    radius: f32,
    pressed: bool,
}

impl<M> std::fmt::Debug for Pressable<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pressable").field("selected", &self.selected).finish_non_exhaustive()
    }
}

impl<M> Pressable<M> {
    pub fn new(child: impl Widget<M> + 'static) -> Self {
        Self {
            base: Base::default(),
            child: Box::new(child),
            on_click: None,
            on_double_click: None,
            on_context: None,
            on_rest: None,
            selected: false,
            highlight: true,
            radius: 0.0,
            pressed: false,
        }
    }

    pub fn on_click(mut self, f: impl Fn() -> M + 'static) -> Self {
        self.on_click = Some(Box::new(f));
        self
    }

    pub fn on_double_click(mut self, f: impl Fn() -> M + 'static) -> Self {
        self.on_double_click = Some(Box::new(f));
        self
    }

    pub fn on_context(mut self, f: impl Fn(Point) -> M + 'static) -> Self {
        self.on_context = Some(Box::new(f));
        self
    }

    /// Called when the pointer rests on it: the application may answer with
    /// a few words ([`crate::Ui::show_tip`]).
    pub fn on_rest(mut self, f: impl Fn() -> M + 'static) -> Self {
        self.on_rest = Some(Box::new(f));
        self
    }

    /// Draw as the chosen one of its kind (the open chat in the list).
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Do not change the background under the pointer.
    pub fn no_highlight(mut self) -> Self {
        self.highlight = false;
        self
    }

    pub fn radius(mut self, radius: f32) -> Self {
        self.radius = radius;
        self
    }

    pub fn set_selected(&mut self, selected: bool) {
        self.selected = selected;
    }
}

impl<M: 'static> Widget<M> for Pressable<M> {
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
        let rect = self.base.rect;
        let radius = cx.theme.radius(self.radius);
        if self.selected {
            cx.canvas.fill_rounded(rect, radius, cx.theme.selection);
        } else if self.highlight && cx.is_hot(self.base.id) {
            cx.canvas.fill_rounded(rect, radius, cx.theme.surface_hover);
        }
        cx.child(&mut *self.child);
    }

    fn event(&mut self, cx: &mut EventCx<'_, M>, event: &Event) -> bool {
        let id = self.base.id;
        let rect = self.base.rect;
        // What is inside goes first: a button or a link in a row keeps
        // working, and only what it leaves is the row's.
        if route_to_children(self, cx, event) {
            return true;
        }
        match event {
            Event::PointerMove { .. } => {
                if !cx.is_hot(id) && self.highlight {
                    cx.request_paint(rect);
                }
                cx.set_hot(id);
                if self.on_click.is_some() {
                    cx.set_cursor(Cursor::Pointer);
                }
                if self.on_rest.is_some() {
                    cx.rest_on(id, rect);
                }
                true
            }
            Event::PointerRest => {
                if let Some(on_rest) = &self.on_rest {
                    cx.emit(on_rest());
                }
                true
            }
            Event::PointerLeave => {
                self.pressed = false;
                cx.request_paint(rect);
                true
            }
            Event::PointerDown { button: PointerButton::Left, clicks, .. } => {
                self.pressed = true;
                if let (2, Some(on_double_click)) = (*clicks, &self.on_double_click) {
                    cx.emit(on_double_click());
                    self.pressed = false;
                }
                cx.capture_pointer(id);
                true
            }
            Event::PointerUp { pos, button: PointerButton::Left, .. } => {
                if std::mem::take(&mut self.pressed) && rect.contains(*pos) {
                    if let Some(on_click) = &self.on_click {
                        cx.emit(on_click());
                    }
                }
                true
            }
            Event::PointerDown { pos, button: PointerButton::Right, .. } => match &self.on_context {
                Some(on_context) => {
                    cx.emit(on_context(*pos));
                    true
                }
                None => false,
            },
            _ => false,
        }
    }

    fn for_each_child(&mut self, f: &mut dyn FnMut(&mut dyn Widget<M>)) {
        f(&mut *self.child);
    }
}

/// Room of a fixed size in logical pixels (or flexible: see
/// [`crate::spacer`]).
pub fn gap<M>(width: f32, height: f32) -> crate::layout::Panel<M> {
    crate::layout::Panel::empty().width(width).height(height)
}

/// An icon as a widget of its own (a status mark, a file type).
#[derive(Debug)]
pub struct IconView {
    base: Base,
    icon: Icon,
    size: f32,
    color: Paint,
}

impl IconView {
    pub fn new(icon: Icon) -> Self {
        Self { base: Base::default(), icon, size: ICON_SIZE, color: Paint::Text }
    }

    /// Side of the icon's box in logical pixels.
    pub fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }

    pub fn color(mut self, color: Paint) -> Self {
        self.color = color;
        self
    }
}

impl<M: 'static> Widget<M> for IconView {
    fn base(&self) -> &Base {
        &self.base
    }

    fn base_mut(&mut self) -> &mut Base {
        &mut self.base
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_>, bc: Constraints) -> Size {
        let side = cx.theme.px(self.size);
        Size::new(side.min(bc.max.w.min(UNBOUNDED)), side)
    }

    fn paint(&mut self, cx: &mut PaintCx<'_, '_>) {
        let rect = self.base.rect;
        let color = self.color.resolve(cx.theme).unwrap_or(cx.theme.text);
        cx.icons.draw(cx.canvas, self.icon, rect.center(), rect.w.min(rect.h), color);
    }
}

/// A key cap: the name of a key (`Ctrl K`, `j`) in small monospace in a
/// thin box with slightly rounded corners, as keys are written in hints.
pub fn key_cap<M: 'static>(keys: &str) -> crate::layout::Panel<M> {
    let label = crate::text::Label::new(keys).size(11.0).mono().color(Paint::Muted);
    crate::layout::Panel::new(label).padding((4.0, 0.0)).border(Paint::Rule).radius(3.0).background(Paint::Background)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::Mods;
    use crate::harness::Harness;
    use crate::layout::{column, row};

    #[derive(Debug, PartialEq, Clone)]
    enum Msg {
        Clicked(u8),
        Toggled(bool),
        Row,
        Context(Point),
    }

    #[test]
    fn a_flat_button_takes_its_ink() {
        let accent = Theme::light().accent.to_pixel();
        let count = |button: Button<Msg>| {
            let mut h = Harness::new(row().child(button), 200, 40);
            h.render().iter().filter(|&&p| p == accent).count()
        };
        assert_eq!(count(Button::new("Open").flat()), 0);
        assert!(count(Button::new("Open").flat().ink(Paint::Accent)) > 0, "the label is drawn in the accent");
    }

    #[test]
    fn button_clicks_only_when_released_inside() {
        let mut h = Harness::new(
            row().child(Button::new("One").on_click(|| Msg::Clicked(1))).child(Button::new("Two").on_click(|| Msg::Clicked(2))),
            400,
            100,
        );
        h.render();
        h.click(10, 50);
        assert_eq!(h.messages(), [Msg::Clicked(1)]);
        // Pressed on one, released elsewhere: nothing.
        h.press(10, 50);
        h.pointer_move(300, 50);
        h.release(300, 50);
        assert!(h.messages().is_empty());
        h.pointer_move(10, 50);
        assert_eq!(h.ui.cursor(), Cursor::Pointer);
        h.pointer_move(300, 50);
        assert_eq!(h.ui.cursor(), Cursor::Default);
    }

    #[test]
    fn keyboard_focus_moves_with_tab_and_activates() {
        let mut h = Harness::new(
            column()
                .child(Button::new("One").on_click(|| Msg::Clicked(1)))
                .child(Button::new("Off").enabled(false).on_click(|| Msg::Clicked(9)))
                .child(Checkbox::new("Check", false).on_toggle(Msg::Toggled))
                .child(Button::new("Two").on_click(|| Msg::Clicked(2))),
            200,
            200,
        );
        h.render();
        h.key(Key::Tab, Mods::NONE);
        h.key(Key::Enter, Mods::NONE);
        h.key(Key::Tab, Mods::NONE); // The disabled button is skipped.
        h.key(Key::Char(' '), Mods::NONE);
        h.key(Key::Tab, Mods::NONE);
        h.key(Key::Enter, Mods::NONE);
        h.key(Key::Tab, Mods::NONE); // Wraps around.
        h.key(Key::Enter, Mods::NONE);
        h.key(Key::Tab, Mods::SHIFT);
        h.key(Key::Enter, Mods::NONE);
        assert_eq!(
            h.messages(),
            [Msg::Clicked(1), Msg::Toggled(true), Msg::Clicked(2), Msg::Clicked(1), Msg::Clicked(2)]
        );
        assert!(h.ui.state().focus_visible);
        h.render();
        // A disabled button does not react to the pointer either.
        h.click(10, 50);
        assert!(h.messages().is_empty());
    }

    #[test]
    fn checkbox_and_toggle_flip() {
        let mut h = Harness::new(
            column().child(Checkbox::new("Check", false).on_toggle(Msg::Toggled)).child(Checkbox::toggle("Switch", true).on_toggle(Msg::Toggled)),
            200,
            100,
        );
        h.render();
        h.click(5, 14);
        h.click(60, 14); // The label is part of the control.
        h.click(5, 42);
        assert_eq!(h.messages(), [Msg::Toggled(true), Msg::Toggled(false), Msg::Toggled(false)]);
    }

    /// review F1: the click that closed a menu also flipped the box under it.
    #[test]
    fn a_checkbox_flips_only_when_pressed_and_released_on_it() {
        let mut h = Harness::new(column().child(Checkbox::new("Check", false).on_toggle(Msg::Toggled)), 400, 300);
        h.render();
        h.ui.show_menu(crate::Menu::new().item("Entry", || Msg::Row), Point::new(200, 200));
        h.render();
        h.click(5, 14);
        assert_eq!(h.ui.layer_count(), 0, "the press closed the menu");
        assert!(h.messages().is_empty(), "and its release does nothing more");
        h.click(5, 14);
        assert_eq!(h.messages(), [Msg::Toggled(true)]);
        // Pressed on it, released elsewhere: nothing, and nothing is left of it.
        h.press(5, 14);
        h.release(300, 200);
        h.release(5, 14);
        assert!(h.messages().is_empty());
    }

    #[test]
    fn pressable_reports_clicks_and_context_but_lets_children_go_first() {
        let inner = row().child(Label::new("row text")).child(Button::new("X").on_click(|| Msg::Clicked(1)));
        let mut h = Harness::new(
            column().child(Pressable::new(inner).on_click(|| Msg::Row).on_context(Msg::Context)),
            300,
            100,
        );
        h.render();
        h.click(10, 16);
        assert_eq!(h.messages(), [Msg::Row]);
        h.press_with(12, 16, PointerButton::Right, Mods::NONE, 1);
        assert_eq!(h.messages(), [Msg::Context(Point::new(12, 16))]);
        // The button inside takes its own click.
        h.click(8 * 7 + 10, 16);
        assert_eq!(h.messages(), [Msg::Clicked(1)]);
    }

    use crate::text::Label;

    #[test]
    fn initials_and_progress() {
        assert_eq!(Avatar::initials("alice bob carol"), "AB");
        assert_eq!(Avatar::initials("  élodie"), "É");
        assert_eq!(Avatar::initials("Жанна д'Арк"), "ЖД");
        assert_eq!(Avatar::initials(""), "?");
        assert_eq!(Avatar::initials("👨\u{200d}👩\u{200d}👧 family"), "F");
        assert_eq!(Avatar::initials("🎉 🎈"), "🎉");
        assert_eq!(Avatar::color("alice"), Avatar::color("alice"));
        assert_eq!(ProgressBar::new(7.0).fraction(), 1.0);
        assert_eq!(ProgressBar::new(f32::NAN).fraction(), 0.0);
        assert_eq!(ProgressBar::new(-1.0).fraction(), 0.0);
    }

    #[test]
    fn a_picture_fills_its_box_at_scale_two() {
        // 16x8: left half red, right half blue.
        let pixels: Vec<u32> = (0..16 * 8).map(|i| if i % 16 < 8 { 0x00FF_0000 } else { 0x0000_00FF }).collect();
        let source = ImageSource::from_bytes(caute_draw::encode_png(&pixels, 16, 8).unwrap());
        let mut h = Harness::<Msg>::with(
            Box::new(row().align(crate::CrossAlign::Start).child(Image::new(source))),
            200,
            100,
            Theme::light().with_scale(2.0),
            Rc::new(caute_draw::FixedFonts),
        );
        h.render();
        // The box is 32x16; the picture covers all of it, not its top-left 16x8.
        assert_eq!(h.pixel(2, 2), 0x00FF_0000);
        assert_eq!(h.pixel(29, 13), 0x0000_00FF, "the far corner is the picture's blue");
        assert_eq!(h.pixel(12, 12), 0x00FF_0000, "below the natural size: still the picture");
        assert_eq!(enlarge_to_fit((16, 8), (32, 16)), (32, 16));
        assert_eq!(enlarge_to_fit((16, 8), (10, 10)), (10, 5));
    }

    #[test]
    fn pictures_decode_once_and_broken_ones_show_a_placeholder() {
        let pixels: Vec<u32> = vec![0x00FF_0000; 64 * 32];
        let png = caute_draw::encode_png(&pixels, 64, 32).unwrap();
        let source = ImageSource::from_bytes(png);
        assert_eq!(source.natural_size(), Some((64, 32)));
        let broken = ImageSource::from_bytes(b"not a picture".to_vec());
        let mut h = Harness::<Msg>::new(
            row()
                .align(crate::CrossAlign::Start)
                .child(Image::new(source.clone()))
                .child(Image::new(source.clone()).cover(20.0, 20.0))
                .child(Avatar::new("a").image(Some(source)).size(20.0))
                .child(Image::new(broken)),
            400,
            100,
        );
        h.render();
        assert_eq!(h.pixel(10, 10), 0x00FF_0000);
        assert_eq!(h.pixel(70, 10), 0x00FF_0000, "the cover variant");
        assert_eq!(h.pixel(64 + 20 + 10, 10), 0x00FF_0000, "the avatar's picture");
        assert_ne!(h.pixel(64 + 20 + 1, 1), 0x00FF_0000, "outside the avatar's circle");
        // The avatar and the cover picture are the same picture at the
        // same size: one bitmap serves both. The broken one is
        // remembered too, so it is not tried again every frame.
        assert_eq!(h.ui.images().len(), 3);
        h.render();
        assert_eq!(h.ui.images().len(), 3, "nothing is decoded twice");
    }

    /// A GIF of a few bytes whose header says `side` x `side` pixels.
    fn tiny_gif_uri(side: u16) -> String {
        let [low, high] = side.to_le_bytes();
        let mut gif = b"GIF89a".to_vec();
        gif.extend([low, high, low, high, 0x80, 0, 0, 0, 0, 0, 255, 255, 255]);
        gif.extend([0x2C, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, 0x44, 1, 0, 0x3B]);
        let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let bits: Vec<u8> = gif.iter().flat_map(|byte| (0..8).rev().map(move |bit| (byte >> bit) & 1)).collect();
        let sextet = |six: &[u8]| (0..6).fold(0, |n, at| (n << 1) | usize::from(six.get(at).copied().unwrap_or(0)));
        let encoded: String = bits.chunks(6).map(|six| alphabet[sextet(six)] as char).collect();
        format!("data:image/gif;base64,{encoded}")
    }

    /// review: 36 bytes from a stranger took 518 MB and half a second to draw.
    #[test]
    fn a_small_message_picture_that_claims_a_huge_size_is_not_decoded() {
        let ordinary = ImageSource::from_data_uri(&tiny_gif_uri(1000)).unwrap();
        assert_eq!(ordinary.natural_size(), Some((1000, 1000)));
        assert!(decode_image(&ordinary.bytes, 40, 40, Fit::Cover).is_some());
        assert!(ImageSource::from_data_uri(&tiny_gif_uri(8192)).is_none());
        // A file may be that large: a camera's picture is.
        let file = caute_draw::decode_data_uri(&tiny_gif_uri(8192)).unwrap();
        assert_eq!(ImageSource::from_bytes(file).natural_size(), Some((8192, 8192)));
    }
}
