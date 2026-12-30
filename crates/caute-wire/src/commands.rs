//! Command strings of the chat core.
//!
//! Each function builds one command exactly as the official app does
//! (`CC.cmdString` in its `SimpleXAPI.kt`); the JSON arguments carry the same
//! fields. Functions only format text: nothing is sent from here.

use std::collections::BTreeMap;
use std::fmt;

use serde::Serialize;
use serde_json::{json, Value};

use crate::model::{AddressSettings, ChatSettings, GroupProfile, Profile};

fn on_off(on: bool) -> &'static str {
    if on {
        "on"
    } else {
        "off"
    }
}

fn ids(ids: &[i64]) -> String {
    ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",")
}

fn text(value: &str) -> String {
    Value::from(value).to_string()
}

fn encode<T: Serialize>(value: &T) -> String {
    // Only maps with string keys and plain values are passed in, which
    // serde_json always encodes.
    serde_json::to_string(value).unwrap_or_else(|_| "null".to_owned())
}

/// A password argument: absent when there is none.
fn maybe_password(password: Option<&str>) -> String {
    match password {
        Some(password) if !password.is_empty() => format!(" {}", text(password)),
        _ => String::new(),
    }
}

/// `default` leaves the choice to the chat's own setting.
fn ttl_text(seconds: Option<i64>) -> String {
    seconds.map_or_else(|| "default".to_owned(), |seconds| seconds.to_string())
}

// ---------------------------------------------------------------- references

/// The kinds of chat the core addresses, each with its prefix character.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChatType {
    Direct,
    Group,
    Local,
    ContactRequest,
    ContactConnection,
}

impl ChatType {
    pub fn prefix(self) -> &'static str {
        match self {
            Self::Direct => "@",
            Self::Group => "#",
            Self::Local => "*",
            Self::ContactRequest => "<@",
            Self::ContactConnection => ":",
        }
    }
}

/// A chat as commands name it: `@1`, `#2`, `*1`, `:3`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ChatRef {
    pub kind: ChatType,
    pub id: i64,
}

impl ChatRef {
    pub fn direct(id: i64) -> Self {
        Self { kind: ChatType::Direct, id }
    }

    pub fn group(id: i64) -> Self {
        Self { kind: ChatType::Group, id }
    }

    pub fn local(id: i64) -> Self {
        Self { kind: ChatType::Local, id }
    }

    pub fn connection(id: i64) -> Self {
        Self { kind: ChatType::ContactConnection, id }
    }
}

impl fmt::Display for ChatRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", self.kind.prefix(), self.id)
    }
}

/// Which items of a chat to load.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pagination {
    Last { count: u32 },
    After { item: i64, count: u32 },
    Before { item: i64, count: u32 },
    Around { item: i64, count: u32 },
    /// The page the core picks for opening a chat (around the first unread).
    Initial { count: u32 },
}

impl fmt::Display for Pagination {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Last { count } => write!(f, "count={count}"),
            Self::After { item, count } => write!(f, "after={item} count={count}"),
            Self::Before { item, count } => write!(f, "before={item} count={count}"),
            Self::Around { item, count } => write!(f, "around={item} count={count}"),
            Self::Initial { count } => write!(f, "initial={count}"),
        }
    }
}

// ---------------------------------------------------------------- arguments

/// A local file, with its key when it is stored encrypted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileSource {
    pub file_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crypto_args: Option<FileKey>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileKey {
    pub file_key: String,
    pub file_nonce: String,
}

/// The content of a message to send.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum NewContent {
    Text { text: String },
    /// `image` is a small `data:image/jpg;base64,...` preview.
    Image { text: String, image: String },
    Video { text: String, image: String, duration: u32 },
    Voice { text: String, duration: u32 },
    File { text: String },
    Report { text: String, reason: String },
}

/// One message of a `/_send` or `/_create` command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComposedMessage {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_source: Option<FileSource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quoted_item_id: Option<i64>,
    pub msg_content: NewContent,
    /// Names used in the text and the group members they stand for.
    pub mentions: BTreeMap<String, i64>,
}

impl ComposedMessage {
    pub fn text(text: impl Into<String>) -> Self {
        Self::new(NewContent::Text { text: text.into() })
    }

    pub fn new(msg_content: NewContent) -> Self {
        Self { file_source: None, quoted_item_id: None, msg_content, mentions: BTreeMap::new() }
    }
}

/// How to delete chat items.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ItemDeleteMode {
    /// From this device only.
    Internal,
    /// On this device, leaving a "deleted" mark.
    InternalMark,
    /// For every recipient.
    Broadcast,
}

impl ItemDeleteMode {
    fn word(self) -> &'static str {
        match self {
            Self::Internal => "internal",
            Self::InternalMark => "internalMark",
            Self::Broadcast => "broadcast",
        }
    }
}

/// How to delete a chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChatDeleteMode {
    /// The chat and the connection behind it.
    Full { notify: bool },
    /// The connection; the conversation is kept.
    Entity { notify: bool },
    /// The conversation only.
    Messages,
}

impl fmt::Display for ChatDeleteMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Full { notify } => write!(f, "full notify={}", on_off(*notify)),
            Self::Entity { notify } => write!(f, "entity notify={}", on_off(*notify)),
            Self::Messages => f.write_str("messages"),
        }
    }
}

// ---------------------------------------------------------------- users

pub fn show_active_user() -> String {
    "/u".to_owned()
}

pub fn list_users() -> String {
    "/users".to_owned()
}

pub fn create_active_user(profile: &Profile) -> String {
    format!("/_create user {}", json!({ "profile": profile, "pastTimestamp": false }))
}

pub fn set_active_user(user: i64, view_password: Option<&str>) -> String {
    format!("/_user {user}{}", maybe_password(view_password))
}

