//! The message being written. Its mode is a state machine (the State
//! pattern): a new message, a reply, an edit, or a comment on forwarded
//! messages - each sends differently and shows a different banner.

use std::path::PathBuf;

use caute_application::ports::{Attachment, AttachmentKind, Outgoing};
use caute_domain::{Chat, ChatKind, ChatRef, GroupId, Member, MemberId, MessageId};

use crate::format::duration_label;
use crate::text::{TextEdit, TextInput};

/// What sending will do.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ComposerMode {
    #[default]
    New,
    Reply {
        message: MessageId,
        author: String,
        preview: String,
    },
    Edit {
        message: MessageId,
    },
    /// Forward `ids` of the chat `from` (still on screen) to `to`, with the
    /// text as a comment after them.
    Forward {
        from: ChatRef,
        ids: Vec<MessageId>,
        to: ChatRef,
        to_title: String,
        preview: String,
    },
}

impl ComposerMode {
    /// The field is lent to something other than the message being written:
    /// that one is set aside meanwhile.
    fn borrows_field(&self) -> bool {
        matches!(self, Self::Edit { .. } | Self::Forward { .. })
    }
}

/// The choices of the disappearing-message timer, in seconds.
pub const TIMERS: [u32; 7] = [30, 300, 3600, 8 * 3600, 86_400, 7 * 86_400, 30 * 86_400];

/// An unsent message, kept while the user is in another chat or while the
/// field is used for something else.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Draft {
    text: String,
    mode: ComposerMode,
    attachment: Option<Attachment>,
    timer: Option<u32>,
    mentions: Vec<(String, MemberId)>,
    /// The message begun before an edit or a forward took the field.
    aside: Option<Box<Draft>>,
    /// See [`ComposerVm::was_refused`].
    was_refused: bool,
}

impl Draft {
    /// No message begun. (A timer, or the people of a mention taken out
    /// again, is none.)
    fn is_blank(&self) -> bool {
        self.text.trim().is_empty() && self.attachment.is_none() && self.mode == ComposerMode::New
    }

    /// What it is, for a sentence about it: `The message with plan.odt`.
    pub(crate) fn what(&self) -> String {
        match (&self.mode, &self.attachment) {
            (ComposerMode::Edit { .. }, _) => "The edit".to_owned(),
            (ComposerMode::Forward { to_title, .. }, _) => format!("The forward to {to_title}"),
            (_, Some(attachment)) => format!("The message with {}", file_name(attachment)),
            (_, None) => "The message".to_owned(),
        }
    }

    /// The text as a message to another chat, whatever it was meant as.
    pub(crate) fn into_message(self) -> Draft {
        Draft { mode: ComposerMode::New, ..self }
    }
}

fn file_name(attachment: &Attachment) -> String {
    attachment.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Members offered while the user types `@na…`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MentionPopup {
    pub candidates: Vec<Member>,
    pub selected: usize,
    /// Byte index of the `@` in the text.
    start: usize,
}

/// The line above the text field saying what is being answered or changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Banner {
    pub title: String,
    pub text: String,
}

/// The composer, ready to draw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComposerView {
    pub text: String,
    /// Byte index of the cursor in `text`.
    pub cursor: usize,
    pub banner: Option<Banner>,
    /// The attached file, as `name (kind)`.
    pub attachment: Option<String>,
    /// The disappearing timer, e.g. `1h`.
    pub timer: Option<String>,
    /// Names offered for the mention being typed, and the chosen one.
    pub mention: Option<(Vec<String>, usize)>,
    /// The commands that match while a slash command is being typed.
    pub commands: Option<crate::commands::CommandHint>,
    /// Why nothing can be written here, when that is so.
    pub disabled: Option<String>,
    /// What Enter does: `Send`, `Save`, `Forward`.
    pub action: &'static str,
}

/// The composer's state.
#[derive(Debug, Clone, Default)]
pub struct ComposerVm {
    pub input: TextInput,
    mode: ComposerMode,
    attachment: Option<Attachment>,
    timer: Option<u32>,
    mention: Option<MentionPopup>,
    /// Members picked from the completion: the name used and who it is.
    mentions: Vec<(String, MemberId)>,
    /// The message begun before an edit or a forward took the field.
    aside: Option<Box<Draft>>,
    /// What is in the field could not be sent before: it is kept when the
    /// chat is left, whatever is written elsewhere.
    was_refused: bool,
    /// The draft left last (see [`ComposerVm::save_draft`]).
    draft: Option<(ChatRef, Draft)>,
    /// What could not be sent and is not in the field, in the order it was
    /// sent. Each comes back whole, see [`ComposerVm::bring_back`].
    refused: Vec<(ChatRef, Draft)>,
    /// Members of the open group, for completion.
    members: Option<(GroupId, Vec<Member>)>,
}

