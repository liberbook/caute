//! The port traits, served from the in-memory world.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use caute_domain::{
    Chat, ChatKind, ChatRef, ConnectionId, ConnectionStage, ContactId, Content, DeleteMode, Deletion, FileId,
    FileTransfer, FormattedText, GroupId, Member, MemberId, MemberStatus, Message, MessageId, NotificationMode,
    PendingConnection, Profile, ProfileId, Quote, Reaction, Role, Sender, Tag, TagId, TransferDirection,
    TransferState,
};

use super::{markdown, occurrence, seed, FakeBackend, FakeProfile, Queued};
use crate::events::{DomainEvent, Occurrence};
use crate::ports::{
    Address, AttachmentKind, CallHandler, ChatRepository, Clipboard, Connections, ContactDetails, Contacts,
    EventStream, FileTransfers, GroupDetails, Groups, InstanceGuard, LinkPlan, LocalFiles, Markdown, MessageDetails,
    Messaging, Notifier, OpenOutcome, Opener, Outgoing, Page, PassphraseSource, Preferences, Profiles, Session,
};
use crate::{AppError, Result};

fn core(text: &str) -> AppError {
    AppError::Core(text.to_owned())
}

// ---------------------------------------------------------------- session

impl Session for FakeBackend {
    fn open(&self, passphrase: &str, allow_upgrade: bool) -> Result<OpenOutcome> {
        let mut world = self.world();
        if !world.opened {
            world.settings.store_closed = false;
        }
        world.check()?;
        if let Some(reason) = &world.open_failure {
            return Ok(OpenOutcome::Failed(reason.clone()));
        }
        if !world.settings.database_exists {
            // The first opening creates the database with this passphrase.
            world.passphrase = passphrase.to_owned();
            world.settings.database_exists = true;
        }
        if passphrase != world.passphrase {
            return Ok(OpenOutcome::WrongPassphrase);
        }
        if let Some(details) = world.upgrade.clone() {
            if !allow_upgrade {
                return Ok(OpenOutcome::UpgradeNeeded { details });
            }
            world.upgrade = None;
        }
        world.opened = true;
        world.settings.store_changed = false;
        Ok(OpenOutcome::Opened)
    }

    fn start(&self) -> Result<()> {
        let mut world = self.world();
        world.check()?;
        if world.settings.store_changed {
            // As the real core: a re-encrypted or imported store must be opened anew.
            return Err(core("The database was changed; it has to be opened again."));
        }
        world.started = true;
        drop(world);
        self.push(DomainEvent::Network { connected: 3, total: 3 });
        Ok(())
    }

    fn stop(&self) -> Result<()> {
        let mut world = self.world();
        world.started = false;
        world.opened = false;
        drop(world);
        // As the real gateway does: closing wakes a waiting event stream.
        drop(self.inner.queue.lock().unwrap_or_else(|p| p.into_inner()));
        self.inner.wake.notify_all();
        Ok(())
    }

    fn version(&self) -> Result<String> {
        Ok(self.world().settings.core_version.clone())
    }
}

impl EventStream for FakeBackend {
    fn next(&self, timeout: Duration) -> Result<Option<Occurrence>> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(event) = self.inner.ready.lock().unwrap_or_else(|p| p.into_inner()).pop_front() {
                return Ok(Some(event));
            }
            // Closed: nothing will come (the lock order is world, then queue).
            if !self.world().opened {
                return Ok(None);
            }
            let mut queue = self.inner.queue.lock().unwrap_or_else(|p| p.into_inner());
            let now = Instant::now();
            let first = (0..queue.waiting.len()).min_by_key(|i| (queue.waiting[*i].0, queue.waiting[*i].1));
            match first {
                Some(index) if queue.waiting[index].0 <= now => {
                    let (_, _, profile, queued) = queue.waiting.remove(index);
                    drop(queue);
                    let events = self.world().resolve(queued).into_iter().map(|event| occurrence(profile, event));
                    self.inner.ready.lock().unwrap_or_else(|p| p.into_inner()).extend(events);
                }
                _ if now >= deadline => return Ok(None),
                _ => {
                    let due = first.map_or(deadline, |index| queue.waiting[index].0.min(deadline));
                    let wait = due.saturating_duration_since(now).max(Duration::from_millis(1));
                    drop(self.inner.wake.wait_timeout(queue, wait).unwrap_or_else(|p| p.into_inner()));
                }
            }
        }
    }
}

// ---------------------------------------------------------------- profiles

impl Profiles for FakeBackend {
    fn list(&self) -> Result<Vec<Profile>> {
        let mut world = self.world();
        world.check()?;
        Ok(world.profiles.iter().map(|p| p.profile.clone()).collect())
    }

