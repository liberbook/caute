//! What an event of the core means for the application.
//!
//! [`translate`] is pure: it says what should happen, as a list of
//! [`Outcome`]s. Some of them need the gateway's knowledge (which chats the
//! application already shows) or a fresh look at the database (a chat row
//! with its counters); the gateway resolves those.

use caute_application::events::DomainEvent;
use caute_domain::{ChatRef, ConnectionId, ContactId, FileId, GroupId, Message, MessageId, TransferState};
use caute_wire::model as wire;
use caute_wire::responses::Response;

use super::{chat, file, message};

/// One consequence of an event.
// Short-lived and handled one at a time: boxing the application's event to
// even out the variants would only add an allocation per event.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// Ready for the application as it is.
    Event(DomainEvent),
    /// New messages in a chat. A chat the application does not show yet has
    /// to be added first, which `info` allows.
    Messages { info: Box<wire::ChatInfo>, chat: ChatRef, messages: Vec<Message> },
    /// The chat's row changed (name, state, role, counters): rebuild it.
    ChatRow(Box<wire::ChatInfo>),
    /// A chat gave way to another one, if the application shows it.
    Replaced { old: ChatRef, new: ChatRef },
    /// A messaging server was connected or lost.
    Host { host: String, connected: bool },
}

fn row(info: wire::ChatInfo) -> Outcome {
    Outcome::ChatRow(Box::new(info))
}

fn contact_row(contact: Box<wire::Contact>) -> Outcome {
    row(wire::ChatInfo::Direct { contact })
}

fn group_row(group_info: Box<wire::GroupInfo>) -> Outcome {
    row(wire::ChatInfo::Group { group_info, group_chat_scope: None })
}

/// An item of a group's member-support chat (admission review, a member's
/// chat with the admins): those chats are not shown by this client yet, so
/// their items must not be mixed into the group's own conversation.
fn in_support_scope(info: &wire::ChatInfo) -> bool {
    matches!(info, wire::ChatInfo::Group { group_chat_scope: Some(scope), .. } if !scope.is_null())
}

fn changed(item: &wire::AChatItem) -> Option<Outcome> {
    if in_support_scope(&item.chat_info) {
        return None;
    }
    let chat = chat::chat_ref(&item.chat_info)?;
    // An update of the banner is of no interest, as the banner itself.
    message::is_shown(&item.chat_item).then(|| {
        Outcome::Event(DomainEvent::MessageChanged {
            chat,
            message: message::message(&item.chat_item, &chat::peer_name(&item.chat_info)),
        })
    })
}

fn changed_all(items: &[wire::AChatItem]) -> Vec<Outcome> {
    items.iter().filter_map(changed).collect()
}

/// A contact took the place of the connection (or request) it came from.
fn contact_arrived(contact: Box<wire::Contact>) -> Vec<Outcome> {
    let new = ChatRef::Direct(ContactId(contact.contact_id));
    let mut outcomes = Vec::new();
    if let Some(connection) = &contact.active_conn {
        outcomes.push(Outcome::Replaced { old: ChatRef::Connection(ConnectionId(connection.conn_id)), new });
    }
    if let (Some(request), None) = (contact.contact_request_id, chat::pending_request(&contact)) {
        outcomes.push(Outcome::Replaced { old: ChatRef::Request(request), new });
    }
    outcomes.push(contact_row(contact));
    outcomes
}

/// A group took the place of the connection it was joined through.
fn group_arrived(group_info: Box<wire::GroupInfo>, connection: Option<&wire::Connection>) -> Vec<Outcome> {
    let new = ChatRef::Group(GroupId(group_info.group_id));
    let mut outcomes = Vec::new();
    if let Some(connection) = connection {
        outcomes.push(Outcome::Replaced { old: ChatRef::Connection(ConnectionId(connection.conn_id)), new });
    }
    outcomes.push(group_row(group_info));
    outcomes
}