/// Why the user cannot write in a chat, if they cannot.
pub fn disabled_reason(chat: &Chat) -> Option<String> {
    if chat.can_send() {
        return None;
    }
    Some(
        match chat.kind {
            _ if chat.prepared => "You are not connected yet. Connect to write here.",
            ChatKind::Direct { .. } => "The contact is not connected yet.",
            ChatKind::Group { member: false, invited: true, .. } => "You are invited to this group. Join it to write here.",
            ChatKind::Group { member: false, .. } => "You are not a member of this group.",
            ChatKind::Group { .. } => "Observers cannot send messages in this group.",
            ChatKind::Request => "Accept the request to start the conversation.",
            ChatKind::Connection(_) => "Waiting for the connection.",
            ChatKind::Notes => "",
        }
        .to_owned(),
    )
}

/// How a file is sent, from its name.
pub fn attachment_kind(path: &std::path::Path) -> AttachmentKind {
    let extension = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    match extension.as_str() {
        "jpg" | "jpeg" | "png" | "gif" | "webp" => AttachmentKind::Image,
        "mp4" | "mov" | "webm" | "mkv" => AttachmentKind::Video,
        // What the classic app records voice messages as. A longer sound,
        // or one that is not what its name says, still goes as a file.
        "m4a" => AttachmentKind::Voice,
        _ => AttachmentKind::File,
    }
}

/// A path as typed, with `~` standing for `home` (the user's home folder,
/// from [`caute_application::ports::Folders::home`]).
pub fn expand_path(typed: &str, home: &std::path::Path) -> PathBuf {
    let typed = typed.trim();
    match typed.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None if typed == "~" => home.to_path_buf(),
        None => PathBuf::from(typed),
    }
}

impl ComposerVm {
    pub fn mode(&self) -> &ComposerMode {
        &self.mode
    }

    /// Changes what sending will do. An edit and a forward start with an
    /// empty field; the message begun before them comes back when they end.
    pub fn set_mode(&mut self, mode: ComposerMode) {
        while self.mode.borrows_field() {
            self.cancel_mode();
        }
        if mode.borrows_field() {
            self.aside = Some(Box::new(self.take_draft()));
        }
        self.mode = mode;
    }

    /// Starts editing a message: the field gets its text.
    pub fn start_edit(&mut self, message: MessageId, source: String) {
        self.set_mode(ComposerMode::Edit { message });
        self.input.set(source);
    }

    /// Back to a new message: the one set aside, when there is one. An edit
    /// also drops the text, which was the message's; the comment of a forward
    /// stays when there is nothing to take its place.
    pub fn cancel_mode(&mut self) {
        let edit = matches!(self.mode, ComposerMode::Edit { .. });
        self.was_refused &= !self.mode.borrows_field();
        self.mode = ComposerMode::New;
        let aside = self.aside.take().map(|aside| *aside).unwrap_or_default();
        if edit || !aside.is_blank() {
            self.put_draft(aside);
        } else {
            self.timer = self.timer.or(aside.timer);
        }
    }

    /// Everything of the message being written, out of the field.
    fn take_draft(&mut self) -> Draft {
        // The names were offered for a place in that text.
        self.mention = None;
        Draft {
            text: self.input.take(),
            mode: std::mem::take(&mut self.mode),
            attachment: self.attachment.take(),
            timer: self.timer.take(),
            mentions: std::mem::take(&mut self.mentions),
            aside: self.aside.take(),
            was_refused: std::mem::take(&mut self.was_refused),
        }
    }

    /// A copy of what sending takes out of the field, for [`Self::put_back`].
    pub(crate) fn content(&self) -> Draft {
        Draft {
            text: self.input.text().to_owned(),
            mode: self.mode.clone(),
            attachment: self.attachment.clone(),
            timer: self.timer,
            mentions: self.mentions.clone(),
            aside: None,
            was_refused: true,
        }
    }

