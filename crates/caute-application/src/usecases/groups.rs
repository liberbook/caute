//! Groups: creating them and managing their members.

use caute_domain::{Chat, ChatKind, ChatRef, ContactId, GroupId, Member, Role};

use super::{active_profile, chat};
use crate::events::DomainEvent;
use crate::ports::{ChatRepository, GroupDetails, Groups};
use crate::state::Store;
use crate::usecases::chats::LoadChatList;
use crate::{AppError, Result};

/// Creates a group and shows it in the chat list.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct CreateGroup<'a> {
    pub groups: &'a dyn Groups,
    pub chats: &'a dyn ChatRepository,
    pub store: &'a Store,
}

impl CreateGroup<'_> {
    pub fn execute(&self, details: &GroupDetails, incognito: bool) -> Result<ChatRef> {
        if details.display_name.trim().is_empty() {
            return Err(AppError::NotAllowed("A group needs a name.".into()));
        }
        let created = self.groups.create(active_profile(self.store)?, details, incognito)?;
        LoadChatList { chats: self.chats, store: self.store }.execute()?;
        Ok(created)
    }
}

/// What to do with a member.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberAction {
    Remove,
    SetRole(Role),
    BlockForAll(bool),
}

/// Removes, blocks or changes the role of group members.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct ManageMembers<'a> {
    pub groups: &'a dyn Groups,
    pub store: &'a Store,
}

impl ManageMembers<'_> {
    pub fn execute(&self, group: GroupId, members: &[Member], action: MemberAction) -> Result<()> {
        let ChatKind::Group { my_role, .. } = chat(self.store, ChatRef::Group(group))?.kind else {
            return Err(AppError::NotFound("The group".into()));
        };
        let allowed = members.iter().all(|member| match action {
            MemberAction::Remove => my_role.can_act_on(member.role),
            MemberAction::SetRole(role) => my_role.assignable(member.role).contains(&role),
            MemberAction::BlockForAll(_) => my_role.can_moderate() && my_role >= member.role,
        });
        if !allowed {
            return Err(AppError::NotAllowed("Your role in the group does not allow this.".into()));
        }
        let ids: Vec<_> = members.iter().map(|member| member.id).collect();
        match action {
            MemberAction::Remove => self.groups.remove_members(group, &ids),
            MemberAction::SetRole(role) => self.groups.set_role(group, &ids, role),
            MemberAction::BlockForAll(blocked) => self.groups.block_for_all(group, &ids, blocked),
        }
    }
}

/// The group's row and the user's role in it.
fn group_row(store: &Store, group: GroupId) -> Result<(Chat, Role, bool)> {
    let row = chat(store, ChatRef::Group(group))?;
    match row.kind {
        ChatKind::Group { my_role, member, .. } => Ok((row, my_role, member)),
        _ => Err(AppError::NotFound("The group".into())),
    }
}

/// Joins a group the user was invited to, or leaves one.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct GroupMembership<'a> {
    pub groups: &'a dyn Groups,
    pub store: &'a Store,
}

impl GroupMembership<'_> {
    fn set_member(&self, mut row: Chat, now: bool) {
        if let ChatKind::Group { member, invited, .. } = &mut row.kind {
            *member = now;
            *invited = false;
        }
        self.store.dispatch(&DomainEvent::ChatChanged(row));
    }

    pub fn join(&self, group: GroupId) -> Result<()> {
        let (row, _, member) = group_row(self.store, group)?;
        if member {
            return Err(AppError::NotAllowed("You are a member of this group already.".into()));
        }
        self.groups.join(group)?;
        self.set_member(row, true);
        Ok(())
    }

    pub fn leave(&self, group: GroupId) -> Result<()> {
        let (row, _, member) = group_row(self.store, group)?;
        if !member {
            return Err(AppError::NotAllowed("You are not a member of this group.".into()));
        }
        self.groups.leave(group)?;
        self.set_member(row, false);
        Ok(())
    }
}

/// Creates or deletes the link people join a group through.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct ManageGroupLink<'a> {
    pub groups: &'a dyn Groups,
    pub store: &'a Store,
}

impl ManageGroupLink<'_> {
    fn allowed(&self, group: GroupId) -> Result<()> {
        let (_, role, member) = group_row(self.store, group)?;
        if !member || !role.can_manage_members() {
            return Err(AppError::NotAllowed("Your role in the group does not allow changing its link.".into()));
        }
        Ok(())
    }

    /// The link; joining through a link never makes an admin.
    pub fn create(&self, group: GroupId, role: Role) -> Result<String> {
        self.allowed(group)?;
        if role > Role::Member {
            return Err(AppError::NotAllowed("People joining through a link can be members or observers.".into()));
        }
        self.groups.create_link(group, role)
    }

    pub fn delete(&self, group: GroupId) -> Result<()> {
        self.allowed(group)?;
        self.groups.delete_link(group)
    }
}

/// Changes a group's name, description and welcome message. Owners only.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct UpdateGroup<'a> {
    pub groups: &'a dyn Groups,
    pub store: &'a Store,
}

impl UpdateGroup<'_> {
    pub fn execute(&self, group: GroupId, details: &GroupDetails) -> Result<()> {
        let (mut row, role, member) = group_row(self.store, group)?;
        if !member || !role.can_edit_group() {
            return Err(AppError::NotAllowed("Only owners can change the group profile.".into()));
        }
        let name = details.display_name.trim();
        if name.is_empty() {
            return Err(AppError::NotAllowed("A group needs a name.".into()));
        }
        self.groups.update(group, details)?;
        name.clone_into(&mut row.title);
        self.store.dispatch(&DomainEvent::ChatChanged(row));
        Ok(())
    }
}

/// Invites a contact into a group with a role.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct InviteMember<'a> {
    pub groups: &'a dyn Groups,
    pub store: &'a Store,
}

impl InviteMember<'_> {
    pub fn execute(&self, group: GroupId, contact: ContactId, role: Role) -> Result<()> {
        let (_, mine, member) = group_row(self.store, group)?;
        if !member || !mine.can_manage_members() {
            return Err(AppError::NotAllowed("Your role in the group does not allow adding members.".into()));
        }
        if role > mine {
            return Err(AppError::NotAllowed("Nobody can give a role above their own.".into()));
        }
        // The member count of the row changes when the member joins: the
        // core reports that as an event.
        self.groups.add_member(group, contact, role)
    }
}
