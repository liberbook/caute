//! The open conversation: message rows ready to draw, the selection that
//! drives scrolling, marking of several messages, search, and the list of
//! things each message allows - worked out from the domain rules here, so no
//! view repeats a rule.

use std::collections::{BTreeSet, HashMap};

use caute_application::state::OpenChat;
use caute_domain::{
    Chat, ChatKind, ChatRef, Content, DeleteMode, Deletion, Delivery, Direction, FileTransfer, Format, FormattedText,
    Member, MemberId, Message, MessageId, Profile, Sender, TransferDirection, TransferState,
};

use crate::chat_list::{icon, one_line, title, ChatIcon};
use crate::format::{day_label, duration_label, epoch_minutes, idle_label, length_label, local, short_day, short_size, size_label, ClockInfo};
use crate::grid;
use crate::intent::{Intent, MessageAction};
use crate::text::TextInput;

/// What may be done with `message` in `chat`, in the order menus show it.
pub fn message_actions(message: &Message, chat: &Chat) -> Vec<MessageAction> {
    let mut actions = Vec::new();
    if let Some(file) = &message.file {
        actions.extend(file_actions(file));
    }
    if !message.is_message() {
        actions.push(MessageAction::DeleteForMe);
        return actions;
    }
    if message.can_retry() && chat.can_send() {
        actions.push(MessageAction::Retry);
    }
    // The core refuses both in the private notes; the classic app offers neither.
    if message.can_reply() && chat.kind != ChatKind::Notes {
        if chat.can_send() {
            actions.push(MessageAction::Reply);
        }
        actions.push(MessageAction::React);
    }
    if message.can_edit() && chat.can_send() {
        actions.push(MessageAction::Edit);
    }
    if message.deletion.is_none() && !message.text.to_plain().is_empty() {
        actions.push(MessageAction::Copy);
    }
    if message.can_reply() {
        actions.push(MessageAction::Forward);
    }
    if message.quote.as_ref().is_some_and(|quote| quote.message.is_some()) {
        actions.push(MessageAction::ShowQuoted);
    }
    if message.deletion.is_none() && first_link(message).is_some() {
        actions.push(MessageAction::OpenLink);
    }
    if message.is_blocked() || message.deletion.is_none() && has_secret(&message.text) {
        actions.push(MessageAction::Reveal);
    }
    actions.push(MessageAction::Info);
    if matches!(chat.kind, ChatKind::Group { .. } | ChatKind::Direct { .. }) && !message.reactions.is_empty() {
        actions.push(MessageAction::WhoReacted);
    }
    actions.push(MessageAction::Select);
    for mode in message.delete_modes() {
        actions.push(match mode {
            DeleteMode::ForMe => MessageAction::DeleteForMe,
            DeleteMode::ForEveryone => MessageAction::DeleteForEveryone,
        });
    }
    if let ChatKind::Group { my_role, member: true, .. } = chat.kind {
        if message.can_moderate(my_role) {
            actions.push(MessageAction::Moderate);
        } else if !my_role.can_moderate() && matches!(message.sender, Sender::Member { .. }) && message.can_reply() {
            // Moderators act themselves; everyone else can tell them.
            actions.push(MessageAction::Report);
        }
    }
    actions
}

/// The text has parts that stay hidden until the reader asks for them.
pub fn has_secret(text: &FormattedText) -> bool {
    text.0.iter().any(|span| span.format == Format::Secret)
}

/// Every link of a message, each once, in the order they appear: those in
/// its text, then the one of its preview card.
pub fn links(message: &Message) -> Vec<(String, Option<String>)> {
    let mut found: Vec<(String, Option<String>)> = Vec::new();
    // A link card shows its address, which is its target.
    let card = match &message.content {
        Content::Link { uri, .. } => Some((uri.as_str(), None)),
        _ => None,
    };
    for (link, shown) in message.text.links_shown().chain(card) {
        if !found.iter().any(|(known, _)| known == link) {
            found.push((link.to_owned(), shown.map(str::to_owned)));
        }
    }
    found
}

/// What may be done with several marked messages at once.
pub fn selection_actions(messages: &[&Message], chat: &Chat) -> Vec<MessageAction> {
    let mut actions = Vec::new();
    if messages.is_empty() {
        return actions;
    }
    let all = |action: MessageAction| messages.iter().all(|m| message_actions(m, chat).contains(&action));
    for action in [
        MessageAction::Forward,
        MessageAction::Copy,
        MessageAction::DeleteForMe,
        MessageAction::DeleteForEveryone,
        MessageAction::Moderate,
    ] {
        if all(action) {
            actions.push(action);
        }
    }
    actions
}

/// What may be done with a file now.
pub fn file_actions(file: &FileTransfer) -> Vec<MessageAction> {
    let mut actions = Vec::new();
    if file.can_receive() {
        actions.push(MessageAction::ReceiveFile);
    }
    if file.can_cancel() {
        actions.push(MessageAction::CancelFile);
    }
    if file.is_available() {
        actions.push(MessageAction::OpenFile);
        actions.push(MessageAction::SaveFile);
    }
    actions
}

/// The first link of a message: from its text, or its preview card.
pub fn first_link(message: &Message) -> Option<String> {
    message.text.links().next().map(str::to_owned).or_else(|| match &message.content {
        Content::Link { uri, .. } => Some(uri.clone()),
        _ => None,
    })
}

