//! The interface styles: one seam, one implementation per style.
//!
//! Patterns: [`Style`] is a Strategy chosen once, at the composition point
//! (`shell.rs`, through [`for_setting`]), from the setting
//! [`sx_presentation::UiStyle`]; it is also an Abstract Factory: one value
//! builds the whole family of widgets of the main screen (panes, chat-list
//! rows, conversation rows, header, composer, status line), so a mixed family
//! cannot be put together by mistake. A style difference lives inside its
//! implementation; nothing outside this tree asks which style is in use.
//!
//! Every style draws only view models and turns input into [`Msg`]s
//! (usually `Msg::Do(Intent)`). It never decides what is allowed, never
//! formats a time, size, age or name (the presentation layer gives them
//! worded) and never holds key-mode state.
//!
//! What a style must provide, beside the methods: the ids the shell changes
//! widgets by (see `crate::msg`): `CHAT_LIST` (a `VirtualList` whose rows
//! read `Shared::chats`), `CHAT_CHIPS`, `CHAT_EMPTY`, `LIST_SEARCH` (a
//! `TextInput`), `CONVERSATION` (a `Slot`), `STATUS` (a `Slot`) and `PANES`
//! in the main screen; `HEADER`, `BARS`, `MESSAGES` (a `VirtualList` over
//! `Shared::rows` that reports `Msg::Scrolled`), `JUMP`, `EMPTY` and
//! `COMPOSER_SLOT` in the conversation pane; `COMPOSER` (a `TextInput`),
//! `COMPOSER_EXTRAS`, `TIMER` and `SEND` (a `Button`) in the composer.
//!
//! The layers over the window (menus, dialogs, sheets, the file browser,
//! help) and the screens before the chats are shared (`view::layers`,
//! `view::unlock`): their chrome follows the style's [`Look`] through the
//! theme (corners, the grid, the palette), which is all the designs change
//! about them.
//!
//! A fourth style: a module beside these with a type that implements
//! [`Style`], a variant of `UiStyle` (presentation layer: its word and
//! label), and one arm in [`for_setting`].

pub mod bubbles;
pub mod minimal;
pub mod normal;

use std::rc::Rc;

use sx_presentation::chat_list::FilterChip;
use sx_presentation::composer::ComposerView;
use sx_presentation::conversation::{ConversationView, SearchView};
use sx_presentation::keymode::ActionWords;
use sx_presentation::{Intent, StatusLine, StatusView, UiStyle};
use sx_ui::draw::Look;

use super::{Avatars, Shared, W};
use crate::widgets::PaneState;

/// What the status line of a style draws from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    /// Profile, network, unread, the notice (kept on screen a while).
    pub view: StatusView,
    /// Mode, chat, hints and clock for the terminal-like lines.
    pub line: StatusLine,
    pub dark: bool,
}

/// Where a message goes, for a composer that says so (the prompt of the
/// minimal style): the user and the open chat.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Prompt {
    pub user: String,
    /// The chat's kind prefix (`#`, `@`, `*`) and name.
    pub chat: (char, String),
    /// Vim keys in NORMAL mode (the presenter's mode, from the status
    /// line): a style may put a "press i to write" line in the composer's place.
    pub vim_normal: bool,
    /// The prompt as a shell writes it (`sam@reading-group`).
    pub line: String,
    /// The words of the buttons in the key mode's manner.
    pub words: ActionWords,
}

/// One interface style: the family of widgets of the main screen.
pub trait Style {
    /// The palette family the window takes in this style (light or dark is
    /// the other setting).
    fn look(&self) -> Look;

    /// The main screen: the chat list pane, the slot of the conversation
    /// (`CONVERSATION`) and the slot of the status line (`STATUS`).
    /// `divider` is the width of the list the user last dragged it to.
    fn main_screen(&self, shared: &Shared, divider: f32) -> W;

    /// The filters above the chat list, for a pane `width` logical pixels
    /// wide: `chips` as labelled for buttons, `words` as short words for a
    /// line of text (see `ChatListView::filters`); a style draws one of them.
    fn chips(&self, chips: &[FilterChip], words: &[FilterChip], width: f32) -> W;

    /// What the chat list says when it has no rows.
    fn list_empty(&self, text: &str) -> W;

    /// The right pane while no chat is open.
    fn placeholder(&self) -> W;

    /// The pane of an open chat, with the slots it is changed through.
    fn conversation_pane(&self, shared: &Shared) -> W;

    /// Name, picture and buttons of the open chat.
    fn header(&self, view: &ConversationView, panes: &Rc<PaneState>, avatars: &Avatars) -> W;

    /// The search bar and the bar of marked messages, when shown.
    fn bars(&self, search: Option<&SearchView>, marked: usize) -> W;

    /// The words in the middle of a conversation without messages.
    fn conversation_empty(&self, text: &str) -> W;

    /// "Jump to the newest", shown while the list is scrolled up.
    fn jump_button(&self) -> W;

    /// The composer's place when nothing can be written: why, and the
    /// chat's prompt (Connect, Join).
    fn composer_closed(&self, reason: &str, prompt: Option<&(String, Intent)>) -> W;

    /// The composer of a chat one can write in.
    fn composer(&self, view: &ComposerView, prompt: &Prompt) -> W;

    /// The lines above the composer's field: reply or edit banner,
    /// attachment, mention names, slash-command hints.
    fn composer_extras(&self, view: &ComposerView) -> W;

    /// The timer control of the composer.
    fn timer(&self, view: &ComposerView) -> W;

    /// The words on the send button for the composer's `action` (`Send`,
    /// `Save`, `Forward`), as the style writes them.
    fn send_label(&self, action: &'static str, _words: ActionWords) -> String {
        action.to_owned()
    }

    /// The status line at the bottom of the window.
    fn status(&self, status: &Status) -> W;
}

/// The style of the setting.
pub fn for_setting(style: UiStyle) -> Rc<dyn Style> {
    match style {
        UiStyle::Bubbles => Rc::new(bubbles::Bubbles),
        UiStyle::Normal => Rc::new(normal::Normal),
        UiStyle::Minimal => Rc::new(minimal::Minimal),
    }
}
