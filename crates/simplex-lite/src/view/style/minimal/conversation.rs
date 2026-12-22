//! The conversation pane: the title row (`#reading-group  34 members`,
//! then `find` and `menu`), the search and selection bars as lines of
//! words, the virtualised list of message rows, the jump to the newest.
//!
//! It draws the `ConversationView` it is given and emits `Msg`s; what can
//! be done to marked messages comes as intents, nothing is decided here.

use std::rc::Rc;

use sx_presentation::chat_list::ChatIcon;
use sx_presentation::conversation::{ConversationView, SearchView};
use sx_presentation::{Focus, Intent, MessageAction};
use sx_ui::draw::Align;
use sx_ui::{
    column, spacer, Label, Paint, Panel, Place, Pressable, RichSpan, RichText, Separator, Slot, Stack, TextInput,
    VirtualList, WidgetExt,
};

use super::chat_list::{action, FIELD_PAD};
use super::grid::{Bleed, Col, Grid};
use super::message::{message_row, SIDE};
use crate::msg::{FieldId, Msg, BARS, CHAT_SEARCH, COMPOSER_SLOT, EMPTY, HEADER, JUMP, MESSAGES};
use crate::view::{Shared, W};
use crate::widgets::{NarrowOnly, PaneState, Watch};

/// The kind of chat as the terminal writes it before the name.
fn prefix(icon: ChatIcon) -> char {
    match icon {
        ChatIcon::Group | ChatIcon::GroupInactive | ChatIcon::GroupInvited => '#',
        ChatIcon::Notes => '*',
        _ => '@',
    }
}

/// Shown in the right pane while no chat is open.
pub fn placeholder() -> W {
    let words = column::<Msg>()
        .child(Label::new("no chat open").muted().align(Align::Center))
        .child(Label::new("alt+1…9 or a click opens one").muted().align(Align::Center));
    Panel::new(words).align(Place::Center, Place::Center).boxed()
}

/// The title row of the open chat.
pub fn header(view: &ConversationView, panes: &Rc<PaneState>) -> W {
    let mut spans = vec![
        RichSpan::new(prefix(view.icon).to_string()).color(Paint::Muted),
        RichSpan::new(view.title.clone()).bold(),
    ];
    if !view.subtitle.is_empty() {
        spans.push(RichSpan::new(format!("  {}", view.subtitle)).color(Paint::Muted));
    }
    let title = Pressable::new(RichText::<Msg>::new(spans).max_lines(1)).no_highlight().on_click(|| Msg::Do(Intent::ShowChatInfo(None)));
    let chat = view.chat;
    Grid::new()
        .sides(SIDE, SIDE)
        .gap(2)
        .pad(6.0, 6.0)
        .col(Col::Fit, NarrowOnly::new(action("back", Msg::Do(Intent::Focus(Focus::ChatList))), Rc::clone(panes)))
        .col(Col::Fill(None), title)
        .col(Col::Fit, action("find", Msg::Do(Intent::StartChatSearch)))
        .col(Col::Fit, action("menu", Msg::Do(Intent::ShowChatMenu(Some(chat)))))
        .boxed()
}

/// The bars between the title and the messages: search, then marked.
pub fn bars(search: Option<&SearchView>, marked: usize) -> W {
    let mut bars = column::<Msg>();
    if let Some(search) = search {
        let field = TextInput::field()
            .bare()
            .placeholder("find in this chat")
            .text_value(&search.text)
            .on_change(|_| Msg::Text(FieldId::ChatSearch))
            .with_id(CHAT_SEARCH);
        let line = Grid::new()
            .sides(SIDE, SIDE)
            .gap(2)
            .pad(3.0, 3.0)
            .background(Paint::Band)
            .col(Col::Fit, Label::new("find ❯").bold().color(Paint::Accent))
            .col(Col::Fill(None), Bleed::new(Watch::new(field, || Msg::FieldPressed(FieldId::ChatSearch)), FIELD_PAD.0, FIELD_PAD.1))
            .col(Col::Fit, Label::new(&search.status).muted())
            .col(Col::Fit, action("next", Msg::Do(Intent::SearchNext)))
            .col(Col::Fit, action("prev", Msg::Do(Intent::SearchPrev)))
            .col(Col::Fit, action("close", Msg::Do(Intent::Back)));
        bars = bars.child(line).child(Separator::horizontal());
    }
    if marked > 0 {
        let line = Grid::new()
            .sides(SIDE, SIDE)
            .gap(2)
            .pad(3.0, 3.0)
            .background(Paint::Band)
            .col(Col::Fill(None), Label::new(format!("{marked} selected")).bold())
            .col(Col::Fit, action("forward", Msg::Do(Intent::Message(MessageAction::Forward))))
            .col(Col::Fit, action("copy", Msg::Do(Intent::Message(MessageAction::Copy))))
            .col(Col::Fit, action("delete", Msg::Do(Intent::ShowDeleteMenu)))
            .col(Col::Fit, action("cancel", Msg::Do(Intent::ClearMarks)));
        bars = bars.child(line).child(Separator::horizontal());
    }
    bars.boxed()
}

/// `▾ newest` over the corner of the list while it is scrolled up.
pub fn jump_button() -> W {
    let words = Panel::new(Label::new(" ▾ newest ").color(Paint::Accent)).background(Paint::Band).border(Paint::Rule);
    Pressable::new(words).no_highlight().on_click(|| Msg::JumpToEnd).boxed()
}

/// What is said in the middle of a conversation without messages.
pub fn empty(text: &str) -> W {
    Label::new(text).muted().align(Align::Center).boxed()
}

/// The pane of an open chat: built once per chat, then changed through
/// the ids of its parts.
pub fn pane(shared: &Shared) -> W {
    let (for_list, for_pictures) = (Rc::clone(&shared.rows), Rc::clone(&shared.pictures));
    let list = VirtualList::new(shared.rows.borrow().len(), move |index| match for_list.borrow().get(index) {
        Some(row) => message_row(row, &for_pictures),
        None => spacer::<Msg>().boxed(),
    })
    .chat()
    .on_scroll(|visible, at_bottom| Some(Msg::Scrolled { first: visible.start, end: visible.end, at_bottom }))
    .with_id(MESSAGES);
    let messages = Stack::new()
        .child(Panel::new(list).padding((0.0, 8.0)))
        .placed(Place::Center, Place::Center, Slot::new(spacer::<Msg>()).with_id(EMPTY))
        .placed(Place::End, Place::End, Panel::new(Slot::new(spacer::<Msg>()).with_id(JUMP)).padding(16.0));
    column()
        .child(Slot::new(spacer::<Msg>()).with_id(HEADER))
        .child(Separator::horizontal())
        .child(Slot::new(spacer::<Msg>()).with_id(BARS))
        .flex(1, messages)
        .child(Separator::horizontal())
        .child(Slot::new(spacer::<Msg>()).with_id(COMPOSER_SLOT))
        .boxed()
}
