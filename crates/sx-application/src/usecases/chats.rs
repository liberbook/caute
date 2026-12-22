//! The chat list and the open conversation.

use sx_domain::{ChatRef, MessageId, NotificationMode, TagId};

use super::{active_profile, chat};
use crate::events::DomainEvent;
use crate::ports::{ChatOpening, ChatRepository, LocalFiles, Page};
use crate::state::Store;
use crate::Result;

/// Messages loaded at a time.
pub const PAGE: u32 = 50;

/// Loads the chats and tags of the active profile.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct LoadChatList<'a> {
    pub chats: &'a dyn ChatRepository,
    pub store: &'a Store,
}

impl LoadChatList<'_> {
    pub fn execute(&self) -> Result<()> {
        let profile = active_profile(self.store)?;
        let chats = self.chats.chats(profile)?;
        let tags = self.chats.tags(profile)?;
        self.store.dispatch(&DomainEvent::ChatList { chats, tags });
        Ok(())
    }
}

/// Marks read the messages a front end has actually shown, as the classic
/// app does: loading a page marks nothing.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct MarkShownRead<'a> {
    pub chats: &'a dyn ChatRepository,
    pub store: &'a Store,
}

impl MarkShownRead<'_> {
    /// `shown` are messages of the open conversation that were on screen.
    /// Those that are unread are marked read; the rest are left alone.
    pub fn execute(&self, target: ChatRef, shown: &[MessageId]) -> Result<()> {
        let (ids, newest_shown) = self.store.read(|state| {
            let Some(open) = state.open.as_ref().filter(|open| open.chat == target) else {
                return (Vec::new(), false);
            };
            let ids: Vec<MessageId> =
                open.messages.iter().filter(|m| m.is_unread() && shown.contains(&m.id)).map(|m| m.id).collect();
            let newest_shown = !open.detached && open.messages.last().is_some_and(|last| shown.contains(&last.id));
            (ids, newest_shown)
        });
        if !ids.is_empty() && target.is_conversation() {
            self.chats.mark_messages_read(target, &ids)?;
            self.store.dispatch(&DomainEvent::MessagesRead { chat: target, ids });
        }
        // At its newest message a chat is read: a chat marked unread by hand,
        // or counting messages that were deleted meanwhile, is cleared too.
        if newest_shown && chat(self.store, target).is_ok_and(|row| row.is_unread()) {
            MarkRead { chats: self.chats, store: self.store }.execute(target)?;
        }
        Ok(())
    }
}

/// Shows a conversation where the user left off: at its first unread
/// message when there is one, else at its newest messages.
///
/// Nothing is marked read here: the front end reports what it has shown
/// ([`MarkShownRead`]).
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct OpenChat<'a> {
    pub chats: &'a dyn ChatRepository,
    pub opening: &'a dyn ChatOpening,
    pub local: &'a dyn LocalFiles,
    pub store: &'a Store,
}

/// Removes the decrypted copies made for the files of the open chat (to
/// open them in another program) when another chat takes its place.
fn forget_copies_of_open(local: &dyn LocalFiles, store: &Store, next: ChatRef) {
    let files: Vec<sx_domain::FileId> = store.read(|state| {
        state
            .open
            .as_ref()
            .filter(|open| open.chat != next)
            .map(|open| open.messages.iter().filter_map(|m| m.file.as_ref()).filter(|f| f.encryption.is_some()).map(|f| f.id).collect())
            .unwrap_or_default()
    });
    if !files.is_empty() {
        local.forget_copies(&files);
    }
}

