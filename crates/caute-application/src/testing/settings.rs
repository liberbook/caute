//! The fake of the settings and details ports (what a chat allows, members,
//! links, network, servers, database, privacy, own profile, console).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use caute_domain::{
    Allow, ChatKind, ChatRef, ContactFeature, ContactFeatureState, ContactId, ContactPreferences,
    ContactPreferencesUpdate, GroupFeature, GroupId, GroupPreferences, MemberId, MessageId, ProfileId, Reaction, Role,
    Sender, Tag, TagId,
};

use super::{seed, FakeBackend, FakeContact, World};
use crate::events::DomainEvent;
use crate::ports::{
    Address, ChatLifetime, ChatPreferences, ConditionsAcceptance, Console, ConsoleEntry, ConsoleKind,
    ContactDetails, CoreControl, Database, GroupLinkDetails, GroupLinks, GroupMembers, HostMode, KeepAliveSettings,
    LinkPlan, LinkPreview, MemberDetails, MessageLifetimes, NetworkControl, NetworkSettings, NetworkStatistics,
    Operator, OwnProfile, PlannedLink, PreparedConnections, Privacy, PrivacyChange, PrivacySettings, PrivateRouting,
    ProfileEditor, ReactionDetails, Reactor, RoutingFallback, ServerKind, ServerStatistics, Servers, SessionMode,
    StorageUsage, TagEditor, UsageConditions, UserServer, WebPort,
};
use crate::{AppError, Result};

fn core(text: &str) -> AppError {
    AppError::Core(text.to_owned())
}

/// The data behind the newer ports.
pub(crate) struct SettingsData {
    pub(crate) database_exists: bool,
    /// The store was re-encrypted or replaced and must be opened again.
    pub(crate) store_changed: bool,
    /// An operation failed after the core had closed the store: nothing can
    /// be read until the database is opened again.
    pub(crate) store_closed: bool,
    pub(crate) import_breaks: bool,
    pub(crate) exported: Vec<PathBuf>,
    pub(crate) imported: Option<PathBuf>,
    pub(crate) import_passphrase: Option<String>,
    contact_preferences: HashMap<ContactId, ContactPreferences>,
    group_preferences: HashMap<GroupId, GroupPreferences>,
    link_roles: HashMap<GroupId, Role>,
    verified_members: HashSet<(GroupId, MemberId)>,
    member_contacts: HashMap<(GroupId, MemberId), ContactId>,
    network: NetworkSettings,
    operators: Vec<Operator>,
    servers: Vec<UserServer>,
    privacy: PrivacySettings,
    own: HashMap<ProfileId, OwnProfile>,
    recording: bool,
    console: Vec<ConsoleEntry>,
    console_seq: u64,
    /// How often it was asked who reacted.
    pub(crate) reactors_asked: u32,
    /// The answer leaves out the user's own reaction.
    pub(crate) reactors_without_user: bool,
    /// What the core says its version is.
    pub(crate) core_version: String,
}

/// The network settings the classic app starts with.
pub fn default_network() -> NetworkSettings {
    let seconds = Duration::from_secs;
    NetworkSettings {
        socks_proxy: None,
        host_mode: HostMode::OnionViaSocks,
        required_host_mode: false,
        session_mode: SessionMode::Session,
        private_routing: PrivateRouting::Always,
        routing_fallback: RoutingFallback::AllowProtected,
        web_port: WebPort::Preset,
        connect_timeout: (seconds(15), seconds(45)),
        response_timeout: (seconds(10), seconds(30)),
        timeout_per_kb: Duration::from_millis(10),
        ping_interval: seconds(1200),
        ping_count: 3,
        keep_alive: Some(KeepAliveSettings { idle: seconds(30), interval: seconds(15), count: 4 }),
    }
}

