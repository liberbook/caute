//! Commands about people: links, the address, contact details, profiles.

use caute_application::usecases::profiles::ProfileDeletion;
use caute_application::ports::LinkPlan;
use caute_application::usecases::people::Connected;
use caute_application::{App, AppError, Result};
use caute_domain::{ChatRef, ContactId, ProfileId};

use super::{Inbox, Presenter, Reply};
use crate::intent::Intent;
use crate::modal::{Confirm, Field, Form, FormPurpose, Menu, MenuItem, Modal, Sheet, SheetKind};

/// Reads a contact's details and security code and posts them to the sheet.
pub(crate) fn post_contact(app: &App, inbox: &Inbox, contact: ContactId) -> Result<()> {
    let details = app.queries().contact_details(contact)?;
    // A contact that is not connected yet has details but no code; the sheet says so.
    let code = app.queries().contact_code(contact);
    inbox.post(Reply::Contact { contact, details, code });
    Ok(())
}

impl Presenter {
    fn new_chat_sheet(&mut self) -> Option<(&mut bool, bool)> {
        self.modals.iter_mut().find_map(|modal| match modal {
            Modal::Sheet(Sheet { kind: SheetKind::NewChat { incognito, .. }, .. }) => {
                let now = *incognito;
                Some((incognito, now))
            }
            _ => None,
        })
    }

    /// The "incognito" switch of the new-chat sheet, when that sheet is open.
    pub(crate) fn incognito(&mut self) -> bool {
        self.new_chat_sheet().is_some_and(|(_, on)| on)
    }

    pub(crate) fn toggle_incognito(&mut self) {
        if let Some((incognito, on)) = self.new_chat_sheet() {
            *incognito = !on;
        }
    }

    pub(crate) fn create_invitation(&mut self) {
        let incognito = self.incognito();
        self.ask(move |app, inbox| {
            let pending = app.create_invitation().execute(incognito)?;
            inbox.post(Reply::Invitation(pending));
            Ok(())
        });
    }

    pub(crate) fn show_connect_form(&mut self) {
        let form = Form::new("Connect via link", FormPurpose::ConnectLink, vec![Field::new("Link")])
            .note("Paste a one-time invitation, a contact address or a group link.")
            .submit("Continue");
        self.push(Modal::Form(form));
    }

    /// The question about a link, or (when the user went on meanwhile and is
    /// not `here` any more) only a word about it.
    pub(crate) fn show_plan(&mut self, link: String, plan: LinkPlan, here: bool) {
        let incognito = self.incognito();
        let named = |name: Option<String>, what: &str| name.map_or_else(|| what.to_owned(), |name| format!("{what} {name}"));
        let (title, verb) = match plan {
            LinkPlan::NewContact { name } => (format!("Connect to {}?", named(name, "the contact")), "Connect"),
            LinkPlan::NewGroup { name } => (format!("Join {}?", named(name, "the group")), "Join"),
            LinkPlan::Own => return self.say("This is your own link."),
            LinkPlan::Known(chat) if !here => {
                let name = self.state.chat(chat).map(crate::chat_list::title).unwrap_or_default();
                return self.say(format!("There already is a chat for this link: {name}."));
            }
            LinkPlan::Known(chat) => {
                self.say("There already is a chat for this link.");
                self.close_layers();
                return self.open(chat);
            }
            LinkPlan::Invalid(reason) => return self.say(reason),
        };
        if !here {
            return self.say(format!("{title} Open the link again to answer."));
        }
        // Which profile the other side sees is chosen here, as in the classic app.
        let connect = |incognito| Intent::Connect { link: link.clone(), incognito };
        let mut menu = Menu::new(
            title,
            vec![
                MenuItem::new(format!("{verb} with your profile"), connect(false)).hint("your name is shared"),
                MenuItem::new(format!("{verb} incognito"), connect(true)).hint("a random name is shared"),
            ],
        );
        menu.selected = usize::from(incognito);
        self.push(Modal::Menu(menu));
    }

    pub(crate) fn connect(&mut self, link: String, incognito: bool) {
        self.ask(move |app, inbox| {
            match app.connect().execute(&link, incognito)? {
                Connected::Started(_) => {
                    inbox.post(Reply::CloseLayersHere);
                    inbox.notice("Connecting… The chat appears when the other side answers.");
                }
                Connected::Known(chat) => inbox.post(Reply::Show(chat)),
            }
            Ok(())
        });
    }