impl OpenChat<'_> {
    pub fn execute(&self, target: ChatRef) -> Result<()> {
        let row = chat(self.store, target)?;
        forget_copies_of_open(self.local, self.store, target);
        self.store.dispatch(&DomainEvent::ChatOpening(target));
        if !target.is_conversation() {
            // A contact request may come with a first message; nothing else
            // that is not a conversation has any.
            let messages = match target {
                ChatRef::Request(_) => self.chats.messages(target, Page::Latest { count: PAGE }).unwrap_or_default(),
                _ => Vec::new(),
            };
            self.store.dispatch(&DomainEvent::PageLoaded { chat: target, messages, reached_start: true });
            return Ok(());
        }
        let page = self.opening.opening(target, PAGE)?;
        self.store.dispatch(&DomainEvent::ChatOpened {
            chat: target,
            messages: page.messages,
            reached_start: page.reached_start,
            detached: page.newer > 0,
            first_unread: page.first_unread,
        });
        // A contact request has nothing to read; a chat marked unread by
        // hand is read once opened, as in the classic app.
        if row.stats.marked_unread {
            self.chats.mark_unread(target, false)?;
            let mut row = row;
            row.stats.marked_unread = false;
            self.store.dispatch(&DomainEvent::ChatChanged(row));
        }
        Ok(())
    }
}

/// Shows the newest messages of a conversation, whatever is unread. What
/// is shown is then reported read by the front end ([`MarkShownRead`]).
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct OpenLatest<'a> {
    pub chats: &'a dyn ChatRepository,
    pub store: &'a Store,
}

impl OpenLatest<'_> {
    pub fn execute(&self, target: ChatRef) -> Result<()> {
        chat(self.store, target)?;
        if !target.is_conversation() {
            return Ok(());
        }
        let first_unread = self.store.read(|state| state.open.as_ref().filter(|open| open.chat == target).and_then(|open| open.first_unread));
        let messages = self.chats.messages(target, Page::Latest { count: PAGE })?;
        let reached_start = (messages.len() as u32) < PAGE;
        self.store.dispatch(&DomainEvent::ChatOpening(target));
        self.store.dispatch(&DomainEvent::ChatOpened { chat: target, messages, reached_start, detached: false, first_unread });
        Ok(())
    }
}

/// Loads the page after the newest loaded message of the open conversation,
/// when newer messages exist that are not loaded.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct LoadNewer<'a> {
    pub chats: &'a dyn ChatRepository,
    pub store: &'a Store,
}

impl LoadNewer<'_> {
    pub fn execute(&self) -> Result<()> {
        let wanted = self.store.read(|state| {
            let open = state.open.as_ref()?;
            if !open.detached || open.loading {
                return None;
            }
            Some((open.chat, open.messages.last()?.id))
        });
        let Some((target, newest)) = wanted else {
            return Ok(());
        };
        self.store.dispatch(&DomainEvent::PageRequested(target));
        let messages = match self.chats.messages(target, Page::After { id: newest, count: PAGE }) {
            Ok(messages) => messages,
            Err(error) => {
                self.store.dispatch(&DomainEvent::NewerLoaded { chat: target, messages: Vec::new(), reached_end: false });
                return Err(error);
            }
        };
        let reached_end = (messages.len() as u32) < PAGE;
        self.store.dispatch(&DomainEvent::NewerLoaded { chat: target, messages, reached_end });
        Ok(())
    }
}

/// Loads the page before the oldest loaded message of the open conversation.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct LoadOlder<'a> {
    pub chats: &'a dyn ChatRepository,
    pub store: &'a Store,
}

impl LoadOlder<'_> {
    pub fn execute(&self) -> Result<()> {
        let wanted = self.store.read(|state| {
            let open = state.open.as_ref()?;
            if open.reached_start || open.loading {
                return None;
            }
            Some((open.chat, open.messages.first()?.id))
        });
        let Some((target, oldest)) = wanted else {
            return Ok(());
        };
        self.store.dispatch(&DomainEvent::PageRequested(target));
        let page = self.chats.messages(target, Page::Before { id: oldest, count: PAGE });
        let (messages, reached_start) = match page {
            Ok(messages) => {
                let reached_start = (messages.len() as u32) < PAGE;
                (messages, reached_start)
            }
            Err(error) => {
                self.store.dispatch(&DomainEvent::PageLoaded { chat: target, messages: Vec::new(), reached_start: false });
                return Err(error);
            }
        };
        self.store.dispatch(&DomainEvent::PageLoaded { chat: target, messages, reached_start });
        Ok(())
    }
}

