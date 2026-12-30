//! Commands on messages and on the composer.

use std::path::{Path, PathBuf};

use caute_application::usecases::messages::Deleting;
use caute_application::{App, Result};
use caute_domain::{ChatRef, DeleteMode, Message, MessageId, Reaction, TransferDirection};

use super::{Presenter, Reply};
use crate::chat_list::{summary, title};
use crate::composer::{expand_path, ComposerMode, Draft, TIMERS};
use crate::conversation::{links, message_actions, selection_actions, to_markdown, SearchHit};
use crate::files::{BrowsePurpose, Chosen, FileBrowser, PREF_ATTACH_DIR, PREF_SAVE_DIR, PREF_SHOW_HIDDEN};
use crate::format::{duration_label, local};
use crate::intent::{Focus, Intent, MessageAction, ReportReason};
use crate::modal::{Confirm, Field, Form, FormPurpose, Menu, MenuItem, Modal, Sheet, SheetKind};

/// The reactions offered, as in the classic app.
pub const REACTIONS: [&str; 8] = ["👍", "👎", "😀", "😂", "😢", "❤", "🚀", "✅"];

/// Loads the newest messages of the open chat if they are not. Asked on the
/// worker thread, where a chat chosen just before has been loaded by then.
pub(super) fn go_to_end(app: &App, chat: ChatRef) -> Result<()> {
    let detached = app.store().read(|state| state.open.as_ref().is_some_and(|open| open.chat == chat && open.detached));
    if detached { app.open_latest().execute(chat) } else { Ok(()) }
}

impl Presenter {
    /// The messages an action applies to, when all of them are still loaded.
    fn targets(&self) -> Vec<Message> {
        self.conversation.targets().into_iter().filter_map(|id| self.loaded(id).cloned()).collect()
    }

    /// What the selection allows, by the domain rules.
    fn allowed(&self) -> Vec<MessageAction> {
        let (Some(chat), targets) = (self.open_chat(), self.targets()) else {
            return Vec::new();
        };
        if self.conversation.marked().is_empty() {
            targets.first().map(|message| message_actions(message, chat)).unwrap_or_default()
        } else {
            selection_actions(&targets.iter().collect::<Vec<_>>(), chat)
        }
    }

    /// The intent of a menu's entry: the action on what is selected now.
    /// The selection can change while the menu is open (a message is
    /// deleted, a jump arrives).
    fn on_targets(&self) -> Option<impl Fn(MessageAction) -> Intent> {
        let (chat, messages) = (self.open_ref()?, self.conversation.targets());
        Some(move |action| Intent::MessagesAction { chat, messages: messages.clone(), action })
    }

    pub(crate) fn show_message_menu(&mut self) {
        let actions = self.allowed();
        let Some(intent) = self.on_targets().filter(|_| !actions.is_empty()) else {
            return;
        };
        let marked = self.conversation.marked().len();
        let mut items: Vec<MenuItem> = actions
            .into_iter()
            .map(|action| {
                // Every way of deleting asks before it deletes.
                let item = MenuItem::new(action.label(), intent(action));
                match action {
                    MessageAction::DeleteForMe | MessageAction::DeleteForEveryone | MessageAction::Moderate => {
                        MenuItem { label: format!("{}…", action.label()), ..item }.danger()
                    }
                    MessageAction::CancelFile => MenuItem { label: format!("{}…", action.label()), ..item },
                    _ => item,
                }
            })
            .collect();
        let title = if marked > 0 {
            items.push(MenuItem::new("Clear selection", Intent::ClearMarks));
            format!("{marked} selected")
        } else {
            "Message".to_owned()
        };
        self.push(Modal::Menu(Menu::new(title, items)));
    }

    /// The ways the selection may be deleted. One way goes straight to its
    /// question; several are offered as a menu first.
    pub(crate) fn show_delete_menu(&mut self) {
        let ways: Vec<MessageAction> = self
            .allowed()
            .into_iter()
            .filter(|a| matches!(a, MessageAction::DeleteForMe | MessageAction::DeleteForEveryone | MessageAction::Moderate))
            .collect();
        match ways.as_slice() {
            [] => {}
            [only] => self.message_action(*only),
            several => {
                let Some(intent) = self.on_targets() else {
                    return;
                };
                let items = several
                    .iter()
                    .map(|action| MenuItem::new(format!("{}…", action.label()), intent(*action)).danger())
                    .collect();
                let count = self.conversation.targets().len();
                let title = if count == 1 { "Delete message".to_owned() } else { format!("Delete {count} messages") };
                self.push(Modal::Menu(Menu::new(title, items)));
            }
        }
    }

