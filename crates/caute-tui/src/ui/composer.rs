//! The composer under the conversation.

use ratatui::layout::{Position, Rect};
use ratatui::Frame;
use caute_presentation::composer::ComposerView;

use super::{put, put_right, put_str, Hit, ViewState};
use crate::theme;
use crate::wrap::{byte_at_cell, cursor_cell, truncate, width, wrap_ranges, Seg};

/// Most lines of text shown at once; longer messages scroll.
const MAX_TEXT_LINES: usize = 6;
/// Cells taken by the prompt before the text.
const PROMPT: u16 = 3;

fn text_width(area_width: u16) -> usize {
    area_width.saturating_sub(PROMPT + 1) as usize
}

fn extra_lines(composer: &ComposerView) -> u16 {
    u16::from(composer.banner.is_some()) + u16::from(composer.attachment.is_some()) + u16::from(composer.mention.is_some())
}

/// Rows the composer needs at this width.
pub fn height(composer: &ComposerView, area_width: u16) -> u16 {
    if composer.disabled.is_some() {
        return 2;
    }
    let lines = wrap_ranges(&composer.text, text_width(area_width)).len().clamp(1, MAX_TEXT_LINES);
    1 + extra_lines(composer) + lines as u16
}

/// Where the cursor goes one line up or down in a text wrapped as it was
/// drawn; `None` past its first or last line.
pub fn line_beside(composer: &ComposerView, view: &ViewState, up: bool) -> Option<usize> {
    let ranges = wrap_ranges(&composer.text, view.composer_room);
    let (line, cell) = cursor_cell(&composer.text, &ranges, composer.cursor);
    let line = if up { line.checked_sub(1)? } else { line + 1 };
    byte_at_cell(&composer.text, &ranges, line, cell)
}

pub fn draw(frame: &mut Frame, area: Rect, composer: &ComposerView, view: &mut ViewState, focused: bool) {
    if area.height == 0 {
        return;
    }
    view.mark(area, Hit::Composer);
    let buf = frame.buffer_mut();
    // A rule between the messages and the text, carrying what Enter does.
    put_str(buf, area.x, area.y, area.width, &"─".repeat(area.width as usize), theme::dim());
    if let Some(reason) = &composer.disabled {
        put_str(buf, area.x + 1, area.y + 1, area.width - 1, &truncate(reason, (area.width as usize).saturating_sub(2)), theme::dim());
        return;
    }
    let style = if focused { theme::accent() } else { theme::dim() };
    put_str(buf, area.x + 1, area.y, 12, &format!(" {} ", composer.action), style);
    if let Some(timer) = &composer.timer {
        put_right(buf, Rect { width: area.width - 1, ..area }, area.y, &format!(" ◷ disappears after {timer} "), theme::warning());
    }

    let mut y = area.y + 1;
    let inner = area.width.saturating_sub(2);
    if let Some(banner) = &composer.banner {
        let mut segs: Vec<Seg> = vec![("┃ ".to_owned(), theme::accent()), (banner.title.clone(), theme::bold())];
        if !banner.text.is_empty() {
            let room = (inner as usize).saturating_sub(width(&banner.title) + 6);
            segs.push((format!(": {}", truncate(&banner.text, room)), theme::dim()));
        }
        put(buf, area.x + 1, y, inner, segs);
        put_right(buf, Rect { width: area.width - 1, ..area }, y, " Esc cancels", theme::dim());
        y += 1;
    }
    if let Some(attachment) = &composer.attachment {
        put(
            buf,
            area.x + 1,
            y,
            inner,
            vec![("▣ ".to_owned(), theme::accent()), (truncate(attachment, (inner as usize).saturating_sub(18).max(6)), theme::bold())],
        );
        put_right(buf, Rect { width: area.width - 1, ..area }, y, " Ctrl+X removes", theme::dim());
        y += 1;
    }
    if let Some((names, selected)) = &composer.mention {
        let mut segs: Vec<Seg> = vec![("@ ".to_owned(), theme::accent())];
        for (index, name) in names.iter().enumerate() {
            let style = if index == *selected { theme::selected() } else { theme::plain() };
            segs.push((format!(" {name} "), style));
        }
        segs.push(("  Tab completes".to_owned(), theme::dim()));
        put(buf, area.x + 1, y, inner, segs);
        y += 1;
    }

    let room = text_width(area.width);
    view.composer_room = room;
    let ranges = wrap_ranges(&composer.text, room);
    let (cursor_line, cursor_cell) = cursor_cell(&composer.text, &ranges, composer.cursor);
    let visible = (area.bottom().saturating_sub(y) as usize).clamp(1, MAX_TEXT_LINES);
    // Keep the line with the cursor in view.
    let first = (cursor_line + 1).saturating_sub(visible).min(ranges.len().saturating_sub(visible));
    for (slot, range) in ranges.iter().skip(first).take(visible).enumerate() {
        let row = y + slot as u16;
        if row >= area.bottom() {
            break;
        }
        let prompt = if first + slot == 0 { " > " } else { "   " };
        put_str(buf, area.x, row, PROMPT, prompt, style);
        put_str(buf, area.x + PROMPT, row, room as u16, &composer.text[range.clone()], theme::plain());
    }
    if composer.text.is_empty() && !focused {
        put_str(buf, area.x + PROMPT, y, room as u16, "Message…  (Tab to write)", theme::dim());
    }
    if focused {
        let row = y + (cursor_line - first) as u16;
        view.cursor = Some(Position::new(area.x + PROMPT + (cursor_cell.min(room)) as u16, row.min(area.bottom() - 1)));
    }
}
