//! Intents on the main screen: movement and editing go to the pane that has
//! the focus, everything else is a command with its own handler.


use super::{Presenter, Reply};
use crate::conversation::ChatSearch;
use crate::intent::{Focus, Intent, ScriptIntent};
use crate::modal::{Confirm, Menu, MenuItem, Modal, Sheet, SheetKind};
use caute_domain::Role;
use crate::text::{TextEdit, TextInput};

/// The start of a text from someone else, on one line, to quote in a question.
fn excerpt(text: &str) -> String {
    const MAX: usize = 80;
    let text = caute_domain::sanitize::display_name(text);
    match text.char_indices().nth(MAX) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text,
    }
}

impl Presenter {
    pub(crate) fn handle_main(&mut self, intent: Intent) {
        match intent {
            Intent::Up
            | Intent::Down
            | Intent::PageUp
            | Intent::PageDown
            | Intent::Top
            | Intent::Bottom
            | Intent::Activate
            | Intent::Back
            | Intent::Edit(_) => match self.focus {
                Focus::ChatList => self.list_key(intent),
                Focus::Conversation => self.conversation_key(intent),
                Focus::Composer => self.composer_key(intent),
            },
            Intent::FocusNext if self.focus == Focus::Composer && self.composer.accept_mention() => {}
            Intent::FocusNext if self.focus == Focus::Composer && self.complete_command() => {}
            Intent::FocusNext => self.cycle_focus(true),
            Intent::FocusPrev => self.cycle_focus(false),
            other => self.command(other),
        }
    }

    fn cycle_focus(&mut self, forward: bool) {
        let order = [Focus::ChatList, Focus::Conversation, Focus::Composer];
        let at = order.iter().position(|f| *f == self.focus).unwrap_or(0);
        for step in 1..=order.len() {
            let next = order[(at + if forward { step } else { order.len() - step }) % order.len()];
            if self.can_focus(next) {
                self.set_focus(next);
                return;
            }
        }
    }

    pub(crate) fn can_focus(&self, focus: Focus) -> bool {
        match focus {
            Focus::ChatList => true,
            Focus::Conversation => self.state.open.is_some(),
            Focus::Composer => self.composer().is_some_and(|composer| composer.disabled.is_none()),
        }
    }

    pub(crate) fn set_focus(&mut self, focus: Focus) {
        if self.can_focus(focus) {
            self.focus = focus;
        }
    }

    // ---- chat list

    fn list_key(&mut self, intent: Intent) {
        let page = self.page as isize;
        match intent {
            Intent::Up => self.list.move_by(&self.state, -1),
            Intent::Down => self.list.move_by(&self.state, 1),
            Intent::PageUp => self.list.move_by(&self.state, -page),
            Intent::PageDown => self.list.move_by(&self.state, page),
            Intent::Top => self.list.move_to_end(&self.state, false),
            Intent::Bottom => self.list.move_to_end(&self.state, true),
            Intent::Activate => {
                if let Some(chat) = self.list.selected(&self.state) {
                    self.command(Intent::OpenChat(chat));
                }
            }
            Intent::Back => {
                if self.list.search.take().is_none() {
                    self.list.clear_filters();
                }
            }
            Intent::Edit(edit) => match (&mut self.list.search, &edit) {
                (Some(_), TextEdit::Up) => self.list.move_by(&self.state, -1),
                (Some(_), TextEdit::Down) => self.list.move_by(&self.state, 1),
                (Some(_), TextEdit::Newline) => self.list_key(Intent::Activate),
                (Some(search), _) => {
                    search.apply(&edit);
                }
                (None, _) => {}
            },
            _ => {}
        }
    }

    // ---- conversation

    fn move_selection(&mut self, delta: isize) {
        let Some(open) = &self.state.open else {
            return;
        };
        let was_at_end = self.conversation.at_end(open);
        let near_start = self.conversation.move_by(open, delta);
        if near_start {
            self.command(Intent::LoadOlder);
        }
        // Down from the newest loaded message (or with nothing selected,
        // at the end of what is loaded) while newer ones exist: load them.
        let nothing_selected = self.conversation.selected().is_none();
        if delta > 0 && (was_at_end || nothing_selected) && self.conversation.detached {
            self.load_newer();
        }
    }

    /// Loads the page after the newest loaded message, when the conversation
    /// does not reach its end (opened at the first unread message, or after
    /// a jump back in time). What is loaded is marked read.
    pub(crate) fn load_newer(&mut self) {
        if self.state.open.as_ref().is_some_and(|open| open.detached && !open.loading) {
            self.app.run(|app| app.load_newer().execute());
        }
    }

