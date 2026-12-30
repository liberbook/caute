//! What widgets tell the shell, and the names of the widgets it changes.

use std::path::PathBuf;

use caute_domain::{ChatRef, MessageId};
use caute_presentation::{Intent, MessageAction};
use caute_ui::draw::Point;
use caute_ui::Id;

/// A text field of the presentation layer shown as a widget.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FieldId {
    Passphrase,
    /// A field of the first-profile form.
    FirstProfile(usize),
    ListSearch,
    ChatSearch,
    Composer,
    /// A field of the form in layer `depth`.
    Form { depth: usize, index: usize },
    /// The search field of the sheet in layer `depth`.
    SheetFilter { depth: usize },
}

/// What the tray icon or another start of the program asks of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowAction {
    Show,
    Hide,
    /// Switch between quitting and staying in the tray when the window is closed.
    ToggleCloseToTray,
    /// Whether a tray shows the icon now.
    TrayAvailable(bool),
}

/// A message from a widget (or from another thread) to the shell.
#[derive(Debug, Clone, PartialEq)]
pub enum Msg {
    /// Another thread has something new to show.
    Wake,
    /// A new minute began: the status line's clock is drawn again.
    ClockTick,
    /// A button, chip or link that stands for one intent.
    Do(Intent),
    /// The pointer rests on this reaction of a message.
    RestOnReaction(MessageId, String),
    /// An entry of the menu in layer `depth` was chosen, which closed that layer.
    Choose { depth: usize, index: usize },
    /// A line of the sheet, or a button of the question, in layer `depth` was clicked.
    Pick { depth: usize, index: usize },
    ChatClicked(ChatRef),
    ChatMenu(ChatRef, Point),
    MessageClicked(MessageId),
    MessageMenu(MessageId, Point),
    /// A button on a message: act on that message.
    MessageAction(MessageId, MessageAction),
    /// A shown picture was clicked: show it whole over the window.
    ShowPicture(MessageId),
    /// A click beside the whole picture, or Esc: close it.
    ClosePicture,
    /// A `simplex:` link in a message: look at it before connecting.
    SimplexLink(String),
    /// The text or the caret of a field changed.
    Text(FieldId),
    /// A right click on a marked word of the message being written, at this
    /// byte of its text.
    MarkMenu(usize),
    /// A right click elsewhere in the message being written.
    ComposerMenu,
    /// The pointer went down in a field: it gets the focus.
    FieldPressed(FieldId),
    /// The conversation was scrolled: the first row in view, the row after
    /// the last one in view, and whether the end of the rows is in view.
    Scrolled { first: usize, end: usize, at_bottom: bool },
    JumpToEnd,
    /// The send button.
    Send,
    /// A name of the mention popup was clicked.
    Mention(usize),
    /// The submit button of the top form.
    SubmitForm,
    /// The file chooser's answer.
    FileChosen(PathBuf),
    /// The divider between the panes was let go at this width.
    Divider(f32),
    /// For the window itself, not the screen in it (handled before the shell).
    Window(WindowAction),
}

const fn id(name: u32) -> Id {
    Id::named(name)
}

/// The slot the whole screen sits in.
pub const SCREEN: Id = id(1);
pub const PASSPHRASE: Id = id(2);
pub const STATUS: Id = id(3);
/// The status line inside its slot; its timer ticks the clock.
pub const CLOCK: Id = id(4);
pub const CHAT_LIST: Id = id(10);
pub const CHAT_CHIPS: Id = id(11);
pub const LIST_SEARCH: Id = id(12);
pub const CHAT_EMPTY: Id = id(13);
pub const PANES: Id = id(14);
pub const HEADER: Id = id(20);
pub const BARS: Id = id(21);
pub const MESSAGES: Id = id(22);
pub const JUMP: Id = id(23);
pub const CHAT_SEARCH: Id = id(24);
pub const CONVERSATION: Id = id(25);
pub const EMPTY: Id = id(26);
pub const COMPOSER_SLOT: Id = id(30);
pub const COMPOSER: Id = id(31);
pub const COMPOSER_EXTRAS: Id = id(32);
pub const SEND: Id = id(33);
pub const TIMER: Id = id(34);
pub const FIRST_PROFILE: u32 = 40;
pub const HELP_SCROLL: Id = id(50);
/// The slot of the whole picture in its layer.
pub const PICTURE: Id = id(60);

/// Ids of the widgets of the layer at `depth`.
#[derive(Debug, Clone, Copy)]
pub struct LayerIds(u32);

impl LayerIds {
    pub fn at(depth: usize) -> Self {
        Self(1_000_000 + depth as u32 * 100_000)
    }

    pub fn title(self) -> Id {
        id(self.0)
    }

    pub fn body(self) -> Id {
        id(self.0 + 1)
    }

    pub fn scroll(self) -> Id {
        id(self.0 + 2)
    }

    pub fn filter(self) -> Id {
        id(self.0 + 3)
    }

    pub fn buttons(self) -> Id {
        id(self.0 + 4)
    }

    pub fn note(self) -> Id {
        id(self.0 + 5)
    }

    pub fn field(self, index: usize) -> Id {
        id(self.0 + 100 + index as u32)
    }

    pub fn line(self, index: usize) -> Id {
        id(self.0 + 1000 + index as u32)
    }
}

/// The widget of a field.
pub fn field_widget(field: FieldId) -> Id {
    match field {
        FieldId::Passphrase => PASSPHRASE,
        FieldId::FirstProfile(index) => id(FIRST_PROFILE + index as u32),
        FieldId::ListSearch => LIST_SEARCH,
        FieldId::ChatSearch => CHAT_SEARCH,
        FieldId::Composer => COMPOSER,
        FieldId::Form { depth, index } => LayerIds::at(depth).field(index),
        FieldId::SheetFilter { depth } => LayerIds::at(depth).filter(),
    }
}

/// Ids by message for the parts of a message that are looked up again;
/// far above the ids of the layers' widgets.
fn of_message(base: u32, message: MessageId) -> Id {
    id(base + (message.0 as u64 % 100_000_000) as u32)
}

/// The picture shown in a message.
pub fn message_picture(message: MessageId) -> Id {
    of_message(2_000_000_000, message)
}

/// The buttons of a message's file line.
pub fn file_buttons(message: MessageId) -> Id {
    of_message(2_100_000_000, message)
}
