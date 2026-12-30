//! Chats of the chat list.

use caute_domain::{
    Chat, ChatKind, ChatRef, ChatStats, ConnectionId, ConnectionStage, ContactId, GroupId, NotificationMode,
    PendingConnection, Tag, TagId, Timestamp,
};
use caute_wire::commands;
use caute_wire::model as wire;

use super::{group, message};

/// The title of the notes folder, which has no name of its own.
pub const NOTES_TITLE: &str = "Private notes";

/// The request a contact stands for, while it waits for the user's answer.
///
/// Newer cores make a contact for a request to the user's address straight
/// away. Until the user answers, this program shows it as the request it is.
pub fn pending_request(contact: &wire::Contact) -> Option<i64> {
    let unanswered = match &contact.active_conn {
        None => true,
        Some(connection) => matches!(connection.conn_status, wire::ConnStatus::New | wire::ConnStatus::Prepared),
    };
    contact.contact_request_id.filter(|_| unanswered && is_active_contact(contact))
}

fn is_active_contact(contact: &wire::Contact) -> bool {
    contact.contact_status.is_empty() || contact.contact_status == "active"
}

/// A contact known only by the address in its profile, never connected to:
/// the preset "Ask SimpleX Team", or a contact whose address a member
/// profile carried (`isContactCard` of the official app). It is connected
/// with [`commands::connect_contact_via_address`].
pub fn is_contact_card(contact: &wire::Contact) -> bool {
    let unconnected =
        contact.active_conn.as_ref().is_none_or(|conn| matches!(conn.conn_status, wire::ConnStatus::Prepared));
    unconnected
        && contact.profile.contact_link.as_deref().is_some_and(|link| !link.is_empty())
        && is_active_contact(contact)
        && contact.prepared_contact.is_none()
        && contact.contact_request_id.is_none()
}

/// The connection is established far enough to send messages. A deleted
/// conversation (`chat_deleted`) changes nothing about it: the contact is
/// still there, and the next message opens the conversation again.
pub fn is_ready(contact: &wire::Contact) -> bool {
    let connected = contact
        .active_conn
        .as_ref()
        .is_some_and(|connection| matches!(connection.conn_status, wire::ConnStatus::Ready | wire::ConnStatus::SndReady));
    connected && is_active_contact(contact)
}

/// Which chat of the domain a chat of the core is.
pub fn chat_ref(info: &wire::ChatInfo) -> Option<ChatRef> {
    Some(match info {
        wire::ChatInfo::Direct { contact } => contact_ref(contact),
        wire::ChatInfo::Group { group_info, .. } => ChatRef::Group(GroupId(group_info.group_id)),
        wire::ChatInfo::Local { note_folder } => ChatRef::Notes(note_folder.note_folder_id),
        wire::ChatInfo::ContactRequest { contact_request } => ChatRef::Request(contact_request.contact_request_id),
        wire::ChatInfo::ContactConnection { contact_connection } => {
            ChatRef::Connection(ConnectionId(contact_connection.pcc_conn_id))
        }
        wire::ChatInfo::Unknown(_) => return None,
    })
}

pub fn contact_ref(contact: &wire::Contact) -> ChatRef {
    match pending_request(contact) {
        Some(request) => ChatRef::Request(request),
        None => ChatRef::Direct(ContactId(contact.contact_id)),
    }
}

/// The chat as commands address it. Requests are answered, not addressed.
pub fn command_ref(chat: ChatRef) -> Option<commands::ChatRef> {
    match chat {
        ChatRef::Direct(contact) => Some(commands::ChatRef::direct(contact.0)),
        ChatRef::Group(group) => Some(commands::ChatRef::group(group.0)),
        ChatRef::Notes(folder) => Some(commands::ChatRef::local(folder)),
        ChatRef::Connection(connection) => Some(commands::ChatRef::connection(connection.0)),
        ChatRef::Request(_) => None,
    }
}

pub fn contact_name(contact: &wire::Contact) -> String {
    let profile = &contact.profile;
    [&profile.local_alias, &profile.display_name, &contact.local_display_name]
        .into_iter()
        .map(|name| caute_domain::sanitize::display_name(name))
        .find(|name| !name.is_empty())
        .unwrap_or_default()
}

/// The name of the other side of a direct chat; empty for other chats.
pub fn peer_name(info: &wire::ChatInfo) -> String {
    match info {
        wire::ChatInfo::Direct { contact } => contact_name(contact),
        _ => String::new(),
    }
}

