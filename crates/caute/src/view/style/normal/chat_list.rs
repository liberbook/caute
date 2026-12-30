//! The sidebar: the search row, the filters, one flat row per chat (its
//! number in vim mode, avatar, name, age, preview, unread pill).
//!
//! Draws `ChatRow`s as they come; must not sort, filter, word an age or
//! decide what a row means.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use caute_presentation::chat_list::{ChatRow, FilterChip, RowMark};
use caute_presentation::{Intent, KeyMode};
use caute_ui::draw::Align;
use caute_ui::{
    column, key_cap, row, spacer, Button, CrossAlign, Icon, Label, Paint, Panel, Place, Pressable, Separator, Slot,
    Stack, TextInput, VirtualList, Widget, WidgetExt,
};

use super::parts::{marked, radius, Mark, SMALL};
use super::person::{self, Shape};
use crate::msg::{FieldId, Msg, CHAT_CHIPS, CHAT_EMPTY, CHAT_LIST, LIST_SEARCH};
use crate::view::{boxed, Avatars, W};
use crate::widgets::Watch;

/// The accent pill with the unread count (dim when the chat is muted).
fn unread_pill(chat: &ChatRow) -> Option<W> {
    if chat.unread == 0 && !chat.attention {
        return None;
    }
    let fill = if chat.muted { Paint::Muted } else { Paint::Accent };
    if chat.unread == 0 {
        // Marked unread: a bare dot.
        return Some(Panel::empty().width(8.0).height(8.0).background(fill).radius(radius(4.0)).boxed());
    }
    let count = Label::new(chat.unread.to_string()).size(11.0).mono().bold().color(Paint::OnAccent);
    Some(Panel::new(count).padding((6.0, 0.0)).background(fill).radius(radius(8.0)).boxed())
}

/// The second line: the preview, then the badges.
fn second_line(chat: &ChatRow) -> W {
    let preview = Label::new(&chat.preview).size(13.0).muted().max_lines(1);
    let preview = if chat.event { preview.italic() } else { preview };
    let mut line = row::<Msg>().gap(6.0).align(CrossAlign::Center);
    if chat.draft {
        line = line.child(Label::new("Draft").size(13.0).color(Paint::Danger));
    }
    line = line.flex(1, preview);
    if chat.reports > 0 {
        line = line.child(Label::new(format!("⚑ {}", chat.reports)).size(SMALL).mono().bold().color(Paint::Danger));
    }
    if chat.mention {
        line = line.child(Label::new("@").size(SMALL).mono().bold().color(Paint::Accent));
    }
    if let Some(pill) = unread_pill(chat) {
        line = line.child(boxed(pill));
    } else if chat.muted {
        line = line.child(Label::new("muted").size(11.0).mono().muted());
    }
    line.boxed()
}

/// One chat. `keys`: the number before the avatar shows with vim keys.
pub fn chat_row(chat: &ChatRow, avatars: &Avatars, keys: &Rc<Cell<KeyMode>>) -> W {
    let name = match chat.mark {
        RowMark::Normal => Paint::Text,
        RowMark::NeedsAnswer => Paint::Accent,
        RowMark::Pending => Paint::Muted,
    };
    let mut first = row::<Msg>().gap(8.0).align(CrossAlign::Center).flex(1, Label::new(&chat.title).bold().color(name).max_lines(1));
    if !chat.tags.is_empty() {
        first = first.child(Label::new(chat.tags.join(" ")).size(11.5).muted());
    }
    if chat.favorite {
        first = first.child(Label::new("★").size(SMALL).color(Paint::Accent));
    }
    first = first.child(Label::new(&chat.age).size(SMALL).mono().muted());

    // The numbers are vim's; the row is built again when the key mode changes.
    let number = match keys.get() {
        KeyMode::Vim => Panel::new(Label::new(chat.number.to_string()).size(SMALL).mono().muted()).width(15.0).align_x(Place::End).boxed(),
        KeyMode::Standard => spacer::<Msg>().boxed(),
    };
    let shape = Shape::of_prefix(chat.prefix);
    let face = person::avatar(&chat.title, shape, person::colour(&chat.title), avatars.get(chat.image.as_deref()));
    let content = row::<Msg>()
        .gap(9.0)
        .align(CrossAlign::Center)
        .child(boxed(number))
        .child(face)
        .flex(1, column::<Msg>().gap(1.0).child(first).child(boxed(second_line(chat))));
    let mark = if chat.open {
        Mark::Current
    } else if chat.selected {
        Mark::Band
    } else {
        Mark::Plain
    };
    let id = chat.chat;
    Pressable::new(boxed(marked(content, mark, [6.0, 7.0, 8.0, 7.0])))
        .no_highlight()
        .radius(radius(6.0))
        .on_click(move || Msg::ChatClicked(id))
        .on_context(move |at| Msg::ChatMenu(id, at))
        .boxed()
}