    /// The ways to connect a chat that was made from a link and waits.
    pub(crate) fn show_connect_prepared(&mut self, chat: ChatRef) {
        let Some(row) = self.state.chat(chat).filter(|row| row.prepared) else {
            return self.say("This chat is connected already.");
        };
        let group = matches!(row.kind, caute_domain::ChatKind::Group { .. }) && !row.business;
        let verb = if group { "Join" } else { "Connect" };
        let connect = |incognito| Intent::ConnectPrepared { chat, incognito };
        let items = vec![
            MenuItem::new(format!("{verb} with your profile"), connect(false)).hint("your name is shared"),
            MenuItem::new(format!("{verb} incognito"), connect(true)).hint("a random name is shared"),
            MenuItem::new("Delete this chat…", Intent::ConfirmRemoveChat(chat, caute_application::usecases::chats::Removal::Delete)).danger(),
        ];
        let question = if group { "Join" } else { "Connect to" };
        self.push(Modal::Menu(Menu::new(format!("{question} {}?", crate::chat_list::title(row)), items)));
    }

    pub(crate) fn connect_prepared(&mut self, chat: ChatRef, incognito: bool) {
        let message = self.first_message(chat);
        self.ask(move |app, inbox| {
            let connected = app.connect_prepared().execute(chat, incognito, message.as_deref())?;
            // The first message, if one went along, is in the chat now. (Not
            // when the user went to another chat meanwhile.)
            if app.store().read(|state| state.open.as_ref().is_some_and(|open| open.chat == chat || open.chat == connected)) {
                app.open_chat().execute(connected)?;
            }
            inbox.notice("Connecting… You can write as soon as the other side answers.");
            inbox.post(Reply::Show(connected));
            Ok(())
        });
    }

    // ---- address

    pub(crate) fn show_address(&mut self) {
        self.push(Modal::Sheet(Sheet::new(SheetKind::Address { address: None })));
        self.ask(|app, inbox| {
            inbox.post(Reply::Address(app.queries().address()?));
            Ok(())
        });
    }

    pub(crate) fn create_address(&mut self) {
        self.ask(|app, inbox| {
            inbox.post(Reply::Address(Some(app.manage_address().create()?)));
            Ok(())
        });
    }

    pub(crate) fn confirm_delete_address(&mut self) {
        self.push(Modal::Confirm(
            Confirm::new(
                "Delete address?",
                "All your contacts will remain connected. Nobody will be able to connect to you through the address any more.",
                "Delete",
                Intent::DeleteAddress,
            )
            .danger(),
        ));
    }

    pub(crate) fn delete_address(&mut self) {
        self.ask(|app, inbox| {
            app.manage_address().delete()?;
            inbox.post(Reply::Address(None));
            Ok(())
        });
    }

    pub(crate) fn set_auto_accept(&mut self, on: bool) {
        self.ask(move |app, inbox| {
            inbox.post(Reply::Address(Some(app.manage_address().set_auto_accept(on)?)));
            Ok(())
        });
    }

    // ---- contact and group details

    pub(crate) fn show_chat_info(&mut self, chat: Option<ChatRef>) {
        let chat = chat.or_else(|| self.open_ref()).or_else(|| self.list.selected(&self.state));
        match chat {
            Some(ChatRef::Direct(contact)) => {
                self.push(Modal::Sheet(Sheet::new(SheetKind::ContactInfo { contact, details: None, code: None })));
                self.ask(move |app, inbox| post_contact(app, inbox, contact));
            }
            Some(ChatRef::Group(group)) => {
                self.push(Modal::Sheet(Sheet::new(SheetKind::GroupInfo { group, details: None, members: None })));
                self.ask(move |app, inbox| super::groups::post_group(app, inbox, group));
            }
            Some(chat @ ChatRef::Connection(_)) => self.push(Modal::Sheet(Sheet::new(SheetKind::Connection { chat }))),
            Some(_) => self.say("There are no details for this chat."),
            None => {}
        }
    }

    pub(crate) fn show_alias_form(&mut self, contact: ContactId) {
        let current = self.modals.iter().find_map(|modal| match modal {
            Modal::Sheet(Sheet { kind: SheetKind::ContactInfo { contact: of, details: Some(details), .. }, .. })
                if *of == contact =>
            {
                Some(details.alias.clone())
            }
            _ => None,
        });
        let field = Field::new("Alias").with_text(current.unwrap_or_default());
        let form = Form::new("Set alias", FormPurpose::Alias(contact), vec![field])
            .note("A name only you see. Leave it empty to show the contact's own name.")
            .submit("Save");
        self.push(Modal::Form(form));
    }