    fn conversation_key(&mut self, intent: Intent) {
        let page = self.page as isize;
        let searching = self.conversation.search.as_ref().is_some_and(|search| search.editing);
        match intent {
            Intent::Edit(edit) if searching => match edit {
                TextEdit::Newline => self.run_search(),
                TextEdit::Up => self.move_selection(-1),
                TextEdit::Down => self.move_selection(1),
                edit => {
                    if let Some(search) = &mut self.conversation.search {
                        search.input.apply(&edit);
                    }
                }
            },
            Intent::Activate if searching => self.run_search(),
            Intent::Up => self.move_selection(-1),
            Intent::Down => self.move_selection(1),
            Intent::PageUp => self.move_selection(-page),
            Intent::PageDown => self.move_selection(page),
            Intent::Top => self.move_selection(isize::MIN / 2),
            Intent::Bottom => {
                // Vim's `G` (and End in NORMAL) moves the current message;
                // otherwise the end is followed with nothing selected.
                let vim = self.appearance().keys == crate::appearance::KeyMode::Vim && self.focus == Focus::Conversation;
                match &self.state.open {
                    Some(open) if vim => self.conversation.select_newest(open),
                    _ => self.conversation.select(None),
                }
                // With the newest page not loaded (known once the chat is):
                // load it, whatever is unread before it. The user asked for
                // the end.
                if let Some(chat) = self.state.open.as_ref().filter(|open| open.detached || open.loading).map(|open| open.chat) {
                    self.app.run(move |app| super::messages::go_to_end(app, chat));
                }
            }
            Intent::Activate => {
                if self.conversation.selected().is_some() || !self.conversation.marked().is_empty() {
                    self.command(Intent::ShowMessageMenu);
                } else if let Some((_, prompt)) = self.conversation().and_then(|view| view.prompt) {
                    // Nothing is selected: Enter answers what the chat waits for.
                    self.command(prompt);
                } else {
                    self.set_focus(Focus::Composer);
                }
            }
            Intent::Back => {
                if self.conversation.search.take().is_some() {
                } else if !self.conversation.marked().is_empty() {
                    self.conversation.clear_marks();
                } else if self.conversation.selected().is_some() && !self.conversation.detached {
                    // Back at the end of the conversation, where one writes.
                    self.conversation.select(None);
                    self.set_focus(Focus::Composer);
                } else {
                    self.focus = Focus::ChatList;
                }
            }
            _ => {}
        }
    }

    fn run_search(&mut self) {
        let (Some(chat), Some(search)) = (self.open_ref(), &mut self.conversation.search) else {
            return;
        };
        let text = search.input.text().trim().to_owned();
        if text.is_empty() {
            return;
        }
        search.editing = false;
        self.ask(move |app, inbox| {
            let messages = app.queries().search(chat, &text, 100)?;
            inbox.post(Reply::Found { chat, messages });
            Ok(())
        });
    }

    // ---- composer

    fn composer_key(&mut self, intent: Intent) {
        match intent {
            Intent::Edit(edit) => {
                let moved = match edit {
                    TextEdit::Up if self.composer.move_mention(false) => true,
                    TextEdit::Down if self.composer.move_mention(true) => true,
                    _ => self.composer.edit(&edit),
                };
                // Up on the first line leaves the text for the messages above it.
                if !moved && edit == TextEdit::Up {
                    self.set_focus(Focus::Conversation);
                    self.move_selection(-1);
                }
            }
            Intent::Up | Intent::PageUp => {
                self.set_focus(Focus::Conversation);
                self.conversation_key(intent);
            }
            Intent::PageDown | Intent::Down | Intent::Top | Intent::Bottom => self.conversation_key(intent),
            Intent::Activate => {
                if !self.composer.accept_mention() && !self.run_command() {
                    self.send();
                }
            }
            Intent::Back => {
                if self.composer.close_mention() {
                } else if self.composer.mode() != &crate::composer::ComposerMode::New {
                    self.composer.cancel_mode();
                } else {
                    self.focus = Focus::ChatList;
                }
            }
            _ => {}
        }
    }

    // ---- slash commands

