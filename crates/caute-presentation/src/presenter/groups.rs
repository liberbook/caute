//! Commands on groups and their members. What is offered follows the role
//! rules of the domain; `ManageMembers` checks them again before acting.

use caute_application::usecases::groups::MemberAction;
use caute_application::{App, Result};
use caute_domain::{ChatKind, ChatRef, ContactId, GroupId, Member, MemberId, Role};

use super::sheets::role_name;
use super::{Inbox, Presenter, Reply};
use crate::intent::Intent;
use crate::modal::{Confirm, Field, Form, FormPurpose, Menu, MenuItem, Modal, Sheet, SheetKind};

/// Reads a group's details and members and posts them to the sheet.
pub(crate) fn post_group(app: &App, inbox: &Inbox, group: GroupId) -> Result<()> {
    let details = app.queries().group_details(group)?;
    let members = app.queries().group_members(group)?;
    inbox.post(Reply::Group { group, details, members });
    Ok(())
}

/// What a member with `my_role` may do to `member`, as menu entries.
pub fn member_menu(my_role: Role, group: GroupId, member: &Member) -> Vec<MenuItem> {
    // Everyone may look at a member and deal with them personally.
    let mut items = vec![MenuItem::new("Member info: write, block for me, verify…", Intent::ShowMemberInfo(group, member.id))];
    if !member.status.is_current() {
        return items;
    }
    if !my_role.assignable(member.role).is_empty() {
        items.push(MenuItem::new("Change role…", Intent::ShowRoleMenu(group, member.id)).hint(role_name(member.role)));
    }
    if my_role.can_moderate() && my_role >= member.role {
        let (label, block) = if member.blocked_for_all { ("Unblock for all", false) } else { ("Block for all", true) };
        items.push(MenuItem::new(label, Intent::MemberAction(group, member.id, MemberAction::BlockForAll(block))));
    }
    if my_role.can_act_on(member.role) {
        items.push(MenuItem::new("Remove from group…", Intent::ConfirmRemoveMember(group, member.id)).danger());
    }
    items
}

impl Presenter {
    fn my_role(&self, group: GroupId) -> Option<Role> {
        match self.state.chat(ChatRef::Group(group))?.kind {
            ChatKind::Group { my_role, member: true, .. } => Some(my_role),
            _ => None,
        }
    }

    /// A member of the group whose info sheet is open.
    fn member(&self, group: GroupId, member: MemberId) -> Option<Member> {
        self.modals.iter().find_map(|modal| match modal {
            Modal::Sheet(Sheet { kind: SheetKind::GroupInfo { group: of, members: Some(members), .. }, .. })
                if *of == group =>
            {
                members.iter().find(|m| m.id == member).cloned()
            }
            _ => None,
        })
    }

    pub(crate) fn show_member_menu(&mut self, group: GroupId, member: MemberId) {
        let (Some(member), Some(my_role)) = (self.member(group, member), self.my_role(group)) else {
            return self.say("Only members of the group can manage its members.");
        };
        let items = member_menu(my_role, group, &member);
        self.push(Modal::Menu(Menu::new(member.display_name, items)));
    }

    pub(crate) fn show_role_menu(&mut self, group: GroupId, member: MemberId) {
        let (Some(member), Some(my_role)) = (self.member(group, member), self.my_role(group)) else {
            return;
        };
        let roles = my_role.assignable(member.role);
        let mut menu = Menu::new(
            format!("Role of {}", member.display_name),
            roles
                .iter()
                .map(|role| {
                    let item = MenuItem::new(role_name(*role), Intent::MemberAction(group, member.id, MemberAction::SetRole(*role)));
                    if *role == member.role { item.hint("current") } else { item }
                })
                .collect(),
        );
        menu.selected = roles.iter().position(|role| *role == member.role).unwrap_or(0);
        self.push(Modal::Menu(menu));
    }

    pub(crate) fn confirm_remove_member(&mut self, group: GroupId, member: MemberId) {
        let Some(found) = self.member(group, member) else {
            return;
        };
        self.push(Modal::Confirm(
            Confirm::new(
                format!("Remove {} from the group?", found.display_name),
                "Member will be removed from group - this cannot be undone!",
                "Remove",
                Intent::MemberAction(group, member, MemberAction::Remove),
            )
            .danger(),
        ));
    }

    pub(crate) fn member_action(&mut self, group: GroupId, member: MemberId, action: MemberAction) {
        let Some(member) = self.member(group, member) else {
            return;
        };
        self.ask(move |app, inbox| {
            app.manage_members().execute(group, std::slice::from_ref(&member), action)?;
            inbox.notice(match action {
                MemberAction::Remove => format!("{} was removed.", member.display_name),
                MemberAction::SetRole(role) => format!("{} is now {}.", member.display_name, role_name(role)),
                MemberAction::BlockForAll(true) => format!("{} is blocked for all.", member.display_name),
                MemberAction::BlockForAll(false) => format!("{} is unblocked.", member.display_name),
            });
            post_group(app, inbox, group)
        });
    }

    /// The roles someone the user lets in may start with: never above the user's own.
    fn grantable(&self, group: GroupId, choices: &[Role]) -> Vec<Role> {
        let mine = self.my_role(group).unwrap_or(Role::Observer);
        choices.iter().copied().filter(|role| *role <= mine).collect()
    }

