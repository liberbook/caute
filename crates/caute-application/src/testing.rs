//! An in-memory stand-in for the chat core and the platform, for tests and
//! for running a front end without any real data (`--demo`).
//!
//! [`FakeBackend`] implements every port. It keeps profiles, chats, messages
//! and members in memory and behaves believably: sending appends, files move
//! through their states by events, links can be planned and used. Events reach
//! the application through a queue that tests and demos can also push into.

mod reports;
mod markdown;
mod settings;
mod folders;
mod ports;
mod scripts;
mod seed;
mod spelling;

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use caute_domain::{
    Chat, ChatKind, ChatRef, ChatStats, ConnectionId, ContactId, Content, Delivery, FileId, FileTransfer,
    FormattedText, GroupId, Member, Message, MessageId, NotificationMode, Profile, ProfileId, Reaction, ReactionCount,
    Sender, Tag, Timestamp, TransferDirection, TransferState,
};

use crate::events::{DomainEvent, Occurrence};
use crate::ports::{Address, ContactDetails, GroupDetails};
use crate::{AppError, Ports, Result};

pub use markdown::parse as parse_markdown;

/// The chats of the seeded data, by name, so tests need no magic numbers.
pub mod ids {
    use caute_domain::{ChatRef, ConnectionId, ContactId, GroupId, ProfileId};

    pub const ALICE: ProfileId = ProfileId(1);
    pub const WORK: ProfileId = ProfileId(2);
    /// A hidden profile; its password is [`HIDDEN_PASSWORD`].
    pub const HIDDEN: ProfileId = ProfileId(3);
    pub const HIDDEN_PASSWORD: &str = "hidden";

    /// A contact with a long history (several pages) and every kind of message.
    pub const BOB: ChatRef = ChatRef::Direct(ContactId(1));
    pub const CAROL: ChatRef = ChatRef::Direct(ContactId(2));
    /// A contact whose connection is not ready yet.
    pub const MALLORY: ChatRef = ChatRef::Direct(ContactId(3));
    /// A group where the user is an admin.
    pub const RUST: ChatRef = ChatRef::Group(GroupId(1));
    /// A group where the user is an observer and cannot write.
    pub const NEWS: ChatRef = ChatRef::Group(GroupId(2));
    /// A group the user has left.
    pub const OLD: ChatRef = ChatRef::Group(GroupId(3));
    pub const NOTES: ChatRef = ChatRef::Notes(1);
    pub const REQUEST: ChatRef = ChatRef::Request(1);
    pub const PENDING: ChatRef = ChatRef::Connection(ConnectionId(1));

    /// A link [`crate::ports::Connections::plan`] reports as a new contact.
    pub const CONTACT_LINK: &str = "https://simplex.chat/invitation#/?v=2-7&smp=smp%3A%2F%2Fzoe";
    /// A link reported as a group to join.
    pub const GROUP_LINK: &str = "https://simplex.chat/contact#/?v=2-7&data=group%3Agardening";
    /// A short link that shows its owner (Dana) before connecting.
    pub const PREVIEW_LINK: &str = "https://simplex.chat/a#%2Fdana";
    /// A short group link that shows the group (Orchids).
    pub const PREVIEW_GROUP_LINK: &str = "https://simplex.chat/g#%2Forchids";
    /// A link of a contact the user already has (Bob).
    pub const KNOWN_LINK: &str = "https://simplex.chat/contact#/?v=2-7&smp=smp%3A%2F%2Fbob";
}

pub(crate) struct FakeProfile {
    pub profile: Profile,
    pub password: Option<String>,
}

pub(crate) struct FakeChat {
    pub owner: ProfileId,
    pub chat: Chat,
    pub messages: Vec<Message>,
}

pub(crate) struct FakeContact {
    pub details: ContactDetails,
    pub code: String,
}

enum Clock {
    /// Starts at a fixed moment and moves a second per reading.
    Fixed(i64),
    System,
}

