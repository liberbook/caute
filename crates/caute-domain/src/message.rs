//! Messages and the rules about what may be done with them.

use crate::{FileTransfer, FormattedText, MemberId, MessageId, Role, Timestamp};

/// Who wrote a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sender {
    /// The user.
    Me,
    /// The other side of a direct chat.
    Contact,
    /// A member of a group.
    Member { id: MemberId, name: String, role: Role },
}

/// Sent by the user or received.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Direction {
    Sent,
    Received,
}

/// How far a message has got.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Delivery {
    /// Sent message, not yet accepted by a server.
    Pending,
    /// Accepted by the server.
    Sent,
    /// The recipient's device confirmed it.
    Delivered,
    /// Could not be sent.
    Failed(String),
    /// Received and not read yet.
    Unread,
    /// Received and read.
    Read,
}

/// What a message carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Content {
    Text,
    /// A link with a preview card.
    Link { title: String, uri: String },
    /// A picture; `preview` is a small data-URI thumbnail.
    Image { preview: String },
    Video { preview: String, seconds: u32 },
    Voice { seconds: u32 },
    File,
    /// A report to the group's moderators.
    Report { reason: String },
    /// Something that happened in the chat (joined, left, call, ...), as text.
    Event,
    /// A kind of message this program does not know; shown by its text.
    Unknown { kind: String },
}

/// Why a message is shown as removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Deletion {
    /// Marked deleted by its author.
    ByAuthor,
    /// Removed by a moderator.
    Moderated { by: String },
    /// Hidden because its author is blocked.
    Blocked,
}

/// How to delete a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DeleteMode {
    /// Remove it from this device only.
    ForMe,
    /// Ask every recipient's device to remove it.
    ForEveryone,
}

/// The message another message replies to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quote {
    /// Absent when the quoted message is not on this device.
    pub message: Option<MessageId>,
    pub author: String,
    pub text: String,
}

/// An emoji reaction.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Reaction(pub String);

/// How many people added one reaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReactionCount {
    pub reaction: Reaction,
    pub count: u32,
    /// The user is one of them.
    pub mine: bool,
}

/// One item of a conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub id: MessageId,
    pub sender: Sender,
    pub sent_at: Timestamp,
    /// Where the message stands in its chat: the chat core keeps a chat in
    /// the order of this moment, then of the id. In a group it is the time of
    /// sending; in a direct chat it is the moment the message arrived on this
    /// device, which for a received message is later than `sent_at`. Shown
    /// nowhere; used only to keep loaded messages in the core's order.
    pub ordered_at: Timestamp,
    pub content: Content,
    /// The text, with formatting when it has any.
    pub text: FormattedText,
    pub delivery: Delivery,
    pub edited: bool,
    pub deletion: Option<Deletion>,
    pub quote: Option<Quote>,
    pub file: Option<FileTransfer>,
    pub reactions: Vec<ReactionCount>,
    /// Seconds after which the message disappears, when it is a timed one.
    pub disappears_after: Option<u32>,
    /// The original author's name when the message was forwarded.
    pub forwarded: bool,
    /// The user is mentioned in it.
    pub mentions_me: bool,
    /// The core still accepts an edit (it enforces the time limit).
    pub editable: bool,
    /// The core still accepts deletion for everyone.
    pub deletable_for_everyone: bool,
}

impl Message {
    /// The key a chat is ordered by, as the chat core orders it.
    pub fn order_key(&self) -> (&Timestamp, MessageId) {
        (&self.ordered_at, self.id)
    }

    pub fn direction(&self) -> Direction {
        if self.sender == Sender::Me {
            Direction::Sent
        } else {
            Direction::Received
        }
    }

    /// A real message, as opposed to a chat event line.
    pub fn is_message(&self) -> bool {
        self.content != Content::Event
    }

    /// Written by a blocked member: what it says is hidden until the user
    /// asks for it.
    pub fn is_blocked(&self) -> bool {
        self.is_message() && self.deletion == Some(Deletion::Blocked)
    }

    /// Worth telling the user about: new, and not taken away or hidden.
    pub fn may_notify(&self) -> bool {
        self.is_unread() && self.deletion.is_none()
    }

    /// The user may change the text.
    pub fn can_edit(&self) -> bool {
        self.direction() == Direction::Sent
            && self.editable
            && self.deletion.is_none()
            && matches!(self.content, Content::Text | Content::Link { .. } | Content::Image { .. } | Content::Video { .. } | Content::File)
    }