/// The filters, as quiet words: the active one on the band.
pub fn chips(chips: &[FilterChip], width: f32) -> W {
    let mut lines = column::<Msg>().gap(2.0).padding([10.0, 6.0, 10.0, 6.0]);
    let mut line = row::<Msg>().gap(2.0);
    let mut used = 0.0;
    for chip in chips {
        // Near enough for breaking lines: 7 px a character at 12 px mono, the padding.
        let wide = chip.label.chars().count() as f32 * 7.3 + 16.0;
        if used > 0.0 && used + wide > width - 20.0 {
            lines = lines.child(std::mem::replace(&mut line, row::<Msg>().gap(2.0)));
            used = 0.0;
        }
        used += wide;
        let (fill, ink) = if chip.active { (Paint::Band, Paint::Text) } else { (Paint::None, Paint::Muted) };
        let mut label = Label::new(&chip.label).size(SMALL).mono().color(ink);
        if chip.active {
            label = label.bold();
        }
        let intent = chip.intent.clone();
        let pill = Panel::new(label).padding((7.0, 2.0)).background(fill).radius(radius(4.0));
        line = line.child(Pressable::new(pill).no_highlight().radius(radius(4.0)).on_click(move || Msg::Do(intent.clone())));
    }
    lines.child(line).boxed()
}

/// What is said where the rows would be when there are none.
pub fn empty(text: &str) -> W {
    if text.is_empty() {
        return spacer::<Msg>().boxed();
    }
    Panel::new(Label::new(text).wrap().muted().align(Align::Center)).padding(24.0).max_width(260.0).boxed()
}

/// The search row: `/ search` with vim keys, `Search [Ctrl K]` with
/// standard ones; the menu and "new chat" as quiet buttons at its ends.
fn search_row(keys: &Rc<Cell<KeyMode>>) -> W {
    let vim = keys.get() == KeyMode::Vim;
    let field = TextInput::field()
        .bare()
        .placeholder(if vim { "search" } else { "Search" })
        .on_change(|_| Msg::Text(FieldId::ListSearch))
        .with_id(LIST_SEARCH);
    let slash = Label::new("/").size(SMALL).mono().muted();
    // `/ search` with vim keys, `Search  Ctrl K` with standard ones; the
    // row is built again when the key mode changes.
    let (before, after) = if vim {
        (Panel::new(slash).padding([0.0, 0.0, 2.0, 0.0]).boxed(), spacer::<Msg>().boxed())
    } else {
        (spacer::<Msg>().boxed(), key_cap("Ctrl K").boxed())
    };
    row::<Msg>()
        .gap(4.0)
        .padding([6.0, 5.0, 6.0, 5.0])
        .align(CrossAlign::Center)
        .child(Button::icon(Icon::Menu).on_click(|| Msg::Do(Intent::ShowMainMenu)))
        .child(boxed(before))
        .flex(1, Watch::new(field, || Msg::FieldPressed(FieldId::ListSearch)))
        .child(boxed(after))
        .child(Button::icon(Icon::Plus).on_click(|| Msg::Do(Intent::ShowNewChat)))
        .boxed()
}

/// The pane: built once, then changed through the ids of its parts.
pub fn pane(rows: &Rc<RefCell<Vec<ChatRow>>>, avatars: &Rc<Avatars>, keys: &Rc<Cell<KeyMode>>) -> impl Widget<Msg> {
    let (for_list, avatars, for_rows) = (Rc::clone(rows), Rc::clone(avatars), Rc::clone(keys));
    let list = VirtualList::new(rows.borrow().len(), move |index| match for_list.borrow().get(index) {
        Some(chat) => Panel::new(boxed(chat_row(chat, &avatars, &for_rows))).padding((6.0, 1.0)).boxed(),
        None => spacer::<Msg>().boxed(),
    })
    .with_id(CHAT_LIST);
    let body = Stack::new().child(Panel::new(list).padding([0.0, 5.0, 0.0, 5.0])).placed(
        Place::Center,
        Place::Center,
        Slot::new(spacer::<Msg>()).with_id(CHAT_EMPTY),
    );
    column()
        .child(boxed(search_row(keys)))
        .child(Separator::horizontal())
        .child(Slot::new(spacer::<Msg>()).with_id(CHAT_CHIPS))
        .flex(1, body)
}
