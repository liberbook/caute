//! Feature preferences of contacts and groups, and message lifetimes.

use caute_domain::{ChatRef, ContactId, ContactPreferences, ContactPreferencesUpdate, GroupId, GroupPreferences, ProfileId};

use crate::Result;

/// What a chat allows (disappearing messages and their timer, deleting for
/// everyone, reactions, voice, files, calls, direct messages, history).
pub trait ChatPreferences: Send + Sync {
    fn contact(&self, contact: ContactId) -> Result<ContactPreferences>;
    /// Changes the user's side for one contact and returns the result.
    fn set_contact(&self, contact: ContactId, update: &ContactPreferencesUpdate) -> Result<ContactPreferences>;
    fn group(&self, group: GroupId) -> Result<GroupPreferences>;
    /// Sets the listed features and the timer; features not listed stay as they are.
    fn set_group(&self, group: GroupId, preferences: &GroupPreferences) -> Result<GroupPreferences>;
}

/// How long the messages of one chat are kept on this device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChatLifetime {
    /// As the profile's setting says.
    FollowProfile,
    /// Kept for ever, whatever the profile says.
    Never,
    /// Deleted after this many seconds.
    After(u64),
}

/// Reading message lifetimes, and setting one chat's with all three choices.
/// ([`crate::ports::ChatRepository::set_message_lifetime`] sets the profile's,
/// and cannot say "follow the profile" for a chat.)
pub trait MessageLifetimes: Send + Sync {
    /// The profile's lifetime in seconds; `None` keeps messages for ever.
    fn profile(&self, profile: ProfileId) -> Result<Option<u64>>;
    fn chat(&self, chat: ChatRef) -> Result<ChatLifetime>;
    fn set_chat(&self, profile: ProfileId, chat: ChatRef, lifetime: ChatLifetime) -> Result<()>;
}