    fn create(&self, display_name: &str, full_name: &str) -> Result<Profile> {
        let mut world = self.world();
        world.check()?;
        if world.profiles.iter().any(|p| p.profile.display_name == display_name) {
            return Err(core("A profile with this name already exists."));
        }
        let id = ProfileId(world.id());
        let profile = Profile {
            image: None,
            id,
            display_name: display_name.to_owned(),
            full_name: full_name.to_owned(),
            active: false,
            hidden: false,
            notifications: true,
        };
        world.profiles.push(FakeProfile { profile, password: None });
        world.activate(id);
        world.add_chat(id, ChatRef::Notes(id.0), ChatKind::Notes, "Private notes");
        Ok(world.active().cloned().expect("just activated"))
    }

    fn switch(&self, profile: ProfileId, password: Option<&str>) -> Result<Profile> {
        let mut world = self.world();
        world.check()?;
        let entry = world
            .profiles
            .iter()
            .find(|p| p.profile.id == profile)
            .ok_or_else(|| AppError::NotFound("The profile".into()))?;
        if entry.profile.hidden && entry.password.as_deref() != password {
            return Err(core("Wrong profile password."));
        }
        world.activate(profile);
        Ok(world.active().cloned().expect("just activated"))
    }

    fn rename(&self, profile: ProfileId, display_name: &str, full_name: &str) -> Result<Profile> {
        self.change_profile(profile, |entry| {
            entry.profile.display_name = display_name.to_owned();
            entry.profile.full_name = full_name.to_owned();
        })
    }

    fn set_muted(&self, profile: ProfileId, muted: bool) -> Result<Profile> {
        self.change_profile(profile, |entry| entry.profile.notifications = !muted)
    }

    fn delete(&self, profile: ProfileId, password: Option<&str>) -> Result<()> {
        crate::ports::ProfileControl::delete(self, profile, password, true)
    }
}

impl crate::ports::ProfileControl for FakeBackend {
    fn hide(&self, profile: ProfileId, password: &str) -> Result<Profile> {
        if password.is_empty() {
            return Err(AppError::NotAllowed("A hidden profile needs a password.".into()));
        }
        let mut refused = None;
        let changed = self.change_profile(profile, |entry| {
            if entry.profile.hidden {
                refused = Some(core("The profile is hidden already."));
            } else {
                entry.profile.hidden = true;
                entry.password = Some(password.to_owned());
            }
        })?;
        refused.map_or(Ok(changed), Err)
    }

    fn unhide(&self, profile: ProfileId, password: &str) -> Result<Profile> {
        let mut refused = None;
        let changed = self.change_profile(profile, |entry| {
            if !entry.profile.hidden {
                refused = Some(core("The profile is not hidden."));
            } else if entry.password.as_deref() != Some(password) {
                refused = Some(core("Wrong profile password."));
            } else {
                entry.profile.hidden = false;
                entry.password = None;
            }
        })?;
        refused.map_or(Ok(changed), Err)
    }

    fn delete(&self, profile: ProfileId, password: Option<&str>, delete_server_data: bool) -> Result<()> {
        let mut world = self.world();
        world.check()?;
        let entry = world
            .profiles
            .iter()
            .find(|p| p.profile.id == profile)
            .ok_or_else(|| AppError::NotFound("The profile".into()))?;
        if entry.profile.hidden && entry.password.as_deref() != password {
            return Err(core("Wrong profile password."));
        }
        if entry.profile.active && world.profiles.len() > 1 {
            return Err(core("Switch to another profile before deleting this one."));
        }
        world.profiles.retain(|p| p.profile.id != profile);
        world.chats.retain(|c| c.owner != profile);
        world.reports.deleted_profiles.push((profile, delete_server_data));
        Ok(())
    }
}

impl FakeBackend {
    fn change_profile(&self, profile: ProfileId, change: impl FnOnce(&mut FakeProfile)) -> Result<Profile> {
        let mut world = self.world();
        world.check()?;
        let entry = world
            .profiles
            .iter_mut()
            .find(|p| p.profile.id == profile)
            .ok_or_else(|| AppError::NotFound("The profile".into()))?;
        change(entry);
        Ok(entry.profile.clone())
    }

    fn change_chat(&self, chat: ChatRef, change: impl FnOnce(&mut Chat)) -> Result<()> {
        let mut world = self.world();
        world.check()?;
        change(&mut world.chat_mut(chat)?.chat);
        Ok(())
    }
}

// ---------------------------------------------------------------- chats

impl ChatRepository for FakeBackend {
    fn chats(&self, profile: ProfileId) -> Result<Vec<Chat>> {
        let mut world = self.world();
        world.check()?;
        Ok(world.chats.iter().filter(|c| c.owner == profile).map(|c| c.chat.clone()).collect())
    }

    fn tags(&self, profile: ProfileId) -> Result<Vec<Tag>> {
        let world = self.world();
        Ok(world.tags.iter().filter(|(owner, _)| *owner == profile).map(|(_, tag)| tag.clone()).collect())
    }

