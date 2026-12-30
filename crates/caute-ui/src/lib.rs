//! A small retained widget toolkit for a chat application, drawn on the
//! CPU with `caute-draw`.
//!
//! The interface is one tree of [`Widget`]s, walked for layout, painting,
//! hit testing and input alike. Widgets tell the application what the
//! user did by emitting *messages*: values of a type the application
//! defines (usually an enum), produced by the closures it gave the
//! widgets. The application changes widgets by looking them up by [`Id`]
//! ([`Ui::with`]).
//!
//! * [`Ui`] owns the tree, routes events, tracks focus, hover and what
//!   needs repainting. It needs no window: [`Harness`] drives it in tests
//!   and writes PNG files.
//! * [`run`] opens a window (winit + softbuffer) around a [`Ui`] and an
//!   [`App`]; [`Waker`] lets other threads deliver messages to it.
//! * Layout: [`row`], [`column`], [`Panel`], [`Stack`], [`Split`],
//!   [`ScrollArea`], [`Slot`], [`Separator`].
//! * [`VirtualList`]: any number of rows of differing heights, only those
//!   in view built and painted, with chat-style anchoring.
//! * Text: [`Label`], [`RichText`], [`TextInput`] (field and area).
//! * Controls: [`Button`], [`Checkbox`] / [`Toggle`], [`Badge`],
//!   [`Avatar`], [`ProgressBar`], [`Image`], [`IconView`], [`Pressable`].
//! * Above the window: [`Menu`], [`Dialog`], notices, [`FileChooser`], and
//!   a few words beside what the pointer rests on ([`Ui::show_tip`]).
//!
//! Sizes given to widgets are in logical pixels and scaled by the theme;
//! rectangles in events and layout are physical pixels.
//!
//! This crate knows nothing about chat.
//!
//! Known limits: no accessibility tree; text is not shaped (see
//! `caute-draw`); one window.

mod clipboard;
mod controls;
mod core;
mod edit;
mod file_chooser;
mod harness;
mod host;
mod icons;
mod layout;
mod overlay;
mod scroll;
mod text;
mod tip;
mod ui;
mod vlist;

pub use clipboard::{system_clipboard, ArboardClipboard, Clipboard, CommandClipboard, MemoryClipboard};
pub use controls::{
    gap, key_cap, Avatar, Badge, Button, ButtonKind, Checkbox, IconView, Image, ImageSource, Pressable, ProgressBar, Toggle,
};
pub use core::{
    measure, place, route_to_children, translate, visit, Anchor, AsAny, Base, Constraints, Cursor, Event, EventCx,
    Id, Ime, Key, KeyEvent, LayerKind, LayoutCx, Mods, PaintCx, PointerButton, UiState, Widget, WidgetExt, UNBOUNDED,
};
pub use edit::{EditBuffer, TextArea, TextField, TextInput};
pub use file_chooser::{format_size, ChooserMode, FileChooser};
pub use harness::Harness;
pub use host::{run, App, FrameStats, RunError, Waker, Window, WindowOptions};
pub use icons::{Icon, IconCache};
pub use layout::{
    column, row, spacer, Axis, CrossAlign, Flex, Insets, MainAlign, Paint, Panel, Place, Separator, Slot, Split,
    Stack, Ticker,
};
pub use overlay::{notice, Dialog, DialogBuilder, Menu};
pub use scroll::{offset_for_thumb, thumb_geometry, ScrollArea, ScrollMetrics, Scrollbar};
pub use text::{grid_cell, Label, RichSpan, RichText, TrailingMeta, GRID_LINE_HEIGHT};
pub use ui::{ClickCounter, LayerId, Ui};
pub use vlist::{ListModel, RowAlign, VirtualList};

/// The drawing crate, for the types that appear in this one's interface
/// (`Theme`, `Rect`, `Canvas`, fonts...).
pub use caute_draw as draw;
