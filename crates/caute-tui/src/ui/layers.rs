//! Layers above the main screen: menus, questions, forms, sheets, help.

use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::widgets::{Block, Clear};
use ratatui::Frame;
use caute_presentation::files::{BrowsePurpose, BrowseRowKind, FileBrowser};
use caute_presentation::modal::{Confirm, Form, Menu, Sheet, SheetLine};
use caute_presentation::Modal;

use super::{put, put_str, Hit, ViewState};
use crate::keys::HELP;
use crate::theme;
use crate::wrap::{field_window, to_line, truncate, width, wrap_text, Seg};

/// Clears a centred box, draws its frame and returns the room inside.
fn popup(frame: &mut Frame, area: Rect, width: u16, height: u16, title: &str, danger: bool) -> Rect {
    let width = width.clamp(16, area.width.saturating_sub(2).max(16)).min(area.width);
    let height = height.max(3).min(area.height);
    let rect = Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    };
    frame.render_widget(Clear, rect);
    let border = if danger { theme::danger() } else { theme::accent() };
    let title = truncate(title, width.saturating_sub(4) as usize);
    frame.render_widget(Block::bordered().border_style(border).title(format!(" {title} ")), rect);
    Rect { x: rect.x + 2, y: rect.y + 1, width: rect.width.saturating_sub(4), height: rect.height.saturating_sub(2) }
}

fn outer(inner: Rect) -> Rect {
    Rect { x: inner.x.saturating_sub(2), y: inner.y.saturating_sub(1), width: inner.width + 4, height: inner.height + 2 }
}

pub fn draw(frame: &mut Frame, area: Rect, modal: &Modal, view: &mut ViewState, top: bool) {
    match modal {
        Modal::Menu(menu) => self::menu(frame, area, menu, view, top),
        Modal::Confirm(confirm) => self::confirm(frame, area, confirm, view, top),
        Modal::Form(form) => self::form(frame, area, form, view),
        Modal::Sheet(sheet) => self::sheet(frame, area, sheet, view, top),
        Modal::Files(browser) => files(frame, area, browser, view, top),
        Modal::Help => help(frame, area, view),
    }
}

fn menu(frame: &mut Frame, area: Rect, menu: &Menu, view: &mut ViewState, top: bool) {
    let widest = menu.items.iter().map(|item| width(&item.label) + width(&item.hint) + 6).max().unwrap_or(10);
    let wanted = widest.max(width(&menu.title) + 4) as u16 + 4;
    let inner = popup(frame, area, wanted, menu.items.len() as u16 + 2, &menu.title, false);
    if top {
        view.mark(outer(inner), Hit::Layer);
    }
    let buf = frame.buffer_mut();
    let visible = inner.height as usize;
    let first = (menu.selected + 1).saturating_sub(visible);
    for (slot, (index, item)) in menu.items.iter().enumerate().skip(first).take(visible).enumerate() {
        let y = inner.y + slot as u16;
        let number = if index < 9 { format!("{} ", index + 1) } else { "  ".to_owned() };
        let style = if item.danger { theme::danger() } else { theme::plain() };
        put(buf, inner.x, y, inner.width, vec![(number, theme::dim()), (item.label.clone(), style)]);
        if !item.hint.is_empty() {
            let w = width(&item.hint) as u16;
            put_str(buf, inner.right().saturating_sub(w), y, w, &item.hint, theme::dim());
        }
        let row = Rect { x: inner.x, y, width: inner.width, height: 1 };
        if index == menu.selected {
            buf.set_style(row, theme::selected());
        }
        if top {
            view.mark(row, Hit::LayerLine(index));
        }
    }
}

