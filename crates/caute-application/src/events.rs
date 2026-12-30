//! What happened, in domain terms: reported by the core through
//! [`crate::ports::EventStream`], or by a use case about what it did.
//! [`crate::state::AppState::apply`] is the only code that changes the state,
//! and it changes it only from these.

use caute_domain::{Chat, ChatRef, ContactId, FileId, Message, MessageId, Profile, ProfileId, Tag, TransferState};

use crate::state::Phase;

/// An event of the core, with the profile it is about; `None` when it
/// concerns the whole program (the network, a call, a notification for a
/// profile that is not active).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Occurrence {
    pub profile: Option<ProfileId>,
    pub event: DomainEvent,
}

/// Something that changed. The state is updated from these and from nothing else.
///
/// The variants after `ProfileMessages` come only from use cases.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DomainEvent {
    /// The profiles were loaded or changed.
    Profiles(Vec<Profile>),
    /// The whole chat list of the active profile was (re)loaded.
    ChatList { chats: Vec<Chat>, tags: Vec<Tag> },
    /// The user's chat lists (tags) were renamed or reordered.
    TagsChanged(Vec<Tag>),
    /// One chat appeared or changed (name, counters, settings, kind).
    ChatChanged(Chat),
    /// A chat is gone. `replaced_by` is set when a pending connection or a
    /// request became a contact.
    ChatRemoved { chat: ChatRef, replaced_by: Option<ChatRef> },
    /// New messages at the end of a chat (sent from here or received).
    MessagesAdded { chat: ChatRef, messages: Vec<Message> },
    /// A message changed: text, delivery, reactions, file state, deletion mark.
    MessageChanged { chat: ChatRef, message: Message },
    /// Messages were removed altogether.
    MessagesRemoved { chat: ChatRef, ids: Vec<MessageId> },
    /// A file transfer moved on; sent between `MessageChanged` events while
    /// bytes are flowing.
    FileProgress { chat: ChatRef, message: MessageId, file: FileId, state: TransferState },
    /// The whole chat was marked read, here or on a linked device.
    ChatRead(ChatRef),
    /// The unread counters of a chat changed without new messages.
    UnreadChanged { chat: ChatRef, unread: u32, marked_unread: bool },
    /// The messages of the open chat were loaded: a page to merge in.
    PageLoaded { chat: ChatRef, messages: Vec<Message>, reached_start: bool },
    /// Connection to the messaging servers: how many of them answer.
    Network { connected: u32, total: u32 },
    /// A contact is calling. Handled by [`crate::ports::CallHandler`].
    IncomingCall { contact: ContactId, name: String, video: bool },
    /// The core reported a problem that belongs to no single action.
    Problem(String),
    /// A conversation was opened: its first page replaces what was loaded.
    /// `detached` says that messages newer than these exist and are not
    /// loaded; `first_unread` is where the user left off.
    ChatOpened { chat: ChatRef, messages: Vec<Message>, reached_start: bool, detached: bool, first_unread: Option<MessageId> },
    /// The page after the newest loaded message of the open conversation.
    /// `reached_end`: the conversation is loaded up to its newest message.
    NewerLoaded { chat: ChatRef, messages: Vec<Message>, reached_end: bool },
    /// These messages were shown to the user and are no longer unread.
    MessagesRead { chat: ChatRef, ids: Vec<MessageId> },
    /// New messages for a profile that is not the active one. Nothing of
    /// them is shown: they only raise a notification that names the profile.
    /// Never sent for a hidden or muted profile.
    ProfileMessages { profile: Profile, chat: Chat, messages: Vec<Message> },
    /// The session moved to another phase (unlocking, running, stopped, ...).
    PhaseChanged(Phase),
    /// A line for the user: mostly an error of an action.
    Notice(String),
    /// A conversation is being opened; it is empty until its first page.
    ChatOpening(ChatRef),
    /// No conversation is open any more.
    ChatClosed,
    /// A page of the open conversation was asked for and is on its way.
    PageRequested(ChatRef),
    /// Every message of a chat was removed; the chat stays.
    ChatCleared(ChatRef),
    /// The database was closed (imported over or deleted): nothing is known
    /// until it is opened again.
    DataClosed,
}