    fn messages(&self, chat: ChatRef, page: Page) -> Result<Vec<Message>> {
        let mut world = self.world();
        world.check()?;
        let all = &world.chat(chat)?.messages;
        let tail = |list: &[Message], count: u32| list[list.len().saturating_sub(count as usize)..].to_vec();
        let head = |list: &[Message], count: u32| list[..list.len().min(count as usize)].to_vec();
        Ok(match page {
            Page::Latest { count } => tail(all, count),
            Page::Before { id, count } => {
                let end = all.partition_point(|m| m.id < id);
                tail(&all[..end], count)
            }
            Page::After { id, count } => {
                let start = all.partition_point(|m| m.id <= id);
                head(&all[start..], count)
            }
            Page::Around { id, count } => {
                let at = all.partition_point(|m| m.id < id);
                let half = (count / 2) as usize;
                all[at.saturating_sub(half)..all.len().min(at + half)].to_vec()
            }
        })
    }

    fn search(&self, chat: ChatRef, text: &str, count: u32) -> Result<Vec<Message>> {
        let mut world = self.world();
        world.check()?;
        let wanted = text.to_lowercase();
        let found: Vec<Message> = world
            .chat(chat)?
            .messages
            .iter()
            .filter(|m| m.is_message() && m.text.to_plain().to_lowercase().contains(&wanted))
            .cloned()
            .collect();
        Ok(found[found.len().saturating_sub(count as usize)..].to_vec())
    }

    fn details(&self, chat: ChatRef, message: MessageId) -> Result<MessageDetails> {
        let mut world = self.world();
        world.check()?;
        let group = matches!(chat, ChatRef::Group(_));
        let names: Vec<String> = match chat {
            ChatRef::Group(group) => world.members.get(&group).map_or_else(Vec::new, |members| {
                members.iter().filter(|m| m.status == MemberStatus::Active).map(|m| m.display_name.clone()).collect()
            }),
            _ => Vec::new(),
        };
        let found = world.message_mut(chat, message)?.clone();
        let mut versions = vec![(found.sent_at.clone(), found.text.to_plain())];
        if found.edited {
            versions.push((found.sent_at.clone(), "(the text before the edit)".to_owned()));
        }
        let mine = found.sender == Sender::Me;
        let mut facts = vec![(if mine { "Sent at" } else { "Received at" }.to_owned(), found.sent_at.0.clone())];
        if let Some(seconds) = found.disappears_after {
            facts.push(("Disappears after".to_owned(), format!("{seconds} s")));
        }
        facts.push(("Message id".to_owned(), found.id.to_string()));
        let deliveries =
            if group && mine { names.into_iter().map(|name| (name, "delivered".to_owned())).collect() } else { Vec::new() };
        Ok(MessageDetails { versions, deliveries, facts })
    }

    fn mark_read(&self, chat: ChatRef) -> Result<()> {
        let mut world = self.world();
        world.check()?;
        let entry = world.chat_mut(chat)?;
        for message in entry.messages.iter_mut().filter(|m| m.is_unread()) {
            message.delivery = caute_domain::Delivery::Read;
        }
        entry.chat.stats = caute_domain::ChatStats::default();
        world.refresh(chat);
        Ok(())
    }

    fn mark_messages_read(&self, chat: ChatRef, ids: &[MessageId]) -> Result<()> {
        let mut world = self.world();
        world.check()?;
        let entry = world.chat_mut(chat)?;
        for message in entry.messages.iter_mut().filter(|m| m.is_unread() && ids.contains(&m.id)) {
            message.delivery = caute_domain::Delivery::Read;
            entry.chat.stats.unread = entry.chat.stats.unread.saturating_sub(1);
        }
        world.refresh(chat);
        Ok(())
    }

    fn mark_unread(&self, chat: ChatRef, unread: bool) -> Result<()> {
        self.change_chat(chat, |row| row.stats.marked_unread = unread)
    }

    fn set_favorite(&self, chat: ChatRef, favorite: bool) -> Result<()> {
        self.change_chat(chat, |row| row.favorite = favorite)
    }

    fn set_notifications(&self, chat: ChatRef, mode: NotificationMode) -> Result<()> {
        self.change_chat(chat, |row| row.notifications = mode)
    }

    fn set_tags(&self, chat: ChatRef, tags: &[TagId]) -> Result<()> {
        self.change_chat(chat, |row| row.tags = tags.to_vec())
    }

    fn create_tag(&self, emoji: Option<&str>, text: &str) -> Result<Vec<Tag>> {
        let mut world = self.world();
        world.check()?;
        let owner = world.active().map(|p| p.id).ok_or_else(|| core("No active profile."))?;
        let tag = Tag { id: TagId(world.id()), emoji: emoji.map(str::to_owned), text: text.to_owned() };
        world.tags.push((owner, tag));
        Ok(world.tags.iter().filter(|(o, _)| *o == owner).map(|(_, tag)| tag.clone()).collect())
    }

