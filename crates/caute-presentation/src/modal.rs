//! Layers above the main screen, as plain data: menus, confirmations, forms
//! and sheets (scrolling lists of facts and actions). A front end draws the
//! four shapes once and gets every dialog of the program.

use caute_application::ports::{
    Address, ChatLifetime, ContactDetails, GroupDetails, GroupLinkDetails, LinkPreview, MemberDetails, MessageDetails,
    NetworkSettings, NetworkStatistics, Operator, OwnProfile, PrivacySettings, ServerKind, StorageUsage, UsageConditions,
    UserServer,
};
use caute_domain::{
    ChatRef, ContactId, ContactPreferences, GroupId, GroupPreferences, Member, MemberId, MessageId, PendingConnection,
    ProfileId, Role, TagId,
};

use crate::files::FileBrowser;
use crate::intent::{Intent, ReportReason};
use crate::text::TextInput;

/// One choice of a menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuItem {
    pub label: String,
    /// Extra words on the right (the current value, a key).
    pub hint: String,
    pub intent: Intent,
    /// Destructive: drawn as a warning.
    pub danger: bool,
}

impl MenuItem {
    pub fn new(label: impl Into<String>, intent: Intent) -> Self {
        Self { label: label.into(), hint: String::new(), intent, danger: false }
    }

    #[must_use]
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    #[must_use]
    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = hint.into();
        self
    }
}

/// A list of choices; picking one closes the menu and runs its intent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Menu {
    pub title: String,
    pub items: Vec<MenuItem>,
    pub selected: usize,
    /// The part of the message being written it is about (byte range), so
    /// a view with a pointer can open it there.
    pub about: Option<std::ops::Range<usize>>,
}

impl Menu {
    pub fn new(title: impl Into<String>, items: Vec<MenuItem>) -> Self {
        Self { title: title.into(), items, selected: 0, about: None }
    }

    #[must_use]
    pub fn about_draft(mut self, range: std::ops::Range<usize>) -> Self {
        self.about = Some(range);
        self
    }
}

/// A question with one action and a way out, as two buttons.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Confirm {
    pub title: String,
    pub text: String,
    pub confirm_label: String,
    pub danger: bool,
    /// What agreeing does.
    pub intent: Intent,
    /// Which button `Activate` (Enter) presses: the confirming one, or
    /// "Cancel". A dangerous question starts on "Cancel", so that a stray
    /// Enter or a line of typed text never deletes anything; only moving
    /// the focus (`FocusNext`) or a click on the button gets past that.
    pub confirm_focused: bool,
}

impl Confirm {
    pub fn new(title: impl Into<String>, text: impl Into<String>, confirm_label: impl Into<String>, intent: Intent) -> Self {
        Self {
            title: title.into(),
            text: text.into(),
            confirm_label: confirm_label.into(),
            danger: false,
            intent,
            confirm_focused: true,
        }
    }

    /// The action destroys something: drawn as a warning, "Cancel" has the focus.
    #[must_use]
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self.confirm_focused = false;
        self
    }

    /// Not destructive, but not to be agreed to by accident either:
    /// "Cancel" has the focus.
    #[must_use]
    pub fn cautious(mut self) -> Self {
        self.confirm_focused = false;
        self
    }
}

/// One text field of a form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub label: String,
    pub input: TextInput,
    /// Typed characters are not shown.
    pub secret: bool,
    /// One line only: a line break submits instead.
    pub multiline: bool,
}

impl Field {
    pub fn new(label: impl Into<String>) -> Self {
        Self { label: label.into(), input: TextInput::new(), secret: false, multiline: false }
    }

    /// A field that opens with a suggestion. The suggestion is selected, so
    /// typing replaces it and moving the cursor keeps it for editing.
    #[must_use]
    pub fn with_text(mut self, text: impl Into<String>) -> Self {
        self.input.set(text);
        self.input.select_all();
        self
    }

    /// A field that opens with the start of what is to be typed (a folder,
    /// say): the cursor stands at its end and typing continues it.
    #[must_use]
    pub fn starting_with(mut self, text: impl Into<String>) -> Self {
        self.input.set(text);
        self
    }

    #[must_use]
    pub fn secret(mut self) -> Self {
        self.secret = true;
        self.input = TextInput::for_secret();
        self
    }
}

