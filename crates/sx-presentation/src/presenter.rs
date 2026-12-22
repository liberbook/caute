//! The root view model: it routes intents, owns the view models of every
//! pane and layer, and keeps a copy of the application state to draw from.
//!
//! A front end does three things with it:
//!
//! 1. creates it with a `wake` callback that makes its event loop run
//!    (the callback is called from other threads and must only wake);
//! 2. turns input into [`Intent`]s and calls [`Presenter::handle`];
//! 3. whenever it was woken or handled input, calls [`Presenter::sync`] and,
//!    if anything changed, redraws from the `*_view` methods.
//!
//! Nothing here blocks: actions run on the application's worker thread
//! through `App::run`, and their results come back through the store or, for
//! query results that are not application state, through an inbox that
//! [`Presenter::sync`] empties.

mod chats;
mod groups;
mod reports;
mod layers;
mod main_screen;
mod messages;
mod chat_details;
mod settings;
mod people;
mod sheets;
mod detail_sheets;

pub use messages::REACTIONS;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use sx_application::ports::{Address, ContactDetails, GroupDetails, LinkPlan, LinkPreview, MessageDetails};
use sx_application::state::{AppState, Phase};
use sx_application::{App, Result};
use sx_domain::{Chat, ChatRef, ContactId, GroupId, Member, Message, MessageId, PendingConnection};

use crate::chat_list::{ChatListView, ChatListVm};
use crate::composer::{ComposerMode, ComposerView, ComposerVm};
use crate::conversation::{ConversationView, ConversationVm};
use crate::files::{Folders, LocalFolders};
use crate::format::ClockInfo;
use crate::intent::{Focus, Intent};
use crate::modal::{Field, Form, FormPurpose, Modal};
use crate::text::{graphemes, TextEdit, TextInput};

/// A change to make to whichever open sheet it belongs to.
pub(crate) struct SheetUpdate(pub(crate) Box<dyn Fn(&mut crate::modal::SheetKind) + Send>);

impl std::fmt::Debug for SheetUpdate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SheetUpdate")
    }
}

/// Something a job on the worker thread found out, on its way to the view models.
#[derive(Debug)]
pub(crate) enum Reply {
    /// Data for the sheets of the settings and of the newer screens.
    Update(SheetUpdate),
    /// A chat was made from a link; show who it leads to.
    Prepared { chat: ChatRef, preview: LinkPreview },
    Notice(String),
    Invitation(PendingConnection),
    Plan { link: String, plan: LinkPlan },
    Address(Option<Address>),
    Contact { contact: ContactId, details: ContactDetails, code: String },
    Group { group: GroupId, details: GroupDetails, members: Vec<Member> },
    Members { group: GroupId, members: Vec<Member> },
    MessageInfo { message: MessageId, details: MessageDetails },
    Found { chat: ChatRef, messages: Vec<Message> },
    Version(String),
    /// Show this chat (it was created, or it already existed for a link).
    Show(ChatRef),
    CloseLayers,
    /// Every chat was deleted: nothing exists to unlock, the first-start
    /// screen (choose a passphrase) follows.
    NewDatabase,
    /// Close the top layer when it is this kind of sheet or form.
    CloseTop,
    /// A file to attach to the message being written.
    Attach(std::path::PathBuf),
}

/// Where worker jobs leave their findings for the user-interface thread.
pub(crate) struct Inbox {
    replies: Mutex<Vec<Reply>>,
    wake: Box<dyn Fn() + Send + Sync>,
}

impl Inbox {
    pub(crate) fn post(&self, reply: Reply) {
        self.replies.lock().unwrap_or_else(|p| p.into_inner()).push(reply);
        (self.wake)();
    }

    pub(crate) fn notice(&self, text: impl Into<String>) {
        self.post(Reply::Notice(text.into()));
    }
}

/// How the unlock screen stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnlockStage {
    /// Waiting for the passphrase.
    Prompt,
    /// There is no database yet: the user chooses a passphrase for it
    /// (recommended) or goes on without (an empty field). `repeat` is the
    /// second step, typing it again; `problem` says why a choice was refused.
    NewDatabase { repeat: bool, problem: Option<String> },
    /// The database is being opened.
    Busy,
    WrongPassphrase,
    /// The database must be upgraded; the user has to agree. `details` says what will change.
    Upgrade { details: String },
    Failed { reason: String },
}