    fn delete_tag(&self, tag: TagId) -> Result<()> {
        let mut world = self.world();
        world.check()?;
        world.tags.retain(|(_, t)| t.id != tag);
        for entry in &mut world.chats {
            entry.chat.tags.retain(|t| *t != tag);
        }
        Ok(())
    }

    fn clear(&self, chat: ChatRef) -> Result<()> {
        let mut world = self.world();
        world.check()?;
        let entry = world.chat_mut(chat)?;
        entry.messages.clear();
        entry.chat.last = None;
        entry.chat.stats = caute_domain::ChatStats::default();
        Ok(())
    }

    fn delete(&self, chat: ChatRef, _notify: bool) -> Result<()> {
        let mut world = self.world();
        world.check()?;
        world.chat(chat)?;
        world.chats.retain(|c| c.chat.chat != chat);
        Ok(())
    }

    fn set_message_lifetime(&self, _profile: ProfileId, chat: Option<ChatRef>, seconds: Option<u64>) -> Result<()> {
        let mut world = self.world();
        world.check()?;
        world.lifetimes.insert(chat, seconds);
        Ok(())
    }
}

// ---------------------------------------------------------------- messages

impl Messaging for FakeBackend {
    fn send(&self, chat: ChatRef, outgoing: Outgoing) -> Result<Vec<Message>> {
        let mut world = self.world();
        world.check()?;
        world.reports.sent_mentions.push(outgoing.mentions.clone());
        let quote = match outgoing.reply_to {
            Some(id) => {
                let quoted = world.message_mut(chat, id)?.clone();
                Some(Quote {
                    message: Some(id),
                    author: world.author(chat, &quoted.sender),
                    text: quoted.text.to_plain(),
                })
            }
            None => None,
        };
        let at = world.now();
        let mut message = world.new_message(Sender::Me, &outgoing.text, at);
        message.quote = quote;
        message.disappears_after = outgoing.disappears_after;
        if let Some(attachment) = &outgoing.attachment {
            let name = attachment.path.file_name().map_or_else(|| "file".to_owned(), |n| n.to_string_lossy().into_owned());
            let size = std::fs::metadata(&attachment.path).map_or(48_000, |meta| meta.len());
            message.content = match attachment.kind {
                AttachmentKind::File => Content::File,
                AttachmentKind::Image => Content::Image { preview: "data:image/jpg;base64,".to_owned() },
                AttachmentKind::Video => Content::Video { preview: "data:image/jpg;base64,".to_owned(), seconds: 10 },
                AttachmentKind::Voice => Content::Voice { seconds: 5 },
            };
            message.file = Some(FileTransfer {
                id: FileId(world.id()),
                name,
                size,
                direction: TransferDirection::Sending,
                state: TransferState::Running { done: 0, total: size },
                local_path: Some(attachment.path.to_string_lossy().into_owned()),
                encryption: None,
            });
        }
        world.append(chat, message.clone())?;
        drop(world);
        if message.file.is_some() {
            self.later(1, Queued::FileStep { chat, message: message.id, percent: 50 });
            self.later(2, Queued::FileStep { chat, message: message.id, percent: 100 });
        }
        if matches!(chat, ChatRef::Direct(_)) {
            self.later(3, Queued::Delivered { chat, message: message.id });
        }
        Ok(vec![message])
    }

    fn edit(&self, chat: ChatRef, message: MessageId, text: &str) -> Result<Message> {
        let mut world = self.world();
        world.check()?;
        let found = world.message_mut(chat, message)?;
        found.text = markdown::parse(text);
        found.edited = true;
        let changed = found.clone();
        world.refresh(chat);
        Ok(changed)
    }

    fn delete(&self, chat: ChatRef, messages: &[MessageId], mode: DeleteMode) -> Result<Vec<Message>> {
        let mut world = self.world();
        world.check()?;
        let entry = world.chat_mut(chat)?;
        let mut kept = Vec::new();
        match mode {
            DeleteMode::ForMe => entry.messages.retain(|m| !messages.contains(&m.id)),
            DeleteMode::ForEveryone => {
                for message in entry.messages.iter_mut().filter(|m| messages.contains(&m.id)) {
                    message.deletion = Some(Deletion::ByAuthor);
                    kept.push(message.clone());
                }
            }
        }
        world.refresh(chat);
        Ok(kept)
    }

    fn moderate(&self, group: GroupId, messages: &[MessageId]) -> Result<Vec<Message>> {
        let mut world = self.world();
        world.check()?;
        let by = world.active().map(|p| p.display_name.clone()).unwrap_or_default();
        let chat = ChatRef::Group(group);
        let mut kept = Vec::new();
        for message in world.chat_mut(chat)?.messages.iter_mut().filter(|m| messages.contains(&m.id)) {
            message.deletion = Some(Deletion::Moderated { by: by.clone() });
            kept.push(message.clone());
        }
        world.refresh(chat);
        Ok(kept)
    }

