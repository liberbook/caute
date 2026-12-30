//! Reports of group members: reading them and putting them away.

use caute_domain::{ChatKind, ChatRef, Direction, GroupId, Message, MessageId, Role};

use super::chat;
use crate::events::DomainEvent;
use crate::ports::Reports;
use crate::state::Store;
use crate::{AppError, Result};

/// Reports shown at a time; a group rarely has more waiting.
pub const REPORTS_PAGE: u32 = 200;

fn my_role(store: &Store, group: GroupId) -> Result<Role> {
    match chat(store, ChatRef::Group(group))?.kind {
        ChatKind::Group { my_role, .. } => Ok(my_role),
        _ => Err(AppError::NotFound("The group".into())),
    }
}

/// Whether a member with `role` may archive this report: moderators, and
/// only what others reported (the user's own report is not theirs to judge).
pub fn can_archive(role: Role, report: &Message) -> bool {
    role.can_moderate() && report.direction() == Direction::Received && report.deletion.is_none()
}

/// The reports of a group: all of them for a moderator, the user's own for
/// any other member. Also brings the counter of the chat up to date.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct LoadReports<'a> {
    pub reports: &'a dyn Reports,
    pub store: &'a Store,
}

impl LoadReports<'_> {
    pub fn execute(&self, group: GroupId) -> Result<Vec<Message>> {
        let role = my_role(self.store, group)?;
        let reports = self.reports.list(group, REPORTS_PAGE)?;
        if role.can_moderate() {
            let waiting = reports.iter().filter(|report| can_archive(role, report)).count() as u32;
            if let Ok(mut row) = chat(self.store, ChatRef::Group(group)) {
                row.stats.reports = waiting;
                self.store.dispatch(&DomainEvent::ChatChanged(row));
            }
        }
        Ok(reports)
    }
}

/// Which reports to put away.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Archive {
    /// These, for the user only or for every moderator.
    Chosen { reports: Vec<MessageId>, for_all_moderators: bool },
    /// Every report that waits, for the user.
    All,
}

/// Archives reports. Only moderators may; the counter of the chat follows.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct ArchiveReports<'a> {
    pub reports: &'a dyn Reports,
    pub store: &'a Store,
}

impl ArchiveReports<'_> {
    pub fn execute(&self, group: GroupId, which: Archive) -> Result<Vec<Message>> {
        if !my_role(self.store, group)?.can_moderate() {
            return Err(AppError::NotAllowed("Only moderators can archive reports.".into()));
        }
        match which {
            Archive::Chosen { reports, .. } if reports.is_empty() => {}
            Archive::Chosen { reports, for_all_moderators } => {
                self.reports.archive(group, &reports, for_all_moderators)?;
            }
            Archive::All => self.reports.archive_all(group)?,
        }
        LoadReports { reports: self.reports, store: self.store }.execute(group)
    }
}

/// Removes reports from this device: a moderator any of them, a member
/// their own. Returns the reports that are left.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct DeleteReports<'a> {
    pub reports: &'a dyn Reports,
    pub store: &'a Store,
}

impl DeleteReports<'_> {
    pub fn execute(&self, group: GroupId, reports: &[MessageId]) -> Result<Vec<Message>> {
        my_role(self.store, group)?;
        if !reports.is_empty() {
            self.reports.delete(group, reports)?;
            self.store.dispatch(&DomainEvent::MessagesRemoved { chat: ChatRef::Group(group), ids: reports.to_vec() });
        }
        LoadReports { reports: self.reports, store: self.store }.execute(group)
    }
}
