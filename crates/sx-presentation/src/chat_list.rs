//! The chat list: which chats are shown, in what words, and which is selected.

use sx_application::state::AppState;
use sx_domain::{
    Chat, ChatKind, ChatRef, ConnectionStage, Content, Deletion, Format, FormattedText, Message, NotificationMode,
    Sender, TagId,
};

use crate::format::{length_label, list_time, ClockInfo};
use crate::intent::Intent;
use crate::text::TextInput;

/// The picture beside a chat's name, for the front end to draw its way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChatIcon {
    Contact,
    /// A contact whose connection is not ready yet.
    ContactPending,
    Group,
    /// A group the user is not a member of any more (left or removed).
    GroupInactive,
    /// A group the user is invited to and has not joined yet.
    GroupInvited,
    Notes,
    /// Someone asks to connect.
    Request,
    /// A link that was created or used and is not a contact yet.
    Connection,
}

/// The icon of a chat row.
pub fn icon(chat: &Chat) -> ChatIcon {
    match &chat.kind {
        ChatKind::Direct { ready: true } => ChatIcon::Contact,
        ChatKind::Direct { ready: false } => ChatIcon::ContactPending,
        ChatKind::Group { member: true, .. } => ChatIcon::Group,
        ChatKind::Group { member: false, invited: true, .. } => ChatIcon::GroupInvited,
        ChatKind::Group { member: false, .. } => ChatIcon::GroupInactive,
        ChatKind::Notes => ChatIcon::Notes,
        ChatKind::Request => ChatIcon::Request,
        ChatKind::Connection(_) => ChatIcon::Connection,
    }
}

/// The character that says what a chat is, in the terminal manner: `#` a
/// group, `*` the notes, `@` a contact (and anything one talks with).
pub fn prefix(chat: &Chat) -> char {
    match chat.kind {
        ChatKind::Group { .. } => '#',
        ChatKind::Notes => '*',
        _ => '@',
    }
}

/// The name of a chat row; connections have none of their own.
pub fn title(chat: &Chat) -> String {
    match &chat.kind {
        ChatKind::Connection(pending) if chat.title.is_empty() => {
            if pending.initiated { "One-time invitation" } else { "Connecting via link" }.to_owned()
        }
        _ => chat.title.clone(),
    }
}

/// Text on one line, with hidden parts kept hidden.
pub fn one_line(text: &FormattedText) -> String {
    let mut line = String::new();
    for span in &text.0 {
        if span.format == Format::Secret {
            line.push_str("•••");
        } else {
            line.push_str(&span.text);
        }
    }
    line.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What a message is, in a few words, for previews, quotes and banners.
pub fn summary(message: &Message) -> String {
    match &message.deletion {
        Some(Deletion::ByAuthor) => return "deleted message".to_owned(),
        Some(Deletion::Moderated { by }) => return format!("moderated by {by}"),
        Some(Deletion::Blocked) => return "blocked".to_owned(),
        None => {}
    }
    let text = one_line(&message.text);
    let name = message.file.as_ref().map_or("", |file| file.name.as_str());
    let attachment = match &message.content {
        Content::Image { .. } => "[image]".to_owned(),
        Content::Video { seconds, .. } => format!("[video {}]", length_label(*seconds)),
        Content::Voice { seconds } => format!("[voice message {}]", length_label(*seconds)),
        Content::File => format!("[file] {name}"),
        Content::Report { reason } => format!("[report: {reason}]"),
        _ if message.file.is_some() => format!("[file] {name}"),
        _ => String::new(),
    };
    match (attachment.is_empty(), text.is_empty()) {
        (true, _) => text,
        (false, true) => attachment,
        (false, false) => format!("{attachment} {text}"),
    }
}

fn preview(chat: &Chat) -> String {
    // Made from a link (or built in, like the SimpleX team's contact) and
    // not connected: the classic app says the same.
    if chat.prepared {
        return match chat.kind {
            ChatKind::Group { .. } if !chat.business => "open to join",
            _ => "open to connect",
        }
        .to_owned();
    }
    match &chat.kind {
        ChatKind::Request => return "wants to connect to you".to_owned(),
        // The invitation matters more than whatever line came with it.
        ChatKind::Group { member: false, invited: true, .. } => return "you are invited to the group · open to join".to_owned(),
        ChatKind::Connection(pending) => {
            let text = match pending.stage {
                ConnectionStage::LinkCreated => "you shared a one-time link",
                ConnectionStage::Connecting => "connecting…",
                ConnectionStage::Ready => "connected",
                ConnectionStage::Failed => "connection failed",
            };
            return if pending.incognito { format!("{text} (incognito)") } else { text.to_owned() };
        }
        _ => {}
    }
    match &chat.last {
        Some(message) => {
            let text = summary(message);
            match &message.sender {
                Sender::Member { name, .. } if message.is_message() => format!("{name}: {text}"),
                // An event arrives worded in full ("bob left").
                _ => text,
            }
        }
        None => match chat.kind {
            // Either still connecting or never asked to: the domain does
            // not tell the two apart, and this is true of both.
            ChatKind::Direct { ready: false } => "not connected yet".to_owned(),
            ChatKind::Group { member: false, .. } => "you are not a member".to_owned(),
            _ => String::new(),
        },
    }
}

/// How a row stands out, as the classic app colours its titles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RowMark {
    Normal,
    /// Waits for the user's answer: a contact request, an invitation to a group.
    NeedsAnswer,
    /// Not usable yet: a connection in progress, a contact still connecting.
    Pending,
}