    /// Asks before deleting; agreeing runs `DeleteMessages`.
    fn confirm_delete(&mut self, ids: Vec<MessageId>, deleting: Deleting) {
        let what = match ids.len() {
            1 => "message".to_owned(),
            count => format!("{count} messages"),
        };
        let (title, text, label) = match deleting {
            Deleting::Own(DeleteMode::ForMe) => (
                format!("Delete {what} for me?"),
                "Deleted from this device only. This cannot be undone.",
                "Delete for me",
            ),
            Deleting::Own(DeleteMode::ForEveryone) => (
                format!("Delete {what} for everyone?"),
                "Deleted, or marked as deleted, for everyone in the chat, as the chat's settings say. This cannot be undone.",
                "Delete for everyone",
            ),
            Deleting::Moderate => (
                format!("Delete the member's {what}?"),
                "Deleted for all members of the group. This cannot be undone.",
                "Delete for all members",
            ),
        };
        self.push(Modal::Confirm(Confirm::new(title, text, label, Intent::DeleteMessages { ids, deleting }).danger()));
    }

    /// Runs an action on the selection, if the rules allow it there.
    pub(crate) fn message_action(&mut self, action: MessageAction) {
        let Some(chat) = self.open_ref() else {
            return;
        };
        let (targets, allowed) = (self.targets(), self.allowed());
        self.act_on(chat, &targets, &allowed, action);
    }

    /// Runs an action on these messages, if they are all still there and
    /// the rules allow it.
    pub(crate) fn action_on(&mut self, chat: ChatRef, ids: &[MessageId], action: MessageAction) {
        let targets: Vec<Message> = ids.iter().filter_map(|id| self.loaded(*id).cloned()).collect();
        let Some(row) = self.open_chat().filter(|row| row.chat == chat && targets.len() == ids.len()) else {
            return self.say(caute_application::AppError::NotFound("The message".to_owned()).to_string());
        };
        let allowed = match targets.as_slice() {
            [only] => message_actions(only, row),
            several => selection_actions(&several.iter().collect::<Vec<_>>(), row),
        };
        self.act_on(chat, &targets, &allowed, action);
    }

