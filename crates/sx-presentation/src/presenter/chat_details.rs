//! Commands of the detail screens of chats: what a chat allows and how
//! long it keeps messages, members in detail, who reacted, the group link's
//! role, tags, and links that show who they lead to.
//!
//! Every screen is a sheet whose data is read on the worker thread (through
//! `App::queries`) and put into the sheet by [`Reply::Update`]; changing
//! something runs the use case and reads the data again, so a sheet always
//! shows what the core has.

use sx_application::ports::{ChatLifetime, LinkPlan};
use sx_application::usecases::linking::Prepared;
use sx_application::{App, Result};
use sx_domain::{Allow, ChatKind, ChatRef, ContactFeature, ContactId, GroupFeature, GroupId, MemberId, MessageId, Reaction, Role, TagId};

use super::sheets::role_name;
use super::settings::{fill, lifetime_name, long_span, LIFETIMES};
use super::{Inbox, Presenter, Reply};
use crate::composer::TIMERS;
use crate::format::duration_label;
use crate::intent::Intent;
use crate::modal::{Confirm, Field, Form, FormPurpose, Menu, MenuItem, Modal, Sheet, SheetKind};

fn load_contact_preferences(app: &App, inbox: &Inbox, contact: ContactId) -> Result<()> {
    let found = app.queries().contact_preferences(contact)?;
    let kept = app.queries().chat_lifetime(ChatRef::Direct(contact)).ok();
    fill(inbox, move |kind| {
        if let SheetKind::ContactPreferences { contact: of, preferences, lifetime } = kind {
            if *of == contact {
                *preferences = Some(found.clone());
                *lifetime = kept;
            }
        }
    });
    Ok(())
}

fn load_group_preferences(app: &App, inbox: &Inbox, group: GroupId) -> Result<()> {
    let found = app.queries().group_preferences(group)?;
    let kept = app.queries().chat_lifetime(ChatRef::Group(group)).ok();
    fill(inbox, move |kind| {
        if let SheetKind::GroupPreferences { group: of, preferences, lifetime } = kind {
            if *of == group {
                *preferences = Some(found.clone());
                *lifetime = kept;
            }
        }
    });
    Ok(())
}

fn load_preferences(app: &App, inbox: &Inbox, chat: ChatRef) -> Result<()> {
    match chat {
        ChatRef::Direct(contact) => load_contact_preferences(app, inbox, contact),
        ChatRef::Group(group) => load_group_preferences(app, inbox, group),
        _ => Ok(()),
    }
}

fn load_member(app: &App, inbox: &Inbox, group: GroupId, member: MemberId) -> Result<()> {
    let found = app.queries().member_details(group, member)?;
    // No code before the member is connected; the sheet says so.
    let code_found = app.queries().member_code(group, member);
    fill(inbox, move |kind| {
        if let SheetKind::MemberInfo { group: g, member: m, details, code } = kind {
            if (*g, *m) == (group, member) {
                *details = Some(found.clone());
                *code = Some(code_found.clone());
            }
        }
    });
    Ok(())
}

fn load_group_link(app: &App, inbox: &Inbox, group: GroupId) -> Result<()> {
    let found = app.queries().group_link(group)?;
    fill(inbox, move |kind| {
        if let SheetKind::GroupLink { group: of, link } = kind {
            if *of == group {
                *link = Some(found.clone());
            }
        }
    });
    Ok(())
}

impl Presenter {
    // ---- what a chat allows

    pub(crate) fn show_chat_preferences(&mut self, chat: Option<ChatRef>) {
        let chat = chat.or_else(|| self.open_ref()).or_else(|| self.list.selected(&self.state));
        let kind = match chat {
            Some(ChatRef::Direct(contact)) => SheetKind::ContactPreferences { contact, preferences: None, lifetime: None },
            Some(ChatRef::Group(group)) => SheetKind::GroupPreferences { group, preferences: None, lifetime: None },
            _ => return self.say("Only contacts and groups have preferences."),
        };
        self.push(Modal::Sheet(Sheet::new(kind)));
        if let Some(chat) = chat {
            self.ask(move |app, inbox| load_preferences(app, inbox, chat));
        }
    }