/// Loads the messages around one message (a quoted or a found one) into the
/// open conversation, replacing what was loaded.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct JumpToMessage<'a> {
    pub chats: &'a dyn ChatRepository,
    pub store: &'a Store,
}

impl JumpToMessage<'_> {
    pub fn execute(&self, target: ChatRef, message: MessageId) -> Result<()> {
        if self.store.read(|state| state.message(target, message).is_some()) {
            return Ok(());
        }
        let messages = self.chats.messages(target, Page::Around { id: message, count: PAGE })?;
        let first_unread = self.store.read(|state| state.open.as_ref().filter(|open| open.chat == target).and_then(|open| open.first_unread));
        self.store.dispatch(&DomainEvent::ChatOpening(target));
        // Whether these reach the newest message is not known: loading
        // forward finds out.
        self.store.dispatch(&DomainEvent::ChatOpened { chat: target, messages, reached_start: false, detached: true, first_unread });
        Ok(())
    }
}

/// Marks a whole chat read.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct MarkRead<'a> {
    pub chats: &'a dyn ChatRepository,
    pub store: &'a Store,
}

impl MarkRead<'_> {
    pub fn execute(&self, target: ChatRef) -> Result<()> {
        if target.is_conversation() {
            self.chats.mark_read(target)?;
        }
        self.chats.mark_unread(target, false).ok();
        self.store.dispatch(&DomainEvent::ChatRead(target));
        Ok(())
    }
}

/// A setting of one chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatChange {
    Favorite(bool),
    Notifications(NotificationMode),
    MarkedUnread(bool),
    Tags(Vec<TagId>),
}

/// Changes a setting of a chat.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct ChangeChat<'a> {
    pub chats: &'a dyn ChatRepository,
    pub store: &'a Store,
}

impl ChangeChat<'_> {
    pub fn execute(&self, target: ChatRef, change: ChatChange) -> Result<()> {
        let mut row = chat(self.store, target)?;
        match &change {
            ChatChange::Favorite(favorite) => self.chats.set_favorite(target, *favorite)?,
            ChatChange::Notifications(mode) => self.chats.set_notifications(target, *mode)?,
            ChatChange::MarkedUnread(unread) => self.chats.mark_unread(target, *unread)?,
            ChatChange::Tags(tags) => self.chats.set_tags(target, tags)?,
        }
        match change {
            ChatChange::Favorite(favorite) => row.favorite = favorite,
            ChatChange::Notifications(mode) => row.notifications = mode,
            ChatChange::MarkedUnread(unread) => row.stats.marked_unread = unread,
            ChatChange::Tags(tags) => row.tags = tags,
        }
        self.store.dispatch(&DomainEvent::ChatChanged(row));
        Ok(())
    }
}

/// How to remove a chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Removal {
    /// Delete the messages, keep the chat.
    Clear,
    /// Delete the chat on this device only.
    Delete,
    /// Delete the chat and tell the other side.
    DeleteAndNotify,
}

/// Clears or deletes a chat.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct RemoveChat<'a> {
    pub chats: &'a dyn ChatRepository,
    pub store: &'a Store,
}

impl RemoveChat<'_> {
    pub fn execute(&self, target: ChatRef, removal: Removal) -> Result<()> {
        chat(self.store, target)?;
        match removal {
            Removal::Clear => {
                self.chats.clear(target)?;
                self.store.dispatch(&DomainEvent::ChatCleared(target));
            }
            Removal::Delete | Removal::DeleteAndNotify => {
                self.chats.delete(target, removal == Removal::DeleteAndNotify)?;
                self.store.dispatch(&DomainEvent::ChatRemoved { chat: target, replaced_by: None });
            }
        }
        Ok(())
    }
}
