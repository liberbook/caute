//! Group members and what their roles allow.

use crate::MemberId;

/// A member's role. The order is the order of authority.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Role {
    Relay,
    Observer,
    Author,
    Member,
    Moderator,
    Admin,
    Owner,
}

impl Role {
    /// Roles a person can be given by hand.
    pub const SELECTABLE: [Self; 5] = [Self::Observer, Self::Member, Self::Moderator, Self::Admin, Self::Owner];

    /// May write messages in the group.
    pub fn can_send(self) -> bool {
        self >= Self::Author
    }

    /// May delete other members' messages and block members.
    pub fn can_moderate(self) -> bool {
        self >= Self::Moderator
    }

    /// May add and remove members, and change the group link.
    pub fn can_manage_members(self) -> bool {
        self >= Self::Admin
    }

    /// May change the group profile and preferences.
    pub fn can_edit_group(self) -> bool {
        self >= Self::Owner
    }

    /// Whether a member with this role may act on a member with role `target`
    /// (remove, block, change role). Nobody acts on someone above them.
    pub fn can_act_on(self, target: Self) -> bool {
        self.can_manage_members() && self >= target
    }

    /// Roles this member may assign to a member who now has role `current`.
    pub fn assignable(self, current: Self) -> Vec<Self> {
        if !self.can_act_on(current) {
            return Vec::new();
        }
        Self::SELECTABLE.into_iter().filter(|role| *role <= self).collect()
    }
}

/// Where a member is in the life cycle of membership.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MemberStatus {
    Invited,
    PendingApproval,
    /// Joining: the connection is being established.
    Connecting,
    /// A current member.
    Active,
    Left,
    Removed,
    GroupDeleted,
    Unknown,
}

impl MemberStatus {
    /// Still (or about to be) part of the group.
    pub fn is_current(self) -> bool {
        matches!(self, Self::Invited | Self::PendingApproval | Self::Connecting | Self::Active)
    }
}

/// One member of a group, as seen by the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub id: MemberId,
    /// The name the user sees: the alias they gave this member, if any.
    pub display_name: String,
    /// The member's own name, which the others know. The one to send: an
    /// alias is private.
    pub profile_name: String,
    pub role: Role,
    pub status: MemberStatus,
    /// Blocked by the user, for the user only.
    pub blocked_by_me: bool,
    /// Blocked by a moderator, for everyone.
    pub blocked_for_all: bool,
    /// The member's picture, as a `data:image/...` URI.
    pub image: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authority_follows_role_order() {
        assert!(!Role::Observer.can_send());
        assert!(Role::Member.can_send());
        assert!(Role::Moderator.can_moderate() && !Role::Moderator.can_manage_members());
        assert!(Role::Admin.can_act_on(Role::Member));
        assert!(!Role::Admin.can_act_on(Role::Owner));
        assert!(!Role::Moderator.can_act_on(Role::Observer));
    }

    #[test]
    fn nobody_assigns_a_role_above_their_own() {
        assert_eq!(
            Role::Admin.assignable(Role::Member),
            [Role::Observer, Role::Member, Role::Moderator, Role::Admin]
        );
        assert!(Role::Admin.assignable(Role::Owner).is_empty());
        assert!(Role::Member.assignable(Role::Observer).is_empty());
    }
}