/// The event as the real gateway hands it out: with the profile it is about,
/// unless it concerns the whole program.
fn occurrence(profile: Option<ProfileId>, event: DomainEvent) -> Occurrence {
    let program_wide = matches!(
        event,
        DomainEvent::Network { .. } | DomainEvent::Problem(_) | DomainEvent::IncomingCall { .. } | DomainEvent::ProfileMessages { .. }
    );
    Occurrence { profile: profile.filter(|_| !program_wide), event }
}

/// Something that will turn into events when its time comes. Resolved against
/// the data as it is then, so a late step never brings back an old message.
enum Queued {
    Event(Box<DomainEvent>),
    Delivered { chat: ChatRef, message: MessageId },
    FileStep { chat: ChatRef, message: MessageId, percent: u64 },
    Connected { connection: ConnectionId, name: String },
}

#[derive(Default)]
struct Queue {
    /// When, in which order, for which profile, what.
    waiting: Vec<(Instant, u64, Option<ProfileId>, Queued)>,
    seq: u64,
}

pub(crate) struct World {
    passphrase: String,
    upgrade: Option<String>,
    open_failure: Option<String>,
    stored_passphrase: Option<String>,
    /// The stored passphrase is one the user was never told.
    random_passphrase: bool,
    held_by: Option<String>,
    guard_held: bool,
    opened: bool,
    started: bool,
    clock: Clock,
    step: Duration,
    /// How many calls still go well, and the error of the one after them.
    fail_after: Option<(u32, AppError)>,
    next_id: i64,
    pub(crate) profiles: Vec<FakeProfile>,
    pub(crate) chats: Vec<FakeChat>,
    pub(crate) tags: Vec<(ProfileId, Tag)>,
    pub(crate) members: HashMap<GroupId, Vec<Member>>,
    pub(crate) groups: HashMap<GroupId, GroupDetails>,
    pub(crate) contacts: HashMap<ContactId, FakeContact>,
    pub(crate) addresses: HashMap<ProfileId, Address>,
    pub(crate) known_links: HashMap<String, ChatRef>,
    lifetimes: HashMap<Option<ChatRef>, Option<u64>>,
    preferences: HashMap<String, String>,
    clipboard: Option<String>,
    opened_targets: Vec<String>,
    notifications: Vec<(String, String)>,
    exports: Vec<(FileId, PathBuf)>,
    calls: Vec<String>,
    /// The bytes of seeded pictures, by local path.
    pub(crate) file_bytes: HashMap<String, Vec<u8>>,
    /// Files of which a decrypted copy is on disk now.
    pub(crate) decrypted: Vec<FileId>,
    /// Behind the settings and details ports.
    pub(crate) settings: settings::SettingsData,
    /// Behind the spelling ports.
    pub(crate) spelling: spelling::SpellingData,
    /// Behind the script ports.
    pub(crate) scripts: scripts::ScriptData,
    /// Behind the reports, chat-opening and reset ports.
    pub(crate) reports: reports::ReportData,
}

/// Seconds since 1970 as the core writes time (RFC 3339, UTC).
pub(crate) fn rfc3339(seconds: i64) -> Timestamp {
    // Days to a civil date, after Howard Hinnant's algorithm.
    let (days, rest) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    let z = days + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    Timestamp(format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    ))
}

impl World {
    fn empty(clock: Clock) -> Self {
        Self {
            passphrase: String::new(),
            upgrade: None,
            open_failure: None,
            stored_passphrase: None,
            random_passphrase: false,
            held_by: None,
            guard_held: false,
            opened: false,
            started: false,
            clock,
            step: Duration::ZERO,
            fail_after: None,
            next_id: 1000,
            profiles: Vec::new(),
            chats: Vec::new(),
            tags: Vec::new(),
            members: HashMap::new(),
            groups: HashMap::new(),
            contacts: HashMap::new(),
            addresses: HashMap::new(),
            known_links: HashMap::new(),
            lifetimes: HashMap::new(),
            preferences: HashMap::new(),
            clipboard: None,
            opened_targets: Vec::new(),
            notifications: Vec::new(),
            exports: Vec::new(),
            calls: Vec::new(),
            file_bytes: HashMap::new(),
            decrypted: Vec::new(),
            settings: settings::SettingsData::default(),
            reports: reports::ReportData::default(),
            spelling: spelling::SpellingData::default(),
            scripts: scripts::ScriptData::default(),
        }
    }

