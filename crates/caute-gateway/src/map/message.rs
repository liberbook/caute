//! Chat items as domain messages.

use caute_domain::{
    Content, Deletion, Delivery, Message, MessageId, Quote, Reaction, ReactionCount, Sender, Timestamp,
};
use caute_wire::model as wire;

use super::{event_text, file, group, text, time};

/// The author shown for a quoted message the user wrote. The domain's quote
/// has only a name, so the user's own messages need one too.
pub const OWN_QUOTE_AUTHOR: &str = "you";

/// The card at the top of a conversation is an item for the core, but it is
/// not something that was said or happened; it is not shown as a message.
pub fn is_shown(item: &wire::ChatItem) -> bool {
    !matches!(item.content, wire::CIContent::ChatBanner)
}

/// The items of one chat as messages, oldest first. `peer` is the name of the
/// other side of a direct chat (it names the author of quotes).
pub fn messages(items: &[wire::ChatItem], peer: &str) -> Vec<Message> {
    let mut messages: Vec<Message> = items.iter().filter(|item| is_shown(item)).map(|item| message(item, peer)).collect();
    // The core's own order, whatever order the items came in.
    messages.sort_by(|a, b| a.order_key().cmp(&b.order_key()));
    messages
}

pub fn message(item: &wire::ChatItem, peer: &str) -> Message {
    let meta = &item.meta;
    let sent = item.chat_dir.is_sent();
    let content = content(&item.content);
    // What is not a message is a line about something that happened,
    // worded in full: "bob left", not "left".
    let event;
    let plain = match item.content.msg_content() {
        Some(content) => content.text(),
        None => {
            event = event_text::event_text(item);
            event.as_str()
        }
    };
    Message {
        id: MessageId(meta.item_id),
        sender: sender(&item.chat_dir),
        sent_at: Timestamp(meta.item_ts.clone()),
        ordered_at: Timestamp(time::sortable(ordering_time(item))),
        content,
        text: text::formatted(item.formatted_text.as_deref(), plain),
        delivery: delivery(&meta.item_status, sent),
        edited: meta.item_edited,
        deletion: deletion(item),
        quote: item.quoted_item.as_ref().map(|quote| self::quote(quote, peer)),
        file: item.file.as_ref().map(|file| file::transfer(file, sent)),
        reactions: item.reactions.iter().filter_map(reaction).collect(),
        disappears_after: meta.item_timed.as_ref().and_then(|timed| u32::try_from(timed.ttl).ok()),
        forwarded: meta.item_forwarded.is_some(),
        mentions_me: meta.user_mention,
        editable: meta.editable,
        deletable_for_everyone: meta.deletable,
    }
}

/// The time the core orders this item by. Verified on core 7.1.6 (and in
/// `Store/Messages.hs`): direct chats and notes are kept by the moment the
/// item was created on this device, groups by the item's own time.
fn ordering_time(item: &wire::ChatItem) -> &str {
    use wire::CIDirection as D;
    let meta = &item.meta;
    match item.chat_dir {
        D::DirectSnd | D::DirectRcv | D::LocalSnd | D::LocalRcv if !meta.created_at.is_empty() => &meta.created_at,
        _ => &meta.item_ts,
    }
}

fn sender(direction: &wire::CIDirection) -> Sender {
    match direction {
        wire::CIDirection::DirectSnd | wire::CIDirection::GroupSnd | wire::CIDirection::LocalSnd => Sender::Me,
        wire::CIDirection::GroupRcv { group_member } => Sender::Member {
            id: caute_domain::MemberId(group_member.group_member_id),
            name: group::member_name(group_member),
            role: group::role(&group_member.member_role),
        },
        // A channel speaks as itself; an unknown direction is at least not the user.
        wire::CIDirection::DirectRcv
        | wire::CIDirection::LocalRcv
        | wire::CIDirection::ChannelRcv
        | wire::CIDirection::Unknown(_) => Sender::Contact,
    }
}