    pub(crate) fn show_verify_form(&mut self, contact: ContactId) {
        let form = Form::new("Verify security code", FormPurpose::VerifyCode(contact), vec![Field::new("Their code")])
            .note("Ask your contact to read their code to you over another channel and type it here.")
            .submit("Verify");
        self.push(Modal::Form(form));
    }

    pub(crate) fn verify(&mut self, contact: ContactId, code: Option<String>) {
        self.ask(move |app, inbox| {
            let verified = app.verify_contact().execute(contact, code.as_deref())?;
            inbox.notice(match (verified, code.is_some()) {
                (true, _) => "The codes match: the contact is verified.",
                (false, true) => "The code does not match. The connection may be compromised.",
                (false, false) => "Verification cleared.",
            });
            post_contact(app, inbox, contact)
        });
    }

    // ---- profiles

    pub(crate) fn switch_profile(&mut self, target: ProfileId) {
        if self.state.active_profile().is_some_and(|p| p.id == target) {
            self.close_layers();
            return;
        }
        self.forget_unsent();
        self.ask(move |app, inbox| {
            app.switch_profile().execute(target, None)?;
            inbox.post(Reply::CloseLayers);
            Ok(())
        });
    }

    pub(crate) fn show_new_profile(&mut self) {
        let fields = vec![Field::new("Profile name"), Field::new("Full name (optional)")];
        self.push(Modal::Form(Form::new("Create a profile", FormPurpose::NewProfile, fields).submit("Create")));
    }

    pub(crate) fn show_hidden_profile(&mut self) {
        let form = Form::new("Open a hidden profile", FormPurpose::HiddenProfile, vec![Field::new("Password").secret()])
            .note("Type the password of the hidden profile.")
            .submit("Open");
        self.push(Modal::Form(form));
    }

    /// Opens the hidden profile this password belongs to, if any.
    pub(crate) fn open_hidden_profile(&mut self, password: String) {
        let hidden: Vec<ProfileId> = self.state.profiles.iter().filter(|p| p.hidden && !p.active).map(|p| p.id).collect();
        self.forget_unsent();
        self.ask(move |app, inbox| {
            for candidate in hidden {
                match app.switch_profile().execute(candidate, Some(&password)) {
                    Ok(()) => {
                        inbox.post(Reply::CloseLayers);
                        return Ok(());
                    }
                    // A wrong password for this profile; another may have it.
                    Err(AppError::Core(_) | AppError::NotAllowed(_)) => {}
                    Err(other) => return Err(other),
                }
            }
            Err(AppError::NotAllowed("No hidden profile has this password.".into()))
        });
    }

    // ---- one profile: rename, mute, hide, delete

    fn profile_named(&self, target: ProfileId) -> Option<caute_domain::Profile> {
        self.state.profiles.iter().find(|p| p.id == target).cloned()
    }

    pub(crate) fn show_profile_menu(&mut self, target: ProfileId) {
        let Some(found) = self.profile_named(target) else {
            return;
        };
        let mut items = Vec::new();
        if !found.active {
            items.push(MenuItem::new("Switch to this profile", Intent::SwitchProfile(target)));
        }
        items.push(MenuItem::new("Rename…", Intent::ShowRenameProfile(target)));
        items.push(if found.notifications {
            MenuItem::new("Mute", Intent::SetProfileMuted(target, true)).hint("no notifications while it is not active")
        } else {
            MenuItem::new("Unmute", Intent::SetProfileMuted(target, false))
        });
        items.push(if found.hidden {
            MenuItem::new("Unhide…", Intent::ShowUnhideProfile(target))
        } else {
            MenuItem::new("Hide…", Intent::ShowHideProfile(target)).hint("shown only with its password")
        });
        items.push(MenuItem::new("Delete…", Intent::ConfirmDeleteProfile(target)).danger());
        self.push(Modal::Menu(Menu::new(found.title(), items)));
    }

    pub(crate) fn show_rename_profile(&mut self, target: ProfileId) {
        let Some(found) = self.profile_named(target) else {
            return;
        };
        let fields = vec![
            Field::new("Profile name").with_text(found.display_name),
            Field::new("Full name (optional)").with_text(found.full_name),
        ];
        let form = Form::new("Rename the profile", FormPurpose::RenameProfile(target), fields)
            .note("Your contacts are sent the new name.")
            .submit("Save");
        self.push(Modal::Form(form));
    }

    pub(crate) fn rename_profile(&mut self, target: ProfileId, name: String, full_name: String) {
        self.ask(move |app, inbox| {
            app.change_profile().rename(target, &name, &full_name)?;
            inbox.notice(format!("The profile is now called {name}."));
            Ok(())
        });
    }