    /// Seconds since 1970 now, by this world's clock.
    pub(crate) fn seconds(&mut self) -> i64 {
        match &mut self.clock {
            Clock::Fixed(at) => {
                *at += 1;
                *at
            }
            Clock::System => SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64),
        }
    }

    pub(crate) fn now(&mut self) -> Timestamp {
        let seconds = self.seconds();
        rfc3339(seconds)
    }

    pub(crate) fn id(&mut self) -> i64 {
        self.next_id += 1;
        self.next_id
    }

    /// Fails once when a test asked for it with [`FakeBackend::fail_next`].
    pub(crate) fn check(&mut self) -> Result<()> {
        if self.settings.store_closed {
            return Err(AppError::Core("The database is closed.".into()));
        }
        match self.fail_after.take() {
            None => Ok(()),
            Some((0, error)) => Err(error),
            Some((calls, error)) => {
                self.fail_after = Some((calls - 1, error));
                Ok(())
            }
        }
    }

    pub(crate) fn active(&self) -> Option<&Profile> {
        self.profiles.iter().map(|p| &p.profile).find(|p| p.active)
    }

    pub(crate) fn activate(&mut self, profile: ProfileId) {
        for entry in &mut self.profiles {
            entry.profile.active = entry.profile.id == profile;
        }
    }

    pub(crate) fn chat(&self, chat: ChatRef) -> Result<&FakeChat> {
        self.chats.iter().find(|c| c.chat.chat == chat).ok_or_else(|| AppError::NotFound("The chat".into()))
    }

    pub(crate) fn chat_mut(&mut self, chat: ChatRef) -> Result<&mut FakeChat> {
        self.chats.iter_mut().find(|c| c.chat.chat == chat).ok_or_else(|| AppError::NotFound("The chat".into()))
    }

    pub(crate) fn message_mut(&mut self, chat: ChatRef, id: MessageId) -> Result<&mut Message> {
        self.chat_mut(chat)?
            .messages
            .iter_mut()
            .find(|m| m.id == id)
            .ok_or_else(|| AppError::NotFound("The message".into()))
    }

    /// The chat and message a file belongs to.
    pub(crate) fn file_owner(&self, file: FileId) -> Result<(ChatRef, MessageId)> {
        self.chats
            .iter()
            .find_map(|c| {
                let message = c.messages.iter().find(|m| m.file.as_ref().is_some_and(|f| f.id == file))?;
                Some((c.chat.chat, message.id))
            })
            .ok_or_else(|| AppError::NotFound("The file".into()))
    }

    /// Adds a chat row for the given profile.
    pub(crate) fn add_chat(&mut self, owner: ProfileId, chat: ChatRef, kind: ChatKind, title: &str) -> &mut FakeChat {
        let updated_at = self.now();
        self.chats.push(FakeChat {
            owner,
            chat: Chat {
                image: None,
                chat,
                kind,
                title: title.to_owned(),
                last: None,
                stats: ChatStats::default(),
                updated_at,
                favorite: false,
                notifications: NotificationMode::All,
                tags: Vec::new(),
                business: false,
                prepared: false,
            },
            messages: Vec::new(),
        });
        self.chats.last_mut().expect("just pushed")
    }

    /// A message as the core would store it, not yet in any chat.
    pub(crate) fn new_message(&mut self, sender: Sender, text: &str, at: Timestamp) -> Message {
        let mine = sender == Sender::Me;
        Message {
            id: MessageId(self.id()),
            sender,
            ordered_at: at.clone(),
            sent_at: at,
            content: Content::Text,
            text: markdown::parse(text),
            delivery: if mine { Delivery::Sent } else { Delivery::Read },
            edited: false,
            deletion: None,
            quote: None,
            file: None,
            reactions: Vec::new(),
            disappears_after: None,
            forwarded: false,
            mentions_me: false,
            editable: mine,
            deletable_for_everyone: mine,
        }
    }

    /// Appends a message and keeps the chat row (preview, order, counters) in step.
    pub(crate) fn append(&mut self, chat: ChatRef, message: Message) -> Result<()> {
        let entry = self.chat_mut(chat)?;
        if message.is_unread() {
            entry.chat.stats.unread += 1;
            entry.chat.stats.unread_mentions += u32::from(message.mentions_me);
        }
        entry.chat.updated_at = message.sent_at.clone();
        entry.chat.last = Some(message.clone());
        entry.messages.push(message);
        Ok(())
    }

    /// Recomputes the preview after messages changed or went away.
    pub(crate) fn refresh(&mut self, chat: ChatRef) {
        if let Ok(entry) = self.chat_mut(chat) {
            entry.chat.last = entry.messages.last().cloned();
        }
    }

    /// The name shown as the author when a message is quoted.
    pub(crate) fn author(&self, chat: ChatRef, sender: &Sender) -> String {
        match sender {
            Sender::Me => self.active().map_or_else(|| "you".to_owned(), |p| p.display_name.clone()),
            Sender::Contact => self.chat(chat).map(|c| c.chat.title.clone()).unwrap_or_default(),
            Sender::Member { name, .. } => name.clone(),
        }
    }

    fn resolve(&mut self, queued: Queued) -> Vec<DomainEvent> {
        match queued {
            Queued::Event(event) => vec![*event],
            Queued::Delivered { chat, message } => match self.message_mut(chat, message) {
                Ok(found) if found.delivery == Delivery::Sent => {
                    found.delivery = Delivery::Delivered;
                    let message = found.clone();
                    self.refresh(chat);
                    vec![DomainEvent::MessageChanged { chat, message }]
                }
                _ => Vec::new(),
            },
            Queued::FileStep { chat, message, percent } => {
                let Ok(found) = self.message_mut(chat, message) else {
                    return Vec::new();
                };
                let Some(file) = found.file.as_mut().filter(|f| f.state != TransferState::Cancelled) else {
                    return Vec::new();
                };
                if percent >= 100 {
                    file.state = TransferState::Complete;
                    if file.direction == TransferDirection::Receiving {
                        file.local_path = Some(file.name.clone());
                    }
                    let message = found.clone();
                    self.refresh(chat);
                    vec![DomainEvent::MessageChanged { chat, message }]
                } else {
                    let state = TransferState::Running { done: file.size * percent / 100, total: file.size };
                    file.state = state.clone();
                    vec![DomainEvent::FileProgress { chat, message, file: file.id, state }]
                }
            }
            Queued::Connected { connection, name } => {
                let pending = ChatRef::Connection(connection);
                let Ok(owner) = self.chat(pending).map(|c| c.owner) else {
                    return Vec::new();
                };
                self.chats.retain(|c| c.chat.chat != pending);
                let contact = ContactId(self.id());
                let new = ChatRef::Direct(contact);
                self.contacts.insert(
                    contact,
                    FakeContact {
                        details: ContactDetails { display_name: name.clone(), ..ContactDetails::default() },
                        code: seed::security_code(contact.0),
                    },
                );
                let row = self.add_chat(owner, new, ChatKind::Direct { ready: true }, &name).chat.clone();
                vec![DomainEvent::ChatRemoved { chat: pending, replaced_by: Some(new) }, DomainEvent::ChatChanged(row)]
            }
        }
    }
}