fn new_items(items: Vec<wire::AChatItem>) -> Vec<Outcome> {
    let mut outcomes: Vec<Outcome> = Vec::new();
    for item in items {
        let Some(chat) = chat::chat_ref(&item.chat_info) else { continue };
        if !message::is_shown(&item.chat_item) {
            continue;
        }
        let message = message::message(&item.chat_item, &chat::peer_name(&item.chat_info));
        // A report is not part of the conversation (the core does not return
        // it with the chat's pages either): it only raises the chat's counter.
        // Nor is an item of a member-support chat: the group's row is read
        // again, the item itself is not shown.
        if matches!(message.content, caute_domain::Content::Report { .. }) || in_support_scope(&item.chat_info) {
            let info = match item.chat_info {
                wire::ChatInfo::Group { group_info, .. } => wire::ChatInfo::Group { group_info, group_chat_scope: None },
                other => other,
            };
            outcomes.push(row(info));
            continue;
        }
        // Items of one chat arrive together: keep them in one event.
        match outcomes.last_mut() {
            Some(Outcome::Messages { chat: last, messages, info }) if *last == chat => {
                messages.push(message);
                **info = item.chat_info;
            }
            _ => outcomes.push(Outcome::Messages { info: Box::new(item.chat_info), chat, messages: vec![message] }),
        }
    }
    outcomes
}

fn deleted(deletions: Vec<wire::ChatItemDeletion>) -> Vec<Outcome> {
    let mut outcomes = Vec::new();
    let mut last_info = None;
    for deletion in deletions {
        let Some(chat) = chat::chat_ref(&deletion.deleted_chat_item.chat_info) else { continue };
        match &deletion.to_chat_item {
            // Still there, marked as deleted.
            Some(marked) => outcomes.extend(changed(marked)),
            None => {
                let id = MessageId(deletion.deleted_chat_item.chat_item.meta.item_id);
                match outcomes.last_mut() {
                    Some(Outcome::Event(DomainEvent::MessagesRemoved { chat: last, ids })) if *last == chat => ids.push(id),
                    _ => outcomes.push(Outcome::Event(DomainEvent::MessagesRemoved { chat, ids: vec![id] })),
                }
            }
        }
        last_info = Some(deletion.to_chat_item.map_or(deletion.deleted_chat_item.chat_info, |marked| marked.chat_info));
    }
    // The last message and the unread counter of the chat may have changed.
    outcomes.extend(last_info.map(row));
    outcomes
}

fn progress(item: Option<&wire::AChatItem>, fallback: TransferState) -> Vec<Outcome> {
    let Some(item) = item else { return Vec::new() };
    let (Some(chat), Some(attached)) = (chat::chat_ref(&item.chat_info), item.chat_item.file.as_ref()) else {
        return Vec::new();
    };
    let state = match file::state(&attached.file_status) {
        state @ TransferState::Running { .. } => state,
        _ => fallback,
    };
    vec![Outcome::Event(DomainEvent::FileProgress {
        chat,
        message: MessageId(item.chat_item.meta.item_id),
        file: FileId(attached.file_id),
        state,
    })]
}

fn running(done: i64, total: i64) -> TransferState {
    TransferState::Running { done: u64::try_from(done).unwrap_or(0), total: u64::try_from(total).unwrap_or(0) }
}

