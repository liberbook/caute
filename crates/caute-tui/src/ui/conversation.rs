//! The conversation pane: header, search bar and the messages.

use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::Frame;
use caute_domain::{Format, FormattedText, MessageId};
use caute_presentation::chat_list::ChatIcon;
use caute_presentation::conversation::{
    ConversationView, DeliveryMark, FileLine, FileStage, Media, MessageRow, Row,
};
use caute_presentation::text::graphemes;
use caute_presentation::{Focus, Intent, MessageAction};

use super::{centered, put, put_right, put_str, Hit, ViewState};
use crate::theme;
use crate::wrap::{field_window, segs_width, truncate, width, wrap_segs, wrap_text, Seg};

/// A line of the conversation and the message it belongs to.
type Lines = Vec<(Vec<Seg>, Option<MessageId>)>;

/// Cells left of every line for the selection marks.
const GUTTER: usize = 3;

fn icon(icon: ChatIcon) -> &'static str {
    match icon {
        ChatIcon::Contact | ChatIcon::ContactPending => "@",
        ChatIcon::Group | ChatIcon::GroupInactive | ChatIcon::GroupInvited => "#",
        ChatIcon::Notes => "≡",
        ChatIcon::Request => "+",
        ChatIcon::Connection => "~",
    }
}

/// The style of a piece of formatted text. A hidden piece shows only when
/// the message is selected.
fn styled(text: &FormattedText, base: Style, reveal: bool) -> Vec<Seg> {
    text.0
        .iter()
        .map(|span| {
            let style = match &span.format {
                Format::Plain => base,
                Format::Bold => base.add_modifier(Modifier::BOLD),
                Format::Italic => base.add_modifier(Modifier::ITALIC),
                Format::StrikeThrough => base.add_modifier(Modifier::CROSSED_OUT),
                Format::Snippet => base.patch(theme::warning()),
                Format::Secret if reveal => base.add_modifier(Modifier::UNDERLINED),
                Format::Secret => {
                    let hidden: String = graphemes(&span.text).map(|_| '•').collect();
                    return (hidden, theme::dim());
                }
                Format::Small => base.add_modifier(Modifier::DIM),
                Format::Colored(colour) => base.fg(theme::named(colour)),
                Format::Link { .. } | Format::SimplexLink { .. } => theme::link(),
                Format::Email | Format::Phone => base.add_modifier(Modifier::UNDERLINED),
                Format::Mention { .. } => theme::accent().add_modifier(Modifier::BOLD),
                Format::Command { .. } => base.fg(ratatui::style::Color::Magenta),
            };
            (span.text.clone(), style)
        })
        .collect()
}

fn file_segs(file: &FileLine) -> Vec<Seg> {
    let kind = match &file.media {
        Media::File => "▣ ".to_owned(),
        Media::Image => "▨ image ".to_owned(),
        Media::Video { length } => format!("▶ video {length} "),
        Media::Voice { length } => format!("♫ voice {length} "),
    };
    let mut segs = vec![
        (kind, theme::accent()),
        (file.name.clone(), theme::bold()),
        (format!(" ({})", file.size), theme::dim()),
    ];
    let state = match &file.stage {
        FileStage::Offered if file.incoming => ("not received yet".to_owned(), theme::dim()),
        FileStage::Offered => ("offered".to_owned(), theme::dim()),
        FileStage::Waiting => ("waiting…".to_owned(), theme::warning()),
        FileStage::Running { percent } => {
            let filled = usize::from(*percent) / 10;
            (format!("{}{} {percent}%", "█".repeat(filled), "░".repeat(10 - filled)), theme::accent())
        }
        FileStage::Complete if file.incoming => ("received".to_owned(), theme::good()),
        FileStage::Complete => ("sent".to_owned(), theme::good()),
        FileStage::Cancelled => ("cancelled".to_owned(), theme::dim()),
        FileStage::Failed(reason) => (format!("failed: {reason}"), theme::danger()),
    };
    segs.push((" · ".to_owned(), theme::dim()));
    segs.push(state);
    // The keys for what the rules allow now.
    let keys: Vec<&str> = file
        .actions
        .iter()
        .filter_map(|action| match action {
            MessageAction::ReceiveFile => Some("o receive"),
            MessageAction::OpenFile => Some("o open"),
            MessageAction::SaveFile => Some("s save"),
            MessageAction::CancelFile => Some("x cancel"),
            _ => None,
        })
        .collect();
    if !keys.is_empty() {
        segs.push((format!("  [{}]", keys.join(" · ")), theme::dim()));
    }
    segs
}