    pub(crate) fn show_contact_feature_menu(&mut self, contact: ContactId, feature: ContactFeature) {
        let mut items = vec![MenuItem::new("As your profile says", Intent::SetContactFeature(contact, feature, None))];
        for allow in feature.choices() {
            let label = match allow {
                Allow::Always => "Always: you allow it even if your contact does not",
                Allow::Yes => "Yes: allowed if your contact allows it too",
                Allow::No => "No: not allowed",
            };
            items.push(MenuItem::new(label, Intent::SetContactFeature(contact, feature, Some(*allow))));
        }
        self.push(Modal::Menu(Menu::new(feature.label(), items)));
    }

    pub(crate) fn set_contact_feature(&mut self, contact: ContactId, feature: ContactFeature, allow: Option<Allow>) {
        self.ask(move |app, inbox| {
            let update = sx_domain::ContactPreferencesUpdate { allow: vec![(feature, allow)], timer: None };
            app.set_contact_preferences().execute(contact, &update)?;
            load_contact_preferences(app, inbox, contact)
        });
    }

    fn can_edit_group(&self, group: GroupId) -> bool {
        matches!(
            self.state.chat(ChatRef::Group(group)).map(|chat| &chat.kind),
            Some(ChatKind::Group { my_role, member: true, .. }) if my_role.can_edit_group()
        )
    }

    /// Changes one feature of a group, keeping the rest as the core has it.
    fn change_group_feature(&mut self, group: GroupId, feature: GroupFeature, change: impl FnOnce(bool, Option<Role>) -> (bool, Option<Role>) + Send + 'static) {
        if !self.can_edit_group(group) {
            return self.say("Only owners can change what the group allows.");
        }
        self.ask(move |app, inbox| {
            let current = app.queries().group_preferences(group)?;
            let state = current.get(feature).copied();
            let (enabled, role) = change(state.is_some_and(|s| s.enabled), state.and_then(|s| s.role));
            app.set_group_preferences().execute(group, &current.with(feature, enabled, role))?;
            load_group_preferences(app, inbox, group)
        });
    }

    pub(crate) fn set_group_feature(&mut self, group: GroupId, feature: GroupFeature, on: bool) {
        self.change_group_feature(group, feature, move |_, role| (on, role));
    }

    pub(crate) fn show_group_feature_role_menu(&mut self, group: GroupId, feature: GroupFeature) {
        let mut items = vec![MenuItem::new("All members", Intent::SetGroupFeatureRole(group, feature, None))];
        for role in [Role::Moderator, Role::Admin, Role::Owner] {
            let label = format!("Only {}s and above", role_name(role));
            items.push(MenuItem::new(label, Intent::SetGroupFeatureRole(group, feature, Some(role))));
        }
        self.push(Modal::Menu(Menu::new(format!("{}: who may", feature.label()), items)));
    }

    pub(crate) fn set_group_feature_role(&mut self, group: GroupId, feature: GroupFeature, role: Option<Role>) {
        self.change_group_feature(group, feature, move |_, _| (true, role));
    }

    pub(crate) fn show_chat_timer_menu(&mut self, chat: ChatRef) {
        let mut items = vec![MenuItem::new("Off", Intent::SetChatTimer(chat, None))];
        items.extend(TIMERS.iter().map(|seconds| MenuItem::new(duration_label(*seconds), Intent::SetChatTimer(chat, Some(*seconds)))));
        self.push(Modal::Menu(Menu::new("Messages disappear after", items)));
    }