fn confirm(frame: &mut Frame, area: Rect, confirm: &Confirm, view: &mut ViewState, top: bool) {
    let wanted = area.width.saturating_sub(4).min(60);
    let room = wanted.saturating_sub(4) as usize;
    let mut lines = wrap_text(&confirm.title, room, theme::bold());
    lines.push(Vec::new());
    lines.extend(wrap_text(&confirm.text, room, theme::plain()));
    let inner = popup(frame, area, wanted, lines.len() as u16 + 4, "Please confirm", confirm.danger);
    if top {
        view.mark(outer(inner), Hit::Layer);
    }
    let buf = frame.buffer_mut();
    for (slot, line) in lines.into_iter().take(inner.height.saturating_sub(2) as usize).enumerate() {
        buf.set_line(inner.x, inner.y + slot as u16, &to_line(line), inner.width);
    }
    // Two buttons; the one Enter presses is in reverse video. A dangerous
    // question starts on Cancel and says how to get to the other one.
    let action = if confirm.danger { theme::danger() } else { theme::accent() };
    let focus = |on: bool, style: Style| if on { style.add_modifier(Modifier::REVERSED | Modifier::BOLD) } else { style };
    let yes = format!(" {} ", confirm.confirm_label);
    let no = " Cancel ".to_owned();
    let y = inner.bottom().saturating_sub(1);
    let (yes_width, no_width) = (width(&yes) as u16, width(&no) as u16);
    put(
        buf,
        inner.x,
        y,
        inner.width,
        vec![
            (yes, focus(confirm.confirm_focused, action)),
            ("  ".to_owned(), theme::plain()),
            (no, focus(!confirm.confirm_focused, theme::plain())),
        ],
    );
    let hint = if confirm.confirm_focused { "Enter" } else { "Tab, then Enter" };
    let used = yes_width + no_width + 4;
    if used + width(hint) as u16 <= inner.width {
        put_str(buf, inner.right() - width(hint) as u16, y, inner.width, hint, theme::dim());
    }
    if top {
        view.mark(Rect { x: inner.x, y, width: yes_width.min(inner.width), height: 1 }, Hit::LayerLine(0));
        let x = inner.x + yes_width + 2;
        if x < inner.right() {
            view.mark(Rect { x, y, width: no_width.min(inner.right() - x), height: 1 }, Hit::LayerLine(1));
        }
    }
}

pub fn form(frame: &mut Frame, area: Rect, form: &Form, view: &mut ViewState) {
    let wanted = area.width.saturating_sub(4).min(72);
    let room = wanted.saturating_sub(4) as usize;
    let note = if form.note.is_empty() { Vec::new() } else { wrap_text(&form.note, room, theme::dim()) };
    let note_height = if note.is_empty() { 0 } else { note.len() as u16 + 1 };
    let height = note_height + form.fields.len() as u16 * 3 + 3;
    let inner = popup(frame, area, wanted, height, &form.title, false);
    view.mark(outer(inner), Hit::Layer);
    let buf = frame.buffer_mut();
    let mut y = inner.y;
    for line in note {
        if y >= inner.bottom() {
            return;
        }
        buf.set_line(inner.x, y, &to_line(line), inner.width);
        y += 1;
    }
    if note_height > 0 {
        y += 1;
    }
    for (index, field) in form.fields.iter().enumerate() {
        if y + 1 >= inner.bottom() {
            break;
        }
        let focused = index == form.focused;
        put_str(buf, inner.x, y, inner.width, &field.label, if focused { theme::accent() } else { theme::dim() });
        let (shown, cell) = field_window(field.input.text(), field.input.cursor(), room.saturating_sub(3), field.secret);
        let prompt = if focused { "> " } else { "  " };
        // A suggestion that typing will replace is shown as selected text.
        let text_style = if focused && field.input.all_selected() { theme::selected() } else { theme::plain() };
        put(buf, inner.x, y + 1, inner.width, vec![(prompt.to_owned(), theme::accent()), (shown, text_style)]);
        if focused {
            view.cursor = Some(Position::new(inner.x + 2 + cell as u16, y + 1));
        }
        y += 3;
    }
    put(
        buf,
        inner.x,
        inner.bottom() - 1,
        inner.width,
        vec![
            (format!("[Enter] {}", form.submit_label), theme::accent().add_modifier(Modifier::BOLD)),
            ("    [Esc] Cancel".to_owned(), theme::dim()),
        ],
    );
}