/// What a form is for; decides what submitting it does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormPurpose {
    /// The first profile of a new database.
    FirstProfile,
    NewProfile,
    /// The password that reveals and opens a hidden profile.
    HiddenProfile,
    RenameProfile(ProfileId),
    /// The password to hide a profile with, typed twice.
    HideProfile(ProfileId),
    /// The password that shows a hidden profile in the list again.
    UnhideProfile(ProfileId),
    /// The password of a hidden profile about to be deleted.
    DeleteHiddenProfile(ProfileId),
    /// The path of a file to attach, typed instead of browsed to.
    AttachFile,
    /// Where to save the file of a message, typed instead of browsed to.
    SaveFile(MessageId),
    /// An optional comment for a report to the group's moderators.
    Report { message: MessageId, reason: ReportReason },
    /// The security code a group member reads out.
    VerifyMember(GroupId, MemberId),
    /// The first message of a direct chat with a group member.
    MessageMember(GroupId, MemberId),
    RenameTag(TagId),
    /// A message to send along when connecting a chat made from a link.
    FirstMessage(ChatRef),
    /// The SOCKS proxy, `host:port`; empty switches it off.
    Proxy,
    /// Network timeouts and pings, in seconds.
    Timeouts,
    /// The user's own name, full name and description.
    OwnProfile,
    /// The path of a picture file for the profile.
    ProfilePicture,
    /// Current, new and repeated database passphrase; an empty new one removes the encryption.
    ChangePassphrase,
    /// Where to write the archive of the whole chat data.
    ExportArchive,
    /// The archive to replace the whole chat data with.
    ImportArchive,
    /// The address of a server to add.
    AddServer(ServerKind),
    Alias(ContactId),
    /// The security code the contact reads out.
    VerifyCode(ContactId),
    ConnectLink,
    NewGroup,
    EditGroup(GroupId),
    NewTag,
}

/// A few text fields and a submit action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Form {
    pub title: String,
    /// A line of explanation above the fields.
    pub note: String,
    pub fields: Vec<Field>,
    pub focused: usize,
    pub submit_label: String,
    pub purpose: FormPurpose,
}

impl Form {
    pub fn new(title: impl Into<String>, purpose: FormPurpose, fields: Vec<Field>) -> Self {
        Self { title: title.into(), note: String::new(), fields, focused: 0, submit_label: "OK".into(), purpose }
    }

    #[must_use]
    pub fn note(mut self, note: impl Into<String>) -> Self {
        self.note = note.into();
        self
    }

    #[must_use]
    pub fn submit(mut self, label: impl Into<String>) -> Self {
        self.submit_label = label.into();
        self
    }

    /// The text of a field, trimmed.
    /// A secret field's text as a [`caute_domain::Secret`]; the field is emptied.
    pub fn take_secret(&mut self, index: usize) -> caute_domain::Secret {
        self.fields.get_mut(index).map(|field| field.input.take_secret()).unwrap_or_default()
    }

    pub fn value(&self, index: usize) -> String {
        self.fields.get(index).map(|field| field.input.text().trim().to_owned()).unwrap_or_default()
    }

    pub fn focused_field(&mut self) -> Option<&mut Field> {
        self.fields.get_mut(self.focused)
    }
}

/// One line of a sheet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SheetLine {
    /// A section title.
    Header(String),
    /// A label with its value.
    Fact { label: String, value: String },
    /// A paragraph; the view wraps it.
    Text(String),
    /// Something to do; `hint` is shown beside the label.
    Action { label: String, hint: String, intent: Intent, danger: bool },
    /// A setting that is on or off; activating it runs the intent.
    Toggle { label: String, on: bool, intent: Intent },
    /// A person (member, profile) with their picture, when they have one
    /// (a `data:image/...` URI). Selectable when there is an intent.
    Person { image: Option<String>, name: String, hint: String, intent: Option<Intent> },
}

impl SheetLine {
    pub fn fact(label: &str, value: impl Into<String>) -> Self {
        Self::Fact { label: label.to_owned(), value: value.into() }
    }

    pub fn action(label: impl Into<String>, intent: Intent) -> Self {
        Self::Action { label: label.into(), hint: String::new(), intent, danger: false }
    }

    pub fn hinted(label: impl Into<String>, hint: impl Into<String>, intent: Intent) -> Self {
        Self::Action { label: label.into(), hint: hint.into(), intent, danger: false }
    }

