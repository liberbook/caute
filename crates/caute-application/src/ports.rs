//! The interfaces the application needs from the outside world.
//!
//! They are deliberately narrow: a use case depends only on the one or two it
//! calls, and a test replaces them with a few lines. All calls block until
//! done; use cases are run on the [`crate::Worker`], never on the UI thread.

use std::path::{Path, PathBuf};
use std::time::Duration;

use caute_domain::{
    Chat, ChatRef, ContactId, DeleteMode, FileId, FileTransfer, FormattedText, GroupId, Member, MemberId, Message,
    MessageId, NotificationMode, PendingConnection, Profile, ProfileId, Reaction, Role, Tag, TagId, Timestamp,
};

use crate::events::Occurrence;
use crate::Result;

// ---------------------------------------------------------------- session

/// What happened when the database was opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenOutcome {
    Opened,
    /// The passphrase does not open this database.
    WrongPassphrase,
    /// The database is older than the core and must be upgraded first.
    /// Nothing was changed; open again with `allow_upgrade`.
    UpgradeNeeded { details: String },
    /// The database is newer than the core, or damaged.
    Failed(String),
}

/// The life cycle of the chat core.
pub trait Session: Send + Sync {
    /// Opens the database. Never upgrades it unless `allow_upgrade` is set.
    fn open(&self, passphrase: &str, allow_upgrade: bool) -> Result<OpenOutcome>;
    /// Applies the stored settings and starts sending and receiving.
    fn start(&self) -> Result<()>;
    /// Stops the network activity and closes the database.
    fn stop(&self) -> Result<()>;
    /// Version of the chat core, for the "about" screen.
    fn version(&self) -> Result<String>;
}

/// Events from the core, one at a time.
pub trait EventStream: Send + Sync {
    /// Waits up to `timeout` for the next event. Those of a profile that is
    /// not the active one (any more) are left out.
    fn next(&self, timeout: Duration) -> Result<Option<Occurrence>>;
}

// ---------------------------------------------------------------- profiles

/// The user's own profiles.
pub trait Profiles: Send + Sync {
    fn list(&self) -> Result<Vec<Profile>>;
    fn create(&self, display_name: &str, full_name: &str) -> Result<Profile>;
    /// Makes a profile the active one; `password` opens a hidden profile.
    fn switch(&self, profile: ProfileId, password: Option<&str>) -> Result<Profile>;
    fn rename(&self, profile: ProfileId, display_name: &str, full_name: &str) -> Result<Profile>;
    fn set_muted(&self, profile: ProfileId, muted: bool) -> Result<Profile>;
    /// Deletes a profile and its connections on the servers.
    /// [`ProfileControl::delete`] can also keep those.
    fn delete(&self, profile: ProfileId, password: Option<&str>) -> Result<()>;
}

// ---------------------------------------------------------------- chats

/// Which messages of a chat to load.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    /// The newest `count` messages.
    Latest { count: u32 },
    /// `count` messages older than `id`.
    Before { id: MessageId, count: u32 },
    /// `count` messages newer than `id`.
    After { id: MessageId, count: u32 },
    /// `count` messages around `id`, for jumping to a quoted or found message.
    Around { id: MessageId, count: u32 },
}

/// The history and delivery of one message.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MessageDetails {
    /// Every version of the text, newest first.
    pub versions: Vec<(Timestamp, String)>,
    /// Per-member delivery in a group: name and status text.
    pub deliveries: Vec<(String, String)>,
    /// Remaining facts as label and value (sent at, received at, disappears at, ...).
    pub facts: Vec<(String, String)>,
}

