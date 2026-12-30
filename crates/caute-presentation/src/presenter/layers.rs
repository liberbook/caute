//! Intents while a layer (menu, confirmation, form, sheet, help) is open.

use caute_application::ports::GroupDetails;

use super::{Presenter, Reply};
use crate::composer::expand_path;
use crate::files::{BrowseRowKind, Chosen, PREF_SHOW_HIDDEN};
use crate::intent::Intent;
use crate::modal::{Form, FormPurpose, Modal, SheetKind};
use crate::text::TextEdit;

/// What the top layer decided an intent means.
enum Outcome {
    Stay,
    Close,
    /// Close the layer, then do this.
    CloseAnd(Intent),
    /// Keep the layer, do this.
    Run(Intent),
    Submit,
    /// The file browser's answer.
    Chosen(Chosen),
    /// A raw command typed into the console.
    Command(String),
    /// Not the layer's business: a command.
    Pass(Intent),
}

fn step(selected: &mut usize, count: usize, intent: &Intent, page: usize) -> bool {
    let last = count.saturating_sub(1);
    *selected = match intent {
        Intent::Up => selected.saturating_sub(1),
        Intent::Down => (*selected + 1).min(last),
        Intent::PageUp => selected.saturating_sub(page),
        Intent::PageDown => (*selected + page).min(last),
        Intent::Top => 0,
        Intent::Bottom => last,
        _ => return false,
    };
    true
}

