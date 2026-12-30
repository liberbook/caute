//! The gateway object: one open chat core and what has to be remembered
//! between calls. The port traits are implemented on it in the sibling modules.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, RwLock, Weak};
use std::thread::JoinHandle;

use caute_application::events::DomainEvent;
use caute_application::ports::{
    ChatOpening, ChatPreferences, ChatRepository, Connections, Console, Contacts, CoreControl, DataReset, Database, EventStream, FileTransfers,
    GroupLinks, GroupMembers, Groups, LocalFiles, Markdown, MessageLifetimes, Messaging, NetworkControl,
    PreparedConnections, Privacy, ProfileControl, ProfileEditor, Profiles, ReactionDetails, Reports, Servers, Session, TagEditor,
};
use caute_application::{AppError, Result};
use caute_domain::{Chat, ChatRef};
use caute_ffi::{Core, Runtime};
use caute_wire::commands;
use caute_wire::model as wire;
use caute_wire::responses::Response;
use caute_wire::{ChatError, Reply};

use caute_application::ports::ConsoleKind;

use crate::config::{Folders, GatewayConfig};
use crate::console::Recorder;
use crate::errors;
use crate::map;
use crate::map::event::Outcome;
use crate::network::NetworkConfig;

/// What the gateway remembers between calls.
#[derive(Debug, Default)]
struct Memory {
    /// The active profile; events about other profiles are not shown.
    active_user: Option<i64>,
    /// Events ready for the application, ahead of the core's own, each with
    /// the profile it belongs to.
    pending: VecDeque<Queued>,
    /// The profiles as last listed or changed, for notifications about profiles that
    /// are not active.
    profiles: HashMap<i64, caute_domain::Profile>,
    /// The chats the application has been told about.
    shown: HashSet<ChatRef>,
    /// Messaging servers seen so far, and whether each is connected.
    hosts: BTreeMap<String, bool>,
    /// Contact requests the core keeps as contact chats: request id to
    /// contact id, so the first message of a request can be read.
    requests: HashMap<i64, i64>,
}

/// An event waiting for the application.
///
/// `owner` is the profile the event is about (`None`: the whole program, like
/// the network state). The active profile can change between the moment an
/// event is queued and the moment it is handed out, so the owner is checked
/// again on the way out, under the same lock as the active profile: an event
/// of a profile that is no longer active never leaves the queue. This matters
/// most for hidden profiles, whose chats must not show up after a switch.
#[derive(Debug)]
pub(crate) struct Queued {
    pub(crate) owner: Option<i64>,
    pub(crate) event: DomainEvent,
}