/// When the chat last changed, as the core's chat list orders it.
pub fn chat_time(info: &wire::ChatInfo) -> Option<&str> {
    match info {
        wire::ChatInfo::Direct { contact } => contact.chat_ts.as_deref().or(Some(contact.updated_at.as_str())),
        wire::ChatInfo::Group { group_info, .. } => group_info.chat_ts.as_deref().or(Some(group_info.updated_at.as_str())),
        wire::ChatInfo::Local { note_folder } => Some(note_folder.chat_ts.as_str()),
        _ => None,
    }
}

pub fn notification_mode(enable_ntfs: &str) -> NotificationMode {
    match enable_ntfs {
        "none" => NotificationMode::Muted,
        "mentions" => NotificationMode::MentionsOnly,
        _ => NotificationMode::All,
    }
}

pub fn notification_word(mode: NotificationMode) -> &'static str {
    match mode {
        NotificationMode::All => "all",
        NotificationMode::MentionsOnly => "mentions",
        NotificationMode::Muted => "none",
    }
}

pub fn tag(tag: &wire::ChatTag) -> Tag {
    Tag { id: TagId(tag.chat_tag_id), emoji: tag.chat_tag_emoji.clone(), text: tag.chat_tag_text.clone() }
}

pub fn pending_connection(connection: &wire::PendingContactConnection) -> PendingConnection {
    use wire::ConnStatus as S;
    // Who made the link, as the official app derives it from the status.
    let initiated =
        matches!(connection.pcc_conn_status, S::New | S::Requested | S::Accepted) && !connection.via_contact_uri;
    let stage = match connection.pcc_conn_status {
        S::New if initiated => ConnectionStage::LinkCreated,
        S::New | S::Prepared | S::Joined | S::Requested | S::Accepted | S::SndReady => ConnectionStage::Connecting,
        S::Ready => ConnectionStage::Ready,
        S::Deleted | S::Failed { .. } | S::Unknown(_) => ConnectionStage::Failed,
    };
    let link = match (&connection.conn_link_inv, stage) {
        (Some(link), ConnectionStage::LinkCreated) => Some(link.preferred().to_owned()),
        _ => None,
    };
    PendingConnection {
        id: ConnectionId(connection.pcc_conn_id),
        stage,
        initiated,
        link,
        incognito: connection.custom_user_profile_id.is_some(),
    }
}

fn connection_title(connection: &wire::PendingContactConnection, pending: &PendingConnection) -> String {
    if !connection.local_alias.is_empty() {
        return connection.local_alias.clone();
    }
    match pending.stage {
        ConnectionStage::Ready => "connection established",
        ConnectionStage::Failed => "connection failed",
        _ if connection.via_contact_uri => "requested to connect",
        _ if pending.initiated => "invited to connect",
        _ => "accepted invitation",
    }
    .to_owned()
}

fn stats(stats: &wire::ChatStats) -> ChatStats {
    ChatStats {
        unread: u32::try_from(stats.unread_count).unwrap_or(0),
        unread_mentions: u32::try_from(stats.unread_mentions).unwrap_or(0),
        marked_unread: stats.unread_chat,
        reports: u32::try_from(stats.reports_count).unwrap_or(0),
    }
}

/// A row of the chat list. `None` for a kind of chat this program does not know.
pub fn chat(chat: &wire::Chat) -> Option<Chat> {
    row(&chat.chat_info, &chat.chat_items, &chat.chat_stats)
}

/// A row from what an event carries: the chat without counters or messages.
pub fn chat_from_info(info: &wire::ChatInfo) -> Option<Chat> {
    row(info, &[], &wire::ChatStats::default())
}