/// The rows a sheet line takes, wrapped to `room` cells.
fn sheet_rows(line: &SheetLine, room: usize, selected: bool) -> Vec<Vec<Seg>> {
    match line {
        SheetLine::Header(text) => {
            vec![Vec::new(), vec![(text.to_uppercase(), theme::title())]]
        }
        SheetLine::Fact { label, value } => {
            let label = format!("{label}: ");
            let indent = width(&label).min(room / 2);
            let mut rows = Vec::new();
            for (index, mut row) in wrap_text(value, room.saturating_sub(indent).max(8), theme::plain()).into_iter().enumerate() {
                let lead = if index == 0 { (truncate(&label, indent), theme::dim()) } else { (" ".repeat(indent), theme::dim()) };
                row.insert(0, lead);
                rows.push(row);
            }
            rows
        }
        SheetLine::Text(text) => wrap_text(text, room, theme::dim()),
        SheetLine::Person { name, hint, intent, .. } => {
            // No pictures in a terminal: the name and the hint.
            let pointer = if selected && intent.is_some() { "› " } else { "  " };
            let mut row = vec![(pointer.to_owned(), theme::accent()), (truncate(name, room.saturating_sub(2)), theme::plain())];
            let used = 2 + width(name);
            if !hint.is_empty() && used + width(hint) + 2 <= room {
                row.push((" ".repeat(room - used - width(hint)), theme::plain()));
                row.push((hint.clone(), theme::dim()));
            }
            vec![row]
        }
        SheetLine::Action { label, hint, danger, .. } => {
            let style = if *danger { theme::danger() } else { theme::plain() };
            let pointer = if selected { "› " } else { "  " };
            let mut row = vec![(pointer.to_owned(), theme::accent()), (truncate(label, room.saturating_sub(2)), style)];
            let used = 2 + width(label);
            if !hint.is_empty() && used + width(hint) + 2 <= room {
                row.push((" ".repeat(room - used - width(hint)), theme::plain()));
                row.push((hint.clone(), theme::dim()));
            }
            vec![row]
        }
        SheetLine::Toggle { label, on, .. } => {
            let pointer = if selected { "› " } else { "  " };
            let (mark, style) = if *on { ("[x] ", theme::good()) } else { ("[ ] ", theme::dim()) };
            vec![vec![
                (pointer.to_owned(), theme::accent()),
                (mark.to_owned(), style),
                (truncate(label, room.saturating_sub(6)), theme::plain()),
            ]]
        }
    }
}

