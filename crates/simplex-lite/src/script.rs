//! Steps given on the command line (`--open-chat`, `--show`, `--type`):
//! each runs once the program is ready for it. For screenshots and for
//! driving a window without touching the pointer.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use sx_presentation::conversation::Row;
use sx_presentation::modal::{Modal, SheetKind, SheetLine};
use sx_domain::ChatRef;
use sx_presentation::{Focus, Intent, MessageAction, Presenter, Screen, ScriptIntent, SettingsIntent, SettingsPage, SpellingIntent, UnlockStage};

/// One scripted step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Type this passphrase on the unlock screen.
    Unlock(String),
    /// Open the chat with this name.
    OpenChat(String),
    /// Bring something on screen, by name.
    Show(String),
    /// Put this text into the composer.
    Type(String),
    /// Press the send button.
    Send,
    /// Attach the file at this path to the message being written.
    Attach(String),
    /// Fill in and submit the form of the first profile.
    Profile(String),
    /// Create a one-time invitation and write its link into this file.
    Invite(PathBuf),
    /// Connect through this link, agreeing to what the plan says.
    Connect(String),
    /// Go on when the open chat has a message containing this text.
    WaitText(String),
    /// Go on after this many milliseconds.
    Wait(u64),
    /// Save every received file of the open chat into this folder.
    SaveFiles(PathBuf),
}

/// How far a step of several moves has got.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Progress {
    #[default]
    NotStarted,
    Asked,
    /// The question that followed was answered.
    Answered,
}

/// The names `--show` takes.
pub const SHOWABLE: &[&str] = &[
    "new-chat", "connect", "address", "new-group", "chat-info", "chat-menu", "message-menu", "message-info", "forward",
    "react", "reply", "select", "receive", "search", "attach", "timer", "settings", "profiles", "tags", "menu", "help",
    "chat-list", "quit", "reports", "network", "servers", "database", "delete-database", "delete-profile", "privacy",
    "picture", "link", "current", "normal-mode", "spelling", "suggestions", "scripts", "scripts-folder",
];

/// Where the script's complaints go: the terminal the program was started
/// from (the core's output is kept off it).
pub type Say = std::sync::Arc<dyn Fn(&str) + Send + Sync>;

#[derive(Default)]
pub struct Script {
    say: Option<Say>,
    steps: VecDeque<Step>,
    /// A chat that was asked for and has to be on screen before the next step.
    awaited: Option<String>,
    progress: Progress,
    /// When the step in front began to wait.
    since: Option<Instant>,
    /// Messages whose file was saved by `SaveFiles`.
    saved: std::collections::HashSet<sx_domain::MessageId>,
    /// A picture the shell is to show whole (`--show picture`).
    picture: Option<sx_domain::MessageId>,
}

/// How long a step waits for what it needs (a contact to connect, a
/// message to arrive) before it is given up.
const PATIENCE: Duration = Duration::from_secs(180);

impl std::fmt::Debug for Script {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Script").field("steps", &self.steps).field("awaited", &self.awaited).finish_non_exhaustive()
    }
}

impl Script {
    pub fn new(steps: Vec<Step>) -> Self {
        Self { steps: steps.into(), ..Self::default() }
    }

    /// Complaints go through `say` instead of standard error.
    pub fn with_say(mut self, say: Say) -> Self {
        self.say = Some(say);
        self
    }

    fn say(&self, text: &str) {
        match &self.say {
            Some(say) => say(text),
            None => eprintln!("{text}"),
        }
    }

    /// The message whose picture `--show picture` wants shown whole; asked once.
    pub fn take_picture(&mut self) -> Option<sx_domain::MessageId> {
        self.picture.take()
    }

    pub fn is_done(&self) -> bool {
        self.steps.is_empty() && self.awaited.is_none()
    }

    /// Runs the next step if the program is ready for it. True when the
    /// presenter was given something to do (or the script moved on).
    pub fn step(&mut self, presenter: &mut Presenter) -> bool {
        if let Some(name) = &self.awaited {
            let there = presenter.conversation().is_some_and(|view| view.title.eq_ignore_ascii_case(name) && !view.loading);
            if !there {
                return false;
            }
            self.awaited = None;
        }
        let Some(step) = self.steps.front().cloned() else {
            return false;
        };
        let waited = self.since.get_or_insert_with(Instant::now).elapsed();
        let done = match self.attempt(&step, presenter, waited) {
            Some(done) => done,
            None if waited > PATIENCE => {
                self.say(&format!("simplex-lite: gave up waiting at the step {step:?}"));
                true
            }
            None => return false,
        };
        if done {
            self.steps.pop_front();
            self.progress = Progress::NotStarted;
            self.since = None;
        }
        true
    }

