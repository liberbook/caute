//! The pane of an open chat: the header (avatar, bold title, dim
//! subtitle, a rule below), the search and marked-messages bars, the
//! thread (a virtualised list of rows) and the composer's place.
//!
//! Draws the `ConversationView` and emits intents; must not decide what
//! the bars offer beyond the intents every chat has.

use std::rc::Rc;

use caute_presentation::chat_list::ChatIcon;
use caute_presentation::conversation::{ConversationView, SearchView};
use caute_presentation::{Focus, Intent, MessageAction};
use caute_ui::draw::Align;
use caute_ui::{
    column, row, spacer, Button, CrossAlign, Icon, Label, Paint, Panel, Place, Pressable, Separator, Slot, Stack,
    TextInput, VirtualList, WidgetExt,
};

use super::message::{message_row, RowCx};
use super::parts::{radius, SMALL};
use super::person::{self, Shape};
use crate::msg::{FieldId, Msg, BARS, CHAT_SEARCH, COMPOSER_SLOT, EMPTY, HEADER, JUMP, MESSAGES};
use crate::view::{Avatars, Shared, W};
use crate::widgets::{NarrowOnly, PaneState, Watch};

/// Shown in the right pane while no chat is open.
pub fn placeholder() -> W {
    let words = column::<Msg>()
        .gap(8.0)
        .align(CrossAlign::Center)
        .child(Label::new("SimpleX Chat").size(18.0).bold().align(Align::Center))
        .child(Label::new("Choose a chat on the left, or press Ctrl+N to start one.").muted().wrap().align(Align::Center));
    Panel::new(Panel::new(words).max_width(360.0)).align(Place::Center, Place::Center).boxed()
}

/// A group, an invitation to one, or the notes: a square avatar.
fn shape(icon: ChatIcon) -> Shape {
    match icon {
        ChatIcon::Group | ChatIcon::GroupInactive | ChatIcon::GroupInvited | ChatIcon::Notes => Shape::Room,
        _ => Shape::Person,
    }
}

/// Avatar, bold title and dim subtitle on one line; quiet buttons for the
/// search and the chat's menu at the end.
pub fn header(view: &ConversationView, panes: &Rc<PaneState>, avatars: &Avatars) -> W {
    let back = Button::icon(Icon::ArrowLeft).on_click(|| Msg::Do(Intent::Focus(Focus::ChatList)));
    let face = person::avatar(&view.title, shape(view.icon), person::colour(&view.title), avatars.get(view.image.as_deref()));
    let mut who = row::<Msg>().gap(10.0).align(CrossAlign::Center).child(face).child(Label::new(&view.title).bold().max_lines(1));
    if !view.subtitle.is_empty() {
        who = who.child(Label::new(&view.subtitle).size(13.0).muted().max_lines(1));
    }
    let name = Pressable::new(Panel::new(who).padding((6.0, 0.0))).no_highlight().on_click(|| Msg::Do(Intent::ShowChatInfo(None)));
    let chat = view.chat;
    row()
        .gap(4.0)
        .padding([12.0, 4.0, 10.0, 4.0])
        .align(CrossAlign::Center)
        .child(NarrowOnly::new(back, Rc::clone(panes)))
        // What the buttons leave is the name's: a long one is cut, not they.
        .flex(1, row::<Msg>().align(CrossAlign::Center).child(name))
        .child(Button::icon(Icon::Search).on_click(|| Msg::Do(Intent::StartChatSearch)))
        .child(Button::icon(Icon::More).on_click(move || Msg::Do(Intent::ShowChatMenu(Some(chat)))))
        .boxed()
}

/// A quiet word that does something.
fn act(words: &str, intent: Intent) -> Pressable<Msg> {
    let label = Panel::new(Label::new(words).size(13.0)).padding((6.0, 2.0)).radius(radius(4.0));
    Pressable::new(label).radius(radius(4.0)).on_click(move || Msg::Do(intent.clone()))
}