    /// What was written in `chat` could not be sent. When the user did
    /// nothing since (`waiting`), it is in the field again: an edit or a
    /// forward over the message begun before it, a message after those
    /// refused earlier. Otherwise the field is the user's, and it is kept
    /// for [`Self::bring_back`]. True when it is in the field.
    pub(crate) fn put_back(&mut self, waiting: bool, chat: ChatRef, refused: Draft) -> bool {
        if waiting && refused.mode.borrows_field() && !self.mode.borrows_field() {
            self.take_up(refused);
            return true;
        }
        let first = !self.has_refused(chat);
        self.refused.push((chat, refused));
        waiting && self.bring_back(chat) && first
    }

    /// Puts what was refused first in `chat` into the field, if that is
    /// empty. To be called when the user goes to the chat, never while they
    /// may be typing: it changes what the field is for. False when nothing
    /// was put there.
    pub(crate) fn bring_back(&mut self, chat: ChatRef) -> bool {
        if !self.is_blank() || self.mode != ComposerMode::New {
            return false;
        }
        let Some(first) = self.refused.iter().position(|(of, _)| *of == chat) else {
            return false;
        };
        let (_, refused) = self.refused.remove(first);
        self.take_up(refused);
        true
    }

    /// Something refused in this chat waits outside the field.
    pub(crate) fn has_refused(&self, chat: ChatRef) -> bool {
        self.refused.iter().any(|(of, _)| *of == chat)
    }

    fn take_up(&mut self, refused: Draft) {
        let field = self.take_draft();
        self.put_draft(if refused.mode.borrows_field() {
            Draft { aside: Some(Box::new(field)), ..refused }
        } else {
            Draft { timer: refused.timer.or(field.timer), ..refused }
        });
    }

    fn put_draft(&mut self, draft: Draft) {
        self.mention = None;
        self.input.set(draft.text);
        self.mode = draft.mode;
        self.attachment = draft.attachment;
        self.timer = draft.timer;
        self.mentions = draft.mentions;
        self.aside = draft.aside;
        self.was_refused = draft.was_refused;
    }

    pub fn attachment(&self) -> Option<&Attachment> {
        self.attachment.as_ref()
    }

    pub fn attach(&mut self, path: PathBuf) {
        let kind = attachment_kind(&path);
        self.attachment = Some(Attachment { path, kind });
    }

    pub fn remove_attachment(&mut self) {
        self.attachment = None;
    }

    pub fn timer(&self) -> Option<u32> {
        self.timer
    }

    pub fn set_timer(&mut self, seconds: Option<u32>) {
        self.timer = seconds;
    }

    pub fn mention(&self) -> Option<&MentionPopup> {
        self.mention.as_ref()
    }

    /// Nothing typed, attached or chosen.
    pub fn is_blank(&self) -> bool {
        self.input.text().trim().is_empty() && self.attachment.is_none()
    }

    /// The members of the open group arrived.
    pub fn set_members(&mut self, group: GroupId, members: Vec<Member>) {
        self.members = Some((group, members));
        self.update_mention();
    }

    /// Applies an edit to the text and keeps the mention completion in step.
    /// Returns false when the edit could do nothing.
    pub fn edit(&mut self, edit: &TextEdit) -> bool {
        let done = self.input.apply(edit);
        self.update_mention();
        done
    }

    fn update_mention(&mut self) {
        self.mention = None;
        let Some((_, members)) = &self.members else {
            return;
        };
        let before = self.input.before_cursor();
        let Some(start) = before.rfind('@') else {
            return;
        };
        let at_word_start = before[..start].chars().next_back().is_none_or(char::is_whitespace);
        let query = &before[start + 1..];
        if !at_word_start || query.contains(char::is_whitespace) {
            return;
        }
        let query = query.to_lowercase();
        let candidates: Vec<Member> = members
            .iter()
            .filter(|m| m.status.is_current())
            .filter(|m| [&m.display_name, &m.profile_name].iter().any(|name| name.to_lowercase().starts_with(&query)))
            .take(6)
            .cloned()
            .collect();
        if !candidates.is_empty() {
            self.mention = Some(MentionPopup { candidates, selected: 0, start });
        }
    }

