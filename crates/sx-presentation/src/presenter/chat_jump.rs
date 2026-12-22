//! Walking the chat list from the open chat (`gt` / `gT`, Alt+↓ / Alt+↑).
//!
//! Walking only shows each chat: a contact request on the way opens like a
//! conversation (its message, and Enter answers it) instead of asking for
//! an answer at once, so passing it by takes no extra key.

use sx_domain::{ChatKind, ChatRef};

use super::Presenter;
use crate::intent::Focus;

impl Presenter {
    /// Opens the chat `delta` rows away from the open one in the list.
    pub(crate) fn go_beside(&mut self, delta: isize) {
        if let Some(chat) = self.list.beside_open(&self.state, delta) {
            self.list.select(chat);
            self.walk_onto(chat);
        }
    }

    /// Shows a chat met while walking the list.
    fn walk_onto(&mut self, chat: ChatRef) {
        let request = self.state.chat(chat).is_some_and(|row| matches!(row.kind, ChatKind::Request));
        if !request {
            return self.open(chat);
        }
        if self.open_ref() != Some(chat) {
            self.app.run(move |app| app.open_chat().execute(chat));
        }
        // No text to write to a request: its messages take the keys.
        self.focus = Focus::Conversation;
    }
}