pub fn hide_user(user: i64, view_password: &str) -> String {
    format!("/_hide user {user} {}", text(view_password))
}

pub fn unhide_user(user: i64, view_password: &str) -> String {
    format!("/_unhide user {user} {}", text(view_password))
}

pub fn mute_user(user: i64) -> String {
    format!("/_mute user {user}")
}

pub fn unmute_user(user: i64) -> String {
    format!("/_unmute user {user}")
}

pub fn delete_user(user: i64, delete_queues: bool, view_password: Option<&str>) -> String {
    format!("/_delete user {user} del_smp={}{}", on_off(delete_queues), maybe_password(view_password))
}

pub fn update_profile(user: i64, profile: &Profile) -> String {
    format!("/_profile {user} {}", encode(profile))
}

// ---------------------------------------------------------------- life cycle

pub fn start_chat(main_app: bool) -> String {
    format!("/_start main={}", on_off(main_app))
}

pub fn check_chat_running() -> String {
    "/_check running".to_owned()
}

pub fn stop_chat() -> String {
    "/_stop".to_owned()
}

pub fn set_file_paths(files: &str, temp: &str, assets: &str, remote_hosts: &str) -> String {
    let paths = json!({
        "appFilesFolder": files,
        "appTempFolder": temp,
        "appAssetsFolder": assets,
        "appRemoteHostsFolder": remote_hosts,
    });
    format!("/set file paths {paths}")
}

pub fn set_encrypt_local_files(enable: bool) -> String {
    format!("/_files_encrypt {}", on_off(enable))
}

/// `config` is the `NetCfg` object of the official app.
pub fn set_network_config(config: &Value) -> String {
    format!("/_network {config}")
}

pub fn get_network_config() -> String {
    "/network".to_owned()
}

pub fn show_version() -> String {
    "/version".to_owned()
}

// ---------------------------------------------------------------- chats

pub fn get_chats(user: i64) -> String {
    format!("/_get chats {user} pcc=on")
}

/// The chats that changed after `timestamp` (RFC 3339), oldest change first,
/// at most `count` of each kind; pending connections are left out.
pub fn get_chats_after(user: i64, timestamp: &str, count: u32) -> String {
    format!("/_get chats {user} pcc=off after={timestamp} count={count}")
}

pub fn get_chat_tags(user: i64) -> String {
    format!("/_get tags {user}")
}

pub fn get_chat(chat: ChatRef, pagination: Pagination, search: &str) -> String {
    let search = if search.is_empty() { String::new() } else { format!(" search={search}") };
    format!("/_get chat {chat} {pagination}{search}")
}

/// The reports of a group: the core keeps them apart from the conversation
/// and returns them only when asked by content.
pub fn get_chat_reports(group: i64, pagination: Pagination) -> String {
    format!("/_get chat #{group} content=report {pagination}")
}

/// Archives every report of a group that waits for the user.
pub fn archive_reports(group: i64) -> String {
    format!("/_archive reports #{group}")
}

/// Archives chosen reports: `InternalMark` for the user, `Broadcast` for all moderators.
pub fn delete_reports(group: i64, items: &[i64], mode: ItemDeleteMode) -> String {
    format!("/_delete reports #{group} {} {}", ids(items), mode.word())
}

pub fn get_chat_item_info(chat: ChatRef, item: i64) -> String {
    format!("/_get item info {chat} {item}")
}

pub fn chat_read(chat: ChatRef) -> String {
    format!("/_read chat {chat}")
}

pub fn chat_items_read(chat: ChatRef, items: &[i64]) -> String {
    format!("/_read chat items {chat} {}", ids(items))
}

pub fn chat_unread(chat: ChatRef, unread: bool) -> String {
    format!("/_unread chat {chat} {}", on_off(unread))
}

pub fn set_chat_settings(chat: ChatRef, settings: &ChatSettings) -> String {
    format!("/_settings {chat} {}", encode(settings))
}

pub fn set_chat_tags(chat: ChatRef, tags: &[i64]) -> String {
    format!("/_tags {chat} {}", ids(tags))
}

pub fn create_chat_tag(emoji: Option<&str>, name: &str) -> String {
    let tag = match emoji {
        Some(emoji) => json!({ "emoji": emoji, "text": name }),
        None => json!({ "text": name }),
    };
    format!("/_create tag {tag}")
}

pub fn delete_chat_tag(tag: i64) -> String {
    format!("/_delete tag {tag}")
}

pub fn clear_chat(chat: ChatRef) -> String {
    format!("/_clear chat {chat}")
}

pub fn delete_chat(chat: ChatRef, mode: ChatDeleteMode) -> String {
    format!("/_delete {chat} {mode}")
}

/// Sets the profile-wide lifetime of messages; `None` keeps them for ever.
pub fn set_chat_item_ttl(user: i64, seconds: Option<i64>) -> String {
    // The official app sends 0 for "never" here; `default` is only for one chat.
    format!("/_ttl {user} {}", seconds.unwrap_or(0))
}

pub fn get_chat_item_ttl(user: i64) -> String {
    format!("/_ttl {user}")
}

/// Sets the lifetime of one chat's messages; `None` follows the profile's setting.
pub fn set_chat_ttl(user: i64, chat: ChatRef, seconds: Option<i64>) -> String {
    format!("/_ttl {user} {chat} {}", ttl_text(seconds))
}

// ---------------------------------------------------------------- messages

pub fn send_messages(chat: ChatRef, live: bool, ttl: Option<i64>, messages: &[ComposedMessage]) -> String {
    format!("/_send {chat} live={} ttl={} sign=off json {}", on_off(live), ttl_text(ttl), encode(&messages))
}