/// The text as the user would type it to get this formatting. The core gives
/// only the parsed form, so editing starts from this reconstruction.
pub fn to_markdown(text: &FormattedText) -> String {
    const COLOURS: [&str; 6] = ["red", "green", "blue", "yellow", "cyan", "magenta"];
    let mut source = String::new();
    for span in &text.0 {
        let wrap = match &span.format {
            Format::Bold => Some("*"),
            Format::Italic => Some("_"),
            Format::StrikeThrough => Some("~"),
            Format::Snippet => Some("`"),
            Format::Secret => Some("#"),
            _ => None,
        };
        match (&span.format, wrap) {
            (_, Some(mark)) => source.extend([mark, span.text.as_str(), mark]),
            (Format::Colored(colour), _) => match COLOURS.iter().position(|c| c == colour) {
                Some(index) => source.push_str(&format!("!{} {}!", index + 1, span.text)),
                None => source.push_str(&span.text),
            },
            (Format::Link { target }, _) if *target != span.text => {
                source.push_str(&format!("[{}]({target})", span.text));
            }
            // The core gives the target in a form of its own, so a link that
            // stands for itself differs from it, too: its text is a link.
            (Format::SimplexLink { target, .. }, _) if !["simplex:/", "https://", "http://"].iter().any(|start| span.text.starts_with(start)) => {
                source.push_str(&format!("[{}]({target})", span.text));
            }
            (Format::Small, _) => source.push_str(&format!("!- {}!", span.text)),
            _ => source.push_str(&span.text),
        }
    }
    source
}

/// How far a sent message got, for the mark beside its time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeliveryMark {
    /// A received message: no mark.
    None,
    Pending,
    Sent,
    Delivered,
    Failed(String),
}

impl DeliveryMark {
    /// The mark as a grid view writes it after the text: `…` on its way,
    /// `✓` sent, `✓✓` delivered, `!` failed; empty for a received message.
    pub fn glyph(&self) -> &'static str {
        match self {
            Self::None => "",
            Self::Pending => "…",
            Self::Sent => "✓",
            Self::Delivered => "✓✓",
            Self::Failed(_) => "!",
        }
    }

    /// It could not be sent: drawn as a warning, with a way to send it again.
    pub fn failed(&self) -> bool {
        matches!(self, Self::Failed(_))
    }

    /// The mark in words, for a tooltip or a screen reader; empty for none.
    pub fn words(&self) -> String {
        match self {
            Self::None => String::new(),
            Self::Pending => "sending".to_owned(),
            Self::Sent => "sent".to_owned(),
            Self::Delivered => "delivered".to_owned(),
            Self::Failed(reason) if reason.is_empty() => "not sent".to_owned(),
            Self::Failed(reason) => format!("not sent: {reason}"),
        }
    }
}

/// Where a file transfer stands, for drawing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileStage {
    Offered,
    Waiting,
    Running { percent: u8 },
    Complete,
    Cancelled,
    Failed(String),
}

impl FileStage {
    /// A short word for the stage, to put after the size (`waiting…`,
    /// `42%`); empty where the buttons and the size say enough.
    pub fn words(&self) -> String {
        match self {
            Self::Offered | Self::Complete => String::new(),
            Self::Waiting => "waiting…".to_owned(),
            Self::Running { percent } => format!("{percent}%"),
            Self::Cancelled => "cancelled".to_owned(),
            Self::Failed(_) => "failed".to_owned(),
        }
    }
}

impl Media {
    /// What the file is, in words, with its length (`Voice message 0:14`);
    /// empty for a plain file or a picture.
    pub fn words(&self) -> String {
        match self {
            Self::Voice { length } => format!("Voice message {length}"),
            Self::Video { length } => format!("Video {length}"),
            Self::File | Self::Image => String::new(),
        }
    }
}

/// The picture of a message (a photo, or the first frame of a video).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PictureLine {
    /// The small preview that came with the message, as a `data:` URI;
    /// may be empty when the sender sent none.
    pub preview: String,
    pub video: bool,
    /// The file with the whole picture, once it is on this device (for a
    /// photo only: a video's file is not a picture).
    pub file: Option<FileTransfer>,
}

/// What kind of media a file row stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Media {
    File,
    Image,
    Video { length: String },
    Voice { length: String },
}

/// The file line of a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileLine {
    pub name: String,
    pub size: String,
    /// The size in a few characters, as `ls -h` writes it: `2.3M`.
    pub size_short: String,
    pub media: Media,
    pub incoming: bool,
    pub stage: FileStage,
    /// What the user can do with the file now.
    pub actions: Vec<MessageAction>,
}

impl FileLine {
    /// Under a shown picture, whether the file's own line still has
    /// something to say: opening and saving are in the message's menu, so
    /// only a transfer that moves or failed, or another action (receive,
    /// stop), is worth a line.
    pub fn says_more_than_the_picture(&self) -> bool {
        matches!(self.stage, FileStage::Running { .. } | FileStage::Failed(_))
            || self.actions.iter().any(|action| !matches!(action, MessageAction::OpenFile | MessageAction::SaveFile))
    }
}

/// A reaction with its count.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReactionChip {
    pub emoji: String,
    pub count: u32,
    pub mine: bool,
}

/// The message another message answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuoteLine {
    pub author: String,
    pub text: String,
    /// The quoted message can be shown.
    pub target: Option<MessageId>,
}

/// Where a message stands in a run: consecutive messages of one author,
/// close in time, with nothing between them. Views draw a run as one
/// block: the name once at its start, tighter spacing inside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RunPosition {
    /// Alone: a run of one (also every event line).
    #[default]
    Single,
    First,
    Middle,
    Last,
}