fn mark(chat: &Chat) -> RowMark {
    match &chat.kind {
        _ if chat.prepared => RowMark::NeedsAnswer,
        ChatKind::Request | ChatKind::Group { member: false, invited: true, .. } => RowMark::NeedsAnswer,
        ChatKind::Connection(_) | ChatKind::Direct { ready: false } => RowMark::Pending,
        _ => RowMark::Normal,
    }
}

/// A kind of chat to narrow the list to, like the classic app's preset lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChatFilter {
    /// Contacts, with contact requests and connections in progress.
    Contacts,
    Groups,
    /// Chats with businesses (groups underneath, listed apart).
    Businesses,
    Notes,
}

impl ChatFilter {
    pub const ALL: [Self; 4] = [Self::Contacts, Self::Groups, Self::Businesses, Self::Notes];

    pub fn label(self) -> &'static str {
        match self {
            Self::Contacts => "Contacts",
            Self::Groups => "Groups",
            Self::Businesses => "Businesses",
            Self::Notes => "Notes",
        }
    }

    pub fn accepts(self, chat: &Chat) -> bool {
        // The domain sorts chats as the classic app does (a business chat
        // is a group underneath, but is not listed among the groups).
        chat.in_preset(match self {
            Self::Contacts => sx_domain::PresetFilter::Contacts,
            Self::Groups => sx_domain::PresetFilter::Groups,
            Self::Businesses => sx_domain::PresetFilter::Businesses,
            Self::Notes => sx_domain::PresetFilter::Notes,
        })
    }
}

/// The preview line of the chat comes from an event, not from a message.
fn is_event_preview(chat: &Chat) -> bool {
    let special = chat.prepared
        || matches!(chat.kind, ChatKind::Request | ChatKind::Connection(_) | ChatKind::Group { member: false, invited: true, .. });
    !special && chat.last.as_ref().is_some_and(|message| !message.is_message())
}