    fn react(&self, chat: ChatRef, message: MessageId, reaction: &Reaction, add: bool) -> Result<Message> {
        let mut world = self.world();
        world.check()?;
        let found = world.message_mut(chat, message)?;
        *found = found.clone().with_my_reaction(reaction, add);
        let changed = found.clone();
        world.refresh(chat);
        Ok(changed)
    }

    fn forward(&self, from: ChatRef, messages: &[MessageId], to: ChatRef) -> Result<Vec<Message>> {
        let mut world = self.world();
        world.check()?;
        let originals: Vec<Message> =
            world.chat(from)?.messages.iter().filter(|m| messages.contains(&m.id)).cloned().collect();
        world.chat(to)?;
        let mut forwarded = Vec::new();
        for original in originals {
            let at = world.now();
            let mut copy = world.new_message(Sender::Me, "", at);
            copy.text = original.text.clone();
            copy.content = original.content.clone();
            copy.forwarded = true;
            if let Some(file) = original.file.filter(FileTransfer::is_available) {
                let id = FileId(world.id());
                copy.file = Some(FileTransfer {
                    id,
                    direction: TransferDirection::Sending,
                    state: TransferState::Complete,
                    ..file
                });
            }
            world.append(to, copy.clone())?;
            forwarded.push(copy);
        }
        Ok(forwarded)
    }

    fn report(&self, group: GroupId, message: MessageId, reason: &str, text: &str) -> Result<()> {
        let mut world = self.world();
        world.check()?;
        // Kept with the group's reports, not in the conversation.
        world.add_my_report(group, message, reason, text)
    }
}

impl FileTransfers for FakeBackend {
    fn receive(&self, file: FileId) -> Result<()> {
        let mut world = self.world();
        world.check()?;
        let (chat, message) = world.file_owner(file)?;
        let transfer = world.message_mut(chat, message)?.file.as_mut().expect("the owner has the file");
        if !transfer.can_receive() {
            return Err(core("The file cannot be received."));
        }
        transfer.state = TransferState::Waiting;
        drop(world);
        for (step, percent) in [(1, 30), (2, 65), (3, 100)] {
            self.later(step, Queued::FileStep { chat, message, percent });
        }
        Ok(())
    }

    fn cancel(&self, file: FileId) -> Result<()> {
        let mut world = self.world();
        world.check()?;
        let (chat, message) = world.file_owner(file)?;
        let transfer = world.message_mut(chat, message)?.file.as_mut().expect("the owner has the file");
        transfer.state = TransferState::Cancelled;
        Ok(())
    }
}

impl LocalFiles for FakeBackend {
    fn readable(&self, file: &FileTransfer) -> Result<PathBuf> {
        let mut world = self.world();
        world.check()?;
        if file.encryption.is_some() {
            world.decrypted.push(file.id);
        }
        file.local_path.as_ref().map(PathBuf::from).ok_or_else(|| AppError::Io("The file is not on this device.".into()))
    }

    fn read(&self, file: &FileTransfer) -> Result<Vec<u8>> {
        self.world().check()?;
        let path = file.local_path.as_ref().ok_or_else(|| AppError::Io("The file is not on this device.".into()))?;
        // The fake's files are not on disk: a seeded picture has its bytes in
        // the fake, anything else reads as empty.
        Ok(self.world().file_bytes.get(path).cloned().unwrap_or_default())
    }

    fn stage(&self, name: &str, bytes: &[u8]) -> Result<PathBuf> {
        let mut world = self.world();
        world.check()?;
        // Kept in memory: a fake writes nothing to disk.
        let path = format!("/tmp/caute/{}-{name}", world.id());
        world.file_bytes.insert(path.clone(), bytes.to_vec());
        Ok(PathBuf::from(path))
    }

    fn forget_copies(&self) {
        self.world().decrypted.clear();
    }

    fn export(&self, file: &FileTransfer, destination: &Path) -> Result<()> {
        let mut world = self.world();
        world.check()?;
        // Nothing is written: a fake must not touch the user's folders.
        world.exports.push((file.id, destination.to_owned()));
        Ok(())
    }

    fn thumbnail(&self, _image: &Path) -> Result<String> {
        Ok("data:image/jpg;base64,".to_owned())
    }
}

impl Markdown for FakeBackend {
    fn parse(&self, text: &str) -> FormattedText {
        markdown::parse(text)
    }
}

// ---------------------------------------------------------------- people

impl Connections for FakeBackend {
    fn invite(&self, profile: ProfileId, incognito: bool) -> Result<PendingConnection> {
        let mut world = self.world();
        world.check()?;
        let id = ConnectionId(world.id());
        let pending = PendingConnection {
            id,
            stage: ConnectionStage::LinkCreated,
            initiated: true,
            link: Some(format!("https://simplex.chat/invitation#/?v=2-7&smp=smp%3A%2F%2Fnew{id}")),
            incognito,
        };
        world.add_chat(profile, ChatRef::Connection(id), ChatKind::Connection(pending.clone()), "");
        Ok(pending)
    }