impl RunPosition {
    pub fn from_ends(starts: bool, ends: bool) -> Self {
        match (starts, ends) {
            (true, true) => Self::Single,
            (true, false) => Self::First,
            (false, false) => Self::Middle,
            (false, true) => Self::Last,
        }
    }

    /// The message opens its run: the place for the author's name.
    pub fn starts(self) -> bool {
        matches!(self, Self::Single | Self::First)
    }

    /// The message closes its run: more room follows it.
    pub fn ends(self) -> bool {
        matches!(self, Self::Single | Self::Last)
    }
}

/// A run breaks after this many minutes of silence.
pub const RUN_GAP_MINUTES: i64 = 5;

/// What run grouping looks at in one message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunFacts<'a> {
    pub sender: &'a Sender,
    /// Minutes since the epoch it was sent (`None`: unknown).
    pub minutes: Option<i64>,
    /// A message, not an event line.
    pub message: bool,
}

/// Whether `current` continues the run of `previous`, the message drawn
/// just above it with no date or "unread" line between them (the caller
/// passes `None` across those). Same author, both messages (not events),
/// sent at most [`RUN_GAP_MINUTES`] apart, in order.
pub fn continues_run(previous: Option<RunFacts<'_>>, current: RunFacts<'_>) -> bool {
    let Some(previous) = previous else {
        return false;
    };
    let close = match (previous.minutes, current.minutes) {
        (Some(before), Some(now)) => (0..=RUN_GAP_MINUTES).contains(&(now - before)),
        _ => false,
    };
    previous.message && current.message && previous.sender == current.sender && close
}

impl MessageRow {
    /// The author as a heading shows it: "You" for the user's own
    /// messages, else [`Self::author`].
    pub fn display_author(&self) -> &str {
        if self.mine { "You" } else { &self.author }
    }

    /// The name an avatar's initial and colour come from: `me` (the active
    /// profile's name, e.g. `TopBarView::profile`) for the user's own
    /// messages when it is not empty, else [`Self::author`].
    pub fn avatar_name<'a>(&'a self, me: &'a str) -> &'a str {
        if self.mine && !me.is_empty() { me } else { &self.author }
    }
}

/// One message, ready to draw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageRow {
    pub id: MessageId,
    pub mine: bool,
    /// Who wrote it, always: the member, the contact (the chat's name) or
    /// "you". For views that name every line or draw an avatar; `sender`
    /// says where the name belongs in a bubble layout.
    pub author: String,
    /// Its place in a run of one author's messages.
    pub run: RunPosition,
    /// The time differs from the message before it in the run (or the
    /// run starts here): views that print the time once per run print it
    /// again here.
    pub show_time: bool,
    /// Written by a member of a group (not by the user, not an event): the
    /// rows that may carry the member's avatar.
    pub member: bool,
    /// The member's picture (a `data:image/...` URI), on the row that
    /// opens a member's run in a group, when the member has one: where a
    /// view draws the avatar. Also, on a run's first row: the contact's
    /// picture on the contact's messages in a direct chat, and the active
    /// profile's picture on the user's own messages (when the view was made
    /// with [`ConversationVm::view_as`]). `None` elsewhere (views draw
    /// initials then, from [`MessageRow::avatar_name`]).
    pub avatar: Option<String>,
    /// The author's name, where it should be shown (first of a member's run
    /// in a group, see [`RunPosition`]). Always `None` for an event: its text is the whole line
    /// and names the member itself (`bob left`).
    pub sender: Option<String>,
    pub time: String,
    /// A line about something that happened, not a message.
    pub event: bool,
    pub text: FormattedText,
    /// A link's preview card: title and address.
    pub link: Option<(String, String)>,
    /// The message is a report to the moderators: the reason, in words.
    pub report: Option<String>,
    pub quote: Option<QuoteLine>,
    pub file: Option<FileLine>,
    pub reactions: Vec<ReactionChip>,
    pub delivery: DeliveryMark,
    pub edited: bool,
    /// Why the message is shown as removed.
    pub deleted: Option<String>,
    pub forwarded: bool,
    /// The lifetime of a disappearing message, e.g. `1h`.
    pub timed: Option<String>,
    pub mentions_me: bool,
    pub unread: bool,
    /// The hidden parts of the text were asked to be shown.
    pub revealed: bool,
    pub selected: bool,
    /// Part of a multi-selection.
    pub marked: bool,
    /// Found by the search in this chat.
    pub found: bool,
    /// Where the searched words are in `text` (byte ranges of
    /// `text.to_plain()`, in order); empty when the match is elsewhere (a
    /// file name) or there is no search.
    pub matches: Vec<(usize, usize)>,
    /// The picture to show in the bubble; `None` for a removed message.
    pub picture: Option<PictureLine>,
    pub actions: Vec<MessageAction>,
    /// The author as a grid's name column writes it: `me` for the user,
    /// else the name cut in the middle to at most [`grid::NAME_MAX`]
    /// characters ([`grid::middle_cut`]).
    pub grid_name: String,
    /// The width of the chat's name column in characters, the same on
    /// every row ([`grid::name_cells`] of the names shown), so a row is
    /// drawn again when a longer name arrives.
    pub name_cells: u16,
    /// Which of the [`grid::SENDER_COLOURS`] sender colours the author
    /// has, picked from the full name ([`grid::sender_colour`]).
    pub colour: u8,
}