impl Default for SettingsData {
    fn default() -> Self {
        let operator = |id, name: &str, domain: &str, enabled| Operator {
            id,
            name: name.to_owned(),
            legal_name: format!("{name} Ltd"),
            domains: vec![domain.to_owned()],
            enabled,
            conditions: ConditionsAcceptance::Required { deadline: None },
            smp_storage: true,
            smp_proxy: true,
            xftp_storage: true,
            xftp_proxy: true,
        };
        let server = |id, kind, address: &str, operator| UserServer {
            id: Some(id),
            kind,
            address: address.to_owned(),
            preset: true,
            enabled: true,
            tested: None,
            operator,
        };
        Self {
            database_exists: false,
            store_changed: false,
            store_closed: false,
            import_breaks: false,
            exported: Vec::new(),
            imported: None,
            import_passphrase: None,
            contact_preferences: HashMap::new(),
            group_preferences: HashMap::new(),
            link_roles: HashMap::new(),
            verified_members: HashSet::new(),
            member_contacts: HashMap::new(),
            network: default_network(),
            operators: vec![operator(1, "SimpleX Chat", "simplex.im", true), operator(2, "Flux", "simplexonflux.com", false)],
            servers: vec![
                server(1, ServerKind::Messages, "smp://abc=@smp1.simplex.im,smp1examplexyz.onion", Some(1)),
                server(2, ServerKind::Messages, "smp://def=@smp2.simplex.im", Some(1)),
                server(3, ServerKind::Files, "xftp://ghi=@xftp1.simplex.im", Some(1)),
            ],
            privacy: PrivacySettings {
                receipts_contacts: true,
                receipts_groups: true,
                auto_accept_member_contacts: false,
                encrypt_local_files: true,
                auto_receive_media: true,
            },
            own: HashMap::new(),
            recording: false,
            console: Vec::new(),
            console_seq: 0,
            reactors_asked: 0,
            reactors_without_user: false,
            core_version: "fake core 7.1.6".to_owned(),
        }
    }
}

fn default_contact_preferences() -> ContactPreferences {
    let features = ContactFeature::ALL
        .into_iter()
        .map(|feature| {
            let answer = if feature == ContactFeature::FullDelete { Allow::No } else { Allow::Yes };
            ContactFeatureState {
                feature,
                mine: None,
                my_default: answer,
                theirs: answer,
                enabled_for_me: answer != Allow::No,
                enabled_for_contact: answer != Allow::No,
            }
        })
        .collect();
    ContactPreferences { features, timer: None }
}

/// The agreement between two answers, as the core works it out.
fn enabled(mine: Allow, theirs: Allow) -> (bool, bool) {
    match (mine, theirs) {
        (Allow::Always, Allow::No) => (false, true),
        (Allow::No, Allow::Always) => (true, false),
        (Allow::No, _) | (_, Allow::No) => (false, false),
        _ => (true, true),
    }
}

fn default_group_preferences() -> GroupPreferences {
    use GroupFeature as F;
    let on = [F::Reactions, F::Voice, F::Files, F::SimplexLinks, F::Reports, F::History];
    F::ALL.into_iter().fold(GroupPreferences::default(), |all, feature| all.with(feature, on.contains(&feature), None))
}

impl World {
    fn group_exists(&self, group: GroupId) -> Result<()> {
        self.chat(ChatRef::Group(group)).map(|_| ())
    }

    fn active_id(&self) -> Result<ProfileId> {
        self.active().map(|profile| profile.id).ok_or_else(|| core("No active profile."))
    }

    fn tags_of(&self, owner: ProfileId) -> Vec<Tag> {
        self.tags.iter().filter(|(o, _)| *o == owner).map(|(_, tag)| tag.clone()).collect()
    }

    fn must_be_stopped(&self) -> Result<()> {
        if self.started {
            Err(core("The chat must be stopped first."))
        } else if !self.opened {
            Err(core("The chat database is not open."))
        } else {
            Ok(())
        }
    }

    fn files(&self) -> StorageUsage {
        let stored = self.chats.iter().flat_map(|c| &c.messages).filter_map(|m| m.file.as_ref()).filter(|f| f.local_path.is_some());
        stored.fold(StorageUsage::default(), |usage, file| StorageUsage { files: usage.files + 1, bytes: usage.bytes + file.size })
    }
}

// ---------------------------------------------------------------- preferences

impl ChatPreferences for FakeBackend {
    fn contact(&self, contact: ContactId) -> Result<ContactPreferences> {
        let mut world = self.world();
        world.check()?;
        world.chat(ChatRef::Direct(contact))?;
        Ok(world.settings.contact_preferences.get(&contact).cloned().unwrap_or_else(default_contact_preferences))
    }

