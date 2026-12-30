//! Connecting to people.

use caute_domain::{ChatRef, ContactId, PendingConnection};

use super::{active_profile, chat};
use crate::events::DomainEvent;
use crate::ports::{Address, ChatRepository, Connections, Contacts, LinkPlan};
use crate::state::Store;
use crate::usecases::chats::LoadChatList;
use crate::{AppError, Result};

/// What came of using a link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Connected {
    /// A connection was started; the chat appears when it is ready.
    Started(Option<ChatRef>),
    /// There already is a chat for this link.
    Known(ChatRef),
}

/// Connects through an invitation, address or group link.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct Connect<'a> {
    pub connections: &'a dyn Connections,
    pub chats: &'a dyn ChatRepository,
    pub store: &'a Store,
}

impl Connect<'_> {
    pub fn execute(&self, link: &str, incognito: bool) -> Result<Connected> {
        let profile = active_profile(self.store)?;
        let link = link.trim();
        match self.connections.plan(profile, link)?.plan {
            LinkPlan::Own => Err(AppError::NotAllowed("This is your own link.".into())),
            LinkPlan::Invalid(reason) => Err(AppError::NotAllowed(reason)),
            LinkPlan::Known(chat) => Ok(Connected::Known(chat)),
            LinkPlan::NewContact { .. } | LinkPlan::NewGroup { .. } => {
                let started = self.connections.connect(profile, link, incognito)?;
                // A new chat row: the port gives only its reference, and its title,
        // kind and time are the core's to decide. Reading the list is the
        // simplest correct way to show it at once.
                LoadChatList { chats: self.chats, store: self.store }.execute()?;
                Ok(Connected::Started(started))
            }
        }
    }
}

/// Accepts or rejects a contact request.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct AnswerRequest<'a> {
    pub connections: &'a dyn Connections,
    pub store: &'a Store,
}

impl AnswerRequest<'_> {
    pub fn execute(&self, chat: ChatRef, accept: bool, incognito: bool) -> Result<()> {
        let ChatRef::Request(request) = chat else {
            return Err(AppError::NotAllowed("This is not a contact request.".into()));
        };
        if accept {
            self.connections.accept(request, incognito)?;
        } else {
            self.connections.reject(request)?;
        }
        self.store.dispatch(&DomainEvent::ChatRemoved { chat, replaced_by: None });
        Ok(())
    }
}

/// Creates a one-time invitation link and shows it in the chat list.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct CreateInvitation<'a> {
    pub connections: &'a dyn Connections,
    pub chats: &'a dyn ChatRepository,
    pub store: &'a Store,
}

impl CreateInvitation<'_> {
    pub fn execute(&self, incognito: bool) -> Result<PendingConnection> {
        let pending = self.connections.invite(active_profile(self.store)?, incognito)?;
        // The port answers with the connection, not with its chat row (whose
        // title and time the core decides); reading the list is the simplest
        // correct way to show the new row at once.
        LoadChatList { chats: self.chats, store: self.store }.execute()?;
        Ok(pending)
    }
}

/// The user's long-term address: create, delete, auto-accept. The address is
/// not application state; each call answers with what is there now.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct ManageAddress<'a> {
    pub connections: &'a dyn Connections,
    pub store: &'a Store,
}

impl ManageAddress<'_> {
    pub fn create(&self) -> Result<Address> {
        let profile = active_profile(self.store)?;
        if self.connections.address(profile)?.is_some() {
            return Err(AppError::NotAllowed("This profile has an address already.".into()));
        }
        self.connections.create_address(profile)
    }

    pub fn delete(&self) -> Result<()> {
        self.connections.delete_address(active_profile(self.store)?)
    }

    pub fn set_auto_accept(&self, on: bool) -> Result<Address> {
        self.connections.set_auto_accept(active_profile(self.store)?, on)
    }
}

/// Gives a contact a name only the user sees; empty shows their own name.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct SetAlias<'a> {
    pub contacts: &'a dyn Contacts,
    pub store: &'a Store,
}

impl SetAlias<'_> {
    pub fn execute(&self, contact: ContactId, alias: &str) -> Result<()> {
        let mut row = chat(self.store, ChatRef::Direct(contact))?;
        let alias = alias.trim();
        self.contacts.set_alias(contact, alias)?;
        // The title is the alias when there is one, else the profile name.
        row.title = if alias.is_empty() { self.contacts.details(contact)?.display_name } else { alias.to_owned() };
        self.store.dispatch(&DomainEvent::ChatChanged(row));
        Ok(())
    }
}

/// Compares a contact's security code; `None` clears the mark.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct VerifyContact<'a> {
    pub contacts: &'a dyn Contacts,
    pub store: &'a Store,
}

impl VerifyContact<'_> {
    /// Whether the contact is verified now.
    pub fn execute(&self, contact: ContactId, code: Option<&str>) -> Result<bool> {
        chat(self.store, ChatRef::Direct(contact))?;
        let code = code.map(str::trim);
        if code == Some("") {
            return Err(AppError::NotAllowed("Type the contact's code.".into()));
        }
        self.contacts.verify(contact, code)
    }
}