    pub(crate) fn set_profile_muted(&mut self, target: ProfileId, muted: bool) {
        self.ask(move |app, inbox| {
            app.change_profile().set_muted(target, muted)?;
            inbox.notice(if muted { "The profile is muted." } else { "The profile is unmuted." });
            Ok(())
        });
    }

    pub(crate) fn show_hide_profile(&mut self, target: ProfileId) {
        let fields = vec![Field::new("Password").secret(), Field::new("Repeat the password").secret()];
        let form = Form::new("Hide the profile", FormPurpose::HideProfile(target), fields)
            .note(
                "A hidden profile is left out of the list of profiles. To open it, choose \"Open a hidden profile\" \
                 and type this password. There is no way to recover a forgotten password.",
            )
            .submit("Hide");
        self.push(Modal::Form(form));
    }

    pub(crate) fn show_unhide_profile(&mut self, target: ProfileId) {
        let form = Form::new("Unhide the profile", FormPurpose::UnhideProfile(target), vec![Field::new("Password").secret()])
            .note("Type the profile's password to show it in the list of profiles again.")
            .submit("Unhide");
        self.push(Modal::Form(form));
    }

    /// Hides a visible profile behind `password`, or shows a hidden one again
    /// when `password` is its password.
    pub(crate) fn set_profile_hidden(&mut self, target: ProfileId, password: String) {
        let was_hidden = self.profile_named(target).is_some_and(|p| p.hidden);
        self.ask(move |app, inbox| {
            // Said in so many words: hiding and showing again are two calls.
            let changed =
                if was_hidden { app.hide_profile().unhide(target, &password)? } else { app.hide_profile().hide(target, &password)? };
            inbox.notice(if changed.hidden {
                "The profile is hidden. Open it with \"Open a hidden profile\" and its password."
            } else {
                "The profile is shown in the list again."
            });
            Ok(())
        });
    }

    pub(crate) fn confirm_delete_profile(&mut self, target: ProfileId) {
        let Some(found) = self.profile_named(target) else {
            return;
        };
        if found.hidden {
            let form = Form::new(
                "Delete a hidden profile",
                FormPurpose::DeleteHiddenProfile(target),
                vec![Field::new("Password").secret()],
            )
            .note("Type the profile's password; you are asked once more before anything is deleted.")
            .submit("Continue");
            return self.push(Modal::Form(form));
        }
        self.ask_delete_profile(target, None);
    }

    pub(crate) fn ask_delete_profile(&mut self, target: ProfileId, password: Option<String>) {
        let Some(found) = self.profile_named(target) else {
            return;
        };
        let others = self.state.profiles.iter().filter(|p| p.id != target && !p.hidden).count();
        if found.active && others == 0 {
            return self.say("This is the only visible profile. Create another one before deleting it.");
        }
        // The question and the two ways, worded as in the classic app.
        self.push(Modal::Confirm(
            Confirm::new(
                format!("Delete chat profile {}?", found.display_name),
                "All chats and messages will be deleted - this cannot be undone!",
                "Delete profile…",
                Intent::ShowDeleteProfileChoice { profile: target, password },
            )
            .danger(),
        ));
    }

    /// With or without the profile's connections on the servers.
    pub(crate) fn show_delete_profile_choice(&mut self, target: ProfileId, password: Option<String>) {
        if self.profile_named(target).is_none() {
            return;
        }
        let items = vec![
            MenuItem::new("Profile and server connections", Intent::DeleteProfile { profile: target, password: password.clone() })
                .hint("contacts can no longer write to it")
                .danger(),
            MenuItem::new("Local profile data only", Intent::DeleteProfileLocally { profile: target, password })
                .hint("the servers keep its connections")
                .danger(),
        ];
        self.push(Modal::Menu(Menu::new("Delete chat profile for", items)));
    }

    pub(crate) fn delete_profile(&mut self, target: ProfileId, password: Option<String>, how: ProfileDeletion) {
        let Some(found) = self.profile_named(target) else {
            return;
        };
        if found.active {
            self.forget_unsent();
        }
        self.ask(move |app, inbox| {
            app.delete_profile().execute(target, password.as_deref(), how)?;
            inbox.notice(match how {
                ProfileDeletion::WithServerData => format!("The profile {} was deleted.", found.display_name),
                ProfileDeletion::LocalOnly => format!("The profile {} was deleted from this device.", found.display_name),
            });
            Ok(())
        });
    }
}
