//! One group member in detail, who reacted, the group link's role, and
//! editing chat lists.

use serde_json::Value;

use caute_application::ports::{GroupLinkDetails, GroupLinks, GroupMembers, MemberDetails, ReactionDetails, Reactor, TagEditor};
use caute_application::{AppError, Result};
use caute_domain::{ChatRef, ContactId, GroupId, MemberId, MessageId, Reaction, Role, Tag, TagId, Timestamp};
use caute_wire::commands;
use caute_wire::model as wire;

use crate::errors;
use crate::gateway::CoreGateway;
use crate::map;
use crate::map::event::Outcome;

/// The link in the form people share: the short one when there is one.
pub(crate) fn preferred_link(conn_link: &Value) -> Option<String> {
    let short = conn_link.get("connShortLink").and_then(Value::as_str).filter(|link| !link.is_empty());
    short.or_else(|| conn_link.get("connFullLink").and_then(Value::as_str)).map(str::to_owned)
}

fn host(address: &str) -> &str {
    let after = address.rsplit_once('@').map_or(address, |(_, host)| host);
    after.split(',').next().unwrap_or(after)
}

/// A member for the member screen, from a `groupMemberInfo` answer.
pub(crate) fn member_details(result: &Value) -> Result<MemberDetails> {
    let raw = &result["member"];
    let member: wire::GroupMember =
        serde_json::from_value(raw.clone()).map_err(|error| AppError::Core(format!("unreadable member from the chat core: {error}")))?;
    let mut facts = Vec::new();
    let stats = &result["connectionStats_"];
    for (label, list, field) in [("Receiving via", "rcvQueuesInfo", "rcvServer"), ("Sending via", "sndQueuesInfo", "sndServer")] {
        let hosts: Vec<&str> =
            stats[list].as_array().into_iter().flatten().filter_map(|queue| queue[field].as_str()).map(host).collect();
        if !hosts.is_empty() {
            facts.push((label.to_owned(), hosts.join(", ")));
        }
    }
    // In the user's words, as for a contact; without a connection to the
    // member (their messages come through others) nothing is claimed.
    if let Some(status) = raw["activeConn"]["connStatus"]["type"].as_str() {
        let state = match status {
            "ready" => "connected",
            "sndReady" => "connected, waiting for the member",
            "deleted" | "failed" => "failed",
            _ => "connecting",
        };
        facts.push(("Connection".to_owned(), state.to_owned()));
    }
    Ok(MemberDetails {
        member: map::group::member(&member),
        full_name: raw["memberProfile"]["fullName"].as_str().unwrap_or_default().to_owned(),
        contact: raw["memberContactId"].as_i64().map(ContactId),
        verified: raw["activeConn"]["connectionCode"].is_object(),
        facts,
    })
}

/// Everyone in the core's answer, the user's own membership included when
/// it is there: the core keeps the user's reactions with everyone else's.
pub(crate) fn reactors(result: &Value) -> Vec<Reactor> {
    let list = result["memberReactions"].as_array().into_iter().flatten();
    list.filter_map(|entry| {
        let member: wire::GroupMember = serde_json::from_value(entry["groupMember"].clone()).ok()?;
        Some(Reactor {
            member: MemberId(member.group_member_id),
            name: map::group::member_name(&member),
            me: member.member_category == "user",
            at: Timestamp(entry["reactionTs"].as_str().unwrap_or_default().to_owned()),
        })
    })
    .collect()
}

pub(crate) fn group_link(result: &Value) -> Option<GroupLinkDetails> {
    let link = &result["groupLink"];
    Some(GroupLinkDetails {
        link: preferred_link(&link["connLinkContact"])?,
        role: map::group::role(link["acceptMemberRole"].as_str().unwrap_or("member")),
    })
}

impl GroupMembers for CoreGateway {
    fn info(&self, group: GroupId, member: MemberId) -> Result<MemberDetails> {
        member_details(&self.value(&commands::group_member_info(group.0, member.0))?)
    }

    fn block_for_me(&self, group: GroupId, member: MemberId, blocked: bool) -> Result<()> {
        self.perform(&commands::member_settings(group.0, member.0, !blocked))
    }

    fn security_code(&self, group: GroupId, member: MemberId) -> Result<String> {
        let result = self.value(&commands::get_group_member_code(group.0, member.0))?;
        result["connectionCode"].as_str().map(str::to_owned).ok_or_else(|| errors::unexpected("/_get code", "no code"))
    }

    fn verify(&self, group: GroupId, member: MemberId, code: Option<&str>) -> Result<bool> {
        let result = self.value(&commands::verify_group_member(group.0, member.0, code.map(str::trim)))?;
        Ok(result["verified"].as_bool().unwrap_or(false))
    }

    fn direct_chat(&self, group: GroupId, member: MemberId, first_message: &str) -> Result<ChatRef> {
        if let Some(contact) = GroupMembers::info(self, group, member)?.contact {
            return Ok(ChatRef::Direct(contact));
        }
        let created = self.value(&commands::create_member_contact(group.0, member.0))?;
        let contact = created["contact"]["contactId"].as_i64().ok_or_else(|| errors::unexpected("/_create member contact", "no contact"))?;
        // The contact exists only on this side until the invitation is sent.
        let message = Some(first_message.trim()).filter(|text| !text.is_empty());
        let invited = self.value(&commands::invite_member_contact(contact, message))?;
        let shown = if invited["contact"].is_object() { &invited["contact"] } else { &created["contact"] };
        if let Ok(contact) = serde_json::from_value::<wire::Contact>(shown.clone()) {
            self.announce(vec![Outcome::ChatRow(Box::new(wire::ChatInfo::Direct { contact: Box::new(contact) }))]);
        }
        Ok(ChatRef::Direct(ContactId(contact)))
    }
}