fn content(content: &wire::CIContent) -> Content {
    let Some(message) = content.msg_content() else {
        // Calls, group and connection events, feature changes, invitations,
        // deletion marks, and kinds a newer core adds: one line of text.
        return Content::Event;
    };
    match message {
        wire::MsgContent::Text { .. } => Content::Text,
        wire::MsgContent::Link { preview, .. } => Content::Link { title: preview.title.clone(), uri: preview.uri.clone() },
        wire::MsgContent::Image { image, .. } => Content::Image { preview: image.clone() },
        wire::MsgContent::Video { image, duration, .. } => Content::Video { preview: image.clone(), seconds: seconds(*duration) },
        wire::MsgContent::Voice { duration, .. } => Content::Voice { seconds: seconds(*duration) },
        wire::MsgContent::File { .. } => Content::File,
        wire::MsgContent::Report { reason, .. } => Content::Report { reason: reason.tag.clone() },
        wire::MsgContent::Chat { .. } => Content::Unknown { kind: "chat".to_owned() },
        wire::MsgContent::Unknown(unknown) => Content::Unknown { kind: unknown.tag.clone() },
    }
}

fn seconds(duration: i64) -> u32 {
    u32::try_from(duration).unwrap_or(0)
}

fn delivery(status: &wire::CIStatus, sent: bool) -> Delivery {
    match status {
        wire::CIStatus::SndNew => Delivery::Pending,
        wire::CIStatus::SndSent => Delivery::Sent,
        wire::CIStatus::SndRcvd => Delivery::Delivered,
        wire::CIStatus::SndErrorAuth => Delivery::Failed("The connection no longer exists on the server.".to_owned()),
        wire::CIStatus::SndError { agent_error } => Delivery::Failed(send_error(agent_error)),
        // A warning: the core keeps trying.
        wire::CIStatus::SndWarning { .. } => Delivery::Pending,
        wire::CIStatus::RcvNew => Delivery::Unread,
        wire::CIStatus::RcvRead => Delivery::Read,
        wire::CIStatus::Invalid { text } => Delivery::Failed(text.clone()),
        wire::CIStatus::Unknown(_) if sent => Delivery::Sent,
        wire::CIStatus::Unknown(_) => Delivery::Read,
    }
}

fn send_error(error: &wire::Tagged) -> String {
    match error.tag.as_str() {
        "auth" => "The connection no longer exists on the server.".to_owned(),
        "quota" => "The recipient's queue is full.".to_owned(),
        "expired" => "The message expired before it could be delivered.".to_owned(),
        "relay" | "proxy" | "proxyRelay" => "The server could not forward the message.".to_owned(),
        "" => "The message could not be sent.".to_owned(),
        other => format!("The message could not be sent ({other})."),
    }
}

fn deletion(item: &wire::ChatItem) -> Option<Deletion> {
    if let Some(deleted) = &item.meta.item_deleted {
        return Some(match deleted {
            wire::CIDeleted::Moderated { by_group_member } => Deletion::Moderated { by: group::member_name(by_group_member) },
            wire::CIDeleted::Blocked | wire::CIDeleted::BlockedByAdmin => Deletion::Blocked,
            wire::CIDeleted::Deleted | wire::CIDeleted::Unknown(_) => Deletion::ByAuthor,
        });
    }
    // Items whose content was replaced by the mark itself.
    match item.content {
        wire::CIContent::SndDeleted | wire::CIContent::RcvDeleted => Some(Deletion::ByAuthor),
        wire::CIContent::SndModerated | wire::CIContent::RcvModerated => Some(Deletion::Moderated { by: String::new() }),
        wire::CIContent::RcvBlocked => Some(Deletion::Blocked),
        _ => None,
    }
}

fn quote(quote: &wire::CIQuote, peer: &str) -> Quote {
    let author = match &quote.chat_dir {
        Some(wire::CIDirection::GroupRcv { group_member }) => group::member_name(group_member),
        Some(direction) if direction.is_sent() => OWN_QUOTE_AUTHOR.to_owned(),
        Some(wire::CIDirection::DirectRcv) => peer.to_owned(),
        _ => String::new(),
    };
    Quote { message: quote.item_id.map(MessageId), author, text: quote.content.text().to_owned() }
}

