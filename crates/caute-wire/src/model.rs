//! The data model of the core's JSON: users, chats, items, files, members.
//!
//! Only the fields this program reads are declared; the rest is ignored when
//! decoding. Identifiers are required, everything else has a default, so a
//! field the core stops sending does not make a value undecodable. Types that
//! are sent back to the core (`Profile`, `GroupProfile`, settings) also keep
//! the fields they do not declare, so a round trip loses nothing.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::tolerant::{lenient_vec, null_default};

/// A union of which only the tag matters here.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Tagged {
    pub tag: String,
    pub raw: Value,
}

impl<'de> Deserialize<'de> for Tagged {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = Value::deserialize(deserializer)?;
        // Some unions are plain strings in one version and objects in another.
        let tag = match &raw {
            Value::String(tag) => tag.clone(),
            other => other.get("type").and_then(Value::as_str).unwrap_or_default().to_owned(),
        };
        Ok(Self { tag, raw })
    }
}

// ---------------------------------------------------------------- users

/// A profile as it is sent to the core and to contacts.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub full_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub short_descr: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// Preferences, contact link and whatever else the profile carries.
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

impl Profile {
    pub fn named(display_name: &str, full_name: &str) -> Self {
        Self { display_name: display_name.to_owned(), full_name: full_name.to_owned(), ..Self::default() }
    }
}

/// A profile as stored on this device: a [`Profile`] with a local id and alias.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalProfile {
    #[serde(default)]
    pub profile_id: i64,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub full_name: String,
    #[serde(default)]
    pub short_descr: Option<String>,
    #[serde(default)]
    pub image: Option<String>,
    #[serde(default)]
    pub contact_link: Option<String>,
    #[serde(default)]
    pub local_alias: String,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

impl LocalProfile {
    /// The profile without what only this device knows, ready to be changed
    /// and sent back to the core.
    pub fn to_profile(&self) -> Profile {
        let mut rest = self.rest.clone();
        for local_only in ["localBadge", "contactDomainVerified"] {
            rest.remove(local_only);
        }
        if let Some(link) = &self.contact_link {
            rest.insert("contactLink".to_owned(), Value::from(link.as_str()));
        }
        Profile {
            display_name: self.display_name.clone(),
            full_name: self.full_name.clone(),
            short_descr: self.short_descr.clone(),
            image: self.image.clone(),
            rest,
        }
    }
}

