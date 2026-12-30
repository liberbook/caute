//! Drawing. Every function here reads a view model and writes cells; none of
//! them decides anything about chats or messages.

mod chat_list;
mod composer;
mod conversation;
mod layers;
#[cfg(test)]
mod tests;
mod unlock;

use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::style::Style;
use ratatui::Frame;
use caute_domain::{ChatRef, MessageId};
use caute_presentation::{Context, Focus, Intent, Presenter, Screen};

pub use composer::line_beside;

use crate::keys;
use crate::theme;
use crate::wrap::{to_line, truncate, width, Seg};

/// Narrower than this, one pane is shown at a time.
pub const TWO_PANES_FROM: u16 = 72;

/// The smallest terminal anything useful fits in.
pub const MIN_WIDTH: u16 = 20;
pub const MIN_HEIGHT: u16 = 7;

/// What is under a cell, for the mouse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hit {
    Chat(ChatRef),
    /// A filter above the chat list, or the "back" arrow of a narrow screen.
    Button(Intent),
    Message(MessageId),
    Composer,
    ListPane,
    ConversationPane,
    /// A line of the top layer, by its index in the menu or sheet.
    LayerLine(usize),
    /// Inside the top layer, on nothing in particular.
    Layer,
    /// Beside the top layer: a click there closes it.
    Outside,
}

/// How far the conversation is scrolled, and what it showed last time, so
/// the view stays put when messages are added above or below.
#[derive(Debug, Default)]
pub struct ConversationScroll {
    /// Lines between the bottom of the view and the end of the conversation.
    pub from_bottom: usize,
    /// The largest useful value of `from_bottom`, from the last draw.
    pub max: usize,
    selected: Option<MessageId>,
    total: usize,
    tail: Option<MessageId>,
    chat: Option<ChatRef>,
    /// The view was put on the "unread" line once, when the chat was opened.
    anchored: bool,
    /// Lines the pane showed at the last draw; a page key scrolls by them.
    pub height: usize,
    /// The lowest message in view, to start selecting from where one reads.
    pub last_visible: Option<MessageId>,
    /// The messages drawn in the last frame, for marking them read.
    pub shown: Vec<MessageId>,
    /// The page after the loaded messages was asked for from the end of
    /// what is loaded: when it arrives the view stays on the same lines.
    awaiting_newer: bool,
}

/// What the view itself remembers between frames: scroll offsets and where
/// things were drawn. Nothing here is application state.
#[derive(Debug, Default)]
pub struct ViewState {
    pub hits: Vec<(Rect, Hit)>,
    pub list_top: usize,
    list_selected: Option<usize>,
    pub conversation: ConversationScroll,
    /// First row of the top sheet in view. The page keys move it when the
    /// selection has nowhere further to go (a long text at the end of a sheet).
    pub sheet_top: usize,
    sheet_selected: Option<usize>,
    files_top: usize,
    pub help_top: usize,
    /// The wheel reached the oldest loaded line: older messages are wanted.
    pub want_older: bool,
    /// The view reached the newest loaded line of a conversation that does
    /// not end there: the messages after it are wanted.
    pub want_newer: bool,
    /// The open conversation is not loaded up to its newest message.
    detached: bool,
    /// Cells of a line of the message being written, from the last draw.
    composer_room: usize,
    /// Rows a page key should move by, for the presenter.
    pub page: usize,
    cursor: Option<Position>,
}

impl ViewState {
    /// Bring the selected message into view at the next draw, also when it
    /// was selected already.
    pub fn show_selected(&mut self) {
        self.conversation.selected = None;
    }

    /// What was drawn at a cell, topmost first.
    pub fn hit(&self, column: u16, row: u16) -> Option<&Hit> {
        let at = Position::new(column, row);
        self.hits.iter().rev().find(|(rect, _)| rect.contains(at)).map(|(_, hit)| hit)
    }

    fn mark(&mut self, rect: Rect, hit: Hit) {
        self.hits.push((rect, hit));
    }
}