    pub(crate) fn set_chat_timer(&mut self, chat: ChatRef, timer: Option<u32>) {
        match chat {
            ChatRef::Direct(contact) => self.ask(move |app, inbox| {
                // A timer needs the feature; switching it off leaves the feature as it is.
                let allow = if timer.is_some() { vec![(ContactFeature::TimedMessages, Some(Allow::Yes))] } else { Vec::new() };
                let update = sx_domain::ContactPreferencesUpdate { allow, timer: Some(timer) };
                app.set_contact_preferences().execute(contact, &update)?;
                load_contact_preferences(app, inbox, contact)
            }),
            ChatRef::Group(group) => {
                if !self.can_edit_group(group) {
                    return self.say("Only owners can change what the group allows.");
                }
                self.ask(move |app, inbox| {
                    let mut wanted = app.queries().group_preferences(group)?.with(GroupFeature::TimedMessages, timer.is_some(), None);
                    wanted.timer = timer;
                    app.set_group_preferences().execute(group, &wanted)?;
                    load_group_preferences(app, inbox, group)
                });
            }
            _ => {}
        }
    }

    pub(crate) fn show_chat_lifetime_menu(&mut self, chat: ChatRef) {
        let mut items = vec![
            MenuItem::new("As the profile says…", Intent::ConfirmChatLifetime(chat, ChatLifetime::FollowProfile)),
            MenuItem::new("Keep for ever", Intent::SetChatLifetime(chat, ChatLifetime::Never)),
        ];
        for seconds in LIFETIMES {
            let label = format!("Delete after {}…", long_span(seconds));
            items.push(MenuItem::new(label, Intent::ConfirmChatLifetime(chat, ChatLifetime::After(seconds))).danger());
        }
        self.push(Modal::Menu(Menu::new("Messages of this chat on this device", items)));
    }

    /// A lifetime that deletes messages is asked about first; the profile's
    /// may be shorter than the chat's own.
    pub(crate) fn confirm_chat_lifetime(&mut self, chat: ChatRef, lifetime: ChatLifetime) {
        let (title, text, label) = match lifetime {
            ChatLifetime::Never => return self.set_chat_lifetime(chat, lifetime),
            ChatLifetime::After(seconds) => (
                format!("Delete messages older than {}?", long_span(seconds)),
                "Messages of this chat older than that are deleted from this device now and from then on. This cannot be undone.",
                "Delete old messages",
            ),
            ChatLifetime::FollowProfile => (
                "Keep messages as the profile says?".to_owned(),
                "If the profile deletes old messages, those of this chat are deleted from this device now and from then on. This cannot be undone.",
                "Follow the profile",
            ),
        };
        self.push(Modal::Confirm(Confirm::new(title, text, label, Intent::SetChatLifetime(chat, lifetime)).danger()));
    }

    pub(crate) fn set_chat_lifetime(&mut self, chat: ChatRef, lifetime: ChatLifetime) {
        self.ask(move |app, inbox| {
            app.set_chat_lifetime().execute(chat, lifetime)?;
            inbox.notice(format!("Messages of this chat: {}.", lifetime_name(lifetime)));
            load_preferences(app, inbox, chat)
        });
    }

    // ---- who reacted

    pub(crate) fn show_reactors(&mut self, message: MessageId) {
        let (Some(ChatRef::Group(group)), Some(found)) = (self.open_ref(), self.loaded(message)) else {
            return self.say("Only a group message shows who reacted.");
        };
        let emojis: Vec<String> = found.reactions.iter().map(|r| r.reaction.0.clone()).collect();
        self.push(Modal::Sheet(Sheet::new(SheetKind::Reactors { message, reactions: None })));
        self.ask(move |app, inbox| {
            let mut found = Vec::new();
            for emoji in &emojis {
                let reactors = app.queries().reactors(group, message, &Reaction(emoji.clone()))?;
                found.push((emoji.clone(), reactors.into_iter().map(|r| r.name).collect::<Vec<_>>()));
            }
            fill(inbox, move |kind| {
                if let SheetKind::Reactors { message: of, reactions } = kind {
                    if *of == message {
                        *reactions = Some(found.clone());
                    }
                }
            });
            Ok(())
        });
    }

