//! The chat domain: what a profile, a chat, a message and a file transfer are,
//! and the rules that hold whatever the user interface or the chat core look
//! like. Plain data and pure functions: no IO, no JSON, no dependencies.

mod chat;
mod file;
mod group;
mod ids;
mod link;
mod message;
mod preferences;
mod profile;
pub mod sanitize;
mod secret;
mod text;

pub use chat::{Chat, ChatKind, ChatStats, ConnectionStage, NotificationMode, PendingConnection, PresetFilter, Tag};
pub use file::{FileTransfer, TransferDirection, TransferState};
pub use group::{Member, MemberStatus, Role};
pub use ids::{ChatRef, ConnectionId, ContactId, FileId, GroupId, MemberId, MessageId, ProfileId, TagId, Timestamp};
pub use link::{classify_link, link_text_differs, LinkKind, LinkRefusal};
pub use message::{
    Content, Deletion, DeleteMode, Delivery, Direction, Message, Quote, Reaction, ReactionCount, Sender,
};
pub use preferences::{
    passphrase_problem, Allow, ContactFeature, ContactFeatureState, ContactPreferences, ContactPreferencesUpdate,
    GroupFeature, GroupFeatureState, GroupPreferences,
};
pub use profile::Profile;
pub use secret::{wipe, Secret};
pub use text::{Format, FormattedText, Span};
