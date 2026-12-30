//! The lines of every sheet, rebuilt from the latest data whenever something
//! changed, so a sheet never shows stale facts.

use caute_application::state::AppState;
use caute_domain::{Chat, ChatKind, ChatRef, ConnectionStage, Delivery, Member, MemberStatus, Message, Role, Sender, Timestamp};

use super::{Presenter, Reply};
use crate::chat_list::title;
use crate::format::{date_time, ClockInfo};
use crate::intent::{AppearanceIntent, Intent};
use crate::modal::{Modal, Sheet, SheetKind, SheetLine};
use caute_application::usecases::chats::Removal;

pub(crate) fn role_name(role: Role) -> &'static str {
    match role {
        Role::Relay => "relay",
        Role::Observer => "observer",
        Role::Author => "author",
        Role::Member => "member",
        Role::Moderator => "moderator",
        Role::Admin => "admin",
        Role::Owner => "owner",
    }
}

fn status_name(status: MemberStatus) -> &'static str {
    match status {
        MemberStatus::Invited => "invited",
        MemberStatus::PendingApproval => "pending approval",
        MemberStatus::Connecting => "connecting",
        MemberStatus::Active => "",
        MemberStatus::Left => "left",
        MemberStatus::Removed => "removed",
        MemberStatus::GroupDeleted => "group deleted",
        MemberStatus::Unknown => "unknown",
    }
}

fn member_hint(member: &Member) -> String {
    let mut parts = vec![role_name(member.role)];
    parts.push(status_name(member.status));
    if member.blocked_for_all {
        parts.push("blocked for all");
    }
    if member.blocked_by_me {
        parts.push("blocked by you");
    }
    parts.retain(|part| !part.is_empty());
    parts.join(" · ")
}

const LOADING: &str = "Loading…";

fn matches(filter: &Option<crate::text::TextInput>, name: &str) -> bool {
    filter.as_ref().is_none_or(|f| name.to_lowercase().contains(&f.text().trim().to_lowercase()))
}

/// A fact as it came from the core, with a moment in time shown in the user's time zone.
fn readable(value: &str, clock: &ClockInfo) -> String {
    date_time(&Timestamp(value.to_owned()), clock).unwrap_or_else(|| value.to_owned())
}

fn tag_label(tag: &caute_domain::Tag) -> String {
    match &tag.emoji {
        Some(emoji) => format!("{emoji} {}", tag.text),
        None => tag.text.clone(),
    }
}

/// What the message itself tells, before the core's details arrive.
fn message_facts(message: &Message, chat: Option<&Chat>, lines: &mut Vec<SheetLine>) {
    let from = match &message.sender {
        Sender::Me => "you".to_owned(),
        Sender::Contact => chat.map(title).unwrap_or_default(),
        Sender::Member { name, role, .. } => format!("{name} ({})", role_name(*role)),
    };
    lines.push(SheetLine::fact("From", from));
    let status = match &message.delivery {
        Delivery::Pending => "sending…".to_owned(),
        Delivery::Sent => "sent to the server".to_owned(),
        Delivery::Delivered => "delivered".to_owned(),
        Delivery::Failed(reason) => format!("failed: {reason}"),
        Delivery::Unread => "received, unread".to_owned(),
        Delivery::Read => "received".to_owned(),
    };
    lines.push(SheetLine::fact("Status", status));
    let mut marks = Vec::new();
    if message.edited {
        marks.push("edited");
    }
    if message.forwarded {
        marks.push("forwarded");
    }
    if message.mentions_me {
        marks.push("mentions you");
    }
    if message.deletion.is_some() {
        marks.push("marked deleted");
    }
    if !marks.is_empty() {
        lines.push(SheetLine::fact("Marks", marks.join(", ")));
    }
    if !message.reactions.is_empty() {
        let reactions: Vec<String> = message.reactions.iter().map(|r| format!("{} {}", r.reaction.0, r.count)).collect();
        lines.push(SheetLine::fact("Reactions", reactions.join("  ")));
    }
}

