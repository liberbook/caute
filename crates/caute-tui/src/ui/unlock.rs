//! The screen before the chat runs: passphrase, upgrade question, failure.

use ratatui::layout::{Position, Rect};
use ratatui::widgets::{Block, Clear};
use ratatui::Frame;
use caute_presentation::{UnlockStage, UnlockView};

use super::{centered, put, put_str, ViewState};
use crate::theme;
use crate::wrap::{to_line, wrap_text};

pub fn draw(frame: &mut Frame, area: Rect, unlock: &UnlockView, view: &mut ViewState) {
    let width = area.width.saturating_sub(4).min(64);
    let inner_width = width.saturating_sub(4) as usize;
    let (body, keys, style) = match &unlock.stage {
        UnlockStage::Prompt => ("Type the passphrase of the chat database.".to_owned(), "Enter unlock · Ctrl+Q quit", theme::plain()),
        UnlockStage::NewDatabase { repeat: false, problem } => (
            format!(
                "{}There is no chat database here yet. Choose a passphrase to encrypt it (recommended), \
                 or leave the field empty to go on without one.\n\nThe passphrase is stored nowhere: \
                 if you forget it, nobody can open your chats.",
                problem.as_ref().map(|problem| format!("{problem}\n\n")).unwrap_or_default()
            ),
            "Enter continue · Ctrl+Q quit",
            if problem.is_some() { theme::warning() } else { theme::plain() },
        ),
        UnlockStage::NewDatabase { repeat: true, .. } => {
            ("Type the passphrase once more.".to_owned(), "Enter create · Esc start over · Ctrl+Q quit", theme::plain())
        }
        UnlockStage::WrongPassphrase => {
            ("Wrong passphrase. Try again.".to_owned(), "Enter unlock · Ctrl+Q quit", theme::danger())
        }
        UnlockStage::Busy => ("Opening the database…".to_owned(), "", theme::dim()),
        UnlockStage::Upgrade { details } => (
            format!(
                "The database must be upgraded before this version can use it. \
                 Older versions of the program may not open it afterwards.\n\n{details}"
            ),
            "y / Enter upgrade · n / Esc quit",
            theme::warning(),
        ),
        UnlockStage::Failed { reason } => (reason.clone(), "Enter try again · Esc quit", theme::danger()),
    };
    let asking = matches!(unlock.stage, UnlockStage::Prompt | UnlockStage::WrongPassphrase | UnlockStage::NewDatabase { .. });
    let text = wrap_text(&body, inner_width, style);
    let height = (text.len() as u16 + if asking { 6 } else { 4 }).min(area.height);
    let rect = Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    };
    frame.render_widget(Clear, rect);
    frame.render_widget(Block::bordered().border_style(theme::accent()).title(" SimpleX Chat "), rect);
    let buf = frame.buffer_mut();
    let x = rect.x + 2;
    let mut y = rect.y + 1;
    for line in text {
        if y + 1 >= rect.bottom() {
            break;
        }
        buf.set_line(x, y, &to_line(line), inner_width as u16);
        y += 1;
    }
    if asking && y + 2 < rect.bottom() {
        y += 1;
        // The passphrase is never drawn; only how much of it there is.
        let shown = unlock.typed.min(inner_width.saturating_sub(4));
        put(
            buf,
            x,
            y,
            inner_width as u16,
            vec![("> ".to_owned(), theme::accent()), ("•".repeat(shown), theme::plain())],
        );
        let cursor = unlock.cursor.min(shown) as u16;
        view.cursor = Some(Position::new(x + 2 + cursor, y));
    }
    if !keys.is_empty() {
        put_str(buf, x, rect.bottom() - 2, inner_width as u16, keys, theme::dim());
    }
    if rect.bottom() + 1 < area.bottom() {
        centered(buf, area, rect.bottom() + 1, "The data stays on this device.", theme::dim());
    }
}
