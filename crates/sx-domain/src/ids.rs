//! Identifiers. Each kind has its own type so they cannot be mixed up.

use std::fmt;

macro_rules! id {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(pub i64);

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }
    };
}

id!(/// A user profile on this device.
    ProfileId);
id!(/// A contact of one profile.
    ContactId);
id!(/// A group of one profile.
    GroupId);
id!(/// A member inside one group.
    MemberId);
id!(/// A message (or any other item) inside one chat.
    MessageId);
id!(/// A file attached to a message.
    FileId);
id!(/// A connection that has not become a contact yet.
    ConnectionId);
id!(/// A user-defined chat list ("tag").
    TagId);

/// A moment in time, kept as the core gives it (RFC 3339, UTC).
/// These strings sort chronologically, which is all the domain needs.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Timestamp(pub String);

impl Timestamp {
    /// `HH:MM` of the timestamp, for message rows.
    pub fn clock(&self) -> &str {
        self.0.get(11..16).unwrap_or("")
    }

    /// `YYYY-MM-DD` of the timestamp, for date separators.
    pub fn date(&self) -> &str {
        self.0.get(..10).unwrap_or("")
    }
}

/// Which chat something belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ChatRef {
    /// A conversation with one contact.
    Direct(ContactId),
    /// A group conversation.
    Group(GroupId),
    /// The private "notes to self" folder.
    Notes(i64),
    /// A contact request waiting for an answer.
    Request(i64),
    /// A connection in progress.
    Connection(ConnectionId),
}

impl ChatRef {
    /// Whether messages can be read and written here.
    pub fn is_conversation(&self) -> bool {
        matches!(self, Self::Direct(_) | Self::Group(_) | Self::Notes(_))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamp_parts() {
        let ts = Timestamp("2026-12-21T13:25:49.487905016Z".into());
        assert_eq!(ts.clock(), "13:25");
        assert_eq!(ts.date(), "2026-12-21");
        assert_eq!(Timestamp::default().clock(), "");
    }

    #[test]
    fn only_conversations_hold_messages() {
        assert!(ChatRef::Group(GroupId(1)).is_conversation());
        assert!(!ChatRef::Connection(ConnectionId(1)).is_conversation());
    }
}
