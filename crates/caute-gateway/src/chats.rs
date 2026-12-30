//! The chat list and the messages of a chat.

use caute_application::ports::{ChatOpening, ChatRepository, MessageDetails, OpeningPage, Page};
use caute_application::{AppError, Result};
use caute_domain::{Chat, ChatRef, Message, MessageId, NotificationMode, ProfileId, Tag, TagId};
use caute_wire::commands::{self, ChatDeleteMode, Pagination};
use caute_wire::model as wire;
use caute_wire::responses::Response;

use crate::gateway::{addressable, conversation, CoreGateway};
use crate::map;
use crate::session::unexpected;

fn pagination(page: Page) -> Pagination {
    match page {
        Page::Latest { count } => Pagination::Last { count },
        Page::Before { id, count } => Pagination::Before { item: id.0, count },
        Page::After { id, count } => Pagination::After { item: id.0, count },
        Page::Around { id, count } => Pagination::Around { item: id.0, count },
    }
}

fn ids(messages: &[MessageId]) -> Vec<i64> {
    messages.iter().map(|id| id.0).collect()
}

impl CoreGateway {
    fn page(&self, chat: ChatRef, pagination: Pagination, search: &str) -> Result<Vec<Message>> {
        let target = match chat {
            // The core keeps a request as a contact chat, which may hold the
            // message the request came with.
            ChatRef::Request(request) => match self.request_contact(request) {
                Some(contact) => commands::ChatRef::direct(contact),
                None => return Ok(Vec::new()),
            },
            _ => conversation(chat)?,
        };
        let command = commands::get_chat(target, pagination, search);
        match self.request(&command)? {
            Response::ApiChat { chat, .. } => Ok(map::message::messages(&chat.chat_items, &map::chat::peer_name(&chat.chat_info))),
            other => Err(unexpected(&command, &other)),
        }
    }

    /// The settings of a chat as the core has them now.
    fn chat_settings(&self, chat: ChatRef) -> Result<wire::ChatSettings> {
        let command = match chat {
            ChatRef::Direct(contact) => commands::contact_info(contact.0),
            ChatRef::Group(group) => commands::group_info(group.0),
            _ => return Err(AppError::Unsupported("This setting for this kind of chat".to_owned())),
        };
        match self.request(&command)? {
            Response::ContactInfo { contact, .. } => Ok(contact.chat_settings),
            Response::GroupInfo { group_info } => Ok(group_info.chat_settings),
            other => Err(unexpected(&command, &other)),
        }
    }

    fn change_settings(&self, chat: ChatRef, change: impl FnOnce(&mut wire::ChatSettings)) -> Result<()> {
        let mut settings = self.chat_settings(chat)?;
        change(&mut settings);
        self.perform(&commands::set_chat_settings(addressable(chat)?, &settings))
    }
}

/// The opening page from the core's answer: the items around the first
/// unread one, the counters with its id, and how many items come after those
/// returned.
fn opening_page(chat: &wire::Chat, nav_info: Option<&serde_json::Value>, count: u32) -> OpeningPage {
    let messages = map::message::messages(&chat.chat_items, &map::chat::peer_name(&chat.chat_info));
    // The counters name the first unread item; when they do not (an older
    // core), the first unread among the returned ones is it.
    let named = MessageId(chat.chat_stats.min_unread_item_id);
    let first_unread = messages
        .iter()
        .find(|m| m.id == named && chat.chat_stats.unread_count > 0)
        .or_else(|| messages.iter().find(|m| m.is_unread()))
        .map(|m| m.id);
    let older = match first_unread {
        Some(first) => messages.iter().take_while(|m| m.id != first).count(),
        None => messages.len(),
    };
    let newer = nav_info.and_then(|info| info["afterTotal"].as_u64()).unwrap_or(0);
    OpeningPage {
        first_unread,
        newer: u32::try_from(newer).unwrap_or(u32::MAX),
        // The core returns up to `count` items before the first unread one
        // (or `count` in all without one): fewer means there are no more.
        reached_start: (older as u32) < count,
        messages,
    }
}