    /// Vim's `:`. A command is one only at the start of a new message:
    /// anywhere else it would be sent as text.
    fn write_command(&mut self) {
        if !self.can_focus(Focus::Composer) {
            return;
        }
        if self.composer.mode() != &crate::composer::ComposerMode::New || !self.composer.input.text().is_empty() {
            return self.say("A command needs an empty message field. Finish your message first.");
        }
        self.focus = Focus::Composer;
        self.composer.edit(&TextEdit::Insert("/".to_owned()));
    }

    /// Tab on a command being typed: completes it. False when the text is no command.
    fn complete_command(&mut self) -> bool {
        if self.composer.mode() != &crate::composer::ComposerMode::New {
            return false;
        }
        let Some(done) = crate::commands::complete(self.composer.input.text()) else {
            return crate::commands::hint(self.composer.input.text()).is_some();
        };
        self.composer.input = TextInput::with_text(done);
        true
    }

    /// Enter on a slash command: runs it, or says what is wrong with it,
    /// and never sends it. `//text` is sent as `/text`. False when the
    /// text is an ordinary message.
    fn run_command(&mut self) -> bool {
        use crate::commands::{parse, Parsed, Situation};
        if self.composer.mode() != &crate::composer::ComposerMode::New {
            return false;
        }
        match parse(self.composer.input.text()) {
            Parsed::Text => false,
            Parsed::Literal(text) => {
                self.composer.input = TextInput::with_text(text);
                false
            }
            Parsed::Unknown(name) => {
                self.say(format!("There is no command /{name}. Type / to see them."));
                true
            }
            Parsed::Invalid(why) => {
                self.say(why);
                true
            }
            Parsed::Command(command) => {
                self.composer.input = TextInput::new();
                let at = Situation { chat: self.open_ref(), selected: self.conversation.selected().is_some() };
                for intent in command.intents(at) {
                    self.handle(intent);
                }
                if command.keeps_writing() && self.modals.is_empty() {
                    self.set_focus(Focus::Composer);
                }
                true
            }
        }
    }

    // ---- commands

