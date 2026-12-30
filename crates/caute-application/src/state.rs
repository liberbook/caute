//! The application state and the store views observe.
//!
//! The state is changed in one place only, [`AppState::apply`], from
//! [`DomainEvent`]s. Use cases report what they did as events too, so a
//! message sent from here and one received take the same path.

use std::sync::{Arc, Mutex, MutexGuard};

use caute_domain::{Chat, ChatRef, ChatStats, Delivery, Message, MessageId, Profile, Tag};

use crate::events::DomainEvent;

/// Where the session is in its life.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Phase {
    /// The database is closed; a passphrase may be needed.
    #[default]
    Locked,
    /// Opening the database and starting the chat.
    Unlocking,
    /// The passphrase was wrong; ask again.
    WrongPassphrase,
    /// The database must be upgraded before use; the user has to agree.
    UpgradeNeeded(String),
    /// Opened, but there is no profile yet.
    NoProfile,
    Running,
    Stopped,
    /// Cannot run; the text says why.
    Failed(String),
}

/// The conversation on screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenChat {
    pub chat: ChatRef,
    /// Loaded messages, oldest first.
    pub messages: Vec<Message>,
    /// Nothing older is left to load.
    pub reached_start: bool,
    /// A page was asked for and has not arrived yet.
    pub loading: bool,
    /// Messages newer than the loaded ones exist and are not loaded (the
    /// chat was opened at its first unread message, or the user jumped back
    /// in time). New messages after them are then not added to `messages`:
    /// they are reached by loading forward ([`crate::usecases::chats::LoadNewer`]).
    pub detached: bool,
    /// The first message that was unread when the chat was opened.
    pub first_unread: Option<MessageId>,
}

/// What a change touched, so each view redraws only when it must.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Changes {
    pub phase: bool,
    pub profiles: bool,
    pub chat_list: bool,
    pub conversation: bool,
    pub notice: bool,
    pub network: bool,
}

impl Changes {
    pub const NONE: Self =
        Self { phase: false, profiles: false, chat_list: false, conversation: false, notice: false, network: false };
    pub const PHASE: Self = Self { phase: true, ..Self::NONE };
    pub const PROFILES: Self = Self { profiles: true, ..Self::NONE };
    pub const CHAT_LIST: Self = Self { chat_list: true, ..Self::NONE };
    pub const CONVERSATION: Self = Self { conversation: true, ..Self::NONE };
    pub const NOTICE: Self = Self { notice: true, ..Self::NONE };
    pub const NETWORK: Self = Self { network: true, ..Self::NONE };

    pub fn any(self) -> bool {
        self != Self::NONE
    }

    #[must_use]
    pub fn and(self, other: Self) -> Self {
        Self {
            phase: self.phase || other.phase,
            profiles: self.profiles || other.profiles,
            chat_list: self.chat_list || other.chat_list,
            conversation: self.conversation || other.conversation,
            notice: self.notice || other.notice,
            network: self.network || other.network,
        }
    }
}

/// Everything the views show.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AppState {
    pub phase: Phase,
    pub profiles: Vec<Profile>,
    /// Chats of the active profile, newest activity first.
    pub chats: Vec<Chat>,
    pub tags: Vec<Tag>,
    pub open: Option<OpenChat>,
    /// Messaging servers answering, out of those in use.
    pub network: (u32, u32),
    /// The latest message for the user (an error, mostly); cleared by the view.
    pub notice: Option<String>,
}

impl AppState {
    pub fn active_profile(&self) -> Option<&Profile> {
        self.profiles.iter().find(|profile| profile.active)
    }

    pub fn chat(&self, chat: ChatRef) -> Option<&Chat> {
        self.chats.iter().find(|c| c.chat == chat)
    }

    /// A message of the open conversation.
    pub fn message(&self, chat: ChatRef, id: MessageId) -> Option<&Message> {
        self.open.as_ref().filter(|open| open.chat == chat)?.messages.iter().find(|m| m.id == id)
    }

    /// Unread messages over all chats that are not muted.
    pub fn unread_total(&self) -> u32 {
        self.chats.iter().filter(|chat| chat.notifies(false)).map(|chat| chat.stats.unread).sum()
    }

    /// Shows a conversation, empty until its first page arrives.
    pub fn open_chat(&mut self, chat: ChatRef) -> Changes {
        self.open = Some(OpenChat {
            chat,
            messages: Vec::new(),
            reached_start: false,
            loading: true,
            detached: false,
            first_unread: None,
        });
        Changes::CONVERSATION
    }