/// One row of the chat list, ready to draw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatRow {
    pub chat: ChatRef,
    /// Its place in the list as shown, from 1: the number "go to chat N" takes.
    pub number: usize,
    /// `#` group, `@` contact, `*` notes (see [`prefix`]).
    pub prefix: char,
    /// How long ago it was active, short: `now`, `5m`, `1d`, `5w`, `3mo`.
    pub age: String,
    pub icon: ChatIcon,
    pub title: String,
    /// The contact's or group's picture, a `data:image/...` URI.
    pub image: Option<String>,
    pub preview: String,
    /// The preview is an unsent draft of the user.
    pub draft: bool,
    /// The preview is a line about something that happened in the chat (a
    /// setting changed, someone joined), not a message.
    pub event: bool,
    pub mark: RowMark,
    pub time: String,
    /// The number in the badge; 0 with `attention` set is a bare dot.
    pub unread: u32,
    /// Unread or marked unread.
    pub attention: bool,
    /// The user is mentioned in an unread message.
    pub mention: bool,
    /// Reports of members that wait for the user as a moderator of the
    /// group; 0 for everyone else. Drawn as a flag with the number.
    pub reports: u32,
    pub muted: bool,
    pub favorite: bool,
    /// The row under the cursor.
    pub selected: bool,
    /// The conversation on screen.
    pub open: bool,
    /// Emoji or name of each tag of the chat.
    pub tags: Vec<String>,
}

impl ChatRow {
    /// The preview as one line of a grid view: an unsent draft says so
    /// (`draft: reading list`).
    pub fn preview_line(&self) -> String {
        if self.draft { format!("draft: {}", self.preview) } else { self.preview.clone() }
    }
}

/// A filter the user can switch, shown above the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterChip {
    pub label: String,
    pub active: bool,
    /// What a click on it does.
    pub intent: Intent,
}

/// The whole chat list, ready to draw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatListView {
    pub rows: Vec<ChatRow>,
    /// Index of the selected row.
    pub selected: Option<usize>,
    /// The search text and the byte index of its cursor, while searching.
    pub search: Option<(String, usize)>,
    pub chips: Vec<FilterChip>,
    /// The filters as one line of short words, for a grid view: `all`,
    /// `unread`, `groups`, `contacts`, `notes` always, then `favourites`,
    /// `businesses` and the user's tags where there are such chats.
    pub filters: Vec<FilterChip>,
    /// What to say when there are no rows.
    pub empty: String,
}

/// The state of the chat list that is not in the application state:
/// search, filters and the cursor.
#[derive(Debug, Clone, Default)]
pub struct ChatListVm {
    /// The search field, while it is open.
    pub search: Option<TextInput>,
    pub unread_only: bool,
    pub favorites_only: bool,
    /// Only one kind of chat.
    pub kind: Option<ChatFilter>,
    pub tag: Option<TagId>,
    selected: Option<ChatRef>,
}

impl ChatListVm {
    pub fn has_filters(&self) -> bool {
        self.unread_only || self.favorites_only || self.kind.is_some() || self.tag.is_some()
    }

    pub fn clear_filters(&mut self) {
        self.unread_only = false;
        self.favorites_only = false;
        self.kind = None;
        self.tag = None;
    }

    /// The kinds of chat the profile has at all; a filter for a kind
    /// without chats would only show an empty list.
    fn kinds(state: &AppState) -> Vec<ChatFilter> {
        ChatFilter::ALL.into_iter().filter(|kind| state.chats.iter().any(|chat| kind.accepts(chat))).collect()
    }

    /// The next filter of one list: each kind of chat, then each tag, then everything.
    pub fn cycle_filter(&mut self, state: &AppState) {
        let kinds = Self::kinds(state);
        let first_tag = state.tags.first().map(|tag| tag.id);
        match (self.kind, self.tag) {
            (None, None) => match kinds.first() {
                Some(kind) => self.kind = Some(*kind),
                None => self.tag = first_tag,
            },
            (Some(kind), _) => {
                let next = kinds.iter().position(|k| *k == kind).and_then(|index| kinds.get(index + 1)).copied();
                self.kind = next;
                self.tag = if next.is_none() { first_tag } else { None };
            }
            (None, Some(_)) => self.cycle_tag(state),
        }
    }

