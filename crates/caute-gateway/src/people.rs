//! Connections, the user's address, and contacts.

use caute_application::ports::{Address, Connections, ContactDetails, Contacts};
use caute_application::Result;
use caute_domain::{ChatRef, ConnectionId, ContactId, GroupId, PendingConnection, ProfileId};
use caute_wire::commands;
use caute_wire::model as wire;
use caute_wire::responses::Response;

use crate::errors;
use crate::gateway::CoreGateway;
use crate::map;
use crate::map::event::Outcome;
use crate::session::unexpected;

impl CoreGateway {
    /// The link as the core resolved it (full and short form) with its plan,
    /// or the reason the core does not take it for a link.
    fn planned(&self, profile: ProfileId, link: &str) -> Result<std::result::Result<(wire::CreatedConnLink, wire::ConnectionPlan), String>> {
        let command = commands::connect_plan(profile.0, link.trim());
        match self.ask(&command)? {
            Ok(Response::ConnectionPlan { conn_link, connection_plan }) => Ok(Ok((conn_link, connection_plan))),
            Ok(other) => Err(unexpected(&command, &other)),
            // "Not a link" is an answer to the question, not a failure.
            Err(error) if error.category == "error" => Ok(Err(errors::describe(&error))),
            Err(error) => Err(errors::chat_error(&error)),
        }
    }

    /// Shows the application a connection that has just been made.
    fn show_connection(&self, connection: Box<wire::PendingContactConnection>) {
        self.announce(vec![Outcome::ChatRow(Box::new(wire::ChatInfo::ContactConnection { contact_connection: connection }))]);
    }

    fn contact_link(&self, profile: ProfileId) -> Result<Option<wire::UserContactLink>> {
        let command = commands::show_address(profile.0);
        match self.ask(&command)? {
            Ok(Response::UserContactLink { contact_link }) => Ok(Some(contact_link)),
            Ok(other) => Err(unexpected(&command, &other)),
            Err(error) if error.reason() == "userContactLinkNotFound" => Ok(None),
            Err(error) => Err(errors::chat_error(&error)),
        }
    }
}

impl Connections for CoreGateway {
    fn invite(&self, profile: ProfileId, incognito: bool) -> Result<PendingConnection> {
        let command = commands::add_contact(profile.0, incognito);
        match self.request(&command)? {
            Response::Invitation { conn_link_invitation, mut connection } => {
                // Older cores report the link only beside the connection.
                connection.conn_link_inv.get_or_insert(conn_link_invitation);
                let pending = map::chat::pending_connection(&connection);
                self.show_connection(connection);
                Ok(pending)
            }
            other => Err(unexpected(&command, &other)),
        }
    }

    fn plan(&self, profile: ProfileId, link: &str) -> Result<caute_application::ports::PlannedLink> {
        self.planned_link(profile, link)
    }

    fn connect(&self, profile: ProfileId, link: &str, incognito: bool) -> Result<Option<ChatRef>> {
        // The plan resolves a short link to the pair of links `/_connect` takes.
        let (resolved, _) = self.planned(profile, link)?.map_err(caute_application::AppError::NotAllowed)?;
        let command = commands::connect(profile.0, incognito, &resolved.conn_full_link, resolved.conn_short_link.as_deref());
        match self.request(&command)? {
            Response::SentConfirmation { connection } | Response::SentInvitation { connection } => {
                let chat = ChatRef::Connection(ConnectionId(connection.pcc_conn_id));
                self.show_connection(connection);
                Ok(Some(chat))
            }
            Response::ContactAlreadyExists { contact } | Response::SentInvitationToContact { contact } => {
                Ok(Some(ChatRef::Direct(ContactId(contact.contact_id))))
            }
            Response::StartedConnectionToContact { contact } => {
                let chat = ChatRef::Direct(ContactId(contact.contact_id));
                self.announce_response(Response::StartedConnectionToContact { contact });
                Ok(Some(chat))
            }
            Response::StartedConnectionToGroup { group_info } => {
                let chat = ChatRef::Group(GroupId(group_info.group_id));
                self.announce_response(Response::StartedConnectionToGroup { group_info });
                Ok(Some(chat))
            }
            other => Err(unexpected(&command, &other)),
        }
    }

    fn accept(&self, request: i64, incognito: bool) -> Result<()> {
        let command = commands::accept_contact(request, incognito);
        match self.request(&command)? {
            // The request becomes a contact: show it without waiting for
            // the other side to come online.
            accepted @ Response::AcceptingContactRequest { .. } => {
                self.announce_response(accepted);
                Ok(())
            }
            other => Err(unexpected(&command, &other)),
        }
    }

    fn reject(&self, request: i64) -> Result<()> {
        self.perform(&commands::reject_contact(request))
    }

    fn address(&self, profile: ProfileId) -> Result<Option<Address>> {
        Ok(self.contact_link(profile)?.as_ref().map(map::people::address))
    }

    fn create_address(&self, profile: ProfileId) -> Result<Address> {
        let command = commands::create_address(profile.0);
        match self.request(&command)? {
            Response::UserContactLinkCreated { conn_link_contact } => {
                Ok(Address { link: conn_link_contact.preferred().to_owned(), auto_accept: false })
            }
            other => Err(unexpected(&command, &other)),
        }
    }

    fn delete_address(&self, profile: ProfileId) -> Result<()> {
        self.perform(&commands::delete_address(profile.0))
    }

    fn set_auto_accept(&self, profile: ProfileId, auto_accept: bool) -> Result<Address> {
        let current = self
            .contact_link(profile)?
            .ok_or_else(|| caute_application::AppError::NotFound("Your address".to_owned()))?;
        let settings = map::people::with_auto_accept(current.address_settings, auto_accept);
        let command = commands::set_address_settings(profile.0, &settings);
        match self.request(&command)? {
            Response::UserContactLinkUpdated { contact_link } | Response::UserContactLink { contact_link } => {
                Ok(map::people::address(&contact_link))
            }
            other => Err(unexpected(&command, &other)),
        }
    }
}

impl Contacts for CoreGateway {
    fn details(&self, contact: ContactId) -> Result<ContactDetails> {
        let command = commands::contact_info(contact.0);
        match self.request(&command)? {
            Response::ContactInfo { contact, connection_stats } => {
                Ok(map::people::contact_details(&contact, connection_stats.as_ref()))
            }
            other => Err(unexpected(&command, &other)),
        }
    }

    fn set_alias(&self, contact: ContactId, alias: &str) -> Result<()> {
        // The chat's title changes with the alias.
        let response = self.request(&commands::set_contact_alias(contact.0, alias))?;
        self.announce_response(response);
        Ok(())
    }

    fn security_code(&self, contact: ContactId) -> Result<String> {
        let command = commands::get_contact_code(contact.0);
        match self.request(&command)? {
            Response::ContactCode { connection_code, .. } => Ok(connection_code),
            other => Err(unexpected(&command, &other)),
        }
    }

    fn verify(&self, contact: ContactId, code: Option<&str>) -> Result<bool> {
        let command = commands::verify_contact(contact.0, code.map(str::trim).filter(|code| !code.is_empty()));
        match self.request(&command)? {
            Response::ConnectionVerified { verified, .. } => Ok(verified),
            other => Err(unexpected(&command, &other)),
        }
    }
}
