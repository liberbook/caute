//! The fake of the reports, chat-opening and data-reset ports.

use std::collections::HashMap;

use caute_domain::{ChatRef, Content, Deletion, Delivery, Direction, GroupId, Message, MessageId, Quote, Role, Sender};

use super::{FakeBackend, World};
use crate::events::DomainEvent;
use crate::ports::{ChatOpening, DataReset, OpeningPage, Reports};
use crate::Result;

/// The data behind these ports.
#[derive(Default)]
pub(crate) struct ReportData {
    /// Reports are kept apart from the conversation, as the core keeps them.
    reports: HashMap<GroupId, Vec<Message>>,
    /// The profiles deleted, and whether their server data went too.
    pub(crate) deleted_profiles: Vec<(caute_domain::ProfileId, bool)>,
    /// The mentions each sent message went out with.
    pub(crate) sent_mentions: Vec<Vec<(String, caute_domain::MemberId)>>,
}

impl World {
    /// Makes the report of a message; `sender` is who reports.
    fn new_report(&mut self, group: GroupId, sender: Sender, of: MessageId, reason: &str, text: &str) -> Result<Message> {
        let chat = ChatRef::Group(group);
        let reported = self.message_mut(chat, of)?.clone();
        let quote = Quote { message: Some(of), author: self.author(chat, &reported.sender), text: reported.text.to_plain() };
        let now = self.now();
        let mut report = self.new_message(sender, text, now);
        report.content = Content::Report { reason: reason.to_owned() };
        report.quote = Some(quote);
        report.editable = false;
        report.deletable_for_everyone = false;
        Ok(report)
    }

    /// Recounts the reports that wait for the user as a moderator.
    fn count_reports(&mut self, group: GroupId) {
        let waiting = self.reports.reports.get(&group).map_or(0, |reports| {
            reports.iter().filter(|r| r.direction() == Direction::Received && r.deletion.is_none()).count()
        });
        if let Ok(entry) = self.chat_mut(ChatRef::Group(group)) {
            entry.chat.stats.reports = waiting as u32;
        }
    }

    pub(crate) fn add_my_report(&mut self, group: GroupId, of: MessageId, reason: &str, text: &str) -> Result<()> {
        let report = self.new_report(group, Sender::Me, of, reason, text)?;
        self.reports.reports.entry(group).or_default().push(report);
        Ok(())
    }
}

impl FakeBackend {
    /// The profiles deleted so far, each with whether its connections on
    /// the servers were deleted too.
    pub fn deleted_profiles(&self) -> Vec<(caute_domain::ProfileId, bool)> {
        self.world().reports.deleted_profiles.clone()
    }

    /// The members the last sent message mentioned, as the core was told.
    pub fn last_sent_mentions(&self) -> Vec<(String, caute_domain::MemberId)> {
        self.world().reports.sent_mentions.last().cloned().unwrap_or_default()
    }

    /// A member reports a message of the group to the moderators (the user
    /// is one in the seeded "Rust" group). The chat's counter goes up.
    pub fn receive_report(&self, group: GroupId, reporter: &str, of: MessageId, reason: &str, text: &str) -> Result<Message> {
        let mut world = self.world();
        let sender = Sender::Member { id: caute_domain::MemberId(world.id()), name: reporter.to_owned(), role: Role::Member };
        let mut report = world.new_report(group, sender, of, reason, text)?;
        report.delivery = Delivery::Read;
        world.reports.reports.entry(group).or_default().push(report.clone());
        world.count_reports(group);
        let row = world.chat(ChatRef::Group(group))?.chat.clone();
        drop(world);
        self.push(DomainEvent::ChatChanged(row));
        Ok(report)
    }
}

impl Reports for FakeBackend {
    fn list(&self, group: GroupId, count: u32) -> Result<Vec<Message>> {
        let mut world = self.world();
        world.check()?;
        world.chat(ChatRef::Group(group))?;
        let reports = world.reports.reports.get(&group).cloned().unwrap_or_default();
        let skip = reports.len().saturating_sub(count as usize);
        Ok(reports.into_iter().skip(skip).collect())
    }

    fn archive(&self, group: GroupId, reports: &[MessageId], _for_all_moderators: bool) -> Result<Vec<Message>> {
        let mut world = self.world();
        world.check()?;
        let mut archived = Vec::new();
        for report in world.reports.reports.entry(group).or_default().iter_mut().filter(|r| reports.contains(&r.id)) {
            report.deletion = Some(Deletion::ByAuthor);
            archived.push(report.clone());
        }
        world.count_reports(group);
        Ok(archived)
    }

    fn archive_all(&self, group: GroupId) -> Result<()> {
        let mut world = self.world();
        world.check()?;
        for report in world.reports.reports.entry(group).or_default().iter_mut() {
            if report.direction() == Direction::Received {
                report.deletion.get_or_insert(Deletion::ByAuthor);
            }
        }
        world.count_reports(group);
        Ok(())
    }

    fn delete(&self, group: GroupId, reports: &[MessageId]) -> Result<()> {
        let mut world = self.world();
        world.check()?;
        world.reports.reports.entry(group).or_default().retain(|report| !reports.contains(&report.id));
        world.count_reports(group);
        Ok(())
    }
}

impl ChatOpening for FakeBackend {
    fn opening(&self, chat: ChatRef, count: u32) -> Result<OpeningPage> {
        let mut world = self.world();
        world.check()?;
        let all = &world.chat(chat)?.messages;
        let count = count as usize;
        let (start, end, first_unread) = match all.iter().position(Message::is_unread) {
            Some(first) => (first.saturating_sub(count), all.len().min(first + count), Some(all[first].id)),
            None => (all.len().saturating_sub(count), all.len(), None),
        };
        Ok(OpeningPage {
            messages: all[start..end].to_vec(),
            first_unread,
            newer: (all.len() - end) as u32,
            reached_start: start == 0,
        })
    }
}

impl DataReset for FakeBackend {
    fn delete_all(&self) -> Result<()> {
        let mut world = self.world();
        world.check()?;
        if world.started {
            return Err(crate::AppError::Core("The chat must be stopped first.".to_owned()));
        }
        if !world.opened {
            return Err(crate::AppError::Core("The chat database is not open.".to_owned()));
        }
        // Everything is gone; the next opening makes a new database.
        world.profiles.clear();
        world.chats.clear();
        world.tags.clear();
        world.members.clear();
        world.groups.clear();
        world.contacts.clear();
        world.addresses.clear();
        world.reports.reports.clear();
        world.passphrase.clear();
        world.opened = false;
        world.settings.database_exists = false;
        Ok(())
    }
}