/// The thread that takes the core's events.
#[derive(Debug)]
struct Receiver {
    stop: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

/// The next event for the application. Events of a profile that is not the
/// active one (any more) are dropped here, under the lock that also guards
/// the active profile.
fn pop(memory: &mut Memory) -> Option<Queued> {
    while let Some(queued) = memory.pending.pop_front() {
        if queued.owner.is_none() || queued.owner == memory.active_user {
            return Some(queued);
        }
    }
    None
}

/// A chat whose row is to be read, with the profile it belongs to.
pub(crate) type Row = (Option<i64>, wire::ChatInfo);

/// The application's ports, implemented on the SimpleX chat core.
///
/// One value serves all of them; share it as an `Arc`:
///
/// ```no_run
/// # use caute_gateway::{CoreGateway, GatewayConfig};
/// let gateway = CoreGateway::new(GatewayConfig::new("/path/to/data"));
/// let ports = gateway.ports();
/// // ports.session, ports.events, ports.chats, ... go into `caute_application::Ports`.
/// ```
#[derive(Debug)]
pub struct CoreGateway {
    pub(crate) config: GatewayConfig,
    pub(crate) folders: Folders,
    core: RwLock<Option<Arc<Core>>>,
    memory: Mutex<Memory>,
    /// Signalled when something is queued or the database opens or closes,
    /// so that [`EventStream::next`] sleeps instead of polling.
    wake: Condvar,
    /// The thread that waits for the core's events while the database is open.
    receiver: Mutex<Option<Receiver>>,
    /// The gateway itself, for the receiving thread.
    this: Weak<CoreGateway>,
    pub(crate) recorder: Recorder,
    /// Settings that can change while the program runs; they start from the
    /// configuration.
    encrypt_local_files: AtomicBool,
    auto_receive_media: AtomicBool,
    network: Mutex<Option<NetworkConfig>>,
}

/// The gateway as each of the ports it implements.
#[derive(Clone)]
pub struct CorePorts {
    pub chat_preferences: Arc<dyn ChatPreferences>,
    pub lifetimes: Arc<dyn MessageLifetimes>,
    pub members: Arc<dyn GroupMembers>,
    pub reactions: Arc<dyn ReactionDetails>,
    pub group_links: Arc<dyn GroupLinks>,
    pub tag_editor: Arc<dyn TagEditor>,
    pub prepared: Arc<dyn PreparedConnections>,
    pub network: Arc<dyn NetworkControl>,
    pub servers: Arc<dyn Servers>,
    pub database: Arc<dyn Database>,
    pub control: Arc<dyn CoreControl>,
    pub privacy: Arc<dyn Privacy>,
    pub own_profile: Arc<dyn ProfileEditor>,
    pub console: Arc<dyn Console>,
    pub session: Arc<dyn Session>,
    pub events: Arc<dyn EventStream>,
    pub profiles: Arc<dyn Profiles>,
    pub chats: Arc<dyn ChatRepository>,
    pub messaging: Arc<dyn Messaging>,
    pub transfers: Arc<dyn FileTransfers>,
    pub local_files: Arc<dyn LocalFiles>,
    pub markdown: Arc<dyn Markdown>,
    pub connections: Arc<dyn Connections>,
    pub contacts: Arc<dyn Contacts>,
    pub groups: Arc<dyn Groups>,
    pub reports: Arc<dyn Reports>,
    pub opening: Arc<dyn ChatOpening>,
    pub profile_control: Arc<dyn ProfileControl>,
    pub reset: Arc<dyn DataReset>,
}

impl std::fmt::Debug for CorePorts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CorePorts").finish_non_exhaustive()
    }
}

impl CoreGateway {
    /// Prepares a gateway. Nothing is loaded or opened until
    /// [`Session::open`] is called (or markdown is parsed).
    pub fn new(config: GatewayConfig) -> Arc<Self> {
        let folders = Folders::of(&config.data_dir);
        Arc::new_cyclic(|this| Self {
            wake: Condvar::new(),
            receiver: Mutex::new(None),
            this: this.clone(),
            recorder: Recorder::new(config.record_console),
            encrypt_local_files: AtomicBool::new(config.encrypt_local_files),
            auto_receive_media: AtomicBool::new(config.auto_receive_media),
            network: Mutex::new(config.network.clone()),
            config,
            folders,
            core: RwLock::new(None),
            memory: Mutex::new(Memory::default()),
        })
    }

    /// This gateway as every port it implements.
    pub fn ports(self: &Arc<Self>) -> CorePorts {
        CorePorts {
            chat_preferences: self.clone(),
            lifetimes: self.clone(),
            members: self.clone(),
            reactions: self.clone(),
            group_links: self.clone(),
            tag_editor: self.clone(),
            prepared: self.clone(),
            network: self.clone(),
            servers: self.clone(),
            database: self.clone(),
            control: self.clone(),
            privacy: self.clone(),
            own_profile: self.clone(),
            console: self.clone(),
            session: self.clone(),
            events: self.clone(),
            profiles: self.clone(),
            chats: self.clone(),
            messaging: self.clone(),
            transfers: self.clone(),
            local_files: self.clone(),
            markdown: self.clone(),
            connections: self.clone(),
            contacts: self.clone(),
            groups: self.clone(),
            reports: self.clone(),
            opening: self.clone(),
            profile_control: self.clone(),
            reset: self.clone(),
        }
    }

    pub fn config(&self) -> &GatewayConfig {
        &self.config
    }

    // ---- the core

