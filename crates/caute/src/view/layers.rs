//! The layers above the main screen. The presentation layer describes
//! every dialog of the program with four shapes (menu, question, form,
//! sheet) plus the file browser and the key list; each is drawn here once.

use caute_presentation::files::{BrowsePurpose, FileBrowser};
use caute_presentation::modal::{Confirm, Form, Menu, Sheet, SheetLine};
use caute_presentation::Intent;
use caute_ui::{
    column, Avatar, row, spacer, Button, ButtonKind, Checkbox, CrossAlign, Dialog, FileChooser, Icon, IconView, Label,
    MainAlign, Paint, Panel, Pressable, RichText, ScrollArea, Slot, TextInput, WidgetExt,
};

use super::{Avatars, W};
use crate::keys::help_sections;
use crate::msg::{FieldId, LayerIds, Msg, HELP_SCROLL};
use crate::widgets::Watch;

/// A menu. With `titled`, its title is the first, unchoosable line (a menu
/// in the middle of the window says what it is about; one at the pointer
/// is about what was clicked).
pub fn menu(menu: &Menu, depth: usize, titled: bool) -> caute_ui::Menu<Msg> {
    let mut widget = caute_ui::Menu::new();
    if titled && !menu.title.is_empty() {
        widget = widget.entry(&menu.title, None, "", false, false, || Msg::Wake).separator();
    }
    let offset = if titled && !menu.title.is_empty() { 2 } else { 0 };
    for (index, item) in menu.items.iter().enumerate() {
        widget = widget.entry(&item.label, None, &item.hint, item.danger, true, move || Msg::Choose { depth, index });
    }
    widget.highlighted(menu.selected + offset)
}

/// The two buttons of a question; the one Enter presses stands out.
pub fn confirm_buttons(confirm: &Confirm, depth: usize) -> W {
    let (cancel, agree) = match (confirm.danger, confirm.confirm_focused) {
        (true, true) => (ButtonKind::Secondary, ButtonKind::Danger),
        (true, false) => (ButtonKind::Primary, ButtonKind::Danger),
        (false, true) => (ButtonKind::Secondary, ButtonKind::Primary),
        (false, false) => (ButtonKind::Primary, ButtonKind::Secondary),
    };
    row::<Msg>()
        .gap(8.0)
        .main_align(MainAlign::End)
        .child(Button::new("Cancel").kind(cancel).on_click(move || Msg::Pick { depth, index: 1 }))
        .child(Button::new(&confirm.confirm_label).kind(agree).on_click(move || Msg::Pick { depth, index: 0 }))
        .boxed()
}

pub fn confirm(confirm: &Confirm, depth: usize) -> Dialog<Msg> {
    let ids = LayerIds::at(depth);
    let mut buttons = Slot::new(spacer::<Msg>()).with_id(ids.buttons());
    buttons.set_boxed(confirm_buttons(confirm, depth));
    Dialog::builder(&confirm.title).text(&confirm.text).content(buttons).build()
}

pub fn form(form: &Form, depth: usize) -> Dialog<Msg> {
    let ids = LayerIds::at(depth);
    let mut dialog = Dialog::builder(&form.title).width(440.0);
    if !form.note.is_empty() {
        dialog = dialog.content(WidgetExt::<Msg>::with_id(Label::new(&form.note).muted().wrap().max_lines(6), ids.note()));
    }
    for (index, field) in form.fields.iter().enumerate() {
        let which = FieldId::Form { depth, index };
        let input = match (field.secret, field.multiline) {
            (true, _) => TextInput::password(),
            (false, true) => TextInput::area().lines(3, 8),
            (false, false) => TextInput::field(),
        };
        let mut input = input.text_value(field.input.text()).on_change(move |_| Msg::Text(which)).with_id(ids.field(index));
        if field.input.all_selected() {
            input.select_all();
        }
        dialog = dialog.content(
            column::<Msg>()
                .gap(4.0)
                .child(Label::new(&field.label).size(12.5).muted())
                .child(Watch::new(input, move || Msg::FieldPressed(which))),
        );
    }
    let buttons = row::<Msg>()
        .gap(8.0)
        .main_align(MainAlign::End)
        .child(Button::new("Cancel").on_click(|| Msg::Do(Intent::Back)))
        .child(Button::new(&form.submit_label).primary().on_click(|| Msg::SubmitForm));
    dialog.content(Panel::new(buttons).padding([0.0, 6.0, 0.0, 0.0])).build()
}