    fn act_on(&mut self, chat: ChatRef, targets: &[Message], allowed: &[MessageAction], action: MessageAction) {
        let Some(first) = targets.first().cloned() else {
            return;
        };
        if !allowed.contains(&action) {
            self.say(format!("\"{}\" is not possible for this message.", action.label()));
            return;
        }
        let id = first.id;
        let ids: Vec<MessageId> = targets.iter().map(|m| m.id).collect();
        match action {
            MessageAction::Reply => {
                let author = self.author(&first);
                self.composer.set_mode(ComposerMode::Reply { message: id, author, preview: summary(&first) });
                self.set_focus(Focus::Composer);
            }
            MessageAction::Edit => {
                self.composer.start_edit(id, to_markdown(&first.text));
                self.set_focus(Focus::Composer);
            }
            MessageAction::Copy => {
                let text = targets.iter().map(|m| m.text.to_plain()).collect::<Vec<_>>().join("\n");
                self.copy(text);
            }
            MessageAction::Forward => {
                self.push(Modal::Sheet(Sheet::new(SheetKind::ForwardPicker { from: chat, ids }).with_filter()));
            }
            MessageAction::React => {
                let items = REACTIONS
                    .iter()
                    .map(|emoji| {
                        let mine = first.reactions.iter().any(|r| r.mine && r.reaction.0 == *emoji);
                        let item = MenuItem::new(*emoji, Intent::ReactWith { message: id, emoji: (*emoji).to_owned() });
                        if mine { item.hint("remove") } else { item }
                    })
                    .collect();
                self.push(Modal::Menu(Menu::new("React", items)));
            }
            MessageAction::DeleteForMe => self.confirm_delete(ids, Deleting::Own(DeleteMode::ForMe)),
            MessageAction::DeleteForEveryone => self.confirm_delete(ids, Deleting::Own(DeleteMode::ForEveryone)),
            MessageAction::Moderate => self.confirm_delete(ids, Deleting::Moderate),
            MessageAction::Info => {
                self.push(Modal::Sheet(Sheet::new(SheetKind::MessageInfo { message: id, details: None, reactions: Vec::new() })));
                let who_reacted = self.who_reacted(id);
                self.ask(move |app, inbox| {
                    let details = app.queries().message_details(chat, id)?;
                    // The rest of the sheet is worth showing without them.
                    let reactions = who_reacted(app).unwrap_or_default();
                    inbox.post(Reply::MessageInfo { message: id, details, reactions });
                    Ok(())
                });
            }
            MessageAction::Select => self.conversation.toggle_mark(id),
            MessageAction::Retry => {
                let text = to_markdown(&first.text);
                self.app.run(move |app| app.retry_send().execute(chat, id, &text));
            }
            MessageAction::ReceiveFile => self.app.run(move |app| app.receive_file().execute(chat, id)),
            MessageAction::CancelFile => {
                let sending = first.file.as_ref().is_some_and(|file| file.direction == TransferDirection::Sending);
                let (title, text) = if sending {
                    ("Stop sending file?", "Sending file will be stopped.")
                } else {
                    ("Stop receiving file?", "Receiving file will be stopped.")
                };
                self.push(Modal::Confirm(Confirm::new(title, text, "Stop", Intent::CancelFile(id)).danger()));
            }
            MessageAction::OpenFile => {
                let name = first.file.as_ref().map(|f| f.name.clone()).unwrap_or_default();
                self.ask(move |app, inbox| {
                    app.open_file().execute(chat, id)?;
                    inbox.notice(format!("Opened {name}"));
                    Ok(())
                });
            }
            MessageAction::SaveFile => {
                let name = first.file.as_ref().map(|f| f.name.clone()).unwrap_or_default();
                self.browse(BrowsePurpose::Save { message: id, name });
            }
            MessageAction::ShowQuoted => {
                if let Some(quoted) = first.quote.and_then(|quote| quote.message) {
                    self.jump_to(quoted);
                }
            }
            MessageAction::OpenLink => match links(&first).as_slice() {
                [] => {}
                [(target, shown)] => self.command(Intent::OpenLink { target: target.clone(), shown: shown.clone() }),
                several => {
                    let items = several
                        .iter()
                        .map(|(target, shown)| {
                            let label = shown.as_ref().map_or_else(|| target.clone(), |shown| format!("{shown} ({target})"));
                            MenuItem::new(label, Intent::OpenLink { target: target.clone(), shown: shown.clone() })
                        })
                        .collect();
                    self.push(Modal::Menu(Menu::new("Open link", items)));
                }
            },
            MessageAction::Reveal => self.conversation.toggle_reveal(id),
            MessageAction::WhoReacted => self.show_reactors(id),
            MessageAction::Report => {
                let items = ReportReason::ALL
                    .iter()
                    .map(|reason| MenuItem::new(reason.label(), Intent::ShowReportForm { message: id, reason: *reason }))
                    .collect();
                self.push(Modal::Menu(Menu::new("Report reason?", items)));
            }
        }
    }

    pub(crate) fn show_report_form(&mut self, message: MessageId, reason: ReportReason) {
        let form = Form::new(
            format!("Report: {}", reason.label().to_lowercase()),
            FormPurpose::Report { message, reason },
            vec![Field::new("Comment (optional)")],
        )
        .note("Only the group's moderators will see the report.")
        .submit("Report");
        self.push(Modal::Form(form));
    }

    pub(crate) fn report(&mut self, message: MessageId, reason: ReportReason, comment: String) {
        let Some(ChatRef::Group(group)) = self.open_ref() else {
            return self.say("Only messages of a group can be reported.");
        };
        self.ask(move |app, inbox| {
            app.report_message().execute(group, message, reason.code(), &comment)?;
            inbox.notice("Report sent to moderators.");
            Ok(())
        });
    }

    // ---- files: browsing, attaching, saving

    /// One of the front end's own settings (keys under `gui.`, `files.`,
    /// `window.`); empty counts as unset. Reads the preferences store, which
    /// is quick and local.
    pub fn preference(&self, key: &str) -> Option<String> {
        self.app.queries().preference(key)
    }