/// One row of the conversation.
// Nearly every row is a message, so boxing the large variant would only add an allocation per row.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    /// A date between messages of different days.
    Day(DayRule),
    /// The line above the first message that was unread when the chat was
    /// opened.
    Unread(UnreadRule),
    Message(MessageRow),
}

/// The line above the first unread message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnreadRule {
    /// `3 unread messages`.
    pub label: String,
    /// The terminal manner: `3 new`.
    pub short: String,
}

impl UnreadRule {
    pub fn new(count: u32) -> Self {
        let label = match count {
            0 | 1 => "unread message".to_owned(),
            count => format!("{count} unread messages"),
        };
        Self { label, short: format!("{} new", count.max(1)) }
    }
}

/// The line between the messages of two days.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DayRule {
    /// `Today`, `Yesterday`, `21 Dec 2026`.
    pub label: String,
    /// The terminal manner: `Tue 22 Dec`.
    pub short: String,
    /// How long the chat was quiet before it, when long (`20h idle`).
    pub idle: Option<String>,
}

/// One message found by the search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    pub id: MessageId,
    pub time: String,
    pub snippet: String,
}

/// Search inside the open chat.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ChatSearch {
    pub input: TextInput,
    /// The field takes keys; false once results are being walked.
    pub editing: bool,
    /// Found messages, oldest first. `None` before the first search.
    pub hits: Option<Vec<SearchHit>>,
    /// The hit shown now.
    pub current: usize,
}

/// The search bar, ready to draw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchView {
    pub text: String,
    pub cursor: usize,
    pub editing: bool,
    /// `3 of 12`, `no matches`, or empty before the first search.
    pub status: String,
}

/// The conversation, ready to draw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversationView {
    pub chat: ChatRef,
    pub icon: ChatIcon,
    /// `#` group, `@` contact, `*` notes (see `chat_list::prefix`).
    pub prefix: char,
    pub title: String,
    /// The contact's or group's picture, a `data:image/...` URI.
    pub image: Option<String>,
    /// Members, role, connection state.
    pub subtitle: String,
    pub rows: Vec<Row>,
    /// Index into `rows` of the selected message. `None`: the view shows the
    /// end of the conversation and follows new messages.
    pub selected: Option<usize>,
    /// Older messages are being loaded.
    pub loading: bool,
    /// Nothing older exists.
    pub reached_start: bool,
    /// How many messages are marked.
    pub marked: usize,
    pub search: Option<SearchView>,
    /// What to say when there are no messages.
    pub empty: String,
    /// Index into `rows` of the "unread" line. A view shows it (rather than
    /// the end of the conversation) when the chat is opened.
    pub first_unread: Option<usize>,
    /// Something the chat waits for from the user (joining a group they are
    /// invited to): the words and what doing it means. Drawn as a button.
    pub prompt: Option<(String, Intent)>,
}

/// The state of the conversation pane that is not in the application state.
#[derive(Debug, Clone, Default)]
pub struct ConversationVm {
    chat: Option<ChatRef>,
    selected: Option<MessageId>,
    marked: BTreeSet<MessageId>,
    pub search: Option<ChatSearch>,
    /// The loaded messages may not reach the newest one (after a jump back in time).
    pub detached: bool,
    /// The first message that was unread when the chat was opened, and how
    /// many were unread then.
    unread_from: Option<(MessageId, u32)>,
    /// Messages whose hidden text the user asked to see.
    revealed: BTreeSet<MessageId>,
    /// The pictures of the open group's members that have one.
    member_pictures: HashMap<MemberId, String>,
    /// The newest message is to be selected once the newest page is loaded.
    newest_wanted: bool,
}

impl ConversationVm {
    pub fn chat(&self) -> Option<ChatRef> {
        self.chat
    }

    /// The members of the open group arrived: their pictures go beside
    /// their runs of messages.
    pub fn set_members(&mut self, members: &[Member]) {
        self.member_pictures = members.iter().filter_map(|m| Some((m.id, m.image.clone()?))).collect();
    }

    /// Starts over for another chat (or none).
    pub fn reset(&mut self, chat: Option<ChatRef>) {
        *self = Self { chat, ..Self::default() };
    }

    pub fn selected(&self) -> Option<MessageId> {
        self.selected
    }

    pub fn select(&mut self, message: Option<MessageId>) {
        self.selected = message;
    }

    pub fn marked(&self) -> &BTreeSet<MessageId> {
        &self.marked
    }

    pub fn toggle_mark(&mut self, message: MessageId) {
        if !self.marked.remove(&message) {
            self.marked.insert(message);
        }
    }

    pub fn clear_marks(&mut self) {
        self.marked.clear();
    }

    /// Shows or hides the hidden text of a message.
    pub fn toggle_reveal(&mut self, message: MessageId) {
        if !self.revealed.remove(&message) {
            self.revealed.insert(message);
        }
    }

    /// Where the "unread" line goes; `None` takes it away.
    pub fn set_unread_from(&mut self, first: Option<(MessageId, u32)>) {
        self.unread_from = first;
    }

    pub fn unread_from(&self) -> Option<MessageId> {
        self.unread_from.map(|(id, _)| id)
    }

    /// The first message that is unread now, or - when they were all marked
    /// read already - the one `unread` received messages back from the end.
    pub fn first_unread(open: &OpenChat, unread: u32) -> Option<MessageId> {
        if let Some(message) = open.messages.iter().find(|m| m.is_unread()) {
            return Some(message.id);
        }
        if unread == 0 {
            return None;
        }
        let received = open.messages.iter().rev().filter(|m| m.direction() == Direction::Received);
        // More unread than loaded: the line goes above everything loaded.
        received.take(unread as usize).last().map(|m| m.id)
    }