fn reaction(count: &wire::CIReactionCount) -> Option<ReactionCount> {
    match &count.reaction {
        wire::MsgReaction::Emoji { emoji } => Some(ReactionCount {
            reaction: Reaction(emoji.clone()),
            count: u32::try_from(count.total_reacted).unwrap_or(0),
            mine: count.user_reacted,
        }),
        // A kind of reaction this program cannot show.
        wire::MsgReaction::Unknown(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::fixtures::{fixture, response};
    use caute_domain::{Direction, Format, MemberId, Role, TransferState};
    use caute_wire::responses::Response;

    fn items(json: &str) -> Vec<wire::ChatItem> {
        match response(json) {
            Response::NewChatItems { chat_items } | Response::ChatItemsStatusesUpdated { chat_items } => {
                chat_items.into_iter().map(|item| item.chat_item).collect()
            }
            Response::ChatItemUpdated { chat_item } => vec![chat_item.chat_item],
            Response::ApiChat { chat, .. } => chat.chat_items,
            other => panic!("no items in {other:?}"),
        }
    }

    fn first(json: &str) -> Message {
        message(&items(json)[0], "alice")
    }

    #[test]
    fn a_direct_chat_keeps_the_order_of_arrival_not_of_sending() {
        // Recorded from core 7.1.6: bob wrote #9 before #10 arrived, but #10
        // was sent earlier. The core lists #9 first, and so must the mapping.
        let recorded = items(fixture!("response_get_chat_interleaved"));
        let mapped = messages(&recorded, "alice");
        let ids: Vec<i64> = mapped.iter().map(|m| m.id.0).collect();
        let core_order: Vec<i64> = recorded.iter().filter(|item| is_shown(item)).map(|item| item.meta.item_id).collect();
        assert_eq!(ids, core_order);
        let late = mapped.iter().find(|m| m.text.to_plain() == "a-while-b-offline").unwrap();
        let own = mapped.iter().find(|m| m.text.to_plain() == "b-before-receiving").unwrap();
        assert!(late.sent_at < own.sent_at, "the late message was sent first");
        assert!(late.order_key() > own.order_key(), "and still stands after the one written before it arrived");
    }

    #[test]
    fn a_received_text_is_unread_and_cannot_be_edited() {
        let message = first(fixture!("event_new_chat_items_text"));
        assert_eq!((message.id, &message.sender, &message.content), (MessageId(8), &Sender::Contact, &Content::Text));
        assert_eq!(message.text.to_plain(), "hello from A");
        assert_eq!(message.sent_at.clock(), "13:48");
        assert!(message.is_unread() && !message.can_edit() && message.can_reply());
        assert_eq!(message.direction(), Direction::Received);
    }

    #[test]
    fn a_sent_message_moves_from_pending_to_delivered() {
        let sent = first(fixture!("response_send_text"));
        assert_eq!((&sent.sender, &sent.delivery), (&Sender::Me, &Delivery::Pending));
        assert!(sent.can_edit() && sent.editable && sent.deletable_for_everyone);
        let delivered = first(fixture!("event_chat_items_statuses_updated"));
        assert_eq!((delivered.id, &delivered.delivery), (sent.id, &Delivery::Delivered));
    }

    #[test]
    fn a_reply_carries_formatting_and_the_quote() {
        let reply = first(fixture!("event_new_chat_items_quote"));
        assert_eq!(reply.text.0[1].format, Format::Bold);
        assert_eq!(
            reply.quote,
            Some(Quote { message: Some(MessageId(8)), author: OWN_QUOTE_AUTHOR.into(), text: "hello from A".into() })
        );
        // The same reply as its author sees it: the quoted message is the contact's.
        let own = first(fixture!("response_send_quote"));
        assert_eq!(own.quote.unwrap().author, "alice");
    }

    #[test]
    fn edits_and_reactions() {
        let edited = first(fixture!("event_chat_item_updated"));
        assert!(edited.edited && edited.text.to_plain() == "hello from A (edited)");
        let Response::ChatItemReaction { reaction, .. } = response(fixture!("event_chat_item_reaction")) else { panic!() };
        let reacted = message(&reaction.chat_reaction.chat_item, "bob");
        assert_eq!(reacted.reactions, [ReactionCount { reaction: Reaction("👍".into()), count: 1, mine: false }]);
    }

    #[test]
    fn deletion_marks() {
        let Response::ChatItemsDeleted { chat_item_deletions, .. } = response(fixture!("event_chat_items_deleted_marked")) else {
            panic!()
        };
        let marked = message(&chat_item_deletions[0].to_chat_item.as_ref().unwrap().chat_item, "");
        assert_eq!(marked.deletion, Some(Deletion::ByAuthor));
        assert!(!marked.can_reply());
        let Response::ChatItemsDeleted { chat_item_deletions, .. } = response(fixture!("event_chat_items_deleted_moderated")) else {
            panic!()
        };
        let moderated = message(&chat_item_deletions[0].to_chat_item.as_ref().unwrap().chat_item, "");
        assert_eq!(moderated.deletion, Some(Deletion::Moderated { by: "a".into() }));
    }

    #[test]
    fn group_messages_name_their_member_and_mentions() {
        let message = first(fixture!("event_new_chat_items_group_mention"));
        assert_eq!(message.sender, Sender::Member { id: MemberId(1), name: "a".into(), role: Role::Owner });
        assert!(message.mentions_me);
        assert!(message.text.0.iter().any(|span| span.format == Format::Mention { member: "b".into() }));
        assert!(message.can_moderate(Role::Owner) && !message.can_moderate(Role::Admin));
    }

    #[test]
    fn files_and_forwards() {
        let offered = first(fixture!("event_new_chat_items_file"));
        assert_eq!(offered.content, Content::File);
        assert_eq!(offered.file.as_ref().map(|file| &file.state), Some(&TransferState::Offered));
        let forwarded = first(fixture!("response_forward"));
        assert!(forwarded.forwarded && !forwarded.can_edit());
    }

    #[test]
    fn everything_that_is_not_a_message_is_an_event_line() {
        let features = items(fixture!("event_new_chat_items_features"));
        let lines: Vec<Message> = features.iter().map(|item| message(item, "")).collect();
        assert!(lines.iter().all(|line| line.content == Content::Event && !line.is_message()));
        // Worded as the official app does, not as the core's own text does
        // ("Disappearing messages: allowed", "Full deletion: off").
        let texts: Vec<String> = lines.iter().map(|line| line.text.to_plain()).collect();
        assert_eq!(texts[0], "Disappearing messages: off");
        assert!(texts.contains(&"Delete for everyone: off".to_owned()), "{texts:?}");
        assert!(texts.contains(&"Audio/video calls: enabled".to_owned()), "{texts:?}");
        // An invitation keeps the core's words.
        let invitation = first(fixture!("event_new_chat_items_group_invitation"));
        assert_eq!(invitation.content, Content::Event);
        assert_eq!(invitation.text.to_plain(), "received invitation to join group team as member");
    }

    #[test]
    fn a_group_event_names_its_member_and_keeps_them_as_the_sender() {
        let event = first(fixture!("event_new_chat_items_group_event"));
        assert_eq!(event.content, Content::Event);
        let text = event.text.to_plain();
        match &event.sender {
            Sender::Member { name, .. } => assert_eq!(text, format!("{name} connected")),
            Sender::Me => assert!(text.starts_with("you ") || text.contains("group profile updated"), "{text}"),
            Sender::Contact => panic!("a group event without a member: {text}"),
        }
    }

    #[test]
    fn a_page_is_oldest_first_without_the_banner() {
        let page = items(fixture!("response_get_chat"));
        assert!(page.iter().any(|item| !is_shown(item)), "the recording starts with the chat banner");
        let messages = messages(&page, "bob");
        assert_eq!(messages.len(), page.len() - 1);
        assert!(messages.windows(2).all(|pair| pair[0].id < pair[1].id));
    }

    #[test]
    fn content_kinds() {
        let content = |json: &str| {
            let content: wire::CIContent = serde_json::from_str(json).unwrap();
            super::content(&content)
        };
        let wrap = |inner: &str| format!(r#"{{"type":"rcvMsgContent","msgContent":{inner}}}"#);
        assert_eq!(
            content(&wrap(r#"{"type":"link","text":"x","preview":{"uri":"https://a","title":"A","description":"","image":""}}"#)),
            Content::Link { title: "A".into(), uri: "https://a".into() }
        );
        assert_eq!(content(&wrap(r#"{"type":"image","text":"","image":"data:x"}"#)), Content::Image { preview: "data:x".into() });
        assert_eq!(
            content(&wrap(r#"{"type":"video","text":"","image":"data:x","duration":7}"#)),
            Content::Video { preview: "data:x".into(), seconds: 7 }
        );
        assert_eq!(content(&wrap(r#"{"type":"voice","text":"","duration":3}"#)), Content::Voice { seconds: 3 });
        assert_eq!(content(&wrap(r#"{"type":"report","text":"","reason":"spam"}"#)), Content::Report { reason: "spam".into() });
        assert_eq!(content(&wrap(r#"{"type":"poll","text":"vote"}"#)), Content::Unknown { kind: "poll".into() });
        assert_eq!(content(r#"{"type":"rcvCall","status":"missed","duration":0}"#), Content::Event);
        assert_eq!(content(r#"{"type":"somethingNew"}"#), Content::Event);
    }
}