    /// Remembers one of the front end's own settings (see [`Presenter::preference`]).
    pub fn remember(&self, key: &str, value: String) {
        let key = key.to_owned();
        // A setting that cannot be stored is not worth interrupting the user for.
        self.app.run(move |app| {
            let _ = app.save_setting().execute(&key, &value);
            Ok(())
        });
    }

    /// Opens the file browser where it was last used for this purpose.
    pub(crate) fn browse(&mut self, purpose: BrowsePurpose) {
        let folders = std::sync::Arc::clone(&self.folders);
        let key = match purpose {
            BrowsePurpose::Attach => PREF_ATTACH_DIR,
            BrowsePurpose::Save { .. } => PREF_SAVE_DIR,
        };
        let start = self.preference(key).map(PathBuf::from).unwrap_or_else(|| {
            let downloads = folders.home().join("Downloads");
            match purpose {
                BrowsePurpose::Save { .. } if folders.is_dir(&downloads) => downloads,
                _ => folders.home(),
            }
        });
        let show_hidden = self.preference(PREF_SHOW_HIDDEN).is_some_and(|value| value == "true");
        self.push(Modal::Files(FileBrowser::open(purpose, &start, show_hidden, &*folders)));
    }

    fn browser(&mut self) -> Option<&mut FileBrowser> {
        self.modals.iter_mut().rev().find_map(|modal| match modal {
            Modal::Files(browser) => Some(browser),
            _ => None,
        })
    }

    /// The typed-path form, for those who know where the file is.
    pub(crate) fn show_path_form(&mut self) {
        let Some(browser) = self.browser() else {
            return;
        };
        let dir = browser.dir.to_string_lossy().into_owned();
        let dir = if dir.ends_with('/') { dir } else { format!("{dir}/") };
        let form = match browser.purpose.clone() {
            BrowsePurpose::Attach => Form::new("Attach a file", FormPurpose::AttachFile, vec![Field::new("Path").starting_with(dir)])
                .note("Type the path of the file. ~ is your home folder. Pictures (jpg, png, gif, webp) are sent as images.")
                .submit("Attach"),
            BrowsePurpose::Save { message, name } => {
                Form::new("Save file", FormPurpose::SaveFile(message), vec![Field::new("Save as").with_text(format!("{dir}{name}"))])
                    .note("Typing replaces the suggested path; the arrow keys keep it for editing. A folder keeps the file's name.")
                    .submit("Save")
            }
        };
        self.push(Modal::Form(form));
    }

    /// A path pasted into the browser: a folder is shown, a file is the choice.
    pub(crate) fn paste_path(&mut self, text: &str) {
        let folders = std::sync::Arc::clone(&self.folders);
        let path = expand_path(text, &self.folders.home());
        let Some(browser) = self.browser() else {
            return;
        };
        if path.is_absolute() && folders.is_dir(&path) {
            browser.enter(&path, &*folders);
        } else if path.is_absolute() && folders.is_file(&path) && browser.purpose == BrowsePurpose::Attach {
            self.chosen(Chosen::File(path));
        } else {
            browser.edit(&crate::text::TextEdit::Insert(text.to_owned()));
        }
    }

    fn close_browser(&mut self) {
        self.modals.retain(|modal| !matches!(modal, Modal::Files(_)));
    }

    /// What the browser (or the typed-path form) decided.
    pub(crate) fn chosen(&mut self, chosen: Chosen) {
        let parent = |path: &Path| path.parent().map(|dir| dir.to_string_lossy().into_owned());
        match chosen {
            Chosen::File(path) => {
                if let Some(dir) = parent(&path) {
                    self.remember(PREF_ATTACH_DIR, dir);
                }
                self.close_browser();
                self.composer.attach(path);
                self.set_focus(Focus::Composer);
            }
            Chosen::SaveTo { message, path } => {
                let text = path.to_string_lossy().into_owned();
                if self.folders.is_file(&path) {
                    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    self.push(Modal::Confirm(
                        Confirm::new(
                            format!("Replace {name}?"),
                            format!("{text} exists already. Its content will be lost."),
                            "Replace",
                            Intent::SaveFileTo { message, path: text },
                        )
                        .danger(),
                    ));
                } else {
                    self.save_file_to(message, path);
                }
            }
        }
    }