    /// Moves the choice in the mention popup. False when there is no popup.
    pub fn move_mention(&mut self, down: bool) -> bool {
        match &mut self.mention {
            Some(popup) => {
                let count = popup.candidates.len();
                popup.selected = if down { (popup.selected + 1) % count } else { (popup.selected + count - 1) % count };
                true
            }
            None => false,
        }
    }

    /// Puts the chosen member's name into the text: the one the others know,
    /// not the user's alias, which is private. False when there is no popup.
    pub fn accept_mention(&mut self) -> bool {
        let Some(popup) = self.mention.take() else {
            return false;
        };
        let member = &popup.candidates[popup.selected];
        let name = &member.profile_name;
        let written = if name.contains(char::is_whitespace) { format!("@'{name}' ") } else { format!("@{name} ") };
        self.input.replace_before_cursor(popup.start, &written);
        self.mentions.retain(|(known, _)| known != name);
        self.mentions.push((name.clone(), member.id));
        true
    }

    /// Puts the member at `index` of the popup into the text. False when
    /// there is no popup or no such member.
    pub fn choose_mention(&mut self, index: usize) -> bool {
        match &mut self.mention {
            Some(popup) if index < popup.candidates.len() => popup.selected = index,
            _ => return false,
        }
        self.accept_mention()
    }

    pub fn close_mention(&mut self) -> bool {
        self.mention.take().is_some()
    }

    /// Takes what was written as a message to send and empties the composer.
    /// The mode is left for the caller, who knows what sending means in it.
    pub fn take_outgoing(&mut self) -> Outgoing {
        let text = self.input.take();
        let mentions = std::mem::take(&mut self.mentions)
            .into_iter()
            .filter(|(name, _)| text.contains(&format!("@{name}")) || text.contains(&format!("@'{name}'")))
            .collect();
        self.mention = None;
        self.was_refused = false;
        Outgoing {
            text,
            attachment: self.attachment.take(),
            reply_to: match self.mode {
                ComposerMode::Reply { message, .. } => Some(message),
                _ => None,
            },
            // Chosen for this message only, as in the classic app.
            disappears_after: self.timer.take(),
            mentions,
        }
    }

    /// Keeps what is being written for `chat` and empties the composer. Like
    /// the classic app, one draft is kept, in memory: a draft left in another
    /// chat is dropped, and none survives a restart. What could not be sent
    /// before is no such draft: it goes back to where it waited.
    pub fn save_draft(&mut self, chat: ChatRef) {
        // An edit or a forward belongs to the moment; only replies survive leaving the chat.
        while self.mode.borrows_field() {
            if self.was_refused {
                let mut refused = self.take_draft();
                self.put_draft(refused.aside.take().map(|aside| *aside).unwrap_or_default());
                self.refused.insert(0, (chat, refused));
            } else {
                self.cancel_mode();
            }
        }
        let draft = self.take_draft();
        self.members = None;
        if draft.is_blank() {
            self.draft.take_if(|(of, _)| *of == chat);
        } else if draft.was_refused {
            self.refused.insert(0, (chat, draft));
        } else {
            // One draft, as in the classic app (`ChatModel.draft` and
            // `draftChatId`): what is left in one chat replaces what was left
            // in another. Kept in memory only, never written anywhere.
            self.draft = Some((chat, draft));
        }
    }

    /// Brings back what was being written for `chat`, or else what could
    /// not be sent there.
    pub fn restore_draft(&mut self, chat: ChatRef) {
        let draft = self.draft.take_if(|(of, _)| *of == chat).map(|(_, draft)| draft).unwrap_or_default();
        self.put_draft(draft);
        self.bring_back(chat);
    }

    /// The unsent text of a chat, for its row in the chat list. Of the open
    /// chat, only what could not be sent and waits outside the field.
    pub fn draft_preview(&self, chat: ChatRef) -> Option<String> {
        let (_, draft) = self.draft.iter().chain(&self.refused).find(|(of, _)| *of == chat)?;
        let text = draft.text.split_whitespace().collect::<Vec<_>>().join(" ");
        match (&draft.mode, &draft.attachment) {
            (ComposerMode::Forward { preview, .. }, _) => Some(format!("[forward] {preview} {text}").trim_end().to_owned()),
            (_, Some(attachment)) => Some(format!("[file] {} {text}", file_name(attachment)).trim_end().to_owned()),
            (_, None) => Some(text).filter(|text| !text.is_empty()),
        }
    }