impl ChatOpening for CoreGateway {
    fn opening(&self, chat: ChatRef, count: u32) -> Result<OpeningPage> {
        let target = conversation(chat)?;
        opening(count, |pagination| {
            let command = commands::get_chat(target, pagination, "");
            match self.request(&command)? {
                Response::ApiChat { chat, nav_info } => Ok((*chat, nav_info)),
                other => Err(unexpected(&command, &other)),
            }
        })
    }
}

/// A chat with a page of its items and, with some pages, what comes after them.
type ChatPage = (wire::Chat, Option<serde_json::Value>);

/// The first unread item, when the page the core chose does not show it with
/// what comes before it. The core opens a chat around the last item the user
/// has seen or sent, and unread ones can be older than that (the user
/// forwarded something into the chat without opening it).
fn first_unread_off_page(chat: &wire::Chat, count: u32) -> Option<i64> {
    let first = chat.chat_stats.min_unread_item_id;
    if chat.chat_stats.unread_count == 0 || first == 0 {
        return None;
    }
    let shown = match chat.chat_items.iter().position(|item| item.meta.item_id == first) {
        Some(at) => at >= count as usize || chat.chat_items[at..].iter().all(|item| item.meta.item_status == wire::CIStatus::RcvNew),
        None => false,
    };
    (!shown).then_some(first)
}

/// The page a chat opens with; `ask` puts one question to the core.
fn opening(count: u32, ask: impl Fn(Pagination) -> Result<ChatPage>) -> Result<OpeningPage> {
    let (mut chat, mut nav_info) = ask(Pagination::Initial { count })?;
    if let Some(item) = first_unread_off_page(&chat, count) {
        (chat, nav_info) = ask(Pagination::Around { item, count })?;
    }
    Ok(opening_page(&chat, nav_info.as_ref(), count))
}

impl ChatRepository for CoreGateway {
    fn chats(&self, profile: ProfileId) -> Result<Vec<Chat>> {
        let command = commands::get_chats(profile.0);
        match self.request(&command)? {
            Response::ApiChats { chats } => {
                self.remember_requests(&chats);
                let chats: Vec<Chat> = chats.iter().filter_map(map::chat::chat).collect();
                self.remember_shown(&chats);
                Ok(chats)
            }
            other => Err(unexpected(&command, &other)),
        }
    }

    fn tags(&self, profile: ProfileId) -> Result<Vec<Tag>> {
        let command = commands::get_chat_tags(profile.0);
        match self.request(&command)? {
            Response::ChatTags { user_tags } => Ok(user_tags.iter().map(map::chat::tag).collect()),
            other => Err(unexpected(&command, &other)),
        }
    }

    fn messages(&self, chat: ChatRef, page: Page) -> Result<Vec<Message>> {
        self.page(chat, pagination(page), "")
    }

    fn search(&self, chat: ChatRef, text: &str, count: u32) -> Result<Vec<Message>> {
        self.page(chat, Pagination::Last { count }, text.trim())
    }

    fn details(&self, chat: ChatRef, message: MessageId) -> Result<MessageDetails> {
        let command = commands::get_chat_item_info(conversation(chat)?, message.0);
        let (item, info) = match self.request(&command)? {
            Response::ChatItemInfo { chat_item, chat_item_info } => (chat_item, chat_item_info),
            other => return Err(unexpected(&command, &other)),
        };
        // Deliveries name members by id; the names come from the member list.
        let members = match chat {
            ChatRef::Group(group) if !info.member_delivery_statuses.is_empty() => {
                match self.request(&commands::list_members(group.0)) {
                    Ok(Response::GroupMembers { group }) => group.members,
                    _ => Vec::new(),
                }
            }
            _ => Vec::new(),
        };
        let name = |id: i64| members.iter().find(|member| member.group_member_id == id).map(map::group::member_name);
        Ok(map::people::message_details(&item.chat_item, &info, &name))
    }

    fn mark_read(&self, chat: ChatRef) -> Result<()> {
        self.perform(&commands::chat_read(conversation(chat)?))
    }