/// Writes one line of styled text at a place, clipped to `max` cells.
pub(crate) fn put(buf: &mut Buffer, x: u16, y: u16, max: u16, segs: Vec<Seg>) {
    if y < buf.area.bottom() && x < buf.area.right() {
        buf.set_line(x, y, &to_line(segs), max.min(buf.area.right() - x));
    }
}

pub(crate) fn put_str(buf: &mut Buffer, x: u16, y: u16, max: u16, text: &str, style: Style) {
    put(buf, x, y, max, vec![(text.to_owned(), style)]);
}

/// Text at the right end of a row.
pub(crate) fn put_right(buf: &mut Buffer, area: Rect, y: u16, text: &str, style: Style) {
    let w = (width(text) as u16).min(area.width);
    put_str(buf, area.right() - w, y, w, text, style);
}

fn centered(buf: &mut Buffer, area: Rect, y: u16, text: &str, style: Style) {
    let text = truncate(text, area.width as usize);
    let x = area.x + (area.width.saturating_sub(width(&text) as u16)) / 2;
    put_str(buf, x, y, area.width, &text, style);
}

/// Draws the whole screen from the view models.
pub fn draw(frame: &mut Frame, ui: &Presenter, view: &mut ViewState) {
    view.hits.clear();
    view.cursor = None;
    let area = frame.area();
    if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
        let buf = frame.buffer_mut();
        centered(buf, area, area.height / 2, "Terminal too small", theme::bold());
        if area.height >= 3 {
            centered(buf, area, area.height / 2 + 1, &format!("{MIN_WIDTH}x{MIN_HEIGHT} at least"), theme::dim());
        }
        finish(frame);
        return;
    }
    match ui.screen() {
        Screen::Unlock(unlock) => unlock::draw(frame, area, &unlock, view),
        Screen::FirstProfile(form) => {
            centered(frame.buffer_mut(), area, 1, "SimpleX Chat", theme::title());
            layers::form(frame, area, &form, view);
            status_line(frame.buffer_mut(), area, ui);
        }
        Screen::Stopped => {
            let buf = frame.buffer_mut();
            centered(buf, area, (area.height / 2).saturating_sub(1), "The chat is stopped.", theme::bold());
            centered(buf, area, area.height / 2, "No messages are sent or received.", theme::dim());
            centered(buf, area, area.height / 2 + 2, "Enter: start the chat · Esc: quit", theme::plain());
        }
        Screen::Main => main_screen(frame, area, ui, view),
    }
    if let Some(cursor) = view.cursor.filter(|cursor| area.contains(*cursor)) {
        frame.set_cursor_position(cursor);
    }
    finish(frame);
}

/// What every frame gets at the end, whatever was drawn.
fn finish(frame: &mut Frame) {
    if theme::is_monochrome() {
        theme::strip_colours(frame.buffer_mut());
    }
}

fn main_screen(frame: &mut Frame, area: Rect, ui: &Presenter, view: &mut ViewState) {
    let body = Rect { height: area.height - 1, ..area };
    view.page = (body.height as usize / 3).max(3);
    let focus = ui.focus();
    if area.width < TWO_PANES_FROM {
        if focus == Focus::ChatList {
            chat_list::draw(frame, body, ui, view, true);
        } else {
            conversation_pane(frame, body, ui, view, true);
        }
    } else {
        let list_width = (area.width * 3 / 10).clamp(28, 42);
        let list = Rect { width: list_width, ..body };
        chat_list::draw(frame, list, ui, view, focus == Focus::ChatList);
        let buf = frame.buffer_mut();
        for y in body.top()..body.bottom() {
            put_str(buf, list.right(), y, 1, "│", theme::dim());
        }
        let right = Rect { x: list.right() + 1, width: body.width - list_width - 1, ..body };
        conversation_pane(frame, right, ui, view, false);
    }
    status_line(frame.buffer_mut(), area, ui);
    if !ui.modals().is_empty() {
        // Only the top layer takes the mouse; a click beside it closes it.
        view.hits.clear();
        view.cursor = None;
        view.mark(area, Hit::Outside);
        let top = ui.modals().len() - 1;
        for (index, modal) in ui.modals().iter().enumerate() {
            layers::draw(frame, body, modal, view, index == top);
        }
    }
}

