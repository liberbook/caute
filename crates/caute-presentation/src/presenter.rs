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

mod appearance;
mod chat_jump;
mod chats;
mod groups;
mod reports;
mod layers;
mod main_screen;
mod messages;
mod chat_details;
mod settings;
mod people;
mod reactors;
mod scripts;
mod sheets;
mod spelling;
pub(crate) mod status_clock;
mod detail_sheets;

pub use messages::REACTIONS;

use std::mem::Discriminant;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use caute_application::ports::{Address, ContactDetails, GroupDetails, LinkPlan, LinkPreview, MessageDetails};
use caute_application::state::{AppState, Phase};
use caute_application::{App, Result};
use caute_domain::{Chat, ChatRef, ContactId, GroupId, Member, Message, MessageId, PendingConnection};

use crate::chat_list::{ChatListView, ChatListVm};
use crate::composer::{ComposerMode, ComposerView, ComposerVm};
use crate::conversation::{ConversationView, ConversationVm};
use crate::files::Folders;
use crate::appearance::{Appearance, KeyMode, UiStyle, PREF_KEY_MODE, PREF_MESSAGE_DENSITY, PREF_UI_STYLE};
use crate::format::ClockInfo;
use crate::keymode::{self, KeyHint, KeyPress, Outcome, Pending, Place};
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
    /// The spelling desk answered.
    Spelling(caute_application::spelling::Answer),
    /// Who added a reaction the pointer rested on; `None`: it could not be read.
    Reactors { asked: u64, found: Option<Vec<caute_application::ports::Reactor>> },
    /// A script ended.
    Script { run: u64, result: std::result::Result<String, caute_application::scripts::ScriptFailure> },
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
    MessageInfo { message: MessageId, details: MessageDetails, reactions: Vec<(String, Vec<String>)> },
    Found { chat: ChatRef, messages: Vec<Message> },
    Version(String),
    /// The worker is done with opening a chat ([`Presenter::show_chat`]).
    Opened { choice: u64 },
    /// What was written in this chat could not be sent, and why.
    NotSent { chat: ChatRef, content: crate::composer::Draft, reason: String },
    /// Show this chat (it was created, or it already existed for a link).
    Show(ChatRef),
    CloseLayers,
    /// Close the layers this was asked from, unless the user went on.
    CloseLayersHere,
    /// Every chat was deleted: nothing exists to unlock, the first-start
    /// screen (choose a passphrase) follows.
    NewDatabase,
    /// Close the top layer, unless the user went on.
    CloseTop,
    /// A file to attach to the message being written.
    Attach(std::path::PathBuf),
}

/// Where the user was when something was asked. An answer can take long (a
/// link is looked up on its server): one that opens something opens it only
/// if the user still waits there, never under the hands of someone who went
/// on writing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Whereabouts {
    /// What the user did so far, counted: every intent of theirs.
    acts: u64,
    /// The layers that are open, by their kind.
    layers: Vec<(Discriminant<Modal>, Option<Discriminant<crate::modal::SheetKind>>)>,
}

/// The replies on their way, with what asked for them.
#[derive(Default)]
struct Replies(Mutex<Vec<(Option<Asked>, Reply)>>);

/// What a job was asked from: the place, and the chat open there.
#[derive(Debug, Clone)]
pub(crate) struct Asked {
    from: Whereabouts,
    chat: Option<ChatRef>,
}

/// Where worker jobs leave their findings for the user-interface thread.
#[derive(Clone)]
pub(crate) struct Inbox {
    replies: Arc<Replies>,
    wake: Arc<dyn Fn() + Send + Sync>,
    asked: Option<Asked>,
}

impl Inbox {
    pub(crate) fn post(&self, reply: Reply) {
        self.put(reply, true);
    }

    /// Leaves a reply; without `wake` it waits until something else wakes
    /// the front end.
    pub(crate) fn put(&self, reply: Reply, wake: bool) {
        self.replies.0.lock().unwrap_or_else(|p| p.into_inner()).push((self.asked.clone(), reply));
        if wake {
            (self.wake)();
        }
    }

    pub(crate) fn notice(&self, text: impl Into<String>) {
        self.post(Reply::Notice(text.into()));
    }