    /// The messages an action applies to: the marked ones, else the selected one.
    pub fn targets(&self) -> Vec<MessageId> {
        if self.marked.is_empty() {
            self.selected.into_iter().collect()
        } else {
            self.marked.iter().copied().collect()
        }
    }

    /// Forgets messages that are no longer loaded.
    pub fn prune(&mut self, open: &OpenChat) {
        // The messages are in the chat's order, which is not the order of their ids.
        let loaded = |id: &MessageId| open.messages.iter().any(|m| m.id == *id);
        if self.selected.is_some_and(|id| !loaded(&id)) {
            self.selected = None;
        }
        self.marked.retain(loaded);
        if self.newest_wanted && !self.detached && !open.loading {
            self.newest_wanted = false;
            self.selected = open.messages.last().map(|m| m.id);
        }
    }

    /// Selects the newest message: now when it is loaded, else as soon as
    /// the newest page is (see [`Self::prune`]).
    pub fn select_newest(&mut self, open: &OpenChat) {
        self.selected = open.messages.last().map(|m| m.id);
        self.newest_wanted = self.detached || open.loading;
    }

    /// Moves the selection by `delta` messages. Moving up from "following the
    /// end" selects the newest message; moving down past it follows again.
    /// Returns true when the selection came close to the oldest loaded message.
    pub fn move_by(&mut self, open: &OpenChat, delta: isize) -> bool {
        let count = open.messages.len();
        if count == 0 {
            self.selected = None;
            return false;
        }
        let current = self.selected.and_then(|id| open.messages.iter().position(|m| m.id == id));
        let target = match current {
            None if delta < 0 => Some((count as isize + delta).max(0) as usize),
            None => None,
            Some(index) => {
                let moved = index as isize + delta;
                // While the newest messages are not loaded there is no "end" to follow.
                (moved < count as isize || self.detached).then(|| moved.clamp(0, count as isize - 1) as usize)
            }
        };
        self.selected = target.map(|index| open.messages[index].id);
        target.is_some_and(|index| index < 8)
    }

    /// Whether the selection sits on the newest loaded message.
    pub fn at_end(&self, open: &OpenChat) -> bool {
        self.selected.is_some() && self.selected == open.messages.last().map(|m| m.id)
    }

    /// The conversation as it should be drawn.
    pub fn view(&self, open: &OpenChat, chat: &Chat, clock: &ClockInfo) -> ConversationView {
        self.view_as(open, chat, clock, None)
    }

