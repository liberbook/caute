//! What the core answers to commands and reports as events.
//!
//! Both arrive in the same envelope and many kinds are used for both (a
//! `newChatItems` is the answer to `/_send` and the event for a received
//! message), so there is one union for all of them.

use serde::Deserialize;
use serde_json::Value;

use crate::model::{
    AChatItem, ACIReaction, CallType, Chat, ChatInfo, ChatItemDeletion, ChatItemInfo, ChatTag, ConnectionPlan, Contact,
    CreatedConnLink, FileRef, Format, GroupInfo, GroupLink, GroupMember, ParsedMarkdown, PendingContactConnection,
    RcvCallInvitation, Tagged, User, UserContactLink, UserContactRequest, UserInfo,
};
use crate::tolerant::lenient_vec;

/// A group with its members, as `/_members` returns it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Group {
    pub group_info: GroupInfo,
    #[serde(default, deserialize_with = "lenient_vec")]
    pub members: Vec<GroupMember>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoreVersionInfo {
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub simplexmq_version: String,
}

tolerant_enum! {
    /// One response or event.
    pub enum Response {
        // ---- users and life cycle
        ActiveUser { user: Box<User> },
        UsersList { #[serde(default, deserialize_with = "lenient_vec")] users: Vec<UserInfo> },
        UserProfileNoChange { user: Box<User> },
        UserProfileUpdated { user: Box<User> },
        UserPrivacy { updated_user: Box<User> },
        ChatStarted,
        /// Also put into the event queue by the gateway itself (`/debug event`)
        /// to wake its receiver when the session stops.
        ChatSuspended,
        ChatRunning,
        ChatStopped,
        CmdOk,
        VersionInfo { #[serde(default)] version_info: CoreVersionInfo },
        NetworkConfig { #[serde(default)] network_config: Value },

        // ---- chats
        ApiChats { #[serde(default, deserialize_with = "lenient_vec")] chats: Vec<Chat> },
        /// `nav_info` comes with the page a chat is opened with
        /// (`initial=`): `{"afterUnread": n, "afterTotal": n}`, the items
        /// after the returned ones.
        ApiChat { chat: Box<Chat>, #[serde(default)] nav_info: Option<Value> },
        ChatTags { #[serde(default, deserialize_with = "lenient_vec")] user_tags: Vec<ChatTag> },
        TagsUpdated {
            #[serde(default, deserialize_with = "lenient_vec")] user_tags: Vec<ChatTag>,
            #[serde(default)] chat_tags: Vec<i64>,
        },
        ChatItemInfo { chat_item: Box<AChatItem>, #[serde(default)] chat_item_info: ChatItemInfo },
        #[serde(rename = "chatItemTTL")]
        ChatItemTtl { #[serde(default, rename = "chatItemTTL")] chat_item_ttl: Option<i64> },
        ItemsReadForChat { chat_info: Box<ChatInfo> },
        ChatCleared { chat_info: Box<ChatInfo> },
        ChatInfoUpdated { chat_info: Box<ChatInfo> },

        // ---- chat items
        NewChatItems { #[serde(default, deserialize_with = "lenient_vec")] chat_items: Vec<AChatItem> },
        ChatItemsStatusesUpdated { #[serde(default, deserialize_with = "lenient_vec")] chat_items: Vec<AChatItem> },
        /// The event names the field `chatItemUpdate` from core 7.2 on; the
        /// answer to the command kept `chatItem`.
        ChatItemUpdated { #[serde(alias = "chatItemUpdate")] chat_item: Box<AChatItem> },
        ChatItemNotChanged { chat_item: Box<AChatItem> },
        ChatItemReaction { #[serde(default)] added: bool, reaction: Box<ACIReaction> },
        ChatItemsDeleted {
            #[serde(default, deserialize_with = "lenient_vec")] chat_item_deletions: Vec<ChatItemDeletion>,
            #[serde(default)] by_user: bool,
            #[serde(default)] timed: bool,
        },
        GroupChatItemsDeleted {
            group_info: Box<GroupInfo>,
            #[serde(default, rename = "chatItemIDs")] chat_item_ids: Vec<i64>,
            #[serde(default)] by_user: bool,
        },

        // ---- connections and contacts
        Invitation { conn_link_invitation: CreatedConnLink, connection: Box<PendingContactConnection> },
        ConnectionPlan { #[serde(default)] conn_link: CreatedConnLink, connection_plan: ConnectionPlan },
        SentConfirmation { connection: Box<PendingContactConnection> },
        SentInvitation { connection: Box<PendingContactConnection> },
        SentInvitationToContact { contact: Box<Contact> },
        NewPreparedChat { chat: Box<Chat> },
        StartedConnectionToContact { contact: Box<Contact> },
        StartedConnectionToGroup { group_info: Box<GroupInfo> },
        ContactAlreadyExists { contact: Box<Contact> },
        ContactConnectionDeleted { connection: Box<PendingContactConnection> },
        ContactConnecting { contact: Box<Contact> },
        ContactSndReady { contact: Box<Contact> },
        ContactConnected { contact: Box<Contact> },
        ContactUpdated { to_contact: Box<Contact> },
        ContactAliasUpdated { to_contact: Box<Contact> },
        ContactPrefsUpdated { to_contact: Box<Contact> },
        ContactDeleted { contact: Box<Contact> },
        ContactDeletedByContact { contact: Box<Contact> },
        ContactDisabled { contact: Box<Contact> },
        ContactInfo { contact: Box<Contact>, #[serde(default, rename = "connectionStats_")] connection_stats: Option<Value> },
        ContactCode { contact: Box<Contact>, #[serde(default)] connection_code: String },
        ConnectionVerified { #[serde(default)] verified: bool, #[serde(default)] expected_code: String },
        ReceivedContactRequest {
            contact_request: Box<UserContactRequest>,
            /// The contact chat the core made for the request, in newer versions.
            #[serde(default, rename = "chat_")] chat: Option<Box<Chat>>,
        },
        AcceptingContactRequest { contact: Box<Contact> },
        ContactRequestRejected {
            contact_request: Box<UserContactRequest>,
            #[serde(default, rename = "contact_")] contact: Option<Box<Contact>>,
        },
        UserContactLink { contact_link: UserContactLink },
        UserContactLinkUpdated { contact_link: UserContactLink },
        UserContactLinkCreated { conn_link_contact: CreatedConnLink },
        UserContactLinkDeleted,

        // ---- groups
        GroupCreated { group_info: Box<GroupInfo> },
        GroupInfo { group_info: Box<GroupInfo> },
        GroupMembers { group: Box<Group> },
        GroupUpdated { to_group: Box<GroupInfo> },
        GroupDeletedUser { group_info: Box<GroupInfo> },
        GroupDeleted { group_info: Box<GroupInfo> },
        SentGroupInvitation { group_info: Box<GroupInfo>, contact: Box<Contact>, member: Box<GroupMember> },
        ReceivedGroupInvitation { group_info: Box<GroupInfo>, #[serde(default)] member_role: String },
        UserAcceptedGroupSent { group_info: Box<GroupInfo>, #[serde(default)] host_contact: Option<Box<Contact>> },
        UserJoinedGroup { group_info: Box<GroupInfo> },
        GroupLinkConnecting { group_info: Box<GroupInfo>, #[serde(default)] host_member: Option<Box<GroupMember>> },
        BusinessLinkConnecting { group_info: Box<GroupInfo>, from_contact: Box<Contact> },
        JoinedGroupMember { group_info: Box<GroupInfo>, member: Box<GroupMember> },
        JoinedGroupMemberConnecting { group_info: Box<GroupInfo>, member: Box<GroupMember> },
        ConnectedToGroupMember { group_info: Box<GroupInfo>, member: Box<GroupMember> },
        MemberAccepted { group_info: Box<GroupInfo>, member: Box<GroupMember> },
        MemberAcceptedByOther { group_info: Box<GroupInfo>, member: Box<GroupMember> },
        GroupMemberUpdated { group_info: Box<GroupInfo>, to_member: Box<GroupMember> },
        MemberRole { group_info: Box<GroupInfo>, member: Box<GroupMember> },
        MembersRoleUser { group_info: Box<GroupInfo>, #[serde(default, deserialize_with = "lenient_vec")] members: Vec<GroupMember> },
        MemberBlockedForAll { group_info: Box<GroupInfo>, member: Box<GroupMember>, #[serde(default)] blocked: bool },
        MembersBlockedForAllUser { group_info: Box<GroupInfo>, #[serde(default, deserialize_with = "lenient_vec")] members: Vec<GroupMember> },
        DeletedMember { group_info: Box<GroupInfo>, deleted_member: Box<GroupMember>, #[serde(default)] with_messages: bool },
        DeletedMemberUser { group_info: Box<GroupInfo>, #[serde(default)] with_messages: bool },
        UserDeletedMembers { group_info: Box<GroupInfo>, #[serde(default, deserialize_with = "lenient_vec")] members: Vec<GroupMember> },
        LeftMember { group_info: Box<GroupInfo>, member: Box<GroupMember> },
        LeftMemberUser { group_info: Box<GroupInfo> },
        GroupLinkCreated { group_info: Box<GroupInfo>, group_link: GroupLink },
        GroupLink { group_info: Box<GroupInfo>, group_link: GroupLink },
        GroupLinkDeleted { group_info: Box<GroupInfo> },
        NewMemberContactReceivedInv { contact: Box<Contact> },

        // ---- files
        RcvFileAccepted { chat_item: Box<AChatItem> },
        RcvFileAcceptedSndCancelled { #[serde(default)] rcv_file_transfer: FileRef },
        RcvFileDescrReady { chat_item: Box<AChatItem> },
        RcvFileStart { chat_item: Box<AChatItem> },
        #[serde(rename = "rcvFileProgressXFTP")]
        RcvFileProgressXftp {
            #[serde(default, rename = "chatItem_")] chat_item: Option<Box<AChatItem>>,
            #[serde(default)] received_size: i64,
            #[serde(default)] total_size: i64,
            #[serde(default)] rcv_file_transfer: FileRef,
        },
        RcvFileComplete { chat_item: Box<AChatItem> },
        RcvFileCancelled { #[serde(default, rename = "chatItem_")] chat_item: Option<Box<AChatItem>>, #[serde(default)] rcv_file_transfer: FileRef },
        RcvFileSndCancelled { chat_item: Box<AChatItem> },
        RcvFileError { #[serde(default, rename = "chatItem_")] chat_item: Option<Box<AChatItem>>, #[serde(default)] rcv_file_transfer: FileRef },
        RcvFileWarning { #[serde(default, rename = "chatItem_")] chat_item: Option<Box<AChatItem>>, #[serde(default)] rcv_file_transfer: FileRef },
        SndFileStart { chat_item: Box<AChatItem> },
        SndFileComplete { chat_item: Box<AChatItem> },
        SndFileRcvCancelled { #[serde(default, rename = "chatItem_")] chat_item: Option<Box<AChatItem>> },
        SndFileCancelled { #[serde(default, rename = "chatItem_")] chat_item: Option<Box<AChatItem>>, #[serde(default)] file_transfer_meta: FileRef },
        #[serde(rename = "sndFileProgressXFTP")]
        SndFileProgressXftp {
            #[serde(default, rename = "chatItem_")] chat_item: Option<Box<AChatItem>>,
            #[serde(default)] file_transfer_meta: FileRef,
            #[serde(default)] sent_size: i64,
            #[serde(default)] total_size: i64,
        },
        #[serde(rename = "sndFileCompleteXFTP")]
        SndFileCompleteXftp { chat_item: Box<AChatItem> },
        SndFileError {
            #[serde(default, rename = "chatItem_")] chat_item: Option<Box<AChatItem>>,
            #[serde(default)] file_transfer_meta: FileRef,
            #[serde(default)] error_message: String,
        },
        SndFileWarning {
            #[serde(default, rename = "chatItem_")] chat_item: Option<Box<AChatItem>>,
            #[serde(default)] file_transfer_meta: FileRef,
            #[serde(default)] error_message: String,
        },

        // ---- calls
        CallInvitation { call_invitation: Box<RcvCallInvitation> },
        CallInvitations { #[serde(default, deserialize_with = "lenient_vec")] call_invitations: Vec<RcvCallInvitation> },
        CallOffer {
            contact: Box<Contact>,
            #[serde(default)] call_type: CallType,
            #[serde(default)] offer: Value,
            #[serde(default)] shared_key: Option<String>,
            #[serde(default)] ask_confirmation: bool,
        },
        CallAnswer { contact: Box<Contact>, #[serde(default)] answer: Value },
        CallExtraInfo { contact: Box<Contact>, #[serde(default)] extra_info: Value },
        CallEnded { contact: Box<Contact> },

        // ---- network and housekeeping
        HostConnected { #[serde(default)] protocol: String, #[serde(default)] transport_host: String },
        HostDisconnected { #[serde(default)] protocol: String, #[serde(default)] transport_host: String },
        SubscriptionStatus {
            #[serde(default)] server: String,
            #[serde(default)] subscription_status: Tagged,
            #[serde(default)] connections: Vec<String>,
        },
        MessageError { #[serde(default)] severity: String, #[serde(default)] error_message: String },
        ConnectionsDiff,
        AgentRcvQueuesDeleted,
        AgentConnsDeleted,
        ServerOperatorConditions,
    }
}

/// The content of an item, changed to carry `text`, as the object an
/// `/_update item` command takes. `item_info` is the JSON of a `chatItemInfo`
/// response; the content is taken from it as received, so that what this
/// program does not model (a link preview, an image) is sent back untouched.
///
/// `markdown` is the core's reading of the new text: the core refuses the
/// whole edit when a mentioned name is not a mention in the text.
pub fn edited_message(item_info: &Value, text: &str, markdown: &ParsedMarkdown) -> Option<Value> {
    let item = item_info.get("result")?.get("chatItem")?.get("chatItem")?;
    let mut content = item.get("content")?.get("msgContent")?.clone();
    content.as_object_mut()?.insert("text".to_owned(), Value::from(text));
    // Mentions still in the text are kept as they were: name -> member id.
    let is_mentioned = |name: &str| {
        markdown.formatted_text.iter().flatten().any(|span| matches!(&span.format, Some(Format::Mention { member_name }) if member_name == name))
    };
    let mentions: serde_json::Map<String, Value> = item
        .get("mentions")
        .and_then(Value::as_object)
        .map(|mentions| {
            mentions
                .iter()
                .filter(|(name, _)| is_mentioned(name))
                .filter_map(|(name, mention)| {
                    let member = mention.get("memberRef")?.get("groupMemberId")?.as_i64()?;
                    Some((name.clone(), Value::from(member)))
                })
                .collect()
        })
        .unwrap_or_default();
    Some(serde_json::json!({ "msgContent": content, "mentions": mentions }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::envelope::{decode, Reply};
    use crate::model::{
        CIContent, CIDeleted, CIDirection, CIFileStatus, CIStatus, ChatInfo, ConnStatus, ConnectionPlan, ContactAddressPlan,
        InvitationLinkPlan, MigrationResult, MsgContent, MsgReaction,
    };

    macro_rules! fixtures {
        ($($name:literal),* $(,)?) => {
            &[$(($name, include_str!(concat!("../../../fixtures/core-7.1.6/", $name, ".json")))),*]
        };
    }

    /// Every recorded response and event of core 7.1.6 that comes in an envelope.
    const ENVELOPES: &[(&str, &str)] = fixtures![
        "active_user", "active_user_none", "check_running", "create_note_item", "create_user", "event_01", "event_02",
        "files_encrypt", "get_chat_notes", "get_chats", "get_chats_after", "get_tags", "invitation", "network", "operators",
        "set_file_paths", "show_address", "start", "stop", "ttl", "users", "version",
        "error_chat_not_started", "error_contact_not_found", "error_invalid_link",
        "event_agent_conns_deleted", "event_agent_rcv_queues_deleted", "event_chat_item_reaction", "event_chat_item_updated",
        "event_chat_items_deleted_marked", "event_chat_items_deleted_moderated", "event_chat_items_statuses_updated",
        "event_connections_diff", "event_contact_connected", "event_contact_connecting", "event_contact_deleted_by_contact",
        "event_contact_updated", "event_error_agent", "event_error_store", "event_group_updated", "event_joined_group_member",
        "event_left_member", "event_member_role", "event_new_chat_items_features", "event_new_chat_items_file",
        "event_new_chat_items_group_event", "event_new_chat_items_group_invitation", "event_new_chat_items_group_mention",
        "event_new_chat_items_quote", "event_new_chat_items_text", "event_rcv_file_complete", "event_rcv_file_descr_ready",
        "event_rcv_file_progress_xftp", "event_rcv_file_start", "event_received_contact_request",
        "event_received_group_invitation", "event_snd_file_complete_xftp", "event_snd_file_progress_xftp",
        "event_subscription_status", "event_user_joined_group",
        "response_accepting_contact_request", "response_address", "response_address_created", "response_address_deleted",
        "response_address_updated", "response_call_invitations", "response_chat_cleared", "response_chat_items_deleted",
        "response_chat_items_deleted_moderated", "response_chat_running", "response_connection_deleted",
        "response_connection_plan_address", "response_connection_plan_invitation", "response_connection_plan_known",
        "response_connection_plan_own", "response_contact_alias_updated", "response_contact_code", "response_contact_deleted",
        "response_contact_info", "response_create_tag", "response_forward", "response_get_chat", "response_get_chat_search",
        "response_get_chats_contact", "response_get_chats_request", "response_group_created", "response_group_deleted_user",
        "response_group_info", "response_group_link", "response_group_link_created", "response_group_link_deleted",
        "response_group_members", "response_group_updated", "response_invitation_incognito", "response_item_info",
        "response_items_read", "response_left_member_user", "response_members_blocked_for_all", "response_members_role_user",
        "response_rcv_file_accepted", "response_reaction", "response_send_file", "response_send_quote", "response_send_text",
        "response_sent_confirmation", "response_sent_group_invitation", "response_sent_invitation", "response_tags_updated",
        "response_update_item", "response_user_accepted_group_sent", "response_user_deleted_members",
        "response_user_privacy_hidden", "response_user_profile_updated", "response_users_hidden", "response_users_two",
        // ---- recorded for the second pass
        "response_get_chat_interleaved", "response_contact_prefs_updated", "response_group_link_created_short",
        "response_group_link_role", "response_group_prefs_updated", "response_address_created_short",
        "response_connection_plan_address_short", "response_new_prepared_chat", "response_connect_prepared",
        "response_network_config", "response_operators", "response_profile_updated", "response_profile_address",
        "response_short_link_address", "response_update_tag", "response_tags_two", "response_member_settings",
        "response_get_chats_request_chat", "error_db_encryption_wrong_key",
        // ---- reports, and the page a chat opens with
        "response_get_chat_reports", "response_get_chat_reports_archived", "response_report_archived",
        "response_reports_archived_all", "response_get_chat_initial",
    ];

    /// Recorded responses the gateway reads as plain JSON, field by field,
    /// because only a few of their fields matter: they have no typed variant
    /// here and must simply stay readable envelopes.
    const RAW: &[(&str, &str)] = fixtures![
        "response_reaction_members", "response_group_member_info", "response_group_member_code", "response_user_servers",
        "response_servers_summary", "response_subs_total", "response_server_test", "response_usage_conditions",
    ];

    #[test]
    fn plain_json_fixtures_are_results_with_a_type() {
        for (name, json) in RAW {
            let envelope: Value = serde_json::from_str(json).unwrap_or_else(|error| panic!("{name}: {error}"));
            assert!(envelope["result"]["type"].is_string(), "{name}");
            assert!(matches!(decode(json), Ok(Reply::Result { .. })), "{name}");
        }
    }

    /// The fixtures that are not envelopes: results of other C functions.
    const BARE: &[&str] = &["migrate_init", "parse_markdown"];

    fn response(name: &str) -> Response {
        let json = ENVELOPES.iter().find(|(n, _)| *n == name).unwrap_or_else(|| panic!("no fixture {name}")).1;
        match decode(json) {
            Ok(Reply::Result { response, .. }) => *response,
            other => panic!("{name}: expected a result, got {other:?}"),
        }
    }

    #[test]
    fn every_recorded_envelope_decodes_completely() {
        for (name, json) in ENVELOPES {
            match decode(json).unwrap_or_else(|error| panic!("{name}: {error}")) {
                Reply::Result { response, .. } => {
                    // No part of a recorded response may fall back to `Unknown`:
                    // that would mean a type here does not match the real core.
                    let shown = format!("{response:?}");
                    assert!(!shown.contains("Unknown(Unknown"), "{name}: partly unknown: {:.300}", shown);
                }
                Reply::Error(error) => {
                    assert!(name.contains("error") || matches!(*name, "active_user_none" | "show_address"), "{name}");
                    assert!(!error.category.is_empty() && !error.tags.is_empty(), "{name}");
                }
            }
        }
    }

    #[test]
    fn the_fixture_list_is_complete() {
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/core-7.1.6");
        let mut missing = Vec::new();
        for entry in std::fs::read_dir(folder).expect("the fixtures folder") {
            let file = entry.expect("a folder entry").file_name().to_string_lossy().into_owned();
            let name = file.trim_end_matches(".json").to_owned();
            let listed = |list: &[(&str, &str)]| list.iter().any(|(n, _)| *n == name);
            if !listed(ENVELOPES) && !listed(RAW) && !BARE.contains(&name.as_str()) {
                missing.push(name);
            }
        }
        assert!(missing.is_empty(), "fixtures without a decode test: {missing:?}");
    }

    #[test]
    fn bare_results_decode() {
        let report: MigrationResult =
            serde_json::from_str(include_str!("../../../fixtures/core-7.1.6/migrate_init.json")).unwrap();
        assert_eq!(report, MigrationResult::Ok);
        let markdown: ParsedMarkdown =
            serde_json::from_str(include_str!("../../../fixtures/core-7.1.6/parse_markdown.json")).unwrap();
        let spans = markdown.formatted_text.unwrap();
        assert_eq!(spans[1].format, Some(Format::Bold));
        assert_eq!(spans[7].format, Some(Format::Mention { member_name: "alice".into() }));
        assert_eq!(spans[9].text, "secret");
    }

    #[test]
    fn users_and_life_cycle() {
        let Response::ActiveUser { user } = response("active_user") else { panic!() };
        assert_eq!((user.user_id, user.profile.display_name.as_str(), user.active_user), (1, "probe", true));
        let Response::UsersList { users } = response("response_users_hidden") else { panic!() };
        assert_eq!(users.len(), 2);
        assert!(users[0].user.view_pwd_hash.is_none() && users[1].user.view_pwd_hash.is_some());
        assert_eq!(users[0].unread_count, 8);
        assert_eq!(response("check_running"), Response::ChatStopped);
        assert_eq!(response("response_chat_running"), Response::ChatRunning);
        assert_eq!(response("start"), Response::ChatStarted);
        assert_eq!(response("files_encrypt"), Response::CmdOk);
        let Response::VersionInfo { version_info } = response("version") else { panic!() };
        assert_eq!(version_info.version, "7.1.6.0");
        assert_eq!(response("ttl"), Response::ChatItemTtl { chat_item_ttl: Some(0) });
        assert!(matches!(response("event_02"), Response::HostConnected { protocol, .. } if protocol == "smp"));
    }

    #[test]
    fn the_chat_list_has_every_kind_of_chat() {
        let Response::ApiChats { chats } = response("get_chats_after") else { panic!() };
        assert!(matches!(&chats[0].chat_info, ChatInfo::ContactConnection { contact_connection }
            if contact_connection.pcc_conn_status == ConnStatus::New && contact_connection.conn_link_inv.is_some()));
        assert!(matches!(&chats[1].chat_info, ChatInfo::Local { note_folder } if note_folder.note_folder_id == 1));
        assert_eq!(chats[1].chat_items.len(), 1);
        assert!(matches!(&chats[2].chat_info, ChatInfo::Direct { contact } if contact.profile.image.is_some()));

        let Response::ApiChats { chats } = response("response_get_chats_request") else { panic!() };
        let ChatInfo::Direct { contact } = &chats[0].chat_info else { panic!() };
        assert_eq!(contact.contact_request_id, Some(1));
        let ChatInfo::Group { group_info, .. } = &chats[1].chat_info else { panic!() };
        assert_eq!((group_info.membership.member_role.as_str(), group_info.group_summary.current_members), ("owner", 2));
        assert_eq!(chats[1].chat_stats.unread_count, 1);
        let ChatInfo::Direct { contact } = &chats[2].chat_info else { panic!() };
        assert_eq!((contact.chat_settings.enable_ntfs.as_str(), contact.chat_settings.favorite), ("mentions", true));
        assert_eq!((contact.chat_tags.as_slice(), contact.chat_item_ttl), (&[1][..], Some(86400)));
        assert!(chats[2].chat_stats.unread_chat);
    }

    #[test]
    fn received_items_carry_text_quote_file_and_sender() {
        let Response::NewChatItems { chat_items } = response("event_new_chat_items_text") else { panic!() };
        let item = &chat_items[0].chat_item;
        assert_eq!(item.chat_dir, CIDirection::DirectRcv);
        assert_eq!(item.meta.item_status, CIStatus::RcvNew);
        assert_eq!(item.content.msg_content().map(MsgContent::text), Some("hello from A"));

        let Response::NewChatItems { chat_items } = response("event_new_chat_items_quote") else { panic!() };
        let quote = chat_items[0].chat_item.quoted_item.as_ref().unwrap();
        assert_eq!((quote.item_id, quote.content.text()), (Some(8), "hello from A"));
        assert!(quote.chat_dir.as_ref().is_some_and(CIDirection::is_sent));
        assert!(chat_items[0].chat_item.formatted_text.is_some());

        let Response::NewChatItems { chat_items } = response("event_new_chat_items_file") else { panic!() };
        let file = chat_items[0].chat_item.file.as_ref().unwrap();
        assert_eq!((file.file_name.as_str(), file.file_size, &file.file_status), ("small.bin", 5000, &CIFileStatus::RcvInvitation));

        let Response::NewChatItems { chat_items } = response("event_new_chat_items_group_mention") else { panic!() };
        let item = &chat_items[0].chat_item;
        assert!(matches!(&item.chat_dir, CIDirection::GroupRcv { group_member } if group_member.member_role == "owner"));
        assert!(item.meta.user_mention && item.mentions.contains_key("b"));

        let Response::NewChatItems { chat_items } = response("event_new_chat_items_group_invitation") else { panic!() };
        assert!(matches!(&chat_items[0].chat_item.content, CIContent::RcvGroupInvitation { group_invitation, .. }
            if group_invitation.status == "pending"));
    }

    #[test]
    fn item_changes() {
        let Response::ChatItemsStatusesUpdated { chat_items } = response("event_chat_items_statuses_updated") else { panic!() };
        assert_eq!(chat_items[0].chat_item.meta.item_status, CIStatus::SndRcvd);
        let Response::ChatItemUpdated { chat_item } = response("event_chat_item_updated") else { panic!() };
        assert!(chat_item.chat_item.meta.item_edited);
        // The same event as core 7.2 writes it.
        let (_, recorded) = ENVELOPES.iter().find(|(name, _)| *name == "event_chat_item_updated").unwrap();
        let renamed = recorded.replacen("\"chatItem\":", "\"chatItemUpdate\":", 1);
        assert_ne!(&renamed, recorded);
        let Ok(Reply::Result { response: as_7_2, .. }) = decode(&renamed) else { panic!() };
        let Response::ChatItemUpdated { chat_item } = *as_7_2 else { panic!("the renamed field was not read") };
        assert!(chat_item.chat_item.meta.item_edited);
        let Response::ChatItemReaction { added, reaction } = response("event_chat_item_reaction") else { panic!() };
        let counts = &reaction.chat_reaction.chat_item.reactions;
        assert!(added && counts[0].reaction == MsgReaction::Emoji { emoji: "👍".into() } && !counts[0].user_reacted);
        let Response::ChatItemsDeleted { chat_item_deletions, by_user, .. } = response("event_chat_items_deleted_marked") else {
            panic!()
        };
        let marked = chat_item_deletions[0].to_chat_item.as_ref().unwrap();
        assert!(!by_user && marked.chat_item.meta.item_deleted == Some(CIDeleted::Deleted));
        let Response::ChatItemsDeleted { chat_item_deletions, .. } = response("event_chat_items_deleted_moderated") else {
            panic!()
        };
        let moderated = chat_item_deletions[0].to_chat_item.as_ref().unwrap();
        assert!(matches!(&moderated.chat_item.meta.item_deleted, Some(CIDeleted::Moderated { by_group_member })
            if by_group_member.local_display_name == "a"));
        let Response::ChatItemInfo { chat_item_info, .. } = response("response_item_info") else { panic!() };
        assert_eq!(chat_item_info.item_versions.len(), 2);
        assert_eq!(chat_item_info.item_versions[1].msg_content.text(), "hello from A");
    }

    #[test]
    fn file_events_carry_the_item_and_its_progress() {
        let Response::RcvFileProgressXftp { chat_item, received_size, total_size, rcv_file_transfer } =
            response("event_rcv_file_progress_xftp")
        else {
            panic!()
        };
        assert_eq!((received_size, total_size, rcv_file_transfer.file_id), (65536, 65536, 1));
        let file = chat_item.unwrap().chat_item.file.unwrap();
        assert!(matches!(file.file_status, CIFileStatus::RcvTransfer { rcv_total: 65536, .. }));
        let source = file.file_source.unwrap();
        assert!(source.file_path == "small.bin" && source.crypto_args.is_some());
        let Response::RcvFileComplete { chat_item } = response("event_rcv_file_complete") else { panic!() };
        assert_eq!(chat_item.chat_item.file.unwrap().file_status, CIFileStatus::RcvComplete);
        let Response::SndFileCompleteXftp { chat_item } = response("event_snd_file_complete_xftp") else { panic!() };
        assert_eq!(chat_item.chat_item.file.unwrap().file_status, CIFileStatus::SndComplete);
        assert!(matches!(response("event_snd_file_progress_xftp"), Response::SndFileProgressXftp { file_transfer_meta, .. }
            if file_transfer_meta.file_id == 1));
    }

    #[test]
    fn connections_plans_and_addresses() {
        let Response::Invitation { conn_link_invitation, connection } = response("invitation") else { panic!() };
        assert!(conn_link_invitation.preferred().starts_with("https://"));
        assert_eq!(connection.pcc_conn_id, 1);
        let Response::Invitation { connection, .. } = response("response_invitation_incognito") else { panic!() };
        assert!(connection.custom_user_profile_id.is_some());
        let Response::ConnectionPlan { connection_plan, conn_link } = response("response_connection_plan_invitation") else {
            panic!()
        };
        assert!(conn_link.conn_full_link.starts_with("simplex:/invitation"));
        assert!(matches!(connection_plan, ConnectionPlan::InvitationLink { invitation_link_plan: InvitationLinkPlan::Ok { .. } }));
        let Response::ConnectionPlan { connection_plan, .. } = response("response_connection_plan_address") else { panic!() };
        let ConnectionPlan::ContactAddress { contact_address_plan: ContactAddressPlan::Ok { contact_link_data } } = connection_plan
        else {
            panic!()
        };
        assert_eq!(contact_link_data.unwrap().profile.display_name, "a");
        assert!(matches!(response("response_connection_plan_known"), Response::ConnectionPlan {
            connection_plan: ConnectionPlan::ContactAddress { contact_address_plan: ContactAddressPlan::Known { .. } }, ..
        }));
        assert!(matches!(response("response_connection_plan_own"), Response::ConnectionPlan {
            connection_plan: ConnectionPlan::ContactAddress { contact_address_plan: ContactAddressPlan::OwnLink }, ..
        }));
        let Response::ReceivedContactRequest { contact_request, chat } = response("event_received_contact_request") else {
            panic!()
        };
        assert_eq!((contact_request.contact_request_id, contact_request.contact_id), (1, Some(4)));
        assert!(chat.is_some());
        let Response::UserContactLink { contact_link } = response("response_address") else { panic!() };
        assert!(contact_link.address_settings.auto_accept.is_none());
        assert!(contact_link.conn_link_contact.conn_short_link.is_some());
        assert_eq!(response("response_address_deleted"), Response::UserContactLinkDeleted);
    }

    #[test]
    fn groups() {
        let Response::GroupMembers { group } = response("response_group_members") else { panic!() };
        assert_eq!((group.members.len(), group.members[0].member_status.as_str()), (1, "connected"));
        let Response::GroupLink { group_link, .. } = response("response_group_link") else { panic!() };
        assert_eq!(group_link.accept_member_role, "member");
        let Response::GroupInfo { group_info } = response("response_group_info") else { panic!() };
        assert_eq!(group_info.group_profile.description.as_deref(), Some("welcome!"));
        assert!(group_info.group_profile.rest.contains_key("groupPreferences"));
        let Response::ReceivedGroupInvitation { group_info, member_role } = response("event_received_group_invitation") else {
            panic!()
        };
        assert_eq!((group_info.membership.member_status.as_str(), member_role.as_str()), ("invited", "member"));
        assert!(matches!(response("event_member_role"), Response::MemberRole { member, .. } if member.member_role == "admin"));
    }

    #[test]
    fn an_edit_keeps_the_content_it_does_not_change() {
        let info: Value = serde_json::from_str(ENVELOPES.iter().find(|(n, _)| *n == "response_item_info").unwrap().1).unwrap();
        assert_eq!(
            edited_message(&info, "new text", &ParsedMarkdown::default()),
            Some(serde_json::json!({"msgContent": {"type": "text", "text": "new text"}, "mentions": {}}))
        );
        let image = serde_json::json!({"result": {"chatItem": {"chatItem": {
            "content": {"type": "sndMsgContent", "msgContent": {"type": "image", "text": "old", "image": "data:x"}},
            "mentions": {"bob": {"memberId": "x", "memberRef": {"groupMemberId": 2, "displayName": "bob"}}, "gone": {"memberId": "y"}}
        }}}});
        assert_eq!(
            edited_message(&image, "new @bob", &markdown(&["bob", "ann"])),
            Some(serde_json::json!({"msgContent": {"type": "image", "text": "new @bob", "image": "data:x"}, "mentions": {"bob": 2}}))
        );
        assert_eq!(edited_message(&serde_json::json!({"result": {}}), "x", &ParsedMarkdown::default()), None);
    }

    /// What the core reads in "*so* @name @name".
    fn markdown(mentions: &[&str]) -> ParsedMarkdown {
        let mentioned = mentions.iter().map(|name| serde_json::json!({"format": {"type": "mention", "memberName": name}, "text": format!("@{name}")}));
        let bold = serde_json::json!({"format": {"type": "bold"}, "text": "so"});
        let spans: Vec<Value> = std::iter::once(bold).chain(mentioned).collect();
        serde_json::from_value(serde_json::json!({ "formattedText": spans })).unwrap()
    }

    // review: responses.rs:240
    #[test]
    fn an_edit_that_takes_a_name_out_takes_its_mention_along() {
        let info = serde_json::json!({"result": {"chatItem": {"chatItem": {
            "content": {"type": "sndMsgContent", "msgContent": {"type": "text", "text": "*so* @bob @ann"}},
            "mentions": {"bob": {"memberId": "x", "memberRef": {"groupMemberId": 2}}, "ann": {"memberId": "y", "memberRef": {"groupMemberId": 3}}}
        }}}});
        let mentions = |names: &[&str]| edited_message(&info, "", &markdown(names)).unwrap()["mentions"].clone();
        assert_eq!(mentions(&["bob", "ann"]), serde_json::json!({"bob": 2, "ann": 3}));
        assert_eq!(mentions(&["ann"]), serde_json::json!({"ann": 3}));
        assert_eq!(mentions(&[]), serde_json::json!({}));
    }
}