    /// The loaded library; loads it on first use.
    pub(crate) fn runtime(&self) -> Result<&'static Runtime> {
        Runtime::load(&self.config.core_lib, &self.config.rts).map_err(|error| errors::ffi_error(&error))
    }

    pub(crate) fn core(&self) -> Result<Arc<Core>> {
        self.core
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
            .ok_or_else(|| AppError::Core("The chat database is not open.".to_owned()))
    }

    pub(crate) fn is_open(&self) -> bool {
        self.core.read().unwrap_or_else(|poisoned| poisoned.into_inner()).is_some()
    }

    /// Puts a core into the slot or takes it out. The receiving thread of
    /// the old core is stopped first (it may be waiting in the core), and one
    /// is started for the new core.
    pub(crate) fn set_core(&self, core: Option<Core>) -> Option<Arc<Core>> {
        self.stop_receiver();
        let core = core.map(Arc::new);
        let old = {
            let mut slot = self.core.write().unwrap_or_else(|poisoned| poisoned.into_inner());
            std::mem::replace(&mut *slot, core.clone())
        };
        if let Some(core) = core {
            self.start_receiver(core);
        }
        // Taking the lock orders this after a waiter's look at the slot.
        drop(self.memory());
        self.wake.notify_all();
        old
    }

    /// Sends a command and returns the answer as text.
    pub(crate) fn send_raw(&self, command: &str) -> Result<String> {
        // The slot stays read-locked while the core works on the command, so
        // that closing the database (which takes the slot for writing) waits
        // for commands in flight instead of pulling the store from under
        // them. Commands still run side by side: readers share the lock.
        let slot = self.core.read().unwrap_or_else(|poisoned| poisoned.into_inner());
        let core = slot.as_ref().ok_or_else(|| AppError::Core("The chat database is not open.".to_owned()))?;
        self.recorder.note(ConsoleKind::Command, command);
        let answer = core.send(command).map_err(|error| errors::ffi_error(&error))?;
        self.recorder.note(ConsoleKind::Response, &answer);
        Ok(answer)
    }

    /// Sends a command; the core's refusal is the inner error, for callers
    /// that treat some refusals as an answer.
    pub(crate) fn ask(&self, command: &str) -> Result<std::result::Result<Response, ChatError>> {
        let answer = self.send_raw(command)?;
        match caute_wire::decode(&answer).map_err(|error| errors::decode_error(&error))? {
            Reply::Result { response, .. } => Ok(Ok(*response)),
            Reply::Error(error) => Ok(Err(error)),
        }
    }

    /// Sends a command; any refusal is an error.
    pub(crate) fn request(&self, command: &str) -> Result<Response> {
        self.ask(command)?.map_err(|error| errors::chat_error(&error))
    }

    /// Sends a command and returns its result as plain JSON, for the answers
    /// of which only a few fields are read. The core's refusal is the inner
    /// error, for callers that treat some refusals as an answer.
    pub(crate) fn ask_value(&self, command: &str) -> Result<std::result::Result<serde_json::Value, ChatError>> {
        let answer = self.send_raw(command)?;
        let mut envelope: serde_json::Value =
            caute_wire::parse(&answer).map_err(|error| AppError::Core(format!("unreadable answer from the chat core: {error}")))?;
        if let Some(result) = envelope.get_mut("result") {
            return Ok(Ok(result.take()));
        }
        match envelope.get_mut("error") {
            Some(error) => Ok(Err(ChatError::from_raw(error.take()))),
            None => Err(AppError::Core("The chat core gave neither a result nor an error.".to_owned())),
        }
    }

    /// The same, with any refusal as an error.
    pub(crate) fn value(&self, command: &str) -> Result<serde_json::Value> {
        self.ask_value(command)?.map_err(|error| errors::chat_error(&error))
    }

    /// Announces what a result read as plain JSON means for the chat list
    /// and the open chat, when it is of a kind the typed decoder knows.
    pub(crate) fn announce_value(&self, result: &serde_json::Value) {
        if let Ok(response) = serde_json::from_value::<Response>(result.clone()) {
            self.announce_response(response);
        }
    }

    // ---- settings that change at run time

    pub(crate) fn encrypts_local_files(&self) -> bool {
        self.encrypt_local_files.load(Ordering::Relaxed)
    }

    pub(crate) fn set_encrypts_local_files(&self, on: bool) {
        self.encrypt_local_files.store(on, Ordering::Relaxed);
    }

    pub(crate) fn auto_receives_media(&self) -> bool {
        self.auto_receive_media.load(Ordering::Relaxed)
    }

    pub(crate) fn set_auto_receives_media(&self, on: bool) {
        self.auto_receive_media.store(on, Ordering::Relaxed);
    }

    /// The network settings in force: those of the configuration, or what
    /// was applied since. `None` leaves the core's defaults.
    pub fn network_config(&self) -> Option<NetworkConfig> {
        self.network.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }

    pub(crate) fn set_network_config(&self, config: NetworkConfig) {
        *self.network.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(config);
    }

    /// Sends a command that is answered with a plain acknowledgement.
    pub(crate) fn perform(&self, command: &str) -> Result<()> {
        self.request(command).map(|_| ())
    }

    // ---- memory

    fn memory(&self) -> MutexGuard<'_, Memory> {
        self.memory.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(crate) fn active_user(&self) -> Option<i64> {
        self.memory().active_user
    }

    /// Makes another profile the active one. What was queued for the
    /// previous profile is dropped at once, and the chats it showed are
    /// forgotten.
    pub(crate) fn set_active_user(&self, user: Option<i64>) {
        let mut memory = self.memory();
        if memory.active_user == user {
            return;
        }
        memory.active_user = user;
        memory.shown.clear();
        memory.pending.retain(|queued| queued.owner.is_none() || queued.owner == user);
    }

    /// Notes the profiles as the core listed them.
    pub(crate) fn remember_profiles(&self, profiles: &[caute_domain::Profile]) {
        self.memory().profiles = profiles.iter().map(|profile| (profile.id.0, profile.clone())).collect();
    }

    /// Notes one profile as the core has it after a change.
    pub(crate) fn remember_profile(&self, profile: &caute_domain::Profile) {
        self.memory().profiles.insert(profile.id.0, profile.clone());
    }

    /// A profile as last listed or changed.
    pub(crate) fn known_profile(&self, user: i64) -> Option<caute_domain::Profile> {
        self.memory().profiles.get(&user).cloned()
    }

    /// The application now shows exactly these chats.
    pub(crate) fn remember_shown(&self, chats: &[Chat]) {
        self.memory().shown = chats.iter().map(|chat| chat.chat).collect();
    }

    /// Notes which contact chats stand for contact requests.
    pub(crate) fn remember_requests(&self, chats: &[wire::Chat]) {
        let mut memory = self.memory();
        for chat in chats {
            if let wire::ChatInfo::Direct { contact } = &chat.chat_info {
                if let Some(request) = contact.contact_request_id {
                    memory.requests.insert(request, contact.contact_id);
                }
            }
        }
    }

    /// The contact chat behind a contact request, when the core keeps one.
    pub(crate) fn request_contact(&self, request: i64) -> Option<i64> {
        self.memory().requests.get(&request).copied()
    }

    pub(crate) fn forget_session(&self) {
        *self.memory() = Memory::default();
    }

    /// The next event for the application. Events of a profile that is not
    /// the active one (any more) are dropped here.
    #[cfg(test)]
    pub(crate) fn next_pending(&self) -> Option<DomainEvent> {
        pop(&mut self.memory()).map(|queued| queued.event)
    }

    /// Waits up to `timeout` for the next event. Returns `None` at the end
    /// of the time, and also earlier when woken without an event (the
    /// database was closed, say): the caller simply asks again.
    pub(crate) fn wait_pending(&self, timeout: std::time::Duration) -> Option<Queued> {
        let mut memory = self.memory();
        if let Some(event) = pop(&mut memory) {
            return Some(event);
        }
        let (mut memory, _) = self.wake.wait_timeout(memory, timeout).unwrap_or_else(|poisoned| poisoned.into_inner());
        pop(&mut memory)
    }

    /// Queues an event of no profile in particular (the whole program).
    pub(crate) fn queue_global(&self, event: DomainEvent) {
        self.memory().pending.push_back(Queued { owner: None, event });
        self.wake.notify_all();
    }

    fn start_receiver(&self, core: Arc<Core>) {
        let Some(gateway) = self.this.upgrade() else { return };
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let thread = std::thread::Builder::new()
            .name("caute-core-events".to_owned())
            .spawn(move || gateway.receive_events(&core, &stopped));
        if let Ok(thread) = thread {
            *self.receiver.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(Receiver { stop, thread });
        }
    }

    fn stop_receiver(&self) {
        let receiver = self.receiver.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take();
        if let Some(receiver) = receiver {
            receiver.stop.store(true, Ordering::SeqCst);
            // The thread itself may be the caller (a command it sent closed
            // the database); it then ends on its own.
            if receiver.thread.thread().id() != std::thread::current().id() {
                // Wake the thread now instead of when its wait runs out: the
                // core puts a debug event straight into the queue it waits on.
                if let Some(core) = self.core.read().unwrap_or_else(|poisoned| poisoned.into_inner()).clone() {
                    let _ = core.send(r#"/debug event {"type":"chatSuspended"}"#);
                }
                let _ = receiver.thread.join();
            }
        }
    }

    /// Hands the consequences of a response or event to the application,
    /// through the event stream. They belong to the active profile.
    pub(crate) fn announce(&self, outcomes: Vec<Outcome>) {
        let mut rows = Vec::new();
        let owner = self.active_user();
        self.announce_except_rows(owner, outcomes, &mut rows);
        self.announce_rows(rows);
    }

    /// Announces what a response means beyond its direct answer.
    pub(crate) fn announce_response(&self, response: Response) {
        self.announce(map::event::translate(response));
    }

    /// Announces everything that needs no look at the database; the chats
    /// whose rows have to be read are collected in `rows` for later.
    ///
    /// `owner` is the profile the outcomes are about; the network state
    /// belongs to no profile.
    pub(crate) fn announce_except_rows(&self, owner: Option<i64>, outcomes: Vec<Outcome>, rows: &mut Vec<Row>) {
        for outcome in outcomes {
            let mut memory = self.memory();
            // What the application shows is the active profile's; another
            // profile's chats are neither shown nor remembered as shown.
            let current = owner.is_none() || owner == memory.active_user;
            let queue = |memory: &mut Memory, event| memory.pending.push_back(Queued { owner, event });
            match outcome {
                Outcome::Event(event) => {
                    if let DomainEvent::ChatRemoved { chat, .. } = &event {
                        if current {
                            memory.shown.remove(chat);
                        }
                    }
                    queue(&mut memory, event);
                }
                Outcome::Messages { info, chat, messages } => {
                    if current && memory.shown.contains(&chat) {
                        queue(&mut memory, DomainEvent::MessagesAdded { chat, messages });
                    } else {
                        // A chat the application does not show yet: its row,
                        // read from the database, has these messages already.
                        rows.push((owner, *info));
                    }
                }
                Outcome::ChatRow(info) => rows.push((owner, *info)),
                Outcome::Replaced { old, new } => {
                    if current && memory.shown.remove(&old) {
                        queue(&mut memory, DomainEvent::ChatRemoved { chat: old, replaced_by: Some(new) });
                    }
                }
                Outcome::Host { host, connected } => {
                    memory.hosts.insert(host, connected);
                    let connected = memory.hosts.values().filter(|connected| **connected).count();
                    let total = memory.hosts.len();
                    let event = DomainEvent::Network { connected: connected as u32, total: total as u32 };
                    memory.pending.push_back(Queued { owner: None, event });
                }
            }
        }
        self.wake.notify_all();
    }

    /// Reads the rows of these chats and announces them, each chat once.
    /// Rows of a profile that is not active (any more) are not read: the
    /// query would ask the active profile's chats.
    pub(crate) fn announce_rows(&self, rows: Vec<Row>) {
        let mut latest: Vec<(ChatRef, Row)> = Vec::new();
        for row in rows {
            let Some(chat) = map::chat::chat_ref(&row.1) else { continue };
            match latest.iter_mut().find(|(known, (owner, _))| *known == chat && *owner == row.0) {
                Some(entry) => entry.1 = row,
                None => latest.push((chat, row)),
            }
        }
        for (_, (owner, info)) in latest {
            if owner.is_some() && owner != self.active_user() {
                continue;
            }
            let Some(chat) = self.chat_row(&info) else { continue };
            let mut memory = self.memory();
            if owner.is_none() || owner == memory.active_user {
                memory.shown.insert(chat.chat);
                memory.pending.push_back(Queued { owner, event: DomainEvent::ChatChanged(chat) });
            }
        }
        self.wake.notify_all();
    }

    /// The row of a chat as the database has it now.
    ///
    /// An event carries the chat but not its counters or last message, and the
    /// application replaces the whole row, so the row is read again. The core
    /// has no query for one row of the chat list, but it has one for the rows
    /// that changed after a given moment; the chat is among the first of those.
    /// When the row cannot be read it is built from the event alone.
    fn chat_row(&self, info: &wire::ChatInfo) -> Option<Chat> {
        let reference = map::chat::chat_ref(info)?;
        if let (wire::ChatInfo::Direct { contact }, Some(request)) = (info, match info {
            wire::ChatInfo::Direct { contact } => contact.contact_request_id,
            _ => None,
        }) {
            self.memory().requests.insert(request, contact.contact_id);
        }
        // Only conversations have counters and messages worth reading.
        let stored = reference.is_conversation().then(|| self.stored_row(info, reference)).flatten();
        stored.or_else(|| map::chat::chat_from_info(info))
    }

    fn stored_row(&self, info: &wire::ChatInfo, reference: ChatRef) -> Option<Chat> {
        const WINDOW: u32 = 50;
        let user = self.active_user()?;
        let since = map::time::second_before(map::chat::chat_time(info)?)?;
        match self.request(&commands::get_chats_after(user, &since, WINDOW)).ok()? {
            Response::ApiChats { chats } => chats.iter().filter_map(map::chat::chat).find(|chat| chat.chat == reference),
            _ => None,
        }
    }
}