/// The unlock screen, ready to draw. The passphrase itself is never handed out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnlockView {
    pub stage: UnlockStage,
    /// How many characters were typed, and how many of them precede the cursor.
    pub typed: usize,
    pub cursor: usize,
}

/// Which screen is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Screen {
    Unlock(UnlockView),
    /// A new database: the first profile is created here.
    FirstProfile(Form),
    /// Chat list, conversation and composer, with layers above them.
    Main,
    /// The chat was stopped; nothing more to show.
    Stopped,
}

/// What takes keys now. Front ends choose key bindings and hints by it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Context {
    Unlock,
    UpgradeQuestion,
    Failed,
    FirstProfile,
    ChatList,
    /// The search field of the chat list.
    ListSearch,
    Conversation,
    /// The search field of the conversation.
    ChatSearch,
    Composer,
    Menu,
    Confirm,
    Form,
    Sheet,
    /// A sheet with a search field.
    SheetSearch,
    /// The file browser: typing narrows the entries.
    Files,
    Help,
    Stopped,
}

impl Context {
    /// Typed characters go into a text field here.
    pub fn takes_text(self) -> bool {
        matches!(
            self,
            Self::Unlock
                | Self::FirstProfile
                | Self::ListSearch
                | Self::ChatSearch
                | Self::Composer
                | Self::Form
                | Self::SheetSearch
                | Self::Files
        )
    }
}

/// The line of status every front end shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusView {
    /// The active profile's name.
    pub profile: String,
    /// Messaging servers answering, out of those in use.
    pub network: (u32, u32),
    pub unread: u32,
    /// The latest message for the user: an error or a confirmation.
    pub notice: Option<String>,
}

/// The preference behind "When the window is closed": `tray`, `quit`, or
/// `ask` (also when unset). The values `true` and `false` stored by
/// earlier versions read as `tray` and `quit`.
pub const PREF_CLOSE_TO_TRAY: &str = "window.close_to_tray";

/// What closing the window does, as the official app's `DesktopCloseBehavior`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CloseBehavior {
    /// Ask the first time (the default).
    #[default]
    Ask,
    /// Hide the window; the program keeps running in the tray.
    Tray,
    Quit,
}

impl CloseBehavior {
    pub fn from_preference(value: Option<&str>) -> Self {
        match value {
            Some("tray" | "true") => Self::Tray,
            Some("quit" | "false") => Self::Quit,
            _ => Self::Ask,
        }
    }

    /// The stored value.
    pub fn word(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::Tray => "tray",
            Self::Quit => "quit",
        }
    }

    /// How the settings say it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::Tray => "keep running in the tray",
            Self::Quit => "quit",
        }
    }
}

/// What a click on the window's close button does now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseDecision {
    Hide,
    Quit,
    /// Ask the user (who may also choose to have it remembered).
    Ask,
}

/// The close button's effect, from whether a tray shows the icon now and
/// the stored choice. Without a tray the window never hides: it could not
/// be brought back.
pub fn close_decision(tray_shown: bool, behavior: CloseBehavior) -> CloseDecision {
    match (tray_shown, behavior) {
        (false, _) | (true, CloseBehavior::Quit) => CloseDecision::Quit,
        (true, CloseBehavior::Tray) => CloseDecision::Hide,
        (true, CloseBehavior::Ask) => CloseDecision::Ask,
    }
}

/// The preference behind "Message density" (window client only):
/// `compact` draws messages as flat lines, anything else as bubbles.
pub const PREF_MESSAGE_DENSITY: &str = "gui.message_density";

/// How a front end that offers the choice lays messages out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Density {
    /// Bubbles: the default.
    #[default]
    Comfortable,
    /// Flat lines without bubbles: `time  name  text`.
    Compact,
}

impl Density {
    pub fn from_preference(value: Option<&str>) -> Self {
        if value == Some("compact") {
            Self::Compact
        } else {
            Self::Comfortable
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Self::Comfortable => "comfortable",
            Self::Compact => "compact",
        }
    }
}