    fn plan(&self, profile: ProfileId, link: &str) -> Result<crate::ports::PlannedLink> {
        let mut world = self.world();
        world.check()?;
        let own_address = world.addresses.get(&profile).is_some_and(|a| a.link == link);
        let own_invitation = world.chats.iter().any(|c| {
            matches!(&c.chat.kind, ChatKind::Connection(p) if p.link.as_deref() == Some(link))
        });
        let plain = if own_address || own_invitation {
            LinkPlan::Own
        } else if let Some(chat) = world.known_links.get(link) {
            LinkPlan::Known(*chat)
        } else if !(link.starts_with("https://simplex.chat/") || link.starts_with("simplex:/")) {
            LinkPlan::Invalid("This is not a SimpleX link.".to_owned())
        } else if link.contains("group") {
            LinkPlan::NewGroup { name: link_name(link) }
        } else {
            LinkPlan::NewContact { name: link_name(link) }
        };
        drop(world);
        Ok(self.with_preview(plain, link))
    }

    fn connect(&self, profile: ProfileId, link: &str, incognito: bool) -> Result<Option<ChatRef>> {
        let mut world = self.world();
        world.check()?;
        let id = ConnectionId(world.id());
        let pending =
            PendingConnection { id, stage: ConnectionStage::Connecting, initiated: false, link: None, incognito };
        let chat = ChatRef::Connection(id);
        let row = world.add_chat(profile, chat, ChatKind::Connection(pending), "").chat.clone();
        world.known_links.insert(link.to_owned(), chat);
        drop(world);
        self.push(DomainEvent::ChatChanged(row));
        let name = link_name(link).unwrap_or_else(|| "New contact".to_owned());
        self.later(4, Queued::Connected { connection: id, name });
        Ok(Some(chat))
    }

    fn accept(&self, request: i64, _incognito: bool) -> Result<()> {
        let mut world = self.world();
        world.check()?;
        let chat = ChatRef::Request(request);
        let (owner, name) = world.chat(chat).map(|c| (c.owner, c.chat.title.clone()))?;
        world.chats.retain(|c| c.chat.chat != chat);
        let contact = ContactId(world.id());
        world.contacts.insert(
            contact,
            super::FakeContact {
                details: ContactDetails { display_name: name.clone(), ..ContactDetails::default() },
                code: seed::security_code(contact.0),
            },
        );
        let row = world.add_chat(owner, ChatRef::Direct(contact), ChatKind::Direct { ready: true }, &name).chat.clone();
        drop(world);
        self.push(DomainEvent::ChatChanged(row));
        Ok(())
    }

    fn reject(&self, request: i64) -> Result<()> {
        let mut world = self.world();
        world.check()?;
        let chat = ChatRef::Request(request);
        world.chat(chat)?;
        world.chats.retain(|c| c.chat.chat != chat);
        Ok(())
    }

    fn address(&self, profile: ProfileId) -> Result<Option<Address>> {
        let mut world = self.world();
        world.check()?;
        Ok(world.addresses.get(&profile).cloned())
    }

    fn create_address(&self, profile: ProfileId) -> Result<Address> {
        let mut world = self.world();
        world.check()?;
        let address = Address {
            link: format!("https://simplex.chat/contact#/?v=2-7&smp=smp%3A%2F%2Faddress{profile}"),
            auto_accept: false,
        };
        world.addresses.insert(profile, address.clone());
        Ok(address)
    }

    fn delete_address(&self, profile: ProfileId) -> Result<()> {
        let mut world = self.world();
        world.check()?;
        world.addresses.remove(&profile).map(|_| ()).ok_or_else(|| AppError::NotFound("The address".into()))
    }

    fn set_auto_accept(&self, profile: ProfileId, auto_accept: bool) -> Result<Address> {
        let mut world = self.world();
        world.check()?;
        let address = world.addresses.get_mut(&profile).ok_or_else(|| AppError::NotFound("The address".into()))?;
        address.auto_accept = auto_accept;
        Ok(address.clone())
    }
}

/// The name a fake link carries: what follows the last `%2F` or `%3A`.
fn link_name(link: &str) -> Option<String> {
    let start = ["%2F", "%3A"].iter().filter_map(|mark| link.rfind(mark)).max()? + 3;
    let tail = &link[start..];
    let mut name: String = tail.chars().take_while(|c| c.is_alphanumeric()).collect();
    if name.is_empty() {
        return None;
    }
    let first = name.remove(0).to_uppercase().collect::<String>();
    Some(first + &name)
}

impl Contacts for FakeBackend {
    fn details(&self, contact: ContactId) -> Result<ContactDetails> {
        let mut world = self.world();
        world.check()?;
        world.contacts.get(&contact).map(|c| c.details.clone()).ok_or_else(|| AppError::NotFound("The contact".into()))
    }