/// The chats of a profile and their messages, as a collection.
pub trait ChatRepository: Send + Sync {
    fn chats(&self, profile: ProfileId) -> Result<Vec<Chat>>;
    fn tags(&self, profile: ProfileId) -> Result<Vec<Tag>>;
    /// A page of messages, oldest first.
    fn messages(&self, chat: ChatRef, page: Page) -> Result<Vec<Message>>;
    /// Messages containing `text`, newest `count`, oldest first.
    fn search(&self, chat: ChatRef, text: &str, count: u32) -> Result<Vec<Message>>;
    fn details(&self, chat: ChatRef, message: MessageId) -> Result<MessageDetails>;
    fn mark_read(&self, chat: ChatRef) -> Result<()>;
    fn mark_messages_read(&self, chat: ChatRef, ids: &[MessageId]) -> Result<()>;
    fn mark_unread(&self, chat: ChatRef, unread: bool) -> Result<()>;
    fn set_favorite(&self, chat: ChatRef, favorite: bool) -> Result<()>;
    fn set_notifications(&self, chat: ChatRef, mode: NotificationMode) -> Result<()>;
    fn set_tags(&self, chat: ChatRef, tags: &[TagId]) -> Result<()>;
    fn create_tag(&self, emoji: Option<&str>, text: &str) -> Result<Vec<Tag>>;
    fn delete_tag(&self, tag: TagId) -> Result<()>;
    /// Removes every message, keeps the chat.
    fn clear(&self, chat: ChatRef) -> Result<()>;
    /// Removes the chat; `notify` tells the other side (contact or group).
    fn delete(&self, chat: ChatRef, notify: bool) -> Result<()>;
    /// Time in seconds after which messages are deleted locally; `None` = never.
    fn set_message_lifetime(&self, profile: ProfileId, chat: Option<ChatRef>, seconds: Option<u64>) -> Result<()>;
}

// ---------------------------------------------------------------- messages

/// What kind of attachment a file is sent as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AttachmentKind {
    File,
    /// Shown inline; a preview thumbnail is made from it.
    Image,
    Video,
    Voice,
}

/// A file to send with a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attachment {
    pub path: PathBuf,
    pub kind: AttachmentKind,
}

/// A message about to be sent.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Outgoing {
    pub text: String,
    pub attachment: Option<Attachment>,
    pub reply_to: Option<MessageId>,
    /// Seconds after which it disappears; `None` uses the chat's setting.
    pub disappears_after: Option<u32>,
    /// Group members mentioned in the text: the name used and the member.
    pub mentions: Vec<(String, MemberId)>,
}

/// Sending and changing messages.
pub trait Messaging: Send + Sync {
    /// Sends one message; returns it as stored (several items for some content).
    fn send(&self, chat: ChatRef, message: Outgoing) -> Result<Vec<Message>>;
    fn edit(&self, chat: ChatRef, message: MessageId, text: &str) -> Result<Message>;
    /// Deletes messages. Returns those that stay visible, now marked as
    /// deleted; the ones not returned are gone.
    fn delete(&self, chat: ChatRef, messages: &[MessageId], mode: DeleteMode) -> Result<Vec<Message>>;
    /// Removes members' messages for the whole group (moderator action).
    /// Returns the messages that stay visible, marked as moderated.
    fn moderate(&self, group: GroupId, messages: &[MessageId]) -> Result<Vec<Message>>;
    fn react(&self, chat: ChatRef, message: MessageId, reaction: &Reaction, add: bool) -> Result<Message>;
    fn forward(&self, from: ChatRef, messages: &[MessageId], to: ChatRef) -> Result<Vec<Message>>;
    /// Reports a message to the group's moderators.
    fn report(&self, group: GroupId, message: MessageId, reason: &str, text: &str) -> Result<()>;
}

/// Transfers of attached files.
pub trait FileTransfers: Send + Sync {
    /// Starts downloading an offered file.
    fn receive(&self, file: FileId) -> Result<()>;
    fn cancel(&self, file: FileId) -> Result<()>;
}

/// Files of the chat on this device.
pub trait LocalFiles: Send + Sync {
    /// A readable copy of the file: the stored file itself, or a decrypted
    /// temporary copy when files are stored encrypted.
    /// For handing the file to another program; for showing it in this
    /// program use [`LocalFiles::read`], which writes nothing.
    fn readable(&self, file: &FileTransfer) -> Result<PathBuf>;
    /// The file's bytes, decrypted in memory when files are stored encrypted.
    fn read(&self, file: &FileTransfer) -> Result<Vec<u8>>;
    /// Writes a picture that exists only in memory (pasted from the
    /// clipboard) to a private file in the program's temporary folder, to be
    /// sent as an attachment; returns its path.
    fn stage(&self, name: &str, bytes: &[u8]) -> Result<PathBuf>;
    /// Removes every decrypted copy [`LocalFiles::readable`] made; best
    /// effort. Staged pictures stay: they may be waiting to be sent.
    fn forget_copies(&self);
    /// Saves a copy of the file where the user asked.
    fn export(&self, file: &FileTransfer, destination: &Path) -> Result<()>;
    /// A small preview picture of an image file, as a data URI.
    fn thumbnail(&self, image: &Path) -> Result<String>;
}