fn lines(sheet: &Sheet, state: &AppState, clock: &ClockInfo) -> (String, Vec<SheetLine>) {
    if let Some(done) = super::detail_sheets::lines(sheet, state, clock).or_else(|| super::reports::lines(sheet, state, clock)) {
        return done;
    }
    let mut lines = Vec::new();
    let title = match &sheet.kind {
        SheetKind::NewChat { incognito, invitation } => {
            lines.push(SheetLine::Toggle {
                label: "Incognito: share a random profile name".to_owned(),
                on: *incognito,
                intent: Intent::ToggleIncognito,
            });
            lines.push(SheetLine::Header("Invite someone".to_owned()));
            lines.push(SheetLine::action("Create one-time invitation link", Intent::CreateInvitation));
            if let Some(link) = invitation.as_ref().and_then(|pending| pending.link.clone()) {
                lines.push(SheetLine::fact("Link", link.clone()));
                lines.push(SheetLine::action("Copy the link", Intent::CopyText(link)));
                lines.push(SheetLine::Text(
                    "Send the link to your contact through any channel. It can be used once.".to_owned(),
                ));
            }
            lines.push(SheetLine::Header("Connect".to_owned()));
            lines.push(SheetLine::action("Connect via a link you received…", Intent::ShowConnectForm));
            lines.push(SheetLine::action("Your SimpleX address", Intent::ShowAddress));
            lines.push(SheetLine::Header("Groups".to_owned()));
            let hint = if *incognito { "incognito" } else { "" };
            lines.push(SheetLine::hinted("Create a group…", hint, Intent::ShowNewGroup));
            "New chat".to_owned()
        }
        SheetKind::Address { address } => {
            match address {
                None => lines.push(SheetLine::Text(LOADING.to_owned())),
                Some(None) => {
                    lines.push(SheetLine::Text(
                        "You have no address. An address is a link that many people can use to send you a contact request."
                            .to_owned(),
                    ));
                    lines.push(SheetLine::action("Create address", Intent::CreateAddress));
                }
                Some(Some(address)) => {
                    lines.push(SheetLine::fact("Address", address.link.clone()));
                    lines.push(SheetLine::action("Copy the address", Intent::CopyText(address.link.clone())));
                    lines.push(SheetLine::Toggle {
                        label: "Accept contact requests automatically".to_owned(),
                        on: address.auto_accept,
                        intent: Intent::SetAutoAccept(!address.auto_accept),
                    });
                    lines.push(SheetLine::danger("Delete address…", Intent::ConfirmDeleteAddress));
                }
            }
            "Your SimpleX address".to_owned()
        }
        SheetKind::Connection { chat } => {
            if let Some(ChatKind::Connection(pending)) = state.chat(*chat).map(|c| &c.kind) {
                let stage = match pending.stage {
                    ConnectionStage::LinkCreated => "the link was not used yet",
                    ConnectionStage::Connecting => "connecting…",
                    ConnectionStage::Ready => "connected",
                    ConnectionStage::Failed => "failed",
                };
                lines.push(SheetLine::fact("State", stage));
                if pending.incognito {
                    lines.push(SheetLine::fact("Profile", "incognito"));
                }
                if let Some(link) = &pending.link {
                    lines.push(SheetLine::fact("Link", link.clone()));
                    lines.push(SheetLine::action("Copy the link", Intent::CopyText(link.clone())));
                }
                lines.push(SheetLine::danger(
                    "Delete this connection…",
                    Intent::ConfirmRemoveChat(*chat, Removal::Delete),
                ));
            } else {
                lines.push(SheetLine::Text("The connection is complete.".to_owned()));
            }
            "Pending connection".to_owned()
        }
        SheetKind::ContactInfo { contact, details, code } => {
            let chat = ChatRef::Direct(*contact);
            match details {
                None => lines.push(SheetLine::Text(LOADING.to_owned())),
                Some(details) => {
                    lines.push(SheetLine::fact("Name", details.display_name.clone()));
                    if !details.full_name.is_empty() {
                        lines.push(SheetLine::fact("Full name", details.full_name.clone()));
                    }
                    let alias = if details.alias.is_empty() { "none" } else { &details.alias };
                    lines.push(SheetLine::hinted("Alias (only you see it)…", alias, Intent::ShowAliasForm(*contact)));
                    lines.push(SheetLine::Header("Security code".to_owned()));
                    lines.push(SheetLine::fact("Verified", if details.verified { "yes" } else { "no" }));
                    match code.as_deref().filter(|code| !code.is_empty()) {
                        Some(code) => {
                            lines.push(SheetLine::Text(code.to_owned()));
                            lines.push(SheetLine::Text(
                                "Compare this code with the one your contact sees, over another channel. \
                                 If they are the same, the connection is not intercepted."
                                    .to_owned(),
                            ));
                            lines.push(SheetLine::action("Copy the code", Intent::CopyText(code.to_owned())));
                            lines.push(SheetLine::action(
                                "Mark verified: type or paste the code your contact sees…",
                                Intent::ShowVerifyForm(*contact),
                            ));
                        }
                        None => lines.push(SheetLine::Text("There is no security code before the contact is connected.".to_owned())),
                    }
                    if details.verified {
                        lines.push(SheetLine::action("Clear verification", Intent::VerifyContact(*contact, None)));
                    }
                    lines.push(SheetLine::Header("Connection".to_owned()));
                    for (label, value) in &details.facts {
                        lines.push(SheetLine::fact(label, readable(value, clock)));
                        // An address is worth taking along; nothing else here is.
                        if value.starts_with("https://") || value.starts_with("simplex:/") {
                            lines.push(SheetLine::action(format!("Copy: {}", label.to_lowercase()), Intent::CopyText(value.clone())));
                        }
                    }
                }
            }
            lines.push(SheetLine::Header("Chat".to_owned()));
            lines.push(SheetLine::action("Preferences, disappearing messages, message lifetime…", Intent::ShowChatPreferences(Some(chat))));
            lines.push(SheetLine::action("Favourite, notifications, tags…", Intent::ShowChatMenu(Some(chat))));
            lines.push(SheetLine::danger("Clear chat…", Intent::ConfirmRemoveChat(chat, Removal::Clear)));
            lines.push(SheetLine::danger("Delete contact…", Intent::ConfirmRemoveChat(chat, Removal::DeleteAndNotify)));
            state.chat(chat).map_or_else(|| "Contact".to_owned(), title)
        }
        SheetKind::GroupInfo { group, details, members } => {
            let chat = ChatRef::Group(*group);
            let row = state.chat(chat);
            let (my_role, is_member, is_invited) = match row.map(|c| &c.kind) {
                Some(ChatKind::Group { my_role, member, invited, .. }) => (*my_role, *member, *invited),
                _ => (Role::Observer, false, false),
            };
            let manages = is_member && my_role.can_manage_members();
            match details {
                None => lines.push(SheetLine::Text(LOADING.to_owned())),
                Some(details) => {
                    lines.push(SheetLine::fact("Name", details.display_name.clone()));
                    if !details.full_name.is_empty() {
                        lines.push(SheetLine::fact("Full name", details.full_name.clone()));
                    }
                    if !details.description.is_empty() {
                        lines.push(SheetLine::fact("Description", details.description.clone()));
                    }
                    if !details.welcome.is_empty() {
                        lines.push(SheetLine::fact("Welcome message", details.welcome.clone()));
                    }
                    lines.push(SheetLine::fact("Your role", if is_member { role_name(my_role) } else if is_invited { "invited" } else { "not a member" }));
                    if is_member && my_role.can_edit_group() {
                        lines.push(SheetLine::action("Edit group profile…", Intent::ShowEditGroup(*group)));
                    }
                    lines.extend(super::reports::reports_entry(state, *group));
                    lines.push(SheetLine::Header("Group link".to_owned()));
                    match &details.link {
                        Some(link) => {
                            lines.push(SheetLine::fact("Link", link.clone()));
                            lines.push(SheetLine::action("Copy the group link", Intent::CopyText(link.clone())));
                            if manages {
                                lines.push(SheetLine::action("Role of people who join through it…", Intent::ShowGroupLink(*group)));
                                lines.push(SheetLine::danger("Delete the group link…", Intent::ConfirmDeleteGroupLink(*group)));
                            }
                        }
                        None if manages => {
                            lines.push(SheetLine::action("Create a group link…", Intent::CreateGroupLink(*group)));
                        }
                        None => lines.push(SheetLine::Text("This group has no link.".to_owned())),
                    }
                }
            }
            match members {
                None => {}
                Some(members) => {
                    let current: Vec<&Member> = members.iter().filter(|m| m.status.is_current()).collect();
                    lines.push(SheetLine::Header(format!("Members ({})", current.len() + usize::from(is_member))));
                    if manages {
                        lines.push(SheetLine::action("Add a member…", Intent::ShowAddMember(*group)));
                    }
                    if is_member {
                        lines.push(SheetLine::fact("you", role_name(my_role)));
                    }
                    for member in current {
                        lines.push(SheetLine::Person {
                            image: member.image.clone(),
                            name: member.display_name.clone(),
                            hint: member_hint(member),
                            intent: Some(Intent::ShowMemberMenu(*group, member.id)),
                        });
                    }
                    let past: Vec<&Member> = members.iter().filter(|m| !m.status.is_current()).collect();
                    if !past.is_empty() {
                        lines.push(SheetLine::Header("Past members".to_owned()));
                        for member in past {
                            lines.push(SheetLine::Person {
                                image: member.image.clone(),
                                name: member.display_name.clone(),
                                hint: member_hint(member),
                                intent: None,
                            });
                        }
                    }
                }
            }
            lines.push(SheetLine::Header("Chat".to_owned()));
            if is_invited && !is_member {
                lines.push(SheetLine::action("Join group", Intent::JoinGroup(*group)));
            }
            lines.push(SheetLine::action("Preferences, disappearing messages, message lifetime…", Intent::ShowChatPreferences(Some(chat))));
            lines.push(SheetLine::action("Favourite, notifications, tags…", Intent::ShowChatMenu(Some(chat))));
            lines.push(SheetLine::danger("Clear chat…", Intent::ConfirmRemoveChat(chat, Removal::Clear)));
            if is_member {
                lines.push(SheetLine::danger("Leave group…", Intent::ConfirmLeaveGroup(*group)));
                if my_role == Role::Owner {
                    lines.push(SheetLine::danger(
                        "Delete group for all members…",
                        Intent::ConfirmRemoveChat(chat, Removal::DeleteAndNotify),
                    ));
                }
            } else if is_invited {
                lines.push(SheetLine::danger("Delete invitation…", Intent::ConfirmRemoveChat(chat, Removal::Delete)));
            } else {
                lines.push(SheetLine::danger("Delete group…", Intent::ConfirmRemoveChat(chat, Removal::Delete)));
            }
            row.map_or_else(|| "Group".to_owned(), title)
        }
        SheetKind::AddMember { group, role } => {
            // While a name is being typed the list is only the matches, so
            // that Enter invites the first of them.
            if sheet.filter.as_ref().is_none_or(|filter| filter.text().trim().is_empty()) {
                lines.push(SheetLine::hinted("Role of the new member…", role_name(*role), Intent::ShowInviteRoleMenu(*group)));
                lines.push(SheetLine::Header("Invite a contact".to_owned()));
            }
            let contacts: Vec<&Chat> = state
                .chats
                .iter()
                .filter(|c| matches!(c.kind, ChatKind::Direct { ready: true }) && matches(&sheet.filter, &c.title))
                .collect();
            for contact in &contacts {
                if let ChatRef::Direct(id) = contact.chat {
                    lines.push(SheetLine::hinted(
                        contact.title.clone(),
                        format!("invite as {}", role_name(*role)),
                        Intent::AddMember(*group, id, *role),
                    ));
                }
            }
            if contacts.is_empty() {
                lines.push(SheetLine::Text("No contacts match.".to_owned()));
            }
            "Add a member".to_owned()
        }
        SheetKind::Profiles => {
            for profile in state.profiles.iter().filter(|p| !p.hidden || p.active) {
                let mut hint = Vec::new();
                if profile.active {
                    hint.push("active");
                }
                if profile.hidden {
                    hint.push("hidden");
                }
                if !profile.notifications {
                    hint.push("muted");
                }
                // The active profile has nothing to switch to: its line opens what can be done with it.
                let intent = if profile.active { Intent::ShowProfileMenu(profile.id) } else { Intent::SwitchProfile(profile.id) };
                lines.push(SheetLine::Person { image: profile.image.clone(), name: profile.title(), hint: hint.join(" · "), intent: Some(intent) });
            }
            lines.push(SheetLine::Header("Rename, mute, hide, delete".to_owned()));
            for profile in state.profiles.iter().filter(|p| !p.hidden || p.active) {
                lines.push(SheetLine::action(format!("{}…", profile.display_name), Intent::ShowProfileMenu(profile.id)));
            }
            lines.push(SheetLine::Header("More".to_owned()));
            lines.push(SheetLine::action("Create a profile…", Intent::ShowNewProfile));
            lines.push(SheetLine::action("Open a hidden profile…", Intent::ShowHiddenProfile));
            "Your profiles".to_owned()
        }
        SheetKind::ForwardPicker { ids, .. } => {
            let targets: Vec<&Chat> =
                state.chats.iter().filter(|c| c.can_send() && matches(&sheet.filter, &title(c))).collect();
            for chat in &targets {
                let hint = match chat.kind {
                    ChatKind::Group { .. } => "group",
                    ChatKind::Notes => "notes",
                    _ => "",
                };
                lines.push(SheetLine::hinted(title(chat), hint, Intent::ForwardTo(chat.chat)));
            }
            if targets.is_empty() {
                lines.push(SheetLine::Text("No chats match.".to_owned()));
            }
            match ids.len() {
                1 => "Forward message to…".to_owned(),
                count => format!("Forward {count} messages to…"),
            }
        }
        SheetKind::Tags { chat } => {
            let current = state.chat(*chat).map(|c| c.tags.clone()).unwrap_or_default();
            for tag in &state.tags {
                lines.push(SheetLine::Toggle {
                    label: tag_label(tag),
                    on: current.contains(&tag.id),
                    intent: Intent::ToggleChatTag(*chat, tag.id),
                });
            }
            lines.push(SheetLine::action("New tag…", Intent::ShowNewTag));
            if !state.tags.is_empty() {
                lines.push(SheetLine::Header("Delete a tag (for all chats)".to_owned()));
                for tag in &state.tags {
                    lines.push(SheetLine::danger(format!("Delete \"{}\"…", tag.text), Intent::ConfirmDeleteTag(tag.id)));
                }
            }
            format!("Tags of {}", state.chat(*chat).map(title).unwrap_or_default())
        }
        SheetKind::TagList => {
            if state.tags.is_empty() {
                lines.push(SheetLine::Text(
                    "Tags are your own lists of chats: work, family, anything. A chat can have several.".to_owned(),
                ));
            }
            for tag in &state.tags {
                let count = state.chats.iter().filter(|chat| chat.tags.contains(&tag.id)).count();
                let hint = match count {
                    1 => "1 chat · show only these".to_owned(),
                    count => format!("{count} chats · show only these"),
                };
                lines.push(SheetLine::hinted(tag_label(tag), hint, Intent::SetTagFilter(Some(tag.id))));
            }
            lines.push(SheetLine::action("New tag…", Intent::ShowNewTag));
            if !state.tags.is_empty() {
                lines.push(SheetLine::action("Show all chats", Intent::ClearFilters));
                lines.push(SheetLine::Text("To put a chat on a list, open the chat's menu and choose Tags.".to_owned()));
                lines.push(SheetLine::Header("Rename and order".to_owned()));
                let last = state.tags.len() - 1;
                for (index, tag) in state.tags.iter().enumerate() {
                    lines.push(SheetLine::action(format!("Rename \"{}\"…", tag.text), Intent::ShowRenameTag(tag.id)));
                    if index > 0 {
                        lines.push(SheetLine::action(format!("    move \"{}\" up", tag.text), Intent::MoveTag(tag.id, true)));
                    }
                    if index < last {
                        lines.push(SheetLine::action(format!("    move \"{}\" down", tag.text), Intent::MoveTag(tag.id, false)));
                    }
                }
                lines.push(SheetLine::Header("Delete a tag".to_owned()));
                for tag in &state.tags {
                    lines.push(SheetLine::danger(format!("Delete \"{}\"…", tag.text), Intent::ConfirmDeleteTag(tag.id)));
                }
            }
            "Tags (chat lists)".to_owned()
        }
        SheetKind::MessageInfo { message, details, reactions } => {
            let open = state.open.as_ref();
            if let Some(found) = open.and_then(|open| open.messages.iter().find(|m| m.id == *message)) {
                message_facts(found, open.and_then(|open| state.chat(open.chat)), &mut lines);
            }
            match details {
                None => lines.push(SheetLine::Text(LOADING.to_owned())),
                Some(details) => {
                    for (label, value) in &details.facts {
                        lines.push(SheetLine::fact(label, readable(value, clock)));
                    }
                    if details.versions.len() > 1 {
                        lines.push(SheetLine::Header(format!("History ({} versions, newest first)", details.versions.len())));
                        for (at, text) in &details.versions {
                            lines.push(SheetLine::fact(&readable(&at.0, clock), text.clone()));
                        }
                    }
                    if !details.deliveries.is_empty() {
                        let reached = details.deliveries.iter().filter(|(_, status)| status == "delivered").count();
                        lines.push(SheetLine::Header(format!("Delivery ({reached} of {} delivered)", details.deliveries.len())));
                        for (name, status) in &details.deliveries {
                            lines.push(SheetLine::fact(name, status.clone()));
                        }
                    }
                    if reactions.iter().any(|(_, names)| !names.is_empty()) {
                        lines.push(SheetLine::Header("Reactions".to_owned()));
                        for (emoji, names) in reactions.iter().filter(|(_, names)| !names.is_empty()) {
                            lines.push(SheetLine::fact(emoji, names.join(", ")));
                        }
                    }
                }
            }
            "Message info".to_owned()
        }
        SheetKind::Settings { version } => {
            lines.push(SheetLine::Header("About".to_owned()));
            lines.push(SheetLine::fact("Client", concat!("Caute ", env!("CARGO_PKG_VERSION"))));
            lines.push(SheetLine::fact("Chat core", version.clone().unwrap_or_else(|| LOADING.to_owned())));
            use crate::intent::{SettingsIntent, SettingsPage};
            let page = |label: &str, hint: &str, page: SettingsPage| SheetLine::hinted(label, hint, Intent::Settings(SettingsIntent::Show(page)));
            lines.push(SheetLine::Header("You".to_owned()));
            lines.push(page("Your profile…", "name, picture, address in profile", SettingsPage::OwnProfile));
            lines.push(SheetLine::action("Your profiles…", Intent::ShowProfiles));
            lines.push(SheetLine::action("Your SimpleX address…", Intent::ShowAddress));
            lines.push(SheetLine::Header("Settings".to_owned()));
            lines.push(page("Network…", "proxy, private routing, timeouts", SettingsPage::Network));
            lines.push(page("Servers and operators…", "message and file servers, conditions", SettingsPage::Servers));
            lines.push(page("Privacy…", "receipts, pictures, encrypted files", SettingsPage::Privacy));
            lines.push(page("Database…", "passphrase, export, import, files, stop chat", SettingsPage::Database));
            lines.push(SheetLine::Header("Help".to_owned()));
            lines.push(SheetLine::action("Keys", Intent::ShowHelp));
            lines.push(page("Developer console…", "raw commands to the chat core", SettingsPage::Console));
            lines.push(SheetLine::Header("Not in this program yet".to_owned()));
            lines.push(SheetLine::Text("App lock, themes and wallpapers, calls, linked mobile, device migration.".to_owned()));
            "Settings".to_owned()
        }
        // The newer kinds were written by `detail_sheets::lines` above.
        _ => String::new(),
    };
    (title, lines)
}