    pub(crate) fn save_file_to(&mut self, message: MessageId, path: PathBuf) {
        let Some(chat) = self.open_ref() else {
            return;
        };
        if let Some(dir) = path.parent() {
            self.remember(PREF_SAVE_DIR, dir.to_string_lossy().into_owned());
        }
        self.close_browser();
        self.ask(move |app, inbox| {
            app.save_file().execute(chat, message, &path)?;
            inbox.notice(format!("Saved to {}", path.display()));
            Ok(())
        });
    }

    fn author(&self, message: &Message) -> String {
        match &message.sender {
            caute_domain::Sender::Me => "yourself".to_owned(),
            caute_domain::Sender::Contact => self.open_chat().map(title).unwrap_or_default(),
            caute_domain::Sender::Member { name, .. } => name.clone(),
        }
    }

    pub(crate) fn delete_messages(&mut self, ids: Vec<MessageId>, deleting: Deleting) {
        let Some(chat) = self.open_ref() else {
            return;
        };
        self.conversation.clear_marks();
        self.app.run(move |app| app.delete_messages().execute(chat, &ids, deleting));
    }

    pub(crate) fn react(&mut self, message: MessageId, emoji: String) {
        let (Some(chat), Some(found)) = (self.open_ref(), self.loaded(message)) else {
            return;
        };
        let add = !found.reactions.iter().any(|r| r.mine && r.reaction.0 == emoji);
        self.app.run(move |app| app.react().execute(chat, message, &Reaction(emoji), add));
    }

    pub(crate) fn toggle_mark(&mut self) {
        let selected = self.conversation.selected().and_then(|id| self.loaded(id));
        match selected {
            Some(message) if message.is_message() => {
                let id = message.id;
                self.conversation.toggle_mark(id);
            }
            _ => {}
        }
    }

    pub(crate) fn copy(&mut self, text: String) {
        self.ask(move |app, inbox| {
            app.copy_text().execute(&text)?;
            inbox.notice("Copied.");
            Ok(())
        });
    }

    // ---- search and jumping

    pub(crate) fn jump_to(&mut self, message: MessageId) {
        let Some(chat) = self.open_ref() else {
            return;
        };
        self.focus = Focus::Conversation;
        if self.loaded(message).is_some() {
            self.conversation.select(Some(message));
            self.jumped = true;
            return;
        }
        // The use case replaces the loaded messages by those around the target;
        // the newest ones may then be missing until they are loaded again.
        self.pending_select = Some(message);
        self.app.run(move |app| app.jump_to_message().execute(chat, message));
    }

    pub(crate) fn search_results(&mut self, chat: ChatRef, messages: &[Message]) {
        if self.open_ref() != Some(chat) {
            return;
        }
        let clock = self.clock.clone();
        let Some(search) = &mut self.conversation.search else {
            return;
        };
        let hits: Vec<SearchHit> = messages
            .iter()
            .map(|m| SearchHit { id: m.id, time: local(&m.sent_at, &clock).clock, snippet: summary(m) })
            .collect();
        search.current = hits.len().saturating_sub(1);
        let newest = hits.last().map(|hit| hit.id);
        search.hits = Some(hits);
        match newest {
            Some(id) => self.jump_to(id),
            None => {
                if let Some(search) = &mut self.conversation.search {
                    search.editing = true;
                }
            }
        }
    }

    /// Goes to the next older (`older`) or newer found message.
    pub(crate) fn step_search(&mut self, older: bool) {
        let Some(search) = &mut self.conversation.search else {
            return;
        };
        let Some(hits) = search.hits.as_ref().filter(|hits| !hits.is_empty()) else {
            return;
        };
        search.current = if older { search.current.saturating_sub(1) } else { (search.current + 1).min(hits.len() - 1) };
        let id = hits[search.current].id;
        self.jump_to(id);
    }

    // ---- composer

    pub(crate) fn show_attach(&mut self) {
        if self.composer().is_none_or(|composer| composer.disabled.is_some()) {
            return;
        }
        self.browse(BrowsePurpose::Attach);
    }

    pub(crate) fn show_timer_menu(&mut self) {
        let current = self.composer.timer();
        let mut items = vec![MenuItem::new("Off (the chat's setting)", Intent::SetTimer(None))];
        items.extend(TIMERS.iter().map(|seconds| MenuItem::new(duration_label(*seconds), Intent::SetTimer(Some(*seconds)))));
        let mut menu = Menu::new("Disappearing message", items);
        menu.selected = current.and_then(|c| TIMERS.iter().position(|t| *t == c)).map_or(0, |i| i + 1);
        self.push(Modal::Menu(menu));
    }