struct Inner {
    world: Mutex<World>,
    queue: Mutex<Queue>,
    /// Events already worked out, waiting to be handed over.
    ready: Mutex<VecDeque<Occurrence>>,
    wake: Condvar,
}

/// The in-memory backend. Cheap to clone; all clones share the same data.
#[derive(Clone)]
pub struct FakeBackend {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for FakeBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakeBackend").finish_non_exhaustive()
    }
}

impl Default for FakeBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeBackend {
    fn from_world(world: World) -> Self {
        Self {
            inner: Arc::new(Inner {
                world: Mutex::new(world),
                queue: Mutex::new(Queue::default()),
                ready: Mutex::new(VecDeque::new()),
                wake: Condvar::new(),
            }),
        }
    }

    /// A fresh database: no passphrase, no profile, no chats.
    pub fn new() -> Self {
        Self::from_world(World::empty(Clock::Fixed(seed::FIXED_NOW)))
    }

    /// The data described in [`ids`], at a fixed time (2026-12-21 12:00 UTC),
    /// without a passphrase and with events delivered at once. For tests.
    pub fn seeded() -> Self {
        let mut world = World::empty(Clock::Fixed(seed::FIXED_NOW));
        world.settings.database_exists = true;
        seed::fill(&mut world, seed::FIXED_NOW);
        Self::from_world(world)
    }