/// Adds items to a notes folder; nothing is sent anywhere.
pub fn create_chat_items(note_folder: i64, messages: &[ComposedMessage]) -> String {
    format!("/_create *{note_folder} json {}", encode(&messages))
}

/// `message` is the JSON object `{"msgContent": ..., "mentions": {...}}`.
pub fn update_chat_item(chat: ChatRef, item: i64, live: bool, message: &Value) -> String {
    format!("/_update item {chat} {item} live={} json {message}", on_off(live))
}

pub fn delete_chat_items(chat: ChatRef, items: &[i64], mode: ItemDeleteMode) -> String {
    format!("/_delete item {chat} {} {}", ids(items), mode.word())
}

pub fn delete_member_chat_items(group: i64, items: &[i64]) -> String {
    format!("/_delete member item #{group} {}", ids(items))
}

pub fn chat_item_reaction(chat: ChatRef, item: i64, add: bool, emoji: &str) -> String {
    format!("/_reaction {chat} {item} {} {}", on_off(add), json!({ "type": "emoji", "emoji": emoji }))
}

/// What forwarding these items would send: answered with `forwardPlan`.
pub fn plan_forward_chat_items(from: ChatRef, items: &[i64]) -> String {
    format!("/_forward plan {from} {}", ids(items))
}

pub fn forward_chat_items(to: ChatRef, from: ChatRef, items: &[i64], ttl: Option<i64>) -> String {
    format!("/_forward {to} {from} {} ttl={}", ids(items), ttl_text(ttl))
}

/// `reason` is one of `spam`, `illegal`, `community`, `profile`, `other`.
pub fn report_message(group: i64, item: i64, reason: &str, report_text: &str) -> String {
    format!("/_report #{group} {item} reason={reason} {report_text}")
}

// ---------------------------------------------------------------- files

pub fn receive_file(file: i64, approved_relays: bool, encrypt: bool, inline: Option<bool>) -> String {
    let inline = inline.map_or_else(String::new, |inline| format!(" inline={}", on_off(inline)));
    format!("/freceive {file} approved_relays={} encrypt={}{inline}", on_off(approved_relays), on_off(encrypt))
}

pub fn cancel_file(file: i64) -> String {
    format!("/fcancel {file}")
}

// ---------------------------------------------------------------- connections

/// Creates a one-time invitation link.
pub fn add_contact(user: i64, incognito: bool) -> String {
    format!("/_connect {user} incognito={}", on_off(incognito))
}

pub fn connect_plan(user: i64, link: &str) -> String {
    format!("/_connect plan {user} {link}")
}

/// Connects through a link; both forms come from the plan's `connLink`.
pub fn connect(user: i64, incognito: bool, full_link: &str, short_link: Option<&str>) -> String {
    format!("/_connect {user} incognito={} {full_link} {}", on_off(incognito), short_link.unwrap_or_default())
}

/// Creates the chat of a contact before connecting, from a plan's link data.
pub fn prepare_contact(user: i64, full_link: &str, short_link: Option<&str>, link_data: &Value) -> String {
    format!("/_prepare contact {user} {} {link_data}", link_text(full_link, short_link))
}

/// Creates the chat of a group before joining, from a plan's link data.
pub fn prepare_group(user: i64, full_link: &str, short_link: Option<&str>, direct: bool, link_data: &Value) -> String {
    format!("/_prepare group {user} {} direct={} {link_data}", link_text(full_link, short_link), on_off(direct))
}

pub fn connect_prepared_contact(contact: i64, incognito: bool, message: Option<&str>) -> String {
    format!("/_connect contact @{contact} incognito={}{}", on_off(incognito), maybe_text_content(message))
}

/// Connects to a contact known only by the address in its profile (a
/// "contact card", such as the preset "Ask SimpleX Team").
pub fn connect_contact_via_address(user: i64, incognito: bool, contact: i64) -> String {
    format!("/_connect contact {user} incognito={} {contact}", on_off(incognito))
}

pub fn connect_prepared_group(group: i64, incognito: bool, message: Option<&str>) -> String {
    format!("/_connect group #{group} incognito={}{}", on_off(incognito), maybe_text_content(message))
}

fn link_text(full_link: &str, short_link: Option<&str>) -> String {
    match short_link {
        Some(short) => format!("{full_link} {short}"),
        None => full_link.to_owned(),
    }
}

fn maybe_text_content(message: Option<&str>) -> String {
    match message {
        Some(message) if !message.is_empty() => format!(" json {}", json!({ "type": "text", "text": message })),
        _ => String::new(),
    }
}

pub fn accept_contact(request: i64, incognito: bool) -> String {
    format!("/_accept incognito={} {request}", on_off(incognito))
}

pub fn reject_contact(request: i64) -> String {
    format!("/_reject {request}")
}

pub fn create_address(user: i64) -> String {
    format!("/_address {user}")
}

pub fn show_address(user: i64) -> String {
    format!("/_show_address {user}")
}

pub fn delete_address(user: i64) -> String {
    format!("/_delete_address {user}")
}

pub fn set_address_settings(user: i64, settings: &AddressSettings) -> String {
    format!("/_address_settings {user} {}", encode(settings))
}

// ---------------------------------------------------------------- contacts

pub fn contact_info(contact: i64) -> String {
    format!("/_info @{contact}")
}

pub fn set_contact_alias(contact: i64, alias: &str) -> String {
    format!("/_set alias @{contact} {}", alias.trim())
}

pub fn get_contact_code(contact: i64) -> String {
    format!("/_get code @{contact}")
}

/// Without a code the verification mark is cleared.
pub fn verify_contact(contact: i64, code: Option<&str>) -> String {
    match code {
        Some(code) => format!("/_verify code @{contact} {code}"),
        None => format!("/_verify code @{contact}"),
    }
}