    pub fn close_chat(&mut self) -> Changes {
        self.open = None;
        Changes::CONVERSATION
    }

    pub fn set_phase(&mut self, phase: Phase) -> Changes {
        self.phase = phase;
        Changes::PHASE
    }

    pub fn set_notice(&mut self, text: impl Into<String>) -> Changes {
        self.notice = Some(text.into());
        Changes::NOTICE
    }

    /// Changes one chat row in place.
    pub fn update_chat(&mut self, chat: ChatRef, change: impl FnOnce(&mut Chat)) -> Changes {
        match self.chats.iter_mut().find(|c| c.chat == chat) {
            Some(row) => {
                change(row);
                Changes::CHAT_LIST
            }
            None => Changes::NONE,
        }
    }

    /// The only way events change the state.
    pub fn apply(&mut self, event: &DomainEvent) -> Changes {
        match event {
            DomainEvent::Profiles(profiles) => {
                self.profiles.clone_from(profiles);
                Changes::PROFILES
            }
            DomainEvent::ChatList { chats, tags } => {
                self.chats.clone_from(chats);
                self.chats.sort_by(Chat::list_order);
                self.tags.clone_from(tags);
                let gone = self.open.as_ref().is_some_and(|open| self.chat(open.chat).is_none());
                if gone {
                    self.open = None;
                }
                Changes::CHAT_LIST.and(if gone { Changes::CONVERSATION } else { Changes::NONE })
            }
            DomainEvent::TagsChanged(tags) => {
                self.tags.clone_from(tags);
                // A tag that is gone is gone from every chat.
                for row in &mut self.chats {
                    row.tags.retain(|tag| tags.iter().any(|known| known.id == *tag));
                }
                Changes::CHAT_LIST
            }
            DomainEvent::ChatChanged(chat) => {
                match self.chats.iter_mut().find(|c| c.chat == chat.chat) {
                    Some(row) => *row = chat.clone(),
                    None => self.chats.push(chat.clone()),
                }
                self.chats.sort_by(Chat::list_order);
                Changes::CHAT_LIST.and(self.if_open(chat.chat))
            }
            DomainEvent::ChatRemoved { chat, .. } => {
                self.chats.retain(|c| c.chat != *chat);
                let was_open = self.if_open(*chat);
                if was_open.any() {
                    self.open = None;
                }
                Changes::CHAT_LIST.and(was_open)
            }
            DomainEvent::MessagesAdded { chat, messages } => self.add_messages(*chat, messages),
            DomainEvent::MessageChanged { chat, message } => {
                let mut changes = Changes::NONE;
                if let Some(row) = self.chats.iter_mut().find(|c| c.chat == *chat) {
                    if row.last.as_ref().is_some_and(|last| last.id == message.id) {
                        row.last = Some(message.clone());
                        changes = Changes::CHAT_LIST;
                    }
                }
                if let Some(slot) = self.open_message_mut(*chat, message.id) {
                    *slot = message.clone();
                    changes = changes.and(Changes::CONVERSATION);
                }
                changes
            }
            DomainEvent::MessagesRemoved { chat, ids } => {
                let mut changes = Changes::NONE;
                if let Some(open) = self.open.as_mut().filter(|open| open.chat == *chat) {
                    open.messages.retain(|m| !ids.contains(&m.id));
                    changes = Changes::CONVERSATION;
                }
                let newest = self.open.as_ref().filter(|open| open.chat == *chat).and_then(|open| open.messages.last().cloned());
                if let Some(row) = self.chats.iter_mut().find(|c| c.chat == *chat) {
                    if row.last.as_ref().is_some_and(|last| ids.contains(&last.id)) {
                        row.last = newest;
                        changes = changes.and(Changes::CHAT_LIST);
                    }
                }
                changes
            }
            DomainEvent::FileProgress { chat, message, file, state } => {
                let mut changes = Changes::NONE;
                if let Some(slot) = self.open_message_mut(*chat, *message) {
                    if let Some(transfer) = slot.file.as_mut().filter(|f| f.id == *file) {
                        transfer.state = state.clone();
                        changes = Changes::CONVERSATION;
                    }
                }
                changes
            }
            DomainEvent::ChatRead(chat) => {
                let mut changes = self.update_chat(*chat, |row| {
                    row.stats.unread = 0;
                    row.stats.unread_mentions = 0;
                    row.stats.marked_unread = false;
                });
                if let Some(open) = self.open.as_mut().filter(|open| open.chat == *chat) {
                    for message in open.messages.iter_mut().filter(|m| m.is_unread()) {
                        message.delivery = Delivery::Read;
                    }
                    changes = changes.and(Changes::CONVERSATION);
                }
                changes
            }
            DomainEvent::UnreadChanged { chat, unread, marked_unread } => self.update_chat(*chat, |row| {
                row.stats.unread = *unread;
                row.stats.marked_unread = *marked_unread;
            }),
            DomainEvent::PageLoaded { chat, messages, reached_start } => {
                let Some(open) = self.open.as_mut().filter(|open| open.chat == *chat) else {
                    return Changes::NONE;
                };
                merge(&mut open.messages, messages);
                open.reached_start |= *reached_start;
                open.loading = false;
                Changes::CONVERSATION
            }
            DomainEvent::Network { connected, total } => {
                self.network = (*connected, *total);
                Changes::NETWORK
            }
            DomainEvent::ChatOpened { chat, messages, reached_start, detached, first_unread } => {
                let Some(open) = self.open.as_mut().filter(|open| open.chat == *chat) else {
                    return Changes::NONE;
                };
                open.messages.clear();
                merge(&mut open.messages, messages);
                open.reached_start = *reached_start;
                open.detached = *detached;
                open.first_unread = *first_unread;
                open.loading = false;
                Changes::CONVERSATION
            }
            DomainEvent::NewerLoaded { chat, messages, reached_end } => {
                let Some(open) = self.open.as_mut().filter(|open| open.chat == *chat) else {
                    return Changes::NONE;
                };
                merge(&mut open.messages, messages);
                open.detached = !*reached_end;
                open.loading = false;
                Changes::CONVERSATION
            }
            DomainEvent::MessagesRead { chat, ids } => {
                let mut read = 0;
                let mut mentions = 0;
                let mut changes = Changes::NONE;
                if let Some(open) = self.open.as_mut().filter(|open| open.chat == *chat) {
                    for message in open.messages.iter_mut().filter(|m| m.is_unread() && ids.contains(&m.id)) {
                        message.delivery = Delivery::Read;
                        read += 1;
                        mentions += u32::from(message.mentions_me);
                    }
                    if read > 0 {
                        changes = Changes::CONVERSATION;
                    }
                }
                // Messages that are not loaded were read all the same.
                let read = read.max(ids.len() as u32);
                changes.and(self.update_chat(*chat, |row| {
                    row.stats.unread = row.stats.unread.saturating_sub(read);
                    row.stats.unread_mentions = row.stats.unread_mentions.saturating_sub(mentions).min(row.stats.unread);
                    if let Some(last) = row.last.as_mut().filter(|last| last.is_unread() && ids.contains(&last.id)) {
                        last.delivery = Delivery::Read;
                    }
                }))
            }
            DomainEvent::IncomingCall { .. } | DomainEvent::ProfileMessages { .. } => Changes::NONE,
            DomainEvent::PhaseChanged(phase) => self.set_phase(phase.clone()),
            DomainEvent::Notice(text) => self.set_notice(text.clone()),
            DomainEvent::ChatOpening(chat) => self.open_chat(*chat),
            DomainEvent::ChatClosed => self.close_chat(),
            DomainEvent::PageRequested(chat) => match self.open.as_mut().filter(|open| open.chat == *chat) {
                Some(open) => {
                    open.loading = true;
                    Changes::CONVERSATION
                }
                None => Changes::NONE,
            },
            DomainEvent::ChatCleared(chat) => {
                let cleared = self.update_chat(*chat, |row| {
                    row.last = None;
                    row.stats = ChatStats::default();
                });
                match self.open.as_mut().filter(|open| open.chat == *chat) {
                    Some(open) => {
                        open.messages.clear();
                        open.reached_start = true;
                        open.detached = false;
                        open.first_unread = None;
                        cleared.and(Changes::CONVERSATION)
                    }
                    None => cleared,
                }
            }
            DomainEvent::DataClosed => {
                *self = AppState { phase: Phase::Locked, ..AppState::default() };
                Changes { phase: true, profiles: true, chat_list: true, conversation: true, notice: true, network: true }
            }
            DomainEvent::Problem(text) => self.set_notice(text.clone()),
        }
    }