impl Presenter {
    pub(crate) fn handle_layer(&mut self, intent: Intent) {
        let page = self.page;
        let Some(top) = self.modals.last_mut() else {
            return;
        };
        let outcome = match top {
            Modal::Help => match intent {
                Intent::Back | Intent::Activate | Intent::ShowHelp => Outcome::Close,
                _ => Outcome::Stay,
            },
            Modal::Menu(menu) => match intent {
                Intent::Back | Intent::Answer(false) => Outcome::Close,
                Intent::Activate => match menu.items.get(menu.selected) {
                    Some(item) => Outcome::CloseAnd(item.intent.clone()),
                    None => Outcome::Close,
                },
                Intent::Pick(index) => match menu.items.get(index) {
                    Some(item) => Outcome::CloseAnd(item.intent.clone()),
                    None => Outcome::Stay,
                },
                other => {
                    step(&mut menu.selected, menu.items.len(), &other, page);
                    Outcome::Stay
                }
            },
            Modal::Confirm(confirm) => match intent {
                // Enter presses the button that has the focus; a dangerous
                // question starts on "Cancel".
                Intent::Activate if confirm.confirm_focused => Outcome::CloseAnd(confirm.intent.clone()),
                Intent::Pick(0) => Outcome::CloseAnd(confirm.intent.clone()),
                // A typed "yes" counts only where Enter would do the same: a
                // word typed into the wrong place (it may well hold a "y" and
                // end with Enter) must not agree to anything.
                Intent::Answer(true) if confirm.confirm_focused => Outcome::CloseAnd(confirm.intent.clone()),
                Intent::Answer(true) => Outcome::Stay,
                Intent::Activate | Intent::Pick(_) | Intent::Back | Intent::Answer(false) => Outcome::Close,
                Intent::FocusNext | Intent::FocusPrev => {
                    confirm.confirm_focused = !confirm.confirm_focused;
                    Outcome::Stay
                }
                _ => Outcome::Stay,
            },
            Modal::Files(browser) => {
                let folders = &*self.folders;
                let filtering = !browser.filter.is_empty();
                match intent {
                    Intent::Back if filtering => {
                        browser.edit(&TextEdit::Clear);
                        Outcome::Stay
                    }
                    Intent::Back => Outcome::Close,
                    Intent::Up | Intent::Edit(TextEdit::Up) => {
                        browser.move_by(-1);
                        Outcome::Stay
                    }
                    Intent::Down | Intent::Edit(TextEdit::Down) => {
                        browser.move_by(1);
                        Outcome::Stay
                    }
                    Intent::PageUp => {
                        browser.move_by(-(page as isize));
                        Outcome::Stay
                    }
                    Intent::PageDown => {
                        browser.move_by(page as isize);
                        Outcome::Stay
                    }
                    Intent::Top => {
                        browser.move_to_end(false);
                        Outcome::Stay
                    }
                    Intent::Bottom => {
                        browser.move_to_end(true);
                        Outcome::Stay
                    }
                    Intent::Pick(index) if index < browser.rows().len() => {
                        browser.selected = index;
                        browser.activate(folders).map_or(Outcome::Stay, Outcome::Chosen)
                    }
                    Intent::Activate | Intent::Edit(TextEdit::Newline) => {
                        browser.activate(folders).map_or(Outcome::Stay, Outcome::Chosen)
                    }
                    // With nothing typed, the arrows walk the tree.
                    Intent::BrowseParent | Intent::Edit(TextEdit::Backspace | TextEdit::Left) if !filtering || intent == Intent::BrowseParent => {
                        browser.parent(folders);
                        Outcome::Stay
                    }
                    Intent::Edit(TextEdit::Right) if !filtering => {
                        if browser.selected_kind() == Some(BrowseRowKind::Folder) {
                            browser.activate(folders);
                        }
                        Outcome::Stay
                    }
                    Intent::ToggleHiddenFiles => {
                        browser.toggle_hidden();
                        let shown = browser.show_hidden;
                        self.app.run(move |app| app.save_setting().execute(PREF_SHOW_HIDDEN, if shown { "true" } else { "false" }));
                        Outcome::Stay
                    }
                    Intent::Edit(edit) => {
                        browser.edit(&edit);
                        Outcome::Stay
                    }
                    // The second is the answer to "Replace …?", asked over the browser.
                    Intent::ShowPathForm | Intent::SaveFileTo { .. } => Outcome::Run(intent),
                    _ => Outcome::Stay,
                }
            }
            Modal::Form(form) => {
                let last = form.fields.len().saturating_sub(1);
                let single_line = form.focused_field().is_some_and(|field| !field.multiline);
                match intent {
                    Intent::Back => Outcome::Close,
                    Intent::Up | Intent::FocusPrev => {
                        form.focused = form.focused.saturating_sub(1);
                        Outcome::Stay
                    }
                    Intent::Down | Intent::FocusNext => {
                        form.focused = (form.focused + 1).min(last);
                        Outcome::Stay
                    }
                    Intent::Activate | Intent::Edit(TextEdit::Newline) if single_line || intent == Intent::Activate => {
                        if form.focused < last {
                            form.focused += 1;
                            Outcome::Stay
                        } else {
                            Outcome::Submit
                        }
                    }
                    Intent::Edit(edit) => {
                        if let Some(field) = form.focused_field() {
                            field.input.apply(&edit);
                        }
                        Outcome::Stay
                    }
                    _ => Outcome::Stay,
                }
            }
            Modal::Sheet(sheet) => match intent {
                Intent::Back => Outcome::Close,
                Intent::Up | Intent::Edit(TextEdit::Up) => {
                    sheet.step(false, 1);
                    Outcome::Stay
                }
                Intent::Down | Intent::Edit(TextEdit::Down) => {
                    sheet.step(true, 1);
                    Outcome::Stay
                }
                Intent::PageUp => {
                    sheet.step(false, page);
                    Outcome::Stay
                }
                Intent::PageDown => {
                    sheet.step(true, page);
                    Outcome::Stay
                }
                Intent::Top => {
                    sheet.step(false, usize::MAX);
                    Outcome::Stay
                }
                Intent::Bottom => {
                    sheet.step(true, usize::MAX);
                    Outcome::Stay
                }
                // The console's field takes a command; Enter sends it.
                Intent::Activate | Intent::Edit(TextEdit::Newline) if matches!(sheet.kind, SheetKind::Console { .. }) => {
                    match sheet.filter.as_mut().map(crate::text::TextInput::take).filter(|text| !text.trim().is_empty()) {
                        Some(command) => Outcome::Command(command),
                        None => sheet.selected_intent().map_or(Outcome::Stay, Outcome::Run),
                    }
                }
                Intent::Activate | Intent::Edit(TextEdit::Newline) => {
                    sheet.selected_intent().map_or(Outcome::Stay, Outcome::Run)
                }
                Intent::Pick(index) => {
                    if sheet.lines.get(index).is_some_and(|line| line.is_selectable()) {
                        sheet.selected = index;
                        sheet.selected_intent().map_or(Outcome::Stay, Outcome::Run)
                    } else {
                        Outcome::Stay
                    }
                }
                Intent::Edit(edit) => {
                    if let Some(filter) = &mut sheet.filter {
                        filter.apply(&edit);
                        if !matches!(sheet.kind, SheetKind::Console { .. }) {
                            // The first match is chosen, not the line that was.
                            sheet.selected = 0;
                            sheet.lines.clear();
                        }
                    }
                    Outcome::Stay
                }
                other => Outcome::Pass(other),
            },
        };
        match outcome {
            Outcome::Stay => {}
            Outcome::Close => {
                self.modals.pop();
            }
            Outcome::CloseAnd(intent) => {
                self.modals.pop();
                self.handle(intent);
            }
            Outcome::Run(intent) | Outcome::Pass(intent) => self.after_layer(intent),
            Outcome::Submit => {
                if let Some(Modal::Form(form)) = self.modals.pop() {
                    self.submit(form);
                }
            }
            Outcome::Chosen(chosen) => self.chosen(chosen),
            Outcome::Command(command) => self.console_command(command),
        }
    }

    /// An intent that came out of a layer: a command, or movement meant for
    /// what is below once the layers are gone.
    fn after_layer(&mut self, intent: Intent) {
        match intent {
            Intent::FocusNext | Intent::FocusPrev | Intent::Pick(_) => {}
            other => self.command(other),
        }
    }