/// The root view model. Lives on the user-interface thread.
pub struct Presenter {
    app: Arc<App>,
    inbox: Arc<Inbox>,
    /// Set by the store's observer; read by `sync`.
    changed: Arc<AtomicBool>,
    state: AppState,
    clock: ClockInfo,
    passphrase: TextInput,
    /// What was last submitted, kept for the upgrade question.
    submitted: Option<sx_domain::Secret>,
    first_profile: Form,
    list: ChatListVm,
    conversation: ConversationVm,
    composer: ComposerVm,
    focus: Focus,
    modals: Vec<Modal>,
    notice: Option<String>,
    quit: bool,
    /// The open chat the user marked unread: what is shown of it is not
    /// marked read again until another chat is opened.
    held_unread: Option<ChatRef>,
    /// Messages of the open chat already asked to be marked read, and
    /// whether its end was, so each is asked for once.
    asked_read: (Option<ChatRef>, std::collections::BTreeSet<MessageId>, bool),
    /// A message to select as soon as it is loaded.
    pending_select: Option<MessageId>,
    /// How many messages or rows a page key moves by; the view knows its height.
    page: usize,
    /// Set while the passphrase of a new database is being chosen: what was
    /// typed the first time (once it was), and why the last try was refused.
    new_database: Option<(Option<sx_domain::Secret>, Option<String>)>,
    /// The folders the file browser shows.
    pub(crate) folders: Arc<dyn Folders>,
    /// The front end's name and version, for the settings ("simplex-lite 0.1.0").
    client: String,
    /// The front end can keep running in a system tray; `Some(on)` says
    /// whether closing its window does so now.
    pub(crate) close_behavior: Option<CloseBehavior>,
    /// The answer to the close question, for the front end to act on.
    pub(crate) close_answer: Option<CloseBehavior>,
    /// The front end offers a choice of message density; `Some` says which
    /// one is in use (preference [`PREF_MESSAGE_DENSITY`]).
    pub(crate) density: Option<Density>,
    /// A chat being opened and how many unread messages it had, to put the
    /// "unread" line in once its messages are loaded.
    pub(crate) opening: Option<(ChatRef, u32)>,
}

impl std::fmt::Debug for Presenter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Presenter").field("focus", &self.focus).field("modals", &self.modals.len()).finish_non_exhaustive()
    }
}

fn first_profile_form() -> Form {
    Form::new(
        "Create your profile",
        FormPurpose::FirstProfile,
        vec![Field::new("Profile name"), Field::new("Full name (optional)")],
    )
    .note("Your profile is stored on this device and shared only with your contacts.")
    .submit("Create")
}