    /// The same data ending at the current time, behind the passphrase
    /// `demo`, with transfers and deliveries taking a visible moment.
    pub fn demo() -> Self {
        let mut world = World::empty(Clock::System);
        world.settings.database_exists = true;
        let now = world.seconds();
        seed::fill(&mut world, now);
        seed::standard_conversation(&mut world, now);
        seed::reading_group(&mut world, now);
        world.passphrase = "demo".into();
        world.step = Duration::from_millis(700);
        Self::from_world(world).with_sample_scripts()
    }

    /// The database opens only with this passphrase.
    #[must_use]
    pub fn with_passphrase(self, passphrase: &str) -> Self {
        let mut world = self.world();
        world.passphrase = passphrase.to_owned();
        // A passphrase belongs to a database that exists.
        world.settings.database_exists = true;
        drop(world);
        self
    }

    /// The system keeps this passphrase for the user.
    #[must_use]
    pub fn with_stored_passphrase(self, passphrase: &str) -> Self {
        self.world().stored_passphrase = Some(passphrase.to_owned());
        self
    }

    /// The classic app gave the database this random passphrase and stored it.
    #[must_use]
    pub fn with_random_passphrase(self, passphrase: &str) -> Self {
        self.world().random_passphrase = true;
        self.with_passphrase(passphrase).with_stored_passphrase(passphrase)
    }

    /// The database needs an upgrade before it opens; `details` is what the user is shown.
    #[must_use]
    pub fn with_upgrade(self, details: &str) -> Self {
        self.world().upgrade = Some(details.to_owned());
        self
    }

    /// The database cannot be opened at all.
    #[must_use]
    pub fn with_open_failure(self, reason: &str) -> Self {
        self.world().open_failure = Some(reason.to_owned());
        self
    }

    /// Another program holds the data.
    #[must_use]
    pub fn held_by(self, program: &str) -> Self {
        self.world().held_by = Some(program.to_owned());
        self
    }

    /// How long one step of a transfer, a delivery or a connection takes.
    #[must_use]
    pub fn with_step(self, step: Duration) -> Self {
        self.world().step = step;
        self
    }

    /// Every port of the application, all served by this backend.
    pub fn ports(&self) -> Ports {
        let this = Arc::new(self.clone());
        Ports {
            session: this.clone(),
            events: this.clone(),
            profiles: this.clone(),
            chats: this.clone(),
            messaging: this.clone(),
            transfers: this.clone(),
            local_files: this.clone(),
            markdown: this.clone(),
            connections: this.clone(),
            contacts: this.clone(),
            groups: this.clone(),
            preferences: this.clone(),
            passphrases: this.clone(),
            guard: this.clone(),
            notifier: this.clone(),
            opener: this.clone(),
            clipboard: this.clone(),
            calls: this.clone(),
            chat_preferences: this.clone(),
            lifetimes: this.clone(),
            members: this.clone(),
            reactions: this.clone(),
            group_links: this.clone(),
            tag_editor: this.clone(),
            prepared: this.clone(),
            network: this.clone(),
            servers: this.clone(),
            database: this.clone(),
            control: this.clone(),
            privacy: this.clone(),
            own_profile: this.clone(),
            console: this.clone(),
            reports: this.clone(),
            opening: this.clone(),
            profile_control: this.clone(),
            reset: this.clone(),
            folders: this.clone(),
            dictionaries: this.clone(),
            system_languages: this.clone(),
            personal_words: this.clone(),
            script_folder: this.clone(),
            script_runner: this,
        }
    }

