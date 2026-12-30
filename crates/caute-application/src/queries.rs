//! The read-only side of the application boundary.
//!
//! Views need facts that are not application state: a contact's details, the
//! network settings, who reacted. [`Queries`] answers them and offers no way to
//! change anything: every method only reads. Everything that changes the core
//! or the state is a use case in [`crate::usecases`].
//!
//! Like use cases, queries block; call them from inside [`crate::App::run`].

use std::path::Path;

use caute_domain::{ChatRef, ContactId, ContactPreferences, GroupId, GroupPreferences, Member, MemberId, MessageId, Profile, Reaction};

use crate::ports::{
    Address, ChatLifetime, ConsoleEntry, ContactDetails, GroupDetails, GroupLinkDetails, MemberDetails, MessageDetails,
    NetworkSettings, NetworkStatistics, Operator, OwnProfile, PrivacySettings, Reactor, StorageUsage, UsageConditions,
    UserServer,
};
use crate::state::Store;
use crate::usecases::active_profile;
use crate::{Ports, Result};

/// Read-only questions to the core and the platform.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct Queries<'a> {
    pub(crate) ports: &'a Ports,
    pub(crate) store: &'a Store,
}

impl Queries<'_> {
    // ---- people

    pub fn contact_details(&self, contact: ContactId) -> Result<ContactDetails> {
        self.ports.contacts.details(contact)
    }

    /// The security code to compare with the contact's; empty before the
    /// contact is connected.
    pub fn contact_code(&self, contact: ContactId) -> String {
        self.ports.contacts.security_code(contact).unwrap_or_default()
    }

    /// The active profile's address, if it has one.
    pub fn address(&self) -> Result<Option<Address>> {
        self.ports.connections.address(active_profile(self.store)?)
    }

    pub fn profiles(&self) -> Result<Vec<Profile>> {
        self.ports.profiles.list()
    }

    // ---- groups

    pub fn group_details(&self, group: GroupId) -> Result<GroupDetails> {
        self.ports.groups.details(group)
    }

    pub fn group_members(&self, group: GroupId) -> Result<Vec<Member>> {
        self.ports.groups.members(group)
    }

    pub fn member_details(&self, group: GroupId, member: MemberId) -> Result<MemberDetails> {
        self.ports.members.info(group, member)
    }

    /// Empty before the member is connected.
    pub fn member_code(&self, group: GroupId, member: MemberId) -> String {
        self.ports.members.security_code(group, member).unwrap_or_default()
    }

    pub fn group_link(&self, group: GroupId) -> Result<Option<GroupLinkDetails>> {
        self.ports.group_links.link(group)
    }

    pub fn reactors(&self, group: GroupId, message: MessageId, reaction: &Reaction) -> Result<Vec<Reactor>> {
        self.ports.reactions.reactors(group, message, reaction)
    }

    // ---- chats and messages

    pub fn contact_preferences(&self, contact: ContactId) -> Result<ContactPreferences> {
        self.ports.chat_preferences.contact(contact)
    }

    pub fn group_preferences(&self, group: GroupId) -> Result<GroupPreferences> {
        self.ports.chat_preferences.group(group)
    }

    pub fn chat_lifetime(&self, chat: ChatRef) -> Result<ChatLifetime> {
        self.ports.lifetimes.chat(chat)
    }

    pub fn message_details(&self, chat: ChatRef, message: MessageId) -> Result<MessageDetails> {
        self.ports.chats.details(chat, message)
    }

    /// Messages of a chat containing `text`, newest `count`, oldest first.
    pub fn search(&self, chat: ChatRef, text: &str, count: u32) -> Result<Vec<caute_domain::Message>> {
        self.ports.chats.search(chat, text, count)
    }

    // ---- settings

    pub fn core_version(&self) -> Result<String> {
        self.ports.session.version()
    }

    pub fn network_settings(&self) -> Result<NetworkSettings> {
        self.ports.network.settings()
    }

    pub fn network_statistics(&self) -> Result<NetworkStatistics> {
        self.ports.network.statistics(active_profile(self.store)?)
    }

    pub fn operators(&self) -> Result<Vec<Operator>> {
        self.ports.servers.operators()
    }

    pub fn servers(&self) -> Result<Vec<UserServer>> {
        self.ports.servers.servers(active_profile(self.store)?)
    }

    pub fn conditions(&self) -> Result<UsageConditions> {
        self.ports.servers.conditions()
    }

    pub fn privacy_settings(&self) -> Result<PrivacySettings> {
        self.ports.privacy.settings(active_profile(self.store)?)
    }

    pub fn own_profile(&self) -> Result<OwnProfile> {
        self.ports.own_profile.own(active_profile(self.store)?)
    }

    /// A picture file made into a profile picture (a data URI); nothing is saved.
    pub fn avatar(&self, picture: &Path) -> Result<String> {
        self.ports.own_profile.avatar(picture)
    }

    pub fn files_usage(&self) -> Result<StorageUsage> {
        self.ports.database.files_usage()
    }

    /// How long the active profile keeps messages; `None` = for ever.
    pub fn profile_lifetime(&self) -> Result<Option<u64>> {
        self.ports.lifetimes.profile(active_profile(self.store)?)
    }

    pub fn console_recording(&self) -> bool {
        self.ports.console.is_recording()
    }

    pub fn console_log(&self) -> Vec<ConsoleEntry> {
        self.ports.console.log(0)
    }

    /// One of the program's own settings; empty counts as unset.
    pub fn preference(&self, key: &str) -> Option<String> {
        self.ports.preferences.get(key).filter(|value| !value.is_empty())
    }

    // ---- files

    /// The bytes of a stored file, decrypted in memory when files are kept
    /// encrypted. Nothing is written to disk.
    pub fn file_bytes(&self, file: &caute_domain::FileTransfer) -> Result<Vec<u8>> {
        self.ports.local_files.read(file)
    }
}