fn row(info: &wire::ChatInfo, items: &[wire::ChatItem], chat_stats: &wire::ChatStats) -> Option<Chat> {
    let reference = chat_ref(info)?;
    let last = items.iter().rfind(|item| message::is_shown(item)).map(|item| message::message(item, &peer_name(info)));
    let mut row = Chat {
        chat: reference,
        kind: ChatKind::Notes,
        title: String::new(),
        last,
        stats: stats(chat_stats),
        updated_at: Timestamp::default(),
        favorite: false,
        notifications: NotificationMode::All,
        tags: Vec::new(),
        business: false,
        prepared: false,
        image: None,
    };
    match info {
        wire::ChatInfo::Direct { contact } => {
            row.kind = match reference {
                ChatRef::Request(_) => ChatKind::Request,
                _ => ChatKind::Direct { ready: is_ready(contact) },
            };
            row.title = contact_name(contact);
            row.image = caute_domain::sanitize::picture(contact.profile.image.as_deref());
            row.updated_at = Timestamp(contact.chat_ts.clone().unwrap_or_else(|| contact.updated_at.clone()));
            row.favorite = contact.chat_settings.favorite;
            row.notifications = notification_mode(&contact.chat_settings.enable_ntfs);
            row.tags = contact.chat_tags.iter().copied().map(TagId).collect();
            // Made from a link and not connected yet (`nextConnectPrepared`
            // of the official app), or a contact card: both wait for the
            // user to connect.
            row.prepared = is_contact_card(contact)
                || (contact.prepared_contact.is_some()
                    && contact.active_conn.as_ref().is_none_or(|conn| matches!(conn.conn_status, wire::ConnStatus::Prepared)));
        }
        wire::ChatInfo::Group { group_info, .. } => {
            row.kind = ChatKind::Group {
                my_role: group::role(&group_info.membership.member_role),
                member: group::is_active(&group_info.membership.member_status),
                invited: group_info.membership.member_status == "invited",
                members: u32::try_from(group_info.group_summary.current_members).unwrap_or(0),
            };
            row.title = if group_info.local_alias.is_empty() {
                caute_domain::sanitize::display_name(&group_info.group_profile.display_name)
            } else {
                caute_domain::sanitize::display_name(&group_info.local_alias)
            };
            row.updated_at = Timestamp(group_info.chat_ts.clone().unwrap_or_else(|| group_info.updated_at.clone()));
            row.favorite = group_info.chat_settings.favorite;
            row.notifications = notification_mode(&group_info.chat_settings.enable_ntfs);
            row.tags = group_info.chat_tags.iter().copied().map(TagId).collect();
            row.business = group_info.business_chat.is_some();
            row.image = caute_domain::sanitize::picture(group_info.group_profile.image.as_deref());
            row.prepared = group_info
                .prepared_group
                .as_ref()
                .is_some_and(|prepared| prepared.get("connLinkStartedConnection").and_then(serde_json::Value::as_bool) != Some(true));
        }
        wire::ChatInfo::Local { note_folder } => {
            row.kind = ChatKind::Notes;
            row.title = NOTES_TITLE.to_owned();
            row.updated_at = Timestamp(note_folder.chat_ts.clone());
            row.favorite = note_folder.favorite;
            row.stats.marked_unread |= note_folder.unread;
        }
        wire::ChatInfo::ContactRequest { contact_request } => {
            row.kind = ChatKind::Request;
            let profile = &contact_request.profile;
            let shown = caute_domain::sanitize::display_name(&profile.display_name);
            row.title = if shown.is_empty() { caute_domain::sanitize::display_name(&contact_request.local_display_name) } else { shown };
            row.image = caute_domain::sanitize::picture(profile.image.as_deref());
            row.updated_at = Timestamp(contact_request.updated_at.clone());
        }
        wire::ChatInfo::ContactConnection { contact_connection } => {
            let pending = pending_connection(contact_connection);
            row.title = connection_title(contact_connection, &pending);
            row.kind = ChatKind::Connection(pending);
            row.updated_at = Timestamp(contact_connection.updated_at.clone());
        }
        wire::ChatInfo::Unknown(_) => return None,
    }
    Some(row)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::fixtures::{fixture, response};
    use caute_domain::Role;
    use caute_wire::responses::Response;

    fn chats(json: &str) -> Vec<Chat> {
        let Response::ApiChats { chats } = response(json) else { panic!("not a chat list") };
        chats.iter().filter_map(chat).collect()
    }

    #[test]
    fn a_fresh_profile_has_notes_the_team_contact_and_an_invitation() {
        let chats = chats(fixture!("get_chats_after"));
        assert_eq!(chats.len(), 3);

        let invitation = &chats[0];
        assert_eq!(invitation.chat, ChatRef::Connection(ConnectionId(1)));
        let ChatKind::Connection(pending) = &invitation.kind else { panic!("not a connection") };
        assert_eq!((pending.stage, pending.initiated, pending.incognito), (ConnectionStage::LinkCreated, true, false));
        assert!(pending.link.as_deref().is_some_and(|link| link.starts_with("https://")));
        assert_eq!(invitation.title, "invited to connect");
        assert!(!invitation.can_send());

        let notes = &chats[1];
        assert_eq!((notes.chat, &notes.kind, notes.title.as_str()), (ChatRef::Notes(1), &ChatKind::Notes, NOTES_TITLE));
        assert_eq!(notes.last.as_ref().map(|last| last.text.to_plain()), Some("hello bold https://simplex.chat".into()));
        assert!(notes.can_send());

        // The preset "Ask SimpleX Team" card: a contact that is not connected.
        let team = &chats[2];
        assert_eq!((team.chat, &team.kind), (ChatRef::Direct(ContactId(2)), &ChatKind::Direct { ready: false }));
        assert_eq!(team.title, "Ask SimpleX Team");
        // It waits for the user to connect, like a chat prepared from a link.
        assert!(team.prepared && !team.can_send());
        // Ordinary chats are not offered for connecting.
        assert!(!invitation.prepared && !notes.prepared);
    }

    #[test]
    fn a_connected_or_requested_contact_is_no_card() {
        let Response::ApiChats { chats } = response(fixture!("get_chats_after")) else { panic!() };
        let wire::ChatInfo::Direct { contact } = &chats[2].chat_info else { panic!("not a contact") };
        assert!(is_contact_card(contact));
        let mut requested = (**contact).clone();
        requested.contact_request_id = Some(4);
        assert!(!is_contact_card(&requested));
        let mut plain = (**contact).clone();
        plain.profile.contact_link = None;
        assert!(!is_contact_card(&plain));
        let Response::ApiChats { chats } = response(fixture!("response_get_chats_contact")) else { panic!() };
        let connected = chats.iter().find_map(|chat| match &chat.chat_info {
            wire::ChatInfo::Direct { contact } if contact.active_conn.is_some() => Some(contact),
            _ => None,
        });
        assert!(connected.is_some_and(|contact| !is_contact_card(contact)));
    }

    #[test]
    fn settings_counters_and_groups() {
        let chats = chats(fixture!("response_get_chats_request"));
        // A contact made for a request to the address is shown as the request.
        assert_eq!((chats[0].chat, &chats[0].kind, chats[0].title.as_str()), (ChatRef::Request(1), &ChatKind::Request, "b2"));

        let group = &chats[1];
        assert_eq!(group.chat, ChatRef::Group(GroupId(1)));
        assert_eq!(group.kind, ChatKind::Group { my_role: Role::Owner, member: true, invited: false, members: 2 });
        assert_eq!((group.title.as_str(), group.stats.unread), ("team", 1));
        assert!(group.can_send() && group.is_unread());

        let contact = &chats[2];
        assert_eq!((contact.chat, &contact.kind), (ChatRef::Direct(ContactId(3)), &ChatKind::Direct { ready: true }));
        assert_eq!(contact.title, "Bobby", "the alias wins over the profile name");
        assert!(contact.favorite && contact.notifications == NotificationMode::MentionsOnly);
        assert_eq!(contact.tags, [TagId(1)]);
        assert!(contact.stats.marked_unread);
        assert!(contact.last.is_some());
    }

    #[test]
    fn an_alias_wins_over_the_profile_name() {
        let Response::ContactAliasUpdated { to_contact } = response(fixture!("response_contact_alias_updated")) else { panic!() };
        assert_eq!(contact_name(&to_contact), "Bobby");
        assert_eq!(to_contact.profile.display_name, "b");
    }

    #[test]
    fn an_accepted_request_is_a_contact() {
        let Response::AcceptingContactRequest { contact } = response(fixture!("response_accepting_contact_request")) else {
            panic!()
        };
        assert_eq!(pending_request(&contact), None);
        assert_eq!(contact_ref(&contact), ChatRef::Direct(ContactId(4)));
        assert!(is_ready(&contact), "the sending side is ready as soon as the request is accepted");
    }

    // review: map/chat.rs:51
    #[test]
    fn a_contact_whose_conversation_was_deleted_can_be_written_to() {
        let Response::AcceptingContactRequest { mut contact } = response(fixture!("response_accepting_contact_request")) else {
            panic!()
        };
        contact.chat_deleted = true;
        assert!(chat_from_info(&wire::ChatInfo::Direct { contact: contact.clone() }).unwrap().can_send());
        // A contact that is deleted itself has another status.
        contact.contact_status = "deleted".into();
        assert!(!chat_from_info(&wire::ChatInfo::Direct { contact }).unwrap().can_send());
    }

    #[test]
    fn connections_through_links_of_others() {
        let Response::SentConfirmation { connection } = response(fixture!("response_sent_confirmation")) else { panic!() };
        let pending = pending_connection(&connection);
        assert_eq!((pending.stage, pending.initiated, &pending.link), (ConnectionStage::Connecting, false, &None));
        assert_eq!(connection_title(&connection, &pending), "accepted invitation");
        let Response::SentInvitation { connection } = response(fixture!("response_sent_invitation")) else { panic!() };
        let pending = pending_connection(&connection);
        assert_eq!((pending.stage, pending.initiated), (ConnectionStage::Connecting, false));
        assert_eq!(connection_title(&connection, &pending), "requested to connect");
        let Response::Invitation { connection, .. } = response(fixture!("response_invitation_incognito")) else { panic!() };
        assert!(pending_connection(&connection).incognito);
    }

    #[test]
    fn an_invited_group_is_not_joined_yet() {
        let Response::ReceivedGroupInvitation { group_info, .. } = response(fixture!("event_received_group_invitation")) else {
            panic!()
        };
        let info = wire::ChatInfo::Group { group_info, group_chat_scope: None };
        let row = chat_from_info(&info).unwrap();
        assert_eq!(row.kind, ChatKind::Group { my_role: Role::Member, member: false, invited: true, members: 2 });
        assert!(!row.can_send());
    }

    #[test]
    fn chat_references_for_commands() {
        assert_eq!(command_ref(ChatRef::Direct(ContactId(3))).unwrap().to_string(), "@3");
        assert_eq!(command_ref(ChatRef::Group(GroupId(2))).unwrap().to_string(), "#2");
        assert_eq!(command_ref(ChatRef::Notes(1)).unwrap().to_string(), "*1");
        assert_eq!(command_ref(ChatRef::Connection(ConnectionId(6))).unwrap().to_string(), ":6");
        assert_eq!(command_ref(ChatRef::Request(1)), None);
        assert_eq!(notification_mode(notification_word(NotificationMode::Muted)), NotificationMode::Muted);
        assert_eq!(notification_mode("somethingNew"), NotificationMode::All);
    }

    #[test]
    fn a_request_kept_as_a_contact_chat_is_a_request_with_its_first_message() {
        // Recorded from core 7.1.6: someone used the address with a message.
        let Response::ApiChats { chats } = response(fixture!("response_get_chats_request_chat")) else { panic!() };
        let rows: Vec<Chat> = chats.iter().filter_map(chat).collect();
        let request = rows.iter().find(|row| row.kind == ChatKind::Request).expect("a request");
        assert_eq!((request.chat, request.title.as_str()), (ChatRef::Request(1), "carl"));
        assert_eq!(request.last.as_ref().map(|last| last.text.to_plain()).as_deref(), Some("hi, this is carl"));
        assert!(!request.prepared && !request.business);
        // The filters of the chat list have what they need.
        assert!(request.in_preset(caute_domain::PresetFilter::Contacts));
        let group = rows.iter().find(|row| matches!(row.kind, ChatKind::Group { .. })).expect("a group");
        assert!(group.in_preset(caute_domain::PresetFilter::Groups) && !group.in_preset(caute_domain::PresetFilter::Businesses));
    }

    #[test]
    fn a_business_chat_is_told_apart_from_a_group() {
        let Response::ApiChats { chats } = response(fixture!("response_get_chats_request_chat")) else { panic!() };
        let mut info = chats.iter().find_map(|chat| match &chat.chat_info {
            wire::ChatInfo::Group { group_info, .. } => Some(group_info.clone()),
            _ => None,
        }).expect("a group");
        info.business_chat = Some(serde_json::json!({"chatType": "business", "businessId": "b", "customerId": "c"}));
        let row = chat_from_info(&wire::ChatInfo::Group { group_info: info, group_chat_scope: None }).unwrap();
        assert!(row.business && row.in_preset(caute_domain::PresetFilter::Businesses) && !row.in_preset(caute_domain::PresetFilter::Groups));
    }
}