/// What a response or event of the core changes, in order.
/// Kinds that change nothing the application shows give an empty list.
pub fn translate(response: Response) -> Vec<Outcome> {
    use Response as R;
    match response {
        // ---- messages
        R::NewChatItems { chat_items } => new_items(chat_items),
        R::ChatItemsStatusesUpdated { chat_items } => changed_all(&chat_items),
        R::ChatItemUpdated { chat_item } | R::ChatItemNotChanged { chat_item } => changed_all(&[*chat_item]),
        R::ChatItemReaction { reaction, .. } => {
            let item = wire::AChatItem { chat_info: reaction.chat_info, chat_item: reaction.chat_reaction.chat_item };
            changed_all(&[item])
        }
        R::ChatItemsDeleted { chat_item_deletions, .. } => deleted(chat_item_deletions),
        R::GroupChatItemsDeleted { group_info, chat_item_ids, .. } => vec![
            Outcome::Event(DomainEvent::MessagesRemoved {
                chat: ChatRef::Group(GroupId(group_info.group_id)),
                ids: chat_item_ids.into_iter().map(MessageId).collect(),
            }),
            group_row(group_info),
        ],

        // ---- files: the item comes with its new file state
        R::RcvFileAccepted { chat_item }
        | R::RcvFileDescrReady { chat_item }
        | R::RcvFileStart { chat_item }
        | R::RcvFileComplete { chat_item }
        | R::RcvFileSndCancelled { chat_item }
        | R::SndFileStart { chat_item }
        | R::SndFileComplete { chat_item }
        | R::SndFileCompleteXftp { chat_item } => changed_all(&[*chat_item]),
        R::RcvFileCancelled { chat_item, .. }
        | R::RcvFileError { chat_item, .. }
        | R::RcvFileWarning { chat_item, .. }
        | R::SndFileRcvCancelled { chat_item }
        | R::SndFileCancelled { chat_item, .. }
        | R::SndFileError { chat_item, .. }
        | R::SndFileWarning { chat_item, .. } => chat_item.map(|item| changed_all(&[*item])).unwrap_or_default(),
        R::RcvFileProgressXftp { chat_item, received_size, total_size, .. } => {
            progress(chat_item.as_deref(), running(received_size, total_size))
        }
        R::SndFileProgressXftp { chat_item, sent_size, total_size, .. } => {
            progress(chat_item.as_deref(), running(sent_size, total_size))
        }

        // ---- contacts and connections
        R::ContactConnecting { contact }
        | R::ContactSndReady { contact }
        | R::ContactConnected { contact }
        | R::AcceptingContactRequest { contact }
        | R::StartedConnectionToContact { contact } => contact_arrived(contact),
        R::ContactUpdated { to_contact: contact }
        | R::ContactAliasUpdated { to_contact: contact }
        | R::ContactPrefsUpdated { to_contact: contact }
        | R::ContactDeletedByContact { contact }
        | R::ContactDisabled { contact }
        | R::NewMemberContactReceivedInv { contact } => vec![contact_row(contact)],
        R::ChatInfoUpdated { chat_info } => vec![row(*chat_info)],
        R::ReceivedContactRequest { contact_request, chat } => match chat {
            Some(chat) => vec![row(chat.chat_info)],
            None => vec![row(wire::ChatInfo::ContactRequest { contact_request })],
        },
        R::ContactRequestRejected { contact_request, .. } => vec![Outcome::Event(DomainEvent::ChatRemoved {
            chat: ChatRef::Request(contact_request.contact_request_id),
            replaced_by: None,
        })],
        R::ContactConnectionDeleted { connection } => vec![Outcome::Event(DomainEvent::ChatRemoved {
            chat: ChatRef::Connection(ConnectionId(connection.pcc_conn_id)),
            replaced_by: None,
        })],
        R::ContactDeleted { contact } => vec![Outcome::Event(DomainEvent::ChatRemoved {
            chat: ChatRef::Direct(ContactId(contact.contact_id)),
            replaced_by: None,
        })],

        // ---- groups
        R::UserAcceptedGroupSent { group_info, host_contact } => {
            group_arrived(group_info, host_contact.as_ref().and_then(|contact| contact.active_conn.as_ref()))
        }
        R::GroupLinkConnecting { group_info, host_member } => {
            group_arrived(group_info, host_member.as_ref().and_then(|member| member.active_conn.as_ref()))
        }
        R::BusinessLinkConnecting { group_info, from_contact } => vec![
            Outcome::Replaced {
                old: ChatRef::Direct(ContactId(from_contact.contact_id)),
                new: ChatRef::Group(GroupId(group_info.group_id)),
            },
            group_row(group_info),
        ],
        R::GroupDeletedUser { group_info } => vec![Outcome::Event(DomainEvent::ChatRemoved {
            chat: ChatRef::Group(GroupId(group_info.group_id)),
            replaced_by: None,
        })],
        // The user's role, membership or the number of members may have changed.
        R::ReceivedGroupInvitation { group_info, .. }
        | R::StartedConnectionToGroup { group_info }
        | R::UserJoinedGroup { group_info }
        | R::GroupUpdated { to_group: group_info }
        | R::GroupDeleted { group_info }
        | R::DeletedMemberUser { group_info, .. }
        | R::LeftMemberUser { group_info }
        | R::JoinedGroupMember { group_info, .. }
        | R::JoinedGroupMemberConnecting { group_info, .. }
        | R::ConnectedToGroupMember { group_info, .. }
        | R::MemberAccepted { group_info, .. }
        | R::MemberAcceptedByOther { group_info, .. }
        | R::GroupMemberUpdated { group_info, .. }
        | R::MemberRole { group_info, .. }
        | R::MembersRoleUser { group_info, .. }
        | R::MemberBlockedForAll { group_info, .. }
        | R::MembersBlockedForAllUser { group_info, .. }
        | R::DeletedMember { group_info, .. }
        | R::UserDeletedMembers { group_info, .. }
        | R::LeftMember { group_info, .. } => vec![group_row(group_info)],

        // ---- network and calls
        R::HostConnected { protocol, transport_host } if protocol == "smp" => {
            vec![Outcome::Host { host: transport_host, connected: true }]
        }
        R::HostDisconnected { protocol, transport_host } if protocol == "smp" => {
            vec![Outcome::Host { host: transport_host, connected: false }]
        }
        R::CallInvitation { call_invitation } => vec![Outcome::Event(DomainEvent::IncomingCall {
            contact: ContactId(call_invitation.contact.contact_id),
            name: chat::contact_name(&call_invitation.contact),
            video: call_invitation.call_type.media == "video",
        })],

        // The gateway's own wake-up when it stops (`stop_receiver`): nothing happened.
        R::ChatSuspended => Vec::new(),

        // Everything else changes nothing that is shown: answers to commands,
        // housekeeping of the agent, and kinds a newer core may add.
        _ => Vec::new(),
    }
}