    pub(crate) fn world(&self) -> MutexGuard<'_, World> {
        self.inner.world.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn enqueue(&self, delay: Duration, queued: Queued) {
        let active = self.world().active().map(|profile| profile.id);
        let mut queue = self.inner.queue.lock().unwrap_or_else(|p| p.into_inner());
        queue.seq += 1;
        let entry = (Instant::now() + delay, queue.seq, active, queued);
        queue.waiting.push(entry);
        drop(queue);
        self.inner.wake.notify_all();
    }

    /// Queues work `steps` steps from now. A step is never shorter than a
    /// moment: the follow-up of a call (delivery, transfer progress) must
    /// reach the application after the caller has reported the call's own
    /// result, as it does with a real core.
    fn later(&self, steps: u32, queued: Queued) {
        let step = self.world().step.max(Duration::from_millis(15));
        self.enqueue(step * steps, queued);
    }

    /// Makes the event stream report `event` next.
    pub fn push(&self, event: DomainEvent) {
        self.enqueue(Duration::ZERO, Queued::Event(Box::new(event)));
    }

    /// Makes the event stream report `event` after `delay`.
    pub fn push_after(&self, delay: Duration, event: DomainEvent) {
        self.enqueue(delay, Queued::Event(Box::new(event)));
    }

    /// Everything queued, due or not, in order. For tests that feed the store
    /// themselves instead of running the event pump.
    pub fn drain(&self) -> Vec<DomainEvent> {
        let mut events: Vec<DomainEvent> =
            self.inner.ready.lock().unwrap_or_else(|p| p.into_inner()).drain(..).map(|o| o.event).collect();
        loop {
            let next = {
                let mut queue = self.inner.queue.lock().unwrap_or_else(|p| p.into_inner());
                let first = (0..queue.waiting.len()).min_by_key(|i| (queue.waiting[*i].0, queue.waiting[*i].1));
                first.map(|index| queue.waiting.remove(index).3)
            };
            match next {
                Some(queued) => events.extend(self.world().resolve(queued)),
                None => return events,
            }
        }
    }

    /// The next port call that can fail fails with `error`.
    pub fn fail_next(&self, error: AppError) {
        self.fail_after(0, error);
    }

    /// The next `calls` port calls that can fail go well; the one after them
    /// fails with `error`.
    pub fn fail_after(&self, calls: u32, error: AppError) {
        self.world().fail_after = Some((calls, error));
    }

    /// Someone writes to a chat: the message is stored and reported as an event.
    /// In a group the sender is its first member.
    pub fn receive_text(&self, chat: ChatRef, text: &str) -> Result<Message> {
        self.receive(chat, text, None)
    }

    /// Someone offers a file in a chat.
    pub fn receive_file(&self, chat: ChatRef, name: &str, size: u64) -> Result<Message> {
        self.receive(chat, "", Some((name, size)))
    }

    fn receive(&self, chat: ChatRef, text: &str, file: Option<(&str, u64)>) -> Result<Message> {
        let message = {
            let mut world = self.world();
            let sender = match chat {
                ChatRef::Group(group) => world
                    .members
                    .get(&group)
                    .and_then(|members| members.first())
                    .map(|m| Sender::Member { id: m.id, name: m.display_name.clone(), role: m.role })
                    .ok_or_else(|| AppError::NotFound("The member".into()))?,
                _ => Sender::Contact,
            };
            let at = world.now();
            let mut message = world.new_message(sender, text, at);
            message.delivery = Delivery::Unread;
            let me = world.active().map(|p| format!("@{}", p.display_name));
            message.mentions_me = me.is_some_and(|me| text.contains(&me));
            if let Some((name, size)) = file {
                message.content = Content::File;
                message.file = Some(FileTransfer {
                    id: FileId(world.id()),
                    name: name.to_owned(),
                    size,
                    direction: TransferDirection::Receiving,
                    state: TransferState::Offered,
                    local_path: None,
                    encryption: None,
                });
            }
            world.append(chat, message.clone())?;
            message
        };
        self.push(DomainEvent::MessagesAdded { chat, messages: vec![message.clone()] });
        Ok(message)
    }

