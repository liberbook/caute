//! Reports of group members to the moderators.
//!
//! A report is a message of its own kind ([`caute_domain::Content::Report`]):
//! its text is what the reporter wrote, its quote the reported message. The
//! chat core keeps reports apart from the conversation: they are not among
//! the pages [`super::ChatRepository::messages`] returns, for the reporter
//! either. Moderators see the reports of all members, a member their own.

use caute_domain::{GroupId, Message, MessageId};

use crate::Result;

pub trait Reports: Send + Sync {
    /// The newest `count` reports of a group, oldest first. An archived
    /// report is still listed, marked as deleted ([`Message::deletion`]).
    fn list(&self, group: GroupId, count: u32) -> Result<Vec<Message>>;
    /// Archives reports: they stay listed, marked, and no longer count
    /// ([`caute_domain::ChatStats::reports`]). `for_all_moderators` archives
    /// them for the other moderators too, otherwise only for the user.
    /// Returns the reports as they are now.
    fn archive(&self, group: GroupId, reports: &[MessageId], for_all_moderators: bool) -> Result<Vec<Message>>;
    /// Archives every report not archived yet, for the user.
    fn archive_all(&self, group: GroupId) -> Result<()>;
    /// Removes reports from this device altogether.
    fn delete(&self, group: GroupId, reports: &[MessageId]) -> Result<()>;
}