    fn set_alias(&self, contact: ContactId, alias: &str) -> Result<()> {
        let mut world = self.world();
        world.check()?;
        let entry = world.contacts.get_mut(&contact).ok_or_else(|| AppError::NotFound("The contact".into()))?;
        entry.details.alias = alias.to_owned();
        let title = if alias.is_empty() { entry.details.display_name.clone() } else { alias.to_owned() };
        world.chat_mut(ChatRef::Direct(contact))?.chat.title = title;
        Ok(())
    }

    fn security_code(&self, contact: ContactId) -> Result<String> {
        let mut world = self.world();
        world.check()?;
        world.contacts.get(&contact).map(|c| c.code.clone()).ok_or_else(|| AppError::NotFound("The contact".into()))
    }

    fn verify(&self, contact: ContactId, code: Option<&str>) -> Result<bool> {
        let mut world = self.world();
        world.check()?;
        let entry = world.contacts.get_mut(&contact).ok_or_else(|| AppError::NotFound("The contact".into()))?;
        let squeeze = |text: &str| text.split_whitespace().collect::<String>();
        entry.details.verified = code.is_some_and(|code| squeeze(code) == squeeze(&entry.code));
        Ok(entry.details.verified)
    }
}

impl FakeBackend {
    fn change_members(&self, group: GroupId, ids: &[MemberId], change: impl Fn(&mut Member)) -> Result<()> {
        let mut world = self.world();
        world.check()?;
        let members = world.members.get_mut(&group).ok_or_else(|| AppError::NotFound("The group".into()))?;
        if ids.iter().any(|id| members.iter().all(|m| m.id != *id)) {
            return Err(AppError::NotFound("The member".into()));
        }
        for member in members.iter_mut().filter(|m| ids.contains(&m.id)) {
            change(member);
        }
        let current = members.iter().filter(|m| m.status.is_current()).count() as u32 + 1;
        if let ChatKind::Group { members, .. } = &mut world.chat_mut(ChatRef::Group(group))?.chat.kind {
            *members = current;
        }
        Ok(())
    }

    fn change_membership(&self, group: GroupId, is_member: bool) -> Result<()> {
        let mut world = self.world();
        world.check()?;
        let chat = ChatRef::Group(group);
        if let ChatKind::Group { member, .. } = &mut world.chat_mut(chat)?.chat.kind {
            *member = is_member;
        }
        let row = world.chat(chat)?.chat.clone();
        drop(world);
        self.push(DomainEvent::ChatChanged(row));
        Ok(())
    }
}

impl Groups for FakeBackend {
    fn create(&self, profile: ProfileId, details: &GroupDetails, _incognito: bool) -> Result<ChatRef> {
        let mut world = self.world();
        world.check()?;
        let group = GroupId(world.id());
        let chat = ChatRef::Group(group);
        world.add_chat(
            profile,
            chat,
            ChatKind::Group { my_role: Role::Owner, member: true, invited: false, members: 1 },
            &details.display_name,
        );
        world.groups.insert(group, details.clone());
        world.members.insert(group, Vec::new());
        Ok(chat)
    }

    fn details(&self, group: GroupId) -> Result<GroupDetails> {
        let mut world = self.world();
        world.check()?;
        world.groups.get(&group).cloned().ok_or_else(|| AppError::NotFound("The group".into()))
    }

    fn update(&self, group: GroupId, details: &GroupDetails) -> Result<()> {
        let mut world = self.world();
        world.check()?;
        let link = world.groups.get(&group).ok_or_else(|| AppError::NotFound("The group".into()))?.link.clone();
        world.groups.insert(group, GroupDetails { link, ..details.clone() });
        world.chat_mut(ChatRef::Group(group))?.chat.title.clone_from(&details.display_name);
        Ok(())
    }

    fn members(&self, group: GroupId) -> Result<Vec<Member>> {
        let mut world = self.world();
        world.check()?;
        world.members.get(&group).cloned().ok_or_else(|| AppError::NotFound("The group".into()))
    }

    fn add_member(&self, group: GroupId, contact: ContactId, role: Role) -> Result<()> {
        let mut world = self.world();
        world.check()?;
        let name = world
            .contacts
            .get(&contact)
            .map(|c| c.details.display_name.to_lowercase())
            .ok_or_else(|| AppError::NotFound("The contact".into()))?;
        let id = MemberId(world.id());
        let members = world.members.get_mut(&group).ok_or_else(|| AppError::NotFound("The group".into()))?;
        if members.iter().any(|m| m.display_name == name && m.status.is_current()) {
            return Err(core("This contact is already a member."));
        }
        members.push(Member {
            image: None,
            id,
            display_name: name.clone(),
            profile_name: name,
            role,
            status: MemberStatus::Invited,
            blocked_by_me: false,
            blocked_for_all: false,
        });
        drop(world);
        self.change_members(group, &[], |_| {})
    }

