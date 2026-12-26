//! The use cases wired to one set of ports.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::events::DomainEvent;
use crate::ports::{
    CallHandler, ChatOpening, ChatPreferences, ChatRepository, Clipboard, Connections, Console, Contacts, CoreControl, DataReset, Database, Folders,
    EventStream, FileTransfers, GroupLinks, GroupMembers, Groups, InstanceGuard, LocalFiles, Markdown,
    MessageLifetimes, Messaging, NetworkControl, Notifier, Opener, PassphraseSource, PreparedConnections,
    Preferences, Privacy, ProfileControl, ProfileEditor, Profiles, ReactionDetails, Reports, Servers, Session, TagEditor,
    DictionarySource, PersonalWords, ScriptFolder, ScriptListing, ScriptRunner, SystemLanguages,
};
use crate::notifications::Notification;
use crate::scripts::ScriptDesk;
use crate::spelling::desk::Tools;
use crate::spelling::{Answer, Limits, SpellingDesk};
use crate::state::Store;
use sx_domain::ProfileId;
use crate::usecases::{
    chats, database, files, groups, linking, members, messages, people, preferences, profiles, reports, session,
    settings,
};
use crate::{Result, Worker};

/// How long the event pump waits for an event at a time. An event stream
/// returns earlier when it has one or when the session stops, so this is only
/// how often an idle program looks at its stop flag otherwise.
const PUMP_WAIT: Duration = Duration::from_secs(5);

/// Every port the application needs. Built once, at the composition root.
#[derive(Clone)]
pub struct Ports {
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
    pub preferences: Arc<dyn Preferences>,
    pub passphrases: Arc<dyn PassphraseSource>,
    pub guard: Arc<dyn InstanceGuard>,
    pub notifier: Arc<dyn Notifier>,
    pub opener: Arc<dyn Opener>,
    pub clipboard: Arc<dyn Clipboard>,
    pub calls: Arc<dyn CallHandler>,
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
    pub reports: Arc<dyn Reports>,
    pub opening: Arc<dyn ChatOpening>,
    pub profile_control: Arc<dyn ProfileControl>,
    pub reset: Arc<dyn DataReset>,
    pub folders: Arc<dyn Folders>,
    pub dictionaries: Arc<dyn DictionarySource>,
    pub system_languages: Arc<dyn SystemLanguages>,
    pub personal_words: Arc<dyn PersonalWords>,
    pub script_folder: Arc<dyn ScriptFolder>,
    pub script_runner: Arc<dyn ScriptRunner>,
}

impl std::fmt::Debug for Ports {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ports").finish_non_exhaustive()
    }
}

/// The application: state, use cases and the threads that keep it moving.
///
/// Views call [`App::run`] with a closure that executes use cases; it runs on
/// the worker thread, and an error ends up as a notice in the state.
#[derive(Debug)]
pub struct App {
    ports: Ports,
    store: Arc<Store>,
    scripts: ScriptDesk,
    worker: Worker,
    pump: Mutex<Option<JoinHandle<()>>>,
    stopping: AtomicBool,
    /// The window or terminal has the user's attention; no notifications then.
    attended: AtomicBool,
    /// The database was opened with the classic app's random passphrase,
    /// which the user does not know.
    pub(crate) passphrase_unknown: AtomicBool,
    /// Held while a job runs and while an event is applied. The core can
    /// report a follow-up to a command (delivery, file progress) before the
    /// command's own result has been put into the state; applying the two
    /// out of order would lose the follow-up. Events therefore wait for the
    /// job in progress.
    turn: Mutex<()>,
}

impl App {
    pub fn new(ports: Ports) -> Arc<Self> {
        Arc::new(Self {
            scripts: ScriptDesk::new(Arc::clone(&ports.script_runner)),
            ports,
            store: Store::new(),
            worker: Worker::spawn("sx-worker"),
            pump: Mutex::new(None),
            stopping: AtomicBool::new(false),
            attended: AtomicBool::new(true),
            passphrase_unknown: AtomicBool::new(false),
            turn: Mutex::new(()),
        })
    }

