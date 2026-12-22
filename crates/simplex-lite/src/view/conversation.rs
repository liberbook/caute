//! The conversation pane: header, bars (search, marked messages), the
//! virtualised list of messages and the "jump to newest" button.

use std::rc::Rc;

use sx_presentation::conversation::{ConversationView, Row, SearchView};
use sx_presentation::{Focus, Intent, MessageAction};
use sx_ui::draw::Align;
use sx_ui::{
    column, row, spacer, Avatar, Button, CrossAlign, Icon, Label, Paint, Panel, Place, Pressable, Separator, Slot,
    Stack, TextInput, VirtualList, WidgetExt,
};

use super::message::{message_row, Pictures};
use super::{Avatars, Shared, W};
use crate::msg::{FieldId, Msg, BARS, CHAT_SEARCH, COMPOSER_SLOT, EMPTY, HEADER, JUMP, MESSAGES};
use crate::widgets::{NarrowOnly, PaneState, Watch};

/// Shown in the right pane while no chat is open.
pub fn placeholder() -> W {
    let words = column::<Msg>()
        .gap(8.0)
        .align(CrossAlign::Center)
        .child(Label::new("SimpleX Chat").size(20.0).bold().align(Align::Center))
        .child(Label::new("Choose a chat on the left, or press Ctrl+N to start one.").muted().wrap().align(Align::Center));
    Panel::new(Panel::new(words).max_width(360.0)).align(Place::Center, Place::Center).boxed()
}

/// Name, state and the buttons of the open chat.
pub fn header(view: &ConversationView, panes: &Rc<PaneState>, avatars: &Avatars) -> W {
    let back = Button::icon(Icon::ArrowLeft).on_click(|| Msg::Do(Intent::Focus(Focus::ChatList)));
    let mut names = column::<Msg>().gap(1.0).child(Label::new(&view.title).bold());
    if !view.subtitle.is_empty() {
        names = names.child(Label::new(&view.subtitle).size(12.0).muted());
    }
    let who = row::<Msg>().gap(10.0).align(CrossAlign::Center).child(Avatar::new(&view.title).size(36.0).image(avatars.get(view.image.as_deref()))).flex(1, names);
    let chat = view.chat;
    row()
        .gap(6.0)
        .padding((12.0, 8.0))
        .align(CrossAlign::Center)
        .child(NarrowOnly::new(back, Rc::clone(panes)))
        .flex(1, Pressable::new(who).no_highlight().on_click(|| Msg::Do(Intent::ShowChatInfo(None))))
        .child(Button::icon(Icon::Search).on_click(|| Msg::Do(Intent::StartChatSearch)))
        .child(Button::icon(Icon::More).on_click(move || Msg::Do(Intent::ShowChatMenu(Some(chat)))))
        .boxed()
}

/// The bars between the header and the messages. The search field keeps
/// its widget while the bar is shown, so `search_field` says whether to
/// build it.
pub fn bars(search: Option<&SearchView>, marked: usize) -> W {
    let mut bars = column::<Msg>();
    if let Some(search) = search {
        let field = TextInput::field()
            .placeholder("Search in this chat")
            .text_value(&search.text)
            .on_change(|_| Msg::Text(FieldId::ChatSearch))
            .with_id(CHAT_SEARCH);
        let line = row()
            .gap(6.0)
            .padding((12.0, 6.0))
            .align(CrossAlign::Center)
            .flex(1, Watch::new(field, || Msg::FieldPressed(FieldId::ChatSearch)))
            .child(Label::new(&search.status).size(12.0).muted())
            .child(Button::icon(Icon::ChevronUp).on_click(|| Msg::Do(Intent::SearchNext)))
            .child(Button::icon(Icon::ChevronDown).on_click(|| Msg::Do(Intent::SearchPrev)))
            .child(Button::icon(Icon::Close).on_click(|| Msg::Do(Intent::Back)));
        bars = bars.child(Panel::new(line).background(Paint::Surface)).child(Separator::horizontal());
    }
    if marked > 0 {
        let act = |label: &str, intent: Intent| Button::new(label).flat().on_click(move || Msg::Do(intent.clone()));
        let line = row()
            .gap(6.0)
            .padding((14.0, 4.0))
            .align(CrossAlign::Center)
            .flex(1, Label::new(format!("{marked} selected")).bold())
            .child(act("Forward", Intent::Message(MessageAction::Forward)))
            .child(act("Copy", Intent::Message(MessageAction::Copy)))
            .child(act("Delete", Intent::ShowDeleteMenu))
            .child(Button::icon(Icon::Close).on_click(|| Msg::Do(Intent::ClearMarks)));
        bars = bars.child(Panel::new(line).background(Paint::Surface)).child(Separator::horizontal());
    }
    bars.boxed()
}

/// The round button over the corner of the list while it is scrolled up.
pub fn jump_button() -> W {
    let button = Button::icon(Icon::ChevronDown).on_click(|| Msg::JumpToEnd);
    Panel::new(button).background(Paint::Surface).border(Paint::Border).radius(18.0).padding(2.0).boxed()
}

/// What is said in the middle of a conversation without messages.
pub fn empty(text: &str) -> W {
    Label::new(text).muted().align(Align::Center).boxed()
}

/// The pane of an open chat: built once per chat, then changed through
/// the ids of its parts.
pub fn pane(shared: &Shared) -> W {
    let (for_list, for_pictures) = (Rc::clone(&shared.rows), Rc::clone(&shared.pictures));
    let (avatars, density) = (Rc::clone(&shared.avatars), Rc::clone(&shared.density));
    let list = VirtualList::new(shared.rows.borrow().len(), move |index| match for_list.borrow().get(index) {
        Some(row) => message_row(row, &for_pictures, &avatars, density.get()),
        None => spacer::<Msg>().boxed(),
    })
    .chat()
    .on_scroll(|visible, at_bottom| Some(Msg::Scrolled { first: visible.start, end: visible.end, at_bottom }))
    .with_id(MESSAGES);
    let jump = Slot::new(spacer::<Msg>()).with_id(JUMP);
    let messages = Stack::new()
        .child(list)
        .placed(Place::Center, Place::Center, Slot::new(spacer::<Msg>()).with_id(EMPTY))
        .placed(Place::End, Place::End, Panel::new(jump).padding(16.0));
    column()
        .child(Panel::new(Slot::new(spacer::<Msg>()).with_id(HEADER)).background(Paint::Surface))
        .child(Separator::horizontal())
        .child(Slot::new(spacer::<Msg>()).with_id(BARS))
        .flex(1, messages)
        .child(Separator::horizontal())
        .child(Panel::new(Slot::new(spacer::<Msg>()).with_id(COMPOSER_SLOT)).background(Paint::Surface))
        .boxed()
}