    pub fn danger(label: impl Into<String>, intent: Intent) -> Self {
        Self::Action { label: label.into(), hint: String::new(), intent, danger: true }
    }

    /// The line can be selected and activated.
    pub fn is_selectable(&self) -> bool {
        matches!(self, Self::Action { .. } | Self::Toggle { .. } | Self::Person { intent: Some(_), .. })
    }

    pub fn intent(&self) -> Option<&Intent> {
        match self {
            Self::Action { intent, .. } | Self::Toggle { intent, .. } | Self::Person { intent: Some(intent), .. } => Some(intent),
            _ => None,
        }
    }
}

/// What a sheet shows, with the data that came back from the core for it.
/// `None` in a field means "still loading".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SheetKind {
    /// Ways to meet people: invitation link, connect by link, address, new group.
    NewChat { incognito: bool, invitation: Option<PendingConnection> },
    /// The user's long-term address. The outer `None` is "loading", the inner "no address".
    Address { address: Option<Option<Address>> },
    /// A connection that is not a contact yet.
    Connection { chat: ChatRef },
    ContactInfo { contact: ContactId, details: Option<ContactDetails>, code: Option<String> },
    GroupInfo { group: GroupId, details: Option<GroupDetails>, members: Option<Vec<Member>> },
    /// Contacts that can be invited to a group, and the role they get.
    AddMember { group: GroupId, role: Role },
    Profiles,
    /// Every tag (chat list) of the profile: filter by one, add, delete.
    TagList,
    /// Where to forward the given messages.
    ForwardPicker { from: ChatRef, ids: Vec<MessageId> },
    /// The tags (chat lists) of one chat.
    Tags { chat: ChatRef },
    /// The facts of one message and, with the details, who added each of
    /// its reactions.
    MessageInfo { message: MessageId, details: Option<MessageDetails>, reactions: Vec<(String, Vec<String>)> },
    Settings { version: Option<String> },
    /// What a contact and the user allow each other, the disappearing timer
    /// and how long messages are kept here.
    ContactPreferences { contact: ContactId, preferences: Option<ContactPreferences>, lifetime: Option<ChatLifetime> },
    /// What a group allows its members; owners change it.
    GroupPreferences { group: GroupId, preferences: Option<GroupPreferences>, lifetime: Option<ChatLifetime> },
    /// Who added each reaction of a message: the emoji and the names.
    Reactors { message: MessageId, reactions: Option<Vec<(String, Vec<String>)>> },
    /// One member of a group, as the user deals with them personally.
    MemberInfo { group: GroupId, member: MemberId, details: Option<MemberDetails>, code: Option<String> },
    /// A chat made from a link, before connecting: who the link leads to,
    /// and the first message to send along (may be empty).
    LinkPreview { chat: ChatRef, preview: LinkPreview, message: String },
    /// The group link with the role people joining through it get.
    GroupLink { group: GroupId, link: Option<Option<GroupLinkDetails>> },
    Network { settings: Option<NetworkSettings> },
    NetworkStatistics { statistics: Option<NetworkStatistics> },
    Servers { operators: Option<Vec<Operator>>, servers: Option<Vec<UserServer>>, conditions: Option<UsageConditions> },
    /// The text of the conditions of use.
    Conditions { conditions: Option<UsageConditions> },
    /// `preview`: what notifications show, a setting of this device.
    Privacy { settings: Option<PrivacySettings>, preview: Option<caute_application::notifications::NotificationPreview> },
    OwnProfile { profile: Option<OwnProfile>, has_address: Option<bool> },
    /// The database, its files and the life of the chat. `lifetime` is the
    /// profile's message lifetime in seconds (inner `None`: kept for ever).
    Database { usage: Option<StorageUsage>, lifetime: Option<Option<u64>> },
    /// The developer console: the sheet's input field takes a raw command,
    /// `output` is what the core said, oldest first.
    Console { output: Vec<String>, recording: bool },
    /// Spell checking: `overview` is `None` until it was found out.
    Spelling { on: bool, overview: Option<caute_application::spelling::Overview> },
    /// The scripts folder: what it is for and what is wrong in it.
    Scripts { listing: caute_application::ports::ScriptListing },
    /// The reports of a group, oldest first: for a moderator what members
    /// reported, for another member their own reports. An archived report
    /// has its `deletion` set.
    Reports { group: GroupId, reports: Option<Vec<caute_domain::Message>> },
}