    fn set_contact(&self, contact: ContactId, update: &ContactPreferencesUpdate) -> Result<ContactPreferences> {
        let mut world = self.world();
        world.check()?;
        world.chat(ChatRef::Direct(contact))?;
        let preferences = world.settings.contact_preferences.entry(contact).or_insert_with(default_contact_preferences);
        for (feature, allow) in &update.allow {
            if let Some(state) = preferences.features.iter_mut().find(|state| state.feature == *feature) {
                state.mine = *allow;
            }
        }
        match update.timer {
            Some(Some(seconds)) => {
                preferences.timer = Some(seconds);
                if let Some(state) = preferences.features.iter_mut().find(|state| state.feature == ContactFeature::TimedMessages) {
                    state.mine = Some(Allow::Yes);
                }
            }
            Some(None) => preferences.timer = None,
            None => {}
        }
        for state in &mut preferences.features {
            (state.enabled_for_me, state.enabled_for_contact) = enabled(state.my_answer(), state.theirs);
        }
        Ok(preferences.clone())
    }

    fn group(&self, group: GroupId) -> Result<GroupPreferences> {
        let mut world = self.world();
        world.check()?;
        world.group_exists(group)?;
        Ok(world.settings.group_preferences.get(&group).cloned().unwrap_or_else(default_group_preferences))
    }

    fn set_group(&self, group: GroupId, preferences: &GroupPreferences) -> Result<GroupPreferences> {
        let mut world = self.world();
        world.check()?;
        world.group_exists(group)?;
        let mut stored = world.settings.group_preferences.remove(&group).unwrap_or_else(default_group_preferences);
        for state in &preferences.features {
            stored = stored.with(state.feature, state.enabled, state.role);
        }
        stored.timer = preferences.timer;
        world.settings.group_preferences.insert(group, stored.clone());
        Ok(stored)
    }
}

impl MessageLifetimes for FakeBackend {
    fn profile(&self, _profile: ProfileId) -> Result<Option<u64>> {
        let mut world = self.world();
        world.check()?;
        Ok(world.lifetimes.get(&None).copied().flatten())
    }

    fn chat(&self, chat: ChatRef) -> Result<ChatLifetime> {
        let mut world = self.world();
        world.check()?;
        world.chat(chat)?;
        Ok(match world.lifetimes.get(&Some(chat)) {
            None => ChatLifetime::FollowProfile,
            Some(None) => ChatLifetime::Never,
            Some(Some(seconds)) => ChatLifetime::After(*seconds),
        })
    }

    fn set_chat(&self, _profile: ProfileId, chat: ChatRef, lifetime: ChatLifetime) -> Result<()> {
        let mut world = self.world();
        world.check()?;
        world.chat(chat)?;
        match lifetime {
            ChatLifetime::FollowProfile => world.lifetimes.remove(&Some(chat)),
            ChatLifetime::Never => world.lifetimes.insert(Some(chat), None),
            ChatLifetime::After(seconds) => world.lifetimes.insert(Some(chat), Some(seconds)),
        };
        Ok(())
    }
}

// ---------------------------------------------------------------- members

impl GroupMembers for FakeBackend {
    fn info(&self, group: GroupId, member: MemberId) -> Result<MemberDetails> {
        let mut world = self.world();
        world.check()?;
        let found = world
            .members
            .get(&group)
            .ok_or_else(|| AppError::NotFound("The group".into()))?
            .iter()
            .find(|m| m.id == member)
            .cloned()
            .ok_or_else(|| AppError::NotFound("The member".into()))?;
        Ok(MemberDetails {
            full_name: String::new(),
            contact: world.settings.member_contacts.get(&(group, member)).copied(),
            verified: world.settings.verified_members.contains(&(group, member)),
            facts: vec![("Connection".to_owned(), "direct".to_owned())],
            member: found,
        })
    }

    fn block_for_me(&self, group: GroupId, member: MemberId, blocked: bool) -> Result<()> {
        let mut world = self.world();
        world.check()?;
        let members = world.members.get_mut(&group).ok_or_else(|| AppError::NotFound("The group".into()))?;
        let found = members.iter_mut().find(|m| m.id == member).ok_or_else(|| AppError::NotFound("The member".into()))?;
        found.blocked_by_me = blocked;
        Ok(())
    }