/// Whether an event that is not about the active profile still matters:
/// the network state and calls belong to the whole program.
pub fn is_global(response: &Response) -> bool {
    matches!(
        response,
        Response::HostConnected { .. } | Response::HostDisconnected { .. } | Response::CallInvitation { .. }
    )
}

/// An error reported outside any command that the user should see.
/// Most are echoes of normal operation (a deleted connection's last message).
pub fn problem(error: &caute_wire::ChatError) -> Option<DomainEvent> {
    error.has_tag("CRITICAL").then(|| DomainEvent::Problem(crate::errors::describe(error)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::fixtures::{fixture, response};
    use caute_domain::{ChatKind, Delivery, Deletion};

    fn outcomes(json: &str) -> Vec<Outcome> {
        translate(response(json))
    }

    fn only_event(json: &str) -> DomainEvent {
        match outcomes(json).as_slice() {
            [Outcome::Event(event)] => event.clone(),
            other => panic!("expected one event, got {other:?}"),
        }
    }

    #[test]
    fn a_received_message_is_added_to_its_chat() {
        let outcomes = outcomes(fixture!("event_new_chat_items_text"));
        let [Outcome::Messages { chat, messages, info }] = outcomes.as_slice() else { panic!("{outcomes:?}") };
        assert_eq!(*chat, ChatRef::Direct(ContactId(3)));
        assert_eq!(messages[0].text.to_plain(), "hello from A");
        assert!(messages[0].is_unread());
        assert!(matches!(**info, wire::ChatInfo::Direct { .. }));
    }

    #[test]
    fn an_item_of_a_member_support_chat_stays_out_of_the_group_conversation() {
        let mut json: serde_json::Value = serde_json::from_str(fixture!("event_new_chat_items_group_mention")).unwrap();
        json["result"]["chatItems"][0]["chatInfo"]["groupChatScope"] = serde_json::json!({"type": "memberSupport", "groupMember_": null});
        let outcomes = outcomes(&json.to_string());
        assert!(!outcomes.iter().any(|outcome| matches!(outcome, Outcome::Messages { .. })), "{outcomes:?}");
        assert!(matches!(outcomes.as_slice(), [Outcome::ChatRow(info)] if matches!(**info, wire::ChatInfo::Group { group_chat_scope: None, .. })));
    }

    #[test]
    fn the_wake_up_sent_when_stopping_is_known_and_ignored() {
        let decoded = response(r#"{"result":{"type":"chatSuspended"}}"#);
        assert_eq!(decoded, Response::ChatSuspended, "decoded, not counted as unknown");
        assert!(translate(decoded).is_empty());
    }

    #[test]
    fn several_items_of_one_chat_stay_together() {
        let outcomes = outcomes(fixture!("event_new_chat_items_features"));
        let [Outcome::Messages { messages, .. }] = outcomes.as_slice() else { panic!("{outcomes:?}") };
        assert_eq!(messages.len(), 5);
    }

    #[test]
    fn status_edit_and_reaction_change_the_message() {
        let DomainEvent::MessageChanged { chat, message } = only_event(fixture!("event_chat_items_statuses_updated")) else {
            panic!()
        };
        assert_eq!((chat, &message.delivery), (ChatRef::Direct(ContactId(3)), &Delivery::Delivered));
        assert!(matches!(only_event(fixture!("event_chat_item_updated")), DomainEvent::MessageChanged { message, .. } if message.edited));
        assert!(matches!(only_event(fixture!("event_chat_item_reaction")),
            DomainEvent::MessageChanged { message, .. } if message.reactions.len() == 1));
    }

    #[test]
    fn a_deletion_for_everyone_leaves_a_mark_and_refreshes_the_row() {
        let outcomes = outcomes(fixture!("event_chat_items_deleted_marked"));
        let [Outcome::Event(DomainEvent::MessageChanged { message, .. }), Outcome::ChatRow(_)] = outcomes.as_slice() else {
            panic!("{outcomes:?}")
        };
        assert_eq!(message.deletion, Some(Deletion::ByAuthor));
    }

    #[test]
    fn a_full_deletion_removes_the_messages() {
        // The sender's own answer to deleting for everyone: nothing is left on this side
        // unless the core kept a mark.
        let Response::ChatItemsDeleted { mut chat_item_deletions, .. } = response(fixture!("response_chat_items_deleted"))
        else {
            panic!()
        };
        chat_item_deletions[0].to_chat_item = None;
        let mut twice = chat_item_deletions.clone();
        twice.extend(chat_item_deletions);
        let outcomes = deleted(twice);
        let [Outcome::Event(DomainEvent::MessagesRemoved { chat, ids }), Outcome::ChatRow(_)] = outcomes.as_slice() else {
            panic!("{outcomes:?}")
        };
        assert_eq!((*chat, ids.as_slice()), (ChatRef::Direct(ContactId(3)), &[MessageId(10), MessageId(10)][..]));
    }

    #[test]
    fn file_events() {
        let DomainEvent::FileProgress { chat, message, file, state } = only_event(fixture!("event_rcv_file_progress_xftp")) else {
            panic!()
        };
        assert_eq!((chat, message, file), (ChatRef::Direct(ContactId(3)), MessageId(11), FileId(1)));
        assert_eq!(state, TransferState::Running { done: 65536, total: 65536 });
        assert!(matches!(only_event(fixture!("event_snd_file_progress_xftp")),
            DomainEvent::FileProgress { state: TransferState::Running { .. }, .. }));
        for recorded in [
            fixture!("event_rcv_file_start"),
            fixture!("event_rcv_file_descr_ready"),
            fixture!("event_rcv_file_complete"),
            fixture!("event_snd_file_complete_xftp"),
            fixture!("response_rcv_file_accepted"),
        ] {
            assert!(matches!(only_event(recorded), DomainEvent::MessageChanged { message, .. } if message.file.is_some()));
        }
        let DomainEvent::MessageChanged { message, .. } = only_event(fixture!("event_rcv_file_complete")) else { panic!() };
        assert_eq!(message.file.unwrap().state, TransferState::Complete);
    }

    #[test]
    fn a_connected_contact_replaces_its_pending_connection() {
        for recorded in [fixture!("event_contact_connecting"), fixture!("event_contact_connected")] {
            let outcomes = outcomes(recorded);
            let [Outcome::Replaced { old, new }, Outcome::ChatRow(info)] = outcomes.as_slice() else { panic!("{outcomes:?}") };
            assert_eq!((*old, *new), (ChatRef::Connection(ConnectionId(1)), ChatRef::Direct(ContactId(3))));
            assert!(matches!(chat::chat_from_info(info).unwrap().kind, ChatKind::Direct { .. }));
        }
        let ready = outcomes(fixture!("event_contact_connected"));
        let Outcome::ChatRow(info) = &ready[1] else { panic!() };
        assert_eq!(chat::chat_from_info(info).unwrap().kind, ChatKind::Direct { ready: true });
    }

    #[test]
    fn a_request_appears_and_gives_way_to_the_contact() {
        let requested = outcomes(fixture!("event_received_contact_request"));
        let [Outcome::ChatRow(info)] = requested.as_slice() else { panic!("{requested:?}") };
        let row = chat::chat_from_info(info).unwrap();
        assert_eq!((row.chat, row.kind), (ChatRef::Request(1), ChatKind::Request));

        let accepted = outcomes(fixture!("response_accepting_contact_request"));
        assert!(accepted.contains(&Outcome::Replaced { old: ChatRef::Request(1), new: ChatRef::Direct(ContactId(4)) }));
        assert!(matches!(accepted.last(), Some(Outcome::ChatRow(_))));
    }

    #[test]
    fn group_events_rebuild_the_group_row() {
        for recorded in [
            fixture!("event_received_group_invitation"),
            fixture!("event_user_joined_group"),
            fixture!("event_joined_group_member"),
            fixture!("event_member_role"),
            fixture!("event_left_member"),
            fixture!("event_group_updated"),
        ] {
            let outcomes = outcomes(recorded);
            let [Outcome::ChatRow(info)] = outcomes.as_slice() else { panic!("{outcomes:?}") };
            assert_eq!(chat::chat_ref(info), Some(ChatRef::Group(GroupId(1))));
        }
        let joined = outcomes(fixture!("response_user_accepted_group_sent"));
        assert!(matches!(joined.last(), Some(Outcome::ChatRow(_))));
    }

    #[test]
    fn removals() {
        assert_eq!(
            only_event(fixture!("response_connection_deleted")),
            DomainEvent::ChatRemoved { chat: ChatRef::Connection(ConnectionId(6)), replaced_by: None }
        );
        assert_eq!(
            only_event(fixture!("response_contact_deleted")),
            DomainEvent::ChatRemoved { chat: ChatRef::Direct(ContactId(3)), replaced_by: None }
        );
        assert_eq!(
            only_event(fixture!("response_group_deleted_user")),
            DomainEvent::ChatRemoved { chat: ChatRef::Group(GroupId(1)), replaced_by: None }
        );
        // Deleted by the other side: the chat stays, no longer usable.
        let outcomes = outcomes(fixture!("event_contact_deleted_by_contact"));
        let [Outcome::ChatRow(info)] = outcomes.as_slice() else { panic!("{outcomes:?}") };
        assert_eq!(chat::chat_from_info(info).unwrap().kind, ChatKind::Direct { ready: false });
    }

    #[test]
    fn hosts_calls_and_noise() {
        assert_eq!(outcomes(fixture!("event_02")), [Outcome::Host { host: "smp12.simplex.im".into(), connected: true }]);
        let call: Response = serde_json::from_value(serde_json::json!({
            "type": "callInvitation",
            "callInvitation": {"contact": {"contactId": 3, "profile": {"displayName": "bob"}}, "callType": {"media": "video"}}
        }))
        .unwrap();
        assert!(is_global(&call));
        assert_eq!(
            translate(call),
            [Outcome::Event(DomainEvent::IncomingCall { contact: ContactId(3), name: "bob".into(), video: true })]
        );
        for noise in [
            fixture!("event_01"),
            fixture!("event_subscription_status"),
            fixture!("event_agent_conns_deleted"),
            fixture!("event_agent_rcv_queues_deleted"),
            fixture!("start"),
            fixture!("version"),
        ] {
            assert!(outcomes(noise).is_empty());
        }
        let unknown: Response = serde_json::from_str(r#"{"type":"fromTheFuture","x":1}"#).unwrap();
        assert!(translate(unknown).is_empty());
    }

    #[test]
    fn only_critical_errors_reach_the_user() {
        let error = |json: &str| match caute_wire::decode(json) {
            Ok(caute_wire::Reply::Error(error)) => error,
            other => panic!("{other:?}"),
        };
        assert_eq!(problem(&error(fixture!("event_error_agent"))), None);
        assert_eq!(problem(&error(fixture!("event_error_store"))), None);
        let critical = error(r#"{"error":{"type":"errorAgent","agentError":{"type":"CRITICAL","offerRestart":true,"criticalErr":"disk full"}}}"#);
        assert!(matches!(problem(&critical), Some(DomainEvent::Problem(text)) if text.contains("disk full") || text.contains("CRITICAL")));
    }
}