    /// [`Self::view`], with the active profile: its name and picture go on
    /// the user's own messages (`avatar_name`, `avatar`).
    pub fn view_as(&self, open: &OpenChat, chat: &Chat, clock: &ClockInfo, me: Option<&Profile>) -> ConversationView {
        let found: BTreeSet<MessageId> = self
            .search
            .as_ref()
            .and_then(|search| search.hits.as_ref())
            .map(|hits| hits.iter().map(|hit| hit.id).collect())
            .unwrap_or_default();
        let group = matches!(chat.kind, ChatKind::Group { .. });
        let mut rows = Vec::with_capacity(open.messages.len() + 8);
        let mut selected = None;
        let mut last_day = String::new();
        let mut previous: Option<RunFacts<'_>> = None;
        let mut previous_time = String::new();
        let mut first_unread = None;
        let contact = title(chat);
        let mut last_minutes: Option<i64> = None;
        for message in &open.messages {
            let time = local(&message.sent_at, clock);
            let minutes = epoch_minutes(&message.sent_at);
            let quiet = match (last_minutes, minutes) {
                (Some(before), Some(now)) => Some(now - before),
                _ => None,
            };
            last_minutes = minutes.or(last_minutes);
            if time.date != last_day {
                rows.push(Row::Day(DayRule {
                    label: day_label(&time.date, clock),
                    short: short_day(&time.date, clock),
                    idle: quiet.and_then(idle_label),
                }));
                last_day.clone_from(&time.date);
                previous = None;
            }
            if let Some((_, count)) = self.unread_from.filter(|(id, _)| *id == message.id) {
                first_unread = Some(rows.len());
                rows.push(Row::Unread(UnreadRule::new(count)));
                previous = None;
            }
            let facts = RunFacts { sender: &message.sender, minutes: epoch_minutes(&message.sent_at), message: message.is_message() };
            let continues = continues_run(previous, facts);
            previous = Some(facts);
            if self.selected == Some(message.id) {
                selected = Some(rows.len());
            }
            let mut row = message_row(message, chat, time.clock);
            // Where the run ends is known once the next message is seen;
            // `Middle` and `Single` stand for "continues" and "starts" until then.
            row.run = if continues { RunPosition::Middle } else { RunPosition::Single };
            row.show_time = !continues || row.time != previous_time;
            previous_time.clone_from(&row.time);
            row.author = match &message.sender {
                Sender::Me => "you".to_owned(),
                Sender::Member { name, .. } => name.clone(),
                _ => contact.clone(),
            };
            row.grid_name = if row.mine { "me".to_owned() } else { grid::middle_cut(&row.author, grid::NAME_MAX) };
            row.colour = grid::sender_colour(&row.author);
            // A message names its author once per run, in groups; an
            // event's text already says who it is about.
            let show_sender = group && !continues && message.is_message() && matches!(message.sender, Sender::Member { .. });
            if !show_sender {
                row.sender = None;
            }
            if !continues && message.is_message() {
                row.avatar = match &message.sender {
                    Sender::Member { id, .. } if group => self.member_pictures.get(id).cloned(),
                    Sender::Me => me.and_then(|me| me.image.clone()),
                    Sender::Member { .. } => None,
                    _ if !group => chat.image.clone(),
                    _ => None,
                };
            }
            row.selected = self.selected == Some(message.id);
            row.marked = self.marked.contains(&message.id);
            row.revealed = self.revealed.contains(&message.id);
            if message.is_blocked() && !row.revealed {
                row.hide_content();
            }
            row.found = found.contains(&message.id);
            if row.found {
                if let Some(search) = &self.search {
                    row.matches = find_matches(&row.text.to_plain(), search.input.text());
                }
            }
            rows.push(Row::Message(row));
        }
        close_runs(&mut rows);
        set_name_cells(&mut rows);
        let subtitle = match &chat.kind {
            _ if chat.prepared => "not connected yet".to_owned(),
            ChatKind::Direct { ready: true } => String::new(),
            ChatKind::Direct { ready: false } => "not connected yet".to_owned(),
            ChatKind::Group { my_role, member, invited, members } => {
                let role = format!("{my_role:?}").to_lowercase();
                if *member {
                    let count = if *members == 1 { "1 member".to_owned() } else { format!("{members} members") };
                    format!("{count} · you are {role}")
                } else if *invited {
                    "you are invited to this group".to_owned()
                } else {
                    "you are not a member".to_owned()
                }
            }
            ChatKind::Notes => "notes to self".to_owned(),
            ChatKind::Request => "contact request".to_owned(),
            ChatKind::Connection(_) => "pending connection".to_owned(),
        };
        let search = self.search.as_ref().map(|search| SearchView {
            text: search.input.text().to_owned(),
            cursor: search.input.cursor(),
            editing: search.editing,
            status: match &search.hits {
                None => String::new(),
                Some(hits) if hits.is_empty() => "no matches".to_owned(),
                Some(hits) => format!("{} of {}", search.current + 1, hits.len()),
            },
        });
        ConversationView {
            chat: chat.chat,
            icon: icon(chat),
            prefix: crate::chat_list::prefix(chat),
            title: title(chat),
            image: chat.image.clone(),
            subtitle,
            rows,
            selected,
            loading: open.loading,
            reached_start: open.reached_start,
            marked: self.marked.len(),
            search,
            empty: if open.loading { "Loading…" } else { "No messages yet." }.to_owned(),
            first_unread,
            prompt: match (chat.chat, &chat.kind) {
                _ if chat.prepared => {
                    let words = if matches!(chat.kind, ChatKind::Group { .. }) && !chat.business { "Join" } else { "Connect" };
                    Some((words.to_owned(), Intent::ShowConnectPrepared(chat.chat)))
                }
                (ChatRef::Group(group), ChatKind::Group { member: false, invited: true, .. }) => {
                    Some(("Join this group".to_owned(), Intent::ShowJoinGroup(group)))
                }
                _ => None,
            },
        }
    }
}

/// Turn the provisional run marks of [`ConversationVm::view`] (`Single`:
/// starts a run, `Middle`: continues one) into the final positions, now
/// that each row's successor is known.
fn close_runs(rows: &mut [Row]) {
    for index in 0..rows.len() {
        let next_continues = matches!(rows.get(index + 1), Some(Row::Message(next)) if next.run == RunPosition::Middle);
        if let Row::Message(row) = &mut rows[index] {
            row.run = RunPosition::from_ends(row.run == RunPosition::Single, !next_continues);
        }
    }
}

/// Every message row gets the width of the name column: the longest name
/// shown at the start of a run (an event shows none).
fn set_name_cells(rows: &mut [Row]) {
    let shown = rows.iter().filter_map(|row| match row {
        Row::Message(message) if message.run.starts() && !message.event => Some(message.grid_name.as_str()),
        _ => None,
    });
    let cells = grid::name_cells(shown) as u16;
    for row in rows.iter_mut() {
        if let Row::Message(message) = row {
            message.name_cells = cells;
        }
    }
}

fn file_line(file: &FileTransfer, content: &Content) -> FileLine {
    FileLine {
        name: file.name.clone(),
        size: size_label(file.size),
        size_short: short_size(file.size),
        media: match content {
            Content::Image { .. } => Media::Image,
            Content::Video { seconds, .. } => Media::Video { length: length_label(*seconds) },
            Content::Voice { seconds } => Media::Voice { length: length_label(*seconds) },
            _ => Media::File,
        },
        incoming: file.direction == TransferDirection::Receiving,
        stage: match &file.state {
            TransferState::Offered => FileStage::Offered,
            TransferState::Waiting => FileStage::Waiting,
            TransferState::Running { .. } => FileStage::Running { percent: file.percent().unwrap_or(0) },
            TransferState::Complete => FileStage::Complete,
            TransferState::Cancelled => FileStage::Cancelled,
            TransferState::Failed { reason, .. } => FileStage::Failed(reason.clone()),
        },
        actions: file_actions(file),
    }
}

/// The reason of a report as the classic app words it; a reason this
/// program does not know is shown as the core names it.
fn report_reason(code: &str) -> String {
    crate::intent::ReportReason::ALL
        .into_iter()
        .find(|reason| reason.code() == code)
        .map_or_else(|| code.to_owned(), |reason| reason.label().to_lowercase())
}