fn meta_segs(row: &MessageRow) -> Vec<Seg> {
    let mut segs = vec![(row.time.clone(), theme::dim())];
    if row.edited {
        segs.push((" edited".to_owned(), theme::dim()));
    }
    if let Some(timed) = &row.timed {
        segs.push((format!(" ◷{timed}"), theme::warning()));
    }
    let glyph = row.delivery.glyph();
    match &row.delivery {
        DeliveryMark::None => {}
        DeliveryMark::Pending | DeliveryMark::Sent => segs.push((format!(" {glyph}"), theme::dim())),
        DeliveryMark::Delivered => segs.push((format!(" {glyph}"), theme::good())),
        // The message menu offers "Send again" (MessageAction::Retry).
        DeliveryMark::Failed(reason) => segs.push((format!(" {glyph} {reason}"), theme::danger())),
    }
    if row.unread {
        segs.push((" •".to_owned(), theme::accent()));
    }
    segs
}

/// The lines of one message, as wide as its content needs, at most `max`.
fn message_block(row: &MessageRow, max: usize) -> Vec<Vec<Seg>> {
    let mut lines: Vec<Vec<Seg>> = Vec::new();
    if let Some(sender) = &row.sender {
        let style = Style::default().fg(theme::name_colour(sender)).add_modifier(Modifier::BOLD);
        // A name too long for the line keeps both ends, as on the grid.
        lines.push(vec![(caute_presentation::grid::middle_cut(sender, max), style)]);
    }
    if row.forwarded {
        lines.push(vec![("↪ forwarded".to_owned(), theme::dim().add_modifier(Modifier::ITALIC))]);
    }
    if let Some(quote) = &row.quote {
        let text = truncate(&format!("{}: {}", quote.author, quote.text), max.saturating_sub(2));
        lines.push(vec![("┃ ".to_owned(), theme::accent()), (text, theme::dim())]);
    }
    let base = if row.deleted.is_some() { theme::dim().add_modifier(Modifier::ITALIC) } else { theme::plain() };
    if let Some(reason) = &row.report {
        lines.push(vec![(truncate(&format!("⚑ report: {reason}"), max), theme::danger().add_modifier(Modifier::BOLD))]);
    }
    if let Some(deleted) = &row.deleted {
        lines.push(vec![(format!("⌫ {deleted}"), theme::danger().add_modifier(Modifier::ITALIC))]);
    }
    if let Some((title, uri)) = &row.link {
        lines.push(vec![("⌁ ".to_owned(), theme::accent()), (truncate(title, max.saturating_sub(2)), theme::bold())]);
        if !row.text.to_plain().contains(uri.as_str()) {
            lines.push(vec![(truncate(uri, max), theme::link())]);
        }
    }
    let text = styled(&row.text, base, row.selected || row.revealed);
    if !text.is_empty() {
        lines.extend(wrap_segs(&text, max));
    }
    if let Some(file) = &row.file {
        lines.extend(wrap_segs(&file_segs(file), max));
    }
    if !row.reactions.is_empty() {
        let mut segs = Vec::new();
        for reaction in &row.reactions {
            let style = if reaction.mine { theme::accent().add_modifier(Modifier::BOLD) } else { theme::plain() };
            segs.push((format!("{} {}", reaction.emoji, reaction.count), style));
            segs.push(("  ".to_owned(), theme::plain()));
        }
        lines.extend(wrap_segs(&segs, max));
    }
    // The time and marks follow the last line when they fit, else take their own.
    let meta = meta_segs(row);
    let meta_width: usize = meta.iter().map(|(text, _)| width(text)).sum();
    match lines.last_mut() {
        Some(last) if segs_width(last) + 2 + meta_width <= max && row.reactions.is_empty() => {
            last.push(("  ".to_owned(), theme::plain()));
            last.extend(meta);
        }
        _ => lines.push(meta),
    }
    lines
}