/// The bars between the header and the thread, on the band with a rule
/// below each.
pub fn bars(search: Option<&SearchView>, marked: usize) -> W {
    let mut bars = column::<Msg>();
    if let Some(search) = search {
        let field = TextInput::field()
            .bare()
            .placeholder("search in this chat")
            .text_value(&search.text)
            .on_change(|_| Msg::Text(FieldId::ChatSearch))
            .with_id(CHAT_SEARCH);
        let line = row()
            .gap(6.0)
            .padding((18.0, 3.0))
            .align(CrossAlign::Center)
            .child(Label::new("/").size(SMALL).mono().muted())
            .flex(1, Watch::new(field, || Msg::FieldPressed(FieldId::ChatSearch)))
            .child(Label::new(&search.status).size(SMALL).mono().muted())
            .child(Button::icon(Icon::ChevronUp).on_click(|| Msg::Do(Intent::SearchNext)))
            .child(Button::icon(Icon::ChevronDown).on_click(|| Msg::Do(Intent::SearchPrev)))
            .child(Button::icon(Icon::Close).on_click(|| Msg::Do(Intent::Back)));
        bars = bars.child(Panel::new(line).background(Paint::Band)).child(Separator::horizontal());
    }
    if marked > 0 {
        let line = row()
            .gap(8.0)
            .padding((18.0, 3.0))
            .align(CrossAlign::Center)
            .child(Label::new(marked.to_string()).size(SMALL).mono().bold().color(Paint::Accent))
            .flex(1, Label::new("selected").size(13.0).muted())
            .child(act("Forward", Intent::Message(MessageAction::Forward)))
            .child(act("Copy", Intent::Message(MessageAction::Copy)))
            .child(act("Delete", Intent::ShowDeleteMenu))
            .child(Button::icon(Icon::Close).on_click(|| Msg::Do(Intent::ClearMarks)));
        bars = bars.child(Panel::new(line).background(Paint::Band)).child(Separator::horizontal());
    }
    bars.boxed()
}

/// "To the newest", while the thread is scrolled up.
pub fn jump_button() -> W {
    let button = Button::icon(Icon::ChevronDown).on_click(|| Msg::JumpToEnd);
    Panel::new(button).background(Paint::Background).border(Paint::Rule).radius(radius(18.0)).padding(1.0).boxed()
}

/// What is said in the middle of a conversation without messages.
pub fn empty(text: &str) -> W {
    Label::new(text).muted().align(Align::Center).boxed()
}

/// The pane of an open chat: built once per chat, then changed through
/// the ids of its parts.
pub fn pane(shared: &Shared) -> W {
    let (for_list, pictures, avatars, keys) =
        (Rc::clone(&shared.rows), Rc::clone(&shared.pictures), Rc::clone(&shared.avatars), Rc::clone(&shared.keys));
    let list = VirtualList::new(shared.rows.borrow().len(), move |index| match for_list.borrow().get(index) {
        Some(row) => message_row(row, &RowCx { pictures: &pictures, avatars: &avatars, keys: keys.get() }),
        None => spacer::<Msg>().boxed(),
    })
    .chat()
    .on_scroll(|visible, at_bottom| Some(Msg::Scrolled { first: visible.start, end: visible.end, at_bottom }))
    .with_id(MESSAGES);
    let jump = Slot::new(spacer::<Msg>()).with_id(JUMP);
    let thread = Stack::new()
        .child(Panel::new(list).padding((0.0, 6.0)))
        .placed(Place::Center, Place::Center, Slot::new(spacer::<Msg>()).with_id(EMPTY))
        .placed(Place::End, Place::End, Panel::new(jump).padding(16.0));
    let composer = Slot::new(spacer::<Msg>()).with_id(COMPOSER_SLOT);
    column()
        .child(Slot::new(spacer::<Msg>()).with_id(HEADER))
        .child(Separator::horizontal())
        .child(Slot::new(spacer::<Msg>()).with_id(BARS))
        .flex(1, thread)
        .child(composer)
        .boxed()
}
