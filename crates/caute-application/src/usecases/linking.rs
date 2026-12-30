//! Connecting in two steps: look at who a link leads to, then connect.

use caute_domain::ChatRef;

use super::{active_profile, chat};
use crate::ports::{ChatRepository, Connections, LinkPlan, LinkPreview, PreparedConnections};
use crate::state::Store;
use crate::usecases::chats::LoadChatList;
use crate::{AppError, Result};

/// What came of looking at a link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Prepared {
    /// A chat was made for the link, not connected yet. Show the preview
    /// and offer [`ConnectPrepared`] (or deleting the chat).
    Chat { chat: ChatRef, preview: LinkPreview },
    /// There already is a chat for this link.
    Known(ChatRef),
    /// The link carries no profile: connect with
    /// [`crate::usecases::people::Connect`] as before.
    Plain(LinkPlan),
}

/// Looks at a link and, when it shows who it leads to, makes the chat for
/// it without contacting anyone.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct PrepareConnection<'a> {
    pub connections: &'a dyn Connections,
    pub prepared: &'a dyn PreparedConnections,
    pub chats: &'a dyn ChatRepository,
    pub store: &'a Store,
}

impl PrepareConnection<'_> {
    pub fn execute(&self, link: &str) -> Result<Prepared> {
        let profile = active_profile(self.store)?;
        let link = link.trim();
        let planned = self.connections.plan(profile, link)?;
        match (planned.plan, planned.preview) {
            (LinkPlan::Own, _) => Err(AppError::NotAllowed("This is your own link.".into())),
            (LinkPlan::Invalid(reason), _) => Err(AppError::NotAllowed(reason)),
            (LinkPlan::Known(chat), _) => Ok(Prepared::Known(chat)),
            (LinkPlan::NewContact { .. } | LinkPlan::NewGroup { .. }, Some(preview)) => {
                let chat = self.prepared.prepare(profile, link)?;
                // A new chat row: the port gives only its reference, and its title,
        // kind and time are the core's to decide. Reading the list is the
        // simplest correct way to show it at once.
                LoadChatList { chats: self.chats, store: self.store }.execute()?;
                Ok(Prepared::Chat { chat, preview })
            }
            (plan, None) => Ok(Prepared::Plain(plan)),
        }
    }
}

/// Connects a chat made by [`PrepareConnection`].
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct ConnectPrepared<'a> {
    pub prepared: &'a dyn PreparedConnections,
    pub chats: &'a dyn ChatRepository,
    pub store: &'a Store,
}

impl ConnectPrepared<'_> {
    pub fn execute(&self, target: ChatRef, incognito: bool, message: Option<&str>) -> Result<ChatRef> {
        if !chat(self.store, target)?.prepared {
            return Err(AppError::NotAllowed("This chat is connected already.".into()));
        }
        let message = message.map(str::trim).filter(|text| !text.is_empty());
        let connected = self.prepared.connect_prepared(target, incognito, message)?;
        // The prepared row may give way to a contact or group row of another
        // reference, which only the core can describe: read the list.
        LoadChatList { chats: self.chats, store: self.store }.execute()?;
        Ok(connected)
    }
}