    /// Tries a step. `None`: not ready yet; `Some(false)`: something was
    /// done and the step goes on; `Some(true)`: the step is through.
    fn attempt(&mut self, step: &Step, presenter: &mut Presenter, waited: Duration) -> Option<bool> {
        let screen = presenter.screen();
        match step {
            Step::Wait(ms) => return (waited >= Duration::from_millis(*ms)).then_some(true),
            Step::Unlock(passphrase) => {
                return match screen {
                    Screen::Unlock(view) if view.stage == UnlockStage::Prompt => {
                        presenter.handle(Intent::Paste(passphrase.clone()));
                        presenter.handle(Intent::Activate);
                        Some(true)
                    }
                    // Still opening: wait. Anything else needs no passphrase.
                    Screen::Unlock(view) if view.stage == UnlockStage::Busy => None,
                    _ => Some(true),
                };
            }
            Step::Profile(name) => {
                return match screen {
                    Screen::FirstProfile(form) => {
                        presenter.handle(Intent::Paste(name.clone()));
                        for _ in 0..form.fields.len() {
                            presenter.handle(Intent::Activate);
                        }
                        Some(true)
                    }
                    Screen::Main => Some(true),
                    // A new database: go on without a passphrase (scratch data).
                    Screen::Unlock(view) if matches!(view.stage, UnlockStage::NewDatabase { .. }) && self.progress == Progress::NotStarted => {
                        presenter.handle(Intent::Activate);
                        self.progress = Progress::Asked;
                        Some(false)
                    }
                    _ => None,
                };
            }
            _ if screen != Screen::Main => return None,
            _ => {}
        }
        // Writing waits until the open chat can be written to (a contact
        // that is still connecting cannot).
        let writable = presenter.composer().is_some_and(|composer| composer.disabled.is_none());
        if matches!(step, Step::Type(_) | Step::Send | Step::Attach(_)) && !writable && self.progress == Progress::NotStarted {
            return None;
        }
        match step {
            Step::OpenChat(name) => {
                let list = presenter.chat_list();
                let row = list.rows.iter().find(|row| row.title.eq_ignore_ascii_case(name))?;
                presenter.handle(Intent::OpenChat(row.chat));
                if row.chat.is_conversation() {
                    self.awaited = Some(row.title.clone());
                }
            }
            Step::Type(text) => {
                presenter.handle(Intent::Focus(Focus::Composer));
                presenter.handle(Intent::Paste(text.clone()));
            }
            Step::Send => {
                presenter.handle(Intent::Focus(Focus::Composer));
                presenter.handle(Intent::Activate);
            }
            Step::Attach(path) => {
                // The file browser may fill in later (the real core lists the
                // folder through a port), so the path goes in once it is up.
                if self.progress == Progress::NotStarted {
                    presenter.handle(Intent::ShowAttach);
                    self.progress = Progress::Asked;
                }
                if !matches!(presenter.modals().last(), Some(Modal::Files(_))) {
                    return None;
                }
                presenter.handle(Intent::Paste(path.clone()));
            }
            Step::WaitText(text) => {
                let view = presenter.conversation()?;
                let found = view.rows.iter().any(|row| matches!(row, Row::Message(message) if message.text.to_plain().contains(text.as_str())));
                return found.then_some(true);
            }
            Step::Invite(file) => {
                if self.progress == Progress::NotStarted {
                    presenter.handle(Intent::ShowNewChat);
                    presenter.handle(Intent::CreateInvitation);
                    self.progress = Progress::Asked;
                    return Some(false);
                }
                let link = presenter.modals().iter().find_map(|modal| match modal {
                    Modal::Sheet(sheet) => match &sheet.kind {
                        SheetKind::NewChat { invitation: Some(pending), .. } => pending.link.clone(),
                        _ => None,
                    },
                    _ => None,
                })?;
                if let Err(error) = std::fs::write(file, &link) {
                    self.say(&format!("simplex-lite: {}: {error}", file.display()));
                }
                // The steps after this one want the chats, not the sheet.
                close_layers(presenter);
            }
            Step::Connect(link) => {
                if self.progress == Progress::NotStarted {
                    presenter.handle(Intent::ShowConnectForm);
                    presenter.handle(Intent::Paste(link.clone()));
                    presenter.handle(Intent::Activate);
                    self.progress = Progress::Asked;
                    return Some(false);
                }
                // The plan comes back as a question, or (core 7.1) as the
                // sheet of a prepared chat; agreeing connects.
                match presenter.modals().last() {
                    Some(Modal::Confirm(_) | Modal::Menu(_)) => {
                        presenter.handle(Intent::Pick(0));
                        self.progress = Progress::Answered;
                    }
                    Some(Modal::Sheet(sheet)) => {
                        // Chosen as a click on the line would choose it.
                        let line = sheet.lines.iter().position(|line| {
                            matches!(line, SheetLine::Action { intent: Intent::ConnectPrepared { incognito: false, .. }, .. })
                        })?;
                        presenter.handle(Intent::Pick(line));
                        close_layers(presenter);
                        self.progress = Progress::Answered;
                    }
                    Some(_) => return None,
                    // The plan is still on its way (the form closed before
                    // its answer came); a link that connects without a
                    // question is taken as done after a while.
                    None if self.progress != Progress::Answered && waited < Duration::from_secs(20) => return None,
                    None => {}
                }
            }
            Step::SaveFiles(dir) => {
                if !presenter.modals().is_empty() {
                    return None;
                }
                let next = presenter.conversation().and_then(|view| {
                    view.rows.iter().find_map(|row| match row {
                        Row::Message(message) if !self.saved.contains(&message.id) => message
                            .file
                            .as_ref()
                            .filter(|file| file.incoming && file.actions.contains(&MessageAction::SaveFile))
                            .map(|file| (message.id, file.name.clone())),
                        _ => None,
                    })
                });
                let Some((id, name)) = next else {
                    return Some(true);
                };
                self.saved.insert(id);
                // As the file chooser's answer goes: through the typed-path form.
                presenter.handle(Intent::MessageActionOn { message: id, action: MessageAction::SaveFile });
                if matches!(presenter.modals().last(), Some(Modal::Files(_))) {
                    presenter.handle(Intent::ShowPathForm);
                    presenter.handle(Intent::Edit(sx_presentation::TextEdit::Clear));
                    presenter.handle(Intent::Edit(sx_presentation::TextEdit::Insert(dir.join(&name).to_string_lossy().into_owned())));
                    presenter.handle(Intent::Activate);
                }
                return Some(false);
            }
            Step::Show(what) if what == "picture" => {
                // The newest picture whose file is here, once its preview is.
                let view = presenter.conversation()?;
                let found = view.rows.iter().rev().find_map(|row| match row {
                    Row::Message(message) => message
                        .picture
                        .as_ref()
                        .filter(|picture| picture.file.is_some() && !picture.video)
                        .map(|_| message.id),
                    _ => None,
                });
                self.picture = Some(found?);
            }
            Step::Show(what) => {
                if let Err(problem) = show(presenter, what) {
                    self.say(&problem);
                }
            }
            Step::Unlock(_) | Step::Profile(_) | Step::Wait(_) => {}
        }
        Some(true)
    }
}

