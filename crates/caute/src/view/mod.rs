//! Views: functions from view models to widgets. Nothing here decides
//! anything; `shell` says when a part is built again.
//!
//! * [`style`] - the interface styles (normal, minimal) behind one
//!   seam, each its own module tree.
//! * [`layers`], [`unlock`], [`picture`] - what every style shares: the
//!   layers over the window and the screens before the chats, restyled by
//!   the theme of the style's look.
//! * Here: what the shell and the styles share - the rows the lists draw
//!   from, decoded pictures.
//!
//! Must not call the application, decide what is allowed, or word anything.

pub mod formatted;
pub mod layers;
pub mod person_paint;
pub mod picture;
pub mod style;
pub mod unlock;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use caute_domain::MessageId;
use caute_presentation::chat_list::ChatRow;
use caute_presentation::conversation::Row;
use caute_presentation::KeyMode;
use caute_ui::{spacer, ImageSource, Slot, Widget, WidgetExt};

use crate::msg::{Msg, SCREEN};
use crate::widgets::PaneState;

/// Decoded-on-demand previews of the pictures in the open conversation.
pub type Pictures = Rc<RefCell<HashMap<MessageId, ImageSource>>>;

/// Any widget of this program.
pub type W = Box<dyn Widget<Msg>>;

/// A boxed widget where a builder wants one by value.
pub fn boxed(widget: W) -> Slot<Msg> {
    let mut slot = Slot::new(spacer::<Msg>());
    slot.set_boxed(widget);
    slot
}

/// What the lists of the main screen draw from. The shell writes the rows;
/// the lists' row builders read them when a row comes into view.
#[derive(Debug, Default)]
pub struct Shared {
    pub chats: Rc<RefCell<Vec<ChatRow>>>,
    pub rows: Rc<RefCell<Vec<Row>>>,
    pub pictures: Pictures,
    pub panes: Rc<PaneState>,
    pub avatars: Rc<Avatars>,
    /// The key mode: rows that mark the keys of their actions read it.
    pub keys: Rc<Cell<KeyMode>>,
}

/// The pictures of contacts and groups, decoded from their `data:` URIs
/// once and shared by every widget that shows them. Rows are built again
/// whenever they scroll into view; decoding there would repeat the work
/// each time.
#[derive(Debug, Default)]
pub struct Avatars {
    /// By URI; `None` for a URI that is no picture, so it is not tried again.
    decoded: RefCell<HashMap<String, Option<ImageSource>>>,
    decodes: Cell<usize>,
}

impl Avatars {
    /// The picture of `uri`, decoded on first use.
    pub fn get(&self, uri: Option<&str>) -> Option<ImageSource> {
        let uri = uri?;
        if let Some(found) = self.decoded.borrow().get(uri) {
            return found.clone();
        }
        let source = ImageSource::from_data_uri(uri).filter(|source| source.natural_size().is_some());
        self.decodes.set(self.decodes.get() + 1);
        self.decoded.borrow_mut().insert(uri.to_owned(), source.clone());
        source
    }

    /// Forgets the pictures not among `used`.
    pub fn keep_only(&self, used: &HashSet<&str>) {
        self.decoded.borrow_mut().retain(|uri, _| used.contains(uri.as_str()));
    }

    /// How many URIs were decoded so far.
    #[cfg(test)]
    pub fn decodes(&self) -> usize {
        self.decodes.get()
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.decoded.borrow().len()
    }
}

/// The root of every screen: a slot the shell puts the current screen in.
pub fn root() -> W {
    Slot::new(spacer::<Msg>()).with_id(SCREEN).boxed()
}