    fn mark_messages_read(&self, chat: ChatRef, messages: &[MessageId]) -> Result<()> {
        if messages.is_empty() {
            return Ok(());
        }
        self.perform(&commands::chat_items_read(conversation(chat)?, &ids(messages)))
    }

    fn mark_unread(&self, chat: ChatRef, unread: bool) -> Result<()> {
        self.perform(&commands::chat_unread(addressable(chat)?, unread))
    }

    fn set_favorite(&self, chat: ChatRef, favorite: bool) -> Result<()> {
        self.change_settings(chat, |settings| settings.favorite = favorite)
    }

    fn set_notifications(&self, chat: ChatRef, mode: NotificationMode) -> Result<()> {
        self.change_settings(chat, |settings| settings.enable_ntfs = map::chat::notification_word(mode).to_owned())
    }

    fn set_tags(&self, chat: ChatRef, tags: &[TagId]) -> Result<()> {
        let tags: Vec<i64> = tags.iter().map(|tag| tag.0).collect();
        self.perform(&commands::set_chat_tags(addressable(chat)?, &tags))
    }

    fn create_tag(&self, emoji: Option<&str>, text: &str) -> Result<Vec<Tag>> {
        let command = commands::create_chat_tag(emoji, text);
        match self.request(&command)? {
            Response::ChatTags { user_tags } => Ok(user_tags.iter().map(map::chat::tag).collect()),
            other => Err(unexpected(&command, &other)),
        }
    }

    fn delete_tag(&self, tag: TagId) -> Result<()> {
        self.perform(&commands::delete_chat_tag(tag.0))
    }

    fn clear(&self, chat: ChatRef) -> Result<()> {
        self.perform(&commands::clear_chat(conversation(chat)?))
    }

    fn delete(&self, chat: ChatRef, notify: bool) -> Result<()> {
        match chat {
            ChatRef::Notes(_) => Err(AppError::NotAllowed("The notes cannot be deleted, only cleared.".to_owned())),
            // Deleting a request is declining it.
            ChatRef::Request(request) => self.perform(&commands::reject_contact(request)),
            _ => self.perform(&commands::delete_chat(addressable(chat)?, ChatDeleteMode::Full { notify })),
        }
    }