/// The lines of the whole conversation, and which of them is the "unread" line.
fn build(conversation: &ConversationView, total_width: usize) -> (Lines, Option<usize>) {
    let mut unread_line = None;
    let content = total_width.saturating_sub(GUTTER + 1).max(8);
    let bubble = (content * 5 / 6).clamp(8, 96).min(content);
    let mut lines: Lines = Vec::new();
    let pad = |count: usize| (" ".repeat(count), theme::plain());
    if conversation.loading {
        lines.push((vec![pad(GUTTER), ("loading older messages…".to_owned(), theme::dim())], None));
    } else if conversation.reached_start && !conversation.rows.is_empty() {
        let text = "· beginning of the conversation ·";
        lines.push((vec![pad(GUTTER + content.saturating_sub(width(text)) / 2), (text.to_owned(), theme::dim())], None));
    }
    let mut previous_side: Option<bool> = None;
    let mut previous_tall = false;
    for row in &conversation.rows {
        match row {
            Row::Day(day) => {
                let label = format!("──── {} ────", day.label);
                lines.push((Vec::new(), None));
                lines.push((vec![pad(GUTTER + content.saturating_sub(width(&label)) / 2), (label, theme::dim())], None));
                previous_side = None;
            }
            Row::Unread(rule) => {
                let label = format!("──── ↓ {} ────", rule.label);
                lines.push((Vec::new(), None));
                unread_line = Some(lines.len());
                lines.push((vec![pad(GUTTER + content.saturating_sub(width(&label)) / 2), (label, theme::title())], None));
                previous_side = None;
            }
            Row::Message(message) if message.event => {
                // The text is the whole line and names its member ("bob left").
                let text = message.text.to_plain();
                let mark = if message.selected { ("▌  ".to_owned(), theme::accent()) } else { pad(GUTTER) };
                for line in wrap_text(&text, content, theme::dim()) {
                    let indent = content.saturating_sub(segs_width(&line)) / 2;
                    let mut segs = vec![mark.clone(), pad(indent)];
                    segs.extend(line);
                    lines.push((segs, Some(message.id)));
                }
                previous_side = None;
            }
            Row::Message(message) => {
                // A gap where a run starts (another speaker, or a pause), and
                // around anything taller than a line.
                let block = message_block(message, bubble);
                let tall = block.len() > 1;
                if previous_side != Some(message.mine) || message.run.starts() || tall || previous_tall {
                    lines.push((Vec::new(), None));
                }
                previous_side = Some(message.mine);
                previous_tall = tall;
                let block_width = block.iter().map(|line| segs_width(line)).max().unwrap_or(0);
                let indent = if message.mine { content.saturating_sub(block_width) } else { 0 };
                let gutter = match (message.selected, message.marked, message.found, message.mentions_me) {
                    (true, true, ..) => ("▌● ".to_owned(), theme::accent()),
                    (true, ..) => ("▌  ".to_owned(), theme::accent()),
                    (_, true, ..) => (" ● ".to_owned(), theme::warning()),
                    (_, _, true, _) => (" » ".to_owned(), theme::warning()),
                    (_, _, _, true) => (" ◆ ".to_owned(), theme::accent()),
                    _ => pad(GUTTER),
                };
                for line in block {
                    let mut segs = vec![gutter.clone(), pad(indent)];
                    segs.extend(line);
                    lines.push((segs, Some(message.id)));
                }
            }
        }
    }
    (lines, unread_line)
}