    fn security_code(&self, group: GroupId, member: MemberId) -> Result<String> {
        GroupMembers::info(self, group, member)?;
        Ok(seed::security_code(group.0 * 1000 + member.0))
    }

    fn verify(&self, group: GroupId, member: MemberId, code: Option<&str>) -> Result<bool> {
        let expected = GroupMembers::security_code(self, group, member)?;
        let squeeze = |text: &str| text.split_whitespace().collect::<String>();
        let verified = code.is_some_and(|code| squeeze(code) == squeeze(&expected));
        let mut world = self.world();
        if verified {
            world.settings.verified_members.insert((group, member));
        } else {
            world.settings.verified_members.remove(&(group, member));
        }
        Ok(verified)
    }

    fn direct_chat(&self, group: GroupId, member: MemberId, first_message: &str) -> Result<ChatRef> {
        let details = GroupMembers::info(self, group, member)?;
        if let Some(contact) = details.contact {
            return Ok(ChatRef::Direct(contact));
        }
        let mut world = self.world();
        let owner = world.chat(ChatRef::Group(group))?.owner;
        let contact = ContactId(world.id());
        let chat = ChatRef::Direct(contact);
        let name = details.member.display_name;
        world.contacts.insert(
            contact,
            FakeContact {
                details: ContactDetails { display_name: name.clone(), ..ContactDetails::default() },
                code: seed::security_code(contact.0),
            },
        );
        world.settings.member_contacts.insert((group, member), contact);
        world.add_chat(owner, chat, ChatKind::Direct { ready: true }, &name);
        if !first_message.is_empty() {
            let at = world.now();
            let message = world.new_message(Sender::Me, first_message, at);
            world.append(chat, message)?;
        }
        let row = world.chat(chat)?.chat.clone();
        drop(world);
        self.push(DomainEvent::ChatChanged(row));
        Ok(chat)
    }
}

impl ReactionDetails for FakeBackend {
    fn reactors(&self, group: GroupId, message: MessageId, reaction: &Reaction) -> Result<Vec<Reactor>> {
        let mut world = self.world();
        world.settings.reactors_asked += 1;
        world.check()?;
        let found = world.message_mut(ChatRef::Group(group), message)?.clone();
        let Some(count) = found.reactions.iter().find(|r| &r.reaction == reaction) else {
            return Ok(Vec::new());
        };
        // The fake keeps counts only: the first members stand in for whoever reacted.
        let others = count.count.saturating_sub(u32::from(count.mine)) as usize;
        let members = world.members.get(&group).cloned().unwrap_or_default();
        let mut listed: Vec<Reactor> = members
            .into_iter()
            .take(others)
            .map(|member| Reactor { member: member.id, name: member.display_name, me: false, at: found.sent_at.clone() })
            .collect();
        // As the core does: the user's membership is one of the members, by
        // the profile's name.
        if count.mine && !world.settings.reactors_without_user {
            let name = world.active().map(|profile| profile.display_name.clone()).unwrap_or_default();
            listed.insert(0, Reactor { member: MemberId(0), name, me: true, at: found.sent_at.clone() });
        }
        Ok(listed)
    }
}

impl GroupLinks for FakeBackend {
    fn link(&self, group: GroupId) -> Result<Option<GroupLinkDetails>> {
        let mut world = self.world();
        world.check()?;
        let link = world.groups.get(&group).ok_or_else(|| AppError::NotFound("The group".into()))?.link.clone();
        let role = world.settings.link_roles.get(&group).copied().unwrap_or(Role::Member);
        Ok(link.map(|link| GroupLinkDetails { link, role }))
    }

    fn set_role(&self, group: GroupId, role: Role) -> Result<GroupLinkDetails> {
        let link = GroupLinks::link(self, group)?.ok_or_else(|| core("The group has no link."))?;
        self.world().settings.link_roles.insert(group, role);
        Ok(GroupLinkDetails { role, ..link })
    }
}

