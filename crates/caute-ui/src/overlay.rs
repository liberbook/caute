//! What appears above the window's content: context menus, modal
//! dialogs and short notices.

use std::time::Duration;

use caute_draw::{Point, Rect, Size};

use crate::controls::{ui_style, Button, ButtonKind, Line};
use crate::core::{
    measure, place, route_to_children, Anchor, Base, Constraints, Cursor, Event, EventCx, Key, LayerKind, LayoutCx,
    PaintCx, PointerButton, Widget,
};
use crate::icons::Icon;
use crate::layout::{column, row, Flex, MainAlign, Paint, Panel};
use crate::text::Label;
use crate::ui::{LayerId, Ui};

type Action<M> = Box<dyn Fn() -> M>;

enum MenuEntry<M> {
    Item { label: String, icon: Option<Icon>, hint: String, danger: bool, enabled: bool, action: Action<M> },
    Separator,
}

/// A list of commands: a context menu or a drop-down. Mouse: move and
/// click. Keys: Up/Down, Home/End, Enter or Space to choose, Esc to close.
pub struct Menu<M> {
    base: Base,
    entries: Vec<MenuEntry<M>>,
    highlighted: Option<usize>,
}

impl<M> std::fmt::Debug for Menu<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Menu").field("entries", &self.entries.len()).field("highlighted", &self.highlighted).finish()
    }
}

impl<M> Default for Menu<M> {
    fn default() -> Self {
        Self { base: Base::default(), entries: Vec::new(), highlighted: None }
    }
}

const ITEM_HEIGHT: f32 = 30.0;
const SEPARATOR_HEIGHT: f32 = 9.0;
const MENU_PAD: f32 = 5.0;

impl<M> Menu<M> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn item(self, label: impl Into<String>, action: impl Fn() -> M + 'static) -> Self {
        self.entry(label, None, "", false, true, action)
    }

    pub fn item_with_icon(self, icon: Icon, label: impl Into<String>, action: impl Fn() -> M + 'static) -> Self {
        self.entry(label, Some(icon), "", false, true, action)
    }

    /// An item for a destructive command, drawn in the danger colour.
    pub fn danger(self, icon: Icon, label: impl Into<String>, action: impl Fn() -> M + 'static) -> Self {
        self.entry(label, Some(icon), "", true, true, action)
    }

    /// A fully specified item. `hint` is shown at the right (a shortcut).
    pub fn entry(
        mut self,
        label: impl Into<String>,
        icon: Option<Icon>,
        hint: &str,
        danger: bool,
        enabled: bool,
        action: impl Fn() -> M + 'static,
    ) -> Self {
        self.entries.push(MenuEntry::Item {
            label: label.into(),
            icon,
            hint: hint.to_owned(),
            danger,
            enabled,
            action: Box::new(action),
        });
        self
    }

    pub fn separator(mut self) -> Self {
        self.entries.push(MenuEntry::Separator);
        self
    }

    /// Start with entry `index` highlighted (the current value of a
    /// choice, say), if it can be chosen.
    pub fn highlighted(mut self, index: usize) -> Self {
        self.highlighted = self.is_choosable(index).then_some(index);
        self
    }

    fn is_choosable(&self, index: usize) -> bool {
        matches!(self.entries.get(index), Some(MenuEntry::Item { enabled: true, .. }))
    }

    /// The next choosable entry from `from` in a direction, wrapping.
    fn step(&self, from: Option<usize>, forward: bool) -> Option<usize> {
        let count = self.entries.len();
        let start = match (from, forward) {
            (Some(i), true) => i + 1,
            (Some(i), false) => i + count - 1,
            (None, true) => 0,
            (None, false) => count.saturating_sub(1),
        };
        (0..count)
            .map(|k| if forward { (start + k) % count } else { (start + count - k) % count })
            .find(|&i| self.is_choosable(i))
    }

    fn entry_rects(&self, cx_theme: &caute_draw::Theme) -> Vec<Rect> {
        let rect = self.base.rect;
        let pad = cx_theme.px(MENU_PAD);
        let mut y = rect.y + pad;
        self.entries
            .iter()
            .map(|entry| {
                let height = cx_theme.px(match entry {
                    MenuEntry::Item { .. } => ITEM_HEIGHT,
                    MenuEntry::Separator => SEPARATOR_HEIGHT,
                });
                let r = Rect::new(rect.x + pad, y, rect.w - 2 * pad, height);
                y += height;
                r
            })
            .collect()
    }

    fn choose(&mut self, cx: &mut EventCx<'_, M>, index: usize) {
        if let Some(MenuEntry::Item { enabled: true, action, .. }) = self.entries.get(index) {
            cx.emit(action());
            cx.close_layer();
        }
    }

    fn highlight(&mut self, cx: &mut EventCx<'_, M>, index: Option<usize>) {
        if self.highlighted != index {
            self.highlighted = index;
            cx.request_paint(self.base.rect);
        }
    }
}

