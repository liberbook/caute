//! A chat as it appears in the chat list.

use crate::{ChatRef, ConnectionId, Message, Role, TagId, Timestamp};

/// What kind of chat it is, with what only that kind has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatKind {
    /// A contact. `ready` is false until the connection is established.
    Direct { ready: bool },
    /// A group, with the user's role and whether they are a member now.
    /// `invited` marks an invitation that waits for the user to join; it
    /// tells that apart from a group the user left or was removed from.
    Group { my_role: Role, member: bool, invited: bool, members: u32 },
    /// Notes to self.
    Notes,
    /// Someone asked to connect through the user's address.
    Request,
    /// A connection in progress.
    Connection(PendingConnection),
}

/// How far a new connection has got.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConnectionStage {
    /// The link exists; nobody has used it yet.
    LinkCreated,
    /// The other side answered; keys are being agreed.
    Connecting,
    Ready,
    Failed,
}

/// A connection that is not a contact yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingConnection {
    pub id: ConnectionId,
    pub stage: ConnectionStage,
    /// True when the user created the link, false when they used someone's.
    pub initiated: bool,
    /// The invitation link, while it can still be shared.
    pub link: Option<String>,
    pub incognito: bool,
}

/// Which messages of a chat raise a notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NotificationMode {
    All,
    MentionsOnly,
    Muted,
}

/// Unread counters of one chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ChatStats {
    pub unread: u32,
    pub unread_mentions: u32,
    /// Marked unread by hand, whatever the counter says.
    pub marked_unread: bool,
    /// Reports of members waiting for a moderator (a group the user
    /// moderates); archived reports are not counted.
    pub reports: u32,
}

/// A user-defined chat list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tag {
    pub id: TagId,
    pub emoji: Option<String>,
    pub text: String,
}

/// One row of the chat list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chat {
    pub chat: ChatRef,
    pub kind: ChatKind,
    /// The name to show; a local alias wins over the profile name.
    pub title: String,
    /// The last message, for the preview line.
    pub last: Option<Message>,
    pub stats: ChatStats,
    /// When something last happened here; the list is ordered by it.
    pub updated_at: Timestamp,
    pub favorite: bool,
    pub notifications: NotificationMode,
    pub tags: Vec<TagId>,
    /// A chat with a business (through its business address): a group
    /// underneath, listed apart by the "businesses" filter.
    pub business: bool,
    /// Made from a link and not connected yet: the user sees who it is and
    /// decides whether to connect.
    pub prepared: bool,
    /// The picture of the contact or group, as a `data:image/...` URI.
    pub image: Option<String>,
}

/// The ready-made filters of the chat list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PresetFilter {
    Favorites,
    Contacts,
    Groups,
    Businesses,
    Notes,
}

impl PresetFilter {
    pub const ALL: [Self; 5] = [Self::Favorites, Self::Contacts, Self::Groups, Self::Businesses, Self::Notes];
}

impl Chat {
    /// Whether the chat belongs under a ready-made filter, as the classic
    /// app sorts them: a business chat is not listed among the groups, and
    /// requests and pending connections count as contacts.
    pub fn in_preset(&self, filter: PresetFilter) -> bool {
        match filter {
            PresetFilter::Favorites => self.favorite,
            PresetFilter::Contacts => {
                matches!(self.kind, ChatKind::Direct { .. } | ChatKind::Request | ChatKind::Connection(_))
            }
            PresetFilter::Groups => matches!(self.kind, ChatKind::Group { .. }) && !self.business,
            PresetFilter::Businesses => self.business,
            PresetFilter::Notes => self.kind == ChatKind::Notes,
        }
    }

    /// The user may write here now.
    pub fn can_send(&self) -> bool {
        match &self.kind {
            ChatKind::Direct { ready } => *ready,
            ChatKind::Group { my_role, member, .. } => *member && my_role.can_send(),
            ChatKind::Notes => true,
            ChatKind::Request | ChatKind::Connection(_) => false,
        }
    }

