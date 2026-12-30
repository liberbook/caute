//! Commands on chats: opening, settings, tags, removal, requests.

use caute_application::usecases::chats::{ChatChange, Removal};
use caute_domain::{ChatKind, ChatRef, GroupId, NotificationMode, Role, TagId};

use super::{Presenter, Reply};
use crate::chat_list::title;
use crate::intent::{Focus, Intent};
use crate::modal::{Confirm, Field, Form, FormPurpose, Menu, MenuItem, Modal, Sheet, SheetKind};

fn request_items(chat: ChatRef) -> Vec<MenuItem> {
    let answer = |accept, incognito| Intent::AnswerRequest { chat, accept, incognito };
    vec![
        MenuItem::new("Accept", answer(true, false)),
        MenuItem::new("Accept incognito", answer(true, true)),
        MenuItem::new("Reject…", Intent::ConfirmRejectRequest(chat)).danger(),
    ]
}

impl Presenter {
    /// Shows a chat: a conversation opens, a request asks for an answer, a
    /// pending connection shows its link.
    pub(crate) fn open(&mut self, chat: ChatRef) {
        let Some(row) = self.state.chat(chat).cloned() else {
            return;
        };
        self.list.select(chat);
        match row.kind {
            ChatKind::Request => {
                // The request's own message, when it came with one, is shown behind the question.
                if self.open_ref() != Some(chat) {
                    self.show_chat(chat);
                }
                let name = title(&row);
                self.push(Modal::Menu(Menu::new(format!("{name} wants to connect"), request_items(chat))));
            }
            ChatKind::Connection(_) => self.push(Modal::Sheet(Sheet::new(SheetKind::Connection { chat }))),
            _ => {
                self.list.search = None;
                if self.open_ref() != Some(chat) {
                    self.opening = Some((chat, row.stats.unread));
                    self.show_chat(chat);
                } else {
                    self.composer.bring_back(chat);
                }
                self.focus = if row.can_send() { Focus::Composer } else { Focus::Conversation };
                if row.prepared {
                    self.focus = Focus::Conversation;
                }
                // An invitation is answered first, as in the classic app.
                if let (ChatRef::Group(group), ChatKind::Group { member: false, invited: true, .. }) = (chat, &row.kind) {
                    self.show_join_group(group);
                }
            }
        }
    }

    /// Makes `chat` the open one. The worker opens it when its turn comes,
    /// after what was asked for in the chat before; for the user it is open
    /// from now on, still empty, so whatever is typed next is for this chat.
    pub(crate) fn show_chat(&mut self, chat: ChatRef) {
        self.choices += 1;
        let choice = self.choices;
        self.ask(move |app, inbox| {
            let opened = app.open_chat().execute(chat);
            inbox.post(Reply::Opened { choice });
            opened
        });
        self.chosen = Some((choice, chat));
        self.show_chosen();
        self.after_state_change();
    }

    /// Until the worker has opened the chosen chat, the state still names
    /// another one as open.
    pub(crate) fn show_chosen(&mut self) {
        if let Some((_, chat)) = self.chosen.filter(|(_, chat)| self.open_ref() != Some(*chat)) {
            self.state.open_chat(chat);
        }
    }

    /// The worker opened the chat of this choice, or could not.
    pub(crate) fn chat_opened(&mut self, choice: u64) {
        let Some((_, chat)) = self.chosen.take_if(|(latest, _)| *latest == choice) else {
            return;
        };
        self.take_state();
        if self.open_ref() != Some(chat) {
            // Another chat is still open: the text field is not the one the user went to.
            self.focus = Focus::ChatList;
        }
    }

    /// The answer to an invitation to a group.
    pub(crate) fn show_join_group(&mut self, group: GroupId) {
        let chat = ChatRef::Group(group);
        let Some(row) = self.state.chat(chat) else {
            return;
        };
        if !matches!(row.kind, ChatKind::Group { member: false, invited: true, .. }) {
            return self.say("There is no invitation to answer in this group.");
        }
        let items = vec![
            MenuItem::new("Join", Intent::JoinGroup(group)).hint("connect with the group's members"),
            MenuItem::new("Delete invitation…", Intent::ConfirmRemoveChat(chat, Removal::Delete)).danger(),
        ];
        self.push(Modal::Menu(Menu::new(format!("You are invited to the group {}", title(row)), items)));
    }