impl<M: 'static> Widget<M> for Menu<M> {
    fn base(&self) -> &Base {
        &self.base
    }

    fn base_mut(&mut self) -> &mut Base {
        &mut self.base
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_>, bc: Constraints) -> Size {
        let theme = cx.theme;
        let style = ui_style(theme);
        let has_icons = self.entries.iter().any(|e| matches!(e, MenuEntry::Item { icon: Some(_), .. }));
        let mut widest = 0;
        let mut height = 2 * theme.px(MENU_PAD);
        for entry in &self.entries {
            match entry {
                MenuEntry::Item { label, hint, .. } => {
                    let mut width = Line::new(cx.fonts.metrics(), cx.theme, label, style, f32::INFINITY).width();
                    if !hint.is_empty() {
                        width += theme.px(24.0) + Line::new(cx.fonts.metrics(), cx.theme, hint, style, f32::INFINITY).width();
                    }
                    widest = widest.max(width);
                    height += theme.px(ITEM_HEIGHT);
                }
                MenuEntry::Separator => height += theme.px(SEPARATOR_HEIGHT),
            }
        }
        let icons = if has_icons { theme.px(28.0) } else { 0 };
        let width = widest + icons + theme.px(2.0 * MENU_PAD + 24.0);
        Size::new(width.max(theme.px(140.0)).min(bc.max.w), height.min(bc.max.h))
    }

    fn paint(&mut self, cx: &mut PaintCx<'_, '_>) {
        let theme = cx.theme;
        let rect = self.base.rect;
        let radius = theme.radius(8.0);
        paint_shadow(cx, rect, radius);
        cx.canvas.fill_rounded(rect, radius, theme.surface);
        cx.canvas.stroke_rounded(rect, radius, theme.pxf(1.0).max(1.0), theme.border);
        let style = ui_style(theme);
        let has_icons = self.entries.iter().any(|e| matches!(e, MenuEntry::Item { icon: Some(_), .. }));
        let rects = self.entry_rects(theme);
        cx.canvas.push_clip(rect);
        for (index, (entry, r)) in self.entries.iter().zip(rects).enumerate() {
            match entry {
                MenuEntry::Separator => {
                    cx.canvas.fill_rect(Rect::new(r.x, r.y + r.h / 2, r.w, theme.px(1.0)), theme.border);
                }
                MenuEntry::Item { label, icon, hint, danger, enabled, .. } => {
                    if self.highlighted == Some(index) && *enabled {
                        cx.canvas.fill_rounded(r, theme.radius(5.0), theme.surface_hover);
                    }
                    let ink = match (*enabled, *danger) {
                        (false, _) => theme.muted.mix(theme.surface, 110),
                        (true, true) => theme.danger,
                        (true, false) => theme.text,
                    };
                    let mut x = r.x + theme.px(8.0);
                    if has_icons {
                        if let Some(icon) = icon {
                            let size = theme.px(18.0);
                            cx.icons.draw(cx.canvas, *icon, Point::new(x + size / 2, r.center().y), size, ink);
                        }
                        x += theme.px(28.0);
                    }
                    Line::new(cx.fonts.metrics(), cx.theme, label, style, (r.right() - x) as f32).paint(cx, x, r.center().y, ink);
                    if !hint.is_empty() {
                        let text = Line::new(cx.fonts.metrics(), cx.theme, hint, style, f32::INFINITY);
                        let x = r.right() - theme.px(8.0) - text.width();
                        text.paint(cx, x, r.center().y, theme.muted);
                    }
                }
            }
        }
        cx.canvas.pop_clip();
    }

    fn event(&mut self, cx: &mut EventCx<'_, M>, event: &Event) -> bool {
        let entry_at = |menu: &Self, pos: Point| {
            menu.entry_rects(cx.theme).iter().position(|r| r.contains(pos)).filter(|&i| menu.is_choosable(i))
        };
        match event {
            Event::PointerMove { pos, .. } => {
                let index = entry_at(self, *pos);
                cx.set_hot(self.base.id);
                if index.is_some() {
                    cx.set_cursor(Cursor::Pointer);
                }
                self.highlight(cx, index);
                true
            }
            Event::PointerLeave => {
                self.highlight(cx, None);
                true
            }
            Event::PointerUp { pos, button: PointerButton::Left, .. } => {
                if let Some(index) = entry_at(self, *pos) {
                    self.choose(cx, index);
                }
                true
            }
            Event::Key(key) => {
                match key.key {
                    Key::Down => self.highlight(cx, self.step(self.highlighted, true)),
                    Key::Up => self.highlight(cx, self.step(self.highlighted, false)),
                    Key::Home => self.highlight(cx, self.step(None, true)),
                    Key::End => self.highlight(cx, self.step(None, false)),
                    Key::Enter | Key::Char(' ') => {
                        if let Some(index) = self.highlighted {
                            self.choose(cx, index);
                        }
                    }
                    Key::Escape => cx.close_layer(),
                    _ => {}
                }
                true
            }
            _ => event.position().is_some(),
        }
    }
}