impl MessageRow {
    /// Leaves only who, when and "blocked", as the classic app shows a
    /// message of a blocked member until the user reveals it.
    fn hide_content(&mut self) {
        self.text = FormattedText::default();
        self.link = None;
        self.report = None;
        self.quote = None;
        self.file = None;
        self.reactions.clear();
        self.forwarded = false;
    }
}

/// One message as a row, without the marks that depend on the view model's state.
pub fn message_row(message: &Message, chat: &Chat, time: String) -> MessageRow {
    let mine = message.direction() == Direction::Sent;
    let deleted = message.deletion.as_ref().map(|deletion| match deletion {
        Deletion::ByAuthor => "deleted".to_owned(),
        Deletion::Moderated { by } => format!("moderated by {by}"),
        Deletion::Blocked => "blocked".to_owned(),
    });
    MessageRow {
        id: message.id,
        mine,
        author: String::new(),
        run: RunPosition::Single,
        show_time: true,
        member: message.is_message() && matches!(message.sender, Sender::Member { .. }),
        avatar: None,
        sender: match &message.sender {
            Sender::Member { name, .. } => Some(name.clone()),
            _ => None,
        },
        time,
        event: !message.is_message(),
        text: message.text.clone(),
        link: match &message.content {
            Content::Link { title, uri } => Some((title.clone(), uri.clone())),
            _ => None,
        },
        report: match &message.content {
            Content::Report { reason } => Some(report_reason(reason)),
            _ => None,
        },
        quote: message.quote.as_ref().map(|quote| QuoteLine {
            author: quote.author.clone(),
            // A quoted file or picture has no words of its own.
            text: match one_line(&FormattedText::plain(quote.text.clone())) {
                text if text.is_empty() => "attachment".to_owned(),
                text => text,
            },
            target: quote.message,
        }),
        file: message.file.as_ref().map(|file| file_line(file, &message.content)),
        reactions: message
            .reactions
            .iter()
            .map(|r| ReactionChip { emoji: r.reaction.0.clone(), count: r.count, mine: r.mine })
            .collect(),
        delivery: match (&message.delivery, mine) {
            (_, false) => DeliveryMark::None,
            (Delivery::Pending, _) => DeliveryMark::Pending,
            (Delivery::Delivered, _) => DeliveryMark::Delivered,
            (Delivery::Failed(reason), _) => DeliveryMark::Failed(reason.clone()),
            _ => DeliveryMark::Sent,
        },
        edited: message.edited,
        deleted,
        forwarded: message.forwarded,
        timed: message.disappears_after.map(duration_label),
        mentions_me: message.mentions_me,
        unread: message.is_unread(),
        revealed: false,
        selected: false,
        marked: false,
        found: false,
        matches: Vec::new(),
        picture: match (&message.content, &message.deletion) {
            (Content::Image { preview }, None) => Some(PictureLine {
                preview: preview.clone(),
                video: false,
                file: message.file.clone().filter(FileTransfer::is_available),
            }),
            (Content::Video { preview, .. }, None) => Some(PictureLine { preview: preview.clone(), video: true, file: None }),
            _ => None,
        },
        actions: message_actions(message, chat),
        grid_name: String::new(),
        name_cells: grid::NAME_MIN as u16,
        colour: 0,
    }
}

/// Where `query` occurs in `text`, ignoring case: byte ranges of `text`,
/// in order, not overlapping. Empty for an empty query.
pub fn find_matches(text: &str, query: &str) -> Vec<(usize, usize)> {
    let fold = |c: char| c.to_lowercase().next().unwrap_or(c);
    let wanted: Vec<char> = query.trim().chars().map(fold).collect();
    if wanted.is_empty() {
        return Vec::new();
    }
    let chars: Vec<(usize, char)> = text.char_indices().map(|(at, c)| (at, fold(c))).collect();
    let mut found = Vec::new();
    let mut at = 0;
    while at + wanted.len() <= chars.len() {
        if chars[at..at + wanted.len()].iter().map(|(_, c)| *c).eq(wanted.iter().copied()) {
            let end = chars.get(at + wanted.len()).map_or(text.len(), |(byte, _)| *byte);
            found.push((chars[at].0, end));
            at += wanted.len();
        } else {
            at += 1;
        }
    }
    found
}

#[cfg(test)]
mod run_tests {
    use super::*;
    use caute_domain::{MemberId, Role};

    fn member(id: i64) -> Sender {
        Sender::Member { id: MemberId(id), name: format!("m{id}"), role: Role::Member }
    }

