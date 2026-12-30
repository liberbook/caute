//! Dealing with one group member, the group link's role, and chat lists.

use caute_domain::{ChatKind, ChatRef, GroupFeature, GroupId, Member, Role, TagId};

use super::chat;
use crate::events::DomainEvent;
use crate::ports::{ChatPreferences, ChatRepository, GroupLinkDetails, GroupLinks, GroupMembers, TagEditor};
use crate::state::Store;
use crate::{AppError, Result};

fn my_role(store: &Store, group: GroupId) -> Result<(Role, bool)> {
    match chat(store, ChatRef::Group(group))?.kind {
        ChatKind::Group { my_role, member, .. } => Ok((my_role, member)),
        _ => Err(AppError::NotFound("The group".into())),
    }
}

/// Hides a member's messages for the user only, or shows them again.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct BlockMember<'a> {
    pub members: &'a dyn GroupMembers,
    pub store: &'a Store,
}

impl BlockMember<'_> {
    pub fn execute(&self, group: GroupId, member: &Member, blocked: bool) -> Result<()> {
        my_role(self.store, group)?;
        if member.blocked_by_me == blocked {
            return Ok(());
        }
        self.members.block_for_me(group, member.id, blocked)
    }
}

/// Opens a direct chat with a group member.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct MessageMember<'a> {
    pub members: &'a dyn GroupMembers,
    pub chats: &'a dyn ChatRepository,
    pub preferences: &'a dyn ChatPreferences,
    pub store: &'a Store,
}

impl MessageMember<'_> {
    pub fn execute(&self, group: GroupId, member: &Member, first_message: &str) -> Result<ChatRef> {
        let (role, is_member) = my_role(self.store, group)?;
        // A chat that exists is opened, whatever the group says now.
        if let Some(contact) = self.members.info(group, member.id)?.contact {
            return Ok(ChatRef::Direct(contact));
        }
        if !is_member || !member.status.is_current() {
            return Err(AppError::NotAllowed("Only current members of the group can be written to.".into()));
        }
        if !self.preferences.group(group)?.allows(GroupFeature::DirectMessages, role) {
            return Err(AppError::NotAllowed("Direct messages between members are not allowed in this group.".into()));
        }
        let chat = self.members.direct_chat(group, member.id, first_message.trim())?;
        // A new chat row: the port gives only its reference, and its title,
        // kind and time are the core's to decide. Reading the list is the
        // simplest correct way to show it at once.
        crate::usecases::chats::LoadChatList { chats: self.chats, store: self.store }.execute()?;
        Ok(chat)
    }
}

/// Changes the role people get who join through the group link.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct ChangeGroupLinkRole<'a> {
    pub links: &'a dyn GroupLinks,
    pub store: &'a Store,
}

impl ChangeGroupLinkRole<'_> {
    /// The roles a link can give: joining through a link never makes an admin.
    pub const ROLES: [Role; 2] = [Role::Member, Role::Observer];

    pub fn execute(&self, group: GroupId, role: Role) -> Result<GroupLinkDetails> {
        let (mine, _) = my_role(self.store, group)?;
        if !mine.can_manage_members() {
            return Err(AppError::NotAllowed("Your role in the group does not allow changing its link.".into()));
        }
        if !Self::ROLES.contains(&role) {
            return Err(AppError::NotAllowed("People joining through a link can be members or observers.".into()));
        }
        self.links.set_role(group, role)
    }
}

/// Renames and reorders the user's chat lists.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct EditTags<'a> {
    pub tags: &'a dyn TagEditor,
    pub chats: &'a dyn ChatRepository,
    pub store: &'a Store,
}

impl EditTags<'_> {
    fn check_name(&self, tag: Option<TagId>, text: &str) -> Result<()> {
        if text.is_empty() {
            return Err(AppError::NotAllowed("A list needs a name.".into()));
        }
        let taken = self.store.read(|state| state.tags.iter().any(|known| Some(known.id) != tag && known.text == text));
        if taken {
            return Err(AppError::NotAllowed("Another list has this name already.".into()));
        }
        Ok(())
    }

    /// Creates a list.
    pub fn create(&self, emoji: Option<&str>, text: &str) -> Result<()> {
        let text = text.trim();
        self.check_name(None, text)?;
        let emoji = emoji.map(str::trim).filter(|emoji| !emoji.is_empty());
        let tags = self.chats.create_tag(emoji, text)?;
        self.store.dispatch(&DomainEvent::TagsChanged(tags));
        Ok(())
    }

    /// Deletes a list; the chats in it stay.
    pub fn delete(&self, tag: TagId) -> Result<()> {
        let (tags, rows) = self.store.read(|state| {
            let rows: Vec<_> = state.chats.iter().filter(|row| row.tags.contains(&tag)).cloned().collect();
            (state.tags.iter().filter(|known| known.id != tag).cloned().collect::<Vec<_>>(), rows)
        });
        self.chats.delete_tag(tag)?;
        self.store.dispatch(&DomainEvent::TagsChanged(tags));
        for mut row in rows {
            row.tags.retain(|known| *known != tag);
            self.store.dispatch(&DomainEvent::ChatChanged(row));
        }
        Ok(())
    }

    pub fn rename(&self, tag: TagId, emoji: Option<&str>, text: &str) -> Result<()> {
        let text = text.trim();
        self.check_name(Some(tag), text)?;
        let emoji = emoji.map(str::trim).filter(|emoji| !emoji.is_empty());
        let tags = self.tags.update(tag, emoji, text)?;
        self.store.dispatch(&DomainEvent::TagsChanged(tags));
        Ok(())
    }

    /// `order` must name every list exactly once.
    pub fn reorder(&self, order: &[TagId]) -> Result<()> {
        let mut known: Vec<TagId> = self.store.read(|state| state.tags.iter().map(|tag| tag.id).collect());
        let mut wanted = order.to_vec();
        known.sort();
        wanted.sort();
        if known != wanted {
            return Err(AppError::NotAllowed("The new order must contain every list once.".into()));
        }
        let tags = self.tags.reorder(order)?;
        self.store.dispatch(&DomainEvent::TagsChanged(tags));
        Ok(())
    }
}

/// Compares a group member's security code; `None` clears the mark.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct VerifyMember<'a> {
    pub members: &'a dyn GroupMembers,
    pub store: &'a Store,
}

impl VerifyMember<'_> {
    /// Whether the member is verified now.
    pub fn execute(&self, group: GroupId, member: caute_domain::MemberId, code: Option<&str>) -> Result<bool> {
        my_role(self.store, group)?;
        let code = code.map(str::trim);
        if code == Some("") {
            return Err(AppError::NotAllowed("Type the member's code.".into()));
        }
        self.members.verify(group, member, code)
    }
}