    pub(crate) fn show_chat_menu(&mut self, chat: Option<ChatRef>) {
        let Some(row) = chat.or_else(|| self.list.selected(&self.state)).and_then(|c| self.state.chat(c)).cloned() else {
            return;
        };
        let chat = row.chat;
        let mut items = Vec::new();
        match &row.kind {
            ChatKind::Request => items = request_items(chat),
            ChatKind::Connection(_) => {
                items.push(MenuItem::new("Show the link", Intent::OpenChat(chat)));
                items.push(MenuItem::new("Delete connection…", Intent::ConfirmRemoveChat(chat, Removal::Delete)).danger());
            }
            kind => {
                if row.prepared {
                    items.push(MenuItem::new("Connect…", Intent::ShowConnectPrepared(chat)));
                }
                if let (ChatRef::Group(group), ChatKind::Group { member: false, invited: true, .. }) = (chat, kind) {
                    items.push(MenuItem::new("Join group", Intent::JoinGroup(group)));
                }
                items.push(MenuItem::new("Open", Intent::OpenChat(chat)));
                // Reports that wait for the user as a moderator.
                if let (ChatRef::Group(group), ChatKind::Group { my_role, member: true, .. }) = (chat, kind) {
                    if row.stats.reports > 0 && my_role.can_moderate() {
                        let count = row.stats.reports;
                        let label = if count == 1 { "1 report…".to_owned() } else { format!("{count} reports…") };
                        items.push(MenuItem::new(label, Intent::ShowReports(group)));
                    }
                }
                items.push(if row.is_unread() {
                    MenuItem::new("Mark read", Intent::MarkChatRead(chat))
                } else {
                    MenuItem::new("Mark unread", Intent::MarkChatUnread(chat))
                });
                items.push(if row.favorite {
                    MenuItem::new("Remove from favourites", Intent::SetFavorite(chat, false))
                } else {
                    MenuItem::new("Add to favourites", Intent::SetFavorite(chat, true))
                });
                let group = matches!(kind, ChatKind::Group { .. });
                for (mode, label) in [
                    (NotificationMode::All, "Notifications: all messages"),
                    (NotificationMode::MentionsOnly, "Notifications: mentions only"),
                    (NotificationMode::Muted, "Notifications: mute"),
                ] {
                    if mode == NotificationMode::MentionsOnly && !group {
                        continue;
                    }
                    let item = MenuItem::new(label, Intent::SetNotifications(chat, mode));
                    items.push(if row.notifications == mode { item.hint("current") } else { item });
                }
                items.push(MenuItem::new("Tags…", Intent::ShowTags(chat)));
                if matches!(kind, ChatKind::Direct { .. } | ChatKind::Group { .. }) {
                    items.push(MenuItem::new("Preferences…", Intent::ShowChatPreferences(Some(chat))));
                }
                if !matches!(kind, ChatKind::Notes) {
                    items.push(MenuItem::new("Info", Intent::ShowChatInfo(Some(chat))));
                }
                items.push(MenuItem::new("Clear chat…", Intent::ConfirmRemoveChat(chat, Removal::Clear)).danger());
                match kind {
                    ChatKind::Direct { .. } => items.push(
                        MenuItem::new("Delete contact…", Intent::ConfirmRemoveChat(chat, Removal::DeleteAndNotify)).danger(),
                    ),
                    ChatKind::Group { member: true, my_role, .. } => {
                        if let ChatRef::Group(group) = chat {
                            items.push(MenuItem::new("Leave group…", Intent::ConfirmLeaveGroup(group)).danger());
                        }
                        if *my_role == Role::Owner {
                            items.push(
                                MenuItem::new("Delete group…", Intent::ConfirmRemoveChat(chat, Removal::DeleteAndNotify)).danger(),
                            );
                        }
                    }
                    ChatKind::Group { member: false, invited, .. } => {
                        let label = if *invited { "Delete invitation…" } else { "Delete group…" };
                        items.push(MenuItem::new(label, Intent::ConfirmRemoveChat(chat, Removal::Delete)).danger());
                    }
                    _ => {}
                }
            }
        }
        self.push(Modal::Menu(Menu::new(title(&row), items)));
    }

    pub(crate) fn set_favorite(&mut self, chat: ChatRef, on: bool) {
        self.app.run(move |app| app.change_chat().execute(chat, ChatChange::Favorite(on)));
    }

    pub(crate) fn set_notifications(&mut self, chat: ChatRef, mode: NotificationMode) {
        self.app.run(move |app| app.change_chat().execute(chat, ChatChange::Notifications(mode)));
    }

    pub(crate) fn mark_unread(&mut self, chat: ChatRef) {
        // Marking the chat on screen unread must not be undone at once by
        // what is on screen being reported read.
        if self.open_ref() == Some(chat) {
            self.held_unread = Some(chat);
        }
        self.app.run(move |app| app.change_chat().execute(chat, ChatChange::MarkedUnread(true)));
    }