    /// A message has this reaction `count` times now (0: not any more), the
    /// user's own among them when `mine`; reported as an event, as when a
    /// member reacts.
    pub fn set_reaction(&self, chat: ChatRef, message: MessageId, emoji: &str, count: u32, mine: bool) -> Result<()> {
        let changed = {
            let mut world = self.world();
            let found = world.message_mut(chat, message)?;
            let reaction = Reaction(emoji.to_owned());
            found.reactions.retain(|r| r.reaction != reaction);
            if count > 0 {
                found.reactions.push(ReactionCount { reaction, count, mine });
            }
            found.clone()
        };
        self.push(DomainEvent::MessageChanged { chat, message: changed });
        Ok(())
    }

    /// Who reacted is answered without the user from now on, as a core might.
    pub fn leave_the_user_out_of_reactors(&self) {
        self.world().settings.reactors_without_user = true;
    }

    /// The core is of this version from now on.
    pub fn set_core_version(&self, version: &str) {
        self.world().settings.core_version = version.to_owned();
    }

    // ---- what happened, for assertions

    /// How often it was asked who reacted.
    pub fn reactors_asked(&self) -> u32 {
        self.world().settings.reactors_asked
    }

    /// The chat row as the backend has it now.
    pub fn chat(&self, chat: ChatRef) -> Option<Chat> {
        self.world().chat(chat).ok().map(|c| c.chat.clone())
    }

    /// Every message of a chat, oldest first.
    pub fn messages(&self, chat: ChatRef) -> Vec<Message> {
        self.world().chat(chat).map(|c| c.messages.clone()).unwrap_or_default()
    }

    /// The plain text of the newest message of a chat.
    pub fn last_text(&self, chat: ChatRef) -> Option<String> {
        self.world().chat(chat).ok()?.messages.last().map(|m| m.text.to_plain())
    }

    /// What was opened in the system's programs.
    pub fn opened(&self) -> Vec<String> {
        self.world().opened_targets.clone()
    }

    /// Files saved for the user: which file, and where.
    pub fn exports(&self) -> Vec<(FileId, PathBuf)> {
        self.world().exports.clone()
    }

    pub fn notifications(&self) -> Vec<(String, String)> {
        self.world().notifications.clone()
    }

    pub fn clipboard_text(&self) -> Option<String> {
        self.world().clipboard.clone()
    }

    /// The files of which a decrypted copy is on disk now.
    pub fn decrypted_copies(&self) -> Vec<FileId> {
        self.world().decrypted.clone()
    }

    /// Names of the contacts that called.
    pub fn calls(&self) -> Vec<String> {
        self.world().calls.clone()
    }

    pub fn is_open(&self) -> bool {
        self.world().opened
    }

    /// The passphrase the database opens with now.
    pub fn passphrase(&self) -> String {
        self.world().passphrase.clone()
    }

    /// Archives written by exports, and the one last imported.
    pub fn archives(&self) -> (Vec<PathBuf>, Option<PathBuf>) {
        let world = self.world();
        (world.settings.exported.clone(), world.settings.imported.clone())
    }

    /// The database an import brings has this passphrase.
    #[must_use]
    pub fn with_import_passphrase(self, passphrase: &str) -> Self {
        self.world().settings.import_passphrase = Some(passphrase.to_owned());
        self
    }

    /// An import fails halfway, when the core has closed the databases.
    #[must_use]
    pub fn with_broken_import(self) -> Self {
        self.world().settings.import_breaks = true;
        self
    }

    pub fn is_started(&self) -> bool {
        self.world().started
    }

    pub fn guard_is_held(&self) -> bool {
        self.world().guard_held
    }

    /// The text the fake formats: enough of the core's markdown for tests.
    pub fn format(text: &str) -> FormattedText {
        markdown::parse(text)
    }
}