/// What the settings say about the front end: its name, and - with a
/// tray - what closing the window does.
fn front_end_lines(lines: &mut Vec<SheetLine>, client: &str, close: Option<crate::presenter::CloseBehavior>, appearance: Option<crate::appearance::Appearance>, spelling: Option<bool>) {
    use crate::intent::SettingsIntent;
    if !client.is_empty() {
        for line in lines.iter_mut() {
            if let SheetLine::Fact { label, value } = line {
                if label == "Client" {
                    *value = client.to_owned();
                }
            }
        }
    }
    if let Some(choice) = close {
        let at = lines.iter().position(|line| matches!(line, SheetLine::Header(text) if text == "Help")).unwrap_or(lines.len());
        let hint = choice.label();
        let row = SheetLine::hinted("When the window is closed…", hint, Intent::Settings(SettingsIntent::ShowCloseMenu));
        lines.insert(at, row);
    }
    if let Some(appearance) = appearance {
        let at = lines.iter().position(|line| matches!(line, SheetLine::Header(text) if text == "Help")).unwrap_or(lines.len());
        let rows = [
            SheetLine::Header("Appearance".to_owned()),
            SheetLine::hinted("Interface style…", appearance.style.word(), Intent::Appearance(AppearanceIntent::ShowStyleMenu)),
            SheetLine::hinted("Keys…", appearance.keys.word(), Intent::Appearance(AppearanceIntent::ShowKeyModeMenu)),
            SheetLine::hinted("Colours", if appearance.dark { "dark" } else { "light" }, Intent::Appearance(AppearanceIntent::ToggleTheme)),
        ];
        lines.splice(at..at, rows);
    }
    if let Some(on) = spelling {
        let writes = Intent::Settings(SettingsIntent::Show(crate::intent::SettingsPage::Privacy));
        let at = lines.iter().position(|line| line.intent() == Some(&writes)).unwrap_or(lines.len());
        let row = SheetLine::hinted("Spelling…", if on { "on" } else { "off" }, Intent::Spelling(crate::intent::SpellingIntent::ShowPage));
        lines.insert(at, row);
    }
}