    /// Puts a form back with a remark, when what was typed cannot be used.
    fn reject(&mut self, mut form: Form, remark: &str) {
        form.focused = 0;
        self.say(remark);
        self.push(Modal::Form(form));
    }

    fn submit(&mut self, form: Form) {
        let Some(form) = self.submit_detail_form(form) else {
            return;
        };
        let first = form.value(0);
        match form.purpose.clone() {
            FormPurpose::FirstProfile => {}
            FormPurpose::NewProfile => {
                if first.is_empty() {
                    return self.reject(form, "A profile needs a name.");
                }
                let full_name = form.value(1);
                self.forget_unsent();
                self.ask(move |app, inbox| {
                    app.create_profile().execute(&first, &full_name)?;
                    inbox.post(Reply::CloseLayers);
                    Ok(())
                });
            }
            FormPurpose::HiddenProfile => self.open_hidden_profile(first),
            FormPurpose::RenameProfile(profile) => {
                if first.is_empty() {
                    return self.reject(form, "A profile needs a name.");
                }
                self.rename_profile(profile, first, form.value(1));
            }
            FormPurpose::HideProfile(profile) => {
                if first.is_empty() {
                    return self.reject(form, "Type a password for the hidden profile.");
                }
                if first != form.value(1) {
                    return self.reject(form, "The two passwords differ.");
                }
                self.set_profile_hidden(profile, first);
            }
            FormPurpose::UnhideProfile(profile) => {
                if first.is_empty() {
                    return self.reject(form, "Type the password of the hidden profile.");
                }
                self.set_profile_hidden(profile, first);
            }
            FormPurpose::DeleteHiddenProfile(profile) => {
                if first.is_empty() {
                    return self.reject(form, "Type the password of the hidden profile.");
                }
                self.ask_delete_profile(profile, Some(first));
            }
            FormPurpose::Report { message, reason } => self.report(message, reason, first),
            FormPurpose::AttachFile => {
                if first.is_empty() {
                    return self.reject(form, "Type the path of the file to send.");
                }
                let path = expand_path(&first, &self.folders.home());
                if !self.folders.is_file(&path) {
                    let remark = if self.folders.is_dir(&path) { "That is a folder. Type the path of a file." } else { "There is no such file." };
                    return self.reject(form, remark);
                }
                self.chosen(Chosen::File(path));
            }
            FormPurpose::SaveFile(message) => {
                if first.is_empty() {
                    return self.reject(form, "Type where to save the file.");
                }
                // A folder keeps the file's own name.
                let mut path = expand_path(&first, &self.folders.home());
                if self.folders.is_dir(&path) {
                    let name = self.loaded(message).and_then(|m| m.file.as_ref()).map(|file| file.name.clone());
                    match name {
                        Some(name) => path.push(name),
                        None => return,
                    }
                }
                self.chosen(Chosen::SaveTo { message, path });
            }
            FormPurpose::Alias(contact) => self.ask(move |app, inbox| {
                app.set_alias().execute(contact, &first)?;
                super::people::post_contact(app, inbox, contact)
            }),
            FormPurpose::VerifyCode(contact) => self.verify(contact, Some(first)),
            FormPurpose::ConnectLink => {
                if first.is_empty() {
                    return self.reject(form, "Paste the link you received.");
                }
                self.prepare(first);
            }
            FormPurpose::NewGroup => {
                if first.is_empty() {
                    return self.reject(form, "A group needs a name.");
                }
                let details = GroupDetails { display_name: first, description: form.value(1), ..GroupDetails::default() };
                let incognito = self.incognito();
                self.ask(move |app, inbox| {
                    let created = app.create_group().execute(&details, incognito)?;
                    inbox.post(Reply::Show(created));
                    Ok(())
                });
            }
            FormPurpose::EditGroup(group) => {
                if first.is_empty() {
                    return self.reject(form, "A group needs a name.");
                }
                let details = GroupDetails {
                    display_name: first,
                    full_name: form.value(1),
                    description: form.value(2),
                    welcome: form.value(3),
                    link: None,
                };
                self.ask(move |app, inbox| {
                    app.update_group().execute(group, &details)?;
                    super::groups::post_group(app, inbox, group)
                });
            }
            // The forms of the detail and settings screens were dealt with by `submit_detail_form`.
            FormPurpose::VerifyMember(..)
            | FormPurpose::MessageMember(..)
            | FormPurpose::RenameTag(_)
            | FormPurpose::FirstMessage(_)
            | FormPurpose::Proxy
            | FormPurpose::Timeouts
            | FormPurpose::OwnProfile
            | FormPurpose::ProfilePicture
            | FormPurpose::ChangePassphrase
            | FormPurpose::ExportArchive
            | FormPurpose::ImportArchive
            | FormPurpose::AddServer(_) => {}
            FormPurpose::NewTag => {
                if first.is_empty() {
                    return self.reject(form, "A tag needs a name.");
                }
                let emoji = form.value(1);
                self.ask(move |app, _| app.edit_tags().create(Some(emoji.as_str()), &first));
            }
        }
    }
}