/// The chat a command needs, or the reason it cannot be addressed.
pub(crate) fn addressable(chat: ChatRef) -> Result<commands::ChatRef> {
    map::chat::command_ref(chat)
        .ok_or_else(|| AppError::NotAllowed("A contact request has to be accepted or rejected first.".to_owned()))
}

pub(crate) fn conversation(chat: ChatRef) -> Result<commands::ChatRef> {
    if chat.is_conversation() {
        addressable(chat)
    } else {
        Err(AppError::NotAllowed("This chat has no messages yet.".to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::GatewayConfig;
    use caute_domain::ContactId;

    fn gateway() -> Arc<CoreGateway> {
        CoreGateway::new(GatewayConfig::new("/nonexistent/caute-gateway-queue-test"))
    }

    fn read(chat: i64) -> Outcome {
        Outcome::Event(DomainEvent::ChatRead(ChatRef::Direct(ContactId(chat))))
    }

    fn drain(gateway: &CoreGateway) -> Vec<DomainEvent> {
        std::iter::from_fn(|| gateway.next_pending()).collect()
    }

    #[test]
    fn a_profile_switch_drops_what_was_queued_for_the_previous_profile() {
        let gateway = gateway();
        gateway.set_active_user(Some(1));
        let mut rows = Vec::new();
        gateway.announce_except_rows(Some(1), vec![read(10)], &mut rows);
        gateway.announce_except_rows(None, vec![Outcome::Host { host: "smp".into(), connected: true }], &mut rows);
        gateway.announce_except_rows(Some(1), vec![read(11)], &mut rows);
        gateway.set_active_user(Some(2));
        assert_eq!(drain(&gateway), [DomainEvent::Network { connected: 1, total: 1 }]);
    }

    // review app-4
    #[test]
    fn an_event_is_handed_out_with_the_profile_it_is_about() {
        let gateway = gateway();
        gateway.set_active_user(Some(1));
        let mut rows = Vec::new();
        gateway.announce_except_rows(Some(1), vec![read(10)], &mut rows);
        gateway.queue_global(DomainEvent::Network { connected: 1, total: 1 });
        let next = || EventStream::next(&*gateway, std::time::Duration::ZERO).unwrap().unwrap().profile;
        assert_eq!((next(), next()), (Some(caute_domain::ProfileId(1)), None));
    }

    #[test]
    fn an_event_checked_against_the_old_profile_is_dropped_when_handed_out() {
        // The event pump checked the event while profile 1 was active and
        // queues it only after the switch to profile 2.
        let gateway = gateway();
        gateway.set_active_user(Some(1));
        gateway.set_active_user(Some(2));
        let mut rows = Vec::new();
        gateway.announce_except_rows(Some(1), vec![read(10)], &mut rows);
        gateway.announce_except_rows(Some(2), vec![read(20)], &mut rows);
        assert_eq!(drain(&gateway), [DomainEvent::ChatRead(ChatRef::Direct(ContactId(20)))]);
        // Rows of the old profile are not read (or guessed) for the new one.
        assert!(rows.iter().all(|(owner, _)| owner.is_some()));
        gateway.announce_rows(rows);
        assert!(drain(&gateway).is_empty());
    }

    #[test]
    fn a_chat_of_another_profile_is_never_remembered_as_shown() {
        let gateway = gateway();
        gateway.set_active_user(Some(2));
        let chat = ChatRef::Direct(ContactId(10));
        gateway.memory().shown.insert(chat);
        gateway.set_active_user(Some(1));
        assert!(gateway.memory().shown.is_empty(), "the chats of the previous profile are forgotten");
    }
}