impl Presenter {
    /// `wake` is called, from any thread, whenever there is something new to
    /// show. It must only wake the front end's loop.
    pub fn new(app: Arc<App>, clock: ClockInfo, wake: impl Fn() + Send + Sync + 'static) -> Self {
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);
        let changed = Arc::new(AtomicBool::new(true));
        let (flag, waker) = (Arc::clone(&changed), Arc::clone(&wake));
        app.store().subscribe(move |_| {
            flag.store(true, Ordering::Release);
            waker();
        });
        let inbox = Arc::new(Inbox { replies: Mutex::new(Vec::new()), wake: Box::new(move || wake()) });
        Self {
            app,
            inbox,
            changed,
            state: AppState::default(),
            clock,
            passphrase: TextInput::for_secret(),
            submitted: None,
            first_profile: first_profile_form(),
            list: ChatListVm::default(),
            conversation: ConversationVm::default(),
            composer: ComposerVm::default(),
            focus: Focus::ChatList,
            modals: Vec::new(),
            notice: None,
            quit: false,
            held_unread: None,
            asked_read: Default::default(),
            pending_select: None,
            page: 10,
            new_database: None,
            folders: Arc::new(LocalFolders),
            client: String::new(),
            close_behavior: None,
            close_answer: None,
            density: None,
            opening: None,
        }
    }

    /// Says which front end shows this presenter (its name and version, for
    /// the settings) and whether it can keep running in a system tray when
    /// its window is closed; with a tray, the settings offer the choice,
    /// kept in the preference [`PREF_CLOSE_TO_TRAY`].
    pub fn set_front_end(&mut self, client: &str, has_tray: bool) {
        self.client = client.to_owned();
        self.close_behavior = has_tray.then(|| CloseBehavior::from_preference(self.app.queries().preference(PREF_CLOSE_TO_TRAY).as_deref()));
        self.refresh_sheets();
    }

    /// Says that the front end draws messages in either [`Density`], so the
    /// settings offer the choice. Without this call the row is not shown.
    pub fn offer_message_density(&mut self) {
        self.density = Some(Density::from_preference(self.app.queries().preference(PREF_MESSAGE_DENSITY).as_deref()));
        self.refresh_sheets();
    }

    /// How messages are laid out (always comfortable unless offered and chosen).
    pub fn message_density(&self) -> Density {
        self.density.unwrap_or_default()
    }

    /// Whether closing the window should keep the program in the tray:
    /// false without a tray.
    pub fn close_to_tray(&self) -> bool {
        self.close_behavior == Some(CloseBehavior::Tray)
    }

    /// What closing the window does (without a tray: always quit).
    pub fn close_behavior(&self) -> CloseBehavior {
        self.close_behavior.unwrap_or(CloseBehavior::Quit)
    }

    /// The user answered the close question: hide the window ([`CloseBehavior::Tray`])
    /// or quit ([`CloseBehavior::Quit`]; the presenter has already asked to quit).
    pub fn take_close_answer(&mut self) -> Option<CloseBehavior> {
        self.close_answer.take()
    }

    /// Replaces what the file browser reads folders through (for tests, or
    /// for a front end with its own idea of the file system).
    #[must_use]
    pub fn with_folders(mut self, folders: Arc<dyn Folders>) -> Self {
        self.folders = folders;
        self
    }

    /// Begins: tries to open the database with the stored passphrase (or
    /// none); the unlock screen asks for one if that does not open it.
    pub fn start(&mut self) {
        if self.app.unlock().is_new_database() {
            // Nothing to open: the first screen asks how to create it.
            self.new_database = Some((None, None));
            self.changed.store(true, Ordering::Release);
        } else {
            self.unlock(None, false);
        }
    }

    fn unlock(&mut self, passphrase: Option<sx_domain::Secret>, allow_upgrade: bool) {
        // `Unlock` needs the shared handle of the application, which a job does not get.
        let app = Arc::clone(&self.app);
        self.app.run(move |_| app.unlock().execute_secret(passphrase, allow_upgrade));
    }

    /// Runs a job on the worker thread, with the inbox to answer through.
    pub(crate) fn ask(&self, job: impl FnOnce(&App, &Inbox) -> Result<()> + Send + 'static) {
        let inbox = Arc::clone(&self.inbox);
        self.app.run(move |app| job(app, &inbox));
    }

    /// Tells the view models the date and time zone (call again after midnight).
    /// Reads message files for showing them; see [`crate::files::FileReader`].
    pub fn file_reader(&self) -> crate::files::FileReader {
        crate::files::FileReader { app: Arc::clone(&self.app) }
    }

    /// Whether the user is looking at the program; no notifications then.
    pub fn set_attended(&self, attended: bool) {
        self.app.set_attended(attended);
    }

    pub fn set_clock(&mut self, clock: ClockInfo) {
        self.clock = clock;
    }

    /// How many rows the page keys move by.
    pub fn set_page_size(&mut self, rows: usize) {
        self.page = rows.max(1);
    }

    /// Waits until everything asked for so far was done, then syncs. For
    /// tests and scripted runs; a front end never needs it.
    pub fn wait_idle(&mut self) {
        let (done, wait) = std::sync::mpsc::channel();
        self.app.run(move |_| {
            let _ = done.send(());
            Ok(())
        });
        let _ = wait.recv();
        self.sync();
    }

    /// Takes in what changed since the last call: application state and
    /// replies from the worker. Returns true when a redraw is due.
    pub fn sync(&mut self) -> bool {
        let mut dirty = self.changed.swap(false, Ordering::AcqRel);
        if dirty {
            let notice = self.app.store().take_notice();
            if notice.is_some() {
                self.notice = notice;
            }
            self.state = self.app.store().snapshot();
            self.after_state_change();
        }
        let replies = std::mem::take(&mut *self.inbox.replies.lock().unwrap_or_else(|p| p.into_inner()));
        for reply in replies {
            dirty = true;
            self.apply(reply);
        }
        if dirty {
            self.refresh_sheets();
        }
        dirty
    }

    fn after_state_change(&mut self) {
        let open = self.state.open.as_ref().map(|open| open.chat);
        if open != self.conversation.chat() {
            if let Some(old) = self.conversation.chat() {
                self.composer.save_draft(old);
            }
            self.conversation.reset(open);
            if let Some(new) = open {
                self.composer.restore_draft(new);
                self.list.select(new);
                if let ChatRef::Group(group) = new {
                    self.ask(move |app, inbox| {
                        let members = app.queries().group_members(group)?;
                        inbox.post(Reply::Members { group, members });
                        Ok(())
                    });
                }
            } else if self.focus != Focus::ChatList {
                self.focus = Focus::ChatList;
            }
        }
        if let (Some(open), Some((chat, unread))) = (&self.state.open, self.opening) {
            if open.chat == chat && !open.loading {
                self.opening = None;
                // Where the user left off, as the core said when the chat
                // was opened; without that, counted back from the end.
                let first = open.first_unread.or_else(|| ConversationVm::first_unread(open, unread));
                let now_unread = open.messages.iter().filter(|m| m.is_unread()).count() as u32;
                self.conversation.set_unread_from(first.map(|id| (id, unread.max(now_unread))));
            }
        }
        if !matches!(self.state.phase, Phase::Locked | Phase::Unlocking | Phase::WrongPassphrase) {
            self.new_database = None;
        }
        if let Some(open) = &self.state.open {
            // Whether the newest messages are loaded is the state's knowledge.
            self.conversation.detached = open.detached;
            self.conversation.prune(open);
            if let Some(wanted) = self.pending_select {
                if open.messages.iter().any(|m| m.id == wanted) {
                    self.conversation.select(Some(wanted));
                    self.pending_select = None;
                }
            }
        }
        // Writing became impossible here (the role changed, the group was
        // left): the keys go to the messages instead of a dead text field.
        if self.focus == Focus::Composer && self.state.open.is_some() && !self.can_focus(Focus::Composer) {
            self.focus = Focus::Conversation;
        }
        if self.held_unread.is_some() && self.held_unread != self.open_ref() {
            self.held_unread = None;
        }
    }

    /// The front end reports which rows of [`Presenter::conversation`]'s
    /// `rows` are on screen now (the window from its list's visible rows).
    /// See [`Presenter::messages_shown`].
    pub fn rows_shown(&mut self, rows: std::ops::Range<usize>) {
        let Some(view) = self.conversation() else {
            return;
        };
        let end = rows.end.min(view.rows.len());
        let shown: Vec<MessageId> = view.rows[rows.start.min(end)..end]
            .iter()
            .filter_map(|row| match row {
                crate::conversation::Row::Message(message) => Some(message.id),
                _ => None,
            })
            .collect();
        self.messages_shown(&shown);
    }

    /// The front end reports the messages of the open conversation that are
    /// on screen now (the terminal from what it drew). The unread ones are
    /// marked read, in one job; at the newest message the whole chat is.
    /// This is the only way messages become read by being looked at.
    pub fn messages_shown(&mut self, shown: &[MessageId]) {
        let Some(chat) = self.open_ref() else {
            return;
        };
        if self.asked_read.0 != Some(chat) {
            self.asked_read = (Some(chat), Default::default(), false);
        }
        if !self.open_chat().is_some_and(Chat::is_unread) {
            self.asked_read.2 = false;
        }
        if self.held_unread == Some(chat) || self.state.open.as_ref().is_some_and(|open| open.loading) {
            return;
        }
        let shown = shown.to_vec();
        let fresh: Vec<MessageId> = shown
            .iter()
            .copied()
            .filter(|id| !self.asked_read.1.contains(id) && self.loaded(*id).is_some_and(Message::is_unread))
            .collect();
        let newest = self.state.open.as_ref().and_then(|open| open.messages.last()).map(|m| m.id);
        let at_end = !self.conversation.detached
            && newest.is_some_and(|id| shown.contains(&id))
            && self.open_chat().is_some_and(Chat::is_unread);
        let end_new = at_end && !self.asked_read.2;
        if fresh.is_empty() && !end_new {
            return;
        }
        self.asked_read.1.extend(fresh.iter().copied());
        self.asked_read.2 |= at_end;
        self.app.run(move |app| app.mark_shown_read().execute(chat, &shown));
    }

    // ---- what the front end reads

    pub fn screen(&self) -> Screen {
        let stage = match &self.state.phase {
            Phase::Locked | Phase::WrongPassphrase if self.new_database.is_some() => {
                let (first, problem) = self.new_database.clone().unwrap_or_default();
                UnlockStage::NewDatabase { repeat: first.is_some(), problem }
            }
            Phase::Locked => UnlockStage::Prompt,
            // Before the user typed anything, a refusal of the stored or empty
            // passphrase is just the reason to ask.
            Phase::WrongPassphrase if self.submitted.is_none() => UnlockStage::Prompt,
            Phase::WrongPassphrase => UnlockStage::WrongPassphrase,
            Phase::Unlocking => UnlockStage::Busy,
            Phase::UpgradeNeeded(details) => UnlockStage::Upgrade { details: details.clone() },
            Phase::Failed(reason) => UnlockStage::Failed { reason: reason.clone() },
            Phase::NoProfile => return Screen::FirstProfile(self.first_profile.clone()),
            Phase::Running => return Screen::Main,
            Phase::Stopped => return Screen::Stopped,
        };
        Screen::Unlock(UnlockView {
            stage,
            typed: graphemes(self.passphrase.text()).count(),
            cursor: graphemes(self.passphrase.before_cursor()).count(),
        })
    }

    pub fn context(&self) -> Context {
        match self.screen() {
            Screen::Unlock(view) => match view.stage {
                UnlockStage::Upgrade { .. } => Context::UpgradeQuestion,
                UnlockStage::Failed { .. } => Context::Failed,
                _ => Context::Unlock,
            },
            Screen::FirstProfile(_) => Context::FirstProfile,
            Screen::Stopped => Context::Stopped,
            Screen::Main => match self.modals.last() {
                Some(Modal::Menu(_)) => Context::Menu,
                Some(Modal::Confirm(_)) => Context::Confirm,
                Some(Modal::Form(_)) => Context::Form,
                Some(Modal::Sheet(sheet)) if sheet.filter.is_some() => Context::SheetSearch,
                Some(Modal::Sheet(_)) => Context::Sheet,
                Some(Modal::Files(_)) => Context::Files,
                Some(Modal::Help) => Context::Help,
                None => match self.focus {
                    Focus::ChatList if self.list.search.is_some() => Context::ListSearch,
                    Focus::ChatList => Context::ChatList,
                    Focus::Conversation if self.conversation.search.as_ref().is_some_and(|s| s.editing) => {
                        Context::ChatSearch
                    }
                    Focus::Conversation => Context::Conversation,
                    Focus::Composer => Context::Composer,
                },
            },
        }
    }

    pub fn focus(&self) -> Focus {
        self.focus
    }

    /// The layers above the main screen, bottom first.
    pub fn modals(&self) -> &[Modal] {
        &self.modals
    }

    /// The front end should end its loop and shut the application down.
    pub fn should_quit(&self) -> bool {
        self.quit
    }

    pub fn status(&self) -> StatusView {
        StatusView {
            profile: self.state.active_profile().map(|p| p.display_name.clone()).unwrap_or_default(),
            network: self.state.network,
            unread: self.state.unread_total(),
            notice: self.notice.clone(),
        }
    }

    pub fn chat_list(&self) -> ChatListView {
        self.list.view(&self.state, &self.clock, |chat| self.composer.draft_preview(chat))
    }

    /// The open conversation, when there is one.
    pub fn conversation(&self) -> Option<ConversationView> {
        let open = self.state.open.as_ref()?;
        let chat = self.state.chat(open.chat)?;
        Some(self.conversation.view(open, chat, &self.clock))
    }

    /// The composer of the open conversation. `None` where nothing is ever
    /// written (requests, pending connections).
    pub fn composer(&self) -> Option<ComposerView> {
        let chat = self.open_chat().filter(|chat| chat.chat.is_conversation())?;
        Some(self.composer.view(chat))
    }

    /// The application state the views were built from, for tests and for
    /// front ends that want a detail no view model carries.
    pub fn state(&self) -> &AppState {
        &self.state
    }

    // ---- helpers for the handlers

    pub(crate) fn open_chat(&self) -> Option<&Chat> {
        self.state.chat(self.state.open.as_ref()?.chat)
    }

    pub(crate) fn open_ref(&self) -> Option<ChatRef> {
        self.state.open.as_ref().map(|open| open.chat)
    }

    pub(crate) fn loaded(&self, id: MessageId) -> Option<&Message> {
        self.state.open.as_ref()?.messages.iter().find(|m| m.id == id)
    }

    pub(crate) fn say(&mut self, text: impl Into<String>) {
        self.notice = Some(text.into());
    }

    pub(crate) fn push(&mut self, modal: Modal) {
        self.modals.push(modal);
    }

    pub(crate) fn close_layers(&mut self) {
        self.modals.clear();
    }

    // ---- intents

    /// Does what the user asked for.
    pub fn handle(&mut self, intent: Intent) {
        if intent == Intent::Quit {
            self.quit = true;
            return;
        }
        if !matches!(intent, Intent::Edit(_)) {
            self.notice = None;
        }
        let intent = match intent {
            // Shorthands of a few steps each, for a pointer.
            Intent::MessageActionOn { message, action } => {
                self.handle(Intent::SelectMessage(message));
                return self.handle(Intent::Message(action));
            }
            Intent::PickMention(index) => {
                if self.focus == Focus::Composer {
                    self.composer.choose_mention(index);
                }
                return self.refresh_sheets();
            }
            Intent::ConnectVia(link) => {
                self.handle(Intent::ShowConnectForm);
                if matches!(self.modals.last(), Some(Modal::Form(form)) if form.purpose == FormPurpose::ConnectLink) {
                    self.handle(Intent::Paste(link));
                    self.handle(Intent::Activate);
                }
                return;
            }
            Intent::Paste(text) => match self.paste_target(text) {
                Some(edit) => edit,
                None => return self.refresh_sheets(),
            },
            // The window's close button: asked over whatever is open.
            Intent::Settings(
                choice @ (crate::intent::SettingsIntent::AskOnClose { .. } | crate::intent::SettingsIntent::AnswerClose { .. }),
            ) => {
                self.settings(choice);
                return self.refresh_sheets();
            }
            other => other,
        };
        match self.screen() {
            Screen::Unlock(view) => self.handle_unlock(intent, &view.stage),
            Screen::FirstProfile(_) => self.handle_first_profile(intent),
            // Stopped by the user: Enter starts the chat again, Escape leaves.
            // (While a use case works with the chat stopped for a moment,
            // nothing is asked of the user and the keys do nothing lasting.)
            Screen::Stopped => match intent {
                Intent::Activate | Intent::StartChat => self.start_chat(),
                Intent::Back => self.quit = true,
                _ => {}
            },
            Screen::Main => {
                if self.modals.is_empty() {
                    self.handle_main(intent);
                } else {
                    self.handle_layer(intent);
                }
            }
        }
        self.refresh_sheets();
    }

    /// Where pasted text goes: into the text field that has the focus, or
    /// into the composer of the open conversation. Returns the edit to make,
    /// or `None` when the text has nowhere to go (or was dealt with here).
    /// Pasted text is never read as commands.
    fn paste_target(&mut self, text: String) -> Option<Intent> {
        // A field of one line takes the text on one line; the line break a
        // copied line ends with is not part of it.
        let one_line = |text: &str| text.trim_end_matches(['\r', '\n']).replace("\r\n", " ").replace(['\r', '\n'], " ");
        let insert = |text: String| Some(Intent::Edit(TextEdit::Insert(text)));
        match self.context() {
            Context::Composer => insert(text),
            Context::Unlock | Context::FirstProfile | Context::ListSearch | Context::ChatSearch | Context::SheetSearch => {
                insert(one_line(&text))
            }
            Context::Form => {
                let multiline = matches!(self.modals.last(), Some(Modal::Form(form)) if form.fields.get(form.focused).is_some_and(|f| f.multiline));
                insert(if multiline { text } else { one_line(&text) })
            }
            Context::Files => {
                self.paste_path(&one_line(&text));
                None
            }
            Context::ChatList | Context::Conversation => {
                if self.state.open.is_some() && self.can_focus(Focus::Composer) {
                    self.set_focus(Focus::Composer);
                    insert(text)
                } else {
                    self.say("Pasted text was ignored: no text field is open.");
                    None
                }
            }
            _ => None,
        }
    }

    fn handle_unlock(&mut self, intent: Intent, stage: &UnlockStage) {
        match (stage, intent) {
            (UnlockStage::Busy, _) => {}
            (UnlockStage::NewDatabase { .. }, Intent::Edit(edit)) => {
                self.passphrase.apply(&edit);
            }
            (UnlockStage::NewDatabase { repeat: true, .. }, Intent::Back) => {
                self.passphrase.take();
                self.new_database = Some((None, None));
            }
            (UnlockStage::NewDatabase { .. }, Intent::Activate) => self.choose_passphrase(),
            (UnlockStage::Prompt | UnlockStage::WrongPassphrase, Intent::Edit(edit)) => {
                self.passphrase.apply(&edit);
            }
            (UnlockStage::Prompt | UnlockStage::WrongPassphrase, Intent::Activate) => {
                let typed = self.passphrase.take_secret();
                self.submitted = Some(typed.clone());
                self.unlock(Some(typed), false);
            }
            (UnlockStage::Upgrade { .. }, Intent::Activate) => {
                let passphrase = self.submitted.clone();
                self.unlock(passphrase, true);
            }
            (UnlockStage::Failed { .. }, Intent::Activate) => {
                let passphrase = self.submitted.clone();
                self.unlock(passphrase, false);
            }
            (UnlockStage::Upgrade { .. } | UnlockStage::Failed { .. }, Intent::Back) => self.quit = true,
            _ => {}
        }
    }

    /// Enter on the "new database" screen: an empty field goes on without
    /// encryption, a passphrase is asked for twice.
    fn choose_passphrase(&mut self) {
        let typed = self.passphrase.take_secret();
        let first = self.new_database.take().and_then(|(first, _)| first);
        let chosen = match first {
            None if typed.is_empty() => None,
            None => {
                self.new_database = Some(match sx_domain::passphrase_problem(typed.expose()) {
                    Some(problem) => (None, Some(problem.to_owned())),
                    None => (Some(typed), None),
                });
                return;
            }
            Some(first) if first == typed => Some(first),
            Some(_) => {
                self.new_database = Some((None, Some("The two passphrases differ. Type it again.".to_owned())));
                return;
            }
        };
        self.submitted = Some(chosen.clone().unwrap_or_default());
        let app = Arc::clone(&self.app);
        self.app.run(move |_| app.unlock().create(chosen.as_ref().map(sx_domain::Secret::expose)));
    }

    fn handle_first_profile(&mut self, intent: Intent) {
        let form = &mut self.first_profile;
        match intent {
            Intent::Edit(edit) => {
                if let Some(field) = form.focused_field() {
                    field.input.apply(&edit);
                }
            }
            Intent::Up | Intent::FocusPrev => form.focused = form.focused.saturating_sub(1),
            Intent::Down | Intent::FocusNext => form.focused = (form.focused + 1).min(form.fields.len() - 1),
            Intent::Activate if form.focused + 1 < form.fields.len() => form.focused += 1,
            Intent::Activate => {
                let (name, full_name) = (form.value(0), form.value(1));
                if name.is_empty() {
                    form.focused = 0;
                    self.say("A profile needs a name.");
                    return;
                }
                let app = Arc::clone(&self.app);
                self.app.run(move |_| {
                    app.create_profile().execute(&name, &full_name)?;
                    app.unlock().resume()
                });
            }
            _ => {}
        }
    }

    fn apply(&mut self, reply: Reply) {
        match reply {
            Reply::Notice(text) => self.say(text),
            Reply::Update(update) => {
                for modal in &mut self.modals {
                    if let Modal::Sheet(sheet) = modal {
                        (update.0)(&mut sheet.kind);
                    }
                }
            }
            Reply::Prepared { chat, preview } => {
                self.close_layers();
                self.handle_main(Intent::OpenChat(chat));
                // The chat's own "connect" menu gives way to the fuller preview.
                self.close_layers();
                self.push(Modal::Sheet(crate::modal::Sheet::new(crate::modal::SheetKind::LinkPreview { chat, preview, message: String::new() })));
            }
            Reply::Show(chat) => {
                self.close_layers();
                self.handle_main(Intent::OpenChat(chat));
            }
            Reply::CloseLayers => self.close_layers(),
            Reply::NewDatabase => {
                self.close_layers();
                self.passphrase.take();
                self.new_database = Some((None, None));
            }
            Reply::Attach(path) => {
                self.composer.attach(path);
                self.set_focus(Focus::Composer);
            }
            Reply::CloseTop => {
                self.modals.pop();
            }
            Reply::Members { group, members } => {
                if self.open_ref() == Some(ChatRef::Group(group)) {
                    self.composer.set_members(group, members.clone());
                    self.conversation.set_members(&members);
                }
                self.sheet_reply(Reply::Members { group, members });
            }
            Reply::Found { chat, messages } => self.search_results(chat, &messages),
            Reply::Plan { link, plan } => self.show_plan(link, plan),
            other => self.sheet_reply(other),
        }
    }

    /// Leaves a forward that was being prepared; used when the chat changes.
    pub(crate) fn drop_forward(&mut self) {
        if matches!(self.composer.mode(), ComposerMode::Forward { .. }) {
            self.composer.cancel_mode();
        }
    }
}