    pub(crate) fn toggle_tag(&mut self, chat: ChatRef, tag: TagId) {
        // Of the tags as they are by then: another may have been ticked just before.
        self.app.run(move |app| {
            let Some(mut tags) = app.store().read(|state| state.chat(chat).map(|row| row.tags.clone())) else {
                return Ok(());
            };
            match tags.iter().position(|t| *t == tag) {
                Some(index) => {
                    tags.remove(index);
                }
                None => tags.push(tag),
            }
            app.change_chat().execute(chat, ChatChange::Tags(tags))
        });
    }

    pub(crate) fn show_new_tag(&mut self) {
        let fields = vec![Field::new("Name"), Field::new("Emoji (optional)")];
        self.push(Modal::Form(Form::new("New tag", FormPurpose::NewTag, fields).submit("Create")));
    }

    pub(crate) fn confirm_delete_tag(&mut self, tag: TagId) {
        let Some(found) = self.state.tags.iter().find(|t| t.id == tag) else {
            return;
        };
        let used = self.state.chats.iter().filter(|chat| chat.tags.contains(&tag)).count();
        let text = match used {
            0 => "No chat has this tag.".to_owned(),
            1 => "One chat has this tag. The chat itself stays.".to_owned(),
            count => format!("{count} chats have this tag. The chats themselves stay."),
        };
        self.push(Modal::Confirm(Confirm::new(format!("Delete the tag \"{}\"?", found.text), text, "Delete", Intent::DeleteTag(tag)).danger()));
    }

    pub(crate) fn delete_tag(&mut self, tag: TagId) {
        if self.list.tag == Some(tag) {
            self.list.tag = None;
        }
        self.app.run(move |app| {
            app.edit_tags().delete(tag)
        });
    }

    pub(crate) fn confirm_remove_chat(&mut self, chat: ChatRef, removal: Removal) {
        let Some(row) = self.state.chat(chat) else {
            return;
        };
        let name = title(row);
        // The wording follows the classic app.
        let (question, text, label) = match (removal, &row.kind) {
            (Removal::Clear, ChatKind::Notes) => (
                "Clear private notes?".to_owned(),
                "All messages will be deleted - this cannot be undone!",
                "Clear",
            ),
            (Removal::Clear, _) => (
                format!("Clear the chat with {name}?"),
                "All messages will be deleted - this cannot be undone! The messages will be deleted ONLY for you.",
                "Clear",
            ),
            (_, ChatKind::Connection(pending)) => (
                "Delete pending connection?".to_owned(),
                if pending.initiated {
                    "The contact you shared this link with will NOT be able to connect!"
                } else {
                    "The connection you accepted will be cancelled!"
                },
                "Delete",
            ),
            (_, ChatKind::Group { member: false, invited: true, .. }) => (
                format!("Delete the invitation to {name}?"),
                "You will not be able to join the group through this invitation.",
                "Delete",
            ),
            (Removal::DeleteAndNotify, ChatKind::Group { .. }) => (
                format!("Delete the group {name}?"),
                "Group will be deleted for all members - this cannot be undone!",
                "Delete",
            ),
            (_, ChatKind::Group { .. }) => (
                format!("Delete the group {name}?"),
                "Group will be deleted for you - this cannot be undone!",
                "Delete",
            ),
            (Removal::DeleteAndNotify, _) => (
                format!("Delete the contact {name}?"),
                "Contact and all messages will be deleted - this cannot be undone! The contact will be notified.",
                "Delete",
            ),
            _ => (
                format!("Delete the contact {name}?"),
                "Contact and all messages will be deleted - this cannot be undone!",
                "Delete",
            ),
        };
        self.push(Modal::Confirm(Confirm::new(question, text, label, Intent::RemoveChat(chat, removal)).danger()));
    }

    pub(crate) fn remove_chat(&mut self, chat: ChatRef, removal: Removal) {
        if removal != Removal::Clear {
            // Whatever showed the chat (info, connection sheet) has nothing left to show.
            self.close_layers();
        }
        self.app.run(move |app| app.remove_chat().execute(chat, removal));
    }

    pub(crate) fn confirm_reject_request(&mut self, chat: ChatRef) {
        let Some(row) = self.state.chat(chat) else {
            return;
        };
        self.push(Modal::Confirm(
            Confirm::new(
                format!("Reject the request of {}?", title(row)),
                "The sender will NOT be notified.",
                "Reject",
                Intent::AnswerRequest { chat, accept: false, incognito: false },
            )
            .danger(),
        ));
    }

    pub(crate) fn answer_request(&mut self, chat: ChatRef, accept: bool, incognito: bool) {
        self.ask(move |app, inbox| {
            app.answer_request().execute(chat, accept, incognito)?;
            inbox.notice(if accept { "Request accepted. Connecting…" } else { "Request rejected." });
            Ok(())
        });
    }
}