impl ReactionDetails for CoreGateway {
    fn reactors(&self, group: GroupId, message: MessageId, reaction: &Reaction) -> Result<Vec<Reactor>> {
        let user = self.active_user().ok_or_else(|| AppError::Core("There is no active profile.".to_owned()))?;
        Ok(reactors(&self.value(&commands::reaction_members(user, group.0, message.0, &reaction.0))?))
    }
}

impl GroupLinks for CoreGateway {
    fn link(&self, group: GroupId) -> Result<Option<GroupLinkDetails>> {
        match self.ask_value(&commands::get_group_link(group.0))? {
            Ok(result) => Ok(group_link(&result)),
            // "The group has no link" is an answer, not a failure. (The
            // error carries the whole group, so the tag is looked for.)
            Err(error) if error.has_tag("groupLinkNotFound") => Ok(None),
            Err(error) => Err(errors::chat_error(&error)),
        }
    }

    fn set_role(&self, group: GroupId, role: Role) -> Result<GroupLinkDetails> {
        let result = self.value(&commands::group_link_member_role(group.0, map::group::role_name(role)))?;
        group_link(&result).ok_or_else(|| errors::unexpected("/_set link role", "no link"))
    }
}

impl CoreGateway {
    fn active_tags(&self) -> Result<Vec<Tag>> {
        let user = self.active_user().ok_or_else(|| AppError::Core("There is no active profile.".to_owned()))?;
        caute_application::ports::ChatRepository::tags(self, caute_domain::ProfileId(user))
    }
}

impl TagEditor for CoreGateway {
    fn update(&self, tag: TagId, emoji: Option<&str>, text: &str) -> Result<Vec<Tag>> {
        self.perform(&commands::update_chat_tag(tag.0, emoji, text))?;
        self.active_tags()
    }

    fn reorder(&self, order: &[TagId]) -> Result<Vec<Tag>> {
        let ids: Vec<i64> = order.iter().map(|tag| tag.0).collect();
        self.perform(&commands::reorder_chat_tags(&ids))?;
        self.active_tags()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::fixtures::fixture;

    fn result(json: &str) -> Value {
        serde_json::from_str::<Value>(json).unwrap()["result"].take()
    }

    #[test]
    fn a_recorded_member_reads_as_details() {
        let details = member_details(&result(fixture!("response_group_member_info"))).unwrap();
        assert_eq!((details.member.display_name.as_str(), details.member.role), ("bob", Role::Admin));
        // Recorded while the member was blocked for the user.
        assert!(details.member.blocked_by_me);
        assert_eq!(details.contact, Some(ContactId(3)));
        assert!(!details.verified);
        let fact = |label: &str| details.facts.iter().find(|(l, _)| l == label).map(|(_, value)| value.as_str());
        assert_eq!(fact("Receiving via"), Some("smp12.simplex.im"));
        assert_eq!(fact("Sending via"), Some("smp8.simplex.im"));
        assert_eq!(fact("Connection"), Some("connected"));
        assert!(member_details(&serde_json::json!({})).is_err());
    }

    #[test]
    fn recorded_reactions_name_who_reacted() {
        let listed = reactors(&result(fixture!("response_reaction_members")));
        assert_eq!(listed.len(), 1);
        assert_eq!((listed[0].member, listed[0].name.as_str()), (MemberId(2), "bob"));
        assert_eq!(listed[0].at.date(), "2026-12-21");
        assert!(!listed[0].me);
        assert!(reactors(&serde_json::json!({})).is_empty());
    }

    // R5
    #[test]
    fn the_users_own_reaction_is_known_and_names_are_cleaned() {
        // The recorded answer with the user's membership as the core writes it
        // (`memberCategory`, as in every recorded group), and with an alias.
        let mut answer = result(fixture!("response_reaction_members"));
        let list = answer["memberReactions"].as_array_mut().unwrap();
        let mut own = list[0].clone();
        own["groupMember"]["groupMemberId"] = 1.into();
        own["groupMember"]["memberCategory"] = "user".into();
        own["groupMember"]["memberProfile"]["displayName"] = "ali\u{202E}ce".into();
        list.push(own);
        list[0]["groupMember"]["memberProfile"]["localAlias"] = "Bobby".into();
        let listed = reactors(&answer);
        let found: Vec<_> = listed.iter().map(|r| (r.member.0, r.name.as_str(), r.me)).collect();
        assert_eq!(found, [(2, "Bobby", false), (1, "alice", true)]);
    }

    #[test]
    fn the_group_link_comes_with_its_role_and_in_its_short_form() {
        let created = group_link(&result(fixture!("response_group_link_created_short"))).unwrap();
        assert!(created.link.starts_with("https://smp12.simplex.im/g#"));
        assert_eq!(created.role, Role::Member);
        assert_eq!(group_link(&result(fixture!("response_group_link_role"))).unwrap().role, Role::Observer);
        let old = serde_json::json!({"connFullLink": "simplex:/contact#x"});
        assert_eq!(preferred_link(&old).as_deref(), Some("simplex:/contact#x"));
        assert_eq!(preferred_link(&serde_json::json!({})), None);
    }
}