fn sheet_line(index: usize, line: &SheetLine, selected: bool, depth: usize, avatars: &Avatars) -> W {
    let ids = LayerIds::at(depth);
    match line {
        SheetLine::Header(text) => {
            Panel::new(Label::new(text.to_uppercase()).size(11.5).bold().muted()).padding([10.0, 14.0, 10.0, 4.0]).boxed()
        }
        SheetLine::Fact { label, value } => {
            let line = row::<Msg>()
                .gap(12.0)
                .padding((10.0, 5.0))
                .align(CrossAlign::Start)
                .child(Panel::new(Label::new(label).muted().wrap().max_lines(2)).width(130.0))
                .flex(1, RichText::plain(value.as_str()).selectable());
            line.boxed()
        }
        SheetLine::Text(text) => Panel::new(Label::new(text).wrap().max_lines(40)).padding((10.0, 5.0)).boxed(),
        SheetLine::Action { label, hint, danger, .. } => {
            let ink = if *danger { Paint::Danger } else { Paint::Text };
            let mut line = row::<Msg>().gap(10.0).padding((10.0, 8.0)).align(CrossAlign::Center).flex(1, Label::new(label).color(ink));
            if !hint.is_empty() {
                line = line.child(Panel::new(Label::new(hint).size(12.5).muted()).max_width(190.0));
            }
            line = line.child(IconView::new(Icon::ChevronRight).size(14.0).color(Paint::Muted));
            let fill = if selected { Paint::SurfaceHover } else { Paint::None };
            let body = Panel::new(line).background(fill).radius(8.0);
            Pressable::new(body).radius(8.0).on_click(move || Msg::Pick { depth, index }).with_id(ids.line(index)).boxed()
        }
        SheetLine::Person { image, name, hint, intent } => {
            let picture = avatars.get(image.as_deref());
            let mut line = row::<Msg>()
                .gap(10.0)
                .padding((10.0, 6.0))
                .align(CrossAlign::Center)
                .child(Avatar::new(name.as_str()).size(28.0).image(picture))
                .flex(1, Label::new(name));
            if !hint.is_empty() {
                line = line.child(Panel::new(Label::new(hint).size(12.5).muted()).max_width(190.0));
            }
            if intent.is_none() {
                return line.boxed();
            }
            line = line.child(IconView::new(Icon::ChevronRight).size(14.0).color(Paint::Muted));
            let fill = if selected { Paint::SurfaceHover } else { Paint::None };
            let body = Panel::new(line).background(fill).radius(8.0);
            Pressable::new(body).radius(8.0).on_click(move || Msg::Pick { depth, index }).with_id(ids.line(index)).boxed()
        }
        SheetLine::Toggle { label, on, .. } => {
            let fill = if selected { Paint::SurfaceHover } else { Paint::None };
            let switch = Checkbox::toggle(label, *on).on_toggle(move |_| Msg::Pick { depth, index });
            let body = Panel::new(switch).padding((10.0, 6.0)).background(fill).radius(8.0);
            Pressable::new(body).radius(8.0).on_click(move || Msg::Pick { depth, index }).with_id(ids.line(index)).boxed()
        }
    }
}

/// The lines of a sheet, for the slot inside its scroll area.
pub fn sheet_lines(sheet: &Sheet, depth: usize, avatars: &Avatars) -> W {
    let mut lines = column::<Msg>().padding([0.0, 0.0, 10.0, 0.0]);
    for (index, line) in sheet.lines.iter().enumerate() {
        lines.push(sheet_line(index, line, index == sheet.selected && line.is_selectable(), depth, avatars), 0);
    }
    if sheet.lines.is_empty() {
        lines = lines.child(Panel::new(Label::new("Nothing here.").muted()).padding((10.0, 8.0)));
    }
    lines.boxed()
}

/// A sheet: title, an optional search field, and lines that scroll.
/// `max_height` bounds the lines, in logical pixels.
pub fn sheet(sheet: &Sheet, depth: usize, max_height: f32, avatars: &Avatars) -> Dialog<Msg> {
    let ids = LayerIds::at(depth);
    let title = WidgetExt::<Msg>::with_id(Label::new(&sheet.title).size(17.0).bold(), ids.title());
    let head = row::<Msg>()
        .gap(8.0)
        .align(CrossAlign::Center)
        .flex(1, title)
        .child(Button::icon(Icon::Close).on_click(|| Msg::Do(Intent::Back)));
    let mut dialog = Dialog::builder("").width(480.0).content(head);
    if let Some(filter) = &sheet.filter {
        let which = FieldId::SheetFilter { depth };
        let input = TextInput::field()
            .placeholder("Type to narrow the list")
            .text_value(filter.text())
            .on_change(move |_| Msg::Text(which))
            .with_id(ids.filter());
        dialog = dialog.content(Watch::new(input, move || Msg::FieldPressed(which)));
    }
    let mut body = Slot::new(spacer::<Msg>()).with_id(ids.body());
    body.set_boxed(sheet_lines(sheet, depth, avatars));
    let scroll = ScrollArea::new(body).with_id(ids.scroll());
    dialog.content(Panel::new(scroll).max_height(max_height)).build()
}

/// The file chooser for the presentation layer's file browser: it starts
/// in the browser's folder and answers with a path.
pub fn files(browser: &FileBrowser) -> FileChooser<Msg> {
    let chooser = match &browser.purpose {
        BrowsePurpose::Attach => FileChooser::open(&browser.dir, Msg::FileChosen),
        BrowsePurpose::Save { name, .. } => FileChooser::save(&browser.dir, name, Msg::FileChosen),
    };
    chooser.title(browser.title()).show_hidden(browser.show_hidden).on_cancel(|| Msg::Do(Intent::Back))
}

/// The list of keys.
pub fn help(max_height: f32) -> Dialog<Msg> {
    let mut lines = column::<Msg>().gap(3.0).padding([0.0, 0.0, 12.0, 0.0]);
    for (section, keys) in help_sections() {
        lines = lines.child(Panel::new(Label::new(section.to_uppercase()).size(11.5).bold().muted()).padding([0.0, 12.0, 0.0, 4.0]));
        for (key, meaning) in keys {
            lines = lines.child(
                row::<Msg>()
                    .gap(12.0)
                    .align(CrossAlign::Start)
                    .child(Panel::new(Label::new(key).bold().wrap().max_lines(3)).width(190.0))
                    .flex(1, Label::new(meaning).wrap().max_lines(4)),
            );
        }
    }
    let scroll = ScrollArea::new(lines).with_id(HELP_SCROLL);
    let close = Button::new("Close").primary().on_click(|| Msg::Do(Intent::Back));
    Dialog::builder("Keys and mouse")
        .width(600.0)
        .content(Panel::new(scroll).max_height(max_height))
        .content(row::<Msg>().main_align(MainAlign::End).child(close))
        .build()
}
