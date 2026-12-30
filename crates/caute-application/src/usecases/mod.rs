//! Use cases: one type per action, each with a single `execute`.
//!
//! A use case checks the domain rule, calls the port, and reports the result
//! to the store as an event. It borrows only the ports it needs, so a test
//! builds it from fakes without the rest of the application.

pub mod chats;
pub mod database;
pub mod files;
pub mod groups;
pub mod linking;
pub mod links;
pub mod members;
pub mod messages;
pub mod people;
pub mod preferences;
pub mod profiles;
pub mod reports;
pub mod session;
pub mod settings;
pub mod spelling;

use caute_domain::{Chat, ChatRef, Message, MessageId, ProfileId};

use crate::state::Store;
use crate::{AppError, Result};

pub(crate) fn active_profile(store: &Store) -> Result<ProfileId> {
    store
        .read(|state| state.active_profile().map(|profile| profile.id))
        .ok_or_else(|| AppError::NotAllowed("There is no active profile.".into()))
}

pub(crate) fn chat(store: &Store, chat: ChatRef) -> Result<Chat> {
    store.read(|state| state.chat(chat).cloned()).ok_or_else(|| AppError::NotFound("The chat".into()))
}

pub(crate) fn message(store: &Store, chat: ChatRef, id: MessageId) -> Result<Message> {
    store.read(|state| state.message(chat, id).cloned()).ok_or_else(|| AppError::NotFound("The message".into()))
}
