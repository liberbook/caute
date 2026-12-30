//! Groups and their members.

use caute_application::ports::{GroupDetails, Groups};
use caute_application::Result;
use caute_domain::{ChatRef, ContactId, GroupId, Member, MemberId, ProfileId, Role};
use caute_wire::commands;
use caute_wire::model as wire;
use caute_wire::responses::Response;

use crate::errors;
use crate::gateway::CoreGateway;
use crate::map;
use crate::session::unexpected;

fn ids(members: &[MemberId]) -> Vec<i64> {
    members.iter().map(|member| member.0).collect()
}

impl CoreGateway {
    fn group_profile(&self, group: GroupId) -> Result<wire::GroupProfile> {
        let command = commands::group_info(group.0);
        match self.request(&command)? {
            Response::GroupInfo { group_info } => Ok(group_info.group_profile),
            other => Err(unexpected(&command, &other)),
        }
    }

    /// The group's link when it has one and the user may see it.
    fn group_link(&self, group: GroupId) -> Option<String> {
        match self.request(&commands::get_group_link(group.0)) {
            Ok(Response::GroupLink { group_link, .. }) => Some(group_link.conn_link_contact.preferred().to_owned()),
            _ => None,
        }
    }

    /// Runs a command that changes a group; its row (role, member count,
    /// membership) is rebuilt for the application from the answer.
    fn change_group(&self, command: &str) -> Result<()> {
        let response = self.request(command)?;
        self.announce_response(response);
        Ok(())
    }
}

impl Groups for CoreGateway {
    fn create(&self, profile: ProfileId, details: &GroupDetails, incognito: bool) -> Result<ChatRef> {
        let command = commands::new_group(profile.0, incognito, &map::group::new_profile(details));
        match self.request(&command)? {
            Response::GroupCreated { group_info } => Ok(ChatRef::Group(GroupId(group_info.group_id))),
            other => Err(unexpected(&command, &other)),
        }
    }

    fn details(&self, group: GroupId) -> Result<GroupDetails> {
        Ok(map::group::details(&self.group_profile(group)?, self.group_link(group)))
    }

    fn update(&self, group: GroupId, details: &GroupDetails) -> Result<()> {
        // The stored profile is changed and sent back whole, so the picture
        // and the preferences the form does not show are kept.
        let profile = map::group::updated_profile(self.group_profile(group)?, details);
        self.change_group(&commands::update_group_profile(group.0, &profile))
    }

    fn members(&self, group: GroupId) -> Result<Vec<Member>> {
        let command = commands::list_members(group.0);
        match self.request(&command)? {
            Response::GroupMembers { group } => Ok(group.members.iter().map(map::group::member).collect()),
            other => Err(unexpected(&command, &other)),
        }
    }

    fn add_member(&self, group: GroupId, contact: ContactId, role: Role) -> Result<()> {
        self.change_group(&commands::add_member(group.0, contact.0, map::group::role_name(role)))
    }

    fn remove_members(&self, group: GroupId, members: &[MemberId]) -> Result<()> {
        self.change_group(&commands::remove_members(group.0, &ids(members), false))
    }

    fn set_role(&self, group: GroupId, members: &[MemberId], role: Role) -> Result<()> {
        self.change_group(&commands::members_role(group.0, &ids(members), map::group::role_name(role)))
    }

    fn block_for_all(&self, group: GroupId, members: &[MemberId], blocked: bool) -> Result<()> {
        self.change_group(&commands::block_members_for_all(group.0, &ids(members), blocked))
    }

    fn join(&self, group: GroupId) -> Result<()> {
        self.change_group(&commands::join_group(group.0))
    }

    fn leave(&self, group: GroupId) -> Result<()> {
        self.change_group(&commands::leave_group(group.0))
    }

    fn create_link(&self, group: GroupId, role: Role) -> Result<String> {
        let command = commands::create_group_link(group.0, map::group::role_name(role));
        match self.ask(&command)? {
            Ok(Response::GroupLinkCreated { group_link, .. }) => Ok(group_link.conn_link_contact.preferred().to_owned()),
            Ok(other) => Err(unexpected(&command, &other)),
            // Asked twice: the link that exists is the answer.
            Err(error) if error.reason() == "duplicateGroupLink" => {
                self.group_link(group).ok_or_else(|| errors::chat_error(&error))
            }
            Err(error) => Err(errors::chat_error(&error)),
        }
    }

    fn delete_link(&self, group: GroupId) -> Result<()> {
        self.perform(&commands::delete_group_link(group.0))
    }
}
