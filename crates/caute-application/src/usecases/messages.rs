//! Sending and changing messages.

use caute_domain::{ChatKind, ChatRef, DeleteMode, Format, FormattedText, GroupId, Member, MemberId, MessageId, Reaction};

use super::{chat, message};
use crate::events::DomainEvent;
use crate::ports::{Clipboard, Groups, Markdown, Messaging, Outgoing};
use crate::state::Store;
use crate::{AppError, Result};

fn report_deleted(store: &Store, target: ChatRef, asked: &[MessageId], kept: Vec<caute_domain::Message>) {
    let gone: Vec<MessageId> = asked.iter().copied().filter(|id| kept.iter().all(|m| m.id != *id)).collect();
    for message in kept {
        store.dispatch(&DomainEvent::MessageChanged { chat: target, message });
    }
    if !gone.is_empty() {
        store.dispatch(&DomainEvent::MessagesRemoved { chat: target, ids: gone });
    }
}

/// A message can mention this many members, as in the classic app.
pub const MAX_MENTIONS: usize = 3;

/// The members a text mentions: those already chosen (`given`, from the
/// completion popup) and every other `@name` the text contains whose name
/// is exactly the profile name of one current member. `text` is the message
/// as the chat core's markdown reads it, so a name of several words counts
/// when it is written `@'two words'`.
///
/// A name no member has, or that two members share, stays plain text: the
/// user did not say whom they mean. At most [`MAX_MENTIONS`] are returned,
/// in the order of the text.
pub fn mentions(text: &FormattedText, members: &[Member], given: &[(String, MemberId)]) -> Vec<(String, MemberId)> {
    let mut found: Vec<(String, MemberId)> = Vec::new();
    for span in &text.0 {
        let Format::Mention { member: name } = &span.format else {
            continue;
        };
        if found.len() == MAX_MENTIONS || found.iter().any(|(known, _)| known == name) {
            continue;
        }
        let chosen = given.iter().find(|(known, _)| known == name).map(|(_, id)| *id);
        let by_name = || {
            let mut named = members.iter().filter(|m| m.status.is_current() && m.profile_name == *name);
            match (named.next(), named.next()) {
                (Some(only), None) => Some(only.id),
                _ => None,
            }
        };
        if let Some(id) = chosen.or_else(by_name) {
            found.push((name.clone(), id));
        }
    }
    found
}

/// Sends a message with an optional attachment.
///
/// In a group, a member's name typed as `@name` is a mention whether or not
/// it was picked from the completion popup ([`mentions`]).
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct SendMessage<'a> {
    pub messaging: &'a dyn Messaging,
    pub groups: &'a dyn Groups,
    pub markdown: &'a dyn Markdown,
    pub store: &'a Store,
}

impl SendMessage<'_> {
    pub fn execute(&self, target: ChatRef, mut outgoing: Outgoing) -> Result<()> {
        if !chat(self.store, target)?.can_send() {
            return Err(AppError::NotAllowed("You cannot send messages to this chat.".into()));
        }
        if outgoing.text.trim().is_empty() && outgoing.attachment.is_none() {
            return Ok(());
        }
        if let (ChatRef::Group(group), true) = (target, outgoing.text.contains('@')) {
            let parsed = self.markdown.parse(&outgoing.text);
            if parsed.0.iter().any(|span| matches!(span.format, Format::Mention { .. })) {
                // Without the member list the message goes out as typed,
                // with the mentions that were picked.
                if let Ok(members) = self.groups.members(group) {
                    outgoing.mentions = mentions(&parsed, &members, &outgoing.mentions);
                }
            }
        }
        let messages = self.messaging.send(target, outgoing)?;
        self.store.dispatch(&DomainEvent::MessagesAdded { chat: target, messages });
        Ok(())
    }
}

/// Changes the text of a message the user sent.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct EditMessage<'a> {
    pub messaging: &'a dyn Messaging,
    pub store: &'a Store,
}

impl EditMessage<'_> {
    pub fn execute(&self, target: ChatRef, id: MessageId, text: &str) -> Result<()> {
        if !message(self.store, target, id)?.can_edit() {
            return Err(AppError::NotAllowed("This message can no longer be edited.".into()));
        }
        let message = self.messaging.edit(target, id, text)?;
        self.store.dispatch(&DomainEvent::MessageChanged { chat: target, message });
        Ok(())
    }
}

/// Sends a message that failed again: the same text, as a reply to the
/// same message, and removes the failed copy from this device once the
/// new one is out.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct RetrySend<'a> {
    pub messaging: &'a dyn Messaging,
    pub store: &'a Store,
}