impl TagEditor for FakeBackend {
    fn update(&self, tag: TagId, emoji: Option<&str>, text: &str) -> Result<Vec<Tag>> {
        let mut world = self.world();
        world.check()?;
        let owner = world.active_id()?;
        let (_, found) =
            world.tags.iter_mut().find(|(o, t)| *o == owner && t.id == tag).ok_or_else(|| AppError::NotFound("The list".into()))?;
        found.emoji = emoji.map(str::to_owned);
        found.text = text.to_owned();
        Ok(world.tags_of(owner))
    }

    fn reorder(&self, order: &[TagId]) -> Result<Vec<Tag>> {
        let mut world = self.world();
        world.check()?;
        let owner = world.active_id()?;
        let place = |tag: &Tag| order.iter().position(|id| *id == tag.id).unwrap_or(usize::MAX);
        world.tags.sort_by_key(|(o, tag)| (*o != owner, place(tag)));
        Ok(world.tags_of(owner))
    }
}

// ---------------------------------------------------------------- links

fn preview_of(link: &str) -> Option<LinkPreview> {
    let group = link.contains("/g#");
    if !group && !link.contains("/a#") {
        return None;
    }
    let name = link.rsplit_once("%2F").map(|(_, name)| name.to_owned())?;
    let mut title = name.clone();
    if let Some(first) = title.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    Some(LinkPreview {
        name: title,
        full_name: String::new(),
        description: if group { format!("A group about {name}") } else { String::new() },
        image: None,
        welcome: (!group).then(|| "Hello! Write me what you need.".to_owned()),
        group,
        business: false,
        members: group.then_some(12),
    })
}

impl FakeBackend {
    /// [`Connections::plan`] of the fake: links named in [`preview_of`] carry a profile.
    pub(crate) fn with_preview(&self, plain: LinkPlan, link: &str) -> PlannedLink {
        let preview = preview_of(link);
        let plan = match (plain, &preview) {
            (LinkPlan::NewContact { .. } | LinkPlan::NewGroup { .. }, Some(preview)) if preview.group => {
                LinkPlan::NewGroup { name: Some(preview.name.clone()) }
            }
            (LinkPlan::NewContact { .. } | LinkPlan::NewGroup { .. }, Some(preview)) => {
                LinkPlan::NewContact { name: Some(preview.name.clone()) }
            }
            (plan, _) => plan,
        };
        let new = matches!(plan, LinkPlan::NewContact { .. } | LinkPlan::NewGroup { .. });
        PlannedLink { plan, preview: preview.filter(|_| new) }
    }
}

impl PreparedConnections for FakeBackend {

    fn prepare(&self, profile: ProfileId, link: &str) -> Result<ChatRef> {
        let preview = preview_of(link).ok_or_else(|| core("This link cannot be prepared."))?;
        let mut world = self.world();
        world.check()?;
        let id = world.id();
        let (chat, kind) = if preview.group {
            (ChatRef::Group(GroupId(id)), ChatKind::Group { my_role: Role::Member, member: false, invited: false, members: 12 })
        } else {
            (ChatRef::Direct(ContactId(id)), ChatKind::Direct { ready: false })
        };
        let entry = world.add_chat(profile, chat, kind, &preview.name);
        entry.chat.prepared = true;
        let row = entry.chat.clone();
        if let ChatRef::Direct(contact) = chat {
            world.contacts.insert(
                contact,
                FakeContact {
                    details: ContactDetails { display_name: preview.name.clone(), ..ContactDetails::default() },
                    code: seed::security_code(contact.0),
                },
            );
        } else if let ChatRef::Group(group) = chat {
            world.members.insert(group, Vec::new());
            world.groups.insert(group, crate::ports::GroupDetails { display_name: preview.name.clone(), ..Default::default() });
        }
        world.known_links.insert(link.to_owned(), chat);
        drop(world);
        self.push(DomainEvent::ChatChanged(row));
        Ok(chat)
    }