    /// People who join through a link start as members or as observers, as in the classic app.
    pub(crate) fn show_link_role_menu(&mut self, group: GroupId) {
        if !self.my_role(group).is_some_and(Role::can_manage_members) {
            return self.say("Your role in the group does not allow creating its link.");
        }
        let items = self
            .grantable(group, &[Role::Member, Role::Observer])
            .into_iter()
            .map(|role| MenuItem::new(format!("New members join as {}", role_name(role)), Intent::CreateGroupLinkAs(group, role)))
            .collect();
        self.push(Modal::Menu(Menu::new("Create a group link", items)));
    }

    pub(crate) fn confirm_delete_group_link(&mut self, group: GroupId) {
        self.push(Modal::Confirm(
            Confirm::new(
                "Delete link?",
                "All group members will remain connected. Nobody will be able to join through the link any more.",
                "Delete",
                Intent::DeleteGroupLink(group),
            )
            .danger(),
        ));
    }

    /// Creates the group link for people joining with `role`, or deletes it.
    pub(crate) fn group_link(&mut self, group: GroupId, role: Option<Role>) {
        self.ask(move |app, inbox| {
            match role {
                Some(role) => {
                    app.manage_group_link().create(group, role)?;
                    inbox.notice(format!("Group link created: people join as {}.", role_name(role)));
                }
                None => {
                    app.manage_group_link().delete(group)?;
                    inbox.notice("Group link deleted.");
                }
            }
            post_group(app, inbox, group)
        });
    }

    pub(crate) fn show_invite_role_menu(&mut self, group: GroupId) {
        let current = self.modals.iter().find_map(|modal| match modal {
            Modal::Sheet(Sheet { kind: SheetKind::AddMember { role, .. }, .. }) => Some(*role),
            _ => None,
        });
        let roles = self.grantable(group, &Role::SELECTABLE);
        let mut menu = Menu::new(
            "Role of the new member",
            roles
                .iter()
                .map(|role| {
                    let item = MenuItem::new(role_name(*role), Intent::SetInviteRole(*role));
                    if Some(*role) == current { item.hint("current") } else { item }
                })
                .collect(),
        );
        menu.selected = roles.iter().position(|role| Some(*role) == current).unwrap_or(0);
        self.push(Modal::Menu(menu));
    }

    pub(crate) fn set_invite_role(&mut self, chosen: Role) {
        for modal in &mut self.modals {
            if let Modal::Sheet(Sheet { kind: SheetKind::AddMember { role, .. }, .. }) = modal {
                *role = chosen;
            }
        }
    }

    pub(crate) fn add_member(&mut self, group: GroupId, contact: ContactId, role: Role) {
        if !self.my_role(group).is_some_and(Role::can_manage_members) {
            return self.say("Your role in the group does not allow adding members.");
        }
        self.ask(move |app, inbox| {
            app.invite_member().execute(group, contact, role)?;
            inbox.post(Reply::CloseTop);
            inbox.notice(format!("Invitation sent: they will join as {}.", role_name(role)));
            post_group(app, inbox, group)
        });
    }

    pub(crate) fn show_edit_group(&mut self, group: GroupId) {
        if !self.my_role(group).is_some_and(Role::can_edit_group) {
            return self.say("Only owners can change the group profile.");
        }
        let details = self.modals.iter().find_map(|modal| match modal {
            Modal::Sheet(Sheet { kind: SheetKind::GroupInfo { group: of, details: Some(details), .. }, .. })
                if *of == group =>
            {
                Some(details.clone())
            }
            _ => None,
        });
        let details = details.unwrap_or_default();
        let fields = vec![
            Field::new("Name").with_text(details.display_name),
            Field::new("Full name").with_text(details.full_name),
            Field::new("Description").with_text(details.description),
            Field::new("Welcome message").with_text(details.welcome),
        ];
        self.push(Modal::Form(Form::new("Edit group profile", FormPurpose::EditGroup(group), fields).submit("Save")));
    }

    pub(crate) fn show_new_group(&mut self) {
        let fields = vec![Field::new("Group name"), Field::new("Description (optional)")];
        let (title, note) = if self.incognito() {
            (
                "Create a group (incognito)",
                "You become the owner. The members see a random profile name instead of yours; contacts cannot be invited to such a group, only people with its link join.",
            )
        } else {
            ("Create a group", "You become the owner and can invite contacts or create a group link.")
        };
        let form = Form::new(title, FormPurpose::NewGroup, fields).note(note).submit("Create");
        self.push(Modal::Form(form));
    }

    pub(crate) fn confirm_leave(&mut self, group: GroupId) {
        self.push(Modal::Confirm(
            Confirm::new(
                "Leave group?",
                "You will stop receiving messages from this group. Chat history will be preserved.",
                "Leave",
                Intent::LeaveGroup(group),
            )
            .danger(),
        ));
    }

    /// Leaves (`join` false) or joins a group.
    pub(crate) fn membership(&mut self, group: GroupId, join: bool) {
        self.ask(move |app, inbox| {
            if join {
                app.group_membership().join(group)?;
            } else {
                app.group_membership().leave(group)?;
            }
            inbox.notice(if join { "You joined the group." } else { "You left the group." });
            post_group(app, inbox, group)
        });
    }
}