    fn remove_members(&self, group: GroupId, members: &[MemberId]) -> Result<()> {
        self.change_members(group, members, |member| member.status = MemberStatus::Removed)
    }

    fn set_role(&self, group: GroupId, members: &[MemberId], role: Role) -> Result<()> {
        self.change_members(group, members, |member| member.role = role)
    }

    fn block_for_all(&self, group: GroupId, members: &[MemberId], blocked: bool) -> Result<()> {
        self.change_members(group, members, |member| member.blocked_for_all = blocked)
    }

    fn join(&self, group: GroupId) -> Result<()> {
        self.change_membership(group, true)
    }

    fn leave(&self, group: GroupId) -> Result<()> {
        self.change_membership(group, false)
    }

    fn create_link(&self, group: GroupId, _role: Role) -> Result<String> {
        let mut world = self.world();
        world.check()?;
        let link = format!("https://simplex.chat/contact#/?v=2-7&data=group%3A{group}");
        world.groups.get_mut(&group).ok_or_else(|| AppError::NotFound("The group".into()))?.link = Some(link.clone());
        Ok(link)
    }

    fn delete_link(&self, group: GroupId) -> Result<()> {
        let mut world = self.world();
        world.check()?;
        world.groups.get_mut(&group).ok_or_else(|| AppError::NotFound("The group".into()))?.link = None;
        Ok(())
    }
}

// ---------------------------------------------------------------- platform

impl Preferences for FakeBackend {
    fn get(&self, key: &str) -> Option<String> {
        self.world().preferences.get(key).cloned()
    }

    fn set(&self, key: &str, value: &str) -> Result<()> {
        let mut world = self.world();
        world.check()?;
        world.preferences.insert(key.to_owned(), value.to_owned());
        Ok(())
    }
}

impl PassphraseSource for FakeBackend {
    fn stored(&self) -> Option<String> {
        self.world().stored_passphrase.clone()
    }

    fn is_initial_random(&self) -> bool {
        self.world().random_passphrase
    }
}

impl InstanceGuard for FakeBackend {
    fn acquire(&self) -> Result<()> {
        let mut world = self.world();
        if let Some(program) = &world.held_by {
            return Err(AppError::Io(format!("The data is in use by {program}.")));
        }
        world.guard_held = true;
        Ok(())
    }

    fn release(&self) {
        self.world().guard_held = false;
    }
}

impl Notifier for FakeBackend {
    fn notify(&self, title: &str, text: &str) {
        self.world().notifications.push((title.to_owned(), text.to_owned()));
    }
}

impl Opener for FakeBackend {
    fn open(&self, target: &str) -> Result<()> {
        let mut world = self.world();
        world.check()?;
        world.opened_targets.push(target.to_owned());
        Ok(())
    }
}

impl Clipboard for FakeBackend {
    fn copy(&self, text: &str) -> Result<()> {
        let mut world = self.world();
        world.check()?;
        world.clipboard = Some(text.to_owned());
        Ok(())
    }

    fn paste(&self) -> Option<String> {
        self.world().clipboard.clone()
    }
}

impl CallHandler for FakeBackend {
    fn incoming(&self, _contact: ContactId, name: &str, _video: bool) {
        self.world().calls.push(name.to_owned());
    }

    fn available(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::super::ids;
    use super::*;

    #[test]
    fn the_fixed_clock_starts_at_noon_of_the_seeded_day() {
        assert_eq!(super::super::rfc3339(seed::FIXED_NOW).0, "2026-12-21T12:00:00Z");
    }

    #[test]
    fn link_names() {
        assert_eq!(link_name(ids::CONTACT_LINK).as_deref(), Some("Zoe"));
        assert_eq!(link_name(ids::GROUP_LINK).as_deref(), Some("Gardening"));
        assert_eq!(link_name("https://simplex.chat/x"), None);
    }

    #[test]
    fn pages_are_cut_from_the_right_place() {
        let backend = FakeBackend::seeded();
        let all = backend.messages(ids::BOB);
        assert_eq!(all.len(), seed::BOB_HISTORY);
        let latest = ChatRepository::messages(&backend, ids::BOB, Page::Latest { count: 50 }).unwrap();
        assert_eq!(latest.last(), all.last());
        let before = ChatRepository::messages(&backend, ids::BOB, Page::Before { id: latest[0].id, count: 50 }).unwrap();
        assert_eq!(before.len(), 50);
        assert_eq!(before.last().unwrap().id, all[69].id);
        let after = ChatRepository::messages(&backend, ids::BOB, Page::After { id: all[0].id, count: 3 }).unwrap();
        assert_eq!(after[0].id, all[1].id);
        let around = ChatRepository::messages(&backend, ids::BOB, Page::Around { id: all[60].id, count: 10 }).unwrap();
        assert!(around.len() == 10 && around.iter().any(|m| m.id == all[60].id));
    }
}