    fn connect_prepared(&self, chat: ChatRef, _incognito: bool, message: Option<&str>) -> Result<ChatRef> {
        let mut world = self.world();
        world.check()?;
        let entry = world.chat_mut(chat)?;
        if !entry.chat.prepared {
            return Err(core("The chat is connected already."));
        }
        entry.chat.prepared = false;
        match &mut entry.chat.kind {
            ChatKind::Direct { ready } => *ready = true,
            ChatKind::Group { member, .. } => *member = true,
            _ => {}
        }
        if let Some(text) = message {
            let at = world.now();
            let message = world.new_message(Sender::Me, text, at);
            world.append(chat, message)?;
        }
        let row = world.chat(chat)?.chat.clone();
        drop(world);
        self.push(DomainEvent::ChatChanged(row));
        Ok(chat)
    }
}

// ---------------------------------------------------------------- network and servers

impl NetworkControl for FakeBackend {
    fn settings(&self) -> Result<NetworkSettings> {
        let mut world = self.world();
        world.check()?;
        Ok(world.settings.network.clone())
    }

    fn apply(&self, settings: &NetworkSettings) -> Result<()> {
        let mut world = self.world();
        world.check()?;
        world.settings.network = settings.clone();
        Ok(())
    }

    fn reconnect(&self) -> Result<()> {
        self.world().check()?;
        self.push(DomainEvent::Network { connected: 0, total: 3 });
        self.push_after(Duration::from_millis(30), DomainEvent::Network { connected: 3, total: 3 });
        Ok(())
    }

    fn statistics(&self, _profile: ProfileId) -> Result<NetworkStatistics> {
        let mut world = self.world();
        world.check()?;
        let servers = world
            .settings
            .servers
            .iter()
            .filter(|server| server.enabled)
            .map(|server| ServerStatistics {
                kind: server.kind,
                address: server.address.clone(),
                current: true,
                connected: 1,
                connecting: 0,
                errors: 0,
                sent: 12,
                received: 34,
                subscriptions_active: u32::from(server.kind == ServerKind::Messages) * 2,
                subscriptions_pending: 0,
            })
            .collect::<Vec<_>>();
        Ok(NetworkStatistics {
            since: super::rfc3339(seed::FIXED_NOW),
            subscriptions_active: servers.iter().map(|s| s.subscriptions_active).sum(),
            subscriptions_pending: 0,
            servers,
        })
    }

    fn reset_statistics(&self) -> Result<()> {
        self.world().check()
    }
}

impl Servers for FakeBackend {
    fn operators(&self) -> Result<Vec<Operator>> {
        let mut world = self.world();
        world.check()?;
        Ok(world.settings.operators.clone())
    }

    fn set_operators(&self, operators: &[Operator]) -> Result<Vec<Operator>> {
        let mut world = self.world();
        world.check()?;
        for changed in operators {
            if let Some(known) = world.settings.operators.iter_mut().find(|known| known.id == changed.id) {
                // Whether the conditions are accepted is not set this way.
                *known = Operator { conditions: known.conditions.clone(), ..changed.clone() };
            }
        }
        Ok(world.settings.operators.clone())
    }

    fn conditions(&self) -> Result<UsageConditions> {
        self.world().check()?;
        Ok(UsageConditions { id: 2, text: "# Conditions of use\n\nBe kind.".to_owned(), accepted_id: None })
    }

    fn accept_conditions(&self, _conditions: i64, operators: &[i64]) -> Result<Vec<Operator>> {
        let mut world = self.world();
        world.check()?;
        let at = world.now();
        for operator in world.settings.operators.iter_mut().filter(|operator| operators.contains(&operator.id)) {
            operator.conditions = ConditionsAcceptance::Accepted { at: Some(at.clone()) };
        }
        Ok(world.settings.operators.clone())
    }

    fn servers(&self, _profile: ProfileId) -> Result<Vec<UserServer>> {
        let mut world = self.world();
        world.check()?;
        Ok(world.settings.servers.clone())
    }

    fn set_servers(&self, profile: ProfileId, servers: &[UserServer]) -> Result<Vec<UserServer>> {
        if let Some(problem) = Servers::validate(self, profile, servers)?.into_iter().next() {
            return Err(core(&problem));
        }
        let mut world = self.world();
        let mut saved: Vec<UserServer> = servers.to_vec();
        // Preset servers cannot be removed: one left out comes back switched off.
        for preset in world.settings.servers.iter().filter(|server| server.preset) {
            if saved.iter().all(|server| server.id != preset.id) {
                saved.push(UserServer { enabled: false, ..preset.clone() });
            }
        }
        for server in saved.iter_mut().filter(|server| server.id.is_none()) {
            server.id = Some(world.id());
        }
        world.settings.servers.clone_from(&saved);
        Ok(saved)
    }

