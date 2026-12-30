//! More about groups: one member in detail, who reacted, the link's role,
//! and editing the user's chat lists (tags).

use caute_domain::{ChatRef, ContactId, GroupId, Member, MemberId, MessageId, Reaction, Role, Tag, TagId, Timestamp};

use crate::Result;

/// One member for the member screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberDetails {
    pub member: Member,
    pub full_name: String,
    /// The direct chat with this member, when there is one.
    pub contact: Option<ContactId>,
    /// The security code was compared and matched.
    pub verified: bool,
    /// Remaining facts as label and value (servers, connection state, ...).
    pub facts: Vec<(String, String)>,
}

/// Someone who added a reaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reactor {
    pub member: MemberId,
    pub name: String,
    /// It is the user.
    pub me: bool,
    pub at: Timestamp,
}

/// The link people join a group through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupLinkDetails {
    pub link: String,
    /// The role a person joining through the link gets.
    pub role: Role,
}

/// One member of a group, as the user deals with them personally.
pub trait GroupMembers: Send + Sync {
    fn info(&self, group: GroupId, member: MemberId) -> Result<MemberDetails>;
    /// Hides (or shows again) a member's messages for the user only.
    fn block_for_me(&self, group: GroupId, member: MemberId, blocked: bool) -> Result<()>;
    /// The security code to compare with the member's.
    fn security_code(&self, group: GroupId, member: MemberId) -> Result<String>;
    /// Marks the member verified when `code` matches; `None` clears the mark.
    fn verify(&self, group: GroupId, member: MemberId, code: Option<&str>) -> Result<bool>;
    /// Opens a direct chat with a member: the existing one, or a new one
    /// whose invitation carries `first_message`.
    fn direct_chat(&self, group: GroupId, member: MemberId, first_message: &str) -> Result<ChatRef>;
}

/// Who reacted to a group message.
pub trait ReactionDetails: Send + Sync {
    fn reactors(&self, group: GroupId, message: MessageId, reaction: &Reaction) -> Result<Vec<Reactor>>;
}

/// The group link with its role.
/// ([`crate::ports::Groups::create_link`] and `delete_link` make and remove it.)
pub trait GroupLinks: Send + Sync {
    fn link(&self, group: GroupId) -> Result<Option<GroupLinkDetails>>;
    fn set_role(&self, group: GroupId, role: Role) -> Result<GroupLinkDetails>;
}

/// Renaming and ordering the user's chat lists.
/// ([`crate::ports::ChatRepository`] creates and deletes them.)
pub trait TagEditor: Send + Sync {
    /// Both return every tag of the active profile, in the user's order.
    fn update(&self, tag: TagId, emoji: Option<&str>, text: &str) -> Result<Vec<Tag>>;
    fn reorder(&self, order: &[TagId]) -> Result<Vec<Tag>>;
}