    fn add_messages(&mut self, chat: ChatRef, messages: &[Message]) -> Changes {
        let Some(newest) = messages.last() else {
            return Changes::NONE;
        };
        let is_open = self.if_open(chat).any();
        let mut changes = Changes::NONE;
        if let Some(row) = self.chats.iter_mut().find(|c| c.chat == chat) {
            if row.last.as_ref().is_none_or(|last| last.order_key() <= newest.order_key()) {
                row.last = Some(newest.clone());
            }
            if newest.sent_at > row.updated_at {
                row.updated_at = newest.sent_at.clone();
            }
            let unread = messages.iter().filter(|m| m.is_unread()).count() as u32;
            row.stats.unread += unread;
            row.stats.unread_mentions += messages.iter().filter(|m| m.is_unread() && m.mentions_me).count() as u32;
            self.chats.sort_by(Chat::list_order);
            changes = Changes::CHAT_LIST;
        }
        if is_open {
            if let Some(open) = self.open.as_mut() {
                // The loaded messages are one piece of the chat, and loading
                // goes on from its first and last one. A message outside that
                // piece would leave a gap; it is found by loading further.
                let inside = |m: &&Message| {
                    let after_first = open.messages.first().is_none_or(|first| first.order_key() <= m.order_key());
                    let before_last = open.messages.last().is_some_and(|last| m.order_key() <= last.order_key());
                    (open.reached_start || after_first) && (!open.detached || before_last)
                };
                let shown: Vec<&Message> = messages.iter().filter(inside).collect();
                if !shown.is_empty() {
                    merge(&mut open.messages, shown);
                    changes = changes.and(Changes::CONVERSATION);
                }
            }
        }
        changes
    }