    fn validate(&self, _profile: ProfileId, servers: &[UserServer]) -> Result<Vec<String>> {
        self.world().check()?;
        let mut problems = Vec::new();
        for (kind, what) in [(ServerKind::Messages, "messages"), (ServerKind::Files, "files")] {
            if !servers.iter().any(|server| server.kind == kind && server.enabled) {
                problems.push(format!("No server for {what} is enabled."));
            }
        }
        if let Some(odd) = servers.iter().find(|server| !server.address.contains("://") || !server.address.contains('@')) {
            problems.push(format!("{} is not a server address.", odd.address));
        }
        Ok(problems)
    }

    fn test(&self, _profile: ProfileId, address: &str) -> Result<Option<String>> {
        let mut world = self.world();
        world.check()?;
        let failure = address.contains("unreachable").then(|| "connect: the server did not answer".to_owned());
        if let Some(server) = world.settings.servers.iter_mut().find(|server| server.address == address) {
            server.tested = Some(failure.is_none());
        }
        Ok(failure)
    }
}

// ---------------------------------------------------------------- database and life cycle

impl Database for FakeBackend {
    fn exists(&self) -> bool {
        self.world().settings.database_exists
    }

    fn change_passphrase(&self, current: &str, new: &str) -> Result<()> {
        let mut world = self.world();
        world.check()?;
        world.must_be_stopped()?;
        if current != world.passphrase {
            return Err(core("Wrong database passphrase."));
        }
        world.passphrase = new.to_owned();
        // As with the real core: a re-encrypted store has to be opened again.
        world.settings.store_changed = true;
        Ok(())
    }

    fn export(&self, archive: &Path) -> Result<Vec<String>> {
        let mut world = self.world();
        world.check()?;
        world.must_be_stopped()?;
        // Nothing is written: a fake must not touch the user's folders.
        world.settings.exported.push(archive.to_owned());
        Ok(Vec::new())
    }

    fn import(&self, archive: &Path) -> Result<Vec<String>> {
        let mut world = self.world();
        world.check()?;
        world.must_be_stopped()?;
        if world.settings.import_breaks {
            // As the real core: the stores are closed before the files are replaced.
            world.settings.store_closed = true;
            return Err(core("The archive has no database."));
        }
        world.settings.imported = Some(archive.to_owned());
        world.settings.store_changed = true;
        if let Some(passphrase) = world.settings.import_passphrase.clone() {
            world.passphrase = passphrase;
        }
        Ok(Vec::new())
    }

    fn files_usage(&self) -> Result<StorageUsage> {
        let mut world = self.world();
        world.check()?;
        Ok(world.files())
    }

    fn delete_files(&self) -> Result<StorageUsage> {
        let mut world = self.world();
        world.check()?;
        world.must_be_stopped()?;
        let freed = world.files();
        for file in world.chats.iter_mut().flat_map(|c| &mut c.messages).filter_map(|m| m.file.as_mut()) {
            file.local_path = None;
        }
        let chats: Vec<ChatRef> = world.chats.iter().map(|c| c.chat.chat).collect();
        for chat in chats {
            world.refresh(chat);
        }
        Ok(freed)
    }
}

impl CoreControl for FakeBackend {
    fn stop_chat(&self) -> Result<()> {
        let mut world = self.world();
        world.check()?;
        world.started = false;
        Ok(())
    }

    fn close(&self) -> Result<()> {
        let mut world = self.world();
        world.started = false;
        world.opened = false;
        Ok(())
    }

    fn is_running(&self) -> Result<bool> {
        Ok(self.world().started)
    }
}

// ---------------------------------------------------------------- privacy and the own profile

impl Privacy for FakeBackend {
    fn settings(&self, _profile: ProfileId) -> Result<PrivacySettings> {
        let mut world = self.world();
        world.check()?;
        Ok(world.settings.privacy)
    }