fn conversation_pane(frame: &mut Frame, area: Rect, ui: &Presenter, view: &mut ViewState, narrow: bool) {
    view.mark(area, Hit::ConversationPane);
    let Some(conversation) = ui.conversation() else {
        let buf = frame.buffer_mut();
        centered(buf, area, (area.y + area.height / 2).saturating_sub(1), "No chat is open.", theme::dim());
        centered(buf, area, area.y + area.height / 2, "Enter opens the selected chat, n starts a new one.", theme::dim());
        return;
    };
    let composer = ui.composer();
    let composer_height = composer.as_ref().map_or(0, |c| composer::height(c, area.width)).min(area.height / 2);
    let messages = Rect { height: area.height - composer_height, ..area };
    let focus = ui.focus();
    view.detached = ui.state().open.as_ref().is_some_and(|open| open.detached);
    conversation::draw(frame, messages, &conversation, view, focus == Focus::Conversation, narrow);
    if let Some(composer) = composer {
        let below = Rect { y: messages.bottom(), height: composer_height, ..area };
        let typing = focus == Focus::Composer && ui.modals().is_empty();
        composer::draw(frame, below, &composer, view, typing);
    }
}

fn status_line(buf: &mut Buffer, area: Rect, ui: &Presenter) {
    let y = area.bottom() - 1;
    let status = ui.status();
    // A bar in reverse video: readable on a light and on a dark terminal.
    // Inside it only bold tells things apart, and the words say the rest.
    buf.set_style(Rect { y, height: 1, ..area }, theme::status_bar());
    let mut segs: Vec<Seg> = Vec::new();
    if !status.profile.is_empty() {
        segs.push((format!(" {} ", truncate(&status.profile, (area.width as usize / 3).max(6))), theme::bold()));
        let (connected, total) = status.network;
        let words = match (connected, total) {
            (_, 0) => "○ connecting".to_owned(),
            (0, _) => "✗ offline".to_owned(),
            (c, t) if c == t => format!("● {c}/{t} servers"),
            (c, t) => format!("◐ {c}/{t} servers"),
        };
        segs.push((format!("│ {words} "), theme::plain()));
        if status.unread > 0 {
            segs.push((format!("│ {} unread ", status.unread), theme::bold()));
        }
    }
    let used: usize = segs.iter().map(|(text, _)| width(text)).sum();
    let room = (area.width as usize).saturating_sub(used + 1);
    match status.running.or(status.notice) {
        Some(notice) => {
            // An error of the core may come on several lines; the bar has one.
            let notice = notice.split_whitespace().collect::<Vec<_>>().join(" ");
            segs.push(("│ ".to_owned(), theme::plain()));
            segs.push((truncate(&notice, room.saturating_sub(2)), theme::bold()));
            put(buf, area.x, y, area.width, segs);
        }
        None => {
            put(buf, area.x, y, area.width, segs);
            let context = ui.context();
            let hint = keys::hint(context);
            let hint = if width(hint) <= room { hint } else if context == Context::Composer { "F1 help" } else { "? help" };
            if width(hint) <= room {
                put_right(buf, Rect { width: area.width - 1, ..area }, y, hint, theme::plain());
            }
        }
    }
}

/// Tells the presenter which messages the last frame showed, so they are
/// marked read: in this client, drawn is shown.
pub fn report_shown(presenter: &mut caute_presentation::Presenter, view: &mut ViewState) {
    let shown = std::mem::take(&mut view.conversation.shown);
    if !shown.is_empty() {
        presenter.messages_shown(&shown);
    }
}