    pub fn store(&self) -> &Arc<Store> {
        &self.store
    }

    /// The ports, for the use cases of this crate. Outside it, actions are
    /// use cases and questions go through [`App::queries`].
    pub(crate) fn ports(&self) -> &Ports {
        &self.ports
    }

    /// The ports themselves, for tests that set up or inspect the backend
    /// around the application. Not for front ends.
    #[cfg(feature = "testing")]
    pub fn ports_for_tests(&self) -> &Ports {
        &self.ports
    }

    /// The user's folders, for a file browser. Listing them blocks briefly;
    /// a front end may call it from its own thread.
    pub fn folders(&self) -> Arc<dyn Folders> {
        Arc::clone(&self.ports.folders)
    }

    /// A desk that checks words, for one text field. Nothing is loaded and no
    /// thread started before the first question; `reply` is called with each
    /// answer, on the desk's thread. Dropping the desk ends its threads.
    pub fn spelling(&self, reply: impl Fn(Answer) + Send + 'static) -> SpellingDesk {
        self.spelling_within(Limits::default(), reply)
    }

    /// [`App::spelling`] with other time limits (tests use short ones).
    pub fn spelling_within(&self, limits: Limits, reply: impl Fn(Answer) + Send + 'static) -> SpellingDesk {
        let tools = Tools {
            dictionaries: Arc::clone(&self.ports.dictionaries),
            languages: Arc::clone(&self.ports.system_languages),
            words: Arc::clone(&self.ports.personal_words),
        };
        SpellingDesk::new(tools, limits, reply)
    }

    /// Runs the user's scripts, one at a time. Threads exist only while one runs.
    pub fn scripts(&self) -> &ScriptDesk {
        &self.scripts
    }

    /// What is in the user's scripts folder now. Reads one small folder; a
    /// front end may call it from its own thread, as [`App::folders`].
    pub fn script_listing(&self) -> ScriptListing {
        self.ports.script_folder.list()
    }

    /// Shows the scripts folder to the user, making it when it is missing.
    pub fn show_script_folder(&self) -> Result<()> {
        self.ports.script_folder.show()
    }