// ---------------------------------------------------------------- groups

pub fn new_group(user: i64, incognito: bool, profile: &GroupProfile) -> String {
    format!("/_group {user} incognito={} {}", on_off(incognito), encode(profile))
}

pub fn group_info(group: i64) -> String {
    format!("/_info #{group}")
}

pub fn list_members(group: i64) -> String {
    format!("/_members #{group}")
}

pub fn add_member(group: i64, contact: i64, role: &str) -> String {
    format!("/_add #{group} {contact} {role}")
}

pub fn remove_members(group: i64, members: &[i64], with_messages: bool) -> String {
    format!("/_remove #{group} {} messages={}", ids(members), on_off(with_messages))
}

pub fn members_role(group: i64, members: &[i64], role: &str) -> String {
    format!("/_member role #{group} {} {role}", ids(members))
}

pub fn block_members_for_all(group: i64, members: &[i64], blocked: bool) -> String {
    format!("/_block #{group} {} blocked={}", ids(members), on_off(blocked))
}

pub fn join_group(group: i64) -> String {
    format!("/_join #{group}")
}

pub fn leave_group(group: i64) -> String {
    format!("/_leave #{group}")
}

pub fn update_group_profile(group: i64, profile: &GroupProfile) -> String {
    format!("/_group_profile #{group} {}", encode(profile))
}

pub fn create_group_link(group: i64, role: &str) -> String {
    format!("/_create link #{group} {role}")
}

pub fn get_group_link(group: i64) -> String {
    format!("/_get link #{group}")
}

pub fn delete_group_link(group: i64) -> String {
    format!("/_delete link #{group}")
}

// ---------------------------------------------------------------- calls

/// The `/_call` commands. Nothing sends them yet; they are here so the call
/// implementation needs no change in this crate.
pub mod call {
    use serde_json::Value;

    pub fn get_invitations() -> String {
        "/_call get".to_owned()
    }

    /// `call_type` is `{"media": "audio" | "video", "capabilities": {"encryption": bool}}`.
    pub fn invite(contact: i64, call_type: &Value) -> String {
        format!("/_call invite @{contact} {call_type}")
    }

    pub fn reject(contact: i64) -> String {
        format!("/_call reject @{contact}")
    }

    pub fn offer(contact: i64, offer: &Value) -> String {
        format!("/_call offer @{contact} {offer}")
    }

    pub fn answer(contact: i64, answer: &Value) -> String {
        format!("/_call answer @{contact} {answer}")
    }

    pub fn extra_info(contact: i64, extra_info: &Value) -> String {
        format!("/_call extra @{contact} {extra_info}")
    }

    pub fn end(contact: i64) -> String {
        format!("/_call end @{contact}")
    }

    /// `status` is one of `connecting`, `connected`, `disconnected`, `failed`.
    pub fn status(contact: i64, status: &str) -> String {
        format!("/_call status @{contact} {status}")
    }
}
// ---------------------------------------------------------------- preferences, members, tags

pub fn set_contact_prefs(contact: i64, preferences: &Value) -> String {
    format!("/_set prefs @{contact} {preferences}")
}

/// `/_group_profile` with the profile as JSON kept as the core gave it.
pub fn update_group_profile_json(group: i64, profile: &Value) -> String {
    format!("/_group_profile #{group} {profile}")
}

pub fn reaction_members(user: i64, group: i64, item: i64, emoji: &str) -> String {
    format!("/_reaction members {user} #{group} {item} {}", json!({ "type": "emoji", "emoji": emoji }))
}

/// Shows or hides a member's messages for the user only.
pub fn member_settings(group: i64, member: i64, show_messages: bool) -> String {
    format!("/_member settings #{group} {member} {}", json!({ "showMessages": show_messages }))
}

pub fn group_member_info(group: i64, member: i64) -> String {
    format!("/_info #{group} {member}")
}

pub fn get_group_member_code(group: i64, member: i64) -> String {
    format!("/_get code #{group} {member}")
}

pub fn verify_group_member(group: i64, member: i64, code: Option<&str>) -> String {
    match code {
        Some(code) => format!("/_verify code #{group} {member} {code}"),
        None => format!("/_verify code #{group} {member}"),
    }
}

pub fn create_member_contact(group: i64, member: i64) -> String {
    format!("/_create member contact #{group} {member}")
}

pub fn invite_member_contact(contact: i64, message: Option<&str>) -> String {
    format!("/_invite member contact @{contact}{}", maybe_text_content(message))
}

pub fn group_link_member_role(group: i64, role: &str) -> String {
    format!("/_set link role #{group} {role}")
}

pub fn update_chat_tag(tag: i64, emoji: Option<&str>, name: &str) -> String {
    format!("/_update tag {tag} {}", json!({ "emoji": emoji, "text": name }))
}

pub fn reorder_chat_tags(tags: &[i64]) -> String {
    format!("/_reorder tags {}", ids(tags))
}

// ---------------------------------------------------------------- network and servers

pub fn reconnect_all_servers() -> String {
    "/reconnect".to_owned()
}

pub fn get_server_operators() -> String {
    "/_operators".to_owned()
}

pub fn set_server_operators(operators: &Value) -> String {
    format!("/_operators {operators}")
}

pub fn get_usage_conditions() -> String {
    "/_conditions".to_owned()
}

pub fn accept_conditions(conditions: i64, operators: &[i64]) -> String {
    format!("/_accept_conditions {conditions} {}", ids(operators))
}

pub fn get_user_servers(user: i64) -> String {
    format!("/_servers {user}")
}

pub fn set_user_servers(user: i64, servers: &Value) -> String {
    format!("/_servers {user} {servers}")
}

