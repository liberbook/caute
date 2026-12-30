//! Connecting in two steps: the plan with the owner's profile, the prepared
//! chat, and connecting it.

use serde_json::Value;

use caute_application::ports::{LinkPlan, LinkPreview, PlannedLink, PreparedConnections};
use caute_application::{AppError, Result};
use caute_domain::{ChatRef, ContactId, GroupId, ProfileId};
use caute_wire::commands;
use caute_wire::model as wire;
use caute_wire::responses::Response;

use crate::errors;
use crate::gateway::CoreGateway;
use crate::map;
use crate::map::event::Outcome;

/// What the plan of a link carries about its owner.
enum LinkData<'a> {
    Contact(&'a Value),
    /// The group's data and whether the link leads straight to the group
    /// (as opposed to through a relay).
    Group(&'a Value, bool),
}

fn link_data(plan: &Value) -> Option<LinkData<'_>> {
    let present = |value: &'_ Value| value.is_object();
    for kind in ["invitationLinkPlan", "contactAddressPlan"] {
        let data = &plan[kind]["contactSLinkData_"];
        if present(data) {
            return Some(LinkData::Contact(data));
        }
    }
    let group = &plan["groupLinkPlan"];
    let data = &group["groupSLinkData_"];
    present(data).then(|| LinkData::Group(data, group["groupSLinkInfo_"]["direct"].as_bool().unwrap_or(true)))
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

fn some_text(value: &Value) -> Option<String> {
    value.as_str().filter(|text| !text.is_empty()).map(str::to_owned)
}

/// The owner's profile as a link shows it, when it shows one.
pub(crate) fn preview(plan: &Value) -> Option<LinkPreview> {
    Some(match link_data(plan)? {
        LinkData::Contact(data) => {
            let profile = &data["profile"];
            LinkPreview {
                name: text(&profile["displayName"]),
                full_name: text(&profile["fullName"]),
                description: text(&profile["shortDescr"]),
                image: some_text(&profile["image"]),
                welcome: some_text(&data["message"]["text"]),
                group: false,
                business: data["business"].as_bool().unwrap_or(false),
                members: None,
            }
        }
        LinkData::Group(data, _) => {
            let profile = &data["groupProfile"];
            let members = data["publicGroupData"]["publicMemberCount"].as_u64().or_else(|| plan["groupLinkPlan"]["groupSLinkInfo_"]["groupSummary"]["currentMembers"].as_u64());
            LinkPreview {
                name: text(&profile["displayName"]),
                full_name: text(&profile["fullName"]),
                description: some_text(&profile["shortDescr"]).unwrap_or_else(|| text(&profile["description"])),
                image: some_text(&profile["image"]),
                welcome: some_text(&profile["description"]).filter(|_| profile["shortDescr"].as_str().is_some_and(|short| !short.is_empty())),
                group: true,
                business: false,
                members: members.and_then(|count| u32::try_from(count).ok()),
            }
        }
    })
}

impl CoreGateway {
    /// The plan of a link as JSON, or the reason the core does not take the
    /// text for a link.
    fn planned_json(&self, profile: ProfileId, link: &str) -> Result<std::result::Result<Value, String>> {
        match self.ask_value(&commands::connect_plan(profile.0, link.trim()))? {
            Ok(result) => Ok(Ok(result)),
            // "Not a link" is an answer to the question, not a failure.
            Err(error) if error.category == "error" => Ok(Err(errors::describe(&error))),
            Err(error) => Err(errors::chat_error(&error)),
        }
    }

    fn is_contact_card(&self, contact: ContactId) -> Result<bool> {
        let command = commands::contact_info(contact.0);
        match self.request(&command)? {
            Response::ContactInfo { contact, .. } => Ok(map::chat::is_contact_card(&contact)),
            other => Err(crate::session::unexpected(&command, &other)),
        }
    }

    fn show_chat(&self, info: wire::ChatInfo) {
        self.announce(vec![Outcome::ChatRow(Box::new(info))]);
    }
}

impl CoreGateway {
    /// [`caute_application::ports::Connections::plan`]: the plan with the
    /// owner's profile when the link carries it.
    pub(crate) fn planned_link(&self, profile: ProfileId, link: &str) -> Result<PlannedLink> {
        let result = match self.planned_json(profile, link)? {
            Ok(result) => result,
            Err(reason) => return Ok(PlannedLink { plan: LinkPlan::Invalid(reason), preview: None }),
        };
        let plan = match serde_json::from_value::<Response>(result.clone()) {
            Ok(Response::ConnectionPlan { connection_plan, .. }) => map::people::link_plan(&connection_plan),
            _ => return Err(errors::unexpected("/_connect plan", result["type"].as_str().unwrap_or("?"))),
        };
        let new = matches!(plan, LinkPlan::NewContact { .. } | LinkPlan::NewGroup { .. });
        let preview = if new { preview(&result["connectionPlan"]) } else { None };
        Ok(PlannedLink { plan, preview })
    }
}

impl PreparedConnections for CoreGateway {

    fn prepare(&self, profile: ProfileId, link: &str) -> Result<ChatRef> {
        let result = self.planned_json(profile, link)?.map_err(AppError::NotAllowed)?;
        let full = result["connLink"]["connFullLink"].as_str().unwrap_or_default();
        let short = result["connLink"]["connShortLink"].as_str().filter(|link| !link.is_empty());
        let command = match link_data(&result["connectionPlan"]) {
            Some(LinkData::Contact(data)) => commands::prepare_contact(profile.0, full, short, data),
            Some(LinkData::Group(data, direct)) => commands::prepare_group(profile.0, full, short, direct, data),
            None => return Err(AppError::NotAllowed("This link does not show who it leads to; connect with it directly.".to_owned())),
        };
        match self.request(&command)? {
            Response::NewPreparedChat { chat } => {
                let reference = map::chat::chat_ref(&chat.chat_info).ok_or_else(|| errors::unexpected(&command, "an unknown chat"))?;
                self.show_chat(chat.chat_info);
                Ok(reference)
            }
            other => Err(crate::session::unexpected(&command, &other)),
        }
    }

    fn connect_prepared(&self, chat: ChatRef, incognito: bool, message: Option<&str>) -> Result<ChatRef> {
        let command = match chat {
            ChatRef::Direct(contact) if self.is_contact_card(contact)? => {
                // A card is connected through the address in its profile;
                // that request cannot carry a first message.
                let user = self.active_user().ok_or_else(|| AppError::NotAllowed("There is no active profile.".to_owned()))?;
                commands::connect_contact_via_address(user, incognito, contact.0)
            }
            ChatRef::Direct(contact) => commands::connect_prepared_contact(contact.0, incognito, message),
            ChatRef::Group(group) => commands::connect_prepared_group(group.0, incognito, message),
            _ => return Err(AppError::NotAllowed("This chat was not prepared from a link.".to_owned())),
        };
        match self.request(&command)? {
            Response::StartedConnectionToContact { contact } | Response::SentInvitationToContact { contact } => {
                let reference = ChatRef::Direct(ContactId(contact.contact_id));
                self.show_chat(wire::ChatInfo::Direct { contact });
                Ok(reference)
            }
            Response::StartedConnectionToGroup { group_info } => {
                let reference = ChatRef::Group(GroupId(group_info.group_id));
                self.show_chat(wire::ChatInfo::Group { group_info, group_chat_scope: None });
                Ok(reference)
            }
            other => Err(crate::session::unexpected(&command, &other)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::fixtures::{fixture, response};
    use serde_json::json;

    fn plan(json: &str) -> Value {
        serde_json::from_str::<Value>(json).unwrap()["result"]["connectionPlan"].take()
    }

    #[test]
    fn a_short_address_shows_its_owner() {
        let shown = preview(&plan(fixture!("response_connection_plan_address_short"))).unwrap();
        assert_eq!((shown.name.as_str(), shown.group, shown.business), ("alice", false, false));
        assert_eq!(shown.welcome, None);
        // A plan without link data (old-style links) has nothing to show.
        assert_eq!(preview(&json!({"type": "contactAddress", "contactAddressPlan": {"type": "ok"}})), None);
        assert_eq!(preview(&json!({"type": "groupLink", "groupLinkPlan": {"type": "ok", "groupSLinkData_": null}})), None);
    }

    #[test]
    fn previews_read_every_part_a_link_can_carry() {
        let contact = json!({"type": "contactAddress", "contactAddressPlan": {"type": "ok", "contactSLinkData_": {
            "profile": {"displayName": "shop", "fullName": "The Shop", "shortDescr": "open 9-5", "image": "data:image/jpg;base64,AA"},
            "message": {"type": "text", "text": "How can we help?"}, "business": true}}});
        let shown = preview(&contact).unwrap();
        assert_eq!((shown.full_name.as_str(), shown.description.as_str(), shown.business), ("The Shop", "open 9-5", true));
        assert_eq!(shown.welcome.as_deref(), Some("How can we help?"));
        assert_eq!(shown.image.as_deref(), Some("data:image/jpg;base64,AA"));
        let group = json!({"type": "groupLink", "groupLinkPlan": {"type": "ok", "groupSLinkInfo_": {"direct": false},
            "groupSLinkData_": {"groupProfile": {"displayName": "orchids", "fullName": "", "description": "Be nice."}}}});
        let shown = preview(&group).unwrap();
        assert!(shown.group && shown.description == "Be nice." && shown.welcome.is_none());
        assert!(matches!(link_data(&group), Some(LinkData::Group(_, false))));
    }

    #[test]
    fn a_prepared_chat_is_marked_until_it_is_connected() {
        let Response::NewPreparedChat { chat } = response(fixture!("response_new_prepared_chat")) else { panic!() };
        let row = map::chat::chat(&chat).unwrap();
        assert!(row.prepared && !row.can_send());
        assert_eq!(row.title, "alice");
        let Response::StartedConnectionToContact { contact } = response(fixture!("response_connect_prepared")) else { panic!() };
        let row = map::chat::chat_from_info(&wire::ChatInfo::Direct { contact }).unwrap();
        assert!(!row.prepared);
    }
}