    // ---- one member

    pub(crate) fn show_member_info(&mut self, group: GroupId, member: MemberId) {
        self.push(Modal::Sheet(Sheet::new(SheetKind::MemberInfo { group, member, details: None, code: None })));
        self.ask(move |app, inbox| load_member(app, inbox, group, member));
    }

    fn member_details(&self, group: GroupId, member: MemberId) -> Option<sx_domain::Member> {
        self.modals.iter().find_map(|modal| match modal {
            Modal::Sheet(Sheet { kind: SheetKind::MemberInfo { group: g, member: m, details: Some(details), .. }, .. })
                if (*g, *m) == (group, member) =>
            {
                Some(details.member.clone())
            }
            _ => None,
        })
    }

    pub(crate) fn block_member_for_me(&mut self, group: GroupId, member: MemberId, blocked: bool) {
        let Some(found) = self.member_details(group, member) else {
            return;
        };
        self.ask(move |app, inbox| {
            app.block_member().execute(group, &found, blocked)?;
            inbox.notice(if blocked {
                format!("Messages of {} are hidden for you.", found.display_name)
            } else {
                format!("Messages of {} are shown again.", found.display_name)
            });
            load_member(app, inbox, group, member)
        });
    }

    pub(crate) fn show_verify_member_form(&mut self, group: GroupId, member: MemberId) {
        let form = Form::new("Verify security code", FormPurpose::VerifyMember(group, member), vec![Field::new("Their code")])
            .note("Ask the member to read their code to you over another channel and type or paste it here.")
            .submit("Verify");
        self.push(Modal::Form(form));
    }

    pub(crate) fn verify_member(&mut self, group: GroupId, member: MemberId, code: Option<String>) {
        self.ask(move |app, inbox| {
            let verified = app.verify_member().execute(group, member, code.as_deref())?;
            inbox.notice(match (verified, code.is_some()) {
                (true, _) => "The codes match: the member is verified.",
                (false, true) => "The code does not match. The connection may be compromised.",
                (false, false) => "Verification cleared.",
            });
            load_member(app, inbox, group, member)
        });
    }

    /// Opens the direct chat with a member, or asks for the first message of a new one.
    pub(crate) fn message_member(&mut self, group: GroupId, member: MemberId) {
        let contact = self.modals.iter().find_map(|modal| match modal {
            Modal::Sheet(Sheet { kind: SheetKind::MemberInfo { group: g, member: m, details: Some(details), .. }, .. })
                if (*g, *m) == (group, member) =>
            {
                details.contact
            }
            _ => None,
        });
        match contact {
            Some(contact) => {
                self.close_layers();
                self.open(ChatRef::Direct(contact));
            }
            None => {
                let form = Form::new("Write to the member", FormPurpose::MessageMember(group, member), vec![Field::new("First message")])
                    .note("A direct chat is made; the member is invited to it with this message.")
                    .submit("Send");
                self.push(Modal::Form(form));
            }
        }
    }

    pub(crate) fn send_to_member(&mut self, group: GroupId, member: MemberId, text: String) {
        let Some(found) = self.member_details(group, member) else {
            return;
        };
        self.ask(move |app, inbox| {
            let chat = app.message_member().execute(group, &found, &text)?;
            inbox.post(Reply::Show(chat));
            Ok(())
        });
    }

    // ---- group link, tags

    pub(crate) fn show_group_link(&mut self, group: GroupId) {
        self.push(Modal::Sheet(Sheet::new(SheetKind::GroupLink { group, link: None })));
        self.ask(move |app, inbox| load_group_link(app, inbox, group));
    }

