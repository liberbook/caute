//! What a chat allows, and how long its messages are kept.

use caute_domain::{ChatKind, ChatRef, ContactId, ContactPreferences, ContactPreferencesUpdate, GroupId, GroupPreferences};

use super::{active_profile, chat};
use crate::ports::{ChatLifetime, ChatPreferences, ChatRepository, MessageLifetimes};
use crate::state::Store;
use crate::{AppError, Result};

/// Changes the user's preferences for one contact, the disappearing-messages
/// timer among them.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct SetContactPreferences<'a> {
    pub preferences: &'a dyn ChatPreferences,
    pub store: &'a Store,
}

impl SetContactPreferences<'_> {
    pub fn execute(&self, contact: ContactId, update: &ContactPreferencesUpdate) -> Result<ContactPreferences> {
        chat(self.store, ChatRef::Direct(contact))?;
        if let Some(problem) = update.problem() {
            return Err(AppError::NotAllowed(problem));
        }
        self.preferences.set_contact(contact, update)
    }
}

/// Changes what a group allows. Only its owners may.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct SetGroupPreferences<'a> {
    pub preferences: &'a dyn ChatPreferences,
    pub store: &'a Store,
}

impl SetGroupPreferences<'_> {
    pub fn execute(&self, group: GroupId, preferences: &GroupPreferences) -> Result<GroupPreferences> {
        let ChatKind::Group { my_role, member, .. } = chat(self.store, ChatRef::Group(group))?.kind else {
            return Err(AppError::NotFound("The group".into()));
        };
        if !member || !my_role.can_edit_group() {
            return Err(AppError::NotAllowed("Only the owners of a group can change its preferences.".into()));
        }
        if let Some(problem) = preferences.problem() {
            return Err(AppError::NotAllowed(problem));
        }
        self.preferences.set_group(group, preferences)
    }
}

/// Sets how long the messages of one chat are kept on this device.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct SetChatLifetime<'a> {
    pub lifetimes: &'a dyn MessageLifetimes,
    pub store: &'a Store,
}

impl SetChatLifetime<'_> {
    pub fn execute(&self, target: ChatRef, lifetime: ChatLifetime) -> Result<()> {
        chat(self.store, target)?;
        if !matches!(target, ChatRef::Direct(_) | ChatRef::Group(_)) {
            return Err(AppError::NotAllowed("Only chats with contacts and groups have their own message lifetime.".into()));
        }
        if lifetime == ChatLifetime::After(0) {
            return Err(AppError::NotAllowed("A message lifetime needs a time.".into()));
        }
        self.lifetimes.set_chat(active_profile(self.store)?, target, lifetime)
    }
}

/// Sets how long the messages of every chat of the active profile are kept
/// on this device, except in chats with their own setting.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct SetProfileLifetime<'a> {
    pub chats: &'a dyn ChatRepository,
    pub store: &'a Store,
}

impl SetProfileLifetime<'_> {
    /// `None` keeps messages for ever.
    pub fn execute(&self, seconds: Option<u64>) -> Result<()> {
        if seconds == Some(0) {
            return Err(AppError::NotAllowed("A message lifetime needs a time.".into()));
        }
        self.chats.set_message_lifetime(active_profile(self.store)?, None, seconds)
    }
}
