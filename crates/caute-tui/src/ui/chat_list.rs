//! The chat list pane.

use ratatui::layout::{Position, Rect};
use ratatui::Frame;
use caute_presentation::chat_list::{ChatIcon, ChatRow, RowMark};
use caute_presentation::{Intent, Presenter};

use super::{centered, put, put_right, put_str, Hit, ViewState};
use crate::theme;
use crate::wrap::{field_window, truncate, width, Seg};

/// Lines of one chat row.
const ROW: usize = 2;

fn icon(icon: ChatIcon) -> &'static str {
    match icon {
        ChatIcon::Contact => "@",
        ChatIcon::ContactPending => "…",
        ChatIcon::Group => "#",
        ChatIcon::GroupInactive => "×",
        ChatIcon::GroupInvited => "+",
        ChatIcon::Notes => "≡",
        ChatIcon::Request => "+",
        ChatIcon::Connection => "~",
    }
}

pub fn draw(frame: &mut Frame, area: Rect, ui: &Presenter, view: &mut ViewState, focused: bool) {
    view.mark(area, Hit::ListPane);
    let list = ui.chat_list();
    let buf = frame.buffer_mut();
    let inner = area.width.saturating_sub(1);

    // The title, or the search field in its place.
    match &list.search {
        Some((text, cursor)) => {
            let room = inner.saturating_sub(3) as usize;
            let (shown, cell) = field_window(text, *cursor, room, false);
            put(buf, area.x, area.y, inner, vec![(" / ".to_owned(), theme::accent()), (shown, theme::plain())]);
            if focused {
                view.cursor = Some(Position::new(area.x + 3 + cell as u16, area.y));
            }
        }
        None => {
            put_str(buf, area.x, area.y, inner, " Chats", theme::title());
            put_right(buf, Rect { width: inner, ..area }, area.y, &format!("{} ", list.rows.len()), theme::dim());
        }
    }

    // The filters, as words to click; the ones in use are in reverse video
    // and come first when the row is too narrow for all of them.
    let short = |label: &str| if label == "Favourites" { "★ Fav".to_owned() } else { label.to_owned() };
    let mut chips: Vec<(String, bool, &Intent)> = list.chips.iter().map(|chip| (short(&chip.label), chip.active, &chip.intent)).collect();
    let needed: usize = chips.iter().map(|(label, ..)| width(label) + 1).sum();
    if needed > inner as usize {
        chips.sort_by_key(|(_, active, _)| !active);
    }
    let mut x = area.x + 1;
    for (index, (label, active, intent)) in chips.iter().enumerate() {
        let w = width(label) as u16;
        // Keep a cell for the mark that says there are more.
        let more = index + 1 < chips.len();
        if x + w + u16::from(more) * 2 > area.x + inner {
            put_str(buf, x, area.y + 1, 1, "…", theme::dim());
            break;
        }
        let style = if *active { theme::selected() } else { theme::dim() };
        put_str(buf, x, area.y + 1, w, label, style);
        view.hits.push((Rect { x, y: area.y + 1, width: w, height: 1 }, Hit::Button((*intent).clone())));
        x += w + 1;
    }

    let rows_area = Rect { y: area.y + 2, height: area.height.saturating_sub(2), ..area };
    if list.rows.is_empty() {
        centered(buf, rows_area, rows_area.y + 1, &list.empty, theme::dim());
        return;
    }
    let visible = (rows_area.height as usize / ROW).max(1);
    // Follow the cursor when it moved; otherwise leave the wheel's scrolling alone.
    if list.selected != view.list_selected {
        if let Some(selected) = list.selected {
            if selected < view.list_top {
                view.list_top = selected;
            } else if selected >= view.list_top + visible {
                view.list_top = selected + 1 - visible;
            }
        }
        view.list_selected = list.selected;
    }
    view.list_top = view.list_top.min(list.rows.len().saturating_sub(visible));

    for (slot, row) in list.rows.iter().skip(view.list_top).take(visible).enumerate() {
        let y = rows_area.y + (slot * ROW) as u16;
        let rect = Rect { x: area.x, y, width: inner, height: (ROW as u16).min(rows_area.bottom() - y) };
        draw_row(buf, rect, row, focused);
        view.hits.push((rect, Hit::Chat(row.chat)));
    }
    if view.list_top + visible < list.rows.len() && rows_area.height > 0 {
        put_right(buf, Rect { width: inner, ..area }, rows_area.bottom() - 1, " ↓ more ", theme::dim());
    }
}