/// The stored hash of a hidden profile's password.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
pub struct UserPwdHash {
    #[serde(default)]
    pub hash: String,
    #[serde(default)]
    pub salt: String,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct User {
    pub user_id: i64,
    #[serde(default)]
    pub user_contact_id: i64,
    #[serde(default)]
    pub local_display_name: String,
    #[serde(default)]
    pub profile: LocalProfile,
    #[serde(default)]
    pub active_user: bool,
    #[serde(default)]
    pub active_order: i64,
    /// Present when the profile is hidden.
    #[serde(default)]
    pub view_pwd_hash: Option<UserPwdHash>,
    #[serde(default = "yes")]
    pub show_ntfs: bool,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserInfo {
    pub user: User,
    #[serde(default)]
    pub unread_count: i64,
}

// ---------------------------------------------------------------- chats

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatSettings {
    /// `all`, `mentions` or `none`.
    #[serde(default = "all")]
    pub enable_ntfs: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub send_rcpts: Option<bool>,
    #[serde(default)]
    pub favorite: bool,
}

fn all() -> String {
    "all".to_owned()
}

impl Default for ChatSettings {
    fn default() -> Self {
        Self { enable_ntfs: all(), send_rcpts: None, favorite: false }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatStats {
    #[serde(default)]
    pub unread_count: i64,
    #[serde(default)]
    pub unread_mentions: i64,
    #[serde(default)]
    pub reports_count: i64,
    #[serde(default)]
    pub min_unread_item_id: i64,
    #[serde(default)]
    pub unread_chat: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatTag {
    pub chat_tag_id: i64,
    #[serde(default)]
    pub chat_tag_text: String,
    #[serde(default)]
    pub chat_tag_emoji: Option<String>,
}

/// A link in its long form and, when the server made one, its short form.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatedConnLink {
    #[serde(default)]
    pub conn_full_link: String,
    #[serde(default)]
    pub conn_short_link: Option<String>,
}

impl CreatedConnLink {
    /// The link to show and share: the short one when there is one.
    pub fn preferred(&self) -> &str {
        self.conn_short_link.as_deref().unwrap_or(&self.conn_full_link)
    }
}

tolerant_enum! {
    /// How far a connection has got.
    pub enum ConnStatus {
        New,
        Prepared,
        Joined,
        Requested,
        Accepted,
        SndReady,
        Ready,
        Deleted,
        Failed { #[serde(default)] conn_error: String },
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecurityCode {
    #[serde(default)]
    pub security_code: String,
    #[serde(default)]
    pub verified_at: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Connection {
    pub conn_id: i64,
    #[serde(default)]
    pub agent_conn_id: String,
    pub conn_status: ConnStatus,
    #[serde(default)]
    pub via_group_link: bool,
    /// Set when the connection uses an incognito profile.
    #[serde(default)]
    pub custom_user_profile_id: Option<i64>,
    /// Present when the user verified the security code.
    #[serde(default)]
    pub connection_code: Option<SecurityCode>,
    #[serde(default)]
    pub contact_conn_initiated: bool,
    #[serde(default)]
    pub pq_encryption: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Contact {
    pub contact_id: i64,
    #[serde(default)]
    pub local_display_name: String,
    #[serde(default)]
    pub profile: LocalProfile,
    #[serde(default)]
    pub active_conn: Option<Connection>,
    #[serde(default)]
    pub contact_used: bool,
    /// `active`, `deleted` or `deletedByUser`.
    #[serde(default)]
    pub contact_status: String,
    #[serde(default)]
    pub chat_settings: ChatSettings,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub chat_ts: Option<String>,
    /// Present while the contact was made from a link and not connected yet.
    #[serde(default)]
    pub prepared_contact: Option<Value>,
    /// Present when the contact came from a request to the user's address.
    #[serde(default)]
    pub contact_request_id: Option<i64>,
    #[serde(default)]
    pub contact_group_member_id: Option<i64>,
    #[serde(default, deserialize_with = "null_default")]
    pub chat_tags: Vec<i64>,
    #[serde(default, rename = "chatItemTTL")]
    pub chat_item_ttl: Option<i64>,
    #[serde(default)]
    pub chat_deleted: bool,
}

/// A group's profile. Sent back whole when it is changed.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupProfile {
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub full_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub short_descr: Option<String>,
    /// The welcome message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// Preferences, admission rules and whatever else the profile carries.
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

impl GroupProfile {
    pub fn named(display_name: &str, full_name: &str) -> Self {
        Self { display_name: display_name.to_owned(), full_name: full_name.to_owned(), ..Self::default() }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupMemberSettings {
    #[serde(default = "yes")]
    pub show_messages: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupMember {
    pub group_member_id: i64,
    #[serde(default)]
    pub group_id: i64,
    #[serde(default)]
    pub member_id: String,
    /// `relay`, `observer`, `author`, `member`, `moderator`, `admin`, `owner`.
    #[serde(default)]
    pub member_role: String,
    /// `user`, `invitee`, `host`, `pre`, `post`.
    #[serde(default)]
    pub member_category: String,
    /// `invited`, `connected`, `left`, ... (see the gateway's mapping).
    #[serde(default)]
    pub member_status: String,
    #[serde(default)]
    pub member_settings: Option<GroupMemberSettings>,
    #[serde(default)]
    pub blocked_by_admin: bool,
    #[serde(default)]
    pub local_display_name: String,
    #[serde(default)]
    pub member_profile: LocalProfile,
    #[serde(default)]
    pub member_contact_id: Option<i64>,
    #[serde(default)]
    pub active_conn: Option<Connection>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupSummary {
    #[serde(default)]
    pub current_members: i64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupInfo {
    pub group_id: i64,
    #[serde(default)]
    pub local_display_name: String,
    #[serde(default)]
    pub group_profile: GroupProfile,
    #[serde(default)]
    pub local_alias: String,
    /// The user's own membership.
    pub membership: GroupMember,
    #[serde(default)]
    pub chat_settings: ChatSettings,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub chat_ts: Option<String>,
    #[serde(default, deserialize_with = "null_default")]
    pub chat_tags: Vec<i64>,
    #[serde(default, rename = "chatItemTTL")]
    pub chat_item_ttl: Option<i64>,
    #[serde(default)]
    pub group_summary: GroupSummary,
    /// Present while the group was made from a link and not joined yet.
    #[serde(default)]
    pub prepared_group: Option<Value>,
    #[serde(default)]
    pub business_chat: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteFolder {
    pub note_folder_id: i64,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub chat_ts: String,
    #[serde(default)]
    pub favorite: bool,
    #[serde(default)]
    pub unread: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserContactRequest {
    pub contact_request_id: i64,
    /// The contact the core already made for this request, in newer versions.
    #[serde(default, rename = "contactId_")]
    pub contact_id: Option<i64>,
    #[serde(default)]
    pub local_display_name: String,
    #[serde(default)]
    pub profile: LocalProfile,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingContactConnection {
    pub pcc_conn_id: i64,
    #[serde(default)]
    pub pcc_agent_conn_id: String,
    pub pcc_conn_status: ConnStatus,
    /// The user joined through someone's address (as opposed to a one-time link).
    #[serde(default)]
    pub via_contact_uri: bool,
    #[serde(default)]
    pub group_link_id: Option<String>,
    /// Set when the connection uses an incognito profile.
    #[serde(default)]
    pub custom_user_profile_id: Option<i64>,
    /// The user's own invitation link, while it can still be used.
    #[serde(default)]
    pub conn_link_inv: Option<CreatedConnLink>,
    #[serde(default)]
    pub local_alias: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

tolerant_enum! {
    /// What a chat is, with the entity behind it.
    pub enum ChatInfo {
        Direct { contact: Box<Contact> },
        Group { group_info: Box<GroupInfo>, #[serde(default)] group_chat_scope: Option<Value> },
        Local { note_folder: NoteFolder },
        ContactRequest { contact_request: Box<UserContactRequest> },
        ContactConnection { contact_connection: Box<PendingContactConnection> },
    }
}

/// One row of the chat list, or a chat with a page of its items.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Chat {
    pub chat_info: ChatInfo,
    #[serde(default, deserialize_with = "lenient_vec")]
    pub chat_items: Vec<ChatItem>,
    #[serde(default)]
    pub chat_stats: ChatStats,
}

/// A chat item together with the chat it belongs to.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AChatItem {
    pub chat_info: ChatInfo,
    pub chat_item: ChatItem,
}

// ---------------------------------------------------------------- chat items

tolerant_enum! {
    /// Who an item is from and in what kind of chat.
    pub enum CIDirection {
        DirectSnd,
        DirectRcv,
        GroupSnd,
        GroupRcv { group_member: Box<GroupMember> },
        /// Received in a channel, where the sender is the channel itself.
        ChannelRcv,
        LocalSnd,
        LocalRcv,
    }
}

impl CIDirection {
    pub fn is_sent(&self) -> bool {
        matches!(self, Self::DirectSnd | Self::GroupSnd | Self::LocalSnd)
    }
}

tolerant_enum! {
    /// Delivery state of an item.
    pub enum CIStatus {
        SndNew,
        SndSent,
        SndRcvd,
        SndErrorAuth,
        SndError { #[serde(default)] agent_error: Tagged },
        SndWarning { #[serde(default)] agent_error: Tagged },
        RcvNew,
        RcvRead,
        Invalid { #[serde(default)] text: String },
    }
}

tolerant_enum! {
    /// Why an item is shown as deleted.
    pub enum CIDeleted {
        Deleted,
        Blocked,
        BlockedByAdmin,
        Moderated { by_group_member: Box<GroupMember> },
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CITimed {
    #[serde(default)]
    pub ttl: i64,
    #[serde(default)]
    pub delete_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CIMeta {
    pub item_id: i64,
    #[serde(default)]
    pub item_ts: String,
    /// The item as plain text; the core writes one for every kind of item.
    #[serde(default)]
    pub item_text: String,
    pub item_status: CIStatus,
    #[serde(default)]
    pub item_shared_msg_id: Option<String>,
    #[serde(default)]
    pub item_forwarded: Option<Tagged>,
    #[serde(default)]
    pub item_deleted: Option<CIDeleted>,
    #[serde(default)]
    pub item_edited: bool,
    #[serde(default)]
    pub item_timed: Option<CITimed>,
    #[serde(default)]
    pub item_live: Option<bool>,
    #[serde(default)]
    pub user_mention: bool,
    #[serde(default)]
    pub deletable: bool,
    #[serde(default)]
    pub editable: bool,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
pub struct LinkPreview {
    #[serde(default)]
    pub uri: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub image: String,
}

tolerant_enum! {
    /// The content of a message. A kind this program does not know is
    /// `Unknown`; its JSON still has a `text` to show.
    pub enum MsgContent {
        Text { #[serde(default)] text: String },
        Link { #[serde(default)] text: String, #[serde(default)] preview: LinkPreview },
        Image { #[serde(default)] text: String, #[serde(default)] image: String },
        Video { #[serde(default)] text: String, #[serde(default)] image: String, #[serde(default)] duration: i64 },
        Voice { #[serde(default)] text: String, #[serde(default)] duration: i64 },
        File { #[serde(default)] text: String },
        Report { #[serde(default)] text: String, #[serde(default)] reason: Tagged },
        /// A link to a chat (contact, group or channel) sent as a message.
        Chat { #[serde(default)] text: String },
    }
}

impl MsgContent {
    pub fn text(&self) -> &str {
        match self {
            Self::Text { text }
            | Self::Link { text, .. }
            | Self::Image { text, .. }
            | Self::Video { text, .. }
            | Self::Voice { text, .. }
            | Self::File { text }
            | Self::Report { text, .. }
            | Self::Chat { text } => text,
            Self::Unknown(unknown) => unknown.raw.get("text").and_then(Value::as_str).unwrap_or_default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CIGroupInvitation {
    pub group_id: i64,
    #[serde(default)]
    pub group_member_id: i64,
    #[serde(default)]
    pub local_display_name: String,
    /// `pending`, `accepted`, `rejected` or `expired`.
    #[serde(default)]
    pub status: String,
}

tolerant_enum! {
    /// What an item is: a message, or one of the many things that are shown
    /// in a conversation without being one.
    pub enum CIContent {
        SndMsgContent { msg_content: MsgContent },
        RcvMsgContent { msg_content: MsgContent },
        SndDeleted,
        RcvDeleted,
        SndCall { #[serde(default)] status: String, #[serde(default)] duration: i64 },
        RcvCall { #[serde(default)] status: String, #[serde(default)] duration: i64 },
        RcvIntegrityError,
        RcvDecryptionError,
        RcvMsgError,
        RcvGroupInvitation { group_invitation: CIGroupInvitation, #[serde(default)] member_role: String },
        SndGroupInvitation { group_invitation: CIGroupInvitation, #[serde(default)] member_role: String },
        // The events carry a union of their own (`{"type": "memberLeft"}`,
        // `{"type": "memberRole", "profile": ..., "role": ...}`, ...), kept
        // as JSON: only the mapper that words them looks inside.
        RcvDirectEvent { #[serde(default)] rcv_direct_event: Value },
        RcvGroupEvent { #[serde(default)] rcv_group_event: Value },
        SndGroupEvent { #[serde(default)] snd_group_event: Value },
        RcvConnEvent { #[serde(default)] rcv_conn_event: Value },
        SndConnEvent { #[serde(default)] snd_conn_event: Value },
        /// `enabled` is `{"forUser": bool, "forContact": bool}`; `param` the timer in seconds.
        RcvChatFeature { #[serde(default)] feature: String, #[serde(default)] enabled: Value, #[serde(default)] param: Option<i64> },
        SndChatFeature { #[serde(default)] feature: String, #[serde(default)] enabled: Value, #[serde(default)] param: Option<i64> },
        /// `allowed` is `always`, `yes` or `no`.
        RcvChatPreference { #[serde(default)] feature: String, #[serde(default)] allowed: String, #[serde(default)] param: Option<i64> },
        SndChatPreference { #[serde(default)] feature: String, #[serde(default)] allowed: String, #[serde(default)] param: Option<i64> },
        /// `preference` is `{"enable": "on" | "off"}`.
        RcvGroupFeature {
            #[serde(default)] group_feature: String,
            #[serde(default)] preference: Value,
            #[serde(default)] param: Option<i64>,
            #[serde(default, rename = "memberRole_")] member_role: Option<String>,
        },
        SndGroupFeature {
            #[serde(default)] group_feature: String,
            #[serde(default)] preference: Value,
            #[serde(default)] param: Option<i64>,
            #[serde(default, rename = "memberRole_")] member_role: Option<String>,
        },
        RcvChatFeatureRejected { #[serde(default)] feature: String },
        RcvGroupFeatureRejected { #[serde(default)] group_feature: String },
        SndModerated,
        RcvModerated,
        RcvBlocked,
        /// `e2ee_info` is `{"pqEnabled": bool}` (and `public` for channels).
        #[serde(rename = "sndDirectE2EEInfo")]
        SndDirectE2eeInfo { #[serde(default, rename = "e2eeInfo")] e2ee_info: Value },
        #[serde(rename = "rcvDirectE2EEInfo")]
        RcvDirectE2eeInfo { #[serde(default, rename = "e2eeInfo")] e2ee_info: Value },
        #[serde(rename = "sndGroupE2EEInfo")]
        SndGroupE2eeInfo { #[serde(default, rename = "e2eeInfo")] e2ee_info: Value },
        #[serde(rename = "rcvGroupE2EEInfo")]
        RcvGroupE2eeInfo { #[serde(default, rename = "e2eeInfo")] e2ee_info: Value },
        /// The card at the top of a chat; it has no text of its own.
        ChatBanner,
    }
}

impl CIContent {
    pub fn msg_content(&self) -> Option<&MsgContent> {
        match self {
            Self::SndMsgContent { msg_content } | Self::RcvMsgContent { msg_content } => Some(msg_content),
            _ => None,
        }
    }
}

tolerant_enum! {
    pub enum MsgReaction {
        Emoji { emoji: String },
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CIReactionCount {
    pub reaction: MsgReaction,
    #[serde(default)]
    pub user_reacted: bool,
    #[serde(default)]
    pub total_reacted: i64,
}

tolerant_enum! {
    /// How a run of message text is formatted.
    pub enum Format {
        Bold,
        Italic,
        StrikeThrough,
        Snippet,
        Secret,
        Small,
        Colored { #[serde(default)] color: String },
        Uri,
        HyperLink { #[serde(default)] show_text: Option<String>, #[serde(default)] link_uri: String },
        SimplexLink {
            #[serde(default)] show_text: Option<String>,
            #[serde(default)] link_type: String,
            #[serde(default)] simplex_uri: String,
        },
        Command { #[serde(default)] command_str: String },
        Mention { #[serde(default)] member_name: String },
        Email,
        Phone,
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct FormattedText {
    #[serde(default)]
    pub format: Option<Format>,
    #[serde(default)]
    pub text: String,
}

/// The result of `chat_parse_markdown`.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedMarkdown {
    #[serde(default)]
    pub formatted_text: Option<Vec<FormattedText>>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CIQuote {
    /// Absent when the quoted item's direction is not known.
    #[serde(default)]
    pub chat_dir: Option<CIDirection>,
    #[serde(default)]
    pub item_id: Option<i64>,
    #[serde(default)]
    pub sent_at: String,
    pub content: MsgContent,
    #[serde(default)]
    pub formatted_text: Option<Vec<FormattedText>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CryptoFileArgs {
    pub file_key: String,
    pub file_nonce: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CryptoFile {
    /// Relative to the files folder, or absolute.
    pub file_path: String,
    #[serde(default)]
    pub crypto_args: Option<CryptoFileArgs>,
}

tolerant_enum! {
    /// Why a file transfer failed.
    pub enum FileError {
        Auth,
        Blocked { #[serde(default)] server: String },
        NoFile,
        Relay { #[serde(default)] srv_error: Tagged },
        Other { #[serde(default)] file_error: String },
    }
}

tolerant_enum! {
    /// Where the transfer of an item's file stands.
    pub enum CIFileStatus {
        SndStored,
        SndTransfer { #[serde(default)] snd_progress: i64, #[serde(default)] snd_total: i64 },
        SndCancelled,
        SndComplete,
        SndError { snd_file_error: FileError },
        SndWarning { snd_file_error: FileError },
        RcvInvitation,
        RcvAccepted,
        RcvTransfer { #[serde(default)] rcv_progress: i64, #[serde(default)] rcv_total: i64 },
        RcvAborted,
        RcvComplete,
        RcvCancelled,
        RcvError { rcv_file_error: FileError },
        RcvWarning { rcv_file_error: FileError },
        Invalid { #[serde(default)] text: String },
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CIFile {
    pub file_id: i64,
    #[serde(default)]
    pub file_name: String,
    #[serde(default)]
    pub file_size: i64,
    #[serde(default)]
    pub file_source: Option<CryptoFile>,
    pub file_status: CIFileStatus,
    /// `smp`, `xftp` or `local`.
    #[serde(default)]
    pub file_protocol: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatItem {
    pub chat_dir: CIDirection,
    pub meta: CIMeta,
    pub content: CIContent,
    #[serde(default, deserialize_with = "null_default")]
    pub mentions: BTreeMap<String, Value>,
    #[serde(default)]
    pub formatted_text: Option<Vec<FormattedText>>,
    #[serde(default)]
    pub quoted_item: Option<CIQuote>,
    #[serde(default, deserialize_with = "lenient_vec")]
    pub reactions: Vec<CIReactionCount>,
    #[serde(default)]
    pub file: Option<CIFile>,
}

/// One earlier version of an item's content.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatItemVersion {
    pub msg_content: MsgContent,
    #[serde(default)]
    pub item_version_ts: String,
    #[serde(default)]
    pub created_at: String,
}

/// Delivery of a group message to one member.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemberDeliveryStatus {
    pub group_member_id: i64,
    #[serde(default)]
    pub member_delivery_status: Tagged,
    #[serde(default)]
    pub sent_via_proxy: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatItemInfo {
    /// Newest first.
    #[serde(default, deserialize_with = "lenient_vec")]
    pub item_versions: Vec<ChatItemVersion>,
    #[serde(default, deserialize_with = "lenient_vec")]
    pub member_delivery_statuses: Vec<MemberDeliveryStatus>,
}

/// One deletion: the item as it was, and as it is now when it stays visible.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatItemDeletion {
    pub deleted_chat_item: AChatItem,
    #[serde(default)]
    pub to_chat_item: Option<AChatItem>,
}

/// A reaction someone added or removed, with the item as it is now.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CIReaction {
    pub chat_item: ChatItem,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ACIReaction {
    pub chat_info: ChatInfo,
    pub chat_reaction: CIReaction,
}

// ---------------------------------------------------------------- addresses and links

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoAccept {
    #[serde(default)]
    pub accept_incognito: bool,
}

/// Settings of the user's address. Sent back whole when one of them changes.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddressSettings {
    #[serde(default)]
    pub business_address: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_accept: Option<AutoAccept>,
    /// A message sent to everyone who connects, as message content JSON.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_reply: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserContactLink {
    #[serde(default)]
    pub conn_link_contact: CreatedConnLink,
    #[serde(default)]
    pub address_settings: AddressSettings,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupLink {
    #[serde(default)]
    pub conn_link_contact: CreatedConnLink,
    #[serde(default)]
    pub accept_member_role: String,
}

/// What a short contact link says about its owner.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
pub struct ContactShortLinkData {
    #[serde(default)]
    pub profile: Profile,
    #[serde(default)]
    pub business: bool,
}

/// What a short group link says about the group.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupShortLinkData {
    #[serde(default)]
    pub group_profile: GroupProfile,
}

tolerant_enum! {
    pub enum InvitationLinkPlan {
        Ok { #[serde(default, rename = "contactSLinkData_")] contact_link_data: Option<ContactShortLinkData> },
        OwnLink,
        Connecting { #[serde(default, rename = "contact_")] contact: Option<Box<Contact>> },
        Known { contact: Box<Contact> },
    }
}

tolerant_enum! {
    pub enum ContactAddressPlan {
        Ok { #[serde(default, rename = "contactSLinkData_")] contact_link_data: Option<ContactShortLinkData> },
        OwnLink,
        ConnectingConfirmReconnect,
        ConnectingProhibit { contact: Box<Contact> },
        Known { contact: Box<Contact> },
        ContactViaAddress { contact: Box<Contact> },
    }
}

tolerant_enum! {
    pub enum GroupLinkPlan {
        Ok { #[serde(default, rename = "groupSLinkData_")] group_link_data: Option<GroupShortLinkData> },
        OwnLink { group_info: Box<GroupInfo> },
        ConnectingConfirmReconnect,
        ConnectingProhibit { #[serde(default, rename = "groupInfo_")] group_info: Option<Box<GroupInfo>> },
        Known { group_info: Box<GroupInfo> },
        NoRelays,
        UpdateRequired,
    }
}

tolerant_enum! {
    /// What using a link would do.
    pub enum ConnectionPlan {
        InvitationLink { invitation_link_plan: InvitationLinkPlan },
        ContactAddress { contact_address_plan: ContactAddressPlan },
        GroupLink { group_link_plan: GroupLinkPlan },
        Error { #[serde(default)] chat_error: Value },
    }
}

// ---------------------------------------------------------------- files and calls

/// The part of a file transfer record that events are matched by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileRef {
    #[serde(default)]
    pub file_id: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
pub struct CallType {
    /// `audio` or `video`.
    #[serde(default)]
    pub media: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RcvCallInvitation {
    /// The profile that is called.
    #[serde(default)]
    pub user: Option<User>,
    pub contact: Contact,
    #[serde(default)]
    pub call_type: CallType,
    #[serde(default)]
    pub shared_key: Option<String>,
    #[serde(default, rename = "callUUID")]
    pub call_uuid: String,
    #[serde(default)]
    pub call_ts: String,
}

// ---------------------------------------------------------------- outside the envelope

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpMigration {
    #[serde(default)]
    pub up_name: String,
}

tolerant_enum! {
    /// Why the database schema and the core do not match.
    pub enum MigrationError {
        /// The database is older: these migrations would be applied.
        Upgrade { #[serde(default)] up_migrations: Vec<UpMigration> },
        /// The database is newer: these migrations would be rolled back.
        Downgrade { #[serde(default)] down_migrations: Vec<String> },
        /// The applied migrations are not the ones this core knows.
        #[serde(rename = "migrationError")]
        Mismatch { #[serde(default)] mtr_error: Tagged },
    }
}

tolerant_enum! {
    /// The report of `chat_migrate_init`.
    pub enum MigrationResult {
        Ok,
        InvalidConfirmation,
        ErrorNotADatabase { #[serde(default)] db_file: String },
        ErrorMigration { #[serde(default)] db_file: String, migration_error: MigrationError },
        #[serde(rename = "errorSQL")]
        ErrorSql { #[serde(default)] db_file: String, #[serde(default, rename = "migrationSQLError")] sql_error: String },
        ErrorKeychain,
    }
}

tolerant_enum! {
    /// The result of `chat_encrypt_file` and `chat_write_file`.
    pub enum WriteFileResult {
        Result { crypto_args: CryptoFileArgs },
        Error { #[serde(default)] write_error: String },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn profiles_keep_what_they_do_not_declare() {
        let local: LocalProfile = serde_json::from_value(json!({
            "profileId": 4, "displayName": "b", "fullName": "Bob", "localAlias": "",
            "image": "data:image/jpg;base64,AA", "contactLink": "https://s/a#x",
            "preferences": {"calls": {"allow": "no"}}, "localBadge": {"x": 1}
        }))
        .unwrap();
        let mut profile = local.to_profile();
        profile.full_name = "Robert".into();
        assert_eq!(
            serde_json::to_value(&profile).unwrap(),
            json!({
                "displayName": "b", "fullName": "Robert", "image": "data:image/jpg;base64,AA",
                "contactLink": "https://s/a#x", "preferences": {"calls": {"allow": "no"}}
            })
        );
    }

    #[test]
    fn a_group_profile_round_trips_with_its_preferences() {
        let source = json!({
            "displayName": "team", "fullName": "", "description": "welcome!",
            "groupPreferences": {"files": {"enable": "off"}}, "memberAdmission": {"review": "all"}
        });
        let mut profile: GroupProfile = serde_json::from_value(source.clone()).unwrap();
        assert_eq!(serde_json::to_value(&profile).unwrap(), source);
        profile.description = None;
        assert!(serde_json::to_value(&profile).unwrap().get("description").is_none());
    }

    #[test]
    fn unknown_message_content_still_has_its_text() {
        let content: MsgContent = serde_json::from_value(json!({"type": "poll", "text": "vote", "options": []})).unwrap();
        assert_eq!(content.unknown_tag(), Some("poll"));
        assert_eq!(content.text(), "vote");
    }

    #[test]
    fn a_chat_item_with_unknown_parts_decodes() {
        let item: ChatItem = serde_json::from_value(json!({
            "chatDir": {"type": "satelliteRcv"},
            "meta": {"itemId": 5, "itemStatus": {"type": "rcvTeleported"}, "itemText": "hi"},
            "content": {"type": "rcvHologram", "x": 1},
            "reactions": [{"reaction": {"type": "sticker", "id": 3}, "userReacted": true, "totalReacted": 2}],
            "file": {"fileId": 1, "fileStatus": {"type": "rcvBeamed"}}
        }))
        .unwrap();
        assert_eq!(item.chat_dir.unknown_tag(), Some("satelliteRcv"));
        assert_eq!(item.meta.item_status.unknown_tag(), Some("rcvTeleported"));
        assert_eq!(item.content.unknown_tag(), Some("rcvHologram"));
        assert_eq!(item.reactions[0].reaction.unknown_tag(), Some("sticker"));
        assert_eq!(item.file.unwrap().file_status.unknown_tag(), Some("rcvBeamed"));
    }

    #[test]
    fn migration_reports() {
        let decode = |json: &str| serde_json::from_str::<MigrationResult>(json).unwrap();
        assert_eq!(decode(r#"{"type":"ok"}"#), MigrationResult::Ok);
        assert_eq!(
            decode(r#"{"type":"errorNotADatabase","dbFile":"/d/simplex_v1_chat.db"}"#),
            MigrationResult::ErrorNotADatabase { db_file: "/d/simplex_v1_chat.db".into() }
        );
        let upgrade = decode(
            r#"{"type":"errorMigration","dbFile":"x","migrationError":{"type":"upgrade","upMigrations":[{"upName":"m1","withDown":true}]}}"#,
        );
        let MigrationResult::ErrorMigration { migration_error: MigrationError::Upgrade { up_migrations }, .. } = upgrade else {
            panic!("expected an upgrade")
        };
        assert_eq!(up_migrations[0].up_name, "m1");
        assert!(matches!(decode(r#"{"type":"errorSQL","dbFile":"x","migrationSQLError":"boom"}"#), MigrationResult::ErrorSql { sql_error, .. } if sql_error == "boom"));
        assert_eq!(decode(r#"{"type":"somethingNew"}"#).unknown_tag(), Some("somethingNew"));
    }

    #[test]
    fn tagged_reads_strings_and_objects() {
        let tagged: Tagged = serde_json::from_value(json!("spam")).unwrap();
        assert_eq!(tagged.tag, "spam");
        let tagged: Tagged = serde_json::from_value(json!({"type": "CONN", "connErr": {}})).unwrap();
        assert_eq!(tagged.tag, "CONN");
    }
}