/// Formatting of message text as the core understands it.
pub trait Markdown: Send + Sync {
    fn parse(&self, text: &str) -> FormattedText;
}

// ---------------------------------------------------------------- people

/// What using a link would do, found out before connecting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkPlan {
    /// A new contact, with the name when the link carries it.
    NewContact { name: Option<String> },
    /// A group to join.
    NewGroup { name: Option<String> },
    /// The user's own link.
    Own,
    /// Already connected, or connecting: the existing chat.
    Known(ChatRef),
    /// Not a usable link; the text says why.
    Invalid(String),
}

/// The user's long-term address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address {
    pub link: String,
    /// Requests through the address are accepted without asking.
    pub auto_accept: bool,
}

/// Making and answering connections: invitations, plans, connecting through
/// a link at once, contact requests and the address. Connecting in two steps
/// (a chat first, connected later) is [`PreparedConnections`].
pub trait Connections: Send + Sync {
    /// Creates a one-time invitation link.
    fn invite(&self, profile: ProfileId, incognito: bool) -> Result<PendingConnection>;
    /// What using a link would do, with its owner's profile when the link
    /// carries it (such a link can be prepared, see [`PreparedConnections`]).
    fn plan(&self, profile: ProfileId, link: &str) -> Result<PlannedLink>;
    /// Connects through a link; returns the chat that appears.
    fn connect(&self, profile: ProfileId, link: &str, incognito: bool) -> Result<Option<ChatRef>>;
    /// `request` is the id of a [`ChatRef::Request`].
    fn accept(&self, request: i64, incognito: bool) -> Result<()>;
    fn reject(&self, request: i64) -> Result<()>;
    fn address(&self, profile: ProfileId) -> Result<Option<Address>>;
    fn create_address(&self, profile: ProfileId) -> Result<Address>;
    fn delete_address(&self, profile: ProfileId) -> Result<()>;
    fn set_auto_accept(&self, profile: ProfileId, auto_accept: bool) -> Result<Address>;
}

/// Facts about a contact for the info screen.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ContactDetails {
    pub display_name: String,
    pub full_name: String,
    pub alias: String,
    pub verified: bool,
    /// Remaining facts as label and value (servers, connection state, ...).
    pub facts: Vec<(String, String)>,
}

pub trait Contacts: Send + Sync {
    fn details(&self, contact: ContactId) -> Result<ContactDetails>;
    fn set_alias(&self, contact: ContactId, alias: &str) -> Result<()>;
    /// The security code to compare with the contact's.
    fn security_code(&self, contact: ContactId) -> Result<String>;
    /// Marks the contact verified when `code` matches; `None` clears the mark.
    fn verify(&self, contact: ContactId, code: Option<&str>) -> Result<bool>;
}

/// A group as described by its owner.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GroupDetails {
    pub display_name: String,
    pub full_name: String,
    pub description: String,
    /// The message new members are shown.
    pub welcome: String,
    /// The link people can join through, when there is one.
    pub link: Option<String>,
}

pub trait Groups: Send + Sync {
    fn create(&self, profile: ProfileId, details: &GroupDetails, incognito: bool) -> Result<ChatRef>;
    fn details(&self, group: GroupId) -> Result<GroupDetails>;
    fn update(&self, group: GroupId, details: &GroupDetails) -> Result<()>;
    fn members(&self, group: GroupId) -> Result<Vec<Member>>;
    fn add_member(&self, group: GroupId, contact: ContactId, role: Role) -> Result<()>;
    fn remove_members(&self, group: GroupId, members: &[MemberId]) -> Result<()>;
    fn set_role(&self, group: GroupId, members: &[MemberId], role: Role) -> Result<()>;
    fn block_for_all(&self, group: GroupId, members: &[MemberId], blocked: bool) -> Result<()>;
    /// Accepts an invitation to a group.
    fn join(&self, group: GroupId) -> Result<()>;
    fn leave(&self, group: GroupId) -> Result<()>;
    fn create_link(&self, group: GroupId, role: Role) -> Result<String>;
    fn delete_link(&self, group: GroupId) -> Result<()>;
}

// ---------------------------------------------------------------- platform

/// The program's own settings, as text by key.
pub trait Preferences: Send + Sync {
    fn get(&self, key: &str) -> Option<String>;
    fn set(&self, key: &str, value: &str) -> Result<()>;
}