    /// Shown as unread in the list.
    pub fn is_unread(&self) -> bool {
        self.stats.unread > 0 || self.stats.marked_unread
    }

    /// A message with these properties should raise a notification.
    pub fn notifies(&self, mentions_me: bool) -> bool {
        match self.notifications {
            NotificationMode::All => true,
            NotificationMode::MentionsOnly => mentions_me,
            NotificationMode::Muted => false,
        }
    }

    /// Whether the chat matches what the user typed in the search field.
    pub fn matches(&self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        query.is_empty() || self.title.to_lowercase().contains(&query)
    }

    /// Order of the chat list: favourites keep their place by time like the
    /// rest; newest activity first.
    pub fn list_order(a: &Self, b: &Self) -> std::cmp::Ordering {
        b.updated_at.cmp(&a.updated_at).then_with(|| a.chat.cmp(&b.chat))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ContactId, GroupId};

    fn chat(chat: ChatRef, kind: ChatKind, at: &str) -> Chat {
        Chat {
            image: None,
            chat,
            kind,
            title: "Alice".into(),
            last: None,
            stats: ChatStats::default(),
            updated_at: Timestamp(at.into()),
            favorite: false,
            notifications: NotificationMode::All,
            tags: Vec::new(),
            business: false,
            prepared: false,
        }
    }

    #[test]
    fn preset_filters_sort_chats_as_the_classic_app_does() {
        let contact = chat(ChatRef::Direct(ContactId(1)), ChatKind::Direct { ready: true }, "");
        let request = chat(ChatRef::Request(1), ChatKind::Request, "");
        let group = chat(ChatRef::Group(GroupId(1)), ChatKind::Group { my_role: Role::Member, member: true, invited: false, members: 3 }, "");
        let mut business = group.clone();
        business.business = true;
        let mut notes = chat(ChatRef::Notes(1), ChatKind::Notes, "");
        notes.favorite = true;
        let under = |filter| [&contact, &request, &group, &business, &notes].map(|c| c.in_preset(filter));
        assert_eq!(under(PresetFilter::Contacts), [true, true, false, false, false]);
        assert_eq!(under(PresetFilter::Groups), [false, false, true, false, false]);
        assert_eq!(under(PresetFilter::Businesses), [false, false, false, true, false]);
        assert_eq!(under(PresetFilter::Notes), [false, false, false, false, true]);
        assert_eq!(under(PresetFilter::Favorites), [false, false, false, false, true]);
    }

    #[test]
    fn sending_depends_on_the_kind_of_chat() {
        let direct = |ready| chat(ChatRef::Direct(ContactId(1)), ChatKind::Direct { ready }, "");
        assert!(direct(true).can_send() && !direct(false).can_send());
        let group = |my_role, member| chat(ChatRef::Group(GroupId(1)), ChatKind::Group { my_role, member, invited: false, members: 3 }, "");
        assert!(group(Role::Member, true).can_send());
        assert!(!group(Role::Observer, true).can_send());
        assert!(!group(Role::Owner, false).can_send());
    }

    #[test]
    fn newest_chat_comes_first() {
        let mut chats = [
            chat(ChatRef::Direct(ContactId(1)), ChatKind::Direct { ready: true }, "2026-01-01T10:00:00Z"),
            chat(ChatRef::Direct(ContactId(2)), ChatKind::Direct { ready: true }, "2026-01-02T10:00:00Z"),
        ];
        chats.sort_by(Chat::list_order);
        assert_eq!(chats[0].chat, ChatRef::Direct(ContactId(2)));
    }

    #[test]
    fn muted_chats_stay_silent_and_mentions_pass_the_mentions_filter() {
        let mut c = chat(ChatRef::Group(GroupId(1)), ChatKind::Notes, "");
        c.notifications = NotificationMode::MentionsOnly;
        assert!(c.notifies(true) && !c.notifies(false));
        c.notifications = NotificationMode::Muted;
        assert!(!c.notifies(true));
        assert!(c.matches(" ali ") && !c.matches("bob"));
    }
}