    /// Read-only questions (details, settings, who reacted, ...). Call them
    /// from inside [`App::run`]: they block.
    pub fn queries(&self) -> crate::queries::Queries<'_> {
        crate::queries::Queries { ports: &self.ports, store: &self.store }
    }

    /// Runs `job` on the worker thread. An error becomes the state's notice.
    pub fn run(self: &Arc<Self>, job: impl FnOnce(&App) -> Result<()> + Send + 'static) {
        let app = Arc::clone(self);
        self.worker.submit(move || {
            let _turn = app.turn.lock().unwrap_or_else(|p| p.into_inner());
            if let Err(error) = job(&app) {
                app.store.dispatch(&DomainEvent::Notice(error.to_string()));
            }
        });
    }

    /// Tells the application whether the user is looking at it.
    pub fn set_attended(&self, attended: bool) {
        self.attended.store(attended, Ordering::Relaxed);
    }

    /// Starts the thread that moves events from the core into the state.
    /// Called by [`session::Unlock`] once the chat runs; harmless to repeat.
    pub fn start_event_pump(self: &Arc<Self>) {
        let mut pump = self.pump.lock().unwrap_or_else(|p| p.into_inner());
        if pump.is_some() {
            return;
        }
        let app = Arc::clone(self);
        let thread = std::thread::Builder::new()
            .name("sx-events".to_owned())
            .spawn(move || {
                while !app.stopping.load(Ordering::Relaxed) {
                    // The profile the event is taken for: an event that
                    // arrives after the user switched profiles is not the
                    // new profile's (see `handle`).
                    let taken_for = app.active_profile_id();
                    match app.ports.events.next(PUMP_WAIT) {
                        Ok(Some(event)) => app.handle(taken_for, &event),
                        Ok(None) => {}
                        Err(error) => {
                            app.store.dispatch(&DomainEvent::Notice(error.to_string()));
                            std::thread::sleep(Duration::from_millis(250));
                        }
                    }
                }
            })
            .expect("the system can start a thread");
        *pump = Some(thread);
    }

    /// Stops the threads, the chat and releases the data. Blocks until done.
    ///
    /// The session is stopped before the event pump is joined: closing the
    /// database wakes an event stream that sleeps (see [`PUMP_WAIT`]).
    pub fn shutdown(&self) {
        // Nothing the user started here outlives the program.
        self.scripts.cancel();
        self.stopping.store(true, Ordering::Relaxed);
        self.worker.finish();
        let _ = self.ports.session.stop();
        if let Some(pump) = self.pump.lock().unwrap_or_else(|p| p.into_inner()).take() {
            let _ = pump.join();
        }
        self.ports.guard.release();
    }

    fn active_profile_id(&self) -> Option<ProfileId> {
        self.store.read(|state| state.active_profile().map(|profile| profile.id))
    }

    /// Applies one event of the core. `taken_for` is the profile that was
    /// active when the event was asked for. The event stream drops events of
    /// other profiles, but a switch can complete between handing an event out
    /// and applying it; such an event is dropped here, under the same lock
    /// the switch runs in, unless it belongs to the whole program.
    fn handle(&self, taken_for: Option<ProfileId>, event: &DomainEvent) {
        let _turn = self.turn.lock().unwrap_or_else(|p| p.into_inner());
        let program_wide = matches!(
            event,
            DomainEvent::Network { .. } | DomainEvent::Problem(_) | DomainEvent::IncomingCall { .. } | DomainEvent::ProfileMessages { .. }
        );
        if !program_wide && self.active_profile_id() != taken_for {
            return;
        }
        match event {
            DomainEvent::IncomingCall { contact, name, video } => {
                self.ports.calls.incoming(*contact, name, *video);
                if !self.ports.calls.available() {
                    // The core has put the call into the chat as an item
                    // ("missed call" once it ends); the user is told now,
                    // while the other side is still waiting.
                    let kind = if *video { "video call" } else { "call" };
                    let text = format!("{name} is calling ({kind}) — calls are not supported in this client yet.");
                    if !self.attended.load(Ordering::Relaxed) {
                        let preview = settings::notification_preview(&*self.ports.preferences);
                        let shown = Notification::compose(preview, None, name, &sx_domain::FormattedText::plain(&text));
                        self.ports.notifier.notify(&shown.title, &shown.text);
                    }
                    self.store.dispatch(&DomainEvent::Notice(text));
                }
            }
            DomainEvent::MessagesAdded { chat, messages } if !self.attended.load(Ordering::Relaxed) => {
                let row = self.store.read(|state| state.chat(*chat).cloned());
                if let Some(row) = row {
                    self.notify(None, &row, messages);
                }
            }
            // Another profile's chat is never open here, so the classic app
            // notifies whether or not the window has the user's attention.
            DomainEvent::ProfileMessages { profile, chat, messages } if !profile.hidden && profile.notifications => {
                self.notify(Some(&profile.display_name), chat, messages);
            }
            _ => {}
        }
        self.store.dispatch(event);
    }

    fn notify(&self, profile: Option<&str>, row: &sx_domain::Chat, messages: &[sx_domain::Message]) {
        let preview = settings::notification_preview(&*self.ports.preferences);
        for message in messages.iter().filter(|m| m.is_unread() && row.notifies(m.mentions_me)) {
            let shown = Notification::compose(preview, profile, &row.title, &message.text);
            self.ports.notifier.notify(&shown.title, &shown.text);
        }
    }

    // ---- use cases, each borrowing only the ports it needs

    pub fn unlock(self: &Arc<Self>) -> session::Unlock<'_> {
        session::Unlock { app: self }
    }

    pub fn load_chat_list(&self) -> chats::LoadChatList<'_> {
        chats::LoadChatList { chats: &*self.ports.chats, store: &self.store }
    }

    pub fn open_chat(&self) -> chats::OpenChat<'_> {
        chats::OpenChat { chats: &*self.ports.chats, opening: &*self.ports.opening, local: &*self.ports.local_files, store: &self.store }
    }

    pub fn load_older(&self) -> chats::LoadOlder<'_> {
        chats::LoadOlder { chats: &*self.ports.chats, store: &self.store }
    }

    pub fn jump_to_message(&self) -> chats::JumpToMessage<'_> {
        chats::JumpToMessage { chats: &*self.ports.chats, store: &self.store }
    }

    pub fn mark_read(&self) -> chats::MarkRead<'_> {
        chats::MarkRead { chats: &*self.ports.chats, store: &self.store }
    }

    pub fn mark_shown_read(&self) -> chats::MarkShownRead<'_> {
        chats::MarkShownRead { chats: &*self.ports.chats, store: &self.store }
    }

    pub fn change_chat(&self) -> chats::ChangeChat<'_> {
        chats::ChangeChat { chats: &*self.ports.chats, store: &self.store }
    }

    pub fn remove_chat(&self) -> chats::RemoveChat<'_> {
        chats::RemoveChat { chats: &*self.ports.chats, store: &self.store }
    }

    pub fn send_message(&self) -> messages::SendMessage<'_> {
        messages::SendMessage {
            messaging: &*self.ports.messaging,
            groups: &*self.ports.groups,
            markdown: &*self.ports.markdown,
            store: &self.store,
        }
    }

    pub fn edit_message(&self) -> messages::EditMessage<'_> {
        messages::EditMessage { messaging: &*self.ports.messaging, store: &self.store }
    }

    pub fn retry_send(&self) -> messages::RetrySend<'_> {
        messages::RetrySend { messaging: &*self.ports.messaging, store: &self.store }
    }

    pub fn delete_messages(&self) -> messages::DeleteMessages<'_> {
        messages::DeleteMessages { messaging: &*self.ports.messaging, store: &self.store }
    }

    pub fn react(&self) -> messages::React<'_> {
        messages::React { messaging: &*self.ports.messaging, store: &self.store }
    }

    pub fn report_message(&self) -> messages::ReportMessage<'_> {
        messages::ReportMessage { messaging: &*self.ports.messaging, store: &self.store }
    }

    pub fn copy_text(&self) -> messages::CopyText<'_> {
        messages::CopyText { clipboard: &*self.ports.clipboard }
    }

    pub fn forward(&self) -> messages::Forward<'_> {
        messages::Forward { messaging: &*self.ports.messaging, store: &self.store }
    }

    pub fn receive_file(&self) -> files::ReceiveFile<'_> {
        files::ReceiveFile { transfers: &*self.ports.transfers, store: &self.store }
    }

    pub fn cancel_file(&self) -> files::CancelFile<'_> {
        files::CancelFile { transfers: &*self.ports.transfers, store: &self.store }
    }

    /// Checks a link from a message and opens it, or says what to do instead.
    pub fn open_link(&self) -> crate::usecases::links::OpenLink<'_> {
        crate::usecases::links::OpenLink { opener: &*self.ports.opener }
    }

    pub fn open_file(&self) -> files::OpenFile<'_> {
        files::OpenFile { local: &*self.ports.local_files, opener: &*self.ports.opener, store: &self.store }
    }

    pub fn stage_picture(&self) -> files::StagePicture<'_> {
        files::StagePicture { local: &*self.ports.local_files }
    }

    pub fn save_file(&self) -> files::SaveFile<'_> {
        files::SaveFile { local: &*self.ports.local_files, store: &self.store }
    }

    pub fn create_invitation(&self) -> people::CreateInvitation<'_> {
        people::CreateInvitation { connections: &*self.ports.connections, chats: &*self.ports.chats, store: &self.store }
    }

    pub fn manage_address(&self) -> people::ManageAddress<'_> {
        people::ManageAddress { connections: &*self.ports.connections, store: &self.store }
    }

    pub fn set_alias(&self) -> people::SetAlias<'_> {
        people::SetAlias { contacts: &*self.ports.contacts, store: &self.store }
    }

    pub fn verify_contact(&self) -> people::VerifyContact<'_> {
        people::VerifyContact { contacts: &*self.ports.contacts, store: &self.store }
    }

    pub fn connect(&self) -> people::Connect<'_> {
        people::Connect { connections: &*self.ports.connections, chats: &*self.ports.chats, store: &self.store }
    }

    pub fn answer_request(&self) -> people::AnswerRequest<'_> {
        people::AnswerRequest { connections: &*self.ports.connections, store: &self.store }
    }

    pub fn manage_members(&self) -> groups::ManageMembers<'_> {
        groups::ManageMembers { groups: &*self.ports.groups, store: &self.store }
    }

    pub fn group_membership(&self) -> groups::GroupMembership<'_> {
        groups::GroupMembership { groups: &*self.ports.groups, store: &self.store }
    }

    pub fn manage_group_link(&self) -> groups::ManageGroupLink<'_> {
        groups::ManageGroupLink { groups: &*self.ports.groups, store: &self.store }
    }

    pub fn update_group(&self) -> groups::UpdateGroup<'_> {
        groups::UpdateGroup { groups: &*self.ports.groups, store: &self.store }
    }

    pub fn invite_member(&self) -> groups::InviteMember<'_> {
        groups::InviteMember { groups: &*self.ports.groups, store: &self.store }
    }

    pub fn verify_member(&self) -> members::VerifyMember<'_> {
        members::VerifyMember { members: &*self.ports.members, store: &self.store }
    }

    pub fn create_group(&self) -> groups::CreateGroup<'_> {
        groups::CreateGroup { groups: &*self.ports.groups, chats: &*self.ports.chats, store: &self.store }
    }

    pub fn switch_profile(&self) -> profiles::SwitchProfile<'_> {
        profiles::SwitchProfile { profiles: &*self.ports.profiles, chats: &*self.ports.chats, store: &self.store }
    }

    pub fn change_profile(&self) -> profiles::ChangeProfile<'_> {
        profiles::ChangeProfile { profiles: &*self.ports.profiles, store: &self.store }
    }

    pub fn create_profile(&self) -> profiles::CreateProfile<'_> {
        profiles::CreateProfile { profiles: &*self.ports.profiles, chats: &*self.ports.chats, store: &self.store }
    }

    pub fn set_contact_preferences(&self) -> preferences::SetContactPreferences<'_> {
        preferences::SetContactPreferences { preferences: &*self.ports.chat_preferences, store: &self.store }
    }

    pub fn set_group_preferences(&self) -> preferences::SetGroupPreferences<'_> {
        preferences::SetGroupPreferences { preferences: &*self.ports.chat_preferences, store: &self.store }
    }

    pub fn set_chat_lifetime(&self) -> preferences::SetChatLifetime<'_> {
        preferences::SetChatLifetime { lifetimes: &*self.ports.lifetimes, store: &self.store }
    }

    pub fn set_profile_lifetime(&self) -> preferences::SetProfileLifetime<'_> {
        preferences::SetProfileLifetime { chats: &*self.ports.chats, store: &self.store }
    }

    pub fn block_member(&self) -> members::BlockMember<'_> {
        members::BlockMember { members: &*self.ports.members, store: &self.store }
    }

    pub fn message_member(&self) -> members::MessageMember<'_> {
        members::MessageMember {
            members: &*self.ports.members,
            chats: &*self.ports.chats,
            preferences: &*self.ports.chat_preferences,
            store: &self.store,
        }
    }

    pub fn change_group_link_role(&self) -> members::ChangeGroupLinkRole<'_> {
        members::ChangeGroupLinkRole { links: &*self.ports.group_links, store: &self.store }
    }

    pub fn edit_tags(&self) -> members::EditTags<'_> {
        members::EditTags { tags: &*self.ports.tag_editor, chats: &*self.ports.chats, store: &self.store }
    }

    pub fn prepare_connection(&self) -> linking::PrepareConnection<'_> {
        linking::PrepareConnection {
            connections: &*self.ports.connections,
            prepared: &*self.ports.prepared,
            chats: &*self.ports.chats,
            store: &self.store,
        }
    }

    pub fn connect_prepared(&self) -> linking::ConnectPrepared<'_> {
        linking::ConnectPrepared { prepared: &*self.ports.prepared, chats: &*self.ports.chats, store: &self.store }
    }

    pub fn change_network(&self) -> settings::ChangeNetwork<'_> {
        settings::ChangeNetwork { network: &*self.ports.network }
    }

    pub fn change_privacy(&self) -> settings::ChangePrivacy<'_> {
        settings::ChangePrivacy { privacy: &*self.ports.privacy, preferences: &*self.ports.preferences, store: &self.store }
    }

    pub fn update_own_profile(&self) -> settings::UpdateOwnProfile<'_> {
        settings::UpdateOwnProfile { editor: &*self.ports.own_profile, profiles: &*self.ports.profiles, store: &self.store }
    }

    pub fn change_servers(&self) -> settings::ChangeServers<'_> {
        settings::ChangeServers { servers: &*self.ports.servers, store: &self.store }
    }

    pub fn add_word(&self) -> crate::usecases::spelling::AddWord<'_> {
        crate::usecases::spelling::AddWord { words: &*self.ports.personal_words }
    }

    pub fn save_setting(&self) -> settings::SaveSetting<'_> {
        settings::SaveSetting { preferences: &*self.ports.preferences }
    }

    pub fn console(&self) -> settings::DeveloperConsole<'_> {
        settings::DeveloperConsole { console: &*self.ports.console, preferences: &*self.ports.preferences }
    }

    pub fn stop_chat(self: &Arc<Self>) -> database::StopChat<'_> {
        database::StopChat { app: self }
    }

    pub fn start_chat(self: &Arc<Self>) -> database::StartChat<'_> {
        database::StartChat { app: self }
    }

    pub fn change_passphrase(self: &Arc<Self>) -> database::ChangePassphrase<'_> {
        database::ChangePassphrase { app: self }
    }

    pub fn export_archive(self: &Arc<Self>) -> database::ExportArchive<'_> {
        database::ExportArchive { app: self }
    }

    pub fn import_archive(self: &Arc<Self>) -> database::ImportArchive<'_> {
        database::ImportArchive { app: self }
    }

    pub fn delete_files(self: &Arc<Self>) -> database::DeleteFiles<'_> {
        database::DeleteFiles { app: self }
    }

    pub fn open_latest(&self) -> chats::OpenLatest<'_> {
        chats::OpenLatest { chats: &*self.ports.chats, store: &self.store }
    }

    pub fn load_newer(&self) -> chats::LoadNewer<'_> {
        chats::LoadNewer { chats: &*self.ports.chats, store: &self.store }
    }

    pub fn hide_profile(&self) -> profiles::HideProfile<'_> {
        profiles::HideProfile { control: &*self.ports.profile_control, profiles: &*self.ports.profiles, store: &self.store }
    }

    pub fn delete_profile(&self) -> profiles::DeleteProfile<'_> {
        profiles::DeleteProfile {
            control: &*self.ports.profile_control,
            profiles: &*self.ports.profiles,
            chats: &*self.ports.chats,
            store: &self.store,
        }
    }

    pub fn delete_all_data(self: &Arc<Self>) -> database::DeleteAllData<'_> {
        database::DeleteAllData { app: self }
    }

    pub fn load_reports(&self) -> reports::LoadReports<'_> {
        reports::LoadReports { reports: &*self.ports.reports, store: &self.store }
    }

    pub fn archive_reports(&self) -> reports::ArchiveReports<'_> {
        reports::ArchiveReports { reports: &*self.ports.reports, store: &self.store }
    }

    pub fn delete_reports(&self) -> reports::DeleteReports<'_> {
        reports::DeleteReports { reports: &*self.ports.reports, store: &self.store }
    }
}
