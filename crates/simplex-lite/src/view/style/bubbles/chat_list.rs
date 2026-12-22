//! The chat list pane: search, filter chips and one row per chat.

use std::cell::RefCell;
use std::rc::Rc;

use sx_presentation::chat_list::{ChatRow, FilterChip, RowMark};
use sx_presentation::Intent;
use sx_ui::draw::Align;
use sx_ui::{
    column, row, spacer, Avatar, Badge, Button, CrossAlign, Icon, Label, Paint, Panel, Place, Pressable, Separator,
    Slot, Stack, TextInput, VirtualList, Widget, WidgetExt,
};

use crate::view::{boxed, Avatars, W};
use crate::msg::{FieldId, Msg, CHAT_CHIPS, CHAT_EMPTY, CHAT_LIST, LIST_SEARCH};
use crate::widgets::Watch;

/// One chat: picture, name, time, last words, badges.
pub fn chat_row(chat: &ChatRow, avatars: &Avatars) -> W {
    let name_color = match chat.mark {
        RowMark::Normal => Paint::Text,
        RowMark::NeedsAnswer => Paint::Accent,
        RowMark::Pending => Paint::Muted,
    };
    let mut title = row::<Msg>().gap(6.0).align(CrossAlign::Center).flex(1, Label::new(&chat.title).bold().color(name_color));
    if !chat.tags.is_empty() {
        title = title.child(Label::new(chat.tags.join(" ")).size(11.5).muted());
    }
    if chat.favorite {
        title = title.child(Label::new("★").size(12.0).color(Paint::Accent));
    }
    title = title.child(Label::new(&chat.time).size(12.0).muted());

    let preview = if chat.draft {
        Label::new(format!("Draft: {}", chat.preview)).size(13.0).color(Paint::Danger)
    } else if chat.event {
        Label::new(&chat.preview).size(13.0).italic().muted()
    } else {
        Label::new(&chat.preview).size(13.0).muted()
    };
    let mut second = row::<Msg>().gap(6.0).align(CrossAlign::Center).flex(1, preview);
    if chat.reports > 0 {
        // Reports wait for the user as a moderator: a flag with their number.
        let flag = Badge::new(format!("⚑ {}", chat.reports)).colors(Paint::Danger, Paint::OnAccent);
        second = second.child(flag);
    }
    if chat.mention {
        second = second.child(Badge::new("@"));
    }
    if chat.unread > 0 || chat.attention {
        let badge = if chat.unread > 0 { Badge::count(chat.unread) } else { Badge::new(" ") };
        second = second.child(if chat.muted { badge.muted() } else { badge });
    } else if chat.muted {
        second = second.child(Label::new("muted").size(11.0).muted());
    }
    let content = row()
        .gap(10.0)
        .padding((12.0, 8.0))
        .align(CrossAlign::Center)
        .child(Avatar::new(&chat.title).size(44.0).image(avatars.get(chat.image.as_deref())))
        .flex(1, column().gap(4.0).child(title).child(second));
    let id = chat.chat;
    Pressable::new(content)
        .selected(chat.open)
        .on_click(move || Msg::ChatClicked(id))
        .on_context(move |at| Msg::ChatMenu(id, at))
        .boxed()
}

/// The row with the keyboard cursor on it is tinted (the open chat is
/// marked more strongly already).
pub fn chat_row_marked(chat: &ChatRow, cursor: bool, avatars: &Avatars) -> W {
    let body = chat_row(chat, avatars);
    if !cursor || chat.open {
        return body;
    }
    Panel::new(boxed(body)).background(Paint::SurfaceHover).boxed()
}

/// The filters above the list, on as many lines as `width` (logical
/// pixels) asks for.
pub fn chips(chips: &[FilterChip], width: f32) -> W {
    let mut lines = column::<Msg>().gap(6.0).padding([12.0, 0.0, 12.0, 8.0]);
    let mut line = row::<Msg>().gap(6.0);
    let mut used = 0.0;
    for chip in chips {
        // Near enough for breaking lines: the label at 12.5 px, the pill's padding, the gap.
        let wide = chip.label.chars().count() as f32 * 7.4 + 26.0;
        if used > 0.0 && used + wide > width - 24.0 {
            lines = lines.child(std::mem::replace(&mut line, row::<Msg>().gap(6.0)));
            used = 0.0;
        }
        used += wide;
        let (fill, ink) = if chip.active { (Paint::Accent, Paint::OnAccent) } else { (Paint::SurfaceHover, Paint::Text) };
        let label = Label::new(&chip.label).size(12.5).color(ink);
        let intent = chip.intent.clone();
        let pill = Panel::new(label).padding((10.0, 4.0)).background(fill).radius(12.0);
        line = line.child(Pressable::new(pill).no_highlight().radius(12.0).on_click(move || Msg::Do(intent.clone())));
    }
    lines.child(line).boxed()
}

/// What is said where the rows would be when there are none.
pub fn empty(text: &str) -> W {
    if text.is_empty() {
        return spacer::<Msg>().boxed();
    }
    Panel::new(Label::new(text).wrap().muted().align(Align::Center)).padding(24.0).max_width(280.0).boxed()
}

/// The pane: built once, then changed through the ids of its parts.
pub fn pane(rows: &Rc<RefCell<Vec<ChatRow>>>, avatars: &Rc<Avatars>) -> impl Widget<Msg> {
    let (for_list, avatars) = (Rc::clone(rows), Rc::clone(avatars));
    let list = VirtualList::new(rows.borrow().len(), move |index| {
        let rows = for_list.borrow();
        match rows.get(index) {
            Some(chat) => chat_row_marked(chat, chat.selected, &avatars),
            None => spacer::<Msg>().boxed(),
        }
    })
    .with_id(CHAT_LIST);
    let search = TextInput::field().placeholder("Search").on_change(|_| Msg::Text(FieldId::ListSearch)).with_id(LIST_SEARCH);
    let top = row()
        .gap(6.0)
        .padding((10.0, 10.0))
        .align(CrossAlign::Center)
        .child(Button::icon(Icon::Menu).on_click(|| Msg::Do(Intent::ShowMainMenu)))
        .flex(1, Watch::new(search, || Msg::FieldPressed(FieldId::ListSearch)))
        .child(Button::icon(Icon::Plus).on_click(|| Msg::Do(Intent::ShowNewChat)));
    let body = Stack::new().child(list).placed(Place::Center, Place::Center, Slot::new(spacer::<Msg>()).with_id(CHAT_EMPTY));
    let content = column()
        .child(top)
        .child(Slot::new(spacer::<Msg>()).with_id(CHAT_CHIPS))
        .child(Separator::horizontal())
        .flex(1, body);
    Panel::new(content).background(Paint::Surface)
}