/// A soft shadow under a raised surface: a few translucent outlines.
fn paint_shadow(cx: &mut PaintCx<'_, '_>, rect: Rect, radius: f32) {
    let step = cx.theme.px(1.0);
    for (grow, alpha) in [(3, 10), (2, 16), (1, 24)] {
        let r = rect.inset(-grow * step).translate(0, step);
        cx.canvas.fill_rounded_alpha(r, radius + (grow * step) as f32, cx.theme.scrim, alpha);
    }
}

/// A modal dialog: a title, any content, and buttons. Enter chooses the
/// default button, Esc the cancelling one (or just closes).
pub struct Dialog<M> {
    base: Base,
    content: Flex<M>,
    on_default: Option<Action<M>>,
    on_cancel: Option<Action<M>>,
    width: f32,
}

impl<M> std::fmt::Debug for Dialog<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Dialog").field("rect", &self.base.rect).finish_non_exhaustive()
    }
}

/// Builds a [`Dialog`].
pub struct DialogBuilder<M> {
    title: String,
    body: Vec<Box<dyn Widget<M>>>,
    buttons: Vec<Button<M>>,
    on_default: Option<Action<M>>,
    on_cancel: Option<Action<M>>,
    width: f32,
}

impl<M> std::fmt::Debug for DialogBuilder<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DialogBuilder").field("title", &self.title).finish_non_exhaustive()
    }
}

impl<M: 'static> Dialog<M> {
    pub fn builder(title: impl Into<String>) -> DialogBuilder<M> {
        DialogBuilder {
            title: title.into(),
            body: Vec::new(),
            buttons: Vec::new(),
            on_default: None,
            on_cancel: None,
            width: 400.0,
        }
    }

    /// A question with two answers. `confirm` is the default (Enter).
    pub fn confirm(
        title: impl Into<String>,
        text: impl Into<String>,
        confirm_label: &str,
        confirm: impl Fn() -> M + Clone + 'static,
        cancel: impl Fn() -> M + Clone + 'static,
    ) -> Dialog<M> {
        Self::builder(title)
            .text(text)
            .cancel_button("Cancel", cancel)
            .default_button(confirm_label, confirm)
            .build()
    }
}