pub fn validate_servers(user: i64, servers: &Value) -> String {
    format!("/_validate_servers {user} {servers}")
}

pub fn test_server(user: i64, server: &str) -> String {
    format!("/_server test {user} {server}")
}

pub fn get_servers_summary(user: i64) -> String {
    format!("/get servers summary {user}")
}

pub fn get_subs_total(user: i64) -> String {
    format!("/get subs total {user}")
}

pub fn reset_servers_stats() -> String {
    "/reset servers stats".to_owned()
}

// ---------------------------------------------------------------- database, privacy, own profile

/// Re-encrypts the database; an empty key means "not encrypted".
pub fn storage_encryption(current_key: &str, new_key: &str) -> String {
    format!("/_db encryption {}", json!({ "currentKey": current_key, "newKey": new_key }))
}

/// Deletes the databases and the files of the chat; the chat must be stopped.
pub fn delete_storage() -> String {
    "/_db delete".to_owned()
}

pub fn export_archive(archive_path: &str) -> String {
    format!("/_db export {}", json!({ "archivePath": archive_path }))
}

pub fn import_archive(archive_path: &str) -> String {
    format!("/_db import {}", json!({ "archivePath": archive_path }))
}

pub fn set_contact_receipts(user: i64, enable: bool, clear_overrides: bool) -> String {
    format!("/_set receipts contacts {user} {} clear_overrides={}", on_off(enable), on_off(clear_overrides))
}

pub fn set_group_receipts(user: i64, enable: bool, clear_overrides: bool) -> String {
    format!("/_set receipts groups {user} {} clear_overrides={}", on_off(enable), on_off(clear_overrides))
}

pub fn set_auto_accept_member_contacts(user: i64, enable: bool) -> String {
    format!("/_set accept member contacts {user} {}", on_off(enable))
}

/// `/_profile` with the profile as JSON kept as the core gave it.
pub fn update_profile_json(user: i64, profile: &Value) -> String {
    format!("/_profile {user} {profile}")
}

pub fn set_profile_address(user: i64, on: bool) -> String {
    format!("/_profile_address {user} {}", on_off(on))
}