    /// Forgets the drafts of the chats that are gone.
    pub(crate) fn keep_drafts(&mut self, exists: impl Fn(ChatRef) -> bool) {
        self.draft.take_if(|(chat, _)| !exists(*chat));
        self.refused.retain(|(chat, _)| exists(*chat));
    }

    /// Forgets every draft (the profile changed).
    pub fn clear_drafts(&mut self) {
        self.draft = None;
        self.refused.clear();
    }

    /// The composer as it should be drawn for `chat`.
    pub fn view(&self, chat: &Chat) -> ComposerView {
        let banner = match &self.mode {
            ComposerMode::New => None,
            ComposerMode::Reply { author, preview, .. } => {
                Some(Banner { title: format!("Reply to {author}"), text: preview.clone() })
            }
            ComposerMode::Edit { .. } => Some(Banner { title: "Edit message".to_owned(), text: String::new() }),
            ComposerMode::Forward { ids, to_title, preview, .. } => Some(Banner {
                title: match ids.len() {
                    1 => format!("Forward to {to_title}"),
                    count => format!("Forward {count} messages to {to_title}"),
                },
                text: preview.clone(),
            }),
        };
        ComposerView {
            text: self.input.text().to_owned(),
            cursor: self.input.cursor(),
            banner,
            attachment: self.attachment.as_ref().map(|attachment| {
                let name = file_name(attachment);
                let kind = match attachment.kind {
                    AttachmentKind::File => "file",
                    AttachmentKind::Image => "image",
                    AttachmentKind::Video => "video",
                    AttachmentKind::Voice => "voice message",
                };
                format!("{name} ({kind})")
            }),
            timer: self.timer.map(duration_label),
            mention: self
                .mention
                .as_ref()
                .map(|popup| (popup.candidates.iter().map(|m| m.display_name.clone()).collect(), popup.selected)),
            commands: match self.mode {
                ComposerMode::New => crate::commands::hint(self.input.text()),
                _ => None,
            },
            disabled: match &self.mode {
                // The comment goes to the target of the forward, not to this chat.
                ComposerMode::Forward { .. } => None,
                _ => disabled_reason(chat),
            },
            action: match self.mode {
                ComposerMode::Edit { .. } => "Save",
                ComposerMode::Forward { .. } => "Forward",
                _ => "Send",
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use caute_domain::{MemberStatus, Role};

    fn member(id: i64, name: &str, status: MemberStatus) -> Member {
        Member { image: None, id: MemberId(id), display_name: name.into(), profile_name: name.into(), role: Role::Member, status, blocked_by_me: false, blocked_for_all: false }
    }

    fn typing(composer: &mut ComposerVm, text: &str) {
        composer.edit(&TextEdit::Insert(text.into()));
    }

    fn group_composer() -> ComposerVm {
        let mut composer = ComposerVm::default();
        composer.set_members(
            GroupId(1),
            vec![
                member(1, "bob", MemberStatus::Active),
                member(2, "Bo Peep", MemberStatus::Active),
                member(3, "boris", MemberStatus::Left),
                member(4, "carol", MemberStatus::Active),
            ],
        );
        composer
    }

    #[test]
    fn mentions_complete_current_members_by_prefix() {
        let mut composer = group_composer();
        typing(&mut composer, "hi @bo");
        let popup = composer.mention().unwrap();
        let names: Vec<_> = popup.candidates.iter().map(|m| m.display_name.as_str()).collect();
        assert_eq!(names, ["bob", "Bo Peep"], "the member who left is not offered");
        assert!(composer.move_mention(true));
        assert!(composer.accept_mention());
        assert_eq!(composer.input.text(), "hi @'Bo Peep' ");
        assert!(composer.mention().is_none());
        typing(&mut composer, "and @c");
        assert!(composer.accept_mention());
        typing(&mut composer, "mail@bo");
        assert!(composer.mention().is_none(), "an @ inside a word is not a mention");
        let outgoing = composer.take_outgoing();
        assert_eq!(outgoing.mentions, [("Bo Peep".to_owned(), MemberId(2)), ("carol".to_owned(), MemberId(4))]);
        assert!(composer.is_blank());
    }

    /// Review F11: the others know a member by their own name; the alias the
    /// user gave is private.
    #[test]
    fn a_mention_names_a_member_as_the_others_know_them() {
        let mut composer = ComposerVm::default();
        let robert = Member { profile_name: "robert".into(), ..member(1, "Bobby", MemberStatus::Active) };
        composer.set_members(GroupId(1), vec![robert]);
        for typed in ["@Bo", "@rob"] {
            typing(&mut composer, typed);
            let shown = &composer.mention().expect("found by either name").candidates[0].display_name;
            assert_eq!(shown, "Bobby");
            assert!(composer.accept_mention());
            let outgoing = composer.take_outgoing();
            assert_eq!(outgoing.text.trim(), "@robert");
            assert_eq!(outgoing.mentions, [("robert".to_owned(), MemberId(1))]);
        }
    }

    #[test]
    fn a_mention_deleted_from_the_text_is_not_sent() {
        let mut composer = group_composer();
        typing(&mut composer, "@ca");
        composer.accept_mention();
        composer.edit(&TextEdit::Clear);
        typing(&mut composer, "never mind");
        assert!(composer.take_outgoing().mentions.is_empty());
        assert!(!composer.accept_mention() && !composer.move_mention(true));
    }

    #[test]
    fn a_draft_is_kept_for_its_chat() {
        let (a, b) = (ChatRef::Notes(1), ChatRef::Notes(2));
        let mut composer = ComposerVm::default();
        typing(&mut composer, "half a\nthought");
        composer.set_mode(ComposerMode::Reply { message: MessageId(5), author: "Bob".into(), preview: "hm".into() });
        composer.attach("/tmp/photo.JPG".into());
        composer.set_timer(Some(3600));
        composer.save_draft(a);
        assert!(composer.is_blank() && composer.mode() == &ComposerMode::New && composer.timer().is_none());
        assert_eq!(composer.draft_preview(a).as_deref(), Some("[file] photo.JPG half a thought"));
        composer.restore_draft(b);
        assert!(composer.is_blank());
        composer.save_draft(b);
        assert_eq!(composer.draft_preview(b), None, "an empty composer leaves no draft");
        composer.restore_draft(a);
        assert_eq!(composer.input.text(), "half a\nthought");
        assert!(matches!(composer.mode(), ComposerMode::Reply { message: MessageId(5), .. }));
        assert_eq!(composer.attachment().unwrap().kind, AttachmentKind::Image);
        let outgoing = composer.take_outgoing();
        assert_eq!((outgoing.reply_to, outgoing.disappears_after), (Some(MessageId(5)), Some(3600)));
        assert_eq!(composer.draft_preview(a), None);
    }

    #[test]
    fn one_draft_is_kept_as_in_the_classic_app() {
        let (a, b) = (ChatRef::Notes(1), ChatRef::Notes(2));
        let mut composer = ComposerVm::default();
        typing(&mut composer, "for a");
        composer.save_draft(a);
        composer.restore_draft(b);
        typing(&mut composer, "for b");
        composer.save_draft(b);
        assert_eq!(composer.draft_preview(a), None, "the newer draft replaced it");
        assert_eq!(composer.draft_preview(b).as_deref(), Some("for b"));
    }

    #[test]
    fn an_edit_is_not_kept_as_a_draft_and_cancelling_it_drops_the_text() {
        let mut composer = ComposerVm::default();
        composer.start_edit(MessageId(1), "old text".into());
        composer.save_draft(ChatRef::Notes(1));
        assert_eq!(composer.draft_preview(ChatRef::Notes(1)), None);
        composer.start_edit(MessageId(1), "old text".into());
        composer.cancel_mode();
        assert!(composer.is_blank() && composer.mode() == &ComposerMode::New);
    }

    #[test]
    fn paths_and_kinds() {
        assert_eq!(attachment_kind(std::path::Path::new("a/b/clip.MP4")), AttachmentKind::Video);
        assert_eq!(attachment_kind(std::path::Path::new("notes")), AttachmentKind::File);
        assert_eq!(attachment_kind(std::path::Path::new("voice_20261221.m4a")), AttachmentKind::Voice);
        assert_eq!(attachment_kind(std::path::Path::new("song.mp3")), AttachmentKind::File);
        let home = std::path::Path::new("/home/someone");
        assert_eq!(expand_path(" /tmp/x ", home), PathBuf::from("/tmp/x"));
        assert_eq!(expand_path("~/x", home), home.join("x"));
        assert_eq!(expand_path("~", home), home);
    }
}