impl Presenter {
    /// Rebuilds the lines of every open sheet from the current data.
    pub(crate) fn refresh_sheets(&mut self) {
        let spelling = self.spelling_setting();
        let (state, clock) = (&self.state, &self.clock);
        for modal in &mut self.modals {
            if let Modal::Sheet(sheet) = modal {
                let (title, mut lines) = lines(sheet, state, clock);
                if matches!(sheet.kind, SheetKind::Settings { .. }) {
                    front_end_lines(&mut lines, &self.client, self.close_behavior, self.appearance, spelling);
                }
                sheet.set_lines(title, lines);
            }
        }
    }

    /// Puts data that came back from the core into the sheet waiting for it.
    pub(crate) fn sheet_reply(&mut self, reply: Reply) {
        for modal in &mut self.modals {
            let Modal::Sheet(sheet) = modal else {
                continue;
            };
            match (&mut sheet.kind, &reply) {
                (SheetKind::NewChat { invitation, .. }, Reply::Invitation(pending)) => {
                    *invitation = Some(pending.clone());
                }
                (SheetKind::Address { address }, Reply::Address(found)) => *address = Some(found.clone()),
                (SheetKind::ContactInfo { contact, details, code }, Reply::Contact { contact: of, details: d, code: c })
                    if contact == of =>
                {
                    *details = Some(d.clone());
                    *code = Some(c.clone());
                }
                (SheetKind::GroupInfo { group, details, members }, Reply::Group { group: of, details: d, members: m })
                    if group == of =>
                {
                    *details = Some(d.clone());
                    *members = Some(m.clone());
                }
                (SheetKind::GroupInfo { group, members, .. }, Reply::Members { group: of, members: m }) if group == of => {
                    *members = Some(m.clone());
                }
                (SheetKind::MessageInfo { message, details, reactions }, Reply::MessageInfo { message: of, details: d, reactions: r })
                    if message == of =>
                {
                    *details = Some(d.clone());
                    reactions.clone_from(r);
                }
                (SheetKind::Settings { version }, Reply::Version(found)) => *version = Some(found.clone()),
                _ => {}
            }
        }
    }
}