    /// Hands back what could not be sent. The reason goes with it: the one
    /// notice says both.
    pub(crate) fn not_sent(&self, chat: ChatRef, content: crate::composer::Draft, error: &caute_application::AppError) {
        self.post(Reply::NotSent { chat, content, reason: error.to_string() });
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

/// The status line of the terminal-like styles, as data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusLine {
    /// `NORMAL` or `INSERT` in vim mode; `None` in standard mode.
    pub mode: Option<&'static str>,
    /// A key sequence begun (`g`, `12`), empty when none.
    pub pending: String,
    /// The open chat: its kind prefix (`#`, `@`, `*`) and name.
    pub chat: Option<(char, String)>,
    pub profile: String,
    pub unread: u32,
    /// Servers answering, out of those in use.
    pub servers: (u32, u32),
    /// What the keys do here, in this key mode.
    pub hints: Vec<KeyHint>,
    pub keys: KeyMode,
    /// The local time, `HH:MM`.
    pub clock: String,
    /// The latest message for the user.
    pub notice: Option<String>,
    /// The full name of the current message's author, for a view that
    /// cuts names short in its rows; `None` without a current message or
    /// on the user's own.
    pub author: Option<String>,
    /// Two or three hints worded as a terminal writes them, for this place
    /// and key mode ([`keymode::terminal_hints`]).
    pub terminal_hints: Vec<String>,
    /// Who writes where, as a shell prompt: `sam@reading-group`.
    pub prompt: String,
    /// The words of the buttons, in the key mode's manner.
    pub words: keymode::ActionWords,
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
    /// Something the user started that is not done yet, and how to stop it.
    /// It takes the notice's place while it lasts.
    pub running: Option<String>,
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

/// The root view model. Lives on the user-interface thread.
pub struct Presenter {
    app: Arc<App>,
    inbox: Arc<Inbox>,
    /// See [`Whereabouts::acts`].
    acts: u64,
    /// Set by the store's observer; read by `sync`.
    changed: Arc<AtomicBool>,
    state: AppState,
    clock: ClockInfo,
    passphrase: TextInput,
    /// What was last submitted, kept for the upgrade question.
    submitted: Option<caute_domain::Secret>,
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
    /// See [`Presenter::take_jump`].
    jumped: bool,
    /// How many messages or rows a page key moves by; the view knows its height.
    page: usize,
    /// Set while the passphrase of a new database is being chosen: what was
    /// typed the first time (once it was), and why the last try was refused.
    new_database: Option<(Option<caute_domain::Secret>, Option<String>)>,
    /// The folders the file browser shows.
    pub(crate) folders: Arc<dyn Folders>,
    /// The front end's name and version, for the settings ("caute 0.1.0").
    client: String,
    /// The front end can keep running in a system tray; `Some(on)` says
    /// whether closing its window does so now.
    pub(crate) close_behavior: Option<CloseBehavior>,
    /// The answer to the close question, for the front end to act on.
    pub(crate) close_answer: Option<CloseBehavior>,
    /// The front end offers a choice of style, keys and colours; `Some`
    /// says which are in use (see [`crate::appearance`]).
    pub(crate) appearance: Option<Appearance>,
    /// The front end marks misspelled words; `None`: it does not.
    pub(crate) spelling: Option<spelling::Spelling>,
    pub(crate) scripts: scripts::Scripts,
    reactors: reactors::Reactors,
    /// Changes made here that the front end's own text widget has yet to
    /// make; `None`: it has no such widget.
    pub(crate) corrections: Option<Vec<TextEdit>>,
    /// A vim key sequence begun (see [`crate::keymode`]).
    pub(crate) pending_keys: Pending,
    /// A chat being opened and how many unread messages it had, to put the
    /// "unread" line in once its messages are loaded.
    pub(crate) opening: Option<(ChatRef, u32)>,
    /// The chat the user chose last, until the worker has opened it, and
    /// which choice that was: see [`Presenter::show_chat`].
    pub(crate) chosen: Option<(u64, ChatRef)>,
    pub(crate) choices: u64,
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
        let folders = app.folders();
        let changed = Arc::new(AtomicBool::new(true));
        let (flag, waker) = (Arc::clone(&changed), Arc::clone(&wake));
        app.store().subscribe(move |_| {
            flag.store(true, Ordering::Release);
            waker();
        });
        let inbox = Arc::new(Inbox { replies: Arc::default(), wake, asked: None });
        Self {
            app,
            inbox,
            acts: 0,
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
            jumped: false,
            page: 10,
            new_database: None,
            folders,
            client: String::new(),
            close_behavior: None,
            close_answer: None,
            appearance: None,
            spelling: None,
            scripts: scripts::Scripts::default(),
            reactors: reactors::Reactors::default(),
            corrections: None,
            pending_keys: Pending::None,
            opening: None,
            chosen: None,
            choices: 0,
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

    /// Says that the front end draws every [`UiStyle`], both key modes and
    /// both colour themes, so the settings, the commands and the status line
    /// offer them; `dark` is the colours the window starts with (the front
    /// end reads its command line and the preference `gui.theme`; a
    /// change is kept there). Style and keys are read from the preferences.
    /// Without this call the rows are not shown and the style is
    /// [`UiStyle::default`].
    pub fn offer_appearance(&mut self, dark: bool) {
        let preference = |key: &str| self.app.queries().preference(key);
        let style = UiStyle::from_preferences(preference(PREF_UI_STYLE).as_deref(), preference(PREF_MESSAGE_DENSITY).as_deref());
        let keys = KeyMode::from_preference(preference(PREF_KEY_MODE).as_deref());
        self.appearance = Some(Appearance { style, keys, dark });
        self.refresh_sheets();
    }

    /// A style or key mode asked for on the command line: used for this
    /// run, not kept.
    pub fn force_appearance(&mut self, style: Option<UiStyle>, keys: Option<KeyMode>) {
        if let Some(appearance) = &mut self.appearance {
            appearance.style = style.unwrap_or(appearance.style);
            appearance.keys = keys.unwrap_or(appearance.keys);
        }
        self.refresh_sheets();
    }

    /// The style, key mode and colours in use.
    pub fn appearance(&self) -> Appearance {
        self.appearance.unwrap_or_default()
    }

    /// A key press, before the front end's own key map: Esc stops a running
    /// script, and then for the key mode: in vim mode the keys of NORMAL (and
    /// Esc in INSERT) are used here and true is returned; otherwise, and for
    /// every key vim does not name, false: the front end's standard key map
    /// decides. See [`crate::keymode`].
    pub fn press(&mut self, press: KeyPress) -> bool {
        if let KeyPress { key: keymode::Key::Char(ch), command: false } = press {
            if self.spelling_key(ch) {
                return true;
            }
        }
        // Whatever has the keys, Esc first stops a script that is running.
        let escape = press == KeyPress::key(keymode::Key::Escape);
        if escape && self.modals.is_empty() && self.cancel_script() {
            self.pending_keys = Pending::None;
            return true;
        }
        if self.appearance().keys != KeyMode::Vim {
            return false;
        }
        let place = self.key_place();
        // Esc in a reply, an edit or a mention popup cancels that first.
        let busy = self.composer.mode() != &ComposerMode::New || self.composer.mention().is_some();
        if place == Place::Insert && busy {
            return false;
        }
        let (pending, outcome) = keymode::step(self.pending_keys, press, place);
        self.pending_keys = pending;
        match outcome {
            Outcome::Pass => false,
            Outcome::Wait => true,
            Outcome::Do(intents) => {
                for intent in intents {
                    self.handle(intent);
                }
                true
            }
        }
    }

    /// Where keys go, as the key mode sees it.
    fn key_place(&self) -> Place {
        match self.context() {
            Context::ChatList => Place::List,
            Context::Conversation => Place::Thread,
            Context::Composer => Place::Insert,
            _ => Place::Elsewhere,
        }
    }

    /// The status line: mode, chat, unread, servers, key hints, clock.
    pub fn status_line(&self) -> StatusLine {
        let appearance = self.appearance();
        let place = self.key_place();
        let vim = appearance.keys == KeyMode::Vim;
        let open = self.open_chat();
        let profile = self.state.active_profile().map(|p| p.display_name.clone()).unwrap_or_default();
        StatusLine {
            mode: vim.then(|| if place == Place::Insert { "INSERT" } else { "NORMAL" }),
            pending: self.pending_keys.shown(),
            chat: open.map(|chat| (crate::chat_list::prefix(chat), crate::chat_list::title(chat))),
            profile: profile.clone(),
            unread: self.state.unread_total(),
            servers: self.state.network,
            hints: if vim { keymode::vim_hints(place) } else { keymode::standard_hints(place) },
            keys: appearance.keys,
            clock: self.clock.clock(),
            notice: self.notice.clone(),
            author: self.current_author(),
            terminal_hints: keymode::terminal_hints(appearance.keys, place),
            prompt: open.map(|chat| crate::grid::prompt(&profile, &crate::chat_list::title(chat))).unwrap_or_default(),
            words: keymode::ActionWords::new(appearance.keys),
        }
    }

    /// The author of the current message, in full, unless it is the user.
    fn current_author(&self) -> Option<String> {
        let selected = self.conversation.selected()?;
        let open = self.state.open.as_ref()?;
        let message = open.messages.iter().find(|message| message.id == selected)?;
        match &message.sender {
            caute_domain::Sender::Me => None,
            caute_domain::Sender::Member { name, .. } => Some(name.clone()),
            _ => self.open_chat().map(crate::chat_list::title),
        }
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

    fn unlock(&mut self, passphrase: Option<caute_domain::Secret>, allow_upgrade: bool) {
        // `Unlock` needs the shared handle of the application, which a job does not get.
        let app = Arc::clone(&self.app);
        self.app.run(move |_| app.unlock().execute_secret(passphrase, allow_upgrade));
    }

    /// Runs a job on the worker thread, with the inbox to answer through.
    pub(crate) fn ask(&self, job: impl FnOnce(&App, &Inbox) -> Result<()> + Send + 'static) {
        let asked = Asked { from: self.whereabouts(), chat: self.open_ref() };
        let inbox = Inbox { asked: Some(asked), ..(*self.inbox).clone() };
        self.app.run(move |app| job(app, &inbox));
    }

    fn whereabouts(&self) -> Whereabouts {
        let kind = |modal: &Modal| match modal {
            Modal::Sheet(sheet) => Some(std::mem::discriminant(&sheet.kind)),
            _ => None,
        };
        Whereabouts { acts: self.acts, layers: self.modals.iter().map(|modal| (std::mem::discriminant(modal), kind(modal))).collect() }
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
        // One answer may lead to the next question (a key that waited for
        // words to be looked up then asks for suggestions).
        while self.wait_for_spelling() {
            self.sync();
        }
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
            self.take_state();
        }
        let replies = std::mem::take(&mut *self.inbox.replies.0.lock().unwrap_or_else(|p| p.into_inner()));
        for (asked, reply) in replies {
            match reply {
                Reply::Spelling(answer) => dirty |= self.spelling_answer(answer),
                Reply::Reactors { asked, found } => dirty |= self.reactors_answer(asked, found),
                Reply::Script { run, result } => dirty |= self.script_ended(run, result),
                reply => {
                    dirty = true;
                    self.apply(reply, asked);
                }
            }
        }
        if dirty {
            // A draft came back, or a mention's members.
            self.refresh_spelling(false);
            self.refresh_sheets();
        }
        dirty
    }

    /// The application's state as it is now, with the chat the user chose.
    pub(crate) fn take_state(&mut self) {
        self.state = self.app.store().snapshot();
        self.show_chosen();
        self.after_state_change();
    }

    pub(crate) fn after_state_change(&mut self) {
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
        self.forget_gone();
        self.forget_reactors();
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
                    self.jumped = true;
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

    /// Whether the selected message was gone to (a quoted or found one) since
    /// the last call: it is to be brought into view, also when it was the
    /// selected one before.
    pub fn take_jump(&mut self) -> bool {
        std::mem::take(&mut self.jumped)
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
            running: self.running_script(),
        }
    }

    pub fn chat_list(&self) -> ChatListView {
        self.list.view(&self.state, &self.clock, |chat| self.composer.draft_preview(chat))
    }

    /// The open conversation, when there is one.
    pub fn conversation(&self) -> Option<ConversationView> {
        let open = self.state.open.as_ref()?;
        let chat = self.state.chat(open.chat)?;
        Some(self.conversation.view_as(open, chat, &self.clock, self.state.active_profile()))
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
        // The pointer resting somewhere is not the user doing something: a
        // notice stays, and an answer still finds them where they were.
        if let Intent::HoverReaction(at) = intent {
            return self.hover_reaction(at);
        }
        let typed = Self::types(&intent);
        self.dispatch(intent);
        self.refresh_spelling(typed);
    }

    fn dispatch(&mut self, intent: Intent) {
        if intent == Intent::Quit {
            self.quit = true;
            return;
        }
        if !matches!(intent, Intent::Edit(_)) {
            self.notice = None;
        }
        // Everything is the user going on, except what a front end also asks
        // for by itself: more rows, the caret, and putting things in order.
        let by_itself = matches!(
            intent,
            Intent::Edit(TextEdit::SetCursor(_)) | Intent::LoadOlder | Intent::LoadNewer | Intent::Deselect | Intent::BackToWriting
        );
        self.acts += u64::from(!by_itself);
        let intent = match intent {
            // Shorthands of a few steps each, for a pointer.
            Intent::MessageActionOn { message, action } => {
                self.handle(Intent::SelectMessage(message));
                if let Some(chat) = self.open_ref() {
                    self.handle(Intent::MessagesAction { chat, messages: vec![message], action });
                }
                return;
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
            (UnlockStage::NewDatabase { .. }, Intent::Back) => {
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
    /// encryption, a passphrase is asked for twice. After a passphrase was
    /// refused the user wants one: Enter on the emptied field (once too
    /// often, or held down) is then no choice; Escape starts over.
    fn choose_passphrase(&mut self) {
        let typed = self.passphrase.take_secret();
        let (first, problem) = self.new_database.take().unwrap_or_default();
        let chosen = match first {
            None if typed.is_empty() && problem.is_some() => {
                let problem = "Nothing was typed. Type a passphrase, or press Escape to start over.";
                self.new_database = Some((None, Some(problem.to_owned())));
                return;
            }
            None if typed.is_empty() => None,
            None => {
                self.new_database = Some(match caute_domain::passphrase_problem(typed.expose()) {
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
        self.app.run(move |_| app.unlock().create(chosen.as_ref().map(caute_domain::Secret::expose)));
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

    fn apply(&mut self, reply: Reply, asked: Option<Asked>) {
        // The user still waits where this was asked for.
        let here = asked.as_ref().is_none_or(|asked| asked.from == self.whereabouts());
        match reply {
            Reply::Notice(text) => self.say(text),
            Reply::Update(update) => {
                for modal in &mut self.modals {
                    if let Modal::Sheet(sheet) = modal {
                        (update.0)(&mut sheet.kind);
                    }
                }
            }
            Reply::Prepared { preview, .. } if !here => {
                self.say(format!("The link leads to {}. The chat is in the list: open it to connect.", preview.name));
            }
            Reply::Prepared { chat, preview } => {
                self.close_layers();
                self.handle_main(Intent::OpenChat(chat));
                // The chat's own "connect" menu gives way to the fuller preview.
                self.close_layers();
                self.push(Modal::Sheet(crate::modal::Sheet::new(crate::modal::SheetKind::LinkPreview { chat, preview, message: String::new() })));
            }
            Reply::Show(chat) if !here => {
                // What the job itself said comes first.
                if let (None, Some(row)) = (&self.notice, self.state.chat(chat)) {
                    self.say(format!("Done: see {} in the chat list.", crate::chat_list::title(row)));
                }
            }
            Reply::Show(chat) => {
                self.close_layers();
                self.handle_main(Intent::OpenChat(chat));
            }
            Reply::Opened { choice } => self.chat_opened(choice),
            Reply::NotSent { chat, content, reason } => self.not_sent(chat, content, reason, here),
            Reply::CloseLayers => self.close_layers(),
            Reply::CloseLayersHere if here => self.close_layers(),
            Reply::CloseLayersHere => {}
            Reply::NewDatabase => {
                self.close_layers();
                self.passphrase.take();
                self.new_database = Some((None, None));
            }
            Reply::Attach(_) if asked.is_some_and(|asked| asked.chat != self.open_ref()) => {
                self.say("The picture was not attached: another chat is open now.");
            }
            Reply::Attach(path) => {
                self.composer.attach(path);
                if here {
                    self.set_focus(Focus::Composer);
                }
            }
            Reply::CloseTop => {
                if here {
                    self.modals.pop();
                }
            }
            Reply::Members { group, members } => {
                if self.open_ref() == Some(ChatRef::Group(group)) {
                    self.composer.set_members(group, members.clone());
                    self.conversation.set_members(&members);
                }
                self.sheet_reply(Reply::Members { group, members });
            }
            Reply::Found { chat, messages } => self.search_results(chat, &messages),
            Reply::Plan { link, plan } => self.show_plan(link, plan, here),
            other => self.sheet_reply(other),
        }
    }
}