    /// The forward picker chose a chat: the composer takes an optional comment.
    pub(crate) fn forward_to(&mut self, to: ChatRef) {
        let picked = self.modals.iter().find_map(|modal| match modal {
            Modal::Sheet(Sheet { kind: SheetKind::ForwardPicker { from, ids }, .. }) => Some((*from, ids.clone())),
            _ => None,
        });
        let (Some((from, ids)), Some(target)) = (picked, self.state.chat(to)) else {
            return;
        };
        let preview = match ids.as_slice() {
            [one] => self.loaded(*one).map(summary).unwrap_or_default(),
            many => format!("{} messages", many.len()),
        };
        let to_title = title(target);
        self.close_layers();
        self.conversation.clear_marks();
        self.composer.set_mode(ComposerMode::Forward { from, ids, to, to_title, preview });
        self.focus = Focus::Composer;
    }

    /// Enter in the composer: what it does depends on the mode.
    pub(crate) fn send(&mut self) {
        let Some(chat) = self.open_ref() else {
            return;
        };
        // Sending empties the field at once; what is refused is put back.
        let content = self.composer.content();
        match self.composer.mode().clone() {
            ComposerMode::New | ComposerMode::Reply { .. } => {
                if self.composer.is_blank() {
                    return;
                }
                let outgoing = self.composer.take_outgoing();
                self.composer.set_mode(ComposerMode::New);
                self.conversation.select(None);
                // What was unread when the chat was opened has been answered.
                self.conversation.set_unread_from(None);
                self.ask(move |app, inbox| {
                    if let Err(error) = app.send_message().execute(chat, outgoing) {
                        inbox.not_sent(chat, content, &error);
                        return Ok(());
                    }
                    // Writing answers what came before: with newer messages
                    // not loaded, the conversation goes to its end, where the
                    // new message is.
                    go_to_end(app, chat)
                });
            }
            ComposerMode::Edit { message } => {
                let text = self.composer.take_outgoing().text;
                self.composer.cancel_mode();
                if text.trim().is_empty() {
                    self.say("An edited message cannot be empty. Delete it instead.");
                    return;
                }
                self.ask(move |app, inbox| {
                    if let Err(error) = app.edit_message().execute(chat, message, &text) {
                        inbox.not_sent(chat, content, &error);
                    }
                    Ok(())
                });
            }
            ComposerMode::Forward { from, ids, to, .. } => {
                let comment = self.composer.take_outgoing();
                self.composer.cancel_mode();
                // The messages are checked against the conversation they are in,
                // so they are forwarded before the target chat is shown.
                self.ask(move |app, inbox| {
                    if let Err(error) = app.forward().execute(from, &ids, to) {
                        inbox.not_sent(chat, content, &error);
                        return Ok(());
                    }
                    let sent = app.send_message().execute(to, comment);
                    inbox.post(Reply::Show(to));
                    // The messages are there: only the comment is left to send.
                    if let Err(error) = sent {
                        inbox.not_sent(to, content.into_message(), &error);
                    }
                    Ok(())
                });
            }
        }
        if self.composer.has_refused(chat) {
            self.say(format!("Something was not sent here before. {}", self.how_it_comes_back(chat)));
        }
    }

    /// Something could not be sent. It is in the field again if the user did
    /// nothing since; otherwise the field is left alone, and it is said what
    /// was not sent and how to get it back.
    pub(crate) fn not_sent(&mut self, chat: ChatRef, content: Draft, reason: String, here: bool) {
        // With its chat gone, there is nobody left to send it to.
        if self.state.chat(chat).is_none() {
            return self.say(reason);
        }
        let what = content.what();
        if self.composer.put_back(here && self.open_ref() == Some(chat), chat, content) {
            return self.say(reason);
        }
        self.say(format!("{what} was not sent: {}. {}", reason.trim_end_matches('.'), self.how_it_comes_back(chat)));
    }

    fn how_it_comes_back(&self, chat: ChatRef) -> String {
        let name = self.state.chat(chat).map(title).unwrap_or_default();
        format!("It comes back when you open {name} with an empty message field.")
    }
}