    /// The next tag as the filter; after the last one, none.
    pub fn cycle_tag(&mut self, state: &AppState) {
        let position = self.tag.and_then(|tag| state.tags.iter().position(|t| t.id == tag));
        self.tag = match position {
            Some(index) => state.tags.get(index + 1).map(|t| t.id),
            None => state.tags.first().map(|t| t.id),
        };
    }

    fn shows(&self, chat: &Chat, open: Option<ChatRef>) -> bool {
        let query = self.search.as_ref().map_or("", TextInput::text);
        // The open chat stays in an "unread" list after it was read, as in the classic app.
        chat.matches(query)
            && (!self.unread_only || chat.is_unread() || open == Some(chat.chat))
            && (!self.favorites_only || chat.favorite)
            && self.kind.is_none_or(|kind| kind.accepts(chat))
            && self.tag.is_none_or(|tag| chat.tags.contains(&tag))
    }

    /// The chats that pass the search and the filters, in list order.
    pub fn visible<'a>(&self, state: &'a AppState) -> Vec<&'a Chat> {
        let open = state.open.as_ref().map(|open| open.chat);
        state.chats.iter().filter(|chat| self.shows(chat, open)).collect()
    }

    /// The selected chat: the remembered one while it is visible, else the first.
    pub fn selected(&self, state: &AppState) -> Option<ChatRef> {
        let visible = self.visible(state);
        self.selected.filter(|chat| visible.iter().any(|c| c.chat == *chat)).or_else(|| visible.first().map(|c| c.chat))
    }

    pub fn select(&mut self, chat: ChatRef) {
        self.selected = Some(chat);
    }

    /// Moves the cursor by `delta` rows, stopping at the ends.
    pub fn move_by(&mut self, state: &AppState, delta: isize) {
        let visible = self.visible(state);
        if visible.is_empty() {
            return;
        }
        let current = self.selected(state).and_then(|chat| visible.iter().position(|c| c.chat == chat)).unwrap_or(0);
        let target = current.saturating_add_signed(delta).min(visible.len() - 1);
        self.selected = Some(visible[target].chat);
    }

    /// The chat with `number` (from 1) in the list as shown.
    pub fn numbered(&self, state: &AppState, number: usize) -> Option<ChatRef> {
        number.checked_sub(1).and_then(|index| self.visible(state).get(index).map(|chat| chat.chat))
    }

    /// The chat `delta` rows from the open one (or from the selected one).
    pub fn beside_open(&self, state: &AppState, delta: isize) -> Option<ChatRef> {
        let visible = self.visible(state);
        let from = state.open.as_ref().map(|open| open.chat).or_else(|| self.selected(state))?;
        let at = visible.iter().position(|chat| chat.chat == from)?;
        visible.get(at.checked_add_signed(delta)?).map(|chat| chat.chat)
    }

    pub fn move_to_end(&mut self, state: &AppState, last: bool) {
        let visible = self.visible(state);
        self.selected = if last { visible.last() } else { visible.first() }.map(|c| c.chat);
    }

    /// The filters of [`ChatListView::filters`].
    fn filter_words(&self, state: &AppState) -> Vec<FilterChip> {
        let kind = |kind: ChatFilter, word: &str| {
            let active = self.kind == Some(kind);
            FilterChip { label: word.to_owned(), active, intent: Intent::SetChatFilter((!active).then_some(kind)) }
        };
        let mut words = vec![
            FilterChip { label: "all".to_owned(), active: !self.has_filters(), intent: Intent::ClearFilters },
            FilterChip { label: "unread".to_owned(), active: self.unread_only, intent: Intent::ToggleUnreadFilter },
            kind(ChatFilter::Groups, "groups"),
            kind(ChatFilter::Contacts, "contacts"),
            kind(ChatFilter::Notes, "notes"),
        ];
        if self.favorites_only || state.chats.iter().any(|chat| chat.favorite) {
            words.push(FilterChip { label: "favourites".to_owned(), active: self.favorites_only, intent: Intent::ToggleFavoritesFilter });
        }
        if self.kind == Some(ChatFilter::Businesses) || Self::kinds(state).contains(&ChatFilter::Businesses) {
            words.push(kind(ChatFilter::Businesses, "businesses"));
        }
        words.extend(state.tags.iter().map(|tag| {
            let active = self.tag == Some(tag.id);
            let label = match &tag.emoji {
                Some(emoji) => format!("{emoji} {}", tag.text),
                None => tag.text.clone(),
            };
            FilterChip { label, active, intent: Intent::SetTagFilter((!active).then_some(tag.id)) }
        }));
        words
    }

    /// The list as it should be drawn. `draft` gives the unsent text of a chat.
    pub fn view(&self, state: &AppState, clock: &ClockInfo, draft: impl Fn(ChatRef) -> Option<String>) -> ChatListView {
        let open = state.open.as_ref().map(|open| open.chat);
        let selected = self.selected(state);
        let tag_label = |id: &TagId| {
            state.tags.iter().find(|t| t.id == *id).map(|t| t.emoji.clone().unwrap_or_else(|| t.text.clone()))
        };
        let rows: Vec<ChatRow> = self
            .visible(state)
            .into_iter()
            .enumerate()
            .map(|(index, chat)| {
                let draft = draft(chat.chat).filter(|_| open != Some(chat.chat));
                ChatRow {
                    chat: chat.chat,
                    number: index + 1,
                    prefix: prefix(chat),
                    age: clock.age(&chat.updated_at),
                    icon: icon(chat),
                    title: title(chat),
                    image: chat.image.clone(),
                    preview: draft.clone().unwrap_or_else(|| preview(chat)),
                    event: draft.is_none() && is_event_preview(chat),
                    draft: draft.is_some(),
                    mark: mark(chat),
                    time: list_time(&chat.updated_at, clock),
                    unread: chat.stats.unread,
                    attention: chat.is_unread(),
                    mention: chat.stats.unread_mentions > 0,
                    reports: match chat.kind {
                        ChatKind::Group { my_role, member: true, .. } if my_role.can_moderate() => chat.stats.reports,
                        _ => 0,
                    },
                    muted: chat.notifications == NotificationMode::Muted,
                    favorite: chat.favorite,
                    selected: selected == Some(chat.chat),
                    open: open == Some(chat.chat),
                    tags: chat.tags.iter().filter_map(tag_label).collect(),
                }
            })
            .collect();
        let mut chips = vec![
            FilterChip { label: "Unread".to_owned(), active: self.unread_only, intent: Intent::ToggleUnreadFilter },
            FilterChip {
                label: "Favourites".to_owned(),
                active: self.favorites_only,
                intent: Intent::ToggleFavoritesFilter,
            },
        ];
        chips.extend(Self::kinds(state).into_iter().map(|kind| {
            let active = self.kind == Some(kind);
            FilterChip { label: kind.label().to_owned(), active, intent: Intent::SetChatFilter((!active).then_some(kind)) }
        }));
        chips.extend(state.tags.iter().map(|tag| {
            let active = self.tag == Some(tag.id);
            FilterChip {
                label: match &tag.emoji {
                    Some(emoji) => format!("{emoji} {}", tag.text),
                    None => tag.text.clone(),
                },
                active,
                intent: Intent::SetTagFilter((!active).then_some(tag.id)),
            }
        }));
        let filters = self.filter_words(state);
        let narrowed = self.has_filters() || self.search.as_ref().is_some_and(|s| !s.is_empty());
        ChatListView {
            selected: rows.iter().position(|row| row.selected),
            rows,
            search: self.search.as_ref().map(|input| (input.text().to_owned(), input.cursor())),
            chips,
            filters,
            empty: if narrowed { "No chats match the filter." } else { "No chats yet. Start with a new chat." }.to_owned(),
        }
    }
}