/// Closes what is open over the main screen (as Esc would, a few times).
fn close_layers(presenter: &mut Presenter) {
    for _ in 0..8 {
        if presenter.modals().is_empty() {
            return;
        }
        presenter.handle(Intent::Back);
    }
}

/// Selects the newest message, as Up from the composer does.
fn select_newest(presenter: &mut Presenter) {
    presenter.handle(Intent::Focus(Focus::Conversation));
    presenter.handle(Intent::Up);
}

fn show(presenter: &mut Presenter, what: &str) -> Result<(), String> {
    let simple = match what {
        "new-chat" => Intent::ShowNewChat,
        "connect" => Intent::ShowConnectForm,
        "address" => Intent::ShowAddress,
        "new-group" => Intent::ShowNewGroup,
        "chat-info" => Intent::ShowChatInfo(None),
        "chat-menu" => Intent::ShowChatMenu(None),
        "attach" => Intent::ShowAttach,
        "timer" => Intent::ShowTimerMenu,
        "settings" => Intent::ShowSettings,
        "profiles" => Intent::ShowProfiles,
        "tags" => Intent::ShowTagList,
        "menu" => Intent::ShowMainMenu,
        "help" => Intent::ShowHelp,
        "quit" => Intent::ConfirmQuit,
        "chat-list" => Intent::Focus(Focus::ChatList),
        "search" => Intent::StartChatSearch,
        "network" => Intent::Settings(SettingsIntent::Show(SettingsPage::Network)),
        "servers" => Intent::Settings(SettingsIntent::Show(SettingsPage::Servers)),
        "database" => Intent::Settings(SettingsIntent::Show(SettingsPage::Database)),
        "privacy" => Intent::Settings(SettingsIntent::Show(SettingsPage::Privacy)),
        "spelling" => Intent::Spelling(SpellingIntent::ShowPage),
        "suggestions" => Intent::Spelling(SpellingIntent::SuggestNext),
        "scripts" => Intent::Scripts(ScriptIntent::ShowList),
        "scripts-folder" => Intent::Scripts(ScriptIntent::ShowFolder),
        "link" => link_in_open_chat(presenter)?,
        "delete-database" => Intent::Settings(SettingsIntent::ConfirmDeleteAllData),
        "reports" => match presenter.conversation().map(|view| view.chat) {
            Some(ChatRef::Group(group)) => Intent::ShowReports(group),
            _ => return Err("simplex-lite: --show reports needs an open group".to_owned()),
        },
        "delete-profile" => match presenter.state().profiles.iter().find(|profile| !profile.active && !profile.hidden) {
            Some(profile) => Intent::ConfirmDeleteProfile(profile.id),
            None => return Err("simplex-lite: --show delete-profile needs a second profile".to_owned()),
        },
        "receive" => {
            // The newest message whose file can be asked for.
            let wanted = presenter.conversation().and_then(|view| {
                view.rows.iter().rev().find_map(|row| match row {
                    Row::Message(message) if message.actions.contains(&MessageAction::ReceiveFile) => Some(message.id),
                    _ => None,
                })
            });
            match wanted {
                Some(id) => {
                    presenter.handle(Intent::SelectMessage(id));
                    Intent::Message(MessageAction::ReceiveFile)
                }
                None => return Ok(()),
            }
        }
        "current" => {
            select_newest(presenter);
            return Ok(());
        }
        "normal-mode" => {
            // Vim keys, the composer left: the NORMAL prompt is on screen.
            presenter.handle(Intent::Appearance(sx_presentation::AppearanceIntent::SetKeyMode(
                sx_presentation::appearance::KeyMode::Vim,
            )));
            Intent::Focus(Focus::Conversation)
        }
        "message-menu" | "message-info" | "forward" | "react" | "reply" | "select" => {
            select_newest(presenter);
            match what {
                "message-menu" => Intent::ShowMessageMenu,
                "message-info" => Intent::Message(MessageAction::Info),
                "forward" => Intent::Message(MessageAction::Forward),
                "react" => Intent::Message(MessageAction::React),
                "reply" => Intent::Message(MessageAction::Reply),
                _ => Intent::ToggleMark,
            }
        }
        other => return Err(format!("simplex-lite: --show does not know {other}; it knows: {}", SHOWABLE.join(", "))),
    };
    presenter.handle(simple);
    Ok(())
}

/// What a click on the newest link of the open chat whose text is not its
/// target asks for (`--show link`).
fn link_in_open_chat(presenter: &Presenter) -> Result<Intent, String> {
    let view = presenter.conversation().ok_or("simplex-lite: --show link needs an open chat")?;
    view.rows
        .iter()
        .rev()
        .find_map(|row| match row {
            Row::Message(message) => message.text.0.iter().find_map(|span| match &span.format {
                sx_domain::Format::Link { target } if span.text != *target => {
                    Some(Intent::OpenLink { target: target.clone(), shown: Some(span.text.clone()) })
                }
                _ => None,
            }),
            _ => None,
        })
        .ok_or_else(|| "simplex-lite: --show link found no link whose text differs from its target".to_owned())
}