impl<M: 'static> DialogBuilder<M> {
    /// A paragraph of wrapped text.
    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.body.push(Box::new(Label::new(text).wrap()));
        self
    }

    /// Any widget (a text field, a list, a picture).
    pub fn content(mut self, widget: impl Widget<M> + 'static) -> Self {
        self.body.push(Box::new(widget));
        self
    }

    /// Width in logical pixels.
    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    /// A button that closes the dialog and sends a message.
    pub fn button(mut self, label: &str, kind: ButtonKind, action: impl Fn() -> M + 'static) -> Self {
        self.buttons.push(Button::new(label).kind(kind).on_click(action).closes_layer());
        self
    }

    /// The button Enter stands for; drawn as the primary action.
    pub fn default_button(mut self, label: &str, action: impl Fn() -> M + Clone + 'static) -> Self {
        self.on_default = Some(Box::new(action.clone()));
        self.button(label, ButtonKind::Primary, action)
    }

    /// The button Esc stands for.
    pub fn cancel_button(mut self, label: &str, action: impl Fn() -> M + Clone + 'static) -> Self {
        self.on_cancel = Some(Box::new(action.clone()));
        self.button(label, ButtonKind::Secondary, action)
    }

    pub fn build(self) -> Dialog<M> {
        let mut content = column().gap(14.0).padding(20.0);
        if !self.title.is_empty() {
            content.push(Box::new(Label::new(self.title).size(17.0).bold().max_lines(2)), 0);
        }
        for widget in self.body {
            content.push(widget, 0);
        }
        if !self.buttons.is_empty() {
            let mut buttons = row().gap(8.0).main_align(MainAlign::End);
            for button in self.buttons {
                buttons.push(Box::new(button), 0);
            }
            content.push(Box::new(Panel::new(buttons).padding([0.0, 6.0, 0.0, 0.0])), 0);
        }
        Dialog {
            base: Base::default(),
            content,
            on_default: self.on_default,
            on_cancel: self.on_cancel,
            width: self.width,
        }
    }
}

impl<M: 'static> Widget<M> for Dialog<M> {
    fn base(&self) -> &Base {
        &self.base
    }

    fn base_mut(&mut self) -> &mut Base {
        &mut self.base
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_>, bc: Constraints) -> Size {
        let width = cx.theme.px(self.width).min(bc.max.w);
        let content_bc = Constraints { min: Size::new(width, 0), max: Size::new(width, bc.max.h) };
        let size = measure(&mut self.content, cx, content_bc);
        place(&mut self.content, 0, 0);
        size
    }

    fn paint(&mut self, cx: &mut PaintCx<'_, '_>) {
        let rect = self.base.rect;
        let radius = cx.theme.radius(12.0);
        paint_shadow(cx, rect, radius);
        cx.canvas.fill_rounded(rect, radius, cx.theme.surface);
        cx.canvas.stroke_rounded(rect, radius, cx.theme.pxf(1.0).max(1.0), cx.theme.border);
        cx.canvas.push_clip(rect);
        cx.child(&mut self.content);
        cx.canvas.pop_clip();
    }

    fn event(&mut self, cx: &mut EventCx<'_, M>, event: &Event) -> bool {
        match event {
            Event::Key(key) if !key.mods.is_command() => match key.key {
                Key::Escape => {
                    if let Some(on_cancel) = &self.on_cancel {
                        cx.emit(on_cancel());
                    }
                    cx.close_layer();
                    true
                }
                Key::Enter => match &self.on_default {
                    Some(on_default) => {
                        cx.emit(on_default());
                        cx.close_layer();
                        true
                    }
                    None => false,
                },
                _ => false,
            },
            // Clicks on the dialog's own surface go nowhere else.
            _ => route_to_children(self, cx, event) || event.position().is_some(),
        }
    }

    fn for_each_child(&mut self, f: &mut dyn FnMut(&mut dyn Widget<M>)) {
        f(&mut self.content);
    }
}

/// The look of a notice: a dark pill with a line or two of text.
pub fn notice<M: 'static>(text: impl Into<String>) -> Panel<M> {
    let label = Label::new(text).color(Paint::Background).max_lines(3);
    Panel::new(label).padding((16.0, 10.0)).background(Paint::Text).radius(10.0).max_width(420.0)
}