    fn at(sender: &Sender, minutes: i64) -> RunFacts<'_> {
        RunFacts { sender, minutes: Some(minutes), message: true }
    }

    #[test]
    fn a_run_is_one_author_with_short_pauses_and_nothing_between() {
        let (dana, erin) = (member(1), member(2));
        assert!(!continues_run(None, at(&dana, 0)), "after a date or unread line, or at the top");
        assert!(continues_run(Some(at(&dana, 0)), at(&dana, 0)));
        assert!(continues_run(Some(at(&dana, 0)), at(&dana, RUN_GAP_MINUTES)));
        assert!(!continues_run(Some(at(&dana, 0)), at(&dana, RUN_GAP_MINUTES + 1)), "a pause breaks the run");
        assert!(!continues_run(Some(at(&dana, 0)), at(&erin, 0)), "another author");
        assert!(!continues_run(Some(at(&Sender::Me, 0)), at(&dana, 0)));
        assert!(continues_run(Some(at(&Sender::Me, 0)), at(&Sender::Me, 1)));
        let event = RunFacts { message: false, ..at(&dana, 0) };
        assert!(!continues_run(Some(event), at(&dana, 0)), "an event line breaks a run");
        assert!(!continues_run(Some(at(&dana, 0)), event), "and is never part of one");
        assert!(!continues_run(Some(at(&dana, 5)), at(&dana, 3)), "out of order");
        let unknown = RunFacts { minutes: None, ..at(&dana, 0) };
        assert!(!continues_run(Some(unknown), at(&dana, 0)));
    }

    #[test]
    fn positions_follow_from_where_runs_start() {
        use RunPosition::{First, Last, Middle, Single};
        let base = MessageRow {
            id: MessageId(0),
            mine: false,
            author: String::new(),
            run: Single,
            show_time: true,
            member: false,
            avatar: None,
            sender: None,
            time: String::new(),
            event: false,
            text: FormattedText::plain("x"),
            link: None,
            report: None,
            quote: None,
            file: None,
            reactions: Vec::new(),
            delivery: DeliveryMark::None,
            edited: false,
            deleted: None,
            forwarded: false,
            timed: None,
            mentions_me: false,
            unread: false,
            revealed: false,
            selected: false,
            marked: false,
            found: false,
            matches: Vec::new(),
            picture: None,
            actions: Vec::new(),
            grid_name: String::new(),
            name_cells: 6,
            colour: 0,
        };
        // Provisional marks: Single starts a run, Middle continues one.
        let marks = [Single, Middle, Middle, Single, Single, Middle];
        let mut rows: Vec<Row> = marks.iter().map(|run| Row::Message(MessageRow { run: *run, ..base.clone() })).collect();
        rows.insert(4, Row::Day(DayRule { label: "Tue".to_owned(), short: "Tue".to_owned(), idle: None }));
        close_runs(&mut rows);
        let got: Vec<_> = rows.iter().filter_map(|row| match row { Row::Message(m) => Some(m.run), _ => None }).collect();
        assert_eq!(got, [First, Middle, Last, Single, First, Last]);
    }
}

#[cfg(test)]
mod author_tests {
    use super::*;
    use caute_application::testing::{ids, FakeBackend};
    use caute_domain::ProfileId;

    fn rows(me: Option<&Profile>, image: Option<&str>) -> Vec<MessageRow> {
        let backend = FakeBackend::seeded();
        let mut chat = backend.chat(ids::BOB).expect("bob");
        chat.image = image.map(str::to_owned);
        let open = OpenChat {
            chat: ids::BOB,
            messages: backend.messages(ids::BOB),
            reached_start: true,
            loading: false,
            detached: false,
            first_unread: None,
        };
        let clock = ClockInfo { today: "2026-12-21".into(), zone: 0.into(), now: None };
        ConversationVm::default()
            .view_as(&open, &chat, &clock, me)
            .rows
            .into_iter()
            .filter_map(|row| if let Row::Message(m) = row { Some(m) } else { None })
            .collect()
    }

    #[test]
    fn own_messages_say_you_and_carry_the_profile_picture() {
        let me = Profile {
            id: ProfileId(1),
            display_name: "alice".into(),
            full_name: String::new(),
            active: true,
            hidden: false,
            notifications: true,
            image: Some("data:image/png;base64,me".into()),
        };
        let rows = rows(Some(&me), Some("data:image/png;base64,bob"));
        let own = rows.iter().find(|r| r.mine && !r.event && r.run.starts()).expect("an own message");
        assert_eq!(own.author, "you", "author keeps its meaning");
        assert_eq!(own.display_author(), "You");
        assert_eq!(own.avatar_name("alice"), "alice");
        assert_eq!(own.avatar.as_deref(), Some("data:image/png;base64,me"));
        let theirs = rows.iter().find(|r| !r.mine && !r.event && r.run.starts()).expect("a contact message");
        assert_eq!(theirs.display_author(), theirs.author);
        assert_eq!(theirs.avatar_name("alice"), theirs.author);
        assert_eq!(theirs.avatar.as_deref(), Some("data:image/png;base64,bob"), "the contact's picture in a direct chat");
        assert!(rows.iter().filter(|r| !r.run.starts()).all(|r| r.avatar.is_none()), "only on a run's first row");
    }

    #[test]
    fn without_a_profile_own_rows_fall_back_to_the_author() {
        let rows = rows(None, None);
        let own = rows.iter().find(|r| r.mine && !r.event).expect("an own message");
        assert_eq!((own.display_author(), own.avatar_name(""), own.avatar.as_deref()), ("You", "you", None));
    }
}

#[cfg(test)]
mod source_tests {
    use super::*;
    use caute_domain::Span;

    /// Review conversation.rs:169: what the core parsed reads the same when
    /// it is parsed again.
    #[test]
    fn an_edit_starts_from_text_that_means_the_same() {
        let span = |text: &str, format| Span { text: text.into(), format };
        let link = |target: &str| Format::SimplexLink { target: target.into(), kind: "contact".into() };
        let text = FormattedText(vec![
            span("write to ", Format::Plain),
            span("me", link("simplex:/a#abc?h=smp.example.org")),
            span(" or ", Format::Plain),
            // Without a name the text is the link as it was typed.
            span("https://smp.example.org/a#abc", link("simplex:/a#abc?h=smp.example.org")),
            span(" ", Format::Plain),
            span("fine print", Format::Small),
        ]);
        let source = "write to [me](simplex:/a#abc?h=smp.example.org) or https://smp.example.org/a#abc !- fine print!";
        assert_eq!(to_markdown(&text), source);
    }
}