fn draw_row(buf: &mut ratatui::buffer::Buffer, rect: Rect, row: &ChatRow, focused: bool) {
    let w = rect.width as usize;
    // What waits for an answer stands out; what is not usable yet steps back.
    let title_style = match row.mark {
        RowMark::NeedsAnswer => theme::title(),
        RowMark::Pending => theme::dim().add_modifier(ratatui::style::Modifier::ITALIC),
        RowMark::Normal if row.attention => theme::bold(),
        RowMark::Normal => theme::plain(),
    };
    let marker = if row.open { ("▌".to_owned(), theme::accent()) } else { (" ".to_owned(), theme::plain()) };

    // First line: icon, name, marks, time.
    let mut right: Vec<Seg> = Vec::new();
    if !row.tags.is_empty() {
        right.push((format!("{} ", row.tags.join(" ")), theme::dim()));
    }
    if row.favorite {
        right.push(("★ ".to_owned(), theme::warning()));
    }
    if row.muted {
        right.push(("⊘ ".to_owned(), theme::dim()));
    }
    right.push((row.time.clone(), theme::dim()));
    let right_width: usize = right.iter().map(|(text, _)| width(text)).sum();
    let name_room = w.saturating_sub(4 + right_width);
    put(
        buf,
        rect.x,
        rect.y,
        rect.width,
        vec![marker, (format!("{} ", icon(row.icon)), theme::accent()), (truncate(&row.title, name_room), title_style)],
    );
    put(buf, rect.x + (w.saturating_sub(right_width)) as u16, rect.y, right_width as u16, right);

    // Second line: preview and badge.
    if rect.height > 1 {
        let badge = match (row.unread, row.attention) {
            (0, false) => None,
            (0, true) => Some(" • ".to_owned()),
            (count, _) if row.mention => Some(format!(" @{count} ")),
            (count, _) => Some(format!(" {count} ")),
        };
        // Reports that wait for the user as a moderator: a flag with the number.
        let badge = match (row.reports, badge) {
            (0, badge) => badge,
            (reports, None) => Some(format!(" ⚑{reports} ")),
            (reports, Some(badge)) => Some(format!(" ⚑{reports}{badge}")),
        };
        let badge_width = badge.as_ref().map_or(0, |b| width(b) + 1);
        let room = w.saturating_sub(3 + badge_width);
        let preview = if row.draft {
            vec![("Draft: ".to_owned(), theme::danger()), (truncate(&row.preview, room.saturating_sub(7)), theme::dim())]
        } else if row.event {
            // Not a message but a line about the chat itself: set apart, so
            // that "Audio/video calls: enabled" is not read as something the contact said.
            let text = truncate(&format!("({}", row.preview), room.saturating_sub(1));
            vec![(format!("{text})"), theme::dim().add_modifier(ratatui::style::Modifier::ITALIC))]
        } else {
            vec![(truncate(&row.preview, room), theme::dim())]
        };
        put(buf, rect.x + 3, rect.y + 1, room as u16, preview);
        if let Some(badge) = badge {
            let bw = (width(&badge) as u16).min(rect.width);
            put_str(buf, rect.right() - bw, rect.y + 1, bw, &badge, theme::badge(row.muted));
        }
    }
    if row.selected {
        buf.set_style(rect, if focused { theme::selected() } else { theme::selected_idle() });
    }
}
