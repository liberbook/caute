//! Reports of group members to the moderators.

use caute_application::ports::Reports;
use caute_application::Result;
use caute_domain::{GroupId, Message, MessageId};
use caute_wire::commands::{self, ChatRef, ItemDeleteMode, Pagination};
use caute_wire::model as wire;
use caute_wire::responses::Response;

use crate::gateway::CoreGateway;
use crate::map;
use crate::map::event::Outcome;
use crate::session::unexpected;

fn ids(messages: &[MessageId]) -> Vec<i64> {
    messages.iter().map(|id| id.0).collect()
}

impl CoreGateway {
    /// Reads the group's row again: its counter of waiting reports changed.
    fn refresh_group(&self, group: GroupId) {
        if let Ok(Response::GroupInfo { group_info }) = self.request(&commands::group_info(group.0)) {
            self.announce(vec![Outcome::ChatRow(Box::new(wire::ChatInfo::Group { group_info, group_chat_scope: None }))]);
        }
    }
}

impl Reports for CoreGateway {
    fn list(&self, group: GroupId, count: u32) -> Result<Vec<Message>> {
        let command = commands::get_chat_reports(group.0, Pagination::Last { count });
        match self.request(&command)? {
            Response::ApiChat { chat, .. } => Ok(map::message::messages(&chat.chat_items, "")),
            other => Err(unexpected(&command, &other)),
        }
    }

    fn archive(&self, group: GroupId, reports: &[MessageId], for_all_moderators: bool) -> Result<Vec<Message>> {
        if reports.is_empty() {
            return Ok(Vec::new());
        }
        let mode = if for_all_moderators { ItemDeleteMode::Broadcast } else { ItemDeleteMode::InternalMark };
        let command = commands::delete_reports(group.0, &ids(reports), mode);
        let archived = match self.request(&command)? {
            Response::ChatItemsDeleted { chat_item_deletions, .. } => chat_item_deletions
                .iter()
                .filter_map(|deletion| deletion.to_chat_item.as_ref())
                .map(|marked| map::message::message(&marked.chat_item, ""))
                .collect(),
            other => return Err(unexpected(&command, &other)),
        };
        self.refresh_group(group);
        Ok(archived)
    }

    fn archive_all(&self, group: GroupId) -> Result<()> {
        let command = commands::archive_reports(group.0);
        match self.request(&command)? {
            Response::GroupChatItemsDeleted { .. } => {
                self.refresh_group(group);
                Ok(())
            }
            other => Err(unexpected(&command, &other)),
        }
    }

    fn delete(&self, group: GroupId, reports: &[MessageId]) -> Result<()> {
        if reports.is_empty() {
            return Ok(());
        }
        // A report is an item of the group like any other for deleting.
        self.perform(&commands::delete_chat_items(ChatRef::group(group.0), &ids(reports), ItemDeleteMode::Internal))?;
        self.refresh_group(group);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::fixtures::{fixture, response};
    use caute_domain::{Content, Sender};

    fn reports(json: &str) -> Vec<Message> {
        let Response::ApiChat { chat, .. } = response(json) else { panic!("not a chat") };
        map::message::messages(&chat.chat_items, "")
    }

    #[test]
    fn a_report_names_its_reason_its_author_and_the_reported_message() {
        let listed = reports(fixture!("response_get_chat_reports"));
        assert_eq!(listed.len(), 1);
        let report = &listed[0];
        assert_eq!(report.content, Content::Report { reason: "spam".into() });
        assert_eq!(report.text.to_plain(), "this is spam");
        assert!(matches!(&report.sender, Sender::Member { name, .. } if name == "bob"));
        let quote = report.quote.as_ref().unwrap();
        assert_eq!((quote.text.as_str(), quote.message), ("buy cheap watches", Some(MessageId(29))));
        assert!(report.deletion.is_none());
    }

    #[test]
    fn archived_reports_stay_listed_with_a_mark() {
        let listed = reports(fixture!("response_get_chat_reports_archived"));
        assert_eq!(listed.len(), 2);
        assert!(listed.iter().all(|report| report.deletion.is_some()));
        // What the two ways of archiving answer with.
        assert!(matches!(response(fixture!("response_report_archived")), Response::ChatItemsDeleted { .. }));
        assert!(matches!(response(fixture!("response_reports_archived_all")), Response::GroupChatItemsDeleted { .. }));
    }

    #[test]
    fn a_new_report_changes_the_chats_counter_not_the_conversation() {
        // The same item as an event of new items.
        let Response::ApiChat { chat, .. } = response(fixture!("response_get_chat_reports")) else { panic!() };
        let item = wire::AChatItem { chat_info: chat.chat_info.clone(), chat_item: chat.chat_items[0].clone() };
        let outcomes = map::event::translate(Response::NewChatItems { chat_items: vec![item] });
        assert!(matches!(outcomes.as_slice(), [Outcome::ChatRow(_)]), "{outcomes:?}");
    }
}