/// A database passphrase kept by the system, when the user allowed that.
pub trait PassphraseSource: Send + Sync {
    fn stored(&self) -> Option<String>;
    /// The stored passphrase is the random one the classic app gave the
    /// database by itself: the user was never told it.
    fn is_initial_random(&self) -> bool {
        false
    }
}

/// Makes sure only one program uses the data at a time.
pub trait InstanceGuard: Send + Sync {
    /// Takes the data for this process, or says who holds it.
    fn acquire(&self) -> Result<()>;
    fn release(&self);
}

/// Tells the user about something while they look elsewhere.
pub trait Notifier: Send + Sync {
    fn notify(&self, title: &str, text: &str);
}

/// Opens a file or a link in the program the system chooses.
pub trait Opener: Send + Sync {
    fn open(&self, target: &str) -> Result<()>;
}

pub trait Clipboard: Send + Sync {
    fn copy(&self, text: &str) -> Result<()>;
    fn paste(&self) -> Option<String>;
}

/// Audio and video calls: the extension point for a future implementation.
///
/// Today the composition root passes [`NoCalls`]: `available` is false, and
/// [`crate::App`] tells the user that a contact is calling and that calls are
/// not supported (the core itself adds the call to the chat as an item, and
/// a "missed call" once it ends). The call is not rejected: the classic app
/// does not reject either unless the user says so, and the caller then sees
/// it ring out.
///
/// A real implementation would implement this trait on top of a WebRTC
/// stack, return true from `available`, and on `incoming` show an answer
/// prompt; answering, rejecting and ending go to the core as
/// `/_call accept|reject|end @<contact>` (and `/_call offer|answer|extra` to
/// exchange the WebRTC session) through a port added next to this one, and
/// the call events (`callOffer`, `callAnswer`, `callEnded`, ...) would be
/// mapped by the gateway into new `DomainEvent` variants it handles.
pub trait CallHandler: Send + Sync {
    /// A contact is calling.
    fn incoming(&self, contact: ContactId, name: &str, video: bool);
    /// Whether calls can be made at all with this handler.
    fn available(&self) -> bool;
}

// ---------------------------------------------------------------- null objects

/// A notifier for when notifications are off.
#[derive(Debug, Default, Clone, Copy)]
pub struct SilentNotifier;

impl Notifier for SilentNotifier {
    fn notify(&self, _title: &str, _text: &str) {}
}

/// A call handler for a program without calls.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoCalls;

impl CallHandler for NoCalls {
    fn incoming(&self, _contact: ContactId, _name: &str, _video: bool) {}

    fn available(&self) -> bool {
        false
    }
}

// ---------------------------------------------------------------- ports by topic
//
// The rest of the ports, one topic per file. They are all
// re-exported here, so `caute_application::ports::X` finds every port.

mod console;
mod database;
mod folders;
mod linking;
mod members;
mod network;
mod paging;
mod preferences;
mod profile_control;
mod reports;
mod reset;
mod scripts;
mod server_address;
mod spelling;

pub use console::{Console, ConsoleEntry, ConsoleKind};
pub use database::{
    settings_keys, CoreControl, Database, OwnProfile, Privacy, PrivacyChange, PrivacySettings, ProfileEditor,
    StorageUsage,
};
pub use folders::{FolderEntry, Folders};
pub use linking::{LinkPreview, PlannedLink, PreparedConnections};
pub use members::{GroupLinkDetails, GroupLinks, GroupMembers, MemberDetails, ReactionDetails, Reactor, TagEditor};
pub use network::{
    ConditionsAcceptance, HostMode, KeepAliveSettings, NetworkControl, NetworkSettings, NetworkStatistics, Operator,
    PrivateRouting, RoutingFallback, ServerKind, ServerStatistics, Servers, SessionMode, UsageConditions, UserServer,
    WebPort,
};
pub use paging::{ChatOpening, OpeningPage};
pub use preferences::{ChatLifetime, ChatPreferences, MessageLifetimes};
pub use profile_control::ProfileControl;
pub use reports::Reports;
pub use reset::DataReset;
pub use scripts::{
    FolderState, NoScripts, RunningScript, ScriptDone, ScriptEnd, ScriptFile, ScriptFolder, ScriptLimits, ScriptListing, ScriptProblem, ScriptRunner,
};
pub use server_address::ServerAddress;
pub use spelling::{Dictionary, DictionarySource, InstalledDictionary, NoSpelling, PersonalWords, SystemLanguages};
