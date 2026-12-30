//! The database, the chat core's life cycle, privacy switches and the
//! user's own profile.

use std::path::Path;

use caute_domain::ProfileId;

use super::Address;
use crate::Result;

/// The files folder of the chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StorageUsage {
    pub files: u64,
    pub bytes: u64,
}

/// The chat database as a thing on disk.
///
/// Changing the passphrase, exporting and importing need the chat stopped
/// ([`CoreControl::stop_chat`]); the use cases in
/// [`crate::usecases::database`] take care of the order.
pub trait Database: Send + Sync {
    /// Whether a database exists in the data folder. False before the first
    /// run, when the user can still choose a passphrase for it.
    fn exists(&self) -> bool;
    /// Re-encrypts the database. An empty `new` removes the encryption, an
    /// empty `current` is an unencrypted database.
    fn change_passphrase(&self, current: &str, new: &str) -> Result<()>;
    /// Writes everything (databases, files) into a zip archive. Returns
    /// what could not be included, as texts.
    fn export(&self, archive: &Path) -> Result<Vec<String>>;
    /// Replaces everything with the content of an archive. Returns what
    /// could not be restored. The database must be reopened afterwards.
    fn import(&self, archive: &Path) -> Result<Vec<String>>;
    fn files_usage(&self) -> Result<StorageUsage>;
    /// Deletes every received and sent file; messages stay. Returns what was freed.
    fn delete_files(&self) -> Result<StorageUsage>;
}

/// Finer control of the core than [`super::Session`] gives:
/// `Session::start` starts the chat again after [`CoreControl::stop_chat`],
/// `Session::open` opens the database again after [`CoreControl::close`].
pub trait CoreControl: Send + Sync {
    /// Stops sending and receiving. The database stays open.
    fn stop_chat(&self) -> Result<()>;
    /// Closes the database (stopping the chat first when it runs).
    fn close(&self) -> Result<()>;
    fn is_running(&self) -> Result<bool>;
}

/// Privacy switches of a profile and of this device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrivacySettings {
    /// Tell contacts that their messages arrived.
    pub receipts_contacts: bool,
    /// The same in small groups.
    pub receipts_groups: bool,
    /// Accept direct-chat invitations of group members without asking.
    pub auto_accept_member_contacts: bool,
    /// Store files encrypted on this device.
    pub encrypt_local_files: bool,
    /// Download small pictures and voice messages without asking.
    pub auto_receive_media: bool,
}

/// One privacy switch to flip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrivacyChange {
    /// `clear_overrides` also resets the contacts set differently by hand.
    ReceiptsContacts { on: bool, clear_overrides: bool },
    ReceiptsGroups { on: bool, clear_overrides: bool },
    AutoAcceptMemberContacts(bool),
    EncryptLocalFiles(bool),
    AutoReceiveMedia(bool),
}

pub trait Privacy: Send + Sync {
    fn settings(&self, profile: ProfileId) -> Result<PrivacySettings>;
    fn change(&self, profile: ProfileId, change: PrivacyChange) -> Result<()>;
}

/// Keys under which this program keeps, in its own preferences
/// ([`super::Preferences`]), the settings the classic app keeps in its
/// `settings.properties` (which this program never writes). At start a value
/// saved here wins over the classic app's; without one the classic app's
/// is used, and without that the classic default.
pub mod settings_keys {
    pub const ENCRYPT_LOCAL_FILES: &str = "privacy.encryptLocalFiles";
    pub const AUTO_RECEIVE_MEDIA: &str = "privacy.acceptImages";
    /// Prefix of the network settings; the rest of the key is the classic
    /// app's key name (`network.NetworkUseSocksProxy`, ...).
    pub const NETWORK_PREFIX: &str = "network.";
    /// Keep raw commands and events for the developer console.
    pub const RECORD_CONSOLE: &str = "developer.recordConsole";
    /// What notifications show ([`crate::notifications::NotificationPreview::key`]).
    pub const NOTIFICATION_PREVIEW: &str = "privacy.notificationPreviewMode";
    /// Read only, never saved here: `true` when the classic app's "chat
    /// stopped" is set for the data in use. The chat is then opened but not
    /// started (the classic app asks before starting it).
    pub const CLASSIC_CHAT_STOPPED: &str = "classic.chatStopped";
}

/// The user's own profile as others see it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OwnProfile {
    pub display_name: String,
    pub full_name: String,
    /// A short description ("bio").
    pub bio: String,
    /// The picture, as a data URI ([`ProfileEditor::avatar`] makes one).
    pub image: Option<String>,
    /// The address is part of the profile, so contacts can pass it on.
    pub address_in_profile: bool,
}

pub trait ProfileEditor: Send + Sync {
    fn own(&self, profile: ProfileId) -> Result<OwnProfile>;
    /// Changes names, description and picture and tells the contacts.
    /// (`address_in_profile` is changed with [`ProfileEditor::share_address`].)
    fn update(&self, profile: ProfileId, changed: &OwnProfile) -> Result<OwnProfile>;
    /// Puts the user's address into the profile, or takes it out.
    fn share_address(&self, profile: ProfileId, share: bool) -> Result<OwnProfile>;
    /// Gives an address made by an older version a short link.
    fn add_address_short_link(&self, profile: ProfileId) -> Result<Address>;
    /// A picture file as a profile picture: the middle square, small
    /// enough to travel in the profile, as a data URI.
    fn avatar(&self, picture: &Path) -> Result<String>;
}