impl<M: 'static> Ui<M> {
    /// Open a menu with its corner at `at` (a pointer position).
    pub fn show_menu(&mut self, menu: Menu<M>, at: Point) -> LayerId {
        self.open_layer(LayerKind::Menu, Anchor::At(at), Box::new(menu))
    }

    /// Open a menu under a widget's rectangle (a drop-down).
    pub fn show_menu_below(&mut self, menu: Menu<M>, below: Rect) -> LayerId {
        self.open_layer(LayerKind::Menu, Anchor::Below(below), Box::new(menu))
    }

    /// Open a modal dialog (or any widget, such as a file chooser) in
    /// the middle of the window.
    pub fn show_dialog(&mut self, dialog: impl Widget<M> + 'static) -> LayerId {
        self.open_layer(LayerKind::Modal, Anchor::Center, Box::new(dialog))
    }

    /// Show a notice near the bottom of the window for a while.
    pub fn show_notice(&mut self, text: impl Into<String>, duration: Duration) -> LayerId {
        self.open_notice(Box::new(notice(text)), duration)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{Id, Mods, WidgetExt};
    use crate::edit::TextInput;
    use crate::harness::Harness;

    #[derive(Debug, PartialEq, Clone)]
    enum Msg {
        Copy,
        Delete,
        Never,
        Yes,
        No,
        Under,
        Name(String),
    }

    fn menu() -> Menu<Msg> {
        Menu::new()
            .item("Copy", || Msg::Copy)
            .separator()
            .entry("Disabled", None, "", false, false, || Msg::Never)
            .danger(Icon::Trash, "Delete", || Msg::Delete)
    }

    fn under() -> Harness<Msg> {
        let root = Panel::new(Button::new("Under").on_click(|| Msg::Under)).align(crate::Place::Fill, crate::Place::Fill);
        let mut h = Harness::new(root, 400, 300);
        h.render();
        h
    }

    #[test]
    fn menu_keys_skip_separators_and_disabled_items() {
        let mut h = under();
        h.ui.show_menu(menu(), Point::new(50, 50));
        h.render();
        h.key(Key::Down, Mods::NONE);
        h.key(Key::Down, Mods::NONE); // Over the separator and the disabled item.
        h.key(Key::Enter, Mods::NONE);
        assert_eq!(h.messages(), [Msg::Delete]);
        assert_eq!(h.ui.layer_count(), 0, "choosing closes the menu");

        h.ui.show_menu(menu(), Point::new(50, 50));
        h.key(Key::Up, Mods::NONE); // From nothing, Up goes to the last.
        h.key(Key::Down, Mods::NONE); // Wraps to the first.
        h.key(Key::Char(' '), Mods::NONE);
        assert_eq!(h.messages(), [Msg::Copy]);

        h.ui.show_menu(menu(), Point::new(50, 50));
        h.key(Key::End, Mods::NONE);
        h.key(Key::Home, Mods::NONE);
        h.key(Key::Enter, Mods::NONE);
        assert_eq!(h.messages(), [Msg::Copy]);

        // Esc closes without choosing; other keys do not leak below.
        h.ui.show_menu(menu(), Point::new(50, 50));
        h.key(Key::Enter, Mods::NONE);
        h.key(Key::Char('x'), Mods::NONE);
        assert_eq!(h.ui.layer_count(), 1);
        h.key(Key::Escape, Mods::NONE);
        assert_eq!(h.ui.layer_count(), 0);
        assert!(h.messages().is_empty());
    }

    #[test]
    fn menu_mouse_and_outside_click() {
        let mut h = under();
        h.ui.show_menu(menu(), Point::new(50, 50));
        h.render();
        // First item: inside the 5 px padding, 30 px tall.
        h.click(80, 70);
        assert_eq!(h.messages(), [Msg::Copy]);
        assert_eq!(h.ui.layer_count(), 0);

        h.ui.show_menu(menu(), Point::new(50, 50));
        h.render();
        h.click(80, 50 + 5 + 30 + 9 + 15); // The disabled item: nothing.
        assert_eq!(h.ui.layer_count(), 1);
        // A click outside closes the menu and is not passed on.
        h.click(350, 250);
        assert_eq!(h.ui.layer_count(), 0);
        assert!(h.messages().is_empty());
        h.click(350, 250);
        assert_eq!(h.messages(), [Msg::Under]);
    }

    #[test]
    fn a_closed_menu_leaves_nothing_behind() {
        let mut h = under();
        let clean = h.render().to_vec();
        h.ui.show_menu(menu(), Point::new(50, 50));
        h.paint_damage();
        assert_ne!(h.pixels(), &clean[..]);
        // Only what changed is painted after closing, as in a window;
        // that has to include the shadow around the menu.
        h.key(Key::Escape, Mods::NONE);
        assert_eq!(h.ui.layer_count(), 0);
        let damage = h.paint_damage();
        assert!(damage.w < 400 && damage.h < 300, "a partial repaint: {damage:?}");
        assert!(h.pixels() == &clean[..], "pixels of the menu or its shadow remained");
    }

    #[test]
    fn menu_stays_inside_the_window() {
        let mut h = under();
        h.ui.show_menu(menu(), Point::new(395, 295));
        h.render();
        // Still reachable: a click near the corner hits the last item.
        h.click(380, 280);
        assert_eq!(h.messages(), [Msg::Delete]);
    }

    #[test]
    fn dialog_enter_escape_and_modality() {
        let mut h = under();
        h.ui.show_dialog(Dialog::confirm("Delete?", "This cannot be undone.", "Delete", || Msg::Yes, || Msg::No));
        h.render();
        // Nothing below reacts.
        h.click(5, 5);
        h.key(Key::Char('x'), Mods::NONE);
        assert!(h.messages().is_empty());
        assert_eq!(h.ui.layer_count(), 1);
        h.key(Key::Escape, Mods::NONE);
        assert_eq!(h.messages(), [Msg::No]);
        assert_eq!(h.ui.layer_count(), 0);

        // Enter is the default button, wherever the focus was put.
        h.ui.show_dialog(Dialog::confirm("Delete?", "Sure?", "Delete", || Msg::Yes, || Msg::No));
        h.key(Key::Enter, Mods::NONE);
        assert_eq!(h.messages(), [Msg::Yes]);

        // Tab stays inside the dialog, and Enter then presses the
        // button the user went to.
        h.ui.show_dialog(Dialog::confirm("Delete?", "Sure?", "Delete", || Msg::Yes, || Msg::No));
        h.key(Key::Tab, Mods::NONE); // Delete
        h.key(Key::Tab, Mods::NONE); // Cancel again
        h.key(Key::Enter, Mods::NONE);
        assert_eq!(h.messages(), [Msg::No]);
        assert_eq!(h.ui.layer_count(), 0);
    }

    #[test]
    fn dialog_with_a_field_submits_on_enter_and_restores_focus() {
        let field_id = Id::named(5);
        let outer_id = Id::named(6);
        let root = Panel::new(TextInput::field().with_id(outer_id)).align(crate::Place::Start, crate::Place::Start);
        let mut h: Harness<Msg> = Harness::new(root, 500, 400);
        h.render();
        h.click(20, 15);
        assert_eq!(h.ui.state().focus, Some(outer_id));

        let dialog = Dialog::builder("Rename")
            .content(TextInput::field().placeholder("Name").with_id(field_id))
            .cancel_button("Cancel", || Msg::No)
            .default_button("Rename", || Msg::Yes)
            .build();
        h.ui.show_dialog(dialog);
        assert_eq!(h.ui.state().focus, Some(field_id), "the field in the dialog is ready for typing");
        h.type_text("new name");
        let name = h.ui.with::<TextInput<Msg>, _>(field_id, |f| f.text().to_owned()).unwrap();
        // The field has no submit handler of its own: Enter is the dialog's.
        h.key(Key::Enter, Mods::NONE);
        assert_eq!(h.messages(), [Msg::Yes]);
        assert_eq!(Msg::Name(name), Msg::Name("new name".into()));
        assert_eq!(h.ui.state().focus, Some(outer_id), "focus returns to where it was");
        h.type_text("z");
        assert_eq!(h.ui.with::<TextInput<Msg>, _>(outer_id, |f| f.text().to_owned()).unwrap(), "z");
    }

    #[test]
    fn notices_expire_and_do_not_block() {
        let mut h = under();
        h.ui.show_notice("Saved", Duration::from_secs(2));
        h.render();
        assert_eq!(h.ui.layer_count(), 1);
        h.click(5, 5);
        assert_eq!(h.messages(), [Msg::Under], "what is below still works");
        h.advance(Duration::from_secs(1));
        assert_eq!(h.ui.layer_count(), 1);
        h.advance(Duration::from_secs(2));
        assert_eq!(h.ui.layer_count(), 0);
        assert!(h.ui.next_deadline().is_none());
    }
}