    fn set_message_lifetime(&self, profile: ProfileId, chat: Option<ChatRef>, seconds: Option<u64>) -> Result<()> {
        // 0 is the core's "never" for both the profile and one chat.
        let seconds = i64::try_from(seconds.unwrap_or(0)).unwrap_or(i64::MAX);
        let command = match chat {
            None => commands::set_chat_item_ttl(profile.0, Some(seconds)),
            Some(chat) => commands::set_chat_ttl(profile.0, addressable(chat)?, Some(seconds)),
        };
        self.perform(&command)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chat_with_unread_messages_opens_around_the_first_of_them() {
        use crate::map::fixtures::{fixture, response};
        // Recorded with 201 unread messages (the recording keeps a few items
        // around the first unread one, id 13).
        let Response::ApiChat { chat, nav_info } = response(fixture!("response_get_chat_initial")) else { panic!("not a chat") };
        let page = opening_page(&chat, nav_info.as_ref(), 50);
        assert_eq!(page.first_unread, Some(MessageId(13)));
        assert_eq!(page.newer, 150);
        assert!(page.reached_start, "fewer than a page before the first unread: nothing older is left");
        let first = page.messages.iter().position(|m| m.id == MessageId(13)).unwrap();
        assert!(page.messages[..first].iter().all(|m| !m.is_unread()) && page.messages[first..].iter().all(Message::is_unread));
        assert!(!opening_page(&chat, nav_info.as_ref(), 2).reached_start);
        // A page recorded without `initial=` says nothing about what comes
        // after it: it is taken to reach the end, and the first unread
        // message is looked for among its own.
        let Response::ApiChat { chat, nav_info } = response(fixture!("response_get_chat")) else { panic!("not a chat") };
        let page = opening_page(&chat, nav_info.as_ref(), 50);
        assert_eq!(page.newer, 0);
        assert_eq!(page.first_unread, page.messages.iter().find(|m| m.is_unread()).map(|m| m.id));
        // Nothing unread: no line, the newest page.
        let mut read = (*chat).clone();
        for item in &mut read.chat_items {
            item.meta.item_status = wire::CIStatus::RcvRead;
        }
        assert_eq!(opening_page(&read, None, 50).first_unread, None);
        assert_eq!(Pagination::Initial { count: 50 }.to_string(), "initial=50");
    }

    /// The core on a chat with these item states (`v`iewed, `n`ew), ids from
    /// 1: `getDirectChatInitial_` and `getDirectChatAround'` of core 7.0.4.
    fn core(states: &str) -> impl Fn(Pagination) -> Result<ChatPage> + '_ {
        use crate::map::fixtures::{fixture, response};
        let Response::ApiChat { chat, .. } = response(fixture!("response_get_chat_initial")) else { panic!("not a chat") };
        move |pagination| {
            let of = |state: char| states.chars().enumerate().filter(move |(_, s)| *s == state).map(|(at, _)| at);
            let first_unread = of('n').next();
            let last = states.len() - 1;
            let (from, to) = match (pagination, first_unread) {
                (Pagination::Initial { count }, None) => ((last + 1).saturating_sub(count as usize), last),
                (Pagination::Initial { count }, Some(first)) => {
                    let pivot = of('v').last().unwrap_or(first);
                    (pivot.saturating_sub(count as usize), (pivot + count as usize).min(last))
                }
                (Pagination::Around { item, count }, _) => {
                    let pivot = item as usize - 1;
                    (pivot.saturating_sub(count as usize), (pivot + count as usize).min(last))
                }
                (other, _) => panic!("not an opening page: {other}"),
            };
            let mut chat = (*chat).clone();
            let item = chat.chat_items[0].clone();
            chat.chat_items = (from..=to)
                .map(|at| {
                    let mut item = item.clone();
                    item.meta.item_id = at as i64 + 1;
                    item.meta.item_status = if states.as_bytes()[at] == b'n' { wire::CIStatus::RcvNew } else { wire::CIStatus::RcvRead };
                    item
                })
                .collect();
            chat.chat_stats.unread_count = of('n').count() as i64;
            chat.chat_stats.min_unread_item_id = first_unread.map_or(0, |at| at as i64 + 1);
            Ok((chat, Some(serde_json::json!({"afterUnread": 0, "afterTotal": last - to}))))
        }
    }

    // review F9
    #[test]
    fn unread_messages_before_the_last_viewed_one_are_on_the_opening_page() {
        let open = |read: usize, unread: usize, after: &str| {
            let states = format!("{}{}{after}", "v".repeat(read), "n".repeat(unread));
            let page = opening(50, core(&states)).unwrap();
            let ids = page.messages.iter().map(|m| m.id.0).collect::<Vec<_>>();
            (page.first_unread.map(|id| id.0), ids[0], ids[ids.len() - 1], page.newer, page.reached_start)
        };
        // 200 read, 80 unread, then one the user forwarded into the chat.
        assert_eq!(open(200, 80, "v"), (Some(201), 151, 251, 30, false));
        // The first unread one is on the core's page, but not what is before it.
        assert_eq!(open(200, 30, "v"), (Some(201), 151, 231, 0, false));
        assert_eq!(open(10, 30, "v"), (Some(11), 1, 41, 0, true));
        // Nothing viewed after the first unread one: the core's page is it.
        assert_eq!(open(200, 80, ""), (Some(201), 150, 250, 30, false));
        assert_eq!(open(0, 80, ""), (Some(1), 1, 51, 29, true));
        assert_eq!(open(200, 0, ""), (None, 151, 200, 0, false));
    }

    #[test]
    fn pages_become_the_cores_pagination() {
        assert_eq!(pagination(Page::Latest { count: 50 }).to_string(), "count=50");
        assert_eq!(pagination(Page::Before { id: MessageId(9), count: 50 }).to_string(), "before=9 count=50");
        assert_eq!(pagination(Page::After { id: MessageId(9), count: 5 }).to_string(), "after=9 count=5");
        assert_eq!(pagination(Page::Around { id: MessageId(9), count: 5 }).to_string(), "around=9 count=5");
    }
}