pub fn add_address_short_link(user: i64) -> String {
    format!("/_short_link_address {user}")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Splits a command at its JSON argument, so the fixed part is compared as
    /// text and the JSON by value (the official app pretty-prints its JSON).
    fn split_json(command: &str) -> (String, Value) {
        let at = command.find(['{', '[']).expect("the command carries JSON");
        (command[..at].to_owned(), serde_json::from_str(&command[at..]).expect("valid JSON"))
    }

    #[test]
    fn chat_references_use_the_prefix_of_their_kind() {
        assert_eq!(ChatRef::direct(7).to_string(), "@7");
        assert_eq!(ChatRef::group(8).to_string(), "#8");
        assert_eq!(ChatRef::local(1).to_string(), "*1");
        assert_eq!(ChatRef::connection(3).to_string(), ":3");
        assert_eq!(ChatRef { kind: ChatType::ContactRequest, id: 4 }.to_string(), "<@4");
    }

    #[test]
    fn pagination_matches_the_official_app() {
        assert_eq!(Pagination::Last { count: 50 }.to_string(), "count=50");
        assert_eq!(Pagination::After { item: 9, count: 5 }.to_string(), "after=9 count=5");
        assert_eq!(Pagination::Before { item: 9, count: 5 }.to_string(), "before=9 count=5");
        assert_eq!(Pagination::Around { item: 9, count: 5 }.to_string(), "around=9 count=5");
        assert_eq!(Pagination::Initial { count: 100 }.to_string(), "initial=100");
    }

    #[test]
    fn user_commands() {
        assert_eq!(show_active_user(), "/u");
        assert_eq!(list_users(), "/users");
        let profile = Profile::named("alice", "Alice A");
        let (head, body) = split_json(&create_active_user(&profile));
        assert_eq!(head, "/_create user ");
        assert_eq!(body, json!({"profile": {"displayName": "alice", "fullName": "Alice A"}, "pastTimestamp": false}));
        assert_eq!(set_active_user(2, None), "/_user 2");
        assert_eq!(set_active_user(2, Some("")), "/_user 2");
        assert_eq!(set_active_user(2, Some("p w\"d")), "/_user 2 \"p w\\\"d\"");
        assert_eq!(hide_user(2, "pw"), "/_hide user 2 \"pw\"");
        assert_eq!(unhide_user(2, "pw"), "/_unhide user 2 \"pw\"");
        assert_eq!(mute_user(2), "/_mute user 2");
        assert_eq!(unmute_user(2), "/_unmute user 2");
        assert_eq!(delete_user(2, true, None), "/_delete user 2 del_smp=on");
        assert_eq!(delete_user(2, false, Some("pw")), "/_delete user 2 del_smp=off \"pw\"");
        let (head, body) = split_json(&update_profile(1, &profile));
        assert_eq!(head, "/_profile 1 ");
        assert_eq!(body["displayName"], "alice");
    }

    #[test]
    fn life_cycle_commands() {
        assert_eq!(start_chat(true), "/_start main=on");
        assert_eq!(check_chat_running(), "/_check running");
        assert_eq!(stop_chat(), "/_stop");
        let (head, body) = split_json(&set_file_paths("/d/files", "/d/tmp", "/d/assets", "/d/rh"));
        assert_eq!(head, "/set file paths ");
        assert_eq!(
            body,
            json!({"appFilesFolder": "/d/files", "appTempFolder": "/d/tmp", "appAssetsFolder": "/d/assets", "appRemoteHostsFolder": "/d/rh"})
        );
        assert_eq!(set_encrypt_local_files(true), "/_files_encrypt on");
        assert_eq!(set_encrypt_local_files(false), "/_files_encrypt off");
        assert_eq!(set_network_config(&json!({"socksProxy": ":9050"})), "/_network {\"socksProxy\":\":9050\"}");
        assert_eq!(get_network_config(), "/network");
        assert_eq!(show_version(), "/version");
    }

    #[test]
    fn chat_commands() {
        let chat = ChatRef::direct(3);
        assert_eq!(get_chats(1), "/_get chats 1 pcc=on");
        assert_eq!(get_chats_after(1, "2026-12-21T14:17:26Z", 50), "/_get chats 1 pcc=off after=2026-12-21T14:17:26Z count=50");
        assert_eq!(get_chat_tags(1), "/_get tags 1");
        assert_eq!(get_chat(chat, Pagination::Last { count: 20 }, ""), "/_get chat @3 count=20");
        assert_eq!(
            get_chat(ChatRef::group(2), Pagination::Before { item: 40, count: 20 }, "two words"),
            "/_get chat #2 before=40 count=20 search=two words"
        );
        assert_eq!(get_chat_item_info(chat, 8), "/_get item info @3 8");
        assert_eq!(chat_read(chat), "/_read chat @3");
        assert_eq!(chat_items_read(chat, &[8, 9]), "/_read chat items @3 8,9");
        assert_eq!(chat_unread(chat, true), "/_unread chat @3 on");
        let settings = ChatSettings { enable_ntfs: "mentions".into(), send_rcpts: None, favorite: true };
        let (head, body) = split_json(&set_chat_settings(chat, &settings));
        assert_eq!(head, "/_settings @3 ");
        assert_eq!(body, json!({"enableNtfs": "mentions", "favorite": true}));
        assert_eq!(set_chat_tags(chat, &[1, 4]), "/_tags @3 1,4");
        assert_eq!(set_chat_tags(chat, &[]), "/_tags @3 ");
        assert_eq!(split_json(&create_chat_tag(Some("🙂"), "friends")), ("/_create tag ".to_owned(), json!({"emoji": "🙂", "text": "friends"})));
        assert_eq!(split_json(&create_chat_tag(None, "work")).1, json!({"text": "work"}));
        assert_eq!(delete_chat_tag(4), "/_delete tag 4");
        assert_eq!(clear_chat(chat), "/_clear chat @3");
        assert_eq!(delete_chat(chat, ChatDeleteMode::Full { notify: true }), "/_delete @3 full notify=on");
        assert_eq!(delete_chat(chat, ChatDeleteMode::Entity { notify: false }), "/_delete @3 entity notify=off");
        assert_eq!(delete_chat(ChatRef::connection(6), ChatDeleteMode::Messages), "/_delete :6 messages");
        assert_eq!(set_chat_item_ttl(1, Some(86400)), "/_ttl 1 86400");
        assert_eq!(set_chat_item_ttl(1, None), "/_ttl 1 0");
        assert_eq!(get_chat_item_ttl(1), "/_ttl 1");
        assert_eq!(set_chat_ttl(1, chat, Some(3600)), "/_ttl 1 @3 3600");
        assert_eq!(set_chat_ttl(1, chat, None), "/_ttl 1 @3 default");
    }

    #[test]
    fn sending_carries_quote_file_mentions_and_ttl() {
        let (head, body) = split_json(&send_messages(ChatRef::direct(3), false, None, &[ComposedMessage::text("hi")]));
        assert_eq!(head, "/_send @3 live=off ttl=default sign=off json ");
        assert_eq!(body, json!([{"msgContent": {"type": "text", "text": "hi"}, "mentions": {}}]));

        let mut message = ComposedMessage::new(NewContent::File { text: "see".into() });
        message.quoted_item_id = Some(8);
        message.file_source = Some(FileSource {
            file_path: "a.pdf".into(),
            crypto_args: Some(FileKey { file_key: "k".into(), file_nonce: "n".into() }),
        });
        message.mentions.insert("bob".into(), 2);
        let (head, body) = split_json(&send_messages(ChatRef::group(1), false, Some(30), &[message]));
        assert_eq!(head, "/_send #1 live=off ttl=30 sign=off json ");
        assert_eq!(
            body,
            json!([{
                "fileSource": {"filePath": "a.pdf", "cryptoArgs": {"fileKey": "k", "fileNonce": "n"}},
                "quotedItemId": 8,
                "msgContent": {"type": "file", "text": "see"},
                "mentions": {"bob": 2}
            }])
        );

        let image = ComposedMessage::new(NewContent::Image { text: String::new(), image: "data:image/jpg;base64,AA".into() });
        assert_eq!(
            split_json(&create_chat_items(1, &[image])),
            ("/_create *1 json ".to_owned(), json!([{"msgContent": {"type": "image", "text": "", "image": "data:image/jpg;base64,AA"}, "mentions": {}}]))
        );
        let voice = serde_json::to_value(NewContent::Voice { text: String::new(), duration: 4 }).unwrap();
        assert_eq!(voice, json!({"type": "voice", "text": "", "duration": 4}));
        let video = serde_json::to_value(NewContent::Video { text: "v".into(), image: "i".into(), duration: 9 }).unwrap();
        assert_eq!(video, json!({"type": "video", "text": "v", "image": "i", "duration": 9}));
    }

    #[test]
    fn message_commands() {
        let chat = ChatRef::direct(3);
        let message = json!({"msgContent": {"type": "text", "text": "new"}, "mentions": {}});
        let (head, body) = split_json(&update_chat_item(chat, 8, false, &message));
        assert_eq!(head, "/_update item @3 8 live=off json ");
        assert_eq!(body, message);
        assert_eq!(delete_chat_items(chat, &[10], ItemDeleteMode::Broadcast), "/_delete item @3 10 broadcast");
        assert_eq!(delete_chat_items(chat, &[1, 2], ItemDeleteMode::Internal), "/_delete item @3 1,2 internal");
        assert_eq!(delete_chat_items(chat, &[1], ItemDeleteMode::InternalMark), "/_delete item @3 1 internalMark");
        assert_eq!(delete_member_chat_items(1, &[28, 29]), "/_delete member item #1 28,29");
        let (head, body) = split_json(&chat_item_reaction(chat, 8, true, "👍"));
        assert_eq!(head, "/_reaction @3 8 on ");
        assert_eq!(body, json!({"type": "emoji", "emoji": "👍"}));
        assert!(chat_item_reaction(chat, 8, false, "👍").starts_with("/_reaction @3 8 off "));
        assert_eq!(plan_forward_chat_items(ChatRef::group(1), &[27, 28]), "/_forward plan #1 27,28");
        assert_eq!(forward_chat_items(chat, ChatRef::group(1), &[27, 28], None), "/_forward @3 #1 27,28 ttl=default");
        assert_eq!(forward_chat_items(ChatRef::local(1), chat, &[5], Some(60)), "/_forward *1 @3 5 ttl=60");
        assert_eq!(report_message(1, 5, "spam", "bad link"), "/_report #1 5 reason=spam bad link");
    }

    #[test]
    fn file_commands() {
        assert_eq!(receive_file(4, true, true, None), "/freceive 4 approved_relays=on encrypt=on");
        assert_eq!(receive_file(4, false, false, Some(true)), "/freceive 4 approved_relays=off encrypt=off inline=on");
        assert_eq!(cancel_file(4), "/fcancel 4");
    }

    #[test]
    fn connection_commands() {
        assert_eq!(add_contact(1, false), "/_connect 1 incognito=off");
        assert_eq!(add_contact(1, true), "/_connect 1 incognito=on");
        assert_eq!(connect_plan(1, "https://smp.example/i#abc"), "/_connect plan 1 https://smp.example/i#abc");
        assert_eq!(
            connect(1, false, "simplex:/invitation#/?v=1", Some("https://s/i#x")),
            "/_connect 1 incognito=off simplex:/invitation#/?v=1 https://s/i#x"
        );
        // The official app leaves a trailing space when there is no short link.
        assert_eq!(connect(1, true, "simplex:/contact#/?v=1", None), "/_connect 1 incognito=on simplex:/contact#/?v=1 ");
        let data = json!({"profile": {"displayName": "a", "fullName": ""}, "business": false});
        assert_eq!(
            split_json(&prepare_contact(1, "simplex:/contact#/?v=1", Some("https://s/a#x"), &data)),
            ("/_prepare contact 1 simplex:/contact#/?v=1 https://s/a#x ".to_owned(), data.clone())
        );
        assert_eq!(
            split_json(&prepare_group(1, "simplex:/contact#/?v=1", None, true, &data)).0,
            "/_prepare group 1 simplex:/contact#/?v=1 direct=on "
        );
        assert_eq!(connect_prepared_contact(5, false, None), "/_connect contact @5 incognito=off");
        assert_eq!(connect_contact_via_address(1, true, 5), "/_connect contact 1 incognito=on 5");
        // SimpleXAPI.kt: ApiGetChat with a content tag, ApiArchiveReceivedReports, ApiDeleteReceivedReports.
        assert_eq!(get_chat_reports(2, Pagination::Last { count: 50 }), "/_get chat #2 content=report count=50");
        assert_eq!(archive_reports(2), "/_archive reports #2");
        assert_eq!(delete_reports(2, &[30, 31], ItemDeleteMode::InternalMark), "/_delete reports #2 30,31 internalMark");
        assert_eq!(
            split_json(&connect_prepared_contact(5, true, Some("hello"))),
            ("/_connect contact @5 incognito=on json ".to_owned(), json!({"type": "text", "text": "hello"}))
        );
        assert_eq!(connect_prepared_group(6, false, Some("")), "/_connect group #6 incognito=off");
        assert_eq!(accept_contact(9, false), "/_accept incognito=off 9");
        assert_eq!(reject_contact(9), "/_reject 9");
        assert_eq!(create_address(1), "/_address 1");
        assert_eq!(show_address(1), "/_show_address 1");
        assert_eq!(delete_address(1), "/_delete_address 1");
        let mut settings = AddressSettings::default();
        assert_eq!(split_json(&set_address_settings(1, &settings)), ("/_address_settings 1 ".to_owned(), json!({"businessAddress": false})));
        settings.auto_accept = Some(crate::model::AutoAccept { accept_incognito: false });
        assert_eq!(
            split_json(&set_address_settings(1, &settings)).1,
            json!({"businessAddress": false, "autoAccept": {"acceptIncognito": false}})
        );
    }

    #[test]
    fn contact_commands() {
        assert_eq!(contact_info(3), "/_info @3");
        assert_eq!(set_contact_alias(3, " Bobby "), "/_set alias @3 Bobby");
        assert_eq!(set_contact_alias(3, ""), "/_set alias @3 ");
        assert_eq!(get_contact_code(3), "/_get code @3");
        assert_eq!(verify_contact(3, Some("123 456")), "/_verify code @3 123 456");
        assert_eq!(verify_contact(3, None), "/_verify code @3");
    }

    #[test]
    fn group_commands() {
        let profile = GroupProfile::named("team", "");
        let (head, body) = split_json(&new_group(1, false, &profile));
        assert_eq!(head, "/_group 1 incognito=off ");
        assert_eq!(body, json!({"displayName": "team", "fullName": ""}));
        assert_eq!(group_info(1), "/_info #1");
        assert_eq!(list_members(1), "/_members #1");
        assert_eq!(add_member(1, 3, "member"), "/_add #1 3 member");
        assert_eq!(remove_members(1, &[2, 5], false), "/_remove #1 2,5 messages=off");
        assert_eq!(members_role(1, &[2], "admin"), "/_member role #1 2 admin");
        assert_eq!(block_members_for_all(1, &[2, 3], true), "/_block #1 2,3 blocked=on");
        assert_eq!(join_group(1), "/_join #1");
        assert_eq!(leave_group(1), "/_leave #1");
        assert_eq!(split_json(&update_group_profile(1, &profile)).0, "/_group_profile #1 ");
        assert_eq!(create_group_link(1, "member"), "/_create link #1 member");
        assert_eq!(get_group_link(1), "/_get link #1");
        assert_eq!(delete_group_link(1), "/_delete link #1");
    }

    #[test]
    fn call_commands() {
        let call_type = json!({"media": "audio", "capabilities": {"encryption": true}});
        assert_eq!(call::get_invitations(), "/_call get");
        assert_eq!(split_json(&call::invite(3, &call_type)), ("/_call invite @3 ".to_owned(), call_type));
        assert_eq!(call::reject(3), "/_call reject @3");
        assert!(call::offer(3, &json!({})).starts_with("/_call offer @3 {"));
        assert!(call::answer(3, &json!({})).starts_with("/_call answer @3 {"));
        assert!(call::extra_info(3, &json!({})).starts_with("/_call extra @3 {"));
        assert_eq!(call::end(3), "/_call end @3");
        assert_eq!(call::status(3, "connected"), "/_call status @3 connected");
    }

    #[test]
    fn commands_added_after_the_first_pass_match_the_official_app() {
        // Each string is the `cmdString` of the same command in SimpleXAPI.kt,
        // and each was accepted by core 7.1.6 on scratch data.
        let (head, body) = split_json(&set_contact_prefs(3, &json!({"timedMessages": {"allow": "yes", "ttl": 3600}})));
        assert_eq!((head.as_str(), &body["timedMessages"]["ttl"]), ("/_set prefs @3 ", &json!(3600)));
        assert_eq!(split_json(&update_group_profile_json(1, &json!({"displayName": "team"}))).0, "/_group_profile #1 ");
        let (head, body) = split_json(&reaction_members(1, 2, 28, "👍"));
        assert_eq!((head.as_str(), body), ("/_reaction members 1 #2 28 ", json!({"type": "emoji", "emoji": "👍"})));
        assert_eq!(member_settings(1, 2, false), r#"/_member settings #1 2 {"showMessages":false}"#);
        assert_eq!(group_member_info(1, 2), "/_info #1 2");
        assert_eq!(get_group_member_code(1, 2), "/_get code #1 2");
        assert_eq!(verify_group_member(1, 2, Some("123 456")), "/_verify code #1 2 123 456");
        assert_eq!(verify_group_member(1, 2, None), "/_verify code #1 2");
        assert_eq!(create_member_contact(1, 2), "/_create member contact #1 2");
        assert_eq!(invite_member_contact(5, None), "/_invite member contact @5");
        let (head, body) = split_json(&invite_member_contact(5, Some("hi")));
        assert_eq!((head.as_str(), body), ("/_invite member contact @5 json ", json!({"type": "text", "text": "hi"})));
        assert_eq!(group_link_member_role(1, "observer"), "/_set link role #1 observer");
        let (head, body) = split_json(&update_chat_tag(1, None, "job"));
        assert_eq!((head.as_str(), body), ("/_update tag 1 ", json!({"emoji": null, "text": "job"})));
        assert_eq!(reorder_chat_tags(&[2, 1]), "/_reorder tags 2,1");

        assert_eq!(reconnect_all_servers(), "/reconnect");
        assert_eq!(get_server_operators(), "/_operators");
        assert_eq!(split_json(&set_server_operators(&json!([{"operatorId": 1}]))).0, "/_operators ");
        assert_eq!(get_usage_conditions(), "/_conditions");
        assert_eq!(accept_conditions(2, &[1, 2]), "/_accept_conditions 2 1,2");
        assert_eq!(get_user_servers(1), "/_servers 1");
        assert_eq!(split_json(&set_user_servers(1, &json!([]))).0, "/_servers 1 ");
        assert_eq!(split_json(&validate_servers(1, &json!([]))).0, "/_validate_servers 1 ");
        assert_eq!(test_server(1, "smp://abc=@host"), "/_server test 1 smp://abc=@host");
        assert_eq!(get_servers_summary(1), "/get servers summary 1");
        assert_eq!(get_subs_total(1), "/get subs total 1");
        assert_eq!(reset_servers_stats(), "/reset servers stats");

        let (head, body) = split_json(&storage_encryption("", "new"));
        assert_eq!((head.as_str(), body), ("/_db encryption ", json!({"currentKey": "", "newKey": "new"})));
        let (head, body) = split_json(&export_archive("/tmp/a.zip"));
        assert_eq!((head.as_str(), body), ("/_db export ", json!({"archivePath": "/tmp/a.zip"})));
        assert_eq!(split_json(&import_archive("/tmp/a.zip")).0, "/_db import ");
        assert_eq!(set_contact_receipts(1, false, true), "/_set receipts contacts 1 off clear_overrides=on");
        assert_eq!(set_group_receipts(1, true, false), "/_set receipts groups 1 on clear_overrides=off");
        assert_eq!(set_auto_accept_member_contacts(1, true), "/_set accept member contacts 1 on");
        assert_eq!(split_json(&update_profile_json(1, &json!({"displayName": "a"}))).0, "/_profile 1 ");
        assert_eq!(set_profile_address(1, true), "/_profile_address 1 on");
        assert_eq!(add_address_short_link(1), "/_short_link_address 1");
    }
}