    fn if_open(&self, chat: ChatRef) -> Changes {
        if self.open.as_ref().is_some_and(|open| open.chat == chat) {
            Changes::CONVERSATION
        } else {
            Changes::NONE
        }
    }

    fn open_message_mut(&mut self, chat: ChatRef, id: MessageId) -> Option<&mut Message> {
        self.open.as_mut().filter(|open| open.chat == chat)?.messages.iter_mut().find(|m| m.id == id)
    }
}

/// Merges messages into a list kept in the order the chat core shows them:
/// by [`Message::order_key`] (the core's ordering time, then the id). A message already in the list is replaced in place,
/// wherever it is, because an edit never changes its position.
fn merge<'a>(into: &mut Vec<Message>, messages: impl IntoIterator<Item = &'a Message>) {
    for message in messages {
        if let Some(index) = into.iter().rposition(|m| m.id == message.id) {
            into[index] = message.clone();
        } else {
            let key = message.order_key();
            let index = into.partition_point(|m| m.order_key() <= key);
            into.insert(index, message.clone());
        }
    }
}

type Observer = Box<dyn Fn(Changes) + Send + Sync>;

/// The state behind a lock, with observers told after every change.
#[derive(Default)]
pub struct Store {
    state: Mutex<AppState>,
    observers: Mutex<Vec<Observer>>,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Store").finish_non_exhaustive()
    }
}

impl Store {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Reads the state. Keep the closure short: it holds the lock.
    pub fn read<R>(&self, read: impl FnOnce(&AppState) -> R) -> R {
        read(&self.lock())
    }

    /// A copy of the state, for drawing without holding the lock.
    pub fn snapshot(&self) -> AppState {
        self.lock().clone()
    }

    /// Applies an event and tells the observers what changed.
    pub fn dispatch(&self, event: &DomainEvent) {
        let changes = self.lock().apply(event);
        self.announce(changes);
    }

    /// Takes the notice out of the state for showing. The notice is a
    /// mailbox, not state anyone else reads, so taking it tells no observer.
    pub fn take_notice(&self) -> Option<String> {
        self.lock().notice.take()
    }

    pub fn subscribe(&self, observer: impl Fn(Changes) + Send + Sync + 'static) {
        self.observers.lock().unwrap_or_else(|p| p.into_inner()).push(Box::new(observer));
    }

    fn announce(&self, changes: Changes) {
        if changes.any() {
            for observer in self.observers.lock().unwrap_or_else(|p| p.into_inner()).iter() {
                observer(changes);
            }
        }
    }

    fn lock(&self) -> MutexGuard<'_, AppState> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }
}
