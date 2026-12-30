//! Opening a conversation where the user left off.

use caute_domain::{ChatRef, Message, MessageId};

use crate::Result;

/// The messages a conversation opens with.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OpeningPage {
    /// Oldest first. With unread messages: those around the first unread
    /// one; without: the newest.
    pub messages: Vec<Message>,
    /// The first unread message of the chat, when there is one.
    pub first_unread: Option<MessageId>,
    /// How many messages newer than the newest of `messages` exist. They
    /// are loaded with [`super::Page::After`].
    pub newer: u32,
    /// Nothing older than the oldest of `messages` exists.
    pub reached_start: bool,
}

/// The page a chat is opened with, as the chat core chooses it.
/// ([`super::ChatRepository::messages`] loads every other page.)
pub trait ChatOpening: Send + Sync {
    /// Up to `count` messages before the first unread one and `count` from
    /// it on; the newest `count` when nothing is unread.
    fn opening(&self, chat: ChatRef, count: u32) -> Result<OpeningPage>;
}
