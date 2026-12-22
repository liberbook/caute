//! View models shared by the terminal and the graphical front end (MVVM).
//!
//! Nothing here knows about terminals or pixels. A front end feeds
//! [`Intent`]s into the [`Presenter`] and draws what its `*_view` methods
//! return: plain data, already worded and ordered. Rules about what may be
//! done come from the domain and are applied here once, so views never
//! repeat them.
//!
//! * [`Presenter`] - the root: routing of intents, screens, layers, focus.
//! * [`chat_list`], [`conversation`], [`composer`] - the three panes.
//! * [`modal`] - menus, confirmations, forms and sheets as data.
//! * [`files`] - the file browser used to attach and to save.
//! * [`text`] - the text field every input uses.
//! * [`format`] - times, sizes and durations as people read them.

pub mod chat_list;
pub mod composer;
pub mod conversation;
pub mod files;
pub mod format;
pub mod intent;
pub mod modal;
pub mod text;

mod presenter;

pub use format::ClockInfo;
pub use intent::{Focus, Intent, MessageAction, ReportReason, SettingsIntent, SettingsPage};
pub use modal::Modal;
pub use presenter::{Context, Presenter, Screen, StatusView, UnlockStage, UnlockView};
pub use text::{TextEdit, TextInput};

/// The reactions a message can be given.
pub use presenter::REACTIONS;
pub use presenter::{close_decision, CloseBehavior, CloseDecision, Density, PREF_CLOSE_TO_TRAY, PREF_MESSAGE_DENSITY};