    /// Intents that mean the same wherever the focus is.
    pub(crate) fn command(&mut self, intent: Intent) {
        match intent {
            Intent::Focus(focus) => self.set_focus(focus),
            Intent::ShowHelp => self.push(Modal::Help),
            Intent::ConfirmQuit => self.push(Modal::Confirm(
                Confirm::new("Quit SimpleX Chat?", "Messages are not received while the program is closed.", "Quit", Intent::Quit)
                    .cautious(),
            )),
            Intent::ShowSettings => self.show_settings(),
            Intent::ShowMainMenu => self.show_main_menu(),

            Intent::StartListSearch => {
                self.focus = Focus::ChatList;
                self.list.search.get_or_insert_with(TextInput::new);
            }
            Intent::ToggleUnreadFilter => self.list.unread_only = !self.list.unread_only,
            Intent::ToggleFavoritesFilter => self.list.favorites_only = !self.list.favorites_only,
            Intent::CycleTagFilter => self.list.cycle_tag(&self.state),
            Intent::SetTagFilter(tag) => {
                self.list.tag = tag;
                if tag.is_some() {
                    self.list.kind = None;
                }
            }
            Intent::SetChatFilter(kind) => {
                self.list.kind = kind;
                if kind.is_some() {
                    self.list.tag = None;
                }
            }
            Intent::CycleFilter => self.list.cycle_filter(&self.state),
            Intent::ShowTagList => self.push(Modal::Sheet(Sheet::new(SheetKind::TagList))),
            Intent::ConfirmDeleteTag(tag) => self.confirm_delete_tag(tag),
            Intent::ClearFilters => {
                self.list.clear_filters();
                self.list.search = None;
            }
            Intent::SelectChat(chat) => {
                self.focus = Focus::ChatList;
                self.list.select(chat);
            }
            Intent::OpenChat(chat) => self.open(chat),
            Intent::GoToChat(jump @ (crate::intent::ChatJump::Next | crate::intent::ChatJump::Previous)) => {
                self.go_beside(if jump == crate::intent::ChatJump::Next { 1 } else { -1 });
            }
            Intent::GoToChat(crate::intent::ChatJump::Number(number)) => match self.list.numbered(&self.state, number) {
                Some(chat) => {
                    self.list.select(chat);
                    self.open(chat);
                }
                None => self.say(format!("There is no chat {number} in the list.")),
            },
            Intent::ShowChatMenu(chat) => self.show_chat_menu(chat),
            Intent::SetFavorite(chat, on) => self.set_favorite(chat, on),
            Intent::SetNotifications(chat, mode) => self.set_notifications(chat, mode),
            Intent::MarkChatRead(chat) => self.app.run(move |app| app.mark_read().execute(chat)),
            Intent::MarkChatUnread(chat) => self.mark_unread(chat),
            Intent::ShowTags(chat) => self.push(Modal::Sheet(Sheet::new(SheetKind::Tags { chat }))),
            Intent::ToggleChatTag(chat, tag) => self.toggle_tag(chat, tag),
            Intent::ShowNewTag => self.show_new_tag(),
            Intent::DeleteTag(tag) => self.delete_tag(tag),
            Intent::ConfirmRemoveChat(chat, removal) => self.confirm_remove_chat(chat, removal),
            Intent::RemoveChat(chat, removal) => self.remove_chat(chat, removal),
            Intent::AnswerRequest { chat, accept, incognito } => self.answer_request(chat, accept, incognito),
            Intent::ConfirmRejectRequest(chat) => self.confirm_reject_request(chat),

            Intent::SelectMessage(message) => {
                if self.loaded(message).is_some() {
                    self.focus = Focus::Conversation;
                    self.conversation.select(Some(message));
                }
            }
            Intent::Deselect => self.conversation.select(None),
            Intent::BackToWriting => self.set_focus(Focus::Composer),
            Intent::ShowMessageMenu => self.show_message_menu(),
            Intent::Message(action) => self.message_action(action),
            Intent::MessagesAction { chat, messages, action } => self.action_on(chat, &messages, action),
            Intent::ShowDeleteMenu => self.show_delete_menu(),
            Intent::DeleteMessages { ids, deleting } => self.delete_messages(ids, deleting),
            Intent::ReactWith { message, emoji } => self.react(message, emoji),
            Intent::ToggleMark => self.toggle_mark(),
            Intent::ClearMarks => self.conversation.clear_marks(),
            Intent::LoadOlder => {
                let wanted = self.state.open.as_ref().is_some_and(|open| !open.reached_start && !open.loading);
                if wanted {
                    self.app.run(|app| app.load_older().execute());
                }
            }
            Intent::StartChatSearch => {
                if self.state.open.is_some() {
                    self.focus = Focus::Conversation;
                    let search = self.conversation.search.get_or_insert_with(ChatSearch::default);
                    search.editing = true;
                }
            }
            Intent::SearchNext => self.step_search(true),
            Intent::SearchPrev => self.step_search(false),
            Intent::JumpTo(message) => self.jump_to(message),
            Intent::OpenLink { target: link, shown } => {
                use caute_application::usecases::links::LinkOutcome;
                match self.app.open_link().execute(&link, shown.as_deref()) {
                    Ok(LinkOutcome::Opened) => self.say(format!("Opened {link}")),
                    Ok(LinkOutcome::ConnectInApp(link)) => self.prepare(link),
                    Ok(LinkOutcome::ConfirmFirst { target, shown }) => self.push(Modal::Confirm(Confirm::new(
                        "Open link?",
                        // The address first: the text is the sender's, of any length.
                        format!("This link leads to:\n{target}\nIts text says \"{}\".", excerpt(&shown)),
                        "Open",
                        // Agreed: the visible text is no longer in question.
                        Intent::OpenLink { target, shown: None },
                    ))),
                    Err(error) => self.say(error.to_string()),
                }
            }
            Intent::CancelFile(message) => {
                if let Some(chat) = self.open_ref() {
                    self.app.run(move |app| app.cancel_file().execute(chat, message));
                }
            }
            Intent::SaveFileTo { message, path } => self.save_file_to(message, path.into()),
            Intent::ShowReportForm { message, reason } => self.show_report_form(message, reason),
            Intent::ReportMessage { message, reason, comment } => self.report(message, reason, comment),

            Intent::ShowAttach => self.show_attach(),
            Intent::PasteImage(bytes) => {
                if self.composer().is_none_or(|composer| composer.disabled.is_some()) {
                    return self.say("Nothing can be sent here.");
                }
                self.ask(move |app, inbox| {
                    inbox.post(Reply::Attach(app.stage_picture().execute(&bytes)?));
                    Ok(())
                });
            }
            Intent::ShowPathForm => self.show_path_form(),
            Intent::RemoveAttachment => self.composer.remove_attachment(),
            Intent::ShowTimerMenu => self.show_timer_menu(),
            Intent::SetTimer(seconds) => self.composer.set_timer(seconds),
            Intent::CancelComposerMode => self.composer.cancel_mode(),

            Intent::ShowNewChat => {
                self.push(Modal::Sheet(Sheet::new(SheetKind::NewChat { incognito: false, invitation: None })));
            }
            Intent::CreateInvitation => self.create_invitation(),
            Intent::ToggleIncognito => self.toggle_incognito(),
            Intent::ShowConnectForm => self.show_connect_form(),
            Intent::Connect { link, incognito } => self.connect(link, incognito),
            Intent::ShowConnectPrepared(chat) => self.show_connect_prepared(chat),
            Intent::ConnectPrepared { chat, incognito } => self.connect_prepared(chat, incognito),
            Intent::ShowAddress => self.show_address(),
            Intent::CreateAddress => self.create_address(),
            Intent::ConfirmDeleteAddress => self.confirm_delete_address(),
            Intent::DeleteAddress => self.delete_address(),
            Intent::SetAutoAccept(on) => self.set_auto_accept(on),
            Intent::ShowNewGroup => self.show_new_group(),
            Intent::CopyText(text) => self.copy(text),
            Intent::ShowChatInfo(chat) => self.show_chat_info(chat),
            Intent::ShowAliasForm(contact) => self.show_alias_form(contact),
            Intent::ShowVerifyForm(contact) => self.show_verify_form(contact),
            Intent::VerifyContact(contact, code) => self.verify(contact, code),

            Intent::ShowMemberMenu(group, member) => self.show_member_menu(group, member),
            Intent::ShowRoleMenu(group, member) => self.show_role_menu(group, member),
            Intent::MemberAction(group, member, action) => self.member_action(group, member, action),
            Intent::ConfirmRemoveMember(group, member) => self.confirm_remove_member(group, member),
            Intent::CreateGroupLink(group) => self.show_link_role_menu(group),
            Intent::CreateGroupLinkAs(group, role) => self.group_link(group, Some(role)),
            Intent::ConfirmDeleteGroupLink(group) => self.confirm_delete_group_link(group),
            Intent::DeleteGroupLink(group) => self.group_link(group, None),
            Intent::ShowAddMember(group) => {
                self.push(Modal::Sheet(Sheet::new(SheetKind::AddMember { group, role: Role::Member }).with_filter()));
            }
            Intent::ShowInviteRoleMenu(group) => self.show_invite_role_menu(group),
            Intent::SetInviteRole(role) => self.set_invite_role(role),
            Intent::ShowJoinGroup(group) => self.show_join_group(group),
            Intent::AddMember(group, contact, role) => self.add_member(group, contact, role),
            Intent::ShowEditGroup(group) => self.show_edit_group(group),
            Intent::ConfirmLeaveGroup(group) => self.confirm_leave(group),
            Intent::LeaveGroup(group) => self.membership(group, false),
            Intent::JoinGroup(group) => self.membership(group, true),

            Intent::ShowProfiles => self.push(Modal::Sheet(Sheet::new(SheetKind::Profiles))),
            Intent::SwitchProfile(profile) => self.switch_profile(profile),
            Intent::ShowNewProfile => self.show_new_profile(),
            Intent::ShowHiddenProfile => self.show_hidden_profile(),
            Intent::ShowProfileMenu(profile) => self.show_profile_menu(profile),
            Intent::ShowRenameProfile(profile) => self.show_rename_profile(profile),
            Intent::SetProfileMuted(profile, muted) => self.set_profile_muted(profile, muted),
            Intent::ShowHideProfile(profile) => self.show_hide_profile(profile),
            Intent::ShowUnhideProfile(profile) => self.show_unhide_profile(profile),
            Intent::ConfirmDeleteProfile(profile) => self.confirm_delete_profile(profile),
            Intent::DeleteProfile { profile, password } => {
                self.delete_profile(profile, password, caute_application::usecases::profiles::ProfileDeletion::WithServerData);
            }
            Intent::DeleteProfileLocally { profile, password } => {
                self.delete_profile(profile, password, caute_application::usecases::profiles::ProfileDeletion::LocalOnly);
            }
            Intent::ShowDeleteProfileChoice { profile, password } => self.show_delete_profile_choice(profile, password),

            Intent::ForwardTo(chat) => self.forward_to(chat),

            Intent::ShowChatPreferences(chat) => self.show_chat_preferences(chat),
            Intent::ShowContactFeatureMenu(contact, feature) => self.show_contact_feature_menu(contact, feature),
            Intent::SetContactFeature(contact, feature, allow) => self.set_contact_feature(contact, feature, allow),
            Intent::SetGroupFeature(group, feature, on) => self.set_group_feature(group, feature, on),
            Intent::ShowGroupFeatureRoleMenu(group, feature) => self.show_group_feature_role_menu(group, feature),
            Intent::SetGroupFeatureRole(group, feature, role) => self.set_group_feature_role(group, feature, role),
            Intent::ShowChatTimerMenu(chat) => self.show_chat_timer_menu(chat),
            Intent::SetChatTimer(chat, timer) => self.set_chat_timer(chat, timer),
            Intent::ShowChatLifetimeMenu(chat) => self.show_chat_lifetime_menu(chat),
            Intent::SetChatLifetime(chat, lifetime) => self.set_chat_lifetime(chat, lifetime),
            Intent::ConfirmChatLifetime(chat, lifetime) => self.confirm_chat_lifetime(chat, lifetime),
            Intent::ShowMemberInfo(group, member) => self.show_member_info(group, member),
            Intent::BlockMemberForMe(group, member, blocked) => self.block_member_for_me(group, member, blocked),
            Intent::ShowVerifyMemberForm(group, member) => self.show_verify_member_form(group, member),
            Intent::VerifyMember(group, member, code) => self.verify_member(group, member, code),
            Intent::MessageMember(group, member) => self.message_member(group, member),
            Intent::ShowGroupLink(group) => self.show_group_link(group),
            Intent::ShowGroupLinkRoleMenu(group) => self.show_group_link_role_menu(group),
            Intent::SetGroupLinkRole(group, role) => self.set_group_link_role(group, role),
            Intent::ShowRenameTag(tag) => self.show_rename_tag(tag),
            Intent::MoveTag(tag, up) => self.move_tag(tag, up),
            Intent::ShowFirstMessageForm(chat) => self.show_first_message_form(chat),
            Intent::Settings(intent) => self.settings(intent),
            Intent::Appearance(intent) => self.appearance_intent(intent),
            Intent::Spelling(intent) => self.spelling_intent(intent),
            Intent::Scripts(intent) => self.script_intent(intent),
            Intent::ShowComposerMenu => self.show_composer_menu(),
            Intent::WriteCommand => self.write_command(),
            Intent::StartChat => self.start_chat(),
            Intent::LoadNewer => self.load_newer(),
            Intent::ShowReports(group) => self.show_reports(group),
            Intent::ShowReportMenu(group, report) => self.show_report_menu(group, report),
            Intent::ArchiveReport { group, report, for_all_moderators } => self.archive_report(group, report, for_all_moderators),
            Intent::ConfirmArchiveAllReports(group) => self.confirm_archive_all_reports(group),
            Intent::ArchiveAllReports(group) => self.archive_all_reports(group),
            Intent::ConfirmDeleteReport(group, report) => self.confirm_delete_report(group, report),
            Intent::DeleteReport(group, report) => self.delete_report(group, report),
            Intent::ShowReportedMessage(group, message) => self.show_reported_message(group, message),

            // Movement, editing and picks were handled by whoever had the focus.
            _ => {}
        }
    }

    fn show_main_menu(&mut self) {
        let mut items = vec![
            MenuItem::new("New chat…", Intent::ShowNewChat),
            MenuItem::new("Search chats", Intent::StartListSearch),
            MenuItem::new("Tags (chat lists)…", Intent::ShowTagList),
        ];
        if self.state.open.is_some() {
            items.push(MenuItem::new("Chat info", Intent::ShowChatInfo(None)));
            items.push(MenuItem::new("Search in this chat", Intent::StartChatSearch));
            items.push(MenuItem::new("Run a script on the message…", Intent::Scripts(ScriptIntent::ShowList)).hint("F9"));
        }
        items.extend([
            MenuItem::new("Profiles…", Intent::ShowProfiles),
            MenuItem::new("Settings…", Intent::ShowSettings),
            MenuItem::new("Keys", Intent::ShowHelp),
            MenuItem::new("Quit", Intent::Quit),
        ]);
        self.push(Modal::Menu(Menu::new("SimpleX Chat", items)));
    }

    fn show_settings(&mut self) {
        self.push(Modal::Sheet(Sheet::new(SheetKind::Settings { version: None })));
        self.ask(|app, inbox| {
            inbox.post(Reply::Version(app.queries().core_version()?));
            Ok(())
        });
    }
}
