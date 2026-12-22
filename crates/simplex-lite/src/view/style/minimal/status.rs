//! The status line: `INSERT` inverted (vim mode only), the pending keys,
//! the open chat, `unread 2`, `srv ●●●● 4/4`, the latest notice, the key
//! hints written terminal-style (`ctrl+k find`; left out when the line is
//! too narrow) and the clock, on the band.
//!
//! It draws `StatusLine` / `StatusView`; it holds no key-mode state (the
//! mode and hints come in the line).

use sx_presentation::keymode::KeyHint;
use sx_presentation::{Intent, StatusLine};
use sx_ui::{Label, Paint, Panel, Pressable, RichSpan, RichText, WidgetExt};

use super::grid::{Col, Grid};
use super::Status;
use crate::msg::Msg;
use crate::view::W;

const SIZE: f32 = 12.0;

/// A hint as a terminal writes it: `Ctrl K` → `ctrl+k`, keys apart by a space.
pub fn hint_words(hint: &KeyHint) -> String {
    let keys: Vec<String> = hint.keys.iter().map(|keys| keys.to_lowercase().replace(' ', "+")).collect();
    format!("{} {}", keys.join(" "), hint.words)
}

fn text(spans: Vec<RichSpan>) -> RichText<Msg> {
    RichText::new(spans.into_iter().map(|span| span.size(SIZE / 13.0)).collect()).max_lines(1)
}

/// The servers: one dot each, accent for those answering.
fn servers(line: &StatusLine) -> RichText<Msg> {
    let (up, total) = line.servers;
    let up = up.min(total) as usize;
    let down = total as usize - up;
    text(vec![
        RichSpan::new("srv "),
        RichSpan::new("●".repeat(up)).color(Paint::Accent).bold(),
        RichSpan::new("●".repeat(down)).color(Paint::Muted),
        RichSpan::new(format!(" {}/{}", line.servers.0, line.servers.1)),
    ])
}

pub fn bar(status: &Status) -> W {
    let line = &status.line;
    let mut grid = Grid::new().gap(2).pad(3.0, 3.0).background(Paint::Band);
    grid = match line.mode {
        Some(mode) => {
            // Inverted, one cell of the accent on each side.
            // A panel, not a nested grid: a grid takes all the width it is given.
            let mode = Panel::new(Label::new(mode).size(SIZE).bold().color(Paint::OnAccent)).padding((7.0, 0.0)).background(Paint::Accent);
            grid.sides(0, 2).col(Col::Fit, mode)
        }
        None => grid.sides(2, 2),
    };
    if !line.pending.is_empty() {
        grid = grid.col(Col::Fit, Label::new(&line.pending).size(SIZE).bold().color(Paint::Accent));
    }
    if let Some((prefix, chat)) = &line.chat {
        let words = text(vec![RichSpan::new(prefix.to_string()).color(Paint::Muted), RichSpan::new(chat.clone())]);
        grid = grid.col(Col::Fit, Pressable::new(words).no_highlight().on_click(|| Msg::Do(Intent::ShowChatInfo(None))));
    }
    grid = grid
        .col(Col::Fit, text(vec![RichSpan::new("unread "), RichSpan::new(line.unread.to_string()).color(Paint::Accent).bold()]))
        .col(Col::Fit, servers(line));
    let notice = status.view.notice.clone().or_else(|| line.notice.clone()).unwrap_or_default();
    grid = grid.col(Col::Fill(None), Label::new(notice).size(SIZE));
    for hint in &line.hints {
        grid = grid.optional(Label::new(hint_words(hint)).size(SIZE).muted());
    }
    grid.col(Col::Fit, Label::new(&line.clock).size(SIZE)).boxed()
}