fn sheet(frame: &mut Frame, area: Rect, sheet: &Sheet, view: &mut ViewState, top: bool) {
    let wanted = area.width.saturating_sub(2).min(76);
    let room = wanted.saturating_sub(4) as usize;
    let mut rows: Vec<(Vec<Seg>, usize)> = Vec::new();
    for (index, line) in sheet.lines.iter().enumerate() {
        let selected = index == sheet.selected && line.is_selectable();
        for row in sheet_rows(line, room, selected) {
            // A header at the very top needs no gap above it.
            if rows.is_empty() && row.is_empty() {
                continue;
            }
            rows.push((row, index));
        }
    }
    let filter_height = u16::from(sheet.filter.is_some()) * 2;
    let height = (rows.len() as u16 + filter_height + 2).min(area.height.saturating_sub(2).max(5));
    let inner = popup(frame, area, wanted, height, &sheet.title, false);
    if top {
        view.mark(outer(inner), Hit::Layer);
    }
    let buf = frame.buffer_mut();
    let mut y = inner.y;
    if let Some(filter) = &sheet.filter {
        let label = format!("{}: ", sheet.input_label());
        let (shown, cell) = field_window(filter.text(), filter.cursor(), room.saturating_sub(label.len() + 1), false);
        put(buf, inner.x, y, inner.width, vec![(label.clone(), theme::accent()), (shown, theme::plain())]);
        if top {
            view.cursor = Some(Position::new(inner.x + (label.len() + cell) as u16, y));
        }
        y += 2;
    }
    let visible = inner.bottom().saturating_sub(y) as usize;
    // Keep the selected line in view; show the top while it still fits.
    let first_selected = rows.iter().position(|(_, index)| *index == sheet.selected).unwrap_or(0);
    let last_selected = rows.iter().rposition(|(_, index)| *index == sheet.selected).unwrap_or(0);
    let mut first = if top { view.sheet_top } else { 0 };
    // Follow the selection when it moved; otherwise leave the page keys' scrolling alone.
    let moved = !top || view.sheet_selected != Some(sheet.selected);
    if moved {
        if last_selected < visible {
            first = 0;
        } else if first_selected < first {
            first = first_selected.saturating_sub(1);
        } else if last_selected >= first + visible {
            first = last_selected + 1 - visible;
        }
    }
    if top {
        view.sheet_selected = Some(sheet.selected);
    }
    first = first.min(rows.len().saturating_sub(visible));
    if top {
        view.sheet_top = first;
    }
    for (slot, (row, index)) in rows.into_iter().skip(first).take(visible).enumerate() {
        let rect = Rect { x: inner.x, y: y + slot as u16, width: inner.width, height: 1 };
        let line = &sheet.lines[index];
        put(buf, rect.x, rect.y, rect.width, row);
        if line.is_selectable() {
            if index == sheet.selected {
                buf.set_style(rect, Style::default().add_modifier(Modifier::BOLD | Modifier::REVERSED));
            }
            if top {
                view.mark(rect, Hit::LayerLine(index));
            }
        }
    }
}

/// The file browser: the folder, what is typed to narrow it, its entries.
fn files(frame: &mut Frame, area: Rect, browser: &FileBrowser, view: &mut ViewState, top: bool) {
    let wanted = area.width.saturating_sub(2).min(76);
    let room = wanted.saturating_sub(4) as usize;
    let rows = browser.rows();
    // Folder, filter, a gap, the rows, and the keys at the bottom.
    let height = (rows.len() as u16).saturating_add(6).min(area.height.saturating_sub(2).max(6));
    let inner = popup(frame, area, wanted, height, &browser.title(), false);
    if top {
        view.mark(outer(inner), Hit::Layer);
    }
    let buf = frame.buffer_mut();
    // The end of a long path says more than its start.
    let dir = browser.dir.to_string_lossy();
    let shown_dir = if width(&dir) > room {
        let mut tail: Vec<&str> = Vec::new();
        let mut used = 1;
        for piece in caute_presentation::text::graphemes(&dir).collect::<Vec<_>>().into_iter().rev() {
            if used + width(piece) > room {
                break;
            }
            used += width(piece);
            tail.push(piece);
        }
        format!("…{}", tail.into_iter().rev().collect::<String>())
    } else {
        dir.into_owned()
    };
    put_str(buf, inner.x, inner.y, inner.width, &shown_dir, theme::bold());
    let mut y = inner.y + 1;
    if y < inner.bottom() {
        let label = "Filter: ";
        let (shown, cell) = field_window(browser.filter.text(), browser.filter.cursor(), room.saturating_sub(label.len() + 1), false);
        let hint = if browser.filter.is_empty() { "type to narrow".to_owned() } else { String::new() };
        put(
            buf,
            inner.x,
            y,
            inner.width,
            vec![(label.to_owned(), theme::accent()), (shown, theme::plain()), (hint, theme::dim())],
        );
        if top {
            view.cursor = Some(Position::new(inner.x + (label.len() + cell) as u16, y));
        }
        y += 1;
    }
    if let Some(error) = &browser.error {
        if y < inner.bottom() {
            put_str(buf, inner.x, y, inner.width, &truncate(error, room), theme::danger());
            y += 1;
        }
    }
    let footer = inner.bottom().saturating_sub(1);
    let visible = footer.saturating_sub(y) as usize;
    let selected = rows.iter().position(|row| row.selected).unwrap_or(0);
    let mut first = if top { view.files_top } else { 0 };
    if selected < first {
        first = selected;
    } else if visible > 0 && selected >= first + visible {
        first = selected + 1 - visible;
    }
    first = first.min(rows.len().saturating_sub(visible));
    if top {
        view.files_top = first;
    }
    for (slot, (index, row)) in rows.iter().enumerate().skip(first).take(visible).enumerate() {
        let rect = Rect { x: inner.x, y: y + slot as u16, width: inner.width, height: 1 };
        let (mark, style) = match row.kind {
            BrowseRowKind::SaveHere => ("✓ ", theme::accent().add_modifier(Modifier::BOLD)),
            BrowseRowKind::Parent => ("↑ ", theme::dim()),
            BrowseRowKind::Folder => ("▸ ", theme::bold()),
            // When saving, files are shown for orientation; a folder is what is chosen.
            BrowseRowKind::File if matches!(browser.purpose, BrowsePurpose::Save { .. }) => ("  ", theme::dim()),
            BrowseRowKind::File => ("  ", theme::plain()),
        };
        let detail_width = width(&row.detail);
        let label = truncate(&row.label, room.saturating_sub(detail_width + 3));
        put(buf, rect.x, rect.y, rect.width, vec![(mark.to_owned(), theme::accent()), (label, style)]);
        if detail_width > 0 && detail_width + 4 < room {
            put_str(buf, rect.right() - detail_width as u16, rect.y, detail_width as u16, &row.detail, theme::dim());
        }
        if row.selected {
            buf.set_style(rect, theme::selected());
        }
        if top {
            view.mark(rect, Hit::LayerLine(index));
        }
    }
    if rows.is_empty() && y < footer {
        put_str(buf, inner.x, y, inner.width, "Nothing here.", theme::dim());
    }
    if footer >= y {
        let hidden = browser.hidden_count();
        let mut keys = String::from("Enter choose · ← up · Tab type a path · Ctrl+T hidden");
        if hidden > 0 {
            keys = format!("{hidden} not shown · {keys}");
        }
        put_str(buf, inner.x, footer, inner.width, &truncate(&keys, room), theme::dim());
    }
}