    fn change(&self, _profile: ProfileId, change: PrivacyChange) -> Result<()> {
        let mut world = self.world();
        world.check()?;
        let privacy = &mut world.settings.privacy;
        match change {
            PrivacyChange::ReceiptsContacts { on, .. } => privacy.receipts_contacts = on,
            PrivacyChange::ReceiptsGroups { on, .. } => privacy.receipts_groups = on,
            PrivacyChange::AutoAcceptMemberContacts(on) => privacy.auto_accept_member_contacts = on,
            PrivacyChange::EncryptLocalFiles(on) => privacy.encrypt_local_files = on,
            PrivacyChange::AutoReceiveMedia(on) => privacy.auto_receive_media = on,
        }
        Ok(())
    }
}

impl ProfileEditor for FakeBackend {
    fn own(&self, profile: ProfileId) -> Result<OwnProfile> {
        let mut world = self.world();
        world.check()?;
        let entry = world
            .profiles
            .iter()
            .find(|p| p.profile.id == profile)
            .map(|p| p.profile.clone())
            .ok_or_else(|| AppError::NotFound("The profile".into()))?;
        let extra = world.settings.own.get(&profile).cloned().unwrap_or_default();
        Ok(OwnProfile { display_name: entry.display_name, full_name: entry.full_name, ..extra })
    }

    fn update(&self, profile: ProfileId, changed: &OwnProfile) -> Result<OwnProfile> {
        let shared = ProfileEditor::own(self, profile)?.address_in_profile;
        let mut world = self.world();
        if world.profiles.iter().any(|p| p.profile.id != profile && p.profile.display_name == changed.display_name) {
            return Err(core("A profile with this name already exists."));
        }
        for entry in world.profiles.iter_mut().filter(|p| p.profile.id == profile) {
            entry.profile.display_name.clone_from(&changed.display_name);
            entry.profile.full_name.clone_from(&changed.full_name);
        }
        let saved = OwnProfile { address_in_profile: shared, ..changed.clone() };
        world.settings.own.insert(profile, saved.clone());
        Ok(saved)
    }

    fn share_address(&self, profile: ProfileId, share: bool) -> Result<OwnProfile> {
        let mut own = ProfileEditor::own(self, profile)?;
        let mut world = self.world();
        if share && !world.addresses.contains_key(&profile) {
            return Err(core("You have no address."));
        }
        own.address_in_profile = share;
        world.settings.own.insert(profile, own.clone());
        Ok(own)
    }

    fn add_address_short_link(&self, profile: ProfileId) -> Result<Address> {
        let mut world = self.world();
        world.check()?;
        world.addresses.get(&profile).cloned().ok_or_else(|| core("You have no address."))
    }

    fn avatar(&self, picture: &Path) -> Result<String> {
        self.world().check()?;
        if picture.as_os_str().is_empty() {
            return Err(AppError::Io("No picture was chosen.".into()));
        }
        Ok("data:image/jpg;base64,".to_owned())
    }
}

// ---------------------------------------------------------------- console

impl FakeBackend {
    fn note(&self, kind: ConsoleKind, text: &str) {
        let mut world = self.world();
        if world.settings.recording {
            world.settings.console_seq += 1;
            let seq = world.settings.console_seq;
            world.settings.console.push(ConsoleEntry { seq, kind, text: text.to_owned(), truncated: false });
        }
    }
}

impl Console for FakeBackend {
    fn send(&self, command: &str) -> Result<String> {
        self.world().check()?;
        let command = command.trim();
        let answer = if command.starts_with('/') {
            r#"{"result":{"type":"cmdOk"}}"#.to_owned()
        } else {
            r#"{"error":{"type":"error","errorType":{"type":"commandError","message":"Failed reading: empty"}}}"#.to_owned()
        };
        self.note(ConsoleKind::Command, command);
        self.note(ConsoleKind::Response, &answer);
        Ok(answer)
    }

    fn set_recording(&self, on: bool) {
        self.world().settings.recording = on;
    }

    fn is_recording(&self) -> bool {
        self.world().settings.recording
    }

    fn log(&self, after: u64) -> Vec<ConsoleEntry> {
        self.world().settings.console.iter().filter(|entry| entry.seq > after).cloned().collect()
    }

    fn clear(&self) {
        self.world().settings.console.clear();
    }
}