/// A scrolling list of facts and actions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sheet {
    pub kind: SheetKind,
    pub title: String,
    /// Ready to draw; rebuilt by the presenter whenever the data changes.
    pub lines: Vec<SheetLine>,
    /// Index into `lines` of the selected line, when any can be selected.
    pub selected: usize,
    /// A search field narrowing the lines (pickers).
    pub filter: Option<TextInput>,
}

impl Sheet {
    pub fn new(kind: SheetKind) -> Self {
        Self { kind, title: String::new(), lines: Vec::new(), selected: 0, filter: None }
    }

    /// What the sheet's text field is for: a search in most sheets, a
    /// command in the console.
    pub fn input_label(&self) -> &'static str {
        match self.kind {
            SheetKind::Console { .. } => "Command",
            _ => "Search",
        }
    }

    #[must_use]
    pub fn with_filter(mut self) -> Self {
        self.filter = Some(TextInput::new());
        self
    }

    /// Puts new lines in, keeping the selection on a line that can be selected.
    ///
    /// The selection follows the line the user chose when lines move (a list
    /// is sorted anew), so that Enter means what was highlighted. On the
    /// first line of a sheet without a search field nobody chose yet: details
    /// that arrive above it must not make the sheet open further down.
    pub fn set_lines(&mut self, title: String, lines: Vec<SheetLine>) {
        let first = self.lines.iter().position(SheetLine::is_selectable);
        if self.filter.is_some() || first != Some(self.selected) {
            if let Some(chosen) = self.lines.get(self.selected).and_then(SheetLine::intent) {
                // Two lines may do the same (a profile in its two lists): the nearest.
                let moved = (0..lines.len()).filter(|i| lines[*i].intent() == Some(chosen)).min_by_key(|i| i.abs_diff(self.selected));
                self.selected = moved.unwrap_or(self.selected);
            }
        }
        self.title = title;
        self.lines = lines;
        if !self.lines.get(self.selected).is_some_and(SheetLine::is_selectable) {
            let after = (self.selected..self.lines.len()).find(|i| self.lines[*i].is_selectable());
            let before = (0..self.selected.min(self.lines.len())).rev().find(|i| self.lines[*i].is_selectable());
            self.selected = after.or(before).unwrap_or(0);
        }
    }

    /// Moves the selection to the next line that can be selected, `by` lines away at most.
    pub fn step(&mut self, down: bool, by: usize) {
        for _ in 0..by {
            let next = if down {
                (self.selected + 1..self.lines.len()).find(|i| self.lines[*i].is_selectable())
            } else {
                (0..self.selected).rev().find(|i| self.lines[*i].is_selectable())
            };
            match next {
                Some(index) => self.selected = index,
                None => break,
            }
        }
    }

    pub fn selected_intent(&self) -> Option<Intent> {
        self.lines.get(self.selected).and_then(SheetLine::intent).cloned()
    }
}

/// One layer above the main screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Modal {
    Menu(Menu),
    Confirm(Confirm),
    Form(Form),
    Sheet(Sheet),
    /// The file browser, to attach a file or to choose where one is saved.
    Files(FileBrowser),
    /// The list of keys; its content belongs to the front end.
    Help,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_selection_skips_lines_that_do_nothing() {
        let mut sheet = Sheet::new(SheetKind::Profiles);
        sheet.set_lines(
            "t".into(),
            vec![
                SheetLine::Header("h".into()),
                SheetLine::action("a", Intent::ShowHelp),
                SheetLine::fact("f", "v"),
                SheetLine::action("b", Intent::Quit),
            ],
        );
        assert_eq!(sheet.selected, 1);
        sheet.step(true, 1);
        assert_eq!(sheet.selected_intent(), Some(Intent::Quit));
        sheet.step(true, 5);
        assert_eq!(sheet.selected, 3);
        sheet.step(false, 10);
        assert_eq!(sheet.selected, 1);
        // Lines went away: the selection falls back to one that exists.
        sheet.selected = 3;
        sheet.set_lines("t".into(), vec![SheetLine::action("a", Intent::ShowHelp), SheetLine::fact("f", "v")]);
        assert_eq!(sheet.selected, 0);
    }
}
