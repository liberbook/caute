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
//! * [`appearance`] - interface style and key mode, as settings.
//! * [`commands`] - the slash commands of the composer (a registry).
//! * [`grid`] - name column, middle cut, sender colours and prompt names for grid views.
//! * [`scripts`] - the user's own scripts, worded.
//! * [`spelling`] - misspelled words in the message being written.
//! * [`keymode`] - the vim key mode as a state machine, its bindings as data.

pub mod appearance;
pub mod chat_list;
pub mod commands;
pub mod composer;
pub mod conversation;
pub mod files;
pub mod format;
pub mod grid;
pub mod intent;
pub mod keymode;
pub mod modal;
pub mod scripts;
pub mod spelling;
pub mod text;

mod presenter;

pub use format::{ClockInfo, TimeZone};
pub use intent::{AppearanceIntent, Focus, Intent, MessageAction, ReportReason, ScriptIntent, SettingsIntent, SettingsPage, SpellingIntent};
pub use modal::Modal;
pub use appearance::{Appearance, KeyMode, UiStyle};
pub use presenter::{Context, Presenter, Screen, StatusLine, StatusView, UnlockStage, UnlockView};
pub use text::{TextEdit, TextInput};

/// The reactions a message can be given.
pub use presenter::REACTIONS;
pub use presenter::status_clock::{until_next_minute, until_next_minute_now};
pub use presenter::{close_decision, CloseBehavior, CloseDecision, PREF_CLOSE_TO_TRAY};