impl RetrySend<'_> {
    /// `text` is the message's text as it was typed (markdown), which the
    /// stored message no longer holds; the caller rebuilds it.
    pub fn execute(&self, target: ChatRef, id: MessageId, text: &str) -> Result<()> {
        let failed = message(self.store, target, id)?;
        if !failed.can_retry() {
            return Err(AppError::NotAllowed("Only a message that could not be sent can be sent again.".into()));
        }
        if !chat(self.store, target)?.can_send() {
            return Err(AppError::NotAllowed("You cannot send messages to this chat.".into()));
        }
        let outgoing = Outgoing {
            text: text.to_owned(),
            reply_to: failed.quote.as_ref().and_then(|quote| quote.message),
            disappears_after: failed.disappears_after,
            ..Outgoing::default()
        };
        let messages = self.messaging.send(target, outgoing)?;
        self.store.dispatch(&DomainEvent::MessagesAdded { chat: target, messages });
        let kept = self.messaging.delete(target, &[id], DeleteMode::ForMe)?;
        report_deleted(self.store, target, &[id], kept);
        Ok(())
    }
}

/// How to delete: by the author's rights or by a moderator's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deleting {
    Own(DeleteMode),
    /// Remove other members' messages for the whole group.
    Moderate,
}

/// Deletes one or several messages.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct DeleteMessages<'a> {
    pub messaging: &'a dyn Messaging,
    pub store: &'a Store,
}

impl DeleteMessages<'_> {
    pub fn execute(&self, target: ChatRef, ids: &[MessageId], deleting: Deleting) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let row = chat(self.store, target)?;
        let selected = ids.iter().map(|id| message(self.store, target, *id)).collect::<Result<Vec<_>>>()?;
        let kept = match deleting {
            Deleting::Own(mode) => {
                if selected.iter().any(|m| !m.delete_modes().contains(&mode)) {
                    return Err(AppError::NotAllowed("Some of these messages cannot be deleted for everyone.".into()));
                }
                self.messaging.delete(target, ids, mode)?
            }
            Deleting::Moderate => {
                let (ChatRef::Group(group), ChatKind::Group { my_role, .. }) = (target, &row.kind) else {
                    return Err(AppError::NotAllowed("Only group messages can be moderated.".into()));
                };
                if selected.iter().any(|m| !m.can_moderate(*my_role)) {
                    return Err(AppError::NotAllowed("Your role does not allow removing these messages.".into()));
                }
                self.messaging.moderate(group, ids)?
            }
        };
        report_deleted(self.store, target, ids, kept);
        Ok(())
    }
}

/// Adds or removes the user's reaction to a message.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct React<'a> {
    pub messaging: &'a dyn Messaging,
    pub store: &'a Store,
}

impl React<'_> {
    pub fn execute(&self, target: ChatRef, id: MessageId, reaction: &Reaction, add: bool) -> Result<()> {
        if !message(self.store, target, id)?.can_reply() {
            return Err(AppError::NotAllowed("You cannot react to this message.".into()));
        }
        let message = self.messaging.react(target, id, reaction, add)?;
        self.store.dispatch(&DomainEvent::MessageChanged { chat: target, message });
        Ok(())
    }
}

/// Forwards messages of the open conversation to another chat.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct Forward<'a> {
    pub messaging: &'a dyn Messaging,
    pub store: &'a Store,
}

impl Forward<'_> {
    pub fn execute(&self, from: ChatRef, ids: &[MessageId], to: ChatRef) -> Result<()> {
        if !chat(self.store, to)?.can_send() {
            return Err(AppError::NotAllowed("You cannot send messages to that chat.".into()));
        }
        for id in ids {
            if !message(self.store, from, *id)?.can_reply() {
                return Err(AppError::NotAllowed("Deleted messages and chat events cannot be forwarded.".into()));
            }
        }
        let messages = self.messaging.forward(from, ids, to)?;
        self.store.dispatch(&DomainEvent::MessagesAdded { chat: to, messages });
        Ok(())
    }
}

/// Reports a group message to the group's moderators.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct ReportMessage<'a> {
    pub messaging: &'a dyn Messaging,
    pub store: &'a Store,
}

impl ReportMessage<'_> {
    /// `reason` is the core's code of a report reason.
    pub fn execute(&self, group: GroupId, target: MessageId, reason: &str, comment: &str) -> Result<()> {
        let found = message(self.store, ChatRef::Group(group), target)?;
        if found.direction() == caute_domain::Direction::Sent {
            return Err(AppError::NotAllowed("Your own messages cannot be reported.".into()));
        }
        self.messaging.report(group, target, reason, comment.trim())
    }
}

/// Copies text to the system clipboard.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct CopyText<'a> {
    pub clipboard: &'a dyn Clipboard,
}

impl CopyText<'_> {
    pub fn execute(&self, text: &str) -> Result<()> {
        self.clipboard.copy(text)
    }
}