    /// The user may send this message again: their own text message that
    /// could not be sent. A file is not offered again (its path is gone
    /// from the message), nor a deleted message.
    pub fn can_retry(&self) -> bool {
        matches!(self.delivery, Delivery::Failed(_))
            && self.direction() == Direction::Sent
            && self.deletion.is_none()
            && self.file.is_none()
            && matches!(self.content, Content::Text | Content::Link { .. })
            && !self.text.to_plain().trim().is_empty()
    }

    /// The ways the user may delete this message.
    pub fn delete_modes(&self) -> Vec<DeleteMode> {
        let mut modes = vec![DeleteMode::ForMe];
        if self.direction() == Direction::Sent && self.deletable_for_everyone && self.deletion.is_none() {
            modes.push(DeleteMode::ForEveryone);
        }
        modes
    }

    /// A member with `my_role` may remove this message for the whole group.
    pub fn can_moderate(&self, my_role: Role) -> bool {
        match &self.sender {
            Sender::Member { role, .. } => {
                self.is_message() && self.deletion.is_none() && my_role.can_moderate() && my_role >= *role
            }
            _ => false,
        }
    }

    /// Replies, reactions and forwarding make sense only for live messages.
    pub fn can_reply(&self) -> bool {
        self.is_message() && self.deletion.is_none()
    }

    pub fn is_unread(&self) -> bool {
        self.delivery == Delivery::Unread
    }

    /// The message with the user's reaction added or taken away.
    pub fn with_my_reaction(mut self, reaction: &Reaction, add: bool) -> Self {
        match self.reactions.iter().position(|r| &r.reaction == reaction) {
            Some(index) => {
                let entry = &mut self.reactions[index];
                if add && !entry.mine {
                    entry.count += 1;
                    entry.mine = true;
                } else if !add && entry.mine {
                    entry.count -= 1;
                    entry.mine = false;
                    if entry.count == 0 {
                        self.reactions.remove(index);
                    }
                }
            }
            None if add => self.reactions.push(ReactionCount { reaction: reaction.clone(), count: 1, mine: true }),
            None => {}
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(sender: Sender) -> Message {
        Message {
            id: MessageId(1),
            sender,
            sent_at: Timestamp::default(),
            ordered_at: Timestamp::default(),
            content: Content::Text,
            text: FormattedText::plain("hi"),
            delivery: Delivery::Sent,
            edited: false,
            deletion: None,
            quote: None,
            file: None,
            reactions: Vec::new(),
            disappears_after: None,
            forwarded: false,
            mentions_me: false,
            editable: true,
            deletable_for_everyone: true,
        }
    }

    fn member(role: Role) -> Sender {
        Sender::Member { id: MemberId(7), name: "bob".into(), role }
    }

    #[test]
    fn only_own_failed_text_can_be_sent_again() {
        let failed = Message { delivery: Delivery::Failed("x".into()), ..message(Sender::Me) };
        assert!(failed.can_retry());
        assert!(!message(Sender::Me).can_retry(), "it went out");
        assert!(!Message { sender: member(Role::Member), ..failed.clone() }.can_retry());
        assert!(!Message { deletion: Some(Deletion::ByAuthor), ..failed.clone() }.can_retry());
        assert!(!Message { text: FormattedText::plain("  "), ..failed.clone() }.can_retry());
        assert!(!Message { content: Content::File, ..failed }.can_retry());
    }

    #[test]
    fn only_own_live_text_can_be_edited() {
        assert!(message(Sender::Me).can_edit());
        assert!(!message(Sender::Contact).can_edit());
        let mut voice = message(Sender::Me);
        voice.content = Content::Voice { seconds: 3 };
        assert!(!voice.can_edit());
        let mut late = message(Sender::Me);
        late.editable = false;
        assert!(!late.can_edit());
    }

    #[test]
    fn received_messages_are_deleted_for_me_only() {
        assert_eq!(message(Sender::Me).delete_modes(), [DeleteMode::ForMe, DeleteMode::ForEveryone]);
        assert_eq!(message(Sender::Contact).delete_modes(), [DeleteMode::ForMe]);
    }

    #[test]
    fn moderation_needs_the_role_and_respects_rank() {
        assert!(message(member(Role::Member)).can_moderate(Role::Moderator));
        assert!(!message(member(Role::Owner)).can_moderate(Role::Admin));
        assert!(!message(member(Role::Member)).can_moderate(Role::Member));
        assert!(!message(Sender::Me).can_moderate(Role::Owner));
    }

    #[test]
    fn my_reaction_is_counted_once_and_removed_cleanly() {
        let heart = Reaction("❤".into());
        let once = message(Sender::Contact).with_my_reaction(&heart, true).with_my_reaction(&heart, true);
        assert_eq!(once.reactions, [ReactionCount { reaction: heart.clone(), count: 1, mine: true }]);
        assert!(once.with_my_reaction(&heart, false).reactions.is_empty());
    }
}