fn header(buf: &mut Buffer, area: Rect, conversation: &ConversationView, view: &mut ViewState, narrow: bool) {
    let mut x = area.x;
    if narrow {
        put_str(buf, x, area.y, 4, " ←  ", theme::accent());
        view.hits.push((Rect { x, y: area.y, width: 4, height: 1 }, Hit::Button(Intent::Focus(Focus::ChatList))));
        x += 4;
    } else {
        x += 1;
    }
    let room = (area.right() - x) as usize;
    let mut segs = vec![
        (format!("{} ", icon(conversation.icon)), theme::accent()),
        (truncate(&conversation.title, room.saturating_sub(2)), theme::title()),
    ];
    if !conversation.subtitle.is_empty() {
        segs.push((format!("  {}", conversation.subtitle), theme::dim()));
    }
    put(buf, x, area.y, room as u16, segs);
    if conversation.marked > 0 {
        put_right(buf, area, area.y, &format!(" {} marked ", conversation.marked), theme::warning());
    }
}

pub fn draw(
    frame: &mut Frame,
    area: Rect,
    conversation: &ConversationView,
    view: &mut ViewState,
    focused: bool,
    narrow: bool,
) {
    let buf = frame.buffer_mut();
    header(buf, area, conversation, view, narrow);
    let mut top = area.y + 1;
    if let Some(search) = &conversation.search {
        let label = " Search: ";
        let status_width = width(&search.status) as u16 + 2;
        let room = area.width.saturating_sub(label.len() as u16 + status_width) as usize;
        let (shown, cell) = field_window(&search.text, search.cursor, room, false);
        put(buf, area.x, top, area.width, vec![(label.to_owned(), theme::accent()), (shown, theme::plain())]);
        put_right(buf, area, top, &format!("{} ", search.status), theme::dim());
        if search.editing && focused {
            view.cursor = Some(Position::new(area.x + label.len() as u16 + cell as u16, top));
        }
        top += 1;
    }
    let body = Rect { y: top, height: area.bottom().saturating_sub(top), ..area };
    if body.height == 0 {
        return;
    }
    // What the chat waits for from the user, as a button above the composer.
    let mut body = body;
    if let Some((words, intent)) = &conversation.prompt {
        if body.height > 2 {
            let label = format!(" Enter: {words} ");
            let y = body.bottom() - 1;
            let w = (width(&label) as u16).min(body.width);
            let x = body.x + (body.width - w) / 2;
            put_str(buf, x, y, w, &label, theme::title().add_modifier(Modifier::REVERSED));
            view.hits.push((Rect { x, y, width: w, height: 1 }, Hit::Button(intent.clone())));
            body.height -= 1;
        }
    }
    if conversation.rows.is_empty() {
        centered(buf, body, body.y + body.height / 2, &conversation.empty, theme::dim());
        return;
    }

    // The last column is the scroll bar's.
    let (lines, unread_line) = build(conversation, (body.width as usize).saturating_sub(1));
    let height = body.height as usize;
    let total = lines.len();
    let max = total.saturating_sub(height);
    let scroll = &mut view.conversation;
    let selected = conversation.rows.iter().find_map(|row| match row {
        Row::Message(message) if message.selected => Some(message.id),
        _ => None,
    });
    let tail = conversation.rows.iter().rev().find_map(|row| match row {
        Row::Message(message) => Some(message.id),
        Row::Day(_) | Row::Unread(_) => None,
    });
    if scroll.chat != Some(conversation.chat) {
        *scroll = super::ConversationScroll { chat: Some(conversation.chat), ..Default::default() };
        scroll.anchored = conversation.rows.is_empty() && !conversation.loading;
    } else if (scroll.from_bottom > 0 || scroll.awaiting_newer) && tail != scroll.tail && total > scroll.total {
        // Messages arrived below while the user reads further up, or the
        // next page was loaded under the last line: stay on the same lines.
        scroll.from_bottom += total - scroll.total;
        scroll.awaiting_newer = false;
    }
    // A chat opened with unread messages starts at the first of them, when
    // they do not all fit in the view anyway.
    if !scroll.anchored && !conversation.loading {
        scroll.anchored = true;
        if let Some(line) = unread_line {
            scroll.from_bottom = total.saturating_sub(line.saturating_sub(1) + height);
        }
    }
    if selected != scroll.selected || selected.is_some() && total != scroll.total {
        match selected {
            None if selected != scroll.selected => scroll.from_bottom = 0,
            None => {}
            Some(id) => {
                // Bring the selected message into view, with a line of context.
                let first = lines.iter().position(|(_, of)| *of == Some(id)).unwrap_or(0);
                let last = lines.iter().rposition(|(_, of)| *of == Some(id)).unwrap_or(first);
                let view_top = total.saturating_sub(height + scroll.from_bottom);
                let view_bottom = view_top + height;
                if first <= 4 {
                    // Near the start, show the start: its date and what is above.
                    scroll.from_bottom = max;
                } else if first < view_top + 1 {
                    scroll.from_bottom = total.saturating_sub(first.saturating_sub(1) + height);
                } else if last + 1 >= view_bottom {
                    scroll.from_bottom = total.saturating_sub((last + 2).min(total));
                }
            }
        }
    }
    scroll.from_bottom = scroll.from_bottom.min(max);
    scroll.max = max;
    scroll.selected = selected;
    scroll.total = total;
    scroll.tail = tail;
    scroll.height = height;
    let from_bottom = scroll.from_bottom;

    let first = max - from_bottom;
    // Fewer lines than the pane is high: keep them at the bottom, next to the composer.
    let offset = height.saturating_sub(total);
    let mut last_visible = None;
    view.conversation.shown.clear();
    for (slot, (segs, of)) in lines.into_iter().skip(first).take(height).enumerate() {
        let y = body.y + (offset + slot) as u16;
        put(buf, body.x, y, body.width.saturating_sub(1), segs);
        if let Some(id) = of {
            view.hits.push((Rect { x: body.x, y, width: body.width, height: 1 }, Hit::Message(id)));
            last_visible = Some(id);
            if view.conversation.shown.last() != Some(&id) {
                view.conversation.shown.push(id);
            }
        }
    }
    view.conversation.last_visible = last_visible;
    // Where the view is in what is loaded: a thumb on a rail, only when there is something to scroll.
    if max > 0 && body.width > 1 {
        let (thumb_start, thumb_len) = thumb(first, height, total);
        let x = body.right() - 1;
        for slot in 0..height {
            let on = slot >= thumb_start && slot < thumb_start + thumb_len;
            put_str(buf, x, body.y + slot as u16, 1, if on { "┃" } else { "│" }, if on { theme::accent() } else { theme::dim() });
        }
    }
    if first == 0 && !conversation.reached_start && !conversation.loading && max > 0 {
        view.want_older = true;
    }
    // The bottom of what is loaded is not the end of the conversation.
    if view.detached && from_bottom == 0 && view.conversation.anchored && !conversation.loading {
        view.want_newer = true;
        view.conversation.awaiting_newer = true;
    }
    if (from_bottom > 0 || view.detached) && body.width > 18 {
        let label = Rect { width: body.width - 1, ..body };
        put_right(buf, label, body.bottom() - 1, " ↓ End: newest ", theme::selected_idle());
    }
}

/// Where the thumb of a scroll bar of `height` cells starts and how long it
/// is, when `height` of `total` lines are shown from line `first`.
fn thumb(first: usize, height: usize, total: usize) -> (usize, usize) {
    if total <= height || height == 0 {
        return (0, height);
    }
    let len = (height * height / total).clamp(1, height);
    let travel = height - len;
    let start = (first * travel + (total - height) / 2) / (total - height);
    (start.min(travel), len)
}

#[cfg(test)]
mod tests {
    use super::thumb;

    #[test]
    fn the_scroll_thumb_reaches_both_ends_and_never_leaves_the_rail() {
        assert_eq!(thumb(0, 10, 10), (0, 10), "nothing to scroll");
        assert_eq!(thumb(0, 10, 100), (0, 1));
        assert_eq!(thumb(90, 10, 100), (9, 1));
        assert_eq!(thumb(45, 10, 100), (5, 1));
        assert_eq!(thumb(10, 20, 40), (5, 10));
        for total in 1..60usize {
            for height in 1..20usize {
                for first in 0..=total.saturating_sub(height) {
                    let (start, len) = thumb(first, height, total);
                    assert!(len >= 1 && start + len <= height, "{first} {height} {total}");
                }
            }
        }
    }
}