fn help(frame: &mut Frame, area: Rect, view: &mut ViewState) {
    let wanted = area.width.saturating_sub(2).min(84);
    let room = wanted.saturating_sub(4) as usize;
    let key_width = HELP.iter().flat_map(|(_, keys)| keys.iter()).map(|(key, _)| width(key)).max().unwrap_or(10).min(room / 2);
    let mut rows: Vec<Vec<Seg>> = Vec::new();
    for (section, keys) in HELP {
        if !rows.is_empty() {
            rows.push(Vec::new());
        }
        rows.push(vec![((*section).to_uppercase(), theme::title())]);
        for (key, what) in *keys {
            let wrapped = wrap_text(what, room.saturating_sub(key_width + 2).max(10), theme::plain());
            for (index, mut row) in wrapped.into_iter().enumerate() {
                let lead = if index == 0 { format!("{key:<key_width$}  ") } else { " ".repeat(key_width + 2) };
                row.insert(0, (truncate(&lead, key_width + 2), theme::accent()));
                rows.push(row);
            }
        }
    }
    let height = (rows.len() as u16 + 2).min(area.height);
    let inner = popup(frame, area, wanted, height, "Keys", false);
    view.mark(outer(inner), Hit::Layer);
    let visible = inner.height as usize;
    view.help_top = view.help_top.min(rows.len().saturating_sub(visible));
    let more = view.help_top + visible < rows.len();
    let buf = frame.buffer_mut();
    for (slot, row) in rows.into_iter().skip(view.help_top).take(visible).enumerate() {
        buf.set_line(inner.x, inner.y + slot as u16, &to_line(row), inner.width);
    }
    if more {
        let hint = " ↓ more ";
        put_str(buf, inner.right().saturating_sub(width(hint) as u16), inner.bottom(), 8, hint, theme::dim());
    }
}