    pub(crate) fn show_group_link_role_menu(&mut self, group: GroupId) {
        let items = [Role::Member, Role::Observer]
            .into_iter()
            .map(|role| MenuItem::new(format!("New members join as {}", role_name(role)), Intent::SetGroupLinkRole(group, role)))
            .collect();
        self.push(Modal::Menu(Menu::new("Role of people who join through the link", items)));
    }

    pub(crate) fn set_group_link_role(&mut self, group: GroupId, role: Role) {
        self.ask(move |app, inbox| {
            app.change_group_link_role().execute(group, role)?;
            inbox.notice(format!("People who join through the link are now {}s.", role_name(role)));
            load_group_link(app, inbox, group)
        });
    }

    pub(crate) fn show_rename_tag(&mut self, tag: TagId) {
        let Some(found) = self.state.tags.iter().find(|t| t.id == tag) else {
            return;
        };
        let fields = vec![
            Field::new("Name").with_text(found.text.clone()),
            Field::new("Emoji (optional)").with_text(found.emoji.clone().unwrap_or_default()),
        ];
        self.push(Modal::Form(Form::new("Rename the tag", FormPurpose::RenameTag(tag), fields).submit("Save")));
    }

    pub(crate) fn move_tag(&mut self, tag: TagId, up: bool) {
        // In the order as it is by then: the tag may have been moved just before.
        self.app.run(move |app| {
            let mut order: Vec<TagId> = app.store().read(|state| state.tags.iter().map(|t| t.id).collect());
            let Some(at) = order.iter().position(|id| *id == tag) else {
                return Ok(());
            };
            let to = if up { at.checked_sub(1) } else { Some(at + 1).filter(|to| *to < order.len()) };
            let Some(to) = to else {
                return Ok(());
            };
            order.swap(at, to);
            app.edit_tags().reorder(&order)
        });
    }

    // ---- links that say who they lead to

    /// Looks at a link. One with a preview becomes a chat that waits for
    /// "connect"; a plain one is asked about as before.
    pub(crate) fn prepare(&mut self, link: String) {
        self.ask(move |app, inbox| {
            match app.prepare_connection().execute(&link) {
                Ok(Prepared::Chat { chat, preview }) => {
                    inbox.post(Reply::Prepared { chat, preview });
                }
                Ok(Prepared::Known(chat)) => inbox.post(Reply::Plan { link, plan: LinkPlan::Known(chat) }),
                Ok(Prepared::Plain(plan)) => inbox.post(Reply::Plan { link, plan }),
                Err(error) => return Err(error),
            }
            Ok(())
        });
    }

    pub(crate) fn show_first_message_form(&mut self, chat: ChatRef) {
        let current = self.modals.iter().find_map(|modal| match modal {
            Modal::Sheet(Sheet { kind: SheetKind::LinkPreview { chat: of, message, .. }, .. }) if *of == chat => Some(message.clone()),
            _ => None,
        });
        let form = Form::new("First message", FormPurpose::FirstMessage(chat), vec![Field::new("Message").with_text(current.unwrap_or_default())])
            .note("Sent together with your request to connect. Leave it empty to connect without a message.")
            .submit("OK");
        self.push(Modal::Form(form));
    }

    pub(crate) fn set_first_message(&mut self, chat: ChatRef, text: String) {
        for modal in &mut self.modals {
            if let Modal::Sheet(Sheet { kind: SheetKind::LinkPreview { chat: of, message, .. }, .. }) = modal {
                if *of == chat {
                    message.clone_from(&text);
                }
            }
        }
    }

    /// The first message typed for a prepared chat, if its preview is open.
    pub(crate) fn first_message(&self, chat: ChatRef) -> Option<String> {
        self.modals.iter().find_map(|modal| match modal {
            Modal::Sheet(Sheet { kind: SheetKind::LinkPreview { chat: of, message, .. }, .. }) if *of == chat => {
                Some(message.clone()).filter(|text| !text.trim().is_empty())
            }
            _ => None,
        })
    }
}
